// Chat avec Claude dans l'application, par l'API Anthropic avec la clé de l'utilisateur.
// Une action « sensible » attend sa validation avant de s'exécuter.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::future::join_all;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use obscontrol_obs::ObsClient;
use obscontrol_tools::{AppBridge, SERVER_INSTRUCTIONS, ToolContent, ToolContext, ToolOutput, ToolRisk, all_tools, find_tool, run_tool};

use crate::claude::{ClaudeClient, ClaudeError, invalid_input};
use crate::store::Store;

const MAX_TOOL_ROUNDS: usize = 40;

fn chat_instructions() -> String {
    format!(
        "{SERVER_INSTRUCTIONS}\n\nTu discutes avec le streamer dans l'application OBSControl, en français. Réponses courtes et concrètes : il est souvent en train de préparer ou de faire son direct."
    )
}

#[derive(Clone, Debug)]
pub enum ChatEvent {
    Status { busy: bool },
    Text(String),
    ToolStart { id: String, name: String, title: String, input: Value },
    ToolResult { id: String, is_error: bool, text: String, image: Option<(String, String)> },
    Approval { id: String, title: String, input: Value },
    ApprovalDone { id: String, approved: bool },
    TurnEnd,
    Error(String),
}

pub type Emit = Arc<dyn Fn(ChatEvent) + Send + Sync>;

pub struct ChatService {
    store: Arc<Store>,
    obs: ObsClient,
    app: Arc<dyn AppBridge>,
    emit: Emit,
    history: Mutex<Vec<Value>>,
    busy: AtomicBool,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    approvals: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    api_tools: Vec<Value>,
}

/// Termine proprement un tour, même interrompu.
struct TurnGuard {
    service: Arc<ChatService>,
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.service.busy.store(false, Ordering::SeqCst);
        (self.service.emit)(ChatEvent::Status { busy: false });
        (self.service.emit)(ChatEvent::TurnEnd);
    }
}

fn tool_result_block(id: &str, output: &ToolOutput) -> Value {
    let content: Vec<Value> = output
        .content
        .iter()
        .map(|block| match block {
            ToolContent::Text(text) => json!({ "type": "text", "text": text }),
            ToolContent::Image { data, mime_type } => {
                json!({ "type": "image", "source": { "type": "base64", "media_type": mime_type, "data": data } })
            }
        })
        .collect();
    let mut result = json!({ "type": "tool_result", "tool_use_id": id, "content": content });
    if output.is_error {
        result["is_error"] = Value::Bool(true);
    }
    result
}

impl ChatService {
    pub fn new(store: Arc<Store>, obs: ObsClient, app: Arc<dyn AppBridge>, emit: Emit) -> Arc<Self> {
        // Les entrées arrivent au fil de l'eau ; run_tool les valide ensuite avec le schéma.
        let api_tools = all_tools()
            .iter()
            .map(|tool| {
                let mut definition = tool.api_definition();
                definition["eager_input_streaming"] = Value::Bool(true);
                definition
            })
            .collect();
        Arc::new(ChatService {
            store,
            obs,
            app,
            emit,
            history: Mutex::new(Vec::new()),
            busy: AtomicBool::new(false),
            task: Mutex::new(None),
            approvals: Mutex::new(HashMap::new()),
            api_tools,
        })
    }

    pub fn has_key(&self) -> bool {
        self.store.secrets().anthropic_key.is_some_and(|key| !key.is_empty())
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn reset(&self) {
        self.stop();
        self.history.lock().unwrap().clear();
    }

    pub fn stop(&self) {
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
        for (_, sender) in self.approvals.lock().unwrap().drain() {
            let _ = sender.send(false);
        }
    }

    pub fn respond_approval(&self, id: &str, approved: bool) {
        let sender = self.approvals.lock().unwrap().remove(id);
        if let Some(sender) = sender {
            let _ = sender.send(approved);
            (self.emit)(ChatEvent::ApprovalDone { id: id.to_string(), approved });
        }
    }

    pub fn send(self: &Arc<Self>, text: String) {
        if self.busy.swap(true, Ordering::SeqCst) {
            (self.emit)(ChatEvent::Error("Claude est déjà en train de répondre.".into()));
            return;
        }
        let Some(api_key) = self.store.secrets().anthropic_key.filter(|key| !key.is_empty()) else {
            self.busy.store(false, Ordering::SeqCst);
            (self.emit)(ChatEvent::Error("Ajoute une clé API Anthropic dans les réglages pour utiliser ce chat.".into()));
            (self.emit)(ChatEvent::TurnEnd);
            return;
        };
        (self.emit)(ChatEvent::Status { busy: true });
        let service = self.clone();
        let task = crate::spawn(async move {
            let guard = TurnGuard { service: service.clone() };
            if let Err(error) = service.turn(ClaudeClient::new(api_key), text).await {
                (service.emit)(ChatEvent::Error(error));
            }
            drop(guard);
        });
        *self.task.lock().unwrap() = Some(task);
    }

    async fn request_approval(&self, title: &str, input: &Value) -> bool {
        if self.store.settings().chat.autonomy == "auto" {
            return true;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (sender, receiver) = oneshot::channel();
        self.approvals.lock().unwrap().insert(id.clone(), sender);
        (self.emit)(ChatEvent::Approval { id, title: title.to_string(), input: input.clone() });
        receiver.await.unwrap_or(false)
    }

    async fn run_api_tool(&self, block: &Value) -> Value {
        let id = block["id"].as_str().unwrap_or_default().to_string();
        let name = block["name"].as_str().unwrap_or_default().to_string();
        let input = block["input"].clone();
        let Some(tool) = find_tool(&name) else {
            return tool_result_block(&id, &ToolOutput::error(format!("Outil inconnu : {name}")));
        };
        (self.emit)(ChatEvent::ToolStart { id: id.clone(), name: name.clone(), title: tool.title.into(), input: input.clone() });

        // Entrée tronquée ou illisible : rien ne s'exécute, Claude reçoit le texte brut pour recommencer.
        if let Some(raw) = invalid_input(&input) {
            let output = ToolOutput::error(json!({ "INVALID_JSON": raw }).to_string());
            self.emit_result(&id, &output);
            return tool_result_block(&id, &output);
        }

        if tool.risk == ToolRisk::Sensitive && !self.request_approval(tool.title, &input).await {
            let refused = ToolOutput::error("L'utilisateur a refusé cette action.");
            self.emit_result(&id, &refused);
            return tool_result_block(&id, &refused);
        }

        let output = run_tool(tool, input, ToolContext { obs: self.obs.clone(), app: self.app.clone() }).await;
        self.emit_result(&id, &output);
        tool_result_block(&id, &output)
    }

    fn emit_result(&self, id: &str, output: &ToolOutput) {
        let image = output.content.iter().find_map(|block| match block {
            ToolContent::Image { data, mime_type } => Some((data.clone(), mime_type.clone())),
            ToolContent::Text(_) => None,
        });
        let text: String = output.joined_text().chars().take(4000).collect();
        (self.emit)(ChatEvent::ToolResult { id: id.to_string(), is_error: output.is_error, text, image });
    }

    async fn turn(&self, client: ClaudeClient, text: String) -> Result<(), String> {
        let model = {
            let settings = self.store.settings();
            if settings.chat.model.is_empty() { crate::store::DEFAULT_AI_MODEL.to_string() } else { settings.chat.model }
        };
        // Historique en ajout seul : les blocs de réflexion doivent être renvoyés tels quels.
        let rollback = {
            let mut history = self.history.lock().unwrap();
            let length = history.len();
            history.push(json!({ "role": "user", "content": text }));
            length
        };

        for _ in 0..MAX_TOOL_ROUNDS {
            let messages = self.history.lock().unwrap().clone();
            let body = json!({
                "model": model,
                "max_tokens": 64000,
                "system": chat_instructions(),
                "tools": self.api_tools,
                "messages": messages,
                "cache_control": { "type": "ephemeral" },
                "output_config": { "effort": "high" },
            });
            let emit = self.emit.clone();
            let message = client
                .stream(body, |delta| emit(ChatEvent::Text(delta.to_string())))
                .await
                .map_err(|error: ClaudeError| error.to_string())?;

            match message.stop_reason.as_deref() {
                Some("refusal") => {
                    // Le tour entier est retiré : l'historique reste valide pour la suite.
                    self.history.lock().unwrap().truncate(rollback);
                    return Err("Claude a refusé de traiter cette demande.".into());
                }
                Some("pause_turn") => {
                    self.history.lock().unwrap().push(json!({ "role": "assistant", "content": message.content }));
                    continue;
                }
                _ => {}
            }

            let tool_uses: Vec<Value> = message.content.iter().filter(|block| block["type"] == "tool_use").cloned().collect();
            if tool_uses.is_empty() {
                self.history.lock().unwrap().push(json!({ "role": "assistant", "content": message.content }));
                return Ok(());
            }
            if message.stop_reason.as_deref() == Some("max_tokens") {
                self.history.lock().unwrap().truncate(rollback);
                return Err("Réponse coupée : la demande était trop longue. Reformule en plus petites étapes.".into());
            }

            self.history.lock().unwrap().push(json!({ "role": "assistant", "content": message.content }));
            // Tous les résultats repartent ensemble, dans un seul message.
            let results = join_all(tool_uses.iter().map(|block| self.run_api_tool(block))).await;
            self.history.lock().unwrap().push(json!({ "role": "user", "content": results }));
        }
        Err(format!("Arrêt après {MAX_TOOL_ROUNDS} tours d'outils : relance si besoin."))
    }
}
