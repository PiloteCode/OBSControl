// Visite automatique pour les tests : parcourt les pages, prend des captures de la fenêtre, puis quitte.
// Active seulement avec OBSCONTROL_E2E_TOUR=<dossier>, et à lancer avec OBSCONTROL_E2E=1 et un dossier de données à part.
//   OBSCONTROL_E2E_STEP_MS        durée d'une étape (2500 ms par défaut)
//   OBSCONTROL_E2E_SPLASH_FRAMES  capture aussi l'écran de chargement, image par image
//   OBSCONTROL_E2E_CHAT=<message> envoie ce message sur la page Claude (avec OBSCONTROL_ANTHROPIC_URL vers un faux serveur)
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::ComponentHandle;

use crate::ui::Ctx;
use crate::{Alerts, App as AppGlobal, AppWindow, Bot, Claude};

#[derive(Clone, Copy)]
enum Action {
    None,
    /// Teste la première règle du Star tracker : l'alerte s'affiche dans l'aperçu.
    TestFirstRule,
    /// Envoie le message de OBSCONTROL_E2E_CHAT.
    Chat,
    /// Connecte la chaîne (faux Twitch de OBSCONTROL_E2E_TWITCH).
    TwitchLogin,
    /// Démarre le bot (faux Twitch).
    StartBot,
    /// Ouvre l'éditeur de la première commande : vérifie le rendu des boîtes de dialogue.
    EditFirstCommand,
}

struct Step {
    name: &'static str,
    page: &'static str,
    tab: Option<i32>,
    action: Action,
    /// Étapes supplémentaires à attendre avant la capture.
    hold: u32,
}

const fn step(name: &'static str, page: &'static str, tab: Option<i32>) -> Step {
    Step { name, page, tab, action: Action::None, hold: 0 }
}

const STEPS: &[Step] = &[
    Step { name: "01-direct", page: "dashboard", tab: None, action: Action::TwitchLogin, hold: 1 },
    Step { name: "02-multistream", page: "multistream", tab: None, action: Action::StartBot, hold: 0 },
    Step { name: "03-star-tracker", page: "alerts", tab: Some(0), action: Action::TestFirstRule, hold: 0 },
    step("04-evenements", "alerts", Some(1)),
    step("05-widgets", "alerts", Some(2)),
    Step { name: "06-bot-chat", page: "bot", tab: Some(0), action: Action::None, hold: 1 },
    step("07-bot-commandes", "bot", Some(1)),
    step("08-bot-moderation", "bot", Some(3)),
    Step { name: "09-claude", page: "chat", tab: None, action: Action::Chat, hold: 3 },
    step("10-reglages", "settings", None),
    Step { name: "11-dialogue-commande", page: "bot", tab: Some(1), action: Action::EditFirstCommand, hold: 0 },
];

fn save(window: &AppWindow, dir: &Path, name: &str) {
    match window.window().take_snapshot() {
        Ok(buffer) => {
            let image = image::RgbaImage::from_raw(buffer.width(), buffer.height(), buffer.as_bytes().to_vec());
            if let Some(image) = image {
                let path = dir.join(format!("{name}.png"));
                match image.save(&path) {
                    Ok(()) => eprintln!("[e2e] capture {}", path.display()),
                    Err(error) => eprintln!("[e2e] capture {name} : {error}"),
                }
            }
        }
        Err(error) => eprintln!("[e2e] capture impossible : {error}"),
    }
}

fn run_action(window: &AppWindow, ctx: &Ctx, action: Action) {
    match action {
        Action::None => {}
        Action::TestFirstRule => {
            // La liste affichée se remplit un peu plus tard : on prend la règle dans les réglages du bot.
            if let Some(rule) = ctx.app.bot.engine().settings().alert_rules.first() {
                window.global::<Alerts>().invoke_test_rule(rule.id.clone().into(), "".into());
            }
        }
        Action::Chat => {
            let Ok(message) = std::env::var("OBSCONTROL_E2E_CHAT") else { return };
            // Une clé factice suffit : les requêtes partent vers le faux serveur de OBSCONTROL_ANTHROPIC_URL.
            if std::env::var_os("OBSCONTROL_ANTHROPIC_URL").is_some() {
                let _ = ctx.app.store.update_secrets(|s| s.anthropic_key = Some("sk-ant-e2e".into()));
                window.global::<Claude>().set_ready(true);
            }
            window.global::<Claude>().invoke_send(message.into());
        }
        Action::TwitchLogin if std::env::var_os("OBSCONTROL_E2E_TWITCH").is_some() => {
            window.global::<Bot>().invoke_login("broadcaster".into())
        }
        Action::StartBot if std::env::var_os("OBSCONTROL_E2E_TWITCH").is_some() => window.global::<Bot>().invoke_start(),
        Action::TwitchLogin | Action::StartBot => {}
        Action::EditFirstCommand => {
            if let Some(command) = ctx.app.bot.engine().settings().commands.first() {
                window.global::<Bot>().invoke_edit_command(command.name.clone().into());
            }
        }
    }
}

/// Démarre la visite si elle est demandée.
pub fn start(window: &AppWindow, ctx: &Ctx) {
    let Ok(dir) = std::env::var("OBSCONTROL_E2E_TOUR") else { return };
    let dir = PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let delay = std::env::var("OBSCONTROL_E2E_STEP_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(2500u64);
    let weak = window.as_weak();

    // Images de l'écran de chargement, toutes les 40 ms.
    if std::env::var_os("OBSCONTROL_E2E_SPLASH_FRAMES").is_some() {
        let weak = weak.clone();
        let dir = dir.join("splash");
        let _ = std::fs::create_dir_all(&dir);
        let frame = Cell::new(0usize);
        let timer = Rc::new(slint::Timer::default());
        let keep = timer.clone();
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(40), move || {
            let Some(window) = weak.upgrade() else { return };
            if !window.global::<AppGlobal>().get_splash() || frame.get() > 200 {
                keep.stop();
                return;
            }
            save(&window, &dir, &format!("{:03}", frame.get()));
            frame.set(frame.get() + 1);
        });
        std::mem::forget(timer);
    }

    let ctx = ctx.clone();
    let current: Cell<Option<usize>> = Cell::new(None);
    let hold = Cell::new(0u32);
    let timer = Rc::new(slint::Timer::default());
    let keep = timer.clone();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(delay), move || {
        let Some(window) = weak.upgrade() else { return };
        // On attend la fin du chargement.
        if window.global::<AppGlobal>().get_splash() {
            return;
        }
        let next = match current.get() {
            Some(index) => {
                if hold.get() > 0 {
                    hold.set(hold.get() - 1);
                    return;
                }
                save(&window, &dir, STEPS[index].name);
                index + 1
            }
            None => 0,
        };
        if next >= STEPS.len() {
            keep.stop();
            let _ = slint::quit_event_loop();
            return;
        }
        let step = &STEPS[next];
        *ctx.state.page.lock().unwrap() = step.page.to_string();
        window.global::<AppGlobal>().set_page(step.page.into());
        if let Some(tab) = step.tab {
            if step.page == "alerts" {
                window.global::<Alerts>().set_tab(tab);
            } else {
                window.global::<Bot>().set_tab(tab);
            }
        }
        ctx.refresh_now();
        run_action(&window, &ctx, step.action);
        current.set(Some(next));
        hold.set(step.hold);
    });
    std::mem::forget(timer);
}
