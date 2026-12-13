// Modèle de données du bot Twitch.
//
// Les noms et la forme JSON sont ceux de la version TypeScript : bot.json existe déjà chez les
// utilisateurs, et les alertes partent telles quelles vers les overlays.
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;

use crate::js;

/// Écrit un nombre comme JavaScript, 5 et non 5.0, pour garder le format de bot.json.
pub(crate) fn num<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

pub(crate) fn num_opt<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => num(value, serializer),
        None => serializer.serialize_none(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    #[default]
    Everyone,
    Subscriber,
    Vip,
    Moderator,
    Broadcaster,
}

impl Permission {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Everyone => "everyone",
            Self::Subscriber => "subscriber",
            Self::Vip => "vip",
            Self::Moderator => "moderator",
            Self::Broadcaster => "broadcaster",
        }
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: String,
    pub user_id: String,
    pub login: String,
    pub display_name: String,
    pub text: String,
    pub is_broadcaster: bool,
    pub is_moderator: bool,
    pub is_vip: bool,
    pub is_subscriber: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Horodatage en millisecondes.
    pub at: i64,
}

/// Actions OBS déclenchables depuis le chat ou les points de chaîne. Volontairement une liste fermée :
/// un spectateur ne doit jamais pouvoir provoquer une requête OBS arbitraire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum BotAction {
    SwitchScene {
        scene: String,
    },
    ToggleSource {
        scene: String,
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        visible: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
        duration_sec: Option<f64>,
    },
    SetText {
        source: String,
        text: String,
    },
    RestartMedia {
        source: String,
    },
    Hotkey {
        name: String,
    },
    MuteInput {
        input: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
    },
}

// Les éléments des listes ont des valeurs par défaut pour les champs absents : un fichier écrit par
// une ancienne version reste lisible.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotCommand {
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub response: String,
    #[serde(default)]
    pub permission: Permission,
    #[serde(default, serialize_with = "num")]
    pub cooldown_global_sec: f64,
    #[serde(default, serialize_with = "num")]
    pub cooldown_user_sec: f64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub actions: Vec<BotAction>,
    #[serde(default, serialize_with = "num")]
    pub count: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotTimer {
    pub id: String,
    #[serde(default)]
    pub message: String,
    #[serde(default, serialize_with = "num")]
    pub interval_min: f64,
    #[serde(default, serialize_with = "num")]
    pub min_chat_lines: f64,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub only_when_live: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModerationAction {
    #[default]
    Delete,
    Timeout,
}

impl ModerationAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delete => "delete",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkFilter {
    pub enabled: bool,
    pub action: ModerationAction,
    pub allow_domains: Vec<String>,
    #[serde(serialize_with = "num")]
    pub permit_sec: f64,
}

/// Règle de proportion : majuscules ou symboles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RatioFilter {
    pub enabled: bool,
    pub action: ModerationAction,
    #[serde(serialize_with = "num")]
    pub min_length: f64,
    #[serde(serialize_with = "num")]
    pub percent: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BannedWordsFilter {
    pub enabled: bool,
    pub action: ModerationAction,
    pub words: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepetitionFilter {
    pub enabled: bool,
    pub action: ModerationAction,
    #[serde(serialize_with = "num")]
    pub max_repeats: f64,
    #[serde(serialize_with = "num")]
    pub window_sec: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModerationSettings {
    pub enabled: bool,
    pub exempt_vip: bool,
    pub exempt_subscribers: bool,
    /// Délai après sanction croissant : la récidive allonge l'exclusion temporaire.
    pub escalate: bool,
    #[serde(serialize_with = "num")]
    pub timeout_sec: f64,
    pub warn_in_chat: bool,
    pub links: LinkFilter,
    pub caps: RatioFilter,
    pub banned_words: BannedWordsFilter,
    pub symbols: RatioFilter,
    pub repetition: RepetitionFilter,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    pub enabled: bool,
    /// Modèle Claude utilisé pour répondre dans le chat.
    pub model: String,
    pub persona: String,
    pub respond_to_mentions: bool,
    pub permission: Permission,
    #[serde(serialize_with = "num")]
    pub cooldown_user_sec: f64,
    #[serde(serialize_with = "num")]
    pub cooldown_global_sec: f64,
    #[serde(serialize_with = "num")]
    pub max_per_hour: f64,
    #[serde(serialize_with = "num")]
    pub context_messages: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTemplate {
    pub enabled: bool,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotEventType {
    Follow,
    Subscribe,
    Resub,
    Gift,
    Cheer,
    Raid,
}

impl BotEventType {
    pub const ALL: [BotEventType; 6] = [Self::Follow, Self::Subscribe, Self::Resub, Self::Gift, Self::Cheer, Self::Raid];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Follow => "follow",
            Self::Subscribe => "subscribe",
            Self::Resub => "resub",
            Self::Gift => "gift",
            Self::Cheer => "cheer",
            Self::Raid => "raid",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }
}

impl fmt::Display for BotEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BotEventType {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value).ok_or_else(|| format!("Événement inconnu : {value}"))
    }
}

/// Messages du chat pour chaque événement de chaîne.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventTemplates {
    pub follow: EventTemplate,
    pub subscribe: EventTemplate,
    pub resub: EventTemplate,
    pub gift: EventTemplate,
    pub cheer: EventTemplate,
    pub raid: EventTemplate,
}

impl EventTemplates {
    pub fn get(&self, kind: BotEventType) -> &EventTemplate {
        match kind {
            BotEventType::Follow => &self.follow,
            BotEventType::Subscribe => &self.subscribe,
            BotEventType::Resub => &self.resub,
            BotEventType::Gift => &self.gift,
            BotEventType::Cheer => &self.cheer,
            BotEventType::Raid => &self.raid,
        }
    }

    pub fn get_mut(&mut self, kind: BotEventType) -> &mut EventTemplate {
        match kind {
            BotEventType::Follow => &mut self.follow,
            BotEventType::Subscribe => &mut self.subscribe,
            BotEventType::Resub => &mut self.resub,
            BotEventType::Gift => &mut self.gift,
            BotEventType::Cheer => &mut self.cheer,
            BotEventType::Raid => &mut self.raid,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RewardRule {
    pub reward: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub actions: Vec<BotAction>,
    #[serde(default)]
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertMedia {
    /// Fichier vidéo ou image affiché par l'overlay d'alertes. Vide si l'alerte n'a qu'une musique.
    pub media_path: String,
    #[serde(serialize_with = "num")]
    pub duration_sec: f64,
    /// Musique jouée avec l'alerte.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_path: Option<String>,
}

/// Musique propre à une personne d'une liste.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonalSound {
    pub path: String,
    /// De 0 à 100.
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
    pub volume: Option<f64>,
}

/// Ce que l'overlay doit jouer : une clé plutôt qu'un chemin de fichier.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertSoundCue {
    pub key: String,
    /// De 0 à 1.
    #[serde(serialize_with = "num")]
    pub volume: f64,
    #[serde(serialize_with = "num")]
    pub max_sec: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum AlertTrigger {
    ViewerJoined {
        #[serde(default)]
        logins: Vec<String>,
        #[serde(default)]
        only_when_live: bool,
        #[serde(default, serialize_with = "num")]
        cooldown_min: f64,
    },
    ChatKeyword {
        #[serde(default)]
        keywords: Vec<String>,
        #[serde(default)]
        permission: Permission,
        #[serde(default, serialize_with = "num")]
        cooldown_sec: f64,
    },
}

/// Règle d'alerte personnalisée. Un Star tracker est une règle « viewer_joined » avec sa liste :
/// on peut en créer autant qu'on veut (stars, potes, modérateurs...), chacune avec son style.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertRule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    pub trigger: AlertTrigger,
    /// Petit titre de l'alerte, ex. « Une star est là ».
    #[serde(default)]
    pub label: String,
    /// Ligne affichée sous le pseudo. Accepte $(user), $(login) et $(channel).
    #[serde(default)]
    pub message: String,
    /// Message facultatif dans le chat. Mêmes variables.
    #[serde(default)]
    pub chat_message: String,
    #[serde(default)]
    pub media_path: String,
    #[serde(default = "default_alert_duration", serialize_with = "num")]
    pub duration_sec: f64,
    /// Musique de la règle : jouée pour les personnes qui n'en ont pas une à elles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_path: Option<String>,
    /// Volume de cette musique, de 0 à 100.
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
    pub sound_volume: Option<f64>,
    /// Musiques propres à certaines personnes de la liste : pseudo vers musique.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub personal_sounds: Option<BTreeMap<String, PersonalSound>>,
    /// Une musique plus longue s'arrête en fondu après ce temps.
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
    pub sound_max_sec: Option<f64>,
}

fn default_alert_duration() -> f64 {
    6.0
}

/// Page affichée dans OBS par une source navigateur.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomWidget {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub html: String,
    #[serde(default)]
    pub css: String,
    #[serde(default)]
    pub js: String,
    #[serde(default = "default_widget_width", serialize_with = "num")]
    pub width: f64,
    #[serde(default = "default_widget_height", serialize_with = "num")]
    pub height: f64,
}

fn default_widget_width() -> f64 {
    600.0
}

fn default_widget_height() -> f64 {
    200.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSettings {
    pub enabled: bool,
    pub prefix: String,
    pub commands: Vec<BotCommand>,
    pub timers: Vec<BotTimer>,
    pub disabled_builtins: Vec<String>,
    pub moderation: ModerationSettings,
    pub ai: AiSettings,
    pub events: EventTemplates,
    pub auto_shoutout_on_raid: bool,
    pub rewards: Vec<RewardRule>,
    pub alerts: BTreeMap<BotEventType, AlertMedia>,
    pub alert_rules: Vec<AlertRule>,
    pub widgets: Vec<CustomWidget>,
}

impl Default for BotSettings {
    fn default() -> Self {
        default_bot_settings()
    }
}

/// Type d'une alerte : un événement de chaîne, ou « custom » pour une règle personnalisée.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BotAlertType {
    Follow,
    Subscribe,
    Resub,
    Gift,
    Cheer,
    Raid,
    Custom,
}

impl From<BotEventType> for BotAlertType {
    fn from(kind: BotEventType) -> Self {
        match kind {
            BotEventType::Follow => Self::Follow,
            BotEventType::Subscribe => Self::Subscribe,
            BotEventType::Resub => Self::Resub,
            BotEventType::Gift => Self::Gift,
            BotEventType::Cheer => Self::Cheer,
            BotEventType::Raid => Self::Raid,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotAlert {
    #[serde(rename = "type")]
    pub kind: BotAlertType,
    pub user: String,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
    pub amount: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<AlertMedia>,
    /// Clé du média servi par l'overlay : le type d'événement, ou rule:<id>.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_key: Option<String>,
    /// Règle personnalisée : petit titre, durée et avatar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "num_opt")]
    pub duration_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound: Option<AlertSoundCue>,
}

/// Modèle par défaut des réponses IA : voir AiSettings.model.
pub const DEFAULT_AI_MODEL: &str = "claude-opus-5-5";

pub fn default_bot_settings() -> BotSettings {
    let template = |message: &str| EventTemplate { enabled: true, message: message.to_string() };
    BotSettings {
        enabled: true,
        prefix: "!".to_string(),
        commands: Vec::new(),
        timers: Vec::new(),
        disabled_builtins: Vec::new(),
        moderation: ModerationSettings {
            enabled: false,
            exempt_vip: true,
            exempt_subscribers: false,
            escalate: true,
            timeout_sec: 60.0,
            warn_in_chat: true,
            links: LinkFilter {
                enabled: true,
                action: ModerationAction::Delete,
                allow_domains: ["twitch.tv", "clips.twitch.tv", "youtube.com", "youtu.be"].map(String::from).to_vec(),
                permit_sec: 60.0,
            },
            caps: RatioFilter { enabled: false, action: ModerationAction::Delete, min_length: 15.0, percent: 75.0 },
            banned_words: BannedWordsFilter { enabled: true, action: ModerationAction::Timeout, words: Vec::new() },
            symbols: RatioFilter { enabled: false, action: ModerationAction::Delete, min_length: 15.0, percent: 70.0 },
            repetition: RepetitionFilter { enabled: false, action: ModerationAction::Delete, max_repeats: 3.0, window_sec: 30.0 },
        },
        ai: AiSettings {
            enabled: false,
            model: DEFAULT_AI_MODEL.to_string(),
            persona: "Tu es le bot sympathique de cette chaîne Twitch. Tu réponds en français, avec humour et bienveillance, en une ou deux phrases courtes.".to_string(),
            respond_to_mentions: true,
            permission: Permission::Everyone,
            cooldown_user_sec: 30.0,
            cooldown_global_sec: 5.0,
            max_per_hour: 60.0,
            context_messages: 10.0,
        },
        events: EventTemplates {
            follow: template("Merci pour le follow $(user) !"),
            subscribe: template("Merci pour ton abonnement $(user) !"),
            resub: template("Merci $(user) pour tes $(months) mois d'abonnement !"),
            gift: template("Merci $(user) pour les $(amount) abonnements offerts !"),
            cheer: template("Merci $(user) pour les $(amount) bits !"),
            raid: template("Bienvenue au raid de $(user) et à ses $(amount) spectateurs !"),
        },
        auto_shoutout_on_raid: true,
        rewards: Vec::new(),
        alerts: BTreeMap::new(),
        alert_rules: Vec::new(),
        widgets: Vec::new(),
    }
}

/// Commande intégrée, avec sa permission.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BuiltinCommand {
    pub name: &'static str,
    pub permission: Permission,
    pub description: &'static str,
}

/// Commandes intégrées, avec leur permission.
pub const BUILTIN_COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand { name: "commands", permission: Permission::Everyone, description: "Liste les commandes" },
    BuiltinCommand { name: "uptime", permission: Permission::Everyone, description: "Durée du direct" },
    BuiltinCommand { name: "followage", permission: Permission::Everyone, description: "Depuis quand le spectateur suit la chaîne" },
    BuiltinCommand {
        name: "title",
        permission: Permission::Everyone,
        description: "Affiche le titre ; les modérateurs peuvent le changer",
    },
    BuiltinCommand {
        name: "game",
        permission: Permission::Everyone,
        description: "Affiche la catégorie ; les modérateurs peuvent la changer",
    },
    BuiltinCommand { name: "ask", permission: Permission::Everyone, description: "Pose une question à l'IA du bot" },
    BuiltinCommand { name: "clip", permission: Permission::Subscriber, description: "Crée un clip" },
    BuiltinCommand { name: "so", permission: Permission::Moderator, description: "Fait une dédicace à une chaîne" },
    BuiltinCommand { name: "marker", permission: Permission::Moderator, description: "Ajoute un repère dans la VOD" },
    BuiltinCommand { name: "scene", permission: Permission::Moderator, description: "Change de scène OBS" },
    BuiltinCommand {
        name: "permit",
        permission: Permission::Moderator,
        description: "Autorise temporairement un spectateur à poster un lien",
    },
    BuiltinCommand { name: "addcom", permission: Permission::Moderator, description: "Crée une commande" },
    BuiltinCommand { name: "editcom", permission: Permission::Moderator, description: "Modifie une commande" },
    BuiltinCommand { name: "delcom", permission: Permission::Moderator, description: "Supprime une commande" },
];

/// Commande intégrée de ce nom, s'il y en a une.
pub fn builtin_command(name: &str) -> Option<&'static BuiltinCommand> {
    BUILTIN_COMMANDS.iter().find(|command| command.name == name)
}

pub fn has_permission(message: &ChatMessage, permission: Permission) -> bool {
    if message.is_broadcaster {
        return true;
    }
    match permission {
        Permission::Everyone => true,
        Permission::Subscriber => message.is_subscriber || message.is_vip || message.is_moderator,
        Permission::Vip => message.is_vip || message.is_moderator,
        Permission::Moderator => message.is_moderator,
        Permission::Broadcaster => false,
    }
}

/// Convertit une notification channel.chat.message en message du moteur.
pub fn to_chat_message(event: &Value, at_ms: i64) -> ChatMessage {
    let badges: Vec<&str> = event
        .get("badges")
        .and_then(Value::as_array)
        .map(|badges| badges.iter().filter_map(|badge| badge.get("set_id").and_then(Value::as_str)).collect())
        .unwrap_or_default();
    let has = |set: &str| badges.contains(&set);
    ChatMessage {
        id: js::to_string(event.get("message_id")),
        user_id: js::to_string(event.get("chatter_user_id")),
        login: js::to_string(event.get("chatter_user_login")),
        display_name: js::to_string(event.get("chatter_user_name")),
        text: js::to_string(event.get("message").and_then(|message| message.get("text"))),
        is_broadcaster: has("broadcaster") || event.get("chatter_user_id") == event.get("broadcaster_user_id"),
        is_moderator: has("moderator") || has("lead_moderator"),
        is_vip: has("vip"),
        is_subscriber: has("subscriber") || has("founder"),
        color: event.get("color").and_then(Value::as_str).filter(|color| !color.is_empty()).map(String::from),
        at: at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn format_json_de_la_version_typescript() {
        let value = serde_json::to_value(default_bot_settings()).unwrap();
        assert_eq!(value["moderation"]["timeoutSec"], json!(60));
        assert_eq!(value["moderation"]["bannedWords"]["action"], json!("timeout"));
        assert_eq!(value["ai"]["respondToMentions"], json!(true));
        assert_eq!(value["alerts"], json!({}));
        assert!(serde_json::to_string(&value).unwrap().contains("\"timeoutSec\":60,"));

        let action = BotAction::ToggleSource { scene: "S".into(), source: "Cam".into(), visible: None, duration_sec: Some(5.0) };
        assert_eq!(
            serde_json::to_value(&action).unwrap(),
            json!({"type": "toggle_source", "scene": "S", "source": "Cam", "durationSec": 5})
        );

        let trigger: AlertTrigger =
            serde_json::from_value(json!({"type": "chat_keyword", "keywords": ["a"], "permission": "vip", "cooldownSec": 1.5})).unwrap();
        assert_eq!(trigger, AlertTrigger::ChatKeyword { keywords: vec!["a".into()], permission: Permission::Vip, cooldown_sec: 1.5 });
    }

    #[test]
    fn les_alertes_sont_indexees_par_type() {
        let mut settings = default_bot_settings();
        settings.alerts.insert(BotEventType::Raid, AlertMedia { media_path: "r.webm".into(), duration_sec: 5.0, sound_path: None });
        let value = serde_json::to_value(&settings).unwrap();
        assert_eq!(value["alerts"], json!({"raid": {"mediaPath": "r.webm", "durationSec": 5}}));
        let back: BotSettings = serde_json::from_value(value).unwrap();
        assert_eq!(back, settings);
    }
}
