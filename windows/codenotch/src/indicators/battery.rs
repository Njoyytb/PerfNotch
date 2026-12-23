//! Battery tab: the device's own battery (`GetSystemPowerStatus`) and, when possible, the
//! batteries of Bluetooth Low Energy devices that are connected and answer the standard Battery
//! Service. A device that does not answer is simply not listed; the system battery shows "—"
//! when Windows has no percentage to give.

use super::{Detail, DynamicGroup, Indicator, Reading, Severity};
use std::sync::{Arc, Mutex};

/// The tab these indicators belong to (see `TABS` in `indicators/mod.rs`).
pub const TAB: &str = "battery";

/// What Windows reports about the machine's battery, reduced to what the reading needs.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Power {
    ac_online: bool,
    no_battery: bool,
    charging: bool,
    percent: Option<f64>,
    /// Seconds of battery life left. `None` when unknown; Windows gives none while on AC.
    seconds: Option<u32>,
}

/// A low battery is bad news, the opposite of CPU load: 20 % or less is orange, 10 % or less red.
fn battery_severity(percent: f64) -> Severity {
    if percent <= 10.0 {
        Severity::Critical
    } else if percent <= 20.0 {
        Severity::Warning
    } else {
        Severity::Normal
    }
}

/// "2 h 05", "45 min", "30 s".
fn format_duration(seconds: u32) -> String {
    if seconds >= 3600 {
        format!("{} h {:02}", seconds / 3600, (seconds % 3600) / 60)
    } else if seconds >= 60 {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

/// Turns Windows' power state into the reading the ring and the card draw. Windows only reports
/// a remaining time while on battery (`BatteryLifeTime` is unknown on AC), so the time row shows
/// on battery alone and nothing pretends to know when a plugged-in battery will be full.
fn battery_reading(p: Power) -> Reading {
    let state = if p.no_battery {
        "No battery"
    } else if p.charging {
        "Charging"
    } else if p.ac_online {
        "Plugged in"
    } else {
        "Discharging"
    };
    let rows = |time: Option<String>| {
        let mut rows = vec![
            Detail::new("State", state),
            Detail::new("Power", if p.ac_online { "AC" } else { "Battery" }),
        ];
        if let Some(time) = time {
            rows.push(Detail::new("Remaining", time));
        }
        rows
    };
    match p.percent {
        Some(percent) if !p.no_battery => {
            let time = if p.ac_online {
                None
            } else {
                p.seconds.map(format_duration)
            };
            Reading {
                value: Some(percent),
                max: 100.0,
                unit: "%".into(),
                text: format!("{:.0}%", percent),
                severity: Some(battery_severity(percent)),
                details: rows(time),
            }
        }
        _ => {
            let mut reading = Reading::missing("%");
            reading.details = rows(None);
            reading
        }
    }
}

/// The device's own battery.
pub struct Battery;

impl Battery {
    pub fn new() -> Self {
        Self
    }
}

impl Indicator for Battery {
    fn id(&self) -> &str {
        "battery"
    }
    fn label(&self) -> &str {
        "BAT"
    }
    fn order(&self) -> i32 {
        10
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Device battery"
    }
    fn sample(&mut self) -> Reading {
        match read_power() {
            Some(power) => battery_reading(power),
            None => {
                let mut reading = Reading::missing("%");
                reading.details = vec![
                    Detail::new("State", "Unavailable"),
                    Detail::new("Power", "—"),
                ];
                reading
            }
        }
    }
}

fn read_power() -> Option<Power> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    let unknown = status.BatteryFlag == 255;
    let ac_online = status.ACLineStatus == 1;
    Some(Power {
        ac_online,
        no_battery: !unknown && status.BatteryFlag & 128 != 0,
        charging: status.BatteryFlag & 8 != 0,
        percent: (status.BatteryLifePercent != 255).then_some(status.BatteryLifePercent as f64),
        seconds: (!ac_online && status.BatteryLifeTime != u32::MAX)
            .then_some(status.BatteryLifeTime),
    })
}


// ------------------------- connected devices' batteries -------------------------

/// One connected Bluetooth device that answered with its battery level.
#[derive(Debug, Clone, PartialEq)]
struct DeviceBattery {
    id: String,
    name: String,
    label: String,
    percent: f64,
}

/// A short ring label from a device name: its first word, letters and digits only, at most six
/// characters, upper case ("Xbox Wireless Controller" → "XBOX", "Joy-Con (R)" → "JOYCON").
fn short_label(name: &str) -> String {
    let word = name.split_whitespace().next().unwrap_or("");
    let clean: String = word.chars().filter(|c| c.is_alphanumeric()).take(6).collect();
    if clean.is_empty() {
        "BT".to_string()
    } else {
        clean.to_uppercase()
    }
}

/// A stable indicator id for a device, from Windows' device id string.
fn device_key(source: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in source.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("battery_bt_{hash:08x}")
}

fn device_reading(device: &DeviceBattery) -> Reading {
    Reading {
        value: Some(device.percent),
        max: 100.0,
        unit: "%".into(),
        text: format!("{:.0}%", device.percent),
        severity: Some(battery_severity(device.percent)),
        details: vec![
            Detail::new("Device", device.name.clone()),
            Detail::new("Link", "Bluetooth LE"),
        ],
    }
}

struct DeviceSlot {
    device: DeviceBattery,
    order: i32,
}

impl Indicator for DeviceSlot {
    fn id(&self) -> &str {
        &self.device.id
    }
    fn label(&self) -> &str {
        &self.device.label
    }
    fn order(&self) -> i32 {
        self.order
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Bluetooth device battery"
    }
    fn sample(&mut self) -> Reading {
        device_reading(&self.device)
    }
}

/// The batteries of connected Bluetooth Low Energy devices. The scan runs on its own thread,
/// every twenty seconds, so a device that is slow to answer never holds up the other readings.
pub struct BatteryGroup {
    devices: Arc<Mutex<Vec<DeviceBattery>>>,
    started: bool,
}

impl BatteryGroup {
    pub fn new() -> Self {
        Self {
            devices: Arc::new(Mutex::new(Vec::new())),
            started: false,
        }
    }
}

impl DynamicGroup for BatteryGroup {
    fn indicators(&mut self) -> Vec<Box<dyn Indicator>> {
        if !self.started {
            self.started = true;
            #[cfg(not(test))]
            {
                let devices = self.devices.clone();
                std::thread::spawn(move || device_loop(devices));
            }
        }
        let list = self.devices.lock().unwrap_or_else(|e| e.into_inner()).clone();
        list.into_iter()
            .enumerate()
            .map(|(i, device)| {
                Box::new(DeviceSlot {
                    device,
                    order: 20 + i as i32,
                }) as Box<dyn Indicator>
            })
            .collect()
    }
}

pub fn device_group() -> Box<dyn DynamicGroup> {
    Box::new(BatteryGroup::new())
}

#[cfg(not(test))]
fn device_loop(devices: Arc<Mutex<Vec<DeviceBattery>>>) {
    // WinRT wants an apartment on this thread; an already-initialised thread is fine too.
    let _ = unsafe {
        windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED)
    };
    loop {
        let found = scan_bluetooth();
        *devices.lock().unwrap_or_else(|e| e.into_inner()) = found;
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}

/// Waits for a WinRT operation with a deadline, so a device that stops answering cannot hold
/// the Bluetooth thread forever.
#[cfg(not(test))]
fn wait<T: windows::core::RuntimeType + 'static>(
    operation: windows::Foundation::IAsyncOperation<T>,
) -> Option<T> {
    use windows::Foundation::AsyncStatus;
    const WAIT_MS: u64 = 8000;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(WAIT_MS);
    while operation.Status().ok()? == AsyncStatus::Started {
        if std::time::Instant::now() >= deadline {
            let _ = operation.Cancel();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    operation.GetResults().ok()
}

/// Connected Bluetooth LE devices with the standard Battery Service (0x180F) and Battery Level
/// characteristic (0x2A19). Classic Bluetooth headsets and phones do not expose a standard
/// battery level to Windows, so they are not listed.
#[cfg(not(test))]
fn scan_bluetooth() -> Vec<DeviceBattery> {
    use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothLEDevice};
    use windows::Devices::Enumeration::DeviceInformation;

    let mut found: Vec<DeviceBattery> = Vec::new();
    // Only devices Windows reports as connected: disconnected ones need no query at all.
    let Some(infos) = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
        BluetoothConnectionStatus::Connected,
    )
    .ok()
    .and_then(|selector| DeviceInformation::FindAllAsyncAqsFilter(&selector).ok())
    .and_then(wait)
    else {
        return found;
    };
    for info in infos {
        let Some(id) = info.Id().ok() else { continue };
        let Some(device) = BluetoothLEDevice::FromIdAsync(&id).ok().and_then(wait) else {
            continue;
        };
        if device.ConnectionStatus().ok() != Some(BluetoothConnectionStatus::Connected) {
            continue;
        }
        let Some(level) = read_battery_level(&device) else { continue };
        let name = device
            .Name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_default()
            .trim()
            .to_string();
        found.push(DeviceBattery {
            id: device_key(&id.to_string_lossy()),
            label: short_label(&name),
            name: if name.is_empty() { "Bluetooth device".to_string() } else { name },
            percent: level as f64,
        });
    }
    found.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    found
}

/// The Battery Level characteristic of one connected device, 0–100.
#[cfg(not(test))]
fn read_battery_level(device: &windows::Devices::Bluetooth::BluetoothLEDevice) -> Option<u8> {
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;

    const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000_180f_0000_1000_8000_00805f9b34fb);
    let services = wait(device.GetGattServicesForUuidAsync(BATTERY_SERVICE).ok()?)?;
    if services.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    for service in services.Services().ok()? {
        let level = battery_level_of(&service);
        let _ = service.Close();
        if level.is_some() {
            return level;
        }
    }
    None
}

/// Reads the Battery Level characteristic (0x2A19) of one GATT service.
#[cfg(not(test))]
fn battery_level_of(
    service: &windows::Devices::Bluetooth::GenericAttributeProfile::GattDeviceService,
) -> Option<u8> {
    use windows::core::GUID;
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Storage::Streams::DataReader;

    const BATTERY_LEVEL: GUID = GUID::from_u128(0x0000_2a19_0000_1000_8000_00805f9b34fb);
    let characteristics = wait(service.GetCharacteristicsForUuidAsync(BATTERY_LEVEL).ok()?)?;
    if characteristics.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    for characteristic in characteristics.Characteristics().ok()? {
        let Some(read) = characteristic.ReadValueAsync().ok().and_then(wait) else {
            continue;
        };
        if read.Status().ok() != Some(GattCommunicationStatus::Success) {
            continue;
        }
        let Some(value) = read
            .Value()
            .ok()
            .and_then(|buffer| DataReader::FromBuffer(&buffer).ok())
            .and_then(|reader| reader.ReadByte().ok())
        else {
            continue;
        };
        if value <= 100 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{snapshot_of, Indicator, IndicatorSnapshot};

    fn power(percent: f64) -> Power {
        Power {
            ac_online: false,
            no_battery: false,
            charging: false,
            percent: Some(percent),
            seconds: Some(3660),
        }
    }

    fn detail<'a>(snap: &'a IndicatorSnapshot, label: &str) -> Option<&'a str> {
        snap.details.iter().find(|d| d.label == label).map(|d| d.value.as_str())
    }

    #[test]
    fn a_low_battery_turns_orange_at_twenty_and_red_at_ten() {
        assert_eq!(battery_severity(80.0), Severity::Normal);
        assert_eq!(battery_severity(21.0), Severity::Normal);
        assert_eq!(battery_severity(20.0), Severity::Warning);
        assert_eq!(battery_severity(11.0), Severity::Warning);
        assert_eq!(battery_severity(10.0), Severity::Critical);
        assert_eq!(battery_severity(3.0), Severity::Critical);
    }

    #[test]
    fn a_battery_reading_carries_state_power_and_time_on_battery_only() {
        let snap = snapshot_of(&Battery::new(), battery_reading(power(80.0)));
        assert_eq!(snap.tab, "battery");
        assert_eq!(snap.value, Some(80.0));
        assert_eq!(snap.text, "80%");
        assert_eq!(snap.severity, Severity::Normal);
        assert_eq!(detail(&snap, "State"), Some("Discharging"));
        assert_eq!(detail(&snap, "Power"), Some("Battery"));
        assert_eq!(detail(&snap, "Remaining"), Some("1 h 01"));

        let mut charging = power(80.0);
        charging.ac_online = true;
        charging.charging = true;
        charging.seconds = None;
        let snap = snapshot_of(&Battery::new(), battery_reading(charging));
        assert_eq!(detail(&snap, "State"), Some("Charging"));
        assert_eq!(detail(&snap, "Power"), Some("AC"));
        assert_eq!(
            detail(&snap, "Remaining"),
            None,
            "no remaining time on AC: Windows gives none, and nothing is invented"
        );
    }

    #[test]
    fn a_missing_percentage_or_no_battery_is_a_dash_and_never_invented() {
        let mut no_battery = power(50.0);
        no_battery.no_battery = true;
        let snap = snapshot_of(&Battery::new(), battery_reading(no_battery));
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert_eq!(snap.severity, Severity::Normal);
        assert_eq!(detail(&snap, "State"), Some("No battery"));

        let unknown = Power {
            ac_online: true,
            no_battery: false,
            charging: false,
            percent: None,
            seconds: None,
        };
        let snap = snapshot_of(&Battery::new(), battery_reading(unknown));
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert_eq!(detail(&snap, "State"), Some("Plugged in"));
        assert_eq!(detail(&snap, "Power"), Some("AC"));
        assert_eq!(detail(&snap, "Remaining"), None);
    }

    #[test]
    fn durations_read_as_hours_minutes_or_seconds() {
        assert_eq!(format_duration(3660), "1 h 01");
        assert_eq!(format_duration(7200), "2 h 00");
        assert_eq!(format_duration(2700), "45 min");
        assert_eq!(format_duration(45), "45 s");
    }

    #[test]
    fn device_labels_are_short_and_keys_are_stable() {
        assert_eq!(short_label("Xbox Wireless Controller"), "XBOX");
        assert_eq!(short_label("Joy-Con (R)"), "JOYCON");
        assert_eq!(short_label("  Jabra Elite 3"), "JABRA");
        assert_eq!(short_label(""), "BT");
        let key = device_key("BTHLE\\DEV_CCB0B36730D7\\7&3558C1CB&0&CCB0B36730D7");
        assert_eq!(key, device_key("BTHLE\\DEV_CCB0B36730D7\\7&3558C1CB&0&CCB0B36730D7"));
        assert!(key.starts_with("battery_bt_"));
        assert_ne!(key, device_key("BTHLE\\DEV_52B867827A6D\\7&3558C1CB&0&52B867827A6D"));
    }

    #[test]
    fn a_connected_device_battery_reading_shows_its_level_and_name() {
        let device = DeviceBattery {
            id: "battery_bt_12345678".into(),
            name: "Xbox Wireless Controller".into(),
            label: "XBOX".into(),
            percent: 65.0,
        };
        let mut slot = DeviceSlot { device, order: 20 };
        let reading = slot.sample();
        let snap = snapshot_of(&slot, reading);
        assert_eq!(snap.id, "battery_bt_12345678");
        assert_eq!(snap.label, "XBOX");
        assert_eq!(snap.tab, "battery");
        assert_eq!(snap.text, "65%");
        assert_eq!(snap.value, Some(65.0));
        assert_eq!(detail(&snap, "Device"), Some("Xbox Wireless Controller"));
        assert_eq!(detail(&snap, "Link"), Some("Bluetooth LE"));
    }

    #[test]
    fn the_group_turns_each_listed_device_into_a_slot_after_the_system_battery() {
        let mut group = BatteryGroup::new();
        {
            let mut devices = group.devices.lock().unwrap();
            devices.push(DeviceBattery {
                id: "battery_bt_00000001".into(),
                name: "Xbox Wireless Controller".into(),
                label: "XBOX".into(),
                percent: 65.0,
            });
            devices.push(DeviceBattery {
                id: "battery_bt_00000002".into(),
                name: "Jabra Elite 3".into(),
                label: "JABRA".into(),
                percent: 90.0,
            });
        }
        let mut slots = group.indicators();
        assert_eq!(slots.len(), 2);
        assert_eq!(
            (slots[0].id(), slots[0].label(), slots[0].order()),
            ("battery_bt_00000001", "XBOX", 20)
        );
        assert_eq!(
            (slots[1].id(), slots[1].label(), slots[1].order()),
            ("battery_bt_00000002", "JABRA", 21)
        );
        assert!(slots[0].order() > Battery::new().order(), "devices come after the device battery");
        let reading = slots[0].sample();
        let snap = snapshot_of(&*slots[0], reading);
        assert_eq!(snap.text, "65%");
        assert_eq!(snap.tab, "battery");
        assert!(slots.iter().all(|s| s.tab() == TAB));
    }
}
