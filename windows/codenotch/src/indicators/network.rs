//! Network tab: download and upload speed from the interface byte counters (`GetIfTable2`), and
//! the latency to a public IPv4 address with an ICMP echo (`IcmpSendEcho`). No administrator
//! rights are needed for any of it.

use super::{bytes_human, Detail, Indicator, Reading, Severity, Thresholds};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The tab these indicators belong to (see `TABS` in `indicators/mod.rs`).
pub const TAB: &str = "network";
/// The address pinged every second: a public anycast resolver, so it answers from anywhere.
const PING_TARGET: &str = "1.1.1.1";
#[cfg(not(test))]
const PING_TIMEOUT_MS: u32 = 1000;
/// The ping ring is full at this many milliseconds; warning at 50 ms, critical past 150 ms.
const PING_MAX_MS: f64 = 200.0;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The indicators of the network tab, in display order. Download and upload share one sampler, so
/// both speeds come from the same pair of counter readings.
pub fn indicators() -> Vec<Box<dyn Indicator>> {
    let traffic = Traffic::new();
    vec![
        Box::new(NetDown { traffic: traffic.clone() }),
        Box::new(NetUp { traffic }),
        Box::new(NetPing::new()),
    ]
}

// ---------------------------------- speed ----------------------------------

/// What the traffic sampler remembers between two reads.
#[derive(Default)]
struct TrafficState {
    prev: Option<(u64, u64, Instant)>,
    sampled_at: Option<Instant>,
    down_bps: Option<f64>,
    up_bps: Option<f64>,
    peak_down_bps: Option<f64>,
    peak_up_bps: Option<f64>,
    /// Bytes received and sent since PerfNotch started measuring (not the Windows counters, which
    /// count from boot).
    total_in: Option<u64>,
    total_out: Option<u64>,
}

#[derive(Clone, Copy, Default)]
struct SpeedState {
    down_bps: Option<f64>,
    up_bps: Option<f64>,
    peak_down_bps: Option<f64>,
    peak_up_bps: Option<f64>,
    total_in: Option<u64>,
    total_out: Option<u64>,
}

#[derive(Clone)]
struct Traffic(Arc<Mutex<TrafficState>>);

impl Traffic {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(TrafficState::default())))
    }

    /// Reads the interface counters, at most four times a second: the two speed indicators sample
    /// one after the other and must see the same interval.
    fn sample(&self) -> SpeedState {
        let now = Instant::now();
        let mut st = lock(&self.0);
        let recent = st.sampled_at.is_some_and(|t| now.duration_since(t) < Duration::from_millis(250));
        if !recent {
            st.sampled_at = Some(now);
            match read_counters() {
                None => {
                    st.prev = None;
                    st.down_bps = None;
                    st.up_bps = None;
                }
                Some((cin, cout)) => match st.prev.replace((cin, cout, now)) {
                    // The first read only establishes the baseline.
                    None => {
                        st.down_bps = None;
                        st.up_bps = None;
                    }
                    Some((pin, pout, pat)) => {
                        let secs = now.duration_since(pat).as_secs_f64();
                        match interval((pin, pout), (cin, cout), secs) {
                            Some((down, up, din, dout)) => {
                                st.down_bps = Some(down);
                                st.up_bps = Some(up);
                                st.total_in = Some(st.total_in.unwrap_or(0).saturating_add(din));
                                st.total_out = Some(st.total_out.unwrap_or(0).saturating_add(dout));
                                st.peak_down_bps = Some(st.peak_down_bps.map_or(down, |p| p.max(down)));
                                st.peak_up_bps = Some(st.peak_up_bps.map_or(up, |p| p.max(up)));
                            }
                            None => {
                                st.down_bps = None;
                                st.up_bps = None;
                            }
                        }
                    }
                },
            }
        }
        SpeedState {
            down_bps: st.down_bps,
            up_bps: st.up_bps,
            peak_down_bps: st.peak_down_bps,
            peak_up_bps: st.peak_up_bps,
            total_in: st.total_in,
            total_out: st.total_out,
        }
    }
}

/// Speeds in bits per second between two counter readings `secs` apart, with the byte deltas:
/// `(down, up, received, sent)`. `None` when the interval is too short to mean anything or a
/// counter went backwards (an adapter reset), so a reset is never turned into a negative speed.
fn interval(prev: (u64, u64), cur: (u64, u64), secs: f64) -> Option<(f64, f64, u64, u64)> {
    let (pin, pout) = prev;
    let (cin, cout) = cur;
    if !secs.is_finite() || secs < 0.05 || cin < pin || cout < pout {
        return None;
    }
    let din = cin - pin;
    let dout = cout - pout;
    Some((
        din as f64 * 8.0 / secs,
        dout as f64 * 8.0 / secs,
        din,
        dout,
    ))
}

/// Bytes received and sent on every hardware interface that is up. Loopback and virtual adapters
/// (VPN, Hyper-V, …) are left out so mirrored traffic is not counted twice. `None` when no
/// interface could be read.
fn read_counters() -> Option<(u64, u64)> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    let status = unsafe { GetIfTable2(&mut table) };
    if status.0 != 0 || table.is_null() {
        return None;
    }
    let mut total_in: u64 = 0;
    let mut total_out: u64 = 0;
    let mut counted = 0usize;
    unsafe {
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        for row in rows {
            // Bit 0 of the flags is HardwareInterface (netioapi.h): the physical NICs.
            if row.OperStatus == IfOperStatusUp && (row.InterfaceAndOperStatusFlags._bitfield & 1) != 0 {
                total_in = total_in.saturating_add(row.InOctets);
                total_out = total_out.saturating_add(row.OutOctets);
                counted += 1;
            }
        }
        FreeMibTable(table as *const core::ffi::c_void);
    }
    (counted > 0).then_some((total_in, total_out))
}


/// The ring's ceiling for a speed in Mb/s: the next power of ten, so the arc stays readable from
/// a few hundred kb/s to a gigabit. The card always shows the exact figure.
pub fn speed_max(mbps: f64) -> f64 {
    if !mbps.is_finite() || mbps < 10.0 {
        10.0
    } else if mbps < 100.0 {
        100.0
    } else if mbps < 1000.0 {
        1000.0
    } else if mbps < 10_000.0 {
        10_000.0
    } else {
        100_000.0
    }
}

/// Compact text in the middle of the ring: `0`, `840K`, `4.2M`, `42M`, `420M`, `1.2G`.
pub fn speed_text(bits_per_sec: f64) -> String {
    let b = if bits_per_sec.is_finite() { bits_per_sec.max(0.0) } else { 0.0 };
    if b >= 1e9 {
        format!("{:.1}G", b / 1e9)
    } else if b >= 1e7 {
        format!("{:.0}M", b / 1e6)
    } else if b >= 1e6 {
        format!("{:.1}M", b / 1e6)
    } else if b >= 1e5 {
        format!("{:.0}K", b / 1e3)
    } else if b >= 1e4 {
        format!("{:.1}K", b / 1e3)
    } else if b >= 1e3 {
        format!("{:.0}K", b / 1e3)
    } else {
        format!("{:.0}", b)
    }
}

/// The exact speed for the card: `42.0 Mb/s`, `840 kb/s`.
pub fn speed_human(bits_per_sec: f64) -> String {
    let b = if bits_per_sec.is_finite() { bits_per_sec.max(0.0) } else { 0.0 };
    if b >= 1e9 {
        format!("{:.2} Gb/s", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} Mb/s", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} kb/s", b / 1e3)
    } else {
        format!("{:.0} b/s", b)
    }
}

/// One speed reading: `bits` is the bits per second just measured, `peak` the highest speed seen
/// since PerfNotch started, `total` the bytes counted since PerfNotch started.
fn speed_reading(bits: Option<f64>, peak: Option<f64>, total: Option<u64>) -> Reading {
    let dash = || "—".to_string();
    let details = vec![
        Detail::new("Speed", bits.map(speed_human).unwrap_or_else(dash)),
        Detail::new("Peak", peak.map(speed_human).unwrap_or_else(dash)),
        Detail::new("Total", total.map(bytes_human).unwrap_or_else(dash)),
    ];
    match bits {
        Some(b) => {
            let mbps = b / 1e6;
            Reading {
                value: Some(mbps),
                max: speed_max(mbps),
                unit: "Mb/s".into(),
                text: speed_text(b),
                severity: Some(Severity::Normal),
                details,
            }
        }
        None => {
            let mut reading = Reading::missing("Mb/s");
            reading.details = details;
            reading
        }
    }
}

pub struct NetDown {
    traffic: Traffic,
}

impl Indicator for NetDown {
    fn id(&self) -> &'static str {
        "net_down"
    }
    fn label(&self) -> &'static str {
        "DOWN"
    }
    fn order(&self) -> i32 {
        110
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Download speed"
    }
    fn sample(&mut self) -> Reading {
        let s = self.traffic.sample();
        speed_reading(s.down_bps, s.peak_down_bps, s.total_in)
    }
}

pub struct NetUp {
    traffic: Traffic,
}

impl Indicator for NetUp {
    fn id(&self) -> &'static str {
        "net_up"
    }
    fn label(&self) -> &'static str {
        "UP"
    }
    fn order(&self) -> i32 {
        120
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Upload speed"
    }
    fn sample(&mut self) -> Reading {
        let s = self.traffic.sample();
        speed_reading(s.up_bps, s.peak_up_bps, s.total_out)
    }
}

// ---------------------------------- ping -----------------------------------

#[derive(Default)]
struct PingState {
    rtt_ms: Option<f64>,
    jitter_ms: Option<f64>,
    /// `None` until the first echo returns (or fails); then whether the last one got a reply.
    last_ok: Option<bool>,
}

/// Latency to `PING_TARGET`. The echo runs on its own thread, once a second, so a dead network
/// never holds up the other readings: `sample` only reads the last reply.
pub struct NetPing {
    state: Arc<Mutex<PingState>>,
    started: bool,
}

impl NetPing {
    fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(PingState::default())),
            started: false,
        }
    }
}

impl Indicator for NetPing {
    fn id(&self) -> &'static str {
        "net_ping"
    }
    fn label(&self) -> &'static str {
        "PING"
    }
    fn order(&self) -> i32 {
        130
    }
    fn tab(&self) -> &'static str {
        TAB
    }
    fn description(&self) -> &'static str {
        "Latency to 1.1.1.1"
    }
    fn thresholds(&self) -> Thresholds {
        Thresholds {
            warning: 50.0 / PING_MAX_MS,
            critical: 150.0 / PING_MAX_MS,
        }
    }
    fn sample(&mut self) -> Reading {
        if !self.started {
            self.started = true;
            // Tests never send ICMP: the state stays at its initial "Waiting" values.
            #[cfg(not(test))]
            {
                let state = self.state.clone();
                std::thread::spawn(move || ping_loop(state));
            }
        }
        let (rtt, jitter, last_ok) = {
            let st = lock(&self.state);
            (st.rtt_ms, st.jitter_ms, st.last_ok)
        };
        let dash = || "—".to_string();
        let status = match last_ok {
            Some(true) => "OK",
            Some(false) => "No reply",
            None => "Waiting",
        };
        let details = vec![
            Detail::new("Latency", rtt.map(|v| format!("{:.0} ms", v)).unwrap_or_else(dash)),
            Detail::new("Jitter", jitter.map(|v| format!("{:.0} ms", v)).unwrap_or_else(dash)),
            Detail::new("Status", status),
            Detail::new("Target", PING_TARGET),
        ];
        match rtt {
            Some(ms) => Reading {
                value: Some(ms),
                max: PING_MAX_MS,
                unit: "ms".into(),
                text: format!("{}ms", ms.round() as i64),
                severity: None,
                details,
            },
            None => {
                let mut reading = Reading::missing("ms");
                reading.details = details;
                reading
            }
        }
    }
}

#[cfg(not(test))]
fn ping_loop(state: Arc<Mutex<PingState>>) {
    loop {
        let rtt = ping_once(PING_TIMEOUT_MS);
        {
            let mut st = lock(&state);
            st.last_ok = Some(rtt.is_some());
            match rtt {
                Some(ms) => {
                    st.jitter_ms = st.rtt_ms.map(|prev| (ms - prev).abs());
                    st.rtt_ms = Some(ms);
                }
                None => {
                    st.rtt_ms = None;
                    st.jitter_ms = None;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(if rtt.is_some() { 900 } else { 500 }));
    }
}

/// One ICMP echo to `PING_TARGET`; `None` when no reply came before the timeout.
#[cfg(all(windows, not(test)))]
fn ping_once(timeout_ms: u32) -> Option<f64> {
    use std::ffi::c_void;
    use windows::Win32::NetworkManagement::IpHelper::{
        IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, IP_SUCCESS,
    };
    unsafe {
        let handle = IcmpCreateFile().ok()?;
        let payload = *b"PerfNotch-ping!!";
        // Room for ICMP_ECHO_REPLY and the echoed payload, on an 8-byte boundary.
        let mut reply = [0u64; 16];
        let dest = u32::from_ne_bytes([1, 1, 1, 1]);
        let sent = IcmpSendEcho(
            handle,
            dest,
            payload.as_ptr() as *const c_void,
            payload.len() as u16,
            None,
            reply.as_mut_ptr() as *mut c_void,
            (reply.len() * std::mem::size_of::<u64>()) as u32,
            timeout_ms,
        );
        let rtt = if sent > 0 {
            let echo = &*(reply.as_ptr() as *const ICMP_ECHO_REPLY);
            (echo.Status == IP_SUCCESS).then_some(echo.RoundTripTime as f64)
        } else {
            None
        };
        let _ = IcmpCloseHandle(handle);
        rtt
    }
}

#[cfg(all(not(windows), not(test)))]
fn ping_once(_timeout_ms: u32) -> Option<f64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indicators::{snapshot_of, Indicator, Severity};

    #[test]
    fn speeds_read_compactly_on_the_ring_and_exactly_in_the_card() {
        assert_eq!(speed_text(0.0), "0");
        assert_eq!(speed_text(840_000.0), "840K");
        assert_eq!(speed_text(4_200_000.0), "4.2M");
        assert_eq!(speed_text(42_000_000.0), "42M");
        assert_eq!(speed_text(420_000_000.0), "420M");
        assert_eq!(speed_text(1_200_000_000.0), "1.2G");
        assert_eq!(speed_text(f64::NAN), "0");
        assert_eq!(speed_human(12_400_000.0), "12.4 Mb/s");
        assert_eq!(speed_human(840_000.0), "840 kb/s");
        assert_eq!(speed_human(2_000_000_000.0), "2.00 Gb/s");
        assert_eq!(bytes_human(0), "0 B");
        assert_eq!(bytes_human(1536), "1.5 KB");
        assert_eq!(bytes_human(5 * 1024 * 1024 * 1024), "5.0 GB");
    }

    #[test]
    fn the_speed_ring_stays_readable_at_any_link_speed() {
        assert_eq!(speed_max(0.0), 10.0);
        assert_eq!(speed_max(9.9), 10.0);
        assert_eq!(speed_max(10.0), 100.0);
        assert_eq!(speed_max(42.0), 100.0);
        assert_eq!(speed_max(100.0), 1000.0);
        assert_eq!(speed_max(1500.0), 10_000.0);
        assert_eq!(speed_max(f64::NAN), 10.0);
    }

    #[test]
    fn a_missing_speed_is_a_dash_and_never_invented() {
        let down = NetDown { traffic: Traffic::new() };
        let snap = snapshot_of(&down, speed_reading(None, None, None));
        assert_eq!(snap.value, None);
        assert_eq!(snap.text, "—");
        assert!(snap.details.iter().all(|d| d.value == "—"), "{:?}", snap.details);

        let up = NetUp { traffic: Traffic::new() };
        let snap = snapshot_of(
            &up,
            speed_reading(Some(42_000_000.0), Some(86_100_000.0), Some(5 * 1024 * 1024 * 1024)),
        );
        assert_eq!(snap.value, Some(42.0));
        assert_eq!(snap.text, "42M");
        assert_eq!(snap.severity, Severity::Normal);
        assert!(snap.details.iter().any(|d| d.label == "Speed" && d.value == "42.0 Mb/s"));
        assert!(snap.details.iter().any(|d| d.label == "Total" && d.value == "5.0 GB"));
    }

    #[test]
    fn the_speed_interval_is_a_delta_and_a_reset_is_not_invented() {
        let one = interval((1_000, 500), (11_000, 2_500), 1.0).expect("one second apart");
        assert_eq!(one, (80_000.0, 16_000.0, 10_000, 2_000));
        assert!(
            interval((1_000, 500), (900, 500), 1.0).is_none(),
            "a counter that went backwards is a reset, not a negative speed"
        );
        assert!(
            interval((1_000, 500), (2_000, 600), 0.01).is_none(),
            "too short an interval is not a speed"
        );
        assert!(interval((1_000, 500), (2_000, 600), f64::NAN).is_none());
    }

    #[test]
    fn a_ping_without_a_result_is_a_dash_and_says_it_is_still_waiting() {
        let mut ping = NetPing::new();
        let reading = ping.sample();
        let snap = snapshot_of(&ping, reading);
        assert_eq!(snap.value, None, "the first ping never invents a latency");
        assert_eq!(snap.text, "—");
        assert!(snap.details.iter().any(|d| d.label == "Status" && d.value == "Waiting"));
        assert!(snap.details.iter().any(|d| d.label == "Latency" && d.value == "—"));
        assert!(snap.details.iter().any(|d| d.label == "Target" && d.value == PING_TARGET));
    }

    #[test]
    fn ping_turns_watchful_at_fifty_and_critical_past_one_fifty() {
        let ping = NetPing::new();
        let t = ping.thresholds();
        let severity = |ms: f64| Severity::from_fraction(ms / PING_MAX_MS, t.warning, t.critical);
        assert_eq!(severity(24.0), Severity::Normal);
        assert_eq!(severity(49.0), Severity::Normal);
        assert_eq!(severity(50.0), Severity::Warning);
        assert_eq!(severity(150.0), Severity::Warning);
        assert_eq!(severity(151.0), Severity::Critical);
    }
}
