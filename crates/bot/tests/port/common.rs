// Faux services pour piloter le moteur sans réseau.
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use obscontrol_bot::{
    AiRequest, BotAction, BotAlert, BotEngine, BotServices, BotSettings, BoxFuture, ChannelInfo, ChannelUpdate, ChatMessage, LogLevel,
    Renderer, StreamInfo, default_bot_settings,
};

pub struct FakeState {
    pub said: Vec<(String, Option<String>)>,
    pub deleted: Vec<String>,
    pub timeouts: Vec<(String, u32)>,
    pub actions: Vec<BotAction>,
    pub rendered: Vec<String>,
    pub ai_requests: Vec<AiRequest>,
    pub alerts: Vec<BotAlert>,
    pub logs: Vec<String>,
    pub persisted: usize,
    pub time: i64,
    /// Réponse de l'IA ; une erreur la fait échouer.
    pub ai_answer: Result<String, String>,
    pub scenes: Vec<String>,
    pub switched: Vec<String>,
    pub channel: ChannelInfo,
    pub stream: StreamInfo,
    pub updates: Vec<ChannelUpdate>,
    pub shoutouts: Vec<String>,
    /// Erreur renvoyée par l'effacement d'un message.
    pub delete_error: Option<String>,
    /// Type d'action qui échoue.
    pub failing_action: Option<&'static str>,
    pub bot_user_id: Option<String>,
    pub bot_login: Option<String>,
    pub channel_name: String,
}

pub struct Fake(Mutex<FakeState>);

impl Fake {
    /// Comme le faux service des tests du moteur.
    pub fn new() -> Arc<Self> {
        let started =
            chrono::DateTime::from_timestamp_millis(1_000_000 - 3_660_000).unwrap().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        Arc::new(Self(Mutex::new(FakeState {
            said: Vec::new(),
            deleted: Vec::new(),
            timeouts: Vec::new(),
            actions: Vec::new(),
            rendered: Vec::new(),
            ai_requests: Vec::new(),
            alerts: Vec::new(),
            logs: Vec::new(),
            persisted: 0,
            time: 1_000_000,
            ai_answer: Ok("Réponse IA".to_string()),
            scenes: vec!["Jeu".to_string(), "Pause".to_string()],
            switched: Vec::new(),
            channel: ChannelInfo { title: "Mon titre".to_string(), game: "Minecraft".to_string() },
            stream: StreamInfo { live: true, viewers: 42, started_at: Some(started) },
            updates: Vec::new(),
            shoutouts: Vec::new(),
            delete_error: None,
            failing_action: None,
            bot_user_id: Some("bot".to_string()),
            bot_login: Some("monbot".to_string()),
            channel_name: "MaChaine".to_string(),
        })))
    }

    /// Comme les services partiels des tests d'alertes : sans compte de bot.
    pub fn minimal() -> Arc<Self> {
        let fake = Self::new();
        {
            let mut state = fake.state();
            state.bot_user_id = None;
            state.bot_login = None;
            state.channel_name = "Pilote_Production".to_string();
        }
        fake
    }

    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.0.lock().unwrap()
    }

    pub fn texts(&self) -> Vec<String> {
        self.state().said.iter().map(|(text, _)| text.clone()).collect()
    }

    pub fn logs(&self) -> String {
        self.state().logs.join(",")
    }

    pub fn advance(&self, ms: i64) {
        self.state().time += ms;
    }
}

fn ready<T: Send + 'static>(value: T) -> BoxFuture<'static, anyhow::Result<T>> {
    Box::pin(async move { Ok(value) })
}

impl BotServices for Fake {
    fn bot_user_id(&self) -> Option<String> {
        self.state().bot_user_id.clone()
    }

    fn bot_login(&self) -> Option<String> {
        self.state().bot_login.clone()
    }

    fn channel_name(&self) -> String {
        self.state().channel_name.clone()
    }

    fn say(&self, text: String, reply_to_id: Option<String>) -> BoxFuture<'_, anyhow::Result<()>> {
        self.state().said.push((text, reply_to_id));
        ready(())
    }

    fn delete_message(&self, message_id: String) -> BoxFuture<'_, anyhow::Result<()>> {
        let mut state = self.state();
        if let Some(error) = state.delete_error.clone() {
            return Box::pin(async move { Err(anyhow::anyhow!(error)) });
        }
        state.deleted.push(message_id);
        ready(())
    }

    fn timeout_user(&self, user_id: String, seconds: u32, _reason: String) -> BoxFuture<'_, anyhow::Result<()>> {
        self.state().timeouts.push((user_id, seconds));
        ready(())
    }

    fn channel_info(&self) -> BoxFuture<'_, anyhow::Result<ChannelInfo>> {
        ready(self.state().channel.clone())
    }

    fn stream_info(&self) -> BoxFuture<'_, anyhow::Result<StreamInfo>> {
        ready(self.state().stream.clone())
    }

    fn update_channel(&self, change: ChannelUpdate) -> BoxFuture<'_, anyhow::Result<()>> {
        self.state().updates.push(change);
        ready(())
    }

    fn followed_at(&self, _user_id: String) -> BoxFuture<'_, anyhow::Result<Option<String>>> {
        ready(Some("2025-01-01T00:00:00Z".to_string()))
    }

    fn create_clip(&self) -> BoxFuture<'_, anyhow::Result<String>> {
        ready("https://clips.twitch.tv/x".to_string())
    }

    fn create_marker(&self, _description: Option<String>) -> BoxFuture<'_, anyhow::Result<()>> {
        ready(())
    }

    fn shoutout(&self, login: String) -> BoxFuture<'_, anyhow::Result<bool>> {
        let found = login != "inconnu";
        self.state().shoutouts.push(login);
        ready(found)
    }

    fn list_scenes(&self) -> BoxFuture<'_, anyhow::Result<Vec<String>>> {
        ready(self.state().scenes.clone())
    }

    fn switch_scene(&self, scene: String) -> BoxFuture<'_, anyhow::Result<()>> {
        self.state().switched.push(scene);
        ready(())
    }

    fn run_action(&self, action: BotAction, render: Renderer) -> BoxFuture<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let kind = serde_json::to_value(&action)?["type"].as_str().unwrap_or_default().to_string();
            if self.state().failing_action == Some(kind.as_str()) {
                anyhow::bail!("raté");
            }
            self.state().actions.push(action.clone());
            if let BotAction::SetText { text, .. } = action {
                let rendered = render(text).await?;
                self.state().rendered.push(rendered);
            }
            Ok(())
        })
    }

    fn ask_ai(&self, request: AiRequest) -> BoxFuture<'_, anyhow::Result<String>> {
        let mut state = self.state();
        state.ai_requests.push(request);
        let answer = state.ai_answer.clone();
        Box::pin(async move { answer.map_err(|error| anyhow::anyhow!(error)) })
    }

    fn persist(&self, _settings: &BotSettings) {
        self.state().persisted += 1;
    }

    fn alert(&self, alert: BotAlert) {
        self.state().alerts.push(alert);
    }

    fn log(&self, _level: LogLevel, message: &str) {
        self.state().logs.push(message.to_string());
    }

    fn now(&self) -> i64 {
        self.state().time
    }
}

pub fn engine(fake: &Arc<Fake>, settings: BotSettings) -> BotEngine {
    BotEngine::new(settings, fake.clone())
}

pub fn setup() -> (Arc<Fake>, BotEngine) {
    let fake = Fake::new();
    let bot = engine(&fake, default_bot_settings());
    (fake, bot)
}

/// Modifie les réglages sans les enregistrer, comme les tests TypeScript qui touchent l'objet partagé.
pub fn edit(bot: &BotEngine, change: impl FnOnce(&mut BotSettings)) {
    let mut settings = bot.settings();
    change(&mut settings);
    bot.replace_settings(settings);
}

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

pub fn message(text: &str) -> ChatMessage {
    ChatMessage {
        id: format!("m{}", NEXT_ID.fetch_add(1, Ordering::Relaxed)),
        user_id: "u1".to_string(),
        login: "viewer".to_string(),
        display_name: "Viewer".to_string(),
        text: text.to_string(),
        ..ChatMessage::default()
    }
}

pub fn moderator(text: &str) -> ChatMessage {
    ChatMessage {
        user_id: "mod".to_string(),
        login: "modo".to_string(),
        display_name: "Modo".to_string(),
        is_moderator: true,
        ..message(text)
    }
}
