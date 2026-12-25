//! Real desktop blur behind the Frosted Glass material (8.5).
//!
//! The pill, its fillets, the detail card and its tail sit over the desktop of a transparent
//! always-on-top window. CSS `backdrop-filter` only sees the page's own pixels, so on its own the
//! glass was a tinted sheet with the desktop showing through sharp. Here the desktop behind the
//! window is sampled and blurred by the Windows compositor (a host backdrop brush on a
//! `Windows.UI.Composition` visual under the WebView2 content) and clipped to the exact shape of
//! each glass surface: the pill with its two concave fillets, the rounded detail card, the tail.
//!
//! The page measures its surfaces and sends them in physical pixels (`set_glass_scene`). The
//! notch page keeps sending them while the pill folds (every frame of the clip transition), so the
//! blurred shape follows the visible glass instead of leaking outside it. When the material is
//! Standard, or the window cannot draw a host backdrop (Windows 10, transparency effects off), the
//! scene is empty and the CSS material carries the look alone.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use windows::core::{implement, Interface, Result as WinResult};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
use windows::System::{DispatcherQueue, DispatcherQueueController};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBackdropBrush, CompositionPath, CompositionPathGeometry,
    CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual,
};
use windows::UI::ViewManagement::UISettings;
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_POINT_2F, D2D_SIZE_F, D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_FILL_MODE_WINDING,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1Geometry, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_FACTORY_TYPE_MULTI_THREADED, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_HOSTBACKDROPBRUSH};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    IGeometrySource2DInterop, IGeometrySource2DInterop_Impl,
};
use windows::Win32::System::WinRT::{
    CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT,
};

/// A rounded rectangle in physical pixels, from the window's client corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct GlassClip {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub r: f64,
}

/// One glass surface, in physical pixels from the window's client corner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GlassShape {
    /// The pill with its two fillets: thickness `w` (local x), length `h` (local y), fillet `f`,
    /// inner corner radius `r`, contour box at (`x`, `y`). `clip`, when present, is the rounded
    /// rectangle the folding clip-path leaves visible (window coordinates, not contour-local).
    Notch {
        edge: String,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        f: f64,
        r: f64,
        /// End fillets left out because they would cross the monitor edge (start = left/top,
        /// end = right/bottom).
        #[serde(default)]
        cut_start: bool,
        #[serde(default)]
        cut_end: bool,
        #[serde(default)]
        clip: Option<GlassClip>,
    },
    /// A rounded rectangle: the detail card.
    Round { x: f64, y: f64, w: f64, h: f64, r: f64 },
    /// The detail card's tail wedge at (`x`, `y`), size `w` × `h`.
    Tail { edge: String, x: f64, y: f64, w: f64, h: f64 },
}

/// What the notch page sends: the window size and every glass surface currently visible.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct GlassScene {
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub shapes: Vec<GlassShape>,
}

// ---------------- geometry, independent of Windows so it can be tested ----------------

/// One segment of a path, already in window physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic((f32, f32), (f32, f32), (f32, f32)),
    /// Circular arc to `to`, centred on `center`, going clockwise on screen when `cw`.
    Arc { to: (f32, f32), center: (f32, f32), radius: f32, cw: bool },
    Close,
}

/// Maps local contour coordinates (thickness x, length y) to window physical pixels.
struct Frame {
    edge: &'static str,
    ox: f32,
    oy: f32,
    w: f32,
}

impl Frame {
    fn new(edge: &str, x: f64, y: f64, w: f64) -> Self {
        let edge = match edge {
            "left" => "left",
            "top" => "top",
            "bottom" => "bottom",
            _ => "right",
        };
        Self { edge, ox: x as f32, oy: y as f32, w: w as f32 }
    }

    /// The same transforms the contour SVG uses for its four edges.
    fn map(&self, u: f32, v: f32) -> (f32, f32) {
        let (x, y) = match self.edge {
            "left" => (self.w - u, v),
            "top" => (v, self.w - u),
            "bottom" => (v, u),
            _ => (u, v),
        };
        (self.ox + x, self.oy + y)
    }

    /// Left and bottom mirror the frame, which turns a clockwise arc around on screen.
    fn flips_sweep(&self) -> bool {
        self.edge == "left" || self.edge == "bottom"
    }

    fn arc(&self, u: f32, v: f32, cu: f32, cv: f32, radius: f32, cw: bool) -> Cmd {
        Cmd::Arc {
            to: self.map(u, v),
            center: self.map(cu, cv),
            radius,
            cw: if self.flips_sweep() { !cw } else { cw },
        }
    }
}

/// The pill and its two concave fillets, following the contour SVG's `openPath` (notch.html
/// `paintPillContour`) so the blurred shape and the drawn contour are the same silhouette. An end
/// whose fillet is cut meets the monitor edge straight, as the page's contour path does.
pub fn notch_commands(edge: &str, x: f64, y: f64, w: f64, h: f64, f: f64, r: f64, cut_start: bool, cut_end: bool) -> Vec<Cmd> {
    let frame = Frame::new(edge, x, y, w);
    let (w, h, f, r) = (w as f32, h as f32, f as f32, r.max(0.0) as f32);
    let r = r.min(w / 2.0).min(h / 2.0);
    let pt = |u: f32, v: f32| frame.map(u, v);
    let mut cmds = Vec::with_capacity(9);
    if cut_start {
        let (px, py) = pt(w, f);
        cmds.push(Cmd::Move(px, py));
    } else {
        let (px, py) = pt(w, 0.0);
        cmds.push(Cmd::Move(px, py));
        cmds.push(frame.arc(w - f, f, w - f, 0.0, f, true));
    }
    let (px, py) = pt(r, f);
    cmds.push(Cmd::Line(px, py));
    let (cx, cy) = pt(0.0, f);
    let (px, py) = pt(0.0, f + r);
    cmds.push(Cmd::Quad(cx, cy, px, py));
    let (px, py) = pt(0.0, f + h - r);
    cmds.push(Cmd::Line(px, py));
    let (cx, cy) = pt(0.0, f + h);
    let (px, py) = pt(r, f + h);
    cmds.push(Cmd::Quad(cx, cy, px, py));
    if cut_end {
        let (px, py) = pt(w, f + h);
        cmds.push(Cmd::Line(px, py));
    } else {
        let (px, py) = pt(w - f, f + h);
        cmds.push(Cmd::Line(px, py));
        cmds.push(frame.arc(w, h + 2.0 * f, w - f, h + 2.0 * f, f, true));
    }
    cmds.push(Cmd::Close);
    cmds
}

/// The detail card's curved tail (`#tail` clip-path, notch.html), fitted to its box.
pub fn tail_commands(edge: &str, x: f64, y: f64, w: f64, h: f64) -> Vec<Cmd> {
    // Each shape in its own design size, from the CSS clip-path of that edge.
    let (bw, bh, start, curves): (f32, f32, (f32, f32), [((f32, f32), (f32, f32), (f32, f32)); 2]) =
        match edge {
            "left" => (
                28.2,
                32.7,
                (28.2, 0.0),
                [
                    ((28.2, 8.18), (11.84, 12.43), (0.0, 16.36)),
                    ((11.84, 20.29), (28.2, 24.54), (28.2, 32.72)),
                ],
            ),
            "top" => (
                32.7,
                28.2,
                (0.0, 28.2),
                [
                    ((8.18, 28.2), (12.43, 11.84), (16.36, 0.0)),
                    ((20.29, 11.84), (24.54, 28.2), (32.72, 28.2)),
                ],
            ),
            "bottom" => (
                32.7,
                28.2,
                (0.0, 0.0),
                [
                    ((8.18, 0.0), (12.43, 16.36), (16.36, 28.2)),
                    ((20.29, 16.36), (24.54, 0.0), (32.72, 0.0)),
                ],
            ),
            _ => (
                28.2,
                32.7,
                (0.0, 0.0),
                [
                    ((0.0, 8.18), (16.36, 12.43), (28.2, 16.36)),
                    ((16.36, 20.29), (0.0, 24.54), (0.0, 32.72)),
                ],
            ),
        };
    let sx = w as f32 / bw;
    let sy = h as f32 / bh;
    let at = |p: (f32, f32)| ((x as f32) + p.0 * sx, (y as f32) + p.1 * sy);
    let (mx, my) = at(start);
    let mut out = vec![Cmd::Move(mx, my)];
    for (c1, c2, to) in curves {
        out.push(Cmd::Cubic(at(c1), at(c2), at(to)));
    }
    out.push(Cmd::Close);
    out
}

/// The folding clip is a rounded rectangle whose corners at the screen edge must stay square.
/// The page sends a uniform radius; extending the rectangle past the screen edge by that radius
/// puts the extra rounded corners outside the window, where they cannot be seen.
pub fn clip_at_screen_edge(edge: &str, c: &GlassClip) -> GlassClip {
    let r = c.r.max(0.0);
    match edge {
        "left" => GlassClip { x: c.x - r, w: c.w + r, r, ..*c },
        "right" => GlassClip { w: c.w + r, r, ..*c },
        "top" => GlassClip { y: c.y - r, h: c.h + r, r, ..*c },
        "bottom" => GlassClip { h: c.h + r, r, ..*c },
        _ => *c,
    }
}

// ---------------- Direct2D path source for the composition clip ----------------

/// Builds the Direct2D geometry the composition asks for; the commands are plain data so the
/// outline can be checked in tests.
#[implement(IGeometrySource2D, IGeometrySource2DInterop)]
struct Outline {
    cmds: Vec<Cmd>,
}

impl Outline {
    fn geometry(&self, factory: Option<&ID2D1Factory>) -> WinResult<ID2D1Geometry> {
        let owned;
        let factory = match factory {
            Some(f) => f,
            None => {
                owned = unsafe {
                    D2D1CreateFactory::<ID2D1Factory>(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?
                };
                &owned
            }
        };
        let path = unsafe { factory.CreatePathGeometry()? };
        let sink = unsafe { path.Open()? };
        unsafe {
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let mut open = false;
            for cmd in &self.cmds {
                match *cmd {
                    Cmd::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        }
                        sink.BeginFigure(D2D_POINT_2F { x, y }, D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                    }
                    Cmd::Line(x, y) => {
                        if open {
                            sink.AddLine(D2D_POINT_2F { x, y });
                        }
                    }
                    Cmd::Quad(cx, cy, x, y) => {
                        if open {
                            let seg = D2D1_QUADRATIC_BEZIER_SEGMENT {
                                point1: D2D_POINT_2F { x: cx, y: cy },
                                point2: D2D_POINT_2F { x, y },
                            };
                            sink.AddQuadraticBezier(&seg);
                        }
                    }
                    Cmd::Cubic(c1, c2, to) => {
                        if open {
                            let seg = D2D1_BEZIER_SEGMENT {
                                point1: D2D_POINT_2F { x: c1.0, y: c1.1 },
                                point2: D2D_POINT_2F { x: c2.0, y: c2.1 },
                                point3: D2D_POINT_2F { x: to.0, y: to.1 },
                            };
                            sink.AddBezier(&seg);
                        }
                    }
                    Cmd::Arc { to, center: _, radius, cw } => {
                        if open {
                            let seg = D2D1_ARC_SEGMENT {
                                point: D2D_POINT_2F { x: to.0, y: to.1 },
                                size: D2D_SIZE_F { width: radius, height: radius },
                                rotationAngle: 0.0,
                                sweepDirection: if cw {
                                    D2D1_SWEEP_DIRECTION_CLOCKWISE
                                } else {
                                    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                                },
                                arcSize: D2D1_ARC_SIZE_SMALL,
                            };
                            sink.AddArc(&seg);
                        }
                    }
                    Cmd::Close => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                            open = false;
                        }
                    }
                }
            }
            if open {
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()?;
        }
        path.cast::<ID2D1Geometry>()
    }
}

impl IGeometrySource2D_Impl for Outline_Impl {}

impl IGeometrySource2DInterop_Impl for Outline_Impl {
    fn GetGeometry(&self) -> WinResult<ID2D1Geometry> {
        self.geometry(None)
    }

    fn TryGetGeometryUsingFactory(&self, factory: Option<&ID2D1Factory>) -> WinResult<ID2D1Geometry> {
        self.geometry(factory)
    }
}

// ---------------- composition layer, on the window's thread ----------------

thread_local! {
    /// Each window's compositor and its visuals, by window label (the notch, the Settings
    /// window). Kept for the life of the window: dropping the target takes the blur off.
    static LAYERS: RefCell<HashMap<String, Layer>> = RefCell::new(HashMap::new());
}

/// The last scene each window sent, and the windows whose host backdrop is attached.
static WANTED: LazyLock<Mutex<HashMap<String, GlassScene>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static NATIVE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

/// What the pill's window-space outline depends on. The Direct2D path and its clip are rebuilt
/// only when this changes, not when only the folding clip or the card moves.
#[derive(Debug, Clone, PartialEq)]
struct PillKey {
    edge: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    f: f64,
    r: f64,
    cut_start: bool,
    cut_end: bool,
}

/// What the tail's local outline depends on. Its position is the sprite's offset, so a card
/// gliding between cells only moves the sprite and never rebuilds the path.
#[derive(Debug, Clone, PartialEq)]
struct TailKey {
    edge: String,
    w: f64,
    h: f64,
}

struct Layer {
    _queue: Option<DispatcherQueueController>,
    _target: DesktopWindowTarget,
    compositor: Compositor,
    _brush: CompositionBackdropBrush,
    root: ContainerVisual,
    pill_outer: ContainerVisual,
    pill_clip: CompositionRoundedRectangleGeometry,
    pill_sprite: SpriteVisual,
    /// The pill's path clip; replaced only when its outline changes.
    pill_path: Option<CompositionPathGeometry>,
    pill_key: Option<PillKey>,
    card_geom: CompositionRoundedRectangleGeometry,
    card_sprite: SpriteVisual,
    tail_sprite: SpriteVisual,
    /// The tail's local path clip; replaced only when its shape changes.
    tail_path: Option<CompositionPathGeometry>,
    tail_key: Option<TailKey>,
    applied: Option<GlassScene>,
}

fn dispatcher_queue() -> WinResult<Option<DispatcherQueueController>> {
    if DispatcherQueue::GetForCurrentThread().is_ok() {
        return Ok(None);
    }
    let options = DispatcherQueueOptions {
        dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32,
        threadType: DQTYPE_THREAD_CURRENT,
        apartmentType: DQTAT_COM_NONE,
    };
    unsafe { CreateDispatcherQueueController(options) }.map(Some)
}

fn set_host_backdrop(hwnd: HWND, on: bool) -> WinResult<()> {
    let value = BOOL::from(on);
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_HOSTBACKDROPBRUSH,
            (&raw const value).cast(),
            std::mem::size_of::<BOOL>() as u32,
        )
    }
}

fn effects_enabled() -> bool {
    UISettings::new().and_then(|s| s.AdvancedEffectsEnabled()).unwrap_or(false)
}

/// Puts the compositor's host backdrop under a window's WebView (the notch, the Settings
/// window). Must run on the window's thread. Returns false when the window cannot show it, in
/// which case the page keeps its CSS material alone.
pub fn attach(window: &tauri::WebviewWindow) -> bool {
    let label = window.label().to_string();
    let hwnd = match window.hwnd() {
        Ok(h) => HWND(h.0 as *mut core::ffi::c_void),
        Err(e) => {
            crate::applog(&format!("glass: no window handle ({e}); CSS material only"));
            return false;
        }
    };
    if !effects_enabled() {
        crate::applog("glass: Windows transparency effects are off; CSS material only");
        return false;
    }
    if let Err(e) = set_host_backdrop(hwnd, true) {
        crate::applog(&format!("glass: host backdrop unavailable ({e}); CSS material only"));
        return false;
    }
    let built = (|| -> WinResult<Layer> {
        let queue = dispatcher_queue()?;
        let compositor = Compositor::new()?;
        let interop: ICompositorDesktopInterop = compositor.cast()?;
        // SAFETY: the window is live on this thread.
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let brush = compositor.CreateHostBackdropBrush()?;

        let root = compositor.CreateContainerVisual()?;
        root.SetIsHitTestVisible(false)?;

        let pill_outer = compositor.CreateContainerVisual()?;
        pill_outer.SetIsHitTestVisible(false)?;
        let pill_clip = compositor.CreateRoundedRectangleGeometry()?;
        let pill_clip_geom = compositor.CreateGeometricClipWithGeometry(&pill_clip)?;
        pill_outer.SetClip(&pill_clip_geom)?;
        let pill_sprite = compositor.CreateSpriteVisual()?;
        pill_sprite.SetBrush(&brush)?;
        pill_sprite.SetIsHitTestVisible(false)?;
        pill_outer.Children()?.InsertAtTop(&pill_sprite)?;

        let card_geom = compositor.CreateRoundedRectangleGeometry()?;
        let card_clip = compositor.CreateGeometricClipWithGeometry(&card_geom)?;
        let card_sprite = compositor.CreateSpriteVisual()?;
        card_sprite.SetBrush(&brush)?;
        card_sprite.SetClip(&card_clip)?;
        card_sprite.SetIsHitTestVisible(false)?;

        let tail_sprite = compositor.CreateSpriteVisual()?;
        tail_sprite.SetBrush(&brush)?;
        tail_sprite.SetIsHitTestVisible(false)?;

        let children = root.Children()?;
        children.InsertAtTop(&tail_sprite)?;
        children.InsertAtTop(&card_sprite)?;
        children.InsertAtTop(&pill_outer)?;

        pill_outer.SetIsVisible(false)?;
        card_sprite.SetIsVisible(false)?;
        tail_sprite.SetIsVisible(false)?;
        target.SetRoot(&root)?;

        Ok(Layer {
            _queue: queue,
            _target: target,
            compositor,
            _brush: brush,
            root,
            pill_outer,
            pill_clip,
            pill_sprite,
            pill_path: None,
            pill_key: None,
            card_geom,
            card_sprite,
            tail_sprite,
            tail_path: None,
            tail_key: None,
            applied: None,
        })
    })();

    match built {
        Ok(layer) => {
            LAYERS.with(|cell| { cell.borrow_mut().insert(label.clone(), layer); });
            NATIVE.lock().unwrap().insert(label);
            crate::applog("glass: host backdrop attached");
            true
        }
        Err(e) => {
            let _ = set_host_backdrop(hwnd, false);
            crate::applog(&format!("glass: composition unavailable ({e}); CSS material only"));
            false
        }
    }
}

/// A window is gone (the Settings window is destroyed when it closes): its layer and scene go
/// with it. Runs on the window's thread so the compositor objects are released where they live.
pub fn detach(label: &str) {
    LAYERS.with(|cell| { cell.borrow_mut().remove(label); });
    NATIVE.lock().unwrap().remove(label);
    WANTED.lock().unwrap().remove(label);
}

/// A page sent its scene. Returns true when the native blur is drawing it.
pub fn set_scene(app: &AppHandle, label: &str, scene: GlassScene) -> bool {
    let native = NATIVE.lock().unwrap().contains(label);
    {
        let mut wanted = WANTED.lock().unwrap();
        if wanted.get(label) == Some(&scene) {
            return native;
        }
        wanted.insert(label.to_string(), scene);
    }
    if !native {
        return false;
    }
    let key = label.to_string();
    let _ = app.run_on_main_thread(move || apply_latest(&key));
    true
}

fn apply_latest(label: &str) {
    let scene = WANTED.lock().unwrap().get(label).cloned();
    let Some(scene) = scene else { return };
    LAYERS.with(|cell| {
        if let Some(layer) = cell.borrow_mut().get_mut(label) {
            if let Err(e) = apply(layer, &scene) {
                crate::applog(&format!("glass: scene not applied ({e})"));
            }
        }
    });
}

/// Sets the window-sized visuals; the tail sizes and positions itself from its own shape.
fn size_visuals(layer: &Layer, w: f32, h: f32) -> WinResult<()> {
    let size = Vector2 { X: w.max(0.0), Y: h.max(0.0) };
    layer.root.SetSize(size)?;
    layer.root.SetOffset(Vector3 { X: 0.0, Y: 0.0, Z: 0.0 })?;
    layer.pill_outer.SetSize(size)?;
    for sprite in [&layer.pill_sprite, &layer.card_sprite] {
        sprite.SetSize(size)?;
        sprite.SetOffset(Vector3 { X: 0.0, Y: 0.0, Z: 0.0 })?;
    }
    Ok(())
}

fn path_clip(compositor: &Compositor, cmds: Vec<Cmd>) -> WinResult<CompositionPathGeometry> {
    let source: IGeometrySource2D = Outline { cmds }.into();
    let path = CompositionPath::Create(&source)?;
    compositor.CreatePathGeometryWithPath(&path)
}

fn apply(layer: &mut Layer, scene: &GlassScene) -> WinResult<()> {
    if layer.applied.as_ref() == Some(scene) {
        return Ok(());
    }
    let (w, h) = (scene.width as f32, scene.height as f32);
    let resized = layer.applied.as_ref().map_or(true, |p| p.width != scene.width || p.height != scene.height);
    if resized {
        size_visuals(layer, w, h)?;
    }

    let mut notch: Option<(&str, f64, f64, f64, f64, f64, f64, bool, bool, Option<GlassClip>)> = None;
    let mut card: Option<(f64, f64, f64, f64, f64)> = None;
    let mut tail: Option<(String, f64, f64, f64, f64)> = None;
    for shape in &scene.shapes {
        match shape {
            GlassShape::Notch { edge, x, y, w, h, f, r, cut_start, cut_end, clip } => {
                notch = Some((edge.as_str(), *x, *y, *w, *h, *f, *r, *cut_start, *cut_end, *clip));
            }
            GlassShape::Round { x, y, w, h, r } => card = Some((*x, *y, *w, *h, *r)),
            GlassShape::Tail { edge, x, y, w, h } => {
                tail = Some((edge.clone(), *x, *y, *w, *h));
            }
        }
    }

    match notch {
        Some((edge, x, y, w, h, f, r, cut_start, cut_end, clip)) => {
            let key = PillKey { edge: edge.to_string(), x, y, w, h, f, r, cut_start, cut_end };
            if layer.pill_key.as_ref() != Some(&key) {
                let cmds = notch_commands(edge, x, y, w, h, f, r, cut_start, cut_end);
                let path = path_clip(&layer.compositor, cmds)?;
                let geom_clip = layer.compositor.CreateGeometricClipWithGeometry(&path)?;
                layer.pill_sprite.SetClip(&geom_clip)?;
                layer.pill_path = Some(path);
                layer.pill_key = Some(key);
            }
            // The clip-path in the page is relative to the pill's border box; the outer visual
            // clips the pill symbol to it while the notch folds and unfolds.
            let c = match clip {
                Some(c) => clip_at_screen_edge(edge, &c),
                None => GlassClip { x: 0.0, y: 0.0, w: scene.width, h: scene.height, r: 0.0 },
            };
            layer.pill_clip.SetOffset(Vector2 { X: c.x as f32, Y: c.y as f32 })?;
            layer.pill_clip.SetSize(Vector2 { X: c.w.max(0.0) as f32, Y: c.h.max(0.0) as f32 })?;
            layer.pill_clip.SetCornerRadius(Vector2 { X: c.r.max(0.0) as f32, Y: c.r.max(0.0) as f32 })?;
            layer.pill_outer.SetIsVisible(true)?;
        }
        None => layer.pill_outer.SetIsVisible(false)?,
    }

    match card {
        Some((x, y, w, h, r)) => {
            layer.card_geom.SetOffset(Vector2 { X: x as f32, Y: y as f32 })?;
            layer.card_geom.SetSize(Vector2 { X: w.max(0.0) as f32, Y: h.max(0.0) as f32 })?;
            layer.card_geom.SetCornerRadius(Vector2 { X: r.max(0.0) as f32, Y: r.max(0.0) as f32 })?;
            layer.card_sprite.SetIsVisible(true)?;
        }
        None => layer.card_sprite.SetIsVisible(false)?,
    }

    match tail {
        Some((edge, x, y, w, h)) => {
            let key = TailKey { edge: edge.clone(), w, h };
            if layer.tail_key.as_ref() != Some(&key) {
                // The path is local to the sprite, which carries its own offset: a tail that only
                // moves with the gliding card needs no new geometry.
                let cmds = tail_commands(&edge, 0.0, 0.0, w, h);
                let path = path_clip(&layer.compositor, cmds)?;
                let geom_clip = layer.compositor.CreateGeometricClipWithGeometry(&path)?;
                layer.tail_sprite.SetClip(&geom_clip)?;
                layer.tail_path = Some(path);
                layer.tail_key = Some(key);
            }
            layer.tail_sprite.SetSize(Vector2 { X: w.max(0.0) as f32, Y: h.max(0.0) as f32 })?;
            layer.tail_sprite.SetOffset(Vector3 { X: x as f32, Y: y as f32, Z: 0.0 })?;
            layer.tail_sprite.SetIsVisible(true)?;
        }
        None => layer.tail_sprite.SetIsVisible(false)?,
    }

    layer.applied = Some(scene.clone());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn the_notch_outline_covers_the_pill_and_both_fillets() {
        // Right edge: contour box 70 wide, 100 tall + 2 × 38.7 fillets; pill 70 × 100.
        let cmds = notch_commands("right", 100.0, 10.0, 70.0, 100.0, 38.7, 20.0, false, false);
        assert_eq!(cmds.len(), 9);
        match cmds[0] {
            Cmd::Move(x, y) => assert!(near((x, y), (170.0, 10.0)), "starts at the screen edge: {x},{y}"),
            _ => panic!("a path starts with Move"),
        }
        match cmds[3] {
            Cmd::Quad(cx, cy, x, y) => {
                assert!(near((cx, cy), (100.0, 10.0 + 38.7)), "top-left corner control");
                assert!(near((x, y), (100.0, 10.0 + 38.7 + 20.0)), "top-left corner end");
            }
            _ => panic!("rounded corner is a quadratic"),
        }
        match cmds[7] {
            Cmd::Arc { to, radius, cw, .. } => {
                assert!(near(to, (170.0, 10.0 + 100.0 + 2.0 * 38.7)), "bottom fillet ends on the edge");
                assert!((radius - 38.7).abs() < 1e-3);
                assert!(cw, "the right edge keeps the contour's clockwise arc");
            }
            _ => panic!("fillet is an arc"),
        }
    }

    #[test]
    fn a_cut_fillet_leaves_the_pill_body_on_the_screen_edge() {
        // Top edge, left fillet cut: the body starts straight on the screen edge, with no first arc.
        let cmds = notch_commands("top", 50.0, 0.0, 70.0, 100.0, 38.7, 20.0, true, false);
        assert_eq!(cmds.len(), 8, "one arc fewer than the two-fillet outline");
        match cmds[0] {
            Cmd::Move(x, y) => assert!(near((x, y), (50.0 + 38.7, 0.0)), "body meets the edge at its top corner: {x},{y}"),
            _ => panic!("a path starts with Move"),
        }
        assert!(matches!(cmds[1], Cmd::Line(..)), "the top runs straight from the edge");
        match cmds[6] {
            Cmd::Arc { .. } => {}
            _ => panic!("the uncut bottom fillet keeps its arc"),
        }
        // Right edge, right fillet cut: the body ends straight on the screen edge, with no last arc.
        let cmds = notch_commands("right", 100.0, 10.0, 70.0, 100.0, 38.7, 20.0, false, true);
        assert_eq!(cmds.len(), 8);
        match cmds[6] {
            Cmd::Line(x, y) => assert!(near((x, y), (170.0, 10.0 + 38.7 + 100.0)), "body ends on the edge: {x},{y}"),
            _ => panic!("the bottom of the body is a straight line to the edge"),
        }
        assert!(matches!(cmds[7], Cmd::Close));
        // Both cut: the body is the whole outline, still bounded by the screen edge.
        let cmds = notch_commands("top", 50.0, 0.0, 70.0, 100.0, 38.7, 20.0, true, true);
        assert_eq!(cmds.len(), 7);
        assert!(matches!(cmds[5], Cmd::Line(..)));
        assert!(matches!(cmds[6], Cmd::Close));
    }

    #[test]
    fn mirrored_and_rotated_edges_flip_the_arc_sweep_when_the_frame_mirrors() {
        let sweep = |edge: &str| match notch_commands(edge, 0.0, 0.0, 70.0, 100.0, 38.7, 20.0, false, false)[1] {
            Cmd::Arc { cw, .. } => cw,
            _ => panic!("arc expected"),
        };
        assert!(sweep("right"));
        assert!(!sweep("left"), "the left edge mirrors the frame");
        assert!(sweep("top"), "the top edge only turns the frame");
        assert!(!sweep("bottom"), "the bottom edge is a reflection");

        // Top edge: thickness along y, length along x; the contour box starts at the window's
        // top-left corner (pill.left - fillet, pill.top) and the pill hangs below the screen edge.
        let cmds = notch_commands("top", 50.0, 0.0, 70.0, 100.0, 38.7, 20.0, false, false);
        match cmds[0] {
            Cmd::Move(x, y) => assert!(near((x, y), (50.0, 0.0)), "the path starts at the contour box corner on the screen edge"),
            _ => panic!("move expected"),
        }
        match cmds[1] {
            Cmd::Arc { to, center, cw, .. } => {
                assert!(near(to, (50.0 + 38.7, 38.7)), "the left flare meets the pill top at {to:?}");
                assert!(near(center, (50.0, 38.7)), "flipped into window coordinates");
                assert!(cw, "the top edge turns the frame without mirroring it");
            }
            _ => panic!("arc expected"),
        }
    }

    #[test]
    fn the_tail_follows_the_box_it_is_given() {
        let cmds = tail_commands("right", 200.0, 100.0, 28.2, 32.7);
        assert_eq!(cmds.len(), 4);
        match cmds[0] {
            Cmd::Move(x, y) => assert!(near((x, y), (200.0, 100.0))),
            _ => panic!("move expected"),
        }
        match cmds[1] {
            Cmd::Cubic(_, _, (x, y)) => assert!(near((x, y), (228.2, 116.36)), "the tail tip points at the pill"),
            _ => panic!("cubic expected"),
        }
        match cmds[2] {
            Cmd::Cubic(_, _, (x, y)) => assert!(near((x, y), (200.0, 132.72)), "back to the card's edge"),
            _ => panic!("cubic expected"),
        }
        // A tail twice as wide reaches twice as far.
        let wide = tail_commands("right", 200.0, 100.0, 56.4, 65.4);
        match wide[1] {
            Cmd::Cubic(_, _, (x, y)) => assert!(near((x, y), (256.4, 132.72))),
            _ => panic!("cubic expected"),
        }
    }

    #[test]
    fn the_fold_clip_keeps_its_rounded_corners_and_moves_them_off_the_screen_edge() {
        let c = GlassClip { x: 400.0, y: 0.0, w: 79.0, h: 10.0, r: 6.0 };
        let top = clip_at_screen_edge("top", &c);
        assert_eq!((top.x, top.w, top.r), (400.0, 79.0, 6.0));
        assert!((top.y + top.h - (c.y + c.h)).abs() < 1e-9, "the inner edge stays put");
        assert!(top.y < 0.0, "the screen-edge corners move above the window");
        let left = clip_at_screen_edge("left", &GlassClip { x: 0.0, y: 300.0, w: 10.0, h: 79.0, r: 6.0 });
        assert!(left.x < 0.0 && (left.x + left.w - 10.0).abs() < 1e-9, "the edge toward the screen stays at the pill's inner side");
        assert_eq!((left.y, left.h), (300.0, 79.0));
        let open = clip_at_screen_edge("right", &GlassClip { x: 10.0, y: 0.0, w: 100.0, h: 50.0, r: 0.0 });
        assert_eq!(open, GlassClip { x: 10.0, y: 0.0, w: 100.0, h: 50.0, r: 0.0 });
    }

    #[test]
    fn moving_the_clip_or_the_card_never_rebuilds_the_pill_outline() {
        let src = include_str!("glass.rs");
        assert!(src.contains("if layer.pill_key.as_ref() != Some(&key) {\n                let cmds = notch_commands"), "the pill path must be built only when its outline key changes");
        assert!(src.contains("let cmds = tail_commands(&edge, 0.0, 0.0, w, h);"), "the tail path is local to its sprite so a glide only moves the offset");
        assert!(src.contains("layer.tail_sprite.SetOffset(Vector3 { X: x as f32, Y: y as f32, Z: 0.0 })?;"), "the tail position is its offset");
    }

    #[test]
    fn the_page_scene_decodes_as_the_page_sends_it() {
        let json = r#"{
            "width": 813, "height": 813,
            "shapes": [
                {"kind":"notch","edge":"top","x":250.0,"y":0.0,"w":60.0,"h":368.0,"f":48.4,"r":25.0,
                 "clip":{"x":282.0,"y":0.0,"w":99.0,"h":12.5,"r":7.5}},
                {"kind":"round","x":40.0,"y":170.0,"w":307.0,"h":160.0,"r":20.0},
                {"kind":"tail","edge":"top","x":150.0,"y":140.0,"w":41.0,"h":35.0}
            ]
        }"#;
        let scene: GlassScene = serde_json::from_str(json).expect("scene decodes");
        assert_eq!(scene.shapes.len(), 3);
        match &scene.shapes[0] {
            GlassShape::Notch { clip: Some(c), .. } => assert_eq!((c.w, c.r), (99.0, 7.5)),
            _ => panic!("notch with clip expected"),
        }
        // A scene sent without clip fields (steady open pill) still decodes.
        let open: GlassScene = serde_json::from_str(
            r#"{"width":1,"height":1,"shapes":[{"kind":"notch","edge":"left","x":0,"y":0,"w":70,"h":200,"f":38.7,"r":20}]}"#,
        )
        .expect("open notch decodes");
        match &open.shapes[0] {
            GlassShape::Notch { clip, cut_start, cut_end, .. } => {
                assert!(clip.is_none());
                assert!(!cut_start && !cut_end, "a scene without cut fields keeps both fillets");
            }
            _ => panic!("notch expected"),
        }
        // The page's cut flags decode on the notch shape.
        let cut: GlassScene = serde_json::from_str(
            r#"{"width":1,"height":1,"shapes":[{"kind":"notch","edge":"top","x":0,"y":0,"w":82,"h":196,"f":48.4,"r":25,"cut_start":false,"cut_end":true}]}"#,
        )
        .expect("cut notch decodes");
        match &cut.shapes[0] {
            GlassShape::Notch { cut_start, cut_end, .. } => assert!(!cut_start && *cut_end),
            _ => panic!("notch expected"),
        }
    }
}
