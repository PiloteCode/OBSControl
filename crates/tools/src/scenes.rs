// Outils de scènes, d'éléments de scène et de transitions.
use anyhow::bail;
use futures_util::future::try_join_all;
use serde_json::{Value, json};

use obscontrol_obs::{ObsClient, ObsError};

use crate::general::{arg, arg_bool, arg_int, arg_str, as_int, declared_args, extend, required, task};
use crate::schema::{Describe, any_of, array, boolean, enumeration, integer, integer_range, number_range, object, record, string};
use crate::{Tool, ToolRisk};

/// Coin ou bord de référence d'un placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

impl Anchor {
    pub const ALL: [Anchor; 9] = [
        Anchor::TopLeft,
        Anchor::TopCenter,
        Anchor::TopRight,
        Anchor::CenterLeft,
        Anchor::Center,
        Anchor::CenterRight,
        Anchor::BottomLeft,
        Anchor::BottomCenter,
        Anchor::BottomRight,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top_left",
            Anchor::TopCenter => "top_center",
            Anchor::TopRight => "top_right",
            Anchor::CenterLeft => "center_left",
            Anchor::Center => "center",
            Anchor::CenterRight => "center_right",
            Anchor::BottomLeft => "bottom_left",
            Anchor::BottomCenter => "bottom_center",
            Anchor::BottomRight => "bottom_right",
        }
    }

    pub fn parse(name: &str) -> Option<Anchor> {
        Anchor::ALL.into_iter().find(|anchor| anchor.as_str() == name)
    }
}

/// Adaptation au canevas entier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Remplit le canevas en recadrant visuellement.
    Cover,
    /// Tient entier dans le canevas.
    Contain,
    /// Déforme pour remplir.
    Stretch,
}

impl Fit {
    pub const ALL: [Fit; 3] = [Fit::Cover, Fit::Contain, Fit::Stretch];

    pub fn as_str(self) -> &'static str {
        match self {
            Fit::Cover => "cover",
            Fit::Contain => "contain",
            Fit::Stretch => "stretch",
        }
    }

    pub fn parse(name: &str) -> Option<Fit> {
        Fit::ALL.into_iter().find(|fit| fit.as_str() == name)
    }
}

/// Alignement OBS : gauche + haut, pour que la position désigne le coin supérieur gauche.
const ALIGN_TOP_LEFT: i64 = 5;

/// Consigne de placement lisible.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Placement {
    pub anchor: Option<Anchor>,
    /// Largeur ciblée, en % du canevas.
    pub width_pct: Option<f64>,
    /// Hauteur ciblée, en % du canevas. Avec width_pct : l'image est déformée pour remplir.
    pub height_pct: Option<f64>,
    /// Marge en pixels depuis le bord d'ancrage.
    pub margin: Option<f64>,
    /// cover remplit le canevas en recadrant visuellement ; contain tient entier dedans.
    pub fit: Option<Fit>,
}

impl Placement {
    /// Lit la consigne reçue par un outil (champ place, déjà validé).
    pub fn from_value(value: &Value) -> Placement {
        let number = |name: &str| arg(value, name).and_then(Value::as_f64);
        Placement {
            anchor: arg_str(value, "anchor").and_then(Anchor::parse),
            width_pct: number("widthPct"),
            height_pct: number("heightPct"),
            margin: number("margin"),
            fit: arg_str(value, "fit").and_then(Fit::parse),
        }
    }
}

/// Transformation calculée : position du coin supérieur gauche et échelle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacementTransform {
    pub position_x: f64,
    pub position_y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

/// Calcule une transformation à partir d'une consigne lisible. Fonction pure, testée unitairement.
/// `canvas` et `source` : (largeur, hauteur) ; `scale` : échelle actuelle de l'élément (x, y).
pub fn compute_placement(
    placement: &Placement,
    canvas: (f64, f64),
    source: (f64, f64),
    scale: (f64, f64),
) -> anyhow::Result<PlacementTransform> {
    let (canvas_width, canvas_height) = canvas;
    let (source_width, source_height) = source;
    if source_width <= 0.0 || source_height <= 0.0 {
        bail!("Cette source n'a pas de taille (audio seul, ou pas encore chargée) : impossible de la placer.");
    }

    let (mut scale_x, mut scale_y) = scale;
    if let Some(fit) = placement.fit {
        let ratio_x = canvas_width / source_width;
        let ratio_y = canvas_height / source_height;
        (scale_x, scale_y) = match fit {
            Fit::Stretch => (ratio_x, ratio_y),
            Fit::Cover => (ratio_x.max(ratio_y), ratio_x.max(ratio_y)),
            Fit::Contain => (ratio_x.min(ratio_y), ratio_x.min(ratio_y)),
        };
    } else {
        match (placement.width_pct, placement.height_pct) {
            (Some(width), Some(height)) => {
                scale_x = canvas_width * width / 100.0 / source_width;
                scale_y = canvas_height * height / 100.0 / source_height;
            }
            (Some(width), None) => {
                scale_x = canvas_width * width / 100.0 / source_width;
                scale_y = scale_x;
            }
            (None, Some(height)) => {
                scale_x = canvas_height * height / 100.0 / source_height;
                scale_y = scale_x;
            }
            (None, None) => {}
        }
    }

    let final_width = source_width * scale_x;
    let final_height = source_height * scale_y;
    let margin = placement.margin.unwrap_or(0.0);
    let anchor = placement.anchor.unwrap_or(if placement.fit.is_some() { Anchor::Center } else { Anchor::TopLeft });

    let position_x = match anchor {
        Anchor::TopCenter | Anchor::Center | Anchor::BottomCenter => (canvas_width - final_width) / 2.0,
        Anchor::TopRight | Anchor::CenterRight | Anchor::BottomRight => canvas_width - final_width - margin,
        Anchor::TopLeft | Anchor::CenterLeft | Anchor::BottomLeft => margin,
    };
    let position_y = match anchor {
        Anchor::CenterLeft | Anchor::Center | Anchor::CenterRight => (canvas_height - final_height) / 2.0,
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => canvas_height - final_height - margin,
        Anchor::TopLeft | Anchor::TopCenter | Anchor::TopRight => margin,
    };

    Ok(PlacementTransform { position_x, position_y, scale_x, scale_y })
}

/// Accepte un identifiant numérique ou le nom de la source.
pub(crate) async fn resolve_item_id(obs: &ObsClient, scene: &str, item: &Value) -> anyhow::Result<i64> {
    if let Some(id) = as_int(item) {
        return Ok(id);
    }
    let response = obs.request("GetSceneItemId", json!({ "sceneName": scene, "sourceName": item.as_str().unwrap_or_default() })).await?;
    Ok(response["sceneItemId"].as_i64().unwrap_or_default())
}

fn item_reference() -> Value {
    any_of(vec![integer(), string()]).describe("Identifiant de l'élément ou nom de la source")
}

fn placement_schema() -> Value {
    object(
        vec![
            ("anchor", enumeration(&Anchor::ALL.map(Anchor::as_str)).describe("Coin ou bord de référence")),
            ("widthPct", number_range(Some(0.1), Some(1000.0)).describe("Largeur en % du canevas (proportions conservées)")),
            ("heightPct", number_range(Some(0.1), Some(1000.0)).describe("Hauteur en % du canevas")),
            ("margin", number_range(Some(0.0), None).describe("Marge en pixels depuis le bord d'ancrage")),
            ("fit", enumeration(&Fit::ALL.map(Fit::as_str)).describe("Adapte au canevas entier")),
        ],
        &[],
    )
    .describe("Placement simple, sans calcul : préfère-le à transform")
}

async fn apply_placement(obs: &ObsClient, scene: &str, item_id: i64, placement: &Placement) -> anyhow::Result<()> {
    let (video, transform) = tokio::try_join!(
        obs.call("GetVideoSettings", None),
        obs.request("GetSceneItemTransform", json!({ "sceneName": scene, "sceneItemId": item_id })),
    )?;
    let transform = &transform["sceneItemTransform"];
    let number = |value: &Value, name: &str| value[name].as_f64().unwrap_or(0.0);
    let computed = compute_placement(
        placement,
        (number(&video, "baseWidth"), number(&video, "baseHeight")),
        (number(transform, "sourceWidth"), number(transform, "sourceHeight")),
        (number(transform, "scaleX"), number(transform, "scaleY")),
    )?;
    obs.request(
        "SetSceneItemTransform",
        json!({
            "sceneName": scene,
            "sceneItemId": item_id,
            "sceneItemTransform": {
                "positionX": computed.position_x,
                "positionY": computed.position_y,
                "scaleX": computed.scale_x,
                "scaleY": computed.scale_y,
                "alignment": ALIGN_TOP_LEFT,
                "boundsType": "OBS_BOUNDS_NONE",
            },
        }),
    )
    .await?;
    Ok(())
}

pub(crate) fn tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "obs_scenes",
            title: "Liste des scènes",
            description: "Liste les scènes, la scène en direct et celle en aperçu. includeItems ajoute le contenu de chaque scène.",
            risk: ToolRisk::Read,
            schema: object(vec![("includeItems", boolean())], &[]),
            run: |args, ctx| task(scenes(args, ctx.obs)),
        },
        Tool {
            name: "obs_scene_switch",
            title: "Changer de scène",
            description: "Passe à une scène, avec la transition courante. preview=true la met en aperçu (mode studio) sans toucher au direct.",
            risk: ToolRisk::Write,
            schema: object(vec![("scene", string()), ("preview", boolean())], &["scene"]),
            run: |args, ctx| {
                task(async move {
                    let scene = required(&args, "scene")?;
                    let preview = arg_bool(&args, "preview").unwrap_or(false);
                    let request = if preview { "SetCurrentPreviewScene" } else { "SetCurrentProgramScene" };
                    ctx.obs.request(request, json!({ "sceneName": scene })).await?;
                    Ok(json!({ "current": scene, "preview": preview }))
                })
            },
        },
        Tool {
            name: "obs_scene_create",
            title: "Créer une scène",
            description: "Crée une scène vide.",
            risk: ToolRisk::Write,
            schema: object(vec![("scene", string())], &["scene"]),
            run: |args, ctx| {
                task(async move { Ok(ctx.obs.request("CreateScene", json!({ "sceneName": required(&args, "scene")? })).await?) })
            },
        },
        Tool {
            name: "obs_scene_rename",
            title: "Renommer une scène",
            description: "Renomme une scène.",
            risk: ToolRisk::Write,
            schema: object(vec![("scene", string()), ("newName", string())], &["scene", "newName"]),
            run: |args, ctx| {
                task(async move {
                    let payload = json!({ "sceneName": required(&args, "scene")?, "newSceneName": required(&args, "newName")? });
                    Ok(ctx.obs.request("SetSceneName", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_scene_remove",
            title: "Supprimer une scène",
            description: "Supprime définitivement une scène. Les sources qu'elle seule utilisait disparaissent aussi.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![("scene", string())], &["scene"]),
            run: |args, ctx| {
                task(async move { Ok(ctx.obs.request("RemoveScene", json!({ "sceneName": required(&args, "scene")? })).await?) })
            },
        },
        Tool {
            name: "obs_items",
            title: "Éléments d'une scène",
            description: "Détaille les éléments d'une scène ou d'un groupe : identifiant, source, visibilité, verrou, ordre et transformation complète.",
            risk: ToolRisk::Read,
            schema: object(vec![("scene", string()), ("group", boolean().describe("Vrai si « scene » est un groupe"))], &["scene"]),
            run: |args, ctx| {
                task(async move {
                    let request = if arg_bool(&args, "group").unwrap_or(false) { "GetGroupSceneItemList" } else { "GetSceneItemList" };
                    let response = ctx.obs.request(request, json!({ "sceneName": required(&args, "scene")? })).await?;
                    Ok(response["sceneItems"].clone())
                })
            },
        },
        Tool {
            name: "obs_item_add",
            title: "Ajouter une source à une scène",
            description: "Ajoute une source déjà existante à une scène (pour en créer une nouvelle, utilise obs_input_create). L'élément créé en haut de la pile peut être placé avec place.",
            risk: ToolRisk::Write,
            schema: object(
                vec![("scene", string()), ("source", string()), ("enabled", boolean()), ("place", placement_schema())],
                &["scene", "source"],
            ),
            run: |args, ctx| {
                task(async move {
                    let scene = required(&args, "scene")?;
                    let payload = json!({
                        "sceneName": scene,
                        "sourceName": required(&args, "source")?,
                        "sceneItemEnabled": arg_bool(&args, "enabled").unwrap_or(true),
                    });
                    let created = ctx.obs.request("CreateSceneItem", payload).await?;
                    let item_id = created["sceneItemId"].as_i64().unwrap_or_default();
                    if let Some(place) = arg(&args, "place") {
                        apply_placement(&ctx.obs, scene, item_id, &Placement::from_value(place)).await?;
                    }
                    Ok(json!({ "sceneItemId": created["sceneItemId"] }))
                })
            },
        },
        Tool {
            name: "obs_item_update",
            title: "Modifier un élément de scène",
            description: "Modifie un élément : visibilité, verrou, ordre (index, 0 = tout en bas), mode de fusion, placement simple (place) ou transformation brute (transform : positionX, positionY, scaleX, scaleY, rotation, cropLeft, cropTop, cropRight, cropBottom, alignment, boundsType, boundsWidth, boundsHeight, boundsAlignment).",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("scene", string()),
                    ("item", item_reference()),
                    ("enabled", boolean()),
                    ("locked", boolean()),
                    ("index", integer_range(Some(0), None)),
                    (
                        "blendMode",
                        enumeration(&[
                            "OBS_BLEND_NORMAL",
                            "OBS_BLEND_ADDITIVE",
                            "OBS_BLEND_SUBTRACT",
                            "OBS_BLEND_SCREEN",
                            "OBS_BLEND_MULTIPLY",
                            "OBS_BLEND_LIGHTEN",
                            "OBS_BLEND_DARKEN",
                        ]),
                    ),
                    ("place", placement_schema()),
                    ("transform", record()),
                ],
                &["scene", "item"],
            ),
            run: |args, ctx| task(item_update(args, ctx.obs)),
        },
        Tool {
            name: "obs_item_remove",
            title: "Retirer un élément de scène",
            description: "Retire un élément d'une scène. La source continue d'exister si une autre scène l'utilise.",
            risk: ToolRisk::Sensitive,
            schema: object(vec![("scene", string()), ("item", item_reference())], &["scene", "item"]),
            run: |args, ctx| {
                task(async move {
                    let scene = required(&args, "scene")?;
                    let item_id = resolve_item_id(&ctx.obs, scene, arg(&args, "item").unwrap_or(&Value::Null)).await?;
                    ctx.obs.request("RemoveSceneItem", json!({ "sceneName": scene, "sceneItemId": item_id })).await?;
                    Ok(json!({ "removed": item_id }))
                })
            },
        },
        Tool {
            name: "obs_item_advanced",
            title: "Réglages avancés d'un élément",
            description: "Réglages hors protocole WebSocket : filtre de mise à l'échelle (disable, point, bilinear, bicubic, lanczos, area) et transitions d'apparition/disparition. Nécessite le plugin natif.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("scene", string()),
                    ("item", item_reference()),
                    ("scaleFilter", enumeration(&["disable", "point", "bilinear", "bicubic", "lanczos", "area"])),
                    (
                        "showTransition",
                        object(
                            vec![
                                ("kind", string().describe("ex. fade_transition, vide pour retirer")),
                                ("durationMs", integer()),
                                ("settings", record()),
                            ],
                            &["kind"],
                        ),
                    ),
                    ("hideTransition", object(vec![("kind", string()), ("durationMs", integer()), ("settings", record())], &["kind"])),
                ],
                &["scene", "item"],
            ),
            run: |args, ctx| {
                task(async move {
                    let scene = required(&args, "scene")?;
                    let item_id = resolve_item_id(&ctx.obs, scene, arg(&args, "item").unwrap_or(&Value::Null)).await?;
                    let mut payload = json!({ "scene": scene, "sceneItemId": item_id });
                    extend(&mut payload, declared_args("obs_item_advanced", &args), &["scene", "item"]);
                    Ok(ctx.obs.vendor("set_item_advanced", payload).await?)
                })
            },
        },
        Tool {
            name: "obs_group",
            title: "Groupes",
            description: "Crée un groupe (avec éventuellement des éléments existants) ou le dissout. Le protocole WebSocket ne sait pas le faire : nécessite le plugin natif.",
            risk: ToolRisk::Write,
            schema: object(
                vec![
                    ("action", enumeration(&["create", "ungroup"])),
                    ("scene", string()),
                    ("name", string().describe("create : nom du nouveau groupe")),
                    ("items", array(item_reference()).describe("create : éléments à y placer")),
                    ("group", item_reference().describe("ungroup : groupe à dissoudre")),
                ],
                &["action", "scene"],
            ),
            run: |args, ctx| task(group(args, ctx.obs)),
        },
        Tool {
            name: "obs_transitions",
            title: "Transitions",
            description: "Liste les transitions disponibles, la transition courante et sa durée.",
            risk: ToolRisk::Read,
            schema: object(vec![], &[]),
            run: |_, ctx| task(async move { Ok(ctx.obs.call("GetSceneTransitionList", None).await?) }),
        },
        Tool {
            name: "obs_transition_set",
            title: "Régler la transition",
            description: "Change la transition courante, sa durée et ses réglages. Une transition doit déjà exister dans OBS pour être choisie : ni le protocole ni l'API des plugins ne permettent d'en ajouter à la liste. Si elle manque, demande à l'utilisateur de l'ajouter dans le dock Transitions de scène (+), puis configure-la ici.",
            risk: ToolRisk::Write,
            schema: object(vec![("name", string()), ("durationMs", integer_range(Some(50), Some(20000))), ("settings", record())], &[]),
            run: |args, ctx| {
                task(async move {
                    let obs = &ctx.obs;
                    if let Some(name) = arg_str(&args, "name").filter(|name| !name.is_empty()) {
                        obs.request("SetCurrentSceneTransition", json!({ "transitionName": name })).await?;
                    }
                    if let Some(duration) = arg_int(&args, "durationMs").filter(|duration| *duration != 0) {
                        obs.request("SetCurrentSceneTransitionDuration", json!({ "transitionDuration": duration })).await?;
                    }
                    if let Some(settings) = arg(&args, "settings") {
                        obs.request("SetCurrentSceneTransitionSettings", json!({ "transitionSettings": settings, "overlay": true }))
                            .await?;
                    }
                    Ok(obs.call("GetCurrentSceneTransition", None).await?)
                })
            },
        },
        Tool {
            name: "obs_transition_trigger",
            title: "Lancer la transition",
            description: "Mode studio : envoie l'aperçu vers le direct.",
            risk: ToolRisk::Write,
            schema: object(vec![], &[]),
            run: |_, ctx| task(async move { Ok(ctx.obs.call("TriggerStudioModeTransition", None).await?) }),
        },
        Tool {
            name: "obs_studio_mode",
            title: "Mode studio",
            description: "Active ou désactive le mode studio (aperçu séparé du direct).",
            risk: ToolRisk::Write,
            schema: object(vec![("enabled", boolean())], &["enabled"]),
            run: |args, ctx| {
                task(async move {
                    let enabled = arg_bool(&args, "enabled").unwrap_or_default();
                    Ok(ctx.obs.request("SetStudioModeEnabled", json!({ "studioModeEnabled": enabled })).await?)
                })
            },
        },
    ]
}

async fn scenes(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let list = obs.call("GetSceneList", None).await?;
    let mut names: Vec<String> =
        list["scenes"].as_array().into_iter().flatten().filter_map(|scene| scene["sceneName"].as_str().map(String::from)).collect();
    names.reverse();
    let current = &list["currentProgramSceneName"];
    let preview = &list["currentPreviewSceneName"];
    if !arg_bool(&args, "includeItems").unwrap_or(false) {
        return Ok(json!({ "current": current, "preview": preview, "scenes": names }));
    }
    let obs = &obs;
    let scenes = try_join_all(names.iter().map(|name| async move {
        let response = obs.request("GetSceneItemList", json!({ "sceneName": name })).await?;
        let items: Vec<Value> = response["sceneItems"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                json!({
                    "id": item["sceneItemId"],
                    "source": item["sourceName"],
                    "kind": arg(item, "inputKind").unwrap_or(&item["sourceType"]),
                    "enabled": item["sceneItemEnabled"],
                })
            })
            .collect();
        Ok::<Value, ObsError>(json!({ "name": name, "items": items }))
    }))
    .await?;
    Ok(json!({ "current": current, "preview": preview, "scenes": scenes }))
}

async fn item_update(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let scene = required(&args, "scene")?;
    let item_id = resolve_item_id(&obs, scene, arg(&args, "item").unwrap_or(&Value::Null)).await?;
    let target = |extra: Value| {
        let mut payload = json!({ "sceneName": scene, "sceneItemId": item_id });
        extend(&mut payload, extra, &[]);
        payload
    };
    if let Some(transform) = arg(&args, "transform") {
        obs.request("SetSceneItemTransform", target(json!({ "sceneItemTransform": transform }))).await?;
    }
    if let Some(place) = arg(&args, "place") {
        apply_placement(&obs, scene, item_id, &Placement::from_value(place)).await?;
    }
    if let Some(enabled) = arg_bool(&args, "enabled") {
        obs.request("SetSceneItemEnabled", target(json!({ "sceneItemEnabled": enabled }))).await?;
    }
    if let Some(locked) = arg_bool(&args, "locked") {
        obs.request("SetSceneItemLocked", target(json!({ "sceneItemLocked": locked }))).await?;
    }
    if let Some(index) = arg_int(&args, "index") {
        obs.request("SetSceneItemIndex", target(json!({ "sceneItemIndex": index }))).await?;
    }
    if let Some(blend_mode) = arg_str(&args, "blendMode").filter(|mode| !mode.is_empty()) {
        obs.request("SetSceneItemBlendMode", target(json!({ "sceneItemBlendMode": blend_mode }))).await?;
    }
    let response = obs.request("GetSceneItemTransform", target(json!({}))).await?;
    Ok(json!({ "sceneItemId": item_id, "transform": response["sceneItemTransform"] }))
}

async fn group(args: Value, obs: ObsClient) -> anyhow::Result<Value> {
    let scene = required(&args, "scene")?;
    if required(&args, "action")? == "create" {
        let Some(name) = arg_str(&args, "name").filter(|name| !name.is_empty()) else {
            bail!("Indique le nom du groupe.");
        };
        let items = arg(&args, "items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let ids = try_join_all(items.iter().map(|item| resolve_item_id(&obs, scene, item))).await?;
        let ids: Vec<Value> = ids.into_iter().map(|id| json!({ "id": id })).collect();
        return Ok(obs.vendor("create_group", json!({ "scene": scene, "name": name, "sceneItemIds": ids })).await?);
    }
    let Some(group) = arg(&args, "group") else {
        bail!("Indique le groupe à dissoudre.");
    };
    let item_id = resolve_item_id(&obs, scene, group).await?;
    Ok(obs.vendor("ungroup", json!({ "scene": scene, "sceneItemId": item_id })).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f64, f64) = (1920.0, 1080.0);
    const SOURCE: (f64, f64) = (1000.0, 500.0);
    const CURRENT: (f64, f64) = (1.0, 1.0);

    fn place(placement: Placement, source: (f64, f64), scale: (f64, f64)) -> PlacementTransform {
        compute_placement(&placement, CANVAS, source, scale).unwrap()
    }

    fn anchored(anchor: Anchor) -> (f64, f64) {
        let result = place(Placement { anchor: Some(anchor), ..Default::default() }, SOURCE, CURRENT);
        (result.position_x, result.position_y)
    }

    fn close(actual: f64, expected: f64) -> bool {
        (actual - expected).abs() < 1e-9
    }

    #[test]
    fn largeur_en_pourcentage_proportions_conservees() {
        let result = place(Placement { width_pct: Some(50.0), ..Default::default() }, SOURCE, CURRENT);
        assert!(close(result.scale_x, 0.96) && close(result.scale_y, 0.96), "{result:?}");
    }

    #[test]
    fn coin_bas_droit_avec_marge() {
        let result = place(Placement { anchor: Some(Anchor::BottomRight), margin: Some(20.0), ..Default::default() }, SOURCE, CURRENT);
        assert_eq!((result.position_x, result.position_y), (900.0, 560.0));
    }

    #[test]
    fn centre() {
        assert_eq!(anchored(Anchor::Center), (460.0, 290.0));
    }

    #[test]
    fn bords_centraux() {
        assert_eq!(anchored(Anchor::TopCenter), (460.0, 0.0));
        assert_eq!(anchored(Anchor::CenterLeft), (0.0, 290.0));
        assert_eq!(anchored(Anchor::BottomCenter), (460.0, 580.0));
        assert_eq!(anchored(Anchor::CenterRight), (920.0, 290.0));
    }

    #[test]
    fn cover_remplit_et_centre() {
        let result = place(Placement { fit: Some(Fit::Cover), ..Default::default() }, (1000.0, 1000.0), CURRENT);
        assert!(close(result.scale_x, 1.92) && close(result.position_x, 0.0), "{result:?}");
        assert!(close(result.position_y, (1080.0 - 1920.0) / 2.0), "{result:?}");
    }

    #[test]
    fn contain_tient_entier() {
        let result = place(Placement { fit: Some(Fit::Contain), ..Default::default() }, (1000.0, 1000.0), CURRENT);
        assert!(close(result.scale_x, 1.08) && close(result.position_y, 0.0), "{result:?}");
    }

    #[test]
    fn stretch_deforme_pour_remplir() {
        let result = place(Placement { fit: Some(Fit::Stretch), ..Default::default() }, SOURCE, CURRENT);
        assert!(close(result.scale_x, 1.92) && close(result.scale_y, 2.16), "{result:?}");
    }

    #[test]
    fn refuse_une_source_sans_taille() {
        let error = compute_placement(&Placement { width_pct: Some(10.0), ..Default::default() }, CANVAS, (0.0, 0.0), CURRENT).unwrap_err();
        assert!(error.to_string().contains("pas de taille"));
    }

    #[test]
    fn garde_l_echelle_actuelle_si_seul_l_ancrage_change() {
        let result = place(Placement { anchor: Some(Anchor::TopLeft), ..Default::default() }, SOURCE, (0.5, 0.5));
        assert_eq!(result.scale_x, 0.5);
    }

    #[test]
    fn lit_la_consigne_recue() {
        let placement = Placement::from_value(&json!({ "anchor": "bottom_center", "widthPct": 25, "margin": null, "fit": "contain" }));
        let expected =
            Placement { anchor: Some(Anchor::BottomCenter), width_pct: Some(25.0), fit: Some(Fit::Contain), ..Default::default() };
        assert_eq!(placement, expected);
    }
}
