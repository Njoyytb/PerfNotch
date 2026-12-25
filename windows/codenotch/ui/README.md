# PerfNotch UI

WebView2 interface of PerfNotch, in plain HTML, CSS, SVG and JavaScript.

## Pages

- **notch.html**: main pill. It draws one ring per indicator from the JSON
  snapshot of the Rust registry (`get_indicators`, event `indicators`):
  percentage in the centre, short label below, colour by severity
  (`normal` / `warning` / `critical`), empty ring and `—` when the measurement
  is missing. The detail card shows the label, the text and the detail lines
  provided by the snapshot; by default it opens on a click on a ring (second
  click to close it, click on another ring to move it there), and the
  `details_on_click` setting makes it open on hover instead. Tabs come from
  `get_tabs` and from the `tab` field of each snapshot: the mouse wheel over
  the pill switches from one tab to the other, and the tab shown at startup
  follows `ui_flags.default_tab` (the "Default tab" setting). Tabs and their
  rings (including one per drive or per Bluetooth device) are entirely driven
  by the registry data. No indicator and no tab is named or styled in the page.
  The pill mechanics are kept: four edges, dragging along the edge (Alt + drag
  or grip dots), settings orb, "Show on hover" fold, full-screen mode,
  anticipation and border styles.
- **settings.html**: settings in seven sidebar tabs: Notch (display, detail
  card, default tab, full screen, adaptive pill, size, opacity), Material
  (Standard, Frosted Glass, cursor glint), Animations, Border (border and
  anti-aliasing), Position (edge, screen, recentre), Themes (theme list and
  editor) and General (notification area icon, language, updates, version,
  data folder, credit to Codenotch).
- **carry.html**: overlay drawn while the pill is dragged along the edge of the
  screen; it uses the same cells and the same palette as `notch.html`.

## Anti-aliasing and border

The page settings apply to both pages:

- **Borders anti-aliasing** (`antialias_border`): `off`, `subpixel`, `vector`
  (continuous SVG outline), `ssaa` (4x), `ssaa8x` (8x), `ultra`.
- **Content anti-aliasing** (`antialias_internal`): `off`, `subpixel`, `ssaa`,
  `ssaa8x`, `ultra`.
- **Border thickness**: 0 to 3 px (`--edge-w`).
- **Border opacity**: 0 to 100%.
- **Border colour**: colour of `--edge` and `--rest-edge`.
- **Open edge**: the side of the pill against the screen edge has no line.

## Palette and tests

`notch.html` defines two palettes (`dark` and `light`) with exactly the same
variable names; `main.rs` checks that they declare the same names and that the
design widths (`DESIGN_W_UPRIGHT=360`, `DESIGN_W_FLAT=650`) match the Rust
windows. The registry test checks that no indicator name is hard-coded in
`notch.html`, `settings.html` or `carry.html`.
