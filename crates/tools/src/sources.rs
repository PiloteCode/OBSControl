// Outils de sources (entrées), de filtres et d'audio.
use std::time::Duration;

use anyhow::bail;
use futures_util::future::join_all;
use serde_json::{Value, json};

use obscontrol_obs::{ObsClient, redact_secrets};

use crate::general::{arg, arg_bool, arg_int, arg_str, declared_args, lookup, required, task};
use crate::schema::{Describe, boolean, enumeration, integer, integer_range, number_range, object, record, record_of, string};
use crate::{Tool, ToolRisk};

/// Convertit un multiplicateur de volume (0 à 1) en dB.
fn mul_to_db(mul: f64) -> f64 {
    if mul <= 0.0 { f64::NEG_INFINITY } else { 20.0 * mul.log10() }
}

/// Arrondi au dixième comme Math.round : une moitié va vers le haut.
fn round_tenth(value: f64) -> f64 {
    (value * 10.0 + 0.5).floor() / 10.0
}

const DIALOGS: &[(&str, &str)] =
    &[("properties", "OpenInputPropertiesDialog"), ("filters", "OpenInputFiltersDialog"), ("interaction", "OpenInputInteractDialog")];

const MEDIA_ACTIONS: &[(&str, &str)] = &[
    ("play", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PLAY"),
    ("pause", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PAUSE"),
    ("stop", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_STOP"),
    ("restart", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART"),
    ("next", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_NEXT"),
    ("previous", "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_PREVIOUS"),
];

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "obs_inputs",
            title: "Liste des sources",
            description: "Liste les sources (entrées) existantes, éventuellement filtrées par type.",
            risk: ToolRisk::Read,
            schema: object(vec![("kind", string().describe("Type, ex. browser_source"))], &[]),
            run: |args, ctx| {
                task(async move {
                    let filter = match arg_str(&args, "kind").filter(|kind| !kind.is_empty()) {
                        Some(kind) => json!({ "inputKind": kind }),
                        None => json!({}),
                    };
                    let response = ctx.obs.request("GetInputList", filter).await?;
                    let inputs = response["inputs"].as_array().into_iter().flatten();
                    Ok(inputs.map(|input| json!({ "name": input["inputName"], "kind": input["inputKind"] })).collect())
                })
            },
        },
        Tool {
            name: "obs_input_create",
            title: "Créer une source",
            description: "Crée une source et l'ajoute à une scène. Types courants : browser_source, image_source, ffmpeg_source (vidéo), text_gdiplus_v3, color_source_v3, monitor_capture, window_capture, game_capture, dshow_input (webcam), wasapi_input_capture (micro), wasapi_output_capture (son du PC). Utilise obs_capabilities et obs_describe_properties pour les types et réglages exacts de cette installation.",
            risk: ToolRisk::Write,
            schema: object(
                vec![("scene", string()), ("name", string()), ("kind", string()), ("settings", record()), ("enabled", boolean())],
                &["scene", "name", "kind"],
            ),
            run: |args, ctx| {
                task(async move {
                    let payload = json!({
                        "sceneName": required(&args, "scene")?,
                        "inputName": required(&args, "name")?,
                        "inputKind": required(&args, "kind")?,
                        "inputSettings": arg(&args, "settings").cloned().unwrap_or_else(|| json!({})),
                        "sceneItemEnabled": arg_bool(&args, "enabled").unwrap_or(true),
                    });
                    Ok(ctx.obs.request("CreateInput", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_input_get",
            title: "Réglages d'une source",
            description: "Donne le type et les réglages actuels d'une source. Pour les réglages possibles, utilise obs_describe_properties.",
            risk: ToolRisk::Read,
            schema: object(vec![("name", string())], &["name"]),
            run: |args, ctx| {
                task(async move {
                    Ok(redact_secrets(&ctx.obs.request("GetInputSettings", json!({ "inputName": required(&args, "name")? })).await?))
                })
            },
        },
        Tool {
            name: "obs_input_update",
            title: "Modifier une source",
            description: "Modifie les réglages (fusionnés avec les réglages existants) et/ou le nom d'une source.",
            risk: ToolRisk::Write,
            schema: object(vec![("name", string()), ("settings", record()), ("newName", string())], &["name"]),
            run: |args, ctx| {
                task(async move {
                    let obs = &ctx.obs;
                    let name = required(&args, "name")?;
                    let new_name = arg_str(&args, "newName");
                    if let Some(settings) = arg(&args, "settings") {
                        obs.request("SetInputSettings", json!({ "inputName": name, "inputSettings": settings, "overlay": true })).await?;
                    }
                    if let Some(new_name) = new_name.filter(|new_name| !new_name.is_empty()) {
                        obs.request("SetInputName", json!({ "inputName": name, "newInputName": new_name })).await?;
                    }
                    Ok(redact_secrets(&obs.request("GetInputSettings", json!({ "inputName": new_name.unwrap_or(name) })).await?))
                })
            },
        },
        Tool {
            name: "obs_input_remove",
            title: "Supprimer une source",
            description: "Supprime définitivement une source et tous ses éléments dans toutes les scènes.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![("name", string())], &["name"]),
            run: |args, ctx| {
                task(async move { Ok(ctx.obs.request("RemoveInput", json!({ "inputName": required(&args, "name")? })).await?) })
            },
        },
        Tool {
            name: "obs_input_press_button",
            title: "Bouton de propriété",
            description: "Clique sur un bouton des propriétés d'une source, ex. refreshnocache pour recharger une source navigateur.",
            risk: ToolRisk::Write,
            schema: object(vec![("name", string()), ("property", string())], &["name", "property"]),
            run: |args, ctx| {
                task(async move {
                    let payload = json!({ "inputName": required(&args, "name")?, "propertyName": required(&args, "property")? });
                    Ok(ctx.obs.request("PressInputPropertiesButton", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_text_set",
            title: "Changer un texte",
            description: "Raccourci : remplace le contenu d'une source texte.",
            risk: ToolRisk::Write,
            schema: object(vec![("name", string()), ("text", string())], &["name", "text"]),
            run: |args, ctx| {
                task(async move {
                    let name = required(&args, "name")?;
                    let text = required(&args, "text")?;
                    ctx.obs
                        .request("SetInputSettings", json!({ "inputName": name, "inputSettings": { "text": text }, "overlay": true }))
                        .await?;
                    Ok(json!({ "name": name, "text": text }))
                })
            },
        },
        Tool {
            name: "obs_source_interact",
            title: "Interagir avec une source",
            description: "Clique, déplace la souris, fait défiler ou tape dans une source interactive (navigateur). Coordonnées en pixels de la source. Nécessite le plugin natif.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("source", string()),
                    ("type", enumeration(&["mouse_move", "mouse_click", "mouse_wheel", "focus", "key"])),
                    ("x", integer()),
                    ("y", integer()),
                    ("button", enumeration(&["left", "middle", "right"])),
                    ("clickCount", integer_range(Some(1), Some(3))),
                    ("deltaX", integer()),
                    ("deltaY", integer()),
                    ("focus", boolean()),
                    ("text", string().describe("key : texte à taper")),
                ],
                &["source", "type"],
            ),
            run: |args, ctx| task(async move { Ok(ctx.obs.vendor("source_interact", declared_args("obs_source_interact", &args)).await?) }),
        },
        Tool {
            name: "obs_open_dialog",
            title: "Ouvrir une fenêtre d'OBS",
            description: "Ouvre sur l'écran de l'utilisateur la fenêtre de propriétés, de filtres ou d'interaction d'une source.",
            risk: ToolRisk::Write,
            schema: object(
                vec![("source", string()), ("dialog", enumeration(&["properties", "filters", "interaction"]))],
                &["source", "dialog"],
            ),
            run: |args, ctx| {
                task(async move {
                    let request = lookup(DIALOGS, required(&args, "dialog")?)?;
                    Ok(ctx.obs.request(request, json!({ "inputName": required(&args, "source")? })).await?)
                })
            },
        },
        Tool {
            name: "obs_filters",
            title: "Filtres d'une source",
            description: "Liste les filtres d'une source ou d'une scène, leur ordre et leurs réglages. Pour les types disponibles : obs_capabilities (source_kinds).",
            risk: ToolRisk::Read,
            schema: object(vec![("source", string())], &["source"]),
            run: |args, ctx| {
                task(async move { Ok(ctx.obs.request("GetSourceFilterList", json!({ "sourceName": required(&args, "source")? })).await?) })
            },
        },
        Tool {
            name: "obs_filter_add",
            title: "Ajouter un filtre",
            description: "Ajoute un filtre. Types courants : noise_suppress_filter_v2, compressor_filter, gain_filter, noise_gate_filter, limiter_filter (audio) ; color_filter_v2, chroma_key_filter_v2, color_key_filter_v2, crop_filter, sharpness_filter_v2, mask_filter_v2, scroll_filter (vidéo). Consulte obs_describe_properties pour les réglages.",
            risk: ToolRisk::Write,
            schema: object(
                vec![("source", string()), ("name", string()), ("kind", string()), ("settings", record())],
                &["source", "name", "kind"],
            ),
            run: |args, ctx| {
                task(async move {
                    let payload = json!({
                        "sourceName": required(&args, "source")?,
                        "filterName": required(&args, "name")?,
                        "filterKind": required(&args, "kind")?,
                        "filterSettings": arg(&args, "settings").cloned().unwrap_or_else(|| json!({})),
                    });
                    Ok(ctx.obs.request("CreateSourceFilter", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_filter_update",
            title: "Modifier un filtre",
            description: "Modifie les réglages, active/désactive, réordonne ou renomme un filtre.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("source", string()),
                    ("name", string()),
                    ("settings", record()),
                    ("enabled", boolean()),
                    ("index", integer_range(Some(0), None)),
                    ("newName", string()),
                ],
                &["source", "name"],
            ),
            run: |args, ctx| task(filter_update(args, ctx.obs)),
        },
        Tool {
            name: "obs_filter_remove",
            title: "Supprimer un filtre",
            description: "Supprime un filtre d'une source.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![("source", string()), ("name", string())], &["source", "name"]),
            run: |args, ctx| {
                task(async move {
                    let payload = json!({ "sourceName": required(&args, "source")?, "filterName": required(&args, "name")? });
                    Ok(ctx.obs.request("RemoveSourceFilter", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_audio_mixer",
            title: "Mélangeur audio",
            description: "Liste toutes les sources audio : volume en dB, sourdine, écoute (monitoring), pistes, balance et décalage.",
            risk: ToolRisk::Read,
            schema: object(vec![], &[]),
            run: |_, ctx| task(audio_mixer(ctx.obs)),
        },
        Tool {
            name: "obs_audio_set",
            title: "Régler l'audio d'une source",
            description: "Change le volume (dB, 0 = nominal, -100 = silence), la sourdine, le monitoring, les pistes, la balance ou le décalage d'une source audio.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("input", string()),
                    ("volumeDb", number_range(Some(-100.0), Some(26.0))),
                    ("muted", boolean()),
                    (
                        "monitor",
                        enumeration(&[
                            "OBS_MONITORING_TYPE_NONE",
                            "OBS_MONITORING_TYPE_MONITOR_ONLY",
                            "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT",
                        ]),
                    ),
                    ("tracks", record_of(boolean()).describe("Pistes de 1 à 6, ex. {\"1\":true,\"2\":false}")),
                    ("balance", number_range(Some(0.0), Some(1.0)).describe("0 gauche, 0.5 centre, 1 droite")),
                    ("syncOffsetMs", integer_range(Some(-950), Some(20000))),
                ],
                &["input"],
            ),
            run: |args, ctx| task(audio_set(args, ctx.obs)),
        },
        Tool {
            name: "obs_audio_levels",
            title: "Niveaux audio en direct",
            description: "Mesure le niveau réel de chaque source audio pendant quelques secondes. Permet de vérifier que le micro capte bien, ou de repérer une source qui sature (crête proche de 0 dB).",
            risk: ToolRisk::Read,
            schema: object(vec![("durationMs", integer_range(Some(200), Some(10000)))], &[]),
            run: |args, ctx| {
                task(async move {
                    let duration = arg_int(&args, "durationMs").map_or(2000, |duration| u64::try_from(duration).unwrap_or(0));
                    let peaks = ctx.obs.sample_volume_meters(Duration::from_millis(duration)).await?;
                    let levels = peaks.into_iter().map(|(name, peak)| {
                        json!({
                            "name": name,
                            "peakDb": if peak > 0.0 { json!(round_tenth(mul_to_db(peak))) } else { Value::Null },
                            "silent": peak <= 0.0,
                        })
                    });
                    Ok(levels.collect())
                })
            },
        },
        Tool {
            name: "obs_media",
            title: "Contrôle média",
            description: "Lit, met en pause, arrête, redémarre ou déplace une source média (vidéo), et donne sa position.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("input", string()),
                    ("action", enumeration(&["status", "play", "pause", "stop", "restart", "next", "previous", "seek"])),
                    ("positionMs", integer_range(Some(0), None).describe("seek : position en millisecondes")),
                ],
                &["input", "action"],
            ),
            run: |args, ctx| {
                task(async move {
                    let obs = &ctx.obs;
                    let input = required(&args, "input")?;
                    match required(&args, "action")? {
                        "seek" => {
                            let Some(position) = arg_int(&args, "positionMs") else {
                                bail!("Indique positionMs.");
                            };
                            obs.request("SetMediaInputCursor", json!({ "inputName": input, "mediaCursor": position })).await?;
                        }
                        "status" => {}
                        action => {
                            let media_action = lookup(MEDIA_ACTIONS, action)?;
                            obs.request("TriggerMediaInputAction", json!({ "inputName": input, "mediaAction": media_action })).await?;
                        }
                    }
                    Ok(obs.request("GetMediaInputStatus", json!({ "inputName": input })).await?)
                })
            },
        },
    ]
}

async fn filter_update(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let source = required(&args, "source")?;
    let name = required(&args, "name")?;
    let new_name = arg_str(&args, "newName");
    if let Some(settings) = arg(&args, "settings") {
        obs.request(
            "SetSourceFilterSettings",
            json!({ "sourceName": source, "filterName": name, "filterSettings": settings, "overlay": true }),
        )
        .await?;
    }
    if let Some(enabled) = arg_bool(&args, "enabled") {
        obs.request("SetSourceFilterEnabled", json!({ "sourceName": source, "filterName": name, "filterEnabled": enabled })).await?;
    }
    if let Some(index) = arg_int(&args, "index") {
        obs.request("SetSourceFilterIndex", json!({ "sourceName": source, "filterName": name, "filterIndex": index })).await?;
    }
    if let Some(new_name) = new_name.filter(|new_name| !new_name.is_empty()) {
        obs.request("SetSourceFilterName", json!({ "sourceName": source, "filterName": name, "newFilterName": new_name })).await?;
    }
    Ok(obs.request("GetSourceFilter", json!({ "sourceName": source, "filterName": new_name.unwrap_or(name) })).await?)
}

async fn audio_mixer(obs: ObsClient) -> anyhow::Result<Value> {
    let list = obs.call("GetInputList", None).await?;
    let inputs = list["inputs"].as_array().map(Vec::as_slice).unwrap_or_default();
    let obs = &obs;
    let results = join_all(inputs.iter().map(|input| async move {
        let target = json!({ "inputName": input["inputName"] });
        let (volume, mute, monitor, tracks, balance, offset) = tokio::try_join!(
            obs.request("GetInputVolume", target.clone()),
            obs.request("GetInputMute", target.clone()),
            obs.request("GetInputAudioMonitorType", target.clone()),
            obs.request("GetInputAudioTracks", target.clone()),
            obs.request("GetInputAudioBalance", target.clone()),
            obs.request("GetInputAudioSyncOffset", target),
        )
        .ok()?; // source sans audio
        Some(json!({
            "name": input["inputName"],
            "kind": input["inputKind"],
            "volumeDb": volume["inputVolumeDb"],
            "muted": mute["inputMuted"],
            "monitor": monitor["monitorType"],
            "tracks": tracks["inputAudioTracks"],
            "balance": balance["inputAudioBalance"],
            "syncOffsetMs": offset["inputAudioSyncOffset"],
        }))
    }))
    .await;
    Ok(results.into_iter().flatten().collect())
}

async fn audio_set(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let input = required(&args, "input")?;
    if let Some(volume) = arg(&args, "volumeDb") {
        obs.request("SetInputVolume", json!({ "inputName": input, "inputVolumeDb": volume })).await?;
    }
    if let Some(muted) = arg_bool(&args, "muted") {
        obs.request("SetInputMute", json!({ "inputName": input, "inputMuted": muted })).await?;
    }
    if let Some(monitor) = arg_str(&args, "monitor").filter(|monitor| !monitor.is_empty()) {
        obs.request("SetInputAudioMonitorType", json!({ "inputName": input, "monitorType": monitor })).await?;
    }
    if let Some(tracks) = arg(&args, "tracks") {
        obs.request("SetInputAudioTracks", json!({ "inputName": input, "inputAudioTracks": tracks })).await?;
    }
    if let Some(balance) = arg(&args, "balance") {
        obs.request("SetInputAudioBalance", json!({ "inputName": input, "inputAudioBalance": balance })).await?;
    }
    if let Some(offset) = arg_int(&args, "syncOffsetMs") {
        obs.request("SetInputAudioSyncOffset", json!({ "inputName": input, "inputAudioSyncOffset": offset })).await?;
    }
    Ok(json!({ "input": input, "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crete_en_decibels_arrondie_comme_math_round() {
        assert_eq!(round_tenth(mul_to_db(1.0)), 0.0);
        assert_eq!(round_tenth(mul_to_db(0.5)), -6.0);
        assert_eq!(round_tenth(-12.35), -12.3);
    }
}
