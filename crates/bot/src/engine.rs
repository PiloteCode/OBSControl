// Moteur du bot : indépendant du réseau, entièrement piloté par les services injectés.
//
// Le moteur se partage entre les tâches (chat, interface, serveur MCP) : son état vit derrière des
// verrous qui ne sont jamais gardés pendant une attente, ni pendant l'appel d'un service.
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::alert_sounds::{sound_cue_for_event, sound_cue_for_rule};
use crate::js;
use crate::moderation::{
    ModerationState, Violation, check_moderation, contains_banned_word, is_letter_or_number, normalize_for_match, strip_links,
};
use crate::template::{MAX_MESSAGE_LENGTH, Resolution, format_duration, format_since, random_between, render_template, sanitize_outgoing};
use crate::types::{
    AlertMedia, AlertRule, AlertTrigger, BotAction, BotAlert, BotAlertType, BotCommand, BotEventType, BotSettings, ChatMessage,
    ModerationAction, Permission, builtin_command, has_permission,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatLine {
    pub user: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiRequest {
    pub question: String,
    pub user: String,
    pub persona: String,
    pub model: String,
    pub channel: String,
    pub recent_chat: Vec<ChatLine>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelInfo {
    pub title: String,
    pub game: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamInfo {
    pub live: bool,
    pub viewers: u64,
    /// Début du direct, au format ISO 8601.
    pub started_at: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelUpdate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// Personne pour qui une alerte part.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Viewer {
    pub login: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// Applique les variables à un texte. Utilisable après la fin du traitement du message.
pub type Renderer = Arc<dyn Fn(String) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync>;

pub trait BotServices: Send + Sync {
    fn bot_user_id(&self) -> Option<String>;
    fn bot_login(&self) -> Option<String>;
    fn channel_name(&self) -> String;
    fn say(&self, text: String, reply_to_id: Option<String>) -> BoxFuture<'_, anyhow::Result<()>>;
    fn delete_message(&self, message_id: String) -> BoxFuture<'_, anyhow::Result<()>>;
    fn timeout_user(&self, user_id: String, seconds: u32, reason: String) -> BoxFuture<'_, anyhow::Result<()>>;
    fn channel_info(&self) -> BoxFuture<'_, anyhow::Result<ChannelInfo>>;
    fn stream_info(&self) -> BoxFuture<'_, anyhow::Result<StreamInfo>>;
    fn update_channel(&self, change: ChannelUpdate) -> BoxFuture<'_, anyhow::Result<()>>;
    /// Date du follow au format ISO 8601, ou rien si le spectateur ne suit pas la chaîne.
    fn followed_at(&self, user_id: String) -> BoxFuture<'_, anyhow::Result<Option<String>>>;
    /// Rend l'adresse du clip.
    fn create_clip(&self) -> BoxFuture<'_, anyhow::Result<String>>;
    fn create_marker(&self, description: Option<String>) -> BoxFuture<'_, anyhow::Result<()>>;
    /// Faux si la chaîne est introuvable.
    fn shoutout(&self, login: String) -> BoxFuture<'_, anyhow::Result<bool>>;
    fn list_scenes(&self) -> BoxFuture<'_, anyhow::Result<Vec<String>>>;
    fn switch_scene(&self, scene: String) -> BoxFuture<'_, anyhow::Result<()>>;
    fn run_action(&self, action: BotAction, render: Renderer) -> BoxFuture<'_, anyhow::Result<()>>;
    fn ask_ai(&self, request: AiRequest) -> BoxFuture<'_, anyhow::Result<String>>;
    /// Enregistre les réglages après une modification. Les enregistrements arrivent dans l'ordre des
    /// modifications ; cette méthode peut lire le moteur, mais pas modifier ses réglages.
    fn persist(&self, settings: &BotSettings);
    fn alert(&self, alert: BotAlert);
    fn log(&self, level: LogLevel, message: &str);
    /// Horloge en millisecondes.
    fn now(&self) -> i64 {
        Utc::now().timestamp_millis()
    }
}

const RECENT_CHAT_SIZE: usize = 100;
const TIMEOUT_MAX_SEC: f64 = 86_400.0;
const OFFLINE: &str = "hors ligne";

struct ParsedCommand {
    name: String,
    args: Vec<String>,
    rest: String,
}

fn parse_command_line(text: &str, prefix: &str) -> Option<ParsedCommand> {
    let body = js::trim(text.strip_prefix(prefix)?);
    let mut parts = body.split(js::is_space).filter(|part| !part.is_empty());
    let first = parts.next()?;
    let args: Vec<String> = parts.map(String::from).collect();
    Some(ParsedCommand { name: first.to_lowercase(), rest: args.join(" "), args })
}

fn strip_at(value: &str) -> &str {
    value.strip_prefix('@').unwrap_or(value)
}

/// Retire une marque de commande en tête : « !nom », « /nom » ou « .nom ».
fn strip_command_mark(value: &str) -> &str {
    value.strip_prefix(['!', '/', '.']).unwrap_or(value)
}

fn find_custom_command<'a>(settings: &'a BotSettings, name: &str) -> Option<&'a BotCommand> {
    settings.commands.iter().find(|command| command.name == name || command.aliases.iter().any(|alias| alias == name))
}

/// « @pseudo » à cette position, suivi d'une limite de mot ; rend la fin de la mention.
fn mention_end(text: &str, at: usize, login: &str) -> Option<usize> {
    let end = at + 1 + login.len();
    if !text[at..].starts_with('@') || !text.get(at + 1..end)?.eq_ignore_ascii_case(login) {
        return None;
    }
    let last = login.chars().next_back().is_some_and(js::is_word_char);
    let next = text[end..].chars().next().is_some_and(js::is_word_char);
    (last != next).then_some(end)
}

/// Date ISO 8601 lue comme `new Date()` : sans fuseau, une date seule est en UTC et une heure en heure locale.
fn parse_date(text: &str) -> Option<DateTime<Utc>> {
    if let Ok(date) = DateTime::parse_from_rfc3339(text) {
        return Some(date.with_timezone(&Utc));
    }
    if let Ok(date) = NaiveDate::parse_from_str(text, "%Y-%m-%d") {
        return Some(date.and_hms_opt(0, 0, 0)?.and_utc());
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M"].iter().find_map(|format| {
        let local = NaiveDateTime::parse_from_str(text, format).ok()?;
        Some(Local.from_local_datetime(&local).earliest()?.with_timezone(&Utc))
    })
}

/// Ancienneté depuis une date, dans le calendrier local comme la version TypeScript.
fn since_text(date: &str, now: i64) -> String {
    let (Some(from), Some(to)) = (parse_date(date), DateTime::from_timestamp_millis(now)) else {
        // Date illisible : comme Invalid Date en JavaScript, aucune durée ne se calcule.
        return "aujourd'hui".to_string();
    };
    format_since(&from.with_timezone(&Local), &to.with_timezone(&Local))
}

async fn uptime_text(services: &dyn BotServices) -> anyhow::Result<String> {
    let stream = services.stream_info().await?;
    let started_at = match stream.started_at.as_deref() {
        Some(started_at) if stream.live && !started_at.is_empty() => started_at,
        _ => return Ok(OFFLINE.to_string()),
    };
    let elapsed = parse_date(started_at).map_or(f64::NAN, |start| (services.now() - start.timestamp_millis()) as f64);
    Ok(format_duration(elapsed))
}

async fn followage_text(services: &dyn BotServices, user_id: String) -> anyhow::Result<String> {
    Ok(match services.followed_at(user_id).await?.filter(|date| !date.is_empty()) {
        Some(date) => since_text(&date, services.now()),
        None => "ne suit pas encore la chaîne".to_string(),
    })
}

/// Variables d'une commande. Détachées du moteur : une action OBS peut rendre son texte plus tard.
struct CommandVariables {
    services: Arc<dyn BotServices>,
    display_name: String,
    user_id: String,
    args: Vec<String>,
    rest: String,
    count: f64,
}

impl CommandVariables {
    fn resolve(&self, name: &str, argument: &str) -> Resolution<'static> {
        if let [digit @ b'1'..=b'9'] = name.as_bytes() {
            let index = usize::from(digit - b'1');
            return Resolution::Ready(self.args.get(index).cloned().unwrap_or_default());
        }
        let services = self.services.clone();
        match name {
            "user" => Resolution::Ready(self.display_name.clone()),
            "touser" => Resolution::Ready(match self.args.first() {
                Some(target) => strip_at(target).to_string(),
                None => self.display_name.clone(),
            }),
            "args" => Resolution::Ready(self.rest.clone()),
            "count" => Resolution::Ready(js::number_to_string(self.count)),
            "random" => random_between(argument, rand::random).map_or(Resolution::Unknown, Resolution::Ready),
            "channel" => Resolution::Ready(self.services.channel_name()),
            "uptime" => Resolution::Pending(Box::pin(async move { uptime_text(&*services).await })),
            "viewers" => Resolution::Pending(Box::pin(async move { Ok(services.stream_info().await?.viewers.to_string()) })),
            "title" => Resolution::Pending(Box::pin(async move { Ok(services.channel_info().await?.title) })),
            "game" => Resolution::Pending(Box::pin(async move { Ok(services.channel_info().await?.game) })),
            "followage" => {
                let user_id = self.user_id.clone();
                Resolution::Pending(Box::pin(async move { followage_text(&*services, user_id).await }))
            }
            _ => Resolution::Unknown,
        }
    }

    fn renderer(self) -> Renderer {
        let variables = Arc::new(self);
        Arc::new(move |text: String| -> BoxFuture<'static, anyhow::Result<String>> {
            let variables = variables.clone();
            Box::pin(async move { render_template(&text, |name, argument| variables.resolve(name, argument)).await })
        })
    }
}

/// Données d'un événement de chaîne à fêter.
#[derive(Default)]
struct Celebration {
    user: String,
    amount: Option<f64>,
    months: Option<f64>,
    message: Option<String>,
}

struct EngineState {
    cooldowns: HashMap<String, f64>,
    strikes: HashMap<String, u32>,
    moderation: ModerationState,
    recent: VecDeque<ChatMessage>,
    timer_last_sent: HashMap<String, i64>,
    timer_lines_since: HashMap<String, u64>,
    ai_calls: Vec<i64>,
    live: bool,
}

pub struct BotEngine {
    services: Arc<dyn BotServices>,
    settings: RwLock<Arc<BotSettings>>,
    state: Mutex<EngineState>,
    /// Garde les enregistrements dans l'ordre des modifications.
    persisting: Mutex<()>,
}

impl BotEngine {
    pub fn new(settings: BotSettings, services: Arc<dyn BotServices>) -> Self {
        Self {
            services,
            settings: RwLock::new(Arc::new(settings)),
            state: Mutex::new(EngineState {
                cooldowns: HashMap::new(),
                strikes: HashMap::new(),
                moderation: ModerationState::new(),
                recent: VecDeque::new(),
                timer_last_sent: HashMap::new(),
                timer_lines_since: HashMap::new(),
                ai_calls: Vec::new(),
                live: false,
            }),
            persisting: Mutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, EngineState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        self.services.now()
    }

    // --- Réglages ------------------------------------------------------------

    /// Réglages actuels, partagés sans copie : une modification ultérieure ne les change pas.
    pub fn snapshot(&self) -> Arc<BotSettings> {
        self.settings.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Copie des réglages actuels.
    pub fn settings(&self) -> BotSettings {
        BotSettings::clone(&self.snapshot())
    }

    /// Modifie les réglages puis les enregistre. `change` ne doit pas rappeler le moteur.
    pub fn update_settings<R>(&self, change: impl FnOnce(&mut BotSettings) -> R) -> R {
        let _order = self.persisting.lock().unwrap_or_else(PoisonError::into_inner);
        let (result, saved) = {
            let mut settings = self.settings.write().unwrap_or_else(PoisonError::into_inner);
            let result = change(Arc::make_mut(&mut settings));
            (result, settings.clone())
        };
        self.services.persist(&saved);
        result
    }

    /// Comme `update_settings`, mais une erreur laisse les réglages intacts et n'enregistre rien.
    pub fn try_update_settings<R, E>(&self, change: impl FnOnce(&mut BotSettings) -> Result<R, E>) -> Result<R, E> {
        let _order = self.persisting.lock().unwrap_or_else(PoisonError::into_inner);
        let (result, saved) = {
            let mut settings = self.settings.write().unwrap_or_else(PoisonError::into_inner);
            let mut next = BotSettings::clone(&settings);
            let result = change(&mut next)?;
            *settings = Arc::new(next);
            (result, settings.clone())
        };
        self.services.persist(&saved);
        Ok(result)
    }

    /// Remplace les réglages, sans les enregistrer : au chargement, ou quand l'appelant enregistre lui-même.
    pub fn replace_settings(&self, settings: BotSettings) {
        *self.settings.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(settings);
    }

    pub fn recent_messages(&self) -> Vec<ChatMessage> {
        self.state().recent.iter().cloned().collect()
    }

    pub fn set_live(&self, live: bool) {
        self.state().live = live;
    }

    pub fn is_live(&self) -> bool {
        self.state().live
    }

    // --- Messages du chat ----------------------------------------------------

    /// Point d'entrée de chaque message du chat. Ne lève jamais : un échec ne doit pas arrêter le bot.
    pub async fn handle_message(&self, message: ChatMessage) {
        {
            let mut state = self.state();
            state.recent.push_back(message.clone());
            if state.recent.len() > RECENT_CHAT_SIZE {
                state.recent.pop_front();
            }
        }

        let own_id = self.services.bot_user_id().filter(|id| !id.is_empty());
        if own_id.as_deref() == Some(message.user_id.as_str()) {
            return;
        }
        let settings = self.snapshot();
        if !settings.enabled {
            return;
        }

        {
            let mut state = self.state();
            for timer in &settings.timers {
                *state.timer_lines_since.entry(timer.id.clone()).or_insert(0) += 1;
            }
        }

        if let Err(error) = self.process_message(&message).await {
            self.services.log(LogLevel::Error, &format!("Message de {} : {error:#}", message.login));
        }
    }

    async fn process_message(&self, message: &ChatMessage) -> anyhow::Result<()> {
        let settings = self.snapshot();
        let now = self.now();
        let violation = {
            let mut state = self.state();
            check_moderation(message, &settings.moderation, &mut state.moderation, now)
        };
        if let Some(violation) = violation {
            return self.apply_violation(message, violation).await;
        }

        self.check_keyword_rules(message).await?;

        let settings = self.snapshot();
        if let Some(parsed) = parse_command_line(&message.text, &settings.prefix)
            && self.run_command(message, &parsed).await?
        {
            return Ok(());
        }

        let settings = self.snapshot();
        if settings.ai.enabled && settings.ai.respond_to_mentions && self.mentions_bot(&message.text) {
            let question = self.remove_mention(&message.text);
            self.answer_with_ai(message, &question).await?;
        }
        Ok(())
    }

    fn bot_login(&self) -> Option<String> {
        self.services.bot_login().filter(|login| !login.is_empty())
    }

    /// Comme /(^|\W)@pseudo\b/i.
    fn mentions_bot(&self, text: &str) -> bool {
        let Some(login) = self.bot_login() else {
            return false;
        };
        text.char_indices().any(|(at, c)| {
            c == '@'
                && mention_end(text, at, &login).is_some()
                && text[..at].chars().next_back().is_none_or(|before| !js::is_word_char(before))
        })
    }

    /// Comme text.replace(/@pseudo\b/gi, '').trim().
    fn remove_mention(&self, text: &str) -> String {
        let Some(login) = self.bot_login() else {
            return text.to_string();
        };
        let mut result = String::with_capacity(text.len());
        let mut last = 0;
        let mut at = 0;
        while let Some(c) = text[at..].chars().next() {
            match mention_end(text, at, &login) {
                Some(end) => {
                    result.push_str(&text[last..at]);
                    last = end;
                    at = end;
                }
                None => at += c.len_utf8(),
            }
        }
        result.push_str(&text[last..]);
        js::trim(&result).to_string()
    }

    // --- Modération ----------------------------------------------------------

    async fn apply_violation(&self, message: &ChatMessage, violation: Violation) -> anyhow::Result<()> {
        let settings = self.snapshot();
        let moderation = &settings.moderation;
        let strikes = {
            let mut state = self.state();
            let strikes = state.strikes.entry(message.login.clone()).or_insert(0);
            *strikes += 1;
            *strikes
        };

        // Récidive : un simple effacement devient une exclusion temporaire de plus en plus longue.
        let escalated = moderation.escalate && strikes > 1;
        if violation.action == ModerationAction::Timeout || escalated {
            let factor = if moderation.escalate { 2f64.powi(i32::try_from(strikes - 1).unwrap_or(i32::MAX)) } else { 1.0 };
            let seconds = (moderation.timeout_sec * factor).min(TIMEOUT_MAX_SEC);
            self.services.timeout_user(message.user_id.clone(), seconds as u32, violation.reason.clone()).await?;
        } else {
            self.services.delete_message(message.id.clone()).await?;
        }

        self.services.log(LogLevel::Info, &format!("Modération de {} ({}, infraction {strikes})", message.login, violation.rule.as_str()));
        if moderation.warn_in_chat {
            self.say(&format!("@{} {}", message.display_name, violation.reason), None).await?;
        }
        Ok(())
    }

    // --- Commandes -----------------------------------------------------------

    async fn run_command(&self, message: &ChatMessage, parsed: &ParsedCommand) -> anyhow::Result<bool> {
        let settings = self.snapshot();
        if let Some(custom) = find_custom_command(&settings, &parsed.name) {
            if custom.enabled {
                self.run_custom_command(message, custom, parsed).await?;
            }
            return Ok(true);
        }

        let Some(builtin) = builtin_command(&parsed.name) else {
            return Ok(false);
        };
        if settings.disabled_builtins.contains(&parsed.name) {
            return Ok(false);
        }
        if !has_permission(message, builtin.permission) {
            return Ok(true);
        }
        self.run_builtin(message, parsed).await?;
        Ok(true)
    }

    /// Vrai si la commande est utilisable, et lance son délai. Modérateurs et streamer ne sont pas limités.
    fn consume_cooldown(&self, key: &str, message: &ChatMessage, global_sec: f64, user_sec: f64) -> bool {
        if message.is_broadcaster || message.is_moderator {
            return true;
        }
        let now = self.now() as f64;
        let global_key = format!("g:{key}");
        let user_key = format!("u:{key}:{}", message.user_id);
        let mut state = self.state();
        let active = |key: &str| state.cooldowns.get(key).is_some_and(|&until| until > now);
        if active(&global_key) || active(&user_key) {
            return false;
        }
        if global_sec > 0.0 {
            state.cooldowns.insert(global_key, now + global_sec * 1000.0);
        }
        if user_sec > 0.0 {
            state.cooldowns.insert(user_key, now + user_sec * 1000.0);
        }
        true
    }

    async fn run_custom_command(&self, message: &ChatMessage, command: &BotCommand, parsed: &ParsedCommand) -> anyhow::Result<()> {
        if !has_permission(message, command.permission) {
            return Ok(());
        }
        if !self.consume_cooldown(&format!("cmd:{}", command.name), message, command.cooldown_global_sec, command.cooldown_user_sec) {
            return Ok(());
        }

        let count = self.update_settings(|settings| match settings.commands.iter_mut().find(|stored| stored.name == command.name) {
            Some(stored) => {
                stored.count += 1.0;
                stored.count
            }
            None => command.count + 1.0,
        });

        let render = CommandVariables {
            services: self.services.clone(),
            display_name: message.display_name.clone(),
            user_id: message.user_id.clone(),
            args: parsed.args.clone(),
            rest: parsed.rest.clone(),
            count,
        }
        .renderer();

        for action in &command.actions {
            if let Err(error) = self.services.run_action(action.clone(), render.clone()).await {
                self.services.log(LogLevel::Error, &format!("Commande {} : {error:#}", command.name));
            }
        }
        if !command.response.is_empty() {
            let text = render(command.response.clone()).await?;
            self.say(&text, None).await?;
        }
        Ok(())
    }

    async fn run_builtin(&self, message: &ChatMessage, parsed: &ParsedCommand) -> anyhow::Result<()> {
        let is_mod = has_permission(message, Permission::Moderator);
        let settings = self.snapshot();
        let prefix = settings.prefix.as_str();
        let name = message.display_name.as_str();
        match parsed.name.as_str() {
            "commands" => {
                if !self.consume_cooldown("builtin:commands", message, 30.0, 0.0) {
                    return Ok(());
                }
                let names: Vec<String> = settings
                    .commands
                    .iter()
                    .filter(|command| command.enabled && has_permission(message, command.permission))
                    .map(|command| format!("{prefix}{}", command.name))
                    .collect();
                if names.is_empty() {
                    self.say("Aucune commande personnalisée pour le moment.", None).await
                } else {
                    self.say(&format!("Commandes : {}", names.join(" ")), None).await
                }
            }
            "uptime" => {
                if !self.consume_cooldown("builtin:uptime", message, 10.0, 0.0) {
                    return Ok(());
                }
                let uptime = uptime_text(&*self.services).await?;
                if uptime == OFFLINE {
                    self.say("La chaîne est hors ligne.", None).await
                } else {
                    self.say(&format!("En direct depuis {uptime}."), None).await
                }
            }
            "followage" => {
                if !self.consume_cooldown("builtin:followage", message, 0.0, 30.0) {
                    return Ok(());
                }
                let followed_at = self.services.followed_at(message.user_id.clone()).await?;
                match followed_at.filter(|date| !date.is_empty()) {
                    Some(date) => {
                        let since = since_text(&date, self.now());
                        self.say(&format!("@{name} suit la chaîne depuis {since}."), None).await
                    }
                    None => self.say(&format!("@{name} ne suit pas encore la chaîne."), None).await,
                }
            }
            "title" => {
                if !parsed.rest.is_empty() && is_mod {
                    let change = ChannelUpdate { title: Some(parsed.rest.clone()), game: None };
                    self.services.update_channel(change).await?;
                    self.say(&format!("Titre mis à jour : {}", parsed.rest), None).await
                } else if self.consume_cooldown("builtin:title", message, 10.0, 0.0) {
                    let channel = self.services.channel_info().await?;
                    self.say(&format!("Titre : {}", channel.title), None).await
                } else {
                    Ok(())
                }
            }
            "game" => {
                if !parsed.rest.is_empty() && is_mod {
                    let change = ChannelUpdate { title: None, game: Some(parsed.rest.clone()) };
                    self.services.update_channel(change).await?;
                    let channel = self.services.channel_info().await?;
                    self.say(&format!("Catégorie mise à jour : {}", channel.game), None).await
                } else if self.consume_cooldown("builtin:game", message, 10.0, 0.0) {
                    let channel = self.services.channel_info().await?;
                    self.say(&format!("Catégorie : {}", channel.game), None).await
                } else {
                    Ok(())
                }
            }
            "ask" => {
                if !settings.ai.enabled {
                    return Ok(());
                }
                if parsed.rest.is_empty() {
                    return self.say(&format!("@{name} pose ta question : {prefix}ask ta question"), None).await;
                }
                self.answer_with_ai(message, &parsed.rest).await
            }
            "clip" => {
                if !self.consume_cooldown("builtin:clip", message, 30.0, 60.0) {
                    return Ok(());
                }
                let url = self.services.create_clip().await?;
                self.say(&format!("Clip créé par {name} : {url}"), None).await
            }
            "so" => {
                let target = parsed.args.first().map(|arg| strip_at(arg)).unwrap_or_default().to_string();
                if target.is_empty() {
                    return self.say(&format!("Utilisation : {prefix}so pseudo"), None).await;
                }
                if self.services.shoutout(target.clone()).await? {
                    self.say(&format!("Allez voir {target} : https://twitch.tv/{}", target.to_lowercase()), None).await
                } else {
                    self.say(&format!("Chaîne introuvable : {target}"), None).await
                }
            }
            "marker" => {
                let description = (!parsed.rest.is_empty()).then(|| parsed.rest.clone());
                self.services.create_marker(description).await?;
                self.say("Repère ajouté à la VOD.", None).await
            }
            "scene" => {
                let scenes = self.services.list_scenes().await?;
                if parsed.rest.is_empty() {
                    return self.say(&format!("Scènes : {}", scenes.join(", ")), None).await;
                }
                let wanted = parsed.rest.to_lowercase();
                let Some(scene) = scenes.iter().find(|scene| scene.to_lowercase() == wanted).cloned() else {
                    return self.say(&format!("Scène inconnue. Disponibles : {}", scenes.join(", ")), None).await;
                };
                self.services.switch_scene(scene.clone()).await?;
                self.say(&format!("Scène : {scene}"), None).await
            }
            "permit" => {
                let target = parsed.args.first().map(|arg| strip_at(arg).to_lowercase()).unwrap_or_default();
                if target.is_empty() {
                    return Ok(());
                }
                let seconds = settings.moderation.links.permit_sec;
                let until = self.now() as f64 + seconds * 1000.0;
                self.state().moderation.permits.insert(target.clone(), until);
                let seconds = js::number_to_string(seconds);
                self.say(&format!("{target} peut poster un lien pendant {seconds} secondes."), None).await
            }
            "addcom" | "editcom" => self.edit_command(parsed).await,
            "delcom" => {
                let name = parsed.args.first().map(|arg| arg.replacen(prefix, "", 1).to_lowercase()).unwrap_or_default();
                if name.is_empty() {
                    return Ok(());
                }
                let removed = self
                    .try_update_settings(|settings| {
                        let before = settings.commands.len();
                        settings.commands.retain(|command| command.name != name);
                        if settings.commands.len() == before { Err(()) } else { Ok(()) }
                    })
                    .is_ok();
                if !removed {
                    return self.say(&format!("Commande inconnue : {name}"), None).await;
                }
                let prefix = self.snapshot().prefix.clone();
                self.say(&format!("Commande {prefix}{name} supprimée."), None).await
            }
            _ => Ok(()),
        }
    }

    async fn edit_command(&self, parsed: &ParsedCommand) -> anyhow::Result<()> {
        let settings = self.snapshot();
        let prefix = settings.prefix.as_str();
        let name = parsed.args.first().map(|arg| arg.replacen(prefix, "", 1).to_lowercase()).unwrap_or_default();
        let response = parsed.args.get(1..).map(|words| words.join(" ")).unwrap_or_default();
        if name.is_empty() || response.is_empty() {
            return self.say(&format!("Utilisation : {prefix}{} nom réponse", parsed.name), None).await;
        }
        if builtin_command(&name).is_some() {
            return self.say(&format!("{prefix}{name} est une commande intégrée."), None).await;
        }
        let existing = find_custom_command(&settings, &name).is_some();
        if parsed.name == "addcom" && existing {
            return self.say(&format!("{prefix}{name} existe déjà : utilise {prefix}editcom."), None).await;
        }
        if parsed.name == "editcom" && !existing {
            return self.say(&format!("Commande inconnue : {name}"), None).await;
        }
        self.upsert_command(&json!({ "name": name, "response": response })).map_err(anyhow::Error::msg)?;
        let prefix = self.snapshot().prefix.clone();
        let verb = if existing { "modifiée" } else { "créée" };
        self.say(&format!("Commande {prefix}{name} {verb}."), None).await
    }

    /// Crée ou modifie une commande en gardant les champs non précisés. `input` suit le format JSON
    /// d'une commande ; seul `name` est obligatoire.
    pub fn upsert_command(&self, input: &Value) -> Result<BotCommand, String> {
        let raw_name = input.get("name").and_then(Value::as_str).unwrap_or_default();
        let name = js::trim(strip_command_mark(raw_name)).to_lowercase();
        if name.is_empty() || !name.chars().all(|c| c == '_' || c == '-' || is_letter_or_number(c)) {
            return Err(format!("Nom de commande invalide : {raw_name}"));
        }
        self.try_update_settings(|settings| {
            let existing = settings.commands.iter().position(|command| command.name == name);
            let mut fields = Map::new();
            fields.insert("aliases".into(), json!([]));
            fields.insert("response".into(), json!(""));
            fields.insert("permission".into(), json!("everyone"));
            fields.insert("cooldownGlobalSec".into(), json!(5));
            fields.insert("cooldownUserSec".into(), json!(0));
            fields.insert("enabled".into(), json!(true));
            fields.insert("actions".into(), json!([]));
            fields.insert("count".into(), json!(0));
            if let Some(index) = existing
                && let Ok(Value::Object(stored)) = serde_json::to_value(&settings.commands[index])
            {
                fields.extend(stored);
            }
            if let Some(given) = input.as_object() {
                fields.extend(given.clone());
            }
            fields.insert("name".into(), Value::String(name.clone()));
            let command: BotCommand =
                serde_json::from_value(Value::Object(fields)).map_err(|error| format!("Commande invalide : {error}"))?;
            match existing {
                Some(index) => settings.commands[index] = command.clone(),
                None => settings.commands.push(command.clone()),
            }
            Ok(command)
        })
    }

    /// Supprime une commande personnalisée. Faux si elle n'existe pas.
    pub fn remove_command(&self, name: &str) -> bool {
        let name = strip_command_mark(name).to_lowercase();
        self.try_update_settings(|settings| {
            let before = settings.commands.len();
            settings.commands.retain(|command| command.name != name);
            if settings.commands.len() == before { Err(()) } else { Ok(()) }
        })
        .is_ok()
    }

    // --- IA ------------------------------------------------------------------

    async fn answer_with_ai(&self, message: &ChatMessage, question: &str) -> anyhow::Result<()> {
        let settings = self.snapshot();
        let ai = &settings.ai;
        if question.is_empty() || !has_permission(message, ai.permission) {
            return Ok(());
        }
        if !self.consume_cooldown("ai", message, ai.cooldown_global_sec, ai.cooldown_user_sec) {
            return Ok(());
        }

        // Plafond horaire : le coût de l'API dépend de l'activité d'inconnus, il doit rester borné.
        let now = self.now();
        let own_id = self.services.bot_user_id();
        let recent_chat = {
            let mut state = self.state();
            state.ai_calls.retain(|&at| now - at < 3_600_000);
            if state.ai_calls.len() as f64 >= ai.max_per_hour {
                None
            } else {
                state.ai_calls.push(now);
                let context: Vec<&ChatMessage> = state
                    .recent
                    .iter()
                    .filter(|entry| entry.id != message.id && own_id.as_deref() != Some(entry.user_id.as_str()))
                    .collect();
                // Comme slice(-n) en JavaScript : 0 garde tout l'historique.
                let start = slice_start(context.len(), -ai.context_messages);
                Some(
                    context[start..]
                        .iter()
                        .map(|entry| ChatLine { user: entry.display_name.clone(), text: entry.text.clone() })
                        .collect::<Vec<_>>(),
                )
            }
        };
        let Some(recent_chat) = recent_chat else {
            self.services.log(LogLevel::Warn, "Plafond horaire de réponses IA atteint.");
            return Ok(());
        };

        let request = AiRequest {
            question: question.to_string(),
            user: message.display_name.clone(),
            persona: ai.persona.clone(),
            model: ai.model.clone(),
            channel: self.services.channel_name(),
            recent_chat,
        };
        let answer = self.services.ask_ai(request).await?;
        if answer.is_empty() {
            return Ok(());
        }

        // Un spectateur peut tenter de manipuler l'IA : ce qu'elle génère passe par les mêmes garde-fous.
        let settings = self.snapshot();
        if contains_banned_word(&answer, &settings.moderation.banned_words.words) {
            self.services.log(LogLevel::Warn, &format!("Réponse IA écartée (mot interdit) pour {}.", message.login));
            return Ok(());
        }
        self.say(&format!("@{} {}", message.display_name, strip_links(&answer)), Some(&message.id)).await
    }

    // --- Messages automatiques -----------------------------------------------

    /// À appeler régulièrement. Envoie les messages dont l'intervalle est écoulé.
    pub async fn tick_timers(&self) {
        let settings = self.snapshot();
        if !settings.enabled {
            return;
        }
        let now = self.now();
        for timer in &settings.timers {
            let due = {
                let mut state = self.state();
                if !timer.enabled || (timer.only_when_live && !state.live) {
                    false
                } else {
                    match state.timer_last_sent.get(&timer.id).copied() {
                        None => {
                            state.timer_last_sent.insert(timer.id.clone(), now); // pas d'envoi immédiat au démarrage
                            false
                        }
                        Some(last) if ((now - last) as f64) < timer.interval_min * 60_000.0 => false,
                        Some(_) if (state.timer_lines_since.get(&timer.id).copied().unwrap_or(0) as f64) < timer.min_chat_lines => false,
                        Some(_) => {
                            state.timer_last_sent.insert(timer.id.clone(), now);
                            state.timer_lines_since.insert(timer.id.clone(), 0);
                            true
                        }
                    }
                }
            };
            if due && let Err(error) = self.say(&timer.message, None).await {
                self.services.log(LogLevel::Error, &format!("Message automatique : {error:#}"));
            }
        }
    }

    // --- Événements de chaîne ------------------------------------------------

    /// Réagit à une notification EventSub de chaîne. Ne lève jamais.
    pub async fn handle_channel_event(&self, kind: &str, event: &Value) {
        if let Err(error) = self.channel_event(kind, event).await {
            self.services.log(LogLevel::Error, &format!("Événement {kind} : {error:#}"));
        }
    }

    async fn channel_event(&self, kind: &str, event: &Value) -> anyhow::Result<()> {
        let user_name = || js::to_string(event.get("user_name"));
        let maybe_anonymous = || {
            if js::truthy(event.get("is_anonymous")) { "Anonyme".to_string() } else { user_name() }
        };
        match kind {
            "stream.online" => self.set_live(true),
            "stream.offline" => self.set_live(false),
            "channel.follow" => {
                self.celebrate(BotEventType::Follow, Celebration { user: user_name(), ..Default::default() }).await?;
            }
            "channel.subscribe" => {
                if js::truthy(event.get("is_gift")) {
                    return Ok(()); // déjà annoncé par l'événement du cadeau
                }
                self.celebrate(BotEventType::Subscribe, Celebration { user: user_name(), ..Default::default() }).await?;
            }
            "channel.subscription.message" => {
                let celebration = Celebration {
                    user: user_name(),
                    months: Some(js::number_or(event.get("cumulative_months"), 0.0)),
                    message: event.get("message").and_then(|message| message.get("text")).and_then(Value::as_str).map(String::from),
                    ..Default::default()
                };
                self.celebrate(BotEventType::Resub, celebration).await?;
            }
            "channel.subscription.gift" => {
                let celebration =
                    Celebration { user: maybe_anonymous(), amount: Some(js::number_or(event.get("total"), 1.0)), ..Default::default() };
                self.celebrate(BotEventType::Gift, celebration).await?;
            }
            "channel.cheer" => {
                let celebration = Celebration {
                    user: maybe_anonymous(),
                    amount: Some(js::number_or(event.get("bits"), 0.0)),
                    message: event.get("message").and_then(Value::as_str).map(String::from),
                    ..Default::default()
                };
                self.celebrate(BotEventType::Cheer, celebration).await?;
            }
            "channel.raid" => {
                let raider = js::to_string(event.get("from_broadcaster_user_name"));
                let login = match event.get("from_broadcaster_user_login") {
                    login if js::is_nullish(login) => raider.clone(),
                    login => js::to_string(login),
                };
                let celebration =
                    Celebration { user: raider, amount: Some(js::number_or(event.get("viewers"), 0.0)), ..Default::default() };
                self.celebrate(BotEventType::Raid, celebration).await?;
                if self.snapshot().auto_shoutout_on_raid {
                    self.services.shoutout(login).await?;
                }
            }
            "channel.channel_points_custom_reward_redemption.add" => self.run_reward(event).await?,
            _ => {}
        }
        Ok(())
    }

    /// Déclenche l'alerte d'une règle personnalisée : même chemin qu'un follow. `skip_chat` sert aux essais.
    pub async fn fire_alert_rule(&self, rule: &AlertRule, who: Viewer, skip_chat: bool) -> anyhow::Result<()> {
        let resolve = |name: &str, _: &str| match name {
            "user" => Resolution::Ready(who.display_name.clone()),
            "login" => Resolution::Ready(who.login.clone()),
            "channel" => Resolution::Ready(self.services.channel_name()),
            _ => Resolution::Unknown,
        };

        let message = if rule.message.is_empty() { None } else { Some(render_template(&rule.message, resolve).await?) };
        let media = (!rule.media_path.is_empty()).then(|| AlertMedia {
            media_path: rule.media_path.clone(),
            duration_sec: rule.duration_sec,
            sound_path: None,
        });
        self.services.alert(BotAlert {
            kind: BotAlertType::Custom,
            user: who.display_name.clone(),
            amount: None,
            message,
            media_key: media.as_ref().map(|_| format!("rule:{}", rule.id)),
            media,
            rule_id: Some(rule.id.clone()),
            label: Some(rule.label.clone()),
            duration_sec: Some(rule.duration_sec),
            avatar_url: who.avatar_url.clone(),
            sound: sound_cue_for_rule(rule, &who.login),
        });
        if !rule.chat_message.is_empty() && !skip_chat {
            let text = render_template(&rule.chat_message, resolve).await?;
            self.say(&text, None).await?;
        }
        Ok(())
    }

    async fn check_keyword_rules(&self, message: &ChatMessage) -> anyhow::Result<()> {
        let settings = self.snapshot();
        let text = normalize_for_match(&message.text);
        for rule in &settings.alert_rules {
            let AlertTrigger::ChatKeyword { keywords, permission, cooldown_sec } = &rule.trigger else {
                continue;
            };
            if !rule.enabled || !has_permission(message, *permission) {
                continue;
            }
            if !keywords.iter().any(|keyword| text.contains(&normalize_for_match(keyword))) {
                continue;
            }
            if !self.consume_cooldown(&format!("rule:{}", rule.id), message, *cooldown_sec, 0.0) {
                continue;
            }
            let who = Viewer { login: message.login.clone(), display_name: message.display_name.clone(), avatar_url: None };
            self.fire_alert_rule(rule, who, false).await?;
        }
        Ok(())
    }

    /// Alerte d'un événement de chaîne, avec son média et sa musique.
    pub fn event_alert(&self, kind: BotEventType, user: String, amount: Option<f64>, message: Option<String>) -> BotAlert {
        let media = self.snapshot().alerts.get(&kind).cloned();
        BotAlert {
            kind: kind.into(),
            user,
            amount,
            message,
            media_key: media.as_ref().filter(|media| !media.media_path.is_empty()).map(|_| kind.as_str().to_string()),
            sound: sound_cue_for_event(kind, media.as_ref()),
            media,
            rule_id: None,
            label: None,
            duration_sec: None,
            avatar_url: None,
        }
    }

    async fn celebrate(&self, kind: BotEventType, data: Celebration) -> anyhow::Result<()> {
        self.services.alert(self.event_alert(kind, data.user.clone(), data.amount.or(data.months), data.message.clone()));

        let settings = self.snapshot();
        let template = settings.events.get(kind);
        if !settings.enabled || !template.enabled || template.message.is_empty() {
            return Ok(());
        }
        let text = render_template(&template.message, |name, _| match name {
            "user" => Resolution::Ready(data.user.clone()),
            "amount" => Resolution::Ready(js::number_to_string(data.amount.unwrap_or(0.0))),
            "months" => Resolution::Ready(js::number_to_string(data.months.unwrap_or(0.0))),
            "channel" => Resolution::Ready(self.services.channel_name()),
            _ => Resolution::Unknown,
        })
        .await?;
        self.say(&text, None).await
    }

    async fn run_reward(&self, event: &Value) -> anyhow::Result<()> {
        let title = js::to_string(event.get("reward").and_then(|reward| reward.get("title"))).to_lowercase();
        let settings = self.snapshot();
        let Some(rule) = settings.rewards.iter().find(|rule| rule.enabled && rule.reward.to_lowercase() == title) else {
            return Ok(());
        };

        let user = js::to_string(event.get("user_name"));
        let input = js::to_string(event.get("user_input"));
        let services = self.services.clone();
        let render: Renderer = Arc::new(move |text: String| -> BoxFuture<'static, anyhow::Result<String>> {
            let (services, user, input) = (services.clone(), user.clone(), input.clone());
            Box::pin(async move {
                render_template(&text, |name, _| match name {
                    "user" => Resolution::Ready(user.clone()),
                    "input" | "args" => Resolution::Ready(input.clone()),
                    "channel" => Resolution::Ready(services.channel_name()),
                    _ => Resolution::Unknown,
                })
                .await
            })
        });

        for action in &rule.actions {
            if let Err(error) = self.services.run_action(action.clone(), render.clone()).await {
                self.services.log(LogLevel::Error, &format!("Récompense « {} » : {error:#}", rule.reward));
            }
        }
        if !rule.message.is_empty() {
            let text = render(rule.message.clone()).await?;
            self.say(&text, None).await?;
        }
        Ok(())
    }

    async fn say(&self, text: &str, reply_to_id: Option<&str>) -> anyhow::Result<()> {
        let safe = sanitize_outgoing(text, MAX_MESSAGE_LENGTH);
        if safe.is_empty() {
            return Ok(());
        }
        self.services.say(safe, reply_to_id.map(String::from)).await
    }
}

/// Début de `slice(start)` en JavaScript, pour une liste de cette longueur.
fn slice_start(len: usize, start: f64) -> usize {
    let relative = if start.is_nan() { 0.0 } else { start.trunc() };
    if relative < 0.0 { (len as f64 + relative).max(0.0) as usize } else { relative.min(len as f64) as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analyse_des_commandes() {
        let parsed = parse_command_line("!So  @Amie  merci ", "!").unwrap();
        assert_eq!(parsed.name, "so");
        assert_eq!(parsed.args, vec!["@Amie", "merci"]);
        assert_eq!(parsed.rest, "@Amie merci");
        assert!(parse_command_line("!  ", "!").is_none());
        assert!(parse_command_line("salut", "!").is_none());
    }

    #[test]
    fn mentions() {
        assert_eq!(mention_end("@MonBot salut", 0, "monbot"), Some(7));
        assert_eq!(mention_end("@monbots", 0, "monbot"), None);
        assert_eq!(mention_end("@monbot_", 0, "monbot"), None);
        assert_eq!(mention_end("@monbot,", 0, "monbot"), Some(7));
        assert_eq!(mention_end("@mo", 0, "monbot"), None);
    }

    #[test]
    fn dates_comme_new_date() {
        assert_eq!(parse_date("2025-01-01T00:00:00Z").unwrap().timestamp_millis(), 1_735_689_600_000);
        assert_eq!(parse_date("2025-01-01").unwrap().timestamp_millis(), 1_735_689_600_000);
        assert!(parse_date("pas une date").is_none());
    }

    #[test]
    fn debut_de_slice() {
        assert_eq!(slice_start(5, -2.0), 3);
        assert_eq!(slice_start(5, -10.0), 0);
        assert_eq!(slice_start(5, -0.0), 0);
    }
}
