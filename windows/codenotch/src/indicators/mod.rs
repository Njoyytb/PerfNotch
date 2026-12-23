//! Indicator contract and registry.
//!
//! Every indicator is a small module that implements [`Indicator`] and returns a [`Reading`].
//! The active list lives only in [`Registry::active`]; the notch page and the hover card draw
//! whatever that registry contains, with no indicator-specific code in the UI.

use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

pub mod battery;
pub mod cpu;
pub mod gpu;
pub mod network;
pub mod nvidia;
pub mod ram;
pub mod storage;
#[cfg(test)]
pub mod disque;

/// One tab of the pill: a named group of indicators drawn together. The first tab is the main one
/// (CPU, RAM, GPU) and the one shown first unless Settings picks another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TabSnapshot {
    pub id: String,
    pub label: String,
}

/// The tabs, in the order the mouse wheel cycles them. The first one is the main tab.
pub const TABS: [(&str, &str); 5] = [
    ("main", "Main"),
    ("network", "Network"),
    ("temperature", "Temperature"),
    ("storage", "Storage"),
    ("battery", "Battery"),
];
/// The tab an indicator belongs to when it does not name one, and the default of a fresh install.
pub const DEFAULT_TAB: &str = "main";

/// The tabs in display order, as the notch page and Settings receive them.
pub fn tabs() -> Vec<TabSnapshot> {
    TABS.iter()
        .map(|(id, label)| TabSnapshot {
            id: (*id).to_string(),
            label: (*label).to_string(),
        })
        .collect()
}

/// A tab id that exists, or the main tab for an unknown or empty one.
pub fn tab_or_default(id: &str) -> String {
    if TABS.iter().any(|(known, _)| *known == id) {
        id.to_string()
    } else {
        DEFAULT_TAB.to_string()
    }
}

/// Where a tab sits in the wheel order; an unknown tab counts as the main one.
fn tab_index(id: &str) -> usize {
    TABS.iter().position(|(known, _)| *known == id).unwrap_or(0)
}

/// A byte count for the cards: `512 B`, `1.5 KB`, `12.4 MB`, `3.1 GB` (binary multiples).
pub fn bytes_human(bytes: u64) -> String {
    const K: f64 = 1024.0;
    const M: f64 = K * 1024.0;
    const G: f64 = M * 1024.0;
    const T: f64 = G * 1024.0;
    let b = bytes as f64;
    if b >= T {
        format!("{:.1} TB", b / T)
    } else if b >= G {
        format!("{:.1} GB", b / G)
    } else if b >= M {
        format!("{:.1} MB", b / M)
    } else if b >= K {
        format!("{:.1} KB", b / K)
    } else {
        format!("{:.0} B", b)
    }
}

/// How bad a reading is. The UI maps these three names to the ring colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Normal,
    Warning,
    Critical,
}

impl Severity {
    /// Default severity from a fraction of `max` and the indicator's thresholds.
    /// Warning starts at the warning threshold (60 %); critical is strictly above the critical
    /// threshold (85 %), so 85 % is still orange and only above 85 % is red.
    pub fn from_fraction(fraction: f64, warning: f64, critical: f64) -> Self {
        if !fraction.is_finite() {
            return Severity::Normal;
        }
        if fraction > critical {
            Severity::Critical
        } else if fraction >= warning {
            Severity::Warning
        } else {
            Severity::Normal
        }
    }
}

/// One row of the hover card: a label and its value, both supplied by the indicator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    pub label: String,
    pub value: String,
}

impl Detail {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// What one indicator reports at a point in time.
///
/// `value == None` means the measure is not available. The snapshot always renders it as "—"
/// and leaves the ring empty; the model never invents a value.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub value: Option<f64>,
    pub max: f64,
    pub unit: String,
    pub text: String,
    pub severity: Option<Severity>,
    pub details: Vec<Detail>,
}

impl Reading {
    /// The honest empty reading: no value, ring empty, text "—".
    pub fn missing(unit: impl Into<String>) -> Self {
        Self {
            value: None,
            max: 100.0,
            unit: unit.into(),
            text: "—".into(),
            severity: None,
            details: Vec::new(),
        }
    }

    /// A percentage reading (0–100), with text rounded to a whole percent.
    pub fn percent(value: f64, details: Vec<Detail>) -> Self {
        let value = value.clamp(0.0, 100.0);
        Self {
            value: Some(value),
            max: 100.0,
            unit: "%".into(),
            text: format!("{}%", value.round() as i64),
            severity: None,
            details,
        }
    }
}

/// Warning / critical thresholds as fractions of `max`. Defaults: 60 % and 85 %.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thresholds {
    pub warning: f64,
    pub critical: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            warning: 0.60,
            critical: 0.85,
        }
    }
}

/// The contract every indicator implements.
pub trait Indicator: Send {
    /// Unique name, e.g. "cpu", "ram", "gpu", "disk". An indicator that follows a drive or a
    /// device builds it from the thing it measures.
    fn id(&self) -> &str;
    /// Short name shown under the ring (six or seven characters at most).
    fn label(&self) -> &str;
    /// Position in the pill (lower comes first).
    fn order(&self) -> i32;
    /// The tab it appears in: "main" (the default) or another id from [`TABS`].
    fn tab(&self) -> &'static str {
        DEFAULT_TAB
    }
    /// Optional longer description.
    fn description(&self) -> &'static str {
        ""
    }
    /// True if the measure needs administrator rights.
    fn needs_admin(&self) -> bool {
        false
    }
    /// Optional colour thresholds; defaults to 60 % warning and 85 % critical.
    fn thresholds(&self) -> Thresholds {
        Thresholds::default()
    }
    /// Read the current value.
    fn sample(&mut self) -> Reading;
}

/// What the UI receives for every indicator. The fields are the whole language between the
/// backend and the page: the page never needs to know an indicator's name.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IndicatorSnapshot {
    pub id: String,
    pub label: String,
    pub tab: String,
    pub order: i32,
    pub description: String,
    pub needs_admin: bool,
    pub value: Option<f64>,
    pub max: f64,
    pub unit: String,
    pub text: String,
    pub severity: Severity,
    pub details: Vec<Detail>,
}

/// Turn one indicator and its reading into the snapshot, applying the honesty rule and the
/// default severity.
pub fn snapshot_of(indicator: &dyn Indicator, reading: Reading) -> IndicatorSnapshot {
    let value = reading.value.filter(|v| v.is_finite());
    let max = if reading.max.is_finite() && reading.max > 0.0 {
        reading.max
    } else {
        100.0
    };
    let (text, severity) = match value {
        None => ("—".to_string(), Severity::Normal),
        Some(v) => {
            let fraction = v / max;
            let thresholds = indicator.thresholds();
            let severity = reading
                .severity
                .unwrap_or_else(|| Severity::from_fraction(fraction, thresholds.warning, thresholds.critical));
            let text = if reading.text.trim().is_empty() || reading.text.trim() == "—" {
                format!("{:.0}{}", v, reading.unit)
            } else {
                reading.text
            };
            (text, severity)
        }
    };
    let mut details = reading.details;
    // A missing measure is never hidden, and an indicator that needs administrator rights always
    // says so in the card, whatever details it also supplies.
    if indicator.needs_admin() {
        details.push(Detail::new("Admin", "Administrator rights required"));
    }
    IndicatorSnapshot {
        id: indicator.id().to_string(),
        label: indicator.label().to_string(),
        tab: tab_or_default(indicator.tab()),
        order: indicator.order(),
        description: indicator.description().to_string(),
        needs_admin: indicator.needs_admin(),
        value,
        max,
        unit: reading.unit,
        text,
        severity,
        details,
    }
}

/// A group of indicators whose members change while PerfNotch runs: drives plugged in or out,
/// Bluetooth devices connecting or leaving. `indicators` is asked before every sampling round;
/// the registry samples the fixed indicators and these together, in tab then order.
pub trait DynamicGroup: Send {
    fn indicators(&mut self) -> Vec<Box<dyn Indicator>>;
}

/// The single ordered list of active indicators: the fixed ones, plus those of the dynamic
/// groups.
pub struct Registry {
    fixed: Vec<Box<dyn Indicator>>,
    groups: Vec<Box<dyn DynamicGroup>>,
}

impl Registry {
    pub fn new(indicators: Vec<Box<dyn Indicator>>) -> Self {
        let mut registry = Self {
            fixed: indicators,
            groups: Vec::new(),
        };
        registry.sort();
        registry
    }

    /// Display order: by tab first (in wheel order), then by `order` inside each tab.
    fn sort(&mut self) {
        self.fixed
            .sort_by_key(|indicator| (tab_index(indicator.tab()), indicator.order()));
    }

    /// Adds one fixed indicator, keeping display order.
    pub fn add(&mut self, indicator: Box<dyn Indicator>) {
        self.fixed.push(indicator);
        self.sort();
    }

    /// Adds a source of indicators that can change while the app runs.
    pub fn add_group(&mut self, group: Box<dyn DynamicGroup>) {
        self.groups.push(group);
    }

    /// Active indicators, in display order. Add a new fixed indicator here (one line), or a
    /// dynamic group with `add_group`.
    pub fn active() -> Self {
        let mut indicators: Vec<Box<dyn Indicator>> = vec![
            Box::new(cpu::Cpu::new()),
            Box::new(ram::Ram::new()),
            Box::new(gpu::Gpu::new()),
        ];
        indicators.extend(network::indicators());
        indicators.push(Box::new(nvidia::GpuTemp::new()));
        indicators.push(Box::new(battery::Battery::new()));
        let mut registry = Self::new(indicators);
        registry.add_group(storage::group());
        registry.add_group(battery::device_group());
        registry
    }

    pub fn len(&self) -> usize {
        self.fixed.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fixed.is_empty()
    }

    /// The fixed indicators' ids, in display order.
    pub fn ids(&self) -> Vec<&str> {
        self.fixed.iter().map(|i| i.id()).collect()
    }

    pub fn sample_all(&mut self) -> Vec<IndicatorSnapshot> {
        let mut dynamic: Vec<Box<dyn Indicator>> = Vec::new();
        for group in &mut self.groups {
            dynamic.extend(group.indicators());
        }
        // Sort the fixed and the dynamic ones together without moving either out of place, so
        // the registry stays whole even if one reading were to panic.
        let mut order: Vec<(bool, usize)> = self
            .fixed
            .iter()
            .enumerate()
            .map(|(i, _)| (false, i))
            .chain(dynamic.iter().enumerate().map(|(i, _)| (true, i)))
            .collect();
        order.sort_by_key(|slot| {
            let indicator: &dyn Indicator = if slot.0 {
                dynamic[slot.1].as_ref()
            } else {
                self.fixed[slot.1].as_ref()
            };
            (tab_index(indicator.tab()), indicator.order())
        });
        order
            .into_iter()
            .map(|(is_dynamic, i)| {
                let indicator: &mut dyn Indicator = if is_dynamic {
                    dynamic[i].as_mut()
                } else {
                    self.fixed[i].as_mut()
                };
                let reading = indicator.sample();
                snapshot_of(&*indicator, reading)
            })
            .collect()
    }
}

/// Samples every second, stores the snapshot and pushes it to the notch and the tray.
pub fn start(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(1));
        sample_and_emit(&app);
    });
}

pub fn sample_and_emit(app: &AppHandle) {
    let snapshot = {
        let state = app.state::<crate::AppState>();
        let mut registry = crate::lock_or_recover(&state.registry);
        registry.sample_all()
    };
    let changed = {
        let state = app.state::<crate::AppState>();
        let mut current = crate::lock_or_recover(&state.snapshot);
        let changed = *current != snapshot;
        *current = snapshot.clone();
        changed
    };
    if changed {
        crate::tray::refresh_menu(app);
        // Folded, the page shows only its resting pill: the rings are off screen, so a
        // per-second repaint would wake WebView2 for nothing. `set_hot` hands the page the
        // latest snapshot as soon as it opens again.
        if !crate::folded() {
            let _ = app.emit("indicators", &snapshot);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixed {
        id: &'static str,
        label: &'static str,
        order: i32,
        tab: &'static str,
        reading: Reading,
    }

    impl Indicator for Fixed {
        fn id(&self) -> &'static str {
            self.id
        }
        fn label(&self) -> &'static str {
            self.label
        }
        fn order(&self) -> i32 {
            self.order
        }
        fn tab(&self) -> &'static str {
            self.tab
        }
        fn sample(&mut self) -> Reading {
            self.reading.clone()
        }
    }

    #[test]
    fn a_missing_value_is_always_a_dash_and_never_invented() {
        let indicator = Fixed {
            id: "x",
            label: "X",
            order: 1,
            tab: "main",
            reading: Reading {
                value: None,
                max: 100.0,
                unit: "%".into(),
                text: "42%".into(),
                severity: Some(Severity::Critical),
                details: vec![],
            },
        };
        let snap = snapshot_of(&indicator, indicator.reading.clone());
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert_eq!(snap.severity, Severity::Normal);
    }

    #[test]
    fn default_severity_uses_sixty_and_eighty_five_percent() {
        let indicator = Fixed {
            id: "x",
            label: "X",
            order: 1,
            tab: "main",
            reading: Reading::percent(0.0, vec![]),
        };
        assert_eq!(Severity::from_fraction(0.59, 0.6, 0.85), Severity::Normal);
        assert_eq!(Severity::from_fraction(0.60, 0.6, 0.85), Severity::Warning);
        assert_eq!(Severity::from_fraction(0.84, 0.6, 0.85), Severity::Warning);
        assert_eq!(Severity::from_fraction(0.85, 0.6, 0.85), Severity::Warning, "85 % is still orange");
        assert_eq!(Severity::from_fraction(0.86, 0.6, 0.85), Severity::Critical, "red only above 85 %");
        let snap = snapshot_of(&indicator, Reading::percent(60.0, vec![]));
        assert_eq!(snap.text, "60%");
        assert_eq!(snap.severity, Severity::Warning);
    }

    struct AdminOnly;

    impl Indicator for AdminOnly {
        fn id(&self) -> &'static str {
            "admin"
        }
        fn label(&self) -> &'static str {
            "ADMIN"
        }
        fn order(&self) -> i32 {
            99
        }
        fn needs_admin(&self) -> bool {
            true
        }
        fn sample(&mut self) -> Reading {
            let mut reading = Reading::missing("%");
            reading.details = vec![Detail::new("Used", "—")];
            reading
        }
    }

    #[test]
    fn an_indicator_that_needs_admin_always_says_so_in_the_card_details() {
        let snap = snapshot_of(&AdminOnly, AdminOnly.sample());
        assert!(snap.needs_admin);
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert!(
            snap.details
                .iter()
                .any(|detail| detail.label == "Admin" && detail.value.contains("Administrator")),
            "the admin requirement is a detail row even when the indicator already has details"
        );
    }

    /// The dummy indicator is one file plus one line in the registry. This test appends it to
    /// the active registry exactly as a new indicator would be added, and checks that it comes
    /// out of the generic snapshot with its label, text, ring fraction and severity.
    #[test]
    fn the_dummy_indicator_joins_the_registry_without_touching_the_interface() {
        let mut registry = Registry::active();
        registry.add(Box::new(disque::Disque));
        let ids = registry.ids();
        for id in [
            "cpu",
            "ram",
            "gpu",
            "disque",
            "net_down",
            "net_up",
            "net_ping",
            "gpu_temp",
            "battery",
        ] {
            assert!(ids.contains(&id), "{id} is in the registry");
        }
        assert!(
            ids.iter().position(|id| *id == "disque") < ids.iter().position(|id| *id == "net_down"),
            "main-tab indicators come before the network tab"
        );
        let snapshots = registry.sample_all();
        let dummy = snapshots
            .iter()
            .find(|snapshot| snapshot.id == "disque")
            .expect("the dummy indicator is in the snapshot");
        assert_eq!(dummy.label, "DISK");
        assert_eq!(dummy.text, "50%");
        assert_eq!(dummy.value, Some(50.0));
        assert_eq!(dummy.max, 100.0);
        assert_eq!(dummy.severity, Severity::Normal);
        assert_eq!(dummy.order, 40);
        assert_eq!(dummy.tab, "main");
        assert_eq!(dummy.details.len(), 1);
        // The interface stays generic: no indicator id or label is written in the pages.
        for page in [
            include_str!("../../ui/notch.html"),
            include_str!("../../ui/settings.html"),
            include_str!("../../ui/carry.html"),
        ] {
            for needle in [
                "\"cpu\"", "\"ram\"", "\"gpu\"", "\"disque\"", "'cpu'", "'ram'", "'gpu'",
                "'disque'", "CPU", "RAM", "GPU", "DISK",
            ] {
                assert!(
                    !page.contains(needle),
                    "the interface hardcodes {needle:?}; it must draw only what the registry sends"
                );
            }
        }
    }

    #[test]
    fn the_registry_orders_indicators_by_order() {
        let mk = |id, order| {
            Box::new(Fixed {
                id,
                label: id,
                order,
                tab: "main",
                reading: Reading::missing("%"),
            }) as Box<dyn Indicator>
        };
        let mut registry = Registry::new(vec![mk("b", 2), mk("a", 1)]);
        assert_eq!(registry.ids(), vec!["a", "b"]);
        let snap = registry.sample_all();
        assert_eq!(snap.len(), 2);
        assert!(snap.iter().all(|s| s.text == "—"));
    }

    #[test]
    fn the_main_tab_comes_first_and_holds_cpu_ram_gpu() {
        assert_eq!(tabs()[0].id, "main", "the main tab is first in the wheel order");
        assert!(tabs().iter().any(|t| t.id == "network"), "the network tab exists");
        let snapshots = Registry::active().sample_all();
        for id in ["cpu", "ram", "gpu"] {
            let snap = snapshots.iter().find(|s| s.id == id).expect("main indicator present");
            assert_eq!(snap.tab, "main", "{id} stays on the main tab");
        }
        for id in ["net_down", "net_up", "net_ping"] {
            let snap = snapshots.iter().find(|s| s.id == id).expect("network indicator present");
            assert_eq!(snap.tab, "network", "{id} is on the network tab");
        }
        // Each tab's indicators form one block, in wheel order, with no tab coming back later.
        let mut last = 0usize;
        for snap in &snapshots {
            let index = TABS
                .iter()
                .position(|(id, _)| *id == snap.tab)
                .unwrap_or_else(|| panic!("{} names an unknown tab", snap.id));
            assert!(index >= last, "{} is out of tab order", snap.id);
            last = index;
        }
    }

    #[test]
    fn an_unknown_tab_falls_back_to_the_main_one() {
        assert_eq!(tab_or_default("network"), "network");
        assert_eq!(tab_or_default("main"), "main");
        assert_eq!(tab_or_default(""), "main");
        assert_eq!(tab_or_default("gone"), "main");
        assert_eq!(tabs()[0].id, DEFAULT_TAB);
    }

    #[test]
    fn every_tab_holds_its_indicators_in_wheel_order() {
        let ids: Vec<&str> = TABS.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            vec!["main", "network", "temperature", "storage", "battery"],
            "the main tab stays first"
        );
        let snapshots = Registry::active().sample_all();
        let tab_of = |id: &str| {
            snapshots
                .iter()
                .find(|s| s.id == id)
                .unwrap_or_else(|| panic!("{id} missing"))
                .tab
                .clone()
        };
        assert_eq!(tab_of("gpu"), "main");
        assert_eq!(tab_of("net_ping"), "network");
        assert_eq!(tab_of("gpu_temp"), "temperature");
        assert_eq!(tab_of("battery"), "battery");
        assert!(
            snapshots.iter().any(|s| s.tab == "storage"),
            "the storage tab lists this machine's drives"
        );
    }

    struct Growing {
        round: usize,
    }

    impl DynamicGroup for Growing {
        fn indicators(&mut self) -> Vec<Box<dyn Indicator>> {
            self.round += 1;
            (0..self.round.min(2))
                .map(|i| {
                    Box::new(Fixed {
                        id: if i == 0 { "dyn_a" } else { "dyn_b" },
                        label: "DYN",
                        order: 10 + i as i32,
                        tab: "storage",
                        reading: Reading::percent(25.0, vec![]),
                    }) as Box<dyn Indicator>
                })
                .collect()
        }
    }

    #[test]
    fn dynamic_groups_add_and_remove_indicators_between_rounds() {
        let mut registry = Registry::new(vec![Box::new(Fixed {
            id: "cpu",
            label: "CPU",
            order: 10,
            tab: "main",
            reading: Reading::percent(5.0, vec![]),
        }) as Box<dyn Indicator>]);
        registry.add_group(Box::new(Growing { round: 0 }));
        let first = registry.sample_all();
        let ids = |snap: &[IndicatorSnapshot]| snap.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&first), vec!["cpu", "dyn_a"], "a plugged-in drive appears after the fixed ones");
        let second = registry.sample_all();
        assert_eq!(ids(&second), vec!["cpu", "dyn_a", "dyn_b"]);
        let dyn_a = second.iter().find(|s| s.id == "dyn_a").unwrap();
        assert_eq!(dyn_a.tab, "storage");
        assert_eq!(dyn_a.value, Some(25.0));
    }

    #[test]
    fn an_indicator_joins_the_tab_it_names() {
        let mut registry = Registry::new(vec![Box::new(Fixed {
            id: "x",
            label: "X",
            order: 1,
            tab: "network",
            reading: Reading::percent(10.0, vec![]),
        }) as Box<dyn Indicator>]);
        assert_eq!(registry.sample_all()[0].tab, "network");
    }
}
