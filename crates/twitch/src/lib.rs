//! Twitch pour OBSControl : connexion par code d'appareil, API Helix et EventSub par WebSocket.

pub mod auth;
pub mod eventsub;
pub mod helix;

pub use auth::{
    AccountStore, BOT_SCOPES, BROADCASTER_SCOPES, ClientIdFn, DeviceCode, TwitchAccount, TwitchAuth, TwitchAuthError, TwitchRole,
};
pub use eventsub::{EventSubClient, EventSubEvent, EventSubOptions, SubscribeFn};
pub use helix::{Category, ChannelInfo, Chatter, Clip, Helix, HelixError, StreamInfo, TwitchUser};
/// Méthode HTTP attendue par `Helix::request`.
pub use reqwest::Method;
