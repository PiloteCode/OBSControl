//! Moteur du bot Twitch d'OBSControl : commandes, modération, réponses IA, alertes, Star tracker
//! et widgets. Indépendant du réseau : Twitch, OBS et Claude passent par les services que
//! l'application fournit (`BotServices`, `PresenceDeps`).

mod js;
mod schema;

pub mod alert_sounds;
pub mod engine;
pub mod moderation;
pub mod presence;
pub mod settings;
pub mod template;
pub mod types;
pub mod widgets;

pub use futures_util::future::BoxFuture;

pub use alert_sounds::{DEFAULT_SOUND_MAX_SEC, resolve_alert_media, sound_cue_for_event, sound_cue_for_rule};
pub use engine::{AiRequest, BotEngine, BotServices, ChannelInfo, ChannelUpdate, ChatLine, LogLevel, Renderer, StreamInfo, Viewer};
pub use moderation::{
    ModerationRule, ModerationState, Violation, check_moderation, contains_banned_word, extract_link_domains, normalize_for_match,
    strip_links,
};
pub use presence::{Chatter, PresenceDeps, PresenceStatus, PresenceTracker, normalize_login};
pub use settings::{
    apply_bot_settings_patch, deep_merge, merge_bot_settings, upsert_alert_rule, upsert_widget, validate_alert_rule, validate_custom_widget,
};
pub use template::{MAX_MESSAGE_LENGTH, Resolution, format_duration, format_since, random_between, render_template, sanitize_outgoing};
pub use types::*;
pub use widgets::{WidgetTemplate, render_widget_page, widget_templates};
