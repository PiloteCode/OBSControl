//! Le code réseau Twitch, testé contre de faux serveurs locaux (HTTP et WebSocket).

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures_util::{FutureExt, SinkExt, StreamExt};
use obscontrol_twitch::{
    AccountStore, Category, ChannelInfo, ClientIdFn, DeviceCode, EventSubClient, EventSubEvent, EventSubOptions, Helix, HelixError,
    StreamInfo, SubscribeFn, TwitchAccount, TwitchAuth, TwitchRole, TwitchUser,
};
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

// --- Faux serveur HTTP -----------------------------------------------------

/// Requête reçue par le faux serveur.
#[derive(Clone, Debug)]
struct Received {
    path: String,
    query: String,
    headers: HeaderMap,
    body: String,
}

impl Received {
    fn header(&self, name: &str) -> &str {
        self.headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default()
    }

    fn form(&self, name: &str) -> Option<String> {
        url::form_urlencoded::parse(self.body.as_bytes()).find(|(key, _)| key == name).map(|(_, value)| value.into_owned())
    }
}

struct FakeHttp {
    base: String,
    received: Arc<Mutex<Vec<Received>>>,
}

impl FakeHttp {
    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }

    fn count(&self, path: &str) -> usize {
        self.received().iter().filter(|request| request.path == path).count()
    }
}

async fn start_http<F, Fut>(handler: F) -> FakeHttp
where
    F: Fn(Received) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    let received = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&received);
    let handler = Arc::new(handler);
    let app = Router::new().fallback(move |uri: Uri, headers: HeaderMap, body: String| {
        let handler = Arc::clone(&handler);
        let log = Arc::clone(&log);
        async move {
            let request = Received { path: uri.path().to_owned(), query: uri.query().unwrap_or_default().to_owned(), headers, body };
            log.lock().unwrap().push(request.clone());
            handler(request).await
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    FakeHttp { base, received }
}

fn reply(status: u16, value: Value) -> Response {
    (StatusCode::from_u16(status).unwrap(), axum::Json(value)).into_response()
}

#[derive(Default)]
struct MemoryStore(Mutex<HashMap<TwitchRole, TwitchAccount>>);

impl MemoryStore {
    fn with(accounts: &[(TwitchRole, TwitchAccount)]) -> Arc<Self> {
        Arc::new(Self(Mutex::new(accounts.iter().cloned().collect())))
    }
}

impl AccountStore for MemoryStore {
    fn get(&self, role: TwitchRole) -> Option<TwitchAccount> {
        self.0.lock().unwrap().get(&role).cloned()
    }

    fn set(&self, role: TwitchRole, account: Option<TwitchAccount>) {
        let mut accounts = self.0.lock().unwrap();
        match account {
            Some(account) => accounts.insert(role, account),
            None => accounts.remove(&role),
        };
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn account() -> TwitchAccount {
    TwitchAccount {
        access_token: "jeton".into(),
        refresh_token: "rafraichir".into(),
        expires_at: now_ms() + 3_600_000,
        scopes: Vec::new(),
        user_id: "100".into(),
        login: "streamer".into(),
        display_name: "Streamer".into(),
    }
}

fn client_id(id: &str) -> ClientIdFn {
    let id = id.to_owned();
    Arc::new(move || id.clone())
}

#[test]
fn shared_types_are_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<TwitchAuth>();
    check::<Helix>();
    check::<EventSubClient>();
}

// --- Connexion par code d'appareil -----------------------------------------

fn device_code(expires_in_sec: u64) -> DeviceCode {
    DeviceCode { device_code: "x".into(), user_code: "y".into(), verification_uri: String::new(), expires_in_sec, interval_sec: 0 }
}

#[tokio::test]
async fn device_flow_waits_for_validation_then_returns_account() {
    let polls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&polls);
    let server = start_http(move |request| {
        let counter = Arc::clone(&counter);
        async move {
            match request.path.as_str() {
                "/oauth2/device" => reply(
                    200,
                    json!({ "device_code": "dc", "user_code": "ABCD", "verification_uri": "https://twitch.tv/activate", "expires_in": 60, "interval": 0 }),
                ),
                "/oauth2/token" if counter.fetch_add(1, SeqCst) < 2 => {
                    reply(400, json!({ "status": 400, "message": "authorization_pending" }))
                }
                "/oauth2/token" => reply(
                    200,
                    json!({ "access_token": "at", "refresh_token": "rt", "expires_in": 3600, "scope": ["user:read:chat"] }),
                ),
                "/helix/users" => reply(200, json!({ "data": [{ "id": "42", "login": "moi", "display_name": "Moi" }] })),
                _ => reply(404, json!({})),
            }
        }
    })
    .await;
    let auth = TwitchAuth::new(client_id("mon-client"), Some(format!("{}/oauth2", server.base)), Some(format!("{}/helix", server.base)));

    let code = auth.start_device_flow(&["user:read:chat"]).await.unwrap();
    assert_eq!(code.user_code, "ABCD");
    let connected = auth.wait_for_device_authorization(&DeviceCode { interval_sec: 0, ..code }, &["user:read:chat"]).await.unwrap();

    assert_eq!(connected.access_token, "at");
    assert_eq!(connected.refresh_token, "rt");
    assert_eq!(connected.user_id, "42");
    assert_eq!(connected.login, "moi");
    assert_eq!(connected.display_name, "Moi");
    assert_eq!(connected.scopes, ["user:read:chat"]);
    assert_eq!(polls.load(SeqCst), 3);

    let received = server.received();
    assert_eq!(received[0].form("client_id").as_deref(), Some("mon-client"));
    assert_eq!(received[0].form("scopes").as_deref(), Some("user:read:chat"));
    assert_eq!(received[1].form("device_code").as_deref(), Some("dc"));
    assert_eq!(received[1].form("grant_type").as_deref(), Some("urn:ietf:params:oauth:grant-type:device_code"));
    let users = received.iter().find(|request| request.path == "/helix/users").unwrap();
    assert_eq!(users.header("authorization"), "Bearer at");
    assert_eq!(users.header("client-id"), "mon-client");
}

#[tokio::test]
async fn device_flow_reports_refusal() {
    let server = start_http(|_| async { reply(400, json!({ "message": "invalid device code" })) }).await;
    let auth = TwitchAuth::new(client_id("c"), Some(server.base.clone()), Some(server.base.clone()));
    let error = auth.wait_for_device_authorization(&device_code(5), &[]).await.unwrap_err();
    assert_eq!(error.to_string(), "Connexion Twitch refusée : invalid device code");
}

#[tokio::test]
async fn device_flow_stops_when_its_task_is_dropped() {
    let server = start_http(|_| async { reply(400, json!({ "message": "authorization_pending" })) }).await;
    let auth = Arc::new(TwitchAuth::new(client_id("c"), Some(server.base.clone()), Some(server.base.clone())));
    let waiting = tokio::spawn({
        let auth = Arc::clone(&auth);
        async move { auth.wait_for_device_authorization(&device_code(60), &[]).await }
    });
    sleep(Duration::from_millis(10)).await;
    waiting.abort();
    assert!(waiting.await.unwrap_err().is_cancelled());
    // La première interrogation aurait eu lieu au bout d'une seconde : plus rien n'est envoyé.
    sleep(Duration::from_millis(1100)).await;
    assert!(server.received().is_empty());
}

#[tokio::test]
async fn device_flow_requires_client_id() {
    let unused = "http://127.0.0.1:9".to_owned();
    let auth = TwitchAuth::new(client_id(""), Some(unused.clone()), Some(unused));
    let error = auth.start_device_flow(&[]).await.unwrap_err();
    assert_eq!(error.to_string(), "Client ID Twitch manquant : renseigne-le dans les réglages de l'application.");
}

// --- API Helix ---------------------------------------------------------------

async fn helix_with<F, Fut>(store: Arc<MemoryStore>, handler: F) -> (Arc<Helix>, FakeHttp)
where
    F: Fn(Received) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    let server = start_http(handler).await;
    let auth = Arc::new(TwitchAuth::new(client_id("cid"), Some(format!("{}/oauth2", server.base)), Some(format!("{}/helix", server.base))));
    let helix = Helix::new(client_id("cid"), auth, store, Some(format!("{}/helix", server.base)));
    (Arc::new(helix), server)
}

fn broadcaster_only() -> Arc<MemoryStore> {
    MemoryStore::with(&[(TwitchRole::Broadcaster, account())])
}

fn new_tokens() -> Response {
    reply(200, json!({ "access_token": "neuf", "refresh_token": "rt2", "expires_in": 3600 }))
}

#[tokio::test]
async fn helix_sends_expected_headers() {
    let (helix, server) = helix_with(broadcaster_only(), |_| async {
        reply(200, json!({ "data": [{ "title": "T", "game_name": "G", "game_id": "1", "tags": ["a"], "broadcaster_language": "fr" }] }))
    })
    .await;
    let channel = helix.get_channel().await.unwrap();
    assert_eq!(
        channel,
        ChannelInfo { title: "T".into(), game: "G".into(), game_id: "1".into(), tags: vec!["a".into()], language: "fr".into() }
    );
    let received = server.received();
    assert_eq!(received[0].path, "/helix/channels");
    assert_eq!(received[0].query, "broadcaster_id=100");
    assert_eq!(received[0].header("authorization"), "Bearer jeton");
    assert_eq!(received[0].header("client-id"), "cid");
}

#[tokio::test]
async fn helix_refreshes_expired_token_and_saves_it() {
    let store = MemoryStore::with(&[(TwitchRole::Broadcaster, TwitchAccount { expires_at: now_ms() - 1000, ..account() })]);
    let (helix, server) = helix_with(Arc::clone(&store), |request| async move {
        if request.path == "/oauth2/token" { new_tokens() } else { reply(200, json!({ "data": [] })) }
    })
    .await;
    helix.get_stream().await.unwrap();

    let saved = store.get(TwitchRole::Broadcaster).unwrap();
    assert_eq!(saved.access_token, "neuf");
    assert_eq!(saved.refresh_token, "rt2");
    let received = server.received();
    assert_eq!(received[0].form("grant_type").as_deref(), Some("refresh_token"));
    assert_eq!(received[0].form("refresh_token").as_deref(), Some("rafraichir"));
    assert_eq!(received[1].header("authorization"), "Bearer neuf");
}

#[tokio::test]
async fn helix_refreshes_and_retries_after_401() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let (helix, _server) = helix_with(broadcaster_only(), move |request| {
        let counter = Arc::clone(&counter);
        async move {
            if request.path == "/oauth2/token" {
                new_tokens()
            } else if counter.fetch_add(1, SeqCst) == 0 {
                reply(401, json!({ "message": "invalid token" }))
            } else {
                reply(200, json!({ "data": [] }))
            }
        }
    })
    .await;
    assert_eq!(helix.get_stream().await.unwrap(), StreamInfo { live: false, viewers: 0, started_at: None });
    assert_eq!(calls.load(SeqCst), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn helix_concurrent_calls_share_one_refresh() {
    let store = MemoryStore::with(&[(TwitchRole::Broadcaster, TwitchAccount { expires_at: 0, ..account() })]);
    let (helix, server) = helix_with(store, |request| async move {
        if request.path == "/oauth2/token" {
            sleep(Duration::from_millis(20)).await;
            new_tokens()
        } else {
            reply(200, json!({ "data": [] }))
        }
    })
    .await;
    let calls: Vec<_> = (0..3)
        .map(|_| {
            let helix = Arc::clone(&helix);
            tokio::spawn(async move { helix.get_stream().await })
        })
        .collect();
    for call in calls {
        call.await.unwrap().unwrap();
    }
    assert_eq!(server.count("/oauth2/token"), 1);
}

#[tokio::test]
async fn helix_waits_and_retries_after_429() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let (helix, _server) = helix_with(broadcaster_only(), move |_| {
        let counter = Arc::clone(&counter);
        async move {
            if counter.fetch_add(1, SeqCst) == 0 {
                let reset = (now_ms() / 1000).to_string();
                (StatusCode::TOO_MANY_REQUESTS, [("ratelimit-reset", reset)], "{}").into_response()
            } else {
                reply(200, json!({ "data": [] }))
            }
        }
    })
    .await;
    let started = Instant::now();
    helix.get_stream().await.unwrap();
    assert_eq!(calls.load(SeqCst), 2);
    assert!(started.elapsed() >= Duration::from_millis(250));
}

#[tokio::test]
async fn helix_returns_explicit_error() {
    let (helix, _server) = helix_with(broadcaster_only(), |_| async { reply(403, json!({ "message": "Missing scope" })) }).await;
    let error = helix.get_channel().await.unwrap_err();
    assert_eq!(error, HelixError { message: "Twitch GET /channels : Missing scope".into(), status: 403 });
}

#[tokio::test]
async fn helix_requires_connected_account() {
    let (helix, server) = helix_with(Arc::default(), |_| async { reply(200, json!({})) }).await;
    let error = helix.get_stream().await.unwrap_err();
    assert_eq!(error.status, 401);
    assert!(error.message.contains("connecte ta chaîne"), "{error}");
    assert!(server.received().is_empty());
}

#[tokio::test]
async fn helix_writes_in_chat_with_bot_account_when_present() {
    let bot = TwitchAccount { access_token: "jeton-bot".into(), user_id: "200".into(), login: "bot".into(), ..account() };
    let store = MemoryStore::with(&[(TwitchRole::Broadcaster, account()), (TwitchRole::Bot, bot)]);
    let (helix, server) = helix_with(store, |_| async { reply(200, json!({ "data": [{ "is_sent": true }] })) }).await;
    helix.send_chat_message("salut", Some("parent")).await.unwrap();

    let received = server.received();
    assert_eq!(received[0].header("authorization"), "Bearer jeton-bot");
    assert_eq!(received[0].header("content-type"), "application/json");
    let body: Value = serde_json::from_str(&received[0].body).unwrap();
    assert_eq!(body, json!({ "broadcaster_id": "100", "sender_id": "200", "message": "salut", "reply_parent_message_id": "parent" }));
}

#[tokio::test]
async fn helix_reports_message_dropped_by_twitch() {
    let (helix, _server) = helix_with(broadcaster_only(), |_| async {
        reply(200, json!({ "data": [{ "is_sent": false, "drop_reason": { "message": "AutoMod" } }] }))
    })
    .await;
    let error = helix.send_chat_message("x", None).await.unwrap_err();
    assert_eq!(error, HelixError { message: "Message non envoyé : AutoMod".into(), status: 400 });
}

#[tokio::test]
async fn helix_picks_exact_category() {
    let (helix, server) = helix_with(broadcaster_only(), |_| async {
        reply(200, json!({ "data": [{ "id": "1", "name": "Minecraft Dungeons" }, { "id": "2", "name": "Minecraft" }] }))
    })
    .await;
    let category = helix.find_category("minecraft").await.unwrap();
    assert_eq!(category, Some(Category { id: "2".into(), name: "Minecraft".into() }));
    assert_eq!(server.received()[0].query, "query=minecraft&first=20");
}

#[tokio::test]
async fn helix_looks_up_users_with_repeated_logins() {
    let (helix, server) = helix_with(broadcaster_only(), |_| async {
        reply(
            200,
            json!({ "data": [{ "id": "1", "login": "alice", "display_name": "Alice", "profile_image_url": "https://exemple.test/alice.png" }] }),
        )
    })
    .await;
    let users = helix.get_users(&["@Alice", "", "BOB"]).await.unwrap();
    assert_eq!(
        users,
        [TwitchUser {
            id: "1".into(),
            login: "alice".into(),
            display_name: "Alice".into(),
            avatar_url: "https://exemple.test/alice.png".into(),
        }]
    );
    assert_eq!(server.received()[0].query, "login=alice&login=bob");
}

// --- EventSub ------------------------------------------------------------------

type ServerSocket = WebSocketStream<TcpStream>;
type Sessions = Arc<Mutex<Vec<String>>>;

struct FakeEventSub {
    url: String,
    connections: Arc<AtomicUsize>,
}

async fn start_eventsub<F, Fut>(on_connection: F) -> FakeEventSub
where
    F: Fn(ServerSocket, usize) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&connections);
    let on_connection = Arc::new(on_connection);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let index = counter.fetch_add(1, SeqCst);
            let on_connection = Arc::clone(&on_connection);
            tokio::spawn(async move {
                if let Ok(socket) = tokio_tungstenite::accept_async(stream).await {
                    on_connection(socket, index).await;
                }
            });
        }
    });
    FakeEventSub { url, connections }
}

fn welcome(id: &str, keepalive: f64) -> Message {
    let message = json!({
        "metadata": { "message_id": format!("w-{id}"), "message_type": "session_welcome" },
        "payload": { "session": { "id": id, "keepalive_timeout_seconds": keepalive, "reconnect_url": null } },
    });
    Message::Text(message.to_string())
}

fn notification(id: &str, kind: &str, event: Value) -> Message {
    let message = json!({
        "metadata": { "message_id": id, "message_type": "notification", "subscription_type": kind },
        "payload": { "event": event },
    });
    Message::Text(message.to_string())
}

/// Lit jusqu'à la fermeture de la connexion par le client.
async fn drain(socket: &mut ServerSocket) {
    while let Some(Ok(_)) = socket.next().await {}
}

fn start_client(url: &str, sessions: &Sessions) -> (EventSubClient, UnboundedReceiver<EventSubEvent>) {
    let sessions = Arc::clone(sessions);
    let subscribe: SubscribeFn = Arc::new(move |id: String| {
        let sessions = Arc::clone(&sessions);
        async move {
            sessions.lock().unwrap().push(id);
            Ok::<(), anyhow::Error>(())
        }
        .boxed()
    });
    EventSubClient::start(EventSubOptions { url: Some(url.to_owned()), label: "test".into(), subscribe })
}

/// Événements reçus jusqu'au premier qui convient, inclus.
async fn events_until(events: &mut UnboundedReceiver<EventSubEvent>, wanted: impl Fn(&EventSubEvent) -> bool) -> Vec<EventSubEvent> {
    timeout(Duration::from_secs(5), async {
        let mut seen = Vec::new();
        loop {
            let event = events.recv().await.expect("canal d'événements fermé");
            let done = wanted(&event);
            seen.push(event);
            if done {
                return seen;
            }
        }
    })
    .await
    .expect("délai dépassé")
}

async fn wait_until(condition: impl Fn() -> bool) {
    timeout(Duration::from_secs(5), async {
        while !condition() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("délai dépassé");
}

/// La tâche de fond est terminée quand le canal d'événements se ferme.
async fn wait_closed(events: &mut UnboundedReceiver<EventSubEvent>) {
    timeout(Duration::from_secs(2), async { while events.recv().await.is_some() {} }).await.expect("tâche de fond encore active");
}

fn is_notification(event: &EventSubEvent) -> bool {
    matches!(event, EventSubEvent::Notification { .. })
}

#[tokio::test]
async fn eventsub_subscribes_after_welcome_and_forwards_notifications() {
    let server = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("s1", 10.0)).await;
        let _ = socket.send(notification("n1", "channel.follow", json!({ "user_name": "Bob" }))).await;
        drain(&mut socket).await;
    })
    .await;
    let sessions = Sessions::default();
    let (client, mut events) = start_client(&server.url, &sessions);

    let seen = events_until(&mut events, is_notification).await;
    assert_eq!(
        seen,
        [EventSubEvent::Connected, EventSubEvent::Notification { kind: "channel.follow".into(), event: json!({ "user_name": "Bob" }) },]
    );
    assert_eq!(*sessions.lock().unwrap(), ["s1"]);
    assert!(client.is_connected());
}

#[tokio::test]
async fn eventsub_ignores_duplicates() {
    let server = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("s1", 10.0)).await;
        for id in ["same", "same", "other"] {
            let _ = socket.send(notification(id, "t", json!({}))).await;
        }
        drain(&mut socket).await;
    })
    .await;
    let (_client, mut events) = start_client(&server.url, &Sessions::default());

    events_until(&mut events, is_notification).await;
    events_until(&mut events, is_notification).await;
    sleep(Duration::from_millis(100)).await;
    while let Ok(event) = events.try_recv() {
        assert!(!is_notification(&event), "doublon transmis : {event:?}");
    }
}

#[tokio::test]
async fn eventsub_reconnects_after_drop_and_resubscribes() {
    let server = start_eventsub(|mut socket, index| async move {
        let _ = socket.send(welcome(&format!("s{index}"), 10.0)).await;
        if index == 0 {
            sleep(Duration::from_millis(20)).await;
            let _ = socket.close(None).await;
        }
        drain(&mut socket).await;
    })
    .await;
    let sessions = Sessions::default();
    let (_client, mut events) = start_client(&server.url, &sessions);

    let lost = events_until(&mut events, |event| matches!(event, EventSubEvent::Disconnected(_))).await;
    assert_eq!(lost.last(), Some(&EventSubEvent::Disconnected("code 1005".into())));
    wait_until(|| sessions.lock().unwrap().len() == 2).await;
    assert_eq!(*sessions.lock().unwrap(), ["s0", "s1"]);
}

#[tokio::test]
async fn eventsub_migration_keeps_subscriptions_and_closes_old_connection() {
    let second = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("nouvelle", 10.0)).await;
        let _ = socket.send(notification("n2", "after", json!({}))).await;
        drain(&mut socket).await;
    })
    .await;
    let first_closed = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&first_closed);
    let reconnect_url = second.url.clone();
    let first = start_eventsub(move |mut socket, _| {
        let closed = Arc::clone(&closed);
        let reconnect = json!({
            "metadata": { "message_id": "r", "message_type": "session_reconnect" },
            "payload": { "session": { "id": "ancienne", "keepalive_timeout_seconds": null, "reconnect_url": reconnect_url } },
        });
        async move {
            let _ = socket.send(welcome("ancienne", 10.0)).await;
            sleep(Duration::from_millis(20)).await;
            let _ = socket.send(Message::Text(reconnect.to_string())).await;
            drain(&mut socket).await;
            closed.store(true, SeqCst);
        }
    })
    .await;
    let sessions = Sessions::default();
    let (_client, mut events) = start_client(&first.url, &sessions);

    let seen = events_until(&mut events, is_notification).await;
    assert_eq!(seen, [EventSubEvent::Connected, EventSubEvent::Notification { kind: "after".into(), event: json!({}) }]);
    wait_until(|| first_closed.load(SeqCst)).await;
    assert_eq!(*sessions.lock().unwrap(), ["ancienne"]);
    // La fin de l'ancienne connexion n'est pas une coupure.
    sleep(Duration::from_millis(50)).await;
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn eventsub_detects_dead_connection_with_keepalive() {
    let server = start_eventsub(|mut socket, index| async move {
        // Le client ajoute 5 s de marge à la durée annoncée : -4,95 s donne un délai de 50 ms, pour un test rapide.
        let _ = socket.send(welcome(&format!("s{index}"), -4.95)).await;
        drain(&mut socket).await;
    })
    .await;
    let sessions = Sessions::default();
    let (_client, mut events) = start_client(&server.url, &sessions);

    let lost = events_until(&mut events, |event| matches!(event, EventSubEvent::Disconnected(_))).await;
    assert_eq!(lost.last(), Some(&EventSubEvent::Disconnected("code 1006".into())));
    wait_until(|| sessions.lock().unwrap().len() >= 2).await;
    assert_eq!(sessions.lock().unwrap()[..2], ["s0", "s1"]);
}

#[tokio::test]
async fn eventsub_reports_revocation() {
    let server = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("s", 10.0)).await;
        let revocation = json!({
            "metadata": { "message_id": "x", "message_type": "revocation" },
            "payload": { "subscription": { "type": "channel.follow", "status": "authorization_revoked" } },
        });
        let _ = socket.send(Message::Text(revocation.to_string())).await;
        drain(&mut socket).await;
    })
    .await;
    let (_client, mut events) = start_client(&server.url, &Sessions::default());

    let seen = events_until(&mut events, |event| matches!(event, EventSubEvent::Revoked { .. })).await;
    assert_eq!(seen.last(), Some(&EventSubEvent::Revoked { kind: "channel.follow".into(), status: "authorization_revoked".into() }));
}

#[tokio::test]
async fn eventsub_reports_subscription_failure_and_stays_connected() {
    let server = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("s", 10.0)).await;
        drain(&mut socket).await;
    })
    .await;
    let subscribe: SubscribeFn = Arc::new(|_: String| async { Err::<(), _>(anyhow::anyhow!("scope manquant")) }.boxed());
    let (client, mut events) = EventSubClient::start(EventSubOptions { url: Some(server.url.clone()), label: "test".into(), subscribe });

    let seen = events_until(&mut events, |event| matches!(event, EventSubEvent::Error(_))).await;
    assert_eq!(seen.last(), Some(&EventSubEvent::Error("scope manquant".into())));
    assert!(client.is_connected());
}

#[tokio::test]
async fn eventsub_stop_prevents_reconnection() {
    let server = start_eventsub(|mut socket, _| async move {
        let _ = socket.send(welcome("s", 10.0)).await;
        drain(&mut socket).await;
    })
    .await;
    let (client, mut events) = start_client(&server.url, &Sessions::default());
    events_until(&mut events, |event| *event == EventSubEvent::Connected).await;

    client.stop();
    assert!(!client.is_connected());
    wait_closed(&mut events).await;
    sleep(Duration::from_millis(1200)).await;
    assert_eq!(server.connections.load(SeqCst), 1);
}

#[tokio::test]
async fn eventsub_dropped_client_stops_everything() {
    let closed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&closed);
    let server = start_eventsub(move |mut socket, _| {
        let flag = Arc::clone(&flag);
        async move {
            let _ = socket.send(welcome("s", 10.0)).await;
            drain(&mut socket).await;
            flag.store(true, SeqCst);
        }
    })
    .await;
    let (client, mut events) = start_client(&server.url, &Sessions::default());
    events_until(&mut events, |event| *event == EventSubEvent::Connected).await;

    drop(client);
    wait_closed(&mut events).await;
    wait_until(|| closed.load(SeqCst)).await;
    sleep(Duration::from_millis(1200)).await;
    assert_eq!(server.connections.load(SeqCst), 1);
}
