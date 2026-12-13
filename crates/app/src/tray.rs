// Icône de la zone de notification : l'application y vit quand la fenêtre est fermée.
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

const ICON_PNG: &[u8] = include_bytes!("../assets/tray-icon.png");

pub struct Tray {
    _icon: TrayIcon,
}

/// `on_open` : afficher la fenêtre ; `on_quit` : quitter pour de bon.
pub fn create(on_open: impl Fn() + Send + Sync + 'static, on_quit: impl Fn() + Send + Sync + 'static) -> anyhow::Result<Tray> {
    let image = image::load_from_memory(ICON_PNG)?.to_rgba8();
    let icon = Icon::from_rgba(image.as_raw().clone(), image.width(), image.height())?;

    let menu = Menu::new();
    let open = MenuItem::new("Ouvrir OBSControl", true, None);
    let quit = MenuItem::new("Quitter", true, None);
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])?;
    let open_id = open.id().clone();
    let quit_id = quit.id().clone();

    let tray = TrayIconBuilder::new()
        .with_tooltip("OBSControl")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;

    let on_open = std::sync::Arc::new(on_open);
    let open_from_menu = on_open.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
        if event.id == open_id {
            open_from_menu();
        } else if event.id == quit_id {
            on_quit();
        }
    })));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            on_open();
        }
    }));
    Ok(Tray { _icon: tray })
}
