// Sources navigateur créées dans OBS pour les overlays et les widgets.
use std::collections::HashSet;

use regex::Regex;
use serde_json::{Value, json};

use obscontrol_obs::{ObsClient, ObsError};

/// Préfixe des sources créées par l'application : les autres ne sont jamais modifiées.
pub const OVERLAY_SOURCE_PREFIX: &str = "OBSControl - ";

/// Nom de la source des alertes, la seule à jouer du son.
pub fn alerts_source() -> String {
    format!("{OVERLAY_SOURCE_PREFIX}Alertes")
}

/// obs : le son passe par OBS, donc dans le stream, et par l'écoute, donc dans le casque.
/// desktop : le son sort par Windows, et la capture de l'audio du bureau l'envoie au stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayAudioMode {
    Obs,
    Desktop,
}

fn input_names(list: &Value) -> Vec<String> {
    list["inputs"].as_array().into_iter().flatten().filter_map(|input| input["inputName"].as_str().map(String::from)).collect()
}

fn free_name(base: &str, existing: &[String]) -> String {
    (2..).map(|index| format!("{base} {index}")).find(|candidate| !existing.contains(candidate)).unwrap_or_else(|| base.to_string())
}

/// Ajoute une source navigateur à une scène. Sans effet de double : si la source est déjà dans la scène,
/// seule son adresse est remise à jour. Si elle existe ailleurs, c'est la même source qui est réutilisée.
pub async fn add_browser_overlay(
    obs: &ObsClient,
    scene: &str,
    input_name: &str,
    url: &str,
    width: u32,
    height: u32,
) -> Result<String, ObsError> {
    let inputs = input_names(&obs.request("GetInputList", json!({ "inputKind": "browser_source" })).await?);
    let mut name = input_name.to_string();

    if inputs.iter().any(|existing| existing == input_name) {
        obs.request(
            "SetInputSettings",
            json!({ "inputName": input_name, "inputSettings": { "url": url, "width": width, "height": height }, "overlay": true }),
        )
        .await?;
        let items = obs.request("GetSceneItemList", json!({ "sceneName": scene })).await?;
        if items["sceneItems"].as_array().into_iter().flatten().any(|item| item["sourceName"] == input_name) {
            return Ok(input_name.to_string());
        }
        match obs.request("CreateSceneItem", json!({ "sceneName": scene, "sourceName": input_name, "sceneItemEnabled": true })).await {
            Ok(_) => return Ok(input_name.to_string()),
            // OBS garde en mémoire une source supprimée tant que la scène qui la contient n'a pas été affichée :
            // elle reste listée mais ne peut plus être ajoutée. On en crée une nouvelle à côté.
            Err(ObsError::Request { .. }) => name = free_name(input_name, &inputs),
            Err(error) => return Err(error),
        }
    }

    obs.request(
        "CreateInput",
        json!({
            "sceneName": scene,
            "inputName": name,
            "inputKind": "browser_source",
            "inputSettings": { "url": url, "width": width, "height": height, "reroute_audio": false, "shutdown": false },
            "sceneItemEnabled": true,
        }),
    )
    .await?;
    Ok(name)
}

/// Vrai si OBS enregistre le son du bureau : une écoute y serait capturée une seconde fois et s'entendrait en double.
async fn desktop_audio_is_captured(obs: &ObsClient) -> Result<bool, ObsError> {
    let special = obs.call("GetSpecialInputs", None).await?;
    let captures = input_names(&obs.request("GetInputList", json!({ "inputKind": "wasapi_output_capture" })).await?);
    let mut names: HashSet<String> = captures.into_iter().collect();
    for key in ["desktop1", "desktop2"] {
        if let Some(name) = special[key].as_str() {
            names.insert(name.to_string());
        }
    }
    for input_name in names {
        let muted = obs.request("GetInputMute", json!({ "inputName": input_name })).await?;
        if muted["inputMuted"].as_bool() == Some(false) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Règle la sortie du son d'une source. Le réglage par défaut d'une source navigateur envoie le son à Windows :
/// sans capture du bureau, les spectateurs n'entendraient rien.
pub async fn configure_overlay_audio(obs: &ObsClient, input_name: &str) -> Result<OverlayAudioMode, ObsError> {
    let captured = desktop_audio_is_captured(obs).await?;
    obs.request("SetInputSettings", json!({ "inputName": input_name, "inputSettings": { "reroute_audio": !captured }, "overlay": true }))
        .await?;
    obs.request(
        "SetInputAudioMonitorType",
        json!({ "inputName": input_name, "monitorType": if captured { "OBS_MONITORING_TYPE_NONE" } else { "OBS_MONITORING_TYPE_MONITOR_AND_OUTPUT" } }),
    )
    .await?;
    Ok(if captured { OverlayAudioMode::Desktop } else { OverlayAudioMode::Obs })
}

/// Une source créée par une version sans musique n'a pas ce réglage. Rend le mode choisi, ou None si la source n'existe pas.
pub async fn upgrade_alerts_source_audio(obs: &ObsClient) -> Result<Option<OverlayAudioMode>, ObsError> {
    let inputs = input_names(&obs.request("GetInputList", json!({ "inputKind": "browser_source" })).await?);
    if inputs.iter().any(|name| *name == alerts_source()) {
        return Ok(Some(configure_overlay_audio(obs, &alerts_source()).await?));
    }
    Ok(None)
}

/// Le serveur local change de port si le sien est occupé : les sources déjà en place pointeraient alors
/// vers le vide, sans aucun message. On les rebranche à la connexion. Rend les noms des sources corrigées.
pub async fn repair_overlay_urls(obs: &ObsClient, port: u16) -> Result<Vec<String>, ObsError> {
    let pattern = Regex::new(r"^http://127\.0\.0\.1:(\d+)(/overlay/(?:alerts|chat|widget/[^?#]+))$").expect("regex valide");
    let inputs = input_names(&obs.request("GetInputList", json!({ "inputKind": "browser_source" })).await?);
    let mut repaired = Vec::new();
    for input_name in inputs.into_iter().filter(|name| name.starts_with(OVERLAY_SOURCE_PREFIX)) {
        let settings = obs.request("GetInputSettings", json!({ "inputName": input_name })).await?;
        let url = settings["inputSettings"]["url"].as_str().unwrap_or_default().to_string();
        let Some(captures) = pattern.captures(&url) else { continue };
        if captures[1].parse::<u16>().ok() == Some(port) {
            continue;
        }
        let fixed = format!("http://127.0.0.1:{port}{}", &captures[2]);
        obs.request("SetInputSettings", json!({ "inputName": input_name, "inputSettings": { "url": fixed }, "overlay": true })).await?;
        repaired.push(input_name);
    }
    Ok(repaired)
}
