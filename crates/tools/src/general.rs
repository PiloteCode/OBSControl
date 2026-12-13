// Outils généraux : état, requêtes brutes, documentation, captures d'écran, journaux.
// Ce fichier porte aussi les aides communes aux autres familles d'outils.
use std::future::Future;
use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use serde_json::{Map, Value, json};

use obscontrol_obs::paths::obs_config_dir;
use obscontrol_obs::protocol::{ProtocolSearch, search_protocol};
use obscontrol_obs::{MASK, ObsClient, ObsError, contains_mask, redact_secrets, redact_text, restore_masked};

use crate::schema::{Describe, array, array_len, boolean, enumeration, integer_range, object, record, string, validate};
use crate::{Tool, ToolContent, ToolFuture, ToolOutput, ToolRisk, ToolValue};

/// Emballe le travail d'un outil qui rend une valeur JSON.
pub(crate) fn task<F>(future: F) -> ToolFuture
where
    F: Future<Output = anyhow::Result<Value>> + Send + 'static,
{
    Box::pin(async move { future.await.map(ToolValue::Json) })
}

/// Argument fourni. Comme à la validation, une valeur null vaut une absence.
pub(crate) fn arg<'a>(args: &'a Value, name: &str) -> Option<&'a Value> {
    args.get(name).filter(|value| !value.is_null())
}

pub(crate) fn arg_str<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    arg(args, name).and_then(Value::as_str)
}

pub(crate) fn arg_int(args: &Value, name: &str) -> Option<i64> {
    arg(args, name).and_then(as_int)
}

pub(crate) fn arg_bool(args: &Value, name: &str) -> Option<bool> {
    arg(args, name).and_then(Value::as_bool)
}

/// Texte obligatoire. La validation le garantit déjà : l'erreur ne sert qu'aux appels directs.
pub(crate) fn required<'a>(args: &'a Value, name: &str) -> anyhow::Result<&'a str> {
    arg_str(args, name).ok_or_else(|| anyhow::anyhow!("{name} : champ obligatoire"))
}

/// Nombre entier, y compris écrit avec une décimale nulle (3.0).
pub(crate) fn as_int(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_f64().filter(|number| number.fract() == 0.0).map(|number| number as i64))
}

/// Valeur associée à un choix d'une liste fermée.
pub(crate) fn lookup(table: &[(&str, &'static str)], key: &str) -> anyhow::Result<&'static str> {
    table.iter().find(|(name, _)| *name == key).map(|(_, value)| *value).ok_or_else(|| anyhow::anyhow!("Valeur inconnue : {key}"))
}

/// Les arguments tels que zod les rendait : seulement les champs déclarés par le schéma,
/// sans les valeurs null, et les entiers écrits sans décimale.
pub(crate) fn conform(schema: &Value, value: &Value) -> Value {
    if let Some(variants) = schema.get("anyOf").and_then(Value::as_array) {
        return match variants.iter().find(|variant| validate(variant, value).is_ok()) {
            Some(variant) => conform(variant, value),
            None => value.clone(),
        };
    }
    match value {
        Value::Object(map) => {
            if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
                let mut kept = Map::new();
                for (name, property) in properties {
                    if let Some(entry) = map.get(name).filter(|entry| !entry.is_null()) {
                        kept.insert(name.clone(), conform(property, entry));
                    }
                }
                Value::Object(kept)
            } else if let Some(values) =
                schema.get("additionalProperties").filter(|values| values.as_object().is_some_and(|v| !v.is_empty()))
            {
                Value::Object(map.iter().map(|(name, entry)| (name.clone(), conform(values, entry))).collect())
            } else {
                value.clone()
            }
        }
        Value::Array(items) => match schema.get("items") {
            Some(item) => Value::Array(items.iter().map(|entry| conform(item, entry)).collect()),
            None => value.clone(),
        },
        Value::Number(_) if schema.get("type").and_then(Value::as_str) == Some("integer") => {
            as_int(value).map(Value::from).unwrap_or_else(|| value.clone())
        }
        _ => value.clone(),
    }
}

/// Arguments d'un outil réduits à ce que déclare son schéma, pour les transmettre tels quels.
pub(crate) fn declared_args(tool: &str, args: &Value) -> Value {
    match crate::find_tool(tool) {
        Some(tool) => conform(&tool.schema, args),
        None => args.clone(),
    }
}

/// Complète `target` avec les champs de `extra`, sauf ceux de `skip` : l'équivalent de { ...target, ...rest }.
pub(crate) fn extend(target: &mut Value, extra: Value, skip: &[&str]) {
    if let (Some(target), Value::Object(extra)) = (target.as_object_mut(), extra) {
        for (name, value) in extra {
            if !skip.contains(&name.as_str()) {
                target.insert(name, value);
            }
        }
    }
}

/// Certaines requêtes échouent quand la fonction n'est pas configurée : ce n'est pas une erreur pour un état global.
pub(crate) async fn optional(request: impl Future<Output = Result<Value, ObsError>>) -> Result<Option<Value>, ObsError> {
    match request.await {
        Ok(value) => Ok(Some(value)),
        Err(ObsError::Request { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Exécute une requête brute en protégeant les secrets : la réponse est masquée, et réécrire
/// une valeur masquée restaure l'originale au lieu de l'écraser par le masque.
pub async fn safe_request(obs: &ObsClient, request_type: &str, request_data: Option<Value>) -> anyhow::Result<Value> {
    let data = match request_data {
        Some(data) if contains_mask(&data) => {
            if request_type != "SetStreamServiceSettings" {
                bail!("La requête contient une valeur masquée ({MASK}) : remplace-la par la vraie valeur.");
            }
            let current = obs.call("GetStreamServiceSettings", None).await?;
            let mut known = Map::new();
            known.insert("streamServiceSettings".into(), current["streamServiceSettings"].clone());
            let incoming = data.as_object().cloned().unwrap_or_default();
            Some(Value::Object(restore_masked(&incoming, &known)))
        }
        other => other,
    };
    Ok(redact_secrets(&obs.call(request_type, data).await?))
}

const CAPABILITIES: &[(&str, &str)] = &[
    ("source_kinds", "list_source_kinds"),
    ("encoders", "list_encoders"),
    ("services", "list_services"),
    ("outputs", "list_outputs"),
    ("modules", "list_modules"),
];

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "obs_status",
            title: "État d'OBS",
            description: "Vue d'ensemble d'OBS : versions, scène en cours, direct, enregistrement, performances et multistream. À appeler en premier pour connaître la situation.",
            risk: ToolRisk::Read,
            schema: object(vec![], &[]),
            run: |_, ctx| task(status(ctx.obs)),
        },
        Tool {
            name: "obs_request",
            title: "Requête obs-websocket",
            description: "Exécute n'importe quelle requête du protocole obs-websocket 5 (146 disponibles) quand aucun outil dédié ne convient. Consulte obs_protocol_search pour le nom et les paramètres exacts. Les secrets sont masqués dans les réponses.",
            risk: ToolRisk::Sensitive,
            schema: object(
                vec![
                    ("requestType", string().describe("Nom de la requête, ex. SetSceneItemBlendMode")),
                    ("requestData", record().describe("Paramètres de la requête")),
                ],
                &["requestType"],
            ),
            run: |args, ctx| {
                task(async move { safe_request(&ctx.obs, required(&args, "requestType")?, arg(&args, "requestData").cloned()).await })
            },
        },
        Tool {
            name: "obs_batch",
            title: "Lot de requêtes",
            description: "Exécute plusieurs requêtes obs-websocket d'un seul bloc, dans l'ordre. Idéal pour animer ou appliquer un changement d'un coup. Insère {requestType:'Sleep', requestData:{sleepMillis:500}} pour temporiser.",
            risk: ToolRisk::Sensitive,
            schema: object(
                vec![
                    (
                        "requests",
                        array_len(object(vec![("requestType", string()), ("requestData", record())], &["requestType"]), Some(1), Some(200)),
                    ),
                    ("haltOnFailure", boolean().describe("Arrêter au premier échec")),
                    (
                        "executionType",
                        enumeration(&["realtime", "per_frame"]).describe("per_frame : une requête par image, pour des animations fluides"),
                    ),
                ],
                &["requests"],
            ),
            run: |args, ctx| task(batch(args, ctx.obs)),
        },
        Tool {
            name: "obs_protocol_search",
            title: "Documentation du protocole",
            description: "Cherche dans la documentation officielle obs-websocket : requêtes, paramètres, réponses, événements, énumérations. À utiliser avant obs_request.",
            risk: ToolRisk::Read,
            schema: object(
                vec![
                    ("query", string().describe("Mots-clés, ex. \"blend mode\" ou \"SetSceneItemTransform\"")),
                    (
                        "category",
                        string().describe("general, config, sources, scenes, inputs, transitions, filters, scene items, outputs, stream, record, media inputs, ui"),
                    ),
                    ("kind", enumeration(&["request", "event", "enum"])),
                    ("limit", integer_range(Some(1), Some(50))),
                ],
                &[],
            ),
            run: |args, _| {
                task(async move {
                    let search = ProtocolSearch {
                        query: arg_str(&args, "query"),
                        // Une catégorie vide ne filtre rien.
                        category: arg_str(&args, "category").filter(|category| !category.is_empty()),
                        kind: arg_str(&args, "kind"),
                        limit: arg_int(&args, "limit").and_then(|limit| usize::try_from(limit).ok()),
                    };
                    Ok(Value::String(search_protocol(&search)))
                })
            },
        },
        Tool {
            name: "obs_screenshot",
            title: "Capture d'écran",
            description: "Renvoie une image de la sortie du direct, d'une scène ou d'une source. Permet de VOIR le résultat : à utiliser pour vérifier chaque changement visuel.",
            risk: ToolRisk::Read,
            schema: object(
                vec![
                    ("source", string().describe("Scène ou source. Par défaut, la scène en direct.")),
                    ("width", integer_range(Some(64), Some(3840)).describe("Largeur en pixels (960 par défaut)")),
                    ("quality", integer_range(Some(1), Some(100)).describe("Qualité JPEG (75 par défaut)")),
                ],
                &[],
            ),
            run: |args, ctx| Box::pin(screenshot(args, ctx.obs)),
        },
        Tool {
            name: "obs_logs",
            title: "Journal d'OBS",
            description: "Lit la fin du journal d'OBS pour diagnostiquer un problème (encodeur, connexion, source, plugin). Les clés de stream sont masquées.",
            risk: ToolRisk::Read,
            schema: object(
                vec![
                    ("lines", integer_range(Some(1), Some(2000)).describe("Nombre de lignes (100 par défaut)")),
                    ("filter", string().describe("Ne garde que les lignes contenant ce texte")),
                ],
                &[],
            ),
            run: |args, ctx| task(logs(args, ctx.obs)),
        },
        Tool {
            name: "obs_events",
            title: "Événements récents",
            description: "Liste les derniers événements d'OBS depuis la connexion, ou attend le prochain d'un type donné (ex. StreamStateChanged). Les types sont documentés par obs_protocol_search.",
            risk: ToolRisk::Read,
            schema: object(
                vec![
                    ("types", array(string()).describe("Types d'événements à garder")),
                    ("limit", integer_range(Some(1), Some(200))),
                    ("waitMs", integer_range(Some(1), Some(60000)).describe("Attend le prochain événement de ces types")),
                ],
                &[],
            ),
            run: |args, ctx| task(events(args, ctx.obs)),
        },
        Tool {
            name: "obs_capabilities",
            title: "Capacités d'OBS",
            description: "Liste ce que cet OBS sait faire : types de sources, filtres et transitions (source_kinds), encodeurs, services, sorties, plugins chargés (modules). Inclut les plugins tiers. Nécessite le plugin natif.",
            risk: ToolRisk::Read,
            schema: object(vec![("what", enumeration(&["source_kinds", "encoders", "services", "outputs", "modules"]))], &["what"]),
            run: |args, ctx| {
                task(async move {
                    let request = lookup(CAPABILITIES, required(&args, "what")?)?;
                    Ok(ctx.obs.vendor(request, Value::Null).await?)
                })
            },
        },
        Tool {
            name: "obs_describe_properties",
            title: "Schéma des propriétés",
            description: "Donne tous les réglages possibles d'un type (source, filtre, transition, encodeur, service, sortie) ou d'une source existante : nom, type, limites, valeurs autorisées (fenêtres, webcams, périphériques...). À consulter avant de créer ou modifier une source. Nécessite le plugin natif.",
            risk: ToolRisk::Read,
            schema: object(
                vec![
                    (
                        "target",
                        enumeration(&["source", "encoder", "service", "output"]).describe("source par défaut (inclut filtres et transitions)"),
                    ),
                    ("kind", string().describe("Identifiant du type, ex. browser_source, color_filter_v2, obs_x264")),
                    ("name", string().describe("Source existante : renvoie aussi ses valeurs actuelles et les options réelles")),
                    ("filter", string().describe("Avec name : décrit ce filtre de la source")),
                ],
                &[],
            ),
            run: |args, ctx| {
                task(async move { Ok(ctx.obs.vendor("get_properties", declared_args("obs_describe_properties", &args)).await?) })
            },
        },
    ]
}

async fn status(obs: ObsClient) -> anyhow::Result<Value> {
    let (version, stats, stream, record, scene, studio, virtual_cam, replay, video) = tokio::try_join!(
        obs.call("GetVersion", None),
        obs.call("GetStats", None),
        obs.call("GetStreamStatus", None),
        obs.call("GetRecordStatus", None),
        obs.call("GetCurrentProgramScene", None),
        obs.call("GetStudioModeEnabled", None),
        optional(obs.call("GetVirtualCamStatus", None)),
        optional(obs.call("GetReplayBufferStatus", None)),
        obs.call("GetVideoSettings", None),
    )?;

    let multistream = match obs.vendor("list_destinations", Value::Null).await {
        Ok(destinations) => destinations,
        Err(ObsError::PluginMissing(_)) => json!("plugin natif non chargé"),
        Err(error) => return Err(error.into()),
    };

    let active = |status: Option<Value>| status.and_then(|status| arg(&status, "outputActive").cloned()).unwrap_or(Value::Null);
    Ok(json!({
        "version": { "obs": version["obsVersion"], "webSocket": version["obsWebSocketVersion"] },
        "currentScene": scene["currentProgramSceneName"],
        "studioMode": studio["studioModeEnabled"],
        "stream": stream,
        "record": record,
        "virtualCamActive": active(virtual_cam),
        "replayBufferActive": active(replay),
        "video": video,
        "stats": stats,
        "multistream": multistream,
    }))
}

/// Mode d'exécution d'un lot (RequestBatchExecutionType d'obs-websocket) : 0 SerialRealtime, 1 SerialFrame.
/// Sans précision, rien n'est envoyé et OBS garde son défaut.
fn execution_type(mode: Option<&str>) -> Option<i64> {
    match mode {
        Some("realtime") => Some(0),
        Some("per_frame") => Some(1),
        _ => None,
    }
}

async fn batch(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let mut requests = Vec::new();
    for request in arg(&args, "requests").and_then(Value::as_array).into_iter().flatten() {
        let request_type = request["requestType"].as_str().unwrap_or_default();
        let mut entry = json!({ "requestType": request_type });
        if let Some(data) = arg(request, "requestData") {
            if contains_mask(data) {
                bail!("Valeur masquée ({MASK}) dans {request_type} : remplace-la par la vraie valeur.");
            }
            entry["requestData"] = data.clone();
        }
        requests.push(entry);
    }
    let results = obs.batch(requests, arg_bool(&args, "haltOnFailure"), execution_type(arg_str(&args, "executionType"))).await?;
    Ok(redact_secrets(&Value::Array(results)))
}

/// Retire l'en-tête « data:image/...;base64, » d'une image renvoyée par OBS.
fn strip_data_url(image: &str) -> &str {
    match image.strip_prefix("data:image/").and_then(|rest| rest.split_once(";base64,")) {
        Some((kind, data)) if !kind.is_empty() && kind.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => data,
        _ => image,
    }
}

async fn screenshot(args: Value, obs: ObsClient) -> anyhow::Result<ToolValue> {
    let source_name = match arg_str(&args, "source") {
        Some(source) => source.to_string(),
        None => obs.call("GetCurrentProgramScene", None).await?["currentProgramSceneName"].as_str().unwrap_or_default().to_string(),
    };
    let response = obs
        .request(
            "GetSourceScreenshot",
            json!({
                "sourceName": source_name,
                "imageFormat": "jpg",
                "imageWidth": arg_int(&args, "width").unwrap_or(960),
                "imageCompressionQuality": arg_int(&args, "quality").unwrap_or(75),
            }),
        )
        .await?;
    let image = response["imageData"].as_str().unwrap_or_default();
    let output = ToolOutput {
        content: vec![
            ToolContent::Image { data: strip_data_url(image).to_string(), mime_type: "image/jpeg".into() },
            ToolContent::Text(format!("Capture de « {source_name} ».")),
        ],
        is_error: false,
    };
    Ok(output.into())
}

async fn logs(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let wanted = arg_int(&args, "lines").map_or(100, |lines| usize::try_from(lines).unwrap_or(0));
    let filter = arg_str(&args, "filter").filter(|filter| !filter.is_empty());
    let text = match obs.vendor("tail_log", json!({ "lines": if filter.is_some() { 2000 } else { wanted } })).await {
        Ok(response) => response["text"].as_str().unwrap_or_default().to_string(),
        Err(ObsError::PluginMissing(_)) => read_latest_log_file()?,
        Err(error) => return Err(error.into()),
    };
    let needle = filter.map(str::to_lowercase);
    let lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .filter(|line| needle.as_deref().is_none_or(|needle| line.to_lowercase().contains(needle)))
        .collect();
    let start = lines.len().saturating_sub(wanted);
    Ok(Value::String(redact_text(&lines[start..].join("\n"))))
}

async fn events(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    obs.connect().await?;
    let types: Vec<String> =
        arg(&args, "types").and_then(Value::as_array).into_iter().flatten().filter_map(|kind| kind.as_str().map(String::from)).collect();
    if let Some(wait_ms) = arg_int(&args, "waitMs").filter(|wait_ms| *wait_ms != 0) {
        if types.is_empty() {
            bail!("Indique « types » pour attendre un événement.");
        }
        let event = obs.wait_for_event(&types, Duration::from_millis(u64::try_from(wait_ms).unwrap_or(0))).await;
        return Ok(match event {
            Some(event) => redact_secrets(&serde_json::to_value(event)?),
            None => json!({ "timeout": true }),
        });
    }
    let limit = arg_int(&args, "limit").map_or(50, |limit| usize::try_from(limit).unwrap_or(0));
    Ok(redact_secrets(&serde_json::to_value(obs.recent_events(limit, Some(&types)))?))
}

/// Secours sans plugin : lit directement le journal le plus récent.
fn read_latest_log_file() -> anyhow::Result<String> {
    read_latest_log(&obs_config_dir().join("logs"))
}

fn read_latest_log(directory: &Path) -> anyhow::Result<String> {
    if !directory.exists() {
        bail!("Dossier des journaux introuvable.");
    }
    let mut names: Vec<String> =
        std::fs::read_dir(directory)?.filter_map(Result::ok).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    let Some(latest) = names.last() else {
        bail!("Aucun journal trouvé.");
    };
    Ok(String::from_utf8_lossy(&std::fs::read(directory.join(latest))?).into_owned())
}

/// Contexte de test : OBS pointe vers un port fermé, pour ne jamais toucher à l'OBS réel de l'utilisateur.
#[cfg(test)]
pub(crate) fn offline_context(app: std::sync::Arc<dyn crate::AppBridge>) -> crate::ToolContext {
    use obscontrol_obs::{EndpointSource, ObsEndpoint, ObsOptions};
    let options = ObsOptions {
        endpoint: std::sync::Arc::new(|| ObsEndpoint {
            url: "ws://127.0.0.1:9".into(),
            password: None,
            server_enabled: None,
            source: EndpointSource::Default,
        }),
        ..ObsOptions::default()
    };
    crate::ToolContext { obs: ObsClient::new(options), app }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use futures_util::future::BoxFuture;

    use super::*;
    use crate::{AppBridge, ToolRisk, all_tools, find_tool, run_tool};

    /// Ordre de présentation des outils, identique à la version TypeScript.
    const NAMES: [&str; 69] = [
        "obs_status",
        "obs_request",
        "obs_batch",
        "obs_protocol_search",
        "obs_screenshot",
        "obs_logs",
        "obs_events",
        "obs_capabilities",
        "obs_describe_properties",
        "obs_scenes",
        "obs_scene_switch",
        "obs_scene_create",
        "obs_scene_rename",
        "obs_scene_remove",
        "obs_items",
        "obs_item_add",
        "obs_item_update",
        "obs_item_remove",
        "obs_item_advanced",
        "obs_group",
        "obs_transitions",
        "obs_transition_set",
        "obs_transition_trigger",
        "obs_studio_mode",
        "obs_inputs",
        "obs_input_create",
        "obs_input_get",
        "obs_input_update",
        "obs_input_remove",
        "obs_input_press_button",
        "obs_text_set",
        "obs_source_interact",
        "obs_open_dialog",
        "obs_filters",
        "obs_filter_add",
        "obs_filter_update",
        "obs_filter_remove",
        "obs_audio_mixer",
        "obs_audio_set",
        "obs_audio_levels",
        "obs_media",
        "obs_stream_start",
        "obs_stream_stop",
        "obs_stream_service",
        "obs_record",
        "obs_replay_buffer",
        "obs_virtual_cam",
        "obs_hotkeys",
        "obs_video_settings",
        "obs_profiles",
        "multistream_status",
        "multistream_destination_add",
        "multistream_destination_update",
        "multistream_destination_remove",
        "multistream_toggle",
        "twitch_channel_get",
        "twitch_channel_update",
        "twitch_action",
        "youtube_broadcast_get",
        "youtube_broadcast_update",
        "bot_status",
        "bot_say",
        "bot_commands",
        "bot_command_set",
        "bot_command_remove",
        "bot_timers",
        "bot_alert_rules",
        "bot_widgets",
        "bot_settings",
    ];

    /// Pont qui refuse tout : aucun test ne doit atteindre l'application.
    struct NoApp;

    impl AppBridge for NoApp {
        fn call<'a>(&'a self, method: &'a str, _params: Value) -> BoxFuture<'a, anyhow::Result<Value>> {
            Box::pin(async move { anyhow::bail!("appel inattendu de {method}") })
        }
    }

    fn valid_mcp_name(name: &str) -> bool {
        name.chars().next().is_some_and(|first| first.is_ascii_lowercase())
            && (2..=64).contains(&name.len())
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }

    #[test]
    fn soixante_neuf_outils_dans_l_ordre() {
        let names: Vec<&str> = all_tools().iter().map(|tool| tool.name).collect();
        assert_eq!(names, NAMES);
    }

    #[test]
    fn des_noms_uniques_et_valides_pour_mcp() {
        let mut names: Vec<&str> = all_tools().iter().map(|tool| tool.name).collect();
        assert!(names.iter().all(|name| valid_mcp_name(name)), "{names:?}");
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all_tools().len());
    }

    #[test]
    fn chaque_outil_a_un_titre_une_description_et_un_schema_objet() {
        for tool in all_tools() {
            assert!(tool.title.chars().count() > 2, "{}", tool.name);
            assert!(tool.description.chars().count() > 10, "{}", tool.name);
            assert_eq!(tool.schema["type"], "object", "{}", tool.name);
            assert!(tool.schema["properties"].is_object(), "{}", tool.name);
        }
    }

    #[test]
    fn aucun_outil_n_accepte_de_cle_de_stream() {
        for tool in all_tools() {
            let properties = tool.schema["properties"].as_object().unwrap();
            assert!(!properties.contains_key("key") && !properties.contains_key("streamKey"), "{}", tool.name);
        }
    }

    #[test]
    fn les_actions_publiques_sont_sensibles_et_les_lectures_en_lecture_seule() {
        let risk = |name: &str| find_tool(name).map(|tool| tool.risk);
        for name in [
            "obs_stream_start",
            "obs_stream_stop",
            "bot_say",
            "twitch_channel_update",
            "twitch_action",
            "multistream_toggle",
            "obs_request",
            "obs_batch",
        ] {
            assert_eq!(risk(name), Some(ToolRisk::Sensitive), "{name}");
        }
        for name in ["obs_status", "obs_screenshot", "obs_protocol_search", "multistream_status", "bot_status"] {
            assert_eq!(risk(name), Some(ToolRisk::Read), "{name}");
        }
    }

    #[tokio::test]
    async fn des_arguments_invalides_donnent_une_erreur_lisible() {
        let ctx = offline_context(Arc::new(NoApp));
        for tool in all_tools() {
            let prefix = format!("Arguments invalides pour {} : ", tool.name);
            let output = run_tool(tool, json!(42), ctx.clone()).await;
            assert!(output.is_error);
            assert_eq!(output.joined_text(), format!("{prefix}objet attendu"));

            // Une valeur du mauvais type pour chaque champ : la validation l'arrête avant toute requête.
            for (name, property) in tool.schema["properties"].as_object().unwrap() {
                let wrong = if property["type"] == "boolean" { json!("oui") } else { json!(true) };
                let args = Value::Object(Map::from_iter([(name.clone(), wrong)]));
                let output = run_tool(tool, args, ctx.clone()).await;
                let text = output.joined_text();
                assert!(output.is_error && text.starts_with(&prefix) && text.contains(name.as_str()), "{text}");
            }
        }
    }

    #[test]
    fn mode_d_execution_des_lots() {
        // RequestBatchExecutionType : SerialRealtime = 0, SerialFrame = 1.
        assert_eq!(execution_type(Some("realtime")), Some(0));
        assert_eq!(execution_type(Some("per_frame")), Some(1));
        assert_eq!(execution_type(None), None);
    }

    #[test]
    fn retire_l_en_tete_des_captures() {
        assert_eq!(strip_data_url("data:image/jpg;base64,QUJD"), "QUJD");
        assert_eq!(strip_data_url("QUJD"), "QUJD");
    }

    #[test]
    fn lit_le_journal_le_plus_recent() {
        let directory = std::env::temp_dir().join(format!("obscontrol-tools-logs-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("2026-01-01 10-00-00.txt"), "ancien").unwrap();
        std::fs::write(directory.join("2026-02-01 10-00-00.txt"), "récent").unwrap();
        let text = read_latest_log(&directory).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        assert_eq!(text, "récent");
        assert_eq!(read_latest_log(&directory).unwrap_err().to_string(), "Dossier des journaux introuvable.");
    }

    #[test]
    fn ne_garde_que_les_champs_declares() {
        let schema = object(
            vec![
                ("name", string()),
                ("count", integer_range(Some(0), None)),
                ("extra", record()),
                ("list", array(object(vec![("a", string())], &[]))),
            ],
            &["name"],
        );
        let value =
            json!({ "name": "x", "count": 3.0, "inconnu": 1, "vide": null, "extra": { "libre": null }, "list": [{ "a": "b", "c": 1 }] });
        assert_eq!(conform(&schema, &value), json!({ "name": "x", "count": 3, "extra": { "libre": null }, "list": [{ "a": "b" }] }));
    }
}
