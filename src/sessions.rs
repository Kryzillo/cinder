//! Game sessions: which library game is running (a process pass of its own every 5 s), and how the PC ran while it
//! did: temperatures, load, clocks, throttling, and on Windows frame times once the frame counter is allowed. An
//! open session is journalled to `settings::sessions_open_path`; finished ones are summaries in
//! `settings::sessions_path` and one small trace file each under `settings::sessions_dir`. Only while
//! `Control::games_record` is on, and only while Cinder runs. (On Linux the process pass alone goes on with it off:
//! it is where the thermal history learns which game a throttling event happened in.)
//!
//! How it is driven, from `Feeder::tick` on the sampler's thread, every sample:
//!   1. `Detector::tick(ctl)` before the lock: the process pass when one is due (matched against `ctl.lib`), frame
//!      times on Windows, and `activity::set_game`;
//!   2. under the lock the window draws under, so arithmetic only: `Recorder::pass(pass, labels, tune_ids)`, `Recorder::feed`
//!      (in `Shared::push`), then `Recorder::due()`;
//!   3. after the lock is released: `write(due)`, which hands the files to a writer thread and returns at once.

use crate::games::Library;
use crate::sampler::{Control, GAP_S, Info, Sample, m, why};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Seconds between process passes.
const SCAN_S: f64 = 5.0;
/// A game has to be seen this long before its session opens, and gone this long before it ends: a launcher's
/// splash, a restart or a crash reporter's flicker is neither.
pub const DEBOUNCE_S: f64 = 15.0;
/// How often an open session is written down, so a crash or a power cut loses a minute at most.
const JOURNAL_S: f64 = 60.0;
/// Samples kept back for a game that is seen but has no session yet go back this far: the 15 s, and two passes.
const EARLY_S: f64 = DEBOUNCE_S + 2.0 * SCAN_S;
/// Points kept of each reading over a session: when full, pairs are merged and each point covers twice as long.
pub const TRACE_POINTS: usize = 240;
/// Sessions kept; the oldest go first.
pub const KEEP: usize = 500;
/// Larger than anything Cinder writes: such a file isn't read into memory.
const MAX_FILE: u64 = 16 << 20;
/// More cores than any PC has: a hand-edited file's list is cut here.
const MAX_CORES: usize = 1024;
/// How long the pass keeps running for the window's list of programs after the window last asked.
const LOOK_S: u64 = 10;

/// The readings a session keeps: the name each goes by in the files, and where a sample has it.
const METRICS: [(&str, usize); 16] = [
    ("gpu_use", m::GPU_USE),
    ("gpu_clock", m::GPU_SCLK),
    ("gpu_mem_clock", m::GPU_MCLK),
    ("gpu_temp", m::GPU_EDGE),
    ("gpu_hot", m::GPU_HOT),
    ("gpu_mem_temp", m::GPU_MEMT),
    ("gpu_w", m::GPU_W),
    ("gpu_fan", m::GPU_FAN),
    ("gpu_fan_pct", m::GPU_FAN_PCT),
    ("vram", m::VRAM),
    ("cpu_use", m::CPU_USE),
    ("cpu_clock", m::CPU_MHZ),
    ("cpu_temp", m::CPU_TEMP),
    ("cpu_hot", m::CPU_HOT),
    ("cpu_w", m::CPU_W),
    ("ram", m::RAM),
];
/// How many of `METRICS` are the graphics card's: the first ones.
const GPU_METRICS: usize = 10;
/// The busiest core's usage: what the cores are kept as, not a trace for each.
pub const CORE: &str = "core_use";
/// Frames a second over each sample.
pub const FPS: &str = "fps";

/// Under load, for the comparison between sessions (degrade.rs): from how much use on a part counts as loaded (%). The
/// processor by its busiest core or as a whole, since a game rarely fills every core.
const LOADED: [f32; 3] = [70.0, 50.0, 70.0];
/// The case fans' names in `Session::loaded`, by header.
pub const FANS: [&str; m::N - m::FAN1] = ["fan1", "fan2", "fan3", "fan4", "fan5", "fan6", "fan7", "fan8"];
/// The share of the loaded time (%) each part was held back by heat and by its power limit, where it says so itself.
pub const HEAT: [&str; 2] = ["cpu_heat", "gpu_heat"];
pub const POWER: [&str; 2] = ["cpu_power", "gpu_power"];

/// Every name a reading is filed under: `METRICS`' in order, then `CORE` and `FPS`.
fn keys() -> impl Iterator<Item = &'static str> {
    METRICS.iter().map(|(k, _)| *k).chain([CORE, FPS])
}

// ---------------------------------------------------------------- what is kept

/// Lowest, average and highest of one reading over a session. One that was never reported has no `Stat` at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stat {
    pub min: f32,
    pub avg: f32,
    pub max: f32,
    pub n: u32,
}

impl Stat {
    fn add(&mut self, v: f32) {
        (self.min, self.max) = if self.n == 0 { (v, v) } else { (self.min.min(v), self.max.max(v)) };
        self.n += 1;
        self.avg += (v - self.avg) / self.n as f32;
    }
}

/// Buckets of the frame-time histogram: 80 to each tenfold from 0.5 ms (2000 FPS) to 500 ms (2 FPS), so each is 2.9%
/// wide. Shorter and longer frames go in the first and the last.
pub const BUCKETS: usize = 240;
const BUCKET_FROM_MS: f32 = 0.5;

fn bucket(ms: f32) -> usize {
    ((ms / BUCKET_FROM_MS).log10() * 80.0).floor().clamp(0.0, (BUCKETS - 1) as f32) as usize
}

/// The middle of a bucket, in ms: what a percentile that lands in it is given as (within 1.5% of the real one).
fn bucket_ms(i: usize) -> f32 {
    BUCKET_FROM_MS * 10f32.powf((i as f32 + 0.5) / 80.0)
}

/// A session's frame times: how many frames, how long they took together, and how many fell in each bucket.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hist {
    pub n: u64,
    pub sum_ms: f64,
    pub b: Vec<u32>,
}

impl Hist {
    pub fn add(&mut self, ms: f32) {
        if self.b.len() != BUCKETS {
            self.b.resize(BUCKETS, 0);
        }
        let b = &mut self.b[bucket(ms)];
        *b = b.saturating_add(1);
        self.n += 1;
        self.sum_ms += ms as f64;
    }

    /// The frame time that `share` of the frames were at or under (0.99: the 99th percentile); `None` without frames.
    pub fn percentile(&self, share: f64) -> Option<f32> {
        let total: u64 = self.b.iter().map(|c| *c as u64).sum();
        let want = ((share * total as f64).ceil() as u64).clamp(1, total.max(1));
        let mut seen = 0;
        self.b.iter().position(|c| {
            seen += *c as u64;
            total > 0 && seen >= want
        })
        .map(bucket_ms)
    }

    /// The figures the pages show; `None` when no frame was counted, which is never shown as 0 FPS.
    pub fn stats(&self) -> Option<FpsStats> {
        if self.n == 0 || self.sum_ms <= 0.0 {
            return None;
        }
        let ms = |share| self.percentile(share).unwrap_or(f32::NAN);
        // the rate the slowest 1% (0.1%) of frames ran at or under: only with enough frames for that share to be
        // more than one or two of them
        let low = |share, enough| (self.n >= enough).then(|| 1000.0 / ms(share));
        Some(FpsStats { frames: self.n, avg: (self.n as f64 * 1000.0 / self.sum_ms) as f32, low1: low(0.99, 200), low01: low(0.999, 2000), p50_ms: ms(0.5), p95_ms: ms(0.95), p99_ms: ms(0.99), p999_ms: ms(0.999) })
    }
}

/// Frame-rate figures of a session. The average is exact (frames over the time they took); the lows and the
/// percentiles come from the histogram, so they are within 1.5%.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FpsStats {
    pub frames: u64,
    pub avg: f32,
    /// "1% low": 99 in 100 frames were at least this fast. `None` under 200 frames.
    pub low1: Option<f32>,
    /// "0.1% low": 999 in 1000 frames were at least this fast. `None` under 2000 frames.
    pub low01: Option<f32>,
    pub p50_ms: f32,
    pub p95_ms: f32,
    pub p99_ms: f32,
    pub p999_ms: f32,
}

/// Whether frames could be counted during a session: why there are none, when there are none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum FpsWhy {
    /// An older file, or one edited by hand, doesn't say.
    #[default]
    Unknown,
    /// Linux: frame rates weren't set up. (Named for sessions from before Beta 0.21.3, which had no way to.)
    Linux,
    /// Settings → Frame rates in game sessions was off.
    Off,
    /// The counter hadn't been started yet.
    Waiting,
    /// Windows doesn't let this account count frames (the "Allow FPS" step wasn't done).
    Denied,
    /// The counter didn't start: Windows' error code.
    Failed(u32),
    /// The counter ran.
    Ran,
}

/// The frame counter's state as a session files it. `state` and `tried` are `fps::STATE` and `fps::TRIED`.
pub fn fps_why(wanted: bool, state: u32, tried: u32) -> FpsWhy {
    match if state != 0 { state } else { tried } {
        _ if !wanted => FpsWhy::Off,
        crate::fps::NOT_SET_UP => FpsWhy::Linux,
        0 => FpsWhy::Waiting,
        crate::fps::RUNNING => FpsWhy::Ran,
        crate::fps::DENIED => FpsWhy::Denied,
        code => FpsWhy::Failed(code),
    }
}

/// How long a part was held back during a session, counted from the samples the way a stress test counts it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    /// The reasons (`sampler::why` bits) this PC could report for the part; 0 = it reports none, so nothing can be
    /// said either way.
    pub can: u8,
    /// The reasons that were in force at some point.
    pub why: u8,
    /// Seconds held back; `None` when it can't be told, which is not "none".
    pub secs: Option<f32>,
    /// Seconds with readings that say so either way: not the whole session when another graphics card was shown for a
    /// part of it. 0 in sessions saved before this was counted.
    pub of: f32,
}

/// The hardware and software a session ran on, to tell what changed between two.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hw {
    pub cpu: String,
    pub gpu: String,
    pub driver: String,
    pub vbios: String,
    pub board: String,
    pub bios: String,
    pub os: String,
    pub kernel: String,
}

/// One session's summary: everything the lists and the comparison need. Its graphs are in its `Detail`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Names the session and its trace file; unique among the sessions kept.
    pub id: u64,
    /// The library entry's id, and its name and program file as they were then.
    pub game: String,
    pub name: String,
    pub exe: String,
    /// Unix time the game was first and last seen running.
    pub start: u64,
    pub end: u64,
    /// Local time at `start`: [year, month, day, hour, minute, second].
    pub when: [u32; 6],
    /// Cinder stopped (or crashed, or the PC lost power) while the game ran: the record ends where it was last
    /// written down, not where the game ended.
    pub cut_short: bool,
    pub samples: u32,
    /// By the reading's name (`METRICS`, `CORE`, `FPS`); a reading this PC didn't report is absent.
    pub stats: BTreeMap<String, Stat>,
    /// Each core's average usage, in the system's order; `None` for one that reported nothing, and empty where the
    /// PC reports no per-core usage.
    pub cores: Vec<Option<f32>>,
    pub fps: Option<FpsStats>,
    pub fps_why: FpsWhy,
    /// Processor, graphics card.
    pub held: [Held; 2],
    /// Seconds of thermal throttling the processor itself counted (Linux), when it counts.
    pub thermal_s: Option<f32>,
    /// The drive the game is on (its model), and what was read from and written to that drive while the game ran,
    /// by any program; `None` where the system has no counters.
    pub drive: String,
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
    pub hw: Hw,
    /// The processor profile's and the graphics tune's names when the session opened.
    pub labels: [String; 2],
    /// What those names stood for (`Shared::tune_ids`); 0 = not known, as in a session of an older Cinder.
    pub tune_ids: [u64; 2],
    /// The tune was changed while the game ran.
    pub retuned: bool,
    /// The screens' modes when the session opened ("3840×2160 @ 144 Hz"); empty when not known.
    pub display: String,
    /// Averages of the time each part was loaded only (`LOADED`), so menus and loading screens don't move them: by the
    /// reading's name, and `FANS`, `HEAT` and `POWER`. The graphics card's readings and the frame rate count while the
    /// card is loaded, the others while the processor is. Empty in sessions of a Cinder before 0.21.0.
    pub loaded: BTreeMap<String, f32>,
    /// Seconds the processor and the graphics card were loaded.
    pub loaded_s: [f32; 2],
    /// The game's drive while the game ran: its kind (`Disk::kind`), and for reads and writes the operations and the
    /// average time one took (ms), where the system times them.
    pub drive_kind: String,
    pub disk_ops: [u64; 2],
    pub disk_ms: [Option<f32>; 2],
    /// The share of the session the PC ran from its battery (0 to 1); `None` where nothing says (a desktop).
    pub battery: Option<f32>,
    /// The user said the game's own settings changed after this session: later ones aren't compared with it or with
    /// earlier ones.
    pub new_settings_after: bool,
}

impl Session {
    pub fn secs(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    pub fn stat(&self, key: &str) -> Option<Stat> {
        self.stats.get(key).copied()
    }
}

/// One session's graphs and frame-time histogram: its own small file under `settings::sessions_dir`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detail {
    pub id: u64,
    /// Samples each point covers.
    pub step: u32,
    /// By the reading's name; a point is `None` where nothing was reported during it.
    pub traces: BTreeMap<String, Vec<Option<f32>>>,
    pub frames: Hist,
}

/// A session in progress.
#[derive(Clone)]
pub struct Live {
    pub s: Session,
    /// Its graphs so far, and its frame times. A reading that dropped out has a shorter row: `graphs` evens them.
    pub detail: Detail,
    /// The graphics card the session is of (`Info::gpu_key`): the first one it met.
    gpu_key: String,
    /// Points finished so far (every row is this long once padded).
    points: usize,
    /// Sum and count of each reading over the point being filled, in `keys()` order.
    acc: Vec<(f32, u32)>,
    in_step: u32,
    /// Samples behind each of `s.cores`' averages.
    core_n: Vec<u32>,
    /// What `Session::loaded`, `disk_ops` with `disk_ms` (operations, and ms they took in all) and `battery` are made of.
    loaded: BTreeMap<&'static str, Stat>,
    disk_acc: [(f64, f64); 2],
    battery: Stat,
    last_t: Option<f64>,
    thermal_ms0: Option<u64>,
    /// The drive the game is on: `Disk::name` from the detector, then its key once found in `Info::disks`.
    drive: Option<String>,
    drive_key: Option<String>,
    disk_last: [Option<u64>; 2],
    /// Frames since the last sample, and how long they took.
    frames_new: (u32, f32),
    /// Seconds of frames in the point being filled, and seconds between the last two samples.
    drawn: f32,
    dt: f32,
    /// Still to be taken in: the samples kept back since the game was first seen, at this unix time.
    early: Option<u64>,
    /// A pass has seen the game since the last sample.
    seen: bool,
    /// The last pass didn't see the game: it has ended, or is about to be seen again within the 15 s.
    gone: bool,
    /// The session as it stood with the sample of the pass that last saw the game: what it closes as. Whatever
    /// was sampled after that (15 s and more of a game that had ended) isn't the game's.
    sure: Option<Box<Live>>,
}

impl Live {
    fn new(p: &Playing, labels: &[String; 2], tune_ids: [u64; 2], id: u64) -> Self {
        let s = Session { id, game: p.id.clone(), name: p.name.clone(), exe: p.exe.clone(), start: p.start, end: p.seen.max(p.start), when: p.when, labels: labels.clone(), tune_ids, ..Default::default() };
        Live { s, detail: Detail { id, step: 1, ..Default::default() }, gpu_key: String::new(), points: 0, acc: vec![(0.0, 0); keys().count()], in_step: 0, core_n: Vec::new(), loaded: BTreeMap::new(), disk_acc: Default::default(), battery: Stat::default(), last_t: None, thermal_ms0: None, drive: None, drive_key: None, disk_last: [None; 2], frames_new: (0, 0.0), drawn: 0.0, dt: 0.0, early: Some(p.start), seen: true, gone: false, sure: None }
    }

    fn frames(&mut self, ms: &[f32]) {
        for ms in ms {
            self.detail.frames.add(*ms);
        }
        self.frames_new = (self.frames_new.0 + ms.len() as u32, self.frames_new.1 + ms.iter().sum::<f32>());
    }

    /// One sample: arithmetic only (the caller holds the lock the window draws under).
    fn feed(&mut self, s: &Sample, info: &Info) {
        // as the stress test does: a gap between samples (the PC slept) isn't time anything was held back
        let dt = self.last_t.map_or(0.0, |t| (s.t - t).clamp(0.0, 10.0)) as f32;
        self.last_t = Some(s.t);
        if self.s.samples == 0 || (self.gpu_key.is_empty() && !info.gpu_key.is_empty()) {
            self.gpu_key.clone_from(&info.gpu_key);
            self.s.hw = Hw { cpu: info.cpu_name.clone(), gpu: info.gpu_name.clone(), driver: info.gpu_driver.clone(), vbios: info.vbios.clone(), board: info.board.clone(), bios: info.bios.clone(), os: info.os.clone(), kernel: info.kernel.clone() };
        }
        // while Settings shows another card its readings are left out, as the averages of two cards are neither's:
        // the session's own card has a gap there, and goes on when it is shown again
        let other = self.gpu_key != info.gpu_key;
        self.s.samples += 1;
        let (frames, took) = std::mem::take(&mut self.frames_new);
        self.drawn += took / 1000.0;
        self.dt = dt;
        let fps = if frames > 0 && took > 0.0 { frames as f32 * 1000.0 / took } else { f32::NAN };
        let busiest = s.cores.iter().map(|c| c.usage).filter(|u| u.is_finite()).fold(f32::NAN, f32::max);
        let values = METRICS.iter().enumerate().map(|(n, (_, i))| if other && n < GPU_METRICS { f32::NAN } else { s.v[*i] }).chain([busiest, fps]);
        let on = [busiest >= LOADED[0] || s.v[m::CPU_USE] >= LOADED[1], !other && s.v[m::GPU_USE] >= LOADED[2]];
        for (secs, on) in self.s.loaded_s.iter_mut().zip(on) {
            *secs += if on { dt } else { 0.0 };
        }
        for (i, (key, v)) in keys().zip(values).enumerate() {
            if !v.is_finite() {
                continue;
            }
            if on[(i < GPU_METRICS || key == FPS) as usize] {
                self.loaded.entry(key).or_default().add(v);
            }
            match self.s.stats.get_mut(key) {
                Some(stat) => stat.add(v),
                None => self.s.stats.entry(key.to_string()).or_default().add(v),
            }
            self.acc[i] = (self.acc[i].0 + v, self.acc[i].1 + 1);
        }
        if self.core_n.len() < s.cores.len() {
            self.core_n.resize(s.cores.len(), 0);
            self.s.cores.resize(s.cores.len(), None);
        }
        for ((avg, n), core) in self.s.cores.iter_mut().zip(&mut self.core_n).zip(&s.cores).filter(|(_, c)| c.usage.is_finite()) {
            *n += 1;
            let avg = avg.get_or_insert(core.usage);
            *avg += (core.usage - *avg) / *n as f32;
        }
        for (key, rpm) in FANS.iter().zip(&s.v[m::FAN1..]).filter(|(_, rpm)| on[0] && rpm.is_finite()) {
            self.loaded.entry(key).or_default().add(*rpm);
        }
        // the processor's own word only: a thermal zone of the PC says nothing while it limits nothing, so there is no share of it
        for (part, thr) in [if s.cpu_limit.is_none() { s.cpu_thr } else { Default::default() }, s.gpu_thr].into_iter().enumerate().filter(|(part, _)| on[*part]) {
            for (key, bit) in [(HEAT[part], why::THERMAL), (POWER[part], why::POWER)].into_iter().filter(|(_, bit)| thr.can & bit != 0) {
                self.loaded.entry(key).or_default().add(if thr.now & bit != 0 { 100.0 } else { 0.0 });
            }
        }
        if let Some(on) = s.on_battery {
            self.battery.add(on as u8 as f32);
        }
        // `can == 0`: this PC doesn't say what holds the part back, so the session says exactly that, not "none"
        for (held, thr) in self.s.held.iter_mut().zip([s.cpu_held().0, if other { Default::default() } else { s.gpu_thr }]) {
            if thr.can != 0 {
                held.can |= thr.can;
                held.of += dt;
                let secs = held.secs.get_or_insert(0.0);
                if thr.now != 0 {
                    *secs += dt;
                    held.why |= thr.now;
                }
            }
        }
        if let Some(now) = s.cpu_throttle_ms {
            let from = *self.thermal_ms0.get_or_insert(now);
            self.s.thermal_s = Some(now.saturating_sub(from) as f32 / 1000.0);
        }
        self.disk(s, info, dt);
        self.in_step += 1;
        if self.in_step >= self.detail.step.max(1) {
            self.point();
        }
    }

    /// The game's drive, by its key once found (drives can come and go, and their places in the list with them):
    /// what its since-boot counters moved by since the last sample.
    fn disk(&mut self, s: &Sample, info: &Info, dt: f32) {
        let at = match (&self.drive_key, &self.drive) {
            (Some(key), _) => info.disks.iter().position(|d| &d.key == key),
            (None, Some(name)) => info.disks.iter().position(|d| &d.name == name),
            _ => None,
        };
        let Some((disk, stat)) = at.and_then(|i| Some((info.disks.get(i)?, s.disk_stat.get(i)?))) else { return };
        if self.drive_key.is_none() {
            (self.drive_key, self.s.drive, self.s.drive_kind) = (Some(disk.key.clone()), disk.model.clone(), disk.kind.into());
        }
        for ((ops, ms), (iops, each)) in self.disk_acc.iter_mut().zip([(stat.r_iops, stat.r_ms), (stat.w_iops, stat.w_ms)]) {
            // (no time where none ran, or where the system doesn't time them)
            if iops.is_finite() && each.is_finite() {
                let n = (iops * dt) as f64;
                (*ops, *ms) = (*ops + n, *ms + n * each as f64);
            }
        }
        for ((total, last), now) in [&mut self.s.read_bytes, &mut self.s.write_bytes].into_iter().zip(&mut self.disk_last).zip([stat.read_bytes, stat.write_bytes]) {
            if let Some(now) = now {
                // a counter that went back (the drive was plugged in again) starts over; it never takes bytes away
                *total = Some(total.unwrap_or(0) + last.map_or(0, |l| now.saturating_sub(l)));
                *last = Some(now);
            }
        }
    }

    /// Finishes the point being filled: each reading's average over it.
    fn point(&mut self) {
        // Linux hands frames over some 70 at a time: those of this point were drawn during the empty ones before it too, as
        // far back as they took
        let secs = self.dt * self.detail.step.max(1) as f32;
        let back = if secs > 0.0 { (std::mem::take(&mut self.drawn) / secs).ceil() as usize } else { 0 };
        for (key, acc) in keys().zip(&mut self.acc) {
            let (sum, n) = std::mem::take(acc);
            if n == 0 {
                continue;
            }
            if !self.detail.traces.contains_key(key) {
                self.detail.traces.insert(key.to_string(), Vec::new());
            }
            let row = self.detail.traces.get_mut(key).unwrap();
            row.resize(self.points, None);
            row.push(Some(sum / n as f32));
            if key == FPS {
                let v = row[self.points];
                row.iter_mut().rev().take(back).skip(1).take_while(|v| v.is_none()).for_each(|gap| *gap = v);
            }
        }
        (self.points, self.in_step) = (self.points + 1, 0);
        if self.points >= TRACE_POINTS {
            // full: pairs are merged and each point covers twice as long from here on
            for row in self.detail.traces.values_mut() {
                row.resize(self.points, None);
                *row = row.chunks(2).map(|pair| mean(pair.iter().flatten().copied())).collect();
            }
            (self.points, self.detail.step) = (self.points.div_ceil(2), self.detail.step.max(1) * 2);
        }
    }

    /// The graphs as they are filed and drawn: every row the same length.
    pub fn graphs(&self) -> Detail {
        let mut d = self.detail.clone();
        d.traces.values_mut().for_each(|row| row.resize(self.points, None));
        d
    }

    /// The summary as it is filed, with the frame-rate figures so far.
    fn summary(&self) -> Session {
        Session {
            fps: self.detail.frames.stats(),
            loaded: self.loaded.iter().map(|(key, s)| (key.to_string(), s.avg)).collect(),
            disk_ops: self.disk_acc.map(|a| a.0 as u64),
            disk_ms: self.disk_acc.map(|(n, ms)| (n >= 1.0).then(|| (ms / n) as f32)),
            battery: (self.battery.n > 0).then_some(self.battery.avg),
            ..self.s.clone()
        }
    }
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let (sum, n) = values.fold((0.0, 0u32), |(sum, n), v| (sum + v, n + 1));
    (n > 0).then(|| sum / n as f32)
}

// ---------------------------------------------------------------- which game is running

/// One of the user's running programs, as the platform's process pass reads it (sys/*/gameprocs.rs).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Running {
    pub pid: u32,
    /// The program file's name ("game.exe" under Wine, "Game" on Windows, "game.x86_64").
    pub name: String,
    /// Where the program file is on this PC; for a Windows program under Wine, where its Windows path leads.
    pub exe: Option<PathBuf>,
    /// The working folder: only for a Windows program under Wine whose path can't be found on this PC, to go by instead.
    pub cwd: Option<PathBuf>,
    /// Linux: this is Steam's reaper for this app, which lives exactly as long as the game.
    pub steam_app: Option<u32>,
}

/// One of the user's running programs, for the library's "add a running program" list.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub pid: u32,
    pub name: String,
    pub exe: Option<PathBuf>,
}

/// Programs that come with a game without being it: crash reporters, anti-cheat services, installers of what the
/// game needs. A game with only these running isn't being played. (From their makers' file names; matched without
/// ".exe" and whatever the case.)
const HELPERS: [&str; 19] = ["unitycrashhandler64", "unitycrashhandler32", "crashreportclient", "crashpad_handler", "crashhandler", "crashhandler64", "crashreporter", "easyanticheat", "easyanticheat_eos", "beservice", "dxsetup", "unins000", "robloxcrashhandler", "robloxplayerinstaller", "bsglauncher", "escapefromtarkov_be", "escapefromtarkovarena_be", "sober_services", "gamelaunchhelper"];

fn helper(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    HELPERS.contains(&stem) || stem.starts_with("vc_redist") || stem.starts_with("vcredist")
}

/// A library game with programs of its own running.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    id: String,
    name: String,
    /// The game's program file by name: the library's, else the first of its programs seen.
    exe: String,
    /// Where it is installed, to find the drive it is on.
    dir: PathBuf,
    pids: Vec<u32>,
    only_helpers: bool,
}

/// The library games among `procs`: Steam's reaper by its app id, everything else by the program's path under a
/// game's folder. Keyed by library entry, so a game's several programs, its launcher and its helpers are one game.
/// `own` is Cinder's program file: its stress test runs as a second copy of it, which is never a game.
/// `steam` is the app Steam says is running (Windows, which has no reaper): of several Steam games in one folder it is
/// the one played.
/// shortcut: with a second Steam game started meanwhile Steam names that one, and the first by name stands again; keep
/// the game a program was first matched to if anyone meets it.
fn matched(procs: &[Running], lib: &Library, own: Option<&Path>, steam: Option<u32>) -> Vec<Found> {
    let said = steam.and_then(|app| lib.games.iter().find(|g| g.steam_app == Some(app)));
    let mut found: Vec<Found> = Vec::new();
    for p in procs.iter().filter(|p| p.exe.is_none() || p.exe.as_deref() != own) {
        let by_path = || p.exe.as_deref().and_then(|e| lib.by_path(e)).or_else(|| p.cwd.as_deref().and_then(|c| lib.by_path(c)));
        let Some(game) = p.steam_app.and_then(|app| lib.by_steam(app)).or_else(by_path) else { continue };
        let game = match said.filter(|s| p.steam_app.is_none() && game.steam_app.is_some() && s.dir == game.dir) {
            Some(s) if s.hidden => continue,
            Some(s) => s,
            None => game,
        };
        let other = match game.source {
            crate::games::Source::Roblox => crate::games::roblox::studio(&p.name),
            crate::games::Source::Minecraft => crate::games::minecraft::console(&p.name),
            _ => false,
        };
        if other {
            continue;
        }
        let helper = p.steam_app.is_none() && helper(&p.name);
        match found.iter_mut().find(|f| f.id == game.id) {
            Some(f) => {
                f.pids.push(p.pid);
                if f.only_helpers && !helper && game.exe.is_none() && p.steam_app.is_none() {
                    f.exe = p.name.clone();
                }
                f.only_helpers &= helper;
            }
            None => {
                let file = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned());
                let exe = game.exe.as_deref().and_then(file).unwrap_or_else(|| if p.steam_app.is_some() { String::new() } else { p.name.clone() });
                let dir = if game.dir.as_os_str().is_empty() { p.exe.clone().unwrap_or_default() } else { game.dir.clone() };
                found.push(Found { id: game.id.clone(), name: game.name.clone(), exe, dir, pids: vec![p.pid], only_helpers: helper });
            }
        }
    }
    found.retain(|f| !f.only_helpers);
    found
}

/// Linux: adds to each game Steam started the programs that run under its reaper and that no path gave to a game (two
/// Steam games in one folder, a program outside the game's folder): their frames are the game's.
#[cfg_attr(windows, allow(dead_code))]
fn adopt(found: &mut [Found], procs: &[Running], under: impl Fn(&[u32], &[u32]) -> Vec<(u32, u32)>) {
    let claimed = |pid: u32| found.iter().any(|f| f.pids.contains(&pid));
    let (reapers, rest): (Vec<&Running>, Vec<&Running>) = procs.iter().filter(|p| p.steam_app.is_none() != claimed(p.pid)).partition(|p| p.steam_app.is_some());
    let pids = |list: Vec<&Running>| list.iter().map(|p| p.pid).collect::<Vec<u32>>();
    for (pid, reaper) in under(&pids(reapers), &pids(rest)) {
        if let Some(f) = found.iter_mut().find(|f| f.pids.contains(&reaper)) {
            f.pids.push(pid);
        }
    }
}

/// The game a throttling event is tagged with while no session is open: a library game whose programs are seen (its
/// session opens once it has run for 15 s), else the game Steam started: by name if the library has it (a hidden
/// game gets no session but is still what was running), else by its number.
fn seen_game(procs: &[Running], found: &[Found], lib: &Library) -> Option<String> {
    found.first().map(|f| f.name.clone()).or_else(|| {
        let app = procs.iter().find_map(|p| p.steam_app)?;
        Some(lib.games.iter().find(|g| g.steam_app == Some(app)).map_or_else(|| format!("Steam game {app}"), |g| g.name.clone()))
    })
}

/// System folders: programs in them aren't offered as "a running program to add as a game".
/// shortcut: a game installed by the system's package manager (/usr/bin, /usr/games) isn't offered either; it can
/// be added by its path. List them when testers miss one.
/// Nor is a program inside a running AppImage: its folder has another name each run, so the entry would never match
/// again. The AppImage's own process is in the list, and adding that one lasts.
fn system_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase().replace('\\', "/");
    ["/usr/", "/bin/", "/sbin/", "/lib/", "/lib64/", "/nix/", "/snap/", "/proc/", "/app/"].iter().any(|dir| p.starts_with(dir)) || p.contains("/drive_c/windows/") || p.contains("/flatpak/app/") || p.contains("/.mount_") || p.get(1..).is_some_and(|rest| rest.starts_with(":/windows/"))
}

/// The programs the window may offer to add: one line for each program file that no library game claims, by name.
/// A program the library has all the same (a hidden game's, one in a folder several Steam games share) isn't
/// offered: adding it would only be refused.
fn offered(procs: &[Running], found: &[Found], lib: &Library, own: Option<&Path>) -> Vec<Seen> {
    let claimed = |pid: u32| found.iter().any(|f| f.pids.contains(&pid));
    let mut seen: Vec<Seen> = procs.iter().filter(|p| !claimed(p.pid) && p.exe.as_deref().is_some_and(|e| Some(e) != own && !system_path(&e.to_string_lossy()) && !lib.knows(e))).map(|p| Seen { pid: p.pid, name: p.name.clone(), exe: p.exe.clone() }).collect();
    seen.sort_by(|a, b| (&a.exe, a.pid).cmp(&(&b.exe, b.pid)));
    seen.dedup_by(|b, a| a.exe == b.exe);
    seen.sort_by_cached_key(|s| (s.name.to_lowercase(), s.pid));
    seen.truncate(200);
    seen
}

/// "D:\" for a Windows path on a lettered drive, to find which drive a game's folder is on.
#[cfg(any(windows, test))]
pub fn drive_letter(path: &str) -> Option<String> {
    // "\\?\D:\Games" is the same folder as "D:\Games"
    let b = path.strip_prefix(r"\\?\").unwrap_or(path).as_bytes();
    (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':').then(|| format!("{}:\\", (b[0] as char).to_ascii_uppercase()))
}

/// A game the passes are following: seen, and maybe open.
#[derive(Clone, Debug, PartialEq)]
struct Track {
    name: String,
    exe: String,
    when: [u32; 6],
    /// When it was first and last seen: (seconds on a clock that never jumps, unix time).
    first: (f64, u64),
    last: (f64, u64),
    open: bool,
}

/// When a session opens and ends, from what each pass sees.
#[derive(Default)]
struct Machine {
    tracks: BTreeMap<String, Track>,
    at: Option<(f64, u64)>,
}

impl Machine {
    /// One pass at `mono` seconds and `unix` time (local time `when`) that saw `seen` running. Returns the games
    /// whose session opens with it. A session starts when its game was first seen and ends when it was last seen.
    fn step(&mut self, mono: f64, unix: u64, when: [u32; 6], seen: &[Found]) -> Vec<String> {
        // a long gap between passes, or the clock set: nothing is known about the time between, so what was running
        // ended when it was last seen. A game still there starts a new session.
        if self.at.is_some_and(|(m, u)| mono - m > GAP_S || unix.abs_diff(u) as f64 > GAP_S + (mono - m)) {
            self.tracks.clear();
        }
        self.at = Some((mono, unix));
        let mut opened = Vec::new();
        for f in seen {
            let t = self.tracks.entry(f.id.clone()).or_insert_with(|| Track { name: f.name.clone(), exe: f.exe.clone(), when, first: (mono, unix), last: (mono, unix), open: false });
            t.last = (mono, unix);
            if !t.open && mono - t.first.0 >= DEBOUNCE_S {
                t.open = true;
                opened.push(f.id.clone());
            }
        }
        // not seen this time: a game that hadn't opened yet is forgotten (it has to be there in every pass for 15 s),
        // an open one is kept until it has been gone for 15 s
        self.tracks.retain(|_, t| t.last.0 == mono || (t.open && mono - t.last.0 < DEBOUNCE_S));
        opened
    }

    /// Whether a game is being followed that has no session yet.
    fn waiting(&self) -> bool {
        self.tracks.values().any(|t| !t.open)
    }

    fn playing(&self) -> Vec<Playing> {
        self.tracks.iter().filter(|(_, t)| t.open).map(|(id, t)| Playing { id: id.clone(), name: t.name.clone(), exe: t.exe.clone(), start: t.first.1, seen: t.last.1, when: t.when }).collect()
    }
}

/// An open session, as a pass hands it to the recorder.
#[derive(Clone, Debug, PartialEq)]
struct Playing {
    id: String,
    name: String,
    exe: String,
    start: u64,
    /// Unix time the game was last seen: where its session ends if it isn't seen again.
    seen: u64,
    when: [u32; 6],
}

/// What is looked up once when a session opens, on a thread of its own: neither is worth a late sample.
struct Facts {
    id: String,
    display: String,
    /// `Disk::name` of the drive the game is on.
    drive: Option<String>,
}

/// What one detector pass found: which games run now, and the frame times since the last pass. The default is
/// "nothing new".
#[derive(Default)]
pub struct Pass {
    /// After a process pass: every session open now. `None`: no pass ran this time.
    scan: Option<Vec<Playing>>,
    /// Frame times in ms since the last sample, by game.
    frames: Vec<(String, Vec<f32>)>,
    facts: Vec<Facts>,
    fps: FpsWhy,
    /// The unix time of this look while a game is followed that has no session yet: the samples from its first
    /// sighting on are kept back for the session, which starts there. 0: no such game.
    early: u64,
}

static SEEN: Mutex<Vec<Seen>> = Mutex::new(Vec::new());
/// When the window last asked for the running programs (unix time).
static LOOKED: AtomicU64 = AtomicU64::new(0);
static FACTS: Mutex<Vec<Facts>> = Mutex::new(Vec::new());

/// The process pass's state (`Feeder` owns one).
#[derive(Default)]
pub struct Detector {
    scanner: crate::sys::gameprocs::Scanner,
    began: Option<Instant>,
    scanned: Option<f64>,
    machine: Machine,
    /// What the last pass matched: each game's programs, for their frames.
    found: Vec<Found>,
    /// Each watched program's newest frame stamp.
    stamps: BTreeMap<u32, i64>,
    /// Linux: which program each game's frames are counted from.
    #[cfg_attr(windows, allow(dead_code))]
    main: Main,
    on: bool,
}

impl Detector {
    /// Called every sample, before the lock is taken: runs the 5 s process pass when one is due and allowed.
    pub fn tick(&mut self, ctl: &Control) -> Pass {
        let (record, want_fps) = (ctl.games_record.load(Relaxed), ctl.games_fps.load(Relaxed));
        let mono = self.began.get_or_insert_with(Instant::now).elapsed().as_secs_f64();
        let unix = crate::tune::unix_now();
        let mut pass = Pass::default();
        if !record && self.on {
            // switched off: what was open ends where it was last seen, and nothing more is looked at
            (self.on, self.machine, self.found) = (false, Machine::default(), Vec::new());
            self.stamps.clear();
            crate::activity::set_game(None);
            pass.scan = Some(Vec::new());
        }
        let looked = unix.saturating_sub(LOOKED.load(Relaxed)) < LOOK_S;
        // throttling events are tagged with the game from here: the thermal history never scans for it. On Linux
        // that keeps this pass going with recording off; Windows looks at the window in front instead, when an
        // event starts (`activity::current`)
        let tags = record || cfg!(target_os = "linux");
        if (tags || looked) && self.scanned.is_none_or(|t| mono - t >= SCAN_S) {
            self.scanned = Some(mono);
            #[cfg(target_os = "linux")]
            {
                crate::fps::check();
                crate::fps::sweep();
            }
            let procs = self.scanner.running();
            let own = std::env::current_exe().ok();
            #[cfg(windows)]
            let steam = crate::sys::gameprocs::steam_app();
            #[cfg(not(windows))]
            let steam = None;
            // the library is held only for the matching: text against text
            let lib = ctl.lib.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg_attr(windows, allow(unused_mut))]
            let mut found = matched(&procs, &lib, own.as_deref(), steam);
            #[cfg(target_os = "linux")]
            adopt(&mut found, &procs, crate::sys::gameprocs::under);
            let seen = offered(&procs, &found, &lib, own.as_deref());
            let mut game = seen_game(&procs, &found, &lib);
            drop(lib);
            *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = seen;
            if record {
                self.on = true;
                for id in self.machine.step(mono, unix, crate::sys::local_time(), &found) {
                    if let Some(f) = found.iter().find(|f| f.id == id) {
                        look_up(id, f.dir.clone());
                    }
                }
                self.found = found;
                let pids: Vec<u32> = self.found.iter().flat_map(|f| f.pids.iter().copied()).collect();
                self.stamps.retain(|pid, _| pids.contains(pid));
                self.main.0.retain(|(_, pid), _| pids.contains(pid));
                let playing = self.machine.playing();
                game = playing.first().map(|p| p.name.clone()).or(game);
                pass.scan = Some(playing);
            }
            if tags {
                crate::activity::set_game(game);
            }
        }
        if !self.on {
            crate::fps::WANTED.store(false, Relaxed);
            return pass;
        }
        // the frame counter runs from the moment a game is seen, so it is counting by the time the session opens
        crate::fps::WANTED.store(want_fps && !self.machine.tracks.is_empty(), Relaxed);
        pass.fps = fps_why(want_fps, crate::fps::STATE.load(Relaxed), crate::fps::TRIED.load(Relaxed));
        pass.facts = std::mem::take(&mut *FACTS.lock().unwrap_or_else(|e| e.into_inner()));
        pass.early = if self.machine.waiting() { unix } else { 0 };
        #[cfg(any(windows, target_os = "linux"))]
        {
            let freq = crate::fps::freq();
            for f in self.found.iter().filter(|f| pass.fps == FpsWhy::Ran && self.machine.tracks.get(&f.id).is_some_and(|t| t.open)) {
                #[cfg(windows)]
                let ms = new_frames(&f.pids, &mut self.stamps, crate::fps::since, freq);
                #[cfg(target_os = "linux")]
                let ms = self.main.pick(&f.id, each_frames(&f.pids, &mut self.stamps, crate::fps::since, freq));
                if !ms.is_empty() {
                    #[cfg(target_os = "linux")]
                    crate::fps::drew(&f.name, &ms);
                    pass.frames.push((f.id.clone(), ms));
                }
            }
        }
        pass
    }

    /// The user's running programs that no library game claims, as the last pass saw them, by name. The window
    /// calls this while it shows the list: it never scans, and the pass keeps running for it (with recording off
    /// too) until a few seconds after the last call. Programs in system folders are left out.
    pub fn seen() -> Vec<Seen> {
        LOOKED.store(crate::tune::unix_now(), Relaxed);
        SEEN.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Looks up what a session opening wants to know once, off the sampler's thread: the screens' modes, and the
/// drive the game is on. The next pass picks it up.
fn look_up(id: String, dir: PathBuf) {
    let work = move || {
        let modes: Vec<String> = crate::sys::displays().iter().filter(|d| !d.off).filter_map(|d| d.mode.map(|(w, h, hz)| crate::display::mode(w, h, hz))).collect();
        let facts = Facts { id, display: modes.join(", "), drive: crate::sys::gameprocs::drive_of(&dir) };
        FACTS.lock().unwrap_or_else(|e| e.into_inner()).push(facts);
    };
    if let Err(e) = std::thread::Builder::new().name("session-facts".into()).spawn(work) {
        crate::diag::log(&format!("game sessions: couldn't start a thread ({e})"));
    }
}

/// One game's frame times since the last look: of its programs, the one that drew the most (a launcher or a helper
/// may draw a few frames of its own). `since(pid, after)` gives a program's frame stamps newer than `after`;
/// `last` keeps each program's newest. The first look at a program only marks where to count from.
#[cfg(any(windows, test))]
fn new_frames(pids: &[u32], last: &mut BTreeMap<u32, i64>, since: impl Fn(u32, i64) -> Vec<i64>, freq: i64) -> Vec<f32> {
    each_frames(pids, last, since, freq).into_iter().map(|(_, ms)| ms).fold(Vec::new(), |most, ms| if ms.len() > most.len() { ms } else { most })
}

/// Each program's frame times since the last look.
fn each_frames(pids: &[u32], last: &mut BTreeMap<u32, i64>, since: impl Fn(u32, i64) -> Vec<i64>, freq: i64) -> Vec<(u32, Vec<f32>)> {
    let look = |pid: &u32| {
        let before = last.get(pid).copied();
        let new = since(*pid, before.unwrap_or(i64::MIN));
        if let Some(newest) = new.last() {
            last.insert(*pid, *newest);
        }
        (*pid, if before.is_some() { crate::fps::intervals(before, &new, freq) } else { Vec::new() })
    };
    pids.iter().map(look).collect()
}

/// Linux: which of a game's programs is the one whose frames count. Steam's overlay hands frames over some 70 at a time,
/// so in a single look the launcher may have some and the game none: it goes by the last twenty looks or so. By game and
/// process id: how much it drew lately, and whether it is the one.
#[derive(Default)]
struct Main(BTreeMap<(String, u32), (f32, bool)>);

#[cfg_attr(windows, allow(dead_code))]
impl Main {
    fn pick(&mut self, game: &str, programs: Vec<(u32, Vec<f32>)>) -> Vec<f32> {
        for (pid, ms) in &programs {
            let p = self.0.entry((game.into(), *pid)).or_default();
            p.0 = p.0 * 0.95 + ms.len() as f32;
        }
        let of = |pid: u32| self.0[&(game.to_string(), pid)];
        let Some(most) = programs.iter().map(|p| p.0).max_by(|a, b| of(*a).0.total_cmp(&of(*b).0)) else { return Vec::new() };
        let was = programs.iter().map(|p| p.0).find(|pid| of(*pid).1);
        // clearly more: two that draw alike would take turns
        let main = was.filter(|w| of(most).0 <= 1.5 * of(*w).0).unwrap_or(most);
        for (pid, _) in &programs {
            self.0.get_mut(&(game.to_string(), *pid)).unwrap().1 = *pid == main;
        }
        programs.into_iter().find(|p| p.0 == main).map(|p| p.1).unwrap_or_default()
    }
}

// ---------------------------------------------------------------- the recorder

/// Where the three stores are.
#[derive(Clone)]
struct Store {
    list: PathBuf,
    open: PathBuf,
    dir: PathBuf,
}

/// The sessions in progress and the past ones (`Shared::sessions`), for the Games page. The default keeps nothing on
/// disk, so tests and `Shared::default()` never write.
#[derive(Default)]
pub struct Recorder {
    pub open: Vec<Live>,
    /// Finished sessions, oldest first.
    pub list: Vec<Session>,
    /// What went wrong reading the saved sessions, for the page.
    pub load_error: Option<String>,
    /// Goes up whenever `list` changes, so what is worked out from it (degrade.rs) is worked out once.
    pub rev: u64,
    /// The graphs of the session that closed last. Until the writer is done, its file on disk is the journal's copy
    /// of up to a minute ago, so the page goes by these.
    pub last: Option<Arc<Detail>>,
    store: Option<Store>,
    save_error: Arc<Mutex<Option<String>>>,
    /// Closed sessions' trace files that a write didn't get onto the disk: they go out again with the next one.
    unsaved: Arc<Mutex<Vec<Detail>>>,
    dirty_list: bool,
    dirty_open: bool,
    /// Trace files of sessions that closed, waiting to be written; ones of sessions that were removed, to delete.
    details: Vec<Detail>,
    remove: Vec<u64>,
    /// The last sample's time, and when files were last handed out.
    t: f64,
    wrote_t: f64,
    last_id: u64,
    /// The samples since a game without a session yet was first seen, each with its look's unix time (`Pass::early`,
    /// kept here from one look to the next sample).
    early: VecDeque<(u64, Sample)>,
    early_at: u64,
    /// The graphics card the samples kept back are of (`Info::gpu_key`).
    gpu_key: String,
}

/// Files that are due to be saved: taken out under the lock by `Recorder::due`, written by `write` outside it.
pub struct Due {
    store: Store,
    list: Option<Vec<Session>>,
    open: Option<Vec<Session>>,
    details: Vec<Detail>,
    remove: Vec<u64>,
    error: Arc<Mutex<Option<String>>>,
    unsaved: Arc<Mutex<Vec<Detail>>>,
    /// `save` ran: without it (the writer thread couldn't be started) nothing was written at all.
    tried: bool,
}

/// The format of the two session files. A file with a higher number is a newer Cinder's: set aside, not read.
const VERSION: u32 = 1;

#[derive(Serialize)]
struct Saved<'a> {
    version: u32,
    sessions: &'a [Session],
}

/// Entries are read one by one, so a damaged one doesn't take the rest with it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Loaded {
    version: u32,
    sessions: Vec<serde_json::Value>,
}

/// A saved file's sessions, and how many of its entries couldn't be read as one.
fn parse(bytes: &[u8]) -> Result<(Vec<Session>, usize), String> {
    let file: Loaded = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if file.version > VERSION {
        // read with today's rules it would be written back without what this Cinder doesn't know
        return Err(format!("it was written by a newer Cinder (format {})", file.version));
    }
    let entries = file.sessions.len();
    let sessions: Vec<Session> = file.sessions.into_iter().filter_map(|v| serde_json::from_value::<Session>(v).ok()).filter_map(tidy).collect();
    let unread = entries - sessions.len();
    Ok((sessions, unread))
}

/// Nothing a hand-edited file holds may upset the page: names are bounded, figures are finite, and a session
/// without a game or a start is dropped.
fn tidy(mut s: Session) -> Option<Session> {
    if s.game.is_empty() || s.start == 0 {
        return None;
    }
    s.end = s.end.max(s.start);
    let short = |text: &mut String| *text = text.chars().take(120).collect();
    for text in [&mut s.game, &mut s.name, &mut s.exe, &mut s.drive, &mut s.display, &mut s.hw.cpu, &mut s.hw.gpu, &mut s.hw.driver, &mut s.hw.vbios, &mut s.hw.board, &mut s.hw.bios, &mut s.hw.os, &mut s.hw.kernel] {
        short(text);
    }
    s.labels.iter_mut().for_each(short);
    s.stats.retain(|key, st| keys().any(|k| k == key) && st.min.is_finite() && st.avg.is_finite() && st.max.is_finite());
    s.cores.truncate(MAX_CORES);
    s.cores.iter_mut().for_each(|c| *c = c.filter(|v| (0.0..=100.0).contains(v)));
    let ok = |v: f32| v.is_finite() && v >= 0.0;
    s.fps = s.fps.filter(|f| f.frames > 0 && f.avg > 0.0 && [f.avg, f.p50_ms, f.p95_ms, f.p99_ms, f.p999_ms].into_iter().all(ok)).map(|f| FpsStats { low1: f.low1.filter(|v| ok(*v)), low01: f.low01.filter(|v| ok(*v)), ..f });
    for held in &mut s.held {
        held.secs = held.secs.filter(|v| ok(*v));
        held.of = Some(held.of).filter(|v| ok(*v)).unwrap_or_default();
    }
    s.thermal_s = s.thermal_s.filter(|v| ok(*v));
    short(&mut s.drive_kind);
    s.loaded.retain(|key, v| ok(*v) && keys().chain(FANS).chain(HEAT).chain(POWER).any(|k| k == key));
    s.loaded_s = s.loaded_s.map(|v| if ok(v) { v } else { 0.0 });
    s.disk_ms = s.disk_ms.map(|v| v.filter(|v| ok(*v)));
    s.battery = s.battery.filter(|v| (0.0..=1.0).contains(v));
    Some(s)
}

/// A session's trace file, for its graphs. Read by the window's worker thread, never by the window itself.
pub fn read_detail(dir: &Path, id: u64) -> Result<Detail, String> {
    let path = dir.join(format!("{id}.json"));
    let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > MAX_FILE {
        return Err(format!("it is {} MB, far larger than Cinder writes", meta.len() >> 20));
    }
    let mut d: Detail = serde_json::from_slice(&std::fs::read(&path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    d.traces.retain(|key, _| keys().any(|k| k == key));
    for row in d.traces.values_mut() {
        row.truncate(TRACE_POINTS);
        row.iter_mut().for_each(|p| *p = p.filter(|v| v.is_finite()));
    }
    if d.frames.b.len() != BUCKETS || !d.frames.sum_ms.is_finite() {
        d.frames = Hist::default();
    }
    Ok(d)
}

impl Recorder {
    /// What earlier runs saved, read when the sampler starts (on its thread, before the lock is taken). A session
    /// left open by a crash or a power cut is closed at the time it was last seen, marked cut short.
    pub fn load() -> Self {
        Self::load_from(crate::settings::sessions_path(), crate::settings::sessions_open_path(), crate::settings::sessions_dir())
    }

    /// Reads the stores and keeps the sessions there from now on. A file that can't be read is set aside, not
    /// overwritten, and the page says so; one with entries that can't be read is kept as a copy before the rest is
    /// used. Where neither can be done nothing is saved this run, so the files stay as they were.
    pub fn load_from(list: PathBuf, open: PathBuf, dir: PathBuf) -> Self {
        let read = |path: &Path| -> Result<(Vec<Session>, usize), String> {
            match std::fs::metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), 0)), // nothing saved yet
                Err(e) => Err(e.to_string()),
                Ok(meta) if meta.len() > MAX_FILE => Err(format!("it is {} MB, far larger than Cinder writes", meta.len() >> 20)),
                Ok(_) => parse(&std::fs::read(path).map_err(|e| e.to_string())?),
            }
        };
        let (mut sessions, mut errors, mut keep, mut left_open, mut aside_lies) = (Vec::<Session>::new(), Vec::new(), true, 0, false);
        for (path, what, was_open) in [(&list, "list of saved game sessions", false), (&open, "record of the game that was running when Cinder last stopped", true)] {
            let aside = path.with_extension("bad.json");
            let kept = |done: bool| if done { format!(" The old file was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
            let found = match read(path) {
                Ok((found, 0)) => found,
                Ok((found, unread)) => {
                    let copied = crate::settings::set_aside(path, &aside, std::fs::copy);
                    crate::diag::log(&format!("game sessions: {unread} entries unreadable"));
                    errors.push(format!("{unread} of the entries in the {what} couldn't be read and {} left out.{}", if unread == 1 { "is" } else { "are" }, kept(copied)));
                    keep &= copied;
                    found
                }
                Err(e) => {
                    let moved = crate::settings::set_aside(path, &aside, std::fs::rename);
                    crate::diag::log(&format!("game sessions: unreadable ({e})"));
                    errors.push(format!("The {what} couldn't be read ({e}) and is left out.{}", kept(moved)));
                    keep &= moved;
                    Vec::new()
                }
            };
            // (set aside now or by an earlier run; one that can't be looked for counts as there)
            aside_lies |= aside.try_exists().unwrap_or(true);
            for s in found {
                // (a session both finished and still in the journal: Cinder stopped between the two writes)
                if !sessions.iter().any(|have| have.id == s.id) {
                    left_open += was_open as usize;
                    sessions.push(Session { cut_short: s.cut_short || was_open, ..s });
                }
            }
        }
        sessions.sort_by_key(|s| (s.start, s.id));
        let mut r = Recorder { last_id: sessions.iter().map(|s| s.id).max().unwrap_or(0), list: sessions, load_error: (!errors.is_empty()).then(|| errors.join(" ")), ..Default::default() };
        if keep {
            // trace files no session points at any more (Cinder stopped before deleting them). Not while a file that
            // was set aside or copied, in this run or an earlier one, lies there: it still points at its sessions'
            // graphs, and the list read now doesn't name them
            if !aside_lies {
                let files = std::fs::read_dir(&dir).into_iter().flatten().flatten().take(10 * KEEP);
                r.remove = files.filter_map(|f| f.file_name().to_str()?.strip_suffix(".json")?.parse().ok()).filter(|id| !r.list.iter().any(|s| s.id == *id)).collect();
            }
            r.store = Some(Store { list, open, dir });
        }
        r.trim();
        // the game that was running is filed with the finished ones, and the journal emptied
        (r.dirty_list, r.dirty_open) = (left_open > 0, left_open > 0);
        r
    }

    /// Drops the oldest sessions over the number kept, and their trace files.
    fn trim(&mut self) {
        let over = self.list.len().saturating_sub(KEEP);
        self.remove.extend(self.list.drain(..over).map(|s| s.id));
        self.dirty_list |= over > 0;
        self.rev += 1;
    }

    /// Why the last save failed, if it did.
    pub fn save_error(&self) -> Option<String> {
        self.save_error.lock().unwrap().clone()
    }

    /// The folder of the trace files, when sessions are kept on disk.
    pub fn dir(&self) -> Option<PathBuf> {
        self.store.as_ref().map(|s| s.dir.clone())
    }

    /// Forgets finished sessions, here and (with the next sample) on disk: one by its id, a game's, or all of them.
    /// A session in progress stays.
    pub fn forget(&mut self, which: impl Fn(&Session) -> bool) {
        let mut kept: Vec<Session> = Vec::new();
        for s in std::mem::take(&mut self.list) {
            if !which(&s) {
                kept.push(s);
                continue;
            }
            // what the user said about the game's settings outlives the session it was noted on
            if let Some(before) = kept.iter_mut().rev().find(|k| s.new_settings_after && k.game == s.game) {
                before.new_settings_after = true;
            }
            self.remove.push(s.id);
        }
        (self.list, self.dirty_list, self.rev) = (kept, true, self.rev + 1);
        // where nothing can be saved this run, the notice that says so stays
        if self.list.is_empty() && self.store.is_some() {
            self.load_error = None;
        }
    }

    /// The user says the game's own settings changed after this session (or, with `on` off, takes that back).
    pub fn new_settings_after(&mut self, id: u64, on: bool) {
        if let Some(s) = self.list.iter_mut().find(|s| s.id == id && s.new_settings_after != on) {
            (s.new_settings_after, self.dirty_list, self.rev) = (on, true, self.rev + 1);
        }
    }

    /// Takes in what the detector found, and the saved tune's labels and fingerprints (`Shared::labels` and
    /// `tune_ids`: processor, graphics) a session is filed with; every sample, just before `feed`.
    pub fn pass(&mut self, pass: Pass, labels: &[String; 2], tune_ids: [u64; 2]) {
        self.early_at = pass.early;
        if let Some(scan) = pass.scan {
            // a session whose game the pass no longer follows ends where the game was last seen
            let (open, ended): (Vec<Live>, Vec<Live>) = std::mem::take(&mut self.open).into_iter().partition(|l| scan.iter().any(|p| p.id == l.s.game));
            self.open = open;
            for live in ended {
                self.close(live);
            }
            for p in &scan {
                match self.open.iter_mut().find(|l| l.s.game == p.id) {
                    Some(live) => {
                        live.gone = p.seen <= live.s.end;
                        live.seen |= !live.gone;
                        live.s.end = p.seen.max(live.s.end);
                    }
                    None => {
                        self.last_id = p.start.max(self.last_id + 1);
                        self.open.push(Live::new(p, labels, tune_ids, self.last_id));
                        // written down at once: a crash in the first minute still leaves a record
                        self.dirty_open = true;
                    }
                }
            }
        }
        for live in &mut self.open {
            // by the settings, not their name: saving the tune in use as a preset changes nothing
            live.s.retuned |= live.s.tune_ids.iter().zip(tune_ids).any(|(was, now)| *was != 0 && now != 0 && *was != now);
            if pass.fps != FpsWhy::Unknown {
                live.s.fps_why = pass.fps;
            }
        }
        for (id, ms) in &pass.frames {
            if let Some(live) = self.open.iter_mut().find(|l| l.s.game == *id) {
                live.frames(ms);
            }
        }
        for f in pass.facts {
            if let Some(live) = self.open.iter_mut().find(|l| l.s.game == f.id) {
                // (looked up once, a moment after the session opens: also for the session as it closes)
                if let Some(sure) = &mut live.sure {
                    (sure.s.display, sure.drive) = (f.display.clone(), f.drive.clone());
                }
                (live.s.display, live.drive) = (f.display, f.drive);
            }
        }
    }

    fn close(&mut self, mut live: Live) {
        // as it stood when the game was last seen; the end time is that sighting's either way
        if !live.seen
            && let Some(sure) = live.sure.take()
        {
            live = *sure;
        }
        if live.in_step > 0 {
            live.point();
        }
        let graphs = live.graphs();
        self.last = Some(Arc::new(graphs.clone()));
        self.details.push(graphs);
        self.list.push(live.summary());
        (self.dirty_list, self.dirty_open) = (true, true);
        self.trim();
    }

    /// Adds one sample to the open sessions, if there are any. A session is made of the samples from its game's
    /// first sighting to its last: those from before it opened are kept back and taken in when it does, and it
    /// closes as it stood at the last sighting (`Live::sure`).
    pub fn feed(&mut self, s: &Sample, info: &Info) {
        self.t = s.t;
        // another card was picked in Settings: a session that opens now is of that one, so what was kept back for it
        // has no graphics readings. (None at all, when the driver went away, brings no readings of another)
        if self.gpu_key != info.gpu_key && !info.gpu_key.is_empty() {
            self.gpu_key.clone_from(&info.gpu_key);
            for (_, early) in &mut self.early {
                METRICS[..GPU_METRICS].iter().for_each(|(_, i)| early.v[*i] = f32::NAN);
                early.gpu_thr = Default::default();
            }
        }
        for live in &mut self.open {
            // a session starts when its game was first seen: the samples kept back since then go in first.
            // shortcut: frame times and the game's drive are only counted from when the session opens (about
            // 20 s in); keep those back too if the first seconds turn out to matter
            if let Some(from) = live.early.take() {
                let frames = std::mem::take(&mut live.frames_new);
                for (_, early) in self.early.iter().filter(|(at, _)| *at >= from) {
                    live.feed(early, info);
                }
                live.frames_new = frames;
            }
            live.feed(s, info);
            // this sample was taken just before a pass saw the game: all of it so far is the game's
            if std::mem::take(&mut live.seen) {
                live.sure = None;
                live.sure = Some(Box::new(live.clone()));
            }
        }
        if self.early_at == 0 {
            self.early.clear();
        } else {
            self.early.push_back((self.early_at, s.clone()));
            while self.early.front().is_some_and(|(_, first)| s.t - first.t > EARLY_S) {
                self.early.pop_front();
            }
        }
    }

    /// What should be saved now, if anything: a session opening or closing, sessions removed, the open ones'
    /// journal every 60 s, and after a save that failed another try every 60 s.
    pub fn due(&mut self) -> Option<Due> {
        let store = self.store.clone()?;
        let minute = self.t - self.wrote_t >= JOURNAL_S;
        let journal = self.dirty_open || (minute && !self.open.is_empty());
        // after a save that failed, whatever is written next carries both lists: a write that then works clears
        // the error, and must not clear it with a list still unwritten
        let failed = self.save_error.lock().is_ok_and(|e| e.is_some());
        let retry = minute && failed;
        if !(self.dirty_list || journal || retry || !self.remove.is_empty()) {
            return None;
        }
        self.wrote_t = self.t;
        // what a failed write handed back goes first (a newer copy of the same file is written over it), without the
        // graphs of sessions that were deleted since
        let mut details = std::mem::take(&mut *self.unsaved.lock().unwrap_or_else(|e| e.into_inner()));
        details.retain(|d| self.list.iter().any(|s| s.id == d.id));
        details.append(&mut self.details);
        if journal {
            details.extend(self.open.iter().map(Live::graphs));
        }
        let due = Due { store, list: (self.dirty_list || failed).then(|| self.list.clone()), open: (journal || failed).then(|| self.open.iter().map(Live::summary).collect()), details, remove: std::mem::take(&mut self.remove), error: self.save_error.clone(), unsaved: self.unsaved.clone(), tried: false };
        (self.dirty_list, self.dirty_open) = (false, false);
        Some(due)
    }

    /// Cinder is closing: a game still running is written down as it stands, not as of the journal's last minute.
    /// The next start files it as cut short, as after a crash: the game went on, the record didn't. One that the last
    /// pass no longer saw has ended, so its session is filed as finished without waiting out the 15 s.
    pub fn closing(&mut self) -> Option<Due> {
        let (gone, open): (Vec<Live>, Vec<Live>) = std::mem::take(&mut self.open).into_iter().partition(|l| l.gone);
        self.open = open;
        for live in gone {
            self.close(live);
        }
        self.dirty_open |= !self.open.is_empty();
        let due = self.due();
        // the sampler runs until the process is gone: a pass in that moment would open a second session for a game
        // it still follows, and nothing after this may be saved
        if due.is_some() {
            self.store = None;
        }
        due
    }
}

impl Due {
    /// Writes the files: trace files first, then the summaries, and the journal only once the summaries are safe
    /// (a session leaves the journal when it is in the summaries).
    fn save(mut self) {
        fn put<T: Serialize>(path: &Path, v: &T) -> Result<(), String> {
            serde_json::to_vec(v).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(path, &b).map_err(|e| e.to_string()))
        }
        let file = |id: u64| self.store.dir.join(format!("{id}.json"));
        let traces = self.details.iter().try_for_each(|d| put(&file(d.id), d));
        let list = self.list.as_ref().map_or(Ok(()), |list| put(&self.store.list, &Saved { version: VERSION, sessions: list }));
        let open = match &self.open {
            Some(open) if list.is_ok() => put(&self.store.open, &Saved { version: VERSION, sessions: open }),
            _ => Ok(()),
        };
        for id in &self.remove {
            let _ = std::fs::remove_file(file(*id));
        }
        let done = traces.and(list).and(open);
        if let Err(e) = &done {
            crate::diag::log(&format!("game sessions: save failed ({e})"));
        }
        if done.is_ok() {
            self.details.clear();
        }
        self.tried = true;
        *self.error.lock().unwrap() = done.err().map(|e| format!("Game sessions couldn't be saved: {e}"));
    }
}

impl Drop for Due {
    /// What didn't get onto the disk isn't lost with the hand-over: the closed sessions' graphs go back to the
    /// recorder, whose next try (a minute later, as after any failed save) writes them with the lists. The open
    /// sessions' graphs are written again by every journal anyway.
    fn drop(&mut self) {
        if !self.tried {
            crate::diag::log("game sessions: nothing was written (no writer thread)");
            *self.error.lock().unwrap_or_else(|e| e.into_inner()) = Some("Game sessions couldn't be saved: Cinder couldn't start a thread to write them.".into());
        }
        let open = self.open.take().unwrap_or_default();
        let closed = self.details.drain(..).filter(|d| !open.iter().any(|s| s.id == d.id));
        self.unsaved.lock().unwrap_or_else(|e| e.into_inner()).extend(closed);
    }
}

static WRITER: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);

/// Hands `due` to the writer thread. Called without any lock held; must not wait on the disk.
pub fn write(due: Due) {
    let mut writer = WRITER.lock().unwrap_or_else(|e| e.into_inner());
    // each write waits for the one before it, so the files are written in the order they were handed out
    let before = writer.take();
    let work = move || {
        if let Some(before) = before {
            let _ = before.join();
        }
        due.save();
    };
    // (a thread that can't be started drops `due` unwritten: it says so and hands its graphs back, see its `Drop`)
    *writer = std::thread::Builder::new().name("sessions".into()).spawn(work).ok();
}

/// Waits for the files handed to `write` so far, three seconds at most: called once, as Cinder closes, since nothing
/// is written after the process ends, and a config folder that doesn't answer mustn't keep Cinder from closing.
pub fn flush() {
    // (the handle stays where it is: whoever else waits needs it too)
    wait(|| WRITER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(|w| w.is_finished()), std::time::Duration::from_secs(3));
}

/// Back once `done`, or after `limit`.
pub fn wait(done: impl Fn() -> bool, limit: std::time::Duration) {
    let until = Instant::now() + limit;
    while !done() && Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------- made-up sessions for tests and screenshots

/// Made-up sessions for the screenshots, as the system they are taken on records them: `demo_on`.
#[cfg(test)]
pub fn demo(data: &mut crate::sampler::Shared) -> Vec<Detail> {
    demo_on(data, cfg!(windows))
}

/// Made-up sessions for the page's tests and the screenshots: two games over two weeks, one cut short, and Example
/// Racing 4 running now. With `windows`, as a PC whose frames Windows counts records them: Example Racing 4 with
/// frame rates, Example Quest II from while they were switched off. Without, as Linux does: no frame rates at all.
/// Returns each one's graphs (the page shows them from memory: nothing is saved or read).
#[cfg(test)]
pub fn demo_on(data: &mut crate::sampler::Shared, windows: bool) -> Vec<Detail> {
    use crate::sampler::Throttle;
    let (now, today) = (crate::tune::unix_now(), crate::sys::local_time());
    let day = crate::history::day_number(today[0], today[1], today[2]);
    let hw = |driver: &str, kernel: &str| Hw { cpu: "Example Core i7-12700K".into(), gpu: "Example Radeon RX 7900 XTX".into(), driver: driver.into(), vbios: "113-EXAMPLE-001".into(), board: "Example Z690 Board".into(), bios: "F22".into(), os: "ExampleOS 3.7".into(), kernel: kernel.into() };
    // a reading's graph: a level with a slow swell and a little wobble
    let wave = |level: f32, swing: f32, seed: usize| -> Vec<Option<f32>> { (0..120).map(|i| Some(level + swing * ((i + seed * 7) as f32 / 9.0).sin() + ((i * 13 + seed) % 5) as f32 * swing * 0.06)).collect() };
    let mut details = Vec::new();
    let mut session = |n: usize, game: (&str, &str, &str), days_ago: i64, hour: u32, mins: u64, fps: Option<f32>, hot: f32| -> Session {
        let (y, mo, d) = crate::history::date_of(day - days_ago);
        let start = now.saturating_sub(days_ago as u64 * 86400 + 3600 * 3 + n as u64 * 600);
        let levels = [("gpu_use", 96.0, 3.0), ("gpu_clock", 2540.0, 60.0), ("gpu_mem_clock", 2700.0, 0.0), ("gpu_temp", hot - 16.0, 3.0), ("gpu_hot", hot, 4.0), ("gpu_mem_temp", hot - 6.0, 2.0), ("gpu_w", 305.0, 25.0), ("gpu_fan", 1650.0, 120.0), ("gpu_fan_pct", 58.0, 5.0), ("vram", 11.2, 0.8), ("cpu_use", 38.0, 9.0), ("cpu_clock", 4650.0, 150.0), ("cpu_temp", 71.0, 5.0), ("cpu_hot", 78.0, 6.0), ("cpu_w", 96.0, 14.0), ("ram", 14.6, 0.9), (CORE, 88.0, 8.0)];
        let fps = fps.filter(|_| windows);
        let mut detail = Detail { id: start, step: (mins * 60 / 120).max(1) as u32, ..Default::default() };
        let mut stats = BTreeMap::new();
        for (i, (key, level, swing)) in levels.into_iter().enumerate() {
            detail.traces.insert(key.to_string(), wave(level, swing, n + i));
            stats.insert(key.to_string(), Stat { min: level - swing * 1.2, avg: level, max: level + swing * 1.3, n: (mins * 60) as u32 });
        }
        if let Some(fps) = fps {
            detail.traces.insert(FPS.into(), wave(fps, fps * 0.08, n));
            stats.insert(FPS.into(), Stat { min: fps * 0.7, avg: fps, max: fps * 1.15, n: (mins * 60) as u32 });
            // most frames near the average, a few slow ones
            for i in 0..6000u32 {
                detail.frames.add(1000.0 / fps * (0.9 + (i % 11) as f32 * 0.02) * if i % 400 == 0 { 2.6 } else { 1.0 });
            }
        }
        let s = Session {
            id: start,
            game: game.0.into(),
            name: game.1.into(),
            exe: game.2.into(),
            start,
            end: start + mins * 60,
            when: [y, mo, d, hour, (n as u32 * 17) % 60, 0],
            samples: (mins * 60) as u32,
            stats,
            // twenty threads: a few carry the game, the rest idle along
            cores: (0..20).map(|c| Some((80.0 - c as f32 * 3.6 + ((c * 7 + n) % 5) as f32 * 1.5).max(4.0))).collect(),
            fps: detail.frames.stats(),
            fps_why: if fps.is_some() { FpsWhy::Ran } else if windows { FpsWhy::Off } else { FpsWhy::Linux },
            held: [Held { can: why::THERMAL | why::POWER, why: 0, secs: Some(0.0), ..Default::default() }, Held { can: why::THERMAL | why::POWER, why: if hot > 100.0 { why::THERMAL } else { 0 }, secs: Some(if hot > 100.0 { 214.0 } else { 0.0 }), ..Default::default() }],
            thermal_s: Some(0.0),
            drive: "Example SSD 2TB".into(),
            read_bytes: Some(18_400_000_000 + n as u64 * 900_000_000),
            write_bytes: Some(640_000_000),
            hw: if days_ago > 5 { hw("amdgpu 6.17", "6.17.4-example") } else { hw("amdgpu 6.18", "6.18.2-example") },
            labels: ["Balanced".into(), if days_ago > 5 { "Stock".into() } else { "Quiet undervolt".into() }],
            display: "3840×2160 @ 144 Hz".into(),
            ..Default::default()
        };
        details.push(detail);
        s
    };
    let (racing, quest) = (("example-racing-4", "Example Racing 4", "racing.exe"), ("example-quest-ii", "Example Quest II", "quest.x86_64"));
    let mut list = vec![
        session(1, racing, 13, 20, 95, Some(118.0), 104.0),
        session(2, quest, 11, 19, 142, None, 88.0),
        session(3, racing, 9, 21, 61, Some(121.0), 96.0),
        session(4, quest, 6, 18, 33, None, 86.0),
        session(5, racing, 3, 20, 124, Some(133.0), 91.0),
        session(6, quest, 2, 22, 48, None, 87.0),
        session(7, racing, 1, 19, 77, Some(136.0), 90.0),
    ];
    list[3].cut_short = true;
    // running now, for forty minutes
    let mut live = session(8, racing, 0, today[3], 40, Some(134.0), 92.0);
    (live.start, live.end, live.when) = (now.saturating_sub(40 * 60), now, [today[0], today[1], today[2], today[3], today[4], 0]);
    let detail = details.pop().unwrap();
    let playing = Playing { id: live.game.clone(), name: live.name.clone(), exe: live.exe.clone(), start: live.start, seen: now, when: live.when };
    let mut open = Live::new(&playing, &live.labels, live.tune_ids, live.id);
    (open.points, open.detail) = (120, Detail { id: live.id, ..detail });
    open.s = Session { id: open.s.id, fps: None, ..live };
    data.info.cpu_name = "Example Core i7-12700K".into();
    data.info.gpu_name = "Example Radeon RX 7900 XTX".into();
    (data.now.cpu_thr, data.now.gpu_thr) = (Throttle { can: why::THERMAL | why::POWER, now: 0 }, Throttle { can: why::THERMAL | why::POWER, now: 0 });
    for (i, v) in [(m::GPU_USE, 97.0), (m::GPU_EDGE, 74.0), (m::GPU_HOT, 91.0), (m::GPU_W, 311.0), (m::CPU_USE, 41.0), (m::CPU_TEMP, 72.0), (m::CPU_W, 98.0), (m::RAM, 14.8), (m::VRAM, 11.4)] {
        data.now.v[i] = v;
    }
    data.sessions = Recorder { open: vec![open], list, ..Default::default() };
    details
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::Game;
    use crate::sampler::{Core, Disk, DiskStat, Throttle};

    fn close(a: f32, b: f32, pct: f32) -> bool {
        (a - b).abs() <= b.abs() * pct / 100.0
    }

    #[test]
    fn frame_rates_from_known_frame_times() {
        // a steady 100 FPS: the average is exact, the percentiles within a bucket's half width
        let mut h = Hist::default();
        (0..1000).for_each(|_| h.add(10.0));
        let s = h.stats().unwrap();
        assert_eq!((s.frames, s.avg), (1000, 100.0));
        assert!(close(s.p50_ms, 10.0, 1.5) && close(s.p99_ms, 10.0, 1.5) && close(s.low1.unwrap(), 100.0, 1.5), "{s:?}");
        assert_eq!(s.low01, None, "0.1% of 1000 frames is one frame: not said");

        // 980 frames at 10 ms and 20 at 40 ms: 1000 frames in 10.6 s, and the slowest 1% all took 40 ms
        let mut h = Hist::default();
        (0..980).for_each(|_| h.add(10.0));
        (0..20).for_each(|_| h.add(40.0));
        let s = h.stats().unwrap();
        assert!(close(s.avg, 1000.0 * 1000.0 / 10_600.0, 0.01), "{s:?}");
        assert!(close(s.p50_ms, 10.0, 1.5) && close(s.p95_ms, 10.0, 1.5) && close(s.p99_ms, 40.0, 1.5) && close(s.low1.unwrap(), 25.0, 1.5), "{s:?}");

        // 9989 frames at 5 ms and 11 at 100 ms: the 1% low doesn't see them, the 0.1% low does
        let mut h = Hist::default();
        (0..9989).for_each(|_| h.add(5.0));
        (0..11).for_each(|_| h.add(100.0));
        let s = h.stats().unwrap();
        assert!(close(s.low1.unwrap(), 200.0, 1.5) && close(s.low01.unwrap(), 10.0, 1.5) && close(s.p999_ms, 100.0, 1.5), "{s:?}");
        assert!(close(s.avg, 10_000.0 * 1000.0 / (9989.0 * 5.0 + 1100.0), 0.01));

        // 1, 2, …, 100 ms once each: the median is 50 ms, the 95th percentile 95 ms
        let mut h = Hist::default();
        (1..=100).for_each(|ms| h.add(ms as f32));
        assert!(close(h.percentile(0.5).unwrap(), 50.0, 1.5) && close(h.percentile(0.95).unwrap(), 95.0, 1.5) && close(h.percentile(1.0).unwrap(), 100.0, 1.5));
        assert!(close(h.stats().unwrap().avg, 1000.0 / 50.5, 0.01));
        assert_eq!(h.stats().unwrap().low1, None, "too few frames for a 1% low");

        // no frames: no figures at all, never zero
        assert_eq!((Hist::default().stats(), Hist::default().percentile(0.99)), (None, None));
        // frames outside the buckets still count, in the first and the last
        let mut h = Hist::default();
        [0.01, 0.0, 5000.0, f32::MAX].into_iter().for_each(|ms| h.add(ms));
        assert_eq!((h.b[0], h.b[BUCKETS - 1], h.n), (2, 2, 4));
        // every bucket's middle falls in that bucket, and the edges are where the comment says
        assert!((0..BUCKETS).all(|i| bucket(bucket_ms(i)) == i));
        assert_eq!((bucket(0.5), bucket(0.51), bucket(499.0), bucket(16.67)), (0, 0, 239, 121));
    }

    #[test]
    fn the_frame_counters_state_is_filed_honestly() {
        use crate::fps::{DENIED, NOT_SET_UP, RUNNING};
        assert_eq!(fps_why(true, NOT_SET_UP, 0), FpsWhy::Linux);
        assert_eq!((fps_why(false, RUNNING, RUNNING), fps_why(false, NOT_SET_UP, 0)), (FpsWhy::Off, FpsWhy::Off));
        assert_eq!(fps_why(true, 0, 0), FpsWhy::Waiting);
        assert_eq!(fps_why(true, RUNNING, DENIED), FpsWhy::Ran, "what it is now counts over what it was");
        assert_eq!(fps_why(true, 0, DENIED), FpsWhy::Denied, "stopped since: how the last try went");
        assert_eq!((fps_why(true, DENIED, RUNNING), fps_why(true, 1450, 0)), (FpsWhy::Denied, FpsWhy::Failed(1450)));
    }

    #[test]
    fn a_games_frames_are_its_busiest_programs() {
        // at 1000 ticks a second. Program 7 is the game, 8 its launcher's window, 9 never draws
        let rings: BTreeMap<u32, Vec<i64>> = [(7, vec![100, 110, 120, 130]), (8, vec![50, 150])].into();
        let rings = &rings;
        let since = |upto: i64| move |pid: u32, after: i64| rings.get(&pid).map(|r| crate::fps::newer(r, after).iter().copied().filter(|t| *t <= upto).collect()).unwrap_or_default();
        let mut last = BTreeMap::new();
        // the first look counts nothing: it marks where each program's frames are counted from
        assert_eq!(new_frames(&[7, 8, 9], &mut last, since(110), 1000), Vec::<f32>::new());
        assert_eq!(last, BTreeMap::from([(7, 110), (8, 50)]));
        assert_eq!(new_frames(&[7, 8, 9], &mut last, since(200), 1000), [10.0, 10.0], "the game's two frames, not the launcher's one");
        assert_eq!(last, BTreeMap::from([(7, 130), (8, 150)]));
        assert_eq!(new_frames(&[7, 8, 9], &mut last, since(200), 1000), Vec::<f32>::new(), "nothing new, nothing counted twice");
    }

    #[test]
    fn a_launchers_burst_isnt_the_games() {
        // the game at 60 FPS and its launcher at 10, a sample a second, 70 frames at a time
        let mut main = Main::default();
        let burst = |fps: u32, look: u32| if (look * fps) / 70 > ((look - 1) * fps) / 70 { vec![1000.0 / fps as f32; 70] } else { Vec::new() };
        let counted: Vec<f32> = (1..=120).flat_map(|i| main.pick("a", vec![(8, burst(10, i)), (7, burst(60, i))])).collect();
        assert!(counted.len() > 6900 && counted.iter().all(|ms| *ms < 17.0), "{}", counted.len());
        // the launcher drew first, alone and for long: the game takes over, and for good
        let mut main = Main::default();
        (1..=300).for_each(|i| assert_eq!(main.pick("a", vec![(8, burst(60, i))]), burst(60, i)));
        let after: Vec<Vec<f32>> = (1..=60).map(|i| main.pick("a", vec![(8, Vec::new()), (7, burst(100, i))])).collect();
        assert!((20..60).all(|i| after[i] == burst(100, i as u32 + 1)));
        assert!(main.pick("a", Vec::new()).is_empty());
    }

    #[test]
    fn a_shared_folders_game_gets_its_programs_from_steams_reaper() {
        let reaper = |pid, app| Running { pid, name: "reaper".into(), steam_app: Some(app), ..Default::default() };
        let procs = [reaper(1, 1001), running(2, "/games/Shared/hl"), reaper(3, 9), running(4, "/usr/bin/tool"), running(5, "/usr/bin/desktop")];
        let mut found = vec![Found { id: "a".into(), name: "A".into(), exe: String::new(), dir: PathBuf::new(), pids: vec![1], only_helpers: false }];
        adopt(&mut found, &procs, |reapers, rest| {
            assert_eq!((reapers, rest), (&[1][..], &[2, 4, 5][..]), "a game that isn't in the library has nothing to add to");
            vec![(2, 1)]
        });
        assert_eq!(found[0].pids, [1, 2]);
    }

    fn library() -> Library {
        let game = |id: &str, name: &str, dir: &str, steam_app, exe: Option<&str>| Game { id: id.into(), name: name.into(), dir: dir.into(), steam_app, exe: exe.map(PathBuf::from), ..Default::default() };
        // (filled this way so the test builds whatever else the library keeps beside its games)
        let mut lib = Library::default();
        lib.games.extend([game("racing", "Example Racing 4", "/games/Example Racing 4", Some(1001), Some("/games/Example Racing 4/bin/racing")), game("quest", "Example Quest II", "/games/Example Quest II", None, None), game("tactics", "Example Tactics", "/games/Example Tactics", Some(1003), None)]);
        lib
    }

    fn running(pid: u32, exe: &str) -> Running {
        Running { pid, name: exe.rsplit('/').next().unwrap().into(), exe: Some(exe.into()), ..Default::default() }
    }

    #[test]
    fn running_programs_are_matched_to_library_games() {
        let lib = library();
        let reaper = |pid, app| Running { pid, name: "reaper".into(), steam_app: Some(app), ..Default::default() };
        let own = Path::new("/opt/cinder/cinder");
        let ids = |procs: &[Running]| matched(procs, &lib, Some(own), None).into_iter().map(|f| (f.id, f.pids)).collect::<Vec<_>>();
        // Steam's reaper, the game it started, the game's launcher and its crash handler: one game
        let procs = [reaper(10, 1001), running(11, "/games/Example Racing 4/launcher"), running(12, "/games/Example Racing 4/bin/racing"), running(13, "/games/Example Racing 4/UnityCrashHandler64.exe"), running(20, "/usr/bin/editor")];
        assert_eq!(ids(&procs), [("racing".to_string(), vec![10, 11, 12, 13])]);
        let found = matched(&procs, &lib, Some(own), None);
        assert_eq!((found[0].name.as_str(), found[0].exe.as_str(), found[0].dir.as_path()), ("Example Racing 4", "racing", Path::new("/games/Example Racing 4")));
        // two games at once are two; a reaper for an app the library doesn't have is nothing
        assert_eq!(ids(&[reaper(10, 1001), running(30, "/games/Example Quest II/quest.x86_64"), reaper(40, 4000000001)]), [("racing".to_string(), vec![10]), ("quest".to_string(), vec![30])]);
        // a Windows game under Wine whose path couldn't be mapped goes by its working folder
        let wine = Running { pid: 50, name: "tactics.exe".into(), exe: None, cwd: Some("/games/Example Tactics/bin".into()), steam_app: None };
        assert_eq!(ids(&[wine]), [("tactics".to_string(), vec![50])]);
        // a crash reporter left behind, an installer of what the game needs: the game isn't running
        for alone in ["/games/Example Quest II/UnityCrashHandler64.exe", "/games/Example Quest II/redist/VC_redist.x64.exe", "/games/Example Quest II/CrashReportClient", "/games/Example Quest II/unins000.exe"] {
            assert!(ids(&[running(60, alone)]).is_empty(), "{alone}");
        }
        // Cinder's stress test is a second copy of Cinder: never a game, even with Cinder kept in a game's folder
        let mut lib = Library::default();
        lib.games.push(Game { id: "tools".into(), name: "Example Tools".into(), dir: "/opt/cinder".into(), ..Default::default() });
        assert!(matched(&[running(70, "/opt/cinder/cinder"), running(71, "/opt/cinder/cinder")], &lib, Some(own), None).is_empty());
        assert_eq!(matched(&[running(72, "/opt/cinder/other")], &lib, Some(own), None).len(), 1);
        // Roblox: its crash handler, listed first, doesn't name the session; Studio, in the same folder, isn't the game
        let mut lib = Library::default();
        lib.games.push(Game { id: "roblox:player".into(), name: "Roblox".into(), dir: "/games/Roblox".into(), source: crate::games::Source::Roblox, ..Default::default() });
        let of = |procs: &[Running]| matched(procs, &lib, None, None).into_iter().map(|f| (f.exe, f.pids)).collect::<Vec<_>>();
        assert_eq!(of(&[running(80, "/games/Roblox/v1/RobloxCrashHandler.exe"), running(81, "/games/Roblox/v1/RobloxPlayerBeta.exe"), running(82, "/games/Roblox/v1/RobloxStudioBeta.exe")]), [("RobloxPlayerBeta.exe".to_string(), vec![80, 81])]);
        assert!(of(&[running(82, "/games/Roblox/v1/RobloxStudioBeta.exe")]).is_empty());
        // Minecraft: on Windows the launcher's console Java is a server or a tool; on Linux both go by one name
        let mut lib = Library::default();
        lib.games.push(Game { id: "minecraft:java".into(), name: "Minecraft".into(), dir: "/games/runtime".into(), source: crate::games::Source::Minecraft, ..Default::default() });
        let played = |file: &str| {
            let p = Running { pid: 90, name: file.into(), exe: Some(format!("/games/runtime/jre/bin/{file}").into()), ..Default::default() };
            !matched(&[p], &lib, None, None).is_empty()
        };
        assert_eq!((played("javaw"), played("java")), (true, !cfg!(windows)));
        assert!(helper("crashpad_handler") && helper("BEService.exe") && !helper("racing.exe") && !helper("launcher"));
        // what a throttling event is tagged with before a session is open (or with recording off): the library
        // game that is seen, else a game Steam started that the library doesn't have; a helper alone, or nothing
        let lib = library();
        let tag = |procs: &[Running]| seen_game(procs, &matched(procs, &lib, Some(own), None), &lib);
        assert_eq!(tag(&[running(20, "/usr/bin/editor"), reaper(40, 4000000001), running(30, "/games/Example Quest II/quest.x86_64")]).as_deref(), Some("Example Quest II"));
        assert_eq!(tag(&[reaper(10, 1001)]).as_deref(), Some("Example Racing 4"));
        assert_eq!(tag(&[running(20, "/usr/bin/editor"), reaper(40, 4000000001)]).as_deref(), Some("Steam game 4000000001"));
        assert_eq!((tag(&[running(20, "/usr/bin/editor"), running(60, "/games/Example Quest II/UnityCrashHandler64.exe")]), tag(&[])), (None, None));
        // a hidden game gets no session, but it is still what was running: by its name, not its number
        let mut lib = library();
        lib.games.push(Game { id: "arcade".into(), name: "Example Arcade".into(), steam_app: Some(77), hidden: true, ..Default::default() });
        let procs = [reaper(41, 77)];
        let found = matched(&procs, &lib, Some(own), None);
        assert_eq!((found.len(), seen_game(&procs, &found, &lib).as_deref()), (0, Some("Example Arcade")));
    }

    #[cfg(windows)] // on Linux Steam's reaper names the game, and a program in a shared folder names none
    #[test]
    fn of_several_steam_games_in_one_folder_the_one_steam_runs_counts() {
        let game = |id: &str, dir: &str, app, hidden| Game { id: id.into(), name: id.into(), dir: dir.into(), steam_app: Some(app), hidden, ..Default::default() };
        let mut lib = Library::default();
        lib.games = vec![game("life", "/games/Example Engine", 70, false), game("strike", "/games/Example Engine", 10, false), game("quest", "/games/Example Quest", 80, false)];
        let procs = [running(1, "/games/Example Engine/engine")];
        let ids = |lib: &Library, steam| matched(&procs, lib, None, steam).into_iter().map(|f| f.id).collect::<Vec<_>>();
        assert_eq!((ids(&lib, Some(10)), ids(&lib, Some(70))), (vec!["strike".to_string()], vec!["life".to_string()]));
        // Steam names none, a game from elsewhere, or one the library doesn't have: the first by name
        assert_eq!([None, Some(80), Some(99)].map(|s| ids(&lib, s)), [["life"], ["life"], ["life"]]);
        lib.games[1].hidden = true;
        assert!(ids(&lib, Some(10)).is_empty(), "a hidden game's programs are nobody's");
    }

    #[test]
    fn programs_offered_for_adding_by_hand() {
        let mut lib = library();
        // a hidden game, and two Steam games in one folder: no session goes by their programs' paths
        let game = |id: &str, dir: &str, steam_app, hidden| Game { id: id.into(), name: id.into(), dir: dir.into(), steam_app, hidden, ..Default::default() };
        lib.games.extend([game("arcade", "/games/Example Arcade", None, true), game("strike", "/games/Example Engine", Some(10), false), game("life", "/games/Example Engine", Some(70), false)]);
        let own = Path::new("/home/alex/apps/cinder");
        let procs = [
            running(1, "/home/alex/Games/Example Indie/indie.x86_64"),
            running(2, "/home/alex/Games/Example Indie/indie.x86_64"),
            running(3, "/usr/bin/editor"),
            running(4, "/games/Example Quest II/quest.x86_64"),
            running(5, "/home/alex/apps/cinder"),
            running(6, "/home/alex/prefix/drive_c/windows/system32/services.exe"),
            running(7, "/home/alex/prefix/drive_c/Games/Example Arena/Arena.exe"),
            Running { pid: 8, name: "reaper".into(), steam_app: Some(1001), ..Default::default() },
            Running { pid: 9, name: "lost.exe".into(), exe: None, cwd: Some("/tmp".into()), steam_app: None },
            running(10, "/games/Example Arcade/arcade"),
            running(11, "/games/Example Engine/engine"),
        ];
        let found = matched(&procs, &lib, Some(own), None);
        assert!(!found.iter().any(|f| f.id == "arcade"), "a hidden game is ignored");
        let offered: Vec<(u32, String)> = offered(&procs, &found, &lib, Some(own)).into_iter().map(|s| (s.pid, s.name)).collect();
        // one line a program file, by name; no system programs, nothing a library game claims, not Cinder itself;
        // nothing the library has without claiming it either: adding it would be refused
        assert_eq!(offered, [(7, "Arena.exe".to_string()), (1, "indie.x86_64".to_string())]);
        for (path, system) in [(r"C:\Windows\System32\svchost.exe", true), (r"c:\windows\explorer.exe", true), (r"D:\Games\Example\game.exe", false), ("/usr/lib/firefox/firefox", true), ("/var/lib/flatpak/app/org.example.App/x86_64/stable/1f/files/bin/example", true), ("/home/alex/Games/x", false), ("/tmp/.mount_ExamplXyZ123/usr/bin/example", true), ("/home/alex/Applications/Example.AppImage", false), ("", false)] {
            assert_eq!(system_path(path), system, "{path}");
        }
        assert_eq!((drive_letter(r"d:\Games\Example").as_deref(), drive_letter(r"\\?\C:\x").as_deref(), drive_letter(r"\\server\share\x"), drive_letter("")), (Some("D:\\"), Some("C:\\"), None, None));
    }

    /// A machine fed passes 5 s apart from a list of (game ids seen); returns which sessions were open after each.
    fn run(m: &mut Machine, from: f64, passes: &[&[&str]]) -> Vec<Vec<(String, u64, u64)>> {
        let found = |id: &str| Found { id: id.into(), name: format!("Example {id}"), exe: format!("{id}.exe"), dir: PathBuf::new(), pids: vec![1], only_helpers: false };
        passes.iter().enumerate().map(|(i, seen)| {
            let t = from + i as f64 * 5.0;
            m.step(t, 1_000_000 + t as u64, [2026, 1, 2, 3, 4, 5], &seen.iter().map(|id| found(id)).collect::<Vec<_>>());
            m.playing().into_iter().map(|p| (p.id, p.start - 1_000_000, p.seen - 1_000_000)).collect()
        })
        .collect()
    }

    #[test]
    fn sessions_open_and_end_after_fifteen_seconds() {
        let a = |start, seen| vec![("a".to_string(), start, seen)];
        let none = Vec::<(String, u64, u64)>::new();
        // seen at 0, 5, 10: not yet. At 15 it has been there for 15 s: open, and it started when first seen
        let mut m = Machine::default();
        let got = run(&mut m, 0.0, &[&["a"], &["a"], &["a"], &["a"], &["a"], &[], &[], &["a"], &[], &[], &[], &[]]);
        assert_eq!(got[..5], [none.clone(), none.clone(), none.clone(), a(0, 15), a(0, 20)]);
        // gone for two passes and back (a restart, a loading screen that swaps programs): the same session
        assert_eq!(got[5..8], [a(0, 20), a(0, 20), a(0, 35)]);
        // gone at 40, 45: still open, ending is not decided. At 50 it has been gone 15 s: ended, at 35 where it was last seen
        assert_eq!(got[8..], [a(0, 35), a(0, 35), none.clone(), none.clone()]);

        // seen, with no session yet: samples are kept back for it until it opens
        let mut m = Machine::default();
        assert!(!m.waiting());
        run(&mut m, 0.0, &[&["a"]]);
        assert!(m.waiting());
        run(&mut m, 5.0, &[&["a"], &["a"], &["a"]]);
        assert!(!m.waiting() && m.playing().len() == 1);

        // a launcher's splash: there for 10 s, then gone. Never a session, and the next sighting starts from nothing
        let mut m = Machine::default();
        let got = run(&mut m, 0.0, &[&["a"], &["a"], &["a"], &[], &["a"], &["a"], &["a"], &["a"]]);
        assert_eq!(got[..7], vec![none.clone(); 7][..]);
        assert_eq!(got[7], a(20, 35));

        // two games at once are two sessions, each with its own start and end
        let mut m = Machine::default();
        let got = run(&mut m, 0.0, &[&["a"], &["a", "b"], &["a", "b"], &["a", "b"], &["a", "b"], &["b"], &["b"], &["b"], &["b"]]);
        assert_eq!(got[3], a(0, 15));
        assert_eq!(got[4], [("a".to_string(), 0, 20), ("b".to_string(), 5, 20)]);
        assert_eq!(got[6], [("a".to_string(), 0, 20), ("b".to_string(), 5, 30)]);
        assert_eq!(got[7], [("b".to_string(), 5, 35)], "a ended, where it was last seen; b goes on");

        // the PC slept: the next pass is minutes later. What was open ended when it was last seen, and the game
        // that is still there starts a new session after its own 15 s
        let mut m = Machine::default();
        run(&mut m, 0.0, &[&["a"], &["a"], &["a"], &["a"]]);
        let got = run(&mut m, 600.0, &[&["a"], &["a"], &["a"], &["a"]]);
        assert_eq!(got, [none.clone(), none.clone(), none.clone(), a(600, 615)]);
        // the same when only the calendar clock jumped (suspend on Linux stops the steady clock)
        let mut m = Machine::default();
        run(&mut m, 0.0, &[&["a"], &["a"], &["a"], &["a"]]);
        m.step(20.0, 1_009_000, [2026, 1, 2, 3, 4, 5], &[]);
        assert!(m.tracks.is_empty());
    }

    #[test]
    fn a_look_goes_by_the_recording_switch() {
        // `scanned` with `began` just now: the next process pass is 5 s away, so this PC's programs are never read
        let detector = |open| {
            let track = Track { name: "Example a".into(), exe: "a.exe".into(), when: [2026, 1, 2, 3, 4, 5], first: (0.0, 1000), last: (0.0, 1000), open };
            Detector { on: true, began: Some(Instant::now()), scanned: Some(0.0), machine: Machine { tracks: [("a".to_string(), track)].into(), at: Some((0.0, 1000)) }, found: vec![Found { id: "a".into(), name: "Example a".into(), exe: "a.exe".into(), dir: PathBuf::new(), pids: vec![1], only_helpers: false }], stamps: BTreeMap::from([(1, 100)]), ..Default::default() }
        };
        let ctl = Control::new(1000, None, false);
        assert!(!ctl.games_record.load(Relaxed));
        // recording was switched off with a session open: every session ends with this look, and nothing is followed
        let mut d = detector(true);
        let pass = d.tick(&ctl);
        assert_eq!((pass.scan, pass.early, pass.frames.len()), (Some(Vec::new()), 0, 0));
        assert!(!d.on && d.machine.tracks.is_empty() && d.found.is_empty() && d.stamps.is_empty());
        // said once: the looks after it have nothing new, and keep no samples back
        let pass = d.tick(&ctl);
        assert_eq!((pass.scan, pass.early), (None, 0));
        // switched on: samples are kept back only while a game is seen that has no session yet
        ctl.games_record.store(true, Relaxed);
        let (waiting, playing) = (detector(false).tick(&ctl), detector(true).tick(&ctl));
        assert!(waiting.scan.is_none() && waiting.early > 1000 && playing.scan.is_none() && playing.early == 0);
    }

    fn sample(t: f64) -> Sample {
        let mut s = Sample { t, ..Default::default() };
        for (i, v) in [(m::GPU_USE, 90.0), (m::GPU_EDGE, 70.0), (m::CPU_USE, 40.0), (m::RAM, 12.0)] {
            s.v[i] = v;
        }
        s
    }

    fn playing(id: &str, start: u64, seen: u64) -> Playing {
        Playing { id: id.into(), name: format!("Example {id}"), exe: format!("{id}.exe"), start, seen, when: [2026, 1, 2, 3, 4, 5] }
    }

    /// The fingerprints of the tune these sessions run on.
    const TUNE: [u64; 2] = [1, 2];

    fn scan(open: &[Playing]) -> Pass {
        Pass { scan: Some(open.to_vec()), ..Default::default() }
    }

    #[test]
    fn a_session_keeps_what_was_reported_and_only_that() {
        let labels = ["Balanced".to_string(), "Stock".to_string()];
        let info = Info { cpu_name: "Example CPU".into(), gpu_name: "Example GPU".into(), gpu_driver: "example 1.0".into(), kernel: "6.1-example".into(), disks: vec![Disk { name: "sda".into(), model: "Example HDD".into(), key: "k-hdd".into(), ..Default::default() }, Disk { name: "nvme0n1".into(), model: "Example SSD".into(), key: "k-ssd".into(), ..Default::default() }], ..Default::default() };
        let mut r = Recorder::default();
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        assert_eq!((r.open.len(), r.open[0].s.id, r.open[0].s.labels.clone()), (1, 1000, labels.clone()));
        r.pass(Pass { facts: vec![Facts { id: "a".into(), display: "2560×1440 @ 165 Hz".into(), drive: Some("nvme0n1".into()) }], fps: FpsWhy::Ran, ..Default::default() }, &labels, TUNE);
        for i in 0..10u64 {
            let mut s = sample(100.0 + i as f64);
            s.v[m::GPU_EDGE] = 70.0 + i as f32;
            s.cores = vec![Core { usage: 20.0, ..Default::default() }, Core { usage: 50.0 + i as f32, ..Default::default() }, Core { usage: f32::NAN, ..Default::default() }];
            // the processor reports its reasons and is held back for 3 of the 9 seconds; the graphics card reports none
            s.cpu_thr = Throttle { can: why::THERMAL | why::POWER, now: if (4..7).contains(&i) { why::POWER } else { 0 } };
            s.cpu_throttle_ms = Some(5000 + i * 100);
            s.disk_stat = vec![DiskStat { read_bytes: Some(1 << 40), write_bytes: Some(1 << 40), ..Default::default() }, DiskStat { read_bytes: Some(1000 + i * 500), write_bytes: None, ..Default::default() }];
            if i >= 5 {
                r.pass(Pass { frames: vec![("a".into(), vec![10.0; 100]), ("other".into(), vec![1.0; 9])], fps: FpsWhy::Ran, ..Default::default() }, &labels, TUNE);
            }
            r.feed(&s, &info);
        }
        let live = &r.open[0];
        let stat = |key: &str| live.s.stat(key);
        assert_eq!(stat("gpu_temp"), Some(Stat { min: 70.0, avg: 74.5, max: 79.0, n: 10 }));
        assert_eq!((stat("gpu_use").map(|s| s.avg), stat(CORE).map(|s| (s.min, s.max))), (Some(90.0), Some((50.0, 59.0))));
        // each core's average over the ten samples; the one that never reported has none, which is not 0%
        assert_eq!(live.s.cores, [Some(20.0), Some(54.5), None]);
        // five samples had frames: 100 frames in a second each
        assert_eq!(stat(FPS), Some(Stat { min: 100.0, avg: 100.0, max: 100.0, n: 5 }));
        assert_eq!((live.detail.frames.n, live.summary().fps.map(|f| f.avg)), (500, Some(100.0)));
        // never reported: absent, not zero
        assert_eq!((stat("gpu_hot"), stat("gpu_w"), stat("cpu_temp"), stat("gpu_fan")), (None, None, None, None));
        assert_eq!(live.s.held, [Held { can: why::THERMAL | why::POWER, why: why::POWER, secs: Some(3.0), of: 9.0 }, Held::default()]);
        assert_eq!(live.s.thermal_s, Some(0.9));
        // the game's drive, found by name and then by key: 9 × 500 bytes read; this system has no write counter
        assert_eq!((live.s.drive.as_str(), live.s.read_bytes, live.s.write_bytes), ("Example SSD", Some(4500), None));
        assert_eq!((live.s.hw.cpu.as_str(), live.s.hw.driver.as_str(), live.s.display.as_str(), live.s.samples), ("Example CPU", "example 1.0", "2560×1440 @ 165 Hz", 10));
        // the graphs: a point a sample so far, each reading's row as long as the others once filed
        let d = live.graphs();
        assert_eq!((d.step, d.traces["gpu_temp"].len(), d.traces["gpu_temp"][9], d.traces[FPS][..6].to_vec()), (1, 10, Some(79.0), vec![None, None, None, None, None, Some(100.0)]));
        assert!(!d.traces.contains_key("gpu_hot"));

        // the tune in use is saved as a preset: another name for the same settings isn't another tune. Nor is a tune
        // file that can't be read just now
        r.pass(Pass::default(), &["Balanced".to_string(), "Quiet".to_string()], TUNE);
        r.pass(Pass::default(), &Default::default(), [0; 2]);
        assert!(!r.open[0].s.retuned && r.open[0].s.tune_ids == TUNE);
        // the drives change places and the tune changes under the same name: the drive is still found, the session
        // says it was retuned
        let moved = Info { disks: vec![info.disks[1].clone()], ..Default::default() };
        let mut s = sample(110.0);
        s.disk_stat = vec![DiskStat { read_bytes: Some(1000 + 9 * 500 + 700), write_bytes: None, ..Default::default() }];
        r.pass(Pass::default(), &labels, [TUNE[0], 3]);
        r.feed(&s, &moved);
        assert_eq!((r.open[0].s.read_bytes, r.open[0].s.retuned, r.open[0].s.fps_why), (Some(5200), true, FpsWhy::Ran));
        // a gap between samples (the PC slept) counts as ten seconds at most, as in a stress test
        let mut s = sample(5000.0);
        s.cpu_thr = Throttle { can: why::POWER, now: why::POWER };
        r.feed(&s, &moved);
        assert_eq!(r.open[0].s.held[0].secs, Some(13.0));

        // the pass no longer follows the game: its session closes where the game was last seen
        r.pass(scan(&[playing("a", 1000, 1200)]), &labels, TUNE);
        r.pass(scan(&[]), &labels, TUNE);
        assert_eq!((r.open.len(), r.list.len(), r.list[0].end, r.list[0].secs(), r.list[0].cut_short), (0, 1, 1200, 200, false));
        assert_eq!(r.list[0].fps.map(|f| f.frames), Some(500));
        // nothing is saved by a recorder that was never given files
        assert!(r.due().is_none());
    }

    #[test]
    fn a_session_keeps_the_loaded_time_apart() {
        let info = Info { gpu_key: "a".into(), disks: vec![Disk { name: "sda".into(), key: "k".into(), model: "Example SSD".into(), kind: "SATA SSD", ..Default::default() }], ..Default::default() };
        let mut r = Recorder::default();
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        r.pass(Pass { facts: vec![Facts { id: "a".into(), display: String::new(), drive: Some("sda".into()) }], ..Default::default() }, &Default::default(), TUNE);
        // ten seconds in a menu, ten in the game, ten of a game that only loads the processor
        for i in 0..30u32 {
            let mut s = sample(i as f64);
            let (gpu, core) = [(20.0, 10.0), (98.0, 40.0), (40.0, 95.0)][i as usize / 10];
            (s.v[m::GPU_USE], s.v[m::GPU_SCLK], s.v[m::CPU_USE], s.v[m::CPU_MHZ], s.v[m::FAN1 + 1]) = (gpu, 1000.0 + gpu, 20.0, 4000.0 + core, 800.0 + core);
            s.cores = vec![Core { usage: core, ..Default::default() }];
            s.gpu_thr = Throttle { can: why::THERMAL | why::POWER, now: if i % 2 == 0 { why::POWER } else { 0 } };
            s.on_battery = Some(i < 15);
            s.disk_stat = vec![DiskStat { r_iops: 100.0, r_ms: if i < 15 { 1.0 } else { 3.0 }, ..Default::default() }];
            r.feed(&s, &info);
        }
        r.pass(scan(&[playing("a", 1000, 1040)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        let s = &r.list[0];
        assert_eq!(s.loaded_s, [10.0, 10.0]);
        let of = |key: &str| s.loaded.get(key).copied();
        assert_eq!((of("gpu_clock"), of("cpu_clock"), of("fan2"), of("fan1")), (Some(1098.0), Some(4095.0), Some(895.0), None), "each part's own loaded time only: {:?}", s.loaded);
        // held back by heat never, by the power limit half the time; the processor says nothing, which is not 0
        assert_eq!((of("gpu_heat"), of("gpu_power"), of("cpu_heat")), (Some(0.0), Some(50.0), None));
        // (the first sample has no time before it: 14 seconds at 1 ms, 15 at 3 ms)
        assert!(s.disk_ops == [2900, 0] && close(s.disk_ms[0].unwrap(), 59.0 / 29.0, 0.1) && s.disk_ms[1].is_none(), "{:?} {:?}", s.disk_ops, s.disk_ms);
        assert!(close(s.battery.unwrap(), 0.5, 0.1) && s.drive_kind == "SATA SSD", "{:?}", s.battery);
        // it survives the file, and a file from before has none of it
        let saved = serde_json::to_vec(&Saved { version: VERSION, sessions: &r.list }).unwrap();
        assert_eq!(parse(&saved).unwrap(), (r.list.clone(), 0));
        let old = parse(br#"{"version":1,"sessions":[{"id":1,"game":"a","start":5}]}"#).unwrap().0.remove(0);
        assert!(old.loaded.is_empty() && old.loaded_s == [0.0; 2] && old.battery.is_none() && !old.new_settings_after);
        // figures a hand-edited file made up are dropped
        let bad = parse(br#"{"version":1,"sessions":[{"id":1,"game":"a","start":5,"loaded":{"gpu_clock":-4,"nonsense":5,"fan3":700},"loaded_s":[-1,20],"disk_ms":[-3,2],"battery":7}]}"#).unwrap().0.remove(0);
        assert_eq!((bad.loaded, bad.loaded_s, bad.disk_ms, bad.battery), (BTreeMap::from([("fan3".to_string(), 700.0)]), [0.0, 20.0], [None, Some(2.0)], None));
    }

    #[test]
    fn the_settings_mark_outlives_its_session() {
        let one = |id: u64, game: &str| Session { id, game: game.into(), start: id, ..Default::default() };
        let mut r = Recorder { list: vec![one(1, "a"), one(2, "b"), one(3, "a"), one(4, "a")], ..Default::default() };
        r.new_settings_after(3, true);
        let marked = |r: &Recorder| r.list.iter().filter(|s| s.new_settings_after).map(|s| s.id).collect::<Vec<_>>();
        assert_eq!((marked(&r), r.dirty_list), (vec![3], true));
        r.forget(|s| s.id == 3);
        assert_eq!(marked(&r), [1], "the game's session before it carries the mark on, not another game's");
        let rev = r.rev;
        r.new_settings_after(1, false);
        assert!(marked(&r).is_empty() && r.rev > rev);
        // nothing older is left to part from
        r.new_settings_after(1, true);
        r.forget(|s| s.id == 1);
        assert!(marked(&r).is_empty() && r.list.len() == 2);
    }

    #[test]
    fn a_session_is_made_of_the_samples_taken_while_its_game_was_seen() {
        let labels = <[String; 2]>::default();
        let mut r = Recorder::default();
        // a sample a second and a pass every five. The game is first seen at 1000, has been there 15 s at 1015 (its
        // session opens), is last seen at 1030 and has been gone 15 s at 1045 (its session closes). The graphics
        // card is at 90 % from the first sighting until two seconds after the last, and at 5 % before and after
        for unix in 990..=1050u64 {
            let mut pass = Pass { early: if (1000..1015).contains(&unix) { unix } else { 0 }, ..Default::default() };
            if unix % 5 == 0 {
                pass.scan = Some(if (1015..1045).contains(&unix) { vec![playing("a", 1000, unix.min(1030))] } else { Vec::new() });
            }
            // frames are counted for an open session: 100 a second, also in the 15 s after the game has gone
            if (1015..1045).contains(&unix) {
                pass.frames = vec![("a".into(), vec![10.0; 100])];
            }
            r.pass(pass, &labels, TUNE);
            let mut s = sample(unix as f64);
            s.v[m::GPU_USE] = if (1000..=1032).contains(&unix) { 90.0 } else { 5.0 };
            r.feed(&s, &Info::default());
            // while it runs the page has every sample so far, the first 15 s included
            if unix == 1020 {
                assert_eq!(r.open[0].s.stat("gpu_use"), Some(Stat { min: 90.0, avg: 90.0, max: 90.0, n: 21 }));
            }
        }
        let done = &r.list[0];
        assert_eq!((r.open.len(), r.list.len(), done.start, done.end, done.samples), (0, 1, 1000, 1030, 31));
        // the samples of 1000 to 1030 and no other: the 15 s before it opened are in, the idle after it ended is not
        assert_eq!(done.stat("gpu_use"), Some(Stat { min: 90.0, avg: 90.0, max: 90.0, n: 31 }));
        assert_eq!(r.details[0].traces["gpu_use"], vec![Some(90.0); 31]);
        // frames: those of 1015 to 1030, 16 seconds of them
        assert_eq!((done.fps.map(|f| f.frames), done.stat(FPS).map(|s| s.n)), (Some(1600), Some(16)));
        // nothing is kept back once no game is waiting for its session
        assert!(r.early.is_empty());
    }

    #[test]
    fn a_session_is_of_one_graphics_card() {
        let card = |key: &str, name: &str| Info { gpu_key: key.into(), gpu_name: name.into(), gpu_driver: format!("{name} driver"), vbios: format!("{name} firmware"), cpu_name: "Example CPU".into(), ..Default::default() };
        let (a, b, gone) = (card("0000:00:02.0", "Card A"), card("0000:01:00.0", "Card B"), Info::default());
        let shot = |t: f64, gpu: f32| {
            let mut s = sample(t);
            METRICS[..GPU_METRICS].iter().for_each(|(_, i)| s.v[*i] = gpu);
            s.gpu_thr = Throttle { can: why::POWER, now: if gpu < 50.0 { why::POWER } else { 0 } };
            s
        };
        let labels = <[String; 2]>::default();
        // the other card is picked while the session is open, and then the first one again
        let mut r = Recorder::default();
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        (0..3).for_each(|i| r.feed(&shot(i as f64, 40.0), &a));
        (3..6).for_each(|i| r.feed(&shot(i as f64, 20.0), &b));
        // every graphics reading is the first card's alone; the rest of the PC's go on through the change
        let own = |s: &Session, n: u32, held: f32| {
            assert_eq!([&s.hw.gpu, &s.hw.driver, &s.hw.vbios, &s.hw.cpu], ["Card A", "Card A driver", "Card A firmware", "Example CPU"]);
            for (key, _) in &METRICS[..GPU_METRICS] {
                assert_eq!(s.stat(key), Some(Stat { min: 40.0, avg: 40.0, max: 40.0, n }), "{key}");
            }
            assert_eq!(s.held[1], Held { can: why::POWER, why: why::POWER, secs: Some(held), of: held });
        };
        own(&r.open[0].s, 3, 2.0);
        assert_eq!((r.open[0].s.samples, r.open[0].s.stat("cpu_use").map(|s| s.n)), (6, Some(6)));
        (6..8).for_each(|i| r.feed(&shot(i as f64, 40.0), &a));
        own(&r.open[0].s, 5, 4.0);
        let d = r.open[0].graphs();
        assert_eq!((d.traces["gpu_temp"].clone(), d.traces["cpu_use"].clone()), (vec![Some(40.0), Some(40.0), Some(40.0), None, None, None, Some(40.0), Some(40.0)], vec![Some(40.0); 8]));
        // its driver goes away and comes back: still the same card, with all it had
        r.feed(&sample(8.0), &gone);
        r.feed(&shot(9.0, 40.0), &a);
        own(&r.open[0].s, 6, 5.0);
        // no card was there when the session opened: it is of the first one that comes
        let mut r = Recorder::default();
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        r.feed(&Sample { v: [f32::NAN; m::N], ..sample(0.0) }, &gone);
        r.feed(&shot(1.0, 40.0), &a);
        own(&r.open[0].s, 1, 1.0);

        // it is picked while the game is seen but has no session yet: the samples kept back are of the first card
        let mut r = Recorder::default();
        for (i, (gpu, info)) in [(40.0, &a), (40.0, &a), (80.0, &b)].into_iter().enumerate() {
            r.pass(Pass { early: 1000 + i as u64, ..Default::default() }, &labels, TUNE);
            r.feed(&shot(i as f64, gpu), info);
        }
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        r.feed(&shot(3.0, 80.0), &b);
        let s = &r.open[0].s;
        assert_eq!((s.hw.gpu.as_str(), s.stat("gpu_temp"), s.held[1].secs), ("Card B", Some(Stat { min: 80.0, avg: 80.0, max: 80.0, n: 2 }), Some(0.0)));
        assert_eq!((s.samples, s.stat("cpu_use").map(|s| s.n)), (4, Some(4)), "the processor's readings are all there");
    }

    #[test]
    fn a_long_sessions_graph_stays_bounded() {
        let mut r = Recorder::default();
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        for i in 0..1000 {
            let mut s = sample(i as f64);
            s.v[m::GPU_EDGE] = i as f32;
            // a reading that appears late, and one that drops out
            s.v[m::GPU_HOT] = if i >= 300 { 80.0 } else { f32::NAN };
            s.v[m::CPU_USE] = if i < 100 { 40.0 } else { f32::NAN };
            r.feed(&s, &Info::default());
        }
        let live = &r.open[0];
        let d = live.graphs();
        // 1000 samples: the 240 points filled up three times, so each point covers 8 samples now
        assert_eq!((d.step, live.points), (8, 125));
        assert!(d.traces.values().all(|row| row.len() == 125), "{:?}", d.traces.iter().map(|(k, r)| (k, r.len())).collect::<Vec<_>>());
        // each point is the average of the samples it covers: 0..8 is 3.5, 8..16 is 11.5
        assert_eq!(d.traces["gpu_temp"][..2], [Some(3.5), Some(11.5)]);
        assert_eq!(d.traces["gpu_temp"][124], Some(995.5));
        // absent stretches stay absent: nothing is filled in
        assert_eq!((d.traces["gpu_hot"][36], d.traces["gpu_hot"][38], d.traces["cpu_use"][12], d.traces["cpu_use"][13]), (None, Some(80.0), Some(40.0), None));
        assert_eq!(live.s.stat("gpu_temp").map(|s| (s.min, s.max, s.n)), Some((0.0, 999.0, 1000)));
    }

    fn store(name: &str) -> (PathBuf, PathBuf, PathBuf, crate::tune::TestDir) {
        let d = crate::tune::TestDir::new(&format!("sessions-{name}"));
        (d.join("game-sessions.json"), d.join("game-sessions-open.json"), d.join("sessions"), d)
    }

    fn load(at: &(PathBuf, PathBuf, PathBuf, crate::tune::TestDir)) -> Recorder {
        Recorder::load_from(at.0.clone(), at.1.clone(), at.2.clone())
    }

    /// Every write that is due, done here and now.
    fn save(r: &mut Recorder) -> bool {
        r.due().map(Due::save).is_some()
    }

    #[test]
    fn a_clean_quit_writes_the_game_in_progress_down() {
        let at = store("quit");
        let labels = <[String; 2]>::default();
        let mut r = load(&at);
        assert!(r.closing().is_none(), "no game running: nothing to write");
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        r.feed(&sample(0.0), &Info::default());
        assert!(save(&mut r));
        // half a minute on, well before the journal's next minute, Cinder is closed
        r.pass(scan(&[playing("a", 1000, 1045)]), &labels, TUNE);
        r.feed(&sample(30.0), &Info::default());
        assert!(!save(&mut r));
        write(r.closing().unwrap());
        flush();
        // the next start has the session as of the quit, filed as cut short: the game went on, the record didn't
        let r = load(&at);
        assert_eq!(r.list.iter().map(|s| (s.game.as_str(), s.end, s.cut_short, s.samples)).collect::<Vec<_>>(), [("a", 1045, true, 2)]);
        assert!(r.open.is_empty() && r.load_error.is_none());
    }

    #[test]
    fn a_game_that_ended_just_before_a_quit_isnt_cut_short() {
        let at = store("quit-after");
        let labels = <[String; 2]>::default();
        let mut r = load(&at);
        // two games; "b" is still seen by the last pass, "a" was last seen by the one before it (nor is it gone for
        // 15 s yet, so its session is open)
        let passes = [(1015, 1015), (1020, 1020), (1020, 1025)];
        for (i, (a, b)) in passes.into_iter().enumerate() {
            r.pass(scan(&[playing("a", 1000, a), playing("b", 1000, b)]), &labels, TUNE);
            r.feed(&sample(i as f64), &Info::default());
        }
        r.closing().unwrap().save();
        // the sampler's last pass before the process ends still follows both: nothing more is saved
        r.pass(scan(&[playing("a", 1000, 1020), playing("b", 1000, 1030)]), &labels, TUNE);
        r.feed(&sample(3.0), &Info::default());
        assert!(r.due().is_none());
        // "a" ended by itself: whole, up to its last sighting, without the idle sample after it. "b" is cut short
        let r = load(&at);
        assert_eq!(r.list.iter().map(|s| (s.game.as_str(), s.end, s.cut_short, s.samples)).collect::<Vec<_>>(), [("a", 1020, false, 2), ("b", 1025, true, 3)]);
    }

    #[test]
    fn closing_doesnt_wait_for_a_writer_that_is_stuck() {
        use std::time::Duration;
        // a write that takes far longer than the wait (a disk that doesn't answer): given up on after the limit
        let stuck = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(1500)));
        let began = Instant::now();
        wait(|| stuck.is_finished(), Duration::from_millis(40));
        assert!((Duration::from_millis(40)..Duration::from_millis(1000)).contains(&began.elapsed()), "{:?}", began.elapsed());
        // one that ends is waited for, and no longer than it takes
        let quick = std::thread::spawn(|| std::thread::sleep(Duration::from_millis(30)));
        let began = Instant::now();
        wait(|| quick.is_finished(), Duration::from_secs(20));
        assert!(quick.is_finished() && began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    }

    #[test]
    fn sessions_survive_a_restart_and_a_crash() {
        let at = store("restart");
        let labels = <[String; 2]>::default();
        let mut r = load(&at);
        assert!(r.list.is_empty() && r.load_error.is_none() && !save(&mut r), "nothing saved yet is not an error, and nothing to write");
        // a game opens: the journal is written at once
        r.pass(scan(&[playing("a", 1000, 1015)]), &labels, TUNE);
        r.feed(&sample(0.0), &Info::default());
        assert!(save(&mut r));
        assert!(at.1.exists() && at.2.join("1000.json").exists() && !at.0.exists());
        // nothing more for a minute, then the journal again
        r.feed(&sample(30.0), &Info::default());
        assert!(!save(&mut r));
        r.pass(scan(&[playing("a", 1000, 1070)]), &labels, TUNE);
        r.feed(&sample(61.0), &Info::default());
        assert!(save(&mut r));
        // the game ends: its summary and graphs are filed, the journal is emptied. Until that is written, the file
        // holds the journal's graphs; the page has the whole ones from memory
        r.feed(&sample(90.0), &Info::default());
        r.pass(scan(&[playing("a", 1000, 1071)]), &labels, TUNE);
        r.feed(&sample(91.0), &Info::default());
        r.pass(scan(&[]), &labels, TUNE);
        assert_eq!((read_detail(&at.2, 1000).unwrap().traces["gpu_use"].len(), r.last.as_ref().map(|d| (d.id, d.traces["gpu_use"].len()))), (3, Some((1000, 5))));
        assert!(save(&mut r) && !save(&mut r));
        let again = load(&at);
        assert_eq!((again.list.len(), again.list[0].id, again.list[0].end, again.list[0].cut_short, again.list[0].samples), (1, 1000, 1071, false, 5));
        assert_eq!(again.list[0], r.list[0]);
        let d = read_detail(&at.2, 1000).unwrap();
        assert_eq!((d.id, d.traces["gpu_use"].clone()), (1000, vec![Some(90.0); 5]));
        assert_eq!(r.last.as_deref(), Some(&d));

        // a second game is running when Cinder is killed: the journal has it as of its last write
        let mut r = again;
        r.pass(scan(&[playing("b", 2000, 2015)]), &labels, TUNE);
        r.feed(&sample(100.0), &Info::default());
        assert!(save(&mut r));
        r.pass(scan(&[playing("b", 2000, 2090)]), &labels, TUNE);
        r.feed(&sample(170.0), &Info::default());
        assert!(save(&mut r));
        r.pass(scan(&[playing("b", 2000, 2120)]), &labels, TUNE);
        drop(r);
        // the next start closes it at the time it was last written down, marked cut short, and files it
        let mut r = load(&at);
        assert_eq!(r.list.iter().map(|s| (s.game.as_str(), s.end, s.cut_short)).collect::<Vec<_>>(), [("a", 1071, false), ("b", 2090, true)]);
        assert!(r.open.is_empty() && r.load_error.is_none());
        assert!(save(&mut r));
        let r = load(&at);
        assert_eq!((r.list.len(), r.list[1].cut_short), (2, true), "filed once, not once more with every start");
        assert!(parse(&std::fs::read(&at.1).unwrap()).unwrap().0.is_empty(), "the journal is empty again");
        // an id is never used twice, even for a game that starts in the same second as another did
        let mut r = r;
        r.pass(scan(&[playing("c", 2000, 2015), playing("d", 2000, 2015)]), &labels, TUNE);
        assert_eq!(r.open.iter().map(|l| l.s.id).collect::<Vec<_>>(), [2001, 2002]);
    }

    #[test]
    fn sessions_are_bounded_and_can_be_removed() {
        let at = store("bounded");
        let mut r = load(&at);
        for i in 0..KEEP as u64 + 3 {
            r.pass(scan(&[playing(if i % 2 == 0 { "a" } else { "b" }, 1000 + i * 100, 1050 + i * 100)]), &Default::default(), TUNE);
            r.pass(scan(&[]), &Default::default(), TUNE);
        }
        assert_eq!((r.list.len(), r.list[0].start, r.remove.len()), (KEEP, 1300, 3), "the oldest three went");
        assert!(save(&mut r));
        assert!(!at.2.join("1000.json").exists() && at.2.join("1300.json").exists());
        assert_eq!(std::fs::read_dir(&at.2).unwrap().count(), KEEP);
        // one session, then a whole game's, then everything: the trace files go with them
        r.forget(|s| s.id == 1300);
        assert!(save(&mut r));
        assert!(!at.2.join("1300.json").exists() && r.list.len() == KEEP - 1);
        r.forget(|s| s.game == "a");
        assert!(save(&mut r) && r.list.iter().all(|s| s.game == "b"));
        assert_eq!((std::fs::read_dir(&at.2).unwrap().count(), load(&at).list.len()), (r.list.len(), r.list.len()));
        r.forget(|_| true);
        assert!(save(&mut r));
        assert_eq!((std::fs::read_dir(&at.2).unwrap().count(), load(&at).list.len()), (0, 0));
        // a trace file left behind without its session is cleared away at the next start
        std::fs::write(at.2.join("777.json"), "{}").unwrap();
        std::fs::write(at.2.join("notes.txt"), "kept: not one of ours").unwrap();
        let mut r = load(&at);
        assert!(save(&mut r));
        assert!(!at.2.join("777.json").exists() && at.2.join("notes.txt").exists());
    }

    #[test]
    fn damaged_files_are_set_aside_and_said() {
        // not JSON at all: set aside, the list starts empty, and saving goes on in a new file
        let at = store("damaged");
        std::fs::write(&at.0, "{\"sessions\": [{\"id\": 5, \"ga").unwrap();
        std::fs::create_dir_all(&at.2).unwrap();
        std::fs::write(at.2.join("5.json"), "{}").unwrap();
        let mut r = load(&at);
        let said = r.load_error.clone().unwrap();
        assert!(r.list.is_empty() && said.starts_with("The list of saved game sessions couldn't be read (") && said.contains("The old file was kept as"), "{said}");
        assert!(at.3.join("game-sessions.bad.json").exists() && !at.0.exists());
        // the file that was set aside still has its sessions' graphs: nothing it points at is cleared away, at
        // this start or at a later one, before a new list is written and after
        let mut later = load(&at);
        assert!(later.load_error.is_none() && !save(&mut later) && at.2.join("5.json").exists());
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        assert!(save(&mut r) && load(&at).list.len() == 1);
        let mut later = load(&at);
        assert!(later.load_error.is_none() && !save(&mut later));
        assert!(at.2.join("5.json").exists() && at.2.join("1000.json").exists());

        // one entry of three is damaged, and one names no game: the good one is used, the file is copied first
        let at = store("partly");
        let good = serde_json::json!({"id": 7, "game": "a", "name": "Example a", "start": 1000, "end": 900, "stats": {"gpu_temp": {"min": 60.0, "avg": 70.0, "max": 80.0, "n": 9}, "made_up": {"min": 1.0, "avg": 1.0, "max": 1.0, "n": 1}, "gpu_w": {"min": 1.0, "avg": 1e300, "max": 2.0, "n": 1}}, "cores": [12.5, null, 250.0, 100.0]});
        std::fs::write(&at.0, serde_json::json!({"version": 1, "sessions": [good, {"id": "seven"}, {"id": 8, "start": 5}]}).to_string()).unwrap();
        std::fs::write(&at.1, "[1, 2").unwrap();
        std::fs::create_dir_all(&at.2).unwrap();
        std::fs::write(at.2.join("8.json"), "{}").unwrap();
        let mut r = load(&at);
        let said = r.load_error.clone().unwrap();
        assert!(said.starts_with("2 of the entries in the list of saved game sessions couldn't be read and are left out.") && said.contains("The record of the game that was running when Cinder last stopped couldn't be read"), "{said}");
        assert!(at.3.join("game-sessions.bad.json").exists() && at.0.exists() && at.3.join("game-sessions-open.bad.json").exists());
        // what a hand-edited entry holds is tidied: an end before its start, a reading that isn't one, a figure that isn't a number
        assert_eq!(r.list[0].cores, [Some(12.5), None, None, Some(100.0)], "a usage that can't be one isn't shown as one");
        assert_eq!((r.list.len(), r.list[0].end, r.list[0].stats.keys().map(String::as_str).collect::<Vec<_>>()), (1, 1000, vec!["gpu_temp"]));
        // the graphs of an entry that was left out stay beside the copy that still names it, also once the list
        // is written without that entry and Cinder starts again
        r.pass(scan(&[playing("b", 2000, 2015)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        assert!(save(&mut r) && at.2.join("8.json").exists());
        let mut later = load(&at);
        assert!(later.load_error.is_none() && later.list.len() == 2 && !save(&mut later) && at.2.join("8.json").exists());

        // a trace file that is damaged or missing is an error for that session's graphs only
        std::fs::create_dir_all(&at.2).unwrap();
        std::fs::write(at.2.join("7.json"), "nonsense").unwrap();
        assert!(read_detail(&at.2, 7).is_err() && read_detail(&at.2, 6).is_err());
        std::fs::write(at.2.join("9.json"), serde_json::json!({"id": 9, "step": 2, "traces": {"gpu_temp": [1.0, null, 3.0], "made_up": [1.0]}, "frames": {"n": 3, "sum_ms": 30.0, "b": [1, 2]}}).to_string()).unwrap();
        let d = read_detail(&at.2, 9).unwrap();
        assert_eq!((d.traces.len(), d.traces["gpu_temp"].clone(), d.frames.n), (1, vec![Some(1.0), None, Some(3.0)], 0), "a histogram of the wrong size is dropped whole");

        // a file that can't be set aside (its folder is in the way): nothing is saved this run
        let at = store("stuck");
        std::fs::create_dir_all(at.3.join("game-sessions.bad.json/x")).unwrap();
        std::fs::write(&at.0, "nonsense").unwrap();
        let mut r = load(&at);
        assert!(r.load_error.clone().unwrap().contains("nothing is saved until Cinder is restarted"));
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        assert!(!save(&mut r) && std::fs::read_to_string(&at.0).unwrap() == "nonsense");
        // clearing the list doesn't clear that notice: the sessions are there again at the next start
        std::fs::write(&at.0, serde_json::json!({"version": 1, "sessions": [{"id": 7, "game": "a", "start": 1000}, {"id": "seven"}]}).to_string()).unwrap();
        let mut r = load(&at);
        let said = r.load_error.clone();
        assert!(r.list.len() == 1 && said.as_ref().is_some_and(|t| t.contains("nothing is saved until Cinder is restarted")), "{said:?}");
        r.forget(|_| true);
        assert!(r.list.is_empty() && r.load_error == said && !save(&mut r) && load(&at).list.len() == 1);
    }

    #[test]
    fn a_newer_cinders_files_are_set_aside_whole() {
        // a list in a format this Cinder doesn't know: not read with today's rules and written back without what
        // it doesn't know, but set aside as it is, with its graphs left where they are
        let at = store("newer");
        let entry = serde_json::json!({"id": 7, "game": "a", "name": "Example a", "start": 1000, "end": 1900, "what_comes_next": [1, 2, 3]});
        let newer = serde_json::json!({"version": 2, "sessions": [entry]}).to_string();
        std::fs::write(&at.0, &newer).unwrap();
        std::fs::create_dir_all(&at.2).unwrap();
        std::fs::write(at.2.join("7.json"), "{}").unwrap();
        let mut r = load(&at);
        let said = r.load_error.clone().unwrap();
        assert!(r.list.is_empty() && said.contains("it was written by a newer Cinder (format 2)") && said.contains("The old file was kept as"), "{said}");
        r.pass(scan(&[playing("b", 2000, 2015)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        assert!(save(&mut r));
        assert_eq!(std::fs::read_to_string(at.3.join("game-sessions.bad.json")).unwrap(), newer);
        assert!(at.2.join("7.json").exists());
        // this version's own files, and ones from before the version was written, are read as ever
        assert_eq!(load(&at).list.iter().map(|s| s.game.as_str()).collect::<Vec<_>>(), ["b"]);
        // and a later start of this version leaves the newer one's graphs alone too: going back finds them
        let mut later = load(&at);
        assert!(later.load_error.is_none() && !save(&mut later) && at.2.join("7.json").exists());
        assert_eq!(parse(br#"{"sessions": [{"id": 7, "game": "a", "start": 1000}]}"#).map(|(list, unread)| (list.len(), unread)), Ok((1, 0)));
    }

    #[test]
    fn a_failed_save_is_said_and_tried_again() {
        let at = store("failing");
        let mut r = load(&at);
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        // the summaries' place is taken by a folder: the write fails
        std::fs::create_dir_all(&at.0).unwrap();
        assert!(save(&mut r));
        assert!(r.save_error().unwrap().starts_with("Game sessions couldn't be saved: "));
        // not again with every sample, but after a minute; and once it works the error is gone
        r.feed(&sample(10.0), &Info::default());
        assert!(!save(&mut r));
        std::fs::remove_dir_all(&at.0).unwrap();
        r.feed(&sample(70.0), &Info::default());
        assert!(save(&mut r));
        assert_eq!((r.save_error(), load(&at).list.len()), (None, 1));

        // another game opens within that minute and its journal is written fine: the list that failed goes out
        // with it, so the error isn't cleared with the finished session still unwritten
        let at = store("failing-then-open");
        let mut r = load(&at);
        r.pass(scan(&[playing("a", 1000, 1015)]), &Default::default(), TUNE);
        r.pass(scan(&[]), &Default::default(), TUNE);
        std::fs::create_dir_all(&at.0).unwrap();
        assert!(save(&mut r) && r.save_error().is_some());
        std::fs::remove_dir_all(&at.0).unwrap();
        r.pass(scan(&[playing("b", 2000, 2015)]), &Default::default(), TUNE);
        assert!(save(&mut r));
        assert_eq!((r.save_error(), load(&at).list.iter().filter(|s| s.game == "a").count()), (None, 1));
    }

    #[test]
    fn a_failed_save_keeps_the_graphs_for_the_next_try() {
        let at = store("graphs-kept");
        let labels = <[String; 2]>::default();
        let mut r = load(&at);
        let play = |r: &mut Recorder, id: &str, start: u64, t: f64| {
            r.pass(scan(&[playing(id, start, start + 15)]), &labels, TUNE);
            r.feed(&sample(t), &Info::default());
            r.pass(scan(&[]), &labels, TUNE);
        };
        // a game closes while the graphs' folder can't be made (a file is in its place): the write fails
        play(&mut r, "a", 1000, 0.0);
        std::fs::write(&at.2, "").unwrap();
        assert!(save(&mut r) && r.save_error().is_some());
        // a minute on it works again: the session's graphs are written with the retry, not lost
        std::fs::remove_file(&at.2).unwrap();
        r.feed(&sample(70.0), &Info::default());
        assert!(save(&mut r));
        assert_eq!((r.save_error(), read_detail(&at.2, 1000).map(|d| d.traces["gpu_use"].clone())), (None, Ok(vec![Some(90.0)])));

        // the writer thread couldn't be started, so what was handed over is dropped unwritten: said, and tried again
        play(&mut r, "b", 2000, 80.0);
        drop(r.due().unwrap());
        assert!(r.save_error().is_some_and(|e| e.starts_with("Game sessions couldn't be saved: ")), "{:?}", r.save_error());
        r.feed(&sample(150.0), &Info::default());
        assert!(save(&mut r));
        assert_eq!((r.save_error(), load(&at).list.len(), read_detail(&at.2, 2000).is_ok()), (None, 2, true));

        // a session deleted while its graphs wait for the retry leaves no file behind
        play(&mut r, "c", 3000, 160.0);
        std::fs::create_dir_all(at.2.join("3000.json")).unwrap();
        assert!(save(&mut r) && r.save_error().is_some());
        std::fs::remove_dir_all(at.2.join("3000.json")).unwrap();
        r.forget(|s| s.id == 3000);
        r.feed(&sample(230.0), &Info::default());
        assert!(save(&mut r));
        assert_eq!((r.save_error(), at.2.join("3000.json").exists(), load(&at).list.len()), (None, false, 2));
    }

    #[test]
    fn the_demo_is_whole() {
        let mut data = crate::sampler::Shared::default();
        let details = demo_on(&mut data, true);
        let r = &data.sessions;
        assert_eq!((r.list.len(), r.open.len(), details.len()), (7, 1, 7));
        assert!(r.list.iter().all(|s| s.name.starts_with("Example ") && details.iter().any(|d| d.id == s.id) && tidy(s.clone()).as_ref() == Some(s)));
        assert!(r.list.iter().filter(|s| s.fps.is_some()).count() == 4 && r.list.iter().any(|s| s.cut_short));
        assert!(r.open[0].detail.frames.stats().is_some_and(|f| close(f.avg, 134.0, 12.0)));
        // no core's average is above the busiest core's, which is whichever was busiest at each moment
        assert!(r.list.iter().all(|s| s.cores.len() == 20 && s.cores.iter().flatten().all(|c| *c <= s.stat(CORE).unwrap().avg)));
        // each system's fixture holds what that system records: on Linux no frame rate anywhere, and Windows has
        // no session that blames Linux for a missing one
        assert!(r.list.iter().all(|s| s.fps_why != FpsWhy::Linux));
        let details = demo_on(&mut data, false);
        let r = &data.sessions;
        let no_fps = |s: &Session| s.fps.is_none() && s.fps_why == FpsWhy::Linux && s.stat(FPS).is_none();
        assert!(r.list.iter().all(no_fps) && no_fps(&r.open[0].s) && r.open[0].detail.frames.n == 0);
        assert!(details.iter().all(|d| d.frames.n == 0 && !d.traces.contains_key(FPS)) && r.list.iter().all(|s| tidy(s.clone()).as_ref() == Some(s)));
    }
}
