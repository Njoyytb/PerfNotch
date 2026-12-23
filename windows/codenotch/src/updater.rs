//! Automatic updates from GitHub Releases: check the latest release, download its Windows
//! installer, verify the SHA-256 that GitHub publishes for the asset, then run it silently.
//! The installer restarts PerfNotch when it is done (`/R`).

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub const REPO: &str = "Njoyytb/PerfNotch";
const API_LATEST: &str = "https://api.github.com/repos/Njoyytb/PerfNotch/releases/latest";
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(20);
const CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_INSTALLER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_RELEASE_BYTES: u64 = 1024 * 1024;
const USER_AGENT: &str = concat!("PerfNotch/", env!("CARGO_PKG_VERSION"));

/// What Settings shows about the last check. `state` is "idle", "checking", "up_to_date",
/// "downloading", "installing" or "error".
#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    pub state: &'static str,
    pub version: Option<String>,
    pub message: Option<String>,
}

static STATUS: Mutex<UpdateStatus> = Mutex::new(UpdateStatus {
    state: "idle",
    version: None,
    message: None,
});
static BUSY: AtomicBool = AtomicBool::new(false);
/// Set when the setting is switched on, so the next check does not wait for the daily one.
static WAKE: AtomicBool = AtomicBool::new(false);

/// One newer release whose installer can be downloaded and verified.
#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub name: String,
    pub url: String,
    /// Lowercase hex SHA-256 of the installer, as GitHub reports it.
    pub digest: String,
}

fn publish(app: &AppHandle, state: &'static str, version: Option<String>, message: Option<String>) {
    let status = UpdateStatus { state, version, message };
    *crate::lock_or_recover(&STATUS) = status.clone();
    let _ = app.emit("update_status", &status);
}

#[tauri::command]
pub fn get_update_status() -> UpdateStatus {
    crate::lock_or_recover(&STATUS).clone()
}

#[tauri::command]
pub fn get_auto_update(app: AppHandle) -> bool {
    let st = app.state::<crate::AppState>();
    let c = crate::lock_or_recover(&st.cfg);
    c.auto_update
}

#[tauri::command]
pub fn set_auto_update(app: AppHandle, on: bool) -> bool {
    {
        let st = app.state::<crate::AppState>();
        let mut c = crate::lock_or_recover(&st.cfg);
        c.auto_update = on;
        crate::config::save(&c);
    }
    crate::applog(&format!("automatic updates: {on}"));
    if on {
        WAKE.store(true, Ordering::SeqCst);
    }
    on
}

/// A manual check from Settings: it runs even while automatic updates are off.
#[tauri::command]
pub fn check_for_updates(app: AppHandle) {
    std::thread::spawn(move || run_check(&app));
}

fn auto_update_enabled(app: &AppHandle) -> bool {
    let st = app.state::<crate::AppState>();
    let on = crate::lock_or_recover(&st.cfg).auto_update;
    on
}

/// The daily check, and the first one shortly after startup.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || {
        let mut next_due = Instant::now() + FIRST_CHECK_DELAY;
        loop {
            if auto_update_enabled(&app) && Instant::now() >= next_due {
                run_check(&app);
                next_due = Instant::now() + CHECK_INTERVAL;
            }
            std::thread::sleep(Duration::from_secs(1));
            if WAKE.swap(false, Ordering::SeqCst) {
                next_due = Instant::now();
            }
        }
    });
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build()
        .into()
}

fn run_check(app: &AppHandle) {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    publish(app, "checking", None, None);
    match check_and_install(app) {
        Ok(Some(version)) => crate::applog(&format!("update: installing {version}")),
        Ok(None) => {
            crate::applog("update: PerfNotch is up to date");
            publish(app, "up_to_date", None, None);
        }
        Err(e) => {
            crate::applog(&format!("update: {e}"));
            publish(app, "error", None, Some(e));
        }
    }
    BUSY.store(false, Ordering::SeqCst);
}

fn check_and_install(app: &AppHandle) -> Result<Option<String>, String> {
    let agent = agent();
    let Some(rel) = latest_release(&agent, env!("CARGO_PKG_VERSION"))? else {
        return Ok(None);
    };
    crate::applog(&format!("update: version {} is available", rel.version));
    publish(app, "downloading", Some(rel.version.clone()), None);
    let path = download(&agent, &rel)?;
    publish(app, "installing", Some(rel.version.clone()), None);
    launch_installer(&path, &rel.version)?;
    Ok(Some(rel.version))
}

fn latest_release(agent: &ureq::Agent, current: &str) -> Result<Option<Release>, String> {
    let mut response = agent
        .get(API_LATEST)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("GitHub did not answer: {e}"))?;
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_RELEASE_BYTES)
        .read_to_string()
        .map_err(|e| format!("could not read the GitHub answer: {e}"))?;
    parse_release(&body, current)
}

/// A newer stable release in `json`, or None when the latest release is this version or older.
pub fn parse_release(json: &str, current: &str) -> Result<Option<Release>, String> {
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("GitHub sent invalid JSON: {e}"))?;
    if v.get("draft").and_then(|d| d.as_bool()).unwrap_or(false)
        || v.get("prerelease").and_then(|p| p.as_bool()).unwrap_or(false)
    {
        return Ok(None);
    }
    let tag = v
        .get("tag_name")
        .and_then(|t| t.as_str())
        .ok_or("the release has no tag")?;
    let new = semver::Version::parse(tag.trim_start_matches(['v', 'V']))
        .map_err(|_| format!("the release tag {tag:?} is not a version"))?;
    let now = semver::Version::parse(current)
        .map_err(|_| format!("the current version {current:?} is not a version"))?;
    if !new.pre.is_empty() || new <= now {
        return Ok(None);
    }
    let assets = v
        .get("assets")
        .and_then(|a| a.as_array())
        .ok_or("the release has no assets")?;
    let setup = |a: &&serde_json::Value| {
        a.get("name")
            .and_then(|n| n.as_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with("-setup.exe"))
    };
    let asset = assets
        .iter()
        .find(|a| setup(a) && a.get("name").and_then(|n| n.as_str()).is_some_and(|n| n.to_ascii_lowercase().contains("_x64-setup.exe")))
        .or_else(|| assets.iter().find(setup))
        .ok_or("the release has no Windows installer")?;
    let name = asset
        .get("name")
        .and_then(|n| n.as_str())
        .unwrap_or_default()
        .to_string();
    safe_name(&name)?;
    let url = asset
        .get("browser_download_url")
        .and_then(|u| u.as_str())
        .ok_or("the installer has no download link")?
        .to_string();
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("the installer link is not on the PerfNotch releases page".into());
    }
    let digest = asset
        .get("digest")
        .and_then(|d| d.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let digest = digest.strip_prefix("sha256:").unwrap_or("").to_string();
    if digest.len() != 64 || !digest.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("the release has no SHA-256 digest for the installer".into());
    }
    Ok(Some(Release { version: new.to_string(), name, url, digest }))
}

/// Only a plain installer file name is ever written to the update folder.
fn safe_name(name: &str) -> Result<(), String> {
    let ok = name.len() > 4
        && name.to_ascii_lowercase().ends_with(".exe")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err("the installer has an unexpected file name".into())
    }
}

fn download(agent: &ureq::Agent, rel: &Release) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("PerfNotch").join("update");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create the update folder: {e}"))?;
    let path = dir.join(&rel.name);
    let mut response = agent
        .get(&rel.url)
        .header("User-Agent", USER_AGENT)
        .call()
        .map_err(|e| format!("the installer could not be downloaded: {e}"))?;
    let mut out = std::fs::File::create(&path)
        .map_err(|e| format!("cannot create the installer file: {e}"))?;
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(MAX_INSTALLER_BYTES)
        .reader();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    let copied = (|| -> Result<(), String> {
        loop {
            let n = reader.read(&mut buf).map_err(|e| format!("the download stopped: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_INSTALLER_BYTES {
                return Err("the installer is larger than expected".into());
            }
            hasher.update(&buf[..n]);
            out.write_all(&buf[..n])
                .map_err(|e| format!("cannot write the installer: {e}"))?;
        }
        out.sync_all().map_err(|e| format!("cannot finish the installer file: {e}"))?;
        Ok(())
    })();
    drop(out);
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    let digest = hasher.finalize();
    if hex(&digest) != rel.digest {
        let _ = std::fs::remove_file(&path);
        return Err("the downloaded installer does not match the release SHA-256".into());
    }
    Ok(path)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn launch_installer(path: &Path, version: &str) -> Result<(), String> {
    let mut cmd = std::process::Command::new(path);
    // /S: no window; /R: start PerfNotch again once the installer is done. The installer closes
    // the running PerfNotch itself, and this copy exits so its files can be replaced. A hard exit
    // (not Tauri's event-loop exit) leaves the closing to the installer alone: with both, the
    // window is destroyed twice and the event loop panics while tearing down.
    cmd.arg("/S").arg("/R");
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x0800_0000);
    match cmd.spawn() {
        Ok(child) => {
            crate::applog(&format!("update: installer {version} started (pid {})", child.id()));
            std::process::exit(0);
        }
        Err(e) => Err(format!("the installer could not be started: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_release, safe_name};

    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ASSET: &str = r#"{"browser_download_url":"https://github.com/Njoyytb/PerfNotch/releases/download/v0.2.0/PerfNotch_0.2.0_x64-setup.exe","name":"PerfNotch_0.2.0_x64-setup.exe","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;

    fn release(tag: &str, asset: &str, extra: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"assets":[{asset}]{extra}}}"#
        )
    }

    #[test]
    fn a_newer_release_is_offered_with_its_installer_and_digest() {
        let rel = parse_release(&release("v0.2.0", ASSET, ""), "0.1.0")
            .unwrap()
            .expect("a newer release");
        assert_eq!(rel.version, "0.2.0");
        assert_eq!(rel.name, "PerfNotch_0.2.0_x64-setup.exe");
        assert_eq!(rel.digest, DIGEST);
        assert_eq!(
            rel.url,
            "https://github.com/Njoyytb/PerfNotch/releases/download/v0.2.0/PerfNotch_0.2.0_x64-setup.exe"
        );
    }

    #[test]
    fn the_same_or_an_older_release_is_not_offered() {
        assert!(parse_release(&release("v0.1.0", ASSET, ""), "0.1.0").unwrap().is_none());
        assert!(parse_release(&release("v0.0.9", ASSET, ""), "0.1.0").unwrap().is_none());
        assert!(parse_release(&release("0.2.0", ASSET, ""), "0.1.0").unwrap().is_some(), "a tag without v");
    }

    #[test]
    fn drafts_prereleases_and_prerelease_versions_are_skipped() {
        assert!(parse_release(&release("v0.2.0", ASSET, r#","draft":true"#), "0.1.0").unwrap().is_none());
        assert!(parse_release(&release("v0.2.0", ASSET, r#","prerelease":true"#), "0.1.0").unwrap().is_none());
        assert!(parse_release(&release("v0.2.0-beta.1", ASSET, ""), "0.1.0").unwrap().is_none());
    }

    #[test]
    fn an_installer_without_a_digest_or_on_another_host_is_refused() {
        let no_digest = r#"{"browser_download_url":"https://github.com/Njoyytb/PerfNotch/releases/download/v0.2.0/PerfNotch_0.2.0_x64-setup.exe","name":"PerfNotch_0.2.0_x64-setup.exe","digest":"sha256:abc"}"#;
        assert!(parse_release(&release("v0.2.0", no_digest, ""), "0.1.0").is_err());
        let elsewhere = r#"{"browser_download_url":"https://example.com/PerfNotch_0.2.0_x64-setup.exe","name":"PerfNotch_0.2.0_x64-setup.exe","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        assert!(parse_release(&release("v0.2.0", elsewhere, ""), "0.1.0").is_err());
        let exe_only = r#"{"browser_download_url":"https://github.com/Njoyytb/PerfNotch/releases/download/v0.2.0/other.exe","name":"other.exe","digest":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
        assert!(parse_release(&release("v0.2.0", exe_only, ""), "0.1.0").is_err(), "not a setup installer");
    }

    #[test]
    fn the_x64_installer_is_chosen_over_other_assets() {
        let other = r#"{"browser_download_url":"https://github.com/Njoyytb/PerfNotch/releases/download/v0.2.0/PerfNotch_0.2.0_arm64-setup.exe","name":"PerfNotch_0.2.0_arm64-setup.exe","digest":"sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#;
        let assets = format!("{other},{ASSET}");
        let rel = parse_release(&release("v0.2.0", &assets, ""), "0.1.0").unwrap().unwrap();
        assert_eq!(rel.name, "PerfNotch_0.2.0_x64-setup.exe");
    }

    #[test]
    fn only_plain_installer_names_are_written_to_disk() {
        assert!(safe_name("PerfNotch_0.2.0_x64-setup.exe").is_ok());
        assert!(safe_name("../evil.exe").is_err());
        assert!(safe_name("PerfNotch.exe.bat").is_err());
        assert!(safe_name(".exe").is_err());
    }
}
