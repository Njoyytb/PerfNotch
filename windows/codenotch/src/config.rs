use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The notch sizes, as multiples of the designed size: Small, Medium, Large.
pub const SIZES: [f64; 3] = [0.8, 1.0, 1.25];

/// The nearest of `SIZES`, so an old or hand-edited value lands on a size that exists.
pub fn snap_scale(scale: f64) -> f64 {
    if !scale.is_finite() || scale < 0.9 {
        SIZES[0]
    } else if scale < 1.125 {
        SIZES[1]
    } else {
        SIZES[2]
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    /// "auto" | "zh" | "zh-Hant" | "en" | "ja" | "ko" | "pt-BR" | "ru" | "uk" | "es"
    #[serde(default = "default_lang")]
    pub lang: String,
    /// The one position every edge used to share, read once so `load` can hand it to the edge the
    /// notch is on and never written again. `notch_along` replaces it.
    #[serde(default = "default_notch_y", skip_serializing)]
    pub notch_y: f64,
    /// Where along each edge the notch sits: the window centre as a fraction of that edge's span in
    /// the work area, 0 = top/left, 1 = bottom/right, 0.5 = centred.
    #[serde(default)]
    pub notch_along: BTreeMap<String, f64>,
    /// Which screen edge the notch is pinned to: "top" (the default), "left", "right" or "bottom".
    #[serde(default = "default_notch_edge")]
    pub notch_edge: String,
    /// Which monitor the notch lives on, by device name. None means the primary monitor.
    #[serde(default)]
    pub notch_monitor: Option<String>,
    /// Notch size as a multiple of the designed size, one of `SIZES`.
    #[serde(default = "default_scale")]
    pub scale: f64,
    /// Which appearance the pages draw in: "system", "light" or "dark".
    #[serde(default = "default_theme", deserialize_with = "deserialize_theme_or_system")]
    pub theme: String,
    /// false = the pill is hidden; the tray icon is then the only way in.
    #[serde(default = "yes")]
    pub notch_visible: bool,
    /// true = the notch rests as a small pill at the edge and opens when the pointer reaches it.
    #[serde(default = "yes")]
    pub notch_on_hover: bool,
    /// true = a click on a ring opens its detail card; false = the card opens on hover.
    #[serde(default = "yes")]
    pub details_on_click: bool,
    /// The tab shown first when PerfNotch starts: a tab id from the indicator registry. "main"
    /// (CPU, RAM, GPU) unless Settings chooses another.
    #[serde(default = "default_tab")]
    pub default_tab: String,
    /// false = the tray icon is hidden. Refused while the notch is also hidden.
    #[serde(default = "yes")]
    pub tray_visible: bool,
    /// true = PerfNotch starts when Windows starts (a value in the user's Run key).
    #[serde(default = "yes")]
    pub start_with_windows: bool,
    /// true = check GitHub Releases at startup and every 24 hours, and install a newer version.
    #[serde(default)]
    pub auto_update: bool,
    /// true = the folded pill follows what is behind it (backdrop.rs).
    #[serde(default)]
    pub adaptive_pill: bool,
    /// true = the notch folds to its pill while a full-screen app is in front on its screen.
    #[serde(default = "yes")]
    pub fold_for_full_screen: bool,
    #[serde(default = "default_antialias")]
    pub antialias: String,
    #[serde(default = "default_antialias_border")]
    pub antialias_border: String,
    #[serde(default = "default_antialias_internal")]
    pub antialias_internal: String,
    #[serde(default = "default_border_thickness")]
    pub border_thickness: f64,
    #[serde(default = "default_border_color")]
    pub border_color: String,
    #[serde(default = "default_border_opacity")]
    pub border_opacity: f64,
}

fn default_notch_y() -> f64 {
    0.5
}
fn default_notch_edge() -> String {
    "top".into()
}
fn default_tab() -> String {
    crate::indicators::DEFAULT_TAB.to_string()
}

/// The four edges, in the order Settings lists them.
pub const EDGES: [&str; 4] = ["left", "right", "top", "bottom"];

/// An unreadable edge means the top one, the v1 default.
pub fn edge_or_default(value: &str) -> String {
    if EDGES.contains(&value) {
        value.to_string()
    } else {
        "top".into()
    }
}

/// True for the edges the notch stands upright on (the pill is a column); false for top and bottom,
/// where it lies flat (the pill is a row).
pub fn edge_is_vertical(edge: &str) -> bool {
    matches!(edge, "left" | "right")
}

/// Show on hover is the default for a fresh install, but a config saved before the setting existed
/// was saved by a notch that was always open, and it stays that way.
fn keep_open_on_upgrade(cfg: &mut Config, raw: Option<&str>) {
    let saved_without_it = raw
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|v| v.get("notch_on_hover").is_none());
    if saved_without_it {
        cfg.notch_on_hover = false;
    }
}

/// Migration: the single old position becomes the position for the edge the notch was on.
fn carry_shared_position(cfg: &mut Config) {
    if cfg.notch_along.is_empty() && (cfg.notch_y - 0.5).abs() > f64::EPSILON {
        let edge = edge_or_default(&cfg.notch_edge);
        let along = cfg.notch_y;
        cfg.set_along(&edge, along);
    }
}

impl Config {
    /// Where the notch sits along `edge`: centred until it has been slid somewhere on that edge.
    pub fn along(&self, edge: &str) -> f64 {
        self.notch_along.get(edge).copied().unwrap_or(0.5).clamp(0.0, 1.0)
    }
    pub fn set_along(&mut self, edge: &str, along: f64) {
        self.notch_along.insert(edge.to_string(), along.clamp(0.0, 1.0));
    }
}

fn default_scale() -> f64 {
    1.0
}
fn default_theme() -> String {
    "system".into()
}

/// An unreadable value follows Windows, which is what someone who never opened this row gets.
pub fn theme_or_system(value: &str) -> String {
    match value {
        "light" | "dark" => value.to_string(),
        _ => default_theme(),
    }
}

/// A malformed theme must not leave the JSON parser mid-value and discard the user's other choices.
fn deserialize_theme_or_system<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<serde_json::Value>::deserialize(deserializer)
        .ok()
        .flatten()
        .and_then(|value| value.as_str().map(theme_or_system))
        .unwrap_or_else(default_theme))
}

fn yes() -> bool {
    true
}

pub fn default_antialias() -> String {
    "ssaa".into()
}
pub fn default_antialias_border() -> String {
    "ssaa".into()
}
pub fn antialias_border_or_default(value: &str) -> String {
    match value {
        "off" | "subpixel" | "vector" | "ssaa" | "ssaa8x" | "ultra" => value.to_string(),
        _ => default_antialias_border(),
    }
}
pub fn default_antialias_internal() -> String {
    "ssaa".into()
}
pub fn antialias_internal_or_default(value: &str) -> String {
    match value {
        "off" | "subpixel" | "ssaa" | "ssaa8x" | "ultra" => value.to_string(),
        _ => default_antialias_internal(),
    }
}
pub fn default_border_thickness() -> f64 {
    2.5
}
pub fn clamp_border_thickness(value: f64) -> f64 {
    if value.is_finite() {
        (value.clamp(0.0, 3.0) * 20.0).round() / 20.0
    } else {
        default_border_thickness()
    }
}
pub fn default_border_color() -> String {
    "#ffffff".into()
}
pub fn border_color_or_default(value: &str) -> String {
    let s = value.trim();
    if s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        s.to_lowercase()
    } else {
        default_border_color()
    }
}
pub fn default_border_opacity() -> f64 {
    0.15
}
pub fn clamp_border_opacity(value: f64) -> f64 {
    if value.is_finite() {
        (value.clamp(0.0, 1.0) * 100.0).round() / 100.0
    } else {
        default_border_opacity()
    }
}

fn default_lang() -> String {
    "auto".into()
}

impl Default for Config {
    fn default() -> Self {
        Self {
            lang: default_lang(),
            notch_y: default_notch_y(),
            notch_along: BTreeMap::new(),
            notch_edge: default_notch_edge(),
            notch_monitor: None,
            scale: default_scale(),
            theme: default_theme(),
            notch_visible: true,
            notch_on_hover: true,
            details_on_click: true,
            default_tab: default_tab(),
            tray_visible: true,
            start_with_windows: true,
            auto_update: false,
            adaptive_pill: false,
            fold_for_full_screen: true,
            antialias: default_antialias(),
            antialias_border: default_antialias_border(),
            antialias_internal: default_antialias_internal(),
            border_thickness: default_border_thickness(),
            border_color: default_border_color(),
            border_opacity: default_border_opacity(),
        }
    }
}

/// Configuration lives in `%APPDATA%\PerfNotch\config.json` on Windows.
pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("PerfNotch")
        .join("config.json")
}

/// A byte-order mark is not JSON. PowerShell 5's `Set-Content -Encoding UTF8` and Notepad's "UTF-8
/// with BOM" both write one, so strip a leading one.
fn without_bom(text: String) -> String {
    match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    }
}

/// A file that does not parse runs on the defaults, and the owner's file is copied aside first.
fn set_aside(path: &std::path::Path, err: &serde_json::Error) {
    let kept = path.with_file_name("config.unreadable.json");
    let note = match std::fs::copy(path, &kept) {
        Ok(_) => "the file is kept as config.unreadable.json".to_string(),
        Err(e) => format!("could not keep a copy ({e})"),
    };
    crate::applog(&format!(
        "config: config.json could not be read ({err}), running on defaults; {note}"
    ));
}

pub fn load() -> Config {
    let path = config_path();
    let raw = std::fs::read_to_string(&path).ok().map(without_bom);
    let mut cfg: Config = match raw.as_deref().map(serde_json::from_str::<Config>) {
        Some(Ok(cfg)) => cfg,
        Some(Err(e)) => {
            set_aside(&path, &e);
            Config::default()
        }
        None => Config::default(),
    };
    keep_open_on_upgrade(&mut cfg, raw.as_deref());
    carry_shared_position(&mut cfg);

    // Both hidden would leave the app unreachable: no pill, no tray icon, no way to open settings.
    if !cfg.notch_visible && !cfg.tray_visible {
        cfg.tray_visible = true;
    }

    cfg.notch_edge = edge_or_default(&cfg.notch_edge);
    cfg.scale = snap_scale(cfg.scale);
    cfg.theme = theme_or_system(&cfg.theme);
    cfg.default_tab = crate::indicators::tab_or_default(&cfg.default_tab);

    let has_split_aa = raw
        .as_deref()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .is_some_and(|v| v.get("antialias_border").is_some());
    if !has_split_aa && cfg.antialias != default_antialias() {
        cfg.antialias_border = cfg.antialias.clone();
        cfg.antialias_internal = match cfg.antialias.as_str() {
            "ultra" => "ultra".into(),
            "ssaa8x" => "ssaa8x".into(),
            "ssaa" => "ssaa".into(),
            "vector" | "subpixel" => "subpixel".into(),
            _ => default_antialias_internal(),
        };
    }
    cfg.antialias_border = antialias_border_or_default(&cfg.antialias_border);
    cfg.antialias_internal = antialias_internal_or_default(&cfg.antialias_internal);
    cfg.border_thickness = clamp_border_thickness(cfg.border_thickness);
    cfg.border_color = border_color_or_default(&cfg.border_color);
    cfg.border_opacity = clamp_border_opacity(cfg.border_opacity);
    cfg
}

pub fn save(cfg: &Config) {
    let _ = save_checked(cfg);
}

pub fn save_checked(cfg: &Config) -> Result<(), String> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|_| "Unable to create the settings folder".to_string())?;
    }
    let txt = serde_json::to_string_pretty(cfg).map_err(|_| "Unable to serialize settings".to_string())?;
    write_atomic(&path, txt.as_bytes()).map_err(|_| "Unable to save settings".to_string())
}

/// Never expose a truncated JSON file.
fn write_atomic(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temporary = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&temporary)?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{
        antialias_border_or_default, antialias_internal_or_default, carry_shared_position,
        edge_or_default, keep_open_on_upgrade, snap_scale, theme_or_system, without_bom, Config,
    };

    #[test]
    fn the_default_edge_is_top_and_unknown_edges_fall_back_to_it() {
        assert_eq!(Config::default().notch_edge, "top");
        assert_eq!(edge_or_default("left"), "left");
        assert_eq!(edge_or_default("bottom"), "bottom");
        assert_eq!(edge_or_default("sideways"), "top");
        assert_eq!(edge_or_default(""), "top");
    }

    #[test]
    fn atomic_save_replaces_existing_json_and_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!(
            "perfnotch-config-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        super::write_atomic(&path, br#"{"notch_edge":"top"}"#).unwrap();
        super::write_atomic(&path, br#"{"notch_edge":"left"}"#).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), r#"{"notch_edge":"left"}"#);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn spanish_is_kept_as_its_language_code() {
        let cfg: Config = serde_json::from_str("{\"lang\":\"es\"}").expect("a Spanish config parses");
        assert_eq!(cfg.lang, "es");
    }

    #[test]
    fn a_byte_order_mark_keeps_the_settings() {
        let text = without_bom("\u{feff}{\"lang\":\"ko\",\"scale\":0.8,\"notch_edge\":\"left\"}".to_string());
        let cfg: Config = serde_json::from_str(&text).expect("a BOM-prefixed config parses");
        assert_eq!(cfg.lang, "ko");
        assert_eq!(cfg.scale, 0.8);
        assert_eq!(cfg.notch_edge, "left");

        let mut upgraded = Config::default();
        keep_open_on_upgrade(&mut upgraded, Some(&without_bom("\u{feff}{\"notch_visible\":true}".to_string())));
        assert!(!upgraded.notch_on_hover, "an upgrade saved with a BOM still stays open");
    }

    #[test]
    fn text_without_a_mark_is_left_alone() {
        assert_eq!(without_bom("{}".to_string()), "{}");
        assert_eq!(without_bom("{\"a\":\"\u{feff}\"}".to_string()), "{\"a\":\"\u{feff}\"}");
    }

    #[test]
    fn only_a_fresh_install_starts_on_hover() {
        let mut fresh = Config::default();
        keep_open_on_upgrade(&mut fresh, None);
        assert!(fresh.notch_on_hover);

        let mut upgraded = Config::default();
        keep_open_on_upgrade(&mut upgraded, Some(r#"{"notch_visible":true}"#));
        assert!(!upgraded.notch_on_hover, "saved before the setting existed: stays open");

        for chosen in [true, false] {
            let mut c = Config { notch_on_hover: chosen, ..Default::default() };
            keep_open_on_upgrade(&mut c, Some(&format!(r#"{{"notch_on_hover":{chosen}}}"#)));
            assert_eq!(c.notch_on_hover, chosen, "a choice already made is kept");
        }
    }

    #[test]
    fn details_open_on_click_by_default_and_a_saved_choice_is_kept() {
        let old: Config = serde_json::from_str(r#"{"notch_visible":true}"#).unwrap();
        assert!(old.details_on_click, "a config saved before the setting existed opens on click");
        let hover: Config = serde_json::from_str(r#"{"details_on_click":false}"#).unwrap();
        assert!(!hover.details_on_click);
        assert!(Config::default().details_on_click);
    }

    #[test]
    fn the_main_tab_is_the_default_and_a_saved_choice_is_kept() {
        let old: Config = serde_json::from_str(r#"{"notch_visible":true}"#).unwrap();
        assert_eq!(old.default_tab, "main", "a config saved before tabs existed starts on the main tab");
        let network: Config = serde_json::from_str(r#"{"default_tab":"network"}"#).unwrap();
        assert_eq!(network.default_tab, "network");
        assert_eq!(Config::default().default_tab, "main");
        assert_eq!(crate::indicators::tab_or_default("gone"), "main");
    }

    #[test]
    fn each_edge_keeps_its_own_place() {
        let mut c = Config::default();
        assert_eq!(c.along("right"), 0.5, "an edge never slid along is centred");
        c.set_along("right", 0.2);
        assert_eq!(c.along("right"), 0.2);
        assert_eq!(c.along("top"), 0.5, "sliding it on the right left the top where it was");
        c.set_along("top", 7.0);
        assert_eq!(c.along("top"), 1.0, "and it can never be put past the end of an edge");
    }

    #[test]
    fn start_with_windows_is_on_by_default_and_automatic_updates_are_off_by_default() {
        let def = Config::default();
        assert!(def.start_with_windows);
        assert!(!def.auto_update);
        let old: Config = serde_json::from_str(r#"{"notch_visible":true}"#).unwrap();
        assert!(old.start_with_windows, "a config saved before the setting existed starts with Windows");
        assert!(!old.auto_update, "a config saved before the setting existed does not update automatically");
        let on: Config = serde_json::from_str(
            r#"{"start_with_windows":false,"auto_update":true}"#,
        )
        .unwrap();
        assert!(!on.start_with_windows);
        assert!(on.auto_update);
    }

    #[test]
    fn the_shared_position_moves_to_the_edge_the_notch_was_on() {
        let mut c = Config { notch_y: 0.3, notch_edge: "left".into(), ..Default::default() };
        carry_shared_position(&mut c);
        assert_eq!(c.along("left"), 0.3);
        assert_eq!(c.along("top"), 0.5);
        c.set_along("left", 0.8);
        carry_shared_position(&mut c);
        assert_eq!(c.along("left"), 0.8);
        let mut centred = Config::default();
        carry_shared_position(&mut centred);
        assert!(centred.notch_along.is_empty());
    }

    #[test]
    fn the_shared_position_is_read_but_never_written_again() {
        let mut v = serde_json::to_value(Config { notch_y: 0.3, ..Default::default() }).unwrap();
        assert!(v.get("notch_y").is_none(), "{v}");
        v["notch_y"] = serde_json::json!(0.3);
        let back: Config = serde_json::from_value(v).unwrap();
        assert_eq!(back.notch_y, 0.3);
    }

    #[test]
    fn a_saved_scale_snaps_to_the_nearest_size() {
        assert_eq!(snap_scale(0.4), 0.8);
        assert_eq!(snap_scale(0.85), 0.8);
        assert_eq!(snap_scale(0.9), 1.0);
        assert_eq!(snap_scale(1.0), 1.0);
        assert_eq!(snap_scale(1.2), 1.25);
        assert_eq!(snap_scale(3.0), 1.25);
        assert_eq!(snap_scale(f64::NAN), 0.8);
    }

    #[test]
    fn theme_values_are_kept_or_fall_back_to_system() {
        assert_eq!(theme_or_system("light"), "light");
        assert_eq!(theme_or_system("dark"), "dark");
        assert_eq!(theme_or_system("Dark"), "system");
        assert_eq!(theme_or_system(""), "system");
    }

    #[test]
    fn theme_preserves_the_rest_of_a_config_when_it_is_missing_or_malformed() {
        let old: Config = serde_json::from_str(r#"{"notch_visible":false}"#).unwrap();
        assert_eq!(old.theme, "system");
        assert!(!old.notch_visible);

        for (raw, expected) in [
            (r#""light""#, "light"),
            (r#""dark""#, "dark"),
            (r#""Light""#, "system"),
            ("true", "system"),
            ("[]", "system"),
            ("{}", "system"),
            ("null", "system"),
        ] {
            let cfg: Config =
                serde_json::from_str(&format!(r#"{{"theme":{raw},"notch_visible":false}}"#)).unwrap();
            assert_eq!(cfg.theme, expected, "{raw} resolves safely");
            assert!(!cfg.notch_visible, "{raw} did not discard the rest of the config");
        }
    }

    #[test]
    fn antialias_options_include_ssaa8x_and_ultra() {
        assert_eq!(antialias_border_or_default("ssaa8x"), "ssaa8x");
        assert_eq!(antialias_border_or_default("ultra"), "ultra");
        assert_eq!(antialias_border_or_default("invalid"), "ssaa");
        assert_eq!(antialias_internal_or_default("ssaa8x"), "ssaa8x");
        assert_eq!(antialias_internal_or_default("ultra"), "ultra");
        assert_eq!(antialias_internal_or_default("vector"), "ssaa");
        let def = Config::default();
        assert_eq!(def.antialias_border, "ssaa");
        assert_eq!(def.antialias_internal, "ssaa");
        assert!((def.border_thickness - 2.5).abs() < 1e-6);
        assert!((def.border_opacity - 0.15).abs() < 1e-6);
    }
}
