//! The tray icon.

/// The application's own icon, at tray size.
///
/// NOT `icons/tray.png`: that one is a monochrome outline in pure black, which is invisible on a
/// dark taskbar. `icons/tray-color.png` is the colour application icon, legible on any taskbar.
pub fn app_mark() -> Option<tauri::image::Image<'static>> {
    tauri::image::Image::from_bytes(include_bytes!("../icons/tray-color.png")).ok()
}
