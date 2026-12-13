// Serveur MCP OBSControl (stdio) : expose OBS, le multistream et le bot à Claude.
// Rien ne doit être écrit sur stdout en dehors du protocole MCP : les journaux vont sur stderr.
mod prompts;

use std::sync::Arc;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

use obscontrol_obs::{ObsClient, ObsOptions};
use obscontrol_tools::{HttpBridge, SERVER_INSTRUCTIONS, ToolContext, all_tools, find_tool, run_tool};

const SERVER_NAME: &str = "obscontrol";
/// Version du protocole proposée quand le client n'en demande pas.
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";

fn response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn handle(request: Value, ctx: ToolContext) -> Option<Value> {
    let method = request["method"].as_str().unwrap_or_default().to_string();
    let Some(id) = request.get("id").cloned() else {
        return None; // notification : pas de réponse
    };
    let params = request.get("params").cloned().unwrap_or(Value::Null);

    Some(match method.as_str() {
        "initialize" => {
            let version = params["protocolVersion"].as_str().unwrap_or(DEFAULT_PROTOCOL_VERSION);
            response(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false }, "prompts": { "listChanged": false } },
                    "serverInfo": { "name": SERVER_NAME, "title": "OBSControl", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": SERVER_INSTRUCTIONS,
                }),
            )
        }
        "ping" => response(id, json!({})),
        "tools/list" => {
            let tools: Vec<Value> = all_tools().iter().map(|tool| tool.mcp_definition()).collect();
            response(id, json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            match find_tool(name) {
                Some(tool) => {
                    let output = run_tool(tool, params.get("arguments").cloned().unwrap_or(Value::Null), ctx).await;
                    response(id, output.to_mcp())
                }
                None => error(id, -32602, &format!("Outil inconnu : {name}")),
            }
        }
        "prompts/list" => response(id, prompts::list()),
        "prompts/get" => {
            let name = params["name"].as_str().unwrap_or_default();
            match prompts::get(name, params.get("arguments").unwrap_or(&Value::Null)) {
                Some(prompt) => response(id, prompt),
                None => error(id, -32602, &format!("Prompt inconnu : {name}")),
            }
        }
        "resources/list" => response(id, json!({ "resources": [] })),
        "resources/templates/list" => response(id, json!({ "resourceTemplates": [] })),
        _ => error(id, -32601, &format!("Méthode inconnue : {method}")),
    })
}

#[tokio::main]
async fn main() {
    let obs = ObsClient::new(ObsOptions::default());
    let ctx = ToolContext { obs: obs.clone(), app: Arc::new(HttpBridge::default()) };

    // Une seule tâche écrit sur stdout : les réponses ne se mélangent jamais.
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(message) = out_rx.recv().await {
            let mut line = message.to_string();
            line.push('\n');
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });

    eprintln!("[obscontrol] serveur MCP prêt, {} outils", all_tools().len());

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(line) {
            Ok(message) => message,
            Err(_) => {
                let _ = out_tx.send(error(Value::Null, -32700, "JSON illisible"));
                continue;
            }
        };
        // Les requêtes sont traitées en parallèle : un outil lent (attente d'événement, mesure audio) ne bloque pas les autres.
        let batch = match message {
            Value::Array(items) => items,
            single => vec![single],
        };
        for request in batch {
            let ctx = ctx.clone();
            let out = out_tx.clone();
            tokio::spawn(async move {
                if let Some(reply) = handle(request, ctx).await {
                    let _ = out.send(reply);
                }
            });
        }
    }

    obs.disconnect().await;
    drop(out_tx);
    let _ = writer.await;
}
