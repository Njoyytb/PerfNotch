//! CPU usage from `GetSystemTimes`, compared with the previous reading once a second.

use super::{Detail, Indicator, Reading};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::{GetSystemInfo, SYSTEM_INFO};
use windows::Win32::System::Threading::GetSystemTimes;

pub struct Cpu {
    /// (idle, total) from the previous reading; None until the first baseline is taken.
    prev: Option<(u64, u64)>,
    cores: u32,
}

fn ft_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

fn read_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
    let idle = ft_to_u64(idle);
    let kernel = ft_to_u64(kernel);
    let user = ft_to_u64(user);
    // Kernel time includes idle time.
    Some((idle, kernel.saturating_add(user)))
}

fn logical_cores() -> u32 {
    unsafe {
        let mut info: SYSTEM_INFO = std::mem::zeroed();
        GetSystemInfo(&mut info);
        info.dwNumberOfProcessors
    }
}

impl Cpu {
    pub fn new() -> Self {
        let cores = match logical_cores() {
            0 => std::thread::available_parallelism()
                .map(|n| n.get() as u32)
                .unwrap_or(0),
            n => n,
        };
        Self { prev: None, cores }
    }

    fn reading(&self, pct: Option<f64>) -> Reading {
        let usage = match pct {
            Some(v) => format!("{}%", v.round() as i64),
            None => "—".to_string(),
        };
        let cores = if self.cores > 0 {
            self.cores.to_string()
        } else {
            "—".to_string()
        };
        let details = vec![Detail::new("Usage", usage), Detail::new("Cores", cores)];
        match pct {
            Some(v) => Reading::percent(v, details),
            None => {
                let mut reading = Reading::missing("%");
                reading.details = details;
                reading
            }
        }
    }
}

impl Indicator for Cpu {
    fn id(&self) -> &'static str {
        "cpu"
    }
    fn label(&self) -> &'static str {
        "CPU"
    }
    fn order(&self) -> i32 {
        10
    }
    fn description(&self) -> &'static str {
        "Processor usage"
    }

    fn sample(&mut self) -> Reading {
        let Some(current) = read_times() else {
            return self.reading(None);
        };
        let Some(previous) = self.prev.replace(current) else {
            // First call is the baseline; the next call one second later has a delta.
            return self.reading(None);
        };
        let delta_idle = current.0.saturating_sub(previous.0) as f64;
        let delta_total = current.1.saturating_sub(previous.1) as f64;
        if delta_total <= 0.0 {
            return self.reading(None);
        }
        let usage = ((1.0 - delta_idle / delta_total) * 100.0).clamp(0.0, 100.0);
        self.reading(Some(usage))
    }
}

#[cfg(test)]
mod tests {
    use super::Cpu;
    use crate::indicators::Indicator;

    #[test]
    fn a_first_reading_is_the_baseline_and_never_invented() {
        let mut cpu = Cpu::new();
        let first = cpu.sample();
        assert_eq!(first.value, None);
        assert_eq!(first.text, "—");
        let second = cpu.sample();
        if let Some(v) = second.value {
            assert!((0.0..=100.0).contains(&v));
        } else {
            assert_eq!(second.text, "—");
        }
    }
}
