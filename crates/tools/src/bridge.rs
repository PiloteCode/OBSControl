// Pont vers l'application : c'est ainsi que les outils atteignent Twitch, le bot et YouTube.
// Le serveur MCP passe par HTTP (port et jeton publiés dans %APPDATA%\OBSControl\local-api.json) ;
// le chat de l'application appelle directement ses propres méthodes.
use futures_util::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};

use obscontrol_obs::paths::local_api_info_path;

pub trait AppBridge: Send + Sync {
    fn call<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, anyhow::Result<Value>>;
}

pub const APP_NOT_RUNNING: &str = "L'application OBSControl n'est pas lancée. Les fonctions Twitch, bot et YouTube passent par elle : demande à l'utilisateur de l'ouvrir.";

#[derive(Deserialize)]
pub struct LocalApiInfo {
    pub port: u16,
    pub token: String,
}

pub struct HttpBridge {
    http: reqwest::Client,
}

impl Default for HttpBridge {
    fn default() -> Self {
        HttpBridge { http: reqwest::Client::builder().no_proxy().build().expect("client HTTP") }
    }
}

impl AppBridge for HttpBridge {
    fn call<'a>(&'a self, method: &'a str, params: Value) -> BoxFuture<'a, anyhow::Result<Value>> {
        Box::pin(async move {
            let text = std::fs::read_to_string(local_api_info_path()).map_err(|_| anyhow::anyhow!(APP_NOT_RUNNING))?;
            let info: LocalApiInfo = serde_json::from_str(&text).map_err(|_| anyhow::anyhow!(APP_NOT_RUNNING))?;
            let response = self
                .http
                .post(format!("http://127.0.0.1:{}/rpc", info.port))
                .bearer_auth(&info.token)
                .json(&json!({ "method": method, "params": params }))
                .send()
                .await
                .map_err(|_| anyhow::anyhow!(APP_NOT_RUNNING))?;
            let status = response.status();
            let body: Value = response.json().await.unwrap_or(Value::Null);
            if let Some(error) = body.get("error").and_then(Value::as_str) {
                anyhow::bail!("{error}");
            }
            if !status.is_success() {
                anyhow::bail!("Erreur {} de l'application OBSControl.", status.as_u16());
            }
            Ok(body.get("result").cloned().unwrap_or(Value::Null))
        })
    }
}
