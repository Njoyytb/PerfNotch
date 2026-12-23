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
    let built = build_menu(app, &lang, &lines)?;
    let mut builder = TrayIconBuilder::with_id("main");
    if let Some(icon) = crate::trayicon::app_mark() {
        builder = builder.icon(icon);
    }
    builder
        .tooltip(&tooltip(app))
        .menu(&built.menu)
        .show_menu_on_left_click(true)
        .on_menu_event(|app, ev| handle(app, ev.id().as_ref()))
        .build(app)?;
    *MENU.lock().unwrap() = Some(built.state);
    Ok(())
}

/// The indicator lines of the tray menu, kept so a new reading updates their text in place.
/// Replacing the menu itself destroys its handle, which closes the popup the moment it opens:
/// the readings change every second, so the menu is only rebuilt when its shape or language does.
struct TrayMenu {
    lang: String,
    ids: Vec<String>,
    items: Vec<tauri::menu::MenuItem<Wry>>,
    texts: Vec<String>,
}

struct BuiltMenu {
    menu: Menu<Wry>,
    state: TrayMenu,
}

static MENU: std::sync::Mutex<Option<TrayMenu>> = std::sync::Mutex::new(None);

fn build_menu(
    app: &AppHandle,
    lang: &str,
    lines: &[(String, String, bool)],
) -> tauri::Result<BuiltMenu> {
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
    let menu = menu.item(&settings).separator().item(&quit).build()?;
    let state = TrayMenu {
        lang: lang.to_string(),
        ids: lines.iter().map(|(id, _, _)| id.clone()).collect(),
        items,
        texts: lines.iter().map(|(_, text, _)| text.clone()).collect(),
    };
    Ok(BuiltMenu { menu, state })
}

/// Updates the tray menu on the main thread: text in place when its shape and language are the
/// same, a rebuild only when they changed.
pub fn refresh_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id("main") else { return };
        let lang = language(&handle);
        let lines = menu_lines(&handle);
        let _ = tray.set_tooltip(Some(&tooltip(&handle)));
        let mut current = MENU.lock().unwrap();
        let same_shape = current.as_ref().is_some_and(|m| {
            m.lang == lang
                && m.ids.len() == lines.len()
                && m.ids.iter().zip(&lines).all(|(id, (line_id, _, _))| id == line_id)
        });
        if same_shape {
            if let Some(m) = current.as_mut() {
                for ((item, (_, text, _)), shown) in m.items.iter().zip(&lines).zip(m.texts.iter_mut()) {
                    if shown != text {
                        let _ = item.set_text(text);
                        *shown = text.clone();
                    }
                }
            }
            return;
        }
        match build_menu(&handle, &lang, &lines) {
            Ok(built) => {
                let _ = tray.set_menu(Some(built.menu));
                *current = Some(built.state);
            }
            Err(e) => crate::applog(&format!("tray menu: {e}")),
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
