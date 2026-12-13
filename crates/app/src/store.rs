// Réglages (JSON lisible) et secrets (chiffrés par Windows, jamais envoyés à l'interface ni à Claude).
// Mêmes fichiers que la version Electron : config.json et bot.json se relisent tels quels,
// et les secrets de safeStorage sont repris au premier lancement.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use obscontrol_twitch::{AccountStore, TwitchAccount, TwitchRole};

use crate::dpapi;

pub const DEFAULT_AI_MODEL: &str = "claude-opus-5-5";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSettings {
    #[serde(default = "default_model")]
    pub model: String,
    /// ask : les actions sensibles attendent une validation ; auto : elles partent seules.
    #[serde(default = "default_autonomy")]
    pub autonomy: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_model() -> String {
    DEFAULT_AI_MODEL.into()
}

fn default_autonomy() -> String {
    "ask".into()
}

impl Default for ChatSettings {
    fn default() -> Self {
        ChatSettings { model: default_model(), autonomy: default_autonomy(), extra: Map::new() }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub twitch_client_id: String,
    #[serde(default)]
    pub youtube_client_id: String,
    #[serde(default)]
    pub launch_with_obs: bool,
    /// Le son de la source d'alertes a été réglé : ce n'est fait qu'une fois, pour respecter un réglage changé à la main ensuite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_audio_ready: Option<bool>,
    #[serde(default)]
    pub chat: ChatSettings,
    /// Champs inconnus (version plus récente ou plus ancienne) : conservés tels quels.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YouTubeTokens {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TwitchAccounts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broadcaster: Option<TwitchAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<TwitchAccount>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Secrets {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anthropic_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub youtube_tokens: Option<YouTubeTokens>,
    #[serde(default)]
    pub twitch: TwitchAccounts,
}

/// Écriture atomique : une coupure pendant l'enregistrement ne doit pas corrompre le fichier.
pub fn write_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension(format!("{}.tmp", path.extension().and_then(|e| e.to_str()).unwrap_or("dat")));
    std::fs::write(&temporary, content)?;
    std::fs::rename(&temporary, path)
}

fn read_json(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

pub struct Store {
    dir: PathBuf,
    settings: RwLock<AppSettings>,
    secrets: Mutex<Option<Secrets>>,
    /// Message pour l'utilisateur si les secrets n'ont pas pu être relus.
    pub secrets_warning: Mutex<Option<String>>,
}

impl Store {
    pub fn open(dir: PathBuf) -> Self {
        let settings =
            read_json(&dir.join("config.json")).and_then(|value| serde_json::from_value::<AppSettings>(value).ok()).unwrap_or_default();
        Store { dir, settings: RwLock::new(settings), secrets: Mutex::new(None), secrets_warning: Mutex::new(None) }
    }

    pub fn settings(&self) -> AppSettings {
        self.settings.read().unwrap().clone()
    }

    /// Modifie les réglages puis les enregistre.
    pub fn update_settings<R>(&self, change: impl FnOnce(&mut AppSettings) -> R) -> R {
        let (result, snapshot) = {
            let mut settings = self.settings.write().unwrap();
            let result = change(&mut settings);
            (result, settings.clone())
        };
        if let Ok(text) = serde_json::to_vec_pretty(&snapshot) {
            let _ = write_atomic(&self.dir.join("config.json"), &text);
        }
        result
    }

    /// Réglages du bot tels qu'enregistrés (fusionnés plus tard avec les valeurs par défaut).
    pub fn load_bot_raw(&self) -> Option<Value> {
        read_json(&self.dir.join("bot.json"))
    }

    pub fn save_bot_raw(&self, value: &Value) {
        if let Ok(text) = serde_json::to_vec_pretty(value) {
            let _ = write_atomic(&self.dir.join("bot.json"), &text);
        }
    }

    fn secrets_path(&self) -> PathBuf {
        self.dir.join("secrets.dat")
    }

    fn load_secrets(&self) -> Secrets {
        if let Ok(sealed) = std::fs::read(self.secrets_path()) {
            match dpapi::unprotect(&sealed).ok().and_then(|plain| serde_json::from_slice::<Secrets>(&plain).ok()) {
                Some(secrets) => return secrets,
                None => {
                    *self.secrets_warning.lock().unwrap() =
                        Some("Les secrets enregistrés sont illisibles (autre session Windows ?) : reconnecte tes comptes.".into());
                    return Secrets::default();
                }
            }
        }
        // Premier lancement après la version Electron : les secrets de safeStorage sont repris.
        let legacy = self.dir.join("secrets.bin");
        let local_state = self.dir.join("electron").join("Local State");
        if let Ok(sealed) = std::fs::read(&legacy) {
            if let Ok(plain) = dpapi::electron_decrypt(&local_state, &sealed) {
                if let Ok(secrets) = serde_json::from_slice::<Secrets>(&plain) {
                    if let Ok(text) = serde_json::to_vec(&secrets) {
                        if let Ok(sealed) = dpapi::protect(&text) {
                            let _ = write_atomic(&self.secrets_path(), &sealed);
                        }
                    }
                    return secrets;
                }
            }
            *self.secrets_warning.lock().unwrap() =
                Some("Les secrets de l'ancienne version n'ont pas pu être repris : reconnecte tes comptes et ta clé API.".into());
        }
        Secrets::default()
    }

    pub fn secrets(&self) -> Secrets {
        let mut cache = self.secrets.lock().unwrap();
        if cache.is_none() {
            *cache = Some(self.load_secrets());
        }
        cache.clone().unwrap_or_default()
    }

    pub fn update_secrets(&self, change: impl FnOnce(&mut Secrets)) -> anyhow::Result<()> {
        let mut cache = self.secrets.lock().unwrap();
        let mut next = match cache.take() {
            Some(secrets) => secrets,
            None => self.load_secrets(),
        };
        change(&mut next);
        let text = serde_json::to_vec(&next)?;
        *cache = Some(next);
        let sealed = dpapi::protect(&text).map_err(|_| {
            anyhow::anyhow!("Le chiffrement du système est indisponible : le secret reste en mémoire et sera perdu à la fermeture.")
        })?;
        write_atomic(&self.secrets_path(), &sealed)?;
        Ok(())
    }
}

impl AccountStore for Store {
    fn get(&self, role: TwitchRole) -> Option<TwitchAccount> {
        let secrets = self.secrets();
        match role {
            TwitchRole::Broadcaster => secrets.twitch.broadcaster,
            TwitchRole::Bot => secrets.twitch.bot,
        }
    }

    fn set(&self, role: TwitchRole, account: Option<TwitchAccount>) {
        let _ = self.update_secrets(|secrets| match role {
            TwitchRole::Broadcaster => secrets.twitch.broadcaster = account,
            TwitchRole::Bot => secrets.twitch.bot = account,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("obscontrol-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn relit_les_reglages_de_la_version_electron() {
        let dir = temp_dir("settings");
        std::fs::write(
            dir.join("config.json"),
            r#"{"twitchClientId":"abc","youtubeClientId":"","launchWithObs":true,"chat":{"model":"claude-opus-5-5","autonomy":"ask","engine":"auto"},"overlayAudioReady":true}"#,
        )
        .unwrap();
        let store = Store::open(dir.clone());
        let settings = store.settings();
        assert_eq!(settings.twitch_client_id, "abc");
        assert!(settings.launch_with_obs);
        assert_eq!(settings.overlay_audio_ready, Some(true));
        // Un champ inconnu est conservé à l'enregistrement.
        store.update_settings(|s| s.launch_with_obs = false);
        let saved = std::fs::read_to_string(dir.join("config.json")).unwrap();
        assert!(saved.contains("\"engine\": \"auto\""));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn chiffre_les_secrets_sur_le_disque() {
        let dir = temp_dir("secrets");
        let store = Store::open(dir.clone());
        store.update_secrets(|s| s.anthropic_key = Some("sk-ant-secret".into())).unwrap();
        let raw = std::fs::read(dir.join("secrets.dat")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("sk-ant-secret"));
        let reopened = Store::open(dir.clone());
        assert_eq!(reopened.secrets().anthropic_key.as_deref(), Some("sk-ant-secret"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
