# Installation guide

This guide shows how to install PerfNotch 0.2.0 on Windows 10 or 11 (64-bit).
The screenshots were taken on Windows 11 with the English installer.

## 1. Download the installer

Download `PerfNotch_0.2.0_x64-setup.exe` from the
[Releases page](https://github.com/Njoyytb/PerfNotch/releases/latest).

The installer is not code-signed yet. If Microsoft Defender SmartScreen shows
a warning, click **More info**, then **Run anyway**. The SHA-256 hash of the
v0.2.0 installer is
`5249268f2a2811c07236dfeebee72162ff5f12be81715f8eba5f6cf37cb2eb99`.

## 2. Welcome

Double-click `PerfNotch_0.2.0_x64-setup.exe`. The setup wizard opens on the
welcome page. Click **Next >**.

![Welcome to PerfNotch Setup](docs/images/install/1-welcome.png)

## 3. Install location

Setup installs PerfNotch for the current user in `%LOCALAPPDATA%\PerfNotch`
(`C:\Users\<you>\AppData\Local\PerfNotch`) and needs about 8 MB of disk
space. No administrator rights or restart are needed. Click **Next >** to keep
this folder, or **Browse...** to choose another one.

![Choose Install Location](docs/images/install/2-location.png)

## 4. Installation

Setup copies the files (`perfnotch.exe` and `uninstall.exe`) while the
progress bar fills. The page then shows **Installation Complete — Setup was
completed successfully.** Click **Next >**.

![Installation Complete](docs/images/install/3-complete.png)

## 5. Finish

Two options are checked by default:

- **Run PerfNotch**: starts the app when you click **Finish**.
- **Create desktop shortcut**: adds a PerfNotch shortcut to the desktop and
  to the Start menu.

Click **Finish**.

![Completing PerfNotch Setup](docs/images/install/4-finish.png)

## 6. After installation

The pill docks to the top edge of the screen and shows the Main tab (CPU,
RAM, GPU). On a fresh install it rests as a small pill: move the pointer to it
to open it. Scroll the mouse wheel over the pill to switch tabs, click a ring
to open its detail card, and click the small orb under the pill to open the
settings.

If the pill does not appear, start PerfNotch from the desktop shortcut or
from the Start menu.

## Start with Windows and automatic updates

PerfNotch starts with Windows by default. To turn this off or on, open the
settings (orb under the pill), go to **General**, and switch **Start with
Windows**. The switch writes or removes one value in the current user's
`Run` registry key; no administrator rights are needed.

Automatic updates are off by default. To turn them on, open **General** and
switch **Automatic updates** on. PerfNotch then checks GitHub Releases at
startup and every 24 hours, downloads the newer installer, verifies its
SHA-256 hash against the one published by GitHub, installs it silently and
restarts on the new version. Use **Check now** to look for a newer version at
any time, even with automatic updates off. The result appears under the
button.

## Reinstall or remove PerfNotch

If PerfNotch is already installed, running the installer again shows an
**Already Installed** page: choose **Add/Reinstall components** to reinstall
it, or **Uninstall PerfNotch** to remove it.

To uninstall, open **Settings > Apps > Installed apps** in Windows, select
**PerfNotch** and click **Uninstall** (or run `uninstall.exe` from the install
folder). The uninstaller asks whether to keep your settings:

- Leave **Delete the application data** unchecked to keep your settings and
  log file in `%APPDATA%\PerfNotch`.
- Check it to delete them as well.

Click **Uninstall**. If PerfNotch is running, a prompt asks you to click
**OK** so the uninstaller can close it. Click **Close** on the last page.

![PerfNotch Uninstall](docs/images/install/uninstall.png)

## Troubleshooting

- **"Windows protected your PC"**: the installer is unsigned. Click
  **More info**, then **Run anyway**; see
  [SmartScreen / false positives](README.md#smartscreen--false-positives)
  for the SHA-256 hash.
- **The app does not start**: install the Microsoft Edge WebView2 Runtime
  (present by default on Windows 11); the installer adds it when it is
  missing.
- **Change the language**: the app follows the Windows language by default.
  Open the settings (orb under the pill), go to **General**, and change
  **Language**.
