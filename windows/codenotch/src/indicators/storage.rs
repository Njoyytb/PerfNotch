//! Storage tab: one ring per drive, internal disks first and external ones after them.
//! External drives are recognised by their bus, not only by the removable flag: a USB SSD
//! reports a fixed volume, and only the bus type tells it apart from an internal disk.

use super::{bytes_human, Detail, DynamicGroup, Indicator, Reading, Thresholds};
use std::collections::HashMap;

/// The tab these indicators belong to (see `TABS` in `indicators/mod.rs`).
pub const TAB: &str = "storage";

/// Drive kinds Windows reports (`GetDriveTypeW`).
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
/// `STORAGE_BUS_TYPE` values (`STORAGE_DEVICE_DESCRIPTOR.BusType`).
const BUS_1394: u32 = 4;
const BUS_USB: u32 = 7;
const BUS_SD: u32 = 12;

/// True for an external drive: a removable volume, or one attached over USB, SD or FireWire.
/// A soldered eMMC (MMC bus, fixed, not removable) stays internal.
fn is_external(drive_type: u32, bus_type: u32, removable: bool) -> bool {
    drive_type == DRIVE_REMOVABLE || removable || matches!(bus_type, BUS_USB | BUS_SD | BUS_1394)
}

/// The bus, written as people know it, for the card's Type row.
fn bus_name(bus_type: u32) -> &'static str {
    match bus_type {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 | 15 => "Virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        18 => "SCM",
        19 => "UFS",
        _ => "",
    }
}

/// "Internal", "Internal · NVMe", "External · USB".
fn kind_text(external: bool, bus_type: u32) -> String {
    let side = if external { "External" } else { "Internal" };
    match bus_name(bus_type) {
        "" => side.to_string(),
        bus => format!("{side} · {bus}"),
    }
}

/// Display order inside the tab: the system drive first, then the other internal drives, then
/// the external ones, each by drive letter.
fn drive_order(letter: char, external: bool, is_system: bool) -> i32 {
    let offset = letter.to_ascii_uppercase() as i32 - 'A' as i32;
    if external {
        50 + offset
    } else if is_system {
        10
    } else {
        11 + offset
    }
}

#[derive(Clone, Debug)]
struct DriveInfo {
    letter: char,
    external: bool,
    bus: u32,
    volume: String,
    total: u64,
    free: u64,
}

/// What does not change while a drive stays plugged in, probed once per drive letter: the bus
/// query (`DeviceIoControl`) is the costly part of the scan, so it does not run every second.
struct Known {
    bus: u32,
    removable: bool,
    volume: String,
}

/// The system drive's letter: `%SystemDrive%` when set, else the first internal drive.
fn system_drive(list: &[DriveInfo]) -> Option<char> {
    if let Ok(raw) = std::env::var("SystemDrive") {
        if let Some(letter) = raw.chars().next().map(|c| c.to_ascii_uppercase()) {
            if letter.is_ascii_uppercase() {
                return Some(letter);
            }
        }
    }
    list.iter().find(|d| !d.external).map(|d| d.letter)
}

/// The drive list read from Windows.
fn drives(known: &mut HashMap<char, Known>) -> Vec<DriveInfo> {
    win::drives(known)
}

/// One ring per drive; the set follows the drives plugged in or removed while PerfNotch runs.
pub struct StorageGroup {
    known: HashMap<char, Known>,
}

impl StorageGroup {
    pub fn new() -> Self {
        Self {
            known: HashMap::new(),
        }
    }
}

impl DynamicGroup for StorageGroup {
    fn indicators(&mut self) -> Vec<Box<dyn Indicator>> {
        let mut list = drives(&mut self.known);
        let system = system_drive(&list);
        list.sort_by_key(|d| drive_order(d.letter, d.external, Some(d.letter) == system));
        list.into_iter()
            .enumerate()
            .map(|(i, d)| Box::new(Disk::new(d, 10 + i as i32)) as Box<dyn Indicator>)
            .collect()
    }
}

pub fn group() -> Box<dyn DynamicGroup> {
    Box::new(StorageGroup::new())
}

struct Disk {
    id: String,
    label: String,
    order: i32,
    external: bool,
    bus: u32,
    volume: String,
    total: u64,
    free: u64,
}

impl Disk {
    fn new(drive: DriveInfo, order: i32) -> Self {
        let letter = drive.letter.to_ascii_uppercase();
        Self {
            id: format!("disk_{}", letter.to_ascii_lowercase()),
            label: format!("{letter}:"),
            order,
            external: drive.external,
            bus: drive.bus,
            volume: drive.volume,
            total: drive.total,
            free: drive.free,
        }
    }

    fn details(&self, used: u64) -> Vec<Detail> {
        let mut rows = vec![
            Detail::new("Used", bytes_human(used)),
            Detail::new("Free", bytes_human(self.free)),
            Detail::new("Total", bytes_human(self.total)),
            Detail::new("Type", kind_text(self.external, self.bus)),
        ];
        let volume = self.volume.trim();
        if !volume.is_empty() {
            rows.insert(1, Detail::new("Name", volume));
        }
        rows
    }
}

impl Indicator for Disk {
    fn id(&self) -> &str {
        &self.id
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn order(&self) -> i32 {
        self.order
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Drive space"
    }
    fn thresholds(&self) -> Thresholds {
        // A nearly full disk is the problem: orange from 80 % used, red above 90 %.
        Thresholds {
            warning: 0.80,
            critical: 0.90,
        }
    }
    fn sample(&mut self) -> Reading {
        if self.total == 0 {
            let mut reading = Reading::missing("%");
            reading.details = self.details(0);
            return reading;
        }
        let used = self.total.saturating_sub(self.free);
        let percent = used as f64 / self.total as f64 * 100.0;
        Reading::percent(percent, self.details(used))
    }
}

mod win {
    use super::{is_external, DriveInfo, Known, DRIVE_FIXED, DRIVE_REMOVABLE};
    use std::collections::HashMap;
    use std::ffi::c_void;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn drives(known: &mut HashMap<char, Known>) -> Vec<DriveInfo> {
        let mask = unsafe { GetLogicalDrives() };
        known.retain(|letter, _| mask & (1 << (*letter as u32 - 'A' as u32)) != 0);
        let mut out = Vec::new();
        for i in 0..26u32 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = (b'A' + i as u8) as char;
            let root = wide(&format!("{letter}:\\"));
            let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
            if drive_type != DRIVE_FIXED && drive_type != DRIVE_REMOVABLE {
                continue;
            }
            let mut total = 0u64;
            let mut free = 0u64;
            let read = unsafe {
                GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), None, Some(&mut total), Some(&mut free))
            };
            // An empty card reader is a removable drive with no media: nothing to show.
            if read.is_err() || total == 0 {
                continue;
            }
            let known = known.entry(letter).or_insert_with(|| {
                let (bus, removable) = bus_of(letter);
                Known {
                    bus,
                    removable,
                    volume: volume_name(&root),
                }
            });
            // A removable drive keeps its letter when its card is swapped: re-read its name.
            if drive_type == DRIVE_REMOVABLE {
                known.volume = volume_name(&root);
            }
            out.push(DriveInfo {
                letter,
                external: is_external(drive_type, known.bus, known.removable),
                bus: known.bus,
                volume: known.volume.clone(),
                total,
                free,
            });
        }
        out
    }

    /// The bus a volume sits on, and whether Windows calls its media removable. `(0, false)` when
    /// the volume cannot be queried; the removable flag of `GetDriveTypeW` still applies then.
    fn bus_of(letter: char) -> (u32, bool) {
        const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
        let path = wide(&format!("\\\\.\\{letter}:"));
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        };
        let Ok(handle) = handle else {
            return (0, false);
        };
        // STORAGE_PROPERTY_QUERY: StorageDeviceProperty (0), PropertyStandardQuery (0).
        let query = [0u8; 12];
        let mut answer = [0u8; 1024];
        let mut returned = 0u32;
        let read = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(query.as_ptr() as *const c_void),
                query.len() as u32,
                Some(answer.as_mut_ptr() as *mut c_void),
                answer.len() as u32,
                Some(&mut returned),
                None,
            )
        };
        let _ = unsafe { CloseHandle(handle) };
        if read.is_err() || returned < 32 {
            return (0, false);
        }
        // STORAGE_DEVICE_DESCRIPTOR: RemovableMedia at byte 10, BusType (4 bytes) at byte 28.
        let removable = answer[10] != 0;
        let bus = u32::from_ne_bytes([answer[28], answer[29], answer[30], answer[31]]);
        (bus, removable)
    }

    fn volume_name(root: &[u16]) -> String {
        let mut buf = [0u16; 261];
        let read = unsafe {
            GetVolumeInformationW(PCWSTR(root.as_ptr()), Some(&mut buf), None, None, None, None)
        };
        if read.is_err() {
            return String::new();
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{snapshot_of, Indicator, Severity};

    #[test]
    fn external_drives_are_recognised_by_bus_and_not_only_by_the_removable_flag() {
        assert!(!is_external(DRIVE_FIXED, 17, false), "an internal NVMe SSD is internal");
        assert!(!is_external(DRIVE_FIXED, 11, false), "an internal SATA disk is internal");
        assert!(!is_external(DRIVE_FIXED, 13, false), "soldered eMMC is internal");
        assert!(is_external(DRIVE_FIXED, BUS_USB, false), "a USB SSD reports a fixed volume");
        assert!(is_external(DRIVE_REMOVABLE, 0, false), "a USB key is removable");
        assert!(is_external(DRIVE_FIXED, BUS_SD, false), "an SD card is external");
        assert!(is_external(DRIVE_FIXED, 17, true), "Windows removable media is external");
    }

    #[test]
    fn the_card_names_the_drive_kind_and_bus() {
        assert_eq!(kind_text(false, 17), "Internal · NVMe");
        assert_eq!(kind_text(true, BUS_USB), "External · USB");
        assert_eq!(kind_text(true, 0), "External");
        assert_eq!(kind_text(false, 0), "Internal");
    }

    #[test]
    fn the_system_drive_comes_before_other_internal_drives_and_external_ones() {
        let order = |letter: char, external: bool, system: bool| drive_order(letter, external, system);
        let system = order('C', false, true);
        let data = order('D', false, false);
        let usb = order('E', true, false);
        let usb2 = order('F', true, false);
        assert!(system < data, "system drive first");
        assert!(data < usb, "internal drives before external ones");
        assert!(usb < usb2, "external drives by letter");
    }

    #[test]
    fn a_disk_reading_is_its_used_space_with_used_free_total_and_type() {
        let disk = DriveInfo {
            letter: 'C',
            external: false,
            bus: 17,
            volume: "OS".into(),
            total: 1000 * 1024 * 1024 * 1024,
            free: 100 * 1024 * 1024 * 1024,
        };
        let mut indicator = Disk::new(disk, 10);
        assert_eq!(indicator.id(), "disk_c");
        assert_eq!(indicator.label(), "C:");
        let reading = indicator.sample();
        let snap = snapshot_of(&indicator, reading);
        assert_eq!(snap.tab, "storage");
        assert_eq!(snap.value, Some(90.0));
        assert_eq!(snap.text, "90%");
        assert_eq!(snap.severity, Severity::Warning, "90 % is the critical threshold, not past it");
        let detail = |label: &str| snap.details.iter().find(|d| d.label == label).map(|d| d.value.clone());
        assert_eq!(detail("Used").as_deref(), Some("900.0 GB"));
        assert_eq!(detail("Free").as_deref(), Some("100.0 GB"));
        assert_eq!(detail("Total").as_deref(), Some("1000.0 GB"));
        assert_eq!(detail("Type").as_deref(), Some("Internal · NVMe"));
        assert_eq!(detail("Name").as_deref(), Some("OS"));
    }

    #[test]
    fn an_unknown_drive_size_is_a_dash_and_never_a_percentage() {
        let disk = DriveInfo {
            letter: 'E',
            external: true,
            bus: BUS_USB,
            volume: String::new(),
            total: 0,
            free: 0,
        };
        let mut indicator = Disk::new(disk, 54);
        let reading = indicator.sample();
        let snap = snapshot_of(&indicator, reading);
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert_eq!(snap.severity, Severity::Normal);
    }
}
