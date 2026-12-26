//! Drive activity over time: per drive (by `Disk::key`) and per minute, what was read and written, the operations,
//! their waits and the peaks, plus each drive's temperature, kept as JSON lines in monthly files under
//! `settings::storage_dir` for as long as `Control::storage_days` says. 0 there means "record nothing new", and is
//! also what a `Control` holds before a window has set it (tests, the screenshots' sampler): it never deletes or
//! thins what is already saved. Only 30, 90 or 365 prune.
//!
//! How it is driven, from `Feeder::tick` on the sampler's thread, every sample:
//!   1. `ProcIo::tick(ctl)` before the lock (see procio.rs);
//!   2. under the lock the window draws under, so arithmetic only: `procs(pass)`, `feed(sample, info)` (in
//!      `Shared::push`), then `due()`;
//!   3. after the lock is released: `write(due)`, which hands the lines to a writer thread and returns at once.
//!
//! `Activity` lives in `Shared` and never sees `Control`: the settings as they are at the start come with `load(ctl)`,
//! and a change made while Cinder runs travels in `procio::Pass`, which `ProcIo::tick(ctl)` makes every sample.
//!
//! The last hour is kept in memory sample by sample whatever the setting says (it costs nothing on disk); only what
//! is saved waits for the setting. A month's file, one JSON array per line, the first item saying what the line is:
//!   ["v",1]                                  the format's version; ["v",1,"thinned"] once the month was thinned
//!   ["k",t,key,model,size_gb,kind]           a drive, once per file and run: the drives index
//!   ["m",t,span,key,secs,read,written,reads,writes,read_ms,write_ms,busy_s,queue_s,peak_r,peak_w,peak_r_ms,peak_w_ms]
//!                                            a minute with activity (span 60; 900 once thinned); idle ones are skipped
//!   ["t",t,key,from,to,min,avg,max]          ten minutes of a drive: which seconds of them Cinder watched it, and its
//!                                            temperature (null without a sensor). No line = Cinder wasn't recording.
//!   ["s",start,key,secs,"r"|"w",avg_ms,peak_ms,ops]   a period of unusually long response times
//!   ["p",t,name,read,written]                one of a minute's three busiest programs, by name only
//! Times are Unix seconds; bytes are bytes; null is "not reported", which is never the same as 0.

use crate::procio::{Pass, Prog, Programs};
use crate::sampler::{Control, Disk, DiskStat, GAP_S, Info, Sample};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};

/// How long every sample stays in memory, for the page's "Last hour".
pub const MEMORY_S: i64 = 3600;
/// How often what's pending is handed to the writer.
const FLUSH_S: i64 = 300;
/// A temperature line covers this long.
const TEMP_S: i64 = 600;
/// Months that ended this long ago (in days) are thinned to points this long.
const THIN_AFTER: u32 = 30;
const THIN_S: i64 = 900;
/// A minute's busiest programs are kept when together they moved at least this much.
const NOTABLE: u64 = 64 << 20;
/// What the writer keeps while the folder can't be written, newest first to go last: about a day of busy drives.
const BACKLOG: usize = 20_000;
const VERSION: u64 = 1;

// ---- high response times: Cinder's own rule of thumb, which the page says ----

/// Response times are judged over windows this long, and only windows with this many operations, or with fewer
/// that took this long between them (ms): a drive that stalls finishes too few to count by their number, while a
/// few slow operations on an idle drive say nothing.
const SLOW_WINDOW_S: f64 = 10.0;
const SLOW_OPS: f64 = 50.0;
const SLOW_WAIT_MS: f64 = 5000.0;
/// This many slow windows in a row open a period; it ends once this long passes without another.
const SLOW_OPEN: u32 = 3;
const SLOW_CLEAR_S: f64 = 60.0;

/// The average read and write response time (ms) from which a kind of drive counts as unusually slow. No standard
/// says these: they are several times what a healthy drive of the kind takes under load.
pub fn slow_ms(kind: &str) -> [f32; 2] {
    match kind {
        "NVMe SSD" => [5.0, 50.0],
        "SATA SSD" => [10.0, 100.0],
        "Hard drive" => [50.0, 200.0],
        // USB drives, memory cards, eMMC and drives Cinder can't name: all of them can be slow and healthy
        _ => [100.0, 1000.0],
    }
}

/// A stretch of unusually long response times on one drive, for reads or for writes.
#[derive(Clone, Debug, PartialEq)]
pub struct Period {
    pub key: String,
    pub write: bool,
    pub start: i64,
    pub secs: u32,
    /// The average over the period's slow windows and the worst 10 seconds' average, in ms; how many operations.
    pub avg_ms: f32,
    pub peak_ms: f32,
    pub ops: u64,
    /// Still going on (never saved like that).
    pub open: bool,
}

#[derive(Clone, Copy)]
struct Win {
    start: i64,
    secs: f64,
    ops: f64,
    ms: f64,
}

#[derive(Clone, Copy)]
struct Run {
    start: i64,
    end: i64,
    windows: u32,
    ops: f64,
    ms: f64,
    peak: f32,
    quiet: f64,
}

impl Run {
    fn period(&self, key: &str, write: bool, open: bool) -> Period {
        Period { key: key.into(), write, start: self.start, secs: (self.end - self.start).max(0) as u32, avg_ms: (self.ms / self.ops) as f32, peak_ms: self.peak, ops: self.ops as u64, open }
    }
}

/// One drive's reads or writes, watched for a period of long response times.
#[derive(Default)]
struct Slow {
    win: Option<Win>,
    run: Option<Run>,
}

impl Slow {
    /// Takes in `dt` seconds ending at `now` in which `ops` operations took `ms` in all; returns a period that just
    /// ended.
    fn feed(&mut self, now: i64, dt: f64, ops: f64, ms: f64, limit: f32) -> Option<Run> {
        let w = self.win.get_or_insert(Win { start: now - dt.round() as i64, secs: 0.0, ops: 0.0, ms: 0.0 });
        (w.secs, w.ops, w.ms) = (w.secs + dt, w.ops + ops, w.ms + ms);
        if w.secs < SLOW_WINDOW_S {
            return None;
        }
        let w = self.win.take()?;
        let avg = if w.ops > 0.0 { (w.ms / w.ops) as f32 } else { 0.0 };
        if (w.ops >= SLOW_OPS || w.ms >= SLOW_WAIT_MS) && avg >= limit {
            let run = self.run.get_or_insert(Run { start: w.start, end: now, windows: 0, ops: 0.0, ms: 0.0, peak: 0.0, quiet: 0.0 });
            *run = Run { end: now, windows: run.windows + 1, ops: run.ops + w.ops, ms: run.ms + w.ms, peak: run.peak.max(avg), quiet: 0.0, ..*run };
            return None;
        }
        let run = self.run.as_mut()?;
        run.quiet += w.secs;
        let (windows, quiet) = (run.windows, run.quiet);
        if windows < SLOW_OPEN {
            self.run = None; // too short to be a period
        } else if quiet >= SLOW_CLEAR_S {
            return self.run.take();
        }
        None
    }

    fn open(&self) -> Option<&Run> {
        self.run.as_ref().filter(|r| r.windows >= SLOW_OPEN)
    }
}

// ---- what a stretch of time holds ----

fn plus(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x + y),
        _ => a.or(b),
    }
}

fn most(a: Option<f32>, b: Option<f32>) -> Option<f32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.max(y)),
        _ => a.or(b),
    }
}

/// One drive's activity over some time: a sample, a minute, a graph's point or a whole range. Index 0 is reads,
/// 1 writes. None = the system didn't report it, which the pages word differently from 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Acc {
    /// Seconds the drive was watched.
    pub secs: f64,
    pub bytes: [u64; 2],
    /// Operations, and the time they took in all (ms): their average response time is one over the other.
    pub ops: [Option<f64>; 2],
    pub lat_ms: [Option<f64>; 2],
    /// Seconds the drive was busy, and the operations waiting × seconds.
    pub busy_s: Option<f64>,
    pub queue_s: Option<f64>,
    /// The highest rate of any one sample (MB/s) and the longest response time any one sample averaged (ms).
    pub peak: [f32; 2],
    pub peak_ms: [Option<f32>; 2],
}

impl Acc {
    pub fn add(&mut self, o: &Acc) {
        self.secs += o.secs;
        for i in 0..2 {
            self.bytes[i] += o.bytes[i];
            self.ops[i] = plus(self.ops[i], o.ops[i]);
            self.lat_ms[i] = plus(self.lat_ms[i], o.lat_ms[i]);
            self.peak[i] = self.peak[i].max(o.peak[i]);
            self.peak_ms[i] = most(self.peak_ms[i], o.peak_ms[i]);
        }
        self.busy_s = plus(self.busy_s, o.busy_s);
        self.queue_s = plus(self.queue_s, o.queue_s);
    }

    /// One sample: `st` and `io` (MB/s) over the `dt` seconds since the sample before, whose byte counters were
    /// `before`. Counters are used where the system has them (exact, whatever `dt` is); a counter that went
    /// backwards is a drive attached again, and that sample isn't measured at all.
    fn sample(st: &DiskStat, io: [f32; 2], before: [Option<u64>; 2], dt: f64) -> Option<Acc> {
        let fin = |x: f32| x.is_finite().then_some(x as f64);
        let mut a = Acc { secs: dt, ..Default::default() };
        for i in 0..2 {
            a.bytes[i] = match (before[i], [st.read_bytes, st.write_bytes][i]) {
                (Some(was), Some(now)) => now.checked_sub(was)?,
                _ => (fin(io[i])?.max(0.0) * 1e6 * dt) as u64,
            };
            a.peak[i] = if io[i].is_finite() { io[i] } else { (a.bytes[i] as f64 / 1e6 / dt) as f32 };
            a.ops[i] = fin([st.r_iops, st.w_iops][i]).map(|x| x * dt);
            let ms = fin([st.r_ms, st.w_ms][i]);
            a.lat_ms[i] = ms.zip(a.ops[i]).map(|(ms, n)| ms * n);
            a.peak_ms[i] = ms.map(|x| x as f32);
        }
        a.busy_s = fin(st.busy_pct).map(|p| p / 100.0 * dt);
        a.queue_s = fin(st.queue).map(|q| q * dt);
        Some(a)
    }

    /// This much of it (a thinned point shared out over a graph's finer ones); peaks stay what they were.
    fn scaled(&self, f: f64) -> Acc {
        let part = |x: Option<f64>| x.map(|x| x * f);
        Acc { secs: self.secs * f, bytes: self.bytes.map(|b| (b as f64 * f).round() as u64), ops: self.ops.map(part), lat_ms: self.lat_ms.map(part), busy_s: part(self.busy_s), queue_s: part(self.queue_s), ..*self }
    }

    /// Whether anything was read or written at all: idle minutes aren't saved.
    pub fn active(&self) -> bool {
        self.bytes != [0, 0] || self.ops.iter().any(|n| n.is_some_and(|n| n > 0.0))
    }

    /// MB/s read (0) or written (1), averaged over the time watched.
    pub fn rate(&self, i: usize) -> f32 {
        if self.secs > 0.0 { (self.bytes[i] as f64 / 1e6 / self.secs) as f32 } else { 0.0 }
    }

    /// Operations per second; None where the system doesn't count them.
    pub fn iops(&self, i: usize) -> Option<f32> {
        self.ops[i].map(|n| if self.secs > 0.0 { (n / self.secs) as f32 } else { 0.0 })
    }

    /// The average response time in ms; None when no operation ran, or when the system doesn't time them (see
    /// `untimed`).
    pub fn latency(&self, i: usize) -> Option<f32> {
        let n = self.ops[i].filter(|n| *n > 0.0)?;
        self.lat_ms[i].map(|ms| (ms / n) as f32)
    }

    /// Operations ran but the system gave no time for them: "not reported", not "none".
    pub fn untimed(&self, i: usize) -> bool {
        self.ops[i].is_none() || (self.ops[i].is_some_and(|n| n > 0.0) && self.lat_ms[i].is_none())
    }

    /// The share of the time watched the drive was busy (%).
    pub fn busy_pct(&self) -> Option<f32> {
        self.busy_s.map(|b| if self.secs > 0.0 { (b / self.secs * 100.0).min(100.0) as f32 } else { 0.0 })
    }

    /// How many operations were waiting on the drive or under way, averaged over the time watched (its queue
    /// length); None where the system doesn't report it.
    pub fn queue(&self) -> Option<f32> {
        self.queue_s.filter(|_| self.secs > 0.0).map(|q| (q / self.secs) as f32)
    }
}

// ---- the saved lines ----

/// One line of a month's file.
#[derive(Clone, Debug, PartialEq)]
pub enum Rec {
    /// `span` seconds from `t` of one drive's activity.
    Io { t: i64, span: u32, key: String, acc: Acc },
    /// Seconds `from..to` of the ten minutes from `t` were watched; the temperature's lowest, average and highest.
    Temp { t: i64, key: String, from: u32, to: u32, temp: Option<[f32; 3]> },
    Slow(Period),
    Prog { t: i64, name: String, bytes: [u64; 2] },
    Drive { t: i64, key: String, model: String, size_gb: f32, kind: String },
}

fn round(x: f64, digits: i32) -> f64 {
    let p = 10f64.powi(digits);
    (x * p).round() / p
}

impl Rec {
    pub fn t(&self) -> i64 {
        match self {
            Rec::Io { t, .. } | Rec::Temp { t, .. } | Rec::Prog { t, .. } | Rec::Drive { t, .. } => *t,
            Rec::Slow(p) => p.start,
        }
    }

    fn line(&self) -> String {
        let opt = |x: Option<f64>, digits| x.map(|x| round(x, digits));
        let v = match self {
            Rec::Io { t, span, key, acc: a } => json!(["m", t, span, key, round(a.secs, 1), a.bytes[0], a.bytes[1], opt(a.ops[0], 0), opt(a.ops[1], 0), opt(a.lat_ms[0], 1), opt(a.lat_ms[1], 1),
                opt(a.busy_s, 2), opt(a.queue_s, 2), round(a.peak[0] as f64, 3), round(a.peak[1] as f64, 3), opt(a.peak_ms[0].map(f64::from), 2), opt(a.peak_ms[1].map(f64::from), 2)]),
            Rec::Temp { t, key, from, to, temp } => {
                let c = |i: usize| temp.map(|x| round(x[i] as f64, 1));
                json!(["t", t, key, from, to, c(0), c(1), c(2)])
            }
            Rec::Slow(p) => json!(["s", p.start, p.key, p.secs, if p.write { "w" } else { "r" }, round(p.avg_ms as f64, 2), round(p.peak_ms as f64, 2), p.ops]),
            Rec::Prog { t, name, bytes } => json!(["p", t, name, bytes[0], bytes[1]]),
            Rec::Drive { t, key, model, size_gb, kind } => json!(["k", t, key, model, round(*size_gb as f64, 1), kind]),
        };
        v.to_string()
    }

    /// The line's record; None for a line that isn't one (damaged, or a kind a newer Cinder added).
    fn parse(line: &str) -> Option<Rec> {
        let v: Vec<Value> = serde_json::from_str(line).ok()?;
        let f = |i: usize| v.get(i).and_then(Value::as_f64);
        let u = |i: usize| v.get(i).and_then(Value::as_u64);
        let s = |i: usize| v.get(i).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
        let t = v.get(1).and_then(Value::as_i64)?;
        Some(match v.first()?.as_str()? {
            "m" => Rec::Io {
                t,
                span: u(2).filter(|s| (1..=86400).contains(s))? as u32,
                key: s(3)?,
                acc: Acc { secs: f(4)?, bytes: [u(5)?, u(6)?], ops: [f(7), f(8)], lat_ms: [f(9), f(10)], busy_s: f(11), queue_s: f(12), peak: [f(13)? as f32, f(14)? as f32], peak_ms: [f(15), f(16)].map(|x| x.map(|x| x as f32)) },
            },
            "t" => Rec::Temp { t, key: s(2)?, from: u(3)? as u32, to: u(4).filter(|to| *to <= TEMP_S as u64 && *to >= u(3).unwrap_or(0))? as u32, temp: f(5).zip(f(6)).zip(f(7)).map(|((a, b), c)| [a as f32, b as f32, c as f32]) },
            "s" => Rec::Slow(Period { start: t, key: s(2)?, secs: u(3)? as u32, write: match v.get(4)?.as_str()? {
                "r" => false,
                "w" => true,
                _ => return None,
            }, avg_ms: f(5)? as f32, peak_ms: f(6)? as f32, ops: u(7)?, open: false }),
            "p" => Rec::Prog { t, name: s(2)?, bytes: [u(3)?, u(4)?] },
            "k" => Rec::Drive { t, key: s(2)?, model: v.get(3)?.as_str()?.into(), size_gb: f(4)? as f32, kind: v.get(5)?.as_str()?.into() },
            _ => return None,
        })
    }
}

/// The (year, month) a time is in, by UTC: which file its lines go to.
fn month_of(t: i64) -> (u32, u32) {
    let (y, m, _) = crate::history::date_of(t.div_euclid(86400));
    (y, m)
}

fn file_name((y, m): (u32, u32)) -> String {
    format!("storage-{y:04}-{m:02}.jsonl")
}

fn next_month((y, m): (u32, u32)) -> (u32, u32) {
    if m == 12 { (y + 1, 1) } else { (y, m + 1) }
}

/// When a month ends: the first second of the next.
fn month_end(month: (u32, u32)) -> i64 {
    let (y, m) = next_month(month);
    crate::history::day_number(y, m, 1) * 86400
}

/// What a month's file holds.
#[derive(Default)]
struct Month {
    recs: Vec<Rec>,
    /// Lines that couldn't be read: skipped, the rest of the file is still good.
    damaged: usize,
    /// Written by a newer Cinder in a format this one doesn't know: left alone, nothing read from it.
    newer: bool,
    thinned: bool,
}

fn parse_month(text: &str) -> Month {
    let mut out = Month::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        // the version line; a torn or missing one doesn't cost the month
        if let Ok(Value::Array(v)) = serde_json::from_str::<Value>(line)
            && v.first().and_then(Value::as_str) == Some("v")
        {
            if v.get(1).and_then(Value::as_u64).is_none_or(|n| n > VERSION) {
                return Month { newer: true, ..Default::default() };
            }
            out.thinned |= v.get(2).and_then(Value::as_str) == Some("thinned");
            continue;
        }
        match Rec::parse(line) {
            Some(r) => out.recs.push(r),
            None => out.damaged += 1,
        }
    }
    out
}

/// What the saved months hold for a stretch of time.
#[derive(Default)]
pub struct Loaded {
    pub recs: Vec<Rec>,
    pub damaged: usize,
    pub newer: bool,
}

/// Reads the months that `from..to` touches. Megabytes for a long range: never on the window's thread or under the
/// `Shared` lock. A month that isn't there is simply empty; a file that can't be read is the error.
pub fn load(dir: &Path, from: i64, to: i64) -> Result<Loaded, String> {
    let mut out = Loaded::default();
    let (mut month, last) = (month_of(from), month_of(to));
    // at most ten years of months, whatever the range says
    for _ in 0..120 {
        if month > last {
            break;
        }
        match std::fs::read(dir.join(file_name(month))) {
            Ok(bytes) => {
                let m = parse_month(&String::from_utf8_lossy(&bytes));
                out.damaged += m.damaged;
                out.newer |= m.newer;
                out.recs.extend(m.recs.into_iter().filter(|r| match r {
                    Rec::Drive { .. } => true,
                    Rec::Io { t, span, .. } => *t < to && t + *span as i64 > from,
                    Rec::Temp { t, .. } => *t < to && t + TEMP_S > from,
                    Rec::Slow(p) => p.start < to && p.start + p.secs as i64 >= from,
                    Rec::Prog { t, .. } => *t < to && t + 60 > from,
                }));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
        }
        month = next_month(month);
    }
    Ok(out)
}

// ---- the read API for other pages ----

/// One saved temperature point of a drive: the `secs` seconds from `t` (at most ten minutes), °C.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TempPoint {
    pub t: i64,
    pub secs: u32,
    pub min: f32,
    pub avg: f32,
    pub max: f32,
}

/// A drive's saved temperature history between two Unix times, oldest first, one point per ten minutes Cinder was
/// recording (drive activity recording must be on in Settings; times it wasn't, or Cinder wasn't running, have no
/// point: draw a gap, not a line through). Drives without a temperature sensor have none. The newest ten minutes or
/// so aren't saved yet: `Activity::recent_temps` has those, and `unsaved` (`Activity::unsaved`) what waits since a
/// save failed. Reads files: call it from a worker thread, never from the window's thread or under the `Shared` lock.
pub fn temp_history(key: &str, from: i64, to: i64, unsaved: Vec<Rec>) -> Result<Vec<TempPoint>, String> {
    let mut out: Vec<TempPoint> = load(&crate::settings::storage_dir(), from, to)?.recs.into_iter().chain(unsaved).filter_map(|r| match r {
        Rec::Temp { t, key: k, from: a, to: b, temp: Some([min, avg, max]) } if k == key && t < to && t + TEMP_S > from => Some(TempPoint { t: t + a as i64, secs: b.saturating_sub(a), min, avg, max }),
        _ => None,
    }).collect();
    out.sort_by_key(|p| p.t);
    Ok(out)
}

// ---- a graph's worth of it ----

/// One drive's activity cut into a graph's points.
#[derive(Clone, Debug, Default)]
pub struct DriveSeries {
    pub key: String,
    pub model: String,
    pub size_gb: f32,
    pub kind: String,
    /// None = Cinder wasn't watching then: a gap, never a zero.
    pub points: Vec<Option<Acc>>,
}

/// A stretch of time ready to draw: each drive's points, as many and as long as the caller asked for.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub drives: Vec<DriveSeries>,
    /// Newest first.
    pub periods: Vec<Period>,
    /// The busiest recorded programs of the range, busiest first.
    pub programs: Vec<Prog>,
    pub damaged: usize,
    pub newer: bool,
}

/// How many points of `step` seconds `from..to` makes.
fn points(from: i64, to: i64, step: i64) -> usize {
    ((to - from).max(step) as usize).div_ceil(step as usize)
}

/// Saved lines as a graph: `from..to` in points of `step` seconds. A point with no minute line is idle where a
/// temperature line says Cinder was watching the drive, and a gap where none does. Idle is 0 of what the drive's own
/// minute lines have figures for (operations, time busy), and "not reported" for what they never had.
pub fn series(recs: &[Rec], from: i64, to: i64, step: i64) -> Series {
    let step = step.max(1);
    let n = points(from, to, step);
    let slot = |t: i64| (t - from).div_euclid(step);
    // each drive's points, the seconds of each that were watched, and its minute lines added up: what they report
    let mut drives: BTreeMap<&str, (DriveSeries, Vec<f64>, Acc)> = BTreeMap::new();
    let mut progs: HashMap<&str, [u64; 2]> = HashMap::new();
    let mut out = Series::default();
    for rec in recs {
        let key = match rec {
            Rec::Io { key, .. } | Rec::Temp { key, .. } | Rec::Drive { key, .. } => key.as_str(),
            Rec::Slow(p) => {
                if p.start < to && p.start + p.secs as i64 >= from {
                    out.periods.push(p.clone());
                }
                continue;
            }
            Rec::Prog { t, name, bytes } => {
                if (from..to).contains(t) {
                    let e = progs.entry(name.as_str()).or_default();
                    *e = [e[0] + bytes[0], e[1] + bytes[1]];
                }
                continue;
            }
        };
        let (d, watched, said) = drives.entry(key).or_insert_with(|| (DriveSeries { key: key.into(), points: vec![None; n], ..Default::default() }, vec![0.0; n], Acc::default()));
        match rec {
            Rec::Drive { model, size_gb, kind, .. } => (d.model, d.size_gb, d.kind) = (model.clone(), *size_gb, kind.clone()),
            Rec::Io { t, span, acc, .. } => {
                // a line outside the range too (the page adds the minute in the making)
                said.add(acc);
                let (first, last) = (slot(*t), slot(t + (*span as i64).max(1) - 1));
                let share = acc.scaled(1.0 / (last - first + 1) as f64);
                for b in first.max(0)..=last.min(n as i64 - 1) {
                    d.points[b as usize].get_or_insert_default().add(&share);
                }
            }
            Rec::Temp { t, from: a, to: b, .. } => {
                let (start, end) = (t + *a as i64, t + *b as i64);
                for b in slot(start).max(0)..=slot(end - 1).min(n as i64 - 1) {
                    let lo = from + b * step;
                    watched[b as usize] += (end.min(lo + step) - start.max(lo)).max(0) as f64;
                }
            }
            _ => {}
        }
    }
    out.drives = drives.into_values().map(|(mut d, watched, said)| {
        let zero = |x: Option<f64>| x.map(|_| 0.0);
        let idle = Acc { ops: said.ops.map(zero), busy_s: zero(said.busy_s), queue_s: zero(said.queue_s), ..Default::default() };
        for (p, secs) in d.points.iter_mut().zip(watched) {
            if secs > 0.0 {
                // the minutes' own seconds are part of the watched ones
                p.get_or_insert(idle).secs = secs.min(step as f64);
            }
        }
        d
    }).filter(|d| d.points.iter().any(Option::is_some)).collect();
    out.periods.sort_by_key(|p| std::cmp::Reverse(p.start));
    out.programs = progs.into_iter().map(|(name, bytes)| Prog { name: name.into(), bytes }).collect();
    out.programs.sort_by(|a, b| (b.bytes[0] + b.bytes[1]).cmp(&(a.bytes[0] + a.bytes[1])).then_with(|| a.name.cmp(&b.name)));
    out.programs.truncate(8);
    out
}

// ---- what's kept in memory ----

/// One sample of one drive.
#[derive(Clone, Copy)]
struct Point {
    t: i64,
    /// `secs` 0 = the sample couldn't be measured (the first one, a counter that went backwards).
    acc: Acc,
    temp: f32,
}

/// Ten minutes of a drive's temperature in the making.
struct Slot {
    t: i64,
    from: i64,
    to: i64,
    min: f32,
    max: f32,
    sum: f64,
    n: u32,
}

/// One drive, by key.
struct Live {
    disk: Disk,
    /// Its byte counters at the last sample.
    counters: [Option<u64>; 2],
    seen: i64,
    recent: VecDeque<Point>,
    /// The minute and the ten minutes being added up, while recording.
    minute: Option<(i64, Acc)>,
    temp: Option<Slot>,
    slow: [Slow; 2],
    /// Everything since Cinder started: what the tests check the adding-up against.
    #[cfg(test)]
    total: Acc,
    /// The month whose file has this drive's index line from this run.
    indexed: Option<(u32, u32)>,
}

/// Queues a line of `live`'s, behind the drive's index line where the line's month doesn't have one yet.
fn queue(pending: &mut Vec<Rec>, live: &mut Live, key: &str, rec: Rec) {
    let month = month_of(rec.t());
    if live.indexed != Some(month) {
        live.indexed = Some(month);
        pending.push(Rec::Drive { t: rec.t(), key: key.into(), model: live.disk.model.clone(), size_gb: live.disk.size_gb, kind: live.disk.kind.into() });
    }
    pending.push(rec);
}

/// While saving fails: why the last save did, and the lines that wait for the next. None = the last one worked.
type Status = Arc<Mutex<Option<(String, Vec<Rec>)>>>;

/// The activity kept in memory (`Shared::storage`), for the Drives page's Activity tab. The default keeps nothing on
/// disk, so tests and `Shared::default()` never write.
#[derive(Default)]
pub struct Activity {
    /// `Control::storage_days` and `storage_procs` as last heard.
    days: u32,
    procs_on: bool,
    /// Where the months are kept; None (the default) never saves.
    dir: Option<PathBuf>,
    drives: BTreeMap<String, Live>,
    /// The last sample's `Sample::t` and Unix time.
    last: Option<(f64, i64)>,
    /// The Unix time of this run's first sample: memory holds nothing from before it.
    started: Option<i64>,
    pending: Vec<Rec>,
    flushed: i64,
    compacted: bool,
    /// This run's finished periods of long response times, oldest first.
    periods: VecDeque<Period>,
    /// What the last per-program pass found, and the minute's programs so far.
    programs: Option<Programs>,
    prog_minute: (i64, HashMap<String, [u64; 2]>),
    /// Set by the writer.
    status: Status,
}

/// Lines that are due to be saved: taken out under the lock by `Activity::due`, written by `write` outside it.
pub struct Due {
    dir: PathBuf,
    recs: Vec<Rec>,
    /// The run's first hand-over also thins and prunes the old months: how many days are kept.
    compact: Option<u32>,
    now: i64,
    status: Status,
    /// Dropped by the writer once the lines are in their files: `write_and_wait` waits for that.
    done: Option<std::sync::mpsc::Sender<()>>,
}

impl Activity {
    /// Nothing is read here: the page reads the saved months itself, on a worker, when it shows them. `ctl` holds
    /// the settings by now (the window sets them before it starts the sampler).
    pub fn load(ctl: &Control) -> Self {
        let days = ctl.storage_days.load(Relaxed);
        // a run that began with recording off never tidies, whatever is chosen later: Settings says a shorter time
        // removes older history when Cinder next starts
        Activity { days, procs_on: ctl.storage_procs.load(Relaxed), dir: Some(crate::settings::storage_dir()), compacted: days == 0, ..Default::default() }
    }

    /// Whether minutes are being saved.
    pub fn recording(&self) -> bool {
        self.days > 0 && self.dir.is_some()
    }

    /// Whether the busiest programs are being recorded too.
    pub fn recording_programs(&self) -> bool {
        self.recording() && self.procs_on
    }

    /// Why the history couldn't be saved the last time it was tried, until a save works again.
    pub fn error(&self) -> Option<String> {
        self.status.lock().ok()?.as_ref().map(|s| s.0.clone())
    }

    /// What the last per-program pass found (every 5 s while programs are recorded).
    pub fn programs(&self) -> Option<&Programs> {
        self.programs.as_ref()
    }

    /// Takes in what the last per-program pass found; every sample, just before `feed`.
    pub fn procs(&mut self, pass: Pass) {
        (self.days, self.procs_on) = (pass.days, pass.procs_on);
        if !self.recording_programs() {
            self.programs = None;
        } else if let Some(p) = pass.programs {
            for prog in &p.list {
                let e = self.prog_minute.1.entry(prog.name.clone()).or_default();
                *e = [e[0] + prog.bytes[0], e[1] + prog.bytes[1]];
            }
            self.programs = Some(p);
        }
    }

    /// Adds one sample's per-drive figures (`Sample::disk_io`, `disk_stat`, `disk_temps`, in `Info::disks` order).
    /// Everything is kept by `Disk::key`, never by index: the list of drives can change between samples.
    pub fn feed(&mut self, s: &Sample, info: &Info) {
        self.feed_at(s, info, crate::tune::unix_now() as i64);
    }

    fn feed_at(&mut self, s: &Sample, info: &Info, now: i64) {
        // (a start still ahead of the clock was noted while it ran ahead: those samples are dropped below)
        self.started = Some(self.started.map_or(now, |s| s.min(now)));
        // the PC may have slept since the last sample, and the clock can jump: neither is a measurement
        let before = self.last.replace((s.t, now));
        let dt = match before {
            Some((t, at)) if s.t > t && s.t - t <= GAP_S && (0..=GAP_S as i64).contains(&(now - at)) => Some(s.t - t),
            _ => None,
        };
        self.roll(now);
        let on = self.recording();
        let Activity { drives, pending, periods, .. } = self;
        for (i, d) in info.disks.iter().enumerate().filter(|(_, d)| !d.key.is_empty()) {
            if !drives.contains_key(&d.key) {
                drives.insert(d.key.clone(), Live { disk: d.clone(), counters: [None; 2], seen: now, recent: VecDeque::new(), minute: None, temp: None, slow: Default::default(), #[cfg(test)] total: Acc::default(), indexed: None });
            }
            let Some(live) = drives.get_mut(&d.key) else { continue };
            // identical drives without a serial number take each other's key when one comes or goes ("#2" is a place in
            // the list): the counters kept are this drive's only under the same name and from the sample just before
            if live.disk.name != d.name || before.is_none_or(|b| b.1 != live.seen) {
                live.counters = [None; 2];
            }
            if live.disk.name != d.name || live.disk.model != d.model {
                live.disk = d.clone();
            }
            let st = s.disk_stat.get(i).copied().unwrap_or_default();
            let temp = s.disk_temps.get(i).copied().unwrap_or(f32::NAN);
            let acc = dt.and_then(|dt| Acc::sample(&st, s.disk_io.get(i).copied().unwrap_or([f32::NAN; 2]), live.counters, dt));
            live.counters = [st.read_bytes, st.write_bytes];
            live.seen = now;
            live.recent.push_back(Point { t: now, acc: acc.unwrap_or_default(), temp });
            // (one from after now was taken while the clock ran ahead)
            while live.recent.front().is_some_and(|p| !(0..=MEMORY_S).contains(&(now - p.t))) {
                live.recent.pop_front();
            }
            if on {
                let slot = live.temp.get_or_insert(Slot { t: now.div_euclid(TEMP_S) * TEMP_S, from: now, to: now, min: f32::INFINITY, max: f32::NEG_INFINITY, sum: 0.0, n: 0 });
                slot.to = now + 1;
                if temp.is_finite() {
                    (slot.min, slot.max, slot.sum, slot.n) = (slot.min.min(temp), slot.max.max(temp), slot.sum + temp as f64, slot.n + 1);
                }
            }
            let Some(acc) = acc else {
                // nothing was measured (the PC slept, the drive was attached again): the 10 s window in the making
                // ends here, or a slow period after the gap would start before it
                live.slow.iter_mut().for_each(|s| s.win = None);
                continue;
            };
            #[cfg(test)]
            live.total.add(&acc);
            if on {
                live.minute.get_or_insert((now.div_euclid(60) * 60, Acc::default())).1.add(&acc);
            }
            let limits = slow_ms(d.kind);
            for w in 0..2 {
                if let Some(run) = live.slow[w].feed(now, acc.secs, acc.ops[w].unwrap_or(0.0), acc.lat_ms[w].unwrap_or(0.0), limits[w]) {
                    let p = run.period(&d.key, w == 1, false);
                    if on {
                        queue(pending, live, &d.key, Rec::Slow(p.clone()));
                    }
                    periods.push_back(p);
                }
            }
        }
        while periods.len() > 200 {
            periods.pop_front();
        }
    }

    /// For other files' tests: one sample at a made-up time, and a save that failed.
    #[cfg(test)]
    pub fn feed_for_tests(&mut self, s: &Sample, disks: &[Disk], now: i64) {
        self.feed_at(s, &Info { disks: disks.to_vec(), ..Default::default() }, now);
    }

    #[cfg(test)]
    pub fn fail_for_tests(&mut self, why: &str) {
        *self.status.lock().unwrap() = Some((why.into(), Vec::new()));
    }

    /// Closes the minutes and ten minutes that ended before `now`, and forgets drives that are long gone.
    fn roll(&mut self, now: i64) {
        let (minute, slot) = (now.div_euclid(60) * 60, now.div_euclid(TEMP_S) * TEMP_S);
        let on = self.recording();
        let Activity { drives, pending, periods, .. } = self;
        for (key, live) in drives.iter_mut() {
            if let Some((t, acc)) = live.minute.take_if(|m| m.0 != minute)
                && acc.active()
            {
                queue(pending, live, key, Rec::Io { t, span: 60, key: key.clone(), acc });
            }
            if let Some(s) = live.temp.take_if(|s| s.t != slot) {
                let temp = (s.n > 0).then(|| [s.min, (s.sum / s.n as f64) as f32, s.max]);
                queue(pending, live, key, Rec::Temp { t: s.t, key: key.clone(), from: (s.from - s.t).clamp(0, TEMP_S) as u32, to: (s.to - s.t).clamp(0, TEMP_S) as u32, temp });
            }
            // a drive that was pulled out mid-period (or the clock was set back): the period ends where it was last seen
            if (now - live.seen).abs() > SLOW_CLEAR_S as i64 {
                for w in 0..2 {
                    if let Some(run) = live.slow[w].run.take().filter(|r| r.windows >= SLOW_OPEN) {
                        let p = run.period(key, w == 1, false);
                        if on {
                            queue(pending, live, key, Rec::Slow(p.clone()));
                        }
                        periods.push_back(p);
                    }
                }
            }
        }
        // either way: after the clock was set back an hour or more, nothing in memory is from the last hour
        drives.retain(|_, l| (now - l.seen).abs() <= MEMORY_S);
        if self.prog_minute.0 != minute {
            let (t, map) = std::mem::replace(&mut self.prog_minute, (minute, HashMap::new()));
            self.pending.extend(top_programs(t, map));
        }
    }

    /// What should be saved now, if anything (every 5 minutes).
    pub fn due(&mut self) -> Option<Due> {
        let now = self.last?.1;
        self.due_at(now)
    }

    fn due_at(&mut self, now: i64) -> Option<Due> {
        let dir = self.dir.clone()?;
        let due = |recs, compact| Some(Due { dir: dir.clone(), recs, compact, now, status: self.status.clone(), done: None });
        // the old months are thinned and pruned once, at the first hand-over of a run that began with recording on
        // (see `load`): never while it is off
        if self.days > 0 && !self.compacted {
            (self.compacted, self.flushed) = (true, now);
            return due(std::mem::take(&mut self.pending), Some(self.days));
        }
        if (0..FLUSH_S).contains(&(now - self.flushed)) {
            return None;
        }
        self.flushed = now;
        if self.pending.is_empty() { None } else { due(std::mem::take(&mut self.pending), None) }
    }

    /// Cinder is closing: the minute and the ten minutes being filled end here, and they are handed over with
    /// everything else that waited for the next five minutes (`write_and_wait` takes it).
    pub fn closing(&mut self) -> Option<Due> {
        let now = self.last?.1;
        // every drive's open minute, ten minutes and period of long response times is behind this
        self.roll(now + TEMP_S);
        let dir = self.dir.clone()?;
        (!self.pending.is_empty()).then(|| Due { dir, recs: std::mem::take(&mut self.pending), compact: None, now, status: self.status.clone(), done: None })
    }

    /// What isn't in the files yet, as the lines it will become: the page adds them to what it reads.
    pub fn unsaved(&self) -> Vec<Rec> {
        // what a failed save left waiting, oldest first
        let mut out = self.status.lock().ok().and_then(|s| Some(s.as_ref()?.1.clone())).unwrap_or_default();
        for (key, live) in &self.drives {
            out.push(Rec::Drive { t: live.seen, key: key.clone(), model: live.disk.model.clone(), size_gb: live.disk.size_gb, kind: live.disk.kind.into() });
            if let Some((t, acc)) = live.minute {
                out.push(Rec::Io { t, span: 60, key: key.clone(), acc });
            }
            if let Some(s) = &live.temp {
                out.push(Rec::Temp { t: s.t, key: key.clone(), from: (s.from - s.t).clamp(0, TEMP_S) as u32, to: (s.to - s.t).clamp(0, TEMP_S) as u32, temp: None });
            }
            out.extend(open_periods(key, live).map(Rec::Slow));
        }
        out.extend(self.pending.iter().cloned());
        out
    }

    /// When this start of Cinder took its first sample (Unix seconds): `recent` has nothing from before it, whatever
    /// earlier starts saved for that time.
    pub fn started(&self) -> Option<i64> {
        self.started
    }

    /// The samples in memory as a graph: `from..to` in points of `step` seconds. Arithmetic only: the page calls it
    /// under the lock.
    pub fn recent(&self, from: i64, to: i64, step: i64) -> Series {
        let step = step.max(1);
        let n = points(from, to, step);
        let mut out = Series::default();
        for (key, live) in &self.drives {
            let mut d = DriveSeries { key: key.clone(), model: live.disk.model.clone(), size_gb: live.disk.size_gb, kind: live.disk.kind.into(), points: vec![None; n] };
            // a sample is the `secs` seconds up to its time: each point it reaches into gets its share, so points as
            // short as the sampling itself have no holes where a sample fell a moment late
            for p in live.recent.iter().filter(|p| p.acc.secs > 0.0) {
                let (start, end) = (p.t as f64 - p.acc.secs, p.t as f64);
                let first = ((start - from as f64) / step as f64).floor().max(0.0) as usize;
                for (b, point) in d.points.iter_mut().enumerate().skip(first) {
                    let lo = (from + b as i64 * step) as f64;
                    let share = end.min(lo + step as f64) - start.max(lo);
                    if lo >= end {
                        break;
                    }
                    if share > 0.0 {
                        // (of `end - start`, not of `secs`: at Unix times those differ in their last digits, and a
                        // sample that lies whole in one point must count whole, to the byte)
                        point.get_or_insert_default().add(&p.acc.scaled(share / (end - start)));
                    }
                }
            }
            out.periods.extend(open_periods(key, live));
            out.drives.push(d);
        }
        out.periods.extend(self.periods.iter().cloned());
        out.periods.retain(|p| p.start < to && p.start + p.secs as i64 >= from);
        out.periods.sort_by_key(|p| std::cmp::Reverse(p.start));
        out
    }

    /// A drive's temperature over the last hour, (Unix time, °C) per sample, oldest first; nothing for a drive
    /// without a sensor. Kept in memory whether or not recording is on. Arithmetic only.
    pub fn recent_temps(&self, key: &str) -> Vec<(i64, f32)> {
        self.drives.get(key).map_or_else(Vec::new, |l| l.recent.iter().filter(|p| p.temp.is_finite()).map(|p| (p.t, p.temp)).collect())
    }
}

/// A drive's periods of long response times that are still going on.
fn open_periods<'a>(key: &'a str, live: &'a Live) -> impl Iterator<Item = Period> + 'a {
    (0..2).filter_map(move |w| live.slow[w].open().map(|r| r.period(key, w == 1, true)))
}

/// A minute's three busiest programs, when together all of them moved enough to be worth a line.
fn top_programs(t: i64, map: HashMap<String, [u64; 2]>) -> Vec<Rec> {
    if map.values().map(|b| b[0] + b[1]).sum::<u64>() < NOTABLE {
        return Vec::new();
    }
    let mut all: Vec<(String, [u64; 2])> = map.into_iter().collect();
    all.sort_by(|a, b| (b.1[0] + b.1[1]).cmp(&(a.1[0] + a.1[1])).then_with(|| a.0.cmp(&b.0)));
    all.into_iter().take(3).filter(|p| p.1 != [0, 0]).map(|(name, bytes)| Rec::Prog { t, name, bytes }).collect()
}

// ---- the writer ----

/// Hands `due` to the writer thread. Called without any lock held; never waits on the disk.
pub fn write(due: Due) {
    static WRITER: std::sync::OnceLock<std::sync::mpsc::Sender<Due>> = std::sync::OnceLock::new();
    let tx = WRITER.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel::<Due>();
        let run = move || {
            let mut w = Writer::default();
            rx.into_iter().for_each(|due| w.take(due));
        };
        // without a thread the channel has no other end, and every hand-over is written below
        let _ = std::thread::Builder::new().name("storage".into()).spawn(run);
        tx
    });
    static HERE: std::sync::LazyLock<Mutex<Writer>> = std::sync::LazyLock::new(Mutex::default);
    hand_over(tx, &HERE, due);
}

/// `due` to the writer thread at the other end of `tx`. Without one (the PC is out of threads) it is written at once
/// by `here`: the sampler then waits for the disk every five minutes, but no line is lost.
fn hand_over(tx: &std::sync::mpsc::Sender<Due>, here: &Mutex<Writer>, due: Due) {
    if let Err(back) = tx.send(due) {
        here.lock().unwrap_or_else(|e| e.into_inner()).take(back.0);
    }
}

/// As `write`, but back only once the lines are in their files (or three seconds have gone by): for what
/// `Activity::closing` hands over, since nothing is written after the process ends.
pub fn write_and_wait(mut due: Due) {
    let (tx, rx) = std::sync::mpsc::channel();
    due.done = Some(tx);
    write(due);
    // the sender is only ever dropped, by the writer when it is done
    let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
}

/// The writer thread's state.
#[derive(Default)]
struct Writer {
    /// Lines that couldn't be written yet.
    backlog: Vec<Rec>,
    /// Files this run has added to.
    touched: HashSet<String>,
    failed: bool,
    /// How often it tried to write (the tests count them).
    tries: u32,
    /// The tests' full disk: the next write lands this many bytes and fails.
    #[cfg(test)]
    short: Option<usize>,
}

impl Writer {
    fn take(&mut self, mut due: Due) {
        let done = due.done.take();
        self.job(due);
        drop(done); // whoever waits for these lines can go on
    }

    /// One hand-over: the lines are added to their months' files. When that fails (a full disk, a folder that can't
    /// be written) the reason goes to the page and the log once, the lines wait, and nothing is tried again until
    /// the next hand-over, five minutes later.
    fn job(&mut self, due: Due) {
        if let Some(days) = due.compact
            && let Err(e) = compact(&due.dir, days, due.now)
        {
            crate::diag::log(&format!("drive activity: the old months could not be tidied: {e}"));
        }
        self.backlog.extend(due.recs);
        let done = if self.backlog.is_empty() { Ok(()) } else { self.append(&due.dir) };
        if let Err(e) = &done {
            if !self.failed {
                crate::diag::log(&format!("drive activity: the history could not be saved: {e}"));
            }
            // the oldest lines go first when the folder stays unwritable for a day
            let over = self.backlog.len().saturating_sub(BACKLOG);
            self.backlog.drain(..over);
        }
        self.failed = done.is_err();
        // (copied before the lock is taken: the window waits for it)
        let status = done.err().map(|e| (e.to_string(), self.backlog.clone()));
        if let Ok(mut s) = due.status.lock() {
            *s = status;
        }
    }

    fn append(&mut self, dir: &Path) -> std::io::Result<()> {
        self.tries += 1;
        std::fs::create_dir_all(dir)?;
        let mut files: BTreeMap<(u32, u32), String> = BTreeMap::new();
        for r in &self.backlog {
            let text = files.entry(month_of(r.t())).or_default();
            text.push_str(&r.line());
            text.push('\n');
        }
        for (month, text) in files {
            let name = file_name(month);
            let path = dir.join(&name);
            let fresh = !std::fs::metadata(&path).is_ok_and(|m| m.len() > 0);
            // a write that was cut short (a crash, a full disk) leaves half a line: the next one starts on a line of
            // its own, so the damage stays one line
            let head = if fresh { format!("{}\n", json!(["v", VERSION])) } else if self.failed || !self.touched.contains(&name) { "\n".into() } else { String::new() };
            let bytes = (head + &text).into_bytes();
            // at the end by hand, not in append mode: Windows doesn't let a file opened for appending be cut
            let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
            let len = file.seek(std::io::SeekFrom::End(0))?;
            #[cfg(test)]
            let done = match self.short.take() {
                Some(n) => file.write_all(&bytes[..n.min(bytes.len())]).and(Err(std::io::Error::other("No space left on device"))),
                None => file.write_all(&bytes),
            };
            #[cfg(not(test))]
            let done = file.write_all(&bytes);
            if let Err(e) = done {
                // a full disk takes part of the text. It is cut off again (which needs no space), so the lines that
                // did land aren't in the file twice once all of them are written again
                let _ = file.set_len(len);
                return Err(e);
            }
            self.touched.insert(name);
            self.backlog.retain(|r| month_of(r.t()) != month);
        }
        Ok(())
    }
}

/// Tidies the saved months, once per run and only in one that began with recording on: a month that ended more than
/// `days` days ago is deleted, one that ended more than 30 days ago is thinned to 15-minute points. Each waits until
/// as many newer months are there as a PC used every day has by then: a clock that is years ahead must not cost the
/// whole history, and after a long absence the old months go one by one as new ones are recorded.
fn compact(dir: &Path, days: u32, now: i64) -> std::io::Result<()> {
    let files = match std::fs::read_dir(dir) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let months: Vec<((u32, u32), PathBuf)> = files.flatten().map(|e| e.path()).filter_map(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // storage-YYYY-MM.jsonl, and nothing else in the folder
        let month = name.strip_prefix("storage-").and_then(|n| n.strip_suffix(".jsonl")).and_then(|n| n.split_once('-')).and_then(|(y, m)| Some((y.parse().ok()?, m.parse().ok()?))).filter(|(_, m)| (1..=12).contains(m))?;
        Some((month, path))
    }).collect();
    // the months those days fill, and the one that has just begun. (Months still to come are left from a wrong clock)
    let over = |month, days: u32| now - month_end(month) > days as i64 * 86400 && months.iter().filter(|m| m.0 > month && m.0 <= month_of(now)).count() >= days as usize / 31 + 2;
    let mark = json!(["v", VERSION, "thinned"]).to_string();
    for (month, path) in &months {
        if days > 0 && over(*month, days) {
            std::fs::remove_file(path)?;
        } else if days > 0 && over(*month, THIN_AFTER) {
            // thinned at an earlier start: its first line says so, and the rest needn't be read
            let mut first = Vec::new();
            std::io::BufReader::new(std::fs::File::open(path)?).read_until(b'\n', &mut first)?;
            if first.trim_ascii_end() == mark.as_bytes() {
                continue;
            }
            let m = parse_month(&String::from_utf8_lossy(&std::fs::read(path)?));
            if !m.thinned && !m.newer {
                let mut text = format!("{mark}\n");
                for r in thinned(m.recs) {
                    text.push_str(&r.line());
                    text.push('\n');
                }
                crate::settings::save_atomic(path, text.as_bytes())?;
            }
        }
    }
    Ok(())
}

/// A month's lines with each drive's minutes added up into 15-minute points; everything else as it was.
fn thinned(recs: Vec<Rec>) -> Vec<Rec> {
    let mut merged: BTreeMap<(i64, String), Acc> = BTreeMap::new();
    let mut out = Vec::new();
    for r in recs {
        match r {
            Rec::Io { t, key, acc, .. } => merged.entry((t.div_euclid(THIN_S) * THIN_S, key)).or_default().add(&acc),
            r => out.push(r),
        }
    }
    out.extend(merged.into_iter().map(|((t, key), acc)| Rec::Io { t, span: THIN_S as u32, key, acc }));
    out
}

// ---- Windows' figures, decoded here so every platform's tests run them ----

/// One drive's `DiskStat` from Windows' PhysicalDisk counters: "Disk Reads/sec", "Disk Writes/sec", "Avg. Disk
/// sec/Read", "Avg. Disk sec/Write", "% Idle Time" and "Avg. Disk Queue Length", NaN for one Windows didn't give.
/// The two averages read 0 when nothing ran: that is no response time at all.
#[cfg_attr(not(windows), allow(dead_code))] // Windows only; tested everywhere
pub fn pdh_stat(reads: f64, writes: f64, read_s: f64, write_s: f64, idle_pct: f64, queue: f64, bytes: Option<[u64; 2]>) -> DiskStat {
    let ms = |ops: f64, s: f64| if ops > 0.0 && s >= 0.0 { (s * 1000.0) as f32 } else { f32::NAN };
    DiskStat { r_iops: reads as f32, w_iops: writes as f32, r_ms: ms(reads, read_s), w_ms: ms(writes, write_s), busy_pct: (100.0 - idle_pct).clamp(0.0, 100.0) as f32, queue: queue as f32, read_bytes: bytes.map(|b| b[0]), write_bytes: bytes.map(|b| b[1]) }
}

/// Bytes read and written from a DISK_PERFORMANCE (IOCTL_DISK_PERFORMANCE): its first two fields, 64-bit each.
/// Counted since Windows began counting for this drive, which need not be since it started.
#[cfg_attr(not(windows), allow(dead_code))] // Windows only; tested everywhere
pub fn disk_performance(b: &[u8]) -> Option<[u64; 2]> {
    let at = |o: usize| u64::try_from(i64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?)).ok();
    Some([at(0)?, at(8)?])
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const MB: u64 = 1_000_000;
    /// 2026-01-15 12:00:00 UTC, on a ten-minute mark.
    const NOON: i64 = 1_768_478_400;

    fn disk(name: &str, key: &str, kind: &'static str) -> Disk {
        Disk { name: name.into(), model: format!("Example {kind} 1TB"), size_gb: 1000.2, warn_c: None, kind, key: key.into() }
    }

    fn info(disks: &[Disk]) -> Info {
        Info { disks: disks.to_vec(), ..Default::default() }
    }

    /// One drive's part of a sample: MB/s read and written, with operations of 100 KB each that took `ms`.
    fn stat(io: [f32; 2], ms: [f32; 2]) -> ([f32; 2], DiskStat) {
        let lat = |i: usize| if io[i] > 0.0 { ms[i] } else { f32::NAN };
        (io, DiskStat { r_iops: io[0] * 10.0, w_iops: io[1] * 10.0, r_ms: lat(0), w_ms: lat(1), busy_pct: if io == [0.0, 0.0] { 0.0 } else { 50.0 }, queue: 0.5, read_bytes: None, write_bytes: None })
    }

    fn sample(t: f64, drives: &[([f32; 2], DiskStat)]) -> Sample {
        Sample { t, disk_io: drives.iter().map(|d| d.0).collect(), disk_stat: drives.iter().map(|d| d.1).collect(), disk_temps: vec![40.0; drives.len()], ..Default::default() }
    }

    /// An `Activity` that records into `dir` (which nothing writes to unless the test hands `due` to a `Writer`).
    fn recording(dir: &Path) -> Activity {
        Activity { days: 90, procs_on: true, dir: Some(dir.into()), compacted: true, ..Default::default() }
    }

    /// Feeds one sample per second from `from` to `to` (Unix seconds), `io` MB/s on every drive of `disks`.
    fn run(a: &mut Activity, disks: &[Disk], from: i64, to: i64, io: [f32; 2]) {
        for t in from..to {
            a.feed_at(&sample((t - NOON) as f64 + 1000.0, &vec![stat(io, [0.25, 1.0]); disks.len()]), &info(disks), t);
        }
    }

    fn minutes(recs: &[Rec]) -> Vec<(i64, &str, [u64; 2], f64)> {
        recs.iter().filter_map(|r| match r {
            Rec::Io { t, key, acc, span: 60 } => Some((*t, key.as_str(), acc.bytes, acc.secs)),
            _ => None,
        }).collect()
    }

    fn temp_dir(tag: &str) -> crate::tune::TestDir {
        crate::tune::TestDir::new(&format!("storage-{tag}"))
    }

    #[test]
    fn a_minute_is_added_up_across_its_boundary() {
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(Path::new("unused"));
        // 20 s into one minute and 30 s into the next, 2 MB/s read and 1 MB/s written: the first sample only sets
        // where the measurement starts
        run(&mut a, &disks, NOON + 40, NOON + 91, [2.0, 1.0]);
        assert_eq!(minutes(&a.pending), [(NOON, "key-a", [19 * 2 * MB, 19 * MB], 19.0)], "the minute that ended, and only it");
        let Rec::Io { acc, .. } = &a.pending[1] else { panic!("{:?}", a.pending) };
        assert_eq!((acc.ops, acc.lat_ms, acc.busy_s, acc.queue_s), ([Some(380.0), Some(190.0)], [Some(95.0), Some(190.0)], Some(9.5), Some(9.5)));
        assert_eq!((acc.peak, acc.peak_ms, acc.latency(0), acc.busy_pct()), ([2.0, 1.0], [Some(0.25), Some(1.0)], Some(0.25), Some(50.0)));
        // the drive's index line comes first, once
        assert!(matches!(&a.pending[0], Rec::Drive { key, model, .. } if key == "key-a" && model == "Example NVMe SSD 1TB"));
        // the minute in the making is what `unsaved` adds for the page
        assert_eq!(minutes(&a.unsaved()), [(NOON + 60, "key-a", [31 * 2 * MB, 31 * MB], 31.0), (NOON, "key-a", [38 * MB, 19 * MB], 19.0)]);
        run(&mut a, &disks, NOON + 91, NOON + 121, [2.0, 1.0]);
        assert_eq!(minutes(&a.pending)[1], (NOON + 60, "key-a", [60 * 2 * MB, 60 * MB], 60.0));
        // everything since the start
        assert_eq!(a.drives["key-a"].total.bytes, [80 * 2 * MB, 80 * MB]);
    }

    #[test]
    fn idle_minutes_are_not_saved_but_their_ten_minutes_are() {
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(Path::new("unused"));
        run(&mut a, &disks, NOON, NOON + 60, [1.0, 0.0]);
        run(&mut a, &disks, NOON + 60, NOON + 540, [0.0, 0.0]);
        run(&mut a, &disks, NOON + 540, NOON + 601, [0.0, 3.0]);
        assert_eq!(minutes(&a.pending).iter().map(|m| (m.0 - NOON, m.2)).collect::<Vec<_>>(), [(0, [59 * MB, 0]), (540, [0, 180 * MB])], "eight idle minutes leave no line");
        // the ten minutes do, with the temperature: that is how the graph tells an idle drive from Cinder not running
        assert_eq!(a.pending.last(), Some(&Rec::Temp { t: NOON, key: "key-a".into(), from: 0, to: 600, temp: Some([40.0, 40.0, 40.0]) }));
        let s = series(&a.pending, NOON, NOON + 1200, 60);
        let p = &s.drives[0].points;
        assert_eq!((p[0].map(|a| a.bytes), p[3].map(|a| (a.bytes, a.secs)), p[9].map(|a| a.bytes[1]), p[10]), (Some([59 * MB, 0]), Some(([0, 0], 60.0)), Some(180 * MB), None));
        // with recording off nothing is queued at all, and the last hour is still there for the page
        let mut off = Activity::default();
        run(&mut off, &disks, NOON, NOON + 700, [1.0, 1.0]);
        assert!(off.pending.is_empty() && off.unsaved().len() == 1 && off.due_at(NOON + 700).is_none());
        assert_eq!(off.recent(NOON, NOON + 700, 100).drives[0].points[3].map(|a| a.bytes), Some([100 * MB, 100 * MB]));
        assert_eq!(off.recent_temps("key-a").len(), 700);
        // samples that come a little late (every 1.25 s here) leave no hole in points as short as a second: each
        // sample is shared out over the time it covers, and the total stays what it was
        let mut late = Activity::default();
        for (i, at) in [0, 1, 2, 3, 5, 6, 7, 8, 10].into_iter().enumerate() {
            late.feed_at(&sample(i as f64 * 1.25, &[stat([4.0, 0.0], [0.25, 1.0])]), &info(&disks), NOON + at);
        }
        let points = late.recent(NOON - 1, NOON + 10, 1).drives[0].points.clone();
        assert!(points.len() == 11 && points.iter().all(Option::is_some), "{points:?}");
        assert_eq!((points.iter().flatten().map(|a| a.bytes[0]).sum::<u64>(), points[10].map(|a| a.bytes[0]), late.recent(NOON + 20, NOON + 30, 1).drives[0].points.iter().flatten().count()), (8 * 5 * MB, Some(4 * MB), 0));
        // a point that holds whole samples holds exactly their bytes and operations, whatever their length: real
        // samples are a second and a bit long, and a graph's total must not come out bytes over what the drive did
        let mut odd = Activity::default();
        for i in 0..40 {
            odd.feed_at(&sample(i as f64 * 1.0371, &[stat([123.457, 0.0], [0.25, 1.0])]), &info(&disks), NOON + i);
        }
        let fed = odd.drives["key-a"].recent.iter().fold(Acc::default(), |mut all, p| {
            all.add(&p.acc);
            all
        });
        let drawn = odd.recent(NOON - 10, NOON + 50, 60).drives[0].points[0].unwrap();
        assert!(fed.bytes[0] > 4000 * MB && (drawn.bytes, drawn.ops, drawn.lat_ms) == (fed.bytes, fed.ops, fed.lat_ms), "{drawn:?} against {fed:?}");
    }

    #[test]
    fn figures_follow_the_drive_not_its_place_in_the_list() {
        let (a_disk, b_disk, c_disk) = (disk("nvme0n1", "key-a", "NVMe SSD"), disk("nvme1n1", "key-b", "NVMe SSD"), disk("sda", "key-c", "Hard drive"));
        let mut a = recording(Path::new("unused"));
        let feed = |a: &mut Activity, t: i64, disks: &[Disk], io: &[[f32; 2]]| {
            a.feed_at(&sample((t - NOON) as f64 + 5.0, &io.iter().map(|io| stat(*io, [0.2, 1.0])).collect::<Vec<_>>()), &info(disks), t);
        };
        for t in NOON..NOON + 20 {
            feed(&mut a, t, &[a_disk.clone(), b_disk.clone()], &[[1.0, 0.0], [0.0, 5.0]]);
        }
        // the two swap places (a drive was plugged in and the names moved), and a third appears between them
        for t in NOON + 20..NOON + 40 {
            feed(&mut a, t, &[b_disk.clone(), c_disk.clone(), a_disk.clone()], &[[0.0, 5.0], [7.0, 7.0], [1.0, 0.0]]);
        }
        // then the first is gone
        for t in NOON + 40..NOON + 61 {
            feed(&mut a, t, &[b_disk.clone(), c_disk.clone()], &[[0.0, 5.0], [7.0, 7.0]]);
        }
        assert_eq!(minutes(&a.pending), [(NOON, "key-a", [39 * MB, 0], 39.0), (NOON, "key-b", [0, 59 * 5 * MB], 59.0), (NOON, "key-c", [40 * 7 * MB, 40 * 7 * MB], 40.0)]);
        // a sample with fewer figures than drives measures nothing for the rest, and a drive without a key is left out
        let mut short = recording(Path::new("unused"));
        for t in NOON..NOON + 5 {
            short.feed_at(&sample(t as f64, &[stat([1.0, 1.0], [0.2, 1.0])]), &info(&[a_disk.clone(), b_disk.clone(), disk("sdb", "", "USB drive")]), t);
        }
        assert_eq!(short.drives.iter().map(|(key, live)| (key.as_str(), live.total.bytes[0])).collect::<Vec<_>>(), [("key-a", 4 * MB), ("key-b", 0)]);
    }

    #[test]
    fn identical_drives_never_count_from_each_others_counters() {
        // two sticks of one model without a serial number: the second in the list is "key#2", whichever it is
        let (one, two) = (disk("sdb", "key", "USB drive"), disk("sdc", "key#2", "USB drive"));
        let alone = disk("sdc", "key", "USB drive");
        let mut a = recording(Path::new("unused"));
        let mut feed = |t: i64, disks: &[Disk], drives: &[(f32, u64)]| {
            let all: Vec<_> = drives.iter().map(|&(io, read)| {
                let (io, st) = stat([io, 0.0], [0.2, 1.0]);
                (io, DiskStat { read_bytes: Some(read * MB), write_bytes: Some(0), ..st })
            }).collect();
            a.feed_at(&sample(t as f64, &all), &info(disks), NOON + t);
        };
        feed(0, &[one.clone(), two.clone()], &[(f32::NAN, 10), (f32::NAN, 9000)]);
        feed(1, &[one.clone(), two.clone()], &[(1.0, 11), (2.0, 9002)]);
        // the first is pulled out: the other, which has read far more, is now the one called "key"
        feed(2, std::slice::from_ref(&alone), &[(3.0, 9005)]);
        feed(3, &[alone], &[(4000.0, 13005)]);
        // and back: each takes its old key again, and what the other read meanwhile isn't counted a second time
        feed(4, &[one.clone(), two.clone()], &[(f32::NAN, 1), (5.0, 13010)]);
        feed(5, &[one, two], &[(1.0, 2), (6.0, 13016)]);
        assert_eq!(a.drives["key"].total.bytes[0], (1 + 3 + 4000 + 1) * MB);
        assert_eq!(a.drives["key#2"].total.bytes[0], (2 + 5 + 6) * MB);
    }

    #[test]
    fn counters_that_go_backwards_are_a_new_start() {
        let disks = [disk("sda", "key-a", "USB drive")];
        let mut a = recording(Path::new("unused"));
        let mut feed = |t: i64, counters: [u64; 2], io: f32| {
            let (io, st) = stat([io, 0.0], [0.2, 1.0]);
            a.feed_at(&sample(t as f64, &[(io, DiskStat { read_bytes: Some(counters[0]), write_bytes: Some(counters[1]), ..st })]), &info(&disks), NOON + t);
        };
        feed(0, [1000 * MB, 500 * MB], f32::NAN);
        // the counters are what counts where there are any, not the rate times the time
        feed(1, [1003 * MB, 500 * MB], 2.9);
        feed(2, [1004 * MB, 501 * MB], 1.0);
        // the drive was plugged in again: it counts from nothing. That second isn't measured, and nothing is taken off
        feed(3, [2 * MB, 0], f32::NAN);
        feed(4, [7 * MB, 0], 5.0);
        // one counter alone going back is the same
        feed(5, [8 * MB, 0], 1.0);
        feed(6, [9 * MB, 77 * MB], 1.0);
        feed(7, [8 * MB, 77 * MB], 1.0);
        let live = &a.drives["key-a"];
        assert_eq!(live.total.bytes, [(3 + 1 + 5 + 1 + 1) * MB, (1 + 77) * MB]);
        assert_eq!(live.total.secs, 5.0);
        assert_eq!(live.recent.iter().map(|p| p.acc.secs).collect::<Vec<_>>(), [0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 0.0]);
        // a time before the last one, a jump of the PC's clock and a break in the samples measure nothing
        let mut b = recording(Path::new("unused"));
        for (t, at) in [(100.0, NOON), (101.0, NOON + 1), (0.5, NOON + 2), (1.5, NOON + 3), (2.5, NOON + 400), (3.5, NOON + 401), (60.0, NOON + 402)] {
            b.feed_at(&sample(t, &[stat([1.0, 0.0], [0.2, 1.0])]), &info(&disks), at);
        }
        assert_eq!(b.drives["key-a"].total.bytes[0], 3 * MB);
    }

    #[test]
    fn the_last_hour_starts_over_when_the_clock_is_set_back() {
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let times = |a: &Activity| (a.drives["key-a"].recent.front().unwrap().t - NOON, a.drives["key-a"].recent.len());
        // Cinder started while the clock was half an hour ahead, or a day: once it is right, only what came since stays
        for ahead in [1800, 86400] {
            let mut a = recording(Path::new("unused"));
            run(&mut a, &disks, NOON + ahead, NOON + ahead + 60, [1.0, 1.0]);
            run(&mut a, &disks, NOON, NOON + 30, [1.0, 1.0]);
            assert_eq!((times(&a), a.started()), ((0, 30), Some(NOON)), "{ahead} s ahead");
        }
        // a drive pulled out while the clock was a day ahead isn't kept until that day comes
        let both = [disks[0].clone(), disk("sda", "key-b", "USB drive")];
        let mut a = recording(Path::new("unused"));
        run(&mut a, &both, NOON + 86400, NOON + 86400 + 5, [1.0, 1.0]);
        run(&mut a, &disks, NOON, NOON + 5, [1.0, 1.0]);
        assert_eq!(a.drives.keys().collect::<Vec<_>>(), ["key-a"]);
        // the usual small correction, a second back, costs nothing: the hour, the minute and the start stay
        let mut a = recording(Path::new("unused"));
        run(&mut a, &disks, NOON, NOON + 630, [1.0, 1.0]);
        run(&mut a, &disks, NOON + 628, NOON + 640, [1.0, 1.0]);
        assert_eq!((times(&a), a.started()), ((0, 642), Some(NOON)));
        assert!(minutes(&a.unsaved()).iter().any(|m| (m.0, m.3) == (NOON + 600, 41.0)), "{:?}", minutes(&a.unsaved()));
        // a slow period that was going on when the clock went back a day is saved as far as it was seen
        let slow = |a: &mut Activity, from: i64, to: i64| (from..to).for_each(|t| a.feed_at(&sample(t as f64, &[stat([10.0, 0.0], [20.0, 1.0])]), &info(&disks), t));
        let mut a = recording(Path::new("unused"));
        slow(&mut a, NOON + 86400, NOON + 86400 + 41);
        slow(&mut a, NOON, NOON + 5);
        assert_eq!(a.pending.iter().filter_map(|r| if let Rec::Slow(p) = r { Some((p.start - NOON, p.secs)) } else { None }).collect::<Vec<_>>(), [(86400, 40)]);
    }

    #[test]
    fn a_line_survives_being_written_and_read() {
        let acc = Acc { secs: 59.5, bytes: [123_456_789, 42], ops: [Some(1200.0), None], lat_ms: [Some(350.5), None], busy_s: Some(12.25), queue_s: None, peak: [512.125, 0.0], peak_ms: [Some(4.25), None] };
        let period = Period { key: "key-a".into(), write: true, start: NOON, secs: 45, avg_ms: 120.5, peak_ms: 300.25, ops: 900, open: false };
        let recs = [
            Rec::Io { t: NOON, span: 60, key: "key-a".into(), acc },
            Rec::Io { t: NOON, span: 900, key: "key-a".into(), acc: Acc { secs: 1.0, ..Default::default() } },
            Rec::Temp { t: NOON, key: "key-a".into(), from: 12, to: 600, temp: Some([38.5, 40.0, 44.0]) },
            Rec::Temp { t: NOON, key: "key-b".into(), from: 0, to: 30, temp: None },
            Rec::Slow(period.clone()),
            Rec::Slow(Period { write: false, ..period }),
            Rec::Prog { t: NOON, name: "example \"game\".exe".into(), bytes: [5, 6] },
            Rec::Drive { t: NOON, key: "key-a".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, kind: "NVMe SSD".into() },
        ];
        for r in &recs {
            assert_eq!(Rec::parse(&r.line()).as_ref(), Some(r), "{}", r.line());
        }
        assert_eq!(recs[0].line(), r#"["m",1768478400,60,"key-a",59.5,123456789,42,1200.0,null,350.5,null,12.25,null,512.125,0.0,4.25,null]"#);
        assert_eq!(recs[3].line(), r#"["t",1768478400,"key-b",0,30,null,null,null]"#);
        // what isn't a line of ours: half a line, another shape, figures that can't be
        for bad in ["", "[", r#"["m",1768478400,60,"key-a",59.5,1234"#, r#"{"m":1}"#, r#"["m","x",60,"key-a",1,1,1]"#, r#"["m",1,60,"",1,1,1,null,null,null,null,null,null,0,0]"#, r#"["m",1,0,"k",1,1,1,null,null,null,null,null,null,0,0]"#, r#"["m",1,60,"k",1,-5,1,null,null,null,null,null,null,0,0]"#, r#"["t",1,"k",500,400,null,null,null]"#, r#"["s",1,"k",5,"x",1,1,1]"#, r#"["z",1]"#, "12"] {
            assert_eq!(Rec::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn months_roll_over_into_their_own_files() {
        let dir = temp_dir("months");
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(&dir);
        // 2026-01-31 23:58 to 2026-02-01 00:02 UTC
        let feb = crate::history::day_number(2026, 2, 1) * 86400;
        assert_eq!((month_of(feb - 1), month_of(feb), month_end((2026, 1)), month_end((2025, 12)), file_name((2026, 2))), ((2026, 1), (2026, 2), feb, feb - 31 * 86400, "storage-2026-02.jsonl".into()));
        run(&mut a, &disks, feb - 120, feb + 121, [1.0, 1.0]);
        let mut w = Writer::default();
        w.job(a.due_at(feb + 121).unwrap());
        assert_eq!(a.error(), None);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let (jan, feb_text) = (read("storage-2026-01.jsonl"), read("storage-2026-02.jsonl"));
        // each month starts with the version and holds the drive's index line itself
        for text in [&jan, &feb_text] {
            assert!(text.starts_with("[\"v\",1]\n[\"k\","), "{text}");
            assert_eq!(text.matches("[\"k\",").count(), 1, "{text}");
        }
        assert_eq!((jan.matches("[\"m\",").count(), feb_text.matches("[\"m\",").count()), (2, 2), "{jan}{feb_text}");
        assert_eq!(jan.matches("[\"t\",").count(), 1, "January's last ten minutes: {jan}");
        // a range across the two reads both, and only what's inside it
        let all = load(&dir, feb - 3600, feb + 3600).unwrap();
        assert_eq!((minutes(&all.recs).iter().map(|m| m.0 - feb).collect::<Vec<_>>(), all.damaged, all.newer), (vec![-120, -60, 0, 60], 0, false));
        assert_eq!(minutes(&load(&dir, feb, feb + 60).unwrap().recs).len(), 1);
        assert!(load(&dir, feb + 86400 * 40, feb + 86400 * 50).unwrap().recs.is_empty(), "a month with no file is empty, not an error");
        // later lines of the same run join the file without another version or index line
        run(&mut a, &disks, feb + 121, feb + 500, [1.0, 1.0]);
        w.job(a.due_at(feb + 500).unwrap());
        let more = read("storage-2026-02.jsonl");
        assert_eq!((more.matches("[\"v\",").count(), more.matches("[\"k\",").count(), more.matches("[\"m\",").count()), (1, 1, 8), "{more}");
    }

    #[test]
    fn saving_waits_five_minutes_and_tidies_once() {
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = Activity { compacted: false, ..recording(Path::new("unused")) };
        assert!(a.due().is_none(), "nothing was sampled yet");
        run(&mut a, &disks, NOON, NOON + 2, [1.0, 1.0]);
        // the first hand-over of a run tidies the old months, with nothing to save yet
        let first = a.due().unwrap();
        assert_eq!((first.compact, first.recs.len(), first.now), (Some(90), 0, NOON + 1));
        run(&mut a, &disks, NOON + 2, NOON + 200, [1.0, 1.0]);
        assert!(a.due().is_none() && !a.pending.is_empty(), "lines wait for the five minutes");
        run(&mut a, &disks, NOON + 200, NOON + 302, [1.0, 1.0]);
        let second = a.due().unwrap();
        assert_eq!((second.compact, minutes(&second.recs).len(), a.pending.len()), (None, 5, 0));
        assert!(a.due().is_none());
        // recording switched off (the setting travels in the pass): what was made is still saved, nothing new is
        run(&mut a, &disks, NOON + 302, NOON + 400, [1.0, 1.0]);
        a.procs(Pass::default());
        run(&mut a, &disks, NOON + 400, NOON + 1000, [1.0, 1.0]);
        assert_eq!(minutes(&a.due().unwrap().recs).iter().map(|m| m.0 - NOON).collect::<Vec<_>>(), [300, 360]);
        run(&mut a, &disks, NOON + 1000, NOON + 2000, [1.0, 1.0]);
        assert!(a.due().is_none() && a.pending.is_empty());
        // and off from the start never tidies: 0 days deletes nothing
        let mut off = Activity { days: 0, compacted: false, ..recording(Path::new("unused")) };
        run(&mut off, &disks, NOON, NOON + 1000, [1.0, 1.0]);
        assert!(off.due().is_none());
        // the default has nowhere to save to
        let mut none = Activity { days: 90, ..Default::default() };
        run(&mut none, &disks, NOON, NOON + 1000, [1.0, 1.0]);
        assert!(none.due().is_none() && none.pending.is_empty() && !none.recording());
        // a run that began with recording off doesn't tidy when a time is chosen later: Settings says a shorter time
        // removes older history when Cinder next starts, and a slip of the mouse there must not delete a year
        let ctl = Control::new(1000, None, false);
        let mut began_off = Activity::load(&ctl);
        began_off.procs(Pass { days: 30, procs_on: false, programs: None });
        run(&mut began_off, &disks, NOON, NOON + 400, [1.0, 1.0]);
        let first = began_off.due().unwrap();
        assert_eq!((first.compact, minutes(&first.recs).len()), (None, 6), "what's recorded from now on is saved, nothing old is touched");
        // one that began with it on tidies at its first hand-over, with the time it began with
        ctl.storage_days.store(90, Relaxed);
        let mut began_on = Activity::load(&ctl);
        began_on.procs(Pass { days: 90, procs_on: false, programs: None });
        run(&mut began_on, &disks, NOON, NOON + 2, [1.0, 1.0]);
        assert_eq!(began_on.due().unwrap().compact, Some(90));
    }

    #[test]
    fn without_a_writer_thread_no_minute_is_lost() {
        let dir = temp_dir("no-thread");
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(&dir);
        let (tx, here) = (std::sync::mpsc::channel().0, Mutex::default()); // the thread at the other end never started
        run(&mut a, &disks, NOON, NOON + 301, [1.0, 1.0]);
        // the folder can't be written either: the lines wait, as the page says
        std::fs::write(dir.join("taken"), "").unwrap();
        hand_over(&tx, &here, Due { dir: dir.join("taken"), ..a.due().unwrap() });
        assert!(a.error().is_some() && minutes(&a.unsaved()).len() == 6);
        run(&mut a, &disks, NOON + 301, NOON + 602, [1.0, 1.0]);
        let (tell, told) = std::sync::mpsc::channel();
        hand_over(&tx, &here, Due { done: Some(tell), ..a.due().unwrap() });
        assert_eq!((minutes(&load(&dir, NOON, NOON + 3600).unwrap().recs).len(), a.error()), (10, None));
        assert!(told.recv_timeout(std::time::Duration::ZERO) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected), "nobody waits for it for nothing");
    }

    #[test]
    fn closing_saves_the_minute_in_the_making() {
        let dir = temp_dir("closing");
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(&dir);
        assert!(a.closing().is_none(), "nothing was sampled");
        // a minute and a half: one finished minute waits for the five minutes, the next is half made
        run(&mut a, &disks, NOON, NOON + 5, [2.0, 1.0]);
        let _ = a.due(); // the first hand-over, from which the five minutes count
        run(&mut a, &disks, NOON + 5, NOON + 91, [2.0, 1.0]);
        assert!(a.due().is_none());
        let due = a.closing().unwrap();
        assert_eq!(minutes(&due.recs).iter().map(|m| (m.0 - NOON, m.3)).collect::<Vec<_>>(), [(0, 59.0), (60, 31.0)]);
        // the ten minutes' temperature goes with them, as far as it got
        assert!(due.recs.iter().any(|r| matches!(r, Rec::Temp { t, from: 0, to: 91, temp: Some(_), .. } if *t == NOON)), "{:?}", due.recs);
        assert!(a.closing().is_none() && a.pending.is_empty(), "handed over once");
        // and it is in the file by the time the wait is over
        write_and_wait(due);
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!(minutes(&got.recs).len(), 2);
        // off, or with nowhere to save: nothing to hand over
        let mut off = Activity { days: 0, ..recording(&dir) };
        run(&mut off, &disks, NOON, NOON + 91, [2.0, 1.0]);
        assert!(off.closing().is_none());
    }

    #[test]
    fn old_months_are_thinned_and_older_ones_deleted() {
        let dir = temp_dir("tidy");
        let io = |t: i64, key: &str, mb: u64| Rec::Io { t, span: 60, key: key.into(), acc: Acc { secs: 60.0, bytes: [mb * MB, 0], ops: [Some(10.0), None], lat_ms: [Some(20.0), None], peak: [mb as f32, 0.0], peak_ms: [Some(mb as f32), None], ..Default::default() } };
        let month = |name: &str, t: i64| {
            let recs = [Rec::Drive { t, key: "key-a".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, kind: "NVMe SSD".into() }, io(t, "key-a", 1), io(t + 60, "key-a", 3), io(t + 60, "key-b", 7), io(t + 840, "key-a", 2), io(t + 900, "key-a", 5), Rec::Temp { t, key: "key-a".into(), from: 0, to: 600, temp: None }];
            let text: String = std::iter::once("[\"v\",1]".to_string()).chain(recs.iter().map(Rec::line)).map(|l| l + "\n").collect();
            std::fs::write(dir.join(name), text).unwrap();
        };
        let day = |y, m, d| crate::history::day_number(y, m, d) * 86400;
        month("storage-2025-09.jsonl", day(2025, 9, 10));
        month("storage-2025-10.jsonl", day(2025, 10, 10));
        month("storage-2025-11.jsonl", day(2025, 11, 10));
        month("storage-2025-12.jsonl", day(2025, 12, 20));
        month("storage-2026-01.jsonl", day(2026, 1, 10));
        std::fs::write(dir.join("notes.txt"), "not ours").unwrap();
        std::fs::write(dir.join("storage-2020-13.jsonl"), "not a month").unwrap();
        let now = day(2026, 1, 15);
        let names = || {
            let mut n: Vec<String> = std::fs::read_dir(&*dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            n.sort();
            n
        };
        // 0 days never tidies; 90 days: September ended 106 days ago and goes, October (76 days) and November (45) are
        // thinned, December (14 days) and January are left as they are
        compact(&dir, 0, now).unwrap();
        assert_eq!(names().len(), 7);
        compact(&dir, 90, now).unwrap();
        assert_eq!(names(), ["notes.txt", "storage-2020-13.jsonl", "storage-2025-10.jsonl", "storage-2025-11.jsonl", "storage-2025-12.jsonl", "storage-2026-01.jsonl"]);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
        let nov = read("storage-2025-11.jsonl");
        assert!(nov.starts_with("[\"v\",1,\"thinned\"]\n"), "{nov}");
        let m = parse_month(&nov);
        let t = day(2025, 11, 10);
        let thin: Vec<_> = m.recs.iter().filter_map(|r| match r {
            Rec::Io { t, span, key, acc } => Some((*t, key.as_str(), *span, acc.bytes[0] / MB, acc.ops[0], acc.peak[0])),
            _ => None,
        }).collect();
        assert_eq!(thin, [(t, "key-a", 900, 6, Some(30.0), 3.0), (t, "key-b", 900, 7, Some(10.0), 7.0), (t + 900, "key-a", 900, 5, Some(10.0), 5.0)]);
        assert_eq!((m.recs.len(), m.thinned, m.damaged), (5, true, 0), "the index and temperature lines stay");
        assert!(read("storage-2025-12.jsonl").starts_with("[\"v\",1]\n") && read("storage-2025-12.jsonl").matches("[\"m\",").count() == 5);
        // a thinned month isn't thinned again, and a point of 15 minutes is shared out over a finer graph
        let before = read("storage-2025-11.jsonl");
        compact(&dir, 365, now).unwrap();
        assert_eq!(read("storage-2025-11.jsonl"), before);
        let s = series(&m.recs, t, t + 1800, 300);
        let a = s.drives.iter().find(|d| d.key == "key-a").unwrap();
        assert_eq!((a.model.as_str(), a.points.iter().map(|p| p.map(|a| a.bytes[0] / MB)).collect::<Vec<_>>()), ("Example SSD 1TB", vec![Some(2), Some(2), Some(2), Some(1), Some(1), Some(1)]));
        // 30 days keeps only what a month's end is younger than
        compact(&dir, 30, now).unwrap();
        assert_eq!(names(), ["notes.txt", "storage-2020-13.jsonl", "storage-2025-12.jsonl", "storage-2026-01.jsonl"]);
        // a folder that isn't there yet is nothing to tidy
        assert!(compact(&dir.join("none"), 30, now).is_ok());
    }

    #[test]
    fn a_clock_far_ahead_deletes_no_history() {
        let dir = temp_dir("ahead");
        let day = |y, m, d| crate::history::day_number(y, m, d) * 86400;
        let add = |y: u32, m: u32| std::fs::write(dir.join(file_name((y, m))), format!("[\"v\",1]\n{}\n", Rec::Io { t: day(y, m, 5), span: 60, key: "key-a".into(), acc: Acc { secs: 60.0, bytes: [MB, 0], ..Default::default() } }.line())).unwrap();
        let there = |months: &[(u32, u32)]| months.iter().map(|m| dir.join(file_name(*m)).exists()).collect::<Vec<_>>();
        let real = [(2025, 11), (2025, 12), (2026, 1)];
        real.iter().for_each(|m| add(m.0, m.1));
        // January 2026, and Cinder starts with the date ten years ahead: not a month goes
        compact(&dir, 90, day(2036, 1, 15)).unwrap();
        assert_eq!(there(&real), [true; 3]);
        // that start saved its first minutes under the wrong date; the next one, still wrong, spares the rest too
        add(2036, 1);
        compact(&dir, 90, day(2036, 1, 20)).unwrap();
        assert_eq!(there(&real), [true; 3]);
        // and so does the first one in the wrong date's next month
        compact(&dir, 90, day(2036, 2, 1)).unwrap();
        assert_eq!(there(&real), [true; 3]);
        // the date is right again: what's really old goes on time, whatever the wrong date left behind
        for m in [(2026, 2), (2026, 3)] {
            add(m.0, m.1);
        }
        compact(&dir, 90, day(2026, 3, 2)).unwrap();
        assert_eq!(there(&real), [false, true, true], "November ended 91 days ago, December 60");
        // back after most of a year, with nothing recorded meanwhile: the old months stay for this start...
        compact(&dir, 90, day(2026, 12, 10)).unwrap();
        assert_eq!(there(&[(2025, 12), (2026, 1), (2026, 2), (2026, 3)]), [true; 4]);
        // ... and go one by one as new ones are recorded after them
        add(2026, 12);
        compact(&dir, 90, day(2027, 1, 3)).unwrap();
        assert_eq!(there(&[(2025, 12), (2026, 1), (2026, 2), (2026, 3), (2026, 12)]), [false, true, true, true, true]);
        for m in 1..4 {
            add(2027, m);
        }
        compact(&dir, 90, day(2027, 3, 3)).unwrap();
        assert_eq!(there(&[(2026, 1), (2026, 2), (2026, 3), (2026, 12), (2027, 1)]), [false, false, false, true, true]);
        // the shortest setting keeps the newest real month too
        compact(&dir, 30, day(2036, 2, 1)).unwrap();
        assert_eq!(there(&[(2027, 2), (2027, 3)]), [false, true]);
    }

    #[test]
    fn a_damaged_line_costs_only_itself() {
        let dir = temp_dir("damaged");
        let good = |t: i64| Rec::Io { t, span: 60, key: "key-a".into(), acc: Acc { secs: 60.0, bytes: [MB, MB], ..Default::default() } }.line();
        // a line cut short by a crash with the next write glued on, bytes that aren't text, a line of a kind this
        // version doesn't know, and an empty line
        let mut text = format!("[\"v\",1]\n{}\n", good(NOON)).into_bytes();
        text.extend_from_slice(format!("[\"m\",{},60,\"key-a\",59.5,1234\n{}\n", NOON + 60, good(NOON + 120)).as_bytes());
        text.extend_from_slice(b"\xff\xfe\x00garbage\n[\"q\",1768478400,\"something new\"]\n\n");
        text.extend_from_slice(format!("{}\n", good(NOON + 180)).as_bytes());
        std::fs::write(dir.join("storage-2026-01.jsonl"), &text).unwrap();
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!((minutes(&got.recs).iter().map(|m| m.0 - NOON).collect::<Vec<_>>(), got.damaged, got.newer), (vec![0, 120, 180], 3, false));
        // the writer starts on a line of its own in a file it hasn't touched this run, so half a line at the end
        // (the crash) costs that line and not the next
        std::fs::write(dir.join("storage-2026-01.jsonl"), format!("[\"v\",1]\n{}\n[\"m\",{},60,\"key", good(NOON), NOON + 60)).unwrap();
        let mut a = recording(&dir);
        a.pending.push(Rec::parse(&good(NOON + 240)).unwrap());
        Writer::default().job(a.due_at(NOON + 600).unwrap());
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!((minutes(&got.recs).iter().map(|m| m.0 - NOON).collect::<Vec<_>>(), got.damaged), (vec![0, 240], 1));
        // a month from a newer Cinder in a format this one can't know is left alone: nothing is read from it
        std::fs::write(dir.join("storage-2026-02.jsonl"), format!("[\"v\",2]\n{}\n", good(NOON + 86400 * 30))).unwrap();
        let got = load(&dir, NOON, NOON + 86400 * 40).unwrap();
        assert_eq!((minutes(&got.recs).len(), got.newer), (2, true));
        // and it is never thinned or rewritten, old as it gets
        for m in [3, 4] {
            std::fs::write(dir.join(file_name((2026, m))), "[\"v\",1]\n").unwrap();
        }
        compact(&dir, 365, NOON + 86400 * 150).unwrap();
        assert!(std::fs::read_to_string(dir.join("storage-2026-02.jsonl")).unwrap().starts_with("[\"v\",2]\n"));
        // a file that can't be read at all is the error, not an empty month
        std::fs::remove_file(dir.join("storage-2026-01.jsonl")).unwrap();
        std::fs::create_dir(dir.join("storage-2026-01.jsonl")).unwrap();
        assert!(load(&dir, NOON, NOON + 60).is_err());
    }

    #[test]
    fn an_unwritable_folder_is_reported_once_and_tried_again_only_at_the_next_save() {
        let base = temp_dir("unwritable");
        // the folder's place is taken by a file: nothing can be made in it, whoever runs the test
        let dir = base.join("storage");
        std::fs::write(&dir, "in the way").unwrap();
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(&dir);
        let mut w = Writer::default();
        run(&mut a, &disks, NOON, NOON + 301, [1.0, 1.0]);
        assert_eq!(a.error(), None);
        w.job(a.due().unwrap());
        // the page has the reason, the lines wait, and the writer tried exactly once
        assert!(a.error().is_some());
        let waiting = w.backlog.len();
        assert_eq!((w.tries, w.failed, minutes(&w.backlog).len()), (1, true, 5));
        // and the page's longer ranges get them: no hole where the save failed
        let unsaved = |a: &Activity| {
            let mut t: Vec<i64> = minutes(&a.unsaved()).iter().map(|m| (m.0 - NOON) / 60).collect();
            t.sort_unstable();
            t
        };
        assert_eq!(unsaved(&a), [0, 1, 2, 3, 4, 5]);
        // sampling goes on for minutes without another try: only the next hand-over is one
        run(&mut a, &disks, NOON + 301, NOON + 600, [1.0, 1.0]);
        assert_eq!((w.tries, a.due().is_none()), (1, true));
        run(&mut a, &disks, NOON + 600, NOON + 602, [1.0, 1.0]);
        w.job(a.due().unwrap());
        assert!(w.tries == 2 && w.backlog.len() > waiting && a.error().is_some());
        assert_eq!(unsaved(&a), (0..=10).collect::<Vec<_>>(), "each once, with those of the second failed save");
        // the temperatures that wait are there for the Health page's graph
        let temps = temp_history("key-a", NOON - 600, NOON + 1200, a.unsaved()).unwrap();
        assert_eq!(temps, [TempPoint { t: NOON, secs: 600, min: 40.0, avg: 40.0, max: 40.0 }]);
        // the folder can be written again: everything that waited is saved, in order, and the notice goes
        std::fs::remove_file(&dir).unwrap();
        run(&mut a, &disks, NOON + 602, NOON + 902, [1.0, 1.0]);
        w.job(a.due().unwrap());
        assert_eq!((w.tries, w.failed, w.backlog.len(), a.error()), (3, false, 0, None));
        assert_eq!(unsaved(&a), [15], "only the minute in the making: the rest is in the file");
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!((minutes(&got.recs).iter().map(|m| (m.0 - NOON) / 60).collect::<Vec<_>>(), got.damaged), ((0..15).collect(), 0));
        // a hand-over with nothing to write doesn't touch the disk
        w.job(Due { dir: dir.clone(), recs: Vec::new(), compact: None, now: NOON, status: a.status.clone(), done: None });
        assert_eq!(w.tries, 3);
        // what waits is bounded: the oldest lines go first
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dir, "in the way").unwrap();
        let lines = (0..BACKLOG as i64 + 50).map(|i| Rec::Prog { t: NOON + i, name: "example".into(), bytes: [1, 1] }).collect();
        w.job(Due { dir: dir.clone(), recs: lines, compact: None, now: NOON, status: a.status.clone(), done: None });
        assert_eq!((w.backlog.len(), w.backlog[0].t()), (BACKLOG, NOON + 50));
    }

    #[test]
    fn long_response_times_make_a_period() {
        // an NVMe drive whose reads take 8 ms (its line is 5) with 100 operations a second
        let mut s = Slow::default();
        let feed = |s: &mut Slow, from: i64, to: i64, ops: f64, ms_each: f64| (from..to).filter_map(|t| s.feed(NOON + t + 1, 1.0, ops, ops * ms_each, 5.0)).collect::<Vec<_>>();
        // 25 slow seconds: two windows, not yet a period; then fast again, and it never was one
        assert!(feed(&mut s, 0, 25, 100.0, 8.0).is_empty() && s.open().is_none() && s.run.is_some());
        assert!(feed(&mut s, 25, 40, 100.0, 0.2).is_empty() && s.run.is_none());
        // slow for 40 s: open from the third window on
        assert!(feed(&mut s, 40, 69, 100.0, 8.0).is_empty() && s.open().is_none());
        assert!(feed(&mut s, 69, 80, 100.0, 12.0).is_empty());
        let open = s.open().unwrap().period("key-a", false, true);
        assert_eq!((open.start - NOON, open.secs, open.peak_ms, open.ops, open.open), (40, 40, 12.0, 4000, true));
        assert!((open.avg_ms - 9.1).abs() < 1e-4, "{}", open.avg_ms);
        // a slow window that isn't busy enough doesn't count (4 operations a second, 4 s of them in all), nor does an
        // idle drive; 50 s
        // without one isn't the end yet, another slow window carries the period on
        assert!(feed(&mut s, 80, 100, 4.0, 100.0).is_empty() && feed(&mut s, 100, 130, 0.0, 0.0).is_empty() && s.open().is_some());
        assert!(feed(&mut s, 130, 140, 100.0, 6.0).is_empty());
        // then 60 s of fast answers end it, at its last slow window
        let ended = feed(&mut s, 140, 200, 100.0, 0.3);
        assert_eq!(ended.len(), 1);
        let p = ended[0].period("key-a", false, false);
        assert_eq!((p.start - NOON, p.secs, p.ops, p.peak_ms, p.open), (40, 100, 5000, 12.0, false));
        assert!((p.avg_ms - 8.48).abs() < 1e-4, "{}", p.avg_ms);
        assert!(s.run.is_none() && s.open().is_none());

        // through `Activity`: a hard drive is judged by a hard drive's line, the period is saved and listed
        assert_eq!((slow_ms("NVMe SSD"), slow_ms("SATA SSD"), slow_ms("Hard drive"), slow_ms("USB drive"), slow_ms("")), ([5.0, 50.0], [10.0, 100.0], [50.0, 200.0], [100.0, 1000.0], [100.0, 1000.0]));
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD"), disk("sda", "key-b", "Hard drive")];
        let mut a = recording(Path::new("unused"));
        let go = |a: &mut Activity, from: i64, to: i64, ms: f32| {
            for t in from..to {
                a.feed_at(&sample(t as f64, &[stat([10.0, 0.0], [ms, 1.0]), stat([10.0, 0.0], [ms, 1.0])]), &info(&disks), NOON + t);
            }
        };
        go(&mut a, 0, 41, 20.0);
        let live = a.recent(NOON, NOON + 60, 10);
        assert_eq!(live.periods.iter().map(|p| (p.key.as_str(), p.write, p.start - NOON, p.secs, p.open)).collect::<Vec<_>>(), [("key-a", false, 0, 40, true)], "20 ms is slow for the NVMe drive only");
        assert!(matches!(a.unsaved().iter().find(|r| matches!(r, Rec::Slow(_))), Some(Rec::Slow(p)) if p.open));
        go(&mut a, 41, 120, 0.2);
        let saved: Vec<&Period> = a.pending.iter().filter_map(|r| if let Rec::Slow(p) = r { Some(p) } else { None }).collect();
        assert_eq!(saved.iter().map(|p| (p.key.as_str(), p.start - NOON, p.secs, p.avg_ms, p.ops, p.open)).collect::<Vec<_>>(), [("key-a", 0, 40, 20.0, 4000, false)]);
        assert_eq!(a.recent(NOON, NOON + 200, 10).periods, [saved[0].clone()]);
        assert!(a.recent(NOON + 50, NOON + 200, 10).periods.is_empty(), "a period outside the range isn't listed");
        assert_eq!(series(&a.pending, NOON, NOON + 200, 10).periods, [saved[0].clone()]);
    }

    #[test]
    fn a_stalling_drive_is_slow_with_few_operations() {
        // a failing hard drive (its line for reads: 50 ms) finishes five reads in ten seconds, two seconds each: far
        // too few to be "busy" by their number, and exactly what a slow period is for
        let mut s = Slow::default();
        let ended = (0..40).filter_map(|t| s.feed(NOON + t + 1, 1.0, 0.5, 0.5 * 2000.0, 50.0)).count();
        let open = s.open().expect("four slow windows in a row").period("key-b", false, true);
        assert_eq!((ended, open.start - NOON, open.secs, open.ops, open.avg_ms, open.peak_ms), (0, 0, 40, 20, 2000.0, 2000.0));
        // one long wait alone (a drive spinning up for 8 s) is one window and never a period, and a few slow
        // operations that took little time in all (4 s of the 10) still say nothing
        let mut s = Slow::default();
        for t in 0..80 {
            assert!(s.feed(NOON + t + 1, 1.0, if t == 0 { 1.0 } else { 0.0 }, if t == 0 { 8000.0 } else { 0.0 }, 50.0).is_none() && s.open().is_none());
        }
        assert!(s.run.is_none());
        for t in 0..80 {
            assert!(s.feed(NOON + t + 1, 1.0, 0.2, 0.2 * 2000.0, 50.0).is_none() && s.run.is_none());
        }
    }

    #[test]
    fn a_slow_period_does_not_reach_back_across_a_gap() {
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(Path::new("unused"));
        let go = |a: &mut Activity, from: i64, to: i64, ms: f32| {
            for t in from..to {
                a.feed_at(&sample(t as f64, &[stat([10.0, 0.0], [ms, 1.0])]), &info(&disks), NOON + t);
            }
        };
        // quick answers fill half a 10 s window, then the PC sleeps for 35 minutes; when it wakes the drive answers
        // slowly for 40 s. The period is those 40 s, not the 35 minutes before them
        go(&mut a, 0, 6, 0.2);
        go(&mut a, 2100, 2142, 20.0);
        let periods = a.recent(NOON, NOON + 3600, 10).periods;
        assert_eq!(periods.iter().map(|p| (p.start - NOON, p.secs, p.avg_ms, p.open)).collect::<Vec<_>>(), [(2100, 40, 20.0, true)]);
        // the same for a drive that was attached again mid-window (its counters went back): the window starts over
        let mut b = recording(Path::new("unused"));
        let counted = |b: &mut Activity, t: i64, read: u64, ms: f32| {
            let (io, st) = stat([10.0, 0.0], [ms, 1.0]);
            b.feed_at(&sample(t as f64, &[(io, DiskStat { read_bytes: Some(read), write_bytes: Some(0), ..st })]), &info(&disks), NOON + t);
        };
        (0..6).for_each(|t| counted(&mut b, t, 1000 * MB + t as u64 * 10 * MB, 0.2));
        (6..48).for_each(|t| counted(&mut b, t, (t as u64 - 6) * 10 * MB, 20.0));
        assert_eq!(b.recent(NOON, NOON + 3600, 10).periods.iter().map(|p| (p.start - NOON, p.secs)).collect::<Vec<_>>(), [(6, 40)]);
    }

    #[test]
    fn a_write_cut_short_is_taken_back_not_written_twice() {
        let dir = temp_dir("short");
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(&dir);
        let mut w = Writer::default();
        let file = dir.join("storage-2026-01.jsonl");
        // a new file: the disk fills after the version line, the drive's line and two and a half minutes
        run(&mut a, &disks, NOON, NOON + 301, [1.0, 1.0]);
        w.short = Some(400);
        w.job(a.due().unwrap());
        assert!(a.error().is_some_and(|e| e.contains("No space left")) && minutes(&w.backlog).len() == 5, "{:?}", a.error());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "", "what landed is taken back: every line still waits");
        // space again: each minute is in the file once
        run(&mut a, &disks, NOON + 301, NOON + 602, [1.0, 1.0]);
        w.job(a.due().unwrap());
        let before = std::fs::read_to_string(&file).unwrap();
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!((minutes(&got.recs).iter().map(|m| (m.0 - NOON) / 60).collect::<Vec<_>>(), got.damaged, a.error()), ((0..10).collect(), 0, None));
        // a file that already has lines: a write cut short leaves it exactly as it was
        run(&mut a, &disks, NOON + 602, NOON + 903, [1.0, 1.0]);
        w.short = Some(300);
        w.job(a.due().unwrap());
        assert!(a.error().is_some() && std::fs::read_to_string(&file).unwrap() == before);
        run(&mut a, &disks, NOON + 903, NOON + 1204, [1.0, 1.0]);
        w.job(a.due().unwrap());
        let got = load(&dir, NOON, NOON + 3600).unwrap();
        assert_eq!((minutes(&got.recs).iter().map(|m| (m.0 - NOON) / 60).collect::<Vec<_>>(), got.damaged, w.backlog.len()), ((0..20).collect(), 0, 0));
    }

    #[test]
    fn an_idle_stretch_is_zero_only_where_the_drive_reports() {
        let io = |t: i64, key: &str, ops: Option<f64>| Rec::Io { t: NOON + t, span: 60, key: key.into(), acc: Acc { secs: 60.0, bytes: [MB, 0], ops: [ops, ops.map(|_| 0.0)], lat_ms: [ops, None], busy_s: ops.map(|_| 1.0), queue_s: ops.map(|_| 1.0), ..Default::default() } };
        let temp = |t: i64, key: &str| Rec::Temp { t: NOON + t, key: key.into(), from: 0, to: 600, temp: None };
        // three drives watched for ten minutes with one busy minute at most: one whose line counts operations, one
        // whose line has none (the system doesn't count them for it), one with no line at all
        let recs = [temp(0, "key-a"), temp(0, "key-b"), temp(0, "key-c"), io(0, "key-a", Some(40.0)), io(0, "key-b", None)];
        let s = series(&recs, NOON, NOON + 600, 60);
        let idle = |key: &str| s.drives.iter().find(|d| d.key == key).unwrap().points[5].unwrap();
        // the first did nothing in its idle minutes, and that is a figure: 0 operations, 0 % busy, no response time
        let a = idle("key-a");
        assert_eq!((a.secs, a.bytes, a.ops, a.busy_s, a.queue_s, a.lat_ms), (60.0, [0, 0], [Some(0.0); 2], Some(0.0), Some(0.0), [None; 2]));
        assert_eq!((a.iops(0), a.busy_pct(), a.untimed(0), a.untimed(1), a.latency(0)), (Some(0.0), Some(0.0), false, false, None));
        // the others stay "not reported": nothing says the system counts their operations
        for key in ["key-b", "key-c"] {
            let p = idle(key);
            assert_eq!((p.secs, p.bytes, p.ops, p.busy_s, p.queue_s), (60.0, [0, 0], [None; 2], None, None), "{key}");
            assert!(p.untimed(0) && p.iops(0).is_none() && p.busy_pct().is_none(), "{key}");
        }
        // a drive idle for the whole range: the minute in the making, which the page adds to what it reads, says what
        // the drive reports even though it lies outside the range
        let mut live = recording(Path::new("unused"));
        run(&mut live, &[disk("sda", "key-d", "Hard drive")], NOON + 600, NOON + 630, [0.0, 0.0]);
        let mut recs = vec![temp(0, "key-d")];
        recs.extend(live.unsaved());
        let s = series(&recs, NOON, NOON + 600, 60);
        assert_eq!(s.drives[0].points.iter().map(|p| p.map(|a| (a.secs, a.ops, a.busy_s))).collect::<Vec<_>>(), vec![Some((60.0, [Some(0.0); 2], Some(0.0))); 10]);
    }

    #[test]
    fn the_busiest_programs_of_a_minute_are_kept_by_name() {
        let prog = |name: &str, r: u64, w: u64| Prog { name: name.into(), bytes: [r, w] };
        let pass = |list: Vec<Prog>| Pass { days: 90, procs_on: true, programs: Some(Programs { secs: 5.0, list, unreadable: 2, total: 9 }) };
        let disks = [disk("nvme0n1", "key-a", "NVMe SSD")];
        let mut a = recording(Path::new("unused"));
        run(&mut a, &disks, NOON, NOON + 2, [0.0, 0.0]);
        a.procs(pass(vec![prog("example-game", 40 << 20, 0), prog("example-launcher", 1 << 20, 30 << 20), prog("example-browser", 0, 5 << 20), prog("example-sync", 0, 1 << 20)]));
        a.procs(pass(vec![prog("example-game", 20 << 20, 0), prog("example-sync", 0, 6 << 20)]));
        assert_eq!(a.programs().map(|p| (p.list.len(), p.unreadable, p.total)), Some((2, 2, 9)), "the page shows the latest pass");
        run(&mut a, &disks, NOON + 2, NOON + 61, [0.0, 0.0]);
        let progs = |a: &Activity| a.pending.iter().filter_map(|r| if let Rec::Prog { t, name, bytes } = r { Some((*t - NOON, name.clone(), *bytes)) } else { None }).collect::<Vec<_>>();
        assert_eq!(progs(&a), [(0, "example-game".into(), [60 << 20, 0]), (0, "example-launcher".into(), [1 << 20, 30 << 20]), (0, "example-sync".into(), [0, 7 << 20])], "three, the busiest first");
        // a quiet minute (under 64 MB in all) leaves no line
        a.procs(pass(vec![prog("example-game", 10 << 20, 0), prog("example-sync", 0, 6 << 20)]));
        run(&mut a, &disks, NOON + 61, NOON + 121, [0.0, 0.0]);
        assert_eq!(progs(&a).len(), 3);
        // the switch for programs alone, or recording as a whole, off: nothing is kept and the page has no list
        a.procs(Pass { programs: pass(vec![prog("example-game", 900 << 20, 0)]).programs, days: 90, procs_on: false });
        assert!(a.programs().is_none() && !a.recording_programs() && a.recording());
        a.procs(Pass { programs: pass(vec![prog("example-game", 900 << 20, 0)]).programs, days: 0, procs_on: true });
        run(&mut a, &disks, NOON + 121, NOON + 181, [0.0, 0.0]);
        assert!(a.programs().is_none() && progs(&a).len() == 3);
        // a pass that didn't run (most samples) changes nothing
        a.procs(pass(vec![prog("example-game", 1, 0)]));
        a.procs(Pass { days: 90, procs_on: true, programs: None });
        assert_eq!(a.programs().map(|p| p.list.len()), Some(1));
        // a graph's range adds the minutes up
        let recs = [Rec::Prog { t: NOON, name: "b".into(), bytes: [5, 5] }, Rec::Prog { t: NOON + 60, name: "a".into(), bytes: [20, 0] }, Rec::Prog { t: NOON + 60, name: "b".into(), bytes: [1, 1] }, Rec::Prog { t: NOON + 600, name: "c".into(), bytes: [999, 0] }];
        assert_eq!(series(&recs, NOON, NOON + 120, 60).programs, [prog("a", 20, 0), prog("b", 6, 6)]);
    }

    #[test]
    fn a_graph_tells_idle_from_not_watching() {
        let io = |t: i64, key: &str, mb: u64| Rec::Io { t: NOON + t, span: 60, key: key.into(), acc: Acc { secs: 60.0, bytes: [mb * MB, 0], ..Default::default() } };
        let temp = |t: i64, key: &str, from: u32, to: u32| Rec::Temp { t: NOON + t, key: key.into(), from, to, temp: None };
        // Cinder watched from 0:02:30 to 0:20:00, with activity in two minutes; one more minute has a line but its
        // ten minutes were never saved (Cinder was closed first)
        let recs = [temp(0, "key-a", 150, 600), temp(600, "key-a", 0, 600), io(180, "key-a", 75), io(900, "key-a", 150), io(1500, "key-a", 30), io(180, "key-b", 1)];
        let s = series(&recs, NOON, NOON + 1800, 300);
        assert_eq!(s.drives.len(), 2);
        let a = &s.drives[0];
        assert_eq!(a.points.iter().map(|p| p.map(|a| (a.bytes[0] / MB, a.secs))).collect::<Vec<_>>(), [Some((75, 150.0)), Some((0, 300.0)), Some((0, 300.0)), Some((150, 300.0)), None, Some((30, 60.0))]);
        // rates are over the time watched: 75 MB in 150 s, 150 MB in 300 s, 30 MB in the one minute known
        assert_eq!(a.points.iter().map(|p| p.map(|a| a.rate(0))).collect::<Vec<_>>(), [Some(0.5), Some(0.0), Some(0.0), Some(0.5), None, Some(0.5)]);
        // lines outside the range are left out, a range of nothing has one empty point, and a drive with no point
        // in the range isn't listed
        assert_eq!(series(&recs, NOON + 3600, NOON + 7200, 600).drives.len(), 0);
        assert_eq!(points(NOON, NOON, 60), 1);
        assert_eq!(points(NOON, NOON + 3600, 5), 720);
        // what an `Acc` says of itself
        let acc = Acc { secs: 10.0, bytes: [20 * MB, 0], ops: [Some(40.0), Some(0.0)], lat_ms: [Some(100.0), None], busy_s: Some(2.5), ..Default::default() };
        assert_eq!((acc.rate(0), acc.iops(0), acc.iops(1), acc.latency(0), acc.latency(1), acc.untimed(0), acc.untimed(1), acc.busy_pct(), acc.active()), (2.0, Some(4.0), Some(0.0), Some(2.5), None, false, false, Some(25.0), true));
        // operations without a time (a counter Windows didn't give) and no operation counts at all are "not reported"
        let untimed = Acc { ops: [Some(5.0), None], ..acc };
        assert!(untimed.latency(0).is_some() && Acc { lat_ms: [None, None], ..untimed }.untimed(0) && untimed.untimed(1) && Acc::default().busy_pct().is_none() && !Acc::default().active());
    }

    #[test]
    fn windows_counters_become_a_drive_stat() {
        // 200 reads a second of 0.4 ms each, no writes, 25 % busy (75 % idle), 1.2 waiting
        let st = pdh_stat(200.0, 0.0, 0.0004, 0.0, 75.0, 1.2, Some([10, 20]));
        assert_eq!((st.r_iops, st.w_iops, st.r_ms, st.busy_pct, st.queue, st.read_bytes, st.write_bytes), (200.0, 0.0, 0.4, 25.0, 1.2, Some(10), Some(20)));
        assert!(st.w_ms.is_nan(), "no write ran: no response time, never 0 ms");
        // a counter Windows didn't give is NaN in, and "not reported" out
        let st = pdh_stat(f64::NAN, 5.0, 0.001, f64::NAN, f64::NAN, f64::NAN, None);
        assert!(st.r_iops.is_nan() && st.r_ms.is_nan() && st.w_ms.is_nan() && st.busy_pct.is_nan() && st.queue.is_nan() && st.read_bytes.is_none());
        assert_eq!(st.w_iops, 5.0);
        // idle time above 100 % (several volumes on one drive) is not a negative load
        assert_eq!((pdh_stat(1.0, 1.0, 0.0, 0.0, 180.0, 0.0, None).busy_pct, pdh_stat(1.0, 1.0, 0.0, 0.0, -5.0, 0.0, None).busy_pct), (0.0, 100.0));
        // DISK_PERFORMANCE: BytesRead and BytesWritten lead it
        let mut b = [0u8; 88];
        b[..8].copy_from_slice(&123_456_789_012i64.to_le_bytes());
        b[8..16].copy_from_slice(&42i64.to_le_bytes());
        assert_eq!(disk_performance(&b), Some([123_456_789_012, 42]));
        b[8..16].copy_from_slice(&(-1i64).to_le_bytes());
        assert_eq!((disk_performance(&b), disk_performance(&b[..12])), (None, None));
    }

    /// Made-up activity for the page's tests and the screenshots: `disks`' last hour in memory, ending at `now`, with
    /// a busy spell, a period of long response times on the first drive, and programs.
    pub fn demo(disks: &[Disk], now: i64) -> Activity {
        // the tests' own folder (settings.rs), which nothing here writes to: only a sampler's `due` would
        let mut a = recording(&crate::settings::storage_dir());
        for t in now - 3599..=now {
            let s = (now - t) as f32;
            // the first drive loads a game twenty minutes ago and answers slowly for a while; the others tick over
            let drives: Vec<([f32; 2], DiskStat)> = (0..disks.len()).map(|i| {
                let busy = i == 0 && (900.0..1500.0).contains(&s);
                let wave = 0.5 + 0.5 * (s / 37.0 + i as f32).sin();
                let io = if busy { [180.0 + 120.0 * wave, 4.0 + 6.0 * wave] } else if (t / 20 + i as i64) % 7 == 0 { [0.3 * wave, 1.5 + wave] } else { [0.0, 0.0] };
                let ms = if busy && (1000.0..1200.0).contains(&s) { [9.0 + 4.0 * wave, 1.2] } else { [0.15 + 0.1 * wave, 0.6 + 0.4 * wave] };
                stat(io, ms)
            }).collect();
            let mut smp = sample((t - now + 4000) as f64, &drives);
            smp.disk_temps = (0..disks.len()).map(|i| 38.0 + i as f32 * 3.0).collect();
            a.feed_at(&smp, &info(disks), t);
        }
        let prog = |name: &str, r: u64, w: u64| Prog { name: name.into(), bytes: [r, w] };
        a.programs = Some(Programs { secs: 5.0, list: vec![prog("example-game", 610 << 20, 12 << 20), prog("example-launcher", 4 << 20, 38 << 20), prog("example-browser", 0, 3 << 20)], unreadable: 37, total: 212 });
        a
    }

    /// Made-up saved lines for the same: `days` days up to `now` of a few busy hours each, with a period and programs.
    pub fn demo_recs(disks: &[Disk], now: i64, days: i64) -> Vec<Rec> {
        let mut out = Vec::new();
        for d in disks {
            out.push(Rec::Drive { t: now, key: d.key.clone(), model: d.model.clone(), size_gb: d.size_gb, kind: d.kind.into() });
        }
        for slot in (now - days * 86400).div_euclid(TEMP_S)..now.div_euclid(TEMP_S) {
            let t = slot * TEMP_S;
            let hour = t.div_euclid(3600).rem_euclid(24);
            // Cinder runs from the afternoon into the night
            if !(14..23).contains(&hour) {
                continue;
            }
            for (i, d) in disks.iter().enumerate() {
                out.push(Rec::Temp { t, key: d.key.clone(), from: 0, to: 600, temp: Some([37.0 + i as f32, 39.0 + i as f32, 43.0 + i as f32]) });
                let busy = i == 0 && (19..21).contains(&hour);
                for m in (0..10).filter(|m| busy || (slot + m + i as i64) % 9 == 0) {
                    let mb = if busy { 2400 + 600 * ((slot + m) % 5) as u64 } else { 30 + 10 * (m as u64 % 3) };
                    let ops = mb as f64 * 12.0;
                    out.push(Rec::Io { t: t + m * 60, span: 60, key: d.key.clone(), acc: Acc { secs: 60.0, bytes: [mb * MB, mb * MB / 6], ops: [Some(ops), Some(ops / 5.0)], lat_ms: [Some(ops * 0.3), Some(ops / 5.0 * 0.9)], busy_s: Some(if busy { 41.0 } else { 2.0 }), queue_s: Some(if busy { 70.0 } else { 1.0 }), peak: [mb as f32 / 30.0, mb as f32 / 200.0], peak_ms: [Some(if busy { 6.5 } else { 0.8 }), Some(2.0)] } });
                }
            }
            if hour == 19 && slot % 6 == 0 {
                out.push(Rec::Slow(Period { key: disks[0].key.clone(), write: false, start: t + 120, secs: 90, avg_ms: 11.5, peak_ms: 19.0, ops: 31_000, open: false }));
                out.push(Rec::Prog { t, name: "example-game".into(), bytes: [2300 * MB, 40 * MB] });
                out.push(Rec::Prog { t, name: "example-launcher".into(), bytes: [12 * MB, 310 * MB] });
            }
        }
        out
    }
}
