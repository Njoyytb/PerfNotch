#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod backdrop;
mod carry;
mod config;
mod fullscreen;
mod i18n;
mod indicators;
mod notchmenu;
mod settings_window;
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
/// Build tag written to run.log at startup.
pub const BUILD: &str = "perfnotch-1";

pub struct AppState {
    pub cfg: Mutex<config::Config>,
    pub registry: Mutex<indicators::Registry>,
    pub snapshot: Mutex<Vec<indicators::IndicatorSnapshot>>,
}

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

/// The window's top-left corner for an edge, a position ratio along it and a measured window size.
/// `ratio` is the centre of the notch along the edge, so 0.5 is the middle whatever the size.
fn edge_origin(s: &Screen, edge: &str, ww: i32, wh: i32, ratio: f64) -> (i32, i32) {
    let (ax, ay, aw, ah) = s.area();
    let along = |span: i32, len: i32| -> i32 {
        let v = (span as f64 * ratio - len as f64 / 2.0).round() as i32;
        v.clamp(0, (span - len).max(0))
    };
    match edge {
        "left" => (ax, ay + along(ah, wh)),
        "top" => (ax + along(aw, ww), ay),
        "bottom" => (ax + along(aw, ww), ay + ah - wh),
        _ => (ax + aw - ww, ay + along(ah, wh)),
    }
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

/// `edge_origin` run backwards along one axis.
fn along_at(pos: i32, len: i32, start: i32, span: i32) -> f64 {
    (((pos - start) as f64 + len as f64 / 2.0) / span.max(1) as f64).clamp(0.0, 1.0)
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
        let (x, y) = edge_origin(&mon, &edge, ww, wh, ratio);
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        let mut placed = (x, y, ww, wh);
        if w.outer_size().map(|s| s.width != target.width).unwrap_or(false) {
            let _ = w.set_size(target);
            let (x, y) = edge_origin(&mon, &edge, target.width as i32, target.height as i32, ratio);
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
            placed = (x, y, target.width as i32, target.height as i32);
        }
        let _ = w.emit("notch_edge", &edge);
        let css = (ms * size).max(0.01);
        let insets = work_insets(&mon, placed.0, placed.1, placed.2, placed.3).map(|v| v as f64 / css);
        *NOTCH_INSETS.lock().unwrap() = insets;
        let _ = w.emit("notch_insets", insets);
        applog(&format!(
            "notch placed build={BUILD}: edge={edge} pos=({x},{y}) size=({ww}x{wh}) inner={:?} win_scale={scale} mon_scale={ms} notch_size={size} monitor={:?}=({},{} {}x{}) work={:?} card_insets_css={insets:?}",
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
/// The fold's own 360 ms, on its curve (notch.html).
const GLIDE_MS: f64 = 360.0;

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

/// `place_notch`, but moved there over the fold's 360 ms instead of in one step.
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
    let (edge, ratio) = {
        let st = app.state::<AppState>();
        let c = lock_or_recover(&st.cfg);
        let edge = config::edge_or_default(&c.notch_edge);
        let ratio = c.along(&edge);
        (edge, ratio)
    };
    let to = edge_origin(&mon, &edge, size.width as i32, size.height as i32, ratio);
    if to == (from.x, from.y) {
        place_notch(app);
        return;
    }
    let start = std::time::Instant::now();
    loop {
        let t = (start.elapsed().as_secs_f64() * 1000.0 / GLIDE_MS).min(1.0);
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

/// Puts the notch back on its edge when the work area moves under it, and follows theme changes.
fn start_work_area_watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut last = attached_screen(&app).map(|s| s.work);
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
            if now == last {
                continue;
            }
            applog(&format!("work area changed: {last:?} -> {now:?}"));
            last = now;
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
    let was_folded = record_hot(rects, expanded, folded, probe);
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

/// Slack around every hot rectangle.
const HOT_PAD: f64 = 10.0;

/// Is the cursor on something the window is there for?
fn cursor_in_hot(rects: &[[f64; 4]], lx: f64, ly: f64, window: Option<(f64, f64)>) -> bool {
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
        lx >= r[0] - HOT_PAD
            && ly >= r[1] - HOT_PAD
            && lx < r[0] + r[2] + HOT_PAD
            && ly < r[1] + r[3] + HOT_PAD
    })
}

const WATCHDOG_MS: u64 = 50;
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
        let need = (LEAVE_MS / WATCHDOG_MS).max(1) as u8;
        let mut miss = 0u8;
        let mut click_through: Option<bool> = None;
        loop {
            std::thread::sleep(std::time::Duration::from_millis(WATCHDOG_MS));
            let (Some((wx, wy, ww, wh)), Some((cx, cy))) = (window_frame(hwnd), pointer_at()) else {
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

            if !EXPANDED.load(std::sync::atomic::Ordering::Relaxed) {
                miss = 0;
                continue;
            }
            if inside {
                miss = 0;
            } else {
                miss += 1;
                if miss >= need {
                    miss = 0;
                    EXPANDED.store(false, std::sync::atomic::Ordering::Relaxed);
                    let _ = app.emit("pointer_left", ());
                }
            }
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
    settings_window::follow_theme(app, theme);
    let _ = app.emit("theme_resolved", resolved_theme(app));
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
    let _ = app.emit("ui_flags", flags);
    if let Some(w) = app.get_webview_window("notch") {
        if notch {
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

#[tauri::command]
fn get_notch_edge(app: AppHandle) -> String {
    let st = app.state::<AppState>();
    let c = lock_or_recover(&st.cfg);
    config::edge_or_default(&c.notch_edge)
}

#[tauri::command]
fn set_notch_edge(app: AppHandle, edge: String) -> String {
    let value = {
        let st = app.state::<AppState>();
        let mut c = lock_or_recover(&st.cfg);
        c.notch_edge = config::edge_or_default(&edge);
        config::save(&c);
        c.notch_edge.clone()
    };
    place_notch(&app);
    value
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
    backdrop::set_enabled(&app, on);
    on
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
    let cfg = config::load();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            applog(&format!(
                "single instance: another launch was refused; the running instance is build={BUILD}"
            ));
            settings_window::open(app);
        }))
        .manage(AppState {
            cfg: Mutex::new(cfg),
            registry: Mutex::new(indicators::Registry::active()),
            snapshot: Mutex::new(Vec::new()),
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
            get_theme,
            set_theme,
            get_theme_resolved,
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
        cursor_in_hot, folded, glide_curve, notch_window_size, record_hot, work_insets, Screen,
        HOT_PAD, NOTCH_W,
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
        for along in [0.2, 0.5, 0.73] {
            let (_, y) = super::edge_origin(&s, "right", 432, 624, along);
            assert!((super::along_at(y, 624, 0, 1928) - along).abs() < 1e-3, "right at {along}");
            let (x, _) = super::edge_origin(&s, "top", 624, 624, along);
            assert!((super::along_at(x, 624, 0, 3200) - along).abs() < 1e-3, "top at {along}");
        }
        let (_, y) = super::edge_origin(&s, "right", 432, 624, 0.0);
        assert_eq!(super::edge_origin(&s, "right", 432, 624, super::along_at(y, 624, 0, 1928)).1, y);
    }

    #[test]
    fn the_notch_is_placed_inside_the_work_area() {
        let s = Screen { name: None, x: 0, y: 0, w: 3200, h: 2000, scale: 1.5, work: (0, 0, 3200, 1928) };
        for edge in ["left", "right", "top", "bottom"] {
            let (ww, wh) = if crate::config::edge_is_vertical(edge) { (432, 624) } else { (624, 624) };
            let (x, y) = super::edge_origin(&s, edge, ww, wh, 0.5);
            assert!(y + wh <= 1928, "{edge}: ({x},{y}) {ww}x{wh} reaches into the taskbar");
            assert_eq!(work_insets(&s, x, y, ww, wh), [0; 4], "{edge}: nothing covers it");
        }
        let s = Screen { work: (72, 0, 3128, 2000), ..s };
        assert_eq!(super::edge_origin(&s, "left", 432, 624, 0.5).0, 72);
        assert_eq!(super::edge_origin(&s, "right", 432, 624, 0.5).0, 3200 - 432);
        let s = Screen { work: (0, 0, 0, 0), ..s };
        assert_eq!(super::edge_origin(&s, "bottom", 624, 624, 1.0), (3200 - 624, 2000 - 624));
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

    /// The two palettes must declare the same custom property names.
    #[test]
    fn both_palettes_declare_the_same_names() {
        let page = include_str!("../ui/notch.html");
        let mut palettes: Vec<Vec<String>> = Vec::new();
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
            let mut names: Vec<String> = declarations
                .split(';')
                .filter_map(|decl| decl.split(':').next())
                .map(str::trim)
                .filter(|name| name.starts_with("--"))
                .map(str::to_string)
                .collect();
            names.sort_unstable();
            if names.iter().any(|name| name == "--ink") {
                palettes.push(names);
            }
            rest = &body[end..];
        }
        assert_eq!(palettes.len(), 2, "one palette per appearance, dark and light");
        assert_eq!(palettes[0], palettes[1], "the two palettes declare different names");
        assert!(palettes[0].len() >= 15, "{:?} is too short to be the palette", palettes[0]);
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
}
