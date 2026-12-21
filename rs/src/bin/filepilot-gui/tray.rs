//! Значок в трее: щелчок или «Открыть» показывают окно, «Выход» закрывает программу.
//! Окно показывается напрямую через Windows, потому что спрятанное окно не рисует кадры.

pub struct Tray {
    #[cfg(windows)]
    _icon: tray_icon::TrayIcon,
}

#[cfg(windows)]
pub fn create() -> Option<Tray> {
    use filepilot::i18n::tr;
    use std::sync::Arc;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let png = eframe::icon_data::from_png_bytes(include_bytes!("../../../../assets/icon.png")).ok()?;
    let icon = Icon::from_rgba(png.rgba, png.width, png.height).ok()?;
    let open = MenuItem::new(tr("Открыть FilePilot", "Open FilePilot"), true, None);
    let quit = MenuItem::new(tr("Выход", "Quit"), true, None);
    let menu = Menu::new();
    menu.append(&open).ok()?;
    menu.append(&quit).ok()?;
    let (open_id, quit_id) = (open.id().clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if e.id == open_id {
            filepilot::sys_win::show_main_window();
        } else if e.id == quit_id {
            std::process::exit(0);
        }
    })));
    TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
            filepilot::sys_win::show_main_window();
        }
    }));
    let icon = TrayIconBuilder::new().with_menu(Box::new(menu)).with_menu_on_left_click(false).with_tooltip("FilePilot").with_icon(icon).build().ok()?;
    Some(Tray { _icon: icon })
}

#[cfg(not(windows))]
pub fn create() -> Option<Tray> {
    None
}
