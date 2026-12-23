//! GPU usage from the Windows performance counters, category `GPU Engine`, summed over all
//! engines and capped at 100 %. Video-memory use comes from `GPU Adapter Memory` (dedicated bytes)
//! and the total dedicated memory from DXGI adapters. No administrator rights are needed.
//!
//! If the counters are missing the reading is `None` and the ring shows "—". Never a made-up value.

use super::{Detail, Indicator, Reading};
use std::time::Instant;

use windows::core::PCWSTR;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Sum the engine utilizations, ignoring negative/invalid samples, capped at 100 %.
/// An empty list means the counter gave no instances: not a 0 % reading, but unavailable.
fn engine_total(values: &[f64]) -> Option<f64> {
    let valid: Vec<f64> = values.iter().copied().filter(|v| v.is_finite() && *v >= 0.0).collect();
    if valid.is_empty() {
        return None;
    }
    Some(valid.iter().sum::<f64>().clamp(0.0, 100.0))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Query {
    handle: isize,
    engine: isize,
    memory: Option<isize>,
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.handle);
        }
    }
}

fn open_query() -> Option<Query> {
    let mut handle: isize = 0;
    if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) } != 0 {
        return None;
    }
    let mut engine: isize = 0;
    let engine_path = wide(r"\GPU Engine(*)\Utilization Percentage");
    if unsafe { PdhAddEnglishCounterW(handle, PCWSTR(engine_path.as_ptr()), 0, &mut engine) } != 0 {
        unsafe {
            let _ = PdhCloseQuery(handle);
        }
        return None;
    }
    let mut memory: isize = 0;
    let memory_path = wide(r"\GPU Adapter Memory(*)\Dedicated Usage");
    let memory = if unsafe { PdhAddEnglishCounterW(handle, PCWSTR(memory_path.as_ptr()), 0, &mut memory) } == 0 {
        Some(memory)
    } else {
        None
    };
    Some(Query { handle, engine, memory })
}

fn read_array(counter: isize) -> Option<Vec<f64>> {
    let mut size: u32 = 0;
    let mut count: u32 = 0;
    let mut status = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
    };
    if status == PDH_MORE_DATA && size > 0 {
        // PDH_FMT_COUNTERVALUE_ITEM_W is pointer-aligned; allocate 8-byte words.
        let mut buffer: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        status = unsafe {
            PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()),
            )
        };
        if status != 0 {
            return None;
        }
        let items = count as usize;
        let ptr = buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut values = Vec::with_capacity(items);
        for i in 0..items {
            let item = unsafe { &*ptr.add(i) };
            if item.FmtValue.CStatus == 0 {
                let value = unsafe { item.FmtValue.Anonymous.doubleValue };
                if value.is_finite() {
                    values.push(value);
                }
            }
        }
        Some(values)
    } else if status == 0 {
        Some(Vec::new())
    } else {
        None
    }
}

fn total_dedicated_vram() -> Option<u64> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut total: u64 = 0;
        for index in 0..16u32 {
            let Ok(adapter) = factory.EnumAdapters1(index) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            // Skip software adapters (DXGI_ADAPTER_FLAG_SOFTWARE = 2).
            if desc.Flags & 2 != 0 {
                continue;
            }
            total = total.saturating_add(desc.DedicatedVideoMemory as u64);
        }
        (total > 0).then_some(total)
    }
}

pub struct Gpu {
    query: Option<Query>,
    last_attempt: Option<Instant>,
    vram_total: Option<u64>,
    has_baseline: bool,
}

impl Gpu {
    pub fn new() -> Self {
        Self {
            query: None,
            last_attempt: None,
            vram_total: None,
            has_baseline: false,
        }
    }

    fn ensure_query(&mut self) {
        if self.query.is_some() {
            return;
        }
        let now = Instant::now();
        if self
            .last_attempt
            .is_some_and(|last| now.duration_since(last).as_secs() < 5)
        {
            return;
        }
        self.last_attempt = Some(now);
        self.query = open_query();
        if self.query.is_some() {
            self.vram_total = total_dedicated_vram();
            self.has_baseline = false;
        }
    }

    fn reading(&self, pct: Option<f64>, vram: Option<(f64, f64)>) -> Reading {
        let usage = match pct {
            Some(v) => format!("{}%", v.round() as i64),
            None => "—".to_string(),
        };
        let vram_text = match vram {
            Some((used, total)) if total > 0.0 => {
                format!("{:.1} GB / {:.1} GB", used / GIB, total / GIB)
            }
            _ => "—".to_string(),
        };
        let details = vec![
            Detail::new("Usage", usage),
            Detail::new("VRAM", vram_text),
        ];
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

impl Indicator for Gpu {
    fn id(&self) -> &'static str {
        "gpu"
    }
    fn label(&self) -> &'static str {
        "GPU"
    }
    fn order(&self) -> i32 {
        30
    }
    fn description(&self) -> &'static str {
        "Graphics processor usage"
    }

    fn sample(&mut self) -> Reading {
        self.ensure_query();
        if self.query.is_none() {
            return self.reading(None, None);
        }
        let (collected, engines, memory_values) = {
            let query = self.query.as_ref().expect("query checked above");
            let collected = unsafe { PdhCollectQueryData(query.handle) == 0 };
            let engines = if collected {
                read_array(query.engine)
            } else {
                None
            };
            let memory_values = if collected {
                query.memory.and_then(read_array)
            } else {
                None
            };
            (collected, engines, memory_values)
        };
        if !collected {
            return self.reading(None, None);
        }
        // First collection only establishes the rate baseline.
        if !self.has_baseline {
            self.has_baseline = true;
            return self.reading(None, None);
        }
        let pct = engines.and_then(|values| engine_total(&values));
        let vram = match (memory_values, self.vram_total) {
            (Some(values), Some(total)) if total > 0 => {
                let used: f64 = values
                    .iter()
                    .copied()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .sum();
                Some((used, total as f64))
            }
            _ => None,
        };
        self.reading(pct, vram)
    }

}

#[cfg(test)]
mod tests {
    use super::{engine_total, Gpu};
    use crate::indicators::Indicator;

    #[test]
    fn engine_usage_is_summed_and_capped_at_one_hundred() {
        assert_eq!(engine_total(&[12.0, 30.5]), Some(42.5));
        assert_eq!(engine_total(&[60.0, 70.0]), Some(100.0), "capped at 100 %");
        assert_eq!(engine_total(&[]), None, "no instances is unavailable, not 0 %");
        assert_eq!(engine_total(&[-4.0]), None);
        assert_eq!(engine_total(&[10.0, f64::NAN, -1.0]), Some(10.0));
    }

    #[test]
    fn a_gpu_without_counters_stays_missing() {
        let mut gpu = Gpu::new();
        let first = gpu.sample();
        assert_eq!(first.value, None);
        assert_eq!(first.text, "—");
    }
}
