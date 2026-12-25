# Performance pill for Windows — specification

> Note: sections 1 to 7 are the original v1 brief, kept for history. The shipped
> app has several tabs (CPU, RAM, GPU, network, temperature, storage, battery)
> and an installer. Where this brief and the READMEs differ, the READMEs
> describe the application as it is. Section 8 describes version 0.2.0
> (appearance update), now implemented.

Desktop application for Windows, inspired by
[Codenotch](https://github.com/vinzdg/codenotch): a small black pill docked to
an edge of the screen that shows the state of the PC at a glance.

This document describes version 1 and how to make adding indicators easy
later.

---

## 1. Goal of version 1

Show **three rings** in a black pill docked to an edge of the screen:

| Ring | What it shows | Colour |
|---|---|---|
| **CPU** | Share of the processor in use, in % | Green → orange → red |
| **RAM** | Share of memory in use, in % | Green → orange → red |
| **GPU** | Share of the graphics card in use, in % | Green → orange → red |

- The ring fills in proportion to usage.
- In the centre of the ring: the percentage. Below the ring: the short name
  (`CPU`, `RAM`, `GPU`).
- Green below 60%, orange from 60 to 85%, red above.
- **On hover**: a small card opens with the details.
  - CPU: usage in %, number of cores.
  - RAM: GB used out of the total.
  - GPU: usage in %, video memory used out of the total (if Windows gives it).
- **Right click** on the pill: `Quit`.
- **Left click** on a ring: nothing special in v1 (the reading is already live).

Out of scope for v1: temperatures, fans, network, ping, FPS, disk, list of
programs, settings, installer, start with Windows, notifications. All of that
will come **without a rewrite** thanks to the architecture in point 4.

---

## 2. The pill

Same visual language as Codenotch:

- Frameless, transparent window, **always on top**, no icon in the taskbar.
- Shape: black pill with very rounded corners, docked to the screen edge.
- **Placement**: top, bottom, left or right edges. Default: top, centred.
  On the top and bottom edges, the rings sit side by side. On the left and
  right edges, they are stacked.
- **Moving**: drag the pill with the mouse along the chosen edge. The position
  is remembered.
- Size: about 56 px per ring, like Codenotch.
- The pill only shows on the main screen in v1.

---

## 3. Technical

- **Rust + Tauri 2**, with WebView2 for the drawing part (HTML/SVG/CSS).
  This is the same base as the Windows port of Codenotch.
- **No administrator rights** needed for v1.
- Sources of the measurements:
  - CPU: `GetSystemTimes` (total processor time), compared with the previous
    reading, once per second.
  - RAM: `GlobalMemoryStatusEx` — `(total − available) / total`.
  - GPU: Windows performance counters, category `GPU Engine` (engine usage,
    all engines together, capped at 100%).
- **Honesty rule**: if a measurement is not available (GPU counter missing,
  for example), the ring stays empty and shows `—`. Never an invented value.
- The pill reads a measurement refreshed **every 1 second**.
- Configuration and storage in `%APPDATA%\<project-name>\config.json`.

---

## 4. Architecture: adding an indicator later

This is the central point of the request. **The whole interface is generic**:
it knows no particular indicator, only "indicators" that follow a common
contract.

### 4.1 The contract

Each indicator is a small module that provides:

- `id`: unique name, for example `cpu`, `ram`, `gpu`, `temp`, `net`, `ping`, `fps`.
- `label`: short name shown below the ring (`CPU`, `TEMP`, `PING`…).
- `order`: position in the pill.
- `sample()` → a `Reading`:
  - `value`: number, or `None` if the measurement is not available;
  - `max`: value that fills the ring (100 for %, 1 for a boolean…);
  - `unit`: `%`, `°C`, `ms`, `MB/s`…;
  - `text`: text shown in the centre of the ring (`42%`, `61°C`, `18 ms`);
  - `severity`: `normal`, `warning`, `critical` — or computed by default from
    the thresholds;
  - `details`: list of lines `(label, value)` for the hover card.
- Optional: `thresholds` (orange / red thresholds), `needs_admin` (boolean),
  `description`.

### 4.2 The registry

- A single list, for example `src/indicators/mod.rs`, declares the active
  indicators in display order: `registry = [cpu(), ram(), gpu()]`.
- The pill and the hover card draw **what the registry contains**. No colour,
  no label, no special case is hard-coded for `cpu`, `ram` or `gpu` in the
  interface.
- The `Reading` contract is the same for all: the hover card only shows the
  `text` and the `details` provided. Adding an indicator therefore changes
  neither the HTML, nor the CSS, nor the refresh loop.

### 4.3 Adding an indicator: how-to

1. Create `src/indicators/<id>.rs` with a structure that implements the
   contract.
2. Add it to the registry list.
3. That's all. The ring, the colour, the text and the hover card follow.

An indicator that needs administrator rights declares it
(`needs_admin = true`). The application signals it and leaves it empty as
long as the rights are missing, without blocking the others.

### 4.4 Indicators planned next (to check that the contract holds)

| Indicator | Source | Constraint |
|---|---|---|
| `temp` (temperature) | free library LibreHardwareMonitor | administrator often required |
| `fan` (fans) | LibreHardwareMonitor | depends on the hardware |
| `net` (upload / download rate) | Windows interface counters | none |
| `ping` | small test to a configurable server | network |
| `fps` | PresentMon tool (reading the graphics driver's frame stream) | administrator, games only |
| `disk` (activity and free space) | Windows counters | none |
| `top` (biggest programs) | process list | none |

Each of these indicators is a single file plus one line in the registry.

---

## 5. Success criteria for v1

- The application starts on Windows 11 without administrator rights.
- The black pill shows at the screen edge, above the other windows, with no
  entry in the taskbar.
- Three readable rings: CPU, RAM, GPU, updated every second.
- Hover opens the detail card; right click quits.
- The edge can be changed and the pill moved; the choice survives a restart.
- A fourth dummy indicator (for example `disque`, wired in a few minutes)
  shows without touching the interface — proof that adding one is simple.
- `cargo build` and `cargo test` pass.

---

## 6. Starting base: the Codenotch source code

Yes, we start from the Windows port of Codenotch (`windows/codenotch/` in
<https://github.com/vinzdg/codenotch>) rather than from a blank page.

- **MIT license**: reuse is permitted. The `LICENSE` file is kept, along with a
  "based on Codenotch by vinzdg" mention in the README.
- **Kept**: the pill window (transparent, frameless, always on top, no icon in
  the taskbar), placement on the four edges, dragging along the edge
  (`carry.rs`), the hover card, the settings window, the notification area
  icon (`tray.rs`), full-screen detection (`fullscreen.rs`) and configuration
  storage.
- **Removed**: all provider files (`claude_*.rs`, `codex.rs`, `cursor.rs`,
  `grok.rs`, …), hooks, the event server, session and reset alerts, display in
  the taskbar (`taskbar*.rs`) and everything that only serves AI assistants.
- **Replaced**: the providers' data model (`usage.rs`, `state.rs`) by the
  indicator contract and the registry of point 4, the refresh loop, and the
  parts of the interface that list providers in a hard-coded way.

**Suggested order of work**

1. Get the repository and build the Windows version as it is: it must start
   before we touch it.
2. Remove the providers and everything that depends on them, until we get an
   empty pill that still builds.
3. Wire the registry and the three indicators (CPU, RAM, GPU).
4. Clean up the hover card and the settings so that they only talk about
   indicators.
5. Add the dummy indicator that proves a new indicator can be added without
   changing the interface.

**Warning**: `ui/notch.html` (≈ 187 KB) and `ui/settings.html` (≈ 210 KB)
contain a lot of logic specific to the providers. Do not rewrite them in one
go: remove pieces and build at each step.

---

## 7. Message to paste into the Code mode

> Read `specification.md`. We start from the Windows port of Codenotch
> (<https://github.com/vinzdg/codenotch>, `windows/codenotch` folder, MIT
> license). Keep the visual base and the behaviour of the pill (window,
> placement, dragging along the edge, hover card, settings), remove the
> AI assistant providers and everything that no longer makes sense, then
> replace their data model with the indicator contract and the registry of
> point 4. Scope of v1: CPU, RAM and GPU rings only, without administrator
> rights. The interface must hard-code no indicator. Add a dummy indicator in
> the tests to prove that a new indicator can be added without changing the
> interface. Check with `cargo build` and `cargo test`, then run the
> application to show me the result.

---

## 8. Version 0.2.0 — appearance update

Status: **implemented.** The release number is 0.2.0 because
the visible behaviour changes a lot but the measurements and the data model do
not. The update is mostly cosmetic: colour themes, pill opacity, a glass
material and parameterised animations. It also splits the settings into separate
sidebar tabs and keeps the pill open while Settings is open.

Out of scope for 0.2.0:

- **The app icon.** The user provides the new icon files; the plan only lists
  the files and sizes they replace (section 8.11). The supplied icons are now
  in place.
- **Changes to the measurements, the indicator contract, the registry, the
  installer, autostart or the updater.**

All user-visible strings go through the existing translation table in
`ui/settings.html` and must exist in all 10 languages.

### 8.1 Settings tabs

The settings sidebar has seven separate tabs. The six pill tabs come first —
**Notch** (default), **Material**, **Animations**, **Border**, **Position**,
**Themes** — and **General** comes last. There is no sub-tab bar: each tab is
one page in the sidebar, and the page title is the selected tab's label.

| Tab | Content |
|---|---|
| **Notch** (default) | In this order: **Behavior** (Show, Detail card, Default tab, Fold for full-screen apps, Adaptive pill) and **Size and opacity** (Size, Pill width, Pill height, Folded/Unfolded pill opacity) |
| **Material** | Material (Standard, Frosted Glass), Cursor glint |
| **Animations** | Global animation controls and the five per-event overrides (8.7) |
| **Border** | In this order: **Border** (thickness, custom, opacity, colour) and **Antialiasing** (borders, content) |
| **Position** | Edge, Along the edge, Screen, Recentre, drag hint |
| **Themes** | Light/Dark/System mode, theme list (presets and custom themes), actions (New, Edit, Duplicate, Import, Export, Delete), custom theme editor |
| **General** | App icon, Language, Start with Windows, Automatic updates, About, Data folder, author link |

Rules:

- The sidebar is one vertical `role="tablist"`: each button is a `role="tab"`
  with `aria-controls="pane-<id>"`, `aria-selected` and `tabindex`, and each
  page is a `role="tabpanel"` labelled by its tab. Up/Down and Home/End arrow
  keys move between tabs; clicking selects one.
- Switching tabs scrolls the pane back to the top.
- Settings opens on **Notch** each time, except that **General** is remembered
  when it was the last main tab, as before; the old `appearance` value falls
  back to **Notch**. The existing `localStorage` key is reused; no new config
  field is stored for the selected tab.
- The existing rows are moved, not rewritten: their ids, commands and
  translations stay the same. Only the `Light/Dark/System` row moves to
  Themes, and the Material rows live in the Material tab.
- The sidebar must fit the smallest Settings window (560 px logical wide,
  400 px high) and every supported language (including Russian and Portuguese):
  labels stay readable, and the sidebar scrolls if a translation needs more
  height.

**Pill width and height.** Two sliders in **Size and opacity**, 60–140 % in
steps of 5, default 100 % (`pill_width`, `pill_height`, 8.8). Width multiplies
the pill's horizontal size on screen and height its vertical size, whatever
the edge; they work together with the existing **Size** scale. CSS variables
`--pill-w`, `--pill-h`, `--pill-rs` (ring scale) and `--pill-thick` (pill
depth across the edge) size the pill box, the ring cells, gaps, labels and the
card/tail offsets. The long axis scales the rings and their text; the
thickness sets the box across and never lets the rings clip. The transparent
window keeps its size. The hit area stays close to the pill: the hot rectangle
is the pill box itself (`HOT_PAD` 3 px), the hover wake band is 10 px, and
the carry shape (`carryShape`) reports the scaled depth, length, pitch, inset
and ring scale so the moving pill matches the resting one. The folded resting
pill follows both sliders on the same screen axes as the open pill: 79 px long
and 10 px thick at 100 %, so on the left and right edges its length along the
edge is 79 px × height and its thickness 10 px × width, and on the top and
bottom edges 79 px × width and 10 px × height. Its corner radius (`--fold-rad`)
is 0.6 × the thickness. `--fold-len`, `--fold-thick` and `--fold-rad` feed the
`--clip-rest` clip and the `#rest` outline on all four edges, and the glass
scene measures `#rest` (size and computed radius) while folded.

**Cursor glint.** Frosted Glass has a soft highlight that follows the pointer
over the glass (8.5). **Cursor glint** (Material section, default on) turns it
on or off (`glass_glint`): off adds `body.no-glint` to the notch and stops the
pointer glint on the glass, on the notch and on the Settings window.

**Along the edge and corners.** The **Position** tab gets an **Along the
edge** slider (0–100 %, default 50 %). It sets a travel ratio `ratio` in
0.0–1.0: 0 rests the pill against the first corner of its edge, 1 against the
second, 0.5 centres it. The free run is the edge minus the pill length, so at
either end the pill reaches the screen corner exactly; the transparent window
may extend past the work area on the corner side while the pill itself stays
inside it. When drawing a fillet would make it reach or cross the monitor boundary
(38.7 px × scale, matching `--fillet`, from each end of the pill body), that
end's fillet is left out instead of drawn, so nothing shows on a monitor next
to it, and the pill body stays flush against the edge. `fillet_cuts` derives
the two flags (start = left on flat edges or top on upright ones, end = right
or bottom) from the placed window and body length; `place_notch` sends them as
`notch_fillet_cut` (and `get_notch_fillets` answers for the first frame). The
page adds `cut-fillet-start`/`cut-fillet-end` on the body, hides the matching
`#pill::before`/`::after`, runs the contour and glass blur outline straight to
the edge at that end, and reports no fillet hot strip there. On every side of its monitor where
the transparent window hangs past it onto another monitor, the window is clipped to the monitor
edge with 1.5 physical px of margin: `monitor_clip` computes the four CSS insets (top, right,
bottom, left) from the placed window and the monitor list, `place_notch` and each glide frame
send them as `notch_monitor_clip`, and `get_notch_monitor_clip` answers for the first frame.
That stops a cut fillet end, a border or a shadow drawn on the overhang from leaving a 1-2 px
sliver on the next screen, including while the pill glides. A side with no monitor next to it,
or a side the window does not hang past (its resting side at the work-area edge, or a taskbar
margin), gets no clip: the window itself ends there, inside its monitor. A taskbar margin wide
enough for the fillet keeps it on its own monitor. `edge_origin` and
`along_at` take the pill length (`PILL_LEN`, updated by `set_hot`, with a
fallback from scale and edge) and stay inverse to each other. A carry landing computes the same ratio (`carry.rs`) and emits
`notch_along`; any change of the pill's reported length (size, scale, edge, another tab) while
not dragging re-places the pill through `place_notch`, which reads the real length, so the ratio
holds at any position. The work-area watch also compares the attached monitors' rectangles and
scales (`monitor_layout_key`), so a monitor added, removed, moved or rescaled re-places the pill
and refreshes its fillet cuts and monitor clip. Commands `get_notch_along` / `set_notch_along`,
event `notch_along`.

**Handles at the far corner.** The settings orb and the move dots normally hang
off the pill's far end (right on the top and bottom edges, bottom on the left
and right ones). Near the second corner that end's pocket, the dots and their
hot zone would pass the work area edge the window hangs over, leaving the
buttons off the screen. `placeHandles` then puts both at the near end instead:
the grip extends the other way and the goo pocket and the resting orb arc turn
to face that fillet. One table, `HANDLE_ENDS`, gives each edge's two ends
their arc quarter, dot direction and pocket; the arc is written inline on
`#orb` (`--arc`). `applyInsets` reports the hot rectangles
and re-places the handles every time Rust's insets change. The carry shape carries which end holds the
handle (`near`) so the overlay keeps the dots on that end of the pill in the
hand. The orb, the dots and Alt+drag thus stay usable in the second corner of
every edge, and the pill can be dragged back out of it.

### 8.2 Colour tokens

The pill currently draws from `:root` and `:root[data-theme="light"]` in
`ui/notch.html` (about thirty custom properties, several of them dead). Version
0.2.0 replaces that palette with a named token list chosen by PerfNotch. The
names are short and stable; they are the only names accepted in colour themes
and in `.tokens.json` files.

| Token | Role in the pill | Dark default | Light default |
|---|---|---|---|
| `background` | Fill of the pill, fillets, the folded pill and the orb disc (was `--pill`) | `#000000` | `#f5f5f7` |
| `border` | Outline of the pill and fillets, orb contour (was `--edge`) | `#2e2e2e` | `#d2d2d7` |
| `border_rest` | Outline of the folded pill (was `--rest-edge`); at least 3:1 against `background` | `#5c5c5c` | `#86868b` |
| `hole` | Centre disc of each ring, gap behind the arc (was `--hole`) | `#2a2a2a` | `#ffffff` |
| `track` | Ring track (was `--track`) | `#303030` | `#d6d6d6` |
| `ok` | Ring arc below the warning threshold (was `--ample`) | `#00ff88` | `#00a356` |
| `warning` | Ring arc from the warning threshold (was `--watch`) | `#ff9f0a` | `#c77700` |
| `critical` | Ring arc from the critical threshold (was `--crit`) | `#ff3f00` | `#ff3f00` |
| `text` | Reading in the ring, card title and card value (was `--ink`) | `#ffffff` | `#1d1d1f` |
| `text_secondary` | Card detail values and orb glyph (was `--ink-2`) | `#e8e8ea` | `#1d1d1f` |
| `text_muted` | Ring labels and card detail keys (was `--ink-dim`) | `#808080` | `#6b6b6b` |
| `card` | Fill of the detail card and its tail | `#0a0a0a` | `#ffffff` |
| `card_rule` | Separator lines inside the card | `#1e1e1e` | `#e8e8ec` |
| `glass` | Base tint of the Frosted Glass material (8.5) | `#1c1c22` | `#ffffff` |
| `glass_shine` | Highlight colour of the Frosted Glass material (8.5) | `#ffffff` | `#ffffff` |

Token names, roles and the Default theme's values are fixed. The
`glass`/`glass_shine` defaults and the five preset palettes keep the same 15
names.

Rules:

- **Every token is an opaque colour** in `#rrggbb` form. A theme file with a
  non-opaque colour is read for its hex value; the alpha value is ignored and
  reported as a warning. Transparency is controlled by the pill opacity
  settings (8.4), not by tokens.
- Every theme carries **two palettes**, one for dark and one for light, and both
  must declare the same 15 tokens. A palette test replaces the current
  `both_palettes_declare_the_same_names` test.
- The palette is applied at runtime. The notch page already re-reads its
  colour constants through `readPalette()` when the resolved light/dark mode
  changes (`applyTheme`). The new `palette` event follows the same path: set
  the CSS variables from the token map, call `readPalette()`, then redraw the
  rings and the open card.
- The **Border colour** and **Border opacity** settings become an optional
  override called **Custom border** (default: off, the theme's `border` and
  `border_rest` tokens are used). `applyBorderStyling()` only uses the chosen
  colour and opacity when Custom border is on (both edges take the chosen
  colour, the folded edge at 1.25 times the opacity); with the theme border,
  the two colour and opacity settings have no effect. Either way the outline
  colours are faded by the pill opacity (8.4) into `--edge-open` and
  `--edge-folded`, and `--edge` / `--rest-edge` switch between them. The orb
  and the move dots read `--handle-fill` / `--handle-edge`, which stay
  unfaded.
- **Visible change on the Default theme**: today the default config
  (`#ffffff`, 15 %) overrides the palette and draws a faint white edge. With
  the theme border, Default draws the designed outline colours from the table
  (`#2e2e2e`/`#5c5c5c` dark, `#d2d2d7`/`#86868b` light, folded edge at 3:1 or
  more). This is intended and must be checked on screen on dark and light
  wallpapers.
- **Migration** of the border settings is described in 8.8: factory-default
  border configs move to the theme border; any customised border is kept.
- **Adaptive pill** compares the screen behind the pill with the two opaque
  default pills (black and `#f5f5f7`). It only runs when the Default theme,
  the Standard material and both opacities at 100 % are in use. When one of
  these conditions is not met, adaptive behaviour is **suspended**, not
  switched off: the saved `adaptive_pill` value is kept, the switch is
  disabled with a hint that names the reason, and the behaviour resumes as
  soon as all three conditions are met again. Sections 8.4 and 8.5 refer to
  this rule.
- Dead CSS properties are removed in the same change (`--card-line`, `--bar`,
  `--ink-3`, `--ink-4`, `--btn`, `--btn-line`, `--btn-hover`,
  `--btn-line-hover`).

### 8.3 Themes: model, storage and presets

A **theme** is: a stable id, a display name, a built-in flag, a dark palette
and a light palette (15 tokens each).

- Built-in themes are compiled into the application and are read-only:
  **Default** plus five colour presets: **Amber**, **Ocean**, **Forest**,
  **Lavender** and **OLED**. Each preset comes with a dark and a light palette
  that keep text readable and ring colours distinct from the pill.
- Custom themes (created in Settings or imported) are stored in
  `%APPDATA%\PerfNotch\themes.json`: a versioned JSON list of themes with the
  same fields. This file is separate from `config.json` so an import never
  touches the other settings.
- Custom theme ids are generated (`c-<8 hex>`) and never change, including on
  rename, so `config.json` can reference them safely.
- `config.json` gets `theme_id` (default `"default"`). An unknown or deleted id
  falls back to `default`.
- The existing Light/Dark/System choice still decides which of the two palettes
  is drawn, for every theme.
- Built-in presets can be tried immediately; to change one, **Duplicate**
  creates an editable copy first.

**Themes tab layout**

- Top group: **Theme** (System / Light / Dark), unchanged behaviour.
- Theme list: cards or rows with a small preview swatch (pill fill, border,
  three ring colours) and the theme name; the active one is highlighted.
- Buttons: **Import**, **New custom theme** (copy of the active theme).
- Per theme: **Edit** (custom only), **Duplicate**, **Rename** (custom only),
  **Export**, **Delete** (custom only, with confirmation; deleting the active
  theme selects Default).

**Custom theme editor**

- Opens in place of the list (back arrow returns to it). Fields are grouped:
  Pill (background, border, border_rest), Card (card, card_rule), Rings (hole,
  track, ok, warning, critical), Text (text, text_secondary, text_muted), Glass
  (glass, glass_shine).
- One colour picker per token, with its hex value shown and editable.
- Every change is sent to the pill at once (short debounce), even before it is
  saved: the pastille is open beside Settings (8.6) and shows the draft.
- **Save** writes `themes.json` and makes the draft the active palette;
  **Cancel** discards the draft and the pill returns to the saved palette.
  Closing Settings with an unsaved draft discards it.
- Values are validated as `#rrggbb`; an invalid hex field keeps its last valid
  colour and shows a small error.
- A contrast hint appears when `border_rest` or `text` looks too weak against
  `background` (informative only; the user may still save).

### 8.4 Pill opacity

Two settings, in the Notch tab:

- **Folded pill opacity**: 0–100 %, default 100 %.
- **Unfolded pill opacity**: 0–100 %, default 100 %.

Both are whole percentages, stored as `pill_opacity_folded` and
`pill_opacity_unfolded` in `config.json` (0.0–1.0, rounded to 0.01). They are
also displayed in the same row style as the existing border opacity slider.

- Opacity applies to the **surfaces and their outlines**: pill fill and
  fillets, the folded pill, the detail card and its tail, plus the pill
  border, fillets, the resting edge, the glass rim and the glass drop shadows
  — they fade together so no contour is left behind when the opacity is
  lowered. Text, rings and icons keep their own colours and stay crisp, and the
  orb and move dots keep unfaded control colours. It is implemented on the
  computed fill and outline colours (for example with `rgba()` built from the
  token hex), so the SVG contour fill and the radial-gradient fillets follow
  the same value.
- The folded value applies while the notch is folded (Show on hover rest,
  full-screen fold); the unfolded value applies to the open notch and its card.
- Defaults at 100 % keep the current look exactly.
- A hint under 50 % warns that the pill may become hard to read.
- Adaptive pill is suspended while either value is below 100 % (see 8.2).
- If Settings is in preview mode (8.6), the unfolded value is what the user
  sees; the folded value is visible when hovering or when preview ends.

### 8.5 Frosted Glass

The **Material** tab holds the material choice: **Standard** (default, current
look) and **Frosted Glass**.

Frosted Glass is the pill, its two fillets, the detail card and its tail seen as
glass over the desktop. It has two layers.

**Desktop blur (Windows 11, native).** CSS cannot blur what is behind a
transparent window, so `glass.rs` puts a `Windows.UI.Composition` host
backdrop brush (`CreateHostBackdropBrush`) under the notch window's WebView
and marks the window with `DWMWA_USE_HOSTBACKDROPBRUSH`. The Windows
compositor then blurs the desktop behind the window, clipped to the exact
glass shapes: the pill with its concave fillets (one Direct2D path, rebuilt
only when the outline changes), the rounded detail card and its curved tail.
The notch page measures its surfaces in physical pixels and sends them with
`set_glass_scene`; while the pill folds or unfolds it sends the clip-path's
rounded rectangle on every frame of the 360 ms motion, so the blurred shape
follows the visible glass. The scene is emptied while the notch is carried or
hidden, and on the Standard material. When the host backdrop is unavailable
(Windows 10, Windows transparency effects off, composition failure) the scene
is ignored, the CSS layer stands alone and the reason is logged.

**Glass layers (CSS, over the blur and alone without it).** The native layer
supplies the blur only; the colour of the glass and the light on its edges are
drawn here. Apple's glass material is not a flat frosted tint: its body stays
clear enough to show the blurred colours, and its edges carry a specular band
that is bright where the edge faces the light and dim on the far side, a dark
inner bend where the glass curves away from the light, and a highlight that
follows movement. `HostBackdropBrush` cannot bend the desktop at the rim, so
the bevel and the dark bend stand in for that refraction.
- Surface fill: the theme's `glass` token at a built-in translucency (about
  50 %), multiplied by the pill opacity setting. The tint is fixed: the native
  layer cannot read the backdrop's brightness, so legibility over bright or
  busy content rests on the theme's tint and the blur, not on an automatic
  luminosity adjustment.
- Light on the glass: a diagonal specular sheen from `glass_shine` (about 38 %
  alpha at the top-left with a soft body, fading to nothing around the
  middle), a soft corner bloom, a cool bounce at the bottom-right, and a soft
  glint that follows the pointer over the surface under it (it fades out when
  the pointer leaves the glass). The glint is a true circle whatever the
  surface's aspect ratio: a radial gradient with an explicit circular radius
  instead of a percentage ellipse. On the CSS surfaces its radius is 0.85 ×
  the pill thickness on the pill (46 % alpha) and 64 px on the card (34 %
  alpha); in the SVG contour modes `pillGlintGrad` is a `userSpaceOnUse`
  radial gradient with the same circle as the CSS pill: radius 0.85 × the
  pill thickness, 46 % alpha, fading to zero at 70 % of the radius. The glint
  keeps the same size and strength when Borders anti-aliasing switches between
  SSAA and Vector SVG, and stays round through the edge transform. On the
  Settings window
  the circle is 220 px at 15 % alpha, deliberately fainter and broader than on
  the pill; its centre is computed from the rounded card's own rectangle so
  the highlight sits under the pointer. The bevel mimics a curved edge: a bright band
  along the lit top-left rim fading to a dim rim at the bottom-right, a dark
  inner bend at the bottom-right and a slightly brighter outer rim. The
  fillets take the same rim and fill.
- Card: same glass fill and light, with a soft drop shadow to lift it off
  the desktop. Tail and folded resting pill: same glass fill and sheen; the
  folded pill also takes the rim, the highlight and a soft drop shadow, and in
  the SVG contour modes the drop shadow follows the contour shape.
- Lowering pill opacity fades the fill, the sheen, the bevel, the rim and the
  glint together; text, rings and icons stay crisp.
- Rings, labels, text and the orb keep their tokens and geometry; nothing moves
  or changes size.
- Works in every border/antialiasing mode, including the SVG contour modes,
  where the glass fill, sheen, dark bend, bevel, glint and rim are clipped to
  the contour shape and the drop shadow follows the contour.
- No `backdrop-filter` on the page: in WebView2 it only blurs page content, not
  the desktop behind a transparent window. The desktop blur is the native
  composition layer above.
- No idle work: the scene is only sent when the shapes actually change, not on
  each reading; during the fold it is sent for the frames of that motion only.
- The `glass` values of the presets are chosen so the text tokens keep enough
  contrast in glass as well as in Standard.
- Adaptive pill is suspended with Frosted Glass (see 8.2).
- **Cursor glint toggle**: the pointer glint is on by default and can be
  turned off with **Cursor glint** in the Material tab (8.1, `glass_glint`
  in 8.8). Off keeps the static sheen and rim, removes the pointer highlight
  on the notch glass and the Settings glass, and leaves the glass still.
- **Frosted Glass everywhere**: when the material is Frosted Glass it also
  applies to the Settings window and to the carried notch. The Settings
  window stays transparent (`html.glass` / `body.glass`), attaches the same
  native host backdrop blur (`glass::attach`) and sends one rounded-rectangle
  glass scene, the rounded card inside the window margin (8.6), while the
  glass material is on (empty on Standard). Its page draws the same translucent tint, sheen, rim and pointer
  glow over the blur. The temporary carry overlay (`carry.html`) takes the
  theme tokens and the CSS glass layer (fill, sheen, rim, opacity) and scales
  its rings with the pill size; it has no native host backdrop, so the
  desktop behind it stays sharp while the pill is dragged. The orb and the
  move dots beside the settings button also follow the material and the theme.
- **Themes everywhere**: the active theme (including a custom theme or a
  draft previewed from the editor) applies to the Settings window and to
  the carried notch. `settings.html` listens to `palette` and reads
  `get_palette`, maps the 15 tokens to its own surface, text, accent, dialog
  and glass variables; `carry.html` writes the same 15 tokens on its root.
- **Native blur withheld at 0 %**: when the active pill opacity is 0, the
  page sends an empty glass scene, so the blurred patch does not keep showing
  the pill's silhouette after the fill and outlines have faded out.

**Evaluated and not used: rust-glass.** [rust-glass](https://github.com/MasterKPG/rust-glass)
(0.4.0) was considered for this material. It is a GPU UI framework (wgpu, winit,
its own event loop and widgets), not an effect library that a WebView2 page or
a Tauri window can call: it has no desktop capture or transparent-window
option, and its loop cannot share Tauri's. Its glass blurs and refracts the
scene that rust-glass draws in its window (a gradient, an image), not the
Windows desktop behind it, and its renderer cannot yet run inside another app
(roadmap v0.7). Using it would mean rewriting the pill, rings, card and pointer
handling as a separate native GPU window, which is outside the scope of 0.2.0.
The CSS layers and the native host backdrop above are the 0.2.0 implementation.

### 8.6 Settings preview: the pill stays open

While the Settings window exists, the notch stays open so colour, opacity,
material and animation changes can be seen live.

- **Activation**: when the Settings window is built and when it is shown again,
  Rust sends `settings_preview: true` to the notch page. When the Settings
  window is destroyed (closed), it sends `settings_preview: false`.
- While preview is active:
  - the notch is unfolded (`setFolded(false)`) and the auto-fold timer never
    runs (`foldAllowed` is false);
  - `notch_pointer` leaving the notch does not fold it;
  - full-screen folding (`fold_for_full_screen`) is suspended;
  - if **Show** is **Hide**, the notch window is shown temporarily; if **Show
    on hover** is selected, it stays open instead of resting as the folded pill.
- Preview forces the pill open only. It does not force a detail card open, and
  it does not change clicking or hovering rings.
- **When Settings closes**, preview ends: the Show setting, hover fold,
  full-screen fold and the folded pill opacity are applied again. With Hide,
  the window returns to hidden.
- If a carry (moving the pill) is in progress when Settings opens, preview
  applies as soon as the pill lands.
- Clicking the orb or launching the app again while Settings is already open
  only brings the Settings window to the front; preview stays on.
- The notch window keeps its normal always-on-top and click-through
  behaviour; only the folding decisions are suspended.

**Window chrome.** The Settings window is an app window with clean rounded
edges, not a framed rectangle:

- It is transparent in every material, with a 14 px logical margin
  (`--win-gap`) around the rounded card `#app` (12 px radius, `--win-r`). The
  card carries its own soft drop shadow in CSS; the DWM shadow is off
  (`.shadow(false)`) because it would frame the transparent window rectangle.
  `settings_size` and `min_inner_size` add 2 × 14 px to the card (card at most
  800 × 600 logical px, leaving room for the shadow in the work area).
  `SHADOW_PAD` is the only owner of that margin: a script injected at window
  creation writes it on the page's root as `--win-gap`, so the card inset, the
  glass scene and the toast use the number the window size is built from (the
  CSS 14 px value is the fallback). One `--card-shadow` holds the drop shadow
  for both materials; Frosted Glass adds its rim layers on top of it. The
  window is not maximizable (`.maximizable(false)`): maximized, that margin
  would show as a floating card with empty bands on every screen edge.
  Resizing still works, and the card and the glass scene follow the size;
  Tauri's title-bar drag region asks whether the window is maximizable, so
  double-clicking it cannot maximize the window either.
- The card's rim is soft: a 1 px inner ring at 36 % (`glass_shine`), a 55 % top
  line and a 36 % dark bottom line, over an outer dark hairline and the drop
  shadow, so no bright square edge shows in Frosted Glass.
- The scrolling pane and the import dialog use a slim WebKit scrollbar
  without arrow buttons (`::-webkit-scrollbar`, no `scrollbar-width`), so no
  arrowed bar from the browser shows. Dialogs and the toast stay inside the card
  (`.modal-backdrop` and `#toast` are offset by the margin).
- The Frosted Glass scene is the card's rounded rectangle, with its corner
  radius read from the page (`settingsGlassScene`), so the native blur stops
  at the rounded edge.
- **App window, not a browser page.** The WebView2 right-click menu (Back,
  Refresh, Save as, Print, Inspect), DevTools, the status bar, zoom control and
  the browser accelerator keys (Ctrl+R, F5, Ctrl+P, F12) are switched off in
  `harden()` through `ICoreWebView2Settings` and `ICoreWebView2Settings3`
  (`SetAreDefaultContextMenusEnabled`, `SetAreDevToolsEnabled`,
  `SetIsStatusBarEnabled`, `SetIsZoomControlEnabled`,
  `SetAreBrowserAcceleratorKeysEnabled`; `webview2-com` 0.38 over the same
  `windows-core` 0.61 as Tauri), together with `.devtools(false)`. `harden()`
  runs when the window is built and again when the page reports ready. The
  page also cancels `contextmenu` and the same key combinations itself, so the
  two guards hold each other up.

### 8.7 Animations

Animations are driven by the motion already present in the notch page (CSS
clip/transform transitions and the Web Animations API for tab entry, press and
orb motions). Version 0.2.0 makes them configurable.

**Global controls** (Animations tab):

- **Animations** switch, default on. Off means every motion is instantaneous,
  as if reduced motion were on.
- **Style**: `Fade`, `Slide`, `Bubble`, `Soft` (fade + slide). Default `Soft`.
- **Duration**: 100–600 ms, default 300 ms.
- **Intensity**: 0–100 %, default 55 %. It sets the travel distance of Slide
  and the overshoot of Bubble; ignored by Fade.
- **Reset animations**: restores the defaults above and switches every
  per-event Custom switch off, so all events follow the global values again.

The global controls set every event at once. **Per-event overrides.** Five
events, each with a **Custom** switch: off (the default) follows the global
style, duration and intensity; on lets the user set its own values for that
event.

| Event | What it animates | Motion |
|---|---|---|
| **Notch** (`open_close`) | Unfolding and folding the pill: clip, contour, rings stagger, orb | Style-driven: Fade on opacity, Slide on the clip travel, Bubble adds a small overshoot on the folded pill, Soft combines fade and slide |
| **Detail card** (`card`) | Card and tail appearing and disappearing | Style-driven: Fade, Slide from the pill side, Bubble (small scale from 0.94 with overshoot), Soft; the exit plays the reverse faster (about 60 % of the duration) |
| **Tab switch** (`tabs`) | Rings entering after a wheel switch, and the pill resizing to the new tab when it holds a different number of rings | Style-driven, with the existing 28 ms stagger: Fade, Slide, Bubble, Soft. On a size change the pill grows or shrinks to its new width (flat edges) or height (upright edges) in the same style; the rings keep their size and are revealed or masked at the pill edge while it moves |
| **Ring values** (`rings`) | Arc going from the previous reading to the new one | Smooth interpolation of the arc length and colour. Style and intensity are not used here (their controls are hidden for this event); only the Custom switch and duration apply. Off means the arc jumps to the new value as today |
| **Threshold alert** (`alert`) | One pulse of the ring when a reading enters `warning` or `critical` | Style-driven pulse: Fade = short brightness flash; Slide = short nudge of the ring toward the screen edge; Bubble = scale to 1 + intensity·0.08 with ease-out; Soft = scale pulse plus flash. Fires only on severity increase, never every second |

**Shared rules**

- **Windows "Reduce animations"** (`prefers-reduced-motion`, and the Windows
  accessibility setting behind it) always wins: all animations are off, the
  controls stay saved but a hint says Windows disabled them.
- **Interruptible**: a new reading, tab switch, fold or card toggle cancels the
  running animation of that element and starts from its current visible value;
  nothing waits for an animation to finish.
- **No idle work**: no rAF loop or CSS animation runs while the notch is folded
  or hidden, or after a transition completes. Animations only run on state
  changes, never as a permanent loop.
- Ring interpolation runs only for rings on the visible tab and only while the
  notch is open; while folded, new readings are stored without animating.
- The tab-switch resize uses the `tabs` style, duration and intensity (Bubble adds
  a slight overshoot), is skipped while folded or at launch, and is instantaneous
  when animations are off or reduced motion is on. A tab with the same ring count
  leaves the pill still.
- Press feedback on the orb and the existing carry/goo motions keep their
  current behaviour and are only scaled by the global switch and reduced
  motion; they are not part of the per-event table.
- Animations never block pointer events: a click during a motion acts on the
  final state.

### 8.8 Configuration and storage additions

`config.json` (all fields optional on read, with defaults, so a 0.1.x config
loads unchanged):

| Field | Type | Default | Meaning |
|---|---|---|---|
| `theme_id` | string | `"default"` | Active colour theme (built-in id or custom id) |
| `pill_opacity_folded` | number | `1.0` | Folded pill surface opacity, 0.0–1.0 |
| `pill_opacity_unfolded` | number | `1.0` | Open pill and card surface opacity, 0.0–1.0 |
| `material` | string | `"standard"` | `"standard"` or `"glass"` |
| `animations` | bool | `true` | Global animation switch |
| `anim_style` | string | `"soft"` | `fade`, `slide`, `bubble`, `soft` |
| `anim_duration` | number | `300` | ms, 100–600 |
| `anim_intensity` | number | `0.55` | 0.0–1.0 |
| `anim_events` | object | `{}` | Per-event overrides: event key → `{ style, duration, intensity }`; absent means "same as global" |
| `border_follow_theme` | bool | `true` | Use theme `border`/`border_rest`; false = custom border |
| `pill_width` | number | `1.0` | Pill width multiplier on screen, 0.60–1.40, step 0.05 |
| `pill_height` | number | `1.0` | Pill height multiplier on screen, 0.60–1.40, step 0.05 |
| `glass_glint` | bool | `true` | Pointer highlight on Frosted Glass (8.5) |

- `themes.json`: `{ "version": 1, "themes": [ { "id", "name", "dark": {token: hex}, "light": {token: hex} } ] }`.
- Validation functions mirror the existing clamp helpers (opacity, duration,
  intensity, style name, material name, pill width/height via `clamp_pill_dim`:
  0.60–1.40 rounded to 0.05, non-finite to 1.0) and are unit-tested.
- Migration: configs without `border_follow_theme` follow the theme border when
  `border_color` is `#ffffff` (any case) and `border_opacity` is within 0.005
  of `0.15`; otherwise `border_follow_theme = false` and the saved values stay
  as a custom border. `border_opacity` is ignored while `border_follow_theme`
  is true.

### 8.9 `.tokens.json` import and export

The format is the native Figma variables export, as in the user's samples: a
flat object where each variable name is a key and the reserved `$extensions`
key carries the mode name.

```json
{
  "background": {
    "$type": "color",
    "$value": {
      "colorSpace": "srgb",
      "components": [0, 0, 0],
      "alpha": 1,
      "hex": "#000000"
    },
    "$extensions": { "com.figma.variableId": "VariableID:1:16" }
  },
  "$extensions": { "com.figma.modeName": "Dark" }
}
```

**Import rules**

- Ignore the top-level `$extensions` member; every other top-level member is a
  token. Read `$value.hex`; if `hex` is missing, compute it from `components`
  (sRGB, rounded). `$extensions` inside a token are ignored (`com.figma.*`,
  variable ids, scopes).
- Accept only `$type: "color"`. The alpha value is ignored; a token whose
  `alpha` is not 1 is imported at full opacity with a warning in the result.
- Token names are matched against the 15 PerfNotch tokens. Unknown names are
  ignored and listed in the import result; missing recognised tokens are filled
  from the built-in Default palette for that mode and also listed. An import
  with no recognised token, or with an invalid colour value, is refused with a
  clear message.
- A file is limited to 1 MB and 1000 top-level members; anything larger is
  refused before parsing.
- **Choosing the mode**: Figma exports one file per mode and its `modeName` is
  often just `Mode 1`. The Import dialog therefore has two file pickers,
  **Dark palette** and **Light palette**; at least one is required. A single
  file is copied into the other mode (with a notice). The `modeName` is shown
  as a hint next to each picker, not trusted.
- The theme name starts from the file name without `.tokens.json` (and without
  a trailing `.dark` / `.light`); the user can change it before confirming. A
  name already in use gets a numeric suffix.
- The imported theme appears in the list, selected as active; its data is
  written to `themes.json`.

**Export rules**

- Export writes two files into a folder chosen by the user:
  `<name>.dark.tokens.json` and `<name>.light.tokens.json` (`<name>` is the
  theme name reduced to safe file-name characters).
- Each file contains all 15 tokens with `$type: "color"`, `$value` with
  `colorSpace: "srgb"`, three rounded `components`, `alpha: 1` and `hex`, plus
  `$extensions: { "com.figma.modeName": "Dark" }` (or `"Light"`) at the root.
  No Figma variable ids are invented.
- Built-in and custom themes export the same way.
- File and folder pickers use Tauri's dialog plugin (`tauri-plugin-dialog`),
  added for this feature. The plugin is registered with
  `.plugin(tauri_plugin_dialog::init())` in `main.rs`. Import and export are
  Rust commands that open the dialog themselves (blocking dialog API); the
  pages only send the draft and receive the result, and get no file system
  access. If a picker is later called from the page, add the dialog permission
  to `windows/codenotch/capabilities/` in the same change.

### 8.10 Code touch points

- **New `src/theme.rs`**: token list, `Palette`, `Theme`, `ThemeStore`,
  built-in presets, validation, `themes.json` load/save, `.tokens.json`
  parse/serialise, and the theme commands (list, save, duplicate, rename,
  delete, select, preview draft, import, export). `main.rs` only registers them
  in `generate_handler!`.
- **`AppState` in `src/main.rs`** owns the theme state: `themes:
  Mutex<ThemeStore>` (custom themes) and `palette_preview:
  Mutex<Option<Palette>>` (the unsaved draft shown by Settings). It also gets
  the commands for opacity, material, animations and border follow-theme, and
  emits `palette` (resolved token map for the current light/dark mode or the
  draft), `pill_opacity`, `material`, `animations` and `adaptive_available` to
  the notch. `apply_theme` re-resolves the palette too. Adaptive pill gating
  lives with the existing adaptive commands.
- **`src/config.rs`**: new fields with serde defaults and clamp helpers; border
  migration.
- **`src/settings_window.rs`**: emit `settings_preview` true when the window is
  built/shown and false on `WindowEvent::Destroyed`; temporarily show the notch
  window when Show is Hide.
- **`ui/notch.html`** keeps clear internal boundaries: one palette applier
  (`applyPalette(tokens)` sets the CSS variables, then `readPalette()`, then
  redraws rings and card), one `applyOpacity()`, one `applyMaterial()`, and one
  `motion` settings object read by the animation helpers; the preview flag sits
  beside `onHover`/`fullScreen` in `foldAllowed` and `applyFullScreen`.
- **`ui/settings.html`**: seven sidebar tabs, each one `<section class="pane">`;
  existing rows are moved inside them unchanged. Themes list, editor and
  import/export UI sit in the Themes panel, with their own commented script
  section. New strings go in the existing single-line `I18N` / `I18N_MORE`
  tables (tests assert they stay on one line).
- **Structure tests** to keep with the existing HTML tests: seven sidebar tabs
  with matching `aria-controls` and panels, and no sub-tab bar; every static
  `data-i18n` key and every dynamic caption key present in all 10 language
  maps; new control ids present.
- **Tests** (Rust): token parity between palettes, validation and clamps,
  config defaults and border migration (including the 0.15 tolerance and a
  custom border kept), theme store round-trip, `.tokens.json` import (sample
  Figma structures, flat names with spaces, unknown/missing tokens, alpha
  warning, invalid input) and export round-trip, adaptive-pill gating.
- **Manual checks**: open Settings from Hide and from Show on hover; live
  theme/opacity/glass/animation changes; fold after closing Settings; every
  edge and Size; border/antialiasing modes; reduced motion; import/export with
  the user's sample files.

### 8.11 Release checklist (after implementation)

1. `cargo test` and `cargo build` pass; settings/notch checked on screen.
2. New strings present in all 10 languages; no clipped labels at 560 px.
3. Replace the icon files supplied by the user: everything referenced by
   `tauri.conf.json` under `windows/codenotch/icons/` (the `.ico`, the PNG
   sizes) and the tray icon PNG (`icons/tray-color.png`, loaded by
   `src/trayicon.rs` for `tray.rs`).
4. Update `README.md` / `INSTALL.md` (appearance features, screenshots) with
   the 0.2.0 installer name and SHA-256.
5. Bump the version to 0.2.0 in `Cargo.toml`, `tauri.conf.json` and the lock
   file; commit, tag, build the installer, publish the GitHub release.

Release status: the version is 0.2.0 in `Cargo.toml`, `tauri.conf.json` and
`windows/Cargo.lock`; the NSIS installer is built
(`PerfNotch_0.2.0_x64-setup.exe`, SHA-256
`5249268f2a2811c07236dfeebee72162ff5f12be81715f8eba5f6cf37cb2eb99`); the
supplied icons are in place; `README.md` and `INSTALL.md` are updated with the
new installer name, SHA-256 and appearance screenshots. Remaining: the manual
label check at 560 px, a full installer test (install, upgrade and uninstall),
and the commit, tag `v0.2.0` and GitHub release.

### 8.12 Suggested work order

1. Palette runtime and separate settings tabs (move existing rows, no new
   behaviour yet); update the palette test.
2. Theme model, `themes.json`, built-in presets, Themes list, custom editor,
   Settings preview (pill forced open).
3. `.tokens.json` import and export, dialog plugin.
4. Pill opacity (folded/unfolded), border follow-theme migration, adaptive-pill
   gating, Frosted Glass material.
5. Animations: global controls and per-event overrides; ring interpolation and
   threshold pulse; reduced-motion handling.
6. Translations, screenshots, docs, version 0.2.0 and release.
