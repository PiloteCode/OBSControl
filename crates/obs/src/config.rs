// Découverte automatique de la connexion à OBS : rien à copier-coller pour l'utilisateur.
use serde::Deserialize;

use crate::paths::obs_websocket_config_path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndpointSource {
    Env,
    ObsConfig,
    Default,
}

#[derive(Clone, Debug)]
pub struct ObsEndpoint {
    pub url: String,
    pub password: Option<String>,
    /// None quand la configuration d'obs-websocket n'a pas pu être lue.
    pub server_enabled: Option<bool>,
    pub source: EndpointSource,
}

impl ObsEndpoint {
    /// Port lu dans l'adresse, s'il y en a un.
    pub fn port(&self) -> Option<u16> {
        self.url.rsplit(':').next().and_then(|tail| tail.trim_end_matches('/').parse().ok())
    }
}

#[derive(Deserialize)]
struct RawWebSocketConfig {
    server_enabled: Option<bool>,
    server_port: Option<u16>,
    auth_required: Option<bool>,
    server_password: Option<String>,
}

pub fn discover_endpoint() -> ObsEndpoint {
    if let Ok(url) = std::env::var("OBS_WS_URL") {
        if !url.is_empty() {
            return ObsEndpoint {
                url,
                password: std::env::var("OBS_WS_PASSWORD").ok().filter(|p| !p.is_empty()),
                server_enabled: None,
                source: EndpointSource::Env,
            };
        }
    }

    let path = obs_websocket_config_path();
    if let Ok(text) = std::fs::read_to_string(&path) {
        // Fichier en cours d'écriture ou illisible : on retombe sur les valeurs par défaut.
        if let Ok(raw) = serde_json::from_str::<RawWebSocketConfig>(text.trim_start_matches('\u{feff}')) {
            return ObsEndpoint {
                url: format!("ws://127.0.0.1:{}", raw.server_port.unwrap_or(4455)),
                password: if raw.auth_required == Some(false) { None } else { raw.server_password.filter(|p| !p.is_empty()) },
                server_enabled: raw.server_enabled,
                source: EndpointSource::ObsConfig,
            };
        }
    }
    ObsEndpoint { url: "ws://127.0.0.1:4455".into(), password: None, server_enabled: None, source: EndpointSource::Default }
}
