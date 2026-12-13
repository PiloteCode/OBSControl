// Serveur local : API pour le serveur MCP (jeton obligatoire) et overlays pour OBS.
// Uniquement sur 127.0.0.1, protégé contre le DNS rebinding.
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::future::BoxFuture;
use futures_util::{Stream, StreamExt};
use rand::RngCore;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::broadcast;

use obscontrol_obs::paths::local_api_info_path;

use crate::overlays::{ALERTS_PAGE, CHAT_PAGE};

const PREFERRED_PORT: u16 = 47800;
const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Le serveur MCP n'accède qu'à ces familles de méthodes : pas aux réglages ni aux secrets.
const MCP_METHOD_PREFIXES: &[&str] = &["twitch.", "youtube.", "bot."];

/// Ce que le serveur demande à l'application.
pub trait ServerBackend: Send + Sync {
    fn rpc<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, anyhow::Result<Value>>;
    /// Fichier média configuré pour cette clé. Seuls ces fichiers sont servis.
    fn alert_media(&self, key: &str) -> Option<String>;
    /// Page complète d'un widget.
    fn widget_page(&self, id: &str) -> Option<String>;
    /// Événements envoyés à chaque overlay qui se connecte, pour qu'il démarre à jour.
    fn initial_events(&self) -> Vec<(String, Value)>;
}

pub fn is_mcp_method_allowed(method: &str) -> bool {
    MCP_METHOD_PREFIXES.iter().any(|prefix| method.starts_with(prefix))
}

pub fn media_type(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    Some(match extension.as_str() {
        "webm" => "video/webm",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "flac" => "audio/flac",
        _ => return None,
    })
}

struct Shared {
    port: u16,
    token: String,
    backend: Arc<dyn ServerBackend>,
    events: broadcast::Sender<(String, String)>,
}

pub struct LocalServer {
    shared: Arc<Shared>,
    shutdown: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

fn json_response(status: StatusCode, body: Value) -> Response {
    let mut response = (status, body.to_string()).into_response();
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json; charset=utf-8"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn html_response(status: StatusCode, body: String) -> Response {
    let mut response = (status, body).into_response();
    response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"));
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

impl LocalServer {
    pub async fn start(backend: Arc<dyn ServerBackend>) -> anyhow::Result<LocalServer> {
        let listener = match tokio::net::TcpListener::bind(("127.0.0.1", PREFERRED_PORT)).await {
            Ok(listener) => listener,
            // Port occupé (une autre copie de l'application) : un autre au hasard.
            Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
        };
        let port = listener.local_addr()?.port();
        let mut bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();

        let shared = Arc::new(Shared { port, token, backend, events: broadcast::channel(256).0 });
        let app = Router::new()
            .route("/rpc", post(rpc))
            .route("/overlay/alerts", get(|| async { html_response(StatusCode::OK, ALERTS_PAGE.to_string()) }))
            .route("/overlay/chat", get(|| async { html_response(StatusCode::OK, CHAT_PAGE.to_string()) }))
            .route("/overlay/events", get(events))
            .route("/overlay/widget/{id}", get(widget))
            .route("/overlay/media/{key}", get(media))
            .fallback(|| async { json_response(StatusCode::NOT_FOUND, json!({ "error": "Introuvable." })) })
            .layer(middleware::from_fn_with_state(shared.clone(), check_host))
            .with_state(shared.clone());

        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        crate::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stopped.await;
                })
                .await;
        });

        let info = local_api_info_path();
        if let Some(dir) = info.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&info, json!({ "port": shared.port, "token": shared.token }).to_string())?;
        Ok(LocalServer { shared, shutdown: Mutex::new(Some(stop)) })
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    pub fn overlay_url(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/overlay/{name}", self.shared.port)
    }

    pub fn widget_url(&self, id: &str) -> String {
        format!(
            "http://127.0.0.1:{}/overlay/widget/{}",
            self.shared.port,
            url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()
        )
    }

    /// Diffuse un événement à tous les overlays connectés.
    pub fn broadcast(&self, event: &str, data: &Value) {
        let _ = self.shared.events.send((event.to_string(), data.to_string()));
    }

    pub fn stop(&self) {
        if let Some(stop) = self.shutdown.lock().unwrap().take() {
            let _ = stop.send(());
        }
        let _ = std::fs::remove_file(local_api_info_path());
    }
}

// Empêche une page web de joindre ce serveur en se faisant passer pour localhost (DNS rebinding).
async fn check_host(State(shared): State<Arc<Shared>>, request: Request, next: Next) -> Response {
    let host = request.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    let allowed = host == format!("127.0.0.1:{}", shared.port) || host == format!("localhost:{}", shared.port);
    if !allowed {
        return json_response(StatusCode::FORBIDDEN, json!({ "error": "Hôte refusé." }));
    }
    next.run(request).await
}

async fn rpc(State(shared): State<Arc<Shared>>, headers: HeaderMap, body: Bytes) -> Response {
    let expected = format!("Bearer {}", shared.token);
    if headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()) != Some(expected.as_str()) {
        return json_response(StatusCode::UNAUTHORIZED, json!({ "error": "Jeton invalide." }));
    }
    if body.len() > MAX_BODY_BYTES {
        return json_response(StatusCode::PAYLOAD_TOO_LARGE, json!({ "error": "Requête trop volumineuse." }));
    }
    let Ok(call) = serde_json::from_slice::<Value>(&body) else {
        return json_response(StatusCode::BAD_REQUEST, json!({ "error": "Requête invalide." }));
    };
    let method = call["method"].as_str().unwrap_or_default().to_string();
    if method.is_empty() || !is_mcp_method_allowed(&method) {
        return json_response(StatusCode::FORBIDDEN, json!({ "error": format!("Méthode non autorisée : {method}") }));
    }
    let params = call.get("params").cloned().unwrap_or(Value::Null);
    match shared.backend.rpc(&method, params).await {
        Ok(result) => json_response(StatusCode::OK, json!({ "result": result })),
        Err(error) => json_response(StatusCode::OK, json!({ "error": error.to_string() })),
    }
}

async fn events(State(shared): State<Arc<Shared>>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let initial: Vec<Result<Event, Infallible>> =
        shared.backend.initial_events().into_iter().map(|(name, data)| Ok(Event::default().event(name).data(data.to_string()))).collect();
    let receiver = shared.events.subscribe();
    let live = futures_util::stream::unfold(receiver, |mut receiver| async move {
        loop {
            match receiver.recv().await {
                Ok((name, data)) => return Some((Ok(Event::default().event(name).data(data)), receiver)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    let stream =
        futures_util::stream::once(async { Ok(Event::default().comment("ok")) }).chain(futures_util::stream::iter(initial)).chain(live);
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn widget(State(shared): State<Arc<Shared>>, UrlPath(id): UrlPath<String>) -> Response {
    match shared.backend.widget_page(&id) {
        Some(page) => html_response(StatusCode::OK, page),
        // Page vide : la source reste en place dans OBS, et rien de disgracieux ne s'affiche sur le stream.
        None => html_response(StatusCode::NOT_FOUND, "<!doctype html><title>Widget supprimé</title>".into()),
    }
}

fn parse_range(value: &str, size: u64) -> Option<Option<(u64, u64)>> {
    let spec = value.strip_prefix("bytes=")?;
    let (start, end) = spec.split_once('-')?;
    if start.is_empty() && end.is_empty() {
        return None;
    }
    let range = if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        (size.saturating_sub(suffix), size.saturating_sub(1))
    } else {
        let first: u64 = start.parse().ok()?;
        let last = if end.is_empty() { size.saturating_sub(1) } else { end.parse::<u64>().ok()?.min(size.saturating_sub(1)) };
        (first, last)
    };
    if range.0 > range.1 || range.0 >= size { Some(None) } else { Some(Some(range)) }
}

async fn media(State(shared): State<Arc<Shared>>, UrlPath(key): UrlPath<String>, headers: HeaderMap) -> Response {
    let path = shared.backend.alert_media(&key).map(PathBuf::from);
    let Some(path) = path.filter(|p| p.is_file()) else {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "Média introuvable." }));
    };
    let Some(content_type) = media_type(&path) else {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "Média introuvable." }));
    };
    let Ok(mut file) = tokio::fs::File::open(&path).await else {
        return json_response(StatusCode::NOT_FOUND, json!({ "error": "Média introuvable." }));
    };
    let size = file.metadata().await.map(|m| m.len()).unwrap_or(0);

    // Le lecteur vidéo de la source navigateur demande des plages d'octets.
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| parse_range(v, size));
    let (status, start, length) = match range {
        Some(None) => {
            let mut response = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            response.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes */{size}")).unwrap());
            return response;
        }
        Some(Some((first, last))) => (StatusCode::PARTIAL_CONTENT, first, last - first + 1),
        None => (StatusCode::OK, 0, size),
    };
    if start > 0 && file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return json_response(StatusCode::INTERNAL_SERVER_ERROR, json!({ "error": "Lecture impossible." }));
    }

    let chunks = futures_util::stream::unfold((file, length), |(mut file, remaining)| async move {
        if remaining == 0 {
            return None;
        }
        let mut buffer = vec![0u8; remaining.min(64 * 1024) as usize];
        match file.read(&mut buffer).await {
            Ok(0) => None,
            Ok(read) => {
                buffer.truncate(read);
                Some((Ok::<Bytes, std::io::Error>(Bytes::from(buffer)), (file, remaining - read as u64)))
            }
            Err(error) => Some((Err(error), (file, 0))),
        }
    });

    let mut response = Response::new(Body::from_stream(chunks));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if status == StatusCode::PARTIAL_CONTENT {
        headers.insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {start}-{}/{size}", start + length - 1)).unwrap());
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lit_les_plages_d_octets() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some(Some((0, 99))));
        assert_eq!(parse_range("bytes=500-", 1000), Some(Some((500, 999))));
        assert_eq!(parse_range("bytes=-100", 1000), Some(Some((900, 999))));
        assert_eq!(parse_range("bytes=2000-", 1000), Some(None));
        assert_eq!(parse_range("octets", 1000), None);
    }

    #[test]
    fn limite_les_methodes_du_serveur_mcp() {
        assert!(is_mcp_method_allowed("bot.status"));
        assert!(!is_mcp_method_allowed("settings.setAnthropicKey"));
        assert!(!is_mcp_method_allowed("setup.installPlugin"));
    }
}
