// OBSControl : application de bureau native (Rust et Slint).
// Lancée par OBS au démarrage, elle reste discrète dans la zone de notification ;
// ouverte à la main, elle joue son écran de chargement puis affiche l'interface.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod bot_ai;
mod chat;
mod claude;
mod dpapi;
mod e2e;
mod instance;
mod media;
mod overlay_sources;
mod overlays;
mod runtime;
mod server;
mod setup;
mod store;
mod tray;
mod ui;
mod winutil;
mod youtube;

use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use slint::ComponentHandle;

slint::include_modules!();

static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();

/// Lance une tâche asynchrone depuis n'importe quel fil, y compris celui de l'interface
/// (tokio::spawn exige d'être déjà dans le moteur asynchrone).
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.spawn(future),
        Err(_) => RUNTIME.get().expect("moteur asynchrone démarré").spawn(future),
    }
}

fn fatal(message: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let text = windows::core::HSTRING::from(message);
    unsafe {
        MessageBoxW(None, &text, windows::core::w!("OBSControl"), MB_OK | MB_ICONERROR);
    }
}

/// Actions ponctuelles pour le script d'installation : elles s'exécutent puis quittent, sans interface.
fn run_command(args: &[String]) -> Option<i32> {
    let action: fn() -> anyhow::Result<()> = match args.first().map(String::as_str) {
        Some("--install-plugin") => setup::install_plugin,
        Some("--register-claude-code") => setup::register_claude_code,
        Some("--enable-websocket") => setup::enable_websocket,
        _ => return None,
    };
    Some(match action() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("{error}");
            1
        }
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = run_command(&args) {
        std::process::exit(code);
    }
    let data_dir = obscontrol_obs::paths::app_data_dir();
    let hidden = instance::should_start_hidden(&args);

    // Une seule instance : une seconde ouverture ramène la fenêtre, un second lancement par OBS ne fait rien.
    let instance = match instance::acquire(&data_dir) {
        instance::Acquired::First(instance) => instance,
        instance::Acquired::Existing => {
            if !hidden {
                instance::signal_show(&data_dir);
            }
            return;
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(4).thread_name("obscontrol").enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => return fatal(&format!("Démarrage impossible : {error}")),
    };
    let _ = RUNTIME.set(runtime.handle().clone());
    let app = match runtime.block_on(app::App::start()) {
        Ok(app) => app,
        Err(error) => return fatal(&format!("Démarrage impossible : {error}")),
    };
    // Le fil de l'interface entre dans le contexte du moteur asynchrone : les rappels de l'interface
    // peuvent lancer des tâches directement (bot, chat), y compris dans les autres crates.
    let context = runtime.enter();

    // Barre de titre sombre dès la création de la fenêtre : pas de flash blanc à l'ouverture.
    // Tests pilotés : la fenêtre s'ouvre hors de l'écran, sans prendre le focus.
    let offscreen = std::env::var("OBSCONTROL_E2E_OFFSCREEN").is_ok();
    let _ = slint::BackendSelector::new()
        .with_winit_window_attributes_hook(move |attributes| {
            let attributes = attributes.with_theme(Some(slint::winit_030::winit::window::Theme::Dark));
            if offscreen {
                attributes.with_position(slint::winit_030::winit::dpi::PhysicalPosition::new(-4000, 0)).with_active(false)
            } else {
                attributes
            }
        })
        .select();

    let window = match AppWindow::new() {
        Ok(window) => window,
        Err(error) => return fatal(&format!("Interface indisponible : {error}")),
    };
    let ctx = ui::bind(&window, app.clone(), runtime.handle().clone(), hidden);

    let show = {
        let weak = window.as_weak();
        let state = ctx.state.clone();
        move || {
            let state = state.clone();
            let _ = weak.upgrade_in_event_loop(move |window| ui::show_window(&window, &state));
        }
    };
    let quit = {
        let app = app.clone();
        move || {
            app.shutdown();
            let _ = slint::invoke_from_event_loop(|| {
                let _ = slint::quit_event_loop();
            });
        }
    };
    let tray = tray::create(show.clone(), quit).ok();
    instance.listen(show);

    if !hidden {
        ui::show_window(&window, &ctx.state);
    }
    e2e::start(&window, &ctx);

    // La boucle continue fenêtre fermée : l'application vit dans la zone de notification jusqu'à « Quitter ».
    let _ = slint::run_event_loop_until_quit();

    drop(tray);
    app.shutdown();
    drop(context);
    runtime.shutdown_timeout(Duration::from_secs(2));
    drop(app);
    drop(instance);
}
