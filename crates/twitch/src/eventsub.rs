// Client EventSub par WebSocket : chat et événements de chaîne en temps réel.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt};
use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async};

const DEFAULT_URL: &str = "wss://eventsub.wss.twitch.tv/ws";
/// Twitch peut renvoyer un même message : on garde les derniers identifiants pour ignorer les doublons.
const DEDUPE_SIZE: usize = 500;
const MAX_RECONNECT_DELAY_MS: u64 = 60_000;
/// Temps laissé à une connexion pour se fermer proprement.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Crée les abonnements pour une nouvelle session. Pas rappelé lors d'une migration demandée par Twitch.
pub type SubscribeFn = Arc<dyn Fn(String) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

#[derive(Clone, Debug, PartialEq)]
pub enum EventSubEvent {
    /// Abonnements créés pour une nouvelle session.
    Connected,
    /// Connexion perdue (raison donnée par le serveur, sinon code de fermeture) ; une reconnexion suit.
    Disconnected(String),
    Notification {
        kind: String,
        event: Value,
    },
    /// Abonnement retiré par Twitch.
    Revoked {
        kind: String,
        status: String,
    },
    Error(String),
}

#[derive(Clone)]
pub struct EventSubOptions {
    /// Remplacée par les tests et le faux Twitch.
    pub url: Option<String>,
    pub label: String,
    pub subscribe: SubscribeFn,
}

/// Connexion EventSub tenue par une tâche de fond, arrêtée par `stop` ou quand le client est abandonné.
pub struct EventSubClient {
    label: String,
    stop: watch::Sender<bool>,
    connected: Arc<AtomicBool>,
}

impl EventSubClient {
    /// Lance la connexion et rend le client avec ses événements. À appeler depuis un runtime tokio.
    pub fn start(options: EventSubOptions) -> (Self, mpsc::UnboundedReceiver<EventSubEvent>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let (stop, stopped) = watch::channel(false);
        let connected = Arc::new(AtomicBool::new(false));
        let url = options.url.unwrap_or_else(|| DEFAULT_URL.to_owned());
        let session = Session::new(url, options.subscribe, events, stopped, Arc::clone(&connected));
        tokio::spawn(session.run());
        (Self { label: options.label, stop, connected }, receiver)
    }

    /// Ferme tout : plus aucune reconnexion ni aucun événement ensuite.
    pub fn stop(&self) {
        self.stop.send_replace(true);
        self.connected.store(false, Ordering::SeqCst);
    }

    /// Vrai quand la connexion courante est ouverte.
    pub fn is_connected(&self) -> bool {
        !*self.stop.borrow() && self.connected.load(Ordering::SeqCst)
    }

    pub fn label(&self) -> &str {
        &self.label
    }
}

impl Drop for EventSubClient {
    fn drop(&mut self) {
        self.stop();
    }
}

/// État de la connexion, tenu par une seule tâche.
struct Session {
    url: String,
    subscribe: SubscribeFn,
    events: mpsc::UnboundedSender<EventSubEvent>,
    stopped: watch::Receiver<bool>,
    connected: Arc<AtomicBool>,
    /// Connexion courante, en cours d'ouverture.
    connecting: Option<BoxFuture<'static, Result<Socket, WsError>>>,
    /// Connexion courante, une fois ouverte.
    socket: Option<Socket>,
    /// La connexion courante reprend une session existante, à la demande de Twitch.
    migration: bool,
    /// Trame de fermeture reçue sur la connexion courante : code et raison.
    close_frame: Option<(u16, String)>,
    /// Connexion remplacée, gardée jusqu'au message de bienvenue de la nouvelle. Ses messages sont ignorés.
    retiring: Option<Socket>,
    closing: FuturesUnordered<BoxFuture<'static, ()>>,
    subscriptions: FuturesUnordered<BoxFuture<'static, anyhow::Result<()>>>,
    keepalive_ms: f64,
    watchdog: Option<Instant>,
    reconnect_at: Option<Instant>,
    attempts: u32,
    seen: Seen,
}

impl Session {
    fn new(
        url: String,
        subscribe: SubscribeFn,
        events: mpsc::UnboundedSender<EventSubEvent>,
        stopped: watch::Receiver<bool>,
        connected: Arc<AtomicBool>,
    ) -> Self {
        Self {
            url,
            subscribe,
            events,
            stopped,
            connected,
            connecting: None,
            socket: None,
            migration: false,
            close_frame: None,
            retiring: None,
            closing: FuturesUnordered::new(),
            subscriptions: FuturesUnordered::new(),
            keepalive_ms: 0.0,
            watchdog: None,
            reconnect_at: None,
            attempts: 0,
            seen: Seen::default(),
        }
    }

    async fn run(mut self) {
        let url = self.url.clone();
        self.open(url, false);
        loop {
            tokio::select! {
                biased;
                _ = self.stopped.changed() => break,
                result = next_done(&mut self.subscriptions) => self.on_subscribed(result),
                () = next_done(&mut self.closing) => {}
                result = connection(&mut self.connecting) => self.on_open(result),
                message = next_message(&mut self.socket) => self.on_socket(message),
                message = next_message(&mut self.retiring) => {
                    if !matches!(message, Some(Ok(_))) {
                        self.retiring = None;
                    }
                }
                () = sleep_until(self.watchdog) => self.on_watchdog(),
                () = sleep_until(self.reconnect_at) => {
                    self.reconnect_at = None;
                    let url = self.url.clone();
                    self.open(url, false);
                }
            }
        }
        self.shutdown().await;
    }

    /// Arrêt : abandonne les abonnements en cours, ferme le canal d'événements, puis les connexions.
    async fn shutdown(mut self) {
        self.connected.store(false, Ordering::SeqCst);
        for socket in [self.socket.take(), self.retiring.take()].into_iter().flatten() {
            self.close_later(socket);
        }
        let closing = std::mem::take(&mut self.closing);
        drop(self);
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, closing.collect::<Vec<()>>()).await;
    }

    fn open(&mut self, url: String, migration: bool) {
        let previous = self.socket.take();
        if migration {
            // L'ancienne connexion reste ouverte jusqu'au message de bienvenue de la nouvelle.
            if let Some(old) = std::mem::replace(&mut self.retiring, previous) {
                self.close_later(old);
            }
        } else if let Some(old) = previous {
            self.close_later(old);
        }
        self.connected.store(false, Ordering::SeqCst);
        self.close_frame = None;
        self.migration = migration;
        self.connecting = Some(async move { connect_async(url).await.map(|(socket, _)| socket) }.boxed());
    }

    /// Ferme une connexion sans bloquer la boucle : trame de fermeture, puis attente de la réponse.
    fn close_later(&mut self, mut socket: Socket) {
        self.closing.push(
            async move {
                let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
                    if socket.close(None).await.is_ok() {
                        while let Some(Ok(_)) = socket.next().await {}
                    }
                })
                .await;
            }
            .boxed(),
        );
    }

    fn on_open(&mut self, result: Result<Socket, WsError>) {
        self.connecting = None;
        match result {
            Ok(socket) => {
                self.socket = Some(socket);
                self.connected.store(true, Ordering::SeqCst);
            }
            Err(error) => {
                self.emit(EventSubEvent::Error(error.to_string()));
                self.on_closed(1006, String::new());
            }
        }
    }

    fn on_socket(&mut self, message: Option<Result<Message, WsError>>) {
        match message {
            Some(Ok(Message::Text(text))) => self.on_message(&text),
            Some(Ok(Message::Binary(data))) => self.on_message(&String::from_utf8_lossy(&data)),
            Some(Ok(Message::Close(frame))) => {
                // Fermeture annoncée : elle est signalée à la fin effective de la connexion.
                self.connected.store(false, Ordering::SeqCst);
                self.close_frame = Some(frame.map_or((1005, String::new()), |frame| (frame.code.into(), frame.reason.into_owned())));
            }
            Some(Ok(_)) => {}
            Some(Err(_)) | None => {
                let (code, reason) = self.close_frame.take().unwrap_or((1006, String::new()));
                self.on_closed(code, reason);
            }
        }
    }

    /// Fin de la connexion courante : signalée, puis reconnexion.
    fn on_closed(&mut self, code: u16, reason: String) {
        self.socket = None;
        self.connected.store(false, Ordering::SeqCst);
        self.watchdog = None;
        self.emit(EventSubEvent::Disconnected(if reason.is_empty() { format!("code {code}") } else { reason }));
        self.schedule_reconnect();
    }

    fn on_message(&mut self, raw: &str) {
        let Ok(message) = serde_json::from_str::<Value>(raw) else {
            return;
        };
        self.feed_watchdog();

        let metadata = &message["metadata"];
        let payload = &message["payload"];
        match metadata["message_type"].as_str().unwrap_or_default() {
            "session_welcome" => self.on_welcome(&payload["session"]),
            "notification" => {
                if self.seen.mark(&text(&metadata["message_id"]))
                    && let Some(kind) = metadata["subscription_type"].as_str().filter(|kind| !kind.is_empty())
                {
                    self.emit(EventSubEvent::Notification { kind: kind.to_owned(), event: payload["event"].clone() });
                }
            }
            "session_reconnect" => {
                if let Some(url) = payload["session"]["reconnect_url"].as_str().filter(|url| !url.is_empty()) {
                    self.open(url.to_owned(), true);
                }
            }
            "revocation" => {
                let subscription = &payload["subscription"];
                self.emit(EventSubEvent::Revoked { kind: text(&subscription["type"]), status: text(&subscription["status"]) });
            }
            // session_keepalive : le chien de garde vient d'être relancé.
            _ => {}
        }
    }

    fn on_welcome(&mut self, session: &Value) {
        if session.is_null() {
            return;
        }
        self.attempts = 0;
        self.keepalive_ms = (session["keepalive_timeout_seconds"].as_f64().unwrap_or(10.0) + 5.0) * 1000.0;
        self.feed_watchdog();

        if self.migration {
            // La nouvelle connexion a pris le relais : les abonnements suivent automatiquement.
            if let Some(old) = self.retiring.take() {
                self.close_later(old);
            }
            return;
        }
        let subscribe = (self.subscribe)(text(&session["id"]));
        self.subscriptions.push(subscribe);
    }

    fn on_subscribed(&mut self, result: anyhow::Result<()>) {
        self.emit(match result {
            Ok(()) => EventSubEvent::Connected,
            Err(error) => EventSubEvent::Error(format!("{error:#}")),
        });
    }

    // Sans message pendant la durée annoncée par Twitch, la connexion est considérée comme morte.
    fn feed_watchdog(&mut self) {
        self.watchdog = watchdog_delay(self.keepalive_ms).map(|delay| Instant::now() + delay);
    }

    fn on_watchdog(&mut self) {
        self.watchdog = None;
        if self.socket.is_none() && self.connecting.is_none() {
            return;
        }
        // Coupure franche, sans échange de fermeture.
        self.socket = None;
        self.connecting = None;
        let (code, reason) = self.close_frame.take().unwrap_or((1006, String::new()));
        self.on_closed(code, reason);
    }

    fn schedule_reconnect(&mut self) {
        if self.reconnect_at.is_some() {
            return;
        }
        let delay = (1000_u64 << self.attempts.min(16)).min(MAX_RECONNECT_DELAY_MS);
        self.attempts = self.attempts.saturating_add(1);
        self.reconnect_at = Some(Instant::now() + Duration::from_millis(delay));
    }

    fn emit(&self, event: EventSubEvent) {
        if !*self.stopped.borrow() {
            let _ = self.events.send(event);
        }
    }
}

/// Derniers identifiants de notification reçus.
#[derive(Default)]
struct Seen {
    ids: HashSet<String>,
    order: VecDeque<String>,
}

impl Seen {
    /// Vrai pour un identifiant encore jamais vu.
    fn mark(&mut self, id: &str) -> bool {
        if !self.ids.insert(id.to_owned()) {
            return false;
        }
        self.order.push_back(id.to_owned());
        if self.order.len() > DEDUPE_SIZE
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
        true
    }
}

/// Délai du chien de garde, réglé comme setTimeout dans Node : 0 le désactive, hors bornes il vaut 1 ms.
fn watchdog_delay(ms: f64) -> Option<Duration> {
    if ms == 0.0 || ms.is_nan() {
        return None;
    }
    let ms = if (1.0..=2_147_483_647.0).contains(&ms) { ms } else { 1.0 };
    Some(Duration::from_secs_f64(ms / 1000.0))
}

/// Texte d'une valeur JSON ; vide si elle est absente.
fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

async fn connection(connecting: &mut Option<BoxFuture<'static, Result<Socket, WsError>>>) -> Result<Socket, WsError> {
    match connecting {
        Some(attempt) => attempt.await,
        None => std::future::pending().await,
    }
}

async fn next_message(socket: &mut Option<Socket>) -> Option<Result<Message, WsError>> {
    match socket {
        Some(socket) => socket.next().await,
        None => std::future::pending().await,
    }
}

/// Prochain résultat d'un ensemble de tâches ; attend indéfiniment s'il est vide.
async fn next_done<T>(set: &mut FuturesUnordered<BoxFuture<'static, T>>) -> T {
    match set.next().await {
        Some(value) => value,
        None => std::future::pending().await,
    }
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupe_keeps_the_last_ids() {
        let mut seen = Seen::default();
        assert!(seen.mark("a"));
        assert!(!seen.mark("a"));
        for index in 0..DEDUPE_SIZE {
            assert!(seen.mark(&index.to_string()));
        }
        // « a » est sorti de la fenêtre des 500 derniers.
        assert!(seen.mark("a"));
        assert_eq!(seen.order.len(), DEDUPE_SIZE);
    }

    #[test]
    fn watchdog_delay_follows_node_timers() {
        assert_eq!(watchdog_delay(0.0), None);
        assert_eq!(watchdog_delay(15_000.0), Some(Duration::from_secs(15)));
        assert_eq!(watchdog_delay(-5_000.0), Some(Duration::from_millis(1)));
    }
}
