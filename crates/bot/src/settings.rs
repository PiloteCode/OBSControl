// Fusion et validation des réglages du bot.
use std::sync::LazyLock;

use serde_json::{Map, Value, json};

use crate::js;
use crate::presence::normalize_login;
use crate::schema::{
    NumberCheck::{Int, Max, Min, Positive},
    RecordKeys, Schema, field, list, list_max, number, optional, record, text, text_max, text_min, text_range,
};
use crate::types::{AlertRule, BotSettings, CustomWidget, default_bot_settings};

const PERMISSIONS: &[&str] = &["everyone", "subscriber", "vip", "moderator", "broadcaster"];
const MODERATION_ACTIONS: &[&str] = &["delete", "timeout"];
const EVENT_TYPES: &[&str] = &["follow", "subscribe", "resub", "gift", "cheer", "raid"];

fn seconds() -> Schema {
    number(vec![Min(0.0)])
}

fn bot_action() -> Schema {
    Schema::Tagged {
        tag: "type",
        variants: vec![
            ("switch_scene", vec![field("scene", text())]),
            (
                "toggle_source",
                vec![
                    field("scene", text()),
                    field("source", text()),
                    optional("visible", Schema::Boolean),
                    optional("durationSec", seconds()),
                ],
            ),
            ("set_text", vec![field("source", text()), field("text", text())]),
            ("restart_media", vec![field("source", text())]),
            ("hotkey", vec![field("name", text())]),
            ("mute_input", vec![field("input", text()), optional("muted", Schema::Boolean)]),
        ],
    }
}

/// Règle d'alerte personnalisée, à l'entrée comme sur le disque.
fn alert_rule_schema() -> Schema {
    Schema::Object(vec![
        field("id", text_range(1, 64)),
        field("name", text_range(1, 80)),
        field("enabled", Schema::Boolean),
        field(
            "trigger",
            Schema::Tagged {
                tag: "type",
                variants: vec![
                    (
                        "viewer_joined",
                        vec![
                            field("logins", list_max(text_range(1, 64), 500)),
                            field("onlyWhenLive", Schema::Boolean),
                            field("cooldownMin", number(vec![Min(0.0), Max(100_000.0)])),
                        ],
                    ),
                    (
                        "chat_keyword",
                        vec![
                            field("keywords", list_max(text_range(1, 100), 100)),
                            field("permission", Schema::Choice(PERMISSIONS)),
                            field("cooldownSec", number(vec![Min(0.0), Max(1_000_000.0)])),
                        ],
                    ),
                ],
            },
        ),
        field("label", text_max(60)),
        field("message", text_max(200)),
        field("chatMessage", text_max(500)),
        field("mediaPath", text_max(1024)),
        field("durationSec", number(vec![Positive, Max(120.0)])),
        optional("soundPath", text_max(1024)),
        optional("soundVolume", number(vec![Min(0.0), Max(100.0)])),
        optional(
            "personalSounds",
            record(
                RecordKeys::Text { min: 1, max: 64 },
                Schema::Object(vec![field("path", text_range(1, 1024)), optional("volume", number(vec![Min(0.0), Max(100.0)]))]),
            ),
        ),
        optional("soundMaxSec", number(vec![Positive, Max(600.0)])),
    ])
}

/// Widget personnalisé. La taille est limitée : ce code est envoyé tel quel à OBS.
fn custom_widget_schema() -> Schema {
    Schema::Object(vec![
        field("id", text_range(1, 64)),
        field("name", text_range(1, 80)),
        field("html", text_max(200_000)),
        field("css", text_max(200_000)),
        field("js", text_max(200_000)),
        field("width", number(vec![Int, Min(16.0), Max(7680.0)])),
        field("height", number(vec![Int, Min(16.0), Max(4320.0)])),
    ])
}

fn bot_settings_schema() -> Schema {
    let action = || Schema::Choice(MODERATION_ACTIONS);
    let event_template = || Schema::Object(vec![field("enabled", Schema::Boolean), field("message", text_max(500))]);
    let ratio = || {
        Schema::Object(vec![
            field("enabled", Schema::Boolean),
            field("action", action()),
            field("minLength", number(vec![Int, Min(1.0)])),
            field("percent", number(vec![Min(1.0), Max(100.0)])),
        ])
    };
    Schema::Object(vec![
        field("enabled", Schema::Boolean),
        field("prefix", text_range(1, 3)),
        field("commands", list(Schema::AnyObject)),
        field("timers", list(Schema::AnyObject)),
        field("disabledBuiltins", list(text())),
        field(
            "moderation",
            Schema::Object(vec![
                field("enabled", Schema::Boolean),
                field("exemptVip", Schema::Boolean),
                field("exemptSubscribers", Schema::Boolean),
                field("escalate", Schema::Boolean),
                field("timeoutSec", number(vec![Int, Min(1.0), Max(1_209_600.0)])),
                field("warnInChat", Schema::Boolean),
                field(
                    "links",
                    Schema::Object(vec![
                        field("enabled", Schema::Boolean),
                        field("action", action()),
                        field("allowDomains", list(text())),
                        field("permitSec", seconds()),
                    ]),
                ),
                field("caps", ratio()),
                field(
                    "bannedWords",
                    Schema::Object(vec![field("enabled", Schema::Boolean), field("action", action()), field("words", list(text()))]),
                ),
                field("symbols", ratio()),
                field(
                    "repetition",
                    Schema::Object(vec![
                        field("enabled", Schema::Boolean),
                        field("action", action()),
                        field("maxRepeats", number(vec![Int, Min(2.0)])),
                        field("windowSec", number(vec![Positive])),
                    ]),
                ),
            ]),
        ),
        field(
            "ai",
            Schema::Object(vec![
                field("enabled", Schema::Boolean),
                field("model", text_min(1)),
                field("persona", text_max(4000)),
                field("respondToMentions", Schema::Boolean),
                field("permission", Schema::Choice(PERMISSIONS)),
                field("cooldownUserSec", seconds()),
                field("cooldownGlobalSec", seconds()),
                field("maxPerHour", number(vec![Int, Min(1.0)])),
                field("contextMessages", number(vec![Int, Min(0.0), Max(100.0)])),
            ]),
        ),
        field("events", Schema::Object(EVENT_TYPES.iter().map(|&kind| field(kind, event_template())).collect())),
        field("autoShoutoutOnRaid", Schema::Boolean),
        field(
            "rewards",
            list(Schema::Object(vec![
                field("reward", text_min(1)),
                field("message", text_max(500)),
                field("actions", list(bot_action())),
                field("enabled", Schema::Boolean),
            ])),
        ),
        field(
            "alerts",
            record(
                RecordKeys::Choice(EVENT_TYPES),
                Schema::Object(vec![
                    field("mediaPath", text()),
                    field("durationSec", number(vec![Positive, Max(120.0)])),
                    optional("soundPath", text_max(1024)),
                ]),
            ),
        ),
        field("alertRules", list(alert_rule_schema())),
        field("widgets", list(custom_widget_schema())),
    ])
}

static ALERT_RULE: LazyLock<Schema> = LazyLock::new(alert_rule_schema);
static CUSTOM_WIDGET: LazyLock<Schema> = LazyLock::new(custom_widget_schema);
static BOT_SETTINGS: LazyLock<Schema> = LazyLock::new(bot_settings_schema);

/// Vérifie une règle d'alerte au format JSON. L'erreur liste les problèmes, en français.
pub fn validate_alert_rule(value: &Value) -> Result<(), String> {
    ALERT_RULE.validate(value)
}

/// Vérifie un widget au format JSON. L'erreur liste les problèmes, en français.
pub fn validate_custom_widget(value: &Value) -> Result<(), String> {
    CUSTOM_WIDGET.validate(value)
}

/// Fusion récursive : les objets se combinent, les listes et les valeurs simples se remplacent.
pub fn deep_merge(base: &Value, patch: &Value) -> Value {
    let (Value::Object(base), Value::Object(patch)) = (base, patch) else {
        return patch.clone();
    };
    let mut result = base.clone();
    for (key, value) in patch {
        if matches!(key.as_str(), "__proto__" | "constructor" | "prototype") {
            continue;
        }
        let merged = match base.get(key) {
            Some(current) => deep_merge(current, value),
            None => value.clone(),
        };
        result.insert(key.clone(), merged);
    }
    Value::Object(result)
}

fn to_json(settings: &BotSettings) -> Result<Value, String> {
    serde_json::to_value(settings).map_err(|error| error.to_string())
}

/// Complète des réglages lus sur le disque : un réglage ajouté dans une version récente reçoit sa valeur par défaut.
pub fn merge_bot_settings(saved: Option<&Value>) -> Result<BotSettings, String> {
    let Some(saved) = saved.filter(|saved| js::truthy(Some(saved))) else {
        return Ok(default_bot_settings());
    };
    let merged = deep_merge(&to_json(&default_bot_settings())?, saved);
    serde_json::from_value(merged).map_err(|error| format!("Réglages du bot illisibles : {error}"))
}

/// Applique une modification partielle. Commandes, messages automatiques, règles d'alerte et widgets
/// ont leurs propres outils : ils ne changent pas ici. Rend une erreur lisible si le résultat n'est pas valide.
pub fn apply_bot_settings_patch(current: &BotSettings, patch: &Value) -> Result<BotSettings, String> {
    let mut editable = patch.clone();
    if let Value::Object(fields) = &mut editable {
        for key in ["commands", "timers", "alertRules", "widgets"] {
            fields.shift_remove(key);
        }
    }
    let mut merged = deep_merge(&to_json(current)?, &editable);
    // Une alerte retirée doit disparaître : la section se remplace au lieu de se fusionner.
    if let (Value::Object(merged), Some(alerts)) = (&mut merged, editable.get("alerts"))
        && js::truthy(Some(alerts))
    {
        merged.insert("alerts".to_string(), alerts.clone());
    }

    BOT_SETTINGS.validate(&merged).map_err(|issues| format!("Réglages du bot invalides : {issues}"))?;
    serde_json::from_value(merged).map_err(|error| format!("Réglages du bot invalides : {error}"))
}

/// Identifiant court d'une règle ou d'un widget.
fn short_id() -> String {
    uuid::Uuid::new_v4().to_string()[..8].to_string()
}

/// Valeurs par défaut, puis l'élément existant, puis la saisie : comme `{ ...défauts, ...existant, ...saisie, id }`.
fn layered(defaults: Value, existing: Option<Value>, input: &Value, id: Value) -> Map<String, Value> {
    let mut fields = Map::new();
    for layer in [Some(defaults), existing, Some(input.clone())].into_iter().flatten() {
        if let Value::Object(layer) = layer {
            fields.extend(layer);
        }
    }
    fields.insert("id".to_string(), id);
    fields
}

fn input_id(input: &Value) -> Value {
    match input.get("id") {
        Some(id) if !id.is_null() => id.clone(),
        _ => Value::String(short_id()),
    }
}

/// Crée ou modifie une règle d'alerte. Les champs non précisés gardent leur valeur. Rend la règle enregistrée.
pub fn upsert_alert_rule(settings: &mut BotSettings, input: &Value) -> Result<AlertRule, String> {
    let id = input_id(input);
    let existing = settings.alert_rules.iter().position(|rule| Some(rule.id.as_str()) == id.as_str());
    let stored = match existing {
        Some(index) => Some(serde_json::to_value(&settings.alert_rules[index]).map_err(|error| error.to_string())?),
        None => None,
    };
    let defaults = json!({ "enabled": true, "label": "", "message": "", "chatMessage": "", "mediaPath": "", "durationSec": 6 });
    let mut candidate = layered(defaults, stored, input, id);

    let viewer_joined = candidate.get("trigger").and_then(|trigger| trigger.get("type")).and_then(Value::as_str) == Some("viewer_joined");
    if viewer_joined {
        let mut logins: Vec<Value> = Vec::new();
        if let Some(Value::Object(trigger)) = candidate.get_mut("trigger")
            && let Some(Value::Array(given)) = trigger.get("logins")
        {
            for login in given {
                let login = match login {
                    Value::String(login) => Value::String(normalize_login(login)),
                    other => other.clone(),
                };
                if login.as_str() != Some("") && !logins.contains(&login) {
                    logins.push(login);
                }
            }
            trigger.insert("logins".to_string(), Value::Array(logins.clone()));
        }
        // Une personne retirée de la liste emporte sa musique.
        if let Some(Value::Object(sounds)) = candidate.get("personalSounds") {
            let mut kept = Map::new();
            for (login, sound) in sounds {
                let login = normalize_login(login);
                if logins.iter().any(|listed| listed.as_str() == Some(login.as_str())) && js::truthy(sound.get("path")) {
                    kept.insert(login, sound.clone());
                }
            }
            candidate.insert("personalSounds".to_string(), Value::Object(kept));
        }
    } else {
        candidate.shift_remove("personalSounds");
    }

    let candidate = Value::Object(candidate);
    ALERT_RULE.validate(&candidate).map_err(|issues| format!("Règle invalide : {issues}"))?;
    let rule: AlertRule = serde_json::from_value(candidate).map_err(|error| format!("Règle invalide : {error}"))?;
    match existing {
        Some(index) => settings.alert_rules[index] = rule.clone(),
        None => settings.alert_rules.push(rule.clone()),
    }
    Ok(rule)
}

/// Crée ou modifie un widget. Rend le widget enregistré.
pub fn upsert_widget(settings: &mut BotSettings, input: &Value) -> Result<CustomWidget, String> {
    let id = input_id(input);
    let existing = settings.widgets.iter().position(|widget| Some(widget.id.as_str()) == id.as_str());
    let stored = match existing {
        Some(index) => Some(serde_json::to_value(&settings.widgets[index]).map_err(|error| error.to_string())?),
        None => None,
    };
    let defaults = json!({ "html": "", "css": "", "js": "", "width": 600, "height": 200 });
    let candidate = Value::Object(layered(defaults, stored, input, id));

    CUSTOM_WIDGET.validate(&candidate).map_err(|issues| format!("Widget invalide : {issues}"))?;
    let widget: CustomWidget = serde_json::from_value(candidate).map_err(|error| format!("Widget invalide : {error}"))?;
    match existing {
        Some(index) => settings.widgets[index] = widget.clone(),
        None => settings.widgets.push(widget.clone()),
    }
    Ok(widget)
}
