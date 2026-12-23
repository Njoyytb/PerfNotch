//! The notch's right-click menu: Quit.

use crate::i18n::tr;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::{AppHandle, Manager, Window};

const PREFIX: &str = "notch:";

pub fn setup(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("notch") {
        w.on_menu_event(|w, ev| handle(w.app_handle(), ev.id().as_ref()));
    }
}

#[tauri::command]
pub fn show_notch_menu(window: Window) -> Result<(), String> {
    let app = window.app_handle();
    let lang = crate::tray::language(app);
    let err = |e: tauri::Error| e.to_string();
    let quit = MenuItemBuilder::with_id(format!("{PREFIX}quit"), tr(&lang, "quit_app"))
        .build(app)
        .map_err(err)?;
    let menu = MenuBuilder::new(app).item(&quit).build().map_err(err)?;
    let before = foreground();
    // Returns once the menu has closed
    window.popup_menu(&menu).map_err(err)?;
    if let Ok(notch) = window.hwnd() {
        give_back(before, notch.0 as isize);
    }
    Ok(())
}

fn foreground() -> isize {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

/// Showing a popup menu brings the notch forward and steals focus from the editor; hand it back
/// once the menu closes when nothing else took the front meanwhile.
fn give_back(before: isize, notch: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    if before == 0 || before == notch || foreground() != notch {
        return;
    }
    unsafe {
        let _ = SetForegroundWindow(HWND(before as _));
    }
}

fn handle(app: &AppHandle, id: &str) {
    let Some(item) = id.strip_prefix(PREFIX) else {
        return;
    };
    match item {
        "quit" => app.exit(0),
        _ => {}
    }
}
