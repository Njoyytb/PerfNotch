# PerfNotch

PerfNotch is a black pill docked to an edge of the Windows screen, without
administrator rights, that shows processor, memory and graphics processor
usage in three rings and, in four other tabs, network upload and download
rates and latency, NVIDIA GPU temperature, drive space (internal and external)
and battery (device battery and connected Bluetooth Low Energy devices).

The project is based on **Codenotch by vinzdg** (<https://github.com/vinzdg/codenotch>),
under the MIT license. The visual base and the behaviour of the Windows pill
(frameless transparent window always on top, placement on the four edges,
dragging along the edge, detail card, settings orb, notification area icon,
full screen) are kept.

## Indicators (v1)

| Indicator | Windows source | No admin | Measure |
|---|---|---|---|
| `cpu` | `GetSystemTimes` | yes | delta between two readings one second apart, normalized over the logical cores |
| `ram` | `GlobalMemoryStatusEx` | yes | `(total - available) / total` |
| `gpu` | PDH counters `GPU Engine(*)\Utilization Percentage`, `GPU Adapter Memory(*)\Dedicated Usage` and DXGI adapters | yes | sum of all engines, capped at 100%; dedicated video memory when available |
| `net_down` | `GetIfTable2` (`InOctets` counters of active hardware interfaces) | yes | download rate in Mb/s, ring scale by powers of ten (10 / 100 / 1,000 / 10,000); peak and total since launch in the card |
| `net_up` | `GetIfTable2` (`OutOctets`) | yes | upload rate in Mb/s, same scale; peak and total in the card |
| `net_ping` | `IcmpSendEcho` to `1.1.1.1`, on a separate thread (one request per second) | yes | latency in ms (ring full at 200 ms, orange from 50 ms, red above 150 ms); jitter and target in the card |
| `gpu_temp` | NVAPI (`nvapi64.dll`, loaded at runtime, no installation or admin rights), on a separate thread (reading about every 2 s: the driver call takes a few hundred ms) | yes | NVIDIA GPU core temperature in °C (ring full at 100 °C, orange from 70 °C, red above 85 °C); card and sensor in the card; `—` without an NVIDIA card or if the sensor does not answer |
| `disk_*` (`C:`, `D:`…) | `GetLogicalDrives`, `GetDriveTypeW`, `GetDiskFreeSpaceExW`, `DeviceIoControl(IOCTL_STORAGE_QUERY_PROPERTY)` | yes | one ring per drive, used space in % (orange from 80%, red above 90%); used, free, total and type (internal or external, NVMe, SATA, USB bus…) in the card. A drive is external if it is removable or connected over USB, SD or FireWire: an external USB SSD is therefore recognized. System drive first, then the other internal drives, then the external ones |
| `battery` | `GetSystemPowerStatus` | yes | device battery level in % (orange at 20% or less, red at 10% or less); state, power source and remaining time in the card (Windows only gives that time off AC power: on AC power, no time line is shown); `—` without a battery or without a percentage |
| `battery_bt_*` | WinRT: Bluetooth LE, GATT Battery Service (`0x180F`, level `0x2A19`) | yes | one ring per connected Bluetooth Low Energy device that exposes the battery service (scan every 20 s on a separate thread); device name in the card. Devices without this service (classic Bluetooth headsets, phones) are not listed |

The first three form the main tab (`main`), the next three the network tab
(`network`), `gpu_temp` the temperature tab (`temperature`), the drives the
storage tab (`storage`) and the battery the battery tab (`battery`). The
default colour thresholds are green below 60%, orange from 60 to 85%, red
above 85%; each indicator can set its own. If a measurement is missing, the
pill shows `—` and the ring stays empty; no value is invented (the first rate
reading only serves as a baseline, as for the CPU).

By default, a click on a ring opens its detail card (usage, cores, memory used
out of the total). A second click on the same ring closes it, and a click on
another ring moves the card there. The **Detail card** setting in
Settings > Notch switches back to hover; the choice is saved in
`config.json` (`details_on_click`).

The pill shows one tab at a time. The mouse wheel over the pill switches to the
next or previous tab (the card keeps its own scrolling and closes on a tab
change). The main tab, CPU / RAM / GPU, shows first by default; the **Default
tab** setting in Settings > Notch selects the one shown at startup
(`default_tab` in `config.json`). Changing tabs with the wheel does not change
that choice.

## Appearance (0.2.0)

Version 0.2.0 adds appearance settings in seven sidebar tabs: Notch (display,
detail card, default tab, full screen, adaptive pill, size, opacity), Material
(Standard, Frosted Glass, cursor glint), Animations, Border (border and
anti-aliasing), Position, Themes, and General.

- **Themes**: six built-in themes (Default, Amber, Ocean, Forest, Lavender and
  OLED), each with a dark and a light palette of 15 colour tokens. Custom
themes are stored in `%APPDATA%\PerfNotch\themes.json`; the Themes tab has an
  editor and `.tokens.json` import and export.
- **Opacity**: set separately for the folded pill and the open pill with its
  card.
- **Frosted Glass**: blurs the desktop behind the pill, the card and Settings.
  Adaptive pill is suspended while Frosted Glass is active.
- **Animations**: a global style, duration and intensity, with per-event
  overrides; Windows reduced motion turns them off.

## Contract and registry

Each indicator implements `Indicator` and returns a `Reading`
(`src/indicators/mod.rs`):

- `value: Option<f64>`, `max`, `unit`, `text`
- `severity: normal | warning | critical` (computed from thresholds, 60 / 85 by default)
- `details: Vec<Detail>` (label, value), `tab`, `thresholds`, `needs_admin`, `description`

The single registry is `Registry::active()` in `src/indicators/mod.rs`. Tabs are
listed in `TABS` (`main`, `network`, `temperature`, `storage`, `battery`,
`main` first); each indicator names its tab with `Indicator::tab()` (`main` by
default). Indicators that follow plugged-in hardware (drives, Bluetooth
devices) come from dynamic groups (`DynamicGroup`) queried on every cycle: a
drive or device that appears or disappears adds or removes its ring without a
restart. The interface (`ui/notch.html`, `ui/settings.html`, `ui/carry.html`)
hard-codes no indicator and no tab: it only draws what the registry's JSON
snapshot sends (identifier, label, tab, text, value/max, severity, details)
and the `get_tabs` list. Adding an indicator means creating a file in
`src/indicators/` and adding it to the registry.

A dummy indicator `disque` (`src/indicators/disque.rs`, compiled for tests only)
is added to the registry in
`the_dummy_indicator_joins_the_registry_without_touching_the_interface`, which
also checks that no indicator name appears in the pages.

## Build and run

Requirements: stable Rust and WebView2 (present by default on Windows 11).

```sh
cd windows/codenotch
cargo build
cargo test
cargo run
```

To build the Windows installer, run `npx --yes @tauri-apps/cli@2 build` (requires
Node.js); the installer is written to `windows/target/release/bundle/nsis/`.

The configuration is saved in `%APPDATA%\PerfNotch\config.json`.
The right-click menu of the pill offers only **Quit**. The notification area
icon menu lists the indicators, **Settings…** and **Quit PerfNotch**.

## License

MIT — see [`LICENSE`](LICENSE). Based on Codenotch by vinzdg
(<https://github.com/vinzdg/codenotch>), MIT.
