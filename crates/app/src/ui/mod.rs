// Lien entre l'interface native (Slint) et les services de l'application.
// Tout ce qui touche à l'interface se fait sur son fil ; le reste tourne dans tokio.
mod alerts;
mod bot;
mod claude;
mod dashboard;
mod format;
mod images;
mod multistream;
mod settings;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use crate::app::{App, UiEvent};
use crate::{App as AppGlobal, AppWindow, Theme, ToastItem};

pub use images::Avatars;

/// État partagé entre les tâches et l'interface.
pub struct UiState {
    pub visible: AtomicBool,
    pub page: Mutex<String>,
    pub tick: AtomicU64,
    pub alerts: Mutex<alerts::AlertsState>,
    pub avatars: Avatars,
}

#[derive(Clone)]
pub struct Ctx {
    pub app: Arc<App>,
    pub rt: tokio::runtime::Handle,
    pub window: slint::Weak<AppWindow>,
    pub state: Arc<UiState>,
}

impl Ctx {
    pub fn spawn(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        self.rt.spawn(task);
    }

    /// Exécute sur le fil de l'interface.
    pub fn ui(&self, apply: impl FnOnce(AppWindow) + Send + 'static) {
        let _ = self.window.upgrade_in_event_loop(apply);
    }

    pub fn toast(&self, kind: &'static str, text: impl Into<String>) {
        self.app.toast(kind, text);
    }

    pub fn page(&self) -> String {
        self.state.page.lock().unwrap().clone()
    }

    /// Lance une action : une erreur s'affiche en notification, un succès peut en afficher une aussi,
    /// puis la page est relue.
    pub fn run<F>(&self, success: Option<&'static str>, action: F)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let ctx = self.clone();
        self.spawn(async move {
            match action.await {
                Ok(()) => {
                    if let Some(text) = success {
                        ctx.toast("success", text);
                    }
                }
                Err(error) => ctx.toast("error", error.to_string()),
            }
            ctx.refresh_now();
        });
    }

    /// Relit tout de suite ce qu'affiche la page courante.
    pub fn refresh_now(&self) {
        let ctx = self.clone();
        self.spawn(async move { ctx.refresh(true).await });
    }

    async fn refresh(&self, forced: bool) {
        if !self.state.visible.load(Ordering::SeqCst) {
            return;
        }
        let tick = self.state.tick.load(Ordering::SeqCst);
        let every = |n: u64| forced || tick % n == 0;
        let page = self.page();
        // Les scènes servent à la palette et aux listes « Ajouter à une scène » : toujours à jour.
        match page.as_str() {
            "dashboard" => {
                dashboard::refresh_snapshot(self).await;
                if every(3) {
                    dashboard::refresh_audio(self).await;
                }
                if every(5) {
                    dashboard::refresh_present(self).await;
                }
            }
            "multistream" => multistream::refresh(self).await,
            "alerts" => {
                if every(5) {
                    alerts::refresh(self).await;
                }
                alerts::refresh_widget_preview(self, forced || tick % 2 == 0).await;
            }
            "bot" => {
                if every(5) {
                    bot::refresh(self).await;
                }
            }
            "settings" => {
                if every(4) {
                    settings::refresh(self).await;
                }
            }
            "chat" => {
                if every(3) {
                    claude::refresh(self).await;
                }
            }
            _ => {}
        }
        if every(10) || page == "alerts" && forced {
            dashboard::refresh_scenes(self).await;
        }
    }
}

thread_local! {
    static TOASTS: RefCell<Option<Rc<VecModel<ToastItem>>>> = const { RefCell::new(None) };
}

fn push_toast(ui: &AppWindow, kind: &str, text: &str) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed) as i32;
    let model = TOASTS.with(|cell| cell.borrow().clone());
    let Some(model) = model else { return };
    model.push(ToastItem { id, kind: kind.into(), text: text.into(), leaving: false });
    while model.row_count() > 4 {
        model.remove(0);
    }
    let weak = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(4000), move || {
        if let Some(ui) = weak.upgrade() {
            dismiss_toast(&ui, id);
        }
    });
}

fn dismiss_toast(_ui: &AppWindow, id: i32) {
    let Some(model) = TOASTS.with(|cell| cell.borrow().clone()) else { return };
    let Some(index) = (0..model.row_count()).find(|&i| model.row_data(i).is_some_and(|t| t.id == id)) else { return };
    if let Some(mut toast) = model.row_data(index) {
        if toast.leaving {
            return;
        }
        toast.leaving = true;
        model.set_row_data(index, toast);
    }
    // La sortie s'anime, puis la notification disparaît.
    slint::Timer::single_shot(Duration::from_millis(200), move || {
        let Some(model) = TOASTS.with(|cell| cell.borrow().clone()) else { return };
        if let Some(index) = (0..model.row_count()).find(|&i| model.row_data(i).is_some_and(|t| t.id == id)) {
            model.remove(index);
        }
    });
}

/// Le réglage « réduire les animations » de Windows.
fn reduced_motion() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let mut enabled = windows::core::BOOL(1);
    unsafe {
        let _ =
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut enabled as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    !enabled.as_bool()
}

pub fn show_window(ui: &AppWindow, state: &UiState) {
    let _ = ui.show();
    state.visible.store(true, Ordering::SeqCst);
    let weak = ui.as_weak();
    // La fenêtre native n'existe qu'une fois la boucle d'événements lancée : on attend qu'elle soit là.
    slint::Timer::single_shot(Duration::from_millis(1), move || {
        if let Some(ui) = weak.upgrade() {
            if let Some(hwnd) = crate::winutil::hwnd_of(ui.window()) {
                crate::winutil::style_title_bar(hwnd);
                if std::env::var("OBSCONTROL_E2E_OFFSCREEN").is_err() {
                    crate::winutil::bring_to_front(hwnd);
                }
            }
        }
    });
}

pub fn bind(ui: &AppWindow, app: Arc<App>, rt: tokio::runtime::Handle, start_hidden: bool) -> Ctx {
    let state = Arc::new(UiState {
        visible: AtomicBool::new(false),
        page: Mutex::new("dashboard".into()),
        tick: AtomicU64::new(0),
        alerts: Mutex::new(alerts::AlertsState::default()),
        avatars: Avatars::default(),
    });
    let ctx = Ctx { app: app.clone(), rt, window: ui.as_weak(), state };

    ui.global::<Theme>().set_reduced_motion(reduced_motion());
    let shell = ui.global::<AppGlobal>();
    shell.set_version(env!("CARGO_PKG_VERSION").into());
    let toasts = Rc::new(VecModel::<ToastItem>::default());
    TOASTS.with(|cell| *cell.borrow_mut() = Some(toasts.clone()));
    shell.set_toasts(ModelRc::from(toasts));

    {
        let ctx = ctx.clone();
        shell.on_navigate(move |page| {
            *ctx.state.page.lock().unwrap() = page.to_string();
            ctx.ui({
                let page = page.clone();
                move |ui| ui.global::<AppGlobal>().set_page(page)
            });
            ctx.refresh_now();
        });
    }
    {
        let weak = ui.as_weak();
        shell.on_dismiss_toast(move |id| {
            if let Some(ui) = weak.upgrade() {
                dismiss_toast(&ui, id);
            }
        });
    }
    {
        let ctx = ctx.clone();
        shell.on_open_url(move |url| {
            if !ctx.app.test_mode {
                crate::winutil::open_url(&url);
            }
        });
    }
    {
        let ctx = ctx.clone();
        shell.on_copy(move |text| {
            if crate::winutil::copy_text(&text) {
                ctx.toast("success", "Copié.");
            }
        });
    }
    {
        let weak = ui.as_weak();
        shell.on_splash_done(move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<AppGlobal>().set_splash(false);
            }
        });
    }

    // Fermer la fenêtre garde le bot actif : l'application reste dans la zone de notification.
    {
        let ctx = ctx.clone();
        ui.window().on_close_requested(move || {
            ctx.state.visible.store(false, Ordering::SeqCst);
            ctx.app.audio.stop();
            slint::CloseRequestResponse::HideWindow
        });
    }

    dashboard::bind(ui, &ctx);
    multistream::bind(ui, &ctx);
    alerts::bind(ui, &ctx);
    bot::bind(ui, &ctx);
    claude::bind(ui, &ctx);
    settings::bind(ui, &ctx);

    pump_events(&ctx);
    start_refresher(&ctx);
    if !start_hidden {
        start_splash(ui, &ctx);
    }
    sync_obs_state(&ctx);
    ctx
}

/// Recopie l'état de la connexion à OBS dans l'interface (au démarrage, à chaque changement et chaque seconde).
fn sync_obs_state(ctx: &Ctx) {
    let state = ctx.app.obs.state().as_str().to_string();
    let error = ctx.app.obs.last_error().unwrap_or_default();
    ctx.ui(move |ui| {
        let shell = ui.global::<AppGlobal>();
        if shell.get_obs_state() != state.as_str() {
            shell.set_obs_state(state.into());
        }
        if shell.get_obs_error() != error.as_str() {
            shell.set_obs_error(error.into());
        }
    });
}

/// Relaie les événements des services vers l'interface.
fn pump_events(ctx: &Ctx) {
    let mut receiver = ctx.app.events.subscribe();
    let ctx = ctx.clone();
    let rt = ctx.rt.clone();
    rt.spawn(async move {
        let mut last_changed = Instant::now() - Duration::from_secs(5);
        loop {
            let event = match receiver.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            };
            match event {
                UiEvent::ObsState => {
                    sync_obs_state(&ctx);
                    ctx.refresh_now();
                }
                UiEvent::ObsChanged => {
                    // Une rafale d'événements d'OBS ne déclenche qu'une relecture.
                    if last_changed.elapsed() > Duration::from_millis(400) {
                        last_changed = Instant::now();
                        if ctx.page() == "dashboard" || ctx.page() == "multistream" {
                            ctx.refresh_now();
                        }
                    }
                }
                UiEvent::Toast { kind, text } => ctx.ui(move |ui| push_toast(&ui, kind, &text)),
                UiEvent::Bot(event) => bot::on_event(&ctx, event),
                UiEvent::Chat(event) => claude::on_event(&ctx, event),
                UiEvent::DeviceDone => ctx.ui(|ui| {
                    if ui.global::<AppGlobal>().get_dialog() == "device-code" {
                        ui.global::<AppGlobal>().set_dialog(SharedString::new());
                    }
                }),
            }
        }
    });
}

/// Relevé régulier de ce qu'affiche la page, seulement quand la fenêtre est ouverte.
fn start_refresher(ctx: &Ctx) {
    let ctx = ctx.clone();
    let rt = ctx.rt.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        loop {
            interval.tick().await;
            ctx.state.tick.fetch_add(1, Ordering::SeqCst);
            sync_obs_state(&ctx);
            ctx.refresh(false).await;
        }
    });
}

/// Écran de chargement : prêt quand OBS répond (ou n'est pas là), au plus tôt après 1,4 s.
fn start_splash(ui: &AppWindow, ctx: &Ctx) {
    let shell = ui.global::<AppGlobal>();
    shell.set_splash(true);
    shell.set_splash_status("Chargement".into());
    let ctx = ctx.clone();
    let rt = ctx.rt.clone();
    rt.spawn(async move {
        let started = Instant::now();
        tokio::time::sleep(Duration::from_millis(150)).await;
        ctx.ui(|ui| ui.global::<AppGlobal>().set_splash_status("Connexion à OBS".into()));
        let status = loop {
            let state = ctx.app.obs.state();
            if state == obscontrol_obs::ConnectionState::Connected {
                break "OBS connecté";
            }
            // Laisse à la première tentative le temps de démarrer.
            if (state == obscontrol_obs::ConnectionState::Disconnected && started.elapsed() > Duration::from_millis(800))
                || started.elapsed() > Duration::from_secs(3)
            {
                break "OBS non détecté";
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        };
        ctx.ui(move |ui| ui.global::<AppGlobal>().set_splash_status(status.into()));
        let remaining = Duration::from_millis(1400).saturating_sub(started.elapsed());
        tokio::time::sleep(remaining).await;
        ctx.ui(|ui| ui.global::<AppGlobal>().set_splash_ready(true));
        // Quoi qu'il arrive à l'animation, l'écran de chargement ne bloque jamais l'application.
        tokio::time::sleep(Duration::from_secs(10)).await;
        ctx.ui(|ui| ui.global::<AppGlobal>().set_splash(false));
    });
}

pub fn choices(values: impl IntoIterator<Item = (String, String)>) -> ModelRc<crate::Choice> {
    ModelRc::new(VecModel::from(
        values.into_iter().map(|(value, label)| crate::Choice { value: value.into(), label: label.into() }).collect::<Vec<_>>(),
    ))
}

/// Remplace le contenu d'un modèle sans recréer les éléments qui n'ont pas changé.
pub fn sync_model<T: Clone + PartialEq + 'static>(current: ModelRc<T>, next: Vec<T>) -> Option<ModelRc<T>> {
    if let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() {
        let unchanged =
            model.row_count() == next.len() && next.iter().enumerate().all(|(i, item)| model.row_data(i).as_ref() == Some(item));
        if unchanged {
            return None;
        }
        if model.row_count() == next.len() {
            for (index, item) in next.into_iter().enumerate() {
                if model.row_data(index).as_ref() != Some(&item) {
                    model.set_row_data(index, item);
                }
            }
            return None;
        }
    }
    Some(ModelRc::new(VecModel::from(next)))
}

pub type SharedPixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;
