//! Memory usage from `GlobalMemoryStatusEx`: `(total - available) / total`.

use super::{Detail, Indicator, Reading};

use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub struct Ram;

impl Ram {
    pub fn new() -> Self {
        Ram
    }
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn gb(bytes: f64) -> String {
    format!("{:.1} GB", bytes / GIB)
}

fn read_memory() -> Option<(f64, f64)> {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut status) }.is_err() || status.ullTotalPhys == 0 {
        return None;
    }
    let total = status.ullTotalPhys as f64;
    let used = (total - status.ullAvailPhys as f64).max(0.0);
    Some((used, total))
}


impl Indicator for Ram {
    fn id(&self) -> &'static str {
        "ram"
    }
    fn label(&self) -> &'static str {
        "RAM"
    }
    fn order(&self) -> i32 {
        20
    }
    fn description(&self) -> &'static str {
        "Physical memory usage"
    }

    fn sample(&mut self) -> Reading {
        let Some((used, total)) = read_memory() else {
            return Reading::missing("%");
        };
        let pct = (used / total * 100.0).clamp(0.0, 100.0);
        let details = vec![
            Detail::new("Used", gb(used)),
            Detail::new("Total", gb(total)),
        ];
        Reading::percent(pct, details)
    }
}

#[cfg(test)]
mod tests {
    use super::Ram;
    use crate::indicators::Indicator;

    #[test]
    fn ram_is_a_percentage_with_used_and_total() {
        let mut ram = Ram::new();
        let reading = ram.sample();
        if let Some(v) = reading.value {
            assert!((0.0..=100.0).contains(&v));
            assert!(reading.text.ends_with('%'));
            assert!(reading.details.iter().any(|d| d.label == "Used"));
            assert!(reading.details.iter().any(|d| d.label == "Total"));
        } else {
            assert_eq!(reading.text, "—");
        }
    }
}
