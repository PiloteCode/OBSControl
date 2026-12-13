// YouTube : connexion OAuth (boucle locale + PKCE) et gestion du direct via l'API Data v3.
// Facultatif : le multistream n'a besoin que d'une clé de stream. Ceci sert au titre, à la description, à la visibilité.
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64URL;
use rand::RngCore;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::store::{Store, YouTubeTokens};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const API: &str = "https://www.googleapis.com/youtube/v3";
const SCOPE: &str = "https://www.googleapis.com/auth/youtube";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct YouTubeBroadcast {
    pub id: String,
    pub title: String,
    pub description: String,
    pub privacy: String,
    pub life_cycle: String,
    pub url: String,
}

pub struct YouTube {
    store: Arc<Store>,
    http: reqwest::Client,
    open_url: Arc<dyn Fn(&str) + Send + Sync>,
}

fn random_token(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut buffer);
    B64URL.encode(buffer)
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl YouTube {
    pub fn new(store: Arc<Store>, open_url: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        YouTube { store, http: reqwest::Client::new(), open_url }
    }

    pub fn connected(&self) -> bool {
        self.store.secrets().youtube_tokens.is_some()
    }

    fn credentials(&self) -> anyhow::Result<(String, String)> {
        let client_id = self.store.settings().youtube_client_id;
        let secret = self.store.secrets().youtube_secret.unwrap_or_default();
        if client_id.is_empty() || secret.is_empty() {
            anyhow::bail!("Renseigne le Client ID et le secret Google dans les réglages de l'application.");
        }
        Ok((client_id, secret))
    }

    /// Ouvre le navigateur, attend le retour sur un port local, puis enregistre les jetons.
    pub async fn connect(&self) -> anyhow::Result<()> {
        let (client_id, secret) = self.credentials()?;
        let verifier = random_token(32);
        let challenge = B64URL.encode(Sha256::digest(verifier.as_bytes()));
        let state = random_token(16);

        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://127.0.0.1:{port}/callback");
        let mut auth = url::Url::parse(AUTH_URL)?;
        auth.query_pairs_mut()
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("response_type", "code")
            .append_pair("scope", SCOPE)
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent")
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        (self.open_url)(auth.as_str());

        let code = tokio::time::timeout(LOGIN_TIMEOUT, async {
            loop {
                let (mut socket, _) = listener.accept().await?;
                let mut buffer = vec![0u8; 8192];
                let read = socket.read(&mut buffer).await.unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..read]).to_string();
                let target = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let url = url::Url::parse(&format!("http://127.0.0.1{target}"))?;
                if url.path() != "/callback" {
                    let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                    continue;
                }
                let param = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
                let (title, outcome) = if param("state").as_deref() != Some(state.as_str()) {
                    ("Connexion refusée", Err(anyhow::anyhow!("Réponse de Google invalide (state).")))
                } else if let Some(code) = param("code").filter(|_| param("error").is_none()) {
                    ("Compte YouTube connecté", Ok(code))
                } else {
                    let reason = param("error").unwrap_or_else(|| "code absent".into());
                    ("Connexion annulée", Err(anyhow::anyhow!("Connexion YouTube refusée : {reason}")))
                };
                let page = format!(
                    "<!doctype html><meta charset=\"utf-8\"><title>OBSControl</title><body style=\"font-family:sans-serif;background:#09090b;color:#fafafa;padding:48px\"><h2>{title}</h2><p>Tu peux fermer cette page.</p></body>"
                );
                let _ = socket
                    .write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len()).as_bytes())
                    .await;
                return outcome;
            }
        })
        .await
        .map_err(|_| anyhow::anyhow!("Connexion YouTube expirée."))??;

        let token = self
            .token_request(&[
                ("client_id", client_id.as_str()),
                ("client_secret", secret.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
                ("grant_type", "authorization_code"),
                ("redirect_uri", redirect_uri.as_str()),
            ])
            .await?;
        let refresh = token["refresh_token"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Google n'a pas fourni de jeton de renouvellement. Réessaie."))?
            .to_string();
        self.save_tokens(&token, refresh)?;
        Ok(())
    }

    pub fn disconnect(&self) -> anyhow::Result<()> {
        self.store.update_secrets(|secrets| secrets.youtube_tokens = None)
    }

    fn save_tokens(&self, token: &Value, refresh_token: String) -> anyhow::Result<String> {
        let access = token["access_token"].as_str().unwrap_or_default().to_string();
        let tokens = YouTubeTokens {
            access_token: access.clone(),
            refresh_token,
            expires_at: now_ms() + token["expires_in"].as_i64().unwrap_or(3600) * 1000,
        };
        self.store.update_secrets(|secrets| secrets.youtube_tokens = Some(tokens))?;
        Ok(access)
    }

    async fn token_request(&self, values: &[(&str, &str)]) -> anyhow::Result<Value> {
        let response = self.http.post(TOKEN_URL).form(values).send().await?;
        if !response.status().is_success() {
            anyhow::bail!("Google a refusé l'authentification ({}) : reconnecte le compte YouTube.", response.status().as_u16());
        }
        Ok(response.json().await?)
    }

    async fn access_token(&self) -> anyhow::Result<String> {
        let tokens = self
            .store
            .secrets()
            .youtube_tokens
            .ok_or_else(|| anyhow::anyhow!("Compte YouTube non connecté : connecte-le dans les réglages de l'application."))?;
        if tokens.expires_at - now_ms() > 60_000 {
            return Ok(tokens.access_token);
        }
        let (client_id, secret) = self.credentials()?;
        let token = self
            .token_request(&[
                ("client_id", client_id.as_str()),
                ("client_secret", secret.as_str()),
                ("grant_type", "refresh_token"),
                ("refresh_token", tokens.refresh_token.as_str()),
            ])
            .await?;
        let refresh = token["refresh_token"].as_str().map(String::from).unwrap_or(tokens.refresh_token);
        self.save_tokens(&token, refresh)
    }

    async fn api(&self, method: reqwest::Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> anyhow::Result<Value> {
        let mut request = self.http.request(method, format!("{API}{path}")).query(query).bearer_auth(self.access_token().await?);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await?;
        let status = response.status();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        if !status.is_success() {
            let detail = body["error"]["message"].as_str().map(String::from).unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
            anyhow::bail!("YouTube : {detail}");
        }
        Ok(body)
    }

    /// Le direct en cours ; à défaut, le prochain programmé ou le direct permanent.
    pub async fn get_broadcast(&self) -> anyhow::Result<Option<YouTubeBroadcast>> {
        let list = |extra: Vec<(&'static str, &'static str)>| {
            let mut query = vec![("part", "id,snippet,status"), ("maxResults", "10")];
            query.extend(extra);
            query
        };
        let active = self
            .api(reqwest::Method::GET, "/liveBroadcasts", &list(vec![("broadcastStatus", "active"), ("broadcastType", "all")]), None)
            .await?;
        let mut item = active["items"].as_array().and_then(|items| items.first()).cloned();
        if item.is_none() {
            let mine =
                self.api(reqwest::Method::GET, "/liveBroadcasts", &list(vec![("mine", "true"), ("broadcastType", "all")]), None).await?;
            let items = mine["items"].as_array().cloned().unwrap_or_default();
            item = items
                .iter()
                .find(|entry| matches!(entry["status"]["lifeCycleStatus"].as_str(), Some("ready" | "testing" | "created")))
                .or(items.first())
                .cloned();
        }
        Ok(item.map(|item| {
            let id = item["id"].as_str().unwrap_or_default().to_string();
            YouTubeBroadcast {
                url: format!("https://www.youtube.com/watch?v={id}"),
                id,
                title: item["snippet"]["title"].as_str().unwrap_or_default().into(),
                description: item["snippet"]["description"].as_str().unwrap_or_default().into(),
                privacy: item["status"]["privacyStatus"].as_str().unwrap_or_default().into(),
                life_cycle: item["status"]["lifeCycleStatus"].as_str().unwrap_or_default().into(),
            }
        }))
    }

    /// Passe par videos.update, seule méthode valable aussi pour le direct permanent.
    pub async fn update_broadcast(
        &self,
        title: Option<String>,
        description: Option<String>,
        privacy: Option<String>,
    ) -> anyhow::Result<YouTubeBroadcast> {
        let broadcast =
            self.get_broadcast().await?.ok_or_else(|| anyhow::anyhow!("Aucun direct YouTube trouvé : crée-en un dans YouTube Studio."))?;
        let videos = self.api(reqwest::Method::GET, "/videos", &[("part", "snippet"), ("id", broadcast.id.as_str())], None).await?;
        let video = videos["items"]
            .as_array()
            .and_then(|items| items.first())
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Vidéo du direct introuvable."))?;
        let snippet = &video["snippet"];
        let mut parts = vec!["snippet"];
        let mut body = json!({
            "id": broadcast.id,
            "snippet": {
                "title": title.unwrap_or_else(|| snippet["title"].as_str().unwrap_or_default().into()),
                "description": description.unwrap_or_else(|| snippet["description"].as_str().unwrap_or_default().into()),
                "categoryId": snippet["categoryId"],
                "tags": snippet["tags"],
            }
        });
        if let Some(privacy) = privacy {
            parts.push("status");
            body["status"] = json!({ "privacyStatus": privacy });
        }
        let part = parts.join(",");
        self.api(reqwest::Method::PUT, "/videos", &[("part", part.as_str())], Some(body)).await?;
        Ok(self.get_broadcast().await?.unwrap_or(broadcast))
    }

    /// Clé et serveur du flux YouTube par défaut.
    pub async fn get_stream_key(&self) -> anyhow::Result<(String, String)> {
        let streams =
            self.api(reqwest::Method::GET, "/liveStreams", &[("part", "cdn"), ("mine", "true"), ("maxResults", "5")], None).await?;
        let info = streams["items"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| &item["cdn"]["ingestionInfo"])
            .find(|info| info["streamName"].as_str().is_some_and(|name| !name.is_empty()))
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Aucun flux trouvé sur ce compte YouTube : crée-en un dans YouTube Studio."))?;
        let server = info["rtmpsIngestionAddress"]
            .as_str()
            .or(info["ingestionAddress"].as_str())
            .unwrap_or("rtmps://a.rtmps.youtube.com:443/live2")
            .to_string();
        Ok((server, info["streamName"].as_str().unwrap_or_default().to_string()))
    }
}
