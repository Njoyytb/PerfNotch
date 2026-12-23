# Performance pill for Windows — specification

> Note: this is the original v1 brief, kept for history. The shipped app has
> five tabs (CPU, RAM, GPU, network, temperature, storage, battery) and an
> installer. Where this brief and the READMEs differ, the READMEs describe the
> application as it is.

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

> Read `cahier-des-charges.md`. We start from the Windows port of Codenotch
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
