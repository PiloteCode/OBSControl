// Client de l'API Claude (Messages), en HTTP : Rust n'a pas de SDK officiel.
// Flux SSE reconstitué bloc par bloc ; les blocs reçus (réflexion comprise) sont renvoyés tels quels.
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Map, Value, json};

pub const API_URL: &str = "https://api.anthropic.com/v1/messages";

/// Adresse de l'API. Les tests pilotés (OBSCONTROL_E2E) peuvent la remplacer par un faux serveur local.
fn api_url() -> String {
    if std::env::var_os("OBSCONTROL_E2E").is_some() {
        if let Ok(base) = std::env::var("OBSCONTROL_ANTHROPIC_URL") {
            return format!("{}/v1/messages", base.trim_end_matches('/'));
        }
    }
    API_URL.to_string()
}
pub const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Modèles qui acceptent le repli automatique côté serveur en cas de refus.
const FALLBACK_MODELS: &[&str] = &["claude-opus-5-5", "claude-opus-5", "claude-fable-5-2", "claude-fable-5-1", "claude-sonnet-5-5"];
const MAX_RETRIES: u32 = 2;

#[derive(Debug, Clone, thiserror::Error)]
pub enum ClaudeError {
    #[error("Clé API Anthropic refusée : vérifie-la dans les réglages.")]
    Authentication,
    #[error("Limite de débit de l'API atteinte : réessaie dans un instant.")]
    RateLimit,
    #[error("Connexion à l'API Anthropic impossible : vérifie ta connexion internet.")]
    Connection,
    #[error("Erreur de l'API Anthropic ({status}) : {message}")]
    Api { status: u16, message: String },
    #[error("{0}")]
    Stream(String),
}

/// Sans repli, un refus du modèle arrête simplement la réponse.
pub fn with_fallback(model: &str, body: &mut Value) -> Option<&'static str> {
    if FALLBACK_MODELS.contains(&model) {
        body["fallbacks"] = Value::String("default".into());
        Some(FALLBACK_BETA)
    } else {
        None
    }
}

pub struct Message {
    pub content: Vec<Value>,
    pub stop_reason: Option<String>,
}

#[derive(Clone)]
pub struct ClaudeClient {
    http: reqwest::Client,
    api_key: String,
    url: String,
}

fn retry_delay(response: &reqwest::Response, attempt: u32) -> Duration {
    let header = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<f64>().ok());
    match header {
        Some(seconds) => Duration::from_secs_f64(seconds.clamp(0.25, 10.0)),
        None => Duration::from_millis(500 * 2u64.pow(attempt)),
    }
}

async fn api_error(response: reqwest::Response) -> ClaudeError {
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    let message = body["error"]["message"].as_str().unwrap_or("erreur inconnue").to_string();
    match status {
        401 | 403 => ClaudeError::Authentication,
        429 => ClaudeError::RateLimit,
        _ => ClaudeError::Api { status, message },
    }
}

impl ClaudeClient {
    pub fn new(api_key: String) -> Self {
        let http = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build().expect("client HTTP");
        ClaudeClient { http, api_key, url: api_url() }
    }

    /// Envoie la requête, avec de nouveaux essais sur les erreurs passagères (débit, surcharge, réseau).
    async fn send(&self, body: &Value, beta: Option<&str>, timeout: Duration) -> Result<reqwest::Response, ClaudeError> {
        let mut attempt = 0;
        loop {
            let mut request = self
                .http
                .post(&self.url)
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", API_VERSION)
                .header("content-type", "application/json")
                .timeout(timeout)
                .json(body);
            if let Some(beta) = beta {
                request = request.header("anthropic-beta", beta);
            }
            match request.send().await {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response) => {
                    let status = response.status().as_u16();
                    let transient = status == 429 || status == 408 || status >= 500;
                    if transient && attempt < MAX_RETRIES {
                        tokio::time::sleep(retry_delay(&response, attempt)).await;
                        attempt += 1;
                        continue;
                    }
                    return Err(api_error(response).await);
                }
                Err(_) if attempt < MAX_RETRIES => {
                    tokio::time::sleep(Duration::from_millis(500 * 2u64.pow(attempt))).await;
                    attempt += 1;
                }
                Err(_) => return Err(ClaudeError::Connection),
            }
        }
    }

    /// Requête simple, sans flux.
    pub async fn create(&self, mut body: Value) -> Result<Message, ClaudeError> {
        let model = body["model"].as_str().unwrap_or_default().to_string();
        let beta = with_fallback(&model, &mut body);
        let response = self.send(&body, beta, Duration::from_secs(600)).await?;
        let message: Value = response.json().await.map_err(|_| ClaudeError::Connection)?;
        Ok(Message {
            content: message["content"].as_array().cloned().unwrap_or_default(),
            stop_reason: message["stop_reason"].as_str().map(String::from),
        })
    }

    /// Requête en flux : `on_text` reçoit le texte au fil de l'eau. Rend le message complet.
    pub async fn stream(&self, mut body: Value, mut on_text: impl FnMut(&str)) -> Result<Message, ClaudeError> {
        let model = body["model"].as_str().unwrap_or_default().to_string();
        let beta = with_fallback(&model, &mut body);
        body["stream"] = Value::Bool(true);
        let response = self.send(&body, beta, Duration::from_secs(3600)).await?;

        let mut blocks: Vec<Value> = Vec::new();
        // Entrées d'outils en cours, en JSON partiel, par index de bloc.
        let mut partial: Vec<Option<String>> = Vec::new();
        let mut stop_reason: Option<String> = None;
        let mut buffer = String::new();
        let mut data_lines: Vec<String> = Vec::new();
        let mut bytes = response.bytes_stream();

        while let Some(chunk) = bytes.next().await {
            let chunk = chunk.map_err(|_| ClaudeError::Connection)?;
            buffer.push_str(&String::from_utf8_lossy(&chunk));
            while let Some(position) = buffer.find('\n') {
                let line = buffer[..position].trim_end_matches('\r').to_string();
                buffer.drain(..=position);
                if !line.is_empty() {
                    if let Some(data) = line.strip_prefix("data:") {
                        data_lines.push(data.trim_start().to_string());
                    }
                    continue;
                }
                // Ligne vide : fin d'un événement.
                if data_lines.is_empty() {
                    continue;
                }
                let data = data_lines.join("\n");
                data_lines.clear();
                let Ok(event) = serde_json::from_str::<Value>(&data) else { continue };
                match event["type"].as_str().unwrap_or_default() {
                    "content_block_start" => {
                        let index = event["index"].as_u64().unwrap_or(blocks.len() as u64) as usize;
                        let mut block = event["content_block"].clone();
                        let is_tool = matches!(block["type"].as_str(), Some("tool_use"));
                        if is_tool {
                            block["input"] = json!({});
                        }
                        while blocks.len() <= index {
                            blocks.push(Value::Null);
                            partial.push(None);
                        }
                        blocks[index] = block;
                        partial[index] = if is_tool { Some(String::new()) } else { None };
                    }
                    "content_block_delta" => {
                        let index = event["index"].as_u64().unwrap_or(0) as usize;
                        let Some(block) = blocks.get_mut(index) else { continue };
                        let delta = &event["delta"];
                        match delta["type"].as_str().unwrap_or_default() {
                            "text_delta" => {
                                let text = delta["text"].as_str().unwrap_or_default();
                                let current = block["text"].as_str().unwrap_or_default().to_string();
                                block["text"] = Value::String(current + text);
                                on_text(text);
                            }
                            "thinking_delta" => {
                                let text = delta["thinking"].as_str().unwrap_or_default();
                                let current = block["thinking"].as_str().unwrap_or_default().to_string();
                                block["thinking"] = Value::String(current + text);
                            }
                            "signature_delta" => {
                                block["signature"] = delta["signature"].clone();
                            }
                            "input_json_delta" => {
                                if let Some(Some(buffer)) = partial.get_mut(index) {
                                    buffer.push_str(delta["partial_json"].as_str().unwrap_or_default());
                                }
                            }
                            "citations_delta" => {
                                if let Some(citations) = block.get_mut("citations").and_then(Value::as_array_mut) {
                                    citations.push(delta["citation"].clone());
                                } else {
                                    block["citations"] = json!([delta["citation"].clone()]);
                                }
                            }
                            _ => {}
                        }
                    }
                    "content_block_stop" => {
                        let index = event["index"].as_u64().unwrap_or(0) as usize;
                        if let (Some(block), Some(Some(raw))) = (blocks.get_mut(index), partial.get(index)) {
                            let raw = raw.trim();
                            if raw.is_empty() {
                                block["input"] = json!({});
                            } else {
                                match serde_json::from_str::<Value>(raw) {
                                    Ok(input) => block["input"] = input,
                                    // Entrée illisible : gardée pour la renvoyer à Claude comme erreur.
                                    Err(_) => {
                                        let mut marker = Map::new();
                                        marker.insert("__invalid_json".into(), Value::String(raw.to_string()));
                                        block["input"] = Value::Object(marker);
                                    }
                                }
                            }
                        }
                    }
                    "message_delta" => {
                        if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                            stop_reason = Some(reason.to_string());
                        }
                    }
                    "error" => {
                        let message = event["error"]["message"].as_str().unwrap_or("erreur du flux").to_string();
                        if event["error"]["type"] == "overloaded_error" {
                            return Err(ClaudeError::Api { status: 529, message });
                        }
                        return Err(ClaudeError::Stream(message));
                    }
                    _ => {}
                }
            }
        }
        blocks.retain(|block| !block.is_null());
        Ok(Message { content: blocks, stop_reason })
    }
}

/// Entrée d'outil illisible (flux interrompu ou JSON invalide), si c'est le cas.
pub fn invalid_input(input: &Value) -> Option<&str> {
    input.get("__invalid_json").and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_le_repli_seulement_pour_les_modeles_qui_l_acceptent() {
        let mut body = json!({ "model": "claude-opus-5-5" });
        assert_eq!(with_fallback("claude-opus-5-5", &mut body), Some(FALLBACK_BETA));
        assert_eq!(body["fallbacks"], "default");
        let mut haiku = json!({ "model": "claude-haiku-5-5" });
        assert_eq!(with_fallback("claude-haiku-5-5", &mut haiku), None);
        assert!(haiku.get("fallbacks").is_none());
    }
}
