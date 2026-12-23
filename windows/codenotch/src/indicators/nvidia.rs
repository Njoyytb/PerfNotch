//! GPU temperature from NVIDIA's own library (`nvapi64.dll`, loaded from System32), which needs
//! no administrator rights. Other vendors are not read here; a machine without an NVIDIA GPU
//! shows "—".

use super::{Detail, Indicator, Reading, Thresholds};

/// The tab this indicator belongs to (see `TABS` in `indicators/mod.rs`).
pub const TAB: &str = "temperature";

/// NVAPI's `NVAPI_THERMAL_TARGET_ALL`: ask for every sensor the card has.
const NVAPI_THERMAL_TARGET_ALL: u32 = 15;
/// `NV_THERMAL_TARGET` value of the GPU core.
const TARGET_GPU_CORE: u32 = 1;

/// One `NV_GPU_THERMAL_SENSOR` from `nvapi.h`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ThermalSensor {
    controller: u32,
    default_min_temp: i32,
    default_max_temp: i32,
    current_temp: i32,
    target: u32,
}

/// `NV_GPU_THERMAL_SETTINGS` version 2 from `nvapi.h`: a header and up to three sensors.
#[repr(C)]
#[derive(Clone, Copy)]
struct ThermalSettings {
    version: u32,
    count: u32,
    sensor: [ThermalSensor; 3],
}

/// Which sensor a temperature came from, as NVAPI names its targets.
fn sensor_name(target: u32) -> &'static str {
    match target {
        1 => "GPU core",
        2 => "GPU board",
        3 => "GPU memory",
        4 => "Power supply",
        5 => "Hotspot",
        _ => "Other sensor",
    }
}

/// Picks the GPU core's temperature from NVAPI's answer, with the name of the sensor it came
/// from. Sensors that report nothing usable (0 or a value outside 1–150 °C) are ignored, so a
/// sleeping GPU reads as missing, not 0 °C.
fn pick_temperature(settings: &ThermalSettings) -> Option<(f64, &'static str)> {
    let count = (settings.count as usize).min(settings.sensor.len());
    let mut fallback = None;
    for sensor in &settings.sensor[..count] {
        let temp = sensor.current_temp;
        if !(1..=150).contains(&temp) {
            continue;
        }
        if sensor.target == TARGET_GPU_CORE {
            return Some((temp as f64, sensor_name(sensor.target)));
        }
        if fallback.is_none() {
            fallback = Some((temp as f64, sensor_name(sensor.target)));
        }
    }
    fallback
}

mod nvapi {
    use super::{pick_temperature, ThermalSensor, ThermalSettings, NVAPI_THERMAL_TARGET_ALL};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::Mutex;
    use windows::core::{s, w};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    type QueryInterface = unsafe extern "C" fn(u32) -> *const c_void;
    type NvInit = unsafe extern "C" fn() -> i32;
    type EnumPhysicalGpus = unsafe extern "C" fn(*mut *mut c_void, *mut u32) -> i32;
    type GetThermalSettings = unsafe extern "C" fn(*mut c_void, u32, *mut ThermalSettings) -> i32;
    type GetFullName = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;

    // Function ids from `nvapi.h`; NVAPI hands out its functions through `nvapi_QueryInterface`.
    const NVAPI_INITIALIZE: u32 = 0x0150_E828;
    const NVAPI_ENUM_PHYSICAL_GPUS: u32 = 0xE5AC_921F;
    const NVAPI_GPU_GET_THERMAL_SETTINGS: u32 = 0xE364_0A56;
    const NVAPI_GPU_GET_FULL_NAME: u32 = 0xCEEE_8E9F;

    struct NvApi {
        /// The first physical GPU's `NvPhysicalGpuHandle`, kept as a number so the API can live
        /// in a shared static.
        handle: usize,
        get_thermal: GetThermalSettings,
        card: String,
    }

    unsafe fn lookup<T: Copy>(query: QueryInterface, id: u32) -> Option<T> {
        let pointer = query(id);
        if pointer.is_null() {
            None
        } else {
            Some(std::mem::transmute_copy(&pointer))
        }
    }

    impl NvApi {
        fn load() -> Option<Self> {
            unsafe {
                // Only System32: a stray nvapi64.dll next to the executable is never loaded.
                let module =
                    LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let proc = GetProcAddress(module, s!("nvapi_QueryInterface"))?;
                let query: QueryInterface = std::mem::transmute(proc);
                let init: NvInit = lookup(query, NVAPI_INITIALIZE)?;
                let enum_gpus: EnumPhysicalGpus = lookup(query, NVAPI_ENUM_PHYSICAL_GPUS)?;
                let get_thermal: GetThermalSettings =
                    lookup(query, NVAPI_GPU_GET_THERMAL_SETTINGS)?;
                if init() != 0 {
                    return None;
                }
                let mut handles = [std::ptr::null_mut::<c_void>(); 64];
                let mut count: u32 = 0;
                if enum_gpus(handles.as_mut_ptr(), &mut count) != 0 || count == 0 {
                    return None;
                }
                let handle = handles[0];
                let card = match lookup::<GetFullName>(query, NVAPI_GPU_GET_FULL_NAME) {
                    Some(full_name) => {
                        let mut buf = [0u8; 64];
                        if full_name(handle, buf.as_mut_ptr()) == 0 {
                            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                            String::from_utf8_lossy(&buf[..end]).trim().to_string()
                        } else {
                            String::new()
                        }
                    }
                    None => String::new(),
                };
                Some(Self {
                    handle: handle as usize,
                    get_thermal,
                    card,
                })
            }
        }

        fn temperature(&self) -> Option<(f64, &'static str)> {
            let mut settings = ThermalSettings {
                // MAKE_NVAPI_VERSION(NV_GPU_THERMAL_SETTINGS, 2): size | (version << 16).
                version: size_of::<ThermalSettings>() as u32 | (2 << 16),
                count: 3,
                sensor: [ThermalSensor::default(); 3],
            };
            let status = unsafe {
                (self.get_thermal)(
                    self.handle as *mut c_void,
                    NVAPI_THERMAL_TARGET_ALL,
                    &mut settings,
                )
            };
            if status != 0 {
                return None;
            }
            pick_temperature(&settings)
        }
    }

    /// The card's name and its temperature, from NVAPI loaded on first use. A failed load is
    /// not remembered: a GPU that was asleep or a driver still installing is picked up later.
    pub fn query() -> Option<(String, Option<(f64, &'static str)>)> {
        static API: Mutex<Option<NvApi>> = Mutex::new(None);
        let mut slot = API.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = NvApi::load();
        }
        slot.as_ref().map(|api| (api.card.clone(), api.temperature()))
    }
}

/// How often NVAPI is asked for the card's temperature. The driver takes a few hundred
/// milliseconds to answer and the reading moves slowly, so the question runs on its own thread
/// and never holds up the one-second sampling round.
#[cfg(not(test))]
const REFRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// The last answer from NVAPI, or nothing yet / no NVIDIA card.
#[derive(Default)]
struct Answer {
    card: Option<String>,
    reading: Option<(f64, &'static str)>,
}

pub struct GpuTemp {
    shared: std::sync::Arc<std::sync::Mutex<Answer>>,
}

#[cfg(not(test))]
fn watch(shared: std::sync::Arc<std::sync::Mutex<Answer>>) {
    use nvapi::query;
    std::thread::spawn(move || loop {
        let answer = query();
        {
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            match answer {
                Some((card, reading)) => {
                    slot.card = Some(card);
                    slot.reading = reading;
                }
                None => {
                    slot.card = None;
                    slot.reading = None;
                }
            }
        }
        std::thread::sleep(REFRESH);
    });
}

impl GpuTemp {
    pub fn new() -> Self {
        let shared = std::sync::Arc::new(std::sync::Mutex::new(Answer::default()));
        #[cfg(not(test))]
        watch(std::sync::Arc::clone(&shared));
        Self { shared }
    }
}

impl Indicator for GpuTemp {
    fn id(&self) -> &str {
        "gpu_temp"
    }
    fn label(&self) -> &str {
        "GPU"
    }
    fn order(&self) -> i32 {
        10
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "GPU temperature"
    }
    fn thresholds(&self) -> Thresholds {
        // The ring is full at 100 °C: orange from 70 °C, red above 85 °C.
        Thresholds {
            warning: 0.70,
            critical: 0.85,
        }
    }
    fn sample(&mut self) -> Reading {
        let (card, reading) = {
            let slot = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            (slot.card.clone(), slot.reading)
        };
        let card = card.filter(|name| !name.is_empty()).unwrap_or_else(|| "—".to_string());
        let sensor = reading.map(|(_, name)| name).unwrap_or("—");
        let details = vec![Detail::new("Card", card), Detail::new("Sensor", sensor)];
        match reading {
            Some((temp, _)) => Reading {
                value: Some(temp),
                max: 100.0,
                unit: "°C".into(),
                text: format!("{:.0}°C", temp),
                severity: None,
                details,
            },
            None => {
                let mut reading = Reading::missing("°C");
                reading.details = details;
                reading
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{snapshot_of, Indicator, Severity};

    fn sensor(current_temp: i32, target: u32) -> ThermalSensor {
        ThermalSensor {
            controller: 1,
            default_min_temp: 0,
            default_max_temp: 0,
            current_temp,
            target,
        }
    }

    #[test]
    fn the_core_sensor_is_preferred_and_a_sleeping_gpu_is_missing() {
        let mut settings = ThermalSettings {
            version: 0,
            count: 1,
            sensor: [sensor(49, 1), sensor(0, 0), sensor(0, 0)],
        };
        assert_eq!(pick_temperature(&settings), Some((49.0, "GPU core")));

        settings.count = 2;
        settings.sensor[0] = sensor(0, 1);
        settings.sensor[1] = sensor(55, 2);
        assert_eq!(
            pick_temperature(&settings),
            Some((55.0, "GPU board")),
            "a zero core sensor falls back to another sensor and names it"
        );

        settings.count = 1;
        settings.sensor[0] = sensor(0, 1);
        assert_eq!(pick_temperature(&settings), None, "a sleeping GPU is not 0 °C");

        settings.sensor[0] = sensor(200, 1);
        assert_eq!(pick_temperature(&settings), None, "an out-of-range value is not a temperature");

        settings.count = 3;
        settings.sensor = [sensor(40, 2), sensor(47, 1), sensor(50, 3)];
        assert_eq!(pick_temperature(&settings), Some((47.0, "GPU core")), "the core sensor wins");
    }

    #[test]
    fn the_temperature_ring_turns_orange_at_seventy_and_red_past_eighty_five() {
        let probe = GpuTemp::new();
        let t = probe.thresholds();
        let severity = |celsius: f64| Severity::from_fraction(celsius / 100.0, t.warning, t.critical);
        assert_eq!(severity(49.0), Severity::Normal);
        assert_eq!(severity(69.0), Severity::Normal);
        assert_eq!(severity(70.0), Severity::Warning);
        assert_eq!(severity(85.0), Severity::Warning);
        assert_eq!(severity(86.0), Severity::Critical);
    }

    #[test]
    fn a_missing_temperature_is_a_dash_and_never_invented() {
        let reading = Reading {
            value: None,
            max: 100.0,
            unit: "°C".into(),
            text: "0°C".into(),
            severity: None,
            details: vec![Detail::new("Card", "—"), Detail::new("Sensor", "—")],
        };
        let snap = snapshot_of(&GpuTemp::new(), reading);
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert_eq!(snap.severity, Severity::Normal);
        assert_eq!(snap.tab, "temperature");
    }
}
