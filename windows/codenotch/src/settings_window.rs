//! The settings window. Created when it is opened and destroyed when it is closed, so no second
//! WebView sits hidden for the life of the app. Frameless and transparent so the active theme
//! paints it (Standard) or Frosted Glass blurs the desktop behind it through the native host
//! backdrop, the same way the notch does.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
use windows_core_061::Interface;

const LABEL: &str = "settings";
/// Mica arrived with Windows 11's first build.
const FIRST_MICA_BUILD: u32 = 22000;
/// Transparent margin round the card, in logical pixels, where the page draws its drop shadow
/// (settings.html `--win-gap`). The window is the card plus this margin on every side.
pub(crate) const SHADOW_PAD: f64 = 14.0;

/// Always built on a later turn of the event loop. A window built inside a synchronous command
/// deadlocks WebView2 and comes up blank, and asking `run_on_main_thread` from the main thread —
/// where those commands run — builds it on the spot, so the request is posted from another thread.
pub fn open(app: &AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        let app = handle.clone();
        let _ = handle.run_on_main_thread(move || open_now(&app));
    });
}

fn open_now(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        // Shown again: the pill goes back to its preview (8.6).
        crate::set_settings_preview(app, true);
        return;
    }
    let monitor = app.get_webview_window("notch")
        .and_then(|w| w.current_monitor().ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let (width, height) = monitor.map(|m| {
        let area = m.work_area();
        settings_size(area.size.width, area.size.height, m.scale_factor())
    }).unwrap_or((800.0, 600.0));
    // Use logical pixels and the work area, leaving the taskbar and high-DPI displays usable.
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("settings.html".into()))
        .title("PerfNotch Settings")
        .inner_size(width, height)
        .min_inner_size(width.min(560.0 + 2.0 * SHADOW_PAD), height.min(400.0 + 2.0 * SHADOW_PAD))
        .resizable(true)
        // Not maximizable: the page draws the rounded card and its shadow inside a transparent
        // margin, which would show as a floating card with empty bands on every screen edge when
        // maximized (8.6). Resizing and snapping still work.
        .maximizable(false)
        .decorations(false)
        // No DWM shadow: it would frame the transparent window rectangle. The page draws the rounded
        // card and its soft shadow inside the transparent margin instead (8.6).
        .shadow(false)
        // Settings is an app window, not a page in a browser (harden(), 8.6).
        .devtools(false)
        // Transparent in every material: Standard paints the theme's colours itself, Frosted Glass
        // lets the host backdrop (glass.rs) blur the desktop behind the page.
        .transparent(true)
        .center()
        // Shown by `settings_ready` once the page has drawn its first state. Shown at once, WebView2
        // paints white before the page does, and every switch slides from off to its real value.
        .visible(false);
    // Both before the build: a window that opens on the system appearance and is corrected after
    // shows the wrong one for a frame, which on a dark Windows under a light choice is a black flash
    let theme = crate::theme_choice(app);
    builder = builder
        .theme(theme)
        .initialization_script(gap_script())
        .initialization_script(crate::theme_script(crate::resolved_theme(app)));
    match builder.build() {
        // A page that never reports ready must not leave the window open but invisible
        Ok(w) => {
            // Its own host backdrop layer: empty while the material is Standard, the card clipped to
            // its rounded glass surface while it is Frosted Glass.
            crate::glass::attach(&w);
            harden(&w);
            // Built: the pill is held open as a live preview while Settings is there.
            crate::set_settings_preview(app, true);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                if !w.is_visible().unwrap_or(true) {
                    reveal(&w);
                }
            });
        }
        Err(e) => crate::applog(&format!("settings window: {e}")),
    }
}

/// The card's transparent shadow margin, written on the page's root as `--win-gap`: the same
/// `SHADOW_PAD` the window size and minimum size are built from, so the window and the card agree
/// by construction (the CSS 14px value is only the fallback before this script runs).
fn gap_script() -> String {
    format!(
        "(function g(){{const d=document.documentElement;if(d){{d.style.setProperty('--win-gap','{}px');}}else{{document.addEventListener('readystatechange',g,{{once:true}});}}}})();",
        SHADOW_PAD
    )
}

/// The window's logical size for a work area: the card (at most 800 x 600, leaving room in the work
/// area for the shadow) plus the transparent shadow margin on every side.
fn settings_size(width: u32, height: u32, scale: f64) -> (f64, f64) {
    let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let card = ((width as f64 / scale - 32.0).clamp(1.0, 800.0),
                (height as f64 / scale - 32.0).clamp(1.0, 600.0));
    (card.0 + 2.0 * SHADOW_PAD, card.1 + 2.0 * SHADOW_PAD)
}

/// Makes the Settings WebView behave like an app window, not a page in a browser: no right-click
/// menu, no developer tools, no status bar or zoom control, and no browser accelerator keys
/// (Ctrl+R, F5, Ctrl+P, F12). The page also cancels `contextmenu` and those keys itself, so the
/// two hold each other up. Called when the window is built and again when the page reports ready,
/// because WebView2's settings are only reachable once the controller has a CoreWebView2.
fn harden(w: &tauri::WebviewWindow) {
    let _ = w.with_webview(|webview| {
        let result = (|| -> windows_core_061::Result<()> {
            let core = unsafe { webview.controller().CoreWebView2() }?;
            let settings = unsafe { core.Settings() }?;
            unsafe {
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings.SetAreDevToolsEnabled(false)?;
                settings.SetIsStatusBarEnabled(false)?;
                settings.SetIsZoomControlEnabled(false)?;
            }
            let settings3: ICoreWebView2Settings3 = settings.cast()?;
            unsafe { settings3.SetAreBrowserAcceleratorKeysEnabled(false)?; }
            Ok(())
        })();
        match result {
            Ok(()) => crate::applog("settings webview: context menu, devtools and shortcuts off"),
            Err(e) => crate::applog(&format!("settings webview: not ready yet ({e})")),
        }
    });
}

#[tauri::command]
pub fn settings_ready(app: AppHandle) {
    if let Some(w) = app.get_webview_window(LABEL) {
        harden(&w);
        reveal(&w);
    }
}

/// Raised as well as shown: a window created while the app is not in front can come up behind.
fn reveal(w: &tauri::WebviewWindow) {
    let _ = w.show();
    let _ = w.set_focus();
}

#[derive(serde::Serialize)]
pub struct SystemLook {
    mica: bool,
    /// The accent palette as #rrggbb: light 3, light 2, light 1, accent, dark 1, dark 2, dark 3.
    accent: Vec<String>,
}

#[tauri::command]
pub fn get_system_look() -> SystemLook {
    SystemLook {
        mica: has_mica(),
        accent: reg_binary(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent", "AccentPalette")
            .map(|bytes| palette(&bytes))
            .unwrap_or_default(),
    }
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// The credit line's link to the original Codenotch project.
#[tauri::command]
pub fn open_author_page() {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "start", "", "https://github.com/vinzdg/codenotch"]);
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
    let _ = cmd.spawn();
}

fn has_mica() -> bool {
    reg_string(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber")
        .and_then(|build| build.trim().parse::<u32>().ok())
        .is_some_and(|build| build >= FIRST_MICA_BUILD)
}

fn palette(bytes: &[u8]) -> Vec<String> {
    let (colours, _) = bytes.as_chunks::<4>();
    colours.iter().take(7).map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect()
}

fn reg_binary(key: &str, value: &str) -> Option<Vec<u8>> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let mut data = vec![0u8; 64];
    let mut size = data.len() as u32;
    reg_get(HKEY_CURRENT_USER, key, value, RRF_RT_REG_BINARY, data.as_mut_ptr().cast(), &mut size).then(|| {
        data.truncate(size as usize);
        data
    })
}

fn reg_string(key: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut data = vec![0u16; 64];
    let mut size = (data.len() * 2) as u32;
    reg_get(HKEY_LOCAL_MACHINE, key, value, RRF_RT_REG_SZ, data.as_mut_ptr().cast(), &mut size).then(|| {
        let chars = (size as usize / 2).min(data.len());
        String::from_utf16_lossy(&data[..chars]).trim_end_matches('\0').to_string()
    })
}

fn reg_get(
    root: windows::Win32::System::Registry::HKEY,
    key: &str,
    value: &str,
    kind: windows::Win32::System::Registry::REG_ROUTINE_FLAGS,
    data: *mut core::ffi::c_void,
    size: &mut u32,
) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::RegGetValueW;
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    unsafe { RegGetValueW(root, &key, &value, kind, None, Some(data), Some(size)) }.is_ok()
}


#[cfg(test)]
mod tests {
    use super::palette;

    #[test]
    fn settings_fit_the_work_area_in_logical_pixels() {
        // The window is the card plus the transparent shadow margin on every side (8.6).
        let pad = 2.0 * super::SHADOW_PAD;
        assert_eq!(super::settings_size(1920, 1040, 1.25), (800.0 + pad, 600.0 + pad));
        assert_eq!(super::settings_size(1280, 720, 2.0), (608.0 + pad, 328.0 + pad));
        assert_eq!(super::settings_size(800, 600, 1.5), (800.0 / 1.5 - 32.0 + pad, 368.0 + pad));
    }

    #[test]
    fn the_palette_reads_seven_colours_and_drops_the_alpha_byte() {
        let mut bytes = Vec::new();
        for i in 0..8u8 {
            bytes.extend_from_slice(&[0x10 + i, 0x20 + i, 0x30 + i, 0xff]);
        }
        let colours = palette(&bytes);
        assert_eq!(colours.len(), 7);
        assert_eq!(colours[0], "#102030");
        assert_eq!(colours[6], "#162636");
    }
}
