//! Themes: the 15 colour tokens, the built-in presets, custom themes stored in `themes.json`,
//! `.tokens.json` import and export, and the commands the settings page and the notch use to
//! list, pick, preview, edit, delete, import and export them (specification.md 8.2, 8.3, 8.6,
//! 8.9, 8.10).

use serde::de::{MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::{config, lock_or_recover, AppState};

/// The 15 opaque colour tokens every theme carries in its dark and light palettes.
pub const TOKENS: [&str; 15] = [
    "background", "border", "border_rest", "hole", "track", "ok", "warning", "critical",
    "text", "text_secondary", "text_muted", "card", "card_rule", "glass", "glass_shine",
];

/// The built-in theme every fallback lands on.
pub const DEFAULT_ID: &str = "default";

/// One palette: token name to `#rrggbb`.
pub type Palette = BTreeMap<String, String>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Theme {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Only built-ins carry it; custom themes stored in themes.json leave the field out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub builtin: bool,
    #[serde(default)]
    pub dark: Palette,
    #[serde(default)]
    pub light: Palette,
}

/// What the editor sends: a new theme has no id yet, an edited custom theme carries its own.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeDraft {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub dark: Palette,
    #[serde(default)]
    pub light: Palette,
}

#[derive(Debug, Clone, Serialize)]
pub struct ThemesPayload {
    pub active: String,
    pub themes: Vec<Theme>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeStore {
    custom: Vec<Theme>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ThemesFile {
    #[serde(default = "one")]
    version: u32,
    #[serde(default)]
    themes: Vec<Theme>,
}

fn one() -> u32 {
    1
}

fn pal(pairs: [(&str, &str); 15]) -> Palette {
    pairs.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
}

fn default_dark_pairs() -> [(&'static str, &'static str); 15] {
    [
        ("background", "#000000"),
        ("border", "#2e2e2e"),
        ("border_rest", "#5c5c5c"),
        ("hole", "#2a2a2a"),
        ("track", "#303030"),
        ("ok", "#00ff88"),
        ("warning", "#ff9f0a"),
        ("critical", "#ff3f00"),
        ("text", "#ffffff"),
        ("text_secondary", "#e8e8ea"),
        ("text_muted", "#808080"),
        ("card", "#0a0a0a"),
        ("card_rule", "#1e1e1e"),
        ("glass", "#1c1c22"),
        ("glass_shine", "#ffffff"),
    ]
}

fn default_light_pairs() -> [(&'static str, &'static str); 15] {
    [
        ("background", "#f5f5f7"),
        ("border", "#d2d2d7"),
        ("border_rest", "#86868b"),
        ("hole", "#ffffff"),
        ("track", "#d6d6d6"),
        ("ok", "#00a356"),
        ("warning", "#c77700"),
        ("critical", "#ff3f00"),
        ("text", "#1d1d1f"),
        ("text_secondary", "#1d1d1f"),
        ("text_muted", "#6b6b6b"),
        ("card", "#ffffff"),
        ("card_rule", "#e8e8ec"),
        ("glass", "#ffffff"),
        ("glass_shine", "#ffffff"),
    ]
}

fn builtin(id: &str, name: &str, dark: [(&str, &str); 15], light: [(&str, &str); 15]) -> Theme {
    Theme { id: id.to_string(), name: name.to_string(), builtin: true, dark: pal(dark), light: pal(light) }
}

/// The compiled presets: Default, then the five starting points. Built-ins are read-only; Settings
/// duplicates one to edit it.
pub fn builtin_themes() -> Vec<Theme> {
    vec![
        builtin("default", "Default", default_dark_pairs(), default_light_pairs()),
        builtin(
            "amber",
            "Amber",
            [
                ("background", "#120d08"), ("border", "#3a2e1f"), ("border_rest", "#8a6a3f"),
                ("hole", "#241a10"), ("track", "#3a2c1c"), ("ok", "#d9e577"),
                ("warning", "#ffb020"), ("critical", "#ff5a3c"), ("text", "#fff4e0"),
                ("text_secondary", "#ead9bd"), ("text_muted", "#a08c70"), ("card", "#1a1209"),
                ("card_rule", "#33271a"), ("glass", "#241a10"), ("glass_shine", "#ffe7bf"),
            ],
            [
                ("background", "#fbf3e4"), ("border", "#e3d2b3"), ("border_rest", "#9a7c4f"),
                ("hole", "#fffaf0"), ("track", "#e8dcc4"), ("ok", "#567400"),
                ("warning", "#b86b00"), ("critical", "#d13a1f"), ("text", "#241a0c"),
                ("text_secondary", "#3a2c18"), ("text_muted", "#7a6648"), ("card", "#fffaf0"),
                ("card_rule", "#efe2c8"), ("glass", "#fffaf0"), ("glass_shine", "#ffffff"),
            ],
        ),
        builtin(
            "ocean",
            "Ocean",
            [
                ("background", "#04121c"), ("border", "#163447"), ("border_rest", "#3d7d9c"),
                ("hole", "#0a2233"), ("track", "#143649"), ("ok", "#2ee6c5"),
                ("warning", "#ffc857"), ("critical", "#ff5d6c"), ("text", "#eefaff"),
                ("text_secondary", "#cfe9f5"), ("text_muted", "#7fa6b8"), ("card", "#071a29"),
                ("card_rule", "#173449"), ("glass", "#0d2436"), ("glass_shine", "#cfeeff"),
            ],
            [
                ("background", "#eef7fb"), ("border", "#bfd9e6"), ("border_rest", "#4f88a3"),
                ("hole", "#ffffff"), ("track", "#cfe3ed"), ("ok", "#008a7a"),
                ("warning", "#b86e00"), ("critical", "#d93a4a"), ("text", "#0c2230"),
                ("text_secondary", "#1c3a4c"), ("text_muted", "#5c7f92"), ("card", "#ffffff"),
                ("card_rule", "#d8e8f0"), ("glass", "#ffffff"), ("glass_shine", "#ffffff"),
            ],
        ),
        builtin(
            "forest",
            "Forest",
            [
                ("background", "#06130b"), ("border", "#1c3a26"), ("border_rest", "#4c8a5e"),
                ("hole", "#0d2416"), ("track", "#18361f"), ("ok", "#6fe39a"),
                ("warning", "#f2b84b"), ("critical", "#ff5f4a"), ("text", "#f0fbf2"),
                ("text_secondary", "#d3ead8"), ("text_muted", "#82a98c"), ("card", "#0a1d11"),
                ("card_rule", "#1b3a25"), ("glass", "#102a19"), ("glass_shine", "#d8ffe4"),
            ],
            [
                ("background", "#eef6ef"), ("border", "#c2dcc8"), ("border_rest", "#4f8a5f"),
                ("hole", "#ffffff"), ("track", "#d3e6d7"), ("ok", "#1e8a4c"),
                ("warning", "#b37200"), ("critical", "#d63f2e"), ("text", "#10261a"),
                ("text_secondary", "#244234"), ("text_muted", "#5d8068"), ("card", "#ffffff"),
                ("card_rule", "#dbeadf"), ("glass", "#ffffff"), ("glass_shine", "#ffffff"),
            ],
        ),
        builtin(
            "lavender",
            "Lavender",
            [
                ("background", "#100b1c"), ("border", "#2f2547"), ("border_rest", "#6f5ca6"),
                ("hole", "#1c1431"), ("track", "#2a2043"), ("ok", "#5fe3c0"),
                ("warning", "#ffb454"), ("critical", "#ff5c7a"), ("text", "#f6f0ff"),
                ("text_secondary", "#e0d2f5"), ("text_muted", "#9d8bbd"), ("card", "#160f26"),
                ("card_rule", "#2d2347"), ("glass", "#1e1633"), ("glass_shine", "#efe2ff"),
            ],
            [
                ("background", "#f6f1fb"), ("border", "#dccde9"), ("border_rest", "#7f68a8"),
                ("hole", "#ffffff"), ("track", "#e4d9f0"), ("ok", "#008c72"),
                ("warning", "#b46a00"), ("critical", "#d43c64"), ("text", "#22163a"),
                ("text_secondary", "#3a2c58"), ("text_muted", "#74658f"), ("card", "#ffffff"),
                ("card_rule", "#e8def2"), ("glass", "#ffffff"), ("glass_shine", "#ffffff"),
            ],
        ),
        builtin(
            "oled",
            "OLED",
            [
                ("background", "#000000"), ("border", "#262626"), ("border_rest", "#6e6e6e"),
                ("hole", "#121212"), ("track", "#242424"), ("ok", "#00ff88"),
                ("warning", "#ffb000"), ("critical", "#ff2d2d"), ("text", "#ffffff"),
                ("text_secondary", "#f2f2f2"), ("text_muted", "#9a9a9a"), ("card", "#000000"),
                ("card_rule", "#262626"), ("glass", "#141414"), ("glass_shine", "#ffffff"),
            ],
            [
                ("background", "#ffffff"), ("border", "#d0d0d0"), ("border_rest", "#767676"),
                ("hole", "#ffffff"), ("track", "#dedede"), ("ok", "#008a45"),
                ("warning", "#b25f00"), ("critical", "#e02626"), ("text", "#000000"),
                ("text_secondary", "#111111"), ("text_muted", "#666666"), ("card", "#ffffff"),
                ("card_rule", "#e6e6e6"), ("glass", "#ffffff"), ("glass_shine", "#ffffff"),
            ],
        ),
    ]
}

pub fn default_theme() -> Theme {
    builtin_themes().remove(0)
}

/// Opaque `#rrggbb`, the only colour form a theme accepts.
pub fn valid_hex(value: &str) -> bool {
    value.len() == 7 && value.starts_with('#') && value[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn normal_hex(value: &str) -> Option<String> {
    let v = value.trim();
    valid_hex(v).then(|| v.to_ascii_lowercase())
}

/// Every token of `fallback`, with any missing or invalid value of `input` replaced by it.
pub fn sanitize_palette(input: &Palette, fallback: &Palette) -> Palette {
    TOKENS
        .iter()
        .map(|name| {
            let value = input
                .get(*name)
                .and_then(|v| normal_hex(v))
                .or_else(|| fallback.get(*name).and_then(|v| normal_hex(v)))
                .unwrap_or_else(|| "#000000".to_string());
            (name.to_string(), value)
        })
        .collect()
}

/// A display name: one line, trimmed, at most 40 characters, empty allowed for the caller to
/// resolve.
pub fn clean_name(raw: &str) -> String {
    let one_line: String = raw.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    one_line.trim().chars().take(40).collect::<String>().trim_end().to_string()
}

/// A name already in use gets a numeric suffix: "Amber copy", "Amber copy 2", …
pub fn fresh_name(want: &str, themes: &[Theme], except_id: Option<&str>) -> String {
    let cleaned = clean_name(want);
    let base = if cleaned.is_empty() { "Custom theme".to_string() } else { cleaned };
    let taken = |name: &str| {
        themes
            .iter()
            .any(|t| Some(t.id.as_str()) != except_id && t.name.to_lowercase() == name.to_lowercase())
    };
    if !taken(&base) {
        return base;
    }
    let stem: String = base.chars().take(36).collect();
    let stem = stem.trim_end();
    for n in 2..1000 {
        let candidate = format!("{stem} {n}");
        if !taken(&candidate) {
            return candidate;
        }
    }
    base
}

fn new_custom_id(themes: &[Theme]) -> String {
    use std::hash::{Hash, Hasher};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    loop {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        nanos.hash(&mut h);
        std::process::id().hash(&mut h);
        NEXT.fetch_add(1, Ordering::Relaxed).hash(&mut h);
        let id = format!("c-{:08x}", (h.finish() & 0xffff_ffff) as u32);
        if !themes.iter().any(|t| t.id == id) {
            return id;
        }
    }
}

/// `%APPDATA%\PerfNotch\themes.json`, beside `config.json`.
pub fn themes_path() -> PathBuf {
    config::config_path().with_file_name("themes.json")
}

impl ThemeStore {
    pub fn empty() -> Self {
        Self { custom: Vec::new() }
    }

    /// Built-ins first, then custom themes in the order they were made.
    pub fn all(&self) -> Vec<Theme> {
        let mut out = builtin_themes();
        out.extend(self.custom.iter().cloned());
        out
    }

    pub fn find(&self, id: &str) -> Option<Theme> {
        self.all().into_iter().find(|t| t.id == id)
    }

    pub fn has_custom(&self, id: &str) -> bool {
        self.custom.iter().any(|t| t.id == id)
    }

    /// The id to draw: `wanted` when that theme exists, Default otherwise.
    pub fn active_id(&self, wanted: &str) -> String {
        if self.find(wanted).is_some() {
            wanted.to_string()
        } else {
            DEFAULT_ID.to_string()
        }
    }

    /// The palette for a theme and a resolved appearance ("light" or "dark"). An unknown theme
    /// id draws Default.
    pub fn palette(&self, id: &str, mode: &str) -> Palette {
        let theme = self.find(id).unwrap_or_else(default_theme);
        if mode == "light" {
            theme.light
        } else {
            theme.dark
        }
    }

    pub fn sanitize_draft(&self, draft: &ThemeDraft) -> ThemeDraft {
        let def = default_theme();
        ThemeDraft {
            id: draft.id.clone(),
            name: clean_name(&draft.name),
            dark: sanitize_palette(&draft.dark, &def.dark),
            light: sanitize_palette(&draft.light, &def.light),
        }
    }

    /// Creates a custom theme from a draft with a fresh `c-########` id and a unique name.
    pub fn create_custom(&mut self, draft: &ThemeDraft) -> Theme {
        let d = self.sanitize_draft(draft);
        let all = self.all();
        let theme = Theme {
            id: new_custom_id(&all),
            name: fresh_name(&d.name, &all, None),
            builtin: false,
            dark: d.dark,
            light: d.light,
        };
        self.custom.push(theme.clone());
        theme
    }

    /// Updates an existing custom theme. Returns None when `draft.id` is not a custom theme.
    pub fn update_custom(&mut self, draft: &ThemeDraft) -> Option<Theme> {
        let id = draft.id.as_deref()?;
        let at = self.custom.iter().position(|t| t.id == id)?;
        let d = self.sanitize_draft(draft);
        let want = if d.name.is_empty() { self.custom[at].name.clone() } else { d.name };
        let all = self.all();
        let theme = Theme {
            id: id.to_string(),
            name: fresh_name(&want, &all, Some(id)),
            builtin: false,
            dark: d.dark,
            light: d.light,
        };
        self.custom[at] = theme.clone();
        Some(theme)
    }

    /// An unsaved editable copy of any theme (built-in or custom): a new draft named
    /// "<name> copy". Only Save writes it to themes.json.
    pub fn copy_draft(&self, source_id: &str) -> Option<ThemeDraft> {
        let source = self.find(source_id)?;
        let all = self.all();
        Some(ThemeDraft {
            id: None,
            name: fresh_name(&format!("{} copy", source.name), &all, None),
            dark: source.dark,
            light: source.light,
        })
    }

    /// Renames a custom theme; an empty name keeps the current one, a name in use gets a suffix.
    pub fn rename_custom(&mut self, id: &str, raw_name: &str) -> Option<Theme> {
        let at = self.custom.iter().position(|t| t.id == id)?;
        let cleaned = clean_name(raw_name);
        let want = if cleaned.is_empty() { self.custom[at].name.clone() } else { cleaned };
        let all = self.all();
        self.custom[at].name = fresh_name(&want, &all, Some(id));
        Some(self.custom[at].clone())
    }

    pub fn remove_custom(&mut self, id: &str) -> bool {
        let before = self.custom.len();
        self.custom.retain(|t| t.id != id);
        self.custom.len() != before
    }

    /// Reads `themes.json`; a missing file is an empty custom list.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let raw = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::empty()),
            Err(e) => return Err(format!("themes.json could not be read ({e})")),
        };
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
        let file: ThemesFile =
            serde_json::from_str(raw).map_err(|e| format!("themes.json could not be parsed ({e})"))?;
        if file.version != 1 {
            return Err(format!("themes.json has unsupported version {}", file.version));
        }
        let def = default_theme();
        let mut custom: Vec<Theme> = Vec::new();
        for mut t in file.themes {
            let id = t.id.trim().to_string();
            if id.is_empty() || builtin_themes().iter().any(|b| b.id == id) || custom.iter().any(|c| c.id == id) {
                continue;
            }
            let name = clean_name(&t.name);
            t = Theme {
                id,
                name: if name.is_empty() { "Custom theme".to_string() } else { name },
                builtin: false,
                dark: sanitize_palette(&t.dark, &def.dark),
                light: sanitize_palette(&t.light, &def.light),
            };
            custom.push(t);
        }
        Ok(Self { custom })
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|_| "Unable to create the settings folder".to_string())?;
        }
        let file = ThemesFile { version: 1, themes: self.custom.clone() };
        let txt = serde_json::to_string_pretty(&file).map_err(|_| "Unable to serialize themes".to_string())?;
        config::write_atomic(path, txt.as_bytes()).map_err(|_| "Unable to save themes".to_string())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&themes_path())
    }

    /// The themes on disk, next to `config.json`. An unreadable file is kept aside and the
    /// built-ins carry on alone.
    pub fn load() -> Self {
        let path = themes_path();
        match Self::load_from(&path) {
            Ok(store) => store,
            Err(e) => {
                if path.is_file() {
                    let _ = std::fs::copy(&path, path.with_file_name("themes.unreadable.json"));
                }
                crate::applog(&format!("themes: {e}; using the built-in themes only"));
                Self::empty()
            }
        }
    }
}

// ---------------- .tokens.json import and export (8.9) ----------------

/// A `.tokens.json` file larger than this is refused before it is parsed.
pub const MAX_TOKENS_BYTES: u64 = 1024 * 1024;
/// A `.tokens.json` file with more top-level members than this is refused.
pub const MAX_TOKENS_MEMBERS: usize = 1000;

/// One `.tokens.json` file read by the picker. The Settings page holds it between the file
/// picker and the Import button, then sends it back as the draft to import.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokensPick {
    pub file_name: String,
    /// `com.figma.modeName` when the file carries one: a hint only, never trusted.
    pub mode_name: Option<String>,
    /// Theme name suggested by the file name.
    pub suggested_name: String,
    /// The recognised PerfNotch tokens found in the file, lowercased `#rrggbb`.
    pub tokens: Palette,
    /// Top-level names that are not PerfNotch tokens (ignored).
    pub unknown: Vec<String>,
    /// Recognised names whose `$type` is not `"color"` (ignored).
    pub not_color: Vec<String>,
    /// Recognised tokens whose alpha value was not 1 (imported opaque).
    pub alpha: Vec<String>,
}

/// A notice about the last import, shown translated by the Settings page. `mode` is `"dark"` or
/// `"light"`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ImportNote {
    Alpha { mode: String, tokens: Vec<String> },
    Unknown { mode: String, tokens: Vec<String> },
    NotColor { mode: String, tokens: Vec<String> },
    Missing { mode: String, tokens: Vec<String> },
    /// Only one file was chosen, so it was also used for this mode.
    Copied { mode: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct ImportOutcome {
    pub payload: ThemesPayload,
    pub name: String,
    pub notes: Vec<ImportNote>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExportOutcome {
    pub folder: String,
    pub files: Vec<String>,
}

/// What one `.tokens.json` file holds, before a dark or light mode is assigned to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTokens {
    pub mode_name: Option<String>,
    pub tokens: Palette,
    pub unknown: Vec<String>,
    pub not_color: Vec<String>,
    pub alpha: Vec<String>,
}

fn over_size_message() -> String {
    format!("the file is larger than {} MB", MAX_TOKENS_BYTES / (1024 * 1024))
}

fn mode_name_of(ext: &serde_json::Value) -> Option<String> {
    let raw = ext.get("com.figma.modeName")?.as_str()?;
    let cleaned = clean_name(raw);
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

/// Walks the top-level object member by member, so the 1000-member limit stops the parse before
/// anything large is built.
struct TokensDoc;

impl<'de> Visitor<'de> for TokensDoc {
    type Value = (Vec<(String, serde_json::Value)>, Option<String>);

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a Figma tokens JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        use serde::de::Error as DeError;
        let mut entries = Vec::new();
        let mut mode_name = None;
        let mut members = 0usize;
        while let Some(key) = map.next_key::<String>()? {
            members += 1;
            if members > MAX_TOKENS_MEMBERS {
                return Err(A::Error::custom(format!(
                    "the file has more than {MAX_TOKENS_MEMBERS} top-level members"
                )));
            }
            if key == "$extensions" {
                let ext: serde_json::Value = map.next_value()?;
                mode_name = mode_name_of(&ext);
            } else {
                let value: serde_json::Value = map.next_value()?;
                entries.push((key, value));
            }
        }
        Ok((entries, mode_name))
    }
}

/// Reads one token's colour. Returns the opaque `#rrggbb` value and whether an alpha other than 1
/// was present (it is ignored). `$value.hex` wins; without it the sRGB components are rounded.
fn read_colour(name: &str, value: &serde_json::Value) -> Result<(String, bool), String> {
    let obj = value
        .as_object()
        .ok_or_else(|| format!("{name}: $value must be an object"))?;
    let mut non_opaque = false;
    if let Some(alpha) = obj.get("alpha") {
        let a = alpha
            .as_f64()
            .ok_or_else(|| format!("{name}: $value.alpha must be a number"))?;
        if (a - 1.0).abs() > 1e-9 {
            non_opaque = true;
        }
    }
    if let Some(hex) = obj.get("hex") {
        let raw = hex
            .as_str()
            .ok_or_else(|| format!("{name}: $value.hex must be a #rrggbb colour"))?
            .trim();
        let digits = raw
            .strip_prefix('#')
            .map(str::to_ascii_lowercase)
            .filter(|d| d.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| format!("{name}: $value.hex must be a #rrggbb colour"))?;
        return match digits.len() {
            6 => Ok((format!("#{digits}"), non_opaque)),
            8 => {
                let a = u8::from_str_radix(&digits[6..], 16).unwrap_or(0);
                if a != 255 {
                    non_opaque = true;
                }
                Ok((format!("#{}", &digits[..6]), non_opaque))
            }
            _ => Err(format!("{name}: $value.hex must be a #rrggbb colour")),
        };
    }
    let comps = obj
        .get("components")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{name}: $value has no hex or sRGB components"))?;
    if let Some(space) = obj.get("colorSpace") {
        let space = space
            .as_str()
            .ok_or_else(|| format!("{name}: $value.colorSpace must be a string"))?;
        if !space.eq_ignore_ascii_case("srgb") {
            return Err(format!("{name}: $value.colorSpace {space:?} is not sRGB"));
        }
    }
    if comps.len() < 3 {
        return Err(format!("{name}: $value.components must hold three sRGB values"));
    }
    let mut rgb = [0u8; 3];
    for (i, slot) in rgb.iter_mut().enumerate() {
        let n = comps[i]
            .as_f64()
            .ok_or_else(|| format!("{name}: $value.components must be numbers"))?;
        if !(0.0..=1.0).contains(&n) {
            return Err(format!("{name}: $value.components must be between 0 and 1"));
        }
        *slot = (n * 255.0).round() as u8;
    }
    if let Some(a) = comps.get(3).and_then(|v| v.as_f64()) {
        if (a - 1.0).abs() > 1e-9 {
            non_opaque = true;
        }
    }
    Ok((format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]), non_opaque))
}

/// Parses the text of one `.tokens.json` file (8.9). Files over the byte or member limit, files
/// with no recognised colour token and files with an invalid colour value are refused with a
/// clear message. Unknown names, non-colour tokens and non-opaque values are listed instead.
pub fn parse_tokens_text(raw: &str) -> Result<ParsedTokens, String> {
    if raw.len() as u64 > MAX_TOKENS_BYTES {
        return Err(over_size_message());
    }
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut de = serde_json::Deserializer::from_str(raw);
    let (entries, mode_name) = de
        .deserialize_map(TokensDoc)
        .map_err(|e| format!("this is not a Figma tokens file ({e})"))?;
    de.end().map_err(|e| format!("this is not a Figma tokens file ({e})"))?;

    let mut tokens = Palette::new();
    let mut unknown: Vec<String> = Vec::new();
    let mut not_color: Vec<String> = Vec::new();
    let mut alpha: Vec<String> = Vec::new();
    for (name, value) in entries {
        if !TOKENS.contains(&name.as_str()) {
            let shown: String = name.chars().take(80).collect();
            if !unknown.contains(&shown) {
                unknown.push(shown);
            }
            continue;
        }
        if value.get("$type").and_then(|v| v.as_str()) != Some("color") {
            if !not_color.contains(&name) {
                not_color.push(name);
            }
            continue;
        }
        let entry_value = value
            .get("$value")
            .ok_or_else(|| format!("{name}: $value is missing"))?;
        let (hex, non_opaque) = read_colour(&name, entry_value)?;
        tokens.insert(name.clone(), hex);
        if non_opaque && !alpha.contains(&name) {
            alpha.push(name);
        }
    }
    not_color.retain(|name| !tokens.contains_key(name));
    let token_order = |list: &mut Vec<String>| {
        list.sort_by_key(|name| TOKENS.iter().position(|t| t == name).unwrap_or(usize::MAX));
    };
    token_order(&mut not_color);
    token_order(&mut alpha);
    if tokens.is_empty() {
        return Err("the file has no PerfNotch colour token".to_string());
    }
    Ok(ParsedTokens { mode_name, tokens, unknown, not_color, alpha })
}

fn strip_suffix_ci<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    let at = text.len().checked_sub(suffix.len())?;
    if text.is_char_boundary(at) && text[at..].eq_ignore_ascii_case(suffix) {
        Some(&text[..at])
    } else {
        None
    }
}

/// The theme name a file suggests: its name without `.tokens.json` (or `.json`) and without a
/// trailing `.dark` / `.light`.
pub fn name_from_file(file_name: &str) -> String {
    let mut stem = file_name.trim();
    if let Some(rest) = strip_suffix_ci(stem, ".tokens.json") {
        stem = rest;
    } else if let Some(rest) = strip_suffix_ci(stem, ".json") {
        stem = rest;
    }
    if let Some(rest) = strip_suffix_ci(stem, ".dark").or_else(|| strip_suffix_ci(stem, ".light")) {
        stem = rest;
    }
    let cleaned = clean_name(stem);
    if cleaned.is_empty() {
        "Custom theme".to_string()
    } else {
        cleaned
    }
}

/// Reads one `.tokens.json` file from disk. The size is checked before the file is parsed.
pub fn read_tokens_file(path: &Path) -> Result<TokensPick, String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tokens.json")
        .to_string();
    let meta = std::fs::metadata(path).map_err(|e| format!("the file could not be read ({e})"))?;
    if !meta.is_file() {
        return Err("the chosen path is not a file".to_string());
    }
    if meta.len() > MAX_TOKENS_BYTES {
        return Err(over_size_message());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("the file could not be read ({e})"))?;
    if bytes.len() as u64 > MAX_TOKENS_BYTES {
        return Err(over_size_message());
    }
    let text = String::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text".to_string())?;
    let parsed = parse_tokens_text(&text)?;
    Ok(TokensPick {
        suggested_name: name_from_file(&file_name),
        file_name,
        mode_name: parsed.mode_name,
        tokens: parsed.tokens,
        unknown: parsed.unknown,
        not_color: parsed.not_color,
        alpha: parsed.alpha,
    })
}

/// The valid recognised tokens of a pick. A pick with no token, or with an invalid colour value,
/// is refused with the same message as the file parser.
fn pick_palette(pick: &TokensPick) -> Result<Palette, String> {
    let mut out = Palette::new();
    for name in TOKENS {
        if let Some(value) = pick.tokens.get(name) {
            let hex = normal_hex(value).ok_or_else(|| format!("{name}: not a valid #rrggbb colour"))?;
            out.insert(name.to_string(), hex);
        }
    }
    if out.is_empty() {
        return Err("the file has no PerfNotch colour token".to_string());
    }
    Ok(out)
}

/// Completes one mode's palette from the built-in Default palette and lists what was missing.
fn fill_palette(have: &Palette, mode: &str, notes: &mut Vec<ImportNote>) -> Palette {
    let def = default_theme();
    let fallback = if mode == "light" { &def.light } else { &def.dark };
    let missing: Vec<String> = TOKENS
        .iter()
        .filter(|name| !have.contains_key(**name))
        .map(|name| name.to_string())
        .collect();
    if !missing.is_empty() {
        notes.push(ImportNote::Missing { mode: mode.to_string(), tokens: missing });
    }
    sanitize_palette(have, fallback)
}

fn push_pick_notes(mode: &str, pick: &TokensPick, notes: &mut Vec<ImportNote>) {
    if !pick.alpha.is_empty() {
        notes.push(ImportNote::Alpha { mode: mode.to_string(), tokens: pick.alpha.clone() });
    }
    if !pick.unknown.is_empty() {
        notes.push(ImportNote::Unknown { mode: mode.to_string(), tokens: pick.unknown.clone() });
    }
    if !pick.not_color.is_empty() {
        notes.push(ImportNote::NotColor { mode: mode.to_string(), tokens: pick.not_color.clone() });
    }
}

/// Builds the custom theme an import creates: fills missing tokens from Default for each mode,
/// copies a single file into the other mode, makes the name unique and lists every adjustment.
pub fn build_import(
    store: &mut ThemeStore,
    name: &str,
    dark: Option<TokensPick>,
    light: Option<TokensPick>,
) -> Result<(Theme, Vec<ImportNote>), String> {
    if dark.is_none() && light.is_none() {
        return Err("Choose at least one palette file".to_string());
    }
    let dark_have = dark.as_ref().map(pick_palette).transpose()?;
    let light_have = light.as_ref().map(pick_palette).transpose()?;
    let mut notes = Vec::new();
    let (dark_pal, light_pal) = match (dark.as_ref(), light.as_ref(), dark_have, light_have) {
        (Some(d), Some(l), Some(dh), Some(lh)) => {
            push_pick_notes("dark", d, &mut notes);
            let dp = fill_palette(&dh, "dark", &mut notes);
            push_pick_notes("light", l, &mut notes);
            let lp = fill_palette(&lh, "light", &mut notes);
            (dp, lp)
        }
        (Some(d), None, Some(dh), None) => {
            push_pick_notes("dark", d, &mut notes);
            let dp = fill_palette(&dh, "dark", &mut notes);
            notes.push(ImportNote::Copied { mode: "light".to_string() });
            let lp = fill_palette(&dh, "light", &mut notes);
            (dp, lp)
        }
        (None, Some(l), None, Some(lh)) => {
            push_pick_notes("light", l, &mut notes);
            let lp = fill_palette(&lh, "light", &mut notes);
            notes.push(ImportNote::Copied { mode: "dark".to_string() });
            let dp = fill_palette(&lh, "dark", &mut notes);
            (dp, lp)
        }
        _ => return Err("Choose at least one palette file".to_string()),
    };
    let file_stem = dark
        .as_ref()
        .or(light.as_ref())
        .map(|p| p.suggested_name.clone())
        .unwrap_or_default();
    let typed = clean_name(name);
    let want = if typed.is_empty() { file_stem } else { typed };
    let all = store.all();
    let theme = Theme {
        id: new_custom_id(&all),
        name: fresh_name(&want, &all, None),
        builtin: false,
        dark: dark_pal,
        light: light_pal,
    };
    store.custom.push(theme.clone());
    Ok((theme, notes))
}

/// The theme name reduced to characters that are safe in a Windows file name.
pub fn safe_file_stem(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.trim().chars() {
        if c.is_alphanumeric() || c == '_' || c == ' ' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let cut: String = out.chars().take(60).collect();
    let stem = cut.trim_matches(|c: char| c == ' ' || c == '-' || c == '.').to_string();
    if stem.is_empty() {
        return "theme".to_string();
    }
    let upper = stem.to_ascii_uppercase();
    let digit = upper.len() == 4 && upper.as_bytes()[3].is_ascii_digit() && upper.as_bytes()[3] != b'0';
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT")) && digit);
    if reserved {
        format!("{stem}-theme")
    } else {
        stem
    }
}

#[derive(Serialize)]
struct ExportValue {
    #[serde(rename = "colorSpace")]
    color_space: &'static str,
    components: [f64; 3],
    alpha: u8,
    hex: String,
}

#[derive(Serialize)]
struct ExportToken {
    #[serde(rename = "$type")]
    kind: &'static str,
    #[serde(rename = "$value")]
    value: ExportValue,
}

#[derive(Serialize)]
struct ExportExtensions {
    #[serde(rename = "com.figma.modeName")]
    mode_name: &'static str,
}

struct ExportFile<'a> {
    palette: &'a Palette,
    mode_name: &'static str,
}

impl Serialize for ExportFile<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(TOKENS.len() + 1))?;
        for name in TOKENS {
            let hex = normal_hex(self.palette.get(name).map(String::as_str).unwrap_or(""))
                .unwrap_or_else(|| "#000000".to_string());
            let n = u32::from_str_radix(&hex[1..], 16).unwrap_or(0);
            let component = |shift: u32| {
                let byte = ((n >> shift) & 255) as u8;
                ((byte as f64 / 255.0) * 10_000.0).round() / 10_000.0
            };
            let value = ExportValue {
                color_space: "srgb",
                components: [component(16), component(8), component(0)],
                alpha: 1,
                hex,
            };
            map.serialize_entry(name, &ExportToken { kind: "color", value })?;
        }
        map.serialize_entry("$extensions", &ExportExtensions { mode_name: self.mode_name })?;
        map.end()
    }
}

/// One `.tokens.json` file in the native Figma variables format: the 15 tokens in TOKENS order,
/// then the root `$extensions` with the mode name. No Figma variable ids are invented.
pub fn tokens_file_json(palette: &Palette, mode: &str) -> String {
    let mode_name = if mode == "light" { "Light" } else { "Dark" };
    let file = ExportFile { palette, mode_name };
    serde_json::to_string_pretty(&file).unwrap_or_else(|_| "{}".to_string())
}

/// Writes `<stem>.dark.tokens.json` and `<stem>.light.tokens.json` into `folder`.
pub fn write_export(folder: &Path, theme: &Theme) -> Result<ExportOutcome, String> {
    let stem = safe_file_stem(&theme.name);
    let dark_name = format!("{stem}.dark.tokens.json");
    let light_name = format!("{stem}.light.tokens.json");
    for (file_name, mode) in [(&dark_name, "dark"), (&light_name, "light")] {
        let palette = if mode == "light" { &theme.light } else { &theme.dark };
        std::fs::write(folder.join(file_name), tokens_file_json(palette, mode).as_bytes())
            .map_err(|e| format!("{file_name} could not be written ({e})"))?;
    }
    Ok(ExportOutcome {
        folder: folder.display().to_string(),
        files: vec![dark_name, light_name],
    })
}

// ---------------- commands ----------------

/// Serializes the mutating commands so two quick clicks cannot write over each other.
static WRITES: Mutex<()> = Mutex::new(());

fn payload(app: &AppHandle) -> ThemesPayload {
    let st = app.state::<AppState>();
    let wanted = {
        let c = lock_or_recover(&st.cfg);
        c.theme_id.clone()
    };
    let store = lock_or_recover(&st.themes);
    ThemesPayload { active: store.active_id(&wanted), themes: store.all() }
}

/// The palette the notch should draw now: the Settings draft when one is being previewed,
/// otherwise the active theme's palette for the resolved appearance.
pub fn current_palette(app: &AppHandle) -> Palette {
    let mode = crate::resolved_theme(app);
    let st = app.state::<AppState>();
    let preview = lock_or_recover(&st.palette_preview).clone();
    if let Some(draft) = preview {
        return if mode == "light" { draft.light } else { draft.dark };
    }
    let wanted = {
        let c = lock_or_recover(&st.cfg);
        c.theme_id.clone()
    };
    let palette = lock_or_recover(&st.themes).palette(&wanted, mode);
    palette
}

pub fn emit_palette(app: &AppHandle) {
    let _ = app.emit("palette", current_palette(app));
    // A theme change can move the active theme to or from Default, which gates the adaptive pill
    // (8.2): the gate listens here so every theme command updates it the same way.
    crate::sync_adaptive(app);
}

fn store_active(app: &AppHandle, id: &str) {
    let st = app.state::<AppState>();
    let mut c = lock_or_recover(&st.cfg);
    c.theme_id = id.to_string();
    config::save(&c);
}

#[tauri::command]
pub fn get_themes(app: AppHandle) -> ThemesPayload {
    payload(&app)
}

#[tauri::command]
pub fn get_palette(app: AppHandle) -> Palette {
    current_palette(&app)
}

#[tauri::command]
pub fn select_theme(app: AppHandle, id: String) -> Result<ThemesPayload, String> {
    let resolved = {
        let st = app.state::<AppState>();
        let resolved = lock_or_recover(&st.themes).active_id(&id);
        resolved
    };
    {
        let st = app.state::<AppState>();
        store_active(&app, &resolved);
        *lock_or_recover(&st.palette_preview) = None;
    }
    emit_palette(&app);
    Ok(payload(&app))
}

/// Shows an unsaved draft on the notch (both palettes, so switching Light/Dark while the editor
/// is open previews the draft in that appearance too).
#[tauri::command]
pub fn preview_theme(app: AppHandle, draft: ThemeDraft) {
    let clean = {
        let st = app.state::<AppState>();
        let clean = lock_or_recover(&st.themes).sanitize_draft(&draft);
        clean
    };
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.palette_preview) = Some(clean);
    }
    emit_palette(&app);
}

/// Cancel or Back in the editor, and the closing of Settings: drop the draft, draw the saved theme.
#[tauri::command]
pub fn cancel_theme_preview(app: AppHandle) {
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.palette_preview) = None;
    }
    emit_palette(&app);
}

#[tauri::command]
pub fn save_theme(app: AppHandle, draft: ThemeDraft) -> Result<ThemesPayload, String> {
    let _writes = lock_or_recover(&WRITES);
    let mut candidate = {
        let st = app.state::<AppState>();
        let store = lock_or_recover(&st.themes).clone();
        store
    };
    let saved = match draft.id.as_deref() {
        Some(id) if candidate.has_custom(id) => candidate.update_custom(&draft),
        _ => Some(candidate.create_custom(&draft)),
    }
    .ok_or_else(|| "This theme can no longer be changed".to_string())?;
    candidate.save()?;
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.themes) = candidate;
        let mut c = lock_or_recover(&st.cfg);
        c.theme_id = saved.id.clone();
        config::save(&c);
        drop(c);
        *lock_or_recover(&st.palette_preview) = None;
    }
    emit_palette(&app);
    Ok(payload(&app))
}

/// An editable, unsaved copy of any theme: Settings opens it in the editor; Save writes it.
#[tauri::command]
pub fn duplicate_theme(app: AppHandle, id: String) -> Result<ThemeDraft, String> {
    let st = app.state::<AppState>();
    let store = lock_or_recover(&st.themes);
    store.copy_draft(&id).ok_or_else(|| "That theme does not exist".to_string())
}

#[tauri::command]
pub fn rename_theme(app: AppHandle, id: String, name: String) -> Result<ThemesPayload, String> {
    let _writes = lock_or_recover(&WRITES);
    let mut candidate = {
        let st = app.state::<AppState>();
        let store = lock_or_recover(&st.themes).clone();
        store
    };
    if !candidate.has_custom(&id) {
        return Err("Only custom themes can be renamed".to_string());
    }
    candidate.rename_custom(&id, &name).ok_or_else(|| "That theme does not exist".to_string())?;
    candidate.save()?;
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.themes) = candidate;
    }
    Ok(payload(&app))
}

/// The window title a native dialog shows: the Settings page sends it in the current language,
/// cut to one short line; the English fallback covers a caller that sends none.
fn dialog_title(raw: Option<String>, fallback: &str) -> String {
    let cleaned: String = raw
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(120)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned.to_string()
    }
}

/// Opens the native picker for one palette file and reads it; `None` when the user cancels.
/// Blocking (8.9): the command runs off the main thread so the window stays responsive.
#[tauri::command(async)]
pub fn pick_tokens_file(
    app: AppHandle,
    mode: String,
    title: Option<String>,
) -> Result<Option<TokensPick>, String> {
    let fallback = if mode == "light" {
        "Choose the Light palette (.tokens.json)"
    } else {
        "Choose the Dark palette (.tokens.json)"
    };
    let picked = app
        .dialog()
        .file()
        .set_title(dialog_title(title, fallback))
        .add_filter("Figma tokens", &["json"])
        .blocking_pick_file();
    let Some(picked) = picked else { return Ok(None); };
    let path = picked.into_path().map_err(|_| "That file cannot be read".to_string())?;
    read_tokens_file(&path).map(Some)
}

/// Creates a custom theme from the picked palettes, writes `themes.json` and makes it active.
#[tauri::command(async)]
pub fn import_theme(
    app: AppHandle,
    name: String,
    dark: Option<TokensPick>,
    light: Option<TokensPick>,
) -> Result<ImportOutcome, String> {
    let _writes = lock_or_recover(&WRITES);
    let mut candidate = {
        let st = app.state::<AppState>();
        let store = lock_or_recover(&st.themes).clone();
        store
    };
    let (saved, notes) = build_import(&mut candidate, &name, dark, light)?;
    candidate.save()?;
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.themes) = candidate;
        let mut c = lock_or_recover(&st.cfg);
        c.theme_id = saved.id.clone();
        config::save(&c);
        drop(c);
        *lock_or_recover(&st.palette_preview) = None;
    }
    emit_palette(&app);
    let payload = payload(&app);
    Ok(ImportOutcome { payload, name: saved.name, notes })
}

/// Opens a folder picker and writes the theme as `<name>.dark.tokens.json` and
/// `<name>.light.tokens.json`; `None` when the user cancels.
#[tauri::command(async)]
pub fn export_theme(
    app: AppHandle,
    id: String,
    title: Option<String>,
) -> Result<Option<ExportOutcome>, String> {
    let theme = {
        let st = app.state::<AppState>();
        let store = lock_or_recover(&st.themes);
        store.find(&id).ok_or_else(|| "That theme does not exist".to_string())?
    };
    let picked = app
        .dialog()
        .file()
        .set_title(dialog_title(title, "Choose an export folder"))
        .blocking_pick_folder();
    let Some(picked) = picked else { return Ok(None); };
    let folder = picked.into_path().map_err(|_| "That folder cannot be used".to_string())?;
    write_export(&folder, &theme).map(Some)
}

/// Deletes a custom theme. When it was the active one, Default takes over.
#[tauri::command]
pub fn delete_theme(app: AppHandle, id: String) -> Result<ThemesPayload, String> {
    let _writes = lock_or_recover(&WRITES);
    let mut candidate = {
        let st = app.state::<AppState>();
        let store = lock_or_recover(&st.themes).clone();
        store
    };
    if !candidate.has_custom(&id) {
        return Err("Only custom themes can be deleted".to_string());
    }
    candidate.remove_custom(&id);
    candidate.save()?;
    {
        let st = app.state::<AppState>();
        *lock_or_recover(&st.themes) = candidate;
        let mut c = lock_or_recover(&st.cfg);
        if c.theme_id == id {
            c.theme_id = DEFAULT_ID.to_string();
            config::save(&c);
        }
        drop(c);
        *lock_or_recover(&st.palette_preview) = None;
    }
    emit_palette(&app);
    Ok(payload(&app))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "perfnotch-themes-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn linear(channel: u8) -> f64 {
        let c = channel as f64 / 255.0;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }

    fn luminance(hex: &str) -> f64 {
        assert!(valid_hex(hex), "{hex:?} is not #rrggbb");
        let n = u32::from_str_radix(&hex[1..], 16).unwrap();
        let r = ((n >> 16) & 255) as u8;
        let g = ((n >> 8) & 255) as u8;
        let b = (n & 255) as u8;
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }

    fn contrast(a: &str, b: &str) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn draft_of(theme: &Theme) -> ThemeDraft {
        ThemeDraft {
            id: if theme.builtin { None } else { Some(theme.id.clone()) },
            name: theme.name.clone(),
            dark: theme.dark.clone(),
            light: theme.light.clone(),
        }
    }

    #[test]
    fn built_in_presets_carry_the_fifteen_tokens_in_both_palettes() {
        let themes = builtin_themes();
        let ids: Vec<&str> = themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["default", "amber", "ocean", "forest", "lavender", "oled"]);
        assert!(themes.iter().all(|t| t.builtin));
        assert_eq!(themes[0], default_theme());
        let mut want: Vec<&str> = TOKENS.to_vec();
        want.sort();
        for theme in &themes {
            for (mode, palette) in [("dark", &theme.dark), ("light", &theme.light)] {
                let mut names: Vec<&str> = palette.keys().map(String::as_str).collect();
                names.sort();
                assert_eq!(names, want, "{}/{} must declare exactly the 15 tokens", theme.id, mode);
                for (token, value) in palette {
                    assert!(valid_hex(value), "{}/{}/{} = {value:?} is not opaque #rrggbb", theme.id, mode, token);
                }
            }
        }
    }

    #[test]
    fn the_default_palette_is_the_one_the_page_was_drawn_with() {
        let def = default_theme();
        assert_eq!(def.dark["background"], "#000000");
        assert_eq!(def.dark["border"], "#2e2e2e");
        assert_eq!(def.dark["border_rest"], "#5c5c5c");
        assert_eq!(def.dark["ok"], "#00ff88");
        assert_eq!(def.dark["critical"], "#ff3f00");
        assert_eq!(def.dark["glass"], "#1c1c22");
        assert_eq!(def.light["background"], "#f5f5f7");
        assert_eq!(def.light["border"], "#d2d2d7");
        assert_eq!(def.light["border_rest"], "#86868b");
        assert_eq!(def.light["ok"], "#00a356");
        assert_eq!(def.light["warning"], "#c77700");
        assert_eq!(def.light["text"], "#1d1d1f");
    }

    #[test]
    fn presets_keep_text_readable_and_rings_distinct() {
        for theme in builtin_themes() {
            for (mode, palette) in [("dark", &theme.dark), ("light", &theme.light)] {
                let bg = &palette["background"];
                assert!(
                    contrast(&palette["text"], bg) >= 4.5,
                    "{}/{mode}: text contrast {:.2}",
                    theme.id,
                    contrast(&palette["text"], bg)
                );
                assert!(
                    contrast(&palette["border_rest"], bg) >= 3.0,
                    "{}/{mode}: resting border contrast {:.2}",
                    theme.id,
                    contrast(&palette["border_rest"], bg)
                );
                let rings = [&palette["ok"], &palette["warning"], &palette["critical"]];
                for (i, a) in rings.iter().enumerate() {
                    assert_ne!(*a, bg, "{}/{mode}: a ring matches the pill fill", theme.id);
                    assert!(contrast(a, bg) >= 1.8, "{}/{mode}: ring {i} vanishes into the pill", theme.id);
                    for b in &rings[i + 1..] {
                        assert_ne!(a, b, "{}/{mode}: two rings share a colour", theme.id);
                    }
                }
            }
        }
    }

    #[test]
    fn only_opaque_six_digit_hex_passes_validation() {
        assert!(valid_hex("#1a2b3c"));
        assert!(valid_hex("#AABBCC"));
        assert!(!valid_hex("1a2b3c"));
        assert!(!valid_hex("#1a2b3"));
        assert!(!valid_hex("#1a2b3c4d"));
        assert!(!valid_hex("#ggg000"));
        assert!(!valid_hex(""));
        assert_eq!(normal_hex(" #AABBCC "), Some("#aabbcc".to_string()));
        assert_eq!(normal_hex("#12345"), None);
        let def = default_theme();
        let mut broken = def.dark.clone();
        broken.insert("background".into(), "red".into());
        broken.remove("text");
        broken.insert("ok".into(), "#00FF88".into());
        let clean = sanitize_palette(&broken, &def.dark);
        assert_eq!(clean["background"], def.dark["background"], "an invalid value falls back");
        assert_eq!(clean["text"], def.dark["text"], "a missing token falls back");
        assert_eq!(clean["ok"], "#00ff88", "a valid value is kept and lowered");
        assert_eq!(clean.len(), 15);
    }

    #[test]
    fn names_are_trimmed_capped_and_made_unique() {
        assert_eq!(clean_name("  Amber  "), "Amber");
        assert_eq!(clean_name("a\nb"), "a b");
        assert_eq!(clean_name(&"x".repeat(60)).chars().count(), 40);
        let themes = builtin_themes();
        assert_eq!(fresh_name("Amber", &themes, None), "Amber 2");
        assert_eq!(fresh_name("amber", &themes, Some("amber")), "amber", "its own name needs no suffix");
        assert_eq!(fresh_name("", &themes, None), "Custom theme");
        let mut store = ThemeStore::empty();
        let a = store.create_custom(&ThemeDraft { id: None, name: "Mine".into(), ..draft_of(&default_theme()) });
        let b = store.create_custom(&ThemeDraft { id: None, name: "mine".into(), ..draft_of(&default_theme()) });
        assert_eq!(a.name, "Mine");
        assert_eq!(b.name, "mine 2");
        assert_ne!(a.id, b.id);
        for theme in [&a, &b] {
            assert!(theme.id.starts_with("c-") && theme.id.len() == 10, "{}", theme.id);
            assert!(theme.id[2..].chars().all(|c| c.is_ascii_hexdigit()));
            assert!(!theme.builtin);
        }
    }

    #[test]
    fn themes_json_round_trips_and_unknown_ids_fall_back_to_default() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("themes.json");
        let mut store = ThemeStore::empty();
        let created = store.create_custom(&ThemeDraft {
            id: None,
            name: "Mine".into(),
            dark: { let mut d = default_theme().dark; d.insert("background".into(), "#102030".into()); d },
            light: default_theme().light,
        });
        store.save_to(&path).unwrap();
        let raw: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["themes"][0]["id"], created.id);
        assert_eq!(raw["themes"][0]["dark"]["background"], "#102030");
        let back = ThemeStore::load_from(&path).unwrap();
        assert_eq!(back, store);
        assert_eq!(back.custom.len(), 1);
        assert!(!back.custom[0].builtin, "built-ins cannot be shadowed or marked from the file");
        assert_eq!(back.palette(&created.id, "dark")["background"], "#102030");
        assert_eq!(back.palette("gone", "dark"), default_theme().dark);
        assert_eq!(back.palette("gone", "light"), default_theme().light);
        assert_eq!(back.active_id("gone"), "default");
        assert_eq!(back.active_id(&created.id), created.id);
        assert_eq!(back.active_id("amber"), "amber");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_missing_themes_file_is_empty_and_bad_files_are_refused() {
        let dir = temp_dir("bad");
        let path = dir.join("themes.json");
        assert_eq!(ThemeStore::load_from(&path).unwrap(), ThemeStore::empty());
        std::fs::write(&path, "{ not json").unwrap();
        assert!(ThemeStore::load_from(&path).is_err());
        std::fs::write(&path, r#"{"version":2,"themes":[]}"#).unwrap();
        assert!(ThemeStore::load_from(&path).is_err());
        // Built-in ids in the file are ignored; invalid colours fall back to Default's.
        std::fs::write(
            &path,
            r##"{"version":1,"themes":[
                {"id":"default","name":"Impostor","dark":{},"light":{}},
                {"id":"c-00000001","name":"Mine","builtin":true,"dark":{"background":"oops"},"light":{}},
                {"id":"c-00000001","name":"Twin","dark":{},"light":{}}
            ]}"##,
        )
        .unwrap();
        let store = ThemeStore::load_from(&path).unwrap();
        assert_eq!(store.custom.len(), 1);
        let mine = &store.custom[0];
        assert_eq!(mine.id, "c-00000001");
        assert_eq!(mine.name, "Mine");
        assert!(!mine.builtin);
        assert_eq!(mine.dark["background"], default_theme().dark["background"]);
        assert_eq!(mine.dark.len(), 15);
        assert_eq!(store.find("default").unwrap().name, "Default");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn drafts_create_update_duplicate_rename_and_delete() {
        let mut store = ThemeStore::empty();
        let def = default_theme();
        let mut dark = def.dark.clone();
        dark.insert("background".into(), "#112233".into());

        let made = store.create_custom(&ThemeDraft { id: None, name: "  Mine  ".into(), dark: dark.clone(), light: def.light.clone() });
        assert_eq!(made.name, "Mine");
        assert_eq!(made.dark["background"], "#112233");

        // Editing it keeps its id and name; a name collision gets a suffix.
        let mut edit = draft_of(&made);
        edit.name = "amber".into();
        let updated = store.update_custom(&edit).unwrap();
        assert_eq!(updated.id, made.id);
        assert_eq!(updated.name, "amber 2");
        // A draft can never rewrite a built-in.
        let forged = ThemeDraft { id: Some("amber".into()), name: "Hack".into(), ..draft_of(&def) };
        let other = store.create_custom(&forged);
        assert_ne!(other.id, "amber");
        assert!(!other.builtin);
        assert_eq!(store.find("amber").unwrap().name, "Amber");

        // Duplicate makes an unsaved editable copy; only Save persists it.
        let before = store.custom.len();
        let copy_builtin = store.copy_draft("amber").unwrap();
        assert_eq!(copy_builtin.id, None);
        assert_eq!(copy_builtin.name, "Amber copy");
        assert_eq!(store.custom.len(), before, "copying writes nothing before Save");
        let saved_copy = store.create_custom(&copy_builtin);
        assert_eq!(saved_copy.name, "Amber copy");
        assert!(!saved_copy.builtin);
        assert_eq!(store.copy_draft("amber").unwrap().name, "Amber copy 2");
        let copy_custom = store.copy_draft(&made.id).unwrap();
        assert_eq!(copy_custom.id, None);
        assert_eq!(copy_custom.name, "amber 2 copy");
        assert!(store.copy_draft("gone").is_none());

        // Rename of a built-in is refused by the command layer; in the store it is a no-op.
        assert!(store.rename_custom("default", "Nope").is_none());
        let renamed = store.rename_custom(&made.id, "   ").unwrap();
        assert_eq!(renamed.name, "amber 2", "an empty rename keeps the current name");
        let renamed = store.rename_custom(&made.id, "amber").unwrap();
        assert_eq!(renamed.name, "amber 2", "a built-in name collision still gets a free suffix");

        // Delete removes only custom themes.
        assert!(!store.remove_custom("default"));
        assert!(!store.remove_custom("amber"));
        assert!(store.remove_custom(&made.id));
        assert!(!store.has_custom(&made.id));
        assert!(store.find("default").is_some());
    }

    fn figma_token(hex: &str) -> serde_json::Value {
        serde_json::json!({
            "$type": "color",
            "$value": { "colorSpace": "srgb", "components": [0, 0, 0], "alpha": 1, "hex": hex },
            "$extensions": { "com.figma.variableId": "VariableID:1:16" }
        })
    }

    fn tokens_doc(mode: &str, pairs: &[(&str, &str)]) -> String {
        let mut root = serde_json::Map::new();
        for (name, hex) in pairs {
            root.insert((*name).to_string(), figma_token(hex));
        }
        root.insert("$extensions".to_string(), serde_json::json!({ "com.figma.modeName": mode }));
        serde_json::Value::Object(root).to_string()
    }

    fn theme_pairs(theme: &Theme, mode: &str) -> Vec<(String, String)> {
        let palette = if mode == "light" { &theme.light } else { &theme.dark };
        TOKENS.iter().map(|t| (t.to_string(), palette[*t].clone())).collect()
    }

    fn pick_from(parsed: &ParsedTokens, file_name: &str) -> TokensPick {
        TokensPick {
            file_name: file_name.to_string(),
            mode_name: parsed.mode_name.clone(),
            suggested_name: name_from_file(file_name),
            tokens: parsed.tokens.clone(),
            unknown: parsed.unknown.clone(),
            not_color: parsed.not_color.clone(),
            alpha: parsed.alpha.clone(),
        }
    }

    #[test]
    fn tokens_json_reads_figma_exports_and_their_modes() {
        let def = default_theme();
        let pairs = theme_pairs(&def, "dark");
        let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let parsed = parse_tokens_text(&tokens_doc("Dark", &borrowed)).unwrap();
        assert_eq!(parsed.mode_name.as_deref(), Some("Dark"));
        assert_eq!(parsed.tokens, def.dark);
        assert!(parsed.unknown.is_empty() && parsed.not_color.is_empty() && parsed.alpha.is_empty());

        // hex missing: computed from the sRGB components, rounded.
        let text = r##"{
            "ok": { "$type": "color", "$value": { "colorSpace": "srgb", "components": [0.2, 0.4, 0.6], "alpha": 1 } },
            "warning": { "$type": "color", "$value": { "colorSpace": "srgb", "components": [0.5, 0.999, 0], "alpha": 1 } },
            "$extensions": { "com.figma.modeName": "Mode 1" }
        }"##;
        let parsed = parse_tokens_text(text).unwrap();
        assert_eq!(parsed.tokens["ok"], "#336699");
        assert_eq!(parsed.tokens["warning"], "#80ff00");
        assert_eq!(parsed.mode_name.as_deref(), Some("Mode 1"));
        assert_eq!(parsed.tokens.len(), 2, "absent tokens are not invented by the parser");
    }

    #[test]
    fn tokens_json_lists_ignored_tokens_and_alpha_warnings() {
        let text = r##"{
            "background": { "$type": "color", "$value": { "colorSpace": "srgb", "components": [0, 0, 0], "alpha": 0.5, "hex": "#000000" }, "$extensions": { "com.figma.variableId": "VariableID:1:16", "com.figma.scopes": ["ALL_SCOPES"] } },
            "text": { "$type": "color", "$value": { "colorSpace": "srgb", "components": [1, 1, 1], "alpha": 1, "hex": "#ffffffe6" } },
            "card": { "$type": "color", "$value": { "colorSpace": "srgb", "components": [0.1, 0.1, 0.1], "alpha": 1, "hex": "#abcdef" } },
            "ok": { "$type": "number", "$value": 42 },
            "Space Token": { "$type": "color", "$value": { "hex": "#123456" } },
            "Radius/Card": { "$type": "color", "$value": { "hex": "#123456" } },
            "$extensions": { "com.figma.modeName": "Mode 1" }
        }"##;
        let parsed = parse_tokens_text(text).unwrap();
        assert_eq!(parsed.tokens.len(), 3);
        assert_eq!(parsed.tokens["background"], "#000000", "alpha is dropped, hex is kept");
        assert_eq!(parsed.tokens["text"], "#ffffff", "an 8-digit hex keeps its RGB part");
        assert_eq!(parsed.tokens["card"], "#abcdef");
        assert_eq!(parsed.alpha, vec!["background".to_string(), "text".to_string()]);
        assert_eq!(parsed.not_color, vec!["ok".to_string()]);
        assert_eq!(parsed.unknown, vec!["Space Token".to_string(), "Radius/Card".to_string()]);
        assert!(!parsed.tokens.contains_key("ok"));
    }

    #[test]
    fn tokens_json_refuses_invalid_colours_and_empty_files() {
        let bad = [
            r##"{"background":{"$type":"color","$value":{"hex":"#12345"}}}"##,
            r##"{"background":{"$type":"color","$value":{"hex":"red"}}}"##,
            r##"{"background":{"$type":"color","$value":{}}}"##,
            r##"{"background":{"$type":"color"}}"##,
            r##"{"background":{"$type":"color","$value":{"components":[0.1,0.2]}}}"##,
            r##"{"background":{"$type":"color","$value":{"components":[0.1,0.2,1.2]}}}"##,
            r##"{"background":{"$type":"color","$value":{"components":[0.1,0.2,"x"]}}}"##,
            r##"{"background":{"$type":"color","$value":{"hex":"#000000","alpha":"half"}}}"##,
            r##"{"background":{"$type":"color","$value":{"colorSpace":"display-p3","components":[0.1,0.2,0.3]}}}"##,
            r##"{"background":{"$type":"color","$value":"#000000"}}"##,
        ];
        for text in bad {
            let err = parse_tokens_text(text).unwrap_err();
            assert!(err.contains("background"), "{text} -> {err}");
        }
        // No recognised colour token at all: refused with a clear message.
        for text in [
            r##"{"brand":{"$type":"color","$value":{"hex":"#123456"}}}"##,
            r##"{"ok":{"$type":"number","$value":4}}"##,
            r##"{"background":42}"##,
        ] {
            let err = parse_tokens_text(text).unwrap_err();
            assert!(err.contains("no PerfNotch colour token"), "{text} -> {err}");
        }
        for text in ["[1,2,3]", "{ not json", "\"text\""] {
            let err = parse_tokens_text(text).unwrap_err();
            assert!(err.contains("Figma tokens"), "{text} -> {err}");
        }
        // A byte-order mark is harmless.
        let with_bom = format!("\u{feff}{}", tokens_doc("Dark", &[("ok", "#00FF88")]));
        assert_eq!(parse_tokens_text(&with_bom).unwrap().tokens["ok"], "#00ff88");
    }

    #[test]
    fn tokens_files_over_the_byte_or_member_limit_are_refused() {
        // Over 1 MB: refused before parsing, even when the content is not JSON.
        let huge = format!("{{{}", " ".repeat(MAX_TOKENS_BYTES as usize));
        let err = parse_tokens_text(&huge).unwrap_err();
        assert!(err.contains("larger than 1 MB"), "{err}");
        let dir = temp_dir("big");
        let path = dir.join("huge.tokens.json");
        std::fs::write(&path, "x".repeat(MAX_TOKENS_BYTES as usize + 1)).unwrap();
        let err = read_tokens_file(&path).unwrap_err();
        assert!(err.contains("larger than 1 MB"), "{err}");
        std::fs::remove_dir_all(dir).unwrap();

        // 1000 top-level members parse; 1001 are refused.
        let mut root = serde_json::Map::new();
        for i in 0..999 {
            root.insert(
                format!("extra{i}"),
                serde_json::json!({ "$type": "color", "$value": { "hex": "#010203" } }),
            );
        }
        root.insert("background".into(), figma_token("#000000"));
        assert_eq!(root.len(), 1000);
        let parsed = parse_tokens_text(&serde_json::Value::Object(root.clone()).to_string()).unwrap();
        assert_eq!(parsed.tokens["background"], "#000000");
        assert_eq!(parsed.unknown.len(), 999);
        root.insert(
            "extra999".into(),
            serde_json::json!({ "$type": "color", "$value": { "hex": "#010203" } }),
        );
        assert_eq!(root.len(), 1001);
        let err = parse_tokens_text(&serde_json::Value::Object(root).to_string()).unwrap_err();
        assert!(err.contains("1000"), "{err}");
    }

    #[test]
    fn a_tokens_file_is_read_through_the_picker_rules() {
        let dir = temp_dir("pick");
        let path = dir.join("Midnight.Ocean.dark.tokens.json");
        let def = default_theme();
        let pairs = theme_pairs(&def, "light");
        let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        std::fs::write(&path, tokens_doc("Mode 1", &borrowed)).unwrap();
        let pick = read_tokens_file(&path).unwrap();
        assert_eq!(pick.file_name, "Midnight.Ocean.dark.tokens.json");
        assert_eq!(pick.mode_name.as_deref(), Some("Mode 1"));
        assert_eq!(pick.suggested_name, "Midnight.Ocean");
        assert_eq!(pick.tokens, def.light);
        std::fs::remove_dir_all(dir).unwrap();

        assert_eq!(name_from_file("Amber.dark.tokens.json"), "Amber");
        assert_eq!(name_from_file("Amber.light.tokens.json"), "Amber");
        assert_eq!(name_from_file("Amber.LIGHT.TOKENS.JSON"), "Amber");
        assert_eq!(name_from_file("My theme.tokens.json"), "My theme");
        assert_eq!(name_from_file("plain.json"), "plain");
        assert_eq!(name_from_file("notes.txt"), "notes.txt", "only the Figma suffixes are removed");
        assert_eq!(name_from_file(".tokens.json"), "Custom theme");
        assert_eq!(name_from_file("  dark.tokens.json  "), "dark");
        assert_eq!(name_from_file("Amber.dark.dark.tokens.json"), "Amber.dark");
        assert_eq!(name_from_file(&format!("{}.tokens.json", "x".repeat(60))).chars().count(), 40);
    }

    #[test]
    fn import_fills_missing_tokens_and_copies_a_single_file() {
        let def = default_theme();
        let dark_only = ParsedTokens {
            mode_name: Some("Mode 1".into()),
            tokens: [("background".to_string(), "#102030".to_string())].into_iter().collect(),
            unknown: vec!["Brand".into()],
            not_color: vec!["ok".into()],
            alpha: vec![],
        };
        let pick = pick_from(&dark_only, "Night.dark.tokens.json");
        let mut store = ThemeStore::empty();
        let (theme, notes) = build_import(&mut store, "", Some(pick.clone()), None).unwrap();
        assert_eq!(theme.name, "Night", "an empty name starts from the file name");
        assert!(!theme.builtin);
        assert_eq!(theme.dark["background"], "#102030");
        assert_eq!(theme.dark["text"], def.dark["text"], "missing dark tokens come from Default dark");
        assert_eq!(theme.light["background"], "#102030", "one file is copied into the other mode");
        assert_eq!(theme.light["ok"], def.light["ok"], "missing light tokens come from Default light");
        assert_ne!(def.dark["ok"], def.light["ok"], "the two Default palettes differ");
        assert_eq!(theme.light.len(), 15);
        assert!(notes.contains(&ImportNote::Copied { mode: "light".into() }));
        assert!(notes.contains(&ImportNote::Unknown { mode: "dark".into(), tokens: vec!["Brand".into()] }));
        assert!(notes.contains(&ImportNote::NotColor { mode: "dark".into(), tokens: vec!["ok".into()] }));
        let missing = |mode: &str| {
            notes
                .iter()
                .find_map(|n| match n {
                    ImportNote::Missing { mode: m, tokens } if m == mode => Some(tokens.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        let missing_dark = missing("dark");
        assert_eq!(missing_dark.len(), 14);
        assert!(missing_dark.contains(&"ok".to_string()));
        assert!(!missing_dark.contains(&"background".to_string()));
        assert_eq!(missing("light").len(), 14, "the copied palette fills its missing tokens in light too");

        // Both files: each mode keeps its own palette, and no copy note appears.
        let light_only = ParsedTokens {
            mode_name: None,
            tokens: [("background".to_string(), "#fafafa".to_string())].into_iter().collect(),
            unknown: vec![],
            not_color: vec![],
            alpha: vec!["background".into()],
        };
        let (both, notes) = build_import(
            &mut store,
            "  Twin  ",
            Some(pick_from(&dark_only, "Twin.dark.tokens.json")),
            Some(pick_from(&light_only, "Twin.light.tokens.json")),
        )
        .unwrap();
        assert_eq!(both.name, "Twin");
        assert_eq!(both.dark["background"], "#102030");
        assert_eq!(both.light["background"], "#fafafa");
        assert!(!notes.iter().any(|n| matches!(n, ImportNote::Copied { .. })));
        assert!(notes.contains(&ImportNote::Alpha { mode: "light".into(), tokens: vec!["background".into()] }));

        // A single Light file is copied into dark; dark's missing tokens come from Default dark.
        let light_file = ParsedTokens {
            mode_name: Some("Light".into()),
            tokens: [("text".to_string(), "#101010".to_string())].into_iter().collect(),
            unknown: vec![],
            not_color: vec![],
            alpha: vec![],
        };
        let (from_light, notes) =
            build_import(&mut store, "Day", None, Some(pick_from(&light_file, "Day.light.tokens.json"))).unwrap();
        assert_eq!(from_light.dark["text"], "#101010", "a Light file is copied into dark");
        assert_eq!(from_light.dark["ok"], def.dark["ok"], "dark missing tokens come from Default dark");
        assert_eq!(from_light.light["text"], "#101010");
        assert_eq!(from_light.light["ok"], def.light["ok"]);
        assert!(notes.contains(&ImportNote::Copied { mode: "dark".into() }));
        assert!(notes.iter().any(|n| matches!(
            n,
            ImportNote::Missing { mode, tokens }
                if mode == "dark" && tokens.len() == 14 && !tokens.contains(&"text".to_string())
        )));

        // A name already in use gets a suffix and every import gets a fresh id.
        let (again, _) = build_import(&mut store, "Twin", Some(pick.clone()), None).unwrap();
        assert_eq!(again.name, "Twin 2");
        assert_ne!(again.id, both.id);
        let dir = temp_dir("import");
        let path = dir.join("themes.json");
        store.save_to(&path).unwrap();
        let back = ThemeStore::load_from(&path).unwrap();
        assert_eq!(back.custom.len(), 4);
        assert_eq!(back.find(&again.id).unwrap().dark["background"], "#102030");
        assert_eq!(back.find(&again.id).unwrap().light["text"], def.light["text"]);
        std::fs::remove_dir_all(dir).unwrap();

        // Refusals: nothing chosen, no recognised token, invalid colour sent by the page.
        let mut empty = ThemeStore::empty();
        assert!(build_import(&mut empty, "X", None, None).is_err());
        let mut no_tokens = pick.clone();
        no_tokens.tokens.clear();
        assert!(build_import(&mut empty, "X", Some(no_tokens), None).is_err());
        let mut bad = pick;
        bad.tokens.insert("text".into(), "red".into());
        let err = build_import(&mut empty, "X", Some(bad), None).unwrap_err();
        assert!(err.contains("text"), "{err}");
        assert!(empty.custom.is_empty(), "a refused import writes nothing");
    }

    #[test]
    fn export_writes_figma_files_that_import_back() {
        let amber = builtin_themes().into_iter().find(|t| t.id == "amber").unwrap();
        let json = tokens_file_json(&amber.dark, "dark");
        let raw: serde_json::Value = serde_json::from_str(&json).unwrap();
        let root = raw.as_object().unwrap();
        assert_eq!(root.len(), 16, "15 tokens plus the root $extensions");
        assert_eq!(root["$extensions"]["com.figma.modeName"], "Dark");
        assert_eq!(root["$extensions"].as_object().unwrap().len(), 1);
        assert!(!json.contains("VariableID"), "no Figma variable ids are invented");
        for name in TOKENS {
            let token = raw.get(name).unwrap_or_else(|| panic!("export is missing {name}"));
            assert!(token.get("$extensions").is_none(), "{name}: token extensions are not exported");
            assert_eq!(token["$type"], "color");
            let value = &token["$value"];
            assert_eq!(value["colorSpace"], "srgb");
            assert_eq!(value["alpha"], 1);
            let hex = value["hex"].as_str().unwrap();
            assert_eq!(hex, amber.dark[name]);
            let comps = value["components"].as_array().unwrap();
            assert_eq!(comps.len(), 3);
            let mut rebuilt = String::from("#");
            for c in comps {
                let n = c.as_f64().unwrap();
                assert!((0.0..=1.0).contains(&n));
                rebuilt.push_str(&format!("{:02x}", (n * 255.0).round() as u8));
            }
            assert_eq!(rebuilt, hex, "{name}: rounded components must rebuild the hex");
        }
        // The root $extensions is written last, after the tokens.
        let last_ext = json.rfind("\"$extensions\"").unwrap();
        assert!(json[last_ext..].contains("com.figma.modeName"));
        assert!(json.find("\"background\"").unwrap() < last_ext);

        // Every preset in both modes parses back to the same palette with no warnings.
        for theme in builtin_themes() {
            for (mode, palette) in [("dark", &theme.dark), ("light", &theme.light)] {
                let parsed = parse_tokens_text(&tokens_file_json(palette, mode)).unwrap();
                assert_eq!(&parsed.tokens, palette, "{}/{mode} export does not round-trip", theme.id);
                assert!(parsed.unknown.is_empty() && parsed.not_color.is_empty() && parsed.alpha.is_empty());
                let want_mode = if mode == "light" { "Light" } else { "Dark" };
                assert_eq!(parsed.mode_name.as_deref(), Some(want_mode));
            }
        }

        // Writing to a folder and reading both files back gives the same theme.
        let dir = temp_dir("export");
        let custom = Theme {
            id: "c-0000abcd".into(),
            name: "Midnight: Blue".into(),
            builtin: false,
            dark: amber.dark.clone(),
            light: default_theme().light,
        };
        let out = write_export(&dir, &custom).unwrap();
        assert_eq!(out.files, vec!["Midnight- Blue.dark.tokens.json".to_string(), "Midnight- Blue.light.tokens.json".to_string()]);
        assert_eq!(out.folder, dir.display().to_string());
        let dark_pick = read_tokens_file(&dir.join(&out.files[0])).unwrap();
        let light_pick = read_tokens_file(&dir.join(&out.files[1])).unwrap();
        assert_eq!(dark_pick.suggested_name, "Midnight- Blue");
        assert_eq!(dark_pick.mode_name.as_deref(), Some("Dark"));
        assert_eq!(light_pick.mode_name.as_deref(), Some("Light"));
        let mut store = ThemeStore::empty();
        let (back, notes) = build_import(&mut store, "", Some(dark_pick), Some(light_pick)).unwrap();
        assert_eq!(back.dark, custom.dark);
        assert_eq!(back.light, custom.light);
        assert!(notes.is_empty(), "a complete export imports with no notices: {notes:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn dialog_titles_stay_one_short_line() {
        assert_eq!(dialog_title(None, "Fallback"), "Fallback");
        assert_eq!(dialog_title(Some("   ".into()), "Fallback"), "Fallback");
        assert_eq!(dialog_title(Some("  Choisir\nun dossier  ".into()), "Fallback"), "Choisir un dossier");
        let long = dialog_title(Some("x".repeat(200)), "Fallback");
        assert_eq!(long.chars().count(), 120);
        assert_eq!(dialog_title(Some("x".repeat(120) + "  "), "Fallback").chars().count(), 120);
    }

    #[test]
    fn export_file_names_are_safe_and_short() {
        assert_eq!(safe_file_stem("Amber"), "Amber");
        assert_eq!(safe_file_stem("Amber copy"), "Amber copy");
        assert_eq!(safe_file_stem("Été clair"), "Été clair");
        assert_eq!(safe_file_stem("a/b\\c:d*e?f\"g<h>i|j"), "a-b-c-d-e-f-g-h-i-j");
        assert_eq!(safe_file_stem("  ..  "), "theme");
        assert_eq!(safe_file_stem(""), "theme");
        assert_eq!(safe_file_stem("  -  "), "theme");
        assert_eq!(safe_file_stem("CON"), "CON-theme");
        assert_eq!(safe_file_stem("com1"), "com1-theme");
        assert_eq!(safe_file_stem("Console"), "Console");
        assert_eq!(safe_file_stem(&"x".repeat(100)).chars().count(), 60);
        assert_eq!(safe_file_stem("Midnight: Blue"), "Midnight- Blue");
    }
}
