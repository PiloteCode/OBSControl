// Connexion à obs-websocket 5 : identification, requêtes, lots, événements, reconnexion
// et attente de la fin du chargement d'OBS.
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex as AsyncMutex, broadcast, mpsc, oneshot, watch};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::Message;

use crate::config::{ObsEndpoint, discover_endpoint};

pub const VENDOR_NAME: &str = "obs-control";

/// Code renvoyé par obs-websocket tant qu'OBS n'a pas fini de charger.
const NOT_READY: i64 = 207;
/// Code renvoyé quand la ressource (ici, le vendor) n'existe pas.
const RESOURCE_NOT_FOUND: i64 = 600;
const AUTHENTICATION_FAILED: u16 = 4009;

const READY_TIMEOUT: Duration = Duration::from_secs(30);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const BATCH_TIMEOUT: Duration = Duration::from_secs(180);
const EVENT_BUFFER_SIZE: usize = 200;

/// Abonnements : tous les événements courants, et les niveaux audio (haut débit) seulement à la demande.
pub const SUBSCRIBE_ALL: u32 = 0x7FF;
pub const SUBSCRIBE_VOLUME_METERS: u32 = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    Disconnected,
    Connecting,
    Connected,
}

impl ConnectionState {
    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionState::Disconnected => "disconnected",
            ConnectionState::Connecting => "connecting",
            ConnectionState::Connected => "connected",
        }
    }
}

#[derive(Clone, Debug, thiserror::Error)]
pub enum ObsError {
    /// OBS injoignable ou connexion perdue.
    #[error("{0}")]
    Unavailable(String),
    /// Le plugin natif ne répond pas.
    #[error("{0}")]
    PluginMissing(String),
    /// Requête refusée par OBS.
    #[error("{message}")]
    Request { message: String, code: i64 },
}

impl ObsError {
    pub fn code(&self) -> Option<i64> {
        match self {
            ObsError::Request { code, .. } => Some(*code),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ObsEvent {
    pub at: i64,
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Value,
}

#[derive(Clone)]
pub struct ObsOptions {
    /// Reconnexion automatique en tâche de fond (application). Sinon, connexion à la demande (MCP).
    pub auto_reconnect: bool,
    pub reconnect_delay: Duration,
    pub endpoint: Arc<dyn Fn() -> ObsEndpoint + Send + Sync>,
}

impl Default for ObsOptions {
    fn default() -> Self {
        ObsOptions { auto_reconnect: false, reconnect_delay: Duration::from_secs(3), endpoint: Arc::new(discover_endpoint) }
    }
}

type Pending = Arc<StdMutex<HashMap<String, oneshot::Sender<Value>>>>;

struct Link {
    id: u64,
    tx: mpsc::UnboundedSender<Message>,
    pending: Pending,
}

#[derive(Default)]
struct Info {
    last_error: Option<String>,
    obs_version: Option<String>,
    web_socket_version: Option<String>,
}

struct Inner {
    options: ObsOptions,
    state: watch::Sender<ConnectionState>,
    connect_lock: AsyncMutex<()>,
    link: StdMutex<Option<Link>>,
    info: StdMutex<Info>,
    recent: StdMutex<VecDeque<ObsEvent>>,
    events: broadcast::Sender<ObsEvent>,
    vendor: broadcast::Sender<(String, Value)>,
    meters: broadcast::Sender<Value>,
    closed_by_user: AtomicBool,
    reconnecting: AtomicBool,
    next_id: AtomicU64,
    volume_samplers: AsyncMutex<usize>,
}

/// Client partagé : se clone sans coût, toutes les copies utilisent la même connexion.
#[derive(Clone)]
pub struct ObsClient {
    inner: Arc<Inner>,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn auth_string(password: &str, salt: &str, challenge: &str) -> String {
    let secret = B64.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
    B64.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

fn describe_connection_failure(endpoint: &ObsEndpoint, detail: &str, close_code: Option<u16>) -> String {
    if close_code == Some(AUTHENTICATION_FAILED) || detail.to_lowercase().contains("auth") {
        return format!("Mot de passe obs-websocket refusé par {}.", endpoint.url);
    }
    if endpoint.server_enabled == Some(false) {
        return "Le serveur WebSocket est désactivé dans OBS. Active-le : Outils > Paramètres du serveur WebSocket > « Activer le serveur WebSocket ».".into();
    }
    format!(
        "OBS est injoignable sur {}. Vérifie qu'OBS est lancé et que son serveur WebSocket est actif (Outils > Paramètres du serveur WebSocket).",
        endpoint.url
    )
}

impl Default for ObsClient {
    fn default() -> Self {
        ObsClient::new(ObsOptions::default())
    }
}

impl ObsClient {
    pub fn new(options: ObsOptions) -> Self {
        let (state, _) = watch::channel(ConnectionState::Disconnected);
        ObsClient {
            inner: Arc::new(Inner {
                options,
                state,
                connect_lock: AsyncMutex::new(()),
                link: StdMutex::new(None),
                info: StdMutex::new(Info::default()),
                recent: StdMutex::new(VecDeque::with_capacity(EVENT_BUFFER_SIZE)),
                events: broadcast::channel(512).0,
                vendor: broadcast::channel(128).0,
                meters: broadcast::channel(64).0,
                closed_by_user: AtomicBool::new(false),
                reconnecting: AtomicBool::new(false),
                next_id: AtomicU64::new(1),
                volume_samplers: AsyncMutex::new(0),
            }),
        }
    }

    pub fn state(&self) -> ConnectionState {
        *self.inner.state.borrow()
    }

    pub fn subscribe_state(&self) -> watch::Receiver<ConnectionState> {
        self.inner.state.subscribe()
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<ObsEvent> {
        self.inner.events.subscribe()
    }

    /// Événements du plugin natif : (type, données).
    pub fn subscribe_vendor(&self) -> broadcast::Receiver<(String, Value)> {
        self.inner.vendor.subscribe()
    }

    pub fn last_error(&self) -> Option<String> {
        self.inner.info.lock().unwrap().last_error.clone()
    }

    pub fn obs_version(&self) -> Option<String> {
        self.inner.info.lock().unwrap().obs_version.clone()
    }

    pub fn web_socket_version(&self) -> Option<String> {
        self.inner.info.lock().unwrap().web_socket_version.clone()
    }

    pub fn endpoint(&self) -> ObsEndpoint {
        (self.inner.options.endpoint)()
    }

    fn set_state(&self, state: ConnectionState) {
        self.inner.state.send_if_modified(|current| {
            if *current == state {
                return false;
            }
            *current = state;
            true
        });
    }

    fn next_request_id(&self) -> String {
        format!("oc-{}", self.inner.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Connecte (si besoin) puis attend qu'OBS soit prêt.
    pub async fn connect(&self) -> Result<(), ObsError> {
        if self.state() == ConnectionState::Connected {
            return Ok(());
        }
        self.inner.closed_by_user.store(false, Ordering::SeqCst);
        let _guard = self.inner.connect_lock.lock().await;
        if self.state() == ConnectionState::Connected {
            return Ok(());
        }
        self.open().await
    }

    pub async fn disconnect(&self) {
        self.inner.closed_by_user.store(true, Ordering::SeqCst);
        let link = self.inner.link.lock().unwrap().take();
        if let Some(link) = link {
            let _ = link.tx.send(Message::Close(None));
        }
        self.set_state(ConnectionState::Disconnected);
    }

    /// Démarre la connexion et ses tentatives en tâche de fond, sans jamais lever d'erreur.
    pub fn start_in_background(&self) {
        let client = self.clone();
        tokio::spawn(async move {
            if client.connect().await.is_err() {
                client.schedule_reconnect();
            }
        });
    }

    fn schedule_reconnect(&self) {
        if !self.inner.options.auto_reconnect || self.inner.closed_by_user.load(Ordering::SeqCst) {
            return;
        }
        if self.inner.reconnecting.swap(true, Ordering::SeqCst) {
            return;
        }
        let client = self.clone();
        tokio::spawn(async move {
            loop {
                sleep(client.inner.options.reconnect_delay).await;
                if client.inner.closed_by_user.load(Ordering::SeqCst) || client.state() == ConnectionState::Connected {
                    break;
                }
                if client.connect().await.is_ok() {
                    break;
                }
            }
            client.inner.reconnecting.store(false, Ordering::SeqCst);
        });
    }

    async fn open(&self) -> Result<(), ObsError> {
        self.set_state(ConnectionState::Connecting);
        let endpoint = self.endpoint();
        match self.handshake(&endpoint).await {
            Ok(()) => {}
            Err((detail, code)) => {
                let message = describe_connection_failure(&endpoint, &detail, code);
                self.inner.info.lock().unwrap().last_error = Some(message.clone());
                self.set_state(ConnectionState::Disconnected);
                return Err(ObsError::Unavailable(message));
            }
        }

        // OBS accepte les connexions avant d'avoir fini de charger.
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            let ready = async {
                let version = self.request_once("GetVersion", None).await?;
                self.request_once("GetSceneList", None).await?;
                Ok::<Value, ObsError>(version)
            }
            .await;
            match ready {
                Ok(version) => {
                    self.inner.info.lock().unwrap().obs_version = version["obsVersion"].as_str().map(String::from);
                    break;
                }
                Err(ObsError::Request { code, .. }) if code == NOT_READY && Instant::now() < deadline => {
                    sleep(Duration::from_millis(500)).await;
                }
                Err(_) => {
                    let link = self.inner.link.lock().unwrap().take();
                    if let Some(link) = link {
                        let _ = link.tx.send(Message::Close(None));
                    }
                    let message = "OBS n'a pas fini de démarrer à temps.".to_string();
                    self.inner.info.lock().unwrap().last_error = Some(message.clone());
                    self.set_state(ConnectionState::Disconnected);
                    return Err(ObsError::Unavailable(message));
                }
            }
        }

        self.inner.info.lock().unwrap().last_error = None;
        self.set_state(ConnectionState::Connected);
        Ok(())
    }

    /// Ouvre la connexion et s'identifie. Rend le détail de l'échec et le code de fermeture éventuel.
    async fn handshake(&self, endpoint: &ObsEndpoint) -> Result<(), (String, Option<u16>)> {
        let (socket, _) = timeout(HANDSHAKE_TIMEOUT, tokio_tungstenite::connect_async(endpoint.url.as_str()))
            .await
            .map_err(|_| ("délai dépassé".to_string(), None))?
            .map_err(|error| (error.to_string(), None))?;
        let (mut sink, mut stream) = socket.split();

        let read_op = |message: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>| -> Result<Value, (String, Option<u16>)> {
            match message {
                Some(Ok(Message::Text(text))) => serde_json::from_str::<Value>(&text).map_err(|e| (e.to_string(), None)),
                Some(Ok(Message::Close(frame))) => {
                    let code = frame.as_ref().map(|f| u16::from(f.code));
                    let reason = frame.map(|f| f.reason.to_string()).unwrap_or_default();
                    Err((reason, code))
                }
                Some(Ok(_)) => Ok(Value::Null),
                Some(Err(error)) => Err((error.to_string(), None)),
                None => Err(("connexion fermée".into(), None)),
            }
        };

        // Hello
        let hello = loop {
            let message = timeout(HANDSHAKE_TIMEOUT, stream.next()).await.map_err(|_| ("délai dépassé".to_string(), None))?;
            let value = read_op(message)?;
            if value["op"] == 0 {
                break value["d"].clone();
            }
        };
        self.inner.info.lock().unwrap().web_socket_version = hello["obsWebSocketVersion"].as_str().map(String::from);

        let mut identify = json!({ "rpcVersion": 1, "eventSubscriptions": SUBSCRIBE_ALL });
        if let Some(auth) = hello.get("authentication").filter(|a| a.is_object()) {
            let Some(password) = endpoint.password.as_deref() else {
                return Err(("authentification requise sans mot de passe".into(), Some(AUTHENTICATION_FAILED)));
            };
            let salt = auth["salt"].as_str().unwrap_or_default();
            let challenge = auth["challenge"].as_str().unwrap_or_default();
            identify["authentication"] = Value::String(auth_string(password, salt, challenge));
        }
        sink.send(Message::Text(json!({ "op": 1, "d": identify }).to_string())).await.map_err(|error| (error.to_string(), None))?;

        // Identified
        loop {
            let message = timeout(HANDSHAKE_TIMEOUT, stream.next()).await.map_err(|_| ("délai dépassé".to_string(), None))?;
            let value = read_op(message)?;
            if value["op"] == 2 {
                break;
            }
        }

        let link_id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Pending = Arc::new(StdMutex::new(HashMap::new()));
        *self.inner.link.lock().unwrap() = Some(Link { id: link_id, tx, pending: pending.clone() });

        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let closing = matches!(message, Message::Close(_));
                if sink.send(message).await.is_err() || closing {
                    break;
                }
            }
            let _ = sink.close().await;
        });

        let client = self.clone();
        tokio::spawn(async move {
            let mut reason: Option<String> = None;
            while let Some(message) = stream.next().await {
                match message {
                    Ok(Message::Text(text)) => client.on_message(&text, &pending),
                    Ok(Message::Close(frame)) => {
                        reason = frame.map(|f| f.reason.to_string()).filter(|r| !r.is_empty());
                        break;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        reason = Some(error.to_string());
                        break;
                    }
                }
            }
            client.on_closed(link_id, reason);
        });
        Ok(())
    }

    fn on_message(&self, text: &str, pending: &Pending) {
        let Ok(mut value) = serde_json::from_str::<Value>(text) else { return };
        let op = value["op"].as_i64().unwrap_or(-1);
        let mut data = value["d"].take();
        match op {
            5 => {
                let kind = data["eventType"].as_str().unwrap_or_default().to_string();
                let event_data = data["eventData"].take();
                if kind == "InputVolumeMeters" {
                    let _ = self.inner.meters.send(event_data);
                    return;
                }
                if kind == "VendorEvent" && event_data["vendorName"] == VENDOR_NAME {
                    let vendor_type = event_data["eventType"].as_str().unwrap_or_default().to_string();
                    let _ = self.inner.vendor.send((vendor_type, event_data["eventData"].clone()));
                }
                self.record(kind, event_data);
            }
            7 | 9 => {
                let id = data["requestId"].as_str().unwrap_or_default().to_string();
                if let Some(sender) = pending.lock().unwrap().remove(&id) {
                    let _ = sender.send(data);
                }
            }
            _ => {}
        }
    }

    fn on_closed(&self, link_id: u64, reason: Option<String>) {
        let was_current = {
            let mut link = self.inner.link.lock().unwrap();
            if link.as_ref().map(|l| l.id) == Some(link_id) {
                *link = None;
                true
            } else {
                false
            }
        };
        if !was_current || self.state() == ConnectionState::Connecting {
            return; // l'échec est déjà traité par open()
        }
        let by_user = self.inner.closed_by_user.load(Ordering::SeqCst);
        if !by_user {
            self.inner.info.lock().unwrap().last_error = Some(reason.unwrap_or_else(|| "Connexion à OBS fermée.".into()));
        }
        self.set_state(ConnectionState::Disconnected);
        if !by_user {
            self.schedule_reconnect();
        }
    }

    fn record(&self, kind: String, data: Value) {
        let event = ObsEvent { at: now_ms(), kind, data };
        {
            let mut recent = self.inner.recent.lock().unwrap();
            recent.push_back(event.clone());
            while recent.len() > EVENT_BUFFER_SIZE {
                recent.pop_front();
            }
        }
        let _ = self.inner.events.send(event);
    }

    fn current_link(&self) -> Option<(mpsc::UnboundedSender<Message>, Pending)> {
        self.inner.link.lock().unwrap().as_ref().map(|link| (link.tx.clone(), link.pending.clone()))
    }

    /// Envoie un message et attend la réponse correspondant à l'identifiant donné.
    async fn exchange(&self, op: i64, id: String, d: Value, what: &str, limit: Duration) -> Result<Value, ObsError> {
        let lost = || ObsError::Unavailable(format!("Connexion à OBS perdue pendant {what}."));
        let (tx, pending) = self.current_link().ok_or_else(lost)?;
        let (sender, receiver) = oneshot::channel();
        pending.lock().unwrap().insert(id.clone(), sender);
        if tx.send(Message::Text(json!({ "op": op, "d": d }).to_string())).is_err() {
            pending.lock().unwrap().remove(&id);
            return Err(lost());
        }
        match timeout(limit, receiver).await {
            Ok(Ok(response)) => Ok(response),
            Ok(Err(_)) => Err(lost()),
            Err(_) => {
                pending.lock().unwrap().remove(&id);
                Err(ObsError::Unavailable(format!("OBS ne répond pas à {what}.")))
            }
        }
    }

    /// Une requête, sans connexion préalable ni nouvel essai.
    async fn request_once(&self, request_type: &str, data: Option<&Value>) -> Result<Value, ObsError> {
        let id = self.next_request_id();
        let mut d = json!({ "requestType": request_type, "requestId": id });
        if let Some(data) = data {
            d["requestData"] = data.clone();
        }
        let response = self.exchange(6, id, d, request_type, REQUEST_TIMEOUT).await?;
        let status = &response["requestStatus"];
        if status["result"].as_bool() == Some(true) {
            return Ok(response.get("responseData").cloned().unwrap_or(Value::Null));
        }
        let code = status["code"].as_i64().unwrap_or(0);
        let comment = status["comment"].as_str().unwrap_or("échec de la requête");
        Err(ObsError::Request { message: format!("{request_type} : {comment} (code {code})"), code })
    }

    /// Lance une requête obs-websocket. Rend `Null` quand la requête ne renvoie pas de données.
    pub async fn call(&self, request_type: &str, data: Option<Value>) -> Result<Value, ObsError> {
        self.connect().await?;
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            match self.request_once(request_type, data.as_ref()).await {
                Err(ObsError::Request { code, .. }) if code == NOT_READY && Instant::now() < deadline => {
                    sleep(Duration::from_millis(500)).await;
                }
                other => return other,
            }
        }
    }

    /// Raccourci : requête avec un objet de paramètres.
    pub async fn request(&self, request_type: &str, data: Value) -> Result<Value, ObsError> {
        self.call(request_type, if data.is_null() { None } else { Some(data) }).await
    }

    /// Lot de requêtes. `execution_type` : 0 temps réel (défaut), 1 une par image, 2 parallèle.
    pub async fn batch(
        &self,
        requests: Vec<Value>,
        halt_on_failure: Option<bool>,
        execution_type: Option<i64>,
    ) -> Result<Vec<Value>, ObsError> {
        self.connect().await?;
        let id = self.next_request_id();
        let mut d = json!({ "requestId": id, "requests": requests });
        if let Some(halt) = halt_on_failure {
            d["haltOnFailure"] = Value::Bool(halt);
        }
        if let Some(execution) = execution_type {
            d["executionType"] = json!(execution);
        }
        let response = self.exchange(8, id, d, "un lot de requêtes", BATCH_TIMEOUT).await?;
        Ok(response["results"].as_array().cloned().unwrap_or_default())
    }

    /// Appelle une requête du plugin natif obs-control.
    pub async fn vendor(&self, request_type: &str, data: Value) -> Result<Value, ObsError> {
        let request_data = if data.is_null() { json!({}) } else { data };
        let response = match self
            .call("CallVendorRequest", Some(json!({ "vendorName": VENDOR_NAME, "requestType": request_type, "requestData": request_data })))
            .await
        {
            Ok(response) => response,
            Err(ObsError::Request { code, .. }) if code == RESOURCE_NOT_FOUND => {
                return Err(ObsError::PluginMissing(
                    "Le plugin natif OBSControl n'est pas chargé dans OBS. Installe-le depuis l'application OBSControl (Réglages), puis redémarre OBS."
                        .into(),
                ));
            }
            Err(error) => return Err(error),
        };
        let mut data = response.get("responseData").cloned().unwrap_or(Value::Null);
        if data["ok"].as_bool() != Some(true) {
            let message = data["error"].as_str().map(String::from).unwrap_or_else(|| format!("Échec de {request_type}"));
            return Err(ObsError::Request { message, code: 0 });
        }
        if let Some(map) = data.as_object_mut() {
            map.remove("ok");
        }
        Ok(data)
    }

    /// Vrai si le plugin natif répond.
    pub async fn has_plugin(&self) -> Result<bool, ObsError> {
        match self.vendor("get_version", Value::Null).await {
            Ok(_) => Ok(true),
            Err(ObsError::PluginMissing(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn recent_events(&self, limit: usize, types: Option<&[String]>) -> Vec<ObsEvent> {
        let recent = self.inner.recent.lock().unwrap();
        let filtered: Vec<ObsEvent> = recent
            .iter()
            .filter(|event| types.is_none_or(|types| types.is_empty() || types.iter().any(|t| *t == event.kind)))
            .cloned()
            .collect();
        let skip = filtered.len().saturating_sub(limit);
        filtered.into_iter().skip(skip).collect()
    }

    /// Attend le prochain événement de ce type. Rend None à l'expiration.
    pub async fn wait_for_event(&self, types: &[String], wait: Duration) -> Option<ObsEvent> {
        let mut receiver = self.inner.events.subscribe();
        let result = timeout(wait, async {
            loop {
                match receiver.recv().await {
                    Ok(event) if types.iter().any(|t| *t == event.kind) => return Some(event),
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => return None,
                }
            }
        })
        .await;
        result.ok().flatten()
    }

    fn reidentify(&self, subscriptions: u32) {
        if let Some((tx, _)) = self.current_link() {
            let _ = tx.send(Message::Text(json!({ "op": 3, "d": { "eventSubscriptions": subscriptions } }).to_string()));
        }
    }

    /// Mesure les niveaux audio pendant `duration` (événement à haut débit, activé seulement le temps de la mesure).
    /// Rend la crête de chaque source, en multiplicateur de 0 à 1.
    pub async fn sample_volume_meters(&self, duration: Duration) -> Result<Vec<(String, f64)>, ObsError> {
        self.connect().await?;
        let mut receiver = self.inner.meters.subscribe();
        {
            let mut samplers = self.inner.volume_samplers.lock().await;
            *samplers += 1;
            if *samplers == 1 {
                self.reidentify(SUBSCRIBE_ALL | SUBSCRIBE_VOLUME_METERS);
            }
        }
        let mut peaks: Vec<(String, f64)> = Vec::new();
        let deadline = tokio::time::Instant::now() + duration;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                message = receiver.recv() => match message {
                    Ok(data) => {
                        for input in data["inputs"].as_array().into_iter().flatten() {
                            let Some(name) = input["inputName"].as_str() else { continue };
                            let peak = input["inputLevelsMul"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|channel| channel.get(1).and_then(Value::as_f64))
                                .fold(0.0_f64, f64::max);
                            match peaks.iter_mut().find(|(n, _)| n == name) {
                                Some(entry) => entry.1 = entry.1.max(peak),
                                None => peaks.push((name.to_string(), peak)),
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
            }
        }
        {
            let mut samplers = self.inner.volume_samplers.lock().await;
            *samplers -= 1;
            if *samplers == 0 && self.state() == ConnectionState::Connected {
                self.reidentify(SUBSCRIBE_ALL);
            }
        }
        Ok(peaks)
    }
}

/// Rend l'objet d'une réponse, ou un objet vide.
pub fn as_object(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calcule_l_authentification_comme_obs_websocket() {
        // Valeurs de la documentation officielle d'obs-websocket 5.
        let result = auth_string(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(result, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }
}
