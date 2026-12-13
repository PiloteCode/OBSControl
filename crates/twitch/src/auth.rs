// Connexion Twitch par code d'appareil (Device Code Flow) : aucun secret ni serveur de redirection.
// L'utilisateur crée une application « publique » sur dev.twitch.tv et n'a besoin que de son Client ID.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use tokio::time::Instant;

/// Compte du streamer : gestion de la chaîne et événements.
pub const BROADCASTER_SCOPES: &[&str] = &[
    "channel:manage:broadcast",
    "channel:read:subscriptions",
    "channel:read:redemptions",
    "channel:read:stream_key",
    "channel:edit:commercial",
    "channel:manage:raids",
    "clips:edit",
    "bits:read",
    "moderator:read:followers",
    "moderator:read:chatters",
    "moderator:manage:shoutouts",
    "moderator:manage:announcements",
    "moderator:manage:banned_users",
    "moderator:manage:chat_messages",
    "user:read:chat",
    "user:write:chat",
];

/// Compte du bot, s'il est distinct : discuter et modérer.
pub const BOT_SCOPES: &[&str] = &["user:read:chat", "user:write:chat", "moderator:manage:banned_users", "moderator:manage:chat_messages"];

const DEFAULT_ID_BASE: &str = "https://id.twitch.tv/oauth2";
pub(crate) const DEFAULT_HELIX_BASE: &str = "https://api.twitch.tv/helix";

/// Client ID de l'application, relu à chaque appel : il peut changer dans les réglages.
pub type ClientIdFn = Arc<dyn Fn() -> String + Send + Sync>;

/// Compte connecté. Le JSON (camelCase) est celui déjà enregistré par la version TypeScript.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TwitchAccount {
    pub access_token: String,
    pub refresh_token: String,
    /// Horodatage d'expiration du jeton d'accès, en millisecondes.
    #[serde(deserialize_with = "js_millis")]
    pub expires_at: i64,
    pub scopes: Vec<String>,
    pub user_id: String,
    pub login: String,
    pub display_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TwitchRole {
    Broadcaster,
    Bot,
}

/// Comptes connectés, gardés par l'application.
pub trait AccountStore: Send + Sync {
    fn get(&self, role: TwitchRole) -> Option<TwitchAccount>;
    fn set(&self, role: TwitchRole, account: Option<TwitchAccount>);
}

/// Code à saisir par l'utilisateur sur la page de Twitch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in_sec: u64,
    pub interval_sec: u64,
}

/// Échec de connexion ou de renouvellement ; le message s'adresse à l'utilisateur.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct TwitchAuthError {
    pub message: String,
}

impl TwitchAuthError {
    pub fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl From<reqwest::Error> for TwitchAuthError {
    fn from(error: reqwest::Error) -> Self {
        Self::new(error_chain(&error))
    }
}

#[derive(Deserialize)]
struct DeviceResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    interval: u64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<f64>,
    /// Liste, ou texte séparé par des espaces selon l'appel.
    scope: Option<Value>,
}

#[derive(Deserialize)]
struct Users {
    #[serde(default)]
    data: Vec<User>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct User {
    id: String,
    login: String,
    display_name: String,
}

pub struct TwitchAuth {
    client_id: ClientIdFn,
    id_base: String,
    helix_base: String,
    pub(crate) http: reqwest::Client,
}

impl TwitchAuth {
    /// Les adresses de base sont remplacées par les tests et le faux Twitch.
    pub fn new(client_id: ClientIdFn, id_base_url: Option<String>, helix_base_url: Option<String>) -> Self {
        Self {
            client_id,
            id_base: id_base_url.unwrap_or_else(|| DEFAULT_ID_BASE.to_owned()),
            helix_base: helix_base_url.unwrap_or_else(|| DEFAULT_HELIX_BASE.to_owned()),
            http: http_client(),
        }
    }

    fn require_client_id(&self) -> Result<String, TwitchAuthError> {
        let id = (self.client_id)();
        if id.is_empty() {
            return Err(TwitchAuthError::new("Client ID Twitch manquant : renseigne-le dans les réglages de l'application."));
        }
        Ok(id)
    }

    pub async fn start_device_flow(&self, scopes: &[&str]) -> Result<DeviceCode, TwitchAuthError> {
        let client_id = self.require_client_id()?;
        let response = self
            .http
            .post(format!("{}/device", self.id_base))
            .form(&[("client_id", client_id), ("scopes", scopes.join(" "))])
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(TwitchAuthError::new(format!("Twitch a refusé la demande de connexion : {}", read_error(response).await)));
        }
        let body: DeviceResponse = response.json().await?;
        Ok(DeviceCode {
            device_code: body.device_code,
            user_code: body.user_code,
            verification_uri: body.verification_uri,
            expires_in_sec: body.expires_in,
            interval_sec: body.interval,
        })
    }

    /// Attend que l'utilisateur valide le code, puis rend le compte connecté.
    /// Pour annuler, il suffit d'abandonner la tâche qui attend.
    pub async fn wait_for_device_authorization(&self, code: &DeviceCode, scopes: &[&str]) -> Result<TwitchAccount, TwitchAuthError> {
        let client_id = self.require_client_id()?;
        let deadline = Instant::now().checked_add(Duration::from_secs(code.expires_in_sec));
        let mut delay = Duration::from_secs(code.interval_sec.max(1));
        let scope_list = scopes.join(" ");

        while deadline.is_none_or(|deadline| Instant::now() < deadline) {
            tokio::time::sleep(delay).await;
            let response = self
                .http
                .post(format!("{}/token", self.id_base))
                .form(&[
                    ("client_id", client_id.as_str()),
                    ("scopes", scope_list.as_str()),
                    ("device_code", code.device_code.as_str()),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ])
                .send()
                .await?;
            if response.status().is_success() {
                let token: TokenResponse = response.json().await?;
                return self.to_account(token, scopes).await;
            }

            let message = read_error(response).await;
            match message.as_str() {
                "authorization_pending" => {}
                "slow_down" => delay = delay.saturating_add(Duration::from_secs(5)),
                _ => return Err(TwitchAuthError::new(format!("Connexion Twitch refusée : {message}"))),
            }
        }
        Err(TwitchAuthError::new("Le code de connexion Twitch a expiré. Recommence."))
    }

    pub async fn refresh(&self, account: &TwitchAccount) -> Result<TwitchAccount, TwitchAuthError> {
        let client_id = self.require_client_id()?;
        let response = self
            .http
            .post(format!("{}/token", self.id_base))
            .form(&[("client_id", client_id.as_str()), ("grant_type", "refresh_token"), ("refresh_token", account.refresh_token.as_str())])
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(TwitchAuthError::new(format!(
                "La session Twitch de {} a expiré : reconnecte ce compte ({}).",
                account.login,
                read_error(response).await
            )));
        }
        let body: TokenResponse = response.json().await?;
        Ok(TwitchAccount {
            access_token: body.access_token,
            refresh_token: body.refresh_token.unwrap_or_else(|| account.refresh_token.clone()),
            expires_at: expiry(body.expires_in),
            scopes: normalize_scopes(body.scope.as_ref()).unwrap_or_else(|| account.scopes.clone()),
            ..account.clone()
        })
    }

    async fn to_account(&self, token: TokenResponse, requested_scopes: &[&str]) -> Result<TwitchAccount, TwitchAuthError> {
        let response = self
            .http
            .get(format!("{}/users", self.helix_base))
            .bearer_auth(&token.access_token)
            .header("client-id", self.require_client_id()?)
            .send()
            .await?;
        if !response.status().is_success() {
            return Err(TwitchAuthError::new(format!("Impossible de lire le compte Twitch : {}", read_error(response).await)));
        }
        let users: Users = response.json().await?;
        let Some(user) = users.data.into_iter().next() else {
            return Err(TwitchAuthError::new("Compte Twitch introuvable."));
        };
        Ok(TwitchAccount {
            expires_at: expiry(token.expires_in),
            scopes: normalize_scopes(token.scope.as_ref())
                .unwrap_or_else(|| requested_scopes.iter().map(|scope| scope.to_string()).collect()),
            access_token: token.access_token,
            refresh_token: token.refresh_token.unwrap_or_default(),
            user_id: user.id,
            login: user.login,
            display_name: user.display_name,
        })
    }
}

/// Horodatage actuel en millisecondes, comme `Date.now()`.
pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Client HTTP partagé. Comme le fetch de Node : sans proxy système, sans attente illimitée.
fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_default()
}

/// Message d'une erreur suivi de ses causes.
pub(crate) fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

/// Message d'erreur renvoyé par Twitch (`message`, sinon `error`), ou le code HTTP.
async fn read_error(response: reqwest::Response) -> String {
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    ["message", "error"]
        .iter()
        .find_map(|key| match body.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(other) => Some(other.to_string()),
        })
        .unwrap_or_else(|| format!("HTTP {status}"))
}

fn normalize_scopes(scope: Option<&Value>) -> Option<Vec<String>> {
    match scope? {
        Value::Array(items) => Some(items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect()),
        Value::String(text) => Some(text.split(' ').filter(|part| !part.is_empty()).map(str::to_owned).collect()),
        _ => None,
    }
}

/// Expiration d'un jeton valable `expires_in` secondes.
fn expiry(expires_in: Option<f64>) -> i64 {
    now_ms().saturating_add((expires_in.unwrap_or(0.0) * 1000.0) as i64)
}

/// Nombre JavaScript : entier, décimal, ou null là où la version TypeScript avait enregistré NaN.
fn js_millis<'de, D: Deserializer<'de>>(deserializer: D) -> Result<i64, D::Error> {
    Ok(Option::<f64>::deserialize(deserializer)?.map_or(0, |millis| millis as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_json_matches_saved_format() {
        let saved = r#"{"accessToken":"a","refreshToken":"r","expiresAt":1731000000000,"scopes":["user:read:chat"],"userId":"1","login":"moi","displayName":"Moi"}"#;
        let account: TwitchAccount = serde_json::from_str(saved).unwrap();
        assert_eq!(account.expires_at, 1_731_000_000_000);
        assert_eq!(serde_json::to_string(&account).unwrap(), saved);

        // Valeurs que JavaScript a pu écrire : décimal, ou null pour NaN.
        let decimal: TwitchAccount = serde_json::from_str(r#"{"expiresAt":1731000000000.5}"#).unwrap();
        assert_eq!(decimal.expires_at, 1_731_000_000_000);
        let null: TwitchAccount = serde_json::from_str(r#"{"expiresAt":null}"#).unwrap();
        assert_eq!(null.expires_at, 0);

        assert_eq!(serde_json::to_string(&TwitchRole::Broadcaster).unwrap(), r#""broadcaster""#);
        assert_eq!(serde_json::from_str::<TwitchRole>(r#""bot""#).unwrap(), TwitchRole::Bot);
    }

    #[test]
    fn device_code_is_camel_case() {
        let code = DeviceCode {
            device_code: "dc".into(),
            user_code: "ABCD".into(),
            verification_uri: "https://www.twitch.tv/activate".into(),
            expires_in_sec: 1800,
            interval_sec: 5,
        };
        assert_eq!(
            serde_json::to_value(&code).unwrap(),
            serde_json::json!({
                "deviceCode": "dc",
                "userCode": "ABCD",
                "verificationUri": "https://www.twitch.tv/activate",
                "expiresInSec": 1800,
                "intervalSec": 5,
            })
        );
    }

    #[test]
    fn scopes_accept_list_or_text() {
        let list = serde_json::json!(["a", "b"]);
        let text = serde_json::json!("a  b");
        assert_eq!(normalize_scopes(Some(&list)), Some(vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(normalize_scopes(Some(&text)), Some(vec!["a".to_owned(), "b".to_owned()]));
        assert_eq!(normalize_scopes(Some(&Value::Null)), None);
        assert_eq!(normalize_scopes(None), None);
    }
}
