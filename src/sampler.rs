//! What the UI shows and the background thread that fills it. The UI only reads [`Shared`]; the readings come from
//! the platform layer in `sys`.

use crate::bench::engine::since_boot;
use crate::health::Gap;
use crate::nvml::{self, Nvml};
use crate::tune::{STATUS_FILE, unix_now};
use crate::{procs, sys, tune};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const HISTORY_S: f64 = 3600.0;

/// A break in the samples this long means the PC slept (they are at most 5 s apart): what lies on either side of it
/// isn't joined, on the charts, in a measurement or in an event.
pub const GAP_S: f64 = 30.0;

/// `Sample::t` for a sample taken at `now`: seconds since the run's first, time asleep included. One clock for the
/// whole run, not one per `sys::Sampler`: a drive plugged in has the hardware found again with a new sampler, and the
/// live graphs (`Shared::hist` is searched by `t`) and a running game's journal count on `t` never going back.
pub fn clock(now: Instant) -> f64 {
    static START: OnceLock<(Instant, Duration)> = OnceLock::new();
    let (first, booted) = *START.get_or_init(|| (now, since_boot()));
    // (this clock before the other: the moment between the two reads must not look like sleep)
    let up = since_boot().saturating_sub(booted);
    run_time(now.duration_since(first), up, first.elapsed())
}

/// `awake` seconds on the clock that Linux stops while the PC sleeps, and the sleep it left out: how far the clock
/// that goes on (`up`) has got ahead of it (`ran`) since the run's first sample. Windows' doesn't stop, and `up` is 0.
fn run_time(awake: Duration, up: Duration, ran: Duration) -> f64 {
    (awake + up.saturating_sub(ran)).as_secs_f64()
}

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
    /// The core's supply voltage in mV; NaN (or 0) when this PC doesn't report it.
    pub mv: f32,
}

/// Reasons a processor or graphics card can be held back, as bits: several can be in force at once.
pub mod why {
    /// A temperature limit.
    pub const THERMAL: u8 = 1;
    /// A power limit (PL1/PL2, PPT, a power cap).
    pub const POWER: u8 = 2;
    /// A current limit (TDC/EDC, the voltage regulator's rating).
    pub const CURRENT: u8 = 4;
    /// A voltage or reliability limit.
    pub const VOLTAGE: u8 = 8;
    /// Held back for another reason, or the hardware says it's limited without saying why.
    pub const OTHER: u8 = 16;
    pub const NAMES: [(u8, &str); 5] = [(THERMAL, "Temperature"), (POWER, "Power limit"), (CURRENT, "Current limit"), (VOLTAGE, "Voltage limit"), (OTHER, "Other limit")];

    /// "Temperature, Power limit" for a set of reasons; empty for none.
    pub fn text(bits: u8) -> String {
        NAMES.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join(", ")
    }
}

/// What a part's firmware or driver says is holding it back. `can == 0` means this PC doesn't report it for that
/// part: nothing can be said either way, which is not the same as "not throttling".
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Throttle {
    /// The reasons ([`why`] bits) this PC is able to report for the part.
    pub can: u8,
    /// The reasons in force now; always within `can`.
    pub now: u8,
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
    /// Seconds since the app started (`clock`): it never starts over, whichever sampler took the sample.
    pub t: f64,
    /// NaN = not available on this machine.
    pub v: [f32; m::N],
    pub cores: Vec<Core>,
    /// What's holding the GPU's clocks back, if anything worth showing.
    pub gpu_limit: Option<(Level, &'static str)>,
    /// The GPU is powered down (a laptop's idle dGPU); reading it would wake it.
    pub gpu_asleep: bool,
    /// The temperatures (`m` indexes) that are missing only because the GPU is asleep: they read again once it wakes.
    pub asleep_temps: Vec<usize>,
    pub gpu_cap_w: f32,
    /// The graphics card's PCIe link as [`pcie_link`] words it (Linux); empty while the card sleeps and where there's none to tell.
    pub gpu_link: String,
    pub ram_total_gb: f32,
    pub swap_used_gb: f32,
    pub swap_total_gb: f32,
    pub disk_temps: Vec<f32>,
    /// Each drive's MB/s read and written, in `Info::disks` order like `disk_temps`.
    pub disk_io: Vec<[f32; 2]>,
    /// Each drive's PCIe link as [`pcie_link`] words it, in `Info::disks` order; empty for SATA, USB and SD drives.
    pub disk_links: Vec<String>,
    /// Each drive's operations, waits and counters, in `Info::disks` order like `disk_io`.
    pub disk_stat: Vec<DiskStat>,
    /// Memory module temperatures (spd5118 or jc42 sensors), when the PC has them.
    pub dimm_temps: Vec<f32>,
    pub power_parts: Vec<(String, f32)>,
    pub cpu_locked: bool,
    /// How often the processor's cores and package have throttled for heat since boot; None where nothing counts it.
    pub cpu_throttle: Option<u64>,
    /// The processor itself says it's thermal throttling now (its throttle counters or its firmware); never set from
    /// a temperature.
    pub cpu_hot: bool,
    /// What the processor itself (or its driver) says is holding it back; see [`Throttle`].
    pub cpu_thr: Throttle,
    /// Where `cpu_thr` isn't the processor's own word (Windows' thermal zones), what is: the pages say that instead
    /// of calling it the processor's throttling. None once the processor's own reasons are read (Windows' hardware
    /// service): `cpu_thr` is then the processor's alone, and a zone that limits is only in `zone_thr`.
    pub cpu_limit: Option<(Level, &'static str)>,
    /// Windows: what the PC's firmware thermal zones say, whoever `cpu_thr` speaks for (`ZONE_LIMIT` is the line for
    /// it). `can == 0` while no zone limits: zones never say "not throttling". Never the processor's own word.
    pub zone_thr: Throttle,
    /// The same for the graphics card shown.
    pub gpu_thr: Throttle,
    /// Milliseconds the processor has spent thermal throttling since boot, where the system counts it (Intel on
    /// Linux): a measured figure, unlike anything worked out from clocks.
    pub cpu_throttle_ms: Option<u64>,
    /// The PC runs from its battery; None where nothing says (a desktop).
    pub on_battery: Option<bool>,
}

impl Sample {
    /// How many logical processors are on: one that's switched off (SMT off, a parked core) keeps its row and reads
    /// nothing. All of them before the first usage reading.
    pub fn threads(&self) -> usize {
        match self.cores.iter().filter(|c| c.usage.is_finite()).count() {
            0 => self.cores.len(),
            on => on,
        }
    }

    /// The hotter of the processor's two readings: the whole processor's (`m::CPU_TEMP`) and its hottest core's or
    /// die's (`m::CPU_HOT`), whichever this PC has. What a heat limit goes by: on Intel the whole processor's reads
    /// at or above every core's, on AMD either can be the hotter. (`f32::max` passes over one that reads nothing.)
    pub fn cpu_hottest(&self) -> f32 {
        self.v[m::CPU_TEMP].max(self.v[m::CPU_HOT])
    }

    /// What holds the processor back, for everything that records it or says it in one line (thermal history, game
    /// sessions, the stress test): `cpu_thr` with `cpu_limit`, and while those say nothing is, a thermal zone of the
    /// PC's that limits (`zone_thr`), named a zone. Windows' hardware service takes the zones out of the processor's
    /// place; without this a zone that limits while the processor's own registers report nothing would be recorded
    /// nowhere. The Processor tab shows the two apart and doesn't use this.
    pub fn cpu_held(&self) -> (Throttle, Option<(Level, &'static str)>) {
        if self.cpu_limit.is_none() && self.cpu_thr.now == 0 && self.zone_thr.now != 0 {
            (self.zone_thr, Some((Level::Info, ZONE_LIMIT)))
        } else {
            (self.cpu_thr, self.cpu_limit)
        }
    }
}

impl Default for Sample {
    fn default() -> Self {
        Sample {
            t: 0.0,
            v: [f32::NAN; m::N],
            cores: Vec::new(),
            gpu_limit: None,
            gpu_asleep: false,
            asleep_temps: Vec::new(),
            gpu_cap_w: f32::NAN,
            gpu_link: String::new(),
            ram_total_gb: f32::NAN,
            swap_used_gb: f32::NAN,
            swap_total_gb: f32::NAN,
            disk_temps: Vec::new(),
            disk_io: Vec::new(),
            disk_links: Vec::new(),
            disk_stat: Vec::new(),
            dimm_temps: Vec::new(),
            power_parts: Vec::new(),
            cpu_locked: false,
            cpu_throttle: None,
            cpu_hot: false,
            cpu_thr: Throttle::default(),
            cpu_limit: None,
            zone_thr: Throttle::default(),
            gpu_thr: Throttle::default(),
            cpu_throttle_ms: None,
            on_battery: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct Disk {
    pub name: String,
    pub model: String,
    pub size_gb: f32,
    /// The drive's own warning temperature (NVMe WCTEMP, from hwmon temp1_max). Not where it slows down: that is set
    /// apart from it, and not read.
    pub warn_c: Option<f32>,
    /// "NVMe SSD", "Hard drive"… as `format::kind` words it, from when the drives were last found; empty when it isn't clear.
    pub kind: &'static str,
    /// The drive's name across restarts (see drivekey.rs): what every saved history names it by, never `name` or its
    /// place in the list. Two identical drives that can't be told apart end in "#2", "#3".
    pub key: String,
}

/// One drive's activity since the previous sample; NaN = not reported. Cumulative counters are since boot.
#[derive(Clone, Copy)]
pub struct DiskStat {
    /// Read and write operations per second.
    pub r_iops: f32,
    pub w_iops: f32,
    /// The average time one operation took over the interval, in ms; NaN when none ran.
    pub r_ms: f32,
    pub w_ms: f32,
    /// The share of the interval the drive was busy (%), and how many operations were waiting on average.
    pub busy_pct: f32,
    pub queue: f32,
    /// Bytes read and written since boot; None when the system has no counter.
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
}

impl Default for DiskStat {
    fn default() -> Self {
        DiskStat { r_iops: f32::NAN, w_iops: f32::NAN, r_ms: f32::NAN, w_ms: f32::NAN, busy_pct: f32::NAN, queue: f32::NAN, read_bytes: None, write_bytes: None }
    }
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

/// One raw reading for the Sensors page, with the lowest and highest Cinder has read (on Linux not every pass).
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
    /// A row of the motherboard's sensor chip: what it is called and how surely. `label` stays the driver's or the
    /// service's own.
    pub board: Option<crate::hw::boards::Tag>,
}

impl Sensor {
    pub fn new(chip: &str, label: &str, unit: &'static str) -> Self {
        Sensor { chip: chip.into(), label: label.into(), unit, value: f32::NAN, min: f32::NAN, max: f32::NAN, div: 1.0, path: PathBuf::new(), pm: None, board: None }
    }

    /// The name to show: the user's for a fan input, what the board's record says, or the label.
    pub fn name(&self, names: &crate::settings::Settings) -> String {
        let Some(tag) = &self.board else { return self.label.clone() };
        tag.fan.as_ref().and_then(|key| names.fan_named(key)).unwrap_or_else(|| tag.name.clone())
    }

    pub fn update(&mut self, value: f32) {
        let value = if self.board.is_some() { crate::hw::boards::reading(self.unit, value) } else { value };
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

/// A reading a PC can be without altogether (not just for a pass): what `Info::gaps` says why of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reading {
    /// The processor's package temperature (`m::CPU_TEMP`).
    CpuTemp,
    /// A temperature for each core (`Core::temp`; `m::CPU_HOT` is the hottest of them, or of AMD's dies).
    CoreTemp,
    /// The processor's power (`m::CPU_W`).
    CpuPower,
    /// The voltage each core asks for (`Core::mv`).
    CoreVoltage,
    /// What the processor itself says is holding it back (`Sample::cpu_thr` as the processor's own word).
    LimitReasons,
    /// The processor's configured power limits (PL1 and PL2).
    PowerLimits,
    /// The motherboard sensor chip's temperatures (rows of the Sensors page: they have no metric).
    BoardTemps,
    /// Its voltages, where the chip is read and they alone are missing (Windows' service from an older version).
    #[cfg_attr(not(windows), allow(dead_code))]
    BoardVolts,
    /// Case fan speeds (`m::FAN1` and on).
    CaseFans,
    /// Setting a case fan's speed.
    FanControl,
}

impl Reading {
    /// As a list of what's missing names it.
    #[cfg_attr(not(windows), allow(dead_code))] // Windows' `Info::missing` lines; tested everywhere
    pub fn name(self) -> &'static str {
        match self {
            Reading::CpuTemp => "CPU temperature",
            Reading::CoreTemp => "temperature of each core",
            Reading::CpuPower => "CPU power",
            Reading::CoreVoltage => "requested core voltage",
            Reading::LimitReasons => "what holds the processor back",
            Reading::PowerLimits => "processor power limits",
            Reading::BoardTemps => "motherboard temperatures",
            Reading::BoardVolts => "motherboard voltages",
            Reading::CaseFans => "case fan speeds",
            Reading::FanControl => "case fan control",
        }
    }
}

/// Facts that don't change while the app runs.
#[derive(Clone, Default)]
pub struct Info {
    pub cpu_name: String,
    pub cpu_cores: String,
    pub cpu_max_mhz: f32,
    /// The temperature the processor throttles at (TjMax), in °C; NaN when it isn't known.
    pub cpu_limit_c: f32,
    /// `cpu_limit_c` is Cinder's assumption for this kind of processor, not a value read from it: pages say so.
    pub cpu_limit_est: bool,
    /// The processor has a temperature sensor for each core complex die and none for each core (AMD): `m::CPU_HOT` is
    /// the hottest die's, and its labels say "die", not "core".
    pub cpu_dies: bool,
    pub gpu_name: String,
    pub gpu_vendor: String,
    pub gpu_ids: String,
    /// "amdgpu 6.18", "NVIDIA 580.95", "Intel 32.0.101.6979"…
    pub gpu_driver: String,
    pub gpu_dev: Option<PathBuf>,
    /// The one shown is integrated graphics: its power is part of the processor's.
    pub gpu_integrated: bool,
    pub vbios: String,
    pub vram_total_gb: f32,
    pub vram_vendor: String,
    /// Every graphics card found: (key, name). The key is what Settings stores to pick one.
    pub gpus: Vec<(String, String)>,
    /// The key of the one shown.
    pub gpu_key: String,
    /// The PCI vendor and device ids ("1002:7550") of each card in `gpus`, in its order. Only filled on Windows, where
    /// the graphics test finds its card by them.
    pub gpu_models: Vec<String>,
    /// Whether an AMD and an NVIDIA graphics card are in this PC, shown or not. Integrated graphics don't count.
    pub gpu_makers: [bool; 2],
    pub board: String,
    /// Its sensor chips, and Cinder's entry for the board.
    pub board_found: crate::hw::boards::Found,
    pub bios: String,
    pub os: String,
    pub kernel: String,
    pub disks: Vec<Disk>,
    /// Installed memory modules, and how many slots the board has (0 = not known)
    pub dimms: Vec<Dimm>,
    pub dimm_slots: u32,
    pub fan_headers: Vec<u8>,
    /// Those of `fan_headers` whose speed can be set: some boards only measure it on others.
    pub fan_ctl: Vec<u8>,
    /// Things the platform can't read, with why (shown on the System page and in test reports).
    pub missing: Vec<String>,
    /// The readings this PC is without, each with why, as far as finding the hardware could tell: the pages ask
    /// `gap` instead of testing which system they were built for. One that isn't listed is available, which is no
    /// promise of a reading every pass (`Shared::seen`).
    pub gaps: Vec<(Reading, Gap)>,
    /// For the processor and the graphics card: where their throttle reasons come from, or why this PC doesn't
    /// report them (the Thermal history page says it either way).
    pub throttle_notes: [String; 2],
}

impl Info {
    /// Why this PC is without `reading`: this PC or system can't give it (`Unsupported`), it takes more rights or a
    /// part that isn't set up (`Restricted`), or asking went wrong (`Failed`). `Gap::None` when it isn't missing.
    pub fn gap(&self, reading: Reading) -> &Gap {
        static AVAILABLE: Gap = Gap::None;
        self.gaps.iter().find(|g| g.0 == reading).map_or(&AVAILABLE, |g| &g.1)
    }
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
    /// What Settings lets Cinder keep (its "History and recording" switches, see `Settings`), for the code that runs
    /// off the window's thread. All off until the window sets them (which it does before it starts a thread that
    /// reads them), so a test's sampler keeps nothing. Off never deletes what is saved: 0 days is not "keep 0 days".
    pub storage_days: AtomicU32,
    pub storage_procs: AtomicBool,
    pub games_record: AtomicBool,
    pub games_fps: AtomicBool,
    pub health_alerts: AtomicBool,
    pub trail: AtomicBool,
    /// The game library: the window (the Games page) and the session detector hold the same one.
    pub lib: crate::games::Lib,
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
            storage_days: AtomicU32::new(0),
            storage_procs: AtomicBool::new(false),
            games_record: AtomicBool::new(false),
            games_fps: AtomicBool::new(false),
            health_alerts: AtomicBool::new(false),
            trail: AtomicBool::new(false),
            lib: Default::default(),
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

/// Local date and time: `compact` for file names (20261218-143005), else 2026-12-18 14:30:05.
pub fn stamp(compact: bool) -> String {
    let [y, mo, d, h, mi, s] = sys::local_time();
    if compact { format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}") } else { format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}") }
}

pub struct Recorder {
    pub path: PathBuf,
    pub started: Instant,
    pub rows: u64,
    /// Shared with the rows on their way to it (`Row`).
    file: Arc<Mutex<std::io::BufWriter<fs::File>>>,
}

/// One row of a recording: made under the lock on `Shared` by `push`, written by `save` once the lock is let go. A
/// slow or stuck disk mustn't hold up the window, which draws under that lock.
pub struct Row {
    file: Arc<Mutex<std::io::BufWriter<fs::File>>>,
    line: String,
}

impl Row {
    pub fn save(&self) -> std::io::Result<()> {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(file, "{}", self.line)?;
        file.flush()
    }

    /// Whether this row is of the recording `rec`, and not of one the user has stopped since.
    pub fn of(&self, rec: &Recorder) -> bool {
        Arc::ptr_eq(&self.file, &rec.file)
    }
}

impl Recorder {
    pub fn start(dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("cinder-{}.csv", stamp(true)));
        let mut file = std::io::BufWriter::new(fs::File::create(&path)?);
        writeln!(file, "time,{}", m::NAMES.join(","))?;
        Ok(Recorder { path, started: Instant::now(), rows: 0, file: Arc::new(Mutex::new(file)) })
    }

    fn row(&mut self, s: &Sample) -> Row {
        let cells: Vec<String> = s.v.iter().map(|x| if x.is_finite() { format!("{x:.1}") } else { String::new() }).collect();
        self.rows += 1;
        Row { file: self.file.clone(), line: format!("{},{}", stamp(false), cells.join(",")) }
    }
}

pub struct Shared {
    pub info: Info,
    pub now: Sample,
    pub hist: VecDeque<Frame>,
    pub stats: [Track; m::N],
    /// The case fan headers (n - 1) that have read a speed since Cinder started, whatever `reset_stats` clears.
    pub fan_turned: [bool; m::N - m::FAN1],
    /// The metrics that have had a reading since Cinder started (or since another graphics card was picked, for
    /// that card's), whatever `reset_stats` clears. A metric that reads nothing now: `Info::gap` first, as its
    /// source may have gone since; where that names no reason, one seen before has no reading this pass (asleep,
    /// skipped or failed) and one never seen is something this PC doesn't have.
    pub seen: [bool; m::N],
    pub procs: Vec<procs::Proc>,
    pub sensors: Vec<Sensor>,
    /// Live overdrive state, refreshed every few seconds (Linux).
    pub tune: Option<tune::State>,
    /// The card was asleep when `tune` was last due, so that's from before, or None if it hasn't been awake yet (Linux).
    pub tune_asleep: bool,
    /// The name of the card `tune` is of: on a PC with two it can be another than the one shown.
    pub tune_card: String,
    /// Its key in `Info::gpus`; empty when that isn't known.
    pub tune_key: String,
    /// The NVIDIA card's controls, refreshed with `tune`.
    pub nv: Option<tune::NvState>,
    /// Live CPU power limits, clocks and energy preference, refreshed with `tune` (Linux); on Windows the power
    /// plan's boost mode and clock ceilings.
    pub cpu: Option<tune::CpuState>,
    /// The saved tune (what the root helper applies).
    pub tune_saved: Result<tune::Cfg, String>,
    /// The root helper's status file, if it's running (Linux).
    pub helper: Option<Value>,
    /// Windows' hardware service on the case fans, in the root helper's words; None while case fan control is off.
    pub fan_helper: Option<Value>,
    pub rec: Option<Recorder>,
    pub rec_error: Option<String>,
    /// The newest sample's row of the recording, for the sampler to write once it has let the lock go.
    pub rec_row: Option<Row>,
    /// Throttling events, live and past (the Thermal history page); fed by every sample.
    pub history: crate::history::History,
    /// Each drive's activity over time (the Drives page's Activity tab); fed by every sample.
    pub storage: crate::storage::Activity,
    /// The game session being recorded, and past ones (the Games page); fed by every sample.
    pub sessions: crate::sessions::Recorder,
    /// The latest drive and memory health readings, written by the health thread.
    pub health: crate::health::Health,
    /// The PC's batteries, written by the health thread; empty on a desktop.
    pub batteries: Vec<crate::battery::Battery>,
    /// The crashes and errors found in the system's logs, written by the health thread.
    pub crashes: crate::crashes::Crashes,
    /// The sensor log: what each minute's line is made of, and the lines due; fed by every sample.
    pub trail: crate::trail::Trail,
    /// The saved tune in a few words, mirrored from the window every frame like `alerts`: the processor profile's
    /// name (`cpu_label`) and the graphics preset's (`gpu_label`: "Stock", a saved preset's name, or "Tuned" when it
    /// matches none). Both are empty when the tune file can't be read.
    pub labels: [String; 2],
    /// What those two names stand for (`tuning::tune_ids`), as one name can come to mean other settings.
    pub tune_ids: [u64; 2],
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
            fan_turned: Default::default(),
            seen: [false; m::N],
            procs: Vec::new(),
            sensors: Vec::new(),
            tune: None,
            tune_asleep: false,
            tune_card: String::new(),
            tune_key: String::new(),
            nv: None,
            cpu: None,
            tune_saved: Ok(tune::Cfg::new()),
            helper: None,
            fan_helper: None,
            rec: None,
            rec_error: None,
            rec_row: None,
            history: Default::default(),
            storage: Default::default(),
            sessions: Default::default(),
            health: Default::default(),
            batteries: Vec::new(),
            crashes: Default::default(),
            trail: Default::default(),
            labels: Default::default(),
            tune_ids: [0; 2],
            alerts: Alerts::default(),
            alert_last: [None; 2],
            restores_seen: None,
            safe_seen: false,
        }
    }
}

impl Shared {
    /// What runs the case fans, and what it says of them: Windows' hardware service, or the root helper.
    pub fn fans(&self) -> Option<&Value> {
        self.fan_helper.as_ref().or(self.helper.as_ref())
    }

    /// The processor's top clock in MHz, NaN when it isn't known. The kernel gives a lower one while boost is off, so
    /// what the background service noted while it was on counts too.
    pub fn cpu_top_mhz(&self) -> f32 {
        let noted = self.helper.as_ref().map(|h| tune::CpuStock::from_json(&h["cpu_stock"]).tops).unwrap_or_default();
        noted.iter().fold(self.info.cpu_max_mhz, |top, mhz| top.max(*mhz as f32))
    }

    pub fn reset_stats(&mut self) {
        self.stats = [Track::default(); m::N];
    }

    /// Takes in what was found. When that's another graphics card (one picked in Settings), what was kept of the old
    /// one's readings goes, the total power it was part of too: under the new name they'd be wrong.
    fn set_info(&mut self, info: Info) {
        if !self.info.gpu_key.is_empty() && self.info.gpu_key != info.gpu_key {
            for i in [m::TOTAL_W, m::GPU_W, m::GPU_MEM_BUSY].into_iter().chain(m::GPU_EDGE..=m::GPU_MV) {
                (self.stats[i], self.seen[i]) = (Track::default(), false);
                self.hist.iter_mut().for_each(|f| f.v[i] = f32::NAN);
            }
        }
        self.info = info;
    }

    pub fn push(&mut self, s: Sample) {
        for ((tr, seen), x) in self.stats.iter_mut().zip(&mut self.seen).zip(s.v) {
            if x.is_finite() {
                tr.add(x);
                *seen = true;
            }
        }
        for (turned, rpm) in self.fan_turned.iter_mut().zip(&s.v[m::FAN1..]) {
            *turned |= *rpm > 0.0;
        }
        // the PC slept: an empty frame, so the graphs break there instead of drawing a line across it
        if let Some(last) = self.hist.back().map(|f| f.t).filter(|t| s.t - t > GAP_S) {
            self.hist.push_back(Frame { t: (last + s.t) / 2.0, v: [f32::NAN; m::N] });
        }
        self.hist.push_back(Frame { t: s.t, v: s.v });
        while self.hist.front().is_some_and(|f| s.t - f.t > HISTORY_S) || self.hist.len() > 7200 {
            self.hist.pop_front();
        }
        self.rec_row = self.rec.as_mut().map(|r| r.row(&s));
        for (title, body, urgent) in self.alert(&s, Instant::now()) {
            sys::notify(&title, &body, urgent);
        }
        self.history.feed(&s, &self.info);
        // arithmetic only, like everything here: the window draws under the same lock
        self.storage.feed(&s, &self.info);
        self.sessions.feed(&s, &self.info);
        self.trail.feed(&s);
        self.now = s;
    }

    /// The notifications due with this sample, taken at `now`: title, text, and whether it's urgent.
    fn alert(&mut self, s: &Sample, now: Instant) -> Vec<(String, String, bool)> {
        let mut out = Vec::new();
        let a = self.alerts.clone();
        let deg = |c: f32| if a.fahrenheit { format!("{:.0} °F", c * 1.8 + 32.0) } else { format!("{c:.0} °C") };
        // GPUs without a hotspot sensor (NVIDIA, Intel) alert on their one temperature
        let gpu = if s.v[m::GPU_HOT].is_finite() { (m::GPU_HOT, "GPU hotspot") } else { (m::GPU_EDGE, "GPU") };
        let checks = [(gpu.0, a.gpu_c, gpu.1), (m::CPU_TEMP, a.cpu_c, "CPU")];
        for (i, (idx, limit, what)) in checks.into_iter().enumerate() {
            let t = s.v[idx];
            let cooled = self.alert_last[i].is_none_or(|l| now.duration_since(l) > Duration::from_secs(300));
            if a.enabled && t.is_finite() && t >= limit && cooled {
                self.alert_last[i] = Some(now);
                // not urgent: many processors are made to run at their limit under a full load
                out.push((format!("{what} at {}", deg(t)), format!("Alert set at {}", deg(limit)), false));
            }
        }
        let safe = self.helper.as_ref().is_some_and(|h| h["safe_start"] == true);
        let restores = self.helper.as_ref().and_then(|h| h["restores"].as_u64());
        // while clocks and voltage are held back, "re-applied" would read as the whole tune being back
        if let (Some(count), Some(seen)) = (restores, self.restores_seen)
            && count > seen
            && a.tune
            && !safe
        {
            let what = self.helper.as_ref().and_then(|h| h["last_drift"].as_str()).unwrap_or_default();
            out.push(("Tune re-applied".into(), restored_body(what), false));
        }
        if restores.is_some() {
            self.restores_seen = restores;
        }
        if safe && !self.safe_seen && a.tune {
            out.push(("GPU clocks and voltage at stock".into(), "Held back after a crash. Re-apply in Cinder.".into(), false));
        }
        self.safe_seen = safe;
        out
    }

    /// A row that couldn't be written (a full disk) ends the recording it is of, not one started since.
    fn row_failed(&mut self, row: &Row, e: &std::io::Error) {
        if self.rec.as_ref().is_some_and(|r| row.of(r)) {
            self.rec_error = Some(format!("Recording stopped: {e}"));
            self.rec = None;
        }
    }
}

/// "The power limit had changed", or "Several settings had changed" when most of the tune went. Not what changed them:
/// a driver, the desktop's power profile or another program.
fn restored_body(what: &str) -> String {
    match what.split(", ").filter(|w| !w.is_empty()).count() {
        1 | 2 => format!("The {} had changed", what.replace(", ", " and ")),
        _ => "Several settings had changed".into(),
    }
}

/// One row of a vendor's throttle bit table: the bits, the reason they stand for, and what the Overview's chip says.
type Limit = (u64, u8, Option<(Level, &'static str)>);

/// The reasons the rows that match `bits` stand for, and the first matching row's chip.
fn decode(rows: &[Limit], bits: u64) -> (u8, Option<(Level, &'static str)>) {
    let hit = || rows.iter().filter(|r| bits & r.0 != 0);
    (hit().fold(0, |all, r| all | r.1), hit().find_map(|r| r.2))
}

/// AMD's throttle bits (amdgpu_smu.h, SMU_THROTTLER_*): temperature limits first, so the chip names the one that
/// matters most and is a temperature one whenever a temperature limit is in force.
const AMD_LIMITS: [Limit; 10] = [
    (1 << 47, why::THERMAL, Some((Level::Crit, "Thermal emergency"))),                           // PROCHOT_GFX
    (1 << 36 | 1 << 33 | 1 << 32, why::THERMAL, Some((Level::Warn, "Limited by hotspot temp"))), // HOTSPOT, CORE, GPU
    (1 << 35, why::THERMAL, Some((Level::Warn, "Limited by edge temp"))),
    (1 << 34, why::THERMAL, Some((Level::Warn, "Limited by memory temp"))),
    (0xF << 38 | 0x3 << 44, why::THERMAL, Some((Level::Warn, "Limited by VRM temp"))), // VR_GFX, VR_SOC, VR_MEM0/1, VRHOT0/1
    (1 << 37 | 0x3 << 42 | 1 << 46, why::THERMAL, Some((Level::Warn, "Limited by temperature"))), // SOC, LIQUID0/1, PROCHOT_CPU
    (0xFF, why::POWER, Some((Level::Info, "Limited by power"))),                       // PPT0-3, SPL, FPPT, SPPT, SPPT_APU
    (0xFF << 16, why::CURRENT, Some((Level::Info, "Limited by current"))),             // TDC_*, EDC_*, APCC
    (1 << 57, why::VOLTAGE, Some((Level::Info, "Limited by voltage"))),                // FIT (reliability)
    (1 << 56, why::OTHER, None),                                                       // PPM
];

/// The reasons a set of AMD throttle bits can stand for: what a table that carries those bits can report.
pub fn amd_can(bits: u64) -> u8 {
    decode(&AMD_LIMITS, bits).0
}

/// The AMD bits that are about an APU's processor cores alone (PROCHOT_CPU, TEMP_CORE, EDC_CPU, TDC_VDD): not the
/// graphics' business.
pub const AMD_CPU_ONLY: u64 = 1 << 46 | 1 << 33 | 1 << 21 | 1 << 19;

/// Where recent Radeons limit themselves, °C: hotspot, edge, memory. For cards whose own limits can't be read.
pub const AMD_LIMIT_C: [f32; 3] = [110.0, 100.0, 108.0];

/// The same for Windows, where no card's own limits can be read: 7 °C lower, so what the driver reports also counts
/// on a card with lower limits than those (memory on the RX 6000 series: 100 °C).
#[cfg(any(windows, test))]
pub const ADL_LIMIT_C: [f32; 3] = [AMD_LIMIT_C[0] - 7.0, AMD_LIMIT_C[1] - 7.0, AMD_LIMIT_C[2] - 7.0];

/// What an AMD GPU's firmware says is holding it back (gpu_metrics on Linux; the driver's sensor log on Windows,
/// turned into the same bits): the reasons as [`why`] bits, and the Overview's chip. `limits`: the card's, as
/// `AMD_LIMIT_C` lists them.
pub fn amd_limit(bits: u64, v: &[f32], limits: [f32; 3]) -> (u8, Option<(Level, &'static str)>) {
    // the 7900 XTX keeps its hotspot flag set even when cool, so a temperature flag only counts while that temperature
    // reads within 3 °C of its limit; a temperature this PC doesn't read can't contradict its flag
    let far = |t: f32, limit: f32| t < limit - 3.0;
    let mut bits = bits;
    if far(v[m::GPU_HOT], limits[0]) {
        bits &= !(1 << 36 | 1 << 33 | 1 << 32);
    }
    if far(v[m::GPU_EDGE], limits[1]) {
        bits &= !(1 << 35);
    }
    if far(v[m::GPU_MEMT], limits[2]) {
        bits &= !(1 << 34);
    }
    // an idle card's flags hold nothing back; one whose load isn't known keeps them
    if v[m::GPU_USE] < 15.0 {
        return (0, None);
    }
    decode(&AMD_LIMITS, bits)
}

/// The processor's side of an AMD APU's throttle bits: its own heat (PROCHOT_CPU, TEMP_CORE, TEMP_SOC), the chip's
/// power limits (SPL, FPPT, SPPT, SPPT_APU, which hold the processor and its graphics back alike) and current limits
/// (EDC_CPU, TDC_VDD, TDC_SOC).
pub fn amd_cpu_why(bits: u64) -> u8 {
    decode(&[(1 << 46 | 1 << 33 | 1 << 37, why::THERMAL, None), (0xF0, why::POWER, None), (1 << 21 | 1 << 19 | 1 << 17, why::CURRENT, None)], bits).0
}

/// NVML's clock event reasons (nvmlClocksEventReason*), temperature first like `AMD_LIMITS`. 0x1, an idle GPU, is no
/// limit.
const NVIDIA_LIMITS: [Limit; 7] = [
    (0x40, why::THERMAL, Some((Level::Crit, "Thermal slowdown"))),       // HwThermalSlowdown
    (0x20, why::THERMAL, Some((Level::Warn, "Limited by temperature"))), // SwThermalSlowdown
    (0x80, why::POWER, Some((Level::Warn, "Hardware slowdown"))),        // HwPowerBrakeSlowdown
    (0x8, why::OTHER, Some((Level::Warn, "Hardware slowdown"))),         // HwSlowdown: heat, the power brake or a power spike
    (0x4, why::POWER, Some((Level::Info, "Limited by power"))),          // SwPowerCap
    (0x400, why::VOLTAGE, None),                                         // Reliability
    (0x2 | 0x10 | 0x100 | 0x200, why::OTHER, None),                      // ApplicationsClocksSetting, SyncBoost, DisplayClockSetting, BoardLimit
];

/// The reasons NVML can give.
pub const NVIDIA_CAN: u8 = why::THERMAL | why::POWER | why::VOLTAGE | why::OTHER;

/// What NVIDIA's driver says is holding the GPU back: the reasons as [`why`] bits, and the Overview's chip.
pub fn nvidia_limit(bits: u64, usage: f32) -> (u8, Option<(Level, &'static str)>) {
    // an idle card's reasons hold nothing back; one whose load isn't known keeps them
    if usage < 15.0 {
        return (0, None);
    }
    // "hardware slowdown" comes with the bit that says which kind when the driver knows; alone, it's unexplained
    decode(&NVIDIA_LIMITS, if bits & 0xC0 != 0 { bits & !0x8 } else { bits })
}

/// An NVIDIA card's readings, as its driver gives them on both systems.
pub fn nvidia_sample(nv: &Nvml, d: nvml::Device, s: &mut Sample) {
    let v = &mut s.v;
    v[m::GPU_EDGE] = nv.temp(d);
    (v[m::GPU_USE], v[m::GPU_MEM_BUSY]) = nv.util(d);
    v[m::GPU_SCLK] = nv.clock_mhz(d, nvml::GRAPHICS);
    v[m::GPU_MCLK] = nv.clock_mhz(d, nvml::MEM);
    v[m::GPU_W] = nv.power_w(d);
    v[m::GPU_FAN_PCT] = nv.fan_pct(d);
    v[m::VRAM] = nv.memory_gb(d).0;
    s.gpu_cap_w = nv.power_cap_w(d);
    if let Some(bits) = nv.limit_reasons(d) {
        let (now, chip) = nvidia_limit(bits, v[m::GPU_USE]);
        (s.gpu_thr, s.gpu_limit) = (Throttle { can: NVIDIA_CAN, now }, chip);
    }
}

/// The Overview's chip for drivers that give only the reasons (Intel's).
pub fn why_chip(now: u8) -> Option<(Level, &'static str)> {
    let rows = [(why::THERMAL, Level::Warn, "Limited by temperature"), (why::POWER, Level::Info, "Limited by power"), (why::CURRENT, Level::Info, "Limited by current"), (why::VOLTAGE, Level::Info, "Limited by voltage")];
    rows.into_iter().find(|r| now & r.0 != 0).map(|r| (r.1, r.2))
}

/// AMD's Windows driver says how hard each kind of limit is throttling, in percent (ADL_PMLOG_THROTTLE_PERCENTAGE_*,
/// sensors 52 to 57: chip, memory and regulator temperature, power, current, voltage); `None` where the card doesn't
/// report one. Gives the reasons the card can report, and those above zero as the bits `amd_limit` reads.
#[cfg(any(windows, test))]
pub fn adl_throttle(pct: [Option<i32>; 6]) -> (u8, u64) {
    // voltage has no bit of its own in the Linux table; FIT is the one that reads as a voltage limit
    const MAP: [(u8, u64); 6] = [(why::THERMAL, 1 << 32), (why::THERMAL, 1 << 34), (why::THERMAL, 1 << 38), (why::POWER, 1), (why::CURRENT, 1 << 16), (why::VOLTAGE, 1 << 57)];
    pct.iter().zip(MAP).filter_map(|(p, m)| p.map(|p| (p, m))).fold((0, 0), |(can, bits), (p, (w, b))| (can | w, if p > 0 { bits | b } else { bits }))
}

/// What Windows' thermal zones (the PC's firmware) say about throttling, from the two documented counters of
/// "Thermal Zone Information", one value per zone: "Throttle Reasons" (1 = temperature, 2 = current) and
/// "% Passive Limit" (100 = not throttled). A zone limits whatever devices the firmware put in it, and the
/// processor's own throttling is out of Windows' sight: zones that limit nothing report nothing (never "not
/// throttling"), and one that limits is said to be a zone, not the processor.
#[cfg(any(windows, test))]
pub fn zone_throttle(reasons: &[f64], passive: &[f64]) -> (Throttle, Option<(Level, &'static str)>) {
    // anything but the documented values is a misread counter, not a reason
    let bits = reasons.iter().filter(|r| (0.0..=3.0).contains(*r)).fold(0, |all, r| all | *r as u8);
    // some desktop boards' firmware gives a reason all day: with every zone's limit at 100%, nothing is held back
    // (Windows leaves out a zone whose limit it couldn't read, so as many limits as reasons)
    let bits = if !passive.is_empty() && passive.len() >= reasons.len() && passive.iter().all(|p| (99.5..=100.0).contains(p)) { 0 } else { bits };
    let thr = if !reasons.is_empty() {
        Throttle { can: why::THERMAL | why::CURRENT, now: if bits & 1 != 0 { why::THERMAL } else { 0 } | if bits & 2 != 0 { why::CURRENT } else { 0 } }
    } else {
        // older Windows has only the limit: passive cooling is throttling to shed heat
        Throttle { can: why::THERMAL, now: if passive.iter().any(|p| (0.0..99.5).contains(p)) { why::THERMAL } else { 0 } }
    };
    if thr.now == 0 { (Throttle::default(), None) } else { (thr, Some((Level::Info, ZONE_LIMIT))) }
}

/// What a limiting thermal zone is called wherever it shows: the PC's firmware said it, of whatever it put in the
/// zone, and never the processor of itself.
#[cfg_attr(not(windows), allow(dead_code))] // Windows only; tested everywhere
pub const ZONE_LIMIT: &str = "Limited by a thermal zone of this PC";

/// Windows: files what the thermal zones say (`zone_throttle`) in a sample. Always as the zones' (`zone_thr`). In
/// the processor's place (`cpu_thr`, named a zone by `cpu_limit`) only while nothing reads the processor's own
/// reasons: with `own` (the hardware service reads them) that place is the processor's, filled by `merge_helper`,
/// and a zone's heat control is never worded as the processor being held back.
#[cfg(any(windows, test))]
pub fn file_zone(s: &mut Sample, zone: (Throttle, Option<(Level, &'static str)>), own: bool) {
    s.zone_thr = zone.0;
    if !own {
        (s.cpu_thr, s.cpu_limit) = zone;
    }
}

/// Laptop and handheld Ryzens: U, H, HS and HX parts, Ryzen AI, the Z series, and the Steam Deck's custom APU.
fn mobile_ryzen(model: &str) -> bool {
    ["Ryzen AI", "Ryzen Z", "Custom APU"].iter().any(|k| model.contains(k))
        || model.split_whitespace().any(|w| w.get(..4).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) && matches!(w.get(4..), Some("U" | "H" | "HS" | "HX")))
}

/// The temperature the processor throttles at, and whether it's an assumption: the one the processor or its driver
/// reports (`crit`) when that's believable, else for a Ryzen the one typical of its kind, else not known.
pub fn cpu_limit_of(crit: f32, ryzen: bool, model: &str) -> (f32, bool) {
    if (60.0..=125.0).contains(&crit) {
        (crit, false)
    } else if ryzen {
        (if mobile_ryzen(model) { 100.0 } else { 95.0 }, true)
    } else {
        (f32::NAN, false)
    }
}

/// The average clock as Linux takes it: the mean of the logical processors' own clocks, those without one left out;
/// NaN when none has one. (Windows used to multiply two of its own averages, which is another figure.)
#[cfg(any(windows, test))]
pub fn mean_clock(cores: &[Core]) -> f32 {
    let mhz: Vec<f32> = cores.iter().map(|c| c.mhz).filter(|x| x.is_finite()).collect();
    if mhz.is_empty() { f32::NAN } else { mhz.iter().sum::<f32>() / mhz.len() as f32 }
}

/// A tune without its graphics card's settings: the processor's and the case fans'.
pub fn without_gpu(cfg: &tune::Cfg) -> tune::Cfg {
    cfg.iter().filter(|(k, _)| not_gpu(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Whether a tune's setting isn't the graphics card's.
pub fn not_gpu(key: &str) -> bool {
    tune::CPU_KEYS.contains(&key) || matches!(key, "case_fans" | "case_fan_header" | "case_fan_above_c")
}

/// What `Info` takes from Windows' hardware service (`hw`). `Info` is fixed when the hardware is found, so when
/// these change (the service was set up, started or stopped) the hardware is found again.
#[cfg(any(windows, test))]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HwFacts {
    pub gaps: Vec<(Reading, Gap)>,
    /// The temperature the processor says it throttles at (Intel's TjMax), where the service read one.
    pub cpu_limit_c: Option<f32>,
    /// The sensor chip's fan inputs, counted from 1, and its name; none and empty while the chip isn't read.
    pub fans: Vec<u8>,
    /// Those of them whose fan can be set.
    pub fan_ctl: Vec<u8>,
    pub board_chip: String,
    /// Made from a document of now: the service was writing.
    pub live: bool,
}

/// `HwFacts` from the state the service is in and the document it wrote, `live` only when that is of now. While it
/// writes, only what its document is without is missing, for the reason the document gives; while it doesn't,
/// everything it would read is, with what the user can do about it. `safe`: Cinder is in safe mode, where it
/// leaves a stopped service stopped.
#[cfg(any(windows, test))]
pub fn hw_facts(state: &crate::hw::setup::State, live: Option<&crate::hw::status::Status>, safe: bool) -> HwFacts {
    use Reading::*;
    use crate::hw::setup::State;
    const CPU: [Reading; 6] = [CpuTemp, CoreTemp, CpuPower, CoreVoltage, LimitReasons, PowerLimits];
    const BOARD: [Reading; 3] = [BoardTemps, CaseFans, FanControl];
    const WHERE: &str = "Settings → Hardware sensors";
    let mut facts = HwFacts { live: live.is_some(), ..Default::default() };
    let mut add = |readings: &[Reading], gap: Gap| facts.gaps.extend(readings.iter().map(|r| (*r, gap.clone())));
    match live {
        Some(st) => {
            // a part the service has nothing of: its own note says why, and where it left none, its error does
            let why = |note: &str, none: &str| match (note.is_empty(), st.errors.first()) {
                (false, _) => Gap::Unsupported(note.into()),
                (true, Some(e)) => Gap::Failed(e.clone()),
                (true, None) => Gap::Unsupported(none.into()),
            };
            if st.cpu_source.is_empty() {
                add(&CPU, why(&st.cpu_note, "The hardware service has no readings for this processor."));
            } else {
                let none = |what: &str| Gap::Unsupported(format!("The hardware service {what}."));
                // what the reader settled (a register that isn't there, as in a virtual machine) is said of every
                // pass: a blank beside a source that reads would say nothing
                if st.cpu_no_temp {
                    add(&[CpuTemp], none("gets no temperature from this processor's registers"));
                }
                if st.cpu_no_power {
                    add(&[CpuPower], none("gets no power reading from this processor's registers"));
                }
                // (a pass that missed reads is empty where they didn't answer: no word on what the processor has)
                // what a processor has no register for is an empty list, never a list of failed reads
                if !st.cpu_missed {
                    if st.core_temp_c.is_empty() {
                        add(&[CoreTemp], none("reads no temperature for each core from this processor"));
                    }
                    if st.core_mv.is_empty() {
                        add(&[CoreVoltage], none("reads no requested core voltage from this processor"));
                    }
                    if st.cpu_why_can == 0 {
                        add(&[LimitReasons], none("can't read what is holding this processor back"));
                    }
                    if st.pl1_w.is_none() && st.pl2_w.is_none() {
                        add(&[PowerLimits], none("reads no power limits from this processor"));
                    }
                }
            }
            if st.board_chip.is_empty() {
                add(&BOARD, why(&st.board_note, "The hardware service doesn't read this motherboard's sensor chip."));
            } else if st.board_volts.is_empty() && !st.version.is_empty() && st.version != env!("CARGO_PKG_VERSION") {
                add(&[BoardVolts], Gap::Restricted(format!("The hardware service was set up by Cinder {}, which didn't read them: update it in {WHERE}.", st.version)));
            }
        }
        None => {
            let gap = match state {
                State::NoDriver => Gap::Restricted(format!("Needs PawnIO, a signed driver you install yourself, and then Cinder's hardware service: see {WHERE}.")),
                State::OldDriver(v) => Gap::Restricted(format!("PawnIO {v} is too old for Cinder's hardware service. Update it from its site, pawnio.eu: see {WHERE}.")),
                State::Missing => Gap::Restricted(format!("Needs Cinder's hardware service, which isn't set up: {WHERE} → Set up…")),
                State::Outdated(v) => Gap::Restricted(format!("The hardware service was set up by Cinder {v} and doesn't read for this version: update it in {WHERE}.")),
                State::Failed(e) => Gap::Failed(e.clone()),
                // nothing to set up again: Cinder didn't ask Windows to start it (`app::starts_hw`)
                State::Stopped if safe => Gap::Restricted("Hardware readings are off in safe mode: Cinder doesn't start its hardware service.".into()),
                // (`Running` is only ever said of a live document)
                State::Stopped | State::Running => Gap::Restricted(format!("Cinder's hardware service isn't running. If it stays stopped, set it up again in {WHERE}.")),
            };
            add(&CPU, gap.clone());
            add(&BOARD, gap);
        }
    }
    if let Some(st) = live.filter(|st| !st.board_chip.is_empty()) {
        if st.fan_ctl.is_empty() {
            add(&[FanControl], match st.version != env!("CARGO_PKG_VERSION") && st.board_chip.starts_with("Nuvoton") {
                true => Gap::Restricted(format!("The hardware service was set up by Cinder {}, which can't set them: update it in {WHERE}.", st.version)),
                false => Gap::Unsupported(format!("Cinder sets case fans on Nuvoton NCT67xx chips only. It just reads this board's chip ({}).", st.board_chip)),
            });
        }
        facts.fan_ctl = st.fan_ctl.clone();
        // (the metrics have room for 8)
        facts.fans = (1..=st.fans.len().min(m::N - m::FAN1) as u8).collect();
        facts.board_chip = st.board_chip.clone();
    }
    facts.cpu_limit_c = live.and_then(|st| st.cpu_limit_c);
    facts
}

/// `hw_facts` of what a look at this PC found (`hw::setup::found`) at `now`, in Unix seconds: a document the
/// service wrote longer ago than a few seconds says nothing about now.
#[cfg(any(windows, test))]
pub fn hw_found(found: &crate::hw::setup::Found, now: u64, safe: bool) -> HwFacts {
    hw_facts(&crate::hw::setup::state(found, now), hw_live(found.status.as_ref(), now), safe)
}

/// The service's document when it is of `now` (Unix seconds): one from before the service stopped, or of another
/// layout, is no reading of now and nothing of it is taken.
#[cfg(any(windows, test))]
pub fn hw_live<S: std::borrow::Borrow<crate::hw::status::Status>>(st: Option<S>, now: u64) -> Option<S> {
    st.filter(|st| st.borrow().live(now))
}

/// Whether it is time for another look at the hardware service (a look reads the registry): every 10 s, and at
/// once while a pass has a document of now and `Info` was made without one, or the other way round. The service is
/// started as Cinder opens, a moment after the hardware is found: without this its readings would stand beside
/// "the service isn't running" until the next look.
#[cfg(any(windows, test))]
pub fn hw_look_due(secs: u64, live: bool, built: &HwFacts) -> bool {
    secs >= 10 || live != built.live
}

/// Whether a look at the hardware service (`fresh`) means the hardware is found again: it gives something else than
/// `Info` was made with (`built`), and the same as the look before it (`before`, kept here). One look isn't enough:
/// a pass the service skipped (another monitoring tool held the sensor chip) or a read that failed once writes a
/// document without those readings, which is not a PC without them.
#[cfg(any(windows, test))]
pub fn hw_settled(built: &HwFacts, before: &mut Option<HwFacts>, fresh: HwFacts) -> bool {
    let settled = fresh != *built && before.as_ref() == Some(&fresh);
    *before = Some(fresh);
    settled
}

/// Windows: the temperature the processor throttles at, and whether it's an assumption: the one the processor
/// itself gives through the service (Intel); a Ryzen gives none and gets what's typical of its kind, as on Linux.
/// Only beside a temperature: without the service's readings a limit says nothing.
#[cfg(any(windows, test))]
pub fn hw_cpu_limit(facts: &HwFacts, brand: &str) -> (f32, bool) {
    if facts.gaps.iter().any(|g| g.0 == Reading::CpuTemp) { (f32::NAN, false) } else { cpu_limit_of(facts.cpu_limit_c.unwrap_or(f32::NAN), brand.contains("Ryzen"), brand) }
}

/// Windows: where the processor's throttle reasons come from on this PC, or why there are none (`why`, from the
/// table of what's missing). `zones`: the PC's firmware has thermal zones. Zones are the PC's, not the processor's:
/// having them is no word on the processor either way.
#[cfg(any(windows, test))]
pub fn zone_note(why: Option<&str>, zones: bool) -> String {
    match (why, zones) {
        (None, _) => "Read from the processor's own registers by Cinder's hardware service.".to_string(),
        (Some(why), true) => format!("Windows doesn't pass on the processor's own throttling, only when a thermal zone of this PC (heat control by its firmware) is limiting the devices it controls. When a zone does limit, that is shown and recorded here as the zone's, not as the processor's own throttling. The processor's own reasons: {why}"),
        (Some(why), false) => format!("Windows only passes on throttling that the PC's firmware reports as a thermal zone, and this PC has none. The processor's own reasons: {why}"),
    }
}

/// The heading the motherboard chip's rows go under on the Sensors page: the chip by its maker's name.
pub fn board_heading(chip: &str) -> String {
    format!("Motherboard ({chip})")
}

/// Windows: whether the AMD graphics adapter called `gpu` is the graphics inside the processor, going by the
/// processor's own brand, which names them ("AMD Ryzen 7 5700G with Radeon Graphics", "… w/ Radeon 780M
/// Graphics"): their power is part of the processor's.
// shortcut: by name only, and no Windows PC with AMD integrated graphics has been looked at. Graphics the brand
// doesn't name (a desktop Ryzen 7000's) aren't found, and where AMD's driver reports their power the total counts
// it beside the processor's. Find them in `sys::windows::adapters` once one has been looked at.
#[cfg(any(windows, test))]
pub fn apu_graphics(cpu_brand: &str, gpu: &str) -> bool {
    let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = words(&gpu.replace("(TM)", " ").replace("AMD", " "));
    name.starts_with("Radeon") && words(cpu_brand).contains(&name)
}

/// `gaps` as lines for `Info::missing`: the readings that are missing for one reason share a line
/// ("CPU temperature, CPU power: …").
#[cfg(any(windows, test))]
pub fn missing_lines(gaps: &[(Reading, Gap)]) -> Vec<String> {
    let mut lines: Vec<(Vec<&str>, &str)> = Vec::new();
    for (reading, gap) in gaps {
        let Some((_, why)) = gap.words() else { continue };
        match lines.iter_mut().find(|l| l.1 == why) {
            Some(l) => l.0.push(reading.name()),
            None => lines.push((vec![reading.name()], why)),
        }
    }
    lines.into_iter().map(|(names, why)| {
        let mut line = format!("{}: {why}", names.join(", "));
        if let Some(first) = line.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        line
    }).collect()
}

/// Windows: what the hardware service read (a live document) goes into the sample: the processor's power and
/// temperature, each core's temperature by its place in the list, the hottest core's as Linux counts it (AMD has a
/// sensor for each core complex die instead: the hottest die's), and the case fans. What the service has no reading
/// of stays no reading; a fan input that answers 0 RPM is a real 0.
#[cfg(any(windows, test))]
pub fn hw_readings(s: &mut Sample, st: &crate::hw::status::Status) {
    (s.v[m::CPU_W], s.v[m::CPU_TEMP]) = (st.cpu_w.unwrap_or(f32::NAN), st.cpu_temp_c.unwrap_or(f32::NAN));
    for (core, c) in s.cores.iter_mut().zip(&st.core_temp_c) {
        core.temp = c.unwrap_or(f32::NAN);
    }
    // (`f32::max` passes over the ones that read nothing)
    s.v[m::CPU_HOT] = s.cores.iter().map(|c| c.temp).chain(st.ccd_temp_c.iter().copied()).fold(f32::NAN, f32::max);
    for (fan, rpm) in s.v[m::FAN1..].iter_mut().zip(&st.fans) {
        *fan = rpm.unwrap_or(f32::NAN);
    }
}

/// Windows: the Power card's parts and so the total. Integrated graphics are inside the processor's package: once
/// the processor has a reading theirs isn't added a second time, as on Linux.
#[cfg(any(windows, test))]
pub fn power_parts(cpu_w: f32, gpu_w: f32, integrated: bool) -> Vec<(String, f32)> {
    let gpu_w = if integrated && cpu_w.is_finite() { f32::NAN } else { gpu_w };
    [("CPU", cpu_w), ("GPU", gpu_w)].into_iter().filter(|p| p.1.is_finite()).map(|(name, w)| (name.to_string(), w)).collect()
}

/// A row of the Sensors page that has no metric (Windows): label, unit, value.
#[cfg(any(windows, test))]
pub type BoardRow = (String, &'static str, f32);

/// Windows: the motherboard sensor chip's rows for the Sensors page: its temperatures under the chip's own input
/// names (board sensors, which is why none of them is a metric), its voltage inputs at the chip's pins (`Sensor::div`
/// undoes the board's divider where it is known), and its fan inputs that answered.
#[cfg(any(windows, test))]
pub fn board_rows(st: &crate::hw::status::Status) -> Vec<BoardRow> {
    let temps = st.board_temps.iter().map(|(name, c)| (name.clone(), "°C", *c));
    let volts = st.board_volts.iter().map(|(n, v)| (format!("Voltage {n}"), "V", *v));
    temps.chain(volts).chain(st.fans.iter().enumerate().filter_map(|(i, rpm)| Some((format!("Fan {}", i + 1), "RPM", (*rpm)?)))).collect()
}

/// Takes a pass's `board_rows` into the list the Sensors page keeps: a row keeps its place, reads nothing in a pass
/// that has none for it, and a new one goes at the end. A fan input gets its row once it turns: at 0 RPM the chip
/// can't tell a stopped fan from an empty header.
#[cfg(any(windows, test))]
pub fn keep_rows(kept: &mut Vec<BoardRow>, now: Vec<BoardRow>) {
    kept.iter_mut().for_each(|r| r.2 = f32::NAN);
    for row in now {
        match kept.iter_mut().find(|r| r.0 == row.0 && r.1 == row.1) {
            Some(r) => r.2 = row.2,
            None if row.1 != "RPM" || row.2 > 0.0 => kept.push(row),
            None => {}
        }
    }
}

/// Counts the passes in a row without the GPU's temperature or its usage, each once it has been there. Usage too:
/// after a driver update on Windows it can go while the temperature stays.
fn gpu_blank(seen: [bool; 2], blank: u32, has: [bool; 2]) -> ([bool; 2], u32) {
    ([seen[0] || has[0], seen[1] || has[1]], if (0..2).any(|k| seen[k] && !has[k]) { blank + 1 } else { 0 })
}

/// Open the card's driver library again: after 10 blank passes, then once a minute, five times in all (a card that
/// was switched off, or another one picked that has no temperature, stays blank).
#[cfg(any(windows, test))]
fn reopen_gpu(blank: u32) -> bool {
    blank % 60 == 10 && blank < 300
}

#[test]
fn gpu_readings_reopen() {
    assert_eq!(gpu_blank([false; 2], 0, [false; 2]), ([false; 2], 0), "a card without either never counts");
    assert_eq!(gpu_blank([false; 2], 0, [false, true]), ([false, true], 0), "nor does one without a temperature");
    assert_eq!(gpu_blank([true; 2], 3, [true, false]), ([true; 2], 4), "usage that went missing counts, whatever the temperature does");
    let mut s = gpu_blank([false; 2], 0, [true, false]);
    let mut asked = Vec::new();
    for pass in 1..=600 {
        s = gpu_blank(s.0, s.1, [false; 2]);
        if reopen_gpu(s.1) {
            asked.push(pass);
        }
    }
    assert_eq!(asked, [10, 70, 130, 190, 250]);
    assert_eq!(gpu_blank([true; 2], 25, [true; 2]), ([true; 2], 0));
}

/// Whether this pass reads the case fans. A read costs about 60 ms of CPU on boards that reach the chip through ACPI,
/// more than all the rest of a pass, so it's every pass only where a fan is being set (`tuning`), one in 5 on the other
/// pages, and behind a hidden window one in 60, or in 10 while a recording or a load test keeps them (`kept`).
fn reads_fans(tick: u64, visible: bool, tuning: bool, kept: bool) -> bool {
    tick % match (visible, tuning, kept) {
        (true, true, _) => 1,
        (true, ..) => 5,
        (_, _, true) => 10,
        _ => 60,
    } == 0
}

/// Whether every sensor is read whatever page is open. Behind a hidden window that is the pass that reads the case
/// fans: they are on the same chip, which answers both for the price of one.
fn reads_sensors(tick: u64, visible: bool) -> bool {
    tick % if visible { 30 } else { 60 } == 0
}

/// How long the last `Feeder::tick` held `Shared`'s lock, in nanoseconds: the live cost check reads it.
#[cfg(test)]
pub static LOCK_HELD_NS: AtomicU64 = AtomicU64::new(0);

/// One sampling pass's state; `spawn` runs `tick` on a timer (tests call it directly).
pub struct Feeder {
    sampler: sys::Sampler,
    procs: procs::ProcSampler,
    sensors: Vec<Sensor>,
    cfg_path: PathBuf,
    tick: u64,
    /// A recording was going on at the last pass, and the window was on screen.
    recording: bool,
    visible: bool,
    /// Whether the GPU's temperature and its usage were ever read, and for how many passes in a row one hasn't been since.
    gpu_seen: [bool; 2],
    gpu_blank: u32,
    /// Clocks and voltage are held at stock after a crash: said once in the log.
    held: bool,
    /// Which game is running (game sessions), and each program's disk activity (drive activity): passes of their own.
    detector: crate::sessions::Detector,
    procio: crate::procio::ProcIo,
    /// When the PC started, by Windows' clock: it moves when the clock is corrected.
    #[cfg(windows)]
    boot: u64,
}

impl Feeder {
    pub fn new(shared: &Mutex<Shared>, ctl: &Control) -> Self {
        let pref = ctl.gpu_pref.lock().unwrap().clone();
        let (sampler, info) = sys::Sampler::new(pref.as_deref(), ctl.safe);
        let driver = if info.gpu_driver.is_empty() { String::new() } else { format!(" ({})", info.gpu_driver) };
        crate::diag::log(&format!("hardware: {} · {}{driver} · {}", info.cpu_name, info.gpu_name, info.os));
        crate::diag::log_tune();
        let sensors = sampler.sensors();
        // read before the lock is taken: these can be megabytes
        let (storage, sessions, history) = (crate::storage::Activity::load(ctl), crate::sessions::Recorder::load(), crate::history::History::load());
        let mut g = shared.lock().unwrap();
        g.info = info;
        (g.storage, g.sessions, g.history) = (storage, sessions, history);
        drop(g);
        Feeder { sampler, procs: procs::ProcSampler::new(), sensors, cfg_path: crate::settings::tune_path(), tick: 0, recording: false, visible: false, gpu_seen: [false; 2], gpu_blank: 0, held: false, detector: Default::default(), procio: Default::default(), #[cfg(windows)] boot: boot_time() }
    }

    pub fn tick(&mut self, shared: &Mutex<Shared>, ctl: &Control) {
        let tick = self.tick;
        self.tick += 1;
        // Windows: the hardware service was set up, started or stopped. What it gives is in `Info`, which is only
        // made when the hardware is found: it is found again
        #[cfg(windows)]
        if self.sampler.hw_changed() {
            ctl.rediscover.store(true, Relaxed);
        }
        let rediscover = ctl.rediscover.swap(false, Relaxed);
        let info = rediscover.then(|| {
            let pref = ctl.gpu_pref.lock().unwrap().clone();
            let (mut sampler, info) = sys::Sampler::new(pref.as_deref(), ctl.safe);
            // the drives' counters go with it, so the second across the two samplers is measured whole
            sampler.carry(&self.sampler);
            self.sampler = sampler;
            let was = std::mem::replace(&mut self.sensors, self.sampler.sensors());
            keep_ranges(&mut self.sensors, &was, shared.lock().unwrap().info.gpu_key == info.gpu_key);
            info
        });
        #[cfg(windows)]
        let (win_tuning, win_nvidia) = (crate::app::WIN_TUNING.load(Relaxed), crate::app::WIN_NVIDIA.load(Relaxed));
        // the clock was corrected: the crash check's note of when the tune went on moves with it
        #[cfg(windows)]
        if boot_time().abs_diff(self.boot) > 5 {
            sys::adlx::clock_moved(&crate::settings::config_dir(), self.boot);
            self.boot = boot_time();
        }
        // Windows has no boot-time service: Cinder puts the saved AMD tune back when it starts at sign-in
        #[cfg(windows)]
        if self.tick == 1 && win_tuning && let Ok(cfg) = tune::load_config(&self.cfg_path, None) {
            sys::adlx::startup(&cfg);
        }
        // a tiny tmpfs file; it also carries CPU power when the energy counter is root-only
        let helper = helper_status();
        #[cfg(windows)]
        let helper = helper.or_else(|| crate::nvtask::merge(win_tuning.then(sys::adlx::status), win_nvidia.then(crate::nvtask::status)));
        let held = helper.as_ref().is_some_and(|h| h["safe_start"] == true);
        if held && !std::mem::replace(&mut self.held, held) {
            crate::diag::log("clocks and voltage are held at stock after a crash or a graphics card reset, until the tune is applied again");
        }
        self.held = held;
        let helper_cpu_w = helper_cpu_w(helper.as_ref());
        let visible = ctl.visible();
        // (speeds from behind a hidden window can be a minute old, and a fan chip just found has none yet)
        let back = !std::mem::replace(&mut self.visible, visible) && visible;
        let read_fans = back || rediscover || reads_fans(tick, visible, ctl.want_tune.load(Relaxed), self.recording || crate::activity::heavy().is_some());
        let mut sample = self.sampler.sample(read_fans, helper_cpu_w);
        merge_helper(&mut sample, helper.as_ref());
        // Windows: the hardware service's document names the processor's own reasons and the cores' voltages as the
        // Linux helper's status does. Taken beside `helper`, never into it: that is AMD's and the NVIDIA task's
        // status on Windows, whose errors and hold the pages read
        #[cfg(windows)]
        merge_helper(&mut sample, self.sampler.hw_status().and_then(|st| serde_json::to_value(st).ok()).as_ref());
        // Windows: a driver update without a restart leaves NVIDIA's or Intel's library answering nothing
        (self.gpu_seen, self.gpu_blank) = gpu_blank(self.gpu_seen, self.gpu_blank, [m::GPU_EDGE, m::GPU_USE].map(|i| sample.v[i].is_finite()));
        #[cfg(windows)]
        if reopen_gpu(self.gpu_blank)
            && let Some(driver) = self.sampler.reopen_gpu(ctl.safe)
        {
            shared.lock().unwrap().info.gpu_driver = driver;
        }
        // Windows: a reading that was missing at the start (a stopped fan's speed) gets its row when it turns up
        #[cfg(windows)]
        if self.sampler.sensor_count() != self.sensors.len() {
            let was = std::mem::replace(&mut self.sensors, self.sampler.sensors());
            keep_ranges(&mut self.sensors, &was, true);
        }

        // The list of programs waits for its page. The rest is read less often without its page or behind a hidden
        // window, but it is read: what the card is set to every 60th pass, and every sensor (`reads_sensors`), so the
        // pages aren't stale when they open. The sampler reads the drives' temperatures every 10th pass either way, for
        // their saved history.
        let plist = (visible && ctl.want_procs.load(Relaxed) && tick % 2 == 0).then(|| self.procs.sample());
        // with new hardware the controls are read in the same pass: an Apply mustn't find the card shown before (`|`: the request is always taken)
        let refresh = rediscover | ctl.refresh_tune.swap(false, std::sync::atomic::Ordering::Acquire);
        // read again after the refresh request, which the Settings switch sends just after changing these
        let win_tuning = cfg!(windows) && crate::app::WIN_TUNING.load(Relaxed);
        let win_nvidia = cfg!(windows) && crate::app::WIN_NVIDIA.load(Relaxed);
        let tune = (refresh || tick % 60 == 0 || (visible && ctl.want_tune.load(Relaxed) && tick % 5 == 0))
            // Windows with tuning off: only the NVIDIA card's controls, so they're there when its switch goes on, and
            // of the saved tune only what isn't the card's (the processor's power-plan controls and the case fans)
            .then(|| (if !cfg!(windows) || win_tuning { gpu_tune_state() } else { Some(None) }, tune::load_config(&self.cfg_path, Some(tune::my_uid())).map(|c| if !cfg!(windows) || win_tuning || win_nvidia { c } else { without_gpu(&c) }), if cfg!(target_os = "linux") { tune::read_cpu(Path::new("/")) } else { crate::powerplan::state() }, self.sampler.nv_tune()));
        // on Windows these are the sample's own readings: taking them costs nothing, and no peak is missed
        let sensors = cfg!(windows) || reads_sensors(tick, visible) || (((visible && ctl.want_sensors.load(Relaxed)) || ctl.hud.load(Relaxed)) && tick % 2 == 0);
        if sensors {
            self.sampler.refresh_sensors(&mut self.sensors);
        }
        // process scans and frame times, before the lock: the window must never wait on them
        let playing = self.detector.tick(ctl);
        let procio = self.procio.tick(ctl);

        let mut g = shared.lock().unwrap();
        #[cfg(test)]
        let locked = Instant::now();
        if let Some(info) = info {
            g.set_info(info);
            crate::health::wake(); // a drive that came or went is on its page at once
        }
        g.helper = helper;
        #[cfg(windows)]
        {
            g.fan_helper = self.sampler.hw_status().and_then(|st| st.fan_value());
        }
        if let Some((st, saved, cpu, nv)) = tune {
            g.tune_asleep = st.is_none();
            if let Some(st) = st {
                let (card, st) = st.unzip();
                g.tune = st;
                g.tune_key = card.as_ref().map(|c| tuned_key(&g.info, c)).unwrap_or_default();
                // Linux finds the card by its address, which the cards' list has a name for
                g.tune_card = card.map(|c| g.info.gpus.iter().find(|i| i.0 == c).map_or(c, |i| i.1.clone())).unwrap_or_default();
            }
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
        let Shared { sessions, labels, tune_ids, .. } = &mut *g;
        sessions.pass(playing, labels, *tune_ids);
        g.storage.procs(procio);
        g.push(sample);
        self.recording = g.rec.is_some();
        // what's due to be saved is taken out under the lock and handed to a writer once it's released
        let due = (g.storage.due(), g.sessions.due(), g.rec_row.take(), g.trail.due(ctl));
        #[cfg(test)]
        LOCK_HELD_NS.store(locked.elapsed().as_nanos() as u64, Relaxed);
        drop(g);
        if let Some(row) = due.2
            && let Err(e) = row.save()
        {
            shared.lock().unwrap().row_failed(&row, &e);
        }
        if let Some(due) = due.0 {
            crate::storage::write(due);
        }
        if let Some(due) = due.3 {
            crate::trail::write(due);
        }
        if let Some(due) = due.1 {
            crate::sessions::write(due);
        }
    }
}

/// Sensors found again keep the lowest and highest they had: a drive plugged in is no reason for every other
/// sensor's to start over. Only where exactly one old sensor is the same one; twins that can't be told apart start
/// over, never with each other's figures. With another graphics card shown (not `same_card`), those of the card shown
/// start over too: they have no file to tell one card's from another's.
fn keep_ranges(found: &mut [Sensor], was: &[Sensor], same_card: bool) {
    for s in found.iter_mut().filter(|s| same_card || !(s.path.as_os_str().is_empty() && s.chip.starts_with("Graphics"))) {
        let mut same = was.iter().filter(|o| o.chip == s.chip && o.label == s.label && o.unit == s.unit && o.path == s.path);
        if let (Some(o), None) = (same.next(), same.next()) {
            (s.value, s.min, s.max) = (o.value, o.min, o.max);
        }
    }
}

/// The graphics card that's tuned (its name on Windows, its PCI address on Linux) and what it's set to now; Some(None)
/// when there's nothing to tune. None while the card sleeps (Linux): reading it would wake it, so what was read before
/// stays.
fn gpu_tune_state() -> Option<Option<(String, tune::State)>> {
    #[cfg(windows)]
    return Some(sys::adlx::state().ok().filter(|s| s.1 != tune::State::default())); // a card with no controls has nothing to show
    #[cfg(not(windows))]
    match tune::find_gpu() {
        Some(dev) => tune::read_awake(&dev).map(|st| Some((dev.file_name().unwrap_or_default().to_string_lossy().into_owned(), st))),
        None => Some(None),
    }
}

/// The key in `info.gpus` of the card `gpu_tune_state` calls `card`. AMD's Windows driver only has its name: with two
/// Radeon cards of the same name nothing tells which it is, and it's empty.
fn tuned_key(info: &Info, card: &str) -> String {
    if info.gpu_models.is_empty() {
        return card.into(); // Linux
    }
    let radeons: Vec<_> = info.gpus.iter().zip(&info.gpu_models).filter(|(_, model)| model.starts_with("1002:")).map(|(gpu, _)| gpu).collect();
    let named: Vec<_> = radeons.iter().filter(|(_, name)| name == card).collect();
    match (&radeons[..], &named[..]) {
        ([(key, _)], _) | (_, [(key, _)]) => key.clone(),
        _ => String::new(),
    }
}

#[cfg(windows)]
fn boot_time() -> u64 {
    unix_now().saturating_sub(sys::uptime_s())
}

/// CPU power the root service measured, when its status is fresh (Linux, where the energy counter is root-only).
pub fn helper_cpu_w(helper: Option<&Value>) -> Option<f32> {
    helper.filter(|h| h["at"].as_u64().is_some_and(|at| unix_now().abs_diff(at) <= 3)).and_then(|h| h["cpu_w"].as_f64()).map(|w| w as f32)
}

/// Adds what the root service reads from the processor's own registers (Linux, where they're root-only; on Windows
/// the hardware service's document, which has the same names): the reasons it's held back (`cpu_why_can` and
/// `cpu_why`, as [`why`] bits) and each core's voltage (`core_mv`).
pub fn merge_helper(s: &mut Sample, helper: Option<&Value>) {
    let Some(h) = helper.filter(|h| h["at"].as_u64().is_some_and(|at| unix_now().abs_diff(at) <= 3)) else { return };
    if let (Some(can), Some(now)) = (h["cpu_why_can"].as_u64(), h["cpu_why"].as_u64()) {
        let can = can as u8 & 31;
        s.cpu_thr.can |= can;
        s.cpu_thr.now |= now as u8 & can;
        s.cpu_hot |= now as u8 & can & why::THERMAL != 0;
    }
    for (c, mv) in s.cores.iter_mut().zip(h["core_mv"].as_array().into_iter().flatten()) {
        // anything outside what a core can run at is a misread register, not a voltage
        if let Some(mv) = mv.as_f64().filter(|mv| (200.0..=2000.0).contains(mv)) {
            c.mv = mv as f32;
        }
    }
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
    fn the_tuned_card_is_found_among_the_cards() {
        let key = |cards: &[(&str, &str, &str)], card: &str| {
            let info = super::Info { gpus: cards.iter().map(|c| (c.0.into(), c.1.into())).collect(), gpu_models: cards.iter().filter(|c| !c.2.is_empty()).map(|c| c.2.into()).collect(), ..Default::default() };
            super::tuned_key(&info, card)
        };
        // Linux knows the address itself, listed or not
        assert_eq!(key(&[("0000:03:00.0", "Card A", ""), ("0000:0a:00.0", "Card B", "")], "0000:0a:00.0"), "0000:0a:00.0");
        // Windows: the only Radeon, whatever AMD's driver calls it; of two, the one with its name
        assert_eq!(key(&[("0000:01:00.0", "GeForce", "10de:2684"), ("0000:03:00.0", "Radeon A", "1002:7550")], "Radeon A Series"), "0000:03:00.0");
        let two = [("0000:03:00.0", "Radeon A", "1002:7550"), ("0000:0a:00.0", "Radeon B", "1002:73bf")];
        assert_eq!([key(&two, "Radeon B"), key(&two, "Radeon C")], ["0000:0a:00.0", ""]);
        assert_eq!(key(&[two[0], ("0000:0a:00.0", "Radeon A", "1002:7550")], "Radeon A"), "");
    }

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
    fn helper_adds_limit_reasons_and_core_voltages() {
        let mut s = Sample { cores: vec![Core { mv: f32::NAN, ..Default::default() }; 3], ..Default::default() };
        s.cpu_thr = Throttle { can: why::THERMAL, now: 0 };
        let fresh = serde_json::json!({"at": unix_now(), "cpu_why_can": why::THERMAL | why::POWER | why::CURRENT, "cpu_why": why::POWER | why::VOLTAGE, "core_mv": [1250.0, 9000.0]});
        merge_helper(&mut s, Some(&fresh));
        // voltage isn't among what the helper says it can tell, so it isn't taken as in force
        assert_eq!(s.cpu_thr, Throttle { can: why::THERMAL | why::POWER | why::CURRENT, now: why::POWER });
        assert!(!s.cpu_hot, "a power limit isn't heat");
        merge_helper(&mut s, Some(&serde_json::json!({"at": unix_now(), "cpu_why_can": why::THERMAL, "cpu_why": why::THERMAL})));
        assert!(s.cpu_hot, "the processor's own registers say it's thermal throttling");
        assert_eq!(s.cores[0].mv, 1250.0);
        assert!(s.cores[1].mv.is_nan() && s.cores[2].mv.is_nan(), "a misread register and a missing core stay blank");
        // a status file from a service that stopped says nothing about now
        let mut old = Sample::default();
        merge_helper(&mut old, Some(&serde_json::json!({"at": unix_now() - 60, "cpu_why_can": 3, "cpu_why": 1})));
        assert_eq!(old.cpu_thr, Throttle::default());
        assert_eq!(why::text(why::THERMAL | why::CURRENT), "Temperature, Current limit");
    }

    #[test]
    fn restored_wording() {
        assert_eq!(restored_body("power limit"), "The power limit had changed");
        assert_eq!(restored_body("energy preference"), "The energy preference had changed");
        assert_eq!(restored_body("fan curve, zero RPM"), "The fan curve and zero RPM had changed");
        assert_eq!(restored_body("power limit, core clock, memory clock, voltage offset"), "Several settings had changed");
        assert_eq!(restored_body(""), "Several settings had changed");
    }

    #[test]
    fn temperature_alerts_fire_at_the_limit_and_then_pause() {
        let t0 = Instant::now();
        let mut g = Shared { alerts: Alerts { enabled: true, gpu_c: 105.0, cpu_c: 100.0, tune: true, fahrenheit: false }, ..Default::default() };
        let at = |g: &mut Shared, secs: u64, temps: &[(usize, f32)]| {
            let mut s = Sample::default();
            temps.iter().for_each(|(i, t)| s.v[*i] = *t);
            g.alert(&s, t0 + Duration::from_secs(secs)).into_iter().map(|(title, body, urgent)| format!("{title}|{body}{}", if urgent { "|urgent" } else { "" })).collect::<Vec<_>>()
        };
        assert!(at(&mut g, 0, &[(m::CPU_TEMP, 99.9), (m::GPU_HOT, 104.9), (m::GPU_EDGE, 120.0)]).is_empty(), "below both limits: the hotspot counts where there is one");
        assert_eq!(at(&mut g, 10, &[(m::CPU_TEMP, 100.0)]), ["CPU at 100 °C|Alert set at 100 °C"], "a processor held at its limit is no emergency");
        // each part has its own pause of five minutes
        assert_eq!(at(&mut g, 100, &[(m::CPU_TEMP, 101.0), (m::GPU_HOT, 106.0), (m::GPU_EDGE, 80.0)]), ["GPU hotspot at 106 °C|Alert set at 105 °C"]);
        assert!(at(&mut g, 309, &[(m::CPU_TEMP, 101.0)]).is_empty());
        // a card without a hotspot sensor goes by its one temperature, in the unit chosen
        g.alerts.fahrenheit = true;
        assert_eq!(at(&mut g, 401, &[(m::CPU_TEMP, 101.0), (m::GPU_EDGE, 110.0)]), ["GPU at 230 °F|Alert set at 221 °F", "CPU at 214 °F|Alert set at 212 °F"]);
        // off, or with nothing read, there are none
        assert!(at(&mut g, 2000, &[]).is_empty());
        g.alerts.enabled = false;
        assert!(at(&mut g, 2001, &[(m::CPU_TEMP, 101.0), (m::GPU_HOT, 111.0)]).is_empty());
        // out of the box a Ryzen at the 95 °C it's made to run at is no news
        assert_eq!(crate::settings::Settings::default().alert_cpu_c, 100.0);
    }

    #[test]
    fn tune_alerts_say_what_the_service_did() {
        let mut g = Shared { alerts: Alerts { tune: true, ..Default::default() }, ..Default::default() };
        let mut titles = |status: Value| {
            g.helper = Some(status);
            g.alert(&Sample::default(), Instant::now()).into_iter().map(|a| format!("{}|{}", a.0, a.1)).collect::<Vec<_>>()
        };
        // what was restored before Cinder's window opened is no news; the next time is, once
        assert!(titles(serde_json::json!({"restores": 3, "last_drift": "fan curve"})).is_empty());
        assert_eq!(titles(serde_json::json!({"restores": 4, "last_drift": "turbo"})), ["Tune re-applied|The turbo had changed"], "a processor's setting isn't the graphics card's");
        assert!(titles(serde_json::json!({"restores": 4, "last_drift": "turbo"})).is_empty());
        // while clocks and voltage are held back, only that is said, and said once
        assert_eq!(titles(serde_json::json!({"restores": 5, "last_drift": "power limit", "safe_start": true})), ["GPU clocks and voltage at stock|Held back after a crash. Re-apply in Cinder."]);
        assert!(titles(serde_json::json!({"restores": 6, "last_drift": "power limit", "safe_start": true})).is_empty());
        assert!(titles(serde_json::json!({"restores": 6})).is_empty(), "nor does what was restored meanwhile come up later");
    }

    #[test]
    fn processor_power_from_the_service_only_while_its_fresh() {
        let w = |at: u64, w: Value| helper_cpu_w(Some(&serde_json::json!({"at": at, "cpu_w": w})));
        let now = unix_now();
        assert_eq!(w(now, serde_json::json!(65.5)), Some(65.5));
        // (a second on either side of the 3, as the clock may tick on between the two reads)
        assert_eq!([w(now - 5, serde_json::json!(65.5)), w(now + 5, serde_json::json!(65.5)), w(now, Value::Null)], [None; 3]);
        assert_eq!((helper_cpu_w(None), helper_cpu_w(Some(&serde_json::json!({"cpu_w": 65.5})))), (None, None));
    }

    #[test]
    fn limits_need_load_and_heat() {
        let amd_limit = |bits, v: &[f32]| super::amd_limit(bits, v, AMD_LIMIT_C);
        let mut v = [f32::NAN; m::N];
        v[m::GPU_USE] = 90.0;
        v[m::GPU_HOT] = 70.0;
        assert_eq!(amd_limit(1 << 36, &v), (0, None)); // the 7900 XTX's stuck hotspot bit, while cool
        assert_eq!(amd_limit(1 << 36 | 1, &v), (why::POWER, Some((Level::Info, "Limited by power"))));
        // hot, but short of the limit: with a flag that's always set, the temperature alone would decide
        v[m::GPU_HOT] = 104.0;
        assert_eq!(amd_limit(1 << 36, &v), (0, None));
        // a card with a lower limit of its own (a laptop's) is at it there
        assert_eq!(super::amd_limit(1 << 36, &v, [105.0, 100.0, 108.0]).0, why::THERMAL);
        v[m::GPU_HOT] = 109.0;
        assert_eq!(amd_limit(1 << 36, &v), (why::THERMAL, Some((Level::Warn, "Limited by hotspot temp"))));
        assert_eq!(nvidia_limit(0x4, 99.0), (why::POWER, Some((Level::Info, "Limited by power"))));
        assert_eq!(nvidia_limit(0x1, 99.0), (0, None)); // idle
        assert_eq!(nvidia_limit(0x4, 5.0), (0, None));
        // a load that can't be read isn't an idle card: what the driver reports stands
        assert_eq!(nvidia_limit(0x4, f32::NAN), (why::POWER, Some((Level::Info, "Limited by power"))));
        v[m::GPU_USE] = f32::NAN;
        assert_eq!(amd_limit(1 << 36 | 1, &v), (why::THERMAL | why::POWER, Some((Level::Warn, "Limited by hotspot temp"))));
        v[m::GPU_USE] = 5.0;
        assert_eq!(amd_limit(1 << 36 | 1, &v), (0, None));
    }

    /// Every bit amdgpu_smu.h documents lands on a reason, and nothing else does.
    #[test]
    fn every_amd_throttle_bit_has_a_reason() {
        let amd_limit = |bits, v: &[f32]| super::amd_limit(bits, v, AMD_LIMIT_C);
        let mut v = [f32::NAN; m::N];
        (v[m::GPU_USE], v[m::GPU_HOT], v[m::GPU_EDGE], v[m::GPU_MEMT]) = (99.0, 109.0, 99.0, 107.0);
        for bit in 0..64 {
            let want = match bit {
                0..=7 => why::POWER,
                16..=23 => why::CURRENT,
                32..=47 => why::THERMAL,
                56 => why::OTHER,
                57 => why::VOLTAGE,
                _ => 0,
            };
            let (now, chip) = amd_limit(1 << bit, &v);
            assert_eq!(now, want, "bit {bit}");
            // the chip is about heat exactly when heat is the reason: the history's detail relies on it
            assert_eq!(chip.is_some_and(|c| c.0 != Level::Info), want == why::THERMAL, "bit {bit}");
        }
        // several at once: every reason counts, the chip names the temperature
        assert_eq!(amd_limit(1 << 36 | 1 | 1 << 16, &v), (why::THERMAL | why::POWER | why::CURRENT, Some((Level::Warn, "Limited by hotspot temp"))));
        // a card with no hotspot or memory sensor (an APU's graphics): its flags stand as the firmware gives them
        (v[m::GPU_HOT], v[m::GPU_MEMT]) = (f32::NAN, f32::NAN);
        assert_eq!(amd_limit(1 << 32, &v).0, why::THERMAL);
        assert_eq!(amd_limit(1 << 34, &v).0, why::THERMAL);
        // an idle card: nothing is held back
        v[m::GPU_USE] = 3.0;
        assert_eq!(amd_limit(u64::MAX, &v), (0, None));
        // an APU's processor side: its own heat, the chip's power limits, its current limits; never the graphics' bits
        assert_eq!(amd_cpu_why(1 << 46), why::THERMAL);
        assert_eq!(amd_cpu_why(1 << 33 | 1 << 5 | 1 << 21), why::THERMAL | why::POWER | why::CURRENT);
        assert_eq!(amd_cpu_why(1 << 32 | 1 << 47 | 1 << 16 | 1 << 22 | 0xF), 0);
        assert_eq!(AMD_CPU_ONLY & (1 << 32 | 1 << 47 | 0xFF), 0);
    }

    #[test]
    fn every_nvidia_clock_event_has_a_reason() {
        for (bits, want) in [
            (0x1, 0),
            (0x2, why::OTHER),
            (0x4, why::POWER),
            (0x8, why::OTHER),
            (0x10, why::OTHER),
            (0x20, why::THERMAL),
            (0x40, why::THERMAL),
            (0x80, why::POWER),
            (0x100, why::OTHER),
            (0x200, why::OTHER),
            (0x400, why::VOLTAGE),
            (0x800, 0),
            // a thermal or power-brake slowdown is a hardware slowdown with its cause known: not "other" as well
            (0x48, why::THERMAL),
            (0x88, why::POWER),
            (0x24, why::THERMAL | why::POWER),
        ] {
            let (now, chip) = nvidia_limit(bits, 99.0);
            assert_eq!(now, want, "{bits:#x}");
            assert_eq!(now & !NVIDIA_CAN, 0, "{bits:#x}");
            if now & why::THERMAL != 0 {
                assert!(matches!(chip, Some((_, "Thermal slowdown" | "Limited by temperature"))), "{bits:#x}: {chip:?}");
            }
        }
        assert_eq!(nvidia_limit(0x7FF, 3.0), (0, None));
        assert_eq!(why_chip(why::THERMAL | why::POWER), Some((Level::Warn, "Limited by temperature")));
        assert_eq!((why_chip(why::CURRENT), why_chip(why::OTHER), why_chip(0)), (Some((Level::Info, "Limited by current")), None, None));
    }

    #[test]
    fn amd_windows_throttle_percentages() {
        // a card that reports none of them can say nothing: not the same as "not throttling"
        assert_eq!(adl_throttle([None; 6]), (0, 0));
        assert_eq!(adl_throttle([Some(0); 6]), (why::THERMAL | why::POWER | why::CURRENT | why::VOLTAGE, 0));
        // only power and current reported, power throttling by 12%
        assert_eq!(adl_throttle([None, None, None, Some(12), Some(0), None]), (why::POWER | why::CURRENT, 1));
        let mut v = [f32::NAN; m::N];
        (v[m::GPU_USE], v[m::GPU_HOT], v[m::GPU_MEMT]) = (99.0, 108.0, 70.0);
        let reasons = |pct| amd_limit(adl_throttle(pct).1, &v, ADL_LIMIT_C);
        assert_eq!(reasons([Some(30), Some(0), Some(0), Some(0), Some(0), Some(0)]), (why::THERMAL, Some((Level::Warn, "Limited by hotspot temp"))));
        assert_eq!(reasons([Some(0), Some(0), Some(5), Some(0), Some(8), Some(3)]), (why::THERMAL | why::CURRENT | why::VOLTAGE, Some((Level::Warn, "Limited by VRM temp"))));
        // a memory figure while the memory is cool is the same stuck flag Linux shows; a nonsense negative is nothing
        assert_eq!(reasons([Some(0), Some(40), Some(0), Some(-1), Some(0), Some(0)]), (0, None));
        // a card with lower limits than the usual ones, which Windows doesn't tell: at them, its throttling counts
        let at = |idx: usize, c: f32, pct| {
            let mut v = [f32::NAN; m::N];
            (v[m::GPU_USE], v[idx]) = (99.0, c);
            amd_limit(adl_throttle(pct).1, &v, ADL_LIMIT_C)
        };
        let (chip, memory) = ([Some(30), Some(0), Some(0), None, None, None], [Some(0), Some(30), Some(0), None, None, None]);
        assert_eq!(at(m::GPU_MEMT, 100.0, memory), (why::THERMAL, Some((Level::Warn, "Limited by memory temp"))));
        assert_eq!(at(m::GPU_HOT, 100.0, chip), (why::THERMAL, Some((Level::Warn, "Limited by hotspot temp"))));
        assert_eq!([at(m::GPU_MEMT, 97.0, memory), at(m::GPU_HOT, 99.0, chip)], [(0, None); 2]);
    }

    #[test]
    fn windows_thermal_zones() {
        let zone = Some((Level::Info, "Limited by a thermal zone of this PC"));
        let all = why::THERMAL | why::CURRENT;
        // no zones (most desktops), or zones that limit nothing: nothing is reported about the processor, which is
        // not "not throttling" (its own throttling never shows here)
        let quiet: [(&[f64], &[f64]); 5] = [(&[], &[]), (&[0.0, 0.0], &[100.0, 100.0]), (&[0.0], &[]), (&[], &[100.0]), (&[], &[f64::NAN, -5.0, 250.0])];
        for (reasons, passive) in quiet {
            assert_eq!(zone_throttle(reasons, passive), (Throttle::default(), None), "{reasons:?} {passive:?}");
        }
        // a zone that limits is reported as that: a zone of the PC, whatever it controls
        assert_eq!(zone_throttle(&[0.0, 1.0], &[100.0, 60.0]), (Throttle { can: all, now: why::THERMAL }, zone));
        assert_eq!(zone_throttle(&[2.0, 0.0], &[]), (Throttle { can: all, now: why::CURRENT }, zone));
        assert_eq!(zone_throttle(&[2.0, 1.0], &[]), (Throttle { can: all, now: all }, zone));
        assert_eq!(zone_throttle(&[3.0], &[]), (Throttle { can: all, now: all }, zone));
        // a reason beside limits that are all at 100%: no zone holds anything back (a desktop board that always gives one)
        assert_eq!(zone_throttle(&[1.0], &[100.0]), (Throttle::default(), None));
        // …but not when one zone's limit is missing
        assert_eq!(zone_throttle(&[1.0, 0.0], &[100.0]), (Throttle { can: all, now: why::THERMAL }, zone));
        // a misread counter is no reason
        assert_eq!(zone_throttle(&[f64::NAN, -1.0, 4096.0, 1e300], &[10.0]), (Throttle::default(), None));
        // only the limit (older Windows): passive cooling below 100% is a zone shedding heat
        assert_eq!(zone_throttle(&[], &[100.0, 85.0]), (Throttle { can: why::THERMAL, now: why::THERMAL }, zone));
    }

    /// What a look at a Windows PC finds of the hardware service: PawnIO's version, the Cinder version that set the
    /// service up, and the document it last wrote, at second 1000.
    fn service(driver: Option<&str>, service: Option<&str>, st: Option<crate::hw::status::Status>) -> crate::hw::setup::Found {
        crate::hw::setup::Found { driver: driver.map(str::to_string), service: service.map(str::to_string), status: st.map(|st| crate::hw::status::Status { hw: crate::hw::status::LAYOUT, at: 1000, ..st }), board: None, fans: None }
    }

    #[test]
    fn each_state_of_the_hardware_service_says_why_its_readings_are_missing() {
        use Reading::*;
        let ours = env!("CARGO_PKG_VERSION");
        let info = |found: &crate::hw::setup::Found, now: u64| {
            let facts = hw_found(found, now, false);
            (Info { missing: missing_lines(&facts.gaps), gaps: facts.gaps.clone(), ..Default::default() }, facts)
        };
        let all = [CpuTemp, CoreTemp, CpuPower, CoreVoltage, LimitReasons, PowerLimits, BoardTemps, CaseFans, FanControl];
        // nothing writes: every reading of the service's is missing for the one reason, which says what to do
        for (found, state, says) in [
            (service(None, None, None), "Needs more rights", "Needs PawnIO, a signed driver you install yourself"),
            (service(Some("2.1.0"), Some(ours), None), "Needs more rights", "PawnIO 2.1.0 is too old"),
            (service(Some("2.2.0"), None, None), "Needs more rights", "isn't set up: Settings → Hardware sensors → Set up…"),
            (service(Some("2.2.0"), Some("0.20.0"), None), "Needs more rights", "set up by Cinder 0.20.0"),
            (service(Some("2.2.0"), Some(ours), None), "Needs more rights", "isn't running"),
            // (a document from before the service stopped is not of now)
            (service(Some("2.2.0"), Some(ours), Some(Default::default())), "Needs more rights", "isn't running"),
        ] {
            let (info, facts) = info(&found, 1060);
            for reading in all {
                let (name, why) = info.gap(reading).words().unwrap_or_else(|| panic!("{reading:?} with {found:?}"));
                assert!(name == state && why.contains(says) && why.contains("Settings → Hardware sensors"), "{reading:?}: {name}: {why}");
            }
            // the System page's lines are the same facts: one line for the one reason, and none promises a driver
            assert_eq!(info.missing.len(), 1, "{:?}", info.missing);
            assert!(info.missing[0].starts_with("CPU temperature, temperature of each core, CPU power, requested core voltage, what holds the processor back, processor power limits, motherboard temperatures, case fan speeds, case fan control: ") && info.missing[0].contains(says), "{:?}", info.missing);
            assert!(!info.missing.iter().any(|m| m.contains("doesn't install")), "{:?}", info.missing);
            assert!(facts.fans.is_empty() && facts.board_chip.is_empty() && facts.cpu_limit_c.is_none() && !facts.live);
        }
        // safe mode doesn't start the service: a stopped one is said to be off for that, not to be set up again
        let stopped = service(Some("2.2.0"), Some(ours), None);
        let safe = hw_found(&stopped, 1060, true);
        assert!(all.iter().all(|r| matches!(safe.gaps.iter().find(|g| g.0 == *r), Some((_, Gap::Restricted(why))) if why.contains("off in safe mode") && !why.contains("set it up again"))), "{:?}", safe.gaps);
        // and only a stopped one: what else is in the way is the same in safe mode
        for found in [service(None, None, None), service(Some("2.2.0"), None, None), service(Some("2.2.0"), Some("0.20.0"), None)] {
            assert_eq!(hw_found(&found, 1060, true), hw_found(&found, 1060, false));
        }
    }

    #[test]
    fn a_running_hardware_service_is_only_missing_what_its_document_is_without() {
        use Reading::*;
        use crate::hw::status::Status;
        let ours = env!("CARGO_PKG_VERSION");
        let facts = |st: Status| hw_found(&service(Some("2.2.0"), Some(ours), Some(st)), 1001, false);
        let gap = |f: &HwFacts, r: Reading| f.gaps.iter().find(|g| g.0 == r).map(|g| g.1.clone());
        // an Intel processor and a board chip, all read: nothing is missing
        let intel = Status { cpu_source: "Intel thermal and energy registers".into(), cpu_limit_c: Some(100.0), core_temp_c: vec![Some(50.0); 4], core_mv: vec![1200; 4], cpu_why_can: why::THERMAL | why::POWER, pl1_w: Some(125.0), pl2_w: Some(253.0), board_chip: "Nuvoton NCT6798D".into(), fans: vec![Some(900.0), Some(0.0), None], fan_ctl: vec![1, 2], ..Default::default() };
        let f = facts(intel.clone());
        assert_eq!(f.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), []);
        assert_eq!((f.cpu_limit_c, f.fans.as_slice(), f.board_chip.as_str()), (Some(100.0), &[1, 2, 3][..], "Nuvoton NCT6798D"));
        // a reading that failed this pass (None) is not a reading the processor is without: the table stays as it is
        assert_eq!(facts(Status { cpu_w: None, cpu_temp_c: None, core_temp_c: vec![None; 4], ..intel.clone() }).gaps, f.gaps);
        // nor is what a pass that missed reads left empty (the service says so of the pass): nothing is "not read from
        // this processor" for it. The same document without that word is a processor that has none of them
        let empty = Status { core_temp_c: Vec::new(), core_mv: Vec::new(), cpu_why_can: 0, pl1_w: None, pl2_w: None, ..intel.clone() };
        assert_eq!(facts(Status { cpu_missed: true, ..empty.clone() }).gaps, f.gaps);
        assert_eq!(facts(empty.clone()).gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [CoreTemp, CoreVoltage, LimitReasons, PowerLimits]);
        // a processor whose registers don't answer at all (a virtual machine): the reader says it has settled that
        // there is no temperature and no power, and both are missing with that reason, not blank beside a source
        let vm = facts(Status { cpu_no_temp: true, cpu_no_power: true, cpu_limit_c: None, ..empty.clone() });
        assert_eq!(vm.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [CpuTemp, CpuPower, CoreTemp, CoreVoltage, LimitReasons, PowerLimits]);
        assert_eq!(gap(&vm, CpuTemp), Some(Gap::Unsupported("The hardware service gets no temperature from this processor's registers.".into())));
        assert_eq!(gap(&vm, CpuPower), Some(Gap::Unsupported("The hardware service gets no power reading from this processor's registers.".into())));
        // settled, so said of a pass that missed reads too (which still says nothing of the rest)
        let missed = facts(Status { cpu_no_temp: true, cpu_no_power: true, cpu_missed: true, ..empty });
        assert_eq!(missed.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [CpuTemp, CpuPower]);
        // one without the other: power on a processor that gives no temperature
        assert_eq!(facts(Status { cpu_no_temp: true, ..intel.clone() }).gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [CpuTemp]);
        // and a board pass that was skipped (every input without a reading) is still a chip with those fan inputs
        assert_eq!(facts(Status { fans: vec![None; 3], ..intel.clone() }), f);
        // a service from before voltages were read: they alone are missing, and updating it is what helps. One of this
        // version without any has a chip that measures none
        let old = facts(Status { version: "0.21.0-pre.2".into(), ..intel.clone() });
        assert_eq!(old.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [BoardVolts]);
        assert!(matches!(gap(&old, BoardVolts), Some(Gap::Restricted(why)) if why.contains("set up by Cinder 0.21.0-pre.2") && why.contains("Settings → Hardware sensors")));
        assert_eq!(facts(Status { version: ours.into(), ..intel.clone() }).gaps, f.gaps);
        // one from before case fans could be set, and a chip that is only read
        let old = facts(Status { version: "0.21.1".into(), fan_ctl: Vec::new(), board_volts: vec![(0, 1.0)], ..intel.clone() });
        assert!(matches!(gap(&old, FanControl), Some(Gap::Restricted(why)) if why.contains("set up by Cinder 0.21.1") && why.contains("Settings → Hardware sensors")));
        let ite = facts(Status { version: ours.into(), fan_ctl: Vec::new(), board_chip: "ITE IT8689E".into(), ..intel.clone() });
        assert!(matches!(gap(&ite, FanControl), Some(Gap::Unsupported(why)) if why.contains("It just reads this board's chip (ITE IT8689E).")) && ite.fan_ctl.is_empty());
        // an AMD processor: what it has no register for is missing, the board (switched off) for the service's reason
        let amd = facts(Status { cpu_source: "AMD temperature and energy registers".into(), cpu_temp_c: Some(60.0), ccd_temp_c: vec![58.0], board_note: "Reading the motherboard's sensor chip is switched off.".into(), ..Default::default() });
        assert_eq!(amd.gaps.iter().map(|g| g.0).collect::<Vec<_>>(), [CoreTemp, CoreVoltage, LimitReasons, PowerLimits, BoardTemps, CaseFans, FanControl]);
        assert_eq!(gap(&amd, CaseFans), Some(Gap::Unsupported("Reading the motherboard's sensor chip is switched off.".into())));
        assert!(matches!(gap(&amd, CoreVoltage), Some(Gap::Unsupported(_))) && amd.fans.is_empty() && amd.cpu_limit_c.is_none());
        // a processor the service doesn't know: its note; one it couldn't read at all: its error, as a failure
        let unknown = facts(Status { cpu_note: "An AMD family Cinder doesn't know.".into(), board_chip: "ITE IT8689E".into(), ..Default::default() });
        assert_eq!((gap(&unknown, CpuTemp), gap(&unknown, PowerLimits), gap(&unknown, BoardTemps)), (Some(Gap::Unsupported("An AMD family Cinder doesn't know.".into())), Some(Gap::Unsupported("An AMD family Cinder doesn't know.".into())), None));
        let failed = facts(Status { errors: vec!["PawnIO didn't take its module on this PC.".into()], ..Default::default() });
        assert_eq!((gap(&failed, CpuPower), gap(&failed, CaseFans)), (Some(Gap::Failed("PawnIO didn't take its module on this PC.".into())), Some(Gap::Failed("PawnIO didn't take its module on this PC.".into()))));
        // the same document a minute later is not of now: the service stopped, and nothing of it counts
        let stale = hw_found(&service(Some("2.2.0"), Some(ours), Some(intel.clone())), 1060, false);
        assert!(matches!(gap(&stale, CpuTemp), Some(Gap::Restricted(_))) && stale.fans.is_empty() && stale.cpu_limit_c.is_none() && !stale.live && f.live);
        // which is the rule a sample takes the document by, too
        let written = Status { hw: crate::hw::status::LAYOUT, at: 1000, ..intel.clone() };
        assert_eq!((hw_live(Some(written.clone()), 1003), hw_live(Some(written.clone()), 1004), hw_live(Some(Status { hw: 0, ..written }), 1000), hw_live(None::<Status>, 1000)), (Some(Status { hw: crate::hw::status::LAYOUT, at: 1000, ..intel.clone() }), None, None, None));
        // an older Cinder's service that still writes this layout keeps reading until it is updated
        assert_eq!(hw_found(&service(Some("2.2.0"), Some("0.20.0"), Some(intel.clone())), 1001, false), f);
    }

    #[test]
    fn the_hardware_services_readings_go_into_the_sample() {
        use crate::hw::status::Status;
        let cores = || vec![Core { temp: f32::NAN, mv: f32::NAN, ..Default::default() }; 4];
        let mut s = Sample { cores: cores(), ..Default::default() };
        // Intel: a core that didn't answer has no temperature; a fan input at 0 RPM is a real 0, a failed read none
        let st = Status { cpu_w: Some(65.5), cpu_temp_c: Some(71.0), core_temp_c: vec![Some(64.0), None, Some(78.0), Some(70.0)], fans: vec![Some(900.0), Some(0.0), None], ..Default::default() };
        hw_readings(&mut s, &st);
        assert_eq!((s.v[m::CPU_W], s.v[m::CPU_TEMP], s.v[m::CPU_HOT]), (65.5, 71.0, 78.0));
        // the hottest core is the cores' own: the whole processor's reading, when hotter, isn't passed off as a core's
        hw_readings(&mut s, &Status { cpu_temp_c: Some(80.0), ..st.clone() });
        assert_eq!((s.v[m::CPU_TEMP], s.v[m::CPU_HOT], s.cpu_hottest()), (80.0, 78.0, 80.0));
        hw_readings(&mut s, &st);
        assert_eq!(s.cores.iter().map(|c| c.temp.to_bits()).collect::<Vec<_>>(), [64.0, f32::NAN, 78.0, 70.0].map(f32::to_bits));
        assert_eq!((s.v[m::FAN1], s.v[m::FAN1 + 1]), (900.0, 0.0));
        assert!(s.v[m::FAN1 + 2..].iter().all(|rpm| rpm.is_nan()), "a failed read and the inputs the chip doesn't have: no reading, never 0");
        // AMD: no core has a sensor of its own; the hottest is the hottest core complex die's, and a heat limit goes
        // by that or the whole processor's, whichever is hotter
        let amd = |pkg: Option<f32>, ccd: &[f32]| {
            let mut s = Sample { cores: cores(), ..Default::default() };
            hw_readings(&mut s, &Status { cpu_temp_c: pkg, ccd_temp_c: ccd.to_vec(), ..Default::default() });
            assert!(s.cores.iter().all(|c| c.temp.is_nan()));
            (s.v[m::CPU_HOT], s.cpu_hottest())
        };
        assert_eq!([amd(Some(60.0), &[58.0, 66.5]), amd(Some(70.0), &[58.0, 66.5]), amd(None, &[58.0])], [(66.5, 66.5), (66.5, 70.0), (58.0, 58.0)]);
        // no die answered: no hottest die, never the whole processor's reading under its name
        let none = amd(Some(61.0), &[]);
        assert!(none.0.is_nan() && none.1 == 61.0);
        // a document without readings (a processor the service doesn't know) leaves everything as no reading
        let mut none = Sample { cores: cores(), ..Default::default() };
        hw_readings(&mut none, &Status::default());
        assert!(none.v.iter().all(|x| x.is_nan()) && none.cores.iter().all(|c| c.temp.is_nan()));
        // more fan inputs than the metrics have room for: the first eight
        let mut many = Sample::default();
        hw_readings(&mut many, &Status { fans: vec![Some(500.0); 12], ..Default::default() });
        assert!(many.v[m::FAN1..].iter().all(|rpm| *rpm == 500.0) && many.v[..m::FAN1].iter().all(|x| x.is_nan()));
    }

    #[test]
    fn the_hardware_is_found_again_only_when_two_looks_agree_on_something_new() {
        use crate::hw::status::Status;
        let ours = env!("CARGO_PKG_VERSION");
        let look = |st: Option<Status>, now: u64| hw_found(&service(Some("2.2.0"), Some(ours), st), now, false);
        let intel = Status { cpu_source: "Intel thermal and energy registers".into(), cpu_limit_c: Some(100.0), core_temp_c: vec![Some(50.0); 4], core_mv: vec![1200; 4], cpu_why_can: why::THERMAL, pl1_w: Some(125.0), pl2_w: Some(253.0), board_chip: "Nuvoton NCT6798D".into(), fans: vec![Some(900.0), Some(0.0)], ..Default::default() };
        let built = look(Some(intel.clone()), 1001);
        let mut before = None;
        // the same as `Info` has, look after look: nothing
        assert!(!hw_settled(&built, &mut before, built.clone()) && !hw_settled(&built, &mut before, built.clone()));
        // one look at a pass the service skipped (another tool held the chip: no fans) or whose limit reads failed
        // is not a PC without them: the look after it is whole again, and nothing is found again
        let skipped = look(Some(Status { fans: Vec::new(), ..intel.clone() }), 1001);
        let missed = look(Some(Status { pl1_w: None, pl2_w: None, cpu_limit_c: None, cpu_why_can: 0, ..intel.clone() }), 1001);
        assert!(skipped != built && missed != built);
        for odd in [&skipped, &missed] {
            assert!(!hw_settled(&built, &mut before, odd.clone()) && !hw_settled(&built, &mut before, built.clone()), "{odd:?}");
        }
        // nor are two looks that each give something else
        assert!(!hw_settled(&built, &mut before, skipped.clone()) && !hw_settled(&built, &mut before, missed));
        // the service stopped (or was removed, or set up with the board's chip): the second look that says so finds it again
        let stopped = look(None, 1001);
        assert!(!hw_settled(&built, &mut before, stopped.clone()) && hw_settled(&built, &mut before, stopped.clone()));
        // a sampler made at the moment of a skipped pass comes right the same way
        let mut before = None;
        assert!(!hw_settled(&skipped, &mut before, built.clone()) && hw_settled(&skipped, &mut before, built.clone()));

        // a look every 10 s; and at once when the service began to write after `Info` was made without it (it is
        // started as Cinder opens), or stopped writing
        assert_eq!([(0, true), (9, true), (10, true), (0, false)].map(|(secs, live)| hw_look_due(secs, live, &built)), [false, false, true, true]);
        assert_eq!([(0, false), (9, false), (10, false), (0, true)].map(|(secs, live)| hw_look_due(secs, live, &stopped)), [false, false, true, true]);
    }

    #[test]
    fn the_processors_limit_is_its_own_a_ryzens_is_assumed_and_without_a_temperature_there_is_none() {
        use crate::hw::status::Status;
        let ours = env!("CARGO_PKG_VERSION");
        let facts = |st: Option<Status>| hw_found(&service(Some("2.2.0"), Some(ours), st), 1001, false);
        let limit = |f: &HwFacts, brand: &str| { let (c, est) = hw_cpu_limit(f, brand); (c.to_bits(), est) };
        let (intel, ryzen, mobile) = ("13th Gen Intel(R) Core(TM) i7-13700K", "AMD Ryzen 7 7800X3D 8-Core Processor", "AMD Ryzen 7 7840U w/ Radeon  780M Graphics");
        let none = (f32::NAN.to_bits(), false);
        // Intel says its own (TjMax), which is no assumption; on a pass that didn't read it there is none, never a guess
        let read = facts(Some(Status { cpu_source: "Intel thermal and energy registers".into(), cpu_limit_c: Some(100.0), ..Default::default() }));
        assert_eq!(limit(&read, intel), (100f32.to_bits(), false));
        assert_eq!(limit(&facts(Some(Status { cpu_source: "Intel thermal and energy registers".into(), ..Default::default() })), intel), none);
        // a Ryzen gives none: what is typical of its kind, marked as an assumption
        let amd = facts(Some(Status { cpu_source: "AMD temperature and energy registers".into(), ..Default::default() }));
        assert_eq!((limit(&amd, ryzen), limit(&amd, mobile)), ((95f32.to_bits(), true), (100f32.to_bits(), true)));
        // without the processor's temperature (no service, or a processor it doesn't know) a limit says nothing
        assert_eq!((limit(&facts(None), ryzen), limit(&facts(None), intel)), (none, none));
        assert_eq!(limit(&facts(Some(Status { cpu_note: "An AMD family Cinder doesn't know.".into(), ..Default::default() })), ryzen), none);
    }

    #[test]
    fn a_pc_without_the_processors_reasons_says_what_its_thermal_zones_are() {
        // the service reads them: nothing about zones
        assert_eq!(zone_note(None, true), "Read from the processor's own registers by Cinder's hardware service.");
        assert_eq!(zone_note(None, false), zone_note(None, true));
        // it doesn't: a zone is the firmware's and is recorded as a zone, and why the processor's own are missing
        let why = "Needs Cinder's hardware service, which isn't set up: Settings → Hardware sensors → Set up…";
        let (zones, none) = (zone_note(Some(why), true), zone_note(Some(why), false));
        assert!(zones.contains("a thermal zone of this PC (heat control by its firmware)") && zones.contains("as the zone's, not as the processor's own throttling") && zones.ends_with(why), "{zones}");
        assert!(none.contains("this PC has none") && none.ends_with(why) && !none.contains("as the zone's"), "{none}");
        // the motherboard chip's rows go under the chip's own name
        assert_eq!(board_heading("Nuvoton NCT6798D"), "Motherboard (Nuvoton NCT6798D)");
    }

    #[test]
    fn graphics_the_processors_brand_names_are_the_processors_own() {
        // the brand names them (CPUID's own spacing included), with or without the driver's "AMD" and "(TM)"
        for (brand, gpu) in [
            ("AMD Ryzen 7 5700G with Radeon Graphics", "AMD Radeon(TM) Graphics"),
            ("AMD Ryzen 7 7840U w/ Radeon  780M Graphics", "AMD Radeon(TM) 780M"),
            ("AMD Ryzen 7 7840U w/ Radeon  780M Graphics", "AMD Radeon 780M Graphics"),
        ] {
            assert!(apu_graphics(brand, gpu), "{brand}: {gpu}");
        }
        // a card beside such a processor is a card; so are graphics the brand doesn't name, and anything not a Radeon
        for (brand, gpu) in [
            ("AMD Ryzen 7 5700G with Radeon Graphics", "AMD Radeon RX 6600"),
            ("AMD Ryzen 7 5700G with Radeon Graphics", "Radeon RX 580 Series"),
            ("AMD Ryzen 7 7800X3D 8-Core Processor", "AMD Radeon(TM) Graphics"),
            ("AMD Ryzen 7 7800X3D 8-Core Processor", "AMD Radeon RX 7900 XT"),
            ("AMD Ryzen 7 5700G with Radeon Graphics", "NVIDIA GeForce RTX 4070"),
            ("AMD Ryzen 7 5700G with Radeon Graphics", ""),
        ] {
            assert!(!apu_graphics(brand, gpu), "{brand}: {gpu}");
        }
        // so with the processor's power read, theirs isn't counted a second time; without it, it is all there is
        let total = |cpu: f32, apu: bool| power_parts(cpu, 18.0, apu).iter().map(|p| p.1).sum::<f32>();
        assert_eq!((total(35.0, true), total(f32::NAN, true), total(35.0, false)), (35.0, 18.0, 53.0));
    }

    #[test]
    fn total_power_counts_the_processor_once_it_has_a_reading() {
        let parts = |cpu, gpu, integrated| power_parts(cpu, gpu, integrated).iter().map(|(name, w)| format!("{name} {w}")).collect::<Vec<_>>();
        assert_eq!(parts(65.0, 220.0, false), ["CPU 65", "GPU 220"]);
        // without the hardware service: the graphics card alone, as before; and nothing is nothing, never 0 W
        assert_eq!(parts(f32::NAN, 220.0, false), ["GPU 220"]);
        assert_eq!(parts(65.0, f32::NAN, false), ["CPU 65"]);
        assert!(parts(f32::NAN, f32::NAN, true).is_empty());
        // integrated graphics draw from the processor's package: not a second time
        assert_eq!([parts(28.0, 9.0, true), parts(f32::NAN, 9.0, true)], [vec!["CPU 28"], vec!["GPU 9"]]);
    }

    #[test]
    fn the_average_clock_is_the_mean_of_the_cores_own_clocks() {
        let cores = |mhz: &[f32]| mhz.iter().map(|m| Core { mhz: *m, ..Default::default() }).collect::<Vec<_>>();
        // a hybrid processor: two P-cores boosting, four E-cores idling. (Windows' two totals multiplied gave another figure.)
        assert_eq!(mean_clock(&cores(&[5200.0, 5000.0, 1200.0, 1200.0, 1200.0, 1200.0])), 2500.0);
        // a parked core has no clock: left out, not counted as 0
        assert_eq!(mean_clock(&cores(&[4000.0, f32::NAN, 3000.0])), 3500.0);
        assert!(mean_clock(&cores(&[f32::NAN, f32::NAN])).is_nan() && mean_clock(&[]).is_nan());
    }

    #[test]
    fn board_temperatures_are_rows_under_the_chips_own_names() {
        use crate::hw::status::Status;
        let st = |temps: &[(&str, f32)], fans: &[Option<f32>]| Status { board_temps: temps.iter().map(|(n, c)| (n.to_string(), *c)).collect(), fans: fans.to_vec(), ..Default::default() };
        let mut kept: Vec<BoardRow> = Vec::new();
        let shown = |kept: &[BoardRow]| kept.iter().map(|(label, unit, x)| format!("{label} {x} {unit}")).collect::<Vec<_>>();
        keep_rows(&mut kept, board_rows(&st(&[("SYSTIN", 34.0), ("CPUTIN", 41.5)], &[Some(900.0), Some(0.0), None])));
        // an input at 0 RPM may be an empty header: no row until it turns. One that failed has nothing to show
        assert_eq!(shown(&kept), ["SYSTIN 34 °C", "CPUTIN 41.5 °C", "Fan 1 900 RPM"]);
        // voltages come between, by the chip's input number
        assert_eq!(shown(&board_rows(&Status { board_volts: vec![(4, 1.008)], ..st(&[("SYSTIN", 34.0)], &[Some(900.0)]) })), ["SYSTIN 34 °C", "Voltage 4 1.008 V", "Fan 1 900 RPM"]);
        // the next pass: an input missing from it reads nothing and keeps its place, a new one goes at the end, and
        // a fan that has turned shows its 0
        keep_rows(&mut kept, board_rows(&st(&[("CPUTIN", 43.0), ("AUXTIN0", 29.0)], &[Some(0.0), Some(650.0)])));
        assert_eq!(shown(&kept), ["SYSTIN NaN °C", "CPUTIN 43 °C", "Fan 1 0 RPM", "AUXTIN0 29 °C", "Fan 2 650 RPM"]);
        // the service stopped: the rows stay, without readings
        keep_rows(&mut kept, Vec::new());
        assert!(kept.len() == 5 && kept.iter().all(|r| r.2.is_nan()));
    }

    #[test]
    fn a_board_row_is_called_what_the_user_or_the_record_says_and_impossible_values_are_no_readings() {
        let found = crate::hw::boards::Found::new("ASUSTeK COMPUTER INC.", "TUF GAMING Z690-PLUS WIFI D4", ["nct6798"], "7.0");
        let row = |label: &str, unit: &'static str| Sensor { board: found.row(label, unit), ..Sensor::new("Motherboard (Nuvoton NCT6798D)", label, unit) };
        let mut names = crate::settings::Settings::default();
        let fan = row("Fan 2", "RPM");
        assert_eq!(fan.name(&names), "Fan 2");
        names.fan_names.insert("2".into(), "Pump".into());
        assert_eq!((fan.name(&names).as_str(), fan.label.as_str()), ("Pump", "Fan 2"), "what a saved overlay line finds it by stays");
        names.fan_names.insert("2".into(), "  ".into());
        assert_eq!((fan.name(&names).as_str(), row("Voltage 4", "V").name(&names).as_str(), Sensor::new("Fan", "Fan 2", "RPM").name(&names).as_str()), ("Fan 2", "+12V", "Fan 2"));
        let mut temp = row("AUXTIN4", "°C");
        temp.update(127.0);
        assert!(temp.value.is_nan() && temp.min.is_nan() && temp.max.is_nan());
        temp.update(30.0);
        temp.update(0.0);
        assert!(temp.value.is_nan() && (temp.min, temp.max) == (30.0, 30.0));
        // not the board's: a drive or a card may really be at 0 °C
        let mut other = Sensor::new("Graphics", "Edge", "°C");
        other.update(0.0);
        assert_eq!(other.value, 0.0);
    }

    #[test]
    fn a_thermal_zone_is_not_the_processors_own_word() {
        use crate::hw::status::Status;
        let zone = zone_throttle(&[1.0], &[]);
        assert_eq!(zone, (Throttle { can: why::THERMAL | why::CURRENT, now: why::THERMAL }, Some((Level::Info, ZONE_LIMIT))));
        // nothing reads the processor's own reasons: the zone is what there is, named a zone
        let mut s = Sample::default();
        file_zone(&mut s, zone, false);
        assert_eq!((s.cpu_thr, s.cpu_limit.map(|l| l.1), s.zone_thr, s.cpu_hot), (zone.0, Some(ZONE_LIMIT), zone.0, false));
        assert_eq!(s.cpu_held(), (zone.0, Some((Level::Info, ZONE_LIMIT))));
        // the hardware service reads them: a zone shedding heat while the processor says it is only held by its
        // power limit is not the processor limited by heat
        let st = Status { at: unix_now(), cpu_why_can: why::THERMAL | why::POWER | why::CURRENT, cpu_why: why::POWER, core_mv: vec![1210, 0], ..Default::default() };
        let mut s = Sample { cores: vec![Core { mv: f32::NAN, ..Default::default() }; 2], ..Default::default() };
        file_zone(&mut s, zone, st.cpu_why_can != 0);
        merge_helper(&mut s, serde_json::to_value(&st).ok().as_ref());
        assert_eq!((s.cpu_thr, s.cpu_limit, s.zone_thr, s.cpu_hot), (Throttle { can: st.cpu_why_can, now: why::POWER }, None, zone.0, false));
        // the processor says what holds it back: that is what is recorded
        assert_eq!(s.cpu_held(), (s.cpu_thr, None));
        // it says nothing does while the zone limits: the zone is recorded, as the zone's, and not lost
        s.cpu_thr.now = 0;
        assert_eq!(s.cpu_held(), (zone.0, Some((Level::Info, ZONE_LIMIT))));
        // and with no zone limiting, "nothing right now" is the processor's own word
        s.zone_thr = Throttle::default();
        assert_eq!(s.cpu_held(), (Throttle { can: st.cpu_why_can, now: 0 }, None));
        assert!(s.cores[0].mv == 1210.0 && s.cores[1].mv.is_nan(), "a core that didn't answer (0) has no voltage");
        // and with no zone limiting, the processor's own heat limit is the processor's
        let mut s = Sample::default();
        file_zone(&mut s, zone_throttle(&[0.0], &[]), true);
        merge_helper(&mut s, serde_json::to_value(Status { cpu_why: why::THERMAL, ..st.clone() }).ok().as_ref());
        assert_eq!((s.cpu_thr.now, s.cpu_limit, s.zone_thr, s.cpu_hot), (why::THERMAL, None, Throttle::default(), true));
        // a service that reads this processor but not its reasons (AMD) leaves the zone where it was
        let mut s = Sample::default();
        file_zone(&mut s, zone, false);
        merge_helper(&mut s, serde_json::to_value(Status { cpu_why_can: 0, cpu_why: 0, ..st }).ok().as_ref());
        assert_eq!((s.cpu_thr, s.cpu_limit.map(|l| l.1)), (zone.0, Some(ZONE_LIMIT)));
    }

    #[test]
    fn a_metric_is_seen_once_it_has_read() {
        let mut g = Shared::default();
        let push = |g: &mut Shared, t: f64, temp: f32| {
            let mut s = Sample { t, ..Default::default() };
            s.v[m::CPU_TEMP] = temp;
            g.push(s);
        };
        push(&mut g, 0.0, f32::NAN);
        assert!(g.seen.iter().all(|seen| !seen), "never had a reading: `Info::gap` says why");
        push(&mut g, 1.0, 55.0);
        push(&mut g, 2.0, f32::NAN);
        assert!(g.seen[m::CPU_TEMP] && g.now.v[m::CPU_TEMP].is_nan(), "no reading this pass, but there was one");
        g.reset_stats();
        assert!(g.seen[m::CPU_TEMP] && g.stats[m::CPU_TEMP].n == 0, "clearing the statistics doesn't forget it");
        assert_eq!(g.seen.iter().filter(|seen| **seen).count(), 1);
        // a reading that isn't listed as missing is available; one that is says which kind of missing
        let info = Info { gaps: vec![(Reading::CpuPower, Gap::Restricted("why".into()))], ..Default::default() };
        assert_eq!((info.gap(Reading::CpuTemp), info.gap(Reading::CpuPower).words()), (&Gap::None, Some(("Needs more rights", "why"))));
    }

    #[test]
    fn a_ryzens_limit_is_an_assumption() {
        // a limit the driver reports is the processor's own; a Ryzen's is only what's typical of its kind, and marked so
        assert_eq!(cpu_limit_of(100.0, false, "Intel Core i7-12700K"), (100.0, false));
        assert_eq!(cpu_limit_of(105.0, true, "AMD Ryzen 7 5800H with Radeon Graphics"), (105.0, false));
        assert_eq!(cpu_limit_of(f32::NAN, true, "AMD Ryzen 7 5800X 8-Core Processor"), (95.0, true));
        assert_eq!(cpu_limit_of(0.0, true, "AMD Ryzen 7 PRO 7840U w/ Radeon 780M Graphics"), (100.0, true));
        let unknown = cpu_limit_of(f32::NAN, false, "CPU");
        assert!(unknown.0.is_nan() && !unknown.1, "no limit known is not an assumed one");
    }

    #[test]
    fn laptop_ryzens() {
        for m in ["AMD Ryzen 7 5800H with Radeon Graphics", "AMD Ryzen 7 PRO 7840U w/ Radeon 780M Graphics", "AMD Ryzen 9 7945HX", "AMD Ryzen AI 9 HX 370 w/ Radeon 890M", "AMD Custom APU 0405", "AMD Ryzen Z1 Extreme"] {
            assert!(mobile_ryzen(m), "{m}");
        }
        for m in ["AMD Ryzen 9 7950X3D 16-Core Processor", "AMD Ryzen 5 5600G with Radeon Graphics", "AMD Ryzen 7 5800X 8-Core Processor", "AMD Ryzen 5 3600 6-Core Processor"] {
            assert!(!mobile_ryzen(m), "{m}");
        }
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

    /// Another graphics card was picked: its controls come with it, not some passes later. Reads only.
    #[test]
    fn hardware_found_again_comes_with_its_tuning_controls() {
        let dir = tune::TestDir::new("found-again");
        let (shared, ctl) = (Mutex::new(Shared::default()), Control::new(1000, None, true));
        let mut feeder = Feeder::new(&shared, &ctl);
        // (a pass the controls aren't due on anyway; the saved tune is read along with them)
        (feeder.cfg_path, feeder.tick) = (dir.join("tune.json"), 1);
        fs::write(&feeder.cfg_path, r#"{"cpu_turbo": false}"#).unwrap();
        let mut read = |again: bool| {
            ctl.rediscover.store(again, Relaxed);
            feeder.tick(&shared, &ctl);
            shared.lock().unwrap().tune_saved.as_ref().unwrap().contains_key("cpu_turbo")
        };
        assert_eq!([read(false), read(true)], [false, true]);
    }

    /// A drive plugged in or pulled out has `tick` find the hardware again, with a new `sys::Sampler`: the samples
    /// go on from the same clock. Run by hand on real hardware. Reads only.
    #[test]
    #[ignore = "finds the hardware of the PC it runs on"]
    fn finding_the_hardware_again_keeps_this_pcs_clock() {
        let (shared, ctl) = (Mutex::new(Shared::default()), Control::new(1000, None, true));
        let mut feeder = Feeder::new(&shared, &ctl);
        let began = Instant::now();
        let mut times = Vec::new();
        for pass in 0..6 {
            std::thread::sleep(Duration::from_millis(200));
            // the fourth pass is the one after a drive was plugged in
            if pass == 3 {
                ctl.rediscover.store(true, Relaxed);
            }
            feeder.tick(&shared, &ctl);
            times.push(shared.lock().unwrap().now.t);
        }
        let took = began.elapsed().as_secs_f64();
        println!("sample times {times:?} over {took:.2} s");
        assert!(times.windows(2).all(|w| w[1] > w[0] + 0.15), "the clock went back or stood still: {times:?}");
        assert!((times[5] - times[0] - (took - 0.2)).abs() < 0.5, "{times:?} over {took} s");
        let g = shared.lock().unwrap();
        assert!(g.hist.len() == 6 && g.hist.iter().zip(g.hist.iter().skip(1)).all(|(a, b)| a.t < b.t), "the graphs' frames are in order");
    }

    #[test]
    fn a_sampler_made_mid_run_carries_the_clock_on() {
        // what the samplers stamp `Sample::t` with. The first sampler takes a sample a second for two hours; then a
        // drive is plugged in and a new sampler takes them. (Each used to count from its own start: the second began
        // again at 0, two hours behind the frames and the journal.)
        let base = Instant::now();
        let at = |secs: u64| clock(base + Duration::from_secs(secs));
        let first = at(0);
        assert_eq!(((at(7199) - first).round(), (at(7200) - first).round(), (at(7201) - first).round()), (7199.0, 7200.0, 7201.0));
        // through `Shared`, with a game running whose session is journalled every 60 s
        let dir = std::env::temp_dir().join(format!("cinder-test-{}-clock", std::process::id()));
        let mut g = Shared::default();
        crate::sessions::demo(&mut g);
        let mut sessions = crate::sessions::Recorder::load_from(dir.join("list.json"), dir.join("open.json"), dir.join("sessions"));
        sessions.open = std::mem::take(&mut g.sessions.open);
        g.sessions = sessions;
        let mut journal = Vec::new();
        for secs in 0..7500 {
            g.push(Sample { t: at(secs), ..Default::default() });
            if g.sessions.due().is_some() {
                journal.push(secs);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        // the graphs' hour is in order and an hour long, and the journal kept its minute past the 7,200th second
        assert!(g.hist.iter().zip(g.hist.iter().skip(1)).all(|(a, b)| a.t < b.t) && (3600..=3602).contains(&g.hist.len()), "{}", g.hist.len());
        assert!(journal.len() >= 122 && journal.windows(2).all(|w| (60..=61).contains(&(w[1] - w[0]))) && journal.last().is_some_and(|t| *t >= 7438), "{journal:?}");
    }

    #[test]
    fn a_hidden_window_reads_the_board_once_a_minute() {
        let passes = |read: &dyn Fn(u64) -> bool| (0..120).filter(|t| read(*t)).collect::<Vec<_>>();
        assert_eq!(passes(&|t| reads_fans(t, false, false, false)), [0, 60]);
        assert_eq!(passes(&|t| reads_fans(t, false, true, false)), [0, 60], "the Tuning page, but hidden");
        assert_eq!(passes(&|t| reads_sensors(t, false)), [0, 60], "in the same pass: the chip is asked once for both");
        assert_eq!(passes(&|t| reads_fans(t, false, false, true)).len(), 12, "a recording or a stress test keeps them");
        assert_eq!([true, false].map(|tuning| passes(&|t| reads_fans(t, true, tuning, false)).len()), [120, 24], "each pass only where a fan is set");
        assert!(passes(&|t| reads_sensors(t, true)) == [0, 30, 60, 90] && [0, 30, 60, 90].iter().all(|t| reads_fans(*t, true, false, false)));
    }

    #[test]
    fn time_asleep_counts_on_the_samples_clock() {
        let s = Duration::from_secs;
        // 70 s awake, the last sample taken 1 s ago, with an hour's sleep in between; then without one, and on Windows
        assert_eq!([(s(69), s(3670), s(70)), (s(69), s(70), s(70)), (s(69), s(0), s(70))].map(|(awake, up, ran)| run_time(awake, up, ran)), [3669.0, 69.0, 69.0]);
        #[cfg(target_os = "linux")]
        assert!(since_boot() > Duration::ZERO, "the clock that goes on in sleep can be read here");
        // after half an hour's sleep the readings from before it are that old, and the graphs break between the two
        let mut g = Shared::default();
        for t in [0.0, 5.0, 10.0, 1810.0, 1811.0] {
            g.push(Sample { t, v: [50.0; m::N], ..Default::default() });
        }
        assert_eq!(g.hist.iter().map(|f| (f.t, f.v[m::CPU_TEMP].is_finite())).collect::<Vec<_>>(), [(0.0, true), (5.0, true), (10.0, true), (910.0, false), (1810.0, true), (1811.0, true)]);
        assert_eq!(g.stats[m::CPU_TEMP].n, 5, "the break is no reading");
        // and after a night's they are out of the graphs' hour
        g.push(Sample { t: 40_000.0, ..Default::default() });
        assert_eq!(g.hist.iter().map(|f| f.t).collect::<Vec<_>>(), [40_000.0]);
    }

    #[test]
    fn sensor_tracks_range() {
        let mut s = Sensor::new("GPU", "Edge", "°C");
        for x in [50.0, f32::NAN, 70.0, 40.0] {
            s.update(x);
        }
        assert_eq!((s.value, s.min, s.max), (40.0, 40.0, 70.0));
        // the hardware is found again (a drive was plugged in): the sensor that is still there keeps its range, a new
        // one starts, and two that can't be told apart start over without each other's figures
        let seen = |chip: &str, label: &str, range: [f32; 2]| Sensor { value: range[0], min: range[0], max: range[1], ..Sensor::new(chip, label, "°C") };
        let was = [s, seen("Example SSD 1TB", "Composite", [35.0, 61.0]), seen("Example SSD 1TB", "Composite", [30.0, 44.0]), seen("Board", "Chipset", [41.0, 58.0])];
        let mut found = [Sensor::new("Board", "Chipset", "°C"), Sensor::new("GPU", "Edge", "°C"), Sensor::new("Example USB drive", "Composite", "°C"), Sensor::new("Example SSD 1TB", "Composite", "°C"), Sensor::new("GPU", "Edge", "RPM")];
        keep_ranges(&mut found, &was, true);
        assert_eq!(found.iter().map(|s| (s.value, s.min, s.max)).filter(|r| r.0.is_finite()).collect::<Vec<_>>(), [(41.0, 41.0, 58.0), (40.0, 40.0, 70.0)]);
        assert!(found[2..].iter().all(|s| s.value.is_nan() && s.min.is_nan() && s.max.is_nan()));
        // another graphics card of the same make is picked: its driver's readings are named alike and have no file. One
        // that has a file is the same sensor, whichever card is shown
        let edge = |path: &str| Sensor { path: path.into(), ..seen("Graphics (nvidia)", "Core", [60.0, 83.0]) };
        let was = [edge(""), edge("/sys/class/hwmon/hwmon3/temp1_input"), seen("Processor", "Usage", [2.0, 97.0])];
        for (same_card, kept) in [(true, [83.0, 83.0, 97.0]), (false, [f32::NAN, 83.0, 97.0])] {
            let mut found = was.clone();
            found.iter_mut().for_each(|s| (s.value, s.min, s.max) = (f32::NAN, f32::NAN, f32::NAN));
            keep_ranges(&mut found, &was, same_card);
            assert_eq!(found.map(|s| s.max.to_bits()), kept.map(f32::to_bits), "{same_card}");
        }
    }

    #[test]
    fn another_card_picked_starts_its_own_figures() {
        let card = |key: &str| Info { gpu_key: key.into(), ..Default::default() };
        let gpu = [m::TOTAL_W, m::GPU_W, m::GPU_EDGE, m::GPU_HOT, m::GPU_MEMT, m::GPU_USE, m::GPU_SCLK, m::GPU_MCLK, m::GPU_FAN, m::GPU_FAN_PCT, m::VRAM, m::GPU_MV, m::GPU_MEM_BUSY];
        let gone = |g: &Shared| (0..m::N).filter(|i| g.stats[*i].max.is_nan() && g.stats[*i].avg().is_nan() && g.hist.iter().all(|f| f.v[*i].is_nan())).collect::<Vec<_>>();
        let mut g = Shared::default();
        g.set_info(card("a"));
        g.push(Sample { t: 1.0, v: [90.0; m::N], ..Default::default() });
        // the hardware found again (a drive was plugged in): everything stays
        g.set_info(card("a"));
        assert!(gone(&g).is_empty());
        // another card: the old one's peaks, averages and lines go, and nothing else
        g.set_info(card("b"));
        let mut want = gpu.to_vec();
        want.sort_unstable();
        assert_eq!((gone(&g), g.info.gpu_key.as_str()), (want, "b"));
        assert_eq!((g.stats[m::CPU_TEMP].max, g.hist[0].v[m::CPU_TEMP]), (90.0, 90.0));
        assert!(!g.seen[m::GPU_EDGE] && g.seen[m::CPU_TEMP], "the new card hasn't read anything yet; the processor has");
    }

    #[test]
    fn a_recordings_row_is_written_after_the_lock_not_under_it() {
        let dir = crate::settings::home().join(format!("rec-{}", std::process::id()));
        let mut data = Shared { rec: Some(Recorder::start(&dir).unwrap()), ..Default::default() };
        let path = data.rec.as_ref().unwrap().path.clone();
        let lines = || fs::read_to_string(&path).unwrap().lines().count();
        // pushing a sample (under the lock) makes the row and writes nothing
        data.push(Sample::default());
        let row = data.rec_row.take().expect("a row to write");
        assert_eq!((lines(), data.rec.as_ref().unwrap().rows), (0, 1), "nothing is in the file yet (the heading goes with the first row)");
        row.save().unwrap();
        assert_eq!(lines(), 2);
        // a row left over when the user stops the recording still reaches the file, and isn't taken for a new one's
        data.push(Sample::default());
        let (row, old) = (data.rec_row.take().unwrap(), data.rec.take().unwrap());
        assert!(row.of(&old));
        drop(old);
        row.save().unwrap();
        assert_eq!(lines(), 3);
        std::thread::sleep(Duration::from_millis(1100)); // (recordings are named by the second)
        assert!(!row.of(&Recorder::start(&dir).unwrap()));
        // with no recording there is no row
        data.push(Sample::default());
        assert!(data.rec_row.is_none());
        // a row that can't be written (here its file is open for reading only) ends its recording, which says why
        let stuck = |path: &Path| Recorder { path: path.into(), started: Instant::now(), rows: 0, file: Arc::new(Mutex::new(std::io::BufWriter::new(fs::File::open(path).unwrap()))) };
        data.rec = Some(stuck(&path));
        data.push(Sample::default());
        let failed = data.rec_row.take().unwrap();
        let e = failed.save().unwrap_err();
        data.row_failed(&failed, &e);
        assert!(data.rec.is_none() && data.rec_error.as_deref().is_some_and(|m| m.starts_with("Recording stopped: ") && m.len() > 20), "{:?}", data.rec_error);
        // but not another one, started since
        (data.rec, data.rec_error) = (Some(stuck(&path)), None);
        data.row_failed(&failed, &e);
        assert!(data.rec.is_some() && data.rec_error.is_none());
        (data.rec, _) = (None, failed);
        drop(row); // (it holds the file open, which on Windows would keep the folder)
        let _ = fs::remove_dir_all(&dir);
    }
}
