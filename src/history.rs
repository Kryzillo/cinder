//! Thermal throttling history: every time the processor or graphics card says it's being held back, with when, for
//! how long, why, and the readings around it. Kept across restarts in `settings::history_path()`.
//!
//! Events come only from what the hardware reports (`Sample::cpu_thr` / `gpu_thr`): a part that reports nothing gets
//! no events, which the page shows as "not reported", never as "no throttling". Temperature limits and the other
//! limits (power, current, voltage) are followed apart, so an hour at a power limit never hides a thermal event.

use crate::sampler::{GAP_S, Info, Level, Sample, Throttle, m, why};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The parts whose throttling is followed: `Event::device`.
pub const CPU: u8 = 0;
pub const GPU: u8 = 1;

/// Every reason that isn't a temperature.
const NOT_THERMAL: u8 = why::POWER | why::CURRENT | why::VOLTAGE | why::OTHER;
/// Throttling has to add up to this many seconds before it's an event: a one-second blip isn't one.
const DEBOUNCE_S: f64 = 3.0;
/// An event ends once nothing was throttled for this long, and shorter breaks belong to it: [temperature, other
/// limits]. A power limit comes and goes with every dip in load, so it gets the longer wait.
const HOLD_S: [f64; 2] = [15.0, 60.0];
/// How far back the readings before an event are kept, for its "before" figures and the start of its graph.
const LEAD_S: f64 = 30.0;
/// Points in an event's graph; a longer event keeps every other point and records half as often.
const TRACE_POINTS: usize = 48;
/// Events kept, the oldest dropped first: [temperature, other limits].
const KEEP: [usize; 2] = [400, 200];
/// While an event is going on the file is rewritten this often, so a crash loses little of it.
const CHECKPOINT_S: f64 = 300.0;
/// A saved file larger than this isn't Cinder's: full, it's about 1 MB.
const MAX_FILE: u64 = 8 << 20;
/// How busy a part has to be for its clock to say something about throttling, %: [processor, graphics card].
const LOADED: [f32; 2] = [50.0, 70.0];

/// One throttling event. Readings are `None` where the PC doesn't report them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    /// `CPU` or `GPU`.
    pub device: u8,
    /// The part's name when it happened.
    pub name: String,
    /// When it started: seconds since 1970, and the local date and time then (year, month, day, hour, minute, second).
    pub start: u64,
    pub at: [u32; 6],
    /// Seconds from the first throttled reading to the last.
    pub secs: f32,
    /// Seconds of those it was throttled for, its breaks left out; 0 in files from before this was counted (`held_s`).
    pub held: f32,
    /// Cinder stopped while this was going on: it may have lasted longer than `secs`.
    pub cut_short: bool,
    /// Every reason (`sampler::why` bits) in force at some point.
    pub why: u8,
    /// The most serious thing the driver said about it ("Limited by hotspot temp"); empty when it only gave the reason.
    pub detail: String,
    /// The hardware reported a thermal emergency, its last resort.
    pub emergency: bool,
    /// What the PC was busy with when it started: a stress test or a game, when that could be told.
    pub activity: Option<String>,
    /// Highest temperature, hottest spot and memory temperature during it, °C.
    pub temp_max: Option<f32>,
    pub hot_max: Option<f32>,
    pub mem_temp_max: Option<f32>,
    /// The clock in the 10 s before it, then its average and lowest during, MHz.
    pub clock_before: Option<f32>,
    pub clock_avg: Option<f32>,
    pub clock_min: Option<f32>,
    /// Power during it, W.
    pub power_avg: Option<f32>,
    pub power_max: Option<f32>,
    /// Average load during it, %.
    pub use_avg: Option<f32>,
    /// Measured: milliseconds the processor itself counted as thermal throttling (Intel on Linux).
    pub throttled_ms: Option<u64>,
    /// An estimate: how much lower the clock ran under load than under load just before, %. `None` when the part
    /// wasn't busy enough before or during for the comparison to mean anything.
    pub lost_pct: Option<f32>,
    /// The graph: seconds from the start (negative = before), temperature (the hottest spot where there is one), clock.
    pub trace: Vec<[Option<f32>; 3]>,
}

impl Event {
    /// A temperature limit was among the reasons.
    pub fn thermal(&self) -> bool {
        self.why & why::THERMAL != 0
    }

    /// Seconds it was throttled for: the whole length for an event from before its breaks were counted.
    pub fn held_s(&self) -> f32 {
        if self.held > 0.0 { self.held } else { self.secs }
    }
}

/// How much an event mattered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Minor,
    Moderate,
    Severe,
}

/// From the reasons, the time throttled and the estimated loss. A power or current limit is the hardware working as set
/// up, so alone it's never more than moderate.
pub fn severity(e: &Event) -> Severity {
    let (lost, held) = (e.lost_pct.unwrap_or(0.0), e.held_s());
    if !e.thermal() {
        return if lost >= 20.0 && held >= 60.0 { Severity::Moderate } else { Severity::Minor };
    }
    if e.emergency || held >= 300.0 || lost >= 20.0 {
        Severity::Severe
    } else if held >= 30.0 || lost >= 5.0 {
        Severity::Moderate
    } else {
        Severity::Minor
    }
}

/// Days since 1970-01-01 for a date, to tell which day an event was on (Howard Hinnant's days_from_civil).
pub fn day_number(y: u32, m: u32, d: u32) -> i64 {
    let (y, m, d) = (y as i64 - (m <= 2) as i64, m as i64, d as i64);
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1 - 719468
}

/// Now as Unix seconds, and how many seconds local time is ahead of it.
pub fn clock() -> (u64, i64) {
    let (now, l) = (crate::tune::unix_now(), crate::sys::local_time());
    let local = day_number(l[0], l[1], l[2]) * 86400 + (l[3] * 3600 + l[4] * 60 + l[5]) as i64;
    // time zones are whole quarter hours: the two clocks were read a moment apart
    (now, ((local - now as i64) as f64 / 900.0).round() as i64 * 900)
}

/// The months as every date on screen names them.
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// The date (year, month, day) of a day number: `day_number` backwards.
pub fn date_of(day: i64) -> (u32, u32, u32) {
    let z = day + 719468;
    let (era, doe) = (z.div_euclid(146097), z.rem_euclid(146097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + (m <= 2) as i64) as u32, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// The name a program goes by, from its path ("C:\Games\Example\Game.exe" is "Game"); `None` for the desktop and
/// Windows' own shells, which fill the screen without being what the PC is busy with.
#[cfg(any(windows, test))]
pub fn program_name(path: &str) -> Option<String> {
    let file = path.rsplit(['\\', '/']).next()?;
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    const SHELLS: [&str; 8] = ["explorer", "applicationframehost", "searchhost", "shellexperiencehost", "startmenuexperiencehost", "lockapp", "dwm", "textinputhost"];
    (!stem.is_empty() && !SHELLS.contains(&stem.to_ascii_lowercase().as_str())).then(|| stem.to_string())
}

fn some(x: f32) -> Option<f32> {
    x.is_finite().then_some(x)
}

/// One part's readings in a sample.
#[derive(Clone, Copy)]
struct Reading {
    thr: Throttle,
    chip: Option<(Level, &'static str)>,
    temp: f32,
    hot: f32,
    mem: f32,
    clock: f32,
    power: f32,
    load: f32,
}

impl Reading {
    fn of(s: &Sample, device: u8) -> Reading {
        let v = &s.v;
        if device == CPU {
            let (thr, chip) = s.cpu_held();
            Reading { thr, chip, temp: v[m::CPU_TEMP], hot: s.cpu_hottest(), mem: f32::NAN, clock: v[m::CPU_MHZ], power: v[m::CPU_W], load: v[m::CPU_USE] }
        } else {
            Reading { thr: s.gpu_thr, chip: s.gpu_limit, temp: v[m::GPU_EDGE], hot: v[m::GPU_HOT], mem: v[m::GPU_MEMT], clock: v[m::GPU_SCLK], power: v[m::GPU_W], load: v[m::GPU_USE] }
        }
    }

    /// The reasons in force that the part can really report.
    fn now(&self) -> u8 {
        self.thr.now & self.thr.can
    }
}

/// A running average: sum and count.
type Avg = [f64; 2];

fn add(a: &mut Avg, x: f32) {
    if x.is_finite() {
        (a[0], a[1]) = (a[0] + x as f64, a[1] + 1.0);
    }
}

fn mean(a: Avg) -> Option<f32> {
    (a[1] > 0.0).then(|| (a[0] / a[1]) as f32)
}

/// An event that's going on.
struct Live {
    ev: Event,
    /// On the samples' clock: when it started, the last throttled sample, and the last sample of any kind.
    t0: f64,
    last_on: f64,
    seen: f64,
    /// The clock under load just before, which the estimate compares with.
    base: Option<f32>,
    /// The processor's own throttle time counter when it started.
    ms0: Option<u64>,
    clock: Avg,
    loaded_clock: Avg,
    power: Avg,
    load: Avg,
    /// How serious `ev.detail` is; -1 while there's none.
    rank: i8,
    /// The graph: when the last point was taken, and the seconds between points.
    traced: f64,
    step: f64,
}

impl Live {
    /// Takes one sample's readings in. `mask`: the reasons this event is about.
    fn add(&mut self, t: f64, r: &Reading, mask: u8, device: u8) {
        let ev = &mut self.ev;
        let dt = t - std::mem::replace(&mut self.seen, t);
        if t - self.traced >= self.step {
            self.traced = t;
            ev.trace.push([some((t - self.t0) as f32), some(if r.hot.is_finite() { r.hot } else { r.temp }), some(r.clock)]);
            if ev.trace.len() > TRACE_POINTS {
                let mut i = 0;
                ev.trace.retain(|_| {
                    i += 1;
                    i % 2 == 1
                });
                self.step *= 2.0;
            }
        }
        if r.now() & mask == 0 {
            return;
        }
        // the figures and the time throttled only move while it's throttled, so a break in it never counts towards
        // them; the length takes in its breaks, but not the quiet wait before an event is called over
        self.last_on = t;
        add(&mut self.clock, r.clock);
        add(&mut self.power, r.power);
        add(&mut self.load, r.load);
        if r.load >= LOADED[device as usize] {
            add(&mut self.loaded_clock, r.clock);
        }
        // NaN.max(x) is x: a reading that isn't there never becomes a peak
        (ev.temp_max, ev.hot_max, ev.mem_temp_max) = (some(ev.temp_max.unwrap_or(f32::NAN).max(r.temp)), some(ev.hot_max.unwrap_or(f32::NAN).max(r.hot)), some(ev.mem_temp_max.unwrap_or(f32::NAN).max(r.mem)));
        (ev.clock_min, ev.power_max) = (some(ev.clock_min.unwrap_or(f32::NAN).min(r.clock)), some(ev.power_max.unwrap_or(f32::NAN).max(r.power)));
        ev.secs = (t - self.t0).max(0.0) as f32;
        ev.held += dt as f32;
        // a thermal event lists what else was limiting; the other limits' event leaves temperature to the thermal one
        ev.why |= if mask == why::THERMAL { r.now() } else { r.now() & mask };
        // the decoders put temperature first, so a card's chip is about heat exactly when heat is among the reasons;
        // the processor's (a thermal zone of the PC) is about whatever is in force
        if let Some((level, text)) = r.chip.filter(|_| device == CPU || (mask == why::THERMAL) == (r.now() & why::THERMAL != 0))
            && level as i8 > self.rank
        {
            (self.rank, ev.detail) = (level as i8, text.to_string());
            ev.emergency |= level == Level::Crit && mask == why::THERMAL;
        }
        (ev.clock_avg, ev.power_avg, ev.use_avg) = (mean(self.clock), mean(self.power), mean(self.load));
        ev.lost_pct = self.base.zip(mean(self.loaded_clock)).filter(|(base, _)| *base > 0.0).map(|(base, now)| ((base - now) / base * 100.0).clamp(0.0, 100.0));
    }
}

/// When throttling that may become an event was first seen: the samples' clock, the wall clock, and the processor's
/// own throttle time counter.
#[derive(Clone, Copy)]
struct Since {
    t: f64,
    unix: u64,
    at: [u32; 6],
    ms: Option<u64>,
    /// Seconds throttled since: `recent` may no longer go back that far when it becomes an event.
    held: f64,
}

/// One part's throttling of one kind (temperature, or the other limits), from a first blip to a finished event.
#[derive(Default)]
struct Track {
    /// Seconds of throttling counted towards an event; drains while there's none.
    on_s: f64,
    since: Option<Since>,
    live: Option<Live>,
}

/// The events, live and past, and the detector that turns samples into them.
#[derive(Default)]
pub struct History {
    /// Finished events, in the order they ended.
    pub events: Vec<Event>,
    /// Why the saved history couldn't be read, when it couldn't.
    pub load_error: Option<String>,
    /// [processor: temperature, other limits; graphics card: temperature, other limits]
    tracks: [Track; 4],
    /// Each part's last `LEAD_S` of readings.
    recent: [VecDeque<(f64, Reading)>; 2],
    /// The card those readings are of (`Info::gpu_key`).
    gpu_key: String,
    last_t: Option<f64>,
    /// The wall clock at the last sample: a sleep shows here too where `Sample::t` couldn't count it (`sampler::clock`).
    last_unix: Option<u64>,
    saved_t: f64,
    /// Where it's kept; `None` (the default) keeps it in memory only.
    path: Option<PathBuf>,
    /// The last write, which the next one waits for so they land in order.
    writer: Option<std::thread::JoinHandle<()>>,
    save_error: Arc<Mutex<Option<String>>>,
}

#[derive(Serialize)]
struct Saved<'a> {
    version: u32,
    events: &'a [Event],
    /// Events still going on when this was written.
    open: Vec<Event>,
}

/// Entries are read one by one, so a damaged one doesn't take the rest with it.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Loaded {
    events: Vec<serde_json::Value>,
    open: Vec<serde_json::Value>,
}

/// The events in a saved file, and how many of its entries couldn't be read as one. An event that was still going on
/// when Cinder stopped is closed as of its last save and marked.
fn parse(bytes: &[u8]) -> Result<(Vec<Event>, usize), String> {
    let file: Loaded = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let entries = file.events.len() + file.open.len();
    let read = |v: serde_json::Value, cut_short: bool| serde_json::from_value::<Event>(v).ok().map(|e| Event { cut_short: e.cut_short || cut_short, ..e });
    let mut events: Vec<Event> = file.events.into_iter().filter_map(|v| read(v, false)).chain(file.open.into_iter().filter_map(|v| read(v, true))).collect();
    // nothing a hand-edited file holds may upset the page
    events.retain(|e| e.device <= GPU && e.why != 0 && [e.secs, e.held].iter().all(|s| s.is_finite() && *s >= 0.0));
    let unread = entries - events.len();
    let short = |s: &mut String| *s = s.chars().take(100).collect();
    for e in &mut events {
        e.trace.truncate(TRACE_POINTS + 1);
        short(&mut e.name);
        short(&mut e.detail);
        e.activity.iter_mut().for_each(short);
    }
    events.sort_by_key(|e| e.start);
    trim(&mut events);
    Ok((events, unread))
}

/// Drops the oldest events over the number kept, each kind on its own.
fn trim(events: &mut Vec<Event>) {
    for (thermal, keep) in [(true, KEEP[0]), (false, KEEP[1])] {
        let mut over = events.iter().filter(|e| e.thermal() == thermal).count().saturating_sub(keep);
        events.retain(|e| {
            let drop = over > 0 && e.thermal() == thermal;
            over -= drop as usize;
            !drop
        });
    }
}

impl History {
    /// What was saved by earlier runs.
    pub fn load() -> Self {
        Self::load_from(crate::settings::history_path())
    }

    /// Reads `path` and keeps the history there from now on. A file that can't be read is set aside, not overwritten:
    /// the list starts empty and the page says so. One with entries that can't be read is kept as a copy before the
    /// rest is used. Where neither can be done nothing is saved this run, so the file stays as it was.
    pub fn load_from(path: PathBuf) -> Self {
        let read = |path: &Path| -> Result<(Vec<Event>, usize), String> {
            match std::fs::metadata(path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), 0)), // nothing saved yet
                Err(e) => Err(e.to_string()),
                Ok(meta) if meta.len() > MAX_FILE => Err(format!("it is {} MB, far larger than Cinder writes", meta.len() >> 20)),
                Ok(_) => parse(&std::fs::read(path).map_err(|e| e.to_string())?),
            }
        };
        let aside = path.with_extension("bad.json");
        let kept = |done: bool| if done { format!(" The old file was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
        let (events, load_error, keep) = match read(&path) {
            Ok((events, 0)) => (events, None, true),
            Ok((events, unread)) => {
                let copied = crate::settings::set_aside(&path, &aside, std::fs::copy);
                crate::diag::log(&format!("thermal history: {unread} entries unreadable"));
                let entries = if unread == 1 { "1 entry in the saved history couldn't be read and is".to_string() } else { format!("{unread} entries in the saved history couldn't be read and are") };
                (events, Some(format!("{entries} left out of this list.{}", kept(copied))), copied)
            }
            Err(e) => {
                let moved = crate::settings::set_aside(&path, &aside, std::fs::rename);
                crate::diag::log(&format!("thermal history: unreadable ({e})"));
                (Vec::new(), Some(format!("The saved history couldn't be read ({e}), so this list starts empty.{}", kept(moved))), moved)
            }
        };
        History { events, load_error, path: keep.then_some(path), ..Default::default() }
    }

    /// The events going on now.
    pub fn live(&self) -> impl Iterator<Item = &Event> {
        self.tracks.iter().filter_map(|t| t.live.as_ref().map(|l| &l.ev))
    }

    /// Why the last save failed, if it did.
    pub fn save_error(&self) -> Option<String> {
        self.save_error.lock().unwrap().clone()
    }

    /// Forgets every finished event, here and in the file. One that's going on stays.
    pub fn clear(&mut self) {
        self.events.clear();
        // where nothing can be saved this run, the notice that says so stays
        if self.path.is_some() {
            self.load_error = None;
        }
        self.save();
    }

    /// Writes the file on a thread of its own: the caller holds the lock the window draws under.
    fn save(&mut self) {
        let Some(path) = self.path.clone() else { return };
        self.saved_t = self.last_t.unwrap_or(0.0);
        let (events, open): (Vec<Event>, Vec<Event>) = (self.events.clone(), self.live().cloned().collect());
        let (before, error) = (self.writer.take(), self.save_error.clone());
        let write = move || {
            if let Some(before) = before {
                let _ = before.join();
            }
            let done = serde_json::to_vec(&Saved { version: 1, events: &events, open }).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(&path, &b).map_err(|e| e.to_string()));
            *error.lock().unwrap() = done.err().map(|e| format!("The history couldn't be saved: {e}"));
        };
        self.writer = std::thread::Builder::new().name("history".into()).spawn(write).ok();
    }

    /// Cinder is closing: an event that's going on is written as it stands now, not as the last save left it (up to
    /// five minutes ago). One that has been quiet for a while is over. Gives the writer to wait for: nothing is
    /// written after the process ends.
    pub fn closing(&mut self) -> Option<std::thread::JoinHandle<()>> {
        if self.live().next().is_some() {
            for tr in &mut self.tracks {
                if tr.live.as_ref().zip(self.last_t).is_some_and(|(l, t)| t - l.last_on >= DEBOUNCE_S) {
                    self.events.extend(std::mem::take(tr).live.map(|l| l.ev));
                }
            }
            trim(&mut self.events);
            self.save();
        }
        self.writer.take()
    }

    /// Called with every sample, on the sampling thread and under the lock the window draws under: a few comparisons
    /// per sample, and a file write (on its own thread) only when an event starts or ends.
    pub fn feed(&mut self, s: &Sample, info: &Info) {
        let mut dt = self.last_t.map_or(0.0, |t| s.t - t);
        self.last_t = Some(s.t);
        let unix = crate::tune::unix_now();
        let slept = self.last_unix.replace(unix).is_some_and(|last| unix.saturating_sub(last) as f64 > dt.max(0.0) + GAP_S);
        let mut changed = false;
        if !(0.0..=GAP_S).contains(&dt) || slept {
            // the PC slept, or its clock was set forward: whatever was going on ended when it was last seen
            for tr in &mut self.tracks {
                changed |= tr.live.is_some();
                self.events.extend(std::mem::take(tr).live.map(|l| l.ev));
            }
            self.recent.iter_mut().for_each(VecDeque::clear);
            dt = 0.0;
        }
        if self.gpu_key != info.gpu_key {
            // Settings shows another card: the old one's event ended with its last reading, and none of its readings
            // are what the new one did before
            self.gpu_key.clone_from(&info.gpu_key);
            for tr in &mut self.tracks[GPU as usize * 2..] {
                changed |= tr.live.is_some();
                self.events.extend(std::mem::take(tr).live.map(|l| l.ev));
            }
            self.recent[GPU as usize].clear();
        }
        for device in [CPU, GPU] {
            let r = Reading::of(s, device);
            let recent = &mut self.recent[device as usize];
            for (kind, mask) in [why::THERMAL, NOT_THERMAL].into_iter().enumerate() {
                let tr = &mut self.tracks[device as usize * 2 + kind];
                let on = r.now() & mask != 0;
                if let Some(live) = &mut tr.live {
                    live.add(s.t, &r, mask, device);
                    if let (Some(ms0), Some(ms)) = (live.ms0, s.cpu_throttle_ms) {
                        live.ev.throttled_ms = Some(ms.saturating_sub(ms0));
                    }
                    if s.t - live.last_on > HOLD_S[kind] {
                        self.events.extend(std::mem::take(tr).live.map(|l| l.ev));
                        changed = true;
                    }
                    continue;
                }
                if on {
                    tr.on_s += dt.min(2.0);
                    let since = tr.since.get_or_insert_with(|| Since { t: s.t, unix: crate::tune::unix_now(), at: crate::sys::local_time(), ms: s.cpu_throttle_ms, held: 0.0 });
                    // (the first sample only starts the count, as in `Live::add`)
                    if s.t > since.t {
                        since.held += dt;
                    }
                } else {
                    tr.on_s = (tr.on_s - dt * 0.5).max(0.0);
                    if tr.on_s == 0.0 {
                        tr.since = None;
                    }
                }
                let Some(since) = tr.since.filter(|_| tr.on_s >= DEBOUNCE_S) else { continue };
                // it's an event. What the part did before: its clock, and its clock under load for the estimate
                let before = |secs: f64, load: f32| {
                    let mut clock = Avg::default();
                    recent.iter().filter(|(t, r)| (since.t - secs..since.t).contains(t) && r.now() & mask == 0 && (load == 0.0 || r.load >= load)).for_each(|(_, r)| add(&mut clock, r.clock));
                    clock
                };
                let ev = Event {
                    device,
                    name: if device == CPU { info.cpu_name.clone() } else { info.gpu_name.clone() },
                    start: since.unix,
                    at: since.at,
                    activity: crate::activity::current(),
                    clock_before: mean(before(10.0, 0.0)),
                    // the graph opens with the last quarter minute before it
                    trace: recent.iter().filter(|(t, _)| (since.t - 15.0..since.t).contains(t)).map(|(t, r)| [some((t - since.t) as f32), some(if r.hot.is_finite() { r.hot } else { r.temp }), some(r.clock)]).collect(),
                    ..Default::default()
                };
                let base = Some(before(LEAD_S, LOADED[device as usize])).filter(|clock| clock[1] >= 3.0).and_then(mean);
                let ms0 = since.ms.filter(|_| device == CPU && kind == 0);
                let mut live = Live { ev, t0: since.t, last_on: since.t, seen: since.t, base, ms0, clock: Avg::default(), loaded_clock: Avg::default(), power: Avg::default(), load: Avg::default(), rank: -1, traced: f64::MIN, step: 1.0 };
                // the samples since it was first seen belong to it, then this one
                recent.iter().filter(|(t, _)| *t >= since.t).for_each(|(t, r)| live.add(*t, r, mask, device));
                live.add(s.t, &r, mask, device);
                live.ev.held = since.held as f32;
                tr.live = Some(live);
                changed = true;
            }
            recent.push_back((s.t, r));
            while recent.front().is_some_and(|(t, _)| s.t - t > LEAD_S) || recent.len() > 256 {
                recent.pop_front();
            }
        }
        if changed {
            trim(&mut self.events);
        }
        if changed || (s.t - self.saved_t >= CHECKPOINT_S && self.live().next().is_some()) {
            self.save();
        }
    }
}

/// A believable month of events for screenshots and the page's tests: both parts report their reasons, the graphics
/// card is thermal throttling now, and the past holds short and long events of every kind. `data.now` is set to
/// match; nothing is saved.
#[cfg(test)]
pub fn demo(data: &mut crate::sampler::Shared) {
    let (now, today) = (crate::tune::unix_now(), crate::sys::local_time());
    let all = why::THERMAL | NOT_THERMAL;
    data.info.cpu_name = "Example Core i7-12700K".into();
    data.info.gpu_name = "Example Radeon RX 7900 XTX".into();
    data.info.throttle_notes = ["Thermal throttling is counted by the processor itself (Linux's thermal_throttle counters).".into(), "Read from the graphics card's own firmware (the driver's gpu_metrics table).".into()];
    (data.now.cpu_thr, data.now.gpu_thr) = (Throttle { can: why::THERMAL | why::POWER, now: 0 }, Throttle { can: all, now: why::THERMAL });
    data.now.gpu_limit = Some((Level::Warn, "Limited by hotspot temp"));
    // a graph: flat before, then the temperature climbs to its limit while the clock sags
    let trace = |secs: f32, peak: f32, clock: f32, lost: f32| -> Vec<[Option<f32>; 3]> {
        (-8..40).map(|i| {
            let x = (i.max(0) as f32 / 39.0).min(1.0);
            let wobble = ((i * 7) % 5) as f32 * 0.15;
            [Some(i as f32 * secs.max(40.0) / 40.0), Some(peak - 14.0 * (1.0 - x).powi(2) - wobble), Some(clock * (1.0 - lost * 1.3 / 100.0 * x.sqrt()) - wobble * 20.0)]
        }).collect()
    };
    // (days ago, hour, minute, device, reasons, seconds, detail, what was running, peak °C, clock before, % lost)
    type Row = (i64, u32, u32, u8, u8, f32, &'static str, Option<&'static str>, f32, f32, Option<f32>);
    let rows: [Row; 14] = [
        (27, 20, 14, GPU, why::THERMAL, 412.0, "Limited by hotspot temp", Some("Example Racing 4"), 110.0, 2710.0, Some(11.0)),
        (24, 21, 2, CPU, why::THERMAL, 38.0, "", Some("Example Racing 4"), 100.0, 4890.0, Some(6.5)),
        (21, 16, 40, GPU, why::POWER, 5340.0, "Limited by power", Some("Example Quest II"), 88.0, 2680.0, None),
        (19, 22, 31, GPU, why::THERMAL | why::POWER, 96.0, "Limited by hotspot temp", Some("Example Quest II"), 109.0, 2695.0, Some(8.0)),
        (15, 19, 5, CPU, why::THERMAL, 1260.0, "", Some("CPU stress test"), 100.0, 4900.0, Some(24.0)),
        (15, 19, 48, GPU, why::THERMAL, 22.0, "Limited by memory temp", Some("GPU stress test"), 104.0, 2700.0, None),
        (11, 14, 20, CPU, why::POWER, 2400.0, "", None, 82.0, 4700.0, Some(3.0)),
        (9, 23, 12, GPU, why::THERMAL, 640.0, "Limited by hotspot temp", Some("Example Racing 4"), 110.0, 2705.0, Some(14.0)),
        (6, 20, 55, GPU, why::THERMAL | why::CURRENT, 75.0, "Limited by hotspot temp", Some("Example Quest II"), 108.0, 2690.0, Some(5.0)),
        (4, 13, 9, CPU, why::THERMAL, 9.0, "", None, 99.0, 4880.0, None),
        (2, 21, 37, GPU, why::THERMAL, 1830.0, "Thermal emergency", Some("Example Racing 4"), 112.0, 2710.0, Some(31.0)),
        (1, 22, 4, GPU, why::POWER, 3100.0, "Limited by power", Some("Example Quest II"), 86.0, 2700.0, None),
        (1, 22, 41, CPU, why::THERMAL, 210.0, "", Some("Example Quest II"), 100.0, 4895.0, Some(9.0)),
        (0, 0, 0, GPU, why::THERMAL, 180.0, "Limited by hotspot temp", Some("Example Quest II"), 109.0, 2700.0, Some(7.0)),
    ];
    let day = day_number(today[0], today[1], today[2]);
    // seconds on the local clock, to put each row's date and time that far before now
    let local = |day: i64, h: u32, mi: u32, s: u32| day * 86400 + (h * 3600 + mi * 60 + s) as i64;
    let made: Vec<Event> = rows.iter().enumerate().map(|(i, &(ago, hour, minute, device, reasons, secs, detail, activity, peak, clock, lost))| {
        let (y, mo, d) = date_of(day - ago);
        // the last row started three minutes ago and is still going on
        let live = i + 1 == rows.len();
        let gpu = device == GPU;
        Event {
            device,
            name: if gpu { data.info.gpu_name.clone() } else { data.info.cpu_name.clone() },
            start: if live { now - secs as u64 } else { (now as i64 - (local(day, today[3], today[4], today[5]) - local(day - ago, hour, minute, 0))) as u64 },
            at: if live { today } else { [y, mo, d, hour, minute, 0] },
            secs,
            held: secs,
            cut_short: i == 5,
            why: reasons,
            detail: detail.into(),
            emergency: detail == "Thermal emergency",
            activity: activity.map(String::from),
            temp_max: Some(if gpu { peak - 22.0 } else { peak }),
            hot_max: gpu.then_some(peak),
            mem_temp_max: gpu.then_some(peak - 12.0),
            clock_before: Some(clock),
            clock_avg: Some(clock * (1.0 - lost.unwrap_or(1.0) / 100.0)),
            clock_min: Some(clock * (1.0 - lost.unwrap_or(1.0) * 1.3 / 100.0) - 12.0),
            power_avg: Some(if gpu { 318.0 } else { 172.0 }),
            power_max: Some(if gpu { 349.0 } else { 190.0 }),
            use_avg: Some(if gpu { 98.0 } else { 91.0 }),
            throttled_ms: (!gpu && reasons & why::THERMAL != 0).then_some((secs * 610.0) as u64),
            lost_pct: lost,
            trace: trace(secs, peak, clock, lost.unwrap_or(1.0)),
        }
    }).collect();
    let (live, past) = made.split_last().unwrap();
    let h = &mut data.history;
    h.events = past.to_vec();
    h.tracks[2].live = Some(Live { ev: live.clone(), t0: 0.0, last_on: f64::MAX, seen: 0.0, base: None, ms0: None, clock: Avg::default(), loaded_clock: Avg::default(), power: Avg::default(), load: Avg::default(), rank: 1, traced: f64::MAX, step: 1.0 });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: u8 = why::THERMAL | NOT_THERMAL;

    /// A sample at `t` s where both parts can report every reason, with the given ones in force.
    fn at(t: f64, cpu: u8, gpu: u8) -> Sample {
        let mut s = Sample { t, cpu_thr: Throttle { can: ALL, now: cpu }, gpu_thr: Throttle { can: ALL, now: gpu }, ..Default::default() };
        (s.v[m::CPU_USE], s.v[m::GPU_USE]) = (95.0, 99.0);
        s
    }

    /// Feeds one sample a second from `from` to `to` (exclusive).
    fn run(h: &mut History, from: u32, to: u32, cpu: u8, gpu: u8) {
        for t in from..to {
            h.feed(&at(t as f64, cpu, gpu), &Info::default());
        }
    }

    fn live(h: &History) -> Vec<(u8, u8)> {
        h.live().map(|e| (e.device, e.why)).collect()
    }

    #[test]
    fn a_blip_is_no_event_and_a_few_seconds_are() {
        let mut h = History::default();
        run(&mut h, 0, 20, 0, 0);
        // one throttled second, then another much later
        run(&mut h, 20, 21, why::THERMAL, 0);
        run(&mut h, 21, 40, 0, 0);
        run(&mut h, 40, 42, why::THERMAL, 0);
        run(&mut h, 42, 60, 0, 0);
        assert!(live(&h).is_empty() && h.events.is_empty());
        // three seconds in a row: live from the third, started at the first
        run(&mut h, 60, 62, why::THERMAL, 0);
        assert!(live(&h).is_empty());
        run(&mut h, 62, 63, why::THERMAL, 0);
        assert_eq!(live(&h), [(CPU, why::THERMAL)]);
        assert!(h.events.is_empty(), "going on is not finished");
        run(&mut h, 63, 70, why::THERMAL, 0);
        assert_eq!(h.live().next().unwrap().secs, 9.0);
        // throttling that comes and goes adds up too: on, off, on, off, on, on
        let mut h = History::default();
        run(&mut h, 0, 5, 0, 0);
        for (t, on) in [(5, true), (6, false), (7, true), (8, false), (9, true), (10, true)] {
            run(&mut h, t, t + 1, 0, if on { why::THERMAL } else { 0 });
        }
        assert_eq!(live(&h), [(GPU, why::THERMAL)]);
        // so slowly that the first of it is out of the last half minute's readings by then: the breaks still don't
        // count, and what was throttled before those readings does
        let mut h = History::default();
        run(&mut h, 0, 5, 0, 0);
        run(&mut h, 5, 7, 0, why::THERMAL);
        run(&mut h, 7, 10, 0, 0);
        for k in 0..20 {
            run(&mut h, 10 + k * 6, 12 + k * 6, 0, why::THERMAL);
            run(&mut h, 12 + k * 6, 16 + k * 6, 0, 0);
        }
        assert!(live(&h).is_empty());
        run(&mut h, 130, 133, 0, why::THERMAL);
        // 45 throttled samples; the first starts the count
        let e = h.live().next().unwrap();
        assert_eq!((e.secs, e.held), (127.0, 44.0));
        run(&mut h, 133, 140, 0, why::THERMAL);
        assert_eq!(h.live().next().unwrap().held, 51.0);
    }

    #[test]
    fn short_breaks_stay_in_one_event_and_a_long_one_ends_it() {
        let mut h = History::default();
        run(&mut h, 0, 10, 0, 0);
        run(&mut h, 10, 30, 0, why::THERMAL);
        run(&mut h, 30, 42, 0, 0); // 12 s without: under the 15 s wait
        assert_eq!(live(&h).len(), 1);
        run(&mut h, 42, 50, 0, why::THERMAL);
        run(&mut h, 50, 65, 0, 0);
        assert!(h.events.is_empty(), "15 quiet seconds don't end it; the 16th does");
        run(&mut h, 65, 66, 0, 0);
        assert!(live(&h).is_empty());
        assert_eq!(h.events.len(), 1);
        let e = &h.events[0];
        // from the first throttled second to the last: the quiet wait at the end isn't part of it
        assert_eq!((e.device, e.why, e.secs, e.cut_short), (GPU, why::THERMAL, 39.0, false));
        // a new one after that is its own event
        run(&mut h, 66, 74, 0, why::THERMAL);
        run(&mut h, 74, 100, 0, 0);
        assert_eq!(h.events.len(), 2);
        assert_eq!(h.events[1].secs, 7.0);
    }

    #[test]
    fn temperature_and_other_limits_are_events_of_their_own() {
        let mut h = History::default();
        run(&mut h, 0, 5, 0, 0);
        // an hour at the power limit, with two minutes of heat (and a current limit) in the middle
        run(&mut h, 5, 1000, 0, why::POWER);
        run(&mut h, 1000, 1120, 0, why::POWER | why::THERMAL | why::CURRENT);
        assert_eq!(live(&h), [(GPU, why::THERMAL | why::POWER | why::CURRENT), (GPU, why::POWER | why::CURRENT)]);
        run(&mut h, 1120, 3600, 0, why::POWER);
        assert_eq!(live(&h), [(GPU, why::POWER | why::CURRENT)], "the power limit's event goes on");
        assert_eq!(h.events.len(), 1);
        let hot = &h.events[0];
        assert!(hot.thermal());
        assert_eq!((hot.why, hot.secs), (why::THERMAL | why::POWER | why::CURRENT, 119.0), "a thermal event lists what else was limiting");
        // dips in load under a minute don't split the power limit's event
        run(&mut h, 3600, 3650, 0, 0);
        run(&mut h, 3650, 3700, 0, why::POWER);
        run(&mut h, 3700, 3800, 0, 0);
        assert_eq!(h.events.len(), 2);
        let power = &h.events[1];
        assert_eq!((power.thermal(), power.why, power.secs), (false, why::POWER | why::CURRENT, 3694.0), "one event for the hour, without the temperature");
        // both parts at once are followed apart
        run(&mut h, 3800, 3810, why::THERMAL, why::THERMAL);
        assert_eq!(live(&h), [(CPU, why::THERMAL), (GPU, why::THERMAL)]);
    }

    #[test]
    fn what_isnt_reported_is_never_an_event() {
        let mut h = History::default();
        // a part that reports nothing: no event, whatever its temperature
        for t in 0..120 {
            let mut s = at(t as f64, 0, 0);
            (s.cpu_thr, s.gpu_thr) = (Throttle::default(), Throttle::default());
            (s.v[m::CPU_TEMP], s.v[m::GPU_HOT], s.cpu_hot) = (100.0, 110.0, true);
            h.feed(&s, &Info::default());
        }
        assert!(live(&h).is_empty() && h.events.is_empty());
        // reasons the part can't report don't count either (never trusted from a stale or foreign source)
        for t in 120..140 {
            let mut s = at(t as f64, 0, 0);
            s.gpu_thr = Throttle { can: why::POWER, now: why::THERMAL };
            h.feed(&s, &Info::default());
        }
        assert!(live(&h).is_empty() && h.events.is_empty());
        // an event going on when the part stops reporting (a card that fell asleep) ends: silence isn't throttling
        run(&mut h, 140, 150, 0, why::THERMAL);
        assert_eq!(live(&h).len(), 1);
        for t in 150..170 {
            let mut s = at(t as f64, 0, 0);
            s.gpu_thr = Throttle::default();
            h.feed(&s, &Info::default());
        }
        assert_eq!((live(&h).len(), h.events.len()), (0, 1));
        assert_eq!(h.events[0].secs, 9.0);
    }

    #[test]
    fn a_part_that_only_reports_while_limited_gets_whole_events() {
        // Windows' thermal zones: nothing is reported until a zone limits, and what it can report changes with it
        let zone = Some((Level::Info, "Limited by a thermal zone of this PC"));
        let mut h = History::default();
        let feed = |h: &mut History, t: u32, thr: Throttle| {
            let mut s = at(t as f64, 0, 0);
            (s.cpu_thr, s.cpu_limit, s.gpu_thr) = (thr, zone.filter(|_| thr.now != 0), Throttle::default());
            h.feed(&s, &Info::default());
        };
        let (heat, both) = (Throttle { can: why::THERMAL, now: why::THERMAL }, Throttle { can: why::THERMAL | why::CURRENT, now: why::THERMAL | why::CURRENT });
        (0..10).for_each(|t| feed(&mut h, t, Throttle::default()));
        (10..20).for_each(|t| feed(&mut h, t, heat));
        (20..25).for_each(|t| feed(&mut h, t, Throttle::default())); // a short break: nothing reported at all
        (25..40).for_each(|t| feed(&mut h, t, both));
        assert_eq!(live(&h), [(CPU, why::THERMAL | why::CURRENT), (CPU, why::CURRENT)]);
        // both are said to be the zone's doing, whichever reason they are about
        assert!(h.live().all(|e| e.detail == "Limited by a thermal zone of this PC" && !e.emergency));
        // the zone lets go: reporting stops with it, and both events end at their last limited second
        (40..120).for_each(|t| feed(&mut h, t, Throttle::default()));
        assert!(live(&h).is_empty());
        assert_eq!(h.events.iter().map(|e| (e.why, e.secs, e.cut_short)).collect::<Vec<_>>(), [(why::THERMAL | why::CURRENT, 29.0, false), (why::CURRENT, 14.0, false)]);
    }

    #[test]
    fn a_zone_that_limits_while_the_processor_itself_reports_nothing_is_recorded_as_the_zones() {
        // Windows with the hardware service: the processor's place holds its own word ("nothing right now"), and a
        // zone that limits is filed apart. It still makes an event, named the zone's
        let mut h = History::default();
        for t in 0..30 {
            let mut s = at(t as f64, 0, 0);
            s.gpu_thr = Throttle::default();
            if t >= 10 {
                s.zone_thr = Throttle { can: why::THERMAL | why::CURRENT, now: why::THERMAL };
            }
            h.feed(&s, &Info::default());
        }
        assert_eq!(live(&h), [(CPU, why::THERMAL)]);
        assert!(h.live().all(|e| e.detail == crate::sampler::ZONE_LIMIT && !e.emergency));
    }

    #[test]
    fn a_gap_in_the_samples_ends_what_was_going_on() {
        let mut h = History::default();
        run(&mut h, 0, 20, why::THERMAL, 0);
        assert_eq!(live(&h).len(), 1);
        // the PC slept for an hour and wakes up throttled: that's a new event, not an hour-long one
        run(&mut h, 3600, 3610, why::THERMAL, 0);
        assert_eq!((h.events.len(), live(&h).len()), (1, 1));
        assert_eq!(h.events[0].secs, 19.0);
        assert!(h.live().next().unwrap().secs < 10.0);
        // where the samples' clock couldn't count the sleep, the gap only shows on the wall clock
        let mut h = History::default();
        run(&mut h, 0, 20, why::THERMAL, 0);
        h.last_unix = h.last_unix.map(|at| at - 9 * 3600);
        run(&mut h, 20, 30, why::THERMAL, 0);
        assert_eq!((h.events.len(), live(&h).len()), (1, 1), "last night's event isn't carried into this morning");
        assert_eq!((h.events[0].secs, h.live().next().unwrap().secs), (19.0, 9.0));
        // a wall clock set back is no sleep
        h.last_unix = h.last_unix.map(|at| at + 9 * 3600);
        run(&mut h, 30, 40, why::THERMAL, 0);
        assert_eq!((h.events.len(), h.live().next().unwrap().secs), (1, 19.0));
    }

    #[test]
    fn another_card_picked_starts_its_own_events() {
        let feed = |h: &mut History, t: std::ops::Range<u32>, card: &str, gpu: u8, clock: f32| {
            for t in t {
                let mut s = at(t as f64, why::THERMAL, gpu);
                (s.v[m::GPU_SCLK], s.v[m::CPU_MHZ]) = (clock, 4000.0);
                h.feed(&s, &Info { gpu_key: card.into(), gpu_name: format!("Card {card}"), ..Default::default() });
            }
        };
        // the slow card is shown, then the fast one, which is at its limit: what the slow one did isn't its "before"
        let mut h = History::default();
        feed(&mut h, 0..20, "a", 0, 400.0);
        feed(&mut h, 20..25, "b", why::POWER, 2500.0);
        let e = h.live().find(|e| e.device == GPU).unwrap();
        assert_eq!((e.name.as_str(), e.clock_before, e.clock_min), ("Card b", None, Some(2500.0)));
        assert!(!e.trace.is_empty() && e.trace.iter().all(|p| p[2] == Some(2500.0)), "{:?}", e.trace);
        // an event going on when another card is picked ends there, with its own card's readings
        feed(&mut h, 25..40, "a", why::POWER, 400.0);
        assert_eq!(h.events.iter().map(|e| (e.name.as_str(), e.secs, e.clock_min)).collect::<Vec<_>>(), [("Card b", 4.0, Some(2500.0))]);
        assert_eq!(h.live().map(|e| (e.device, e.secs, e.clock_avg)).collect::<Vec<_>>(), [(CPU, 39.0, Some(4000.0)), (GPU, 14.0, Some(400.0))], "the processor's goes on");
    }

    #[test]
    fn readings_and_the_estimate() {
        let mut h = History::default();
        let info = Info { gpu_name: "Example GPU".into(), cpu_name: "Example CPU".into(), ..Default::default() };
        let feed = |h: &mut History, t: u32, gpu: u8, load: f32, clock: f32, hot: f32, chip: Option<(Level, &'static str)>| {
            let mut s = at(t as f64, 0, gpu);
            (s.v[m::GPU_USE], s.v[m::GPU_SCLK], s.v[m::GPU_HOT], s.v[m::GPU_EDGE], s.v[m::GPU_W], s.gpu_limit) = (load, clock, hot, hot - 20.0, 300.0 + t as f32, chip);
            h.feed(&s, &info);
        };
        // idle, then 20 s of load at 2500 MHz, then throttled to 2000 MHz for 30 s with a dip to 1800
        for t in 0..10 {
            feed(&mut h, t, 0, 5.0, 600.0, 50.0, None);
        }
        for t in 10..30 {
            feed(&mut h, t, 0, 99.0, 2500.0, 100.0, None);
        }
        for t in 30..60 {
            let clock = if t == 45 { 1800.0 } else if t == 46 { 2200.0 } else { 2000.0 };
            feed(&mut h, t, why::THERMAL, 99.0, clock, if t == 50 { 111.0 } else { 108.0 }, Some(if t == 50 { (Level::Crit, "Thermal emergency") } else { (Level::Warn, "Limited by hotspot temp") }));
        }
        let e = h.live().next().unwrap().clone();
        assert_eq!((e.name.as_str(), e.device, e.secs), ("Example GPU", GPU, 29.0));
        assert_eq!((e.hot_max, e.temp_max, e.mem_temp_max), (Some(111.0), Some(91.0), None), "a reading the card doesn't have stays empty");
        assert_eq!((e.clock_before, e.clock_avg, e.clock_min), (Some(2500.0), Some(2000.0), Some(1800.0)));
        assert_eq!((e.power_max, e.use_avg), (Some(359.0), Some(99.0)));
        assert_eq!(e.lost_pct, Some(20.0));
        assert_eq!((e.detail.as_str(), e.emergency), ("Thermal emergency", true), "the most serious thing the driver said");
        assert_eq!(e.throttled_ms, None, "only a processor that counts it has a measured time");
        assert_eq!(severity(&e), Severity::Severe);
        // the graph: 15 s before (still at 2500 MHz), then one point a second
        assert_eq!(e.trace.len(), 45);
        assert_eq!((e.trace[0], e.trace[15]), ([Some(-15.0), Some(100.0), Some(2500.0)], [Some(0.0), Some(108.0), Some(2000.0)]));
        // the quiet wait before it's called over doesn't water the figures down
        for t in 60..80 {
            feed(&mut h, t, 0, 99.0, 2500.0, 90.0, None);
        }
        let done = &h.events[0];
        assert_eq!((done.secs, done.clock_avg, done.lost_pct), (29.0, Some(2000.0), Some(20.0)));
        assert!(done.trace.len() <= TRACE_POINTS && done.trace.last().unwrap()[2] == Some(2500.0), "the graph shows the recovery");
        // nor does a break in the middle of one: 5 s at a power limit, 50 s in a menu (a slow clock, little power and
        // load, nothing limiting), 5 s at the limit again
        let mut h = History::default();
        for t in 0..60 {
            let on = !(5..55).contains(&t);
            let mut s = at(t as f64, 0, if on { why::POWER } else { 0 });
            (s.v[m::GPU_USE], s.v[m::GPU_SCLK], s.v[m::GPU_W]) = if on { (99.0, 2500.0, 300.0) } else { (75.0, 500.0, 60.0) };
            h.feed(&s, &Info::default());
        }
        let e = h.live().next().unwrap();
        // the first of them starts the count: 4 s, and 5 s after the break
        assert_eq!((e.secs, e.held, e.held_s()), (59.0, 9.0, 9.0), "the break is part of its length, not of the time throttled");
        assert_eq!((e.secs, e.clock_avg, e.clock_min, e.power_avg, e.use_avg), (59.0, Some(2500.0), Some(2500.0), Some(300.0), Some(99.0)), "only what was measured while throttled");
        assert!(e.trace.iter().any(|p| p[2] == Some(500.0)), "the graph still shows the break");

        // no load before it started: nothing sound to compare with, so no estimate
        let mut h = History::default();
        for t in 0..30 {
            feed(&mut h, t, 0, 5.0, 600.0, 50.0, None);
        }
        for t in 30..60 {
            feed(&mut h, t, why::THERMAL, 99.0, 2000.0, 108.0, None);
        }
        let e = h.live().next().unwrap();
        assert_eq!((e.lost_pct, e.clock_before, e.detail.as_str()), (None, Some(600.0), ""));
        // throttled from the first sample (Cinder started into it): no "before" at all
        let mut h = History::default();
        for t in 0..30 {
            feed(&mut h, t, why::THERMAL, 99.0, 2000.0, 108.0, None);
        }
        let e = h.live().next().unwrap();
        assert_eq!((e.lost_pct, e.clock_before), (None, None));
        // a clock that ran higher while limited is no loss, not a negative one
        let mut h = History::default();
        for t in 0..20 {
            feed(&mut h, t, 0, 99.0, 2000.0, 80.0, None);
        }
        for t in 20..40 {
            feed(&mut h, t, why::POWER, 99.0, 2100.0, 80.0, Some((Level::Info, "Limited by power")));
        }
        let e = h.live().next().unwrap();
        assert_eq!((e.lost_pct, e.detail.as_str(), severity(e)), (Some(0.0), "Limited by power", Severity::Minor));
    }

    #[test]
    fn a_long_event_keeps_a_short_graph_and_the_processors_own_count() {
        let mut h = History::default();
        for t in 0..4000u32 {
            let mut s = at(t as f64, if t >= 100 { why::THERMAL } else { 0 }, 0);
            // the processor counts 0.4 s of throttling in every second
            (s.v[m::CPU_TEMP], s.v[m::CPU_MHZ], s.cpu_throttle_ms) = (100.0, 4000.0, Some(50_000 + t.saturating_sub(100) as u64 * 400));
            h.feed(&s, &Info::default());
        }
        let e = h.live().next().unwrap();
        assert_eq!(e.secs, 3899.0);
        assert_eq!(e.throttled_ms, Some(3899 * 400), "measured from where the counter stood when it started");
        assert!(e.trace.len() <= TRACE_POINTS && e.trace.len() > TRACE_POINTS / 2, "{} points", e.trace.len());
        assert!(e.trace.first().unwrap()[0] < Some(0.0) && e.trace.last().unwrap()[0] > Some(3700.0), "it still spans the whole event");
        assert!(e.trace.windows(2).all(|w| w[0][0] < w[1][0]));
    }

    #[test]
    fn severity_from_reasons_duration_and_loss() {
        let e = |why: u8, secs: f32, lost: Option<f32>, emergency: bool| Event { why, secs, lost_pct: lost, emergency, ..Default::default() };
        for (event, want) in [
            (e(why::THERMAL, 5.0, None, false), Severity::Minor),
            (e(why::THERMAL, 5.0, Some(4.0), false), Severity::Minor),
            (e(why::THERMAL, 30.0, None, false), Severity::Moderate),
            (e(why::THERMAL, 5.0, Some(5.0), false), Severity::Moderate),
            (e(why::THERMAL, 300.0, None, false), Severity::Severe),
            (e(why::THERMAL, 5.0, Some(20.0), false), Severity::Severe),
            (e(why::THERMAL, 5.0, None, true), Severity::Severe),
            (e(why::THERMAL | why::POWER, 300.0, None, false), Severity::Severe),
            // a power or current limit is the hardware working as set up
            (e(why::POWER, 7200.0, None, false), Severity::Minor),
            (e(why::POWER, 7200.0, Some(19.0), false), Severity::Minor),
            (e(why::CURRENT, 30.0, Some(40.0), false), Severity::Minor),
            (e(why::POWER | why::OTHER, 60.0, Some(20.0), false), Severity::Moderate),
        ] {
            assert_eq!(severity(&event), want, "{:#x} for {} s, {:?} lost", event.why, event.secs, event.lost_pct);
        }
        // five minutes of heat in an hour of short spikes are five minutes, and ten seconds are no more than that
        let spikes = |held: f32| Event { held, ..e(why::THERMAL, 3600.0, None, false) };
        assert_eq!([10.0, 299.0, 300.0].map(|held| severity(&spikes(held))), [Severity::Minor, Severity::Moderate, Severity::Severe]);
        assert_eq!(severity(&spikes(0.0)), Severity::Severe, "an event saved before its breaks were counted goes by its length");
    }

    fn temp_file(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cinder-test-{}-history-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("thermal-history.json")
    }

    /// Waits for the writes so far.
    fn flush(h: &mut History) {
        if let Some(w) = h.writer.take() {
            w.join().unwrap();
        }
    }

    #[test]
    fn events_survive_a_restart() {
        let path = temp_file("roundtrip");
        let mut h = History::load_from(path.clone());
        assert!(h.events.is_empty() && h.load_error.is_none(), "no file yet is an empty history, not an error");
        run(&mut h, 0, 10, 0, 0);
        assert!(!path.exists(), "nothing is written while nothing happens");
        run(&mut h, 10, 40, why::THERMAL, why::POWER);
        run(&mut h, 40, 120, 0, 0);
        flush(&mut h);
        assert_eq!((h.events.len(), h.save_error()), (2, None));
        let again = History::load_from(path.clone());
        assert_eq!(again.events, h.events);
        assert!(again.events.iter().all(|e| !e.cut_short) && again.load_error.is_none());
        // readings that weren't there (NaN) come back as "not reported", not as zero and not as a broken file
        assert!(again.events[0].trace.iter().all(|p| p[0].is_some() && p[1].is_none() && p[2].is_none()));
        assert_eq!((again.events[0].temp_max, again.events[0].clock_avg), (None, None));

        // an event still going on when Cinder stops (or crashes) was saved when it started: it comes back closed and marked
        let mut h = again;
        run(&mut h, 200, 230, why::THERMAL, 0);
        flush(&mut h);
        assert_eq!(live(&h).len(), 1);
        drop(h);
        let mut after = History::load_from(path.clone());
        assert_eq!(after.events.len(), 3);
        assert!(after.events[2].cut_short && after.events[2].thermal() && after.events[2].secs >= 2.0);
        assert!(live(&after).is_empty());
        // clearing empties the file too, and takes the notice about the old one with it
        after.load_error = Some("1 entry in the saved history couldn't be read".into());
        after.clear();
        flush(&mut after);
        assert_eq!(after.load_error, None);
        assert!(History::load_from(path.clone()).events.is_empty());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn closing_keeps_what_an_event_came_to() {
        let path = temp_file("closing");
        let closed = |h: &mut History| {
            if let Some(w) = h.closing() {
                w.join().unwrap();
            }
            let mut saved = History::load_from(path.clone()).events;
            saved.pop().map(|e| (e.secs, e.cut_short))
        };
        let mut h = History::load_from(path.clone());
        run(&mut h, 0, 20, 0, 0);
        assert!(h.closing().is_none() && !path.exists(), "nothing happened, so there is nothing to write");
        // four minutes in, with the last save from its first seconds
        run(&mut h, 20, 260, 0, why::POWER);
        assert_eq!(closed(&mut h), Some((239.0, true)));
        // the game has ended, and Cinder closes before the event is called over
        let mut h = History::load_from(path.clone());
        run(&mut h, 0, 200, 0, why::POWER);
        run(&mut h, 200, 230, 0, 0);
        assert_eq!(live(&h).len(), 1);
        assert_eq!(closed(&mut h), Some((199.0, false)), "Cinder didn't stop during it");
        // one that ended by itself just before is waited for
        let mut h = History::load_from(path.clone());
        run(&mut h, 0, 50, why::THERMAL, 0);
        run(&mut h, 50, 67, 0, 0);
        assert!(live(&h).is_empty() && h.writer.is_some());
        assert_eq!(closed(&mut h), Some((49.0, false)));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_long_event_is_checkpointed() {
        let path = temp_file("checkpoint");
        let mut h = History::load_from(path.clone());
        run(&mut h, 0, 1000, why::THERMAL, 0);
        flush(&mut h);
        let saved = History::load_from(path.clone());
        assert_eq!(saved.events.len(), 1);
        // saved at the start and every five minutes since: the last at 902 s or later
        assert!(saved.events[0].cut_short && (900.0..1000.0).contains(&saved.events[0].secs), "{} s", saved.events[0].secs);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_damaged_file_starts_an_empty_history_and_is_kept() {
        let good = serde_json::to_value(Event { device: GPU, why: why::THERMAL, secs: 12.0, start: 1_700_000_000, name: "Example GPU".into(), ..Default::default() }).unwrap();
        for (tag, text) in [("garbage", "not json at all {{{".to_string()), ("empty", String::new()), ("wrong", "{\"events\": 5}".to_string()), ("array", "[1, 2, 3]".to_string()), ("cut", serde_json::json!({"events": [good]}).to_string()[..40].to_string())] {
            let path = temp_file(tag);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
            let mut h = History::load_from(path.clone());
            assert!(h.events.is_empty(), "{tag}");
            let error = h.load_error.clone().unwrap_or_else(|| panic!("{tag}: no error"));
            assert!(error.starts_with("The saved history couldn't be read") && error.contains("thermal-history.bad.json"), "{tag}: {error}");
            assert_eq!(std::fs::read_to_string(path.with_extension("bad.json")).unwrap(), text, "{tag}: the unreadable file is kept");
            // and the history works from here on
            run(&mut h, 0, 30, why::THERMAL, 0);
            run(&mut h, 30, 60, 0, 0);
            flush(&mut h);
            assert_eq!(History::load_from(path.clone()).events.len(), 1, "{tag}");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
        // a file far larger than Cinder writes isn't read at all
        let path = temp_file("huge");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::File::create(&path).unwrap().set_len(MAX_FILE + 1).unwrap();
        let h = History::load_from(path.clone());
        assert!(h.events.is_empty() && h.load_error.as_deref().is_some_and(|e| e.contains("8 MB")), "{:?}", h.load_error);
        assert!(path.with_extension("bad.json").exists() && !path.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
        // a file that can't be read and can't be set aside either (here its place is taken) is never written over:
        // the history is kept in memory for this run, and the page says so
        let path = temp_file("stuck");
        std::fs::create_dir_all(path.with_extension("bad.json")).unwrap();
        std::fs::write(&path, "not json").unwrap();
        let mut h = History::load_from(path.clone());
        assert!(h.load_error.as_deref().is_some_and(|e| e.contains("couldn't be set aside") && e.contains("nothing is saved")), "{:?}", h.load_error);
        run(&mut h, 0, 30, why::THERMAL, 0);
        run(&mut h, 30, 60, 0, 0);
        flush(&mut h);
        assert_eq!((h.events.len(), h.save_error(), std::fs::read_to_string(&path).unwrap().as_str()), (1, None, "not json"));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_file_with_unreadable_entries_is_copied_before_the_rest_is_used() {
        let good = Event { device: GPU, why: why::THERMAL, secs: 12.0, start: 1_700_000_000, ..Default::default() };
        let text = serde_json::json!({"version": 2, "events": [good, {"device": "the graphics card"}, 17], "open": [{"why": 1, "secs": -1.0}]}).to_string();
        let path = temp_file("partly");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &text).unwrap();
        let mut h = History::load_from(path.clone());
        assert_eq!(h.events, std::slice::from_ref(&good));
        let error = h.load_error.clone().unwrap();
        assert!(error.starts_with("3 entries in the saved history couldn't be read and are left out") && error.contains("thermal-history.bad.json"), "{error}");
        // the next save drops them from the file, and the copy still has them
        run(&mut h, 0, 30, why::THERMAL, 0);
        run(&mut h, 30, 60, 0, 0);
        flush(&mut h);
        let again = History::load_from(path.clone());
        assert_eq!((again.events.len(), again.load_error.clone()), (2, None));
        assert_eq!(std::fs::read_to_string(path.with_extension("bad.json")).unwrap(), text);
        // one entry reads as one; with no room for the copy nothing is saved, so the file keeps them
        std::fs::write(&path, serde_json::json!({"events": [good, 17]}).to_string()).unwrap();
        std::fs::remove_file(path.with_extension("bad.json")).unwrap();
        std::fs::create_dir_all(path.with_extension("bad.json")).unwrap();
        let mut h = History::load_from(path.clone());
        let error = h.load_error.clone().unwrap();
        assert!(error.starts_with("1 entry in the saved history couldn't be read and is left out") && error.contains("nothing is saved"), "{error}");
        h.clear();
        flush(&mut h);
        assert!(std::fs::read_to_string(&path).unwrap().contains("17"));
        assert_eq!(h.load_error, Some(error), "still nothing is saved, and the page still says so");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn odd_entries_in_a_file_are_dropped_or_tamed() {
        let e = |start: u64, why: u8| Event { device: GPU, why, secs: 12.0, start, ..Default::default() };
        let v = |e: &Event| serde_json::to_value(e).unwrap();
        // one entry of the wrong shape, a part that doesn't exist, no reason, negative and missing durations
        let mut bad = v(&e(5, why::THERMAL));
        bad["trace"] = serde_json::json!("nope");
        let mut nan = v(&e(6, why::THERMAL));
        nan["secs"] = serde_json::Value::Null;
        let long = Event { name: "x".repeat(5000), activity: Some("y".repeat(5000)), trace: vec![[Some(0.0); 3]; 5000], ..e(3, why::POWER) };
        let file = serde_json::json!({
            "version": 1, "someday": {"more": true},
            "events": [v(&e(9, why::THERMAL)), bad, 17, v(&Event { device: 7, ..e(1, why::THERMAL) }), v(&e(2, 0)), v(&Event { secs: -4.0, ..e(4, why::THERMAL) }), v(&Event { held: -4.0, ..e(4, why::THERMAL) }), nan, v(&long), {"device": 1, "why": 1, "start": 8, "new_field": [1, 2]}],
            "open": [v(&e(7, why::POWER))],
        });
        let (events, unread) = parse(file.to_string().as_bytes()).unwrap();
        assert_eq!(events.iter().map(|e| e.start).collect::<Vec<_>>(), [3, 7, 8, 9], "the good ones, oldest first");
        assert_eq!(unread, 7, "and the rest are counted, so the file is copied before it's written again");
        assert_eq!((events[0].name.len(), events[0].activity.as_ref().unwrap().len(), events[0].trace.len()), (100, 100, TRACE_POINTS + 1));
        assert_eq!(events.iter().map(|e| e.cut_short).collect::<Vec<_>>(), [false, true, false, false]);
        // more events than are kept: the oldest of each kind go, the other kind is untouched
        let many: Vec<_> = (0..KEEP[0] as u64 + 50).map(|i| v(&e(1000 + i, why::THERMAL))).chain((0..10).map(|i| v(&e(i, why::POWER)))).collect();
        let (events, unread) = parse(serde_json::json!({ "events": many }).to_string().as_bytes()).unwrap();
        assert_eq!((events.len(), unread), (KEEP[0] + 10, 0), "events over the number kept were read, and are dropped as always");
        assert_eq!((events[0].start, events[10].start), (0, 1050));
    }

    #[test]
    fn dates_and_program_names() {
        for (date, day) in [((1970, 1, 1), 0), ((1970, 1, 2), 1), ((1969, 12, 31), -1), ((2000, 2, 29), 11016), ((2000, 3, 1), 11017), ((2024, 2, 29), 19782), ((2024, 12, 31), 20088), ((2025, 1, 1), 20089), ((2026, 12, 22), 20809)] {
            assert_eq!(day_number(date.0, date.1, date.2), day, "{date:?}");
            assert_eq!(date_of(day), date);
        }
        assert!((0..40000).all(|d| { let (y, m, dd) = date_of(d); day_number(y, m, dd) == d }));
        for (path, want) in [
            (r"C:\Games\Example Quest\Quest-Win64-Shipping.exe", Some("Quest-Win64-Shipping")),
            (r"C:\Windows\explorer.exe", None),
            (r"C:\Windows\SystemApps\Shell\ShellExperienceHost.exe", None),
            (r"C:\Windows\System32\ApplicationFrameHost.exe", None),
            (r"D:\game", Some("game")),
            ("", None),
        ] {
            assert_eq!(program_name(path).as_deref(), want, "{path}");
        }
    }

    #[test]
    fn the_demo_is_a_month_with_one_event_going_on() {
        let mut data = crate::sampler::Shared::default();
        demo(&mut data);
        let h = &data.history;
        assert_eq!((h.events.len(), h.live().count()), (13, 1));
        assert!(h.events.iter().any(|e| e.device == CPU && e.thermal()) && h.events.iter().any(|e| !e.thermal()));
        assert!(h.events.iter().any(|e| severity(e) == Severity::Severe) && h.events.iter().any(|e| severity(e) == Severity::Minor));
        assert!(h.events.iter().all(|e| e.start <= crate::tune::unix_now() && e.trace.len() <= TRACE_POINTS));
        assert_eq!(data.now.gpu_thr.now, why::THERMAL);
    }
}
