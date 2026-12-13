// Assemble le moteur du bot avec Twitch (Helix, EventSub) et OBS.
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::future::{BoxFuture, join_all};
use serde::Serialize;
use serde_json::{Value, json};

use obscontrol_bot::{
    AiRequest, AlertRule, BotAction, BotAlert, BotEngine, BotServices, BotSettings, ChannelInfo, ChannelUpdate, ChatMessage, Chatter,
    LogLevel, PresenceDeps, PresenceTracker, Renderer, StreamInfo, Viewer, to_chat_message,
};
use obscontrol_obs::ObsClient;
use obscontrol_twitch::{AccountStore, EventSubClient, EventSubEvent, EventSubOptions, Helix, TwitchRole};

const TIMER_TICK: Duration = Duration::from_secs(15);
/// Évite de solliciter l'API Twitch à chaque variable de réponse.
const CHANNEL_CACHE: Duration = Duration::from_secs(15);
/// Twitch rafraîchit lui-même sa liste de spectateurs avec quelques minutes de retard : inutile d'aller plus vite.
const PRESENCE_POLL: Duration = Duration::from_secs(30);
const CHATTERS_SCOPE: &str = "moderator:read:chatters";

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresentStar {
    pub login: String,
    pub display_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Clone, Debug)]
pub enum BotEvent {
    Status,
    Chat(ChatMessage),
    Alert(BotAlert),
    Presence(Vec<PresentStar>),
    Log(LogLevel, String),
    Accounts,
}

pub type AskAi = Arc<dyn Fn(AiRequest) -> BoxFuture<'static, anyhow::Result<String>> + Send + Sync>;

pub struct RuntimeOptions {
    pub helix: Arc<Helix>,
    pub accounts: Arc<dyn AccountStore>,
    pub obs: ObsClient,
    pub settings: BotSettings,
    pub save: Arc<dyn Fn(&BotSettings) + Send + Sync>,
    pub ask_ai: AskAi,
    pub emit: Arc<dyn Fn(BotEvent) + Send + Sync>,
    /// Tests pilotés : faux serveur EventSub et relevé des spectateurs plus fréquent.
    pub eventsub_url: Option<String>,
    pub presence_poll: Option<Duration>,
}

struct Shared {
    helix: Arc<Helix>,
    accounts: Arc<dyn AccountStore>,
    obs: ObsClient,
    save: Arc<dyn Fn(&BotSettings) + Send + Sync>,
    ask_ai: AskAi,
    emit: Arc<dyn Fn(BotEvent) + Send + Sync>,
    live: AtomicBool,
    running: AtomicBool,
    chat_connected: AtomicBool,
    events_connected: AtomicBool,
    last_error: Mutex<Option<String>>,
    channel_cache: Mutex<Option<(Instant, ChannelInfo)>>,
    stream_cache: Mutex<Option<(Instant, StreamInfo)>>,
    avatars: Mutex<HashMap<String, String>>,
    engine: OnceLock<Arc<BotEngine>>,
    presence: OnceLock<Arc<PresenceTracker>>,
}

impl Shared {
    fn engine(&self) -> &Arc<BotEngine> {
        self.engine.get().expect("moteur initialisé")
    }

    fn presence(&self) -> &Arc<PresenceTracker> {
        self.presence.get().expect("Star tracker initialisé")
    }

    fn log(&self, level: LogLevel, message: impl Into<String>) {
        (self.emit)(BotEvent::Log(level, message.into()));
    }

    fn chat_account_role(&self) -> TwitchRole {
        if self.accounts.get(TwitchRole::Bot).is_some() { TwitchRole::Bot } else { TwitchRole::Broadcaster }
    }

    /// Avatar d'un compte, gardé en mémoire. Son absence n'empêche jamais l'alerte.
    async fn avatar_for(&self, login: &str) -> Option<String> {
        if let Some(known) = self.avatars.lock().unwrap().get(login).cloned() {
            return Some(known);
        }
        let user = self.helix.get_user_by_login(login).await.ok().flatten()?;
        if !user.avatar_url.is_empty() {
            self.avatars.lock().unwrap().insert(login.to_string(), user.avatar_url.clone());
        }
        Some(user.avatar_url)
    }

    fn known_avatar(&self, login: &str) -> Option<String> {
        self.avatars.lock().unwrap().get(login).cloned()
    }
}

struct Services(Arc<Shared>);

/// Exécute les actions OBS déclenchées par le chat ou les points de chaîne.
async fn run_obs_action(obs: &ObsClient, action: BotAction, render: Renderer) -> anyhow::Result<()> {
    match action {
        BotAction::SwitchScene { scene } => {
            obs.request("SetCurrentProgramScene", json!({ "sceneName": scene })).await?;
        }
        BotAction::ToggleSource { scene, source, visible, duration_sec } => {
            let found = obs.request("GetSceneItemId", json!({ "sceneName": scene, "sourceName": source })).await?;
            let target = json!({ "sceneName": scene, "sceneItemId": found["sceneItemId"] });
            let current = obs.request("GetSceneItemEnabled", target.clone()).await?;
            let next = visible.unwrap_or(!current["sceneItemEnabled"].as_bool().unwrap_or(false));
            let mut change = target.clone();
            change["sceneItemEnabled"] = Value::Bool(next);
            obs.request("SetSceneItemEnabled", change).await?;
            if let Some(seconds) = duration_sec.filter(|s| *s > 0.0) {
                let obs = obs.clone();
                crate::spawn(async move {
                    tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
                    let mut back = target;
                    back["sceneItemEnabled"] = Value::Bool(!next);
                    let _ = obs.request("SetSceneItemEnabled", back).await;
                });
            }
        }
        BotAction::SetText { source, text } => {
            let text = render(text).await?;
            obs.request("SetInputSettings", json!({ "inputName": source, "inputSettings": { "text": text }, "overlay": true })).await?;
        }
        BotAction::RestartMedia { source } => {
            obs.request(
                "TriggerMediaInputAction",
                json!({ "inputName": source, "mediaAction": "OBS_WEBSOCKET_MEDIA_INPUT_ACTION_RESTART" }),
            )
            .await?;
        }
        BotAction::Hotkey { name } => {
            obs.request("TriggerHotkeyByName", json!({ "hotkeyName": name })).await?;
        }
        BotAction::MuteInput { input, muted } => match muted {
            None => {
                obs.request("ToggleInputMute", json!({ "inputName": input })).await?;
            }
            Some(muted) => {
                obs.request("SetInputMute", json!({ "inputName": input, "inputMuted": muted })).await?;
            }
        },
    }
    Ok(())
}

impl BotServices for Services {
    fn bot_user_id(&self) -> Option<String> {
        self.0.accounts.get(self.0.chat_account_role()).map(|account| account.user_id)
    }

    fn bot_login(&self) -> Option<String> {
        self.0.accounts.get(self.0.chat_account_role()).map(|account| account.login)
    }

    fn channel_name(&self) -> String {
        self.0.accounts.get(TwitchRole::Broadcaster).map(|account| account.display_name).unwrap_or_default()
    }

    fn say(&self, text: String, reply_to_id: Option<String>) -> BoxFuture<'_, anyhow::Result<()>> {
        // EventSub renvoie aussi nos propres messages, ce qui les affiche dans l'application.
        Box::pin(async move { Ok(self.0.helix.send_chat_message(&text, reply_to_id.as_deref()).await?) })
    }

    fn delete_message(&self, message_id: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            if message_id.is_empty() {
                return Ok(()); // sans identifiant, Twitch effacerait tout le chat
            }
            Ok(self.0.helix.delete_message(&message_id).await?)
        })
    }

    fn timeout_user(&self, user_id: String, seconds: u32, reason: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move { Ok(self.0.helix.timeout_user(&user_id, seconds as u64, &reason).await?) })
    }

    fn channel_info(&self) -> BoxFuture<'_, anyhow::Result<ChannelInfo>> {
        Box::pin(async move {
            if let Some((at, value)) = self.0.channel_cache.lock().unwrap().clone() {
                if at.elapsed() < CHANNEL_CACHE {
                    return Ok(value);
                }
            }
            let channel = self.0.helix.get_channel().await?;
            let value = ChannelInfo { title: channel.title, game: channel.game };
            *self.0.channel_cache.lock().unwrap() = Some((Instant::now(), value.clone()));
            Ok(value)
        })
    }

    fn stream_info(&self) -> BoxFuture<'_, anyhow::Result<StreamInfo>> {
        Box::pin(async move {
            if let Some((at, value)) = self.0.stream_cache.lock().unwrap().clone() {
                if at.elapsed() < CHANNEL_CACHE {
                    return Ok(value);
                }
            }
            let stream = self.0.helix.get_stream().await?;
            let value = StreamInfo { live: stream.live, viewers: stream.viewers, started_at: stream.started_at };
            *self.0.stream_cache.lock().unwrap() = Some((Instant::now(), value.clone()));
            Ok(value)
        })
    }

    fn update_channel(&self, change: ChannelUpdate) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let mut game_id = None;
            if let Some(game) = change.game.as_deref().filter(|g| !g.is_empty()) {
                let category = self.0.helix.find_category(game).await?.ok_or_else(|| anyhow::anyhow!("Catégorie introuvable : {game}"))?;
                game_id = Some(category.id);
            }
            self.0.helix.update_channel(change.title.as_deref(), game_id.as_deref(), None).await?;
            *self.0.channel_cache.lock().unwrap() = None;
            Ok(())
        })
    }

    fn followed_at(&self, user_id: String) -> BoxFuture<'_, anyhow::Result<Option<String>>> {
        Box::pin(async move { Ok(self.0.helix.get_followed_at(&user_id).await?) })
    }

    fn create_clip(&self) -> BoxFuture<'_, anyhow::Result<String>> {
        Box::pin(async move { Ok(format!("https://clips.twitch.tv/{}", self.0.helix.create_clip().await?.id)) })
    }

    fn create_marker(&self, description: Option<String>) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move { Ok(self.0.helix.create_marker(description.as_deref().filter(|d| !d.is_empty())).await?) })
    }

    fn shoutout(&self, login: String) -> BoxFuture<'_, anyhow::Result<bool>> {
        Box::pin(async move {
            let Some(user) = self.0.helix.get_user_by_login(&login).await? else { return Ok(false) };
            self.0.helix.shoutout(&user.id).await?;
            Ok(true)
        })
    }

    fn list_scenes(&self) -> BoxFuture<'_, anyhow::Result<Vec<String>>> {
        Box::pin(async move {
            let list = self.0.obs.call("GetSceneList", None).await?;
            let mut scenes: Vec<String> =
                list["scenes"].as_array().into_iter().flatten().filter_map(|scene| scene["sceneName"].as_str().map(String::from)).collect();
            scenes.reverse();
            Ok(scenes)
        })
    }

    fn switch_scene(&self, scene: String) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            self.0.obs.request("SetCurrentProgramScene", json!({ "sceneName": scene })).await?;
            Ok(())
        })
    }

    fn run_action(&self, action: BotAction, render: Renderer) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move { run_obs_action(&self.0.obs, action, render).await })
    }

    fn ask_ai(&self, request: AiRequest) -> BoxFuture<'_, anyhow::Result<String>> {
        (self.0.ask_ai)(request)
    }

    fn persist(&self, settings: &BotSettings) {
        (self.0.save)(settings);
    }

    fn alert(&self, alert: BotAlert) {
        (self.0.emit)(BotEvent::Alert(alert));
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.0.log(level, message);
    }
}

struct Presence(Arc<Shared>);

impl PresenceDeps for Presence {
    fn fetch_chatters(&self) -> BoxFuture<'_, anyhow::Result<Vec<Chatter>>> {
        Box::pin(async move {
            let chatters = self.0.helix.get_chatters().await?;
            Ok(chatters.into_iter().map(|c| Chatter { login: c.login, display_name: c.display_name }).collect())
        })
    }

    fn rules(&self) -> Vec<AlertRule> {
        self.0.engine().snapshot().alert_rules.clone()
    }

    fn is_live(&self) -> bool {
        self.0.live.load(Ordering::SeqCst)
    }

    fn is_enabled(&self) -> bool {
        self.0.running.load(Ordering::SeqCst) && self.0.engine().snapshot().enabled
    }

    fn can_list_viewers(&self) -> bool {
        self.0.helix.has_scope(TwitchRole::Broadcaster, CHATTERS_SCOPE)
    }

    fn on_arrival(&self, rule: &AlertRule, chatter: &Chatter) {
        let shared = self.0.clone();
        let rule = rule.clone();
        let chatter = chatter.clone();
        crate::spawn(async move {
            let avatar_url = shared.avatar_for(&chatter.login).await;
            let viewer = Viewer { login: chatter.login, display_name: chatter.display_name, avatar_url };
            if let Err(error) = shared.engine().fire_alert_rule(&rule, viewer, false).await {
                shared.log(LogLevel::Error, format!("Règle « {} » : {error}", rule.name));
            }
        });
    }

    fn on_change(&self, present: &[Chatter]) {
        let shared = self.0.clone();
        let present = present.to_vec();
        crate::spawn(async move {
            let stars = join_all(present.into_iter().map(|chatter| {
                let shared = shared.clone();
                async move {
                    let avatar_url = shared.avatar_for(&chatter.login).await;
                    PresentStar { login: chatter.login, display_name: chatter.display_name, avatar_url }
                }
            }))
            .await;
            (shared.emit)(BotEvent::Presence(stars));
            (shared.emit)(BotEvent::Status);
        });
    }

    fn on_error(&self, message: &str) {
        self.0.log(LogLevel::Warn, format!("Star tracker : {message}"));
    }
}

#[derive(Default)]
struct Clients {
    chat: Option<EventSubClient>,
    events: Option<EventSubClient>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

pub struct BotRuntime {
    shared: Arc<Shared>,
    clients: Mutex<Clients>,
    eventsub_url: Option<String>,
    presence_poll: Duration,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceSummary {
    pub active: bool,
    pub last_poll_at: Option<i64>,
    pub present: Vec<PresentStar>,
    pub error: Option<String>,
    pub missing_scope: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BotStatus {
    pub running: bool,
    pub chat_connected: bool,
    pub events_connected: bool,
    pub broadcaster: Option<String>,
    pub bot: Option<String>,
    pub last_error: Option<String>,
    pub presence: PresenceSummary,
}

impl BotRuntime {
    pub fn new(options: RuntimeOptions) -> Arc<Self> {
        let shared = Arc::new(Shared {
            helix: options.helix,
            accounts: options.accounts,
            obs: options.obs,
            save: options.save,
            ask_ai: options.ask_ai,
            emit: options.emit,
            live: AtomicBool::new(false),
            running: AtomicBool::new(false),
            chat_connected: AtomicBool::new(false),
            events_connected: AtomicBool::new(false),
            last_error: Mutex::new(None),
            channel_cache: Mutex::new(None),
            stream_cache: Mutex::new(None),
            avatars: Mutex::new(HashMap::new()),
            engine: OnceLock::new(),
            presence: OnceLock::new(),
        });
        let engine = Arc::new(BotEngine::new(options.settings, Arc::new(Services(shared.clone()))));
        let _ = shared.engine.set(engine);
        let _ = shared.presence.set(Arc::new(PresenceTracker::new(Arc::new(Presence(shared.clone())))));
        Arc::new(BotRuntime {
            shared,
            clients: Mutex::new(Clients::default()),
            eventsub_url: options.eventsub_url,
            presence_poll: options.presence_poll.unwrap_or(PRESENCE_POLL),
        })
    }

    pub fn engine(&self) -> &Arc<BotEngine> {
        self.shared.engine()
    }

    pub fn presence(&self) -> &Arc<PresenceTracker> {
        self.shared.presence()
    }

    pub fn log(&self, level: LogLevel, message: impl Into<String>) {
        self.shared.log(level, message);
    }

    pub fn emit_accounts(&self) {
        (self.shared.emit)(BotEvent::Accounts);
    }

    /// Personnes présentes, avec leur avatar déjà connu.
    pub fn present_stars(&self) -> Vec<PresentStar> {
        self.presence()
            .status()
            .present
            .into_iter()
            .map(|chatter| PresentStar {
                avatar_url: self.shared.known_avatar(&chatter.login),
                login: chatter.login,
                display_name: chatter.display_name,
            })
            .collect()
    }

    pub fn is_running(&self) -> bool {
        self.shared.running.load(Ordering::SeqCst)
    }

    pub fn status(&self) -> BotStatus {
        let presence = self.presence().status();
        let has_broadcaster = self.shared.accounts.get(TwitchRole::Broadcaster).is_some();
        BotStatus {
            running: self.is_running(),
            chat_connected: self.shared.chat_connected.load(Ordering::SeqCst),
            events_connected: self.shared.events_connected.load(Ordering::SeqCst),
            broadcaster: self.shared.accounts.get(TwitchRole::Broadcaster).map(|a| a.display_name),
            bot: self.shared.accounts.get(TwitchRole::Bot).map(|a| a.display_name),
            last_error: self.shared.last_error.lock().unwrap().clone(),
            presence: PresenceSummary {
                active: presence.active,
                last_poll_at: presence.last_poll_at,
                present: self.present_stars(),
                error: presence.error,
                // Connexion antérieure à l'ajout du Star tracker : il faut reconnecter la chaîne.
                missing_scope: has_broadcaster && !self.shared.helix.has_scope(TwitchRole::Broadcaster, CHATTERS_SCOPE),
            },
        }
    }

    fn emit_status(&self) {
        (self.shared.emit)(BotEvent::Status);
    }

    fn set_live(shared: &Shared, live: bool) {
        shared.live.store(live, Ordering::SeqCst);
        shared.engine().set_live(live);
    }

    /// Abonnements de chaîne. Chacun est tenté séparément : l'échec d'un seul (compte sans droit
    /// aux abonnés, par exemple) ne doit pas priver le bot des autres.
    async fn subscribe_channel_events(shared: Arc<Shared>, session_id: String) -> anyhow::Result<()> {
        let id = shared.helix.require_account(TwitchRole::Broadcaster)?.user_id;
        let subscriptions: Vec<(&str, &str, Vec<(&str, String)>)> = vec![
            ("channel.follow", "2", vec![("broadcaster_user_id", id.clone()), ("moderator_user_id", id.clone())]),
            ("channel.subscribe", "1", vec![("broadcaster_user_id", id.clone())]),
            ("channel.subscription.message", "1", vec![("broadcaster_user_id", id.clone())]),
            ("channel.subscription.gift", "1", vec![("broadcaster_user_id", id.clone())]),
            ("channel.cheer", "1", vec![("broadcaster_user_id", id.clone())]),
            ("channel.raid", "1", vec![("to_broadcaster_user_id", id.clone())]),
            ("channel.channel_points_custom_reward_redemption.add", "1", vec![("broadcaster_user_id", id.clone())]),
            ("stream.online", "1", vec![("broadcaster_user_id", id.clone())]),
            ("stream.offline", "1", vec![("broadcaster_user_id", id.clone())]),
        ];
        let attempts = subscriptions.iter().map(|(kind, version, condition)| {
            let shared = shared.clone();
            let session_id = session_id.clone();
            async move {
                let condition: Vec<(&str, &str)> = condition.iter().map(|(k, v)| (*k, v.as_str())).collect();
                (kind.to_string(), shared.helix.subscribe_eventsub(TwitchRole::Broadcaster, kind, version, &condition, &session_id).await)
            }
        });
        for (kind, result) in join_all(attempts).await {
            if let Err(error) = result {
                shared.log(LogLevel::Warn, format!("Événement {kind} indisponible : {error}"));
            }
        }
        Ok(())
    }

    fn on_notification(shared: &Arc<Shared>, kind: String, event: Value) {
        if kind == "channel.chat.message" {
            let message = to_chat_message(&event, chrono::Utc::now().timestamp_millis());
            (shared.emit)(BotEvent::Chat(message.clone()));
            shared.presence().note_chatter(&message.login, &message.display_name);
            let engine = shared.engine().clone();
            crate::spawn(async move { engine.handle_message(message).await });
            return;
        }
        if kind == "stream.online" || kind == "stream.offline" {
            *shared.stream_cache.lock().unwrap() = None;
            Self::set_live(shared, kind == "stream.online");
            let presence = shared.presence().clone();
            // Nouveau direct : chacun peut de nouveau déclencher son alerte.
            if kind == "stream.online" {
                presence.reset_session();
            }
            crate::spawn(async move { presence.poll().await });
        }
        let engine = shared.engine().clone();
        crate::spawn(async move { engine.handle_channel_event(&kind, &event).await });
    }

    fn spawn_client(
        self: &Arc<Self>,
        label: &str,
        subscribe: obscontrol_twitch::SubscribeFn,
        owns_events: bool,
        owns_chat: bool,
    ) -> EventSubClient {
        let (client, mut receiver) =
            EventSubClient::start(EventSubOptions { url: self.eventsub_url.clone(), label: label.to_string(), subscribe });
        let runtime = Arc::downgrade(self);
        let label = label.to_string();
        let task = crate::spawn(async move {
            while let Some(event) = receiver.recv().await {
                let Some(runtime) = runtime.upgrade() else { break };
                let shared = runtime.shared.clone();
                match event {
                    EventSubEvent::Connected | EventSubEvent::Disconnected(_) => {
                        let connected = matches!(event, EventSubEvent::Connected);
                        if owns_chat {
                            shared.chat_connected.store(connected, Ordering::SeqCst);
                        }
                        if owns_events {
                            shared.events_connected.store(connected, Ordering::SeqCst);
                        }
                        runtime.emit_status();
                    }
                    EventSubEvent::Notification { kind, event } => Self::on_notification(&shared, kind, event),
                    EventSubEvent::Revoked { kind, status } => {
                        shared.log(LogLevel::Warn, format!("Abonnement {kind} révoqué par Twitch ({status})."))
                    }
                    EventSubEvent::Error(message) => {
                        *shared.last_error.lock().unwrap() = Some(message.clone());
                        shared.log(LogLevel::Error, format!("EventSub ({label}) : {message}"));
                        runtime.emit_status();
                    }
                }
            }
        });
        self.clients.lock().unwrap().tasks.push(task);
        client
    }

    /// Connecte le chat et les événements. Le compte streamer est requis.
    pub fn start(self: &Arc<Self>) -> anyhow::Result<()> {
        if self.is_running() {
            return Ok(());
        }
        let broadcaster =
            self.shared.accounts.get(TwitchRole::Broadcaster).ok_or_else(|| anyhow::anyhow!("Connecte d'abord ta chaîne Twitch."))?;
        self.shared.running.store(true, Ordering::SeqCst);
        *self.shared.last_error.lock().unwrap() = None;
        let chat_role = self.shared.chat_account_role();
        // Un abonnement EventSub utilise le jeton de son propriétaire : deux comptes, deux connexions.
        let separate = chat_role == TwitchRole::Bot;

        let shared = self.shared.clone();
        let broadcaster_id = broadcaster.user_id.clone();
        let chat_subscribe: obscontrol_twitch::SubscribeFn = Arc::new(move |session_id: String| {
            let shared = shared.clone();
            let broadcaster_id = broadcaster_id.clone();
            Box::pin(async move {
                let chatter = shared.helix.require_account(chat_role)?;
                shared
                    .helix
                    .subscribe_eventsub(
                        chat_role,
                        "channel.chat.message",
                        "1",
                        &[("broadcaster_user_id", broadcaster_id.as_str()), ("user_id", chatter.user_id.as_str())],
                        &session_id,
                    )
                    .await?;
                if !separate {
                    Self::subscribe_channel_events(shared, session_id).await?;
                }
                Ok(())
            })
        });
        let chat = self.spawn_client("chat", chat_subscribe, !separate, true);
        self.clients.lock().unwrap().chat = Some(chat);

        if separate {
            let shared = self.shared.clone();
            let events_subscribe: obscontrol_twitch::SubscribeFn =
                Arc::new(move |session_id: String| Box::pin(Self::subscribe_channel_events(shared.clone(), session_id)));
            let events = self.spawn_client("événements", events_subscribe, true, false);
            self.clients.lock().unwrap().events = Some(events);
        }

        let engine = self.engine().clone();
        let timers = crate::spawn(async move {
            let mut interval = tokio::time::interval(TIMER_TICK);
            interval.tick().await;
            loop {
                interval.tick().await;
                engine.tick_timers().await;
            }
        });
        let presence = self.presence().clone();
        let poll_every = self.presence_poll;
        let polling = crate::spawn(async move {
            let mut interval = tokio::time::interval(poll_every);
            interval.tick().await;
            loop {
                interval.tick().await;
                presence.poll().await;
            }
        });
        let shared = self.shared.clone();
        let initial = crate::spawn(async move {
            if let Ok(stream) = shared.helix.get_stream().await {
                Self::set_live(&shared, stream.live);
                shared.presence().poll().await;
            }
        });
        self.clients.lock().unwrap().tasks.extend([timers, polling, initial]);
        self.emit_status();
        Ok(())
    }

    pub fn stop(&self) {
        self.shared.running.store(false, Ordering::SeqCst);
        let clients = std::mem::take(&mut *self.clients.lock().unwrap());
        for client in [clients.chat, clients.events].into_iter().flatten() {
            client.stop();
        }
        for task in clients.tasks {
            task.abort();
        }
        self.shared.chat_connected.store(false, Ordering::SeqCst);
        self.shared.events_connected.store(false, Ordering::SeqCst);
        self.emit_status();
    }

    /// Reconnecte après un changement de compte.
    pub fn restart(self: &Arc<Self>) -> anyhow::Result<()> {
        self.stop();
        self.start()
    }
}
