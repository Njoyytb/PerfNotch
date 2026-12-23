use crate::i18n::tr;
use crate::indicators::IndicatorSnapshot;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

/// The last measured readings, shared by the tray menu, the tooltip and the notch page.
pub(crate) fn snapshot(app: &AppHandle) -> Vec<IndicatorSnapshot> {
    let state = app.state::<crate::AppState>();
    let readings = crate::lock_or_recover(&state.snapshot).clone();
    readings
}

/// The readings, one greyed line per indicator, in registry order.
fn menu_lines(app: &AppHandle) -> Vec<(String, String, bool)> {
    snapshot(app)
        .into_iter()
        .map(|s| (format!("indicator:{}", s.id), format!("{}  {}", s.label, s.text), false))
        .collect()
}

/// The language the menu speaks, already resolved.
pub(crate) fn language(app: &AppHandle) -> String {
    let state = app.state::<crate::AppState>();
    let raw = crate::lock_or_recover(&state.cfg).lang.clone();
    if raw == "auto" {
        crate::i18n::resolve_auto().to_string()
    } else {
        raw
    }
}

fn tooltip(app: &AppHandle) -> String {
    let parts: Vec<String> = snapshot(app)
        .into_iter()
        .map(|s| format!("{} {}", s.label, s.text))
        .collect();
    if parts.is_empty() {
        "PerfNotch".to_string()
    } else {
        format!("PerfNotch — {}", parts.join(" · "))
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let lang = language(app);
    let lines = menu_lines(app);
    let menu = build_menu_from(app, &lang, &lines)?;
    let mut builder = TrayIconBuilder::with_id("main");
    if let Some(icon) = crate::trayicon::app_mark() {
        builder = builder.icon(icon);
    }
    builder
        .tooltip(&tooltip(app))
        .menu(&menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| handle(app, ev.id().as_ref()))
        .build(app)?;
    *SHOWN.lock().unwrap() = Some((lang, lines));
    Ok(())
}

fn build_menu_from(
    app: &AppHandle,
    lang: &str,
    lines: &[(String, String, bool)],
) -> tauri::Result<Menu<Wry>> {
    let mut items: Vec<tauri::menu::MenuItem<Wry>> = Vec::new();
    for (id, text, enabled) in lines {
        items.push(MenuItemBuilder::with_id(id.clone(), text.clone()).enabled(*enabled).build(app)?);
    }
    let settings = MenuItemBuilder::with_id("settings", tr(lang, "settings")).build(app)?;
    let quit = MenuItemBuilder::with_id("quit", tr(lang, "quit_app")).build(app)?;
    let mut menu = MenuBuilder::new(app);
    for item in &items {
        menu = menu.item(item);
    }
    if !items.is_empty() {
        menu = menu.separator();
    }
    menu.item(&settings).separator().item(&quit).build()
}

/// What the menu last showed, so an unchanged refresh leaves it alone.
static SHOWN: std::sync::Mutex<Option<(String, Vec<(String, String, bool)>)>> = std::sync::Mutex::new(None);

/// Rebuilds the tray menu, always on the main thread, and only when a line changed.
pub fn refresh_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id("main") {
            let lang = language(&handle);
            let lines = menu_lines(&handle);
            let key = (lang.clone(), lines.clone());
            if SHOWN.lock().unwrap().as_ref() == Some(&key) {
                let _ = tray.set_tooltip(Some(&tooltip(&handle)));
                return;
            }
            match build_menu_from(&handle, &lang, &lines) {
                Ok(menu) => {
                    let _ = tray.set_menu(Some(menu));
                    let _ = tray.set_tooltip(Some(&tooltip(&handle)));
                    *SHOWN.lock().unwrap() = Some(key);
                }
                Err(e) => crate::applog(&format!("tray menu: {e}")),
            }
        }
    });
}

fn handle(app: &AppHandle, id: &str) {
    match id {
        "settings" => crate::settings_window::open(app),
        "quit" => app.exit(0),
        _ => {}
    }
}
