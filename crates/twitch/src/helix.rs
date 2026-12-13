// Client de l'API Twitch Helix : renouvelle les jetons et gère les limites de débit.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt, Shared};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::auth::{
    AccountStore, ClientIdFn, DEFAULT_HELIX_BASE, TwitchAccount, TwitchAuth, TwitchAuthError, TwitchRole, error_chain, now_ms,
};

/// Renouvelle un jeton une minute avant son expiration.
const REFRESH_MARGIN_MS: i64 = 60_000;

/// Limite du nombre de pages lues, soit 20 000 spectateurs : largement assez pour repérer une liste.
const MAX_CHATTER_PAGES: usize = 20;

/// Erreur d'un appel Helix. `status` est le code HTTP, ou 0 quand Twitch n'a pas donné de réponse exploitable.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct HelixError {
    pub message: String,
    pub status: u16,
}

impl HelixError {
    pub fn new(message: impl Into<String>, status: u16) -> Self {
        Self { message: message.into(), status }
    }
}

/// Jeton impossible à renouveler : le compte doit être reconnecté.
impl From<TwitchAuthError> for HelixError {
    fn from(error: TwitchAuthError) -> Self {
        Self::new(error.message, 401)
    }
}

fn transport_error(error: reqwest::Error) -> HelixError {
    HelixError::new(error_chain(&error), 0)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelInfo {
    pub title: String,
    pub game: String,
    pub game_id: String,
    pub tags: Vec<String>,
    pub language: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub live: bool,
    pub viewers: u64,
    pub started_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwitchUser {
    pub id: String,
    pub login: String,
    pub display_name: String,
    pub avatar_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Chatter {
    pub login: String,
    pub display_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub edit_url: String,
}

/// Catégorie (jeu) de Twitch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Category {
    pub id: String,
    pub name: String,
}

/// Réponse Helix habituelle : `{ data: [...], pagination: { cursor } }`.
#[derive(Deserialize)]
struct Page<T> {
    #[serde(default = "Vec::new")]
    data: Vec<T>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

impl<T> Default for Page<T> {
    fn default() -> Self {
        Self { data: Vec::new(), pagination: None }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Pagination {
    cursor: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct UserEntry {
    id: String,
    login: String,
    display_name: String,
    profile_image_url: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChatterEntry {
    user_login: String,
    user_name: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChannelEntry {
    title: String,
    game_name: String,
    game_id: String,
    tags: Option<Vec<String>>,
    broadcaster_language: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StreamEntry {
    viewer_count: u64,
    started_at: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StreamKeyEntry {
    stream_key: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SentMessage {
    is_sent: bool,
    drop_reason: Option<DropReason>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DropReason {
    message: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ClipEntry {
    id: String,
    edit_url: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FollowerEntry {
    followed_at: Option<String>,
}

type PendingRefresh = Shared<BoxFuture<'static, Result<TwitchAccount, TwitchAuthError>>>;
type Refreshing = Arc<Mutex<HashMap<TwitchRole, PendingRefresh>>>;

pub struct Helix {
    client_id: ClientIdFn,
    auth: Arc<TwitchAuth>,
    accounts: Arc<dyn AccountStore>,
    base_url: String,
    http: reqwest::Client,
    /// Renouvellement en cours, par rôle.
    refreshing: Refreshing,
}

impl Helix {
    pub fn new(client_id: ClientIdFn, auth: Arc<TwitchAuth>, accounts: Arc<dyn AccountStore>, base_url: Option<String>) -> Self {
        let http = auth.http.clone();
        Self {
            client_id,
            auth,
            accounts,
            base_url: base_url.unwrap_or_else(|| DEFAULT_HELIX_BASE.to_owned()),
            http,
            refreshing: Refreshing::default(),
        }
    }

    pub fn account(&self, role: TwitchRole) -> Option<TwitchAccount> {
        self.accounts.get(role)
    }

    /// Compte qui écrit dans le chat : le bot s'il existe, sinon le streamer.
    pub fn chat_role(&self) -> TwitchRole {
        if self.accounts.get(TwitchRole::Bot).is_some() { TwitchRole::Bot } else { TwitchRole::Broadcaster }
    }

    pub fn require_account(&self, role: TwitchRole) -> Result<TwitchAccount, HelixError> {
        self.accounts.get(role).ok_or_else(|| {
            let message = match role {
                TwitchRole::Broadcaster => "Aucun compte Twitch connecté : connecte ta chaîne dans l'application OBSControl.",
                TwitchRole::Bot => "Aucun compte bot connecté.",
            };
            HelixError::new(message, 401)
        })
    }

    /// Rend un jeton valide, en le renouvelant si besoin. Sert aussi à l'authentification EventSub.
    pub async fn fresh_token(&self, role: TwitchRole, force: bool) -> Result<String, HelixError> {
        let account = self.require_account(role)?;
        if !force && is_fresh(&account) {
            return Ok(account.access_token);
        }

        // Un jeton de rafraîchissement n'est utilisable qu'une fois : les appels simultanés partagent le même renouvellement.
        let pending = {
            let mut refreshing = lock(&self.refreshing);
            match refreshing.entry(role) {
                Entry::Occupied(entry) => entry.get().clone(),
                Entry::Vacant(entry) => {
                    // Relu sous le verrou : un renouvellement a pu se terminer depuis la première lecture.
                    let account = self.require_account(role)?;
                    if !force && is_fresh(&account) {
                        return Ok(account.access_token);
                    }
                    entry.insert(self.spawn_refresh(role, account)).clone()
                }
            }
        };
        Ok(pending.await?.access_token)
    }

    /// Renouvellement dans une tâche à part : il va au bout et le nouveau compte est enregistré même si
    /// l'appel qui l'a lancé est abandonné, car l'ancien jeton de rafraîchissement est alors déjà consommé.
    fn spawn_refresh(&self, role: TwitchRole, account: TwitchAccount) -> PendingRefresh {
        let auth = Arc::clone(&self.auth);
        let accounts = Arc::clone(&self.accounts);
        let refreshing = Arc::clone(&self.refreshing);
        let task = tokio::spawn(async move {
            let _done = RefreshDone { refreshing, role };
            let updated = auth.refresh(&account).await?;
            accounts.set(role, Some(updated.clone()));
            Ok::<_, TwitchAuthError>(updated)
        });
        async move { task.await.unwrap_or_else(|error| Err(TwitchAuthError::new(error.to_string()))) }.boxed().shared()
    }

    /// Appel Helix authentifié. Une valeur de requête vide est omise ; une même clé peut revenir plusieurs fois.
    /// Une réponse sans contenu (204 ou corps vide) donne `Value::Null`.
    pub async fn request(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        role: TwitchRole,
    ) -> Result<Value, HelixError> {
        let mut url = Url::parse(&format!("{}{path}", self.base_url))
            .map_err(|error| HelixError::new(format!("Twitch {method} {path} : {error}"), 0))?;
        let pairs: Vec<&(&str, &str)> = query.iter().filter(|(_, value)| !value.is_empty()).collect();
        if !pairs.is_empty() {
            let mut serializer = url.query_pairs_mut();
            for (name, value) in pairs {
                serializer.append_pair(name, value);
            }
        }
        let body = body.filter(|body| !body.is_null());

        let send = |token: String| {
            let mut request = self.http.request(method.clone(), url.clone()).bearer_auth(token).header("client-id", (self.client_id)());
            if let Some(body) = &body {
                request = request.json(body);
            }
            request.send()
        };

        let mut response = send(self.fresh_token(role, false).await?).await.map_err(transport_error)?;
        if response.status() == StatusCode::UNAUTHORIZED {
            response = send(self.fresh_token(role, true).await?).await.map_err(transport_error)?;
        }
        if response.status() == StatusCode::TOO_MANY_REQUESTS {
            let reset = response.headers().get("ratelimit-reset").and_then(|value| value.to_str().ok());
            tokio::time::sleep(rate_limit_wait(reset, now_ms())).await;
            response = send(self.fresh_token(role, false).await?).await.map_err(transport_error)?;
        }

        let status = response.status();
        if !status.is_success() {
            // Corps vide ou non JSON : le code HTTP sert de message.
            let message = match response.json::<Value>().await {
                Ok(Value::Object(body)) => match body.get("message") {
                    Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
                    _ => None,
                },
                _ => None,
            };
            let message = message.unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            return Err(HelixError::new(format!("Twitch {method} {path} : {message}"), status.as_u16()));
        }
        if status == StatusCode::NO_CONTENT {
            return Ok(Value::Null);
        }
        let text = response.text().await.map_err(transport_error)?;
        if text.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|error| HelixError::new(format!("Twitch {method} {path} : {error}"), 0))
    }

    /// Appel dont la réponse a la forme `{ data: [...] }` ; une réponse vide donne une page vide.
    async fn page<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
        role: TwitchRole,
    ) -> Result<Page<T>, HelixError> {
        let value = self.request(method.clone(), path, query, body, role).await?;
        if value.is_null() {
            return Ok(Page::default());
        }
        serde_json::from_value(value).map_err(|error| HelixError::new(format!("Twitch {method} {path} : {error}"), 0))
    }

    fn broadcaster_id(&self) -> Result<String, HelixError> {
        Ok(self.require_account(TwitchRole::Broadcaster)?.user_id)
    }

    pub async fn get_user_by_login(&self, login: &str) -> Result<Option<TwitchUser>, HelixError> {
        Ok(self.get_users(&[login]).await?.into_iter().next())
    }

    /// Comptes correspondant à ces pseudos. Les pseudos inconnus sont simplement absents du résultat.
    pub async fn get_users<S: AsRef<str>>(&self, logins: &[S]) -> Result<Vec<TwitchUser>, HelixError> {
        let cleaned: Vec<String> = logins
            .iter()
            .map(|login| {
                let login = login.as_ref();
                login.strip_prefix('@').unwrap_or(login).to_lowercase()
            })
            .filter(|login| !login.is_empty())
            .collect();
        let mut users = Vec::new();
        for chunk in cleaned.chunks(100) {
            let query: Vec<(&str, &str)> = chunk.iter().map(|login| ("login", login.as_str())).collect();
            let page: Page<UserEntry> = self.page(Method::GET, "/users", &query, None, TwitchRole::Broadcaster).await?;
            users.extend(page.data.into_iter().map(|user| TwitchUser {
                id: user.id,
                login: user.login,
                display_name: user.display_name,
                avatar_url: user.profile_image_url,
            }));
        }
        Ok(users)
    }

    /// Vrai si le compte a accordé cette autorisation. Une connexion plus ancienne peut ne pas l'avoir.
    pub fn has_scope(&self, role: TwitchRole, scope: &str) -> bool {
        self.accounts.get(role).is_some_and(|account| account.scopes.iter().any(|granted| granted == scope))
    }

    /// Spectateurs connectés au chat. Exige l'autorisation moderator:read:chatters.
    pub async fn get_chatters(&self) -> Result<Vec<Chatter>, HelixError> {
        let id = self.broadcaster_id()?;
        let mut chatters = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_CHATTER_PAGES {
            let query = [
                ("broadcaster_id", id.as_str()),
                ("moderator_id", id.as_str()),
                ("first", "1000"),
                ("after", after.as_deref().unwrap_or_default()),
            ];
            let page: Page<ChatterEntry> = self.page(Method::GET, "/chat/chatters", &query, None, TwitchRole::Broadcaster).await?;
            chatters.extend(page.data.into_iter().map(|chatter| Chatter { login: chatter.user_login, display_name: chatter.user_name }));
            after = page.pagination.and_then(|pagination| pagination.cursor).filter(|cursor| !cursor.is_empty());
            if after.is_none() {
                break;
            }
        }
        Ok(chatters)
    }

    pub async fn get_channel(&self) -> Result<ChannelInfo, HelixError> {
        let id = self.broadcaster_id()?;
        let page: Page<ChannelEntry> =
            self.page(Method::GET, "/channels", &[("broadcaster_id", id.as_str())], None, TwitchRole::Broadcaster).await?;
        let channel = page.data.into_iter().next().ok_or_else(|| HelixError::new("Chaîne introuvable.", 404))?;
        Ok(ChannelInfo {
            title: channel.title,
            game: channel.game_name,
            game_id: channel.game_id,
            tags: channel.tags.unwrap_or_default(),
            language: channel.broadcaster_language,
        })
    }

    /// Seuls les champs fournis sont modifiés.
    pub async fn update_channel(&self, title: Option<&str>, game_id: Option<&str>, tags: Option<&[String]>) -> Result<(), HelixError> {
        let id = self.broadcaster_id()?;
        let mut body = Map::new();
        if let Some(title) = title {
            body.insert("title".into(), title.into());
        }
        if let Some(game_id) = game_id {
            body.insert("game_id".into(), game_id.into());
        }
        if let Some(tags) = tags {
            body.insert("tags".into(), tags.into());
        }
        self.request(Method::PATCH, "/channels", &[("broadcaster_id", id.as_str())], Some(Value::Object(body)), TwitchRole::Broadcaster)
            .await?;
        Ok(())
    }

    pub async fn get_stream(&self) -> Result<StreamInfo, HelixError> {
        let id = self.broadcaster_id()?;
        let page: Page<StreamEntry> =
            self.page(Method::GET, "/streams", &[("user_id", id.as_str())], None, TwitchRole::Broadcaster).await?;
        Ok(match page.data.into_iter().next() {
            Some(stream) => StreamInfo { live: true, viewers: stream.viewer_count, started_at: Some(stream.started_at) },
            None => StreamInfo { live: false, viewers: 0, started_at: None },
        })
    }

    /// Catégorie portant exactement ce nom, sinon la première proposée par Twitch.
    pub async fn find_category(&self, name: &str) -> Result<Option<Category>, HelixError> {
        let page: Page<Category> =
            self.page(Method::GET, "/search/categories", &[("query", name), ("first", "20")], None, TwitchRole::Broadcaster).await?;
        let wanted = name.trim().to_lowercase();
        let mut categories = page.data;
        if categories.is_empty() {
            return Ok(None);
        }
        let index = categories.iter().position(|category| category.name.to_lowercase() == wanted).unwrap_or(0);
        Ok(Some(categories.swap_remove(index)))
    }

    pub async fn get_stream_key(&self) -> Result<String, HelixError> {
        let id = self.broadcaster_id()?;
        let page: Page<StreamKeyEntry> =
            self.page(Method::GET, "/streams/key", &[("broadcaster_id", id.as_str())], None, TwitchRole::Broadcaster).await?;
        page.data
            .into_iter()
            .next()
            .map(|entry| entry.stream_key)
            .filter(|key| !key.is_empty())
            .ok_or_else(|| HelixError::new("Twitch n'a pas renvoyé de clé de stream.", 404))
    }

    pub async fn send_chat_message(&self, message: &str, reply_to: Option<&str>) -> Result<(), HelixError> {
        let role = self.chat_role();
        let broadcaster_id = self.broadcaster_id()?;
        let sender_id = self.require_account(role)?.user_id;
        let mut body = json!({ "broadcaster_id": broadcaster_id, "sender_id": sender_id, "message": message });
        if let Some(parent) = reply_to.filter(|parent| !parent.is_empty()) {
            body["reply_parent_message_id"] = parent.into();
        }
        let page: Page<SentMessage> = self.page(Method::POST, "/chat/messages", &[], Some(body), role).await?;
        if let Some(result) = page.data.into_iter().next()
            && !result.is_sent
        {
            let reason = result.drop_reason.and_then(|reason| reason.message);
            return Err(HelixError::new(format!("Message non envoyé : {}", reason.as_deref().unwrap_or("raison inconnue")), 400));
        }
        Ok(())
    }

    pub async fn delete_message(&self, message_id: &str) -> Result<(), HelixError> {
        let role = self.chat_role();
        let broadcaster_id = self.broadcaster_id()?;
        let moderator_id = self.require_account(role)?.user_id;
        let query = [("broadcaster_id", broadcaster_id.as_str()), ("moderator_id", moderator_id.as_str()), ("message_id", message_id)];
        self.request(Method::DELETE, "/moderation/chat", &query, None, role).await?;
        Ok(())
    }

    pub async fn timeout_user(&self, user_id: &str, seconds: u64, reason: &str) -> Result<(), HelixError> {
        let role = self.chat_role();
        let broadcaster_id = self.broadcaster_id()?;
        let moderator_id = self.require_account(role)?.user_id;
        let query = [("broadcaster_id", broadcaster_id.as_str()), ("moderator_id", moderator_id.as_str())];
        let body = json!({ "data": { "user_id": user_id, "duration": seconds, "reason": truncate_utf16(reason, 500) } });
        self.request(Method::POST, "/moderation/bans", &query, Some(body), role).await?;
        Ok(())
    }

    pub async fn create_clip(&self) -> Result<Clip, HelixError> {
        let id = self.broadcaster_id()?;
        let page: Page<ClipEntry> =
            self.page(Method::POST, "/clips", &[("broadcaster_id", id.as_str())], None, TwitchRole::Broadcaster).await?;
        page.data
            .into_iter()
            .next()
            .map(|clip| Clip { id: clip.id, edit_url: clip.edit_url })
            .ok_or_else(|| HelixError::new("Twitch n'a pas créé le clip.", 500))
    }

    pub async fn create_marker(&self, description: Option<&str>) -> Result<(), HelixError> {
        let mut body = json!({ "user_id": self.broadcaster_id()? });
        if let Some(description) = description.filter(|description| !description.is_empty()) {
            body["description"] = truncate_utf16(description, 140).into();
        }
        self.request(Method::POST, "/streams/markers", &[], Some(body), TwitchRole::Broadcaster).await?;
        Ok(())
    }

    pub async fn shoutout(&self, to_user_id: &str) -> Result<(), HelixError> {
        let id = self.broadcaster_id()?;
        let query = [("from_broadcaster_id", id.as_str()), ("to_broadcaster_id", to_user_id), ("moderator_id", id.as_str())];
        self.request(Method::POST, "/chat/shoutouts", &query, None, TwitchRole::Broadcaster).await?;
        Ok(())
    }

    pub async fn announce(&self, message: &str, color: Option<&str>) -> Result<(), HelixError> {
        let id = self.broadcaster_id()?;
        let query = [("broadcaster_id", id.as_str()), ("moderator_id", id.as_str())];
        let mut body = json!({ "message": truncate_utf16(message, 500) });
        if let Some(color) = color.filter(|color| !color.is_empty()) {
            body["color"] = color.into();
        }
        self.request(Method::POST, "/chat/announcements", &query, Some(body), TwitchRole::Broadcaster).await?;
        Ok(())
    }

    pub async fn start_raid(&self, to_user_id: &str) -> Result<(), HelixError> {
        let id = self.broadcaster_id()?;
        let query = [("from_broadcaster_id", id.as_str()), ("to_broadcaster_id", to_user_id)];
        self.request(Method::POST, "/raids", &query, None, TwitchRole::Broadcaster).await?;
        Ok(())
    }

    pub async fn start_commercial(&self, length_sec: u64) -> Result<(), HelixError> {
        let body = json!({ "broadcaster_id": self.broadcaster_id()?, "length": length_sec });
        self.request(Method::POST, "/channels/commercial", &[], Some(body), TwitchRole::Broadcaster).await?;
        Ok(())
    }

    /// Date de suivi d'un spectateur, None s'il ne suit pas la chaîne.
    pub async fn get_followed_at(&self, user_id: &str) -> Result<Option<String>, HelixError> {
        let id = self.broadcaster_id()?;
        let query = [("broadcaster_id", id.as_str()), ("user_id", user_id)];
        let page: Page<FollowerEntry> = self.page(Method::GET, "/channels/followers", &query, None, TwitchRole::Broadcaster).await?;
        Ok(page.data.into_iter().next().and_then(|follower| follower.followed_at))
    }

    pub async fn subscribe_eventsub(
        &self,
        role: TwitchRole,
        kind: &str,
        version: &str,
        condition: &[(&str, &str)],
        session_id: &str,
    ) -> Result<(), HelixError> {
        let condition: Map<String, Value> = condition.iter().map(|(name, value)| ((*name).to_owned(), Value::from(*value))).collect();
        let body = json!({
            "type": kind,
            "version": version,
            "condition": condition,
            "transport": { "method": "websocket", "session_id": session_id },
        });
        self.request(Method::POST, "/eventsub/subscriptions", &[], Some(body), role).await?;
        Ok(())
    }
}

/// Retire le renouvellement terminé, même en cas de panique : le suivant repart du compte enregistré.
struct RefreshDone {
    refreshing: Refreshing,
    role: TwitchRole,
}

impl Drop for RefreshDone {
    fn drop(&mut self) {
        lock(&self.refreshing).remove(&self.role);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_fresh(account: &TwitchAccount) -> bool {
    account.expires_at.saturating_sub(now_ms()) > REFRESH_MARGIN_MS
}

/// Attente avant de réessayer après un 429 : jusqu'à `ratelimit-reset` (secondes Unix), entre 250 ms et 10 s,
/// ou 1 s sans valeur exploitable.
fn rate_limit_wait(reset: Option<&str>, now_ms: i64) -> Duration {
    let reset_ms = reset.and_then(|value| value.trim().parse::<f64>().ok()).map(|seconds| seconds * 1000.0);
    match reset_ms {
        Some(reset_ms) if reset_ms.is_finite() && reset_ms > 0.0 => {
            Duration::from_millis((reset_ms - now_ms as f64).clamp(250.0, 10_000.0) as u64)
        }
        _ => Duration::from_secs(1),
    }
}

/// Coupe un texte à `max` unités UTF-16, comme `slice(0, max)` en JavaScript, sans couper de caractère.
fn truncate_utf16(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        units += character.len_utf16();
        if units > max {
            return &text[..index];
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_wait_is_bounded() {
        let now = 1_700_000_000_000;
        assert_eq!(rate_limit_wait(None, now), Duration::from_secs(1));
        assert_eq!(rate_limit_wait(Some("abc"), now), Duration::from_secs(1));
        assert_eq!(rate_limit_wait(Some("0"), now), Duration::from_secs(1));
        assert_eq!(rate_limit_wait(Some("1699999990"), now), Duration::from_millis(250));
        assert_eq!(rate_limit_wait(Some(" 1700000002 "), now), Duration::from_secs(2));
        assert_eq!(rate_limit_wait(Some("1700000100"), now), Duration::from_secs(10));
    }

    #[test]
    fn truncation_counts_like_javascript() {
        assert_eq!(truncate_utf16("abcdef", 3), "abc");
        assert_eq!(truncate_utf16("é😀x", 3), "é😀");
        assert_eq!(truncate_utf16("é😀x", 2), "é");
        assert_eq!(truncate_utf16("court", 500), "court");
    }
}
