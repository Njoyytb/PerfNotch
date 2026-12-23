# PerfNotch

A performance pill for Windows, based on **Codenotch by vinzdg**
(<https://github.com/vinzdg/codenotch>), under the MIT license.

The pill docks to an edge of the screen and shows the state of the PC in five
tabs: Main (CPU, RAM, GPU), Network (download and upload rates, and ping),
Temperature (NVIDIA GPU), Storage (internal and external drives) and Battery
(device battery and connected Bluetooth Low Energy devices). No administrator
rights are needed.

The application builds and runs on Windows only.

## Download and install

Download the latest installer from the
[Releases page](https://github.com/Njoyytb/PerfNotch/releases/latest).
For a step-by-step walkthrough with screenshots, see [`INSTALL.md`](INSTALL.md).

- Windows 10 or 11, 64-bit. WebView2 is present by default on Windows 11; the
  installer adds it when it is missing.
- The installer is not code-signed yet: see
  [SmartScreen / false positives](#smartscreen--false-positives).
- No administrator rights are needed.

## Start with Windows and updates

PerfNotch starts automatically when you sign in to Windows. To change this,
open the settings (orb under the pill), go to **General**, and switch **Start
with Windows** on or off. The switch writes or removes one value in the
current user's `Run` registry key
(`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) and needs no
administrator rights.

Automatic updates are **off by default**. When **Automatic updates** is on
(Settings > General > Updates), PerfNotch checks GitHub Releases 20 seconds
after startup and then every 24 hours. If a newer stable version exists, it
downloads the Windows installer, checks its SHA-256 hash against the digest
that GitHub publishes for the release asset, runs the installer silently and
restarts on the new version. **Check now** runs the same check at any time,
even when automatic updates are off. Drafts and pre-releases are skipped.

## SmartScreen / false positives

Windows SmartScreen and some antivirus engines can flag the unsigned
installer as a false positive. In the SmartScreen window, choose **More info**,
then **Run anyway**.

- Installer of release v0.1.1 (`PerfNotch_0.1.1_x64-setup.exe`) SHA-256:
  `5edb4b0d58b989d61c73a079eec509fdaa9872ae7565172e210103fd04da743b`
- Source code: <https://github.com/Njoyytb/PerfNotch>
- Build command, in `windows/codenotch`:

```sh
npx --yes @tauri-apps/cli@2 build
```

## Screenshots

| Main tab | Network tab | Temperature tab |
| --- | --- | --- |
| <img src="docs/images/demo/main.png" width="300" alt="Main tab with the CPU detail card open"> | <img src="docs/images/demo/network.png" width="300" alt="Network tab with the ping detail card open"> | <img src="docs/images/demo/temperature.png" width="300" alt="Temperature tab with the GPU detail card open"> |

Settings window (Appearance tab):

![PerfNotch Settings, Appearance tab](docs/images/demo/settings-appearance.png)

## Structure

- `windows/codenotch/`: Rust + Tauri 2 (WebView2) application, icons and HTML
  pages of the interface.
- `windows/Cargo.toml`: Cargo workspace and release profile.
- `specification.md`: the original v1 specification.

Detailed documentation: [`windows/codenotch/README.md`](windows/codenotch/README.md).

## Build and run

Requirements: stable Rust and WebView2 (present by default on Windows 11).

```sh
cd windows/codenotch
cargo build --release
cargo test
cargo run
```

To build the Windows installer, run `npx --yes @tauri-apps/cli@2 build` in
`windows/codenotch` (requires Node.js); the installer is written to
`windows/target/release/bundle/nsis/`.

## License

MIT — see [`LICENSE`](LICENSE). Based on Codenotch by vinzdg
(<https://github.com/vinzdg/codenotch>), MIT. The original Windows port carries
its own MIT license: [`windows/LICENSE`](windows/LICENSE) and
[`windows/codenotch/LICENSE`](windows/codenotch/LICENSE).
