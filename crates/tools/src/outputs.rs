// Outils de sortie : direct, enregistrement, multistream, réglages.
use anyhow::bail;
use serde_json::{Map, Value, json};

use obscontrol_obs::{ObsClient, redact_secrets};

use crate::general::{arg_int, arg_str, declared_args, extend, lookup, required, task};
use crate::schema::{Describe, boolean, enumeration, integer, integer_range, object, record, string};
use crate::{Tool, ToolRisk};

/// Serveurs d'ingestion par défaut.
pub const PLATFORM_SERVERS: &[(&str, &str)] =
    &[("twitch", "rtmp://live.twitch.tv/app"), ("youtube", "rtmps://a.rtmps.youtube.com:443/live2")];

/// Serveur d'ingestion par défaut d'une plateforme.
pub fn platform_server(name: &str) -> Option<&'static str> {
    PLATFORM_SERVERS.iter().find(|(platform, _)| *platform == name).map(|(_, server)| *server)
}

/// Réglages communs à l'ajout et à la modification d'une destination.
fn destination_fields() -> Vec<(&'static str, Value)> {
    vec![
        ("enabled", boolean().describe("Démarre et s'arrête avec le stream principal (vrai par défaut)")),
        (
            "encoderMode",
            enumeration(&["shared", "dedicated"]).describe(
                "shared : réutilise les encodeurs du stream principal, sans charge en plus. dedicated : encodeurs propres (débit ou résolution différents).",
            ),
        ),
        ("videoEncoder", string().describe("dedicated : identifiant, voir obs_capabilities (encoders)")),
        ("videoBitrate", integer_range(Some(100), Some(200000)).describe("dedicated : débit vidéo en kb/s")),
        ("audioBitrate", integer_range(Some(32), Some(512)).describe("dedicated : débit audio en kb/s")),
        ("audioTrack", integer_range(Some(0), Some(5)).describe("dedicated : piste audio (0 = piste 1)")),
        ("keyintSec", integer_range(Some(1), Some(20)).describe("dedicated : intervalle d'images clés (2 pour Twitch et YouTube)")),
        ("preset", string().describe("dedicated : préréglage de l'encodeur")),
        ("profile", string().describe("dedicated : profil, ex. high")),
        ("width", integer_range(Some(0), None).describe("dedicated : largeur de sortie, avec height")),
        ("height", integer_range(Some(0), None).describe("dedicated : hauteur de sortie, avec width")),
        ("encoderSettings", record().describe("dedicated : réglages bruts de l'encodeur")),
    ]
}

/// Schéma d'une destination : champs propres à l'outil, puis réglages communs.
fn destination_schema(mut properties: Vec<(&'static str, Value)>, required: &[&str]) -> Value {
    properties.extend(destination_fields());
    object(properties, required)
}

/// Retrouve une destination par identifiant, ou par nom sans tenir compte de la casse.
fn resolve_destination_id(list: &Value, reference: &str) -> anyhow::Result<Value> {
    let destinations = list["destinations"].as_array().map(Vec::as_slice).unwrap_or_default();
    let found = destinations.iter().find(|destination| destination["id"].as_str() == Some(reference)).or_else(|| {
        let wanted = reference.to_lowercase();
        destinations.iter().find(|destination| destination["name"].as_str().is_some_and(|name| name.to_lowercase() == wanted))
    });
    match found {
        Some(destination) => Ok(destination["id"].clone()),
        None => {
            let names: Vec<&str> = destinations.iter().filter_map(|destination| destination["name"].as_str()).collect();
            let existing = if names.is_empty() { "aucune".to_string() } else { names.join(", ") };
            bail!("Destination introuvable : {reference}. Existantes : {existing}.")
        }
    }
}

const RECORD_REQUESTS: &[(&str, &str)] =
    &[("start", "StartRecord"), ("stop", "StopRecord"), ("pause", "PauseRecord"), ("resume", "ResumeRecord"), ("split", "SplitRecordFile")];

const REPLAY_REQUESTS: &[(&str, &str)] = &[("start", "StartReplayBuffer"), ("stop", "StopReplayBuffer"), ("save", "SaveReplayBuffer")];

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "obs_stream_start",
            title: "Lancer le direct",
            description: "Lance le direct : le stream principal et toutes les destinations multistream actives partent ensemble. C'est public : ne l'appelle que si l'utilisateur le demande clairement.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![], &[]),
            run: |_, ctx| {
                task(async move {
                    if ctx.obs.has_plugin().await? {
                        return Ok(ctx.obs.vendor("start_all", Value::Null).await?);
                    }
                    ctx.obs.call("StartStream", None).await?;
                    Ok(json!({ "mainStarting": true, "multistream": "plugin natif non chargé : stream principal seul" }))
                })
            },
        },
        Tool {
            name: "obs_stream_stop",
            title: "Arrêter le direct",
            description: "Arrête le direct partout : stream principal et toutes les destinations. Ne l'appelle que si l'utilisateur le demande clairement.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![], &[]),
            run: |_, ctx| {
                task(async move {
                    if ctx.obs.has_plugin().await? {
                        return Ok(ctx.obs.vendor("stop_all", json!({ "includeMain": true })).await?);
                    }
                    Ok(ctx.obs.call("StopStream", None).await?)
                })
            },
        },
        Tool {
            name: "obs_stream_service",
            title: "Service du stream principal",
            description: "Montre le service et le serveur du stream principal (la clé est masquée). Pour changer de clé, l'utilisateur passe par l'application OBSControl.",
            risk: ToolRisk::Read,
            schema: object(vec![], &[]),
            run: |_, ctx| task(async move { Ok(redact_secrets(&ctx.obs.call("GetStreamServiceSettings", None).await?)) }),
        },
        Tool {
            name: "obs_record",
            title: "Enregistrement",
            description: "Contrôle l'enregistrement local : start, stop, pause, resume, split (découpe le fichier), chapter (ajoute un chapitre), status.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("action", enumeration(&["status", "start", "stop", "pause", "resume", "split", "chapter"])),
                    ("chapterName", string()),
                ],
                &["action"],
            ),
            run: |args, ctx| task(record_action(args, ctx.obs)),
        },
        Tool {
            name: "obs_replay_buffer",
            title: "Tampon de relecture",
            description: "Contrôle le tampon de relecture : start, stop, save (enregistre les dernières secondes), status.",
            risk: ToolRisk::Write,
            schema: object(vec![("action", enumeration(&["status", "start", "stop", "save"]))], &["action"]),
            run: |args, ctx| {
                task(async move {
                    let action = required(&args, "action")?;
                    if action != "status" {
                        ctx.obs.call(lookup(REPLAY_REQUESTS, action)?, None).await?;
                    }
                    Ok(ctx.obs.call("GetReplayBufferStatus", None).await?)
                })
            },
        },
        Tool {
            name: "obs_virtual_cam",
            title: "Caméra virtuelle",
            description: "Démarre, arrête ou lit l'état de la caméra virtuelle.",
            risk: ToolRisk::Write,
            schema: object(vec![("action", enumeration(&["status", "start", "stop"]))], &["action"]),
            run: |args, ctx| {
                task(async move {
                    match required(&args, "action")? {
                        "start" => {
                            ctx.obs.call("StartVirtualCam", None).await?;
                        }
                        "stop" => {
                            ctx.obs.call("StopVirtualCam", None).await?;
                        }
                        _ => {}
                    }
                    Ok(ctx.obs.call("GetVirtualCamStatus", None).await?)
                })
            },
        },
        Tool {
            name: "obs_hotkeys",
            title: "Raccourcis",
            description: "Liste les raccourcis d'OBS ou en déclenche un par son nom.",
            risk: ToolRisk::Write,
            schema: object(vec![("action", enumeration(&["list", "trigger"])), ("name", string())], &["action"]),
            run: |args, ctx| {
                task(async move {
                    if required(&args, "action")? == "list" {
                        return Ok(ctx.obs.call("GetHotkeyList", None).await?);
                    }
                    let Some(name) = arg_str(&args, "name").filter(|name| !name.is_empty()) else {
                        bail!("Indique le nom du raccourci.");
                    };
                    Ok(ctx.obs.request("TriggerHotkeyByName", json!({ "hotkeyName": name })).await?)
                })
            },
        },
        Tool {
            name: "obs_video_settings",
            title: "Réglages vidéo",
            description: "Lit ou change la résolution du canevas, la résolution de sortie et les images par seconde. Impossible pendant un direct ou un enregistrement.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("baseWidth", integer()),
                    ("baseHeight", integer()),
                    ("outputWidth", integer()),
                    ("outputHeight", integer()),
                    ("fps", integer_range(Some(1), Some(240))),
                ],
                &[],
            ),
            run: |args, ctx| {
                task(async move {
                    let mut change = Map::new();
                    for name in ["baseWidth", "baseHeight", "outputWidth", "outputHeight"] {
                        if let Some(value) = arg_int(&args, name).filter(|value| *value != 0) {
                            change.insert(name.into(), json!(value));
                        }
                    }
                    if let Some(fps) = arg_int(&args, "fps").filter(|fps| *fps != 0) {
                        change.insert("fpsNumerator".into(), json!(fps));
                        change.insert("fpsDenominator".into(), json!(1));
                    }
                    if !change.is_empty() {
                        ctx.obs.request("SetVideoSettings", Value::Object(change)).await?;
                    }
                    Ok(ctx.obs.call("GetVideoSettings", None).await?)
                })
            },
        },
        Tool {
            name: "obs_profiles",
            title: "Profils et collections de scènes",
            description: "Liste, change, crée ou supprime un profil (réglages d'encodage) ou une collection de scènes. Changer de collection remplace toutes les scènes affichées.",
            risk: ToolRisk::Sensitive,
            schema: object(
                vec![
                    ("type", enumeration(&["profile", "scene_collection"])),
                    ("action", enumeration(&["list", "switch", "create", "remove"])),
                    ("name", string()),
                ],
                &["type", "action"],
            ),
            run: |args, ctx| task(profiles(args, ctx.obs)),
        },
        Tool {
            name: "multistream_status",
            title: "État du multistream",
            description: "Donne l'état du stream principal et de chaque destination (Twitch, YouTube...) : statut, débit, images perdues, erreur éventuelle. Les clés ne sont jamais renvoyées.",
            risk: ToolRisk::Read,
            schema: object(vec![], &[]),
            run: |_, ctx| task(async move { Ok(ctx.obs.vendor("list_destinations", Value::Null).await?) }),
        },
        Tool {
            name: "multistream_destination_add",
            title: "Ajouter une destination",
            description: "Ajoute une destination de multistream. Pour des raisons de sécurité, la clé de stream ne passe jamais par cet outil : demande à l'utilisateur de la saisir dans l'application OBSControl (onglet Multistream).",
            risk: ToolRisk::Write,
            schema: destination_schema(
                vec![
                    ("name", string()),
                    ("platform", enumeration(&["twitch", "youtube", "custom"]).describe("Choisit le serveur par défaut")),
                    ("server", string().describe("URL rtmp:// ou rtmps:// (obligatoire pour custom)")),
                ],
                &["name", "platform"],
            ),
            run: |args, ctx| {
                task(async move {
                    let platform = required(&args, "platform")?;
                    let server = arg_str(&args, "server").or_else(|| platform_server(platform));
                    let Some(server) = server.filter(|server| !server.is_empty()) else {
                        bail!("Indique le serveur RTMP de cette destination.");
                    };
                    let mut payload = json!({ "platform": platform, "server": server });
                    extend(&mut payload, declared_args("multistream_destination_add", &args), &["platform", "server"]);
                    Ok(ctx.obs.vendor("add_destination", payload).await?)
                })
            },
        },
        Tool {
            name: "multistream_destination_update",
            title: "Modifier une destination",
            description: "Modifie une destination. Pendant le direct, seuls name et enabled peuvent changer. La clé se change dans l'application OBSControl.",
            risk: ToolRisk::Write,
            schema: destination_schema(
                vec![("destination", string().describe("Nom ou identifiant")), ("name", string()), ("server", string())],
                &["destination"],
            ),
            run: |args, ctx| {
                task(async move {
                    let list = ctx.obs.vendor("list_destinations", Value::Null).await?;
                    let mut payload = json!({ "id": resolve_destination_id(&list, required(&args, "destination")?)? });
                    extend(&mut payload, declared_args("multistream_destination_update", &args), &["destination"]);
                    Ok(ctx.obs.vendor("update_destination", payload).await?)
                })
            },
        },
        Tool {
            name: "multistream_destination_remove",
            title: "Supprimer une destination",
            description: "Supprime une destination et sa clé enregistrée. La coupe si elle est en direct.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![("destination", string().describe("Nom ou identifiant"))], &["destination"]),
            run: |args, ctx| {
                task(async move {
                    let list = ctx.obs.vendor("list_destinations", Value::Null).await?;
                    let id = resolve_destination_id(&list, required(&args, "destination")?)?;
                    Ok(ctx.obs.vendor("remove_destination", json!({ "id": id })).await?)
                })
            },
        },
        Tool {
            name: "multistream_toggle",
            title: "Démarrer ou couper une destination",
            description: "Démarre ou coupe une seule destination sans toucher au reste du direct. Une destination en encodeur partagé exige que le stream principal soit lancé. Pour tout lancer, utilise obs_stream_start.",
            risk: ToolRisk::Sensitive,
            schema: object(
                vec![("destination", string().describe("Nom ou identifiant")), ("action", enumeration(&["start", "stop"]))],
                &["destination", "action"],
            ),
            run: |args, ctx| {
                task(async move {
                    let obs = &ctx.obs;
                    let list = obs.vendor("list_destinations", Value::Null).await?;
                    let id = resolve_destination_id(&list, required(&args, "destination")?)?;
                    let request = if required(&args, "action")? == "start" { "start_destination" } else { "stop_destination" };
                    obs.vendor(request, json!({ "id": id })).await?;
                    Ok(obs.vendor("list_destinations", Value::Null).await?)
                })
            },
        },
    ]
}

async fn record_action(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let result = match required(&args, "action")? {
        "status" => json!({}),
        "chapter" => {
            let data = match arg_str(&args, "chapterName").filter(|name| !name.is_empty()) {
                Some(name) => json!({ "chapterName": name }),
                None => json!({}),
            };
            obs.request("CreateRecordChapter", data).await?
        }
        action => obs.call(lookup(RECORD_REQUESTS, action)?, None).await?,
    };
    let mut answer = Map::new();
    // Une requête sans réponse ne laisse pas de champ result, comme en TS.
    if !result.is_null() {
        answer.insert("result".into(), result);
    }
    answer.insert("status".into(), obs.call("GetRecordStatus", None).await?);
    Ok(Value::Object(answer))
}

async fn profiles(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let action = required(&args, "action")?;
    let name = arg_str(&args, "name").filter(|name| !name.is_empty());
    if action != "list" && name.is_none() {
        bail!("Indique le nom.");
    }
    if required(&args, "type")? == "profile" {
        let request = match action {
            "switch" => Some("SetCurrentProfile"),
            "create" => Some("CreateProfile"),
            "remove" => Some("RemoveProfile"),
            _ => None,
        };
        if let Some(request) = request {
            obs.request(request, json!({ "profileName": name })).await?;
        }
        return Ok(obs.call("GetProfileList", None).await?);
    }
    if action == "remove" {
        bail!("OBS ne permet pas de supprimer une collection de scènes à distance : fais-le dans le menu Collection de scènes.");
    }
    let request = match action {
        "switch" => Some("SetCurrentSceneCollection"),
        "create" => Some("CreateSceneCollection"),
        _ => None,
    };
    if let Some(request) = request {
        obs.request(request, json!({ "sceneCollectionName": name })).await?;
    }
    Ok(obs.call("GetSceneCollectionList", None).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serveurs_par_defaut() {
        assert_eq!(platform_server("twitch"), Some("rtmp://live.twitch.tv/app"));
        assert_eq!(platform_server("youtube"), Some("rtmps://a.rtmps.youtube.com:443/live2"));
        assert_eq!(platform_server("custom"), None);
    }

    #[test]
    fn retrouve_une_destination_par_identifiant_ou_par_nom() {
        let list = json!({ "destinations": [{ "id": "a1", "name": "YouTube" }, { "id": "b2", "name": "Kick" }] });
        assert_eq!(resolve_destination_id(&list, "b2").unwrap(), json!("b2"));
        assert_eq!(resolve_destination_id(&list, "youtube").unwrap(), json!("a1"));
        let error = resolve_destination_id(&list, "Twitch").unwrap_err().to_string();
        assert_eq!(error, "Destination introuvable : Twitch. Existantes : YouTube, Kick.");
        let empty = resolve_destination_id(&json!({ "destinations": [] }), "x").unwrap_err().to_string();
        assert_eq!(empty, "Destination introuvable : x. Existantes : aucune.");
    }
}
