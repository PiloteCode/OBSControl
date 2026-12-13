// Page Réglages : installation, clés et comptes.
use slint::ComponentHandle;

use obscontrol_obs::ConnectionState;

use super::{Ctx, choices};
use crate::setup;
use crate::{AppWindow, Prefs, Setup};

/// Modèles Claude proposés.
pub const MODELS: &[(&str, &str)] = &[
    ("claude-opus-5-5", "Claude Opus 5.5 (par défaut)"),
    ("claude-sonnet-5-5", "Claude Sonnet 5.5"),
    ("claude-haiku-5-5", "Claude Haiku 5.5 (le plus économique)"),
    ("claude-fable-5-2", "Claude Fable 5.2 (le plus puissant)"),
];

pub async fn refresh(ctx: &Ctx) {
    let connected = ctx.app.obs.state() == ConnectionState::Connected;
    let plugin_loaded = if connected { ctx.app.obs.has_plugin().await.ok() } else { None };
    let live_version = if connected { ctx.app.obs.obs_version() } else { None };
    let status = tokio::task::spawn_blocking(move || setup::status(plugin_loaded, connected)).await;
    let Ok(mut status) = status else { return };
    // La version annoncée par OBS lui-même fait foi quand il est connecté.
    if live_version.is_some() {
        status.obs_version = live_version;
    }

    let plugin_detail = if status.plugin_loaded == Some(true) {
        "Chargé dans OBS : multistream et fonctions avancées disponibles."
    } else if status.plugin_installed {
        if status.obs_running {
            "Installé, mais pas encore chargé : redémarre OBS."
        } else {
            "Installé : il sera chargé au prochain lancement d'OBS."
        }
    } else if status.obs_running {
        "Ferme OBS pour pouvoir l'installer."
    } else {
        "À installer pour le multistream et les fonctions avancées."
    };
    let ws_ok = status.ws_enabled == Some(true);
    let setup = Setup {
        loaded: true,
        obs_installed: status.obs_installed,
        obs_detail: if status.obs_installed {
            format!(
                "Version {}, {}",
                status.obs_version.clone().unwrap_or_else(|| "inconnue".into()),
                if status.obs_running { "ouvert" } else { "fermé" }
            )
        } else {
            "Introuvable : installe OBS Studio.".into()
        }
        .into(),
        obs_running: status.obs_running,
        plugin_state: if status.plugin_loaded == Some(true) { "ok".into() } else { "warn".into() },
        plugin_detail: plugin_detail.into(),
        plugin_can_install: !status.obs_running && status.plugin_available,
        plugin_installed: status.plugin_installed,
        ws_ok,
        ws_detail: if ws_ok {
            format!(
                "Actif sur le port {}. Mot de passe lu automatiquement.",
                status.ws_port.map(|p| p.to_string()).unwrap_or_else(|| "?".into())
            )
        } else {
            "Dans OBS : Outils, Paramètres du serveur WebSocket, Activer le serveur WebSocket.".into()
        }
        .into(),
        ws_can_enable: !ws_ok && !status.obs_running,
        claude_code: match status.claude_code {
            "ok" => "ok".into(),
            _ if status.claude_cli => "warn".into(),
            _ => "off".into(),
        },
        claude_code_detail: match status.claude_code {
            "ok" => "Serveur MCP enregistré : Claude Code pilote OBS dans tous tes projets.",
            "old" => "Enregistré avec l'ancienne version : réenregistre-le pour utiliser le serveur natif.",
            _ if status.claude_cli => "Enregistre le serveur MCP pour piloter OBS depuis Claude Code.",
            _ => "Claude Code non détecté.",
        }
        .into(),
        claude_cli: status.claude_cli,
        claude_desktop: status.claude_desktop,
        claude_desktop_detail: if status.claude_desktop {
            "Serveur MCP enregistré. Redémarre Claude Desktop si besoin."
        } else {
            "Facultatif : pour piloter OBS depuis Claude Desktop."
        }
        .into(),
    };
    let settings = ctx.app.store.settings();
    let secrets = ctx.app.store.secrets();
    let youtube_connected = ctx.app.youtube.connected();
    ctx.ui(move |ui| {
        let prefs = ui.global::<Prefs>();
        prefs.set_setup(setup);
        prefs.set_twitch_client_id(settings.twitch_client_id.into());
        prefs.set_youtube_client_id(settings.youtube_client_id.into());
        prefs.set_chat_model(settings.chat.model.into());
        prefs.set_launch_with_obs(settings.launch_with_obs);
        prefs.set_anthropic_key_set(secrets.anthropic_key.is_some_and(|k| !k.is_empty()));
        prefs.set_youtube_secret_set(secrets.youtube_secret.is_some_and(|k| !k.is_empty()));
        prefs.set_youtube_connected(youtube_connected);
    });
}

/// Lance une action bloquante (copie de fichiers, Claude Code) hors du fil de l'interface.
fn blocking(ctx: &Ctx, success: &'static str, action: impl FnOnce() -> anyhow::Result<()> + Send + 'static) {
    ctx.ui(|ui| ui.global::<Prefs>().set_busy(true));
    let done = ctx.clone();
    ctx.spawn(async move {
        let result = tokio::task::spawn_blocking(action).await.unwrap_or_else(|_| Err(anyhow::anyhow!("Action interrompue.")));
        done.ui(|ui| ui.global::<Prefs>().set_busy(false));
        match result {
            Ok(()) => done.toast("success", success),
            Err(error) => done.toast("error", error.to_string()),
        }
        refresh(&done).await;
    });
}

pub fn bind(ui: &AppWindow, ctx: &Ctx) {
    let prefs = ui.global::<Prefs>();
    prefs.set_models(choices(MODELS.iter().map(|(v, l)| (v.to_string(), l.to_string()))));

    {
        let ctx = ctx.clone();
        prefs.on_install_plugin(move || blocking(&ctx, "Plugin installé. Lance OBS pour le charger.", setup::install_plugin));
    }
    {
        let ctx = ctx.clone();
        prefs.on_enable_websocket(move || blocking(&ctx, "Serveur activé. Lance OBS.", setup::enable_websocket));
    }
    {
        let ctx = ctx.clone();
        prefs.on_register_claude_code(move || blocking(&ctx, "Enregistré dans Claude Code.", setup::register_claude_code));
    }
    {
        let ctx = ctx.clone();
        prefs.on_register_claude_desktop(move || {
            blocking(&ctx, "Enregistré dans Claude Desktop : redémarre-le.", setup::register_claude_desktop)
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_anthropic_key(move |key| {
            let key = key.trim().to_string();
            let cleared = key.is_empty();
            match ctx.app.store.update_secrets(|s| s.anthropic_key = Some(key).filter(|k| !k.is_empty())) {
                Ok(()) => ctx.toast("success", if cleared { "Effacé." } else { "Enregistré." }),
                Err(error) => ctx.toast("error", error.to_string()),
            }
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_youtube_secret(move |secret| {
            let secret = secret.trim().to_string();
            let cleared = secret.is_empty();
            match ctx.app.store.update_secrets(|s| s.youtube_secret = Some(secret).filter(|k| !k.is_empty())) {
                Ok(()) => ctx.toast("success", if cleared { "Effacé." } else { "Enregistré." }),
                Err(error) => ctx.toast("error", error.to_string()),
            }
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_twitch_client_id(move |id| {
            ctx.app.store.update_settings(|s| s.twitch_client_id = id.trim().to_string());
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_youtube_client_id(move |id| {
            ctx.app.store.update_settings(|s| s.youtube_client_id = id.trim().to_string());
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_chat_model(move |model| {
            ctx.app.store.update_settings(|s| s.chat.model = model.to_string());
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_set_launch_with_obs(move |enabled| {
            ctx.app.store.update_settings(|s| s.launch_with_obs = enabled);
            setup::write_launch_config(enabled);
            ctx.refresh_now();
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_youtube_connect(move || {
            let app = ctx.app.clone();
            ctx.ui(|ui| ui.global::<Prefs>().set_busy(true));
            let done = ctx.clone();
            ctx.spawn(async move {
                let result = app.youtube.connect().await;
                done.ui(|ui| ui.global::<Prefs>().set_busy(false));
                match result {
                    Ok(()) => done.toast("success", "Compte YouTube connecté."),
                    Err(error) => done.toast("error", error.to_string()),
                }
                refresh(&done).await;
            });
        });
    }
    {
        let ctx = ctx.clone();
        prefs.on_youtube_disconnect(move || {
            if let Err(error) = ctx.app.youtube.disconnect() {
                ctx.toast("error", error.to_string());
            }
            ctx.refresh_now();
        });
    }
}
