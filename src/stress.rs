//! Cinder's built-in stress tests: a full load on the processor (`cpu`) or the graphics card (`gpu`), watched by one
//! runner that keeps the figures, stops at a safety limit and saves the result. Nothing here starts by itself: only
//! `start` does, and the window calls it only from the click on its warning dialog.

pub mod cpu;
pub mod gpu;

use crate::bench::engine;
use crate::sampler::{Info, Level, Sample, Shared, m};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Cpu,
    Gpu,
}

/// Temperatures (°C) at which a running test stops itself.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Safety {
    pub cpu_c: f32,
    pub gpu_c: f32,
    pub gpu_hot_c: f32,
    pub gpu_mem_c: f32,
}

impl Default for Safety {
    fn default() -> Self {
        Safety { cpu_c: 95.0, gpu_c: 90.0, gpu_hot_c: 105.0, gpu_mem_c: 100.0 }
    }
}

impl Safety {
    /// The limits a test starts out with on this PC: five degrees under the processor's own limit where that's known.
    /// shortcut: the graphics limits are the same for every card; read each card's own (hwmon temp*_crit, NVML's
    /// slowdown threshold) once `Info` carries them
    pub fn for_pc(info: &Info) -> Safety {
        Safety { cpu_c: cpu_own_limit(info).map_or(95.0, |l| l - 5.0), ..Default::default() }
    }

    /// The limit that goes with one of `watched`'s readings.
    pub fn limit_mut(&mut self, idx: usize) -> &mut f32 {
        match idx {
            m::CPU_HOT => &mut self.cpu_c,
            m::GPU_EDGE => &mut self.gpu_c,
            m::GPU_HOT => &mut self.gpu_hot_c,
            _ => &mut self.gpu_mem_c,
        }
    }
}

/// The temperature the processor throttles itself at, when the PC reports a believable one.
pub fn cpu_own_limit(info: &Info) -> Option<f32> {
    Some(info.cpu_limit_c).filter(|l| (60.0..=125.0).contains(l))
}

/// The temperatures a test of `kind` watches: what to call each, its reading (an `m` index) and the limit it stops at.
pub fn watched(kind: Kind, stop: &Safety) -> Vec<(&'static str, usize, f32)> {
    // a limit that isn't a number would never be reached: the default stands in
    let (ok, d) = (|x: f32, d: f32| if x.is_finite() { x } else { d }, Safety::default());
    match kind {
        // the hotter of the package's reading and the hottest core's, whichever this PC has: ask `reading` for it
        Kind::Cpu => vec![("Processor", m::CPU_HOT, ok(stop.cpu_c, d.cpu_c))],
        Kind::Gpu => vec![("Graphics chip", m::GPU_EDGE, ok(stop.gpu_c, d.gpu_c)), ("Graphics hotspot", m::GPU_HOT, ok(stop.gpu_hot_c, d.gpu_hot_c)), ("Graphics memory", m::GPU_MEMT, ok(stop.gpu_mem_c, d.gpu_mem_c))],
    }
}

/// What one of `watched`'s readings is now. The processor's one limit goes by the hotter of its two readings: the
/// hottest core alone would let the test run on past the limit where the package's is the hotter (AMD), or the
/// only one this PC has.
pub fn reading(s: &Sample, idx: usize) -> f32 {
    if idx == m::CPU_HOT { s.cpu_hottest() } else { s.v[idx] }
}

/// The lowest and highest one of `watched`'s limits may be set to (°C). The processor's goes a little past its own
/// limit, which it never passes: that setting leaves the stopping to the processor's own protection.
pub fn limit_range(idx: usize, info: &Info) -> (f32, f32) {
    match idx {
        m::CPU_HOT => (50.0, cpu_own_limit(info).map_or(105.0, |l| l + 5.0)),
        m::GPU_EDGE => (50.0, 105.0),
        _ => (60.0, 115.0),
    }
}

/// None of the temperatures a test of `kind` stops on can be read on this PC, so no limit can be enforced. (Those of
/// a graphics card that's asleep can: the test wakes it.)
pub fn blind(kind: Kind, s: &Sample) -> bool {
    watched(kind, &Safety::default()).iter().all(|g| !reading(s, g.1).is_finite() && !s.asleep_temps.contains(&g.1))
}

/// What to run, as the user set it up.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub kind: Kind,
    pub secs: u32,
    /// Processor: one thread on the fastest core, instead of one per logical processor.
    pub single: bool,
    /// Graphics: which of `gpu::LEVELS`.
    pub level: usize,
    pub stop: Safety,
    /// The CPU tune in force (a profile's name, or "Stock"), so results can be compared; empty when not noted.
    pub label: String,
}

/// What a running load reports each time the runner asks.
#[derive(Default)]
pub struct Beat {
    /// Work done since the load started, in the load's own unit: the score is this over the time it ran.
    pub work: f64,
    /// Problems found since the last beat (a wrong result, a driver reset), each a sentence for the user.
    pub errors: Vec<String>,
    /// The load ended by itself, and why.
    pub dead: Option<String>,
    /// It ended because the user closed the load's own window: their way of stopping it, not a fault.
    pub closed: bool,
}

/// A load on one part: `cpu::start` and `gpu::start` make them, the runner owns them.
pub trait Load: Send {
    fn beat(&mut self) -> Beat;
    /// Ends the load and waits until it's gone. Dropping without it must end the load too.
    fn stop(&mut self);
}

/// How a test ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum End {
    /// It ran its full time.
    #[default]
    Done,
    /// The user stopped it, or closed Cinder.
    Stopped,
    /// Cinder stopped it: a safety limit was reached, or it could no longer watch the hardware.
    Safety,
    /// The load found a fault: a wrong calculation, a driver reset, a hang.
    Failed,
}

/// One finished test, as saved. A reading this PC doesn't have is `None`, never zero.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub kind: Kind,
    pub single: bool,
    pub level: usize,
    pub label: String,
    /// When it started (unix seconds), how long it was set to run and how long it ran.
    pub at: u64,
    pub secs: u32,
    pub ran_s: f32,
    /// Why it ended early, as shown to the user; empty when it ran its full time.
    pub ended: String,
    /// Work per second, in `unit`.
    pub score: Option<f64>,
    pub unit: String,
    pub temp_max: Option<f32>,
    pub hot_max: Option<f32>,
    pub mem_temp_max: Option<f32>,
    pub clock_avg: Option<f32>,
    pub clock_min: Option<f32>,
    pub clock_max: Option<f32>,
    pub mem_clock_avg: Option<f32>,
    pub power_avg: Option<f32>,
    pub power_max: Option<f32>,
    pub use_avg: Option<f32>,
    pub fan_max: Option<f32>,
    /// The graphics card's fan at its fastest, in percent: all that cards without a speed reading give.
    pub fan_pct_max: Option<f32>,
    /// Seconds spent throttled, and the reasons seen (`sampler::why` bits); `None` when this PC can't tell.
    pub throttle_s: Option<f32>,
    pub throttle_why: u8,
    /// The reasons this PC could report during the test; 0 in results saved before this was kept.
    pub throttle_can: u8,
    pub errors: Vec<String>,
    /// How it ended, for the result's mark; `ended` has the sentence.
    pub end: End,
    /// When it started, in local time ("2026-12-18 14:30:05").
    pub when: String,
    /// The processor or graphics card tested, by name.
    pub part: String,
    /// Processor: how many threads ran, and the logical processor a single-core test was tied to.
    pub threads: u32,
    pub core: Option<u32>,
    /// The limits it ran with.
    pub stop: Safety,
    /// The clock over the first and over the last ten seconds, for tests long enough to tell boost from sustained speed.
    pub clock_start: Option<f32>,
    pub clock_end: Option<f32>,
    /// Processor: seconds of thermal throttling the system itself counted during the test (Intel on Linux); a
    /// measured figure, where `throttle_s` is read off once per sample.
    pub thermal_s: Option<f32>,
    /// It ended before a new sample came, so a figure that's missing here says nothing about the PC. False in results
    /// saved before this was kept.
    pub unread: bool,
}

/// The test in progress.
#[derive(Clone, Default)]
pub struct Live {
    /// The result so far: seconds run, score, peaks and averages.
    pub rec: Record,
    /// `Sample::t` when it began: where the page's graphs start.
    pub t0: f64,
    /// The load hasn't come up yet.
    pub starting: bool,
    /// Stop was asked for and the load is being ended.
    pub stopping: bool,
}

/// What the page reads: the test in progress, if any, and past results (newest last).
#[derive(Clone, Default)]
pub struct State {
    pub records: Vec<Record>,
    pub live: Option<Live>,
    /// The test that finished most recently since Cinder started.
    pub last: Option<Record>,
    /// Why the last test couldn't start, or its result couldn't be saved.
    pub error: Option<String>,
    /// The saved results couldn't all be read and were set aside. Kept apart from `error`, which the next start clears:
    /// a first test started from another page would take it away unseen.
    pub notice: Option<String>,
}

/// The window's handle on the stress tests. When the last copy goes (the window closing), a running test is ended.
#[derive(Clone)]
pub struct Stress {
    pub state: Arc<Mutex<State>>,
    guard: Arc<Guard>,
    /// Where results are saved; `None` when that would lose saved ones that couldn't be read.
    path: Option<PathBuf>,
}

impl Default for Stress {
    /// With the results earlier runs saved (one small file, read once).
    fn default() -> Self {
        Stress::load(crate::settings::stress_path())
    }
}

impl Stress {
    /// With the results saved in `path`, and saving there from now on, unless that would lose some that couldn't be read.
    fn load(path: PathBuf) -> Self {
        let (records, notice, keep) = load_kept(&path);
        let st = Stress { path: keep.then_some(path), ..Stress::with(records) };
        lock(&st.state).notice = notice;
        st
    }

    fn with(records: Vec<Record>) -> Self {
        Stress { state: Arc::new(Mutex::new(State { records, ..Default::default() })), guard: Arc::default(), path: None }
    }

    /// A copy of the state to draw from, so the lock is held only for the copy.
    pub fn view(&self) -> State {
        lock(&self.state).clone()
    }

    /// "CPU stress test 4:12" (the time left) while one runs, for the sidebar.
    pub fn status(&self) -> Option<String> {
        let st = lock(&self.state);
        let l = st.live.as_ref()?;
        let name = activity_name(l.rec.kind);
        Some(match (l.starting, l.stopping) {
            (_, true) => format!("{name} stopping"),
            (true, _) => format!("{name} starting"),
            _ => format!("{name} {}", mmss(l.rec.secs as f32 - l.rec.ran_s)),
        })
    }
}

/// Why the runner is being asked to end: nothing, the user's Stop, or the window closing.
const ASK_USER: u8 = 1;
const ASK_CLOSING: u8 = 2;

/// Owned by the window's side only, never by the runner: dropping it stops the test and waits for the load to be gone.
#[derive(Default)]
struct Guard {
    asked: Arc<AtomicU8>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.asked.store(ASK_CLOSING, Relaxed);
        if let Some(t) = lock(&self.thread).take() {
            let _ = t.join();
        }
    }
}

/// A lock that outlives a panic elsewhere: the state is plain data, never left half-written.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What throttling events are tagged with while a test runs (`activity::set_stress`).
fn activity_name(kind: Kind) -> &'static str {
    if kind == Kind::Cpu { "CPU stress test" } else { "GPU stress test" }
}

/// "30 seconds", "10 minutes", "1 hour".
pub fn duration_text(secs: u32) -> String {
    let (n, unit) = match secs {
        s if s < 120 => (s, "second"),
        s if s < 7200 => (s / 60, "minute"),
        s => (s / 3600, "hour"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// "4:12", "1:02:03": a countdown.
pub fn mmss(secs: f32) -> String {
    let s = if secs.is_finite() { secs.max(0.0).round() as u64 } else { 0 };
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

// ---------------------------------------------------------------- saved results

/// How many results are kept.
const KEEP: usize = 50;

/// The saved results (see `settings::read_list`).
fn read(path: &Path) -> (Vec<Record>, usize, Option<String>) {
    crate::settings::read_list(path, 4 << 20, KEEP)
}

/// The saved results for the window, which saves over the file after the next test: a file that can't be read is
/// moved aside first, and one with entries that can't be read is copied aside, with a sentence for the page saying so.
/// False when that failed: nothing may be saved over the file then.
fn load_kept(path: &Path) -> (Vec<Record>, Option<String>, bool) {
    let (recs, lost, broken) = read(path);
    let aside = path.with_extension("bad.json");
    let kept = |what: &str, ok: bool| if ok { format!(" {what} was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
    let mut keep = true;
    let said = match broken {
        Some(e) => {
            crate::diag::log(&format!("stress results: unreadable ({e})"));
            keep = crate::settings::set_aside(path, &aside, std::fs::rename);
            Some(format!("The saved results couldn't be read ({e}), so the list of past results starts empty.{}", kept("The old file", keep)))
        }
        None if lost > 0 => {
            crate::diag::log(&format!("stress results: {lost} unreadable entries left out"));
            keep = crate::settings::set_aside(path, &aside, std::fs::copy);
            Some(format!("{lost} saved {} couldn't be read and {} left out of the past results.{}", if lost == 1 { "result" } else { "results" }, if lost == 1 { "was" } else { "were" }, kept("A copy of the file as it was", keep)))
        }
        None => None,
    };
    (recs, said, keep)
}

/// Writes the newest `KEEP` results.
pub fn save(path: &Path, recs: &[Record]) -> std::io::Result<()> {
    crate::settings::save_atomic(path, &serde_json::to_vec_pretty(&recs[recs.len().saturating_sub(KEEP)..]).unwrap_or_default())
}

// ---------------------------------------------------------------- the runner

/// How often the runner looks at the load and the readings.
const BEAT: Duration = Duration::from_millis(500);
/// A watched reading that's gone for this long ends the test…
const LOST_S: f32 = 6.0;
/// …and so does going this long without any new sample (the slowest update rate is one every 5 s).
const STALL_S: f32 = 12.0;
/// A load that has reported no work for this long is timed from here on anyway, so the test still ends by the clock.
const SLOW_START: Duration = Duration::from_secs(60);
/// The stretch at each end of a test whose clocks are kept apart, to show boost against sustained speed.
const EDGE_S: f32 = 10.0;

/// A running average of the readings that were there.
#[derive(Clone, Copy, Default)]
struct Avg {
    sum: f64,
    n: u32,
}

impl Avg {
    fn add(&mut self, x: f32) {
        if x.is_finite() {
            self.sum += x as f64;
            self.n += 1;
        }
    }
    fn get(&self) -> Option<f32> {
        (self.n > 0).then(|| (self.sum / self.n as f64) as f32)
    }
}

fn peak(max: &mut Option<f32>, x: f32) {
    if x.is_finite() {
        *max = Some(max.map_or(x, |m| m.max(x)));
    }
}

/// One of the temperatures a test stops on.
struct Watch {
    name: &'static str,
    idx: usize,
    limit: f32,
    /// It has been read at least once: only then can it go missing.
    seen: bool,
    /// The card was asleep when the test began and gives this one awake: it has to show as soon as the card is.
    waking: bool,
    /// Since when (seconds into the test) it has been missing.
    gone: Option<f32>,
}

/// What ends a test: how it's filed, and the sentence the user reads (empty when it simply ran its time).
type Stop = (End, String);

/// One test's bookkeeping. Fed the load's beat and the newest sample twice a second, it keeps the figures and says
/// when the test must stop; it reads no clock and no hardware itself, so tests can drive it by hand.
struct Run {
    rec: Record,
    watches: Vec<Watch>,
    /// The newest sample counted, and when (seconds into the test) it came.
    last_t: f64,
    fresh_at: f32,
    clock: Avg,
    mem_clock: Avg,
    power: Avg,
    usage: Avg,
    /// The clock over the first `EDGE_S`, and the samples of the last.
    head: Avg,
    tail: VecDeque<(f32, f32)>,
    /// Seconds the part said it was held back, and whether it could say at all.
    held_s: f32,
    can_tell: bool,
    /// The system's own thermal throttling counter when the test began.
    thermal_ms0: Option<u64>,
}

impl Run {
    /// `first`: the newest sample as the test starts; `core` and `threads` as the processor load reported them.
    fn new(plan: &Plan, info: &Info, first: &Sample, core: Option<usize>, threads: usize) -> Run {
        let cpu = plan.kind == Kind::Cpu;
        let rec = Record {
            kind: plan.kind,
            single: plan.single,
            level: plan.level,
            label: plan.label.clone(),
            secs: plan.secs,
            stop: plan.stop,
            unit: (if cpu { cpu::UNIT } else { gpu::UNIT }).into(),
            part: if cpu { info.cpu_name.clone() } else { info.gpu_name.clone() },
            threads: threads as u32,
            core: core.map(|c| c as u32),
            unread: true,
            ..Default::default()
        };
        let watches = watched(plan.kind, &plan.stop).into_iter().map(|(name, idx, limit)| Watch { name, idx, limit, seen: reading(first, idx).is_finite(), waking: first.asleep_temps.contains(&idx), gone: None }).collect();
        Run {
            rec,
            watches,
            last_t: first.t,
            fresh_at: 0.0,
            clock: Avg::default(),
            mem_clock: Avg::default(),
            power: Avg::default(),
            usage: Avg::default(),
            head: Avg::default(),
            tail: VecDeque::new(),
            held_s: 0.0,
            can_tell: false,
            thermal_ms0: first.cpu_throttle_ms.filter(|_| cpu),
        }
    }

    /// The clock and the usage of what a processor test loads: every core, or the one core of a single-core test.
    fn cpu_load(&self, s: &Sample) -> (f32, f32) {
        match (self.rec.single, self.rec.core.and_then(|c| s.cores.get(c as usize))) {
            (false, _) => (s.v[m::CPU_MHZ], s.v[m::CPU_USE]),
            (true, Some(c)) => (c.mhz, c.usage),
            // not tied to a core: the fastest clock and the busiest thread are the test's, near enough
            (true, None) => (s.v[m::CPU_MHZ_MAX], s.cores.iter().map(|c| c.usage).fold(f32::NAN, f32::max)),
        }
    }

    /// Counts a sample that's new since the last beat.
    fn take(&mut self, elapsed: f32, s: &Sample) {
        // a gap between samples is counted for at most ten seconds: longer than that nothing was watching
        let dt = (s.t - self.last_t).clamp(0.0, 10.0) as f32;
        (self.last_t, self.fresh_at) = (s.t, elapsed);
        let v = &s.v;
        let (temp, hot, mem, clock, mem_clock, power, usage, thr) = match self.rec.kind {
            Kind::Cpu => {
                let (clock, usage) = self.cpu_load(s);
                // (the hottest is what the limit goes by: `reading`)
                (v[m::CPU_TEMP], s.cpu_hottest(), f32::NAN, clock, f32::NAN, v[m::CPU_W], usage, s.cpu_held().0)
            }
            Kind::Gpu => (v[m::GPU_EDGE], v[m::GPU_HOT], v[m::GPU_MEMT], v[m::GPU_SCLK], v[m::GPU_MCLK], v[m::GPU_W], v[m::GPU_USE], s.gpu_thr),
        };
        let r = &mut self.rec;
        r.unread = false;
        for (max, x) in [(&mut r.temp_max, temp), (&mut r.hot_max, hot), (&mut r.mem_temp_max, mem), (&mut r.clock_max, clock), (&mut r.power_max, power)] {
            peak(max, x);
        }
        for fan in [m::GPU_FAN].into_iter().chain(m::FAN1..m::N) {
            peak(&mut r.fan_max, v[fan]);
        }
        peak(&mut r.fan_pct_max, v[m::GPU_FAN_PCT]);
        if clock.is_finite() {
            r.clock_min = Some(r.clock_min.map_or(clock, |m| m.min(clock)));
            if elapsed <= EDGE_S {
                self.head.add(clock);
            }
            self.tail.push_back((elapsed, clock));
            while self.tail.front().is_some_and(|(at, _)| elapsed - at > EDGE_S) {
                self.tail.pop_front();
            }
        }
        for (avg, x) in [(&mut self.clock, clock), (&mut self.mem_clock, mem_clock), (&mut self.power, power), (&mut self.usage, usage)] {
            avg.add(x);
        }
        (r.clock_avg, r.mem_clock_avg, r.power_avg, r.use_avg) = (self.clock.get(), self.mem_clock.get(), self.power.get(), self.usage.get());
        // `can == 0`: this PC doesn't say what holds the part back, so the result says exactly that, not "none"
        if thr.can != 0 {
            self.can_tell = true;
            r.throttle_can |= thr.can;
            if thr.now != 0 {
                self.held_s += dt;
                r.throttle_why |= thr.now;
            }
        }
        r.throttle_s = self.can_tell.then_some(self.held_s);
        if let (Some(from), Some(now)) = (self.thermal_ms0, s.cpu_throttle_ms) {
            r.thermal_s = Some(now.saturating_sub(from) as f32 / 1000.0);
        }
        for w in &mut self.watches {
            w.seen |= w.waking && !s.gpu_asleep;
            if reading(s, w.idx).is_finite() {
                (w.seen, w.gone) = (true, None);
            } else if w.seen {
                w.gone.get_or_insert(elapsed);
            }
        }
    }

    /// One look: `elapsed` seconds into the test, with the load's beat, the newest sample and what's been asked
    /// (`ASK_*`). `Some` when the test must end now.
    fn step(&mut self, elapsed: f32, beat: Beat, s: &Sample, asked: u8) -> Option<Stop> {
        self.rec.ran_s = elapsed;
        self.rec.score = (elapsed >= 1.0).then(|| beat.work / elapsed as f64);
        let faulted = !beat.errors.is_empty();
        self.rec.errors.extend(beat.errors);
        self.rec.errors.truncate(8);
        if s.t != self.last_t {
            self.take(elapsed, s);
        }
        let gpu = self.rec.kind == Kind::Gpu;
        // what the load found comes first: it's the test's finding, whatever else is true in the same moment
        if faulted {
            return Some((End::Failed, if gpu { "The graphics test reported a fault." } else { "The processor gave a wrong answer, so it isn't stable at its current settings." }.into()));
        }
        if beat.closed {
            return Some((End::Stopped, "You closed the test window.".into()));
        }
        if let Some(why) = beat.dead {
            return Some((End::Failed, format!("The load stopped by itself. {why}")));
        }
        if let (true, Some((Level::Crit, what))) = (gpu, s.gpu_limit) {
            return Some((End::Safety, format!("The graphics card reported “{what}”, so Cinder stopped the test.")));
        }
        for w in &self.watches {
            let name = w.name.to_lowercase();
            if reading(s, w.idx) >= w.limit {
                // also when that sample is the one the test began with, which isn't counted: the result shows what ended it
                let max = match w.idx {
                    m::GPU_EDGE => &mut self.rec.temp_max,
                    m::GPU_MEMT => &mut self.rec.mem_temp_max,
                    _ => &mut self.rec.hot_max,
                };
                peak(max, reading(s, w.idx));
                return Some((End::Safety, format!("The {name} reached the temperature limit you set, so Cinder stopped the test.")));
            }
            if w.gone.is_some_and(|since| elapsed - since >= LOST_S) {
                return Some((End::Safety, format!("The {name}'s temperature reading disappeared. Cinder could no longer watch it, so it stopped the test.")));
            }
        }
        if elapsed - self.fresh_at >= STALL_S {
            return Some((End::Safety, "Cinder's readings stopped updating. It could no longer watch the hardware, so it stopped the test.".into()));
        }
        match asked {
            ASK_USER => Some((End::Stopped, "You stopped it.".into())),
            ASK_CLOSING => Some((End::Stopped, "Cinder was closed while it ran.".into())),
            _ if elapsed >= self.rec.secs as f32 => Some((End::Done, String::new())),
            _ => None,
        }
    }

    /// The finished result.
    fn finish(mut self, (end, ended): Stop) -> Record {
        (self.rec.end, self.rec.ended) = (end, ended);
        // in a short test the first and last ten seconds are the same stretch
        if self.rec.ran_s >= 3.0 * EDGE_S {
            let mut tail = Avg::default();
            self.tail.iter().for_each(|(_, mhz)| tail.add(*mhz));
            (self.rec.clock_start, self.rec.clock_end) = (self.head.get(), tail.get());
        }
        self.rec
    }
}

/// A started load, with what the processor one says about itself.
struct Made {
    load: Box<dyn Load>,
    core: Option<usize>,
    threads: usize,
}

/// Starts the test on its own thread; `Err` says why it can't run. Only ever called from the user's confirmation.
/// A load that then fails to come up is reported in `State::error`.
pub fn start(st: &Stress, plan: Plan, shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Result<(), String> {
    // one heavy job at a time: a drive benchmark's figures and a stress test's would spoil each other. (Checked
    // here and not in `launch`, whose tests run beside others that may hold the tag.)
    if let Some(what) = crate::activity::heavy() {
        return Err(format!("{what} is running. Stop it before starting a stress test."));
    }
    let (kind, single, level, secs) = (plan.kind, plan.single, plan.level, plan.secs);
    let make = move |info: &Info| match kind {
        Kind::Cpu => cpu::start(single).map(|c| Made { core: c.core, threads: c.threads, load: Box::new(c) }),
        Kind::Gpu => gpu::start(level, secs, info).map(|load| Made { load, core: None, threads: 0 }),
    };
    launch(st, plan, shared, move || ctx.request_repaint(), make, st.path.clone(), BEAT)
}

/// `start`, with the load to make, where to save and how often to look (tests hand in their own).
fn launch(st: &Stress, plan: Plan, shared: Arc<Mutex<Shared>>, repaint: impl Fn() + Send + 'static, make: impl FnOnce(&Info) -> Result<Made, String> + Send + 'static, path: Option<PathBuf>, beat: Duration) -> Result<(), String> {
    let t0 = {
        let g = lock(&shared);
        // without a first sample there's nothing to watch the test with
        if g.hist.is_empty() {
            return Err("Cinder is still reading this PC's hardware. Try again in a moment.".into());
        }
        g.now.t
    };
    let mut state = lock(&st.state);
    if state.live.is_some() {
        return Err("A stress test is already running. Stop it before starting another.".into());
    }
    state.error = None;
    let rec = Record { kind: plan.kind, single: plan.single, level: plan.level, label: plan.label.clone(), secs: plan.secs, stop: plan.stop, ..Default::default() };
    state.live = Some(Live { rec, t0, starting: true, stopping: false });
    drop(state);
    st.guard.asked.store(0, Relaxed);
    let (state, asked) = (st.state.clone(), st.guard.asked.clone());
    let thread = std::thread::Builder::new().name("stress".into()).spawn(move || run_test(&state, &asked, &plan, &shared, &repaint, make, path.as_deref(), beat));
    match thread {
        Ok(t) => *lock(&st.guard.thread) = Some(t),
        Err(e) => {
            lock(&st.state).live = None;
            return Err(format!("Couldn't start the test: {e}."));
        }
    }
    Ok(())
}

/// Asks a running test to stop; its result is kept, marked as stopped by the user.
pub fn stop(st: &Stress) {
    if let Some(l) = &mut lock(&st.state).live {
        l.stopping = true;
        // the window closing outranks Stop
        let _ = st.guard.asked.compare_exchange(0, ASK_USER, Relaxed, Relaxed);
    }
}

/// However the runner's thread ends, a panic included, no test is running any more. (The load, declared after this
/// in `run_test`, is dropped first, which ends it.) Only this clears `live`, as the runner's last act: were it cleared
/// any earlier, a test started in between would lose its own `live` here.
struct Cleanup<'a>(&'a Mutex<State>, &'a dyn Fn());

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        crate::activity::set_stress(None);
        #[cfg(windows)]
        stay_awake(false);
        lock(self.0).live = None;
        (self.1)();
    }
}

/// Asks Windows not to go to sleep by itself while the calling thread runs a test (or a drive benchmark): it doesn't
/// count a busy processor or graphics card as the PC being used. (Linux isn't asked; the page says so beside the test.)
#[cfg(windows)]
pub(crate) fn stay_awake(on: bool) {
    use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
    // SAFETY: only sets flags that belong to the calling thread
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
}

/// Why a wait of `asked` that took `waited` (`boot` by the clock that counts through sleep) ends the test, if it does:
/// asleep or frozen the PC wasn't watched, and on waking the load looks hung and the readings stale, which would be
/// filed as faults.
fn slept(waited: Duration, boot: Duration, asked: Duration) -> Option<Stop> {
    engine::slept(waited, boot, asked).then(|| (End::Stopped, "The PC slept or stood still for a while during the test, so Cinder ended it.".into()))
}

/// The runner's thread: starts the load, watches it until something ends the test, ends the load, files the result.
#[allow(clippy::too_many_arguments)]
fn run_test(state: &Mutex<State>, asked: &AtomicU8, plan: &Plan, shared: &Mutex<Shared>, repaint: &dyn Fn(), make: impl FnOnce(&Info) -> Result<Made, String>, path: Option<&Path>, beat: Duration) {
    let _cleanup = Cleanup(state, repaint);
    crate::activity::set_stress(Some(activity_name(plan.kind)));
    #[cfg(windows)]
    stay_awake(true);
    let what = if plan.kind == Kind::Gpu { "graphics" } else if plan.single { "processor, single core" } else { "processor, all cores" };
    // in the log before the load starts: if the PC freezes or restarts under it, the log says what was running
    crate::diag::log(&format!("stress test starting: {what}, {}", duration_text(plan.secs)));
    let (info, first) = {
        let g = lock(shared);
        (g.info.clone(), g.now.clone())
    };
    let Made { mut load, core, threads } = match make(&info) {
        Ok(made) => made,
        Err(e) => {
            crate::diag::log(&format!("stress test couldn't start: {e}"));
            lock(state).error = Some(e);
            return;
        }
    };
    let fresh = |first: &Sample| {
        let mut run = Run::new(plan, &info, first, core, threads);
        (run.rec.at, run.rec.when) = (crate::tune::unix_now(), crate::sampler::stamp(false));
        run
    };
    let mut run = fresh(&first);
    if let Some(l) = &mut lock(state).live {
        (l.rec, l.t0) = (run.rec.clone(), first.t);
    }
    // the test's clock, and the work it has done, count from the load's first sign of work: a graphics test's window
    // takes a while to open, and that isn't the test
    let (made, mut began, mut work0) = (Instant::now(), None::<Instant>, 0.0);
    let stop = loop {
        // one beat's sleep in slices, so Stop is felt at once
        let slept_at = (Instant::now(), engine::since_boot());
        let wake = slept_at.0 + beat;
        while Instant::now() < wake && asked.load(Relaxed) == 0 {
            std::thread::sleep(beat.min(Duration::from_millis(50)));
        }
        if let Some(stop) = slept(slept_at.0.elapsed(), engine::since_boot().saturating_sub(slept_at.1), beat) {
            break stop;
        }
        let mut b = load.beat();
        // it couldn't run here (no driver for it, the other card answered): nothing was tested, so nothing is filed
        if began.is_none() && b.errors.is_empty() && !b.closed && let Some(why) = b.dead.take() {
            crate::diag::log(&format!("stress test couldn't run: {why}"));
            lock(state).error = Some(why);
            return;
        }
        let (s, card) = {
            let g = lock(shared);
            (g.now.clone(), g.info.gpu_key.clone())
        };
        // another card was picked in Settings: from here on the readings are that one's, and no limit would be watched
        if plan.kind == Kind::Gpu && card != info.gpu_key && b.errors.is_empty() {
            break (End::Safety, "Cinder no longer shows the graphics card under test, so it couldn't watch its temperatures and stopped the test.".into());
        }
        if began.is_none() && (b.work > 0.0 || made.elapsed() >= SLOW_START) {
            // what was read while the load came up isn't part of the test's figures either
            let was = std::mem::replace(&mut run, fresh(&s));
            (began, work0) = (Some(Instant::now()), b.work);
            // …but what the test owes a reading of stays watched: the card may have woken, or lost one, in the meantime
            for (w, old) in run.watches.iter_mut().zip(was.watches) {
                (w.seen, w.waking) = (w.seen || old.seen, old.waking);
            }
        }
        b.work -= work0;
        let stop = run.step(began.map_or(0.0, |t| t.elapsed().as_secs_f32()), b, &s, asked.load(Relaxed));
        if let Some(l) = &mut lock(state).live {
            (l.rec, l.starting) = (run.rec.clone(), began.is_none());
        }
        repaint();
        if let Some(stop) = stop {
            break stop;
        }
    };
    load.stop();
    let rec = run.finish(stop);
    crate::diag::log(&format!("stress test ended after {:.0} s: {}", rec.ran_s, if rec.ended.is_empty() { "ran its full time" } else { &rec.ended }));
    let mut records = lock(state).records.clone();
    records.push(rec.clone());
    records.drain(..records.len().saturating_sub(KEEP));
    // written outside the lock the window takes every frame: a slow disk mustn't freeze the window
    let saved = path.map(|p| save(p, &records));
    let mut st = lock(state);
    if let Some(Err(e)) = saved {
        st.error = Some(format!("Couldn't save the result: {e}."));
    }
    (st.records, st.last) = (records, Some(rec));
    drop(st);
}

// ---------------------------------------------------------------- made-up state for tests and screenshots

/// Which moment `demo` shows.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Demo {
    Idle,
    Running,
    Finished,
}

/// A made-up finished result of each kind.
#[cfg(test)]
pub fn demo_record(kind: Kind) -> Record {
    let base = Record { kind, at: 1_797_000_000, when: "2026-12-12 20:14:05".into(), secs: 600, ran_s: 600.0, power_avg: Some(182.0), power_max: Some(236.0), use_avg: Some(99.6), fan_max: Some(1840.0), stop: Safety::default(), ..Default::default() };
    match kind {
        Kind::Cpu => Record {
            part: "Intel Core i7-12700KF".into(),
            label: "Stock".into(),
            threads: 20,
            unit: cpu::UNIT.into(),
            score: Some(17_480.0),
            temp_max: Some(88.0),
            hot_max: Some(91.0),
            clock_avg: Some(4512.0),
            clock_min: Some(4390.0),
            clock_max: Some(4890.0),
            clock_start: Some(4880.0),
            clock_end: Some(4410.0),
            throttle_s: Some(571.0),
            throttle_why: crate::sampler::why::POWER,
            throttle_can: crate::sampler::why::THERMAL | crate::sampler::why::POWER,
            thermal_s: Some(0.0),
            ..base
        },
        Kind::Gpu => Record {
            part: "AMD Radeon RX 7900 XTX".into(),
            level: 2,
            unit: gpu::UNIT.into(),
            score: Some(143.2),
            temp_max: Some(71.0),
            hot_max: Some(93.0),
            mem_temp_max: Some(84.0),
            clock_avg: Some(2610.0),
            clock_min: Some(2480.0),
            clock_max: Some(2725.0),
            mem_clock_avg: Some(1250.0),
            power_avg: Some(338.0),
            power_max: Some(351.0),
            throttle_s: Some(0.0),
            throttle_can: crate::sampler::why::THERMAL | crate::sampler::why::POWER,
            ..base
        },
    }
}

/// Made-up stress-test state for the page's tests and the screenshots: earlier results of both kinds, and for
/// `Running` a processor test a third of the way through that began at `t0` (a `Sample::t`). Starts nothing.
#[cfg(test)]
pub fn demo(phase: Demo, t0: f64) -> Stress {
    let (cpu, gpu) = (demo_record(Kind::Cpu), demo_record(Kind::Gpu));
    let stopped = Record {
        at: cpu.at - 86_400,
        when: "2026-12-11 19:02:40".into(),
        label: "Quiet".into(),
        ran_s: 212.0,
        score: Some(15_930.0),
        end: End::Safety,
        ended: "The processor reached the temperature limit you set, so Cinder stopped the test.".into(),
        hot_max: Some(95.0),
        ..cpu.clone()
    };
    let st = Stress::with(vec![stopped, Record { at: gpu.at - 3600, when: "2026-12-12 19:14:05".into(), ..gpu }, cpu.clone()]);
    let mut state = lock(&st.state);
    match phase {
        Demo::Idle => {}
        Demo::Running => state.live = Some(Live { rec: Record { ran_s: 200.0, clock_start: None, clock_end: None, ..cpu }, t0, starting: false, stopping: false }),
        Demo::Finished => state.last = Some(cpu),
    }
    drop(state);
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::{Core, Frame, Throttle, why};
    use std::sync::atomic::AtomicBool;

    fn sample(t: f64, set: &[(usize, f32)]) -> Sample {
        let mut s = Sample { t, ..Default::default() };
        for &(i, x) in set {
            s.v[i] = x;
        }
        s
    }

    fn plan(kind: Kind, secs: u32) -> Plan {
        Plan { kind, secs, ..Default::default() }
    }

    fn work(work: f64) -> Beat {
        Beat { work, ..Default::default() }
    }

    /// A run that has seen `first`, on a PC with nothing special about it.
    fn run(plan: &Plan, first: &Sample) -> Run {
        Run::new(plan, &Info::default(), first, None, 20)
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!((duration_text(30), duration_text(60), duration_text(600), duration_text(3600), duration_text(7200)), ("30 seconds".into(), "60 seconds".into(), "10 minutes".into(), "60 minutes".into(), "2 hours".into()));
        assert_eq!(duration_text(1), "1 second");
        assert_eq!([0.0, 59.4, 252.0, 3723.0, -5.0, f32::NAN].map(mmss), ["0:00", "0:59", "4:12", "1:02:03", "0:00", "0:00"]);
    }

    #[test]
    fn a_test_that_runs_its_time_keeps_the_figures() {
        let p = Plan { label: "Stock".into(), ..plan(Kind::Cpu, 5) };
        let at = |t: f64, temp: f32, mhz: f32, w: f32, fan: f32| sample(t, &[(m::CPU_TEMP, temp - 2.0), (m::CPU_HOT, temp), (m::CPU_MHZ, mhz), (m::CPU_W, w), (m::CPU_USE, 100.0), (m::FAN1 + 2, fan), (m::GPU_FAN, 600.0), (m::GPU_FAN_PCT, fan / 40.0)]);
        let info = Info { cpu_name: "Some CPU".into(), ..Default::default() };
        let mut r = Run::new(&p, &info, &at(100.0, 40.0, 800.0, 20.0, 500.0), None, 20);
        let feed = [(70.0, 4900.0, 220.0, 900.0), (80.0, 4700.0, 200.0, 1400.0), (84.0, 4500.0, 180.0, 1800.0), (83.0, 4500.0, 180.0, 1750.0)];
        for (n, (temp, mhz, w, fan)) in feed.into_iter().enumerate() {
            let t = n as f32 + 1.0;
            // two looks per sample: the second sees nothing new and must not count it twice
            assert_eq!(r.step(t - 0.5, work(500.0 * t as f64), &at(100.0 + t as f64, temp, mhz, w, fan), 0), None);
            assert_eq!(r.step(t, work(1000.0 * t as f64), &at(100.0 + t as f64, temp, mhz, w, fan), 0), None);
        }
        let stop = r.step(5.0, work(5000.0), &at(104.0, 83.0, 4500.0, 180.0, 1750.0), 0).unwrap();
        assert_eq!(stop, (End::Done, String::new()));
        let rec = r.finish(stop);
        assert_eq!((rec.kind, rec.label.as_str(), rec.part.as_str(), rec.threads, rec.unit.as_str()), (Kind::Cpu, "Stock", "Some CPU", 20, "blocks"));
        assert_eq!((rec.end, rec.ended.as_str(), rec.ran_s, rec.score), (End::Done, "", 5.0, Some(1000.0)));
        // the idle sample from before the start isn't part of the test
        assert_eq!((rec.temp_max, rec.hot_max, rec.mem_temp_max), (Some(82.0), Some(84.0), None));
        assert_eq!((rec.clock_avg, rec.clock_min, rec.clock_max), (Some(4650.0), Some(4500.0), Some(4900.0)));
        assert_eq!((rec.power_avg, rec.power_max, rec.use_avg, rec.fan_max, rec.fan_pct_max), (Some(195.0), Some(220.0), Some(100.0), Some(1800.0), Some(45.0)));
        // too short to tell boost from sustained speed, and nothing on this PC says what holds the processor back
        assert_eq!((rec.clock_start, rec.clock_end, rec.throttle_s, rec.thermal_s, rec.errors.len()), (None, None, None, None, 0));
    }

    #[test]
    fn missing_readings_stay_missing() {
        // Windows without a kernel driver: no processor temperature, power or fans at all
        let mut r = run(&plan(Kind::Cpu, 2), &sample(0.0, &[]));
        assert_eq!(r.step(1.0, work(10.0), &sample(1.0, &[(m::CPU_MHZ, 4000.0)]), 0), None);
        let stop = r.step(2.0, work(20.0), &sample(2.0, &[(m::CPU_MHZ, 4000.0)]), 0).unwrap();
        let rec = r.finish(stop);
        assert_eq!((rec.temp_max, rec.hot_max, rec.power_avg, rec.power_max, rec.fan_max, rec.use_avg), (None, None, None, None, None, None));
        assert_eq!((rec.clock_avg, rec.end, rec.fan_pct_max), (Some(4000.0), End::Done, None));
        // a card that gives its fan only as a percentage (NVIDIA): that is kept, and no speed is made up
        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[]));
        r.step(1.0, work(1.0), &sample(1.0, &[(m::GPU_FAN_PCT, 40.0)]), 0);
        r.step(2.0, work(2.0), &sample(2.0, &[(m::GPU_FAN_PCT, 62.0)]), 0);
        assert_eq!((r.rec.fan_max, r.rec.fan_pct_max), (None, Some(62.0)));
    }

    #[test]
    fn stopping_by_hand_keeps_the_result() {
        for (asked, text) in [(ASK_USER, "You stopped it."), (ASK_CLOSING, "Cinder was closed while it ran.")] {
            let mut r = run(&plan(Kind::Cpu, 600), &sample(0.0, &[(m::CPU_HOT, 40.0)]));
            assert_eq!(r.step(1.0, work(900.0), &sample(1.0, &[(m::CPU_HOT, 60.0)]), 0), None);
            let stop = r.step(2.0, work(1800.0), &sample(2.0, &[(m::CPU_HOT, 70.0)]), asked).unwrap();
            let rec = r.finish(stop);
            assert_eq!((rec.end, rec.ended.as_str(), rec.ran_s, rec.score, rec.hot_max), (End::Stopped, text, 2.0, Some(900.0), Some(70.0)));
        }
    }

    #[test]
    fn each_safety_limit_stops_the_test() {
        let stop = Safety { cpu_c: 90.0, gpu_c: 80.0, gpu_hot_c: 100.0, gpu_mem_c: 95.0 };
        let cool = [(m::CPU_HOT, 50.0), (m::GPU_EDGE, 50.0), (m::GPU_HOT, 60.0), (m::GPU_MEMT, 55.0)];
        for (kind, idx, at, name) in [(Kind::Cpu, m::CPU_HOT, 90.0, "processor"), (Kind::Gpu, m::GPU_EDGE, 80.0, "graphics chip"), (Kind::Gpu, m::GPU_HOT, 100.0, "graphics hotspot"), (Kind::Gpu, m::GPU_MEMT, 95.0, "graphics memory")] {
            let p = Plan { stop, ..plan(kind, 600) };
            let mut r = run(&p, &sample(0.0, &cool));
            let with = |t: f64, x: f32| {
                let mut s = sample(t, &cool);
                s.v[idx] = x;
                s
            };
            assert_eq!(r.step(1.0, work(1.0), &with(1.0, at - 0.5), 0), None, "{name}: just under its limit");
            let (end, text) = r.step(2.0, work(2.0), &with(2.0, at), 0).unwrap();
            assert_eq!((end, text), (End::Safety, format!("The {name} reached the temperature limit you set, so Cinder stopped the test.")));
        }
        // a processor test doesn't stop for the graphics card's heat, nor the other way round
        let mut r = run(&Plan { stop, ..plan(Kind::Cpu, 600) }, &sample(0.0, &cool));
        assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &[(m::CPU_HOT, 50.0), (m::GPU_HOT, 120.0)]), 0), None);
        let mut r = run(&Plan { stop, ..plan(Kind::Gpu, 600) }, &sample(0.0, &cool));
        assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &[(m::CPU_HOT, 120.0), (m::GPU_EDGE, 50.0)]), 0), None);
        // a limit that isn't a number can't switch the check off
        let broken = Safety { cpu_c: f32::NAN, ..stop };
        let mut r = run(&Plan { stop: broken, ..plan(Kind::Cpu, 600) }, &sample(0.0, &cool));
        assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &[(m::CPU_HOT, 95.0)]), 0).unwrap().0, End::Safety);
    }

    #[test]
    fn a_processor_test_stops_on_the_hotter_of_the_whole_processors_reading_and_its_hottest_cores() {
        let stop = Safety { cpu_c: 90.0, ..Default::default() };
        // whichever of the two this PC has, and whichever is the hotter where it has both
        for (name, cool, hot) in [
            ("the whole processor's is the hotter", vec![(m::CPU_TEMP, 60.0), (m::CPU_HOT, 55.0)], vec![(m::CPU_TEMP, 90.0), (m::CPU_HOT, 82.0)]),
            ("a core is the hotter", vec![(m::CPU_TEMP, 60.0), (m::CPU_HOT, 62.0)], vec![(m::CPU_TEMP, 84.0), (m::CPU_HOT, 90.0)]),
            ("only the whole processor's", vec![(m::CPU_TEMP, 60.0)], vec![(m::CPU_TEMP, 90.0)]),
            ("only the cores'", vec![(m::CPU_HOT, 60.0)], vec![(m::CPU_HOT, 90.0)]),
        ] {
            assert!(!blind(Kind::Cpu, &sample(0.0, &cool)), "{name}");
            let mut r = run(&Plan { stop, ..plan(Kind::Cpu, 600) }, &sample(0.0, &cool));
            assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &cool), 0), None, "{name}");
            assert_eq!(r.step(2.0, work(2.0), &sample(2.0, &hot), 0).map(|stop| stop.0), Some(End::Safety), "{name}");
            // the peak the result shows is the reading that ended it
            assert_eq!(r.rec.hot_max, Some(90.0), "{name}");
        }
        // one of the two going away is no lost reading while the other still watches
        let mut r = run(&Plan { stop, ..plan(Kind::Cpu, 600) }, &sample(0.0, &[(m::CPU_TEMP, 60.0), (m::CPU_HOT, 62.0)]));
        assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &[(m::CPU_TEMP, 60.0)]), 0), None);
        assert_eq!(r.step(LOST_S + 2.0, work(2.0), &sample(2.0, &[(m::CPU_TEMP, 61.0)]), 0), None);
    }

    #[test]
    fn a_reading_that_disappears_stops_the_test() {
        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[(m::GPU_EDGE, 50.0)]));
        // the hotspot was never there (NVIDIA, Intel): its absence means nothing
        assert_eq!(r.step(1.0, work(1.0), &sample(1.0, &[(m::GPU_EDGE, 60.0)]), 0), None);
        // gone for a few seconds, then back: carry on
        for t in 2..=6 {
            assert_eq!(r.step(t as f32, work(1.0), &sample(t as f64, &[]), 0), None, "{t} s");
        }
        assert_eq!(r.step(7.0, work(1.0), &sample(7.0, &[(m::GPU_EDGE, 61.0)]), 0), None);
        // gone for good
        for t in 8..=13 {
            assert_eq!(r.step(t as f32, work(1.0), &sample(t as f64, &[]), 0), None, "{t} s");
        }
        let (end, text) = r.step(14.0, work(1.0), &sample(14.0, &[]), 0).unwrap();
        assert_eq!((end, text.as_str()), (End::Safety, "The graphics chip's temperature reading disappeared. Cinder could no longer watch it, so it stopped the test."));
        // a card that was asleep when the test began: its reading counts from when it first shows
        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[]));
        for t in 1..=20 {
            assert_eq!(r.step(t as f32, work(1.0), &sample(t as f64, &[]), 0), None);
        }
        assert_eq!(r.step(21.0, work(1.0), &sample(21.0, &[(m::GPU_EDGE, 95.0)]), 0).unwrap().0, End::Safety, "and its limit applies as soon as it does");
        // the dialog promised its limit: awake without its temperature, the test can't go on
        let asleep = |t: f64| Sample { gpu_asleep: true, asleep_temps: vec![m::GPU_EDGE], ..sample(t, &[]) };
        let mut r = run(&plan(Kind::Gpu, 600), &asleep(0.0));
        for t in 1..=10 {
            assert_eq!(r.step(t as f32, work(1.0), &asleep(t as f64), 0), None, "asleep at {t} s");
        }
        for t in 11..=16 {
            assert_eq!(r.step(t as f32, work(1.0), &sample(t as f64, &[]), 0), None, "awake at {t} s");
        }
        assert_eq!(r.step(17.0, work(1.0), &sample(17.0, &[]), 0).unwrap().0, End::Safety);
    }

    #[test]
    fn a_stalled_sampler_stops_the_test() {
        let mut r = run(&plan(Kind::Cpu, 600), &sample(50.0, &[(m::CPU_HOT, 50.0)]));
        assert_eq!(r.step(1.0, work(1.0), &sample(51.0, &[(m::CPU_HOT, 70.0)]), 0), None);
        // the same sample again and again: a slow update rate (one every 5 s) is fine…
        for half in 3..=25 {
            assert_eq!(r.step(half as f32 / 2.0, work(1.0), &sample(51.0, &[(m::CPU_HOT, 70.0)]), 0), None, "{half}");
        }
        // …twelve seconds without one is not
        let (end, text) = r.step(13.0, work(1.0), &sample(51.0, &[(m::CPU_HOT, 70.0)]), 0).unwrap();
        assert_eq!((end, text.as_str()), (End::Safety, "Cinder's readings stopped updating. It could no longer watch the hardware, so it stopped the test."));
    }

    #[test]
    fn a_fault_or_a_dead_load_fails_the_test() {
        let hot = sample(1.0, &[(m::CPU_HOT, 99.0)]);
        let mut r = run(&plan(Kind::Cpu, 1), &sample(0.0, &[(m::CPU_HOT, 50.0)]));
        let wrong = Beat { work: 10.0, errors: vec!["Thread 3 got a wrong answer.".into()], ..Default::default() };
        // the fault is the finding, even with the limit reached, Stop pressed and the time up in the same moment
        let stop = r.step(1.0, wrong, &hot, ASK_USER).unwrap();
        assert_eq!(stop, (End::Failed, "The processor gave a wrong answer, so it isn't stable at its current settings.".into()));
        assert_eq!(r.finish(stop).errors, ["Thread 3 got a wrong answer."]);

        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[]));
        let reset = Beat { work: 10.0, errors: vec!["The graphics driver was reset.".into()], dead: Some("The test window was closed.".into()), closed: true };
        assert_eq!(r.step(1.0, reset, &sample(1.0, &[]), 0).unwrap(), (End::Failed, "The graphics test reported a fault.".into()));

        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[]));
        let dead = Beat { work: 10.0, dead: Some("The test program ended by itself.".into()), ..Default::default() };
        assert_eq!(r.step(1.0, dead, &sample(1.0, &[]), 0).unwrap(), (End::Failed, "The load stopped by itself. The test program ended by itself.".into()));

        // the user closing the test's window is their way of stopping it: no fault, and the figures are kept
        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[]));
        let closed = Beat { work: 10.0, dead: Some("The test window was closed.".into()), closed: true, ..Default::default() };
        let stop = r.step(2.0, closed, &sample(1.0, &[(m::GPU_EDGE, 70.0)]), 0).unwrap();
        assert_eq!(stop, (End::Stopped, "You closed the test window.".into()));
        let rec = r.finish(stop);
        assert_eq!((rec.end, rec.score, rec.temp_max, rec.errors.len()), (End::Stopped, Some(5.0), Some(70.0), 0));

        // a load that floods errors doesn't flood the saved result
        let mut r = run(&plan(Kind::Cpu, 600), &sample(0.0, &[]));
        let flood = Beat { work: 1.0, errors: vec!["wrong".into(); 500], ..Default::default() };
        let stop = r.step(1.0, flood, &sample(1.0, &[]), 0).unwrap();
        assert_eq!(r.finish(stop).errors.len(), 8);
    }

    #[test]
    fn a_thermal_emergency_stops_a_graphics_test() {
        let with = |limit| Sample { gpu_limit: limit, ..sample(1.0, &[(m::GPU_EDGE, 70.0)]) };
        let mut r = run(&plan(Kind::Gpu, 600), &sample(0.0, &[(m::GPU_EDGE, 50.0)]));
        // routine limits (power, a temperature being held) are what a stress test is for
        assert_eq!(r.step(1.0, work(1.0), &with(Some((Level::Info, "Limited by power"))), 0), None);
        assert_eq!(r.step(1.5, work(1.0), &Sample { t: 2.0, ..with(Some((Level::Warn, "Limited by hotspot temp"))) }, 0), None);
        let (end, text) = r.step(2.0, work(1.0), &Sample { t: 3.0, ..with(Some((Level::Crit, "Thermal emergency"))) }, 0).unwrap();
        assert_eq!((end, text.as_str()), (End::Safety, "The graphics card reported “Thermal emergency”, so Cinder stopped the test."));
        // the graphics card's trouble doesn't end a processor test
        let mut r = run(&plan(Kind::Cpu, 600), &sample(0.0, &[]));
        assert_eq!(r.step(1.0, work(1.0), &with(Some((Level::Crit, "Thermal emergency"))), 0), None);
    }

    #[test]
    fn throttling_is_timed_only_where_it_can_be_told() {
        let thr = |t: f64, can: u8, now: u8, ms: Option<u64>| Sample { cpu_thr: Throttle { can, now }, gpu_thr: Throttle { can: why::THERMAL, now: why::THERMAL }, cpu_throttle_ms: ms, ..sample(t, &[]) };
        // `can == 0`: nothing is known, which is not "no throttling"
        let mut r = run(&plan(Kind::Cpu, 600), &thr(0.0, 0, 0, None));
        for t in 1..=5 {
            assert_eq!(r.step(t as f32, work(1.0), &thr(t as f64, 0, 0, None), 0), None);
        }
        assert_eq!((r.rec.throttle_s, r.rec.throttle_why, r.rec.throttle_can, r.rec.thermal_s), (None, 0, 0, None));

        // told, and never held back: a real zero
        let can = why::THERMAL | why::POWER;
        let mut r = run(&plan(Kind::Cpu, 600), &thr(0.0, can, 0, Some(5000)));
        for t in 1..=5 {
            r.step(t as f32, work(1.0), &thr(t as f64, can, 0, Some(5000)), 0);
        }
        assert_eq!((r.rec.throttle_s, r.rec.throttle_why, r.rec.thermal_s), (Some(0.0), 0, Some(0.0)));
        // …of the reasons this PC can report, which the result keeps: the others weren't ruled out
        assert_eq!(r.rec.throttle_can, can);

        // held back by power for two samples a second apart, then by heat for one that came 2.5 s later; the
        // system's own counter (5 s of throttling before the test, 1.2 s during it) is kept beside that
        let mut r = run(&plan(Kind::Cpu, 600), &thr(10.0, can, 0, Some(5000)));
        let feed = [(11.0, 0, 5000), (12.0, why::POWER, 5000), (13.0, why::POWER, 5000), (15.5, why::THERMAL, 6200), (16.5, 0, 6200)];
        for (n, (t, now, ms)) in feed.into_iter().enumerate() {
            assert_eq!(r.step(n as f32 + 1.0, work(1.0), &thr(t, can, now, Some(ms)), 0), None);
        }
        assert_eq!((r.rec.throttle_s, r.rec.throttle_why, r.rec.thermal_s), (Some(4.5), can, Some(1.2)));
        // the graphics card's throttling isn't the processor's
        assert_eq!(r.rec.throttle_why & why::CURRENT, 0);

        // a graphics test reads the card's own, and never the processor's counter
        let mut r = run(&plan(Kind::Gpu, 600), &thr(0.0, can, 0, Some(5000)));
        r.step(1.0, work(1.0), &thr(1.0, can, why::POWER, Some(9000)), 0);
        assert_eq!((r.rec.throttle_s, r.rec.throttle_why, r.rec.throttle_can, r.rec.thermal_s), (Some(1.0), why::THERMAL, why::THERMAL, None));

        // the reasons appear partway (the helper starting): time before that isn't counted as clear or as held
        let mut r = run(&plan(Kind::Cpu, 600), &thr(0.0, 0, 0, None));
        r.step(1.0, work(1.0), &thr(1.0, 0, 0, None), 0);
        assert_eq!(r.rec.throttle_s, None);
        r.step(2.0, work(1.0), &thr(2.0, can, why::POWER, None), 0);
        assert_eq!(r.rec.throttle_s, Some(1.0));
        // a gap in the samples counts for ten seconds at most
        r.step(3.0, work(1.0), &thr(500.0, can, why::POWER, None), 0);
        assert_eq!(r.rec.throttle_s, Some(11.0));
    }

    #[test]
    fn a_test_over_before_the_next_sample_says_so() {
        // already too hot as it starts: what ended it is kept, the rest is marked as not read rather than missing
        for (kind, idx, x) in [(Kind::Cpu, m::CPU_HOT, 96.0), (Kind::Gpu, m::GPU_EDGE, 91.0), (Kind::Gpu, m::GPU_HOT, 106.0), (Kind::Gpu, m::GPU_MEMT, 101.0)] {
            let first = sample(5.0, &[(idx, x), (m::CPU_MHZ, 800.0), (m::GPU_SCLK, 300.0)]);
            let mut r = run(&plan(kind, 600), &first);
            assert_eq!(r.step(0.5, work(1.0), &first, 0).unwrap().0, End::Safety);
            let temps = [r.rec.temp_max, r.rec.hot_max, r.rec.mem_temp_max];
            assert_eq!(temps.iter().flatten().collect::<Vec<_>>(), [&x], "{idx}");
            assert!(temps[match idx { m::GPU_EDGE => 0, m::GPU_MEMT => 2, _ => 1 }] == Some(x), "{idx}: {temps:?}");
            assert!(r.rec.unread && r.rec.clock_avg.is_none());
        }
        let mut r = run(&plan(Kind::Cpu, 600), &sample(5.0, &[]));
        r.step(1.0, work(1.0), &sample(6.0, &[]), 0);
        assert!(!r.rec.unread, "a sample came, with nothing in it: the PC doesn't report these");
    }

    #[test]
    fn a_single_core_test_reads_its_own_core() {
        let cores = |mhz: [f32; 3]| mhz.map(|mhz| Core { mhz, usage: if mhz > 4000.0 { 100.0 } else { 3.0 }, ..Default::default() }).to_vec();
        let at = |t: f64, mhz: [f32; 3]| Sample { cores: cores(mhz), ..sample(t, &[(m::CPU_MHZ, 2000.0), (m::CPU_MHZ_MAX, 5200.0), (m::CPU_USE, 35.0)]) };
        let p = Plan { single: true, ..plan(Kind::Cpu, 600) };
        // tied to core 1
        let mut r = Run::new(&p, &Info::default(), &at(0.0, [800.0; 3]), Some(1), 1);
        r.step(1.0, work(1.0), &at(1.0, [900.0, 5000.0, 5200.0]), 0);
        r.step(2.0, work(1.0), &at(2.0, [900.0, 4800.0, 800.0]), 0);
        assert_eq!((r.rec.core, r.rec.clock_avg, r.rec.clock_max, r.rec.use_avg), (Some(1), Some(4900.0), Some(5000.0), Some(100.0)));
        // not tied (Windows): the fastest clock and the busiest thread
        let mut r = Run::new(&p, &Info::default(), &at(0.0, [800.0; 3]), None, 1);
        r.step(1.0, work(1.0), &at(1.0, [900.0, 5000.0, 5200.0]), 0);
        assert_eq!((r.rec.core, r.rec.clock_avg, r.rec.use_avg), (None, Some(5200.0), Some(100.0)));
        // a core number the sampler doesn't have is treated the same way, not as a crash
        let mut r = Run::new(&p, &Info::default(), &at(0.0, [800.0; 3]), Some(64), 1);
        r.step(1.0, work(1.0), &at(1.0, [900.0, 5000.0, 5200.0]), 0);
        assert_eq!(r.rec.clock_avg, Some(5200.0));
    }

    #[test]
    fn boost_and_sustained_clocks_are_kept_apart() {
        let mut r = run(&plan(Kind::Cpu, 60), &sample(0.0, &[]));
        let mut stop = None;
        for t in 1..=60 {
            let mhz = if t <= 20 { 5000.0 } else { 4400.0 };
            stop = r.step(t as f32, work(t as f64), &sample(t as f64, &[(m::CPU_MHZ, mhz)]), 0);
        }
        let rec = r.finish(stop.unwrap());
        assert_eq!((rec.clock_start, rec.clock_end, rec.clock_avg), (Some(5000.0), Some(4400.0), Some(4600.0)));
    }

    #[test]
    fn limits_come_from_the_hardware_where_known() {
        let known = Info { cpu_limit_c: 100.0, ..Default::default() };
        let unknown = Info { cpu_limit_c: f32::NAN, ..Default::default() };
        assert_eq!(Safety::for_pc(&known), Safety { cpu_c: 95.0, ..Default::default() });
        assert_eq!(Safety::for_pc(&Info { cpu_limit_c: 115.0, ..Default::default() }).cpu_c, 110.0);
        // unknown (Windows), or a value no processor has: the usual default
        for odd in [f32::NAN, 0.0, -40.0, 1000.0, f32::INFINITY] {
            assert_eq!(Safety::for_pc(&Info { cpu_limit_c: odd, ..Default::default() }), Safety::default(), "{odd}");
        }
        assert_eq!((limit_range(m::CPU_HOT, &known), limit_range(m::CPU_HOT, &unknown)), ((50.0, 105.0), (50.0, 105.0)));
        // every default sits inside the range its slider offers
        for kind in [Kind::Cpu, Kind::Gpu] {
            for (name, idx, limit) in watched(kind, &Safety::for_pc(&known)) {
                let (lo, hi) = limit_range(idx, &known);
                assert!(lo <= limit && limit <= hi, "{name}");
                let mut s = Safety::default();
                *s.limit_mut(idx) = 77.0;
                assert_eq!(watched(kind, &s).iter().find(|w| w.1 == idx).unwrap().2, 77.0, "{name}: its own limit");
            }
        }
        // no reading at all, or one of the three
        assert!(blind(Kind::Cpu, &sample(0.0, &[(m::GPU_EDGE, 50.0)])) && blind(Kind::Gpu, &sample(0.0, &[(m::CPU_HOT, 50.0)])));
        assert!(!blind(Kind::Cpu, &sample(0.0, &[(m::CPU_HOT, 50.0)])) && !blind(Kind::Gpu, &sample(0.0, &[(m::GPU_EDGE, 50.0)])));
        // a graphics card that's asleep: its limits hold once the test wakes it. One that gives no temperature awake
        // either (NVIDIA's without its driver library) still has none to stop at
        let asleep = |temps: &[usize]| Sample { gpu_asleep: true, asleep_temps: temps.to_vec(), ..Default::default() };
        assert!(!blind(Kind::Gpu, &asleep(&[m::GPU_EDGE])) && blind(Kind::Gpu, &asleep(&[])) && blind(Kind::Cpu, &asleep(&[m::GPU_EDGE])));
    }

    /// The results in a file, whatever state it's in.
    fn load(path: &Path) -> Vec<Record> {
        read(path).0
    }

    /// A file of this test's own in the tests' temp home.
    fn scratch(name: &str) -> PathBuf {
        let path = crate::settings::home().join(format!("stress-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn results_survive_a_restart() {
        let path = scratch("round-trip");
        assert!(load(&path).is_empty(), "no file yet");
        let recs = vec![demo_record(Kind::Cpu), demo_record(Kind::Gpu), Record { end: End::Failed, ended: "The processor gave a wrong answer.".into(), errors: vec!["Thread 3…".into()], throttle_s: None, core: Some(4), ..demo_record(Kind::Cpu) }];
        save(&path, &recs).unwrap();
        assert_eq!(load(&path), recs);
        // a result from before a field existed still loads, the new field at its default
        std::fs::write(&path, r#"[{"kind":"Gpu","secs":60,"ran_s":60.0,"score":120.5}]"#).unwrap();
        assert_eq!(load(&path), [Record { kind: Kind::Gpu, secs: 60, ran_s: 60.0, score: Some(120.5), ..Default::default() }]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_corrupt_results_file_is_tolerated() {
        let path = scratch("corrupt");
        let good = serde_json::to_string(&demo_record(Kind::Cpu)).unwrap();
        for (text, want) in [
            ("", 0),
            ("not json at all {{{", 0),
            ("{\"records\": []}", 0),
            ("[1, \"two\", null, [], {}]", 1), // an empty object is a result with nothing in it
            (&format!("[{good}, {{\"kind\": \"Toaster\"}}, {good}]"), 2),
            (&format!("[{good}, {{\"secs\": -5}}, {{\"score\": \"fast\"}}, {{\"throttle_why\": 70000}}]"), 1),
            (&format!("[{good}"), 0), // cut off mid-write by a power loss
        ] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(load(&path).len(), want, "{text:.60}");
        }
        // hostile numbers load as what they say or not at all, and saving over the wreck works
        std::fs::write(&path, r#"[{"level": 4000000000, "secs": 4294967295, "ran_s": 1e30, "score": 1e300, "temp_max": -1e9, "threads": 4000000000, "errors": ["x"]}]"#).unwrap();
        let recs = load(&path);
        assert_eq!((recs.len(), recs[0].level, recs[0].secs), (1, 4_000_000_000, u32::MAX));
        save(&path, &recs).unwrap();
        assert_eq!(load(&path), recs);
        // a folder where the file should be, and a file far too big to be ours
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(&path).unwrap();
        assert!(load(&path).is_empty());
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, vec![b' '; (4 << 20) + 1]).unwrap();
        assert!(load(&path).is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_damaged_results_file_is_set_aside_not_overwritten() {
        let path = scratch("aside");
        let aside = path.with_extension("bad.json");
        let _ = std::fs::remove_file(&aside);
        // nothing saved yet, or a good file: nothing to say, nothing set aside
        assert_eq!(load_kept(&path), (vec![], None, true));
        let good = vec![demo_record(Kind::Cpu), demo_record(Kind::Gpu)];
        save(&path, &good).unwrap();
        assert_eq!(load_kept(&path), (good.clone(), None, true));
        assert!(!aside.exists());
        // cut off mid-write, not a list, empty, far too big: moved aside whole, and the page is told
        let (text, big) = (serde_json::to_string(&good).unwrap(), " ".repeat((4 << 20) + 1));
        for bad in [&text[..text.len() / 2], "{\"records\": []}", "", &big] {
            std::fs::write(&path, bad).unwrap();
            let (recs, said, _) = load_kept(&path);
            let said = said.expect("the page is told");
            assert!(recs.is_empty() && said.starts_with("The saved results couldn't be read") && said.contains(".bad.json"), "{said}");
            assert!(!path.exists(), "moved, so the next result saved can't replace it");
            assert!(std::fs::read_to_string(&aside).unwrap() == bad, "the unreadable file is kept as it was");
            assert_eq!(load_kept(&path), (vec![], None, true), "and the next start has nothing to report");
        }
        // each under a name of its own: the newest didn't replace the ones before it
        let ours = format!("{}.bad", path.file_stem().unwrap().to_string_lossy());
        let copies: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&ours)).map(|e| e.path()).collect();
        assert_eq!(copies.len(), 4, "{copies:?}");
        copies.iter().for_each(|c| std::fs::remove_file(c).unwrap());
        // one entry that can't be read among good ones: those are kept, and the file as it was is copied aside
        let part = format!("[{}, {{\"kind\": \"Toaster\"}}, {}]", serde_json::to_string(&good[0]).unwrap(), serde_json::to_string(&good[1]).unwrap());
        std::fs::write(&path, &part).unwrap();
        let (recs, said, _) = load_kept(&path);
        let said = said.expect("the page is told");
        assert!(recs == good && said.starts_with("1 saved result couldn't be read and was left out") && said.contains(".bad.json"), "{said}");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), part);
        // so the next result saved over the file loses nothing
        save(&path, &recs).unwrap();
        assert_eq!(load_kept(&path), (good, None, true));
        let _ = (std::fs::remove_file(&path), std::fs::remove_file(&aside));
    }

    #[test]
    fn a_results_file_that_cant_be_set_aside_is_left_alone() {
        let path = scratch("stuck");
        // something lies where the copy would go, so neither a rename nor a copy gets there
        let aside = path.with_extension("bad.json");
        std::fs::create_dir_all(aside.join("x")).unwrap();
        let good = serde_json::to_string(&demo_record(Kind::Cpu)).unwrap();
        for (text, left) in [("{ not json".to_string(), 0), (format!("[{good}, {{\"kind\": \"Toaster\"}}]"), 1)] {
            std::fs::write(&path, &text).unwrap();
            // (`start` hands `path` to the test's runner, which saves nothing without one)
            let st = Stress::load(path.clone());
            let view = st.view();
            assert!(st.path.is_none() && view.records.len() == left, "{:?}", st.path);
            assert!(view.notice.as_deref().is_some_and(|n| n.ends_with(" The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.")), "{:?}", view.notice);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        // a file that could be read is saved to
        std::fs::write(&path, format!("[{good}]")).unwrap();
        assert_eq!(Stress::load(path.clone()).path.as_ref(), Some(&path));
        let _ = (std::fs::remove_file(&path), std::fs::remove_dir_all(&aside));
    }

    #[test]
    fn a_pc_that_slept_ends_the_test_without_a_fault() {
        let ms = Duration::from_millis;
        // (how long a half-second wait took) → the test is ended?
        for (waited, ends) in [(500, false), (750, false), (5400, false), (5600, true), (3_600_000, true)] {
            assert_eq!(slept(ms(waited), ms(waited), ms(500)).is_some(), ends, "{waited} ms");
        }
        // Linux: the ordinary clock stood still through the minute's sleep
        let (end, text) = slept(ms(500), ms(60_000), ms(500)).unwrap();
        assert!(end == End::Stopped && text.contains("slept"), "{text}");
    }

    #[test]
    fn saved_results_are_bounded() {
        let path = scratch("bounded");
        let recs: Vec<Record> = (0..KEEP as u64 + 30).map(|at| Record { at, ..Default::default() }).collect();
        save(&path, &recs).unwrap();
        let back = load(&path);
        assert_eq!((back.len(), back[0].at, back[KEEP - 1].at), (KEEP, 30, KEEP as u64 + 29), "the newest are kept");
        // a file someone padded by hand is cut down on the way in
        std::fs::write(&path, serde_json::to_vec(&recs).unwrap()).unwrap();
        assert_eq!(load(&path).len(), KEEP);
        let _ = std::fs::remove_file(&path);
    }

    /// A load that does what its script says, and tells the test when it was ended.
    struct Fake {
        script: VecDeque<Beat>,
        work: f64,
        ended: Arc<AtomicBool>,
        /// What throttling events were tagged with while it ran.
        tagged: Arc<Mutex<Option<String>>>,
        /// While set it reports no work, like a graphics test still opening its window.
        slow: Arc<AtomicBool>,
        /// Set if the test no longer counted as running while its load still existed.
        early: Arc<AtomicBool>,
        state: Arc<Mutex<State>>,
    }

    impl Load for Fake {
        fn beat(&mut self) -> Beat {
            *lock(&self.tagged) = crate::activity::current();
            if !self.slow.load(Relaxed) {
                self.work += 10.0;
            }
            Beat { work: self.work, ..self.script.pop_front().unwrap_or_default() }
        }
        fn stop(&mut self) {
            self.ended.store(true, Relaxed);
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.ended.store(true, Relaxed);
            if lock(&self.state).live.is_none() {
                self.early.store(true, Relaxed);
            }
        }
    }

    /// A `Shared` with one sample in it, as after the sampler's first pass.
    fn shared_with(s: Sample) -> Arc<Mutex<Shared>> {
        let mut data = Shared::default();
        data.hist.push_back(Frame { t: s.t, v: s.v });
        data.now = s;
        Arc::new(Mutex::new(data))
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(20), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_drive_benchmark_keeps_a_stress_test_from_starting() {
        let st = Stress::with(Vec::new());
        // (retried: another test may clear the tag for a moment. Nothing can really start here: there's no sample)
        wait_for("the refusal", || {
            crate::activity::set_bench(Some("Drive benchmark"));
            start(&st, plan(Kind::Cpu, 600), Arc::new(Mutex::new(Shared::default())), egui::Context::default()).is_err_and(|e| e == "Drive benchmark is running. Stop it before starting a stress test.")
        });
        crate::activity::set_bench(None);
        assert!(st.view().live.is_none() && st.view().error.is_none());
    }

    /// The whole runner on its own thread, with a fake load and hand-fed samples. One test, so that nothing else in
    /// this module sets the activity tag at the same time.
    #[test]
    fn the_runner_starts_one_test_tags_it_and_always_ends_the_load() {
        let fast = Duration::from_millis(5);
        let (ended, tagged) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let (slow, early) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let st = Stress::with(Vec::new());
        let state = st.state.clone();
        let fake = |script: Vec<Beat>| {
            let (ended, tagged, slow, early, state) = (ended.clone(), tagged.clone(), slow.clone(), early.clone(), state.clone());
            move |_: &Info| Ok::<Made, String>(Made { load: Box::new(Fake { script: script.into(), work: 0.0, ended, tagged, slow, early, state }), core: None, threads: 20 })
        };
        let path = scratch("runner");

        // before the first sample there's nothing to watch a test with
        let empty = Arc::new(Mutex::new(Shared::default()));
        assert_eq!(launch(&st, plan(Kind::Cpu, 600), empty, || {}, fake(vec![]), None, fast).unwrap_err(), "Cinder is still reading this PC's hardware. Try again in a moment.");
        assert!(st.view().live.is_none() && st.status().is_none());

        // a test that runs until Stop; a second one is refused meanwhile. What was said about the saved results at
        // startup outlasts the start, unlike the last test's own problem
        (lock(&state).notice, lock(&state).error) = (Some("The saved results couldn't be read.".into()), Some("Couldn't save the result.".into()));
        let shared = shared_with(sample(7.0, &[(m::CPU_HOT, 60.0), (m::CPU_MHZ, 4800.0)]));
        launch(&st, plan(Kind::Cpu, 600), shared.clone(), || {}, fake(vec![]), Some(path.clone()), fast).unwrap();
        assert_eq!(launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, fake(vec![]), None, fast).unwrap_err(), "A stress test is already running. Stop it before starting another.");
        wait_for("the first beats", || st.view().live.is_some_and(|l| !l.starting && l.rec.ran_s > 0.0));
        let live = st.view().live.unwrap();
        assert_eq!((live.t0, live.rec.kind, live.rec.secs, live.rec.threads, live.stopping), (7.0, Kind::Cpu, 600, 20, false));
        // (waited for, here and below: another module's test may touch the tag for a moment)
        wait_for("throttling events to be tagged while it runs", || lock(&tagged).as_deref() == Some("CPU stress test"));
        assert!(st.status().unwrap().starts_with("CPU stress test "), "{:?}", st.status());
        lock(&shared).now = sample(8.0, &[(m::CPU_HOT, 71.0), (m::CPU_MHZ, 4700.0)]);
        wait_for("the new sample", || st.view().live.is_some_and(|l| l.rec.hot_max == Some(71.0)));
        assert!(!ended.load(Relaxed));
        stop(&st);
        wait_for("the stop", || st.view().live.is_none());
        let view = st.view();
        let rec = view.last.clone().unwrap();
        assert_eq!((rec.end, rec.ended.as_str(), rec.hot_max, rec.clock_max), (End::Stopped, "You stopped it.", Some(71.0), Some(4700.0)));
        assert!(rec.at > 1_700_000_000 && rec.when.len() == 19 && rec.ran_s < 20.0, "{rec:?}");
        assert!(ended.load(Relaxed), "stopping ends the load");
        assert_eq!((view.records.as_slice(), load(&path).as_slice(), view.error), ([rec.clone()].as_slice(), [rec].as_slice(), None), "kept and saved");
        assert_eq!(view.notice.as_deref(), Some("The saved results couldn't be read."));
        wait_for("the tag to be cleared", || crate::activity::current().as_deref() != Some("CPU stress test"));
        assert_eq!(st.status(), None);
        stop(&st); // with nothing running: nothing happens

        // a load that reports a fault: the test ends by itself, failed, with the load ended
        ended.store(false, Relaxed);
        let faulty = vec![Beat::default(), Beat { errors: vec!["The graphics driver was reset.".into()], ..Default::default() }];
        launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, fake(faulty), Some(path.clone()), fast).unwrap();
        wait_for("the fault", || st.view().live.is_none());
        let view = st.view();
        assert_eq!((view.records.len(), view.last.as_ref().map(|r| (r.kind, r.end, r.errors.len()))), (2, Some((Kind::Gpu, End::Failed, 1))));
        assert!(ended.load(Relaxed) && load(&path).len() == 2);

        // a load that can't start: said on the page, nothing filed, nothing left running
        let broken = |_: &Info| Err::<Made, _>("The graphics stress test couldn't open its window.".to_string());
        launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, broken, Some(path.clone()), fast).unwrap();
        wait_for("the failed start", || st.view().live.is_none());
        let view = st.view();
        assert_eq!((view.error.as_deref(), view.records.len()), (Some("The graphics stress test couldn't open its window."), 2));
        wait_for("the tag to be cleared", || crate::activity::current().as_deref() != Some("GPU stress test"));

        // a load that finds out only once it's up that it can't run here: the same
        ended.store(false, Relaxed);
        let unable = vec![Beat { dead: Some("This PC is drawing with a software renderer.".into()), ..Default::default() }];
        launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, fake(unable), Some(path.clone()), fast).unwrap();
        wait_for("the test that can't run", || st.view().live.is_none());
        let view = st.view();
        assert_eq!((view.error.as_deref(), view.records.len(), load(&path).len()), (Some("This PC is drawing with a software renderer."), 2, 2));
        assert!(ended.load(Relaxed));

        // a result that can't be saved (a folder in the file's place) is still shown, with the reason
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir_all(&path).unwrap();
        launch(&st, plan(Kind::Cpu, 0), shared.clone(), || {}, fake(vec![]), Some(path.clone()), fast).unwrap();
        wait_for("the short test", || st.view().live.is_none());
        let view = st.view();
        assert_eq!((view.records.len(), view.last.as_ref().map(|r| r.end)), (3, Some(End::Done)));
        assert!(view.error.as_deref().is_some_and(|e| e.starts_with("Couldn't save the result: ")), "{:?}", view.error);
        std::fs::remove_dir(&path).unwrap();
        let _ = std::fs::remove_file(path.with_extension("tmp"));

        // a bug in a load (its beat panics): the load is still ended, and another test can start afterwards.
        // (Release builds abort on a panic, which ends the whole program and the load with it.)
        if cfg!(panic = "unwind") {
            let gone = Arc::new(AtomicBool::new(false));
            let g = gone.clone();
            launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, move |_: &Info| Ok::<Made, String>(Made { load: Box::new(Bomb(g)), core: None, threads: 0 }), None, fast).unwrap();
            wait_for("the panic", || gone.load(Relaxed) && st.view().live.is_none());
            assert_eq!((st.view().records.len(), st.status()), (3, None));
        }

        // a load that takes a while to get going (a graphics test opening its window): the clock, the score and the
        // figures start with its first work, and what was read before that isn't part of the result
        slow.store(true, Relaxed);
        lock(&shared).now = sample(20.0, &[(m::CPU_HOT, 80.0)]);
        launch(&st, plan(Kind::Cpu, 600), shared.clone(), || {}, fake(vec![]), None, fast).unwrap();
        wait_for("readings while it starts", || {
            lock(&shared).now.t += 1.0;
            st.view().live.is_some_and(|l| l.rec.hot_max == Some(80.0))
        });
        let live = st.view().live.unwrap();
        assert!(live.starting && live.rec.ran_s == 0.0 && live.rec.score.is_none(), "{:?}", live.rec);
        assert_eq!(st.status().as_deref(), Some("CPU stress test starting"));
        slow.store(false, Relaxed);
        wait_for("the load's first work", || st.view().live.is_some_and(|l| !l.starting));
        lock(&shared).now = sample(1000.0, &[(m::CPU_HOT, 70.0)]);
        wait_for("a reading from the test itself", || st.view().live.is_some_and(|l| l.rec.hot_max == Some(70.0)));
        stop(&st);
        wait_for("the stop", || st.view().live.is_none());
        assert_eq!(st.view().last.map(|r| (r.end, r.hot_max)), Some((End::Stopped, Some(70.0))), "the 80 °C from before the load got going isn't the test's");

        // a card that was asleep when the test began and wakes, without its temperature, before the load's first work:
        // the dialog promised its limit, so the test ends
        slow.store(true, Relaxed);
        lock(&shared).now = Sample { gpu_asleep: true, asleep_temps: vec![m::GPU_EDGE], ..sample(1000.1, &[]) };
        launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, fake(vec![]), None, fast).unwrap();
        wait_for("the load coming up", || st.view().live.is_some_and(|l| l.rec.threads == 20));
        lock(&shared).now = sample(1000.2, &[]);
        slow.store(false, Relaxed);
        wait_for("the load's first work", || st.view().live.is_some_and(|l| !l.starting));
        lock(&shared).now = sample(1000.3, &[]);
        wait_for("the end", || st.view().live.is_none());
        let rec = st.view().last.unwrap();
        assert!(rec.end == End::Safety && rec.ended.contains("temperature reading disappeared"), "{rec:?}");

        // another card is picked in Settings during a graphics test: its readings aren't the tested card's, so the
        // test ends, and none of them is counted
        ended.store(false, Relaxed);
        lock(&shared).now = sample(1001.0, &[(m::GPU_EDGE, 60.0)]);
        launch(&st, plan(Kind::Gpu, 600), shared.clone(), || {}, fake(vec![]), None, fast).unwrap();
        wait_for("the load", || st.view().live.is_some_and(|l| !l.starting));
        lock(&shared).now = sample(1002.0, &[(m::GPU_EDGE, 61.0)]);
        wait_for("a reading of the tested card", || st.view().live.is_some_and(|l| l.rec.temp_max == Some(61.0)));
        {
            let mut g = lock(&shared);
            (g.info.gpu_key, g.now) = ("0000:0a:00.0".into(), sample(1003.0, &[(m::GPU_EDGE, 80.0)]));
        }
        wait_for("the end", || st.view().live.is_none());
        let rec = st.view().last.unwrap();
        assert!(rec.end == End::Safety && rec.ended.contains("no longer shows the graphics card under test") && rec.temp_max == Some(61.0), "{rec:?}");
        assert!(ended.load(Relaxed));

        // the window closing mid-test: dropping the handle ends the load and waits for it
        ended.store(false, Relaxed);
        launch(&st, plan(Kind::Cpu, 600), shared.clone(), || {}, fake(vec![]), Some(path.clone()), fast).unwrap();
        wait_for("the load", || st.view().live.is_some_and(|l| !l.starting));
        drop(st);
        assert!(ended.load(Relaxed), "closing ends the load before the drop returns");
        // every test above still counted as running until its load was gone, so no second one could start beside it
        assert!(!early.load(Relaxed));
        let state = lock(&state);
        assert_eq!((state.live.is_none(), state.last.as_ref().map(|r| (r.end, r.ended.as_str()))), (true, Some((End::Stopped, "Cinder was closed while it ran."))));
        assert_eq!(load(&path).last().map(|r| r.end), Some(End::Stopped), "and its result is saved");
        let _ = std::fs::remove_file(&path);
    }

    /// A load whose beat panics, as a bug in a load would.
    struct Bomb(Arc<AtomicBool>);

    impl Load for Bomb {
        fn beat(&mut self) -> Beat {
            panic!("a made-up bug in a load (this panic is part of a test)");
        }
        fn stop(&mut self) {}
    }

    impl Drop for Bomb {
        fn drop(&mut self) {
            self.0.store(true, Relaxed);
        }
    }

    #[test]
    fn the_demo_states_start_nothing() {
        for phase in [Demo::Idle, Demo::Running, Demo::Finished] {
            let st = demo(phase, 100.0);
            let view = st.view();
            assert_eq!((view.live.is_some(), view.last.is_some(), view.records.len()), (phase == Demo::Running, phase == Demo::Finished, 3), "{phase:?}");
            assert!(lock(&st.guard.thread).is_none(), "{phase:?}: no runner thread");
        }
    }

    /// A real all-core test against this PC's own sensors, through the same `start` the warning dialog calls:
    /// `CINDER_SECS=12 cargo test --release -- --ignored --nocapture live_cpu_test`
    #[test]
    #[ignore = "loads every core for a while"]
    fn live_cpu_test() {
        let secs = std::env::var("CINDER_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(12);
        let ctx = egui::Context::default();
        let app = crate::app::App::build(&ctx, false, None);
        let (shared, ctl) = (app.shared.clone(), app.ctl.clone());
        let mut feeder = crate::sampler::Feeder::new(&shared, &ctl);
        let tick = |feeder: &mut crate::sampler::Feeder| {
            ctl.seen();
            feeder.tick(&shared, &ctl);
            std::thread::sleep(Duration::from_secs(1));
        };
        (0..3).for_each(|_| tick(&mut feeder));
        let st = Stress::default();
        let stop = Safety::for_pc(&shared.lock().unwrap().info);
        start(&st, Plan { kind: Kind::Cpu, secs, stop, label: "live".into(), ..Default::default() }, shared.clone(), ctx).unwrap();
        while st.view().live.is_some() {
            tick(&mut feeder);
        }
        let view = st.view();
        let rec = view.last.expect("a result");
        println!("{rec:#?}\nerror: {:?}", view.error);
        let now = shared.lock().unwrap().now.clone();
        println!("cpu_thr {:?} · throttle ms {:?} · activity {:?}", now.cpu_thr, now.cpu_throttle_ms, crate::activity::current());
        assert_eq!((rec.end, rec.errors.len()), (End::Done, 0));
        assert!(rec.score.is_some_and(|s| s > 0.0) && rec.use_avg.is_some_and(|u| u > 80.0), "the load ran and the sampler saw it");
        assert!(crate::activity::current().is_none(), "the test's name is cleared once it ends");
    }
}
