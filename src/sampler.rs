//! What the UI shows and the background thread that fills it. The UI only reads [`Shared`]; the readings come from
//! the platform layer in `sys`.

use crate::tune::{STATUS_FILE, unix_now};
use crate::{procs, sys, tune};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HISTORY_S: f64 = 3600.0;

/// Indexes into [`Sample::v`]; every metric the charts, stats and recordings know about.
pub mod m {
    pub const TOTAL_W: usize = 0;
    pub const CPU_W: usize = 1;
    pub const GPU_W: usize = 2;
    pub const CPU_TEMP: usize = 3;
    pub const CPU_HOT: usize = 4;
    pub const CPU_USE: usize = 5;
    pub const CPU_MHZ: usize = 6;
    pub const CPU_MHZ_MAX: usize = 7;
    pub const GPU_EDGE: usize = 8;
    pub const GPU_HOT: usize = 9;
    pub const GPU_MEMT: usize = 10;
    pub const GPU_USE: usize = 11;
    pub const GPU_SCLK: usize = 12;
    pub const GPU_MCLK: usize = 13;
    pub const GPU_FAN: usize = 14;
    pub const GPU_FAN_PCT: usize = 15;
    pub const VRAM: usize = 16;
    pub const GPU_MV: usize = 17;
    pub const RAM: usize = 18;
    pub const DISK_R: usize = 19;
    pub const DISK_W: usize = 20;
    pub const NET_RX: usize = 21;
    pub const NET_TX: usize = 22;
    pub const GPU_MEM_BUSY: usize = 23;
    /// Case fan header n (1..=8) is at FAN1 + n - 1.
    pub const FAN1: usize = 24;
    pub const N: usize = 32;
    pub const NAMES: [&str; N] = [
        "total_w", "cpu_w", "gpu_w", "cpu_temp_c", "cpu_hottest_core_c", "cpu_usage_pct", "cpu_avg_mhz", "cpu_max_mhz",
        "gpu_edge_c", "gpu_hotspot_c", "gpu_mem_c", "gpu_usage_pct", "gpu_core_mhz", "gpu_mem_mhz", "gpu_fan_rpm",
        "gpu_fan_pct", "vram_used_gb", "gpu_mv", "ram_used_gb", "disk_read_mbs", "disk_write_mbs", "net_down_mbs",
        "net_up_mbs", "gpu_mem_busy_pct", "fan1_rpm", "fan2_rpm", "fan3_rpm", "fan4_rpm", "fan5_rpm", "fan6_rpm",
        "fan7_rpm", "fan8_rpm",
    ];
}

#[derive(Clone, Copy, Default)]
pub struct Core {
    pub usage: f32,
    pub mhz: f32,
    pub temp: f32,
    /// 1 = performance core, 2 = efficient core, 0 = not a hybrid CPU
    pub kind: u8,
}

/// How serious the reason a GPU is holding its clocks back is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Crit,
}

#[derive(Clone)]
pub struct Sample {
    /// Seconds since the app started.
    pub t: f64,
    /// NaN = not available on this machine.
    pub v: [f32; m::N],
    pub cores: Vec<Core>,
    /// What's holding the GPU's clocks back, if anything worth showing.
    pub gpu_limit: Option<(Level, &'static str)>,
    /// The GPU is powered down (a laptop's idle dGPU); reading it would wake it.
    pub gpu_asleep: bool,
    pub gpu_cap_w: f32,
    pub ram_total_gb: f32,
    pub swap_used_gb: f32,
    pub swap_total_gb: f32,
    pub disk_temps: Vec<f32>,
    /// Each drive's MB/s read and written, in `Info::disks` order like `disk_temps`.
    pub disk_io: Vec<[f32; 2]>,
    /// Each drive's PCIe link as [`pcie_link`] words it, in `Info::disks` order; empty for SATA, USB and SD drives.
    pub disk_links: Vec<String>,
    /// Memory module temperatures (spd5118 or jc42 sensors), when the PC has them.
    pub dimm_temps: Vec<f32>,
    pub power_parts: Vec<(String, f32)>,
    pub cpu_locked: bool,
    pub cpu_throttle: u64,
    /// The CPU is thermal throttling now: its throttle counters rose, or it's at its temperature limit.
    pub cpu_hot: bool,
}

impl Default for Sample {
    fn default() -> Self {
        Sample {
            t: 0.0,
            v: [f32::NAN; m::N],
            cores: Vec::new(),
            gpu_limit: None,
            gpu_asleep: false,
            gpu_cap_w: f32::NAN,
            ram_total_gb: f32::NAN,
            swap_used_gb: f32::NAN,
            swap_total_gb: f32::NAN,
            disk_temps: Vec::new(),
            disk_io: Vec::new(),
            disk_links: Vec::new(),
            dimm_temps: Vec::new(),
            power_parts: Vec::new(),
            cpu_locked: false,
            cpu_throttle: 0,
            cpu_hot: false,
        }
    }
}

#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    pub model: String,
    pub size_gb: f32,
    /// The drive's own warning temperature, where it starts slowing down (NVMe WCTEMP, from hwmon temp1_max).
    pub warn_c: Option<f32>,
    /// "NVMe SSD", "Hard drive"… as `format::kind` words it, found at startup; empty when it isn't clear.
    pub kind: &'static str,
}

/// One installed memory module, as the firmware's SMBIOS tables describe it. Never its serial number or asset tag.
/// Text the firmware leaves out is empty, numbers 0.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Dimm {
    /// The slot ("Controller0-ChannelA-DIMM1", "DIMM_A2")
    pub locator: String,
    /// Manufacturer and part number
    pub name: String,
    pub size_gb: f32,
    /// "DDR4", "DDR5"…
    pub kind: String,
    /// MT/s it runs at now, and what it's rated for
    pub mts: u32,
    pub rated_mts: u32,
    pub volts: f32,
    /// "DIMM", "SODIMM"…
    pub form: String,
    pub rank: u32,
}

/// Firmware text that means "nothing here".
pub fn unset(s: &str) -> bool {
    let s = s.trim();
    s.is_empty() || s == "0" || ["Not Specified", "Unknown", "<OUT OF SPEC>", "None"].iter().any(|x| s.eq_ignore_ascii_case(x))
}

/// One raw reading for the Sensors page, with its low and high since launch.
#[derive(Clone)]
pub struct Sensor {
    pub chip: String,
    pub label: String,
    pub unit: &'static str,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// What the raw file value is divided by to get `unit` (Linux).
    pub div: f32,
    /// The hwmon file it comes from (Linux; empty elsewhere).
    pub path: PathBuf,
    /// The device's runtime power state file: reading a sleeping device's sensors would wake it (Linux).
    pub pm: Option<PathBuf>,
}

impl Sensor {
    pub fn new(chip: &str, label: &str, unit: &'static str) -> Self {
        Sensor { chip: chip.into(), label: label.into(), unit, value: f32::NAN, min: f32::NAN, max: f32::NAN, div: 1.0, path: PathBuf::new(), pm: None }
    }

    pub fn update(&mut self, value: f32) {
        self.value = value;
        if value.is_finite() {
            self.min = if self.min.is_nan() { value } else { self.min.min(value) };
            self.max = if self.max.is_nan() { value } else { self.max.max(value) };
        }
    }

    /// The reading's file with its hwmonN folder as a glob: the number can change between boots, the device path doesn't.
    pub fn stable_path(&self) -> Option<String> {
        let dir = self.path.parent()?.canonicalize().ok()?;
        Some(format!("{}/hwmon*/{}", dir.parent()?.display(), self.path.file_name()?.to_str()?))
    }
}

/// Facts that don't change while the app runs.
#[derive(Clone, Default)]
pub struct Info {
    pub cpu_name: String,
    pub cpu_cores: String,
    pub cpu_max_mhz: f32,
    pub gpu_name: String,
    pub gpu_vendor: String,
    pub gpu_ids: String,
    /// "amdgpu 6.18", "NVIDIA 580.95", "Intel 32.0.101.6979"…
    pub gpu_driver: String,
    pub gpu_dev: Option<PathBuf>,
    pub gpu_link: Option<PathBuf>,
    pub vbios: String,
    pub vram_total_gb: f32,
    pub vram_vendor: String,
    /// Every graphics card found: (key, name). The key is what Settings stores to pick one.
    pub gpus: Vec<(String, String)>,
    /// The key of the one shown.
    pub gpu_key: String,
    pub board: String,
    pub bios: String,
    pub os: String,
    pub kernel: String,
    pub disks: Vec<Disk>,
    /// Installed memory modules, and how many slots the board has (0 = not known)
    pub dimms: Vec<Dimm>,
    pub dimm_slots: u32,
    pub nics: Vec<String>,
    pub fan_headers: Vec<u8>,
    /// Things the platform can't read, with why (shown on the System page and in test reports).
    pub missing: Vec<String>,
}

pub struct Frame {
    pub t: f64,
    pub v: [f32; m::N],
}

/// Session average, peak and low of one metric.
#[derive(Clone, Copy)]
pub struct Track {
    pub n: u32,
    pub sum: f64,
    pub max: f32,
    pub min: f32,
}

impl Default for Track {
    fn default() -> Self {
        Track { n: 0, sum: 0.0, max: f32::NAN, min: f32::NAN }
    }
}

impl Track {
    fn add(&mut self, x: f32) {
        self.n += 1;
        self.sum += x as f64;
        self.max = if self.max.is_nan() { x } else { self.max.max(x) };
        self.min = if self.min.is_nan() { x } else { self.min.min(x) };
    }
    pub fn avg(&self) -> f32 {
        if self.n == 0 { f32::NAN } else { (self.sum / self.n as f64) as f32 }
    }
}

/// Settings the sampling thread acts on, mirrored from the UI.
pub struct Control {
    pub interval_ms: AtomicU64,
    pub want_procs: AtomicBool,
    pub want_tune: AtomicBool,
    pub want_sensors: AtomicBool,
    /// Windows: the game overlay is on, and may show sensors while Cinder's window is hidden.
    pub hud: AtomicBool,
    pub refresh_tune: AtomicBool,
    /// Set after setup loads drivers or the user picks another GPU, so hardware is discovered again.
    pub rediscover: AtomicBool,
    /// The GPU the user picked (its key), if any.
    pub gpu_pref: Mutex<Option<String>>,
    /// Safe mode: leave out vendor driver libraries (NVML, ADL).
    pub safe: bool,
    /// When the window last drew a frame (ms after `born`). Page-only work stops while it's hidden.
    seen_ms: AtomicU64,
    born: Instant,
}

impl Control {
    pub fn new(interval_ms: u64, gpu_pref: Option<String>, safe: bool) -> Self {
        Control {
            interval_ms: AtomicU64::new(interval_ms),
            want_procs: AtomicBool::new(false),
            want_tune: AtomicBool::new(false),
            want_sensors: AtomicBool::new(false),
            hud: AtomicBool::new(false),
            refresh_tune: AtomicBool::new(false),
            rediscover: AtomicBool::new(false),
            gpu_pref: Mutex::new(gpu_pref),
            safe,
            seen_ms: AtomicU64::new(0),
            born: Instant::now(),
        }
    }

    /// Called every frame.
    pub fn seen(&self) {
        self.seen_ms.store(self.born.elapsed().as_millis() as u64, Relaxed);
    }

    fn visible(&self) -> bool {
        (self.born.elapsed().as_millis() as u64).saturating_sub(self.seen_ms.load(Relaxed)) < 3000
    }
}

#[derive(Clone, Default)]
pub struct Alerts {
    pub enabled: bool,
    pub gpu_c: f32,
    pub cpu_c: f32,
    pub tune: bool,
    pub fahrenheit: bool,
}

/// Local date and time: `compact` for file names (20261218-143005), else 2026-12-18 14:30:05.
/// A CPU's marketing name without the clutter: "13th Gen Intel(R) Core(TM) i5-13600K" → "Intel Core i5-13600K",
/// "AMD Ryzen 7 7840U w/ Radeon 780M Graphics" → "AMD Ryzen 7 7840U".
pub fn cpu_name(raw: &str) -> String {
    let s = raw.replace("(R)", "").replace("(TM)", "").replace(" CPU", "").replace(" with Radeon Graphics", "");
    let s = s.split(" w/ ").next().unwrap_or_default().split(" @ ").next().unwrap_or_default();
    let mut words: Vec<&str> = s.split_whitespace().collect();
    if words.len() > 2 && words[1] == "Gen" && words[0].ends_with("th") {
        words.drain(..2);
    }
    // "AMD Ryzen 9 5900X 12-Core Processor"
    while words.last().is_some_and(|w| *w == "Processor" || w.ends_with("-Core")) {
        words.pop();
    }
    words.join(" ")
}

/// "PCIe 4.0 ×4" from a link's speed ("16.0 GT/s PCIe") and width at most, plus " · running at 3.0 ×4 now" when it
/// runs slower now (a GPU or drive idling drops its link). Empty when there's no link to tell.
pub fn pcie_link((cs, cw): (&str, &str), (ms, mw): (&str, &str)) -> String {
    let generation = |speed: &str| match speed.split_whitespace().next().unwrap_or("") {
        "2.5" => "1.0",
        "5.0" => "2.0",
        "8.0" => "3.0",
        "16.0" => "4.0",
        "32.0" => "5.0",
        "64.0" => "6.0",
        _ => "?",
    };
    if cs.is_empty() {
        return String::new();
    }
    let max = format!("PCIe {} ×{mw}", generation(ms));
    if cs == ms && cw == mw { max } else { format!("{max} · running at {} ×{cw} now", generation(cs)) }
}

/// `pcie_link` from Windows' DEVPKEY_PciDevice_* link properties, read by `prop(pid)`: 9 speed now, 10 width now,
/// 11 max speed, 12 max width. Speeds are codes: 1 = 2.5 GT/s … 6 = 64 GT/s.
#[cfg(any(windows, test))]
pub fn pci_link_codes(prop: impl Fn(u32) -> Option<u32>) -> String {
    const GTS: [&str; 6] = ["2.5", "5.0", "8.0", "16.0", "32.0", "64.0"];
    let speed = |pid| prop(pid).and_then(|c| GTS.get((c as usize).wrapping_sub(1)).copied()).unwrap_or("");
    let width = |pid| prop(pid).map_or(String::new(), |w| w.to_string());
    pcie_link((speed(9), &width(10)), (speed(11), &width(12)))
}

pub fn stamp(compact: bool) -> String {
    let [y, mo, d, h, mi, s] = sys::local_time();
    if compact { format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}") } else { format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}") }
}

pub struct Recorder {
    pub path: PathBuf,
    pub started: Instant,
    pub rows: u64,
    file: std::io::BufWriter<fs::File>,
}

impl Recorder {
    pub fn start(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("cinder-{}.csv", stamp(true)));
        let mut file = std::io::BufWriter::new(fs::File::create(&path)?);
        writeln!(file, "time,{}", m::NAMES.join(","))?;
        Ok(Recorder { path, started: Instant::now(), rows: 0, file })
    }

    fn write(&mut self, s: &Sample) -> std::io::Result<()> {
        let cells: Vec<String> = s.v.iter().map(|x| if x.is_finite() { format!("{x:.1}") } else { String::new() }).collect();
        writeln!(self.file, "{},{}", stamp(false), cells.join(","))?;
        self.rows += 1;
        self.file.flush()
    }
}

pub struct Shared {
    pub info: Info,
    pub now: Sample,
    pub hist: VecDeque<Frame>,
    pub stats: [Track; m::N],
    pub procs: Vec<procs::Proc>,
    pub sensors: Vec<Sensor>,
    /// Live overdrive state, refreshed every few seconds (Linux).
    pub tune: Option<tune::State>,
    /// The NVIDIA card's controls, refreshed with `tune`.
    pub nv: Option<tune::NvState>,
    /// Live CPU power limits, clocks and energy preference, refreshed with `tune` (Linux).
    pub cpu: Option<tune::CpuState>,
    /// The saved tune (what the root helper applies).
    pub tune_saved: Result<tune::Cfg, String>,
    /// The root helper's status file, if it's running (Linux).
    pub helper: Option<Value>,
    pub rec: Option<Recorder>,
    pub rec_error: Option<String>,
    pub alerts: Alerts,
    alert_last: [Option<Instant>; 2],
    restores_seen: Option<u64>,
    safe_seen: bool,
}

impl Default for Shared {
    fn default() -> Self {
        Shared {
            info: Info::default(),
            now: Sample::default(),
            hist: VecDeque::new(),
            stats: [Track::default(); m::N],
            procs: Vec::new(),
            sensors: Vec::new(),
            tune: None,
            nv: None,
            cpu: None,
            tune_saved: Ok(tune::Cfg::new()),
            helper: None,
            rec: None,
            rec_error: None,
            alerts: Alerts::default(),
            alert_last: [None; 2],
            restores_seen: None,
            safe_seen: false,
        }
    }
}

impl Shared {
    pub fn reset_stats(&mut self) {
        self.stats = [Track::default(); m::N];
    }

    pub fn push(&mut self, s: Sample) {
        for (tr, x) in self.stats.iter_mut().zip(s.v) {
            if x.is_finite() {
                tr.add(x);
            }
        }
        self.hist.push_back(Frame { t: s.t, v: s.v });
        while self.hist.front().is_some_and(|f| s.t - f.t > HISTORY_S) || self.hist.len() > 7200 {
            self.hist.pop_front();
        }
        if let Some(r) = &mut self.rec
            && let Err(e) = r.write(&s)
        {
            self.rec_error = Some(format!("Recording stopped: {e}"));
            self.rec = None;
        }
        self.alert(&s);
        self.now = s;
    }

    fn alert(&mut self, s: &Sample) {
        let a = self.alerts.clone();
        let deg = |c: f32| if a.fahrenheit { format!("{:.0} °F", c * 1.8 + 32.0) } else { format!("{c:.0} °C") };
        // GPUs without a hotspot sensor (NVIDIA, Intel) alert on their one temperature
        let gpu = if s.v[m::GPU_HOT].is_finite() { (m::GPU_HOT, "GPU hotspot") } else { (m::GPU_EDGE, "GPU") };
        let checks = [(gpu.0, a.gpu_c, gpu.1), (m::CPU_TEMP, a.cpu_c, "CPU")];
        for (i, (idx, limit, what)) in checks.into_iter().enumerate() {
            let t = s.v[idx];
            let cooled = self.alert_last[i].is_none_or(|l| l.elapsed() > Duration::from_secs(300));
            if a.enabled && t.is_finite() && t >= limit && cooled {
                self.alert_last[i] = Some(Instant::now());
                sys::notify(&format!("{what} at {}", deg(t)), &format!("Alert set at {}", deg(limit)), true);
            }
        }
        let safe = self.helper.as_ref().is_some_and(|h| h["safe_start"] == true);
        let restores = self.helper.as_ref().and_then(|h| h["restores"].as_u64());
        // while clocks and voltage are held back, "re-applied" would read as the whole tune being back
        if let (Some(now), Some(seen)) = (restores, self.restores_seen)
            && now > seen
            && a.tune
            && !safe
        {
            let what = self.helper.as_ref().and_then(|h| h["last_drift"].as_str()).unwrap_or_default();
            sys::notify("GPU tune re-applied", &restored_body(what), false);
        }
        if restores.is_some() {
            self.restores_seen = restores;
        }
        if safe && !self.safe_seen && a.tune {
            sys::notify("GPU clocks and voltage at stock", "Held back after a crash. Re-apply in Cinder.", false);
        }
        self.safe_seen = safe;
    }
}

/// "Driver reset the power limit", or just "Driver reset it" when most of the tune went.
fn restored_body(what: &str) -> String {
    match what.split(", ").filter(|w| !w.is_empty()).count() {
        1 | 2 => format!("Driver reset the {what}"),
        _ => "Driver reset it".into(),
    }
}

/// Why an AMD GPU is holding back, from its firmware's throttle bits (gpu_metrics on Linux).
pub fn amd_limit(bits: u64, v: &[f32]) -> Option<(Level, &'static str)> {
    // the 7900 XTX keeps its hotspot flag set even when cool, so a temperature only counts within 10 °C of its
    // limit (110 hotspot, 100 edge, 108 memory). shortcut: RDNA3 limits hardcoded; read temp*_crit for other cards
    let near = |t: f32, limit: f32| t >= limit - 10.0;
    let mut bits = bits;
    if !near(v[m::GPU_HOT], 110.0) {
        bits &= !(1 << 36 | 1 << 33 | 1 << 32);
    }
    if !near(v[m::GPU_EDGE], 100.0) {
        bits &= !(1 << 35);
    }
    if !near(v[m::GPU_MEMT], 108.0) {
        bits &= !(1 << 34);
    }
    let has = |mask: u64| bits & mask != 0;
    if !(v[m::GPU_USE] >= 15.0) {
        return None;
    }
    Some(if has(1 << 47) {
        (Level::Crit, "Thermal emergency")
    } else if has(1 << 36 | 1 << 33 | 1 << 32) {
        (Level::Warn, "Limited by hotspot temp")
    } else if has(1 << 35) {
        (Level::Warn, "Limited by edge temp")
    } else if has(1 << 34) {
        (Level::Warn, "Limited by memory temp")
    } else if has(0xF << 38 | 0x3 << 44) {
        (Level::Warn, "Limited by VRM temp")
    } else if has(0x7F) {
        (Level::Info, "Limited by power")
    } else if has(0xF << 16 | 1 << 22) {
        (Level::Info, "Limited by current")
    } else {
        return None;
    })
}

/// Why an NVIDIA GPU is holding back, from NVML's clock event reasons.
pub fn nvidia_limit(bits: u64, usage: f32) -> Option<(Level, &'static str)> {
    if !(usage >= 15.0) {
        return None;
    }
    Some(if bits & 0x40 != 0 {
        (Level::Crit, "Thermal slowdown")
    } else if bits & 0x20 != 0 {
        (Level::Warn, "Limited by temperature")
    } else if bits & 0x88 != 0 {
        (Level::Warn, "Hardware slowdown")
    } else if bits & 0x4 != 0 {
        (Level::Info, "Limited by power")
    } else {
        return None;
    })
}

/// Counts the passes in a row without a GPU temperature, once there has been one.
fn gpu_blank(seen: bool, blank: u32, has_temp: bool) -> (bool, u32) {
    (seen || has_temp, if has_temp || !seen { 0 } else { blank + 1 })
}

/// Open the card's driver library again: after 10 blank passes, then once a minute, five times in all (a card that
/// was switched off, or another one picked that has no temperature, stays blank).
#[cfg(any(windows, test))]
fn reopen_gpu(blank: u32) -> bool {
    blank % 60 == 10 && blank < 300
}

#[test]
fn gpu_readings_reopen() {
    assert_eq!(gpu_blank(false, 0, false), (false, 0), "a card without a temperature never counts");
    let mut s = gpu_blank(false, 0, true);
    let mut asked = Vec::new();
    for pass in 1..=600 {
        s = gpu_blank(s.0, s.1, false);
        if reopen_gpu(s.1) {
            asked.push(pass);
        }
    }
    assert_eq!(asked, [10, 70, 130, 190, 250]);
    assert_eq!(gpu_blank(true, 25, true), (true, 0));
}

/// One sampling pass's state; `spawn` runs `tick` on a timer (tests call it directly).
pub struct Feeder {
    sampler: sys::Sampler,
    procs: procs::ProcSampler,
    sensors: Vec<Sensor>,
    cfg_path: PathBuf,
    tick: u64,
    /// Whether the GPU's temperature was ever read, and for how many passes in a row it hasn't been since.
    gpu_seen: bool,
    gpu_blank: u32,
}

impl Feeder {
    pub fn new(shared: &Mutex<Shared>, ctl: &Control) -> Self {
        let pref = ctl.gpu_pref.lock().unwrap().clone();
        let (sampler, info) = sys::Sampler::new(pref.as_deref(), ctl.safe);
        let driver = if info.gpu_driver.is_empty() { String::new() } else { format!(" ({})", info.gpu_driver) };
        crate::diag::log(&format!("hardware: {} · {}{driver} · {}", info.cpu_name, info.gpu_name, info.os));
        let sensors = sampler.sensors();
        shared.lock().unwrap().info = info;
        Feeder { sampler, procs: procs::ProcSampler::new(), sensors, cfg_path: crate::settings::tune_path(), tick: 0, gpu_seen: false, gpu_blank: 0 }
    }

    pub fn tick(&mut self, shared: &Mutex<Shared>, ctl: &Control) {
        let tick = self.tick;
        self.tick += 1;
        let rediscover = ctl.rediscover.swap(false, Relaxed);
        let info = rediscover.then(|| {
            let pref = ctl.gpu_pref.lock().unwrap().clone();
            let (sampler, info) = sys::Sampler::new(pref.as_deref(), ctl.safe);
            self.sampler = sampler;
            self.sensors = self.sampler.sensors();
            info
        });
        #[cfg(windows)]
        let (win_tuning, win_nvidia) = (crate::app::WIN_TUNING.load(Relaxed), crate::app::WIN_NVIDIA.load(Relaxed));
        // Windows has no boot-time service: Cinder puts the saved AMD tune back when it starts at sign-in
        #[cfg(windows)]
        if self.tick == 1 && win_tuning && let Ok(cfg) = tune::load_config(&self.cfg_path, None) {
            sys::adlx::startup(&cfg);
        }
        // a tiny tmpfs file; it also carries CPU power when the energy counter is root-only
        let helper = helper_status();
        #[cfg(windows)]
        let helper = helper.or_else(|| crate::nvtask::merge(win_tuning.then(sys::adlx::status), win_nvidia.then(crate::nvtask::status)));
        let helper_cpu_w = helper_cpu_w(helper.as_ref());
        let visible = ctl.visible();
        let sample = self.sampler.sample(visible || tick % 10 == 0, helper_cpu_w);
        // Windows: a driver update without a restart leaves NVIDIA's or Intel's library answering nothing
        (self.gpu_seen, self.gpu_blank) = gpu_blank(self.gpu_seen, self.gpu_blank, sample.v[m::GPU_EDGE].is_finite());
        #[cfg(windows)]
        if reopen_gpu(self.gpu_blank) {
            self.sampler.reopen_gpu(ctl.safe);
        }

        // Page-only work runs while that page is on screen, so a hidden window leaves the drives (SMART queries)
        // and the GPU's power-management lock (overdrive tables) alone.
        let plist = (visible && ctl.want_procs.load(Relaxed) && tick % 2 == 0).then(|| self.procs.sample());
        let refresh = ctl.refresh_tune.swap(false, std::sync::atomic::Ordering::Acquire);
        // read again after the refresh request, which the Settings switch sends just after changing these
        let win_tuning = cfg!(windows) && crate::app::WIN_TUNING.load(Relaxed);
        let win_nvidia = cfg!(windows) && crate::app::WIN_NVIDIA.load(Relaxed);
        let tune = (refresh || tick % 60 == 0 || (visible && ctl.want_tune.load(Relaxed) && tick % 5 == 0))
            // Windows with tuning off: only the NVIDIA card's controls, so they're there when its switch goes on
            .then(|| ((!cfg!(windows) || win_tuning).then(gpu_tune_state).flatten(), if !cfg!(windows) || win_tuning || win_nvidia { tune::load_config(&self.cfg_path, Some(tune::my_uid())) } else { Ok(tune::Cfg::new()) }, if cfg!(target_os = "linux") { tune::read_cpu(Path::new("/")) } else { Default::default() }, self.sampler.nv_tune()));
        let sensors = tick % 30 == 0 || (((visible && ctl.want_sensors.load(Relaxed)) || ctl.hud.load(Relaxed)) && tick % 2 == 0);
        if sensors {
            self.sampler.refresh_sensors(&mut self.sensors);
        }

        let mut g = shared.lock().unwrap();
        if let Some(info) = info {
            g.info = info;
        }
        g.helper = helper;
        if let Some((st, saved, cpu, nv)) = tune {
            g.tune = st;
            g.nv = nv;
            g.tune_saved = saved;
            g.cpu = (!cpu.groups.is_empty()).then_some(cpu);
        }
        if let Some(p) = plist {
            g.procs = p;
        }
        if rediscover || g.sensors.len() != self.sensors.len() {
            g.sensors.clone_from(&self.sensors);
        } else if sensors {
            for (a, b) in g.sensors.iter_mut().zip(&self.sensors) {
                (a.value, a.min, a.max) = (b.value, b.min, b.max);
            }
        }
        g.push(sample);
    }
}

fn gpu_tune_state() -> Option<tune::State> {
    #[cfg(windows)]
    return sys::adlx::state().ok().filter(|s| *s != tune::State::default()); // a card with no controls has nothing to show
    #[cfg(not(windows))]
    tune::find_gpu().as_deref().map(tune::read_state)
}

/// CPU power the root service measured, when its status is fresh (Linux, where the energy counter is root-only).
pub fn helper_cpu_w(helper: Option<&Value>) -> Option<f32> {
    helper.filter(|h| h["at"].as_u64().is_some_and(|at| unix_now().abs_diff(at) <= 3)).and_then(|h| h["cpu_w"].as_f64()).map(|w| w as f32)
}

/// The root service's status file, on Linux.
pub fn helper_status() -> Option<Value> {
    if cfg!(target_os = "linux") { fs::read(STATUS_FILE).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) } else { None }
}

pub fn spawn(ctx: egui::Context, shared: Arc<Mutex<Shared>>, ctl: Arc<Control>) {
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || {
            let mut feeder = Feeder::new(&shared, &ctl);
            loop {
                let t0 = Instant::now();
                feeder.tick(&shared, &ctl);
                ctx.request_repaint();
                let iv = Duration::from_millis(ctl.interval_ms.load(Relaxed).clamp(250, 5000));
                std::thread::sleep(iv.saturating_sub(t0.elapsed()));
            }
        })
        .expect("sampler thread");
}

#[cfg(test)]
mod tests {

    #[test]
    fn cpu_names() {
        for (raw, want) in [
            ("12th Gen Intel(R) Core(TM) i7-12700KF", "Intel Core i7-12700KF"),
            ("13th Gen Intel(R) Core(TM) i5-13600K", "Intel Core i5-13600K"),
            ("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz", "Intel Core i7-8700K"),
            ("AMD Ryzen 7 7840U w/ Radeon 780M Graphics", "AMD Ryzen 7 7840U"),
            ("AMD Ryzen 9 5900X 12-Core Processor", "AMD Ryzen 9 5900X"),
            ("AMD Ryzen 5 5600G with Radeon Graphics", "AMD Ryzen 5 5600G"),
            ("Intel(R) Core(TM) Ultra 7 155H", "Intel Core Ultra 7 155H"),
        ] {
            assert_eq!(cpu_name(raw), want);
        }
    }

    use super::*;

    #[test]
    fn restored_wording() {
        assert_eq!(restored_body("power limit"), "Driver reset the power limit");
        assert_eq!(restored_body("fan curve, zero RPM"), "Driver reset the fan curve, zero RPM");
        assert_eq!(restored_body("power limit, core clock, memory clock, voltage offset"), "Driver reset it");
        assert_eq!(restored_body(""), "Driver reset it");
    }

    #[test]
    fn limits_need_load_and_heat() {
        let mut v = [f32::NAN; m::N];
        v[m::GPU_USE] = 90.0;
        v[m::GPU_HOT] = 70.0;
        assert!(amd_limit(1 << 36, &v).is_none()); // the 7900 XTX's stuck hotspot bit, while cool
        assert_eq!(amd_limit(1 << 36 | 1, &v).unwrap().1, "Limited by power");
        v[m::GPU_HOT] = 104.0;
        assert_eq!(amd_limit(1 << 36, &v).unwrap().1, "Limited by hotspot temp");
        assert_eq!(nvidia_limit(0x4, 99.0), Some((Level::Info, "Limited by power")));
        assert_eq!(nvidia_limit(0x1, 99.0), None); // idle
        assert_eq!(nvidia_limit(0x4, 5.0), None);
    }

    #[test]
    fn pcie_links() {
        let x16 = ("16.0 GT/s PCIe", "4");
        assert_eq!(pcie_link(x16, x16), "PCIe 4.0 ×4");
        assert_eq!(pcie_link(("8.0 GT/s PCIe", "4"), x16), "PCIe 4.0 ×4 · running at 3.0 ×4 now");
        assert_eq!(pcie_link(("2.5 GT/s PCIe", "1"), ("32.0 GT/s PCIe", "16")), "PCIe 5.0 ×16 · running at 1.0 ×1 now");
        assert_eq!(pcie_link(("", ""), x16), "");
        // Windows: a 4.0 ×4 drive in a 3.0 slot; 7 and 8 (payload and read request sizes) must not be read as the link
        let props = |pid| [(7, 1), (8, 2), (9, 3), (10, 4), (11, 4), (12, 4)].iter().find(|p| p.0 == pid).map(|p| p.1);
        assert_eq!(pci_link_codes(props), "PCIe 4.0 ×4 · running at 3.0 ×4 now");
        assert_eq!(pci_link_codes(|_| Some(0)), ""); // unknown speed code
        assert_eq!(pci_link_codes(|_| None), "");
    }

    #[test]
    fn sensor_tracks_range() {
        let mut s = Sensor::new("GPU", "Edge", "°C");
        for x in [50.0, f32::NAN, 70.0, 40.0] {
            s.update(x);
        }
        assert_eq!((s.value, s.min, s.max), (40.0, 40.0, 70.0));
    }
}
