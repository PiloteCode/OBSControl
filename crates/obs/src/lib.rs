//! OBSControl : connexion à obs-websocket 5, découverte de la configuration d'OBS,
//! documentation embarquée du protocole et masquage des secrets.

pub mod client;
pub mod config;
pub mod paths;
pub mod protocol;
pub mod redact;

pub use client::{ConnectionState, ObsClient, ObsError, ObsEvent, ObsOptions, VENDOR_NAME};
pub use config::{EndpointSource, ObsEndpoint, discover_endpoint};
pub use redact::{MASK, contains_mask, redact_secrets, redact_text, restore_masked};
