#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod backdrop;
mod carry;
mod config;
mod fullscreen;
mod glass;
mod i18n;
mod indicators;
mod notchmenu;
mod settings_window;
mod theme;
mod topmost;
mod tray;
mod trayicon;
mod updater;

use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// Logical size of the notch window: the 70 px pill column plus room for the hover card.
pub const NOTCH_W: f64 = 360.0;
/// The notch window's long side: the upright window's height, and both sides of the flat one.
pub const NOTCH_LONG: f64 = 650.0;
/// Flare radius of the pill's end fillets in design pixels, matching `--fillet` in `ui/notch.html`.
pub(crate) const FILLET_CSS: f64 = 38.7;
/// Build tag written to run.log at startup.
pub const BUILD: &str = "perfnotch-1";

pub struct AppState {
    pub cfg: Mutex<config::Config>,
    pub registry: Mutex<indicators::Registry>,
    pub snapshot: Mutex<Vec<indicators::IndicatorSnapshot>>,
    /// Built-in presets plus the custom themes read from themes.json.
    pub themes: Mutex<theme::ThemeStore>,
    /// The unsaved draft the theme editor is previewing on the notch, both palettes so a
    /// Light/Dark switch while editing shows the draft in that appearance too.
    pub palette_preview: Mutex<Option<theme::ThemeDraft>>,
}

/// True while the Settings window exists: the pill is held open as a live preview (8.6).
static SETTINGS_PREVIEW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn resolved_lang(raw: &str) -> String {
    if raw == "auto" {
        i18n::resolve_auto().to_string()
    } else {
        raw.to_string()
    }
}

/// Recovers the inner value from a poisoned mutex rather than cascading a panic.
pub(crate) fn lock_or_recover<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    let raw = if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    };
    raw.chars().take(300).collect()
}

fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let where_at = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown location".into());
        let msg = panic_message(info.payload());
        applog(&format!("PANIC on thread {thread} at {where_at}: {msg}"));
        default_hook(info);
    }));
}

/// The notch size chosen in Settings: Small, Medium or Large, as a multiple of the designed size.
pub fn ui_scale(app: &AppHandle) -> f64 {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::snap_scale(c.scale)
}

/// A monitor reduced to the numbers placement needs.
#[derive(Clone, Debug)]
pub struct Screen {
    pub name: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f64,
    /// The work area: the monitor less the taskbar and anything else docked to its edges.
    pub work: (i32, i32, i32, i32),
}

impl Screen {
    fn of(m: &tauri::window::Monitor) -> Self {
        let wa = m.work_area();
        Self {
            name: m.name().cloned(),
            x: m.position().x,
            y: m.position().y,
            w: m.size().width as i32,
            h: m.size().height as i32,
            scale: m.scale_factor(),
            work: (wa.position.x, wa.position.y, wa.size.width as i32, wa.size.height as i32),
        }
    }
    fn area(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.work;
        if w > 0 && h > 0 {
            (x, y, w, h)
        } else {
            (self.x, self.y, self.w, self.h)
        }
    }
}

/// Every attached monitor, primary first so a stale name always falls back to something sensible.
pub fn screens(app: &AppHandle) -> Vec<Screen> {
    let Some(w) = app.get_webview_window("notch") else {
        return Vec::new();
    };
    let primary = w.primary_monitor().ok().flatten().map(|m| Screen::of(&m));
    let mut out: Vec<Screen> = Vec::new();
    if let Some(p) = primary.clone() {
        out.push(p);
    }
    if let Ok(all) = w.available_monitors() {
        for m in all {
            let s = Screen::of(&m);
            if !out.iter().any(|o| o.name == s.name && o.x == s.x && o.y == s.y) {
                out.push(s);
            }
        }
    }
    out
}

/// The attached monitors' rectangles and scales in a stable order: the watch compares this key so
/// a monitor added, removed or moved, or a scale change, re-places the notch and refreshes its
/// fillet cuts and monitor clip.
fn monitor_layout_key(list: &[Screen]) -> Vec<(i32, i32, i32, i32, u64)> {
    let mut key: Vec<_> = list.iter().map(|s| (s.x, s.y, s.w, s.h, s.scale.to_bits())).collect();
    key.sort_unstable();
    key
}

/// The monitor the notch should sit on: the configured one while it is still attached, else primary.
fn target_screen(app: &AppHandle) -> Option<Screen> {
    attached_screen(app).map(fullscreen::apply)
}

/// `target_screen` with the work area Windows reports, taskbar and all, even under a full-screen app.
fn attached_screen(app: &AppHandle) -> Option<Screen> {
    let want = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        c.notch_monitor.clone()
    };
    let list = screens(app);
    if let Some(name) = want {
        if let Some(s) = list.iter().find(|s| s.name.as_deref() == Some(name.as_str())) {
            return Some(s.clone());
        }
    }
    list.into_iter().next()
}

/// The window's top-left corner for an edge, a travel ratio along it, a measured window size and
/// the pill's own length along the edge. `ratio` 0 puts the pill flush in the edge's first
/// corner, 1 in its last one and 0.5 in the middle; the transparent window may hang past the work
/// area by half the difference between its length and the pill's, so the pill itself reaches the
/// corner while the card and the fillets stay in their usual place relative to it.
fn edge_origin(s: &Screen, edge: &str, ww: i32, wh: i32, ratio: f64, pill_len: f64) -> (i32, i32) {
    let (ax, ay, aw, ah) = s.area();
    let along = |start: i32, span: i32, win: i32| -> i32 {
        let span = span.max(1) as f64;
        let pill = pill_len.clamp(1.0, span);
        let centre = pill / 2.0 + ratio.clamp(0.0, 1.0) * (span - pill);
        (start as f64 + centre - win as f64 / 2.0).round() as i32
    };
    match edge {
        "left" => (ax, along(ay, ah, wh)),
        "top" => (along(ax, aw, ww), ay),
        "bottom" => (along(ax, aw, ww), ay + ah - wh),
        _ => (ax + aw - ww, along(ay, ah, wh)),
    }
}

/// End fillets to leave out because they would reach or cross `s`'s monitor boundary: the first
/// is the start end (left on flat edges, top on upright ones), the second the end (right or
/// bottom). `x, y, ww, wh` are the placed window's physical bounds, `pill_len` the pill body's
/// physical length along the edge and `size` the UI scale; the fillet reaches
/// `FILLET_CSS * scale * size` from each body end, and touching the boundary counts so its stroke
/// cannot bleed onto a monitor next to it. A taskbar margin wide enough for the fillet keeps that
/// end.
fn fillet_cuts(s: &Screen, edge: &str, x: i32, y: i32, ww: i32, wh: i32, pill_len: f64, size: f64) -> [bool; 2] {
    let reach = FILLET_CSS * s.scale * size;
    let (body_centre, mon_lo, mon_hi) = if config::edge_is_vertical(edge) {
        (y as f64 + wh as f64 / 2.0, s.y as f64, (s.y + s.h) as f64)
    } else {
        (x as f64 + ww as f64 / 2.0, s.x as f64, (s.x + s.w) as f64)
    };
    [
        body_centre - pill_len / 2.0 - reach <= mon_lo,
        body_centre + pill_len / 2.0 + reach >= mon_hi,
    ]
}

/// Root clip for the notch page in CSS px, from the window's top, right, bottom and left. On
/// each side where the window hangs past `s` onto a monitor next to it, the window is clipped
/// to `s`'s boundary with `CLIP_PAD_PHYS` of margin, so a cut fillet end, a border or a shadow
/// drawn on the overhanging part cannot leave a sliver on that monitor. A side with no monitor
/// next to it, or a side the window does not hang past (the resting side at the work-area edge,
/// or a taskbar margin), gets no clip: the window itself ends there, inside `s`.
fn monitor_clip(s: &Screen, all: &[Screen], x: i32, y: i32, ww: i32, wh: i32, css: f64) -> [f64; 4] {
    let (mut top, mut right, mut bottom, mut left) = (false, false, false, false);
    for o in all {
        let x_overlap = o.x < s.x + s.w && s.x < o.x + o.w;
        let y_overlap = o.y < s.y + s.h && s.y < o.y + o.h;
        if x_overlap {
            top |= o.y + o.h == s.y;
            bottom |= o.y == s.y + s.h;
        }
        if y_overlap {
            right |= o.x == s.x + s.w;
            left |= o.x + o.w == s.x;
        }
    }
    let css = css.max(0.01);
    let side = |neighbour: bool, overhang: f64| {
        if neighbour && overhang > 0.0 { (overhang + CLIP_PAD_PHYS) / css } else { 0.0 }
    };
    [
        side(top, s.y as f64 - y as f64),
        side(right, (x + ww - (s.x + s.w)) as f64),
        side(bottom, (y + wh - (s.y + s.h)) as f64),
        side(left, (s.x - x) as f64),
    ]
}

/// The landing whose pill is being kept out of sight, or 0.
static LANDING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static LANDING_SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// The landing the page has confirmed it has painted empty for.
static LANDING_HIDDEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Longest a landing stays out of sight if the page never reports a settled layout.
const LANDING_FALLBACK_MS: u64 = 700;

/// Puts the notch down where the window changes size without the change showing.
fn land_quietly(app: &AppHandle) {
    use std::sync::atomic::Ordering::SeqCst;
    let gen = LANDING_SEQ.fetch_add(1, SeqCst) + 1;
    LANDING.store(gen, SeqCst);
    let _ = app.emit_to("notch", "notch_landing", ());
    for _ in 0..40 {
        if LANDING_HIDDEN.load(SeqCst) == gen {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    place_notch(app);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(LANDING_FALLBACK_MS));
        if LANDING.compare_exchange(gen, 0, SeqCst, SeqCst).is_ok() {
            applog("notch landing: no settled layout reported, shown anyway");
            let _ = app.emit_to("notch", "notch_reveal", ());
        }
    });
}

/// The page has painted itself empty for the landing in progress.
#[tauri::command]
fn notch_hidden() {
    use std::sync::atomic::Ordering::SeqCst;
    LANDING_HIDDEN.store(LANDING.load(SeqCst), SeqCst);
}

/// The screen the pointer is over, for a carry that can cross between them.
fn screen_at(list: &[Screen], x: f64, y: f64) -> Option<&Screen> {
    list.iter()
        .find(|s| x >= s.x as f64 && x < (s.x + s.w) as f64 && y >= s.y as f64 && y < (s.y + s.h) as f64)
}

/// By where it is rather than by name, which the platform is not obliged to report.
fn same_screen(a: &Screen, b: &Screen) -> bool {
    (a.x, a.y, a.w, a.h) == (b.x, b.y, b.w, b.h)
}

/// `edge_origin` run backwards along one axis: the travel ratio for a window starting at
/// `pos` that is `len` long, on a work area starting at `start` with `span` and a pill
/// `pill_len` long.
fn along_at(pos: i32, len: i32, start: i32, span: i32, pill_len: f64) -> f64 {
    let span = span.max(1) as f64;
    let pill = pill_len.clamp(1.0, span);
    let travel = (span - pill).max(1.0);
    let centre = (pos - start) as f64 + len as f64 / 2.0;
    ((centre - pill / 2.0) / travel).clamp(0.0, 1.0)
}

/// The pill's length along the edge in physical pixels, as last reported by the page (the first
/// hot rectangle is the pill itself), with its edge; falls back to the designed length until the
/// page reports for the current edge.
static PILL_LEN: Mutex<Option<(String, f64)>> = Mutex::new(None);

/// Which end fillets to leave out because they would cross the target monitor boundary: the
/// start end (left on flat edges, top on upright ones) and the end (right or bottom).
static FILLET_CUT: Mutex<[bool; 2]> = Mutex::new([false, false]);

/// Extra physical pixels kept inside a monitor edge when the page is clipped against a monitor
/// next to it: enough that border anti-aliasing and the fractional window placement cannot leave
/// a 1-2 px sliver on that monitor.
const CLIP_PAD_PHYS: f64 = 1.5;

/// Root clip pushed to the page, in its CSS px: top, right, bottom, left. Zero on a side means
/// no clipping there.
static MONITOR_CLIP: Mutex<[f64; 4]> = Mutex::new([0.0; 4]);

/// The designed pill length for an edge at scale `ui`: upright it is padding, gaps and three
/// cells; flat it is the same row at its width multiplier with its rings fitted to the thickness.
fn pill_long_fallback(c: &config::Config, edge: &str, ui: f64, mon_scale: f64) -> f64 {
    let w = config::clamp_pill_dim(c.pill_width);
    let h = config::clamp_pill_dim(c.pill_height);
    if config::edge_is_vertical(edge) {
        (22.0 + 72.0 * 3.0) * h * ui * mon_scale
    } else {
        let rs = w.min((82.0 * h - 10.0) / 58.0).max(0.5);
        (64.0 * w + 132.0 * rs) * ui * mon_scale
    }
}

fn pill_len_physical(app: &AppHandle, mon: &Screen, edge: &str) -> f64 {
    if let Some((at_edge, len)) = PILL_LEN.lock().unwrap().clone() {
        if at_edge == edge && len > 1.0 {
            return len;
        }
    }
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    pill_long_fallback(&c, edge, config::snap_scale(c.scale), mon.scale)
}

/// How far the taskbar covers each side of a window at (x, y, ww, wh), in physical pixels.
fn work_insets(s: &Screen, x: i32, y: i32, ww: i32, wh: i32) -> [i32; 4] {
    let (wx, wy, waw, wah) = s.work;
    [
        (wy - y).clamp(0, wh),
        ((x + ww) - (wx + waw)).clamp(0, ww),
        ((y + wh) - (wy + wah)).clamp(0, wh),
        (wx - x).clamp(0, ww),
    ]
}

/// The last insets pushed to the page, in its CSS px, for a page that asks before it was listening.
static NOTCH_INSETS: Mutex<[f64; 4]> = Mutex::new([0.0; 4]);

/// The notch window's logical size for an edge.
pub fn notch_window_size(edge: &str) -> (f64, f64) {
    if config::edge_is_vertical(edge) {
        (NOTCH_W, NOTCH_LONG)
    } else {
        (NOTCH_LONG, NOTCH_LONG)
    }
}

pub fn place_notch(app: &AppHandle) {
    *GLIDE.lock().unwrap() += 1;
    let Some(w) = app.get_webview_window("notch") else {
        return;
    };
    let scale = w.scale_factor().unwrap_or(1.0);
    if let Some(mon) = target_screen(app) {
        let ms = mon.scale;
        let size = ui_scale(app);
        let edge = {
            let st = app.state::<AppState>();
            let c = lock_or_recover(&st.cfg);
            config::edge_or_default(&c.notch_edge)
        };
        let (width, height) = notch_window_size(&edge);
        let target = tauri::PhysicalSize::new(
            ((width * ms * size).round() as u32).min(mon.w.max(1) as u32),
            ((height * ms * size).round() as u32).min(mon.h.max(1) as u32),
        );
        let _ = w.set_size(target);
        zoom_notch(&w, ms, size);
        let (ww, wh) = w
            .outer_size()
            .map(|s| (s.width as i32, s.height as i32))
            .unwrap_or((target.width as i32, target.height as i32));
        let ratio = {
            let st = app.state::<AppState>();
            let c = lock_or_recover(&st.cfg);
            c.along(&edge)
        };
        let pill_len = pill_len_physical(app, &mon, &edge);
        let (x, y) = edge_origin(&mon, &edge, ww, wh, ratio, pill_len);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        let mut placed = (x, y, ww, wh);
        if w.outer_size().map(|s| s.width != target.width).unwrap_or(false) {
            let _ = w.set_size(target);
            let (x, y) = edge_origin(&mon, &edge, target.width as i32, target.height as i32, ratio, pill_len);
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
            placed = (x, y, target.width as i32, target.height as i32);
        }
        let _ = w.emit("notch_edge", &edge);
        let css = (ms * size).max(0.01);
        let insets = work_insets(&mon, placed.0, placed.1, placed.2, placed.3).map(|v| v as f64 / css);
        *NOTCH_INSETS.lock().unwrap() = insets;
        let _ = w.emit("notch_insets", insets);
        let cuts = fillet_cuts(&mon, &edge, placed.0, placed.1, placed.2, placed.3, pill_len, size);
        *FILLET_CUT.lock().unwrap() = cuts;
        let _ = w.emit("notch_fillet_cut", cuts);
        let clip = monitor_clip(&mon, &screens(app), placed.0, placed.1, placed.2, placed.3, css);
        *MONITOR_CLIP.lock().unwrap() = clip;
        let _ = w.emit("notch_monitor_clip", clip);
        applog(&format!(
            "notch placed build={BUILD}: edge={edge} pos=({x},{y}) size=({ww}x{wh}) inner={:?} win_scale={scale} mon_scale={ms} notch_size={size} monitor={:?}=({},{} {}x{}) work={:?} card_insets_css={insets:?} fillet_cut={cuts:?} monitor_clip={clip:?}",
            w.inner_size().map(|s| (s.width, s.height)).unwrap_or((0, 0)),
            mon.name,
            mon.x,
            mon.y,
            mon.w,
            mon.h,
            mon.work
        ));
    }
}

/// Bumped by every placement and every glide, so a glide still under way stops.
static GLIDE: Mutex<u32> = Mutex::new(0);

/// Windows "Reduce animations" (SPI_GETCLIENTAREAANIMATION), the accessibility switch behind
/// prefers-reduced-motion. A failed read leaves animations on, as the page does.
fn system_reduced_motion() -> bool {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut enabled = BOOL(1);
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut std::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.is_ok() && !enabled.as_bool()
}

/// The notch's glide duration: the open_close duration (or its per-event override), or None when
/// animations are off so the notch jumps to its new place.
fn glide_duration_for(c: &config::Config) -> Option<f64> {
    if !c.animations {
        return None;
    }
    let d = c
        .anim_events
        .get("open_close")
        .and_then(|e| e.duration)
        .unwrap_or(c.anim_duration);
    Some(config::clamp_anim_duration(d))
}

/// CSS `cubic-bezier(.32, .72, .24, 1)` at `t`.
fn glide_curve(t: f64) -> f64 {
    let bezier = |a: f64, b: f64, s: f64| {
        3.0 * a * s * (1.0 - s) * (1.0 - s) + 3.0 * b * s * s * (1.0 - s) + s * s * s
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if bezier(0.32, 0.24, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bezier(0.72, 1.0, (lo + hi) / 2.0)
}

/// `place_notch`, but moved there over the animation duration instead of in one step. Jumps when
/// animations are off or Windows "Reduce animations" is on.
pub(crate) fn glide_notch(app: &AppHandle) {
    let gen = {
        let mut g = GLIDE.lock().unwrap();
        *g += 1;
        *g
    };
    let Some(w) = app.get_webview_window("notch") else { return };
    let (Some(mon), Ok(from), Ok(size)) = (target_screen(app), w.outer_position(), w.outer_size()) else {
        place_notch(app);
        return;
    };
    let (edge, ratio, duration_ms) = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        let edge = config::edge_or_default(&c.notch_edge);
        let ratio = c.along(&edge);
        (edge, ratio, glide_duration_for(&c))
    };
    let Some(duration_ms) = duration_ms.filter(|_| !system_reduced_motion()) else {
        place_notch(app);
        return;
    };
    let pill_len = pill_len_physical(app, &mon, &edge);
    let to = edge_origin(&mon, &edge, size.width as i32, size.height as i32, ratio, pill_len);
    if to == (from.x, from.y) {
        place_notch(app);
        return;
    }
    let all = screens(app);
    let ui = ui_scale(app);
    let css = (mon.scale * ui).max(0.01);
    let start = std::time::Instant::now();
    loop {
        let t = (start.elapsed().as_secs_f64() * 1000.0 / duration_ms).min(1.0);
        let k = glide_curve(t);
        let x = from.x + ((to.0 - from.x) as f64 * k).round() as i32;
        let y = from.y + ((to.1 - from.y) as f64 * k).round() as i32;
        {
            let g = GLIDE.lock().unwrap();
            if *g != gen || DRAGGING.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        }
        // The window has left its old spot: update the fillet cuts and the monitor clip for each
        // frame, so a fillet or border cannot sit on the next monitor during the move.
        let cuts = fillet_cuts(&mon, &edge, x, y, size.width as i32, size.height as i32, pill_len, ui);
        {
            let mut prev = FILLET_CUT.lock().unwrap();
            if *prev != cuts {
                *prev = cuts;
                let _ = w.emit("notch_fillet_cut", cuts);
            }
        }
        let clip = monitor_clip(&mon, &all, x, y, size.width as i32, size.height as i32, css);
        {
            let mut prev = MONITOR_CLIP.lock().unwrap();
            if *prev != clip {
                *prev = clip;
                let _ = w.emit("notch_monitor_clip", clip);
            }
        }
        if t >= 1.0 {
            break;
        }
        next_frame();
    }
    place_notch(app);
}

/// Waits for the screen's next frame, so each step of a glide is on screen for one.
fn next_frame() {
    let t = std::time::Instant::now();
    let waited = unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_ok();
    if !waited || t.elapsed() < std::time::Duration::from_millis(2) {
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}


/// How often the work area is re-read.
const WORK_AREA_POLL_MS: u64 = 1000;

/// Puts the notch back on its edge when the work area or the monitor layout changes under it,
/// and follows theme changes.
fn start_work_area_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last = attached_screen(&app).map(|s| s.work);
        let mut last_layout = monitor_layout_key(&screens(&app));
        let mut last_theme = resolved_theme(&app);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(WORK_AREA_POLL_MS));
            if DRAGGING.load(std::sync::atomic::Ordering::SeqCst) {
                continue;
            }
            let system = resolved_theme(&app);
            if system != last_theme {
                applog(&format!("appearance changed: {last_theme} -> {system}"));
                last_theme = system;
                apply_theme(&app);
            }
            let now = attached_screen(&app).map(|s| s.work);
            let layout = monitor_layout_key(&screens(&app));
            if now == last && layout == last_layout {
                continue;
            }
            applog(&format!("display layout changed: work {last:?} -> {now:?}, monitors={layout:?}"));
            last = now;
            last_layout = layout;
            place_notch(&app);
        }
    });
}

/// Recentre puts the notch in the middle of the edge it is on, and sends it home to the primary
/// monitor's top edge when the screen it was on is gone.
pub fn reset_bar(app: &AppHandle) {
    let stranded = {
        let st = app.state::<AppState>();
        let want = lock_or_recover(&st.cfg).notch_monitor.clone();
        want.is_some_and(|name| !screens(app).iter().any(|s| s.name.as_deref() == Some(name.as_str())))
    };
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        if stranded {
            c.notch_edge = "top".into();
            c.notch_monitor = None;
        }
        let edge = config::edge_or_default(&c.notch_edge);
        c.set_along(&edge, 0.5);
        config::save(&c);
    }
    place_notch(app);
}

/// The notch is in the hand, carried round the border (`carry.rs`).
pub(crate) static DRAGGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

pub fn apply_lang(app: &AppHandle, lang: &str) {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.lang = lang.to_string();
        config::save(&c);
    }
    tray::refresh_menu(app);
}

// ---------------- commands ----------------

#[tauri::command]
fn get_indicators(state: tauri::State<AppState>) -> Vec<indicators::IndicatorSnapshot> {
    lock_or_recover(&state.snapshot).clone()
}

/// The pill's tabs, in wheel order; the first one is the main tab.
#[tauri::command]
fn get_tabs() -> Vec<indicators::TabSnapshot> {
    indicators::tabs()
}

/// Hot rectangles in physical pixels, window-relative, as x,y,w,h: the pill, plus the card and
/// handles while they are open. Empty means click-through.
static HOT: Mutex<Vec<[f64; 4]>> = Mutex::new(Vec::new());
/// Read only by the collapse timer.
static EXPANDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// True while the page is folded to its resting pill, the one state in which its rings and
/// cards are off screen.
static FOLDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the page is folded, so the sampling round may skip its per-second emit.
pub(crate) fn folded() -> bool {
    FOLDED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Records what the page reports about its hot rectangles and state; returns whether it was
/// folded before this report.
fn record_hot(rects: Vec<[f64; 4]>, expanded: bool, folded: bool, probe: Option<[f64; 4]>) -> bool {
    *HOT.lock().unwrap() = rects;
    backdrop::set_probe(probe);
    EXPANDED.store(expanded, std::sync::atomic::Ordering::Relaxed);
    FOLDED.swap(folded, std::sync::atomic::Ordering::Relaxed)
}

#[tauri::command]
fn set_hot(app: AppHandle, rects: Vec<[f64; 4]>, expanded: bool, folded: bool, probe: Option<[f64; 4]>) {
    let was_folded = record_hot(rects.clone(), expanded, folded, probe);
    if !folded {
        // The first hot rectangle is the pill itself: remember its length along the edge so a
        // corner placement puts its end on the screen corner. A new length (another tab, another
        // size) re-places a cornered pill.
        let edge = {
            let st = app.state::<AppState>();
            let c = lock_or_recover(&st.cfg);
            config::edge_or_default(&c.notch_edge)
        };
        if let Some(len) = rects.first().map(|r| if config::edge_is_vertical(&edge) { r[3] } else { r[2] }).filter(|v| *v > 1.0) {
            let mut slot = PILL_LEN.lock().unwrap();
            let changed = slot.as_ref().is_none_or(|(at, old)| *at != edge || (*old - len).abs() > 0.5);
            if changed {
                *slot = Some((edge.clone(), len));
                drop(slot);
                // Any ratio, not only the corners: the placement reads the pill's real length, so
                // a tab with another number of rings keeps its place instead of drifting.
                if !DRAGGING.load(std::sync::atomic::Ordering::SeqCst) {
                    let app2 = app.clone();
                    std::thread::spawn(move || place_notch(&app2));
                }
            }
        }
    }
    if was_folded && !folded {
        // Folded, the page gets no per-second emit; hand it the latest snapshot the moment it
        // opens, whichever way it opened (pointer, full-screen exit, setting change).
        let _ = app.emit_to("notch", "indicators", tray::snapshot(&app));
    }
}

fn set_click_through(app: &AppHandle, on: bool) {
    let Some(w) = app.get_webview_window("notch") else { return };
    let _ = w.set_ignore_cursor_events(on);
}

/// The WebView zoom currently applied (1.0 = uncorrected)
static ZOOM: Mutex<f64> = Mutex::new(1.0);
/// The page's devicePixelRatio without that zoom, as last reported; 0 until the page first reports
static BASE_DPR: Mutex<f64> = Mutex::new(0.0);

fn zoom_notch(w: &tauri::WebviewWindow, monitor_scale: f64, size: f64) {
    let base = match *BASE_DPR.lock().unwrap() {
        b if b > 0.0 => b,
        _ => monitor_scale,
    };
    let target = monitor_scale * size / base;
    let mut z = ZOOM.lock().unwrap();
    if (target - *z).abs() > 0.001 {
        match w.set_zoom(target) {
            Ok(()) => *z = target,
            Err(e) => applog(&format!("notch zoom failed: {e}")),
        }
    }
}

/// run.log never grows past this.
const RUN_LOG_MAX_BYTES: u64 = 1024 * 1024;

pub fn applog(line: &str) {
    use std::io::Write;
    let log = config::config_path().with_file_name("run.log");
    let full = std::fs::metadata(&log).map(|m| m.len() > RUN_LOG_MAX_BYTES).unwrap_or(false);
    let opened = if full {
        std::fs::File::create(&log)
    } else {
        std::fs::OpenOptions::new().create(true).append(true).open(&log)
    };
    if let Ok(mut f) = opened {
        let _ = writeln!(f, "{line}");
    }
}

#[tauri::command]
fn report_dpr(app: AppHandle, dpr: f64, w: f64, h: f64, settled: Option<bool>) {
    let Some(win) = app.get_webview_window("notch") else { return };
    let want = target_screen(&app)
        .map(|s| s.scale)
        .unwrap_or_else(|| win.scale_factor().unwrap_or(1.0))
        * ui_scale(&app);
    let mut z = ZOOM.lock().unwrap();
    let base = if *z > 0.0 { dpr / *z } else { dpr };
    *BASE_DPR.lock().unwrap() = base;
    let target = if base > 0.0 { want / base } else { 1.0 };
    applog(&format!(
        "dpr report: dpr={dpr:.3} viewport={w:.0}x{h:.0} want_dpr={want:.3} zoom_applied={:.3} -> target_zoom={target:.3}",
        *z
    ));
    static APPLIED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let mut corrected = false;
    if (dpr - want).abs() > 0.02
        && (target - *z).abs() > 0.01
        && (0.25..=4.0).contains(&target)
        && APPLIED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3
    {
        match win.set_zoom(target) {
            Ok(()) => {
                *z = target;
                corrected = true;
                applog(&format!("dpr correction: set_zoom({target:.3}) ok"));
            }
            Err(e) => applog(&format!("dpr correction failed: {e}")),
        }
    }
    if settled == Some(true) && !corrected && LANDING.swap(0, std::sync::atomic::Ordering::SeqCst) != 0 {
        let _ = app.emit_to("notch", "notch_reveal", ());
    }
}

/// Small slack around every hot rectangle, so the hit area stays close to what is drawn.
const HOT_PAD: f64 = 3.0;

/// Is the cursor on something the window is there for?
fn cursor_in_hot(rects: &[[f64; 4]], lx: f64, ly: f64, window: Option<(f64, f64)>) -> bool {
    cursor_near(rects, lx, ly, window, HOT_PAD)
}

/// Is the cursor within `pad` physical pixels of a hot rectangle? The hot test uses HOT_PAD; the
/// watchdog uses the same test with a wider pad to start its fast tick as the pointer approaches.
fn cursor_near(rects: &[[f64; 4]], lx: f64, ly: f64, window: Option<(f64, f64)>, pad: f64) -> bool {
    if rects.is_empty() {
        return false;
    }
    let in_window = window
        .map(|(w, h)| lx >= 0.0 && ly >= 0.0 && lx < w && ly < h)
        .unwrap_or(true);
    if !in_window {
        return false;
    }
    // Only the reported rectangles themselves are hot. The tail the page reports with an open card
    // connects the pill to the card; the transparent space around them stays click-through so a
    // click beside a card, even one pinned open, reaches the app behind it.
    rects.iter().any(|r| {
        lx >= r[0] - pad
            && ly >= r[1] - pad
            && lx < r[0] + r[2] + pad
            && ly < r[1] + r[3] + pad
    })
}

/// How often the pointer is checked while it is far from the notch window.
const WATCHDOG_MS: u64 = 50;
/// How often it is checked while it approaches the notch. The folded wake band is only 10 px deep,
/// so a fast pointer crossed it between two 50 ms ticks and the first click landed on the window
/// behind the pill. A 5 ms tick closes that race for a human hand.
const NEAR_WATCHDOG_MS: u64 = 5;
/// Physical pixels around the hot rectangles where the fast tick starts, so it is already running
/// when the pointer reaches the pill.
const APPROACH_PAD: f64 = 160.0;
const LEAVE_MS: u64 = 300;

/// Screen rectangle of a native window: left, top, width and height in physical pixels.
fn window_frame(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd as _), &mut r) }.ok()?;
    Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// The mouse pointer in physical screen pixels.
fn pointer_at() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

/// Sleeps for sub-tick durations without raising the system timer resolution. Plain Sleep rounds
/// a 5 ms request up to the 15.6 ms tick; a high-resolution waitable timer (Windows 10 1803+)
/// wakes on time. Falls back to thread::sleep when the timer cannot be made.
struct Pace {
    timer: Option<windows::Win32::Foundation::HANDLE>,
}

impl Pace {
    fn new() -> Self {
        use windows::core::PCWSTR;
        use windows::Win32::System::Threading::{
            CreateWaitableTimerExW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS,
        };
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .ok();
        Self { timer }
    }

    fn sleep(&self, ms: u64) {
        if let Some(timer) = self.timer {
            use windows::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObject};
            // A negative due time is relative, in 100 ns units.
            let due = -(ms as i64) * 10_000;
            if unsafe { SetWaitableTimer(timer, &due, 0, None, None, false) }.is_ok() {
                unsafe {
                    let _ = WaitForSingleObject(timer, u32::MAX);
                }
                return;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

impl Drop for Pace {
    fn drop(&mut self) {
        if let Some(timer) = self.timer {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(timer);
            }
        }
    }
}

/// Watches the system cursor against the hot rectangles: gates click-through and emits pointer_left.
fn start_pointer_watchdog(app: AppHandle) {
    // Straight Win32 reads: Tauri's window getters post a message to the event loop and wait for
    // its answer, and twenty of those round trips per second was the app's main idle cost.
    let Some(hwnd) = app
        .get_webview_window("notch")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize)
    else {
        return;
    };
    std::thread::spawn(move || {
        let pace = Pace::new();
        let mut click_through: Option<bool> = None;
        let mut left_since: Option<std::time::Instant> = None;
        loop {
            let (Some((wx, wy, ww, wh)), Some((cx, cy))) = (window_frame(hwnd), pointer_at()) else {
                pace.sleep(WATCHDOG_MS);
                continue;
            };
            let rects = HOT.lock().unwrap().clone();
            let lx = cx as f64 - wx as f64;
            let ly = cy as f64 - wy as f64;
            let inside = cursor_in_hot(&rects, lx, ly, Some((ww as f64, wh as f64)));

            if click_through != Some(!inside) {
                set_click_through(&app, !inside);
                click_through = Some(!inside);
                let _ = app.emit_to("notch", "notch_pointer", inside);
            }

            let near = cursor_near(&rects, lx, ly, Some((ww as f64, wh as f64)), HOT_PAD + APPROACH_PAD);

            if !EXPANDED.load(std::sync::atomic::Ordering::Relaxed) || inside {
                left_since = None;
            } else {
                let since = *left_since.get_or_insert_with(std::time::Instant::now);
                if since.elapsed() >= std::time::Duration::from_millis(LEAVE_MS) {
                    left_since = None;
                    EXPANDED.store(false, std::sync::atomic::Ordering::Relaxed);
                    let _ = app.emit("pointer_left", ());
                }
            }
            pace.sleep(if near { NEAR_WATCHDOG_MS } else { WATCHDOG_MS });
        }
    });
}

#[tauri::command]
fn log_js(msg: String) {
    applog(&format!("js: {}", msg.chars().take(600).collect::<String>()));
}

#[tauri::command]
fn set_lang(app: AppHandle, lang: String) {
    apply_lang(&app, &lang);
}

// ---------------- notch size ----------------

#[tauri::command]
fn get_scale(app: AppHandle) -> f64 {
    ui_scale(&app)
}

#[tauri::command]
fn set_scale(app: AppHandle, scale: f64) -> f64 {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.scale = config::snap_scale(scale);
        config::save(&c);
        c.scale
    };
    *PILL_LEN.lock().unwrap() = None;
    place_notch(&app);
    value
}

// ---------------- pill width and height ----------------

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct PillSize {
    pub width: f64,
    pub height: f64,
}

fn pill_size_of(c: &config::Config) -> PillSize {
    PillSize {
        width: config::clamp_pill_dim(c.pill_width),
        height: config::clamp_pill_dim(c.pill_height),
    }
}

#[tauri::command]
fn get_pill_size(app: AppHandle) -> PillSize {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    pill_size_of(&c)
}

#[tauri::command]
fn set_pill_size(app: AppHandle, width: f64, height: f64) -> PillSize {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.pill_width = config::clamp_pill_dim(width);
        c.pill_height = config::clamp_pill_dim(height);
        config::save(&c);
        pill_size_of(&c)
    };
    *PILL_LEN.lock().unwrap() = None;
    let _ = app.emit("pill_size", &value);
    place_notch(&app);
    value
}

// ---------------- theme ----------------

pub fn theme_choice(app: &AppHandle) -> Option<tauri::Theme> {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    match c.theme.as_str() {
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => None,
    }
}

pub fn theme_script(theme: &str) -> String {
    format!(
        "window.__CN_THEME__={theme:?};(function a(){{const d=document.documentElement;if(d){{d.dataset.theme=window.__CN_THEME__;}}else{{document.addEventListener('readystatechange',a,{{once:true}});}}}})();"
    )
}

/// Windows' own light/dark preference, as the window theme follows it; absent or 0 means dark.
fn system_theme_light() -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = HSTRING::from("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let value = HSTRING::from("AppsUseLightTheme");
    let mut light: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut light as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    }
    .is_ok();
    ok && light != 0
}

pub fn resolved_theme(app: &AppHandle) -> &'static str {
    match theme_choice(app) {
        Some(tauri::Theme::Light) => "light",
        Some(tauri::Theme::Dark) => "dark",
        // Read from the registry rather than the window: a window getter is a round trip to the
        // event loop, and the work-area watch asks this every second.
        _ => {
            if system_theme_light() {
                "light"
            } else {
                "dark"
            }
        }
    }
}

#[tauri::command]
fn get_theme_resolved(app: AppHandle) -> String {
    resolved_theme(&app).to_string()
}

pub fn apply_theme(app: &AppHandle) {
    let theme = theme_choice(app);
    for label in ["notch", "settings"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_theme(theme);
        }
    }
    let _ = app.emit("theme_resolved", resolved_theme(app));
    // The theme's palette for the resolved appearance (or the Settings draft) follows the switch.
    theme::emit_palette(app);
}

#[tauri::command]
fn get_theme(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.theme.clone()
}

#[tauri::command]
fn set_theme(app: AppHandle, theme: String) -> String {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        if ["system", "light", "dark"].contains(&theme.as_str()) {
            c.theme = theme;
            config::save(&c);
        }
        c.theme.clone()
    };
    apply_theme(&app);
    let _ = app.emit("theme", &value);
    value
}

// ---------------- antialias and border ----------------

#[tauri::command]
fn get_antialias_border(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::antialias_border_or_default(&c.antialias_border)
}

#[tauri::command]
fn set_antialias_border(app: AppHandle, mode: String) -> String {
    let chosen = config::antialias_border_or_default(&mode);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.antialias_border = chosen.clone();
        c.antialias = chosen.clone();
        config::save(&c);
    }
    let _ = app.emit("antialias_border", &chosen);
    let _ = app.emit("antialias", &chosen);
    chosen
}

#[tauri::command]
fn get_antialias_internal(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::antialias_internal_or_default(&c.antialias_internal)
}

#[tauri::command]
fn set_antialias_internal(app: AppHandle, mode: String) -> String {
    let chosen = config::antialias_internal_or_default(&mode);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.antialias_internal = chosen.clone();
        config::save(&c);
    }
    let _ = app.emit("antialias_internal", &chosen);
    chosen
}

#[tauri::command]
fn get_border_thickness(app: AppHandle) -> f64 {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::clamp_border_thickness(c.border_thickness)
}

#[tauri::command]
fn set_border_thickness(app: AppHandle, thickness: f64) -> f64 {
    let chosen = config::clamp_border_thickness(thickness);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.border_thickness = chosen;
        config::save(&c);
    }
    let _ = app.emit("border_thickness", chosen);
    chosen
}

#[tauri::command]
fn get_border_color(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::border_color_or_default(&c.border_color)
}

#[tauri::command]
fn set_border_color(app: AppHandle, color: String) -> String {
    let chosen = config::border_color_or_default(&color);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.border_color = chosen.clone();
        config::save(&c);
    }
    let _ = app.emit("border_color", &chosen);
    chosen
}

#[tauri::command]
fn get_border_opacity(app: AppHandle) -> f64 {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::clamp_border_opacity(c.border_opacity)
}

#[tauri::command]
fn set_border_opacity(app: AppHandle, opacity: f64) -> f64 {
    let chosen = config::clamp_border_opacity(opacity);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.border_opacity = chosen;
        config::save(&c);
    }
    let _ = app.emit("border_opacity", chosen);
    chosen
}

// ---------------- pill opacity, material and border follow-theme (8.2, 8.4, 8.5) ----------------

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct PillOpacity {
    pub folded: f64,
    pub unfolded: f64,
}

fn pill_opacity_of(c: &config::Config) -> PillOpacity {
    PillOpacity {
        folded: config::clamp_pill_opacity(c.pill_opacity_folded),
        unfolded: config::clamp_pill_opacity(c.pill_opacity_unfolded),
    }
}

#[tauri::command]
fn get_pill_opacity(app: AppHandle) -> PillOpacity {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    pill_opacity_of(&c)
}

#[tauri::command]
fn set_pill_opacity(app: AppHandle, folded: f64, unfolded: f64) -> PillOpacity {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.pill_opacity_folded = config::clamp_pill_opacity(folded);
        c.pill_opacity_unfolded = config::clamp_pill_opacity(unfolded);
        config::save(&c);
        pill_opacity_of(&c)
    };
    let _ = app.emit("pill_opacity", &value);
    sync_adaptive(&app);
    value
}

#[tauri::command]
fn get_material(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::material_or_default(&c.material)
}

#[tauri::command]
fn set_material(app: AppHandle, material: String) -> String {
    let chosen = config::material_or_default(&material);
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.material = chosen.clone();
        config::save(&c);
    }
    let _ = app.emit("material", &chosen);
    sync_adaptive(&app);
    chosen
}

/// The notch page's visible glass surfaces, in physical pixels (8.5). Returns true when the
/// native desktop blur is attached and drawing them. The calling window names its own layer, so
/// the Settings window can use the same host backdrop behind its glass.
#[tauri::command]
fn set_glass_scene(window: tauri::WebviewWindow, app: AppHandle, scene: glass::GlassScene) -> bool {
    glass::set_scene(&app, window.label(), scene)
}

#[tauri::command]
fn get_glass_glint(app: AppHandle) -> bool {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.glass_glint
}

#[tauri::command]
fn set_glass_glint(app: AppHandle, on: bool) -> bool {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.glass_glint = on;
        config::save(&c);
    }
    let _ = app.emit("glass_glint", on);
    on
}

#[tauri::command]
fn get_border_follow_theme(app: AppHandle) -> bool {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.border_follow_theme
}

#[tauri::command]
fn set_border_follow_theme(app: AppHandle, on: bool) -> bool {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.border_follow_theme = on;
        config::save(&c);
    }
    let _ = app.emit("border_follow_theme", on);
    on
}

// ---------------- animations (8.7) ----------------

/// The animation settings the Settings page edits and the notch page reads. `events` holds only
/// the per-event overrides; an absent event follows the global style, duration and intensity.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct AnimSettings {
    #[serde(default = "config::default_animations")]
    pub enabled: bool,
    #[serde(default = "config::default_anim_style")]
    pub style: String,
    #[serde(default = "config::default_anim_duration")]
    pub duration: f64,
    #[serde(default = "config::default_anim_intensity")]
    pub intensity: f64,
    #[serde(default)]
    pub events: std::collections::BTreeMap<String, config::AnimEvent>,
}

fn animations_of(c: &config::Config) -> AnimSettings {
    AnimSettings {
        enabled: c.animations,
        style: config::anim_style_or_default(&c.anim_style),
        duration: config::clamp_anim_duration(c.anim_duration),
        intensity: config::clamp_anim_intensity(c.anim_intensity),
        events: config::normalize_anim_events(&c.anim_events),
    }
}

fn normalize_anim_settings(input: &AnimSettings) -> AnimSettings {
    AnimSettings {
        enabled: input.enabled,
        style: config::anim_style_or_default(&input.style),
        duration: config::clamp_anim_duration(input.duration),
        intensity: config::clamp_anim_intensity(input.intensity),
        events: config::normalize_anim_events(&input.events),
    }
}

#[tauri::command]
fn get_animations(app: AppHandle) -> AnimSettings {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    animations_of(&c)
}

#[tauri::command]
fn set_animations(app: AppHandle, settings: AnimSettings) -> AnimSettings {
    let clean = normalize_anim_settings(&settings);
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.animations = clean.enabled;
        c.anim_style = clean.style.clone();
        c.anim_duration = clean.duration;
        c.anim_intensity = clean.intensity;
        c.anim_events = clean.events.clone();
        config::save(&c);
        animations_of(&c)
    };
    let _ = app.emit("animations", &value);
    value
}

/// Restores the global defaults and clears every per-event Custom override.
#[tauri::command]
fn reset_animations(app: AppHandle) -> AnimSettings {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.animations = config::default_animations();
        c.anim_style = config::default_anim_style();
        c.anim_duration = config::default_anim_duration();
        c.anim_intensity = config::default_anim_intensity();
        c.anim_events.clear();
        config::save(&c);
        animations_of(&c)
    };
    let _ = app.emit("animations", &value);
    value
}

// ---------------- what is on screen ----------------

#[derive(serde::Serialize, Clone)]
struct UiFlags {
    notch_visible: bool,
    notch_on_hover: bool,
    details_on_click: bool,
    default_tab: String,
    tray_visible: bool,
}

fn ui_flags(c: &config::Config) -> UiFlags {
    UiFlags {
        notch_visible: c.notch_visible,
        notch_on_hover: c.notch_on_hover,
        details_on_click: c.details_on_click,
        default_tab: indicators::tab_or_default(&c.default_tab),
        tray_visible: c.tray_visible,
    }
}

#[tauri::command]
fn get_ui_flags(app: AppHandle) -> UiFlags {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    ui_flags(&c)
}

#[tauri::command]
fn set_ui_flags(
    app: AppHandle,
    notch_visible: bool,
    tray_visible: bool,
    notch_on_hover: Option<bool>,
    details_on_click: Option<bool>,
    default_tab: Option<String>,
) -> UiFlags {
    let flags = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.notch_visible = notch_visible;
        if let Some(on_hover) = notch_on_hover {
            c.notch_on_hover = on_hover;
        }
        if let Some(on_click) = details_on_click {
            c.details_on_click = on_click;
        }
        if let Some(tab) = default_tab {
            c.default_tab = indicators::tab_or_default(&tab);
        }
        c.tray_visible = if notch_visible { tray_visible } else { true };
        config::save(&c);
        ui_flags(&c)
    };
    apply_visibility(&app);
    flags
}

pub fn apply_visibility(app: &AppHandle) {
    let (notch, tray_on, flags) = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        (c.notch_visible, c.tray_visible, ui_flags(&c))
    };
    // While Settings is open the pill is held open, even when Show is Hide.
    let preview = SETTINGS_PREVIEW.load(std::sync::atomic::Ordering::SeqCst);
    let _ = app.emit("ui_flags", flags);
    if let Some(w) = app.get_webview_window("notch") {
        if notch || preview {
            let _ = w.show();
            place_notch(app);
        } else {
            let _ = w.hide();
        }
    }
    if let Some(t) = app.tray_by_id("main") {
        let _ = t.set_visible(tray_on);
    }
}

/// Asked once by the notch page at startup, in case Settings was built before it was listening.
#[tauri::command]
fn get_settings_preview() -> bool {
    SETTINGS_PREVIEW.load(std::sync::atomic::Ordering::SeqCst)
}

/// Settings opened, shown again, or closed: holds the notch pill open while Settings is there and
/// lets the Show setting, hover fold and full-screen fold apply again once it is gone (8.6).
/// Closing Settings with an unsaved theme draft discards it.
pub(crate) fn set_settings_preview(app: &AppHandle, on: bool) {
    SETTINGS_PREVIEW.store(on, std::sync::atomic::Ordering::SeqCst);
    if on {
        let _ = app.emit_to("notch", "settings_preview", true);
        apply_visibility(app);
        return;
    }
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.palette_preview) = None;
    }
    let _ = app.emit_to("notch", "settings_preview", false);
    apply_visibility(app);
    theme::emit_palette(app);
}

// ---------------- start with Windows and updates ----------------

#[tauri::command]
fn get_start_with_windows(app: AppHandle) -> bool {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.start_with_windows
}

#[tauri::command]
fn set_start_with_windows(app: AppHandle, on: bool) -> Result<bool, String> {
    autostart::apply(on)?;
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.start_with_windows = on;
        config::save(&c);
    }
    applog(&format!("start with Windows: {on}"));
    Ok(on)
}

#[tauri::command]
fn get_lang(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.lang.clone()
}

#[tauri::command]
fn get_lang_resolved(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    resolved_lang(&c.lang)
}

#[tauri::command]
fn reset_notch_position(app: AppHandle) {
    reset_bar(&app);
}

/// How much of the notch window the taskbar covers, in the page's CSS px: top, right, bottom, left.
#[tauri::command]
fn get_notch_insets() -> [f64; 4] {
    *NOTCH_INSETS.lock().unwrap()
}

/// Which end fillets the placement leaves out because they would cross its monitor boundary.
#[tauri::command]
fn get_notch_fillets() -> [bool; 2] {
    *FILLET_CUT.lock().unwrap()
}

/// The root clip that keeps the page on its own monitor, in CSS px: top, right, bottom, left.
#[tauri::command]
fn get_notch_monitor_clip() -> [f64; 4] {
    *MONITOR_CLIP.lock().unwrap()
}

#[tauri::command]
fn get_notch_edge(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::edge_or_default(&c.notch_edge)
}

#[tauri::command]
fn set_notch_edge(app: AppHandle, edge: String) -> String {
    let (value, along) = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.notch_edge = config::edge_or_default(&edge);
        config::save(&c);
        let along = c.along(&c.notch_edge);
        (c.notch_edge.clone(), along)
    };
    *PILL_LEN.lock().unwrap() = None;
    let _ = app.emit("notch_along", along);
    place_notch(&app);
    value
}

/// Where the pill sits along its current edge: 0 = flush in the first corner, 0.5 = centred,
/// 1 = flush in the other corner.
#[tauri::command]
fn get_notch_along(app: AppHandle) -> f64 {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.along(&config::edge_or_default(&c.notch_edge))
}

#[tauri::command]
fn set_notch_along(app: AppHandle, along: f64) -> f64 {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        let edge = config::edge_or_default(&c.notch_edge);
        let value = if along.is_finite() { along.clamp(0.0, 1.0) } else { 0.5 };
        c.set_along(&edge, value);
        config::save(&c);
        c.along(&edge)
    };
    let _ = app.emit("notch_along", value);
    place_notch(&app);
    value
}

/// Why the adaptive pill is paused (8.2, 8.4, 8.5): it only runs with the Default theme, the
/// Standard material and both pill opacities at 100 %. Empty reasons means available.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct AdaptiveState {
    pub available: bool,
    pub reasons: Vec<&'static str>,
}

pub fn adaptive_state(c: &config::Config) -> AdaptiveState {
    let mut reasons = Vec::new();
    if c.theme_id != theme::DEFAULT_ID {
        reasons.push("theme");
    }
    if config::material_or_default(&c.material) != "standard" {
        reasons.push("material");
    }
    if config::clamp_pill_opacity(c.pill_opacity_folded) < 1.0
        || config::clamp_pill_opacity(c.pill_opacity_unfolded) < 1.0
    {
        reasons.push("opacity");
    }
    AdaptiveState { available: reasons.is_empty(), reasons }
}

/// Applies the adaptive gate: the saved `adaptive_pill` choice is kept, but the backdrop watch
/// only runs while the three conditions hold. The Settings page and the notch are told the state.
pub(crate) fn sync_adaptive(app: &AppHandle) {
    let (saved, state) = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        (c.adaptive_pill, adaptive_state(&c))
    };
    backdrop::set_enabled(app, saved && state.available);
    let _ = app.emit("adaptive_available", &state);
}

#[tauri::command]
fn get_adaptive_pill(app: AppHandle) -> bool {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.adaptive_pill
}

#[tauri::command]
fn set_adaptive_pill(app: AppHandle, on: bool) -> bool {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.adaptive_pill = on;
        config::save(&c);
    }
    sync_adaptive(&app);
    on
}

#[tauri::command]
fn get_adaptive_available(app: AppHandle) -> AdaptiveState {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    adaptive_state(&c)
}

#[tauri::command]
fn get_fold_for_full_screen(app: AppHandle) -> bool {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    c.fold_for_full_screen
}

#[tauri::command]
fn set_fold_for_full_screen(app: AppHandle, on: bool) -> bool {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.fold_for_full_screen = on;
        config::save(&c);
    }
    fullscreen::tell(&app);
    on
}

#[tauri::command]
fn get_full_screen() -> bool {
    fullscreen::folding()
}

/// One attached monitor, as Settings lists it.
#[derive(serde::Serialize)]
pub struct MonitorInfo {
    pub id: Option<String>,
    pub label: String,
    pub primary: bool,
    pub current: bool,
}

#[tauri::command]
fn get_monitors(app: AppHandle) -> Vec<MonitorInfo> {
    let want = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        c.notch_monitor.clone()
    };
    let list = screens(&app);
    let chosen = target_screen(&app).and_then(|s| s.name);
    list.iter()
        .enumerate()
        .map(|(i, s)| MonitorInfo {
            id: s.name.clone(),
            label: format!("{}  {} × {}", i + 1, s.w, s.h),
            primary: i == 0,
            current: if want.is_some() { s.name == chosen } else { i == 0 },
        })
        .collect()
}

/// `None` (or a name that is no longer attached) means the primary monitor.
#[tauri::command]
fn set_notch_monitor(app: AppHandle, id: Option<String>) {
    {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.notch_monitor = id.filter(|s| !s.is_empty());
        config::save(&c);
    }
    place_notch(&app);
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    settings_window::open(&app);
}

#[tauri::command]
fn open_data_dir() {
    let dir = config::config_path().parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let _ = std::fs::create_dir_all(&dir);
    let mut cmd = std::process::Command::new("explorer");
    cmd.arg(dir.as_os_str());
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
    let _ = cmd.spawn();
}

fn main() {
    install_panic_hook();
    let mut cfg = config::load();
    let themes = theme::ThemeStore::load();
    // A theme id that no longer exists (a deleted custom theme, a hand-edited config) falls back
    // to Default; the config saved at the end of setup carries the resolved id.
    cfg.theme_id = themes.active_id(&cfg.theme_id);

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            applog(&format!(
                "single instance: another launch was refused; the running instance is build={BUILD}"
            ));
            settings_window::open(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            cfg: Mutex::new(cfg),
            registry: Mutex::new(indicators::Registry::active()),
            snapshot: Mutex::new(Vec::new()),
            themes: Mutex::new(themes),
            palette_preview: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            get_indicators,
            get_tabs,
            carry::begin_carry,
            carry::get_carry,
            carry::carry_shown,
            carry::carry_landed,
            carry::carry_revealed,
            notchmenu::show_notch_menu,
            set_hot,
            report_dpr,
            notch_hidden,
            log_js,
            set_lang,
            get_scale,
            set_scale,
            get_pill_size,
            set_pill_size,
            get_glass_glint,
            set_glass_glint,
            get_notch_along,
            set_notch_along,
            get_theme,
            set_theme,
            get_theme_resolved,
            get_settings_preview,
            theme::get_themes,
            theme::get_palette,
            theme::select_theme,
            theme::preview_theme,
            theme::cancel_theme_preview,
            theme::save_theme,
            theme::duplicate_theme,
            theme::rename_theme,
            theme::delete_theme,
            theme::pick_tokens_file,
            theme::import_theme,
            theme::export_theme,
            get_antialias_border,
            set_antialias_border,
            get_antialias_internal,
            set_antialias_internal,
            get_border_thickness,
            set_border_thickness,
            get_border_color,
            set_border_color,
            get_border_opacity,
            set_border_opacity,
            get_pill_opacity,
            set_pill_opacity,
            get_material,
            set_material,
            set_glass_scene,
            get_border_follow_theme,
            set_border_follow_theme,
            get_animations,
            set_animations,
            reset_animations,
            get_adaptive_available,
            get_ui_flags,
            set_ui_flags,
            get_start_with_windows,
            set_start_with_windows,
            updater::get_auto_update,
            updater::set_auto_update,
            updater::get_update_status,
            updater::check_for_updates,
            get_lang,
            get_lang_resolved,
            reset_notch_position,
            get_notch_edge,
            get_notch_insets,
            get_notch_fillets,
            get_notch_monitor_clip,
            set_notch_edge,
            get_monitors,
            set_notch_monitor,
            open_settings,
            open_data_dir,
            get_adaptive_pill,
            set_adaptive_pill,
            get_fold_for_full_screen,
            set_fold_for_full_screen,
            get_full_screen,
            settings_window::get_system_look,
            settings_window::quit_app,
            settings_window::settings_ready,
            settings_window::open_author_page
        ])
        .on_window_event(|window, event| {
            // Closing Settings ends the preview and discards any unsaved theme draft.
            if window.label() == "settings" && matches!(event, tauri::WindowEvent::Destroyed) {
                set_settings_preview(window.app_handle(), false);
                glass::detach("settings");
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            // First reading before the page asks for it; the loop refreshes every second.
            {
                let st = handle.state::<AppState>();
                let snap = lock_or_recover(&st.registry).sample_all();
                *lock_or_recover(&st.snapshot) = snap;
            }
            place_notch(&handle);
            apply_theme(&handle);
            if let Some(w) = handle.get_webview_window("notch") {
                // Desktop blur behind the Frosted Glass material (8.5); CSS alone when unavailable.
                glass::attach(&w);
                let _ = w.show();
            }
            tray::setup(&handle)?;
            notchmenu::setup(&handle);
            apply_visibility(&handle);
            {
                let st = handle.state::<AppState>();
                let start = lock_or_recover(&st.cfg).start_with_windows;
                if let Err(e) = autostart::apply(start) {
                    applog(&format!("start with Windows: {e}"));
                }
            }
            updater::start(handle.clone());
            indicators::start(handle.clone());
            backdrop::start(handle.clone());
            sync_adaptive(&handle);
            start_pointer_watchdog(handle.clone());
            start_work_area_watch(handle.clone());
            fullscreen::start(handle.clone());
            topmost::start_watchdog(handle.clone());
            {
                let st = handle.state::<AppState>();
                let c = lock_or_recover(&st.cfg);
                config::save(&c);
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("PerfNotch failed to start");
}

#[cfg(test)]
mod tests {
    use super::{
        cursor_in_hot, fillet_cuts, folded, glide_curve, glide_duration_for, monitor_clip, monitor_layout_key,
        notch_window_size, record_hot, work_insets, Screen, CLIP_PAD_PHYS, FILLET_CSS, HOT_PAD, NOTCH_W,
    };

    #[test]
    fn the_taskbar_is_measured_against_the_window() {
        let s = Screen { name: None, x: 0, y: 0, w: 3200, h: 2000, scale: 1.5, work: (0, 0, 3200, 1928) };
        assert_eq!(work_insets(&s, 2768, 1376, 432, 624), [0, 0, 72, 0], "right edge, at the bottom");
        assert_eq!(work_insets(&s, 2768, 512, 432, 624), [0, 0, 0, 0], "right edge, clear of it");
        assert_eq!(work_insets(&s, 1000, 1928, 624, 624).map(|v| v <= 624), [true; 4], "never more than the window");
        let s = Screen { work: (72, 0, 3128, 2000), ..s };
        assert_eq!(work_insets(&s, 0, 700, 432, 624), [0, 0, 0, 72]);
    }

    #[test]
    fn a_glide_leaves_quickly_and_settles_on_the_spot() {
        assert!(glide_curve(0.0).abs() < 1e-6);
        assert!((glide_curve(1.0) - 1.0).abs() < 1e-6);
        assert!(glide_curve(0.25) > 0.5, "most of the way in the first quarter, as the fold is");
        let steps: Vec<f64> = (0..=20).map(|i| glide_curve(i as f64 / 20.0)).collect();
        assert!(steps.windows(2).all(|p| p[1] >= p[0]), "never back the way it came");
    }

    #[test]
    fn a_slid_notch_lands_where_it_was_let_go() {
        let s = Screen { name: None, x: 0, y: 0, w: 3200, h: 2000, scale: 1.5, work: (0, 0, 3200, 1928) };
        let upright_pill = 238.0 * 1.5;
        let flat_pill = 196.0 * 1.5;
        for along in [0.2, 0.5, 0.73] {
            let (_, y) = super::edge_origin(&s, "right", 432, 624, along, upright_pill);
            assert!((super::along_at(y, 624, 0, 1928, upright_pill) - along).abs() < 2e-3, "right at {along}");
            let (x, _) = super::edge_origin(&s, "top", 624, 624, along, flat_pill);
            assert!((super::along_at(x, 624, 0, 3200, flat_pill) - along).abs() < 2e-3, "top at {along}");
        }
        let (_, y) = super::edge_origin(&s, "right", 432, 624, 0.0, upright_pill);
        assert_eq!(super::edge_origin(&s, "right", 432, 624, super::along_at(y, 624, 0, 1928, upright_pill), upright_pill).1, y);
    }

    #[test]
    fn the_pill_can_be_put_in_the_corners() {
        let s = Screen { name: None, x: 0, y: 0, w: 3200, h: 2000, scale: 1.5, work: (0, 0, 3200, 1928) };
        let (ww, wh) = (624, 624);
        let flat_pill = 196.0 * 1.5;
        // Top-left: the pill's left end sits on the work area's left edge (window centre 312,
        // pill centre 147, so the transparent window hangs 165 px past the edge).
        let (x, y) = super::edge_origin(&s, "top", ww, wh, 0.0, flat_pill);
        assert_eq!(y, 0);
        assert_eq!(x, -(wh as f64 / 2.0 - flat_pill / 2.0) as i32, "pill flush left at {x}");
        // Top-right: its right end sits on the work area's right edge.
        let (x, _) = super::edge_origin(&s, "top", ww, wh, 1.0, flat_pill);
        assert_eq!(x + ww / 2 + (flat_pill / 2.0) as i32, 3200, "pill flush right at {x}");
        // Left edge bottom corner: pill flush at the bottom of the work area.
        let upright_pill = 238.0 * 1.5;
        let (_, y) = super::edge_origin(&s, "left", 432, 624, 1.0, upright_pill);
        assert_eq!(y + 624 / 2 + (upright_pill / 2.0) as i32, 1928, "pill flush at the bottom at {y}");
        // Still centred at 0.5, inside the work area.
        let (x, y) = super::edge_origin(&s, "top", ww, wh, 0.5, flat_pill);
        assert_eq!((x + ww / 2, y), (1600, 0));
    }

    #[test]
    fn a_fillet_past_the_monitor_edge_is_cut() {
        // The left screen of the two-screen layout in the bug report: 1920 × 1200 at 125 %, with
        // a 60 px taskbar along the bottom.
        let s = Screen { name: Some("left".into()), x: -1920, y: 369, w: 1920, h: 1200, scale: 1.25, work: (-1920, 369, 1920, 1140) };
        let (ww, wh, flat) = (813, 813, 196.0 * s.scale);
        // Top-right corner and the stored 0.9994 ratio: only the right fillet crosses the edge.
        for along in [0.9994, 1.0] {
            let (x, y) = super::edge_origin(&s, "top", ww, wh, along, flat);
            assert_eq!(fillet_cuts(&s, "top", x, y, ww, wh, flat, 1.0), [false, true], "top-right at {along}");
        }
        // Top-left corner: the left fillet crosses; the middle keeps both.
        let (x, y) = super::edge_origin(&s, "top", ww, wh, 0.0, flat);
        assert_eq!(fillet_cuts(&s, "top", x, y, ww, wh, flat, 1.0), [true, false]);
        let (x, y) = super::edge_origin(&s, "top", ww, wh, 0.5, flat);
        assert_eq!(fillet_cuts(&s, "top", x, y, ww, wh, flat, 1.0), [false, false]);
        // A fillet ending exactly on the boundary is left out too, so its stroke cannot touch the
        // monitor next to it.
        let reach = FILLET_CSS * s.scale;
        let right_pill = 2.0 * (-reach - (-532.0 + 813.0 / 2.0));
        assert_eq!(fillet_cuts(&s, "top", -532, 369, 813, 813, right_pill, 1.0), [false, true], "right fillet touching the edge");
        let left_pill = 2.0 * ((-1387.0 + 813.0 / 2.0) - (s.x as f64 + reach));
        assert_eq!(fillet_cuts(&s, "top", -1387, 369, 813, 813, left_pill, 1.0), [true, false], "left fillet touching the edge");
        // Upright edge: the top fillet crosses at the top corner, while the bottom one still fits
        // inside the monitor above its 60 px taskbar strip.
        let (upright_w, upright_h, upright) = (450, 813, 238.0 * s.scale);
        let (x, y) = super::edge_origin(&s, "right", upright_w, upright_h, 0.0, upright);
        assert_eq!(fillet_cuts(&s, "right", x, y, upright_w, upright_h, upright, 1.0), [true, false]);
        let (x, y) = super::edge_origin(&s, "right", upright_w, upright_h, 1.0, upright);
        assert_eq!(fillet_cuts(&s, "right", x, y, upright_w, upright_h, upright, 1.0), [false, false]);
    }

    #[test]
    fn the_fillet_reach_matches_the_page() {
        let page = include_str!("../ui/notch.html");
        assert!(
            page.contains(&format!("#pill{{--fillet:{FILLET_CSS}px}}")),
            "notch.html's --fillet must match FILLET_CSS"
        );
    }

    #[test]
    fn a_monitor_clip_keeps_the_pill_off_the_next_screen() {
        let left = Screen { name: Some("left".into()), x: -1920, y: 369, w: 1920, h: 1200, scale: 1.25, work: (-1920, 369, 1920, 1140) };
        let right = Screen { name: Some("right".into()), x: 0, y: 0, w: 1920, h: 1080, scale: 1.0, work: (0, 0, 1920, 1032) };
        let all = [right.clone(), left.clone()];
        // Top edge at the right corner: the window hangs past the seam and the clip stops 1.5 px
        // inside the left monitor, so the pill's border cannot show on the right monitor.
        let (ww, wh, flat) = (813, 813, 196.0 * left.scale);
        let (x, y) = super::edge_origin(&left, "top", ww, wh, 1.0, flat);
        let overhang = (x + ww - (left.x + left.w)) as f64;
        assert!(overhang > 0.0, "the window hangs past the seam at {x}");
        let clip = monitor_clip(&left, &all, x, y, ww, wh, left.scale);
        assert!((clip[1] - (overhang + CLIP_PAD_PHYS) / left.scale).abs() < 1e-6, "right clip {clip:?}");
        assert_eq!([clip[0], clip[2], clip[3]], [0.0; 3], "no other side faces a monitor or leaves the left one");
        // Left edge at the left corner with a monitor on the left: the overhang there is clipped too.
        let far_left = Screen { name: Some("far_left".into()), x: -3840, y: 369, w: 1920, h: 1200, scale: 1.25, work: (-3840, 369, 1920, 1140) };
        let with_left = [left.clone(), right.clone(), far_left];
        let (x, y) = super::edge_origin(&left, "top", ww, wh, 0.0, flat);
        let clip = monitor_clip(&left, &with_left, x, y, ww, wh, left.scale);
        let over_left = (left.x - x) as f64;
        assert!(over_left > 0.0, "the window hangs past the left edge at {x}");
        assert!((clip[3] - (over_left + CLIP_PAD_PHYS) / left.scale).abs() < 1e-6, "left clip {clip:?}");
        assert_eq!(clip[1], 0.0, "the window stays well inside the right edge at this corner");
        // Right edge resting on the seam: the window ends at the seam and never draws on the next monitor.
        let (uw, uh, up) = (450, 813, 238.0 * left.scale);
        let (x, y) = super::edge_origin(&left, "right", uw, uh, 0.5, up);
        assert_eq!(monitor_clip(&left, &all, x, y, uw, uh, left.scale), [0.0; 4]);
        // Upright top corner with a monitor above: the window hangs above and is clipped there.
        let above = Screen { name: Some("above".into()), x: -1920, y: left.y - 1200, w: 1920, h: 1200, scale: 1.25, work: (-1920, left.y - 1200, 1920, 1140) };
        let (x, y) = super::edge_origin(&left, "right", uw, uh, 0.0, up);
        let clip = monitor_clip(&left, &[left.clone(), above], x, y, uw, uh, left.scale);
        assert!((clip[0] - ((left.y - y) as f64 + CLIP_PAD_PHYS) / left.scale).abs() < 1e-6, "top clip {clip:?}");
        // With no monitor on the other side there is nothing to clip against.
        assert_eq!(monitor_clip(&left, &[left.clone()], x, y, uw, uh, left.scale), [0.0; 4]);
        // A bottom monitor exists, but the 60 px taskbar strip keeps the window off its edge.
        let below = Screen { name: Some("below".into()), x: -1920, y: left.y + left.h, w: 1920, h: 1200, scale: 1.25, work: (-1920, left.y + left.h, 1920, 1140) };
        let stacked = [left.clone(), below];
        let (x, y) = super::edge_origin(&left, "bottom", ww, wh, 0.5, flat);
        let clip = monitor_clip(&left, &stacked, x, y, ww, wh, left.scale);
        assert_eq!(clip[2], 0.0, "the taskbar strip keeps the bottom edge off the monitor below");
    }

    #[test]
    fn a_monitor_layout_change_replaces_the_clip() {
        let left = Screen { name: Some("left".into()), x: -1920, y: 369, w: 1920, h: 1200, scale: 1.25, work: (-1920, 369, 1920, 1140) };
        let right = Screen { name: Some("right".into()), x: 0, y: 0, w: 1920, h: 1080, scale: 1.0, work: (0, 0, 1920, 1032) };
        let one = monitor_layout_key(&[left.clone()]);
        let two = monitor_layout_key(&[left.clone(), right.clone()]);
        assert_ne!(one, two, "a new neighbour changes the layout key");
        assert_eq!(two, monitor_layout_key(&[right, left.clone()]), "the key ignores discovery order");
        let scaled = Screen { scale: 1.5, ..left.clone() };
        assert_ne!(monitor_layout_key(&[left]), monitor_layout_key(&[scaled]), "a scale change changes the key");
    }

    #[test]
    fn the_page_and_rust_agree_on_the_fillet_and_clip_channels() {
        let page = include_str!("../ui/notch.html");
        let src = include_str!("main.rs");
        for (event, command) in [("notch_fillet_cut", "get_notch_fillets"), ("notch_monitor_clip", "get_notch_monitor_clip")] {
            assert!(page.contains(&format!("listen('{event}'")), "notch.html does not listen for {event}");
            assert!(page.contains(&format!("invoke('{command}')")), "notch.html does not ask {command}");
            assert!(src.contains(&format!("\"{event}\"")), "main.rs does not emit {event}");
            assert!(src.contains(&format!("{command},")), "main.rs does not register {command}");
        }
        assert!(page.contains("function applyMonitorClip("), "notch.html is missing applyMonitorClip");
        assert!(page.contains("root.style.clipPath="), "notch.html does not apply the monitor clip");
    }

    #[test]
    fn the_notch_is_placed_inside_the_work_area() {
        let s = Screen { name: None, x: 0, y: 0, w: 3200, h: 2000, scale: 1.5, work: (0, 0, 3200, 1928) };
        let upright_pill = 238.0 * 1.5;
        let flat_pill = 196.0 * 1.5;
        for edge in ["left", "right", "top", "bottom"] {
            let (ww, wh) = if crate::config::edge_is_vertical(edge) { (432, 624) } else { (624, 624) };
            let pill = if crate::config::edge_is_vertical(edge) { upright_pill } else { flat_pill };
            let (x, y) = super::edge_origin(&s, edge, ww, wh, 0.5, pill);
            assert!(y + wh <= 1928, "{edge}: ({x},{y}) {ww}x{wh} reaches into the taskbar");
            assert_eq!(work_insets(&s, x, y, ww, wh), [0; 4], "{edge}: nothing covers it");
        }
        let s = Screen { work: (72, 0, 3128, 2000), ..s };
        assert_eq!(super::edge_origin(&s, "left", 432, 624, 0.5, upright_pill).0, 72);
        assert_eq!(super::edge_origin(&s, "right", 432, 624, 0.5, upright_pill).0, 3200 - 432);
        let s = Screen { work: (0, 0, 0, 0), ..s };
        // Bottom-right corner: the pill's right end is on the monitor's right edge.
        assert_eq!(super::edge_origin(&s, "bottom", 624, 624, 1.0, flat_pill), (2741, 2000 - 624));
    }

    #[test]
    fn a_flat_notch_is_wide_enough_for_three_rings() {
        // 3 × 44 px rings + 2 × 14 px gaps + 36 px padding + 2 × 38.7 px fillets + the orb's 28.5 px reach
        let pill = 3.0 * 44.0 + 2.0 * 14.0 + 36.0 + 2.0 * (38.7 + 28.5);
        for edge in ["top", "bottom"] {
            let (w, h) = notch_window_size(edge);
            assert!(w >= pill, "{edge}: {w} px cannot hold a {pill} px pill");
            assert!(h - 150.0 >= 260.0, "{edge}: {h} px leaves the card too little room");
        }
        for edge in ["left", "right"] {
            assert_eq!(notch_window_size(edge), (NOTCH_W, super::NOTCH_LONG));
        }
    }

    #[test]
    fn an_upright_notch_has_room_for_three_rings_and_the_orb() {
        // 3 cells (44 px ring + 6 px gap + ~20 px label) + 2 × 14 px gaps + 36 px padding
        let pill = 3.0 * (44.0 + 6.0 + 20.0) + 2.0 * 14.0 + 36.0;
        for edge in ["left", "right"] {
            let (_, h) = notch_window_size(edge);
            assert!(h / 2.0 >= pill / 2.0 + 38.7 + 28.5, "{edge}: {h} px leaves no room for the orb");
        }
    }

    #[test]
    fn the_pages_design_widths_are_the_window_widths() {
        let page = include_str!("../ui/notch.html");
        let line = page
            .lines()
            .find(|l| l.trim_start().starts_with("const DESIGN_W_UPRIGHT"))
            .expect("notch.html declares its design widths on one line");
        let width_of = |key: &str| -> f64 {
            let after = line.split(key).nth(1).unwrap_or_else(|| panic!("{key} missing"));
            after
                .trim_start_matches('=')
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect::<String>()
                .parse()
                .unwrap_or_else(|_| panic!("{key} is not a number"))
        };
        assert_eq!(width_of("DESIGN_W_UPRIGHT"), notch_window_size("right").0);
        assert_eq!(width_of("DESIGN_W_FLAT"), notch_window_size("top").0);
    }

    /// The two Default palettes declare the same 15 colour tokens, each an opaque #rrggbb colour.
    /// The page's runtime applier takes Rust's palette by those same names.
    #[test]
    fn both_palettes_declare_the_same_tokens() {
        const TOKENS: [&str; 15] = [
            "background", "border", "border_rest", "hole", "track", "ok", "warning", "critical",
            "text", "text_secondary", "text_muted", "card", "card_rule", "glass", "glass_shine",
        ];
        let page = include_str!("../ui/notch.html");
        let mut palettes: Vec<Vec<(String, String)>> = Vec::new();
        let mut rest = page;
        while let Some(at) = rest.find(":root") {
            let after = &rest[at..];
            let Some(open) = after.find('{') else { break };
            let body = &after[open + 1..];
            let end = body.find('}').expect("a :root block closes");
            let mut declarations = String::new();
            let mut left = &body[..end];
            while let Some(open) = left.find("/*") {
                declarations.push_str(&left[..open]);
                match left[open..].find("*/") {
                    Some(close) => left = &left[open + close + 2..],
                    None => {
                        left = "";
                        break;
                    }
                }
            }
            declarations.push_str(left);
            let mut declarations: Vec<(String, String)> = declarations
                .split(';')
                .filter_map(|decl| {
                    let (name, value) = decl.split_once(':')?;
                    let name = name.trim();
                    let value = value.trim();
                    name.starts_with("--").then(|| (name.to_string(), value.to_string()))
                })
                .collect();
            declarations.sort();
            if declarations.iter().any(|(name, _)| name == "--background") {
                palettes.push(declarations);
            }
            rest = &body[end..];
        }
        assert_eq!(palettes.len(), 2, "one Default palette per appearance, dark and light");
        let mut expected: Vec<String> = TOKENS.iter().map(|name| format!("--{name}")).collect();
        expected.sort();
        let want: Vec<&str> = expected.iter().map(String::as_str).collect();
        for (index, palette) in palettes.iter().enumerate() {
            let names: Vec<&str> = palette.iter().map(|(name, _)| name.as_str()).collect();
            assert_eq!(names, want, "palette {index} does not declare exactly the 15 colour tokens");
            for (name, value) in palette {
                let opaque = value.len() == 7
                    && value.starts_with('#')
                    && value[1..].chars().all(|c| c.is_ascii_hexdigit());
                assert!(opaque, "{name} = {value:?} is not an opaque #rrggbb colour");
            }
        }
        let as_map = |palette: &Vec<(String, String)>| -> std::collections::BTreeMap<String, String> {
            palette
                .iter()
                .map(|(name, value)| (name.trim_start_matches("--").to_string(), value.to_lowercase()))
                .collect()
        };
        let default = crate::theme::default_theme();
        assert_eq!(as_map(&palettes[0]), default.dark, "the dark CSS palette matches the theme model");
        assert_eq!(as_map(&palettes[1]), default.light, "the light CSS palette matches the theme model");
        let line = page
            .lines()
            .find(|l| l.trim_start().starts_with("const PALETTE_TOKENS="))
            .expect("notch.html lists its palette tokens on one line");
        let list = line
            .split('[')
            .nth(1)
            .and_then(|s| s.split(']').next())
            .expect("PALETTE_TOKENS is an array");
        let mut listed: Vec<String> = list
            .split(',')
            .map(|name| name.trim().trim_matches('\'').to_string())
            .filter(|name| !name.is_empty())
            .collect();
        listed.sort();
        let mut names_only: Vec<String> = TOKENS.iter().map(|name| name.to_string()).collect();
        names_only.sort();
        assert_eq!(listed, names_only, "PALETTE_TOKENS must list the same 15 colour tokens");
        for needle in [
            "function applyPalette(tokens)",
            "listen('palette'",
            "v('--track',TRACK)",
            "v('--hole',HOLE)",
            "v('--ok',OK)",
            "v('--warning',WARNING)",
            "v('--critical',CRITICAL)",
        ] {
            assert!(page.contains(needle), "notch.html is missing {needle:?}");
        }
    }

    /// The settings sidebar has seven separate tabs, each with its own panel: Notch (default),
    /// Material, Animations, Border, Position, Themes and General. There is no sub-tab bar, the
    /// Notch, Material, Animations and Border tabs keep their rows in specification 8.1 order, and
    /// every label and section name is translated in all 10 languages.
    #[test]
    fn settings_tabs_are_separate_sidebar_pages() {
        let page = include_str!("../ui/settings.html");
        let side_at = page.find("id=\"side\"").expect("the sidebar exists");
        let side_end = page[side_at..].find("</nav>").map(|i| side_at + i).expect("the sidebar closes");
        let side = &page[side_at..side_end];
        let tabs = [
            ("notch", "Notch"),
            ("material", "Material"),
            ("animations", "Animations"),
            ("border", "Border"),
            ("position", "Position"),
            ("themes", "Themes"),
            ("general", "General"),
        ];
        let (mut tab_at, mut panel_at) = (0, 0);
        for (id, label) in tabs {
            let marker = format!("id=\"tab-{id}\"");
            let at = side.find(&marker).unwrap_or_else(|| panic!("missing sidebar tab {id}"));
            assert!(at > tab_at, "{id} tab is out of order in the sidebar");
            tab_at = at;
            let close = side[at..].find("</button>").map(|i| at + i).expect("the tab button closes");
            let button = &side[at..close];
            assert!(button.contains("role=\"tab\""), "{id} tab has no tab role");
            assert!(button.contains(&format!("aria-controls=\"pane-{id}\"")), "{id} tab controls the wrong panel");
            assert!(button.contains(&format!("data-i18n=\"{label}\"")), "{id} tab label is not translated");
            let panel_start = page.find(&format!("id=\"pane-{id}\"")).unwrap_or_else(|| panic!("missing panel {id}"));
            assert!(panel_start > panel_at, "{id} panel is out of order");
            panel_at = panel_start;
            let close = page[panel_start..].find('>').map(|i| panel_start + i).expect("the panel tag closes");
            let panel = &page[panel_start..close];
            assert!(panel.contains("role=\"tabpanel\""), "{id} panel has no tabpanel role");
            assert!(panel.contains(&format!("aria-labelledby=\"tab-{id}\"")), "{id} panel is not labelled by its tab");
            assert!(panel.contains("hidden"), "{id} panel is shown before the tab script runs");
        }
        for needle in [
            "const TABS = [...document.querySelectorAll('#side [role=\"tab\"]')].map(b => b.id.slice(4));",
            "function showTab(id, moveFocus){",
            "document.getElementById('title').textContent = tabLabel(id);",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        for old in [
            "pane-appearance", "tab-appearance", "seg-appearance", "subtab",
            "SUBTABS", "showSub", "TITLES", "Appearance sections",
        ] {
            assert!(!page.contains(old), "settings.html keeps the removed sub-tab code {old:?}");
        }
        let from = page.find("id=\"pane-notch\"").expect("the Notch panel exists");
        let to = page.find("id=\"pane-position\"").expect("the Position panel exists");
        let panels = &page[from..to];
        let marks = [
            "data-i18n=\"Behavior\"",
            "id=\"seg-show\"",
            "id=\"seg-details\"",
            "id=\"seg-tab\"",
            "id=\"sw-fullscreen\"",
            "id=\"sw-adaptive\"",
            "data-i18n=\"Size and opacity\"",
            "id=\"seg-size\"",
            "id=\"range-opacity-folded\"",
            "id=\"range-opacity-unfolded\"",
            "data-i18n=\"Material\"",
            "id=\"seg-material\"",
            "data-i18n=\"Animations\"",
            "id=\"sw-animations\"",
            "id=\"seg-anim-style\"",
            "id=\"range-anim-duration\"",
            "id=\"range-anim-intensity\"",
            "id=\"btn-anim-reset\"",
            "id=\"sw-anim-open_close\"",
            "id=\"sw-anim-card\"",
            "id=\"sw-anim-tabs\"",
            "id=\"sw-anim-rings\"",
            "id=\"sw-anim-alert\"",
            "data-i18n=\"Border\"",
            "id=\"range-border\"",
            "id=\"sw-border-custom\"",
            "id=\"row-border-opacity\"",
            "id=\"row-border-color\"",
            "id=\"cap-border-settings\"",
            "data-i18n=\"Antialiasing\"",
            "id=\"select-antialias-border\"",
            "id=\"select-antialias-internal\"",
        ];
        let mut at = 0;
        for mark in marks {
            let found = panels[at..].find(mark).unwrap_or_else(|| panic!("{mark} is missing or out of order in the Notch, Material, Animations and Border tabs"));
            at += found + mark.len();
        }
        // Behavior, Size and opacity, Border, Antialiasing: the Material and Animations tabs carry
        // their titles in the sidebar, so they need no repeated heading inside the panel.
        assert_eq!(panels.matches("class=\"sec\"").count(), 4, "four section headings across the Notch, Material, Animations and Border tabs");
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N="))
            .expect("settings.html carries its translation table on one line");
        let base: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line.trim_start_matches("const I18N=").trim_end_matches(';'))
                .expect("the translation table is valid JSON");
        assert_eq!(base.len(), 10, "the translation table covers the 10 languages");
        let more_line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let more: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(more_line.trim_start_matches("const I18N_MORE=").trim_end_matches(';'))
                .expect("the extra translation table is valid JSON");
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let base_table = base.get(lang).unwrap_or_else(|| panic!("{lang} has no base translations"));
            let more_table = more.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in ["Notch", "Material", "Animations", "Border", "Position", "Themes", "General"] {
                let translated = [base_table, more_table].iter().any(|table| {
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty())
                });
                assert!(translated, "{lang} is missing the translation of {key:?}");
            }
            for key in ["Behavior", "Size and opacity", "Antialiasing"] {
                assert!(
                    more_table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
    }

    /// Step 2: the theme list, custom editor, live preview and the pill's hot shape are wired
    /// through Rust, the Settings page and the notch page, with the new strings in all 10 languages.
    #[test]
    fn themes_and_settings_preview_are_wired_through_every_layer() {
        let page = include_str!("../ui/settings.html");
        let themes_at = page.find("id=\"pane-themes\"").expect("the Themes panel exists");
        let general_at = page.find("id=\"pane-general\"").expect("the General panel exists");
        let themes = &page[themes_at..general_at];
        for id in [
            "seg-theme", "themes-list-view", "theme-list", "theme-editor", "theme-groups",
            "theme-name", "theme-editor-title", "btn-theme-new", "btn-theme-back",
            "btn-theme-save", "btn-theme-cancel", "cap-theme-editor", "cap-theme-contrast",
        ] {
            assert!(themes.contains(&format!("id=\"{id}\"")), "the Themes panel is missing {id}");
        }
        for needle in [
            "const THEME_TOKENS = ['background','border','border_rest','hole','track','ok','warning','critical','text','text_secondary','text_muted','card','card_rule','glass','glass_shine'];",
            "tokens: ['background','border','border_rest']",
            "tokens: ['card','card_rule']",
            "tokens: ['hole','track','ok','warning','critical']",
            "tokens: ['text','text_secondary','text_muted']",
            "tokens: ['glass','glass_shine']",
            "function buildThemeEditor()",
            "function renderThemeList()",
            "function openThemeEditor(",
            "function saveTheme()",
            "function cancelThemeEditor()",
            "function sendPreview(now)",
            "function updateThemeContrast()",
            "function contrastRatio(a, b)",
            "function newCustomTheme()",
            "invoke('duplicate_theme', { id: themesActive })",
            "function duplicateTheme(",
            "let themesBusy = false;",
            "function confirmRename(",
            "function confirmDelete(",
            "call('get_themes'",
            "invoke('select_theme'",
            "invoke('preview_theme'",
            "invoke('cancel_theme_preview')",
            "invoke('save_theme'",
            "invoke('duplicate_theme'",
            "invoke('rename_theme'",
            "invoke('delete_theme'",
            "loadThemes(),",
            "renderThemes();",
            "setDraftToken(tok, v)",
            "setTokenError(tok, tx('Enter a colour like #1a2b3c.'))",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        // The extra translation table stays on one line and covers the new strings in all 10 languages.
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let json = line.trim_start_matches("const I18N_MORE=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the extra translation table is valid JSON");
        let keys = [
            "Back", "Save", "Cancel", "Edit", "Duplicate", "Rename", "Delete",
            "New custom theme", "Name", "Edit theme", "New theme", "Delete this theme?",
            "Custom theme", "Pill", "Card", "Rings", "Text", "Glass", "Background",
            "Border", "Folded border", "Card rule", "Ring hole", "Ring track", "OK",
            "Warning", "Critical", "Secondary text", "Muted text", "Glass shine",
            "Editing the Dark palette.", "Editing the Light palette.",
            "The notch shows your changes as you edit. Save keeps them.",
            "Enter a colour like #1a2b3c.",
            "The resting border has low contrast against the pill.",
            "The text has low contrast against the pill.",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }

        // The notch: Settings preview holds the pill open; the fillet flares are part of the hot area.
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "invoke('get_palette').then(applyPalette)",
            "listen('palette'",
            "listen('settings_preview'",
            "function applySettingsPreview(on)",
            "if(preview){ if(!carried&&!dragging&&!menuOpen){ if(folded) unfold(); else arcOut(); } return; }",
            "return !preview&&(onHover||fullScreen)&&!pointerIn&&!dragging&&!menuOpen;",
            "if(preview) scheduleFold();",
            "if(preview){ scheduleFold(); return; }",
            "listen('settings_preview'",
            "invoke('get_settings_preview').then(on=>{ if(on===true) applySettingsPreview(true); })",
            "function applyFilletCut(v)",
            "function pillFilletRects()",
            "for(const fr of pillFilletRects()) rects.push(hotOf(fr));",
            "function inFillet(x,y,pad){ return pillFilletRects().some(r=>inRect(x,y,r,pad)); }",
            "if(inFillet(x,y,4))return true;",
            "if(!inRect(e.clientX,e.clientY,p,4)&&!inFillet(e.clientX,e.clientY,4))return;",
            "document.addEventListener('mousedown',e=>{",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }

        // Rust: state, commands, the preview lifecycle and themes.json persistence.
        let src = include_str!("main.rs");
        for needle in [
            "theme::get_themes,",
            "theme::get_palette,",
            "theme::select_theme,",
            "theme::preview_theme,",
            "theme::cancel_theme_preview,",
            "theme::save_theme,",
            "theme::duplicate_theme,",
            "theme::rename_theme,",
            "theme::delete_theme,",
            "pub themes: Mutex<theme::ThemeStore>,",
            "pub palette_preview: Mutex<Option<theme::ThemeDraft>>,",
            "set_settings_preview(window.app_handle(), false)",
            "window.label() == \"settings\" && matches!(event, tauri::WindowEvent::Destroyed)",
            "get_settings_preview,",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let settings_window = include_str!("settings_window.rs");
        assert!(
            settings_window.matches("crate::set_settings_preview(app, true);").count() == 2,
            "Settings preview starts when the window is built and when it is shown again"
        );
        let theme_src = include_str!("theme.rs");
        for needle in [
            "pub fn builtin_themes()",
            "pub fn load_from(",
            "pub fn save_to(",
            "pub fn current_palette(",
            "pub fn preview_theme(",
            "pub fn save_theme(",
        ] {
            assert!(theme_src.contains(needle), "theme.rs is missing {needle:?}");
        }
    }

    /// Step 3: `.tokens.json` import and export through the dialog plugin, the theme commands,
    /// the Settings page and the 10 translation tables.
    #[test]
    fn tokens_import_and_export_are_wired_through_every_layer() {
        let manifest = include_str!("../Cargo.toml");
        assert!(manifest.contains("tauri-plugin-dialog = \"2\""), "Cargo.toml must carry the dialog plugin");
        let src = include_str!("main.rs");
        for needle in [
            ".plugin(tauri_plugin_dialog::init())",
            "theme::pick_tokens_file,",
            "theme::import_theme,",
            "theme::export_theme,",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let theme_src = include_str!("theme.rs");
        for needle in [
            "pub const MAX_TOKENS_BYTES:",
            "pub const MAX_TOKENS_MEMBERS:",
            "pub fn parse_tokens_text(",
            "pub fn read_tokens_file(",
            "pub fn build_import(",
            "pub fn tokens_file_json(",
            "pub fn write_export(",
            "pub fn safe_file_stem(",
            "#[tauri::command(async)]\npub fn pick_tokens_file(",
            "#[tauri::command(async)]\npub fn import_theme(",
            "#[tauri::command(async)]\npub fn export_theme(",
        ] {
            assert!(theme_src.contains(needle), "theme.rs is missing {needle:?}");
        }

        let page = include_str!("../ui/settings.html");
        let themes_at = page.find("id=\"pane-themes\"").expect("the Themes panel exists");
        let general_at = page.find("id=\"pane-general\"").expect("the General panel exists");
        let themes = &page[themes_at..general_at];
        for id in [
            "btn-theme-import", "theme-import-backdrop", "theme-import", "theme-import-title",
            "theme-import-name", "btn-import-dark", "btn-import-light", "btn-import-cancel",
            "btn-import-confirm", "cap-import-hint", "cap-import-dark", "cap-import-light",
            "cap-import-notes",
        ] {
            assert!(themes.contains(&format!("id=\"{id}\"")), "the Themes panel is missing {id}");
        }
        for needle in [
            "invoke('pick_tokens_file'",
            "invoke('import_theme'",
            "invoke('export_theme'",
            "function openThemeImport()",
            "function closeThemeImport()",
            "function pickImportFile(mode)",
            "function confirmThemeImport()",
            "function exportTheme(th)",
            "function renderThemeImport()",
            "function importNoteLine(note)",
            "addBtn('Export', 'export')",
            "btn-theme-import').addEventListener('click', openThemeImport)",
            "invoke('pick_tokens_file', { mode, title })",
            "invoke('export_theme', { id: th.id, title })",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let json = line.trim_start_matches("const I18N_MORE=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the extra translation table is valid JSON");
        let keys = [
            "Import",
            "Export",
            "Import theme",
            "Dark palette",
            "Light palette",
            "Choose file…",
            "Mode name: {name}",
            "Choose one or two .tokens.json files. One file is used for both palettes.",
            "{mode}: the alpha value was ignored for {tokens}.",
            "{mode}: unknown tokens were ignored: {tokens}.",
            "{mode}: tokens that are not colours were ignored: {tokens}.",
            "{mode}: missing tokens were filled from Default: {tokens}.",
            "The same file was used for the {mode} palette.",
            "Imported {name}.",
            "Exported {name} to {folder}.",
            "Choose the Dark palette (.tokens.json)",
            "Choose the Light palette (.tokens.json)",
            "Choose an export folder",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                let value = table.get(key).and_then(|v| v.as_str());
                assert!(
                    value.is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
                let text = value.unwrap();
                for slot in ["{mode}", "{tokens}", "{name}", "{folder}"] {
                    if key.contains(slot) {
                        assert!(text.contains(slot), "{lang}: {key:?} lost its {slot} slot");
                    }
                }
            }
        }
    }

    #[test]
    fn a_carry_crosses_onto_whichever_screen_the_pointer_is_over() {
        let main = Screen { name: Some("1".into()), x: 0, y: 0, w: 2560, h: 1600, scale: 1.25, work: (0, 0, 2560, 1552) };
        let old = Screen { name: Some("2".into()), x: 2560, y: 200, w: 1920, h: 1080, scale: 1.0, work: (2560, 200, 1920, 1040) };
        let all = [main.clone(), old.clone()];
        assert_eq!(super::screen_at(&all, 100.0, 100.0).and_then(|s| s.name.clone()), main.name);
        assert_eq!(super::screen_at(&all, 3000.0, 700.0).and_then(|s| s.name.clone()), old.name);
        assert!(super::screen_at(&all, 3000.0, 100.0).is_none(), "above the shorter screen is on neither");
        assert!(super::screen_at(&all, 2560.0, 700.0).is_some(), "the shared border belongs to the right-hand one");
        assert!(super::same_screen(&main, &main.clone()));
        assert!(!super::same_screen(&main, &old));
        assert!(super::same_screen(&Screen { name: None, ..old.clone() }, &old));
    }

    const PILL: [f64; 4] = [405.0, 183.5, 105.0, 323.0];
    const CARD: [f64; 4] = [21.0, 142.5, 369.0, 262.0];
    const WINDOW: Option<(f64, f64)> = Some((510.0, 690.0));

    #[test]
    fn nothing_is_hot_before_the_page_reports() {
        assert!(!cursor_in_hot(&[], 450.0, 300.0, WINDOW));
    }

    #[test]
    fn the_pill_is_hot() {
        assert!(cursor_in_hot(&[PILL], 450.0, 300.0, WINDOW));
    }

    #[test]
    fn the_transparent_area_beside_the_pill_is_not() {
        assert!(!cursor_in_hot(&[PILL], 0.0, 297.0, WINDOW));
        assert!(!cursor_in_hot(&[PILL], 100.0, 400.0, WINDOW));
    }

    #[test]
    fn the_card_is_hot_while_it_is_open() {
        assert!(!cursor_in_hot(&[PILL], 100.0, 250.0, WINDOW));
        assert!(cursor_in_hot(&[PILL, CARD], 100.0, 250.0, WINDOW));
    }

    const FAR_A: [f64; 4] = [0.0, 0.0, 50.0, 50.0];
    const FAR_B: [f64; 4] = [200.0, 0.0, 50.0, 50.0];

    #[test]
    fn a_wide_gap_between_rectangles_stays_click_through() {
        // A click beside an open card must reach the app behind it, not be swallowed by the
        // window's transparent area: only the rectangles themselves (and the tail) are hot.
        assert!(!cursor_in_hot(&[FAR_A, FAR_B], 125.0, 25.0, None));
        assert!(!cursor_in_hot(&[FAR_A], 125.0, 25.0, None));
    }

    #[test]
    fn the_tail_bridges_the_pill_and_the_card() {
        // Top edge: the pill above, the tail clamped up to its bottom, the card below the tail.
        let pill = [300.0, 0.0, 200.0, 80.0];
        let tail = [380.0, 80.0, 40.0, 35.0];
        let card = [330.0, 115.0, 240.0, 150.0];
        for y in [40.0, 85.0, 100.0, 125.0, 180.0] {
            assert!(cursor_in_hot(&[pill, tail, card], 400.0, y, WINDOW), "pill to card at y={y}");
        }
        assert!(
            !cursor_in_hot(&[pill, card], 400.0, 98.0, WINDOW),
            "without the tail the gap between them is not hot"
        );
    }

    #[test]
    fn the_detail_card_setting_is_wired_through_every_layer() {
        let page = include_str!("../ui/settings.html");
        for needle in ["id=\"seg-details\"", "data-v=\"click\"", "data-v=\"hover\"", "detailsOnClick"] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N="))
            .expect("settings.html carries its translation table on one line");
        let json = line.trim_start_matches("const I18N=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the translation table is valid JSON");
        for (lang, table) in &tables {
            for key in ["Detail card", "On click", "On hover"] {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "details_on_click",
            "function clickRing",
            "function pinnedCard",
            "#card.show + #tail",
            "function cellFor",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
    }

    #[test]
    fn start_with_windows_and_automatic_updates_are_wired_through_every_layer() {
        let page = include_str!("../ui/settings.html");
        for needle in [
            "id=\"sw-autostart\"",
            "id=\"cap-autostart\"",
            "id=\"sw-autoupdate\"",
            "id=\"cap-autoupdate\"",
            "id=\"btn-update\"",
            "get_start_with_windows",
            "set_start_with_windows",
            "get_auto_update",
            "set_auto_update",
            "check_for_updates",
            "update_status",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let json = line.trim_start_matches("const I18N_MORE=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the extra translation table is valid JSON");
        let keys = [
            "Updates",
            "Start with Windows",
            "Start PerfNotch automatically when you sign in to Windows.",
            "Automatic updates",
            "Check GitHub Releases for a newer version at startup and every 24 hours, then download, verify and install it. Off stops automatic checks.",
            "Check for updates",
            "Check now",
            "Checking for updates…",
            "PerfNotch is up to date.",
            "Downloading PerfNotch {version}…",
            "Installing PerfNotch {version}… PerfNotch will restart.",
            "Update check failed: {message}",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
        let src = include_str!("main.rs");
        for needle in [
            "get_start_with_windows,",
            "set_start_with_windows,",
            "updater::get_auto_update,",
            "updater::set_auto_update,",
            "updater::get_update_status,",
            "updater::check_for_updates,",
            "autostart::apply(",
            "updater::start(",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
    }

    #[test]
    fn the_detail_card_choice_is_reported_to_the_pages() {
        let on_click = crate::config::Config::default();
        let on_hover = crate::config::Config { details_on_click: false, ..Default::default() };
        assert!(super::ui_flags(&on_click).details_on_click);
        assert!(!super::ui_flags(&on_hover).details_on_click);
    }

    #[test]
    fn the_tabs_are_wired_through_every_layer() {
        // Rust: the main tab comes first and an unknown default falls back to it.
        let tabs = crate::indicators::tabs();
        assert_eq!(tabs.first().map(|t| t.id.as_str()), Some("main"));
        assert!(tabs.iter().any(|t| t.id == "network"));
        let chosen = crate::config::Config { default_tab: "network".into(), ..Default::default() };
        assert_eq!(super::ui_flags(&chosen).default_tab, "network");
        let unknown = crate::config::Config { default_tab: "gone".into(), ..Default::default() };
        assert_eq!(super::ui_flags(&unknown).default_tab, "main", "unknown tabs fall back to the main one");

        // Settings: a default-tab segment filled from the registry, translated in every language.
        let page = include_str!("../ui/settings.html");
        for needle in ["id=\"seg-tab\"", "id=\"cap-tab\"", "get_tabs", "default_tab", "defaultTab"] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N="))
            .expect("settings.html carries its translation table on one line");
        let json = line.trim_start_matches("const I18N=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the translation table is valid JSON");
        // Every tab the registry sends must have its label translated in every language, so a new
        // tab in Rust cannot show up untranslated by accident.
        let mut keys = vec![
            "Default tab".to_string(),
            "Scroll the mouse wheel over the pill to switch tabs. The default tab shows first when PerfNotch starts."
                .to_string(),
        ];
        for tab in &tabs {
            keys.push(format!("tab:{}", tab.label));
        }
        for (lang, table) in &tables {
            for key in &keys {
                assert!(
                    table.get(key.as_str()).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
        // Notch: the wheel cycles the tabs and each tab draws its own indicators.
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "get_tabs",
            "'wheel'",
            "function tabIndicators",
            "function switchToTab",
            "function applyTabs",
            "default_tab",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
    }

    #[test]
    fn the_pad_reaches_slightly_past_the_pill() {
        assert!(cursor_in_hot(&[PILL], PILL[0] - HOT_PAD + 1.0, 300.0, WINDOW));
        assert!(!cursor_in_hot(&[PILL], PILL[0] - HOT_PAD - 1.0, 300.0, WINDOW));
    }

    #[test]
    fn a_cursor_off_the_window_is_never_hot() {
        assert!(!cursor_in_hot(&[PILL], 515.0, 300.0, WINDOW));
        assert!(!cursor_in_hot(&[PILL], 450.0, -5.0, WINDOW));
    }

    #[test]
    fn an_unreadable_window_size_falls_back_to_the_rectangles() {
        assert!(cursor_in_hot(&[PILL], 450.0, 300.0, None));
        assert!(!cursor_in_hot(&[PILL], 100.0, 300.0, None));
    }

    #[test]
    fn adaptive_pill_gating_requires_default_standard_and_full_opacity() {
        use crate::config::{Config, material_or_default};
        let def = Config::default();
        let state = super::adaptive_state(&def);
        assert!(state.available);
        assert!(state.reasons.is_empty());
        // The saved choice does not change availability: off and on are both allowed.
        assert!(super::adaptive_state(&Config { adaptive_pill: true, ..Config::default() }).available);

        // One condition at a time names that reason.
        let amber = Config { theme_id: "amber".into(), ..Config::default() };
        assert_eq!(super::adaptive_state(&amber), super::AdaptiveState { available: false, reasons: vec!["theme"] });
        let glass = Config { material: "glass".into(), ..Config::default() };
        assert_eq!(super::adaptive_state(&glass), super::AdaptiveState { available: false, reasons: vec!["material"] });
        let folded = Config { pill_opacity_folded: 0.99, ..Config::default() };
        assert_eq!(super::adaptive_state(&folded), super::AdaptiveState { available: false, reasons: vec!["opacity"] });
        let unfolded = Config { pill_opacity_unfolded: 0.5, ..Config::default() };
        assert_eq!(super::adaptive_state(&unfolded), super::AdaptiveState { available: false, reasons: vec!["opacity"] });
        assert!(!super::adaptive_state(&Config { pill_opacity_folded: 0.0, ..Config::default() }).available);

        // Several reasons are all named, in a fixed order.
        let all = Config {
            theme_id: "c-1a2b3c4d".into(),
            material: "glass".into(),
            pill_opacity_folded: 0.8,
            pill_opacity_unfolded: 1.0,
            adaptive_pill: true,
            ..Config::default()
        };
        assert_eq!(
            super::adaptive_state(&all),
            super::AdaptiveState { available: false, reasons: vec!["theme", "material", "opacity"] }
        );
        // An unreadable material still counts as Standard; 100 % stays available.
        let odd = Config { material: "wood".into(), ..Config::default() };
        assert_eq!(material_or_default(&odd.material), "standard");
        assert!(super::adaptive_state(&odd).available);
        let back = Config { theme_id: "default".into(), material: "standard".into(), ..Config::default() };
        assert!(super::adaptive_state(&back).available, "the behaviour resumes once the conditions are met");
    }

    /// Step 4: pill opacity, border follow-theme with migration, adaptive-pill gating and Liquid
    /// Glass, wired through Rust, the Settings page, the notch page and the 10 translation tables.
    #[test]
    fn pill_opacity_border_and_glass_are_wired_through_every_layer() {
        let src = include_str!("main.rs");
        for needle in [
            "fn get_pill_opacity(",
            "fn set_pill_opacity(",
            "fn get_material(",
            "fn set_material(",
            "fn get_border_follow_theme(",
            "fn set_border_follow_theme(",
            "fn get_adaptive_available(",
            "pub fn adaptive_state(",
            "pub(crate) fn sync_adaptive(",
            "get_pill_opacity,",
            "set_pill_opacity,",
            "get_material,",
            "set_material,",
            "get_border_follow_theme,",
            "set_border_follow_theme,",
            "get_adaptive_available,",
            "app.emit(\"pill_opacity\"",
            "app.emit(\"material\"",
            "app.emit(\"border_follow_theme\"",
            "app.emit(\"adaptive_available\"",
            "sync_adaptive(&handle);",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let cfg_src = include_str!("config.rs");
        for needle in [
            "pub pill_opacity_folded: f64,",
            "pub pill_opacity_unfolded: f64,",
            "pub material: String,",
            "pub border_follow_theme: bool,",
            "pub fn clamp_pill_opacity(",
            "pub fn material_or_default(",
            "fn migrate_border_follow_theme(",
        ] {
            assert!(cfg_src.contains(needle), "config.rs is missing {needle:?}");
        }
        let backdrop_src = include_str!("backdrop.rs");
        assert!(backdrop_src.contains("crate::adaptive_state(&c).available"), "backdrop.rs must apply the adaptive gate");
        assert!(include_str!("theme.rs").contains("crate::sync_adaptive(app);"), "theme commands must resync the adaptive gate");

        // Settings: controls, commands and opaque floating surfaces.
        let page = include_str!("../ui/settings.html");
        let notch_at = page.find("id=\"pane-notch\"").expect("the Notch panel exists");
        let position_at = page.find("id=\"pane-position\"").expect("the Position panel exists");
        let notch = &page[notch_at..position_at];
        for id in [
            "range-opacity-folded", "range-opacity-unfolded", "val-opacity-folded",
            "val-opacity-unfolded", "cap-pill-opacity", "seg-material", "cap-material",
            "sw-border-custom", "row-border-opacity", "row-border-color",
        ] {
            assert!(notch.contains(&format!("id=\"{id}\"")), "the Notch, Material, Animations and Border tabs are missing {id}");
        }
        for needle in [
            "invoke('set_pill_opacity'",
            "call('get_pill_opacity'",
            "invoke('set_material'",
            "call('get_material'",
            "invoke('set_border_follow_theme'",
            "call('get_border_follow_theme'",
            "call('get_adaptive_available'",
            "function renderPillOpacity()",
            "function renderMaterial()",
            "function renderAdaptive()",
            "function adaptiveCaption()",
            "function applyAdaptiveState(",
            "listen('adaptive_available'",
            "if(adaptiveState.available) adaptivePill.toggle()",
            "const custom = !borderFollowTheme;",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        // The theme import dialog and the toast sit on an opaque surface, never Mica or a tint.
        let modal_rule = page
            .split(".modal{")
            .nth(1)
            .and_then(|s| s.split('}').next())
            .expect("settings.html styles its dialog");
        assert!(modal_rule.contains("background:var(--dialog)"), "the dialog must be opaque: {modal_rule}");
        assert!(!modal_rule.contains("var(--pane)"), "the dialog must not use the translucent pane tint");
        let dialog_defs: Vec<&str> = page
            .lines()
            .filter(|l| l.contains("--dialog:#"))
            .collect();
        assert_eq!(dialog_defs.len(), 2, "one opaque dialog colour for dark and light");
        for line in dialog_defs {
            let hex = line.split("--dialog:#").nth(1).unwrap().trim_end_matches(';').trim();
            assert!(hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()), "--dialog must be opaque #rrggbb, got {hex:?}");
        }
        assert!(page.contains("#toast{margin-left:auto;min-width:0;max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;background:var(--dialog)"), "the toast must be opaque and sit in the header, clear of the card's controls");

        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let json = line.trim_start_matches("const I18N_MORE=").trim_end_matches(';');
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(json).expect("the extra translation table is valid JSON");
        let keys = [
            "Folded pill opacity",
            "Unfolded pill opacity",
            "The folded value applies while the notch rests as a small pill. The unfolded value applies to the open notch and its card. Text, rings, icons and the border stay crisp.",
            "Below 50 %, the pill can become hard to read.",
            "Material",
            "Standard",
            "Frosted Glass",
            "Standard draws the theme's solid surfaces. Frosted Glass draws translucent glass with a sheen and soft shadows.",
            "Custom border",
            "The border follows the theme. Turn on Custom border to choose a colour and opacity.",
            "Adaptive pill is paused: it needs the Default theme.",
            "Adaptive pill is paused: it needs the Standard material.",
            "Adaptive pill is paused: it needs both pill opacities at 100%.",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }

        // Notch: the three appliers, the gated surface fills and the static glass material.
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "function applyOpacity()",
            "function applyMaterial()",
            "function applyBorderStyling()",
            "function applyPillOpacity(v)",
            "function applyMaterialName(v)",
            "function applyBorderFollowTheme(on)",
            "if(borderFollowTheme){",
            "root.removeProperty('--edge');",
            "root.removeProperty('--rest-edge');",
            "invoke('get_pill_opacity').then(applyPillOpacity)",
            "listen('pill_opacity'",
            "invoke('get_material').then(applyMaterialName)",
            "listen('material'",
            "invoke('get_border_follow_theme').then(on=>applyBorderFollowTheme(on===true))",
            "listen('border_follow_theme'",
            "background:var(--surf)",
            "background:var(--card-fill)",
            "#pillContour path#pillContourSheen",
            "#pillContour path#pillContourHi",
            "#pillContourClip",
            "body.glass #pill{",
            "body.glass #card{",
            "body.glass #tail{",
            "--surf-open",
            "--surf-folded",
            "--card-fill",
            "document.body.classList.toggle('glass',material==='glass')",
            "#notice{",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
        assert!(!notch.contains("backdrop-filter"), "Frosted Glass must not use backdrop-filter (8.5)");
        // The fills are computed (rgba), never an opacity on the whole pill: text stays crisp.
        assert!(notch.contains("root.setProperty('--surf-open',hexToRgba("), "surface fills must be computed rgba colours");
        // The pill opacity setting fades surfaces, never the whole pill (text stays crisp). The only
        // whole-pill opacity is the 8.7 open_close Fade motion, which fades the pill as it folds.
        let without_fade = notch.replace("body[data-open-style=\"fade\"].folded #pill{opacity:0}", "");
        assert!(!without_fade.contains("#pill{opacity"), "opacity applies to surfaces, not to the whole pill");
        // Only the pill, fillets, folded pill, card and tail use the computed fills; the orb and the
        // grip keep their opaque --background token, and adaptive keeps its own opaque override.
        for (idx, line) in notch.lines().enumerate() {
            if line.contains("background:var(--background)") && !line.contains("data-behind") && !line.contains(".h-disc{") {
                panic!("line {} still fills a surface with the opaque token: {line}", idx + 1);
            }
        }
        assert!(notch.contains(".h-disc{width:46.6px;height:46.6px;margin:-23.3px 0 0 -23.3px;border-radius:50%;background:var(--background);"), "the orb disc keeps its token fill");
        assert!(notch.contains(".h-fill{stroke:var(--background)}"), "the orb arc keeps its token fill");
        assert!(notch.contains("#pillContourClip"), "the glass highlight is clipped to the contour shape");
        assert!(notch.contains("contourHi.setAttribute('clip-path','url(#pillContourClip)')"), "the glass highlight uses the contour clip");
        assert!(notch.contains("var(--background)"), "the orb, grip and adaptive pill keep --background");
    }

    /// Real Frosted Glass (8.5): the Windows compositor blurs the desktop behind the pill, its
    /// fillets, the card and the tail, clipped to their exact shapes; the page measures and sends
    /// them, including every frame of the fold; the CSS layers sit on top.
    #[test]
    fn liquid_glass_blurs_the_desktop_behind_the_notch_shapes() {
        let glass = include_str!("glass.rs");
        for needle in [
            "CreateDesktopWindowTarget",
            "CreateHostBackdropBrush",
            "DWMWA_USE_HOSTBACKDROPBRUSH",
            "IGeometrySource2DInterop",
            "CreateGeometricClipWithGeometry",
            "fn notch_commands(",
            "fn tail_commands(",
            "pub fn attach(",
            "pub fn set_scene(",
            "glass: host backdrop attached",
            "glass: host backdrop unavailable",
        ] {
            assert!(glass.contains(needle), "glass.rs is missing {needle:?}");
        }
        let src = include_str!("main.rs");
        for needle in ["mod glass;", "glass::attach(&w);", "fn set_glass_scene(", "set_glass_scene,"] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "invoke('set_glass_scene',{scene})",
            "function glassScene()",
            "function glassClipRect(",
            "function glassFoldTo(",
            "function updateGlassScene()",
            "glassFoldTo(f);",
            "clearGlassScene();",
            "body.glass #rest{",
            "body.glass #pillContour",
            "--glass-shine-rgb",
            "calc(.30 * var(--glass-k))",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
        assert!(!notch.contains("backdrop-filter"), "the desktop blur is native, never backdrop-filter (8.5)");
        // The contour drop shadow follows the contour shape, not the HTML box of the pill.
        assert!(notch.contains("rgba(var(--glass-shine-rgb),calc(.55 * var(--glass-k)))"), "glass rim uses the shine colour at the active opacity");
    }

    /// The 0.2.0 follow-ups are wired through every layer: pill width/height, the cursor glint
    /// switch, the corner ratio, faded outlines and the Settings glass and theme.
    #[test]
    fn pill_size_cursor_glint_and_corner_along_are_wired_through_every_layer() {
        let src = include_str!("main.rs");
        for needle in [
            "get_pill_size,",
            "set_pill_size,",
            "get_glass_glint,",
            "set_glass_glint,",
            "get_notch_along,",
            "set_notch_along,",
            "const HOT_PAD: f64 = 3.0;",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let cfg = include_str!("config.rs");
        for needle in ["pub pill_width: f64,", "pub pill_height: f64,", "pub glass_glint: bool,"] {
            assert!(cfg.contains(needle), "config.rs is missing {needle:?}");
        }
        let notch = include_str!("../ui/notch.html");
        for needle in [
            "function updateEdgeVars()",
            "root.setProperty('--edge-open'",
            "root.setProperty('--edge-folded'",
            "function applyGlassGlint(on)",
            "function applyPillSize(v)",
            "const WAKE_BAND=10;",
            "invoke('get_pill_size').then(applyPillSize)",
            "listen('glass_glint'",
            "(glassFold.p>0.5?fo:uo)<=0.001",
            "rs:rsU",
            "rs:rsF",
            "calc(.40 * var(--glass-k))",
            // At the far corner the orb and the move dots move to the near end of the pill
            "const HANDLE_ENDS=",
            "const reach=R+(GRIP_REACH+GRIP_HOT)*z;",
            "orb.style.setProperty('--arc',frame.arc+'deg')",
            "near:handleFlip,dot:GRIP_DOT",
            "function pocket(){ return handlePocket; }",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
        // The handle ends table: every edge's far end (second corner) and near end (at the far
        // corner) with its resting arc quarter, dot direction and goo pocket. arc + 45° is the
        // pocket's middle; away runs along the screen edge past the handle end; pocket's two signs
        // point to the screen edge and back towards the pill's centre (the page scales them by
        // 1/√2). The page reads this same line.
        let line = notch
            .lines()
            .find(|l| l.starts_with("const HANDLE_ENDS="))
            .expect("notch.html carries the handle-end table on one line");
        let table: serde_json::Value = serde_json::from_str(
            line.trim_start_matches("const HANDLE_ENDS=").trim().trim_end_matches(';'),
        )
        .expect("the handle-end table is valid JSON");
        let want = serde_json::json!({
            "top": {"far": {"arc": 180, "away": [1, 0], "pocket": [-1, -1]}, "near": {"arc": 270, "away": [-1, 0], "pocket": [1, -1]}},
            "bottom": {"far": {"arc": 90, "away": [1, 0], "pocket": [-1, 1]}, "near": {"arc": 0, "away": [-1, 0], "pocket": [1, 1]}},
            "left": {"far": {"arc": 180, "away": [0, 1], "pocket": [-1, -1]}, "near": {"arc": 90, "away": [0, -1], "pocket": [-1, 1]}},
            "right": {"far": {"arc": 270, "away": [0, 1], "pocket": [1, -1]}, "near": {"arc": 0, "away": [0, -1], "pocket": [1, 1]}},
        });
        assert_eq!(table, want, "every edge's two ends: arc quarter, dot direction and goo pocket");
        let s = std::f64::consts::FRAC_1_SQRT_2;
        for (edge, ends) in want.as_object().unwrap() {
            // The way of the screen edge out of the pill, and the way along it towards the 2nd corner
            let (out, along): ([f64; 2], [f64; 2]) = match edge.as_str() {
                "top" => ([0.0, -1.0], [1.0, 0.0]),
                "bottom" => ([0.0, 1.0], [1.0, 0.0]),
                "left" => ([-1.0, 0.0], [0.0, 1.0]),
                _ => ([1.0, 0.0], [0.0, 1.0]),
            };
            for (end, f) in ends.as_object().unwrap() {
                let num = |v: &serde_json::Value| v.as_f64().unwrap();
                let arc = num(&f["arc"]);
                let (ax, ay) = (num(&f["away"][0]), num(&f["away"][1]));
                let (px, py) = (num(&f["pocket"][0]), num(&f["pocket"][1]));
                let dir = if end == "far" { 1.0 } else { -1.0 };
                assert_eq!((ax, ay), (along[0] * dir, along[1] * dir), "{edge}/{end}: the dots run past the handle end");
                assert!((px - (out[0] - ax)).abs() < 1e-9 && (py - (out[1] - ay)).abs() < 1e-9, "{edge}/{end}: the pocket faces the edge and the pill");
                let mid = (arc + 45.0).to_radians();
                assert!((mid.cos() - px * s).abs() < 1e-9 && (mid.sin() - py * s).abs() < 1e-9, "{edge}/{end}: the arc faces the pocket");
            }
        }
        let carry = include_str!("../ui/carry.html");
        for needle in ["rs: o.rs || 1", "const ck = k * rs;", "scale(${ck})", "invoke('get_palette').then(applyCarryTokens)", "(h.near ? -1 : 1)"] {
            assert!(carry.contains(needle), "carry.html is missing {needle:?}");
        }
        let settings = include_str!("../ui/settings.html");
        for needle in [
            "id=\"range-pill-width\"",
            "id=\"range-pill-height\"",
            "id=\"sw-glass-glint\"",
            "id=\"range-along\"",
            "invoke('set_pill_size'",
            "invoke('set_notch_along'",
            "remote('get_glass_glint', 'set_glass_glint'",
            "applySettingsPalette(tokens)",
            "listen('palette'",
            "document.body.classList.toggle('glass', settingsMaterial === 'glass')",
            "invoke('set_glass_scene', { scene })",
        ] {
            assert!(settings.contains(needle), "settings.html is missing {needle:?}");
        }
        // Every new user-visible string exists in all ten languages.
        let line = settings
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line.trim_start_matches("const I18N_MORE=").trim_end_matches(';'))
                .expect("the extra translation table is valid JSON");
        let keys = [
            "Pill width",
            "Pill height",
            "Pill width and height resize the pill on screen. The click area follows the pill closely.",
            "Cursor glint",
            "A soft highlight follows the pointer over the glass. Off keeps the glass still.",
            "Along the edge",
            "0 % puts the pill in the first corner, 100 % in the other; 50 % centres it.",
            "The folded value applies while the notch rests as a small pill. The unfolded value applies to the open notch and its card. Text and rings stay crisp; the pill, its card and their outlines fade together.",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
    }

    /// The polish pass: the Settings window is a rounded card with a shadow margin and no browser
    /// chrome, cursor glints stay round, and Pill width/height size the folded pill too.
    #[test]
    fn settings_chrome_round_glint_and_folded_pill_size_are_wired_through_every_layer() {
        let sw = include_str!("settings_window.rs");
        for needle in [
            "pub(crate) const SHADOW_PAD: f64 = 14.0;",
            ".shadow(false)",
            ".devtools(false)",
            "fn harden(",
            "settings.SetAreDefaultContextMenusEnabled(false)?;",
            "settings.SetAreDevToolsEnabled(false)?;",
            "settings.SetIsStatusBarEnabled(false)?;",
            "settings.SetIsZoomControlEnabled(false)?;",
            "settings3.SetAreBrowserAcceleratorKeysEnabled(false)?;",
            // One owner for the shadow margin: the page's --win-gap comes from SHADOW_PAD.
            "fn gap_script() -> String {",
            "d.style.setProperty('--win-gap','{}px');",
            ".initialization_script(gap_script())",
        ] {
            assert!(sw.contains(needle), "settings_window.rs is missing {needle:?}");
        }
        // Both the build and the page's ready report harden the WebView (8.6).
        let ready = sw.split("pub fn settings_ready").nth(1).expect("settings_ready exists");
        assert!(ready.contains("harden(&w);"), "settings_ready hardens the webview before showing it");
        // open_now builds the window and hardens it before the page can show anything.
        let open = sw
            .split("fn open_now(app: &AppHandle)")
            .nth(1)
            .and_then(|s| s.split("fn settings_size").next())
            .expect("open_now exists");
        assert!(open.contains("harden(&w);"), "open_now hardens the webview when it builds the window");

        let page = include_str!("../ui/settings.html");
        for needle in [
            "--win-gap:14px;--win-r:12px",
            "#app{position:absolute;inset:var(--win-gap);display:flex;border-radius:var(--win-r);overflow:hidden;background:var(--pane);box-shadow:",
            "body.glass #app{",
            "radial-gradient(circle 220px at var(--gx,12%) var(--gy,8%),rgba(var(--glass-shine-rgb),calc(.15 * var(--glass-k,1) * var(--glint,0)))",
            "--card-shadow:0 0 0 1px rgba(0,0,0,.28),0 4px 10px rgba(0,0,0,.42)}",
            "box-shadow:var(--card-shadow),inset 0 0 0 1px rgba(var(--glass-shine-rgb)",
            "#body::-webkit-scrollbar,#side::-webkit-scrollbar,.modal::-webkit-scrollbar{width:10px;height:10px}",
            "#body::-webkit-scrollbar-button,#side::-webkit-scrollbar-button,.modal::-webkit-scrollbar-button{display:none;width:0;height:0}",
            ".modal-backdrop{position:absolute;inset:0;",
            "#toast{margin-left:auto;min-width:0;max-width:100%;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;background:var(--dialog)",
            "document.addEventListener('contextmenu', e => e.preventDefault());",
            "document.addEventListener('keydown', e => {",
            "const g = Math.round((parseFloat(cs.getPropertyValue('--win-gap')) || 14) * dpr);",
            "const r = Math.round((parseFloat(cs.getPropertyValue('--win-r')) || 12) * dpr);",
            "shapes: [{ kind: 'round', x: g, y: g, w: Math.max(0, W - 2 * g), h: Math.max(0, H - 2 * g), r }]",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        // The standard `scrollbar-width` rule would make Chromium ignore the slim webkit scrollbar.
        assert!(!page.contains("scrollbar-width:thin"), "the native scrollbar rule would override the slim one");
        assert!(!page.contains("radial-gradient(46% 42% at var(--gx"), "the Settings glint must stay round");

        let notch = include_str!("../ui/notch.html");
        for needle in [
            "--fold-len:calc(79px * var(--pill-w));--fold-thick:calc(10px * var(--pill-h));--fold-rad:calc(var(--fold-thick) * .6)",
            "body[data-edge=\"left\"],body[data-edge=\"right\"]{--fold-len:calc(79px * var(--pill-h));--fold-thick:calc(10px * var(--pill-w))}",
            "--clip-rest:inset(calc(50% - var(--fold-len) / 2) 0 calc(50% - var(--fold-len) / 2) calc(100% - var(--fold-thick)) round var(--fold-rad) 0 0 var(--fold-rad));",
            "body[data-edge=\"left\"] #pill{--clip-rest:inset(calc(50% - var(--fold-len) / 2) calc(100% - var(--fold-thick)) calc(50% - var(--fold-len) / 2) 0 round 0 var(--fold-rad) var(--fold-rad) 0)}",
            "body[data-edge=\"top\"] #pill{--clip-rest:inset(0 calc(50% - var(--fold-len) / 2) calc(100% - var(--fold-thick)) calc(50% - var(--fold-len) / 2) round 0 0 var(--fold-rad) var(--fold-rad))}",
            "body[data-edge=\"bottom\"] #pill{--clip-rest:inset(calc(100% - var(--fold-thick)) calc(50% - var(--fold-len) / 2) 0 calc(50% - var(--fold-len) / 2) round var(--fold-rad) var(--fold-rad) 0 0)}",
            "width:var(--fold-thick);height:var(--fold-len);border-right:none;border-radius:var(--fold-rad) 0 0 var(--fold-rad);",
            "width:var(--fold-len);height:var(--fold-thick);border:var(--edge-w) solid var(--rest-edge)}",
            "radial-gradient(circle calc(var(--pill-thick) * .85) at var(--gx,12%) var(--gy,8%)",
            "radial-gradient(circle 64px at var(--gx,14%) var(--gy,6%)",
            "const rw=rr&&rr.width?rr.width/z:10, rh=rr&&rr.height?rr.height/z:79;",
            // The folded hot area, probe strip and blur clip all measure the resting pill itself,
            // so Pill width and height size them with the folded outline.
            "const r=document.getElementById('rest').getBoundingClientRect(), k=window.devicePixelRatio||1;",
            "const restEl=document.getElementById('rest'), rr=restEl?restEl.getBoundingClientRect():null;",
            "rest=[H0/2-rh/2,notchEdge==='left'?W0-rw:0,H0/2-rh/2,notchEdge==='left'?0:W0-rw];",
            "rest=[notchEdge==='top'?0:H0-rh,W0/2-rw/2,notchEdge==='top'?H0-rh:0,W0/2-rw/2];",
            // The Vector SVG glint is the same circle as the CSS pill glint (8.5).
            "contourGeo={ox:r.left-(vertical?0:F),oy:r.top-(vertical?F:0),W,H,F,r:(vertical?r.width:r.height)*0.85};",
            "<stop id=\"pillGlintB\" offset=\"0.7\" stop-color=\"#ffffff\" stop-opacity=\"0\"/>",
            "const op=String(Math.round(0.46*sv*uo*1000)/1000);",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
        // Both glint render paths use the same radius and strength.
        assert!(!notch.contains("(vertical?r.width:r.height)*0.82"), "the Vector SVG glint must match the CSS glint radius");
        assert!(!notch.contains("Math.round(0.32*sv*uo*1000)/1000"), "the Vector SVG glint must match the CSS glint strength");
        // No percentage-sized highlight is left on a glass surface: percentages drew ellipses.
        assert!(!notch.contains("radial-gradient(44% 40% at var(--gx"), "the pill glint must stay round");
        assert!(!notch.contains("radial-gradient(38% 32% at var(--gx"), "the card glint must stay round");
    }

    #[test]
    fn a_folded_page_gets_no_emit_until_it_opens_again() {
        assert!(!folded(), "the app starts unfolded");
        let probe = Some([0.0, 0.0, 12.0, 79.0]);
        assert!(!record_hot(vec![], false, true, probe), "the first fold is not an opening");
        assert!(folded());
        assert!(record_hot(vec![], false, true, probe), "still folded");
        assert!(record_hot(vec![], false, false, None), "opening is the transition that needs a push");
        assert!(!folded());
        assert!(!record_hot(vec![], false, false, None), "already open");
    }

    /// 8.7: animations are wired through Rust, Settings, the notch page and all 10 languages.
    #[test]
    fn animations_are_configurable_globally_and_per_event() {
        let src = include_str!("main.rs");
        for needle in [
            "get_animations,",
            "set_animations,",
            "reset_animations,",
            "fn get_animations(",
            "fn set_animations(",
            "fn reset_animations(",
            "app.emit(\"animations\"",
            "pub struct AnimSettings {",
        ] {
            assert!(src.contains(needle), "main.rs is missing {needle:?}");
        }
        let cfg = include_str!("config.rs");
        for needle in [
            "pub animations: bool,",
            "pub anim_style: String,",
            "pub anim_duration: f64,",
            "pub anim_intensity: f64,",
            "pub anim_events: BTreeMap<String, AnimEvent>,",
            "pub fn clamp_anim_duration(",
            "pub fn clamp_anim_intensity(",
            "pub fn anim_style_or_default(",
            "pub fn normalize_anim_events(",
            "fn deserialize_anim_events<",
            "pub const ANIM_EVENTS: [&str; 5] = [\"open_close\", \"card\", \"tabs\", \"rings\", \"alert\"];",
        ] {
            assert!(cfg.contains(needle), "config.rs is missing {needle:?}");
        }

        let page = include_str!("../ui/settings.html");
        for id in [
            "sw-animations", "cap-animations", "cap-anim-reduced", "seg-anim-style",
            "range-anim-duration", "val-anim-duration", "range-anim-intensity", "val-anim-intensity",
            "cap-anim-style", "cap-anim-intensity", "btn-anim-reset", "cap-anim-events",
            "sw-anim-open_close", "anim-controls-open_close", "seg-anim-open_close",
            "sw-anim-card", "anim-controls-card", "sw-anim-tabs", "anim-controls-tabs",
            "sw-anim-rings", "anim-controls-rings", "sw-anim-alert", "anim-controls-alert",
        ] {
            assert!(page.contains(&format!("id=\"{id}\"")), "settings.html is missing {id}");
        }
        for needle in [
            "invoke('set_animations', { settings: animPayload() })",
            "invoke('reset_animations')",
            "call('get_animations'",
            "listen('animations'",
            "function renderAnimations()",
            "function readAnimState(v)",
            "prefers-reduced-motion: reduce",
            "systemReduced",
            "const ANIM_EVENTS = [",
            "ANIM_REDUCED_WHY",
            "id=\"anim-controls-rings\" hidden>",
        ] {
            assert!(page.contains(needle), "settings.html is missing {needle:?}");
        }
        // Rings has a Custom switch and duration only; the style and intensity controls are omitted.
        let rings_start = page.find("data-anim-event=\"rings\"").expect("the rings event block exists");
        let rings_tail = &page[rings_start..];
        let rings_end = rings_start + rings_tail.find("data-anim-event=\"alert\"").expect("the alert block follows rings");
        let rings = &page[rings_start..rings_end];
        assert!(rings.contains("id=\"sw-anim-rings\""), "rings has its Custom switch");
        assert!(rings.contains("id=\"range-anim-rings-duration\""), "rings has its duration slider");
        assert!(!rings.contains("seg-anim-rings"), "rings hides the style control");
        assert!(!rings.contains("range-anim-rings-intensity"), "rings hides the intensity control");

        // All animation strings exist in all 10 language maps.
        let line = page
            .lines()
            .find(|l| l.starts_with("const I18N_MORE="))
            .expect("settings.html carries its extra translation table on one line");
        let tables: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(line.trim_start_matches("const I18N_MORE=").trim_end_matches(';'))
                .expect("the extra translation table is valid JSON");
        let base_line = page
            .lines()
            .find(|l| l.starts_with("const I18N="))
            .expect("settings.html carries its base translation table on one line");
        let base: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(base_line.trim_start_matches("const I18N=").trim_end_matches(';'))
                .expect("the base translation table is valid JSON");
        let keys = [
            "Animations", "Style", "Duration", "Intensity", "Reset animations", "Fade", "Slide",
            "Bubble", "Soft", "Custom", "Per-event overrides", "Tab switch", "Ring values",
            "Threshold alert",
            "Sets the style, duration and intensity for every event. Off makes every change instant.",
            "Windows has Reduce animations turned on, so all animations are off. Your choices are kept and apply again when Windows turns it back on.",
            "Fade changes opacity. Slide moves the element into place. Bubble adds a soft bounce. Soft fades and slides together.",
            "Sets how far Slide moves and how much Bubble bounces.",
            "Off follows the global values. On lets this event use its own style, duration and intensity; Ring values only use the duration.",
        ];
        for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
            let table = tables.get(lang).unwrap_or_else(|| panic!("{lang} has no extra translations"));
            for key in keys {
                assert!(
                    table.get(key).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty()),
                    "{lang} is missing the translation of {key:?}"
                );
            }
        }
        // Every static data-i18n key of the animations section exists in all 10 languages.
        let notch_at = page.find("id=\"pane-notch\"").unwrap();
        let position_at = page.find("id=\"pane-position\"").unwrap();
        let appearance_panes = &page[notch_at..position_at];
        let anim_at = appearance_panes.find("data-i18n=\"Animations\"").unwrap();
        let border_at = appearance_panes[anim_at..].find("data-i18n=\"Border\"").unwrap() + anim_at;
        let mut rest = &appearance_panes[anim_at..border_at];
        while let Some(pos) = rest.find("data-i18n=\"") {
            rest = &rest[pos + 11..];
            let end = rest.find('"').unwrap();
            let key = &rest[..end];
            for lang in ["en", "fr", "pt-BR", "es", "zh", "zh-Hant", "ja", "ko", "ru", "uk"] {
                let in_more = tables.get(lang).and_then(|t| t.get(key)).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty());
                let in_base = base.get(lang).and_then(|t| t.get(key)).and_then(|v| v.as_str()).is_some_and(|v| !v.is_empty());
                assert!(in_more || in_base, "{lang} is missing the translation of static key {key:?}");
            }
        }

        let notch = include_str!("../ui/notch.html");
        for needle in [
            "let motion={enabled:true,style:'soft',duration:300,intensity:0.55,events:{}};",
            "function sanitizeMotion(v)",
            "function motionOn(){ return motion.enabled && !systemReduced; }",
            "function eventMotion(event)",
            "function applyMotion(v)",
            "function edgeVector()",
            "function stopTransientMotions()",
            "function glassFoldTo(f)",
            "function animateTabIn()",
            "function animateTabResize(before)",
            "function stopTabResize(snap)",
            "id=\"cells\"",
            "function renderRing()",
            "function ringTick(now)",
            "function stopRingAnimations(snap)",
            "function pulseRing(id)",
            "function cardOpen(){ return card.classList.contains('show')&&!cardClosing; }",
            "function showCard()",
            "function hideCard(immediate)",
            "const CARD_EXIT_FACTOR=0.6;",
            "listen('animations',e=>applyMotion(e.payload))",
            "invoke('get_animations').then(applyMotion)",
            "prefers-reduced-motion: reduce",
            "body.motion-off",
            "--m-open-dur",
            "--m-open-dist",
            "--m-open-overshoot",
            "--m-open-stagger",
            "data-open-style",
            "body[data-open-style=\"slide\"] .cell",
            r#"cubic-bezier(.34,${(1+0.73*tm.intensity).toFixed(3)},.64,1)"#,
            r#"cubic-bezier(.34,${(1+1.02*cm.intensity).toFixed(3)},.64,1)"#,
            r#"@keyframes mOpenBubble{0%{scale:.84}60%{scale:calc(1 + var(--m-open-overshoot,.044))}100%{scale:1}}"#,
            "ringAnims",
            "ringStates",
            "SEVERITY_RANK",
            "const still=()=>!motionOn();",
            "if(!motionOn()) return;",
            "body[data-open-style=\"fade\"].folded #pill{opacity:0}",
            "body[data-open-style=\"bubble\"].folded #rest{animation:mOpenBubble",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
        // Ring interpolation is gated to the visible tab and the open notch; alerts only on increase.
        for needle in [
            "if(prev&&!missing&&rm.on&&rm.duration>0&&!folded){",
            "if(prev&&prev.severity&&(SEVERITY_RANK[s.severity]||0)>(SEVERITY_RANK[prev.severity]||0)) pulseRing(s.id);",
            "stopRingAnimations(true); stopTransientMotions();",
            "if(active) runRing();",
        ] {
            assert!(notch.contains(needle), "notch.html is missing {needle:?}");
        }
    }

    #[test]
    fn notch_glide_follows_animations_and_open_close_duration() {
        let mut cfg = crate::config::Config::default();
        assert_eq!(glide_duration_for(&cfg), Some(300.0));
        cfg.anim_duration = 450.0;
        assert_eq!(glide_duration_for(&cfg), Some(450.0));
        cfg.anim_events.insert(
            "open_close".into(),
            crate::config::AnimEvent { style: None, duration: Some(520.0), intensity: None },
        );
        assert_eq!(glide_duration_for(&cfg), Some(520.0));
        cfg.animations = false;
        assert_eq!(glide_duration_for(&cfg), None);
    }
}
