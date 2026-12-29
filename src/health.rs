//! Hardware health: what each drive says about itself (an NVMe drive's health log, a SATA drive's SMART data) and the
//! memory's error counts, read on a thread of its own every 10 minutes and on request, never by the window or under
//! the sampler's lock. A daily snapshot per drive (`settings::health_path`, keyed by `Disk::key`) gives the wear rate
//! and what changed since the last reading; `Control::health_alerts` says whether a problem is notified.
//!
//! The platform's readers are sys/linux/health.rs (UDisks2 over busctl, hwmon, EDAC) and sys/windows/health.rs (the
//! drive ioctls, SMBIOS, the event log); the decoders of what Windows hands over raw are here, so every platform's
//! tests run them. Nothing here ever asks a drive to do anything but answer: no self-test, no setting, no write.

use crate::sampler::{Control, Disk, Shared};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Seconds between readings (UDisks2 itself reads its drives every 10 minutes), and the age past which a reading is
/// called stale.
const EVERY_S: u64 = 600;
pub const STALE_S: u64 = 1800;
/// Snapshots kept per drive (one a day), and drives remembered.
const KEEP_DAYS: usize = 730;
const KEEP_DRIVES: usize = 32;
const VERSION: u32 = 1;

/// How a drive (or the memory) is doing, worst last. `Unknown` is "its own verdict couldn't be read": never shown
/// as good.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Good,
    #[default]
    Unknown,
    Attention,
    Critical,
}

/// Why health data is missing, each with the sentence the page shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Gap {
    #[default]
    None,
    /// The drive, its connection or this system doesn't give it (or the drive is asleep and isn't woken).
    Unsupported(String),
    /// The system gives it only to an account with more rights.
    Restricted(String),
    /// Asking went wrong.
    Failed(String),
}

impl Gap {
    /// The state's name and its sentence; None when nothing is missing.
    pub fn words(&self) -> Option<(&'static str, &str)> {
        match self {
            Gap::None => None,
            Gap::Unsupported(why) => Some(("Not available", why)),
            Gap::Restricted(why) => Some(("Needs more rights", why)),
            Gap::Failed(why) => Some(("Couldn't be read", why)),
        }
    }
}

/// One SMART attribute of a SATA drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attr {
    pub id: u8,
    /// The name the system gives it (UDisks2's "reallocated-sector-count"); empty where it gives none (Windows).
    pub name: String,
    /// The drive's own score now (higher is better), its worst so far, and the score it counts as failed at.
    pub value: Option<u32>,
    pub worst: Option<u32>,
    pub threshold: Option<u32>,
    /// The count behind the score, in `unit`: UDisks2's reading of the drive's raw value, or `ata_sector`'s (Windows).
    pub raw: Option<u64>,
    /// "" (a plain number), "sectors", "ms", "mK", or "?" where UDisks2 doesn't know what the number counts.
    pub unit: &'static str,
}

/// What attribute numbers usually stand for, and whether makers use the number for different things (the wear
/// figures: named as what they usually are, never turned into a percentage of life).
const ATTRS: [(u8, &str, bool); 18] = [
    (1, "Read error rate", true),
    (5, "Reallocated sectors", false),
    (9, "Power-on time", false),
    (12, "Power cycles", false),
    (177, "Wear leveling count", true),
    (187, "Reported uncorrectable errors", false),
    (188, "Command timeouts", false),
    (190, "Airflow temperature", false),
    (194, "Temperature", false),
    (196, "Reallocation events", false),
    (197, "Sectors waiting to be remapped", false),
    (198, "Unreadable sectors", false),
    (199, "Cable or port errors (CRC)", false),
    (202, "Percent lifetime remaining", true),
    (231, "SSD life left", true),
    (233, "Media wearout indicator", true),
    (241, "Total written", true),
    (242, "Total read", true),
];

impl Attr {
    /// "5 Reallocated sectors", "177 Wear leveling count (maker-specific)", "200 multi-zone-error-rate".
    pub fn label(&self) -> String {
        match ATTRS.iter().find(|a| a.0 == self.id) {
            Some((_, name, vendor)) => format!("{} {name}{}", self.id, if *vendor { " (maker-specific)" } else { "" }),
            None if self.name.is_empty() || self.name.starts_with("attribute-") => format!("{} (maker-specific)", self.id),
            None => format!("{} {}", self.id, self.name.replace('-', " ")),
        }
    }
}

/// What one drive reported, each field `None` (or empty) when it wasn't reported: the page says "Not reported" for
/// those and shows a number, 0 included, only for what was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// When the data was taken (unix seconds; for UDisks2's cached data, when UDisks2 read it). 0 = nothing was read.
    pub at: u64,
    /// Where it came from, to finish "read … from": "UDisks2", "Windows".
    pub source: &'static str,
    /// Why the drive's health data is missing.
    pub gap: Gap,
    /// What this source leaves out even when it answers.
    pub notes: Vec<String>,
    /// "NVMe SSD", "Hard drive"… where the reader learned it (Windows; Linux has it in `Disk::kind`).
    pub kind: &'static str,
    /// An NVMe drive's critical-warning bits (see `NVME_FLAGS`).
    pub nvme_warn: Option<u8>,
    /// A SATA drive's own verdict: it expects to fail.
    pub failing: Option<bool>,
    /// The kernel's alarm for the temperature warning bit, where the full log can't be read (Linux hwmon).
    pub temp_alarm: Option<bool>,
    /// °C: when read, the drive's own warning and critical limits, and its further sensors.
    pub temp_c: Option<f32>,
    pub warn_c: Option<f32>,
    pub crit_c: Option<f32>,
    pub sensors: Vec<f32>,
    /// Percent of spare storage left, the drive's limit for it, and percent of its rated lifetime used (can pass 100).
    pub spare: Option<u8>,
    pub spare_min: Option<u8>,
    pub used: Option<u8>,
    pub read_bytes: Option<u64>,
    pub written_bytes: Option<u64>,
    pub power_cycles: Option<u64>,
    pub power_on_h: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    /// Entries in the drive's error log: shown, never a warning (it counts refused commands too).
    pub error_log: Option<u64>,
    /// Minutes spent above the warning and the critical temperature.
    pub warm_min: Option<u64>,
    pub hot_min: Option<u64>,
    /// A SATA drive's reallocated and waiting sectors together.
    pub bad_sectors: Option<u64>,
    pub attrs: Vec<Attr>,
}

/// The NVMe critical-warning bits in order (bit 0 first): the level each raises, its name, and what it means and
/// what to do. Bit 1 is a threshold crossing, the others the drive's own failure flags.
pub const NVME_FLAGS: [(Verdict, &str, &str); 6] = [
    (Verdict::Critical, "Spare storage is running out", "The drive has used up its reserve of spare storage and can no longer replace worn-out areas. Back up what's on it now and replace it."),
    (Verdict::Attention, "Temperature outside its limits", "The drive is hotter (or colder) than its own limit right now. One that's too hot may slow down to protect itself: give it more airflow or a heatsink."),
    (Verdict::Critical, "Reliability is degraded", "The drive says it can no longer be relied on, because of storage or internal errors. Back up what's on it now and replace it."),
    (Verdict::Critical, "The drive is read-only", "The drive has stopped accepting writes to protect what's on it. Copy your files off it and replace it."),
    (Verdict::Critical, "Power-loss protection failed", "The drive's backup for data in flight has failed, so a power cut could lose recent writes. Back up what's on it and replace it."),
    (Verdict::Critical, "Persistent memory is read-only", "The drive's persistent memory region has become read-only or unreliable. Back up what's on it and replace it."),
];

/// One thing wrong with a drive: how serious, its name, and one sentence saying what it means and what to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub level: Verdict,
    pub title: &'static str,
    pub text: String,
}

/// Kelvin as the drives report it, in °C; 0 is "no such sensor".
pub fn kelvin(k: f64) -> Option<f32> {
    Some((k - 273.15) as f32).filter(|c| k != 0.0 && (-40.0..=150.0).contains(c))
}

/// Spare storage and its limit as reported. A drive that implements neither sends 0 and 0 with the warning bit
/// clear: that is "not reported", not an empty reserve.
pub fn spare(left: u8, min: u8, warn: u8) -> (Option<u8>, Option<u8>) {
    if left == 0 && min == 0 && warn & 1 == 0 { (None, None) } else { (Some(left), Some(min)) }
}

/// "Dec 12, 2026" for a day number (days since 1970).
pub fn date(day: u32) -> String {
    let (y, m, d) = crate::history::date_of(day as i64);
    format!("{} {d}, {y}", crate::history::MONTHS[m.clamp(1, 12) as usize - 1])
}

/// The day a Unix time falls on where local time is `offset` seconds ahead of it (see `history::clock`), as `date`
/// takes it.
pub fn day_of(unix: u64, offset: i64) -> u32 {
    (unix as i64 + offset).div_euclid(86400) as u32
}

/// "40 minutes", "5 hours", "3 days".
pub fn span(secs: u64) -> String {
    let (n, unit) = match secs {
        s if s < 2 * 3600 => (s / 60, "minute"),
        s if s < 2 * 86400 => (s / 3600, "hour"),
        s => (s / 86400, "day"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// A drive's health from what it reported, by the fixed rules:
/// - critical: an NVMe failure flag (critical-warning bits 0, 2, 3, 4, 5), or a SATA drive that says it is failing;
/// - attention: the temperature flag or alarm, spare at or under its limit, all of the rated lifetime used, data
///   errors, reallocated, waiting or unreadable sectors;
/// - good: none of those, and the drive's own verdict was read; unknown when it wasn't.
///
/// The error-log count and unsafe shutdowns are never warnings. `before` is the last earlier day's snapshot, for
/// "more than on …". The warnings come worst first.
pub fn judge(r: &Reading, before: Option<&Day>) -> (Verdict, Vec<Warning>) {
    let mut found: Vec<Warning> = Vec::new();
    let mut add = |level, title, text: String| found.push(Warning { level, title, text });
    let grew = |now: u64, then: Option<u64>| match (then, before) {
        (Some(then), Some(day)) if now > then => format!(", {} more than on {}", now - then, date(day.day)),
        _ => String::new(),
    };
    for (bit, (level, title, text)) in NVME_FLAGS.iter().enumerate() {
        // hwmon's alarm is bit 1 as the kernel passes it on, where the log itself can't be read
        if r.nvme_warn.is_some_and(|w| w & 1 << bit != 0) || (bit == 1 && r.nvme_warn.is_none() && r.temp_alarm == Some(true)) {
            add(*level, *title, text.to_string());
        }
    }
    if r.failing == Some(true) {
        add(Verdict::Critical, "The drive expects to fail", "The drive's own self-check (SMART) says it is failing. Back up what's on it now and replace it.".into());
    }
    if let (Some(left), Some(min)) = (r.spare, r.spare_min)
        && left <= min
        && r.nvme_warn.is_none_or(|w| w & 1 == 0)
    {
        add(Verdict::Attention, "Spare storage is at its limit", format!("{left}% of the drive's spare storage is left and its own limit is {min}%. Back up what's on it and plan to replace it."));
    }
    if let Some(used) = r.used.filter(|u| *u >= 100) {
        let pct = if used == 255 { "255% or more".into() } else { format!("{used}%") };
        add(Verdict::Attention, "Rated lifetime used up", format!("The drive has done {pct} of the writing it is rated for. That isn't a failure and many drives carry on for long, but keep a backup and plan a replacement."));
    }
    if let Some(n) = r.media_errors.filter(|n| *n > 0) {
        let more = grew(n, before.and_then(|d| d.media));
        add(Verdict::Attention, "Data errors", format!("Times the drive couldn't read back or store data correctly: {n}{more}. Files on it may be damaged: back it up, and replace it if the number keeps growing."));
    }
    // a count only where it is one: never a time, a temperature or a number of unknown meaning
    let sectors = |id: u8| r.attrs.iter().find(|a| a.id == id && matches!(a.unit, "" | "sectors")).and_then(|a| a.raw).filter(|n| *n > 0);
    let more = grew(r.bad_sectors.unwrap_or(0), before.and_then(|d| d.bad));
    // a snapshot keeps the replaced and the waiting sectors as one count, so what grew is said once, as that sum
    let mut both = more.strip_prefix(", ").map_or(String::new(), |more| format!(" (replaced and waiting together: {more})"));
    if let Some(n) = sectors(5) {
        add(Verdict::Attention, "Reallocated sectors", format!("Damaged areas the drive has replaced from its reserve: {n}{}. Back it up, and replace it if the number keeps growing.", std::mem::take(&mut both)));
    }
    if let Some(n) = sectors(197) {
        add(Verdict::Attention, "Sectors waiting to be remapped", format!("Areas the drive couldn't read and hasn't replaced yet: {n}{}. Files there may be unreadable: back up what you can and plan to replace it.", std::mem::take(&mut both)));
    }
    if let Some(n) = sectors(198) {
        add(Verdict::Attention, "Unreadable sectors", format!("Areas the drive's own scan found unreadable: {n}. Back up what you can and plan to replace it."));
    }
    // the system's own count of both, where it gives the attributes in a form that can't be counted
    if let Some(n) = r.bad_sectors.filter(|n| *n > 0 && sectors(5).is_none() && sectors(197).is_none()) {
        add(Verdict::Attention, "Bad sectors", format!("Damaged areas the drive has replaced or couldn't read: {n}{more}. Back it up, and replace it if the number keeps growing."));
    }
    found.sort_by_key(|w| std::cmp::Reverse(w.level));
    let own = r.nvme_warn.is_some() || r.failing.is_some();
    (found.first().map_or(if own { Verdict::Good } else { Verdict::Unknown }, |w| w.level), found)
}

/// Estimated years of rated lifetime left and the days it was judged over, from the percentage used and the rate
/// Cinder itself saw the drive written at: `Err` says why there's no estimate, `None` that the drive has no wear
/// figure at all. Rated endurance, not a failure date.
pub fn life_left(r: &Reading, days: &[Day], today: u32) -> Option<Result<(f32, u32), String>> {
    let used = r.used? as f64;
    if used >= 100.0 {
        return Some(Err("None: the drive has done all the writing it is rated for".into()));
    }
    if used < 3.0 {
        return Some(Err("No estimate yet: under 3% used is too little to judge a rate from".into()));
    }
    let Some(written) = r.written_bytes.filter(|w| *w > 0) else { return Some(Err("No estimate: the drive doesn't report how much was written to it".into())) };
    // the rate of the last half year, where Cinder has watched that long
    let first = days.iter().find(|d| d.written.is_some() && today.saturating_sub(d.day) <= 180);
    let (over, wrote) = first.map_or((0, 0), |d| (today.saturating_sub(d.day), written.saturating_sub(d.written.unwrap_or(written))));
    if over < 14 {
        return Some(Err(format!("No estimate yet: Cinder needs 14 days of its own readings and has {over}")));
    }
    if wrote == 0 {
        return Some(Err(format!("No estimate: nothing was written to it in the last {over} days")));
    }
    // what one percent of lifetime has cost in bytes so far, against the bytes a day seen lately
    let years = (100.0 - used) * (written as f64 / used) / (wrote as f64 / over as f64) / 365.25;
    Some(Ok((years as f32, over)))
}

/// SMBIOS's memory error-correction kinds by code (type 16, byte 6), in the words Linux's udev uses.
#[cfg(any(windows, test))]
pub const ECC_KINDS: [&str; 8] = ["", "Other", "Unknown", "None", "Parity", "Single-bit ECC", "Multi-bit ECC", "CRC"];

/// Whether a kind of memory corrects errors (parity and CRC only detect them); None when the firmware doesn't say.
pub fn ecc_of(kind: &str) -> Option<bool> {
    match kind {
        "Single-bit ECC" | "Multi-bit ECC" => Some(true),
        "None" | "Parity" | "CRC" => Some(false),
        _ => None,
    }
}

/// The memory's error counts as the system reports them now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Errors {
    pub corrected: u64,
    /// None where the system doesn't count them (Windows).
    pub uncorrected: Option<u64>,
    /// How far back the counts go, to follow them: "in the last 3 days", "in Windows' event log".
    pub span: String,
    /// The modules the system can tell apart: label, corrected, uncorrected.
    pub modules: Vec<(String, u64, u64)>,
    /// What the counters are counted from: Linux's start over at each boot (its boot id); empty on Windows, whose
    /// log outlives a restart.
    pub epoch: String,
    /// The record numbers of the log's entries (Windows, where `corrected` is only how many were read); None where
    /// the system counts the errors itself.
    pub records: Option<Vec<u64>>,
}

/// Whether the memory corrects errors, and its error counts. No counts is "not reported" with the reason in `gap`,
/// never zero.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    /// What the firmware says: error-correcting or not; None when it doesn't say.
    pub ecc: Option<bool>,
    /// The firmware's word for the kind ("Multi-bit ECC", "None"); empty when it gives none.
    pub ecc_kind: String,
    pub errors: Option<Errors>,
    /// Why there are no counts.
    pub gap: Gap,
}

impl Memory {
    pub fn verdict(&self) -> Verdict {
        match &self.errors {
            None => Verdict::Unknown,
            Some(e) if e.uncorrected.unwrap_or(0) > 0 => Verdict::Critical,
            Some(e) if e.corrected > 0 => Verdict::Attention,
            Some(_) => Verdict::Good,
        }
    }
}

/// One day's snapshot of a drive, kept across restarts: the wear rate and "more than on …" come from these.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Days since 1970 on this PC's calendar (UTC days before Cinder 1.0: at most one off).
    pub day: u32,
    pub used: Option<u8>,
    pub written: Option<u64>,
    pub media: Option<u64>,
    pub spare: Option<u8>,
    pub hours: Option<u64>,
    pub bad: Option<u64>,
}

/// A drive's saved past. `drive` is its `Disk::key` (blanked in report zips), never a serial number or a name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    pub drive: String,
    /// It was critical when last read: a drive is notified when it turns critical, not at every start.
    pub critical: bool,
    pub days: Vec<Day>,
}

/// The memory errors Cinder has seen across restarts: [corrected, uncorrected].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tally {
    pub epoch: String,
    pub last: [u64; 2],
    pub total: [u64; 2],
    /// When the tally began (unix seconds); 0 = no count was ever read.
    pub since: u64,
    /// When corrected errors were last notified (unix seconds; 0 = never), and how many have come since: they are
    /// told at most once a day, however often a module logs one.
    pub alerted: u64,
    pub unsaid: u64,
    /// The highest record number seen in Windows' log; 0 = none yet.
    pub newest: u64,
}

impl Tally {
    /// Takes in what the system counts now and gives how many of those are new.
    pub fn add(&mut self, e: &Errors, at: u64) -> [u64; 2] {
        let now = [e.corrected, e.uncorrected.unwrap_or(0)];
        let new = if let Some(records) = &e.records {
            // Windows' log drops its oldest entries and only so many are read, so their number tells nothing: an
            // entry is new when it's numbered above the last one seen
            let newest = records.iter().copied().max().unwrap_or(self.newest);
            let new = if newest < self.newest {
                now[0] // the log was cleared and its numbering started over
            } else if self.newest == 0 && self.last[0] > 0 {
                now[0].saturating_sub(self.last[0]) // a tally from before Cinder kept the number
            } else {
                records.iter().filter(|n| **n > self.newest).count() as u64
            };
            self.newest = newest;
            [new, 0]
        } else if self.since == 0 || self.epoch != e.epoch || now[0] < self.last[0] || now[1] < self.last[1] {
            now // a first look, a new boot, or counters that were reset: everything they show is new
        } else {
            [now[0] - self.last[0], now[1] - self.last[1]]
        };
        if self.since == 0 {
            self.since = at;
        }
        (self.epoch, self.last) = (e.epoch.clone(), now);
        self.total = [self.total[0].saturating_add(new[0]), self.total[1].saturating_add(new[1])];
        new
    }
}

#[derive(Serialize)]
struct Saved<'a> {
    version: u32,
    drives: &'a [Past],
    memory: &'a Tally,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Loaded {
    version: u32,
    drives: Vec<serde_json::Value>, // one by one: a bad entry costs only itself
    memory: Tally,
}

/// drive-health.json: every drive's daily snapshots and the memory tally. The default keeps it in memory only.
#[derive(Clone, Default)]
pub struct Store {
    pub drives: Vec<Past>,
    pub memory: Tally,
    pub load_error: Option<String>,
    pub save_error: Option<String>,
    path: Option<PathBuf>,
}

impl Store {
    pub fn load_from(path: PathBuf) -> Self {
        let read = || -> Result<Loaded, String> {
            let Some(bytes) = crate::settings::read_saved(&path, 4 << 20)? else { return Ok(Loaded::default()) };
            let file: Loaded = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if file.version > VERSION { Err(format!("it was written by a newer Cinder (format {})", file.version)) } else { Ok(file) }
        };
        let aside = path.with_extension("bad.json");
        let kept = |done: bool| if done { format!(" The old file was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
        match read() {
            Ok(file) => {
                let n = file.drives.len();
                let mut drives: Vec<Past> = file.drives.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
                let unread = n - drives.len();
                // nothing a hand-edited file holds may upset the page: days in order, one each, bounded
                drives.retain(|d: &Past| !d.drive.is_empty() && d.drive.len() <= 64);
                for d in &mut drives {
                    d.days.sort_by_key(|x| x.day);
                    d.days.dedup_by_key(|x| x.day);
                    d.days.drain(..d.days.len().saturating_sub(KEEP_DAYS));
                }
                drives.truncate(KEEP_DRIVES);
                let (load_error, keep) = if unread == 0 {
                    (None, true)
                } else {
                    let copied = crate::settings::set_aside(&path, &aside, std::fs::copy);
                    crate::diag::log(&format!("drive health: {unread} drives' saved history unreadable"));
                    (Some(format!("{unread} drives' saved health history couldn't be read and is left out.{}", kept(copied))), copied)
                };
                Store { drives, memory: file.memory, load_error, save_error: None, path: keep.then_some(path) }
            }
            Err(e) => {
                let moved = crate::settings::set_aside(&path, &aside, std::fs::rename);
                crate::diag::log(&format!("drive health: saved history unreadable ({e})"));
                Store { load_error: Some(format!("The saved drive health history couldn't be read ({e}), so wear over time starts again from today.{}", kept(moved))), path: moved.then_some(path), ..Default::default() }
            }
        }
    }

    /// Writes the file. Called on the health thread with no lock held.
    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        let done = serde_json::to_vec(&Saved { version: VERSION, drives: &self.drives, memory: &self.memory }).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(path, &b).map_err(|e| e.to_string()));
        self.save_error = done.err().map(|e| format!("The drive health history couldn't be saved: {e}"));
    }

    /// A drive's saved past, made when it's new (the longest-unseen one goes when there are too many).
    fn past(&mut self, key: &str) -> &mut Past {
        if let Some(i) = self.drives.iter().position(|d| d.drive == key) {
            return &mut self.drives[i];
        }
        if self.drives.len() >= KEEP_DRIVES
            && let Some(oldest) = (0..self.drives.len()).min_by_key(|i| self.drives[*i].days.last().map_or(0, |d| d.day))
        {
            self.drives.remove(oldest);
        }
        self.drives.push(Past { drive: key.to_string(), ..Default::default() });
        self.drives.last_mut().unwrap()
    }

    /// Keeps a day's first reading of a drive as that day's snapshot; true when one was added.
    fn record(&mut self, key: &str, r: &Reading, day: u32) -> bool {
        // Dec 1, 2026: Cinder 1.0 is newer, so an earlier date can't be right
        const OLDEST: u32 = 20_788;
        // days saved while the clock ran ahead go. Only a few, though: a clock that fell back leaves the whole real
        // past ahead of it, and that stays (as it does when today's date can't be right at all). More than that stay
        // in the file until they come, and the page isn't given them.
        // shortcut: the two can't be told apart for 3 days or fewer, so a clock set back that little loses them
        if day >= OLDEST
            && let Some(past) = self.drives.iter_mut().find(|d| d.drive == key)
            && past.days.iter().filter(|d| d.day > day + 1).count() <= 3
        {
            past.days.retain(|d| d.day <= day + 1);
        }
        let snap = Day { day, used: r.used, written: r.written_bytes, media: r.media_errors, spare: r.spare, hours: r.power_on_h, bad: r.bad_sectors };
        // a drive that reports none of these leaves no empty days behind. Nor does one that gave only its hours, which
        // nothing shows: the day waits for a reading with the rest
        if snap == (Day { day, hours: snap.hours, ..Default::default() }) {
            return false;
        }
        let days = &mut self.past(key).days;
        match days.binary_search_by_key(&day, |d| d.day) {
            Ok(_) => false,
            // a clock that fell back to long ago adds nothing. A date that can be right does, even before everything
            // saved: Cinder's first days here may have been the ones with the wrong date
            Err(0) if !days.is_empty() && day < OLDEST => false,
            Err(i) => {
                days.insert(i, snap);
                days.drain(..days.len().saturating_sub(KEEP_DAYS));
                true
            }
        }
    }
}

/// One drive on the Health page: which it is (model, size, kind and the system's name for it: never a serial
/// number), what it reported, and what that adds up to.
#[derive(Clone, Debug, Default)]
pub struct Drive {
    pub key: String,
    pub name: String,
    pub model: String,
    pub size_gb: f32,
    pub kind: String,
    pub reading: Reading,
    pub verdict: Verdict,
    pub warnings: Vec<Warning>,
    /// Its saved daily snapshots, oldest first.
    pub days: Vec<Day>,
}

/// The latest readings (`Shared::health`), for the Health page. The default is "nothing read yet", which the page
/// says as that: never as "no problems".
#[derive(Clone, Default)]
pub struct Health {
    pub drives: Vec<Drive>,
    pub memory: Memory,
    pub tally: Tally,
    /// When the last pass ended (unix seconds); 0 = none has yet.
    pub read_at: u64,
    /// A pass is running now.
    pub busy: bool,
    /// The saved history couldn't be read or written.
    pub problems: Vec<String>,
}

impl Health {
    /// The worst of what was read, when it's a problem: for a warning mark on the sidebar's Health entry.
    pub fn alarm(&self) -> Option<Verdict> {
        self.drives.iter().map(|d| d.verdict).chain([self.memory.verdict()]).max().filter(|v| *v >= Verdict::Attention)
    }
}

const ASLEEP: &str = "Not read: this drive is asleep (or the system won't say whether it is), and Cinder never wakes a drive to read it. Press Refresh while the drive is in use.";

/// What a pass's readings add up to. `readings` are in `disks` order; `None` is a drive that wasn't asked (a hard
/// drive that's asleep, or that is only read at the start, when it's new and on request), which keeps the reading it had in
/// `before`. `today` is the day here, where local time is `offset` seconds ahead of Unix time. Gives the drives for the
/// page, the notifications to raise (title, body) and whether the store changed.
fn digest(disks: &[Disk], readings: Vec<Option<Reading>>, before: &[Drive], store: &mut Store, today: u32, offset: i64) -> (Vec<Drive>, Vec<(String, String)>, bool) {
    let (mut alerts, mut changed) = (Vec::new(), false);
    let drives = disks.iter().zip(readings.into_iter().chain(std::iter::repeat(None))).map(|(d, read)| {
        // an older reading (kept from before, or one UDisks2 took before the drive went to sleep) says nothing about
        // today: saved as today's it would date what grew to a day the drive wasn't read
        let fresh = read.as_ref().is_some_and(|r| r.at == 0 || day_of(r.at, offset) == today);
        // (a failed one isn't kept: a drive that wasn't asked this time was found, and is asleep)
        let reading = read.or_else(|| before.iter().find(|b| b.key == d.key && !matches!(b.reading.gap, Gap::Failed(_))).map(|b| b.reading.clone())).unwrap_or_else(|| Reading { gap: Gap::Unsupported(ASLEEP.into()), ..Default::default() });
        let name = if d.model.is_empty() { d.name.clone() } else { d.model.clone() };
        // first, so that a day the clock wrongly ran ahead to is gone before anything is compared with it
        changed |= fresh && store.record(&d.key, &reading, today);
        let past = store.past(&d.key);
        // never a day that hasn't come (one ahead can be a UTC day from before Cinder 1.0)
        let days: Vec<Day> = past.days.iter().filter(|x| x.day <= today + 1).cloned().collect();
        // against the last earlier day's snapshot, so what grew today reads as grown all day
        let (verdict, warnings) = judge(&reading, days.iter().rev().find(|x| x.day < today).or(days.last()));
        // a drive whose own verdict couldn't be read hasn't stopped being critical, whatever else is known of it
        let own = reading.nvme_warn.is_some() || reading.failing.is_some();
        if own && past.critical != (verdict == Verdict::Critical) {
            (past.critical, changed) = (verdict == Verdict::Critical, true);
            if let Some(worst) = warnings.first().filter(|_| past.critical) {
                alerts.push((format!("{name}: {}", worst.title), worst.text.clone()));
            }
        }
        let kind = if reading.kind.is_empty() { d.kind } else { reading.kind };
        Drive { key: d.key.clone(), name: d.name.clone(), model: d.model.clone(), size_gb: d.size_gb, kind: kind.into(), verdict, warnings, days, reading }
    }).collect();
    (drives, alerts, changed)
}

/// Adds the memory's counts to the tally kept across restarts: the notification for new errors, if there is one
/// to raise (title, body, urgent), and whether the store changed. An error the memory couldn't correct is told at
/// once and urgently; corrected ones, which lost nothing, at most once a day and without urgency.
fn count(memory: &Memory, store: &mut Store, at: u64) -> (Option<(String, String, bool)>, bool) {
    let Some(e) = &memory.errors else { return (None, false) };
    let before = store.memory.clone();
    let [ce, ue] = store.memory.add(e, at);
    let t = &mut store.memory;
    // what Windows' log already held at Cinder's first look is old news: shown on the page, not notified as new
    let old = before.since == 0 && e.records.is_some();
    if !old {
        t.unsaid = t.unsaid.saturating_add(ce);
    }
    let alert = if old {
        None
    } else if ue > 0 {
        Some(("Memory error".to_string(), format!("This PC's memory reported {ue} new error{} it couldn't correct. Data may have been damaged: test the memory and replace the faulty module.", if ue == 1 { "" } else { "s" }), true))
    } else if ce > 0 && (t.alerted == 0 || at.abs_diff(t.alerted) >= 86400) {
        let n = std::mem::take(&mut t.unsaid);
        t.alerted = at;
        Some(("Memory error corrected".to_string(), format!("This PC's memory corrected {n} new error{}. Nothing was lost, but a module may be starting to fail: see Cinder's Health page.", if n == 1 { "" } else { "s" }), false))
    } else {
        None
    };
    (alert, store.memory != before)
}

static REFRESH: AtomicBool = AtomicBool::new(false);

/// Asks the health thread to read everything again now (the page's Refresh button). It re-reads what the system
/// has; it never tells a drive or UDisks2 to take a fresh measurement.
pub fn refresh() {
    REFRESH.store(true, Relaxed);
    wake();
}

/// The health thread, once it runs.
static WORKER: OnceLock<std::thread::Thread> = OnceLock::new();

/// Has the health thread look at once whether there is something to read: the sampler found the drives again.
pub fn wake() {
    if let Some(worker) = WORKER.get() {
        worker.unpark();
    }
}

/// How long the health thread waits before it looks again whether a reading is `due`, `read` being the time since the
/// last one. Until the first, the sampler may find the drives at any moment. A minute at most: on Windows a wait
/// doesn't count the time the PC slept, and the readings are old when it wakes.
fn next_wait(read: Option<Duration>) -> Duration {
    read.map_or(Duration::from_millis(500), |ago| Duration::from_secs(EVERY_S).saturating_sub(ago).min(Duration::from_secs(60)))
}

/// Whether to read now: asked for, never done, long enough ago, or this PC's drives are no longer the ones on the page.
fn due(asked: bool, read: Option<Duration>, disks: &[Disk], drives: &[Drive]) -> bool {
    asked || read.is_none_or(|ago| ago >= Duration::from_secs(EVERY_S)) || !disks.iter().map(|d| (&d.key, &d.name)).eq(drives.iter().map(|d| (&d.key, &d.name)))
}

/// Starts the health thread beside the sampler: it reads every 10 minutes, on request and when a drive comes or goes,
/// and stores what it reads in `Shared::health` under a short lock.
pub fn spawn(shared: Arc<Mutex<Shared>>, ctl: Arc<Control>) {
    let run = move || {
        let mut store = Store::load_from(crate::settings::health_path());
        let mut read: Option<Instant> = None;
        let (mut battery, mut crashes) = (crate::battery::Watch::load(), crate::crashes::Watch::load());
        let _ = WORKER.set(std::thread::current());
        loop {
            // (a `wake` that comes while a reading runs ends the next wait)
            std::thread::park_timeout(next_wait(read.map(|t| t.elapsed())).min(battery.wait().max(Duration::from_millis(500))));
            let asked = REFRESH.swap(false, Relaxed);
            // (each keeps its own time)
            battery.pass(&shared, asked);
            crashes.pass(&shared, asked);
            let look = || {
                let g = shared.lock().unwrap();
                due(asked, read.map(|t| t.elapsed()), &g.info.disks, &g.health.drives)
            };
            if !look() {
                continue;
            }
            // hard drives are asked at the start, on request and when they're new only (see sys/windows/health.rs)
            if pass(&shared, &ctl, &mut store, asked || read.is_none()) {
                read = Some(Instant::now());
            } else {
                REFRESH.fetch_or(asked, Relaxed); // the sampler hasn't found the drives yet
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("health".into()).spawn(run) {
        crate::diag::log(&format!("drive health: the reader couldn't start ({e})"));
    }
}

/// Which of `disks` may be asked even if they spin: all of them when that was `asked` for, else the ones that weren't
/// there at the last reading (`before`), or that it couldn't read (Windows had given the drive another number, and the
/// page says that Cinder looks again). A drive just plugged in is spinning anyway; the others' sleep timers run on.
fn ask(disks: &[Disk], before: &[Drive], asked: bool) -> Vec<bool> {
    disks.iter().map(|d| asked || !before.iter().any(|b| b.key == d.key && !matches!(b.reading.gap, Gap::Failed(_)))).collect()
}

/// One reading of every drive and the memory, as the health thread takes it: the day's snapshots go to `store`'s
/// file, the notifications are raised, and the page's copy in `Shared::health` is replaced. `asked` also reads the
/// hard drives; without it only those that weren't there or failed at the last reading. False when the sampler hasn't
/// found the drives yet: nothing was read.
fn pass(shared: &Mutex<Shared>, ctl: &Control, store: &mut Store, asked: bool) -> bool {
    // under the lock the window draws under: copies only
    let (disks, before) = {
        let mut g = shared.lock().unwrap();
        if g.hist.is_empty() {
            return false;
        }
        g.health.busy = true;
        (g.info.disks.clone(), g.health.drives.clone())
    };
    let readings = crate::sys::health::drives(&disks, &ask(&disks, &before, asked));
    let memory = crate::sys::health::memory();
    let (now, offset) = crate::history::clock();
    let (drives, alerts, changed) = digest(&disks, readings, &before, store, day_of(now, offset), offset);
    let (alert, counted) = count(&memory, store, now);
    let problems = settle(store, changed || counted, crate::drivekey::temporary());
    if ctl.health_alerts.load(Relaxed) {
        for (title, body) in &alerts {
            crate::sys::notify(title, body, true);
        }
        if let Some((title, body, urgent)) = &alert {
            crate::sys::notify(title, body, *urgent);
        }
    }
    let mut g = shared.lock().unwrap();
    let h = &mut g.health;
    (h.drives, h.memory, h.tally, h.read_at, h.busy) = (drives, memory, store.memory.clone(), now, false);
    h.problems = problems;
    true
}

/// Saves what a reading `added`, and gives what the page says is wrong with the saved history. `temporary` drive keys
/// (`drivekey::temporary`) match nothing that is saved: kept, each start's would push out the drives' real history.
fn settle(store: &mut Store, added: bool, temporary: Option<&str>) -> Vec<String> {
    if added && temporary.is_none() {
        store.save();
    }
    let lost = temporary.map(|what| format!("Cinder can't {what} {}, so it can't tell which saved history belongs to which drive. Nothing on this page is saved until your account can {what} that file and Cinder is restarted.", crate::settings::drive_salt_path().display()));
    store.load_error.iter().chain(&store.save_error).cloned().chain(lost).collect()
}

/// An NVMe drive's health log (log page 2, 512 bytes, little-endian) as Windows hands it over raw. None for an
/// answer without data: a driver that answers with zeros reports 0 kelvin, which no drive is at.
#[cfg(any(windows, test))]
pub fn nvme_log(b: &[u8]) -> Option<Reading> {
    let b = b.get(..512)?;
    let short = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as f64;
    let long = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap_or_default()) as u64;
    // 16-byte counters: one too big to hold is the most that fits, never a wrapped number
    let big = |o: usize| u64::try_from(u128::from_le_bytes(b[o..o + 16].try_into().unwrap_or_default())).unwrap_or(u64::MAX);
    let temp_c = kelvin(short(1))?;
    let (spare, spare_min) = spare(b[3], b[4], b[0]);
    Some(Reading {
        nvme_warn: Some(b[0]),
        temp_c: Some(temp_c),
        spare,
        spare_min,
        used: Some(b[5]),
        // counted in units of 1000 blocks of 512 bytes
        read_bytes: Some(big(32).saturating_mul(512_000)),
        written_bytes: Some(big(48).saturating_mul(512_000)),
        power_cycles: Some(big(112)),
        power_on_h: Some(big(128)),
        unsafe_shutdowns: Some(big(144)),
        media_errors: Some(big(160)),
        error_log: Some(big(176)),
        warm_min: Some(long(192)),
        hot_min: Some(long(196)),
        sensors: (0..8).filter_map(|i| kelvin(short(200 + 2 * i))).collect(),
        ..Default::default()
    })
}

/// The 560 bytes that ask Windows for that log through IOCTL_STORAGE_QUERY_PROPERTY: a STORAGE_PROPERTY_QUERY for
/// StorageDeviceProtocolSpecificProperty (50), whose STORAGE_PROTOCOL_SPECIFIC_DATA from byte 8 asks protocol NVMe
/// (3) for a log page (data type 2), page 2, 512 bytes placed 40 bytes on. The answer comes back in the same shape.
#[cfg(any(windows, test))]
pub fn nvme_query() -> [u8; 560] {
    let mut q = [0u8; 560];
    for (at, v) in [(0, 50u32), (8, 3), (12, 2), (16, 2), (24, 40), (28, 512)] {
        q[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    q
}

/// The log in Windows' answer to `nvme_query`: where ProtocolDataOffset (from byte 8) says it is.
#[cfg(any(windows, test))]
pub fn nvme_reply(b: &[u8]) -> Option<Reading> {
    let at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap_or_default()) as usize);
    let (off, len) = (at(24)?, at(28)?);
    if off < 40 || len < 512 {
        return None;
    }
    nvme_log(b.get(8 + off..)?)
}

/// A SATA drive's attributes from its SMART data sector (512 bytes: 30 entries of 12 from byte 2, each the id, two
/// flag bytes, the score, the worst score and six raw bytes). None when the bytes don't add up to 0 as a SMART
/// sector's do: a drive that isn't SATA fills them its own way. The six raw bytes are one number for most
/// attributes; where drives commonly pack other figures above the count, only the count is taken, as smartmontools
/// reads them: the low 16 bits of reallocated sectors, command timeouts and reallocation events, the low 32 of
/// power-on hours and power cycles, the low byte of the two temperatures (their lowest and highest sit above it).
#[cfg(any(windows, test))]
pub fn ata_sector(b: &[u8]) -> Option<Vec<Attr>> {
    let b = b.get(..512)?;
    if b.iter().fold(0u8, |sum, x| sum.wrapping_add(*x)) != 0 || b.iter().all(|x| *x == 0) {
        return None;
    }
    let attr = |e: &[u8; 12]| {
        let mut raw = [0u8; 8];
        raw[..6].copy_from_slice(&e[5..11]);
        let raw = u64::from_le_bytes(raw);
        let (raw, unit) = match e[0] {
            5 | 188 | 196 => (raw & 0xFFFF, ""),
            9 => ((raw & 0xFFFF_FFFF) * 3_600_000, "ms"),
            12 => (raw & 0xFFFF_FFFF, ""),
            // a temperature's first raw byte is the °C now and the rest its lowest and highest, as every SMART tool
            // reads these two; a first byte that can't be a temperature leaves the number as the drive gave it
            190 | 194 if (1..=125).contains(&(raw & 0xFF)) => ((raw & 0xFF) * 1000 + 273_150, "mK"),
            _ => (raw, ""),
        };
        Attr { id: e[0], value: Some(e[3] as u32), worst: Some(e[4] as u32), raw: Some(raw), unit, ..Default::default() }
    };
    Some(b[2..362].as_chunks::<12>().0.iter().filter(|e| e[0] != 0).map(attr).collect())
}

/// Windows' answer to IOCTL_STORAGE_PREDICT_FAILURE (a STORAGE_PREDICT_FAILURE: the verdict, then the drive's SMART
/// data sector): the drive's own verdict and its attributes. Only what is a plain count everywhere is lifted out
/// of the attributes (power cycles, bad sectors); the rest stays in the table under its usual name.
#[cfg(any(windows, test))]
pub fn predict_failure(b: &[u8]) -> Option<Reading> {
    let failing = u32::from_le_bytes(b.get(..4)?.try_into().ok()?) != 0;
    let attrs = b.get(4..).and_then(ata_sector);
    let raw = |id: u8| attrs.as_ref()?.iter().find(|a| a.id == id)?.raw;
    let mut notes = vec!["Windows shows the limits a SATA drive sets for its attributes only to administrators, so they're left out. The drive's own verdict already takes them into account.".to_string()];
    if attrs.is_none() {
        notes.push("This drive's attribute table couldn't be read, so only its own verdict is shown.".into());
    }
    let bad_sectors = match (raw(5), raw(197)) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0).saturating_add(b.unwrap_or(0))),
    };
    Some(Reading { failing: Some(failing), power_cycles: raw(12), bad_sectors, attrs: attrs.unwrap_or_default(), notes, ..Default::default() })
}

/// For a SATA drive Windows has no temperature for: the one in the drive's own attribute table (194, else the
/// airflow one, 190), which `ata_sector` reads as a temperature only where it can be one (1 to 125 °C). The notes
/// say where the figure is from. Never for an NVMe drive, whose health log has its own.
#[cfg(any(windows, test))]
pub fn attr_temp(r: &mut Reading) {
    if r.temp_c.is_some() {
        return;
    }
    let found = [194, 190].iter().find_map(|id| r.attrs.iter().find(|a| a.id == *id && a.unit == "mK").and_then(|a| Some((a.id, a.raw?))));
    if let Some((id, mk)) = found {
        r.temp_c = Some((mk as f32 - 273_150.0) / 1000.0);
        r.notes.push(format!("The temperature shown is the drive's own SMART attribute {id}, as it was when its health was read: Cinder has no temperature from Windows for this drive."));
    }
}

/// A STORAGE_TEMPERATURE_DATA_DESCRIPTOR's temperature now and the drive's warning and critical limits, in °C: the
/// critical limit (i16 at byte 8), the warning limit (at 10), how many readings follow (at 12) and the first one's
/// temperature (at 26). A limit outside 40 to 110 is a drive that didn't fill it in.
#[cfg(any(windows, test))]
pub fn win_temps(b: &[u8]) -> [Option<f32>; 3] {
    let at = |o: usize| b.get(o..o + 2).map_or(0.0, |x| i16::from_le_bytes([x[0], x[1]]) as f32);
    let limit = |o: usize| Some(at(o)).filter(|t| (40.0..=110.0).contains(t));
    [Some(at(26)).filter(|t| at(12) > 0.0 && (1.0..=150.0).contains(t)), limit(10), limit(8)]
}

/// The record number of each event `wevtutil … /f:xml` printed (0 for one without a number: it still counts as an
/// event, never as a new one).
#[cfg(any(windows, test))]
pub fn whea_records(xml: &str) -> Vec<u64> {
    xml.split("<Event xmlns").skip(1).map(|e| e.split_once("<EventRecordID>").and_then(|(_, n)| n.split('<').next()?.trim().parse().ok()).unwrap_or(0)).collect()
}

/// Whether Windows may be asked for a drive's health now. Asking a hard drive sends it a command, which wakes a
/// sleeping one and restarts its sleep timer, so a spinning drive is asked only at Cinder's start, when it's plugged in
/// and on Refresh (`asked`), and only when Windows says it is awake; when Windows won't say (`None`), it's left alone.
#[cfg(any(windows, test))]
pub fn may_ask(spins: bool, asked: bool, awake: Option<bool>) -> bool {
    !spins || (asked && awake == Some(true))
}

/// Whether a drive is treated as a spinning one: it says it is, or Windows got no answer at all (`answered`) from
/// a drive on USB or a bus it can't name (STORAGE_BUS_TYPE 7, 0), where an enclosure may be hiding a hard drive.
#[cfg(any(windows, test))]
pub fn may_spin(spins: bool, answered: bool, bus: u32) -> bool {
    spins || (!answered && matches!(bus, 0 | 7))
}

/// Windows' memory picture: the firmware's error-correction code (SMBIOS, see `ECC_KINDS`) and the corrected-memory-
/// error events its log holds, by record number (at most `cap`, the most that were asked for). With no events and
/// memory that isn't known to correct errors, "none logged" can't be told from "not reported", so no count is given.
#[cfg(any(windows, test))]
pub fn windows_memory(code: Option<u8>, events: Result<Vec<u64>, Gap>, cap: u64) -> Memory {
    let ecc_kind = code.and_then(|c| ECC_KINDS.get(c as usize)).copied().unwrap_or("").to_string();
    let ecc = ecc_of(&ecc_kind);
    let (errors, gap) = match events {
        Err(gap) => (None, gap),
        Ok(r) if r.is_empty() && ecc == Some(false) => (None, Gap::Unsupported("Not reported on this PC: its memory isn't error-correcting, so nothing counts its errors.".into())),
        Ok(r) if r.is_empty() && ecc.is_none() => (None, Gap::Unsupported("Not reported on this PC: Windows has logged no memory errors, but the firmware doesn't say whether the memory is error-correcting, so that may only mean nothing counts them.".into())),
        // an error Windows can't correct stops the PC rather than being counted
        Ok(r) => (Some(Errors { corrected: r.len() as u64, uncorrected: None, span: if r.len() as u64 >= cap { format!("among the newest {cap} entries of Windows' event log") } else { "in Windows' event log".into() }, records: Some(r), ..Default::default() }), Gap::None),
    };
    Memory { ecc, ecc_kind, errors, gap }
}

/// Made-up readings for the page's tests and the screenshots: a healthy drive, a worn one with warnings, a failing
/// SATA drive, a hard drive that reports nothing, and error-correcting memory with a corrected error. `now` is the
/// time they were "read" at.
#[cfg(test)]
pub fn demo(now: u64) -> Health {
    let today = (now / 86400) as u32;
    let nvme = |used: u8, written: u64| Reading {
        at: now - 240,
        source: "UDisks2",
        nvme_warn: Some(0),
        temp_c: Some(41.0),
        warn_c: Some(82.0),
        crit_c: Some(85.0),
        sensors: vec![41.0, 47.0],
        spare: Some(100),
        spare_min: Some(10),
        used: Some(used),
        read_bytes: Some(written * 3),
        written_bytes: Some(written),
        power_cycles: Some(812),
        power_on_h: Some(6120),
        unsafe_shutdowns: Some(14),
        media_errors: Some(0),
        error_log: Some(318),
        warm_min: Some(0),
        hot_min: Some(0),
        ..Default::default()
    };
    // a drive watched for 60 days, written to steadily
    let days = |used: u8, written: u64, per_day: u64| (0..60u32).rev().step_by(3).map(|ago| Day { day: today - ago, used: Some(used - (ago / 30) as u8), written: Some(written - ago as u64 * per_day), media: Some(0), spare: Some(100), hours: Some(6120 - ago as u64 * 8), bad: None }).collect::<Vec<Day>>();
    let attr = |id: u8, name: &str, value: u32, raw: u64, unit: &'static str| Attr { id, name: name.into(), value: Some(value), worst: Some(value), threshold: Some(10), raw: Some(raw), unit };
    let worn = Reading { nvme_warn: Some(0), spare: Some(8), media_errors: Some(3), temp_c: Some(52.0), ..nvme(64, 512_000_000_000_000) };
    let sata = Reading {
        at: now - 240,
        source: "UDisks2",
        failing: Some(true),
        temp_c: Some(36.0),
        power_on_h: Some(21_300),
        power_cycles: Some(2140),
        bad_sectors: Some(72),
        attrs: vec![attr(5, "reallocated-sector-count", 1, 64, "sectors"), attr(9, "power-on-hours", 71, 76_680_000_000, "ms"), attr(12, "power-cycle-count", 98, 2140, ""), attr(177, "wear-leveling-count", 62, 0, ""), attr(197, "current-pending-sector", 100, 8, "sectors"), attr(241, "total-lbas-written", 99, 0, "")],
        ..Default::default()
    };
    let hdd = Reading { gap: Gap::Unsupported("The system's UDisks2 service has no health data for this kind of drive (USB enclosures and card readers often pass none on).".into()), ..Default::default() };
    let drive = |n: usize, model: &str, size_gb: f32, kind: &str, reading: Reading, days: Vec<Day>| {
        let (verdict, warnings) = judge(&reading, days.iter().rev().find(|d| d.day < today));
        Drive { key: format!("example-{n}"), name: if kind == "NVMe SSD" { format!("nvme{n}n1") } else { format!("sd{}", (b'a' + n as u8) as char) }, model: model.into(), size_gb, kind: kind.into(), reading, verdict, warnings, days }
    };
    let drives = vec![
        drive(0, "Example SSD 2TB", 2000.4, "NVMe SSD", nvme(3, 38_400_000_000_000), days(3, 38_400_000_000_000, 40_000_000_000)),
        drive(1, "Example SSD 1TB", 1000.2, "NVMe SSD", worn, days(64, 512_000_000_000_000, 400_000_000_000)),
        drive(2, "Example SATA SSD 500GB", 500.1, "SATA SSD", sata, Vec::new()),
        drive(3, "Example USB HDD 4TB", 4000.8, "Hard drive", hdd, Vec::new()),
    ];
    let errors = Errors { corrected: 2, uncorrected: Some(0), span: "in the last 3 days".into(), modules: vec![("DIMM_A2".into(), 2, 0), ("DIMM_B2".into(), 0, 0)], epoch: "example".into(), records: None };
    let memory = Memory { ecc: Some(true), ecc_kind: "Multi-bit ECC".into(), errors: Some(errors), gap: Gap::None };
    Health { drives, memory, tally: Tally { epoch: "example".into(), last: [2, 0], total: [5, 0], since: now - 40 * 86400, ..Default::default() }, read_at: now, busy: false, problems: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A health log built field by field: critical warning, kelvin, spare, its limit, percentage used, then the
    /// 16-byte counters and the two sensors.
    fn log(warn: u8, kelvin: u16, spare: u8, min: u8, used: u8) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        (b[0], b[3], b[4], b[5]) = (warn, spare, min, used);
        b[1..3].copy_from_slice(&kelvin.to_le_bytes());
        for (at, v) in [(32u128, 2_000_000u128), (48, 4_000_000), (112, 200), (128, 1234), (144, 10), (160, 0), (176, 318)] {
            b[at as usize..at as usize + 16].copy_from_slice(&v.to_le_bytes());
        }
        b[192..196].copy_from_slice(&1999u32.to_le_bytes());
        b[196..200].copy_from_slice(&9u32.to_le_bytes());
        b[200..202].copy_from_slice(&313u16.to_le_bytes());
        b[204..206].copy_from_slice(&299u16.to_le_bytes());
        b
    }

    #[test]
    fn an_nvme_health_log_is_decoded_field_by_field() {
        let r = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        assert_eq!((r.nvme_warn, r.spare, r.spare_min, r.used), (Some(0), Some(100), Some(10), Some(3)));
        assert!((r.temp_c.unwrap() - 36.85).abs() < 0.01, "{:?}", r.temp_c);
        // data units are 1000 blocks of 512 bytes
        assert_eq!((r.read_bytes, r.written_bytes), (Some(1_024_000_000_000), Some(2_048_000_000_000)));
        assert_eq!((r.power_cycles, r.power_on_h, r.unsafe_shutdowns, r.media_errors, r.error_log), (Some(200), Some(1234), Some(10), Some(0), Some(318)));
        assert_eq!((r.warm_min, r.hot_min, r.sensors.len()), (Some(1999), Some(9), 2), "a sensor at 0 kelvin isn't there");
        // percentage used may pass 100; every flag bit comes through
        let r = nvme_log(&log(0b10_1101, 310, 4, 10, 255)).unwrap();
        assert_eq!((r.nvme_warn, r.used), (Some(0b10_1101), Some(255)));
        // a drive that implements neither spare figure: not reported, unlike an empty reserve with the flag up
        assert_eq!(nvme_log(&log(0, 310, 0, 0, 0)).unwrap().spare, None);
        assert_eq!(nvme_log(&log(1, 310, 0, 0, 0)).unwrap().spare, Some(0));
        // a counter too big for 64 bits saturates
        let mut huge = log(0, 310, 100, 10, 3);
        huge[48..64].copy_from_slice(&u128::MAX.to_le_bytes());
        assert_eq!(nvme_log(&huge).unwrap().written_bytes, Some(u64::MAX));
        // an answer without data, and one cut short, are no reading
        assert_eq!(nvme_log(&[0; 512]), None);
        assert_eq!(nvme_log(&log(0, 310, 100, 10, 3)[..511]), None);
    }

    #[test]
    fn windows_health_log_request_and_answer() {
        let q = nvme_query();
        let at = |o: usize| u32::from_le_bytes(q[o..o + 4].try_into().unwrap());
        // PropertyId 50, QueryType 0, then ProtocolType 3, DataType 2, the log's id 2, sub-value 0, offset 40, length 512
        assert_eq!([at(0), at(4), at(8), at(12), at(16), at(20), at(24), at(28)], [50, 0, 3, 2, 2, 0, 40, 512]);
        assert!(q[32..].iter().all(|b| *b == 0));
        // the answer: a descriptor (version, size), the protocol data echoed from byte 8, the log 40 bytes after that
        let mut a = q.to_vec();
        a[..8].copy_from_slice(&[48, 0, 0, 0, 48, 0, 0, 0]);
        a[48..].copy_from_slice(&log(4, 320, 90, 10, 12));
        assert_eq!(nvme_reply(&a).unwrap().nvme_warn, Some(4));
        // a driver that puts the log further on says where
        let mut far = vec![0u8; 600];
        far[..32].copy_from_slice(&a[..32]);
        far[24..28].copy_from_slice(&64u32.to_le_bytes());
        far[72..584].copy_from_slice(&log(0, 320, 90, 10, 12));
        assert_eq!(nvme_reply(&far).unwrap().used, Some(12));
        // an offset inside the header, a short log, an empty log, a cut-off answer: no reading
        for (field, v) in [(24, 8u32), (28, 256)] {
            let mut bad = a.clone();
            bad[field..field + 4].copy_from_slice(&v.to_le_bytes());
            assert_eq!(nvme_reply(&bad), None);
        }
        assert_eq!(nvme_reply(&q), None, "the request itself, echoed without a log");
        assert_eq!(nvme_reply(&a[..300]), None);
        assert_eq!(nvme_reply(&[]), None);
    }

    /// A SMART data sector with these (id, score, worst, raw) attributes and a valid checksum.
    fn sector(attrs: &[(u8, u8, u8, u64)]) -> Vec<u8> {
        let mut b = vec![0u8; 512];
        b[0] = 16; // revision
        for (n, (id, value, worst, raw)) in attrs.iter().enumerate() {
            let e = &mut b[2 + 12 * n..14 + 12 * n];
            (e[0], e[1], e[3], e[4]) = (*id, 0x33, *value, *worst);
            e[5..11].copy_from_slice(&raw.to_le_bytes()[..6]);
        }
        b[511] = 0u8.wrapping_sub(b.iter().fold(0u8, |s, x| s.wrapping_add(*x)));
        b
    }

    #[test]
    fn a_sata_drives_verdict_and_attributes_from_windows() {
        let table = sector(&[(5, 100, 100, 0), (9, 71, 71, 21_300), (12, 98, 98, 0x0001_0000_085C), (177, 62, 62, 1880), (197, 100, 100, 8), (241, 99, 99, 0xFFFF_FFFF_FFFF)]);
        let attrs = ata_sector(&table).unwrap();
        assert_eq!(attrs.iter().map(|a| a.id).collect::<Vec<_>>(), [5, 9, 12, 177, 197, 241], "empty slots are left out");
        assert_eq!(attrs[3], Attr { id: 177, value: Some(62), worst: Some(62), raw: Some(1880), ..Default::default() }, "no threshold, no name, the raw value as it is");
        assert_eq!(attrs[5].raw, Some(0xFFFF_FFFF_FFFF), "all six raw bytes");
        assert_eq!(attrs[3].label(), "177 Wear leveling count (maker-specific)");
        let mut answer = 0u32.to_le_bytes().to_vec();
        answer.extend(&table);
        let r = predict_failure(&answer).unwrap();
        assert_eq!((r.failing, r.power_cycles, r.bad_sectors, r.attrs.len(), r.notes.len()), (Some(false), Some(0x085C), Some(8), 6, 1));
        assert_eq!((r.power_on_h, r.used, r.temp_c), (None, None, None), "nothing is worked out of maker-specific attributes");
        assert_eq!(judge(&r, None).0, Verdict::Attention, "sectors waiting to be remapped");
        // the drive says it is failing
        answer[0] = 1;
        assert_eq!(judge(&predict_failure(&answer).unwrap(), None).0, Verdict::Critical);
        // bytes that aren't a SMART sector (an NVMe drive's, a bad checksum, zeros): the verdict alone, and said so
        let mut junk = table.clone();
        junk[100] ^= 0x55;
        for other in [junk, vec![0u8; 512]] {
            assert_eq!(ata_sector(&other), None);
            let mut answer = 0u32.to_le_bytes().to_vec();
            answer.extend(&other);
            let r = predict_failure(&answer).unwrap();
            assert!(r.failing == Some(false) && r.attrs.is_empty() && r.bad_sectors.is_none() && r.notes.len() == 2, "{r:?}");
        }
        assert_eq!(predict_failure(&[1, 0]), None);
        assert_eq!(ata_sector(&table[..500]), None);
        // only as many bytes as the driver wrote: the verdict alone is one, with no table; fewer are no verdict
        let short = predict_failure(&answer[..4]).unwrap();
        assert!(short.failing == Some(true) && short.attrs.is_empty() && short.notes.len() == 2, "{short:?}");
        assert_eq!(predict_failure(&answer[..3]), None);
        // a temperature attribute packs now, lowest and highest into its raw bytes: the table gets the one now, and
        // the reading itself takes nothing from it; a first byte that can't be a temperature stays the raw number
        let mut answer = 0u32.to_le_bytes().to_vec();
        answer.extend(sector(&[(190, 69, 55, 0x1F1F_001F), (194, 67, 50, 0x0032_0014_0021), (194, 100, 100, 0x0100)]));
        let mut r = predict_failure(&answer).unwrap();
        assert_eq!(r.attrs.iter().map(|a| (a.id, a.raw, a.unit)).collect::<Vec<_>>(), [(190, Some(304_150), "mK"), (194, Some(306_150), "mK"), (194, Some(0x0100), "")]);
        assert_eq!(r.temp_c, None);
        // where Windows has no temperature for the drive, the card gets attribute 194's, and the notes say so
        attr_temp(&mut r);
        assert!(r.temp_c == Some(33.0) && r.notes.len() == 2 && r.notes[1].contains("SMART attribute 194"), "{:?} {:?}", r.temp_c, r.notes);
        // one that Windows did give stays, without a word
        let mut given = Reading { temp_c: Some(41.0), ..predict_failure(&answer).unwrap() };
        attr_temp(&mut given);
        assert_eq!((given.temp_c, given.notes.len()), (Some(41.0), 1));
        // no 194 that can be a temperature: the airflow one; neither: nothing, and never a guess
        for (table, want) in [(vec![(190, 69, 55, 0x1F1F_001F), (194, 100, 100, 0x0100)], Some(31.0)), (vec![(194, 100, 100, 0x0100), (190, 100, 100, 0x00FF)], None), (vec![(5, 100, 100, 0)], None)] {
            let mut answer = 0u32.to_le_bytes().to_vec();
            answer.extend(sector(&table));
            let mut r = predict_failure(&answer).unwrap();
            attr_temp(&mut r);
            assert_eq!((r.temp_c, r.notes.len()), (want, 1 + want.is_some() as usize), "{table:?}");
        }
    }

    #[test]
    fn packed_raw_values_are_read_as_what_they_count() {
        // another figure above the count (2000 spare sectors above no reallocated ones), the lowest and highest
        // temperature above the one now (36, 18, 45), milliseconds above the hours
        let table = sector(&[(5, 100, 100, 0x07D0_0000_0000), (9, 71, 71, 0x1234_0000_5334), (12, 98, 98, 0x0001_0000_085C), (188, 100, 100, 0x0002_0002_0003), (190, 64, 50, 0x002D_0012_0024), (194, 36, 45, 0x002D_0012_0024), (196, 100, 100, 0x0001_0000_0002), (197, 100, 100, 0)]);
        let got: Vec<(u8, Option<u64>, &str)> = ata_sector(&table).unwrap().iter().map(|a| (a.id, a.raw, a.unit)).collect();
        assert_eq!(got, [(5, Some(0), ""), (9, Some(21_300 * 3_600_000), "ms"), (12, Some(0x085C), ""), (188, Some(3), ""), (190, Some(309_150), "mK"), (194, Some(309_150), "mK"), (196, Some(2), ""), (197, Some(0), "")]);
        let mut answer = 0u32.to_le_bytes().to_vec();
        answer.extend(&table);
        let r = predict_failure(&answer).unwrap();
        assert_eq!((r.bad_sectors, r.power_cycles, judge(&r, None)), (Some(0), Some(0x085C), (Verdict::Good, Vec::new())), "spare sectors are no bad sectors");
    }

    #[test]
    fn windows_rules_for_hard_drives_and_memory() {
        // a hard drive is asked only at the start, when it's new or on Refresh, and only when Windows says it is awake
        assert!(may_ask(false, false, None) && may_ask(false, true, Some(false)), "anything that doesn't spin, any time");
        assert!(may_ask(true, true, Some(true)));
        for (asked, awake) in [(false, Some(true)), (true, Some(false)), (true, None), (false, None)] {
            assert!(!may_ask(true, asked, awake), "{asked} {awake:?}");
        }
        // a USB enclosure (or a bus Windows can't name) that doesn't say whether its drive spins may hold a hard
        // drive; one that says it doesn't, and a silent drive on any other bus (NVMe 17, SATA 11, a VM's 14), doesn't
        assert!(may_spin(true, true, 11) && may_spin(false, false, 7) && may_spin(false, false, 0));
        assert!(!may_spin(false, true, 7) && !may_spin(false, true, 0) && !may_spin(false, false, 17) && !may_spin(false, false, 11) && !may_spin(false, false, 14));
        // error-correcting memory with nothing logged: a real zero, with what it covers
        let m = windows_memory(Some(6), Ok(Vec::new()), 1000);
        assert_eq!((m.ecc, m.ecc_kind.as_str(), m.verdict(), &m.gap), (Some(true), "Multi-bit ECC", Verdict::Good, &Gap::None));
        let e = m.errors.unwrap();
        assert_eq!((e.corrected, e.uncorrected, e.span.as_str(), e.epoch.as_str()), (0, None, "in Windows' event log", ""));
        // ordinary memory (or firmware that doesn't say) with nothing logged: not reported, never zero
        for (code, words) in [(Some(3), "isn't error-correcting"), (Some(4), "isn't error-correcting"), (Some(2), "doesn't say"), (None, "doesn't say"), (Some(200), "doesn't say")] {
            let m = windows_memory(code, Ok(Vec::new()), 1000);
            assert!(m.errors.is_none() && m.verdict() == Verdict::Unknown && matches!(&m.gap, Gap::Unsupported(why) if why.starts_with("Not reported on this PC") && why.contains(words)), "{code:?}: {m:?}");
        }
        // logged errors are shown whatever the firmware says; a full answer says it may not be all
        let m = windows_memory(Some(3), Ok(vec![12, 9]), 1000);
        assert_eq!((m.errors.as_ref().map(|e| e.corrected), m.verdict()), (Some(2), Verdict::Attention));
        assert!(windows_memory(Some(6), Ok((0..1000).collect()), 1000).errors.unwrap().span.contains("newest 1000"));
        // a log that couldn't be read is its own state
        let m = windows_memory(Some(6), Err(Gap::Failed("…".into())), 1000);
        assert!(m.errors.is_none() && m.ecc == Some(true) && matches!(m.gap, Gap::Failed(_)));
    }

    #[test]
    fn windows_temperatures_and_event_counts() {
        let mut b = vec![0u8; 512];
        for (at, v) in [(8, 85i16), (10, 82), (12, 1), (26, 41)] {
            b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(win_temps(&b), [Some(41.0), Some(82.0), Some(85.0)]);
        // limits a drive left at 0 or filled with nonsense, and no reading at all
        for (at, v) in [(8, 0i16), (10, -1), (12, 0)] {
            b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        }
        assert_eq!(win_temps(&b), [None, None, None]);
        assert_eq!(win_temps(&[]), [None, None, None]);
        let event = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Microsoft-Windows-WHEA-Logger'/><EventID>47</EventID><EventRecordID>9</EventRecordID></System><EventData><Data Name='ErrorSource'>1</Data></EventData></Event>";
        let older = event.replace("<EventRecordID>9<", "<EventRecordID>7<");
        assert_eq!(whea_records(&format!("{event}\r\n{older}\r\n{}", event.replace("EventRecordID", "Other"))), [9, 7, 0]);
        assert!(whea_records("").is_empty());
    }

    #[test]
    fn health_rules() {
        let good = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        assert_eq!(judge(&good, None), (Verdict::Good, Vec::new()));
        // hundreds of error-log entries and unsafe shutdowns are no warning
        assert_eq!(judge(&Reading { error_log: Some(50_000), unsafe_shutdowns: Some(900), ..good.clone() }, None).0, Verdict::Good);
        // each failure flag is critical, the temperature flag alone is attention; the worst comes first
        for bit in [0, 2, 3, 4, 5] {
            let (v, w) = judge(&Reading { nvme_warn: Some(1 << bit | 2), ..good.clone() }, None);
            assert_eq!((v, w.len(), w[0].title, w[1].title), (Verdict::Critical, 2, NVME_FLAGS[bit].1, NVME_FLAGS[1].1), "bit {bit}");
            assert!(w.iter().all(|w| w.text.ends_with('.') && w.text.len() > 60), "each says what it means and what to do: {w:?}");
        }
        assert_eq!(judge(&Reading { nvme_warn: Some(2), ..good.clone() }, None).0, Verdict::Attention);
        // spare at its limit before the drive raises its flag; with the flag up it is said once, as the flag
        let (v, w) = judge(&Reading { spare: Some(10), ..good.clone() }, None);
        assert_eq!((v, w.len(), w[0].title), (Verdict::Attention, 1, "Spare storage is at its limit"));
        assert_eq!(judge(&Reading { spare: Some(4), nvme_warn: Some(1), ..good.clone() }, None).1.len(), 1);
        assert_eq!(judge(&Reading { spare: Some(11), ..good.clone() }, None).0, Verdict::Good);
        // the rated lifetime used up is attention, never critical; 99% is nothing
        let (v, w) = judge(&Reading { used: Some(255), ..good.clone() }, None);
        assert!(v == Verdict::Attention && w[0].text.contains("255% or more"), "{w:?}");
        assert_eq!(judge(&Reading { used: Some(99), ..good.clone() }, None).0, Verdict::Good);
        // data errors, with what grew since the last earlier day's snapshot
        let before = Day { day: 20_800, media: Some(1), ..Default::default() };
        let (v, w) = judge(&Reading { media_errors: Some(3), ..good.clone() }, Some(&before));
        assert!(v == Verdict::Attention && w[0].text.contains(": 3, 2 more than on Dec 13, 2026."), "{w:?}");
        assert!(!judge(&Reading { media_errors: Some(3), ..good.clone() }, Some(&Day { media: Some(3), ..before.clone() })).1[0].text.contains("more than"));
        assert!(!judge(&Reading { media_errors: Some(3), ..good.clone() }, None).1[0].text.contains("more than"));
        // SATA: the drive's own verdict, and the three sector counts (never a time or a temperature)
        let attr = |id: u8, raw: u64, unit: &'static str| Attr { id, raw: Some(raw), unit, ..Default::default() };
        let sata = Reading { failing: Some(false), ..Default::default() };
        assert_eq!(judge(&sata, None), (Verdict::Good, Vec::new()));
        assert_eq!(judge(&Reading { failing: Some(true), ..sata.clone() }, None).0, Verdict::Critical);
        let (v, w) = judge(&Reading { attrs: vec![attr(5, 64, "sectors"), attr(197, 8, ""), attr(198, 1, "sectors"), attr(9, 500, "ms"), attr(199, 30, "")], ..sata.clone() }, None);
        assert_eq!((v, w.iter().map(|w| w.title).collect::<Vec<_>>()), (Verdict::Attention, vec!["Reallocated sectors", "Sectors waiting to be remapped", "Unreadable sectors"]));
        assert_eq!(judge(&Reading { attrs: vec![attr(5, 0, "sectors"), attr(5, 9, "ms"), attr(198, 4, "?"), Attr { id: 197, ..Default::default() }], ..sata.clone() }, None).0, Verdict::Good);
        // the system's own bad-sector count stands in where the attributes can't be counted, and isn't said twice
        let (v, w) = judge(&Reading { bad_sectors: Some(12), attrs: vec![attr(5, 12, "?")], ..sata.clone() }, Some(&Day { day: 20_800, bad: Some(10), ..Default::default() }));
        assert!(v == Verdict::Attention && w.len() == 1 && w[0].text.contains(": 12, 2 more than on Dec 13, 2026."), "{w:?}");
        assert_eq!(judge(&Reading { bad_sectors: Some(12), attrs: vec![attr(5, 12, "sectors")], ..sata.clone() }, None).1.len(), 1);
        // no verdict read: unknown, never good; the kernel's temperature alarm alone still warns
        assert_eq!(judge(&Reading::default(), None).0, Verdict::Unknown);
        assert_eq!(judge(&Reading { temp_c: Some(40.0), temp_alarm: Some(false), ..Default::default() }, None).0, Verdict::Unknown);
        assert_eq!(judge(&Reading { temp_alarm: Some(true), ..Default::default() }, None).0, Verdict::Attention);
        assert!(Verdict::Critical > Verdict::Attention && Verdict::Attention > Verdict::Unknown && Verdict::Unknown > Verdict::Good);
    }

    #[test]
    fn bad_sector_growth_is_said_once_as_the_sum_it_is() {
        let attr = |id: u8, raw: u64| Attr { id, raw: Some(raw), unit: "sectors", ..Default::default() };
        let drive = |replaced: u64, waiting: u64| Reading { failing: Some(false), bad_sectors: Some(replaced + waiting), attrs: vec![attr(5, replaced), attr(197, waiting)], ..Default::default() };
        let before = |bad: u64| Day { day: 20_800, bad: Some(bad), ..Default::default() };
        // the snapshot keeps replaced and waiting sectors as one count: 5 new ones, of whichever kind
        let (_, w) = judge(&drive(64, 8), Some(&before(67)));
        assert!(w[0].text.contains("replaced from its reserve: 64 (replaced and waiting together: 5 more than on Dec 13, 2026). Back it up"), "{w:?}");
        assert!(w[1].text.contains("hasn't replaced yet: 8. Files there"), "{w:?}");
        // with only one of the two warnings it is said there
        let (_, w) = judge(&drive(0, 8), Some(&before(3)));
        assert!(w.len() == 1 && w[0].text.contains("hasn't replaced yet: 8 (replaced and waiting together: 5 more than on Dec 13, 2026). Files there"), "{w:?}");
        // nothing new, or nothing to compare with: the counts alone
        for past in [Some(before(72)), None] {
            let (_, w) = judge(&drive(64, 8), past.as_ref());
            assert!(w.len() == 2 && w.iter().all(|w| !w.text.contains("more than")), "{w:?}");
        }
    }

    #[test]
    fn remaining_life_is_only_estimated_when_it_can_be() {
        let today = 20_800;
        let r = |used: u8, written: u64| Reading { used: Some(used), written_bytes: Some(written), ..Default::default() };
        let day = |ago: u32, written: u64| Day { day: today - ago, written: Some(written), ..Default::default() };
        // 20% used after 200 TB; 2 TB written over the last 20 days: 10 TB a percent, 80% left, 0.1 TB a day
        let tb = 1_000_000_000_000u64;
        let (years, over) = life_left(&r(20, 200 * tb), &[day(20, 198 * tb), day(5, 199 * tb)], today).unwrap().unwrap();
        assert!(over == 20 && (years - 8000.0 / 365.25).abs() < 0.01, "{years} over {over}");
        // the rate is the last half year's, not all Cinder has ever seen
        let (_, over) = life_left(&r(20, 200 * tb), &[day(400, 10 * tb), day(100, 190 * tb)], today).unwrap().unwrap();
        assert_eq!(over, 100);
        // hidden under 3% used, with under 14 days of readings, with nothing written, or with no written figure
        let no = |r: &Reading, days: &[Day]| life_left(r, days, today).unwrap().unwrap_err();
        assert!(no(&r(2, 200 * tb), &[day(60, 100 * tb)]).contains("under 3%"));
        assert!(no(&r(20, 200 * tb), &[day(13, 100 * tb)]).contains("14 days of its own readings and has 13"));
        assert!(no(&r(20, 200 * tb), &[]).contains("has 0"));
        assert!(no(&r(20, 200 * tb), &[day(30, 200 * tb)]).contains("nothing was written"));
        assert!(no(&Reading { used: Some(20), ..Default::default() }, &[day(30, 1)]).contains("doesn't report"));
        assert!(no(&r(100, 200 * tb), &[day(30, 100 * tb)]).contains("all the writing"));
        // a drive with no wear figure (a hard drive, a SATA drive's maker-specific attributes) gets no line at all
        assert!(life_left(&Reading { written_bytes: Some(tb), ..Default::default() }, &[day(30, 1)], today).is_none());
    }

    #[test]
    fn memory_errors_are_tallied_across_boots() {
        let mut t = Tally::default();
        let counts = |epoch: &str, [corrected, uncorrected]: [u64; 2]| Errors { corrected, uncorrected: Some(uncorrected), epoch: epoch.into(), ..Default::default() };
        assert_eq!(t.add(&counts("boot-1", [0, 0]), 100), [0, 0]);
        assert_eq!((t.since, t.total), (100, [0, 0]), "a first look with no errors starts the tally");
        assert_eq!(t.add(&counts("boot-1", [2, 0]), 200), [2, 0]);
        assert_eq!(t.add(&counts("boot-1", [2, 0]), 300), [0, 0]);
        // a new boot starts the system's counters over: what they show is new
        assert_eq!(t.add(&counts("boot-2", [1, 1]), 400), [1, 1]);
        assert_eq!(t.add(&counts("boot-2", [4, 1]), 500), [3, 0]);
        // counters reset by hand within a boot
        assert_eq!(t.add(&counts("boot-2", [1, 0]), 600), [1, 0]);
        assert_eq!((t.total, t.since, t.last), ([7, 1], 100, [1, 0]));
        assert_eq!(Memory::default().verdict(), Verdict::Unknown, "no counts is never 'no errors'");
        let mem = |corrected, uncorrected| Memory { errors: Some(Errors { corrected, uncorrected, ..Default::default() }), ..Default::default() };
        assert_eq!([mem(0, Some(0)).verdict(), mem(0, None).verdict(), mem(3, Some(0)).verdict(), mem(3, Some(1)).verdict()], [Verdict::Good, Verdict::Good, Verdict::Attention, Verdict::Critical]);
        assert_eq!([ecc_of("Multi-bit ECC"), ecc_of("Single-bit ECC"), ecc_of("None"), ecc_of("Parity"), ecc_of("Unknown"), ecc_of("")], [Some(true), Some(true), Some(false), Some(false), None, None]);
        assert_eq!(ECC_KINDS[6], "Multi-bit ECC");
    }

    #[test]
    fn windows_memory_errors_are_told_apart_by_their_record_numbers() {
        let log = |records: std::ops::Range<u64>| windows_memory(Some(6), Ok(records.rev().collect()), 1000).errors.unwrap();
        let mut t = Tally::default();
        assert_eq!(t.add(&log(100..105), 100), [5, 0], "a first look");
        assert_eq!(t.add(&log(100..105), 200), [0, 0]);
        // the log dropped its three oldest while two came, then all of them, then one came
        assert_eq!(t.add(&log(103..107), 300), [2, 0]);
        assert_eq!(t.add(&log(0..0), 400), [0, 0]);
        assert_eq!(t.add(&log(107..108), 500), [1, 0]);
        // a log that was cleared numbers its entries from the start again
        assert_eq!(t.add(&log(3..5), 600), [2, 0]);
        assert_eq!((t.total, t.last, t.newest), ([10, 0], [2, 0], 4));
        // as many entries as are ever read, both times: the five that came since are counted, and notified
        let mut store = Store::default();
        let mem = |records| Memory { errors: Some(log(records)), ..Default::default() };
        assert_eq!(count(&mem(1..1001), &mut store, 100), (None, true));
        assert_eq!(count(&mem(1..1001), &mut store, 700), (None, false));
        assert!(count(&mem(6..1006), &mut store, 1300).0.unwrap().1.contains("corrected 5 new errors."));
        assert_eq!(store.memory.total, [1005, 0]);
        // a tally from before the numbers were kept: what its log held isn't new, one that came since is
        let mut old: Tally = serde_json::from_str(r#"{"epoch":"","last":[4,0],"total":[4,0],"since":100,"alerted":0,"unsaid":0}"#).unwrap();
        assert_eq!([old.add(&log(50..54), 200), old.add(&log(50..55), 300)], [[0, 0], [1, 0]]);
        // its log was empty: the first error is new
        let mut old = Tally { since: 100, ..Default::default() };
        assert_eq!(old.add(&log(50..51), 200), [1, 0]);
    }

    fn disk(n: u32) -> Disk {
        Disk { name: format!("nvme{n}n1"), model: format!("Example SSD {n}TB"), size_gb: 1000.0 * n as f32, kind: "NVMe SSD", key: format!("key-{n}"), ..Default::default() }
    }

    #[test]
    fn a_pass_judges_snapshots_and_alerts_once() {
        let good = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        let bad = Reading { nvme_warn: Some(4), ..good.clone() };
        let (disks, mut store) = ([disk(1), disk(2)], Store::default());
        // the first pass: both read, one snapshot each, nothing to notify
        let (drives, alerts, changed) = digest(&disks, vec![Some(good.clone()), Some(good.clone())], &[], &mut store, 20_800, 0);
        assert!(alerts.is_empty() && changed && drives.iter().all(|d| d.verdict == Verdict::Good && d.days.len() == 1 && d.kind == "NVMe SSD"), "{drives:?}");
        // later the same day nothing new is kept
        let (_, alerts, changed) = digest(&disks, vec![Some(good.clone()), Some(good.clone())], &drives, &mut store, 20_800, 0);
        assert!(alerts.is_empty() && !changed);
        // a drive turns critical: one notification that names it and says what to do, and the store remembers
        let (drives, alerts, changed) = digest(&disks, vec![Some(good.clone()), Some(bad.clone())], &drives, &mut store, 20_800, 0);
        assert_eq!(alerts, [("Example SSD 2TB: Reliability is degraded".to_string(), NVME_FLAGS[2].2.to_string())]);
        assert!(changed && drives[1].verdict == Verdict::Critical && store.drives[1].critical);
        // still critical at the next pass, the next day and after a restart (the saved flag): no second notification
        let (_, alerts, _) = digest(&disks, vec![Some(good.clone()), Some(bad.clone())], &drives, &mut store, 20_801, 0);
        assert!(alerts.is_empty());
        assert_eq!(store.drives[1].days.len(), 2);
        let (_, alerts, _) = digest(&disks, vec![Some(good.clone()), Some(bad.clone())], &[], &mut store, 20_801, 0);
        assert!(alerts.is_empty());
        // a pass that couldn't read it doesn't clear that; a good reading does, and turning critical again notifies again
        let lost = Reading { gap: Gap::Failed("…".into()), ..Default::default() };
        let (drives, alerts, _) = digest(&disks, vec![Some(good.clone()), Some(lost)], &drives, &mut store, 20_801, 0);
        assert!(alerts.is_empty() && store.drives[1].critical && drives[1].verdict == Verdict::Unknown);
        digest(&disks, vec![Some(good.clone()), Some(good.clone())], &drives, &mut store, 20_801, 0);
        assert!(!store.drives[1].critical);
        assert_eq!(digest(&disks, vec![Some(good.clone()), Some(bad.clone())], &drives, &mut store, 20_802, 0).1.len(), 1);
        // a drive that wasn't asked keeps the reading it had; one never read says it's asleep and is unknown
        let (kept, _, _) = digest(&disks, vec![None, None], &[Drive { key: "key-1".into(), reading: good.clone(), ..Default::default() }], &mut store, 20_802, 0);
        assert_eq!((kept[0].reading.clone(), kept[0].verdict), (good.clone(), Verdict::Good));
        assert!(kept[1].verdict == Verdict::Unknown && matches!(&kept[1].reading.gap, Gap::Unsupported(why) if why.contains("asleep")), "{:?}", kept[1].reading.gap);
        // the two drives swap places in the list: each keeps its own past
        let swapped = [disk(2), disk(1)];
        let (drives, _, _) = digest(&swapped, vec![Some(good.clone()), Some(good.clone())], &[], &mut store, 20_803, 0);
        assert_eq!((drives[0].key.as_str(), drives[1].key.as_str(), store.drives[0].drive.as_str(), store.drives.len()), ("key-2", "key-1", "key-1", 2));
        assert_eq!((drives[0].days.len(), drives[1].days.len(), drives[0].days[0].day), (4, 4, 20_800));
        // a drive that reports nothing leaves no empty days; a missing reading list doesn't panic
        let (drives, _, changed) = digest(&[disk(3)], Vec::new(), &[], &mut store, 20_803, 0);
        assert!(!changed && drives[0].days.is_empty());
        // the drive's own verdict unread while the kernel's alarm says it is hot: a warning, and still critical, so
        // reading it again is no news
        let mut store = Store::default();
        let hot = Reading { temp_alarm: Some(true), ..Default::default() };
        let told: Vec<usize> = [(Verdict::Critical, &bad), (Verdict::Attention, &hot), (Verdict::Critical, &bad)].map(|(want, r)| {
            let (drives, alerts, _) = digest(&[disk(1)], vec![Some(r.clone())], &[], &mut store, 20_800, 0);
            assert_eq!(drives[0].verdict, want);
            alerts.len()
        }).into();
        assert_eq!(told, [1, 0, 0]);
        // new memory errors notify, uncorrected ones first; none, and no counts at all, don't
        let mem = |corrected, uncorrected| Memory { errors: Some(Errors { corrected, uncorrected: Some(uncorrected), epoch: "boot-1".into(), ..Default::default() }), ..Default::default() };
        assert_eq!(count(&mem(0, 0), &mut store, 100), (None, true));
        assert_eq!(count(&mem(0, 0), &mut store, 200), (None, false));
        assert!(count(&mem(1, 0), &mut store, 300).0.unwrap().1.contains("corrected 1 new error."));
        assert!(count(&mem(3, 2), &mut store, 400).0.unwrap().1.contains("2 new errors it couldn't correct"));
        assert_eq!(count(&Memory::default(), &mut store, 500), (None, false));
        assert_eq!(store.memory.total, [3, 2]);
        // Windows: what its log already held at the first look is tallied without a notification; later ones notify
        let (mut win, log) = (Store::default(), |n| windows_memory(Some(6), Ok((1..=n).collect()), 1000));
        assert_eq!(count(&log(4), &mut win, 100), (None, true));
        assert!(count(&log(5), &mut win, 200).0.unwrap().1.contains("corrected 1 new error."));
        assert_eq!(win.memory.total, [5, 0]);
    }

    #[test]
    fn corrected_memory_errors_notify_once_a_day() {
        let mem = |corrected, uncorrected| Memory { errors: Some(Errors { corrected, uncorrected: Some(uncorrected), epoch: "boot-1".into(), ..Default::default() }), ..Default::default() };
        let (mut store, start) = (Store::default(), 1_800_000_000);
        assert_eq!(count(&mem(0, 0), &mut store, start).0, None);
        // a module that logs one more corrected error at every 10-minute pass: told once
        let first = count(&mem(1, 0), &mut store, start + 600).0.unwrap();
        assert!(first.1.contains("corrected 1 new error.") && !first.2, "nothing was lost, so it isn't urgent: {first:?}");
        for pass in 2..145 {
            assert_eq!(count(&mem(pass, 0), &mut store, start + pass * 600).0, None, "pass {pass}");
        }
        // a day after that one, the next: with all that came since
        let next = count(&mem(145, 0), &mut store, start + 145 * 600).0.unwrap();
        assert!(next.1.contains("corrected 144 new errors."), "{next:?}");
        // an error it couldn't correct is told at once, whenever it comes
        let lost = count(&mem(146, 1), &mut store, start + 146 * 600).0.unwrap();
        assert!(lost.0 == "Memory error" && lost.1.contains("1 new error it couldn't correct") && lost.2, "{lost:?}");
        assert_eq!(store.memory.total, [146, 1]);
    }

    #[test]
    fn a_day_saved_while_the_clock_ran_ahead_does_not_stop_the_snapshots() {
        let good = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        let days = |store: &Store| store.drives[0].days.iter().map(|d| d.day).collect::<Vec<_>>();
        let mut store = Store::default();
        assert!(store.record("key-1", &good, 20_800) && store.record("key-1", &good, 20_801));
        // one pass with the clock a year ahead, then the clock is put right: the day that hasn't come goes
        assert!(store.record("key-1", &good, 21_166));
        assert!(store.record("key-1", &good, 20_802), "the snapshots go on");
        assert_eq!(days(&store), [20_800, 20_801, 20_802]);
        // a clock a few hours out around midnight is no reason to drop a day
        assert!(store.record("key-1", &good, 20_803) && !store.record("key-1", &good, 20_802));
        // a clock that fell back to long ago (a flat battery) adds nothing and deletes nothing
        assert!(!store.record("key-1", &good, 10_957));
        assert_eq!(days(&store), [20_800, 20_801, 20_802, 20_803]);
        // nor does one that fell back to a date Cinder could have run on: the real days after it are not "ahead"
        let mut store = Store::default();
        assert!((20_700..20_800).all(|day| store.record("key-1", &good, day)));
        assert!(!store.record("key-1", &good, 20_500) && !store.record("key-1", &good, 20_794));
        assert_eq!(days(&store), (20_700..20_800).collect::<Vec<_>>());
        // three days running with the clock ahead still go
        assert!((21_166..21_169).all(|day| store.record("key-1", &good, day)) && store.record("key-1", &good, 20_800));
        assert_eq!(days(&store), (20_700..20_801).collect::<Vec<_>>());
        // what grew is never counted from a day that hasn't come
        let mut store = Store::default();
        store.record("key-1", &Reading { media_errors: Some(1), ..good.clone() }, 21_166);
        let (drives, _, changed) = digest(&[disk(1)], vec![Some(Reading { media_errors: Some(3), ..good.clone() })], &[], &mut store, 20_802, 0);
        assert!(changed && days(&store) == [20_802] && !drives[0].warnings[0].text.contains("more than"), "{:?}", drives[0].warnings);
        // more days ahead than are taken for a slip stay in the file, and hold up none of the real ones
        let mut store = Store::default();
        assert!([20_800, 20_801, 21_166, 21_167, 21_168, 21_169].iter().all(|day| store.record("key-1", &good, *day)));
        assert!(store.record("key-1", &good, 20_802) && store.record("key-1", &good, 20_803) && !store.record("key-1", &good, 20_803));
        assert_eq!(days(&store), [20_800, 20_801, 20_802, 20_803, 21_166, 21_167, 21_168, 21_169]);
        // but the page isn't given them, and nothing is said to have grown since one of them
        let mut store = Store::default();
        (21_166..21_170).for_each(|day| assert!(store.record("key-1", &Reading { media_errors: Some(1), ..good.clone() }, day)));
        let none = digest(&[disk(1)], vec![None], &[Drive { key: "key-1".into(), reading: Reading { media_errors: Some(3), ..good.clone() }, ..Default::default() }], &mut store, 20_802, 0).0;
        assert!(none[0].days.is_empty() && !none[0].warnings[0].text.contains("more than"), "{:?}", none[0].warnings);
        // the first real day is saved although every other one lies ahead of it
        assert!(store.record("key-1", &Reading { media_errors: Some(2), ..good.clone() }, 20_801));
        let (drives, _, changed) = digest(&[disk(1)], vec![Some(Reading { media_errors: Some(3), ..good.clone() })], &[], &mut store, 20_802, 0);
        assert!(changed && drives[0].days.iter().map(|d| d.day).eq([20_801, 20_802]) && store.drives[0].days.len() == 6);
        assert!(drives[0].warnings[0].text.contains(": 3, 1 more than on Dec 14, 2026."), "{:?}", drives[0].warnings);
    }

    #[test]
    fn a_reading_is_due_on_request_after_ten_minutes_and_when_a_drive_comes_or_goes() {
        let ago = |s: u64| Some(Duration::from_secs(s));
        // nothing read yet: soon again. Later the rest of the ten minutes, a minute at a time
        assert_eq!([None, ago(0), ago(570), ago(600), ago(5000)].map(next_wait), [500, 60_000, 30_000, 0, 0].map(Duration::from_millis));
        let page = |disks: &[Disk]| digest(disks, Vec::new(), &[], &mut Store::default(), 20_800, 0).0;
        let (one, two) = ([disk(1)], [disk(1), disk(2)]);
        assert!(!due(false, ago(599), &two, &page(&two)), "the same drives, read lately");
        assert!(due(true, ago(1), &two, &page(&two)) && due(false, ago(600), &two, &page(&two)) && due(false, None, &[], &[]));
        assert!(due(false, ago(1), &two, &page(&one)) && due(false, ago(1), &one, &page(&two)), "plugged in, pulled out");
        let renamed = [Disk { name: "nvme9n1".into(), ..disk(1) }];
        assert!(due(false, ago(1), &renamed, &page(&one)), "the same drive under another name");
        // only the new drive is asked for itself; the ones that were there only when it was asked for
        assert_eq!([ask(&two, &page(&one), false), ask(&two, &page(&two), false), ask(&two, &page(&two), true), ask(&two, &[], false)], [[false, true], [false, false], [true, true], [true, true]]);
        // and one whose last reading failed (its number changed before the drives were listed again): nobody has to ask
        let mut failed = page(&one);
        failed[0].reading.gap = Gap::Failed("…".into());
        assert_eq!(ask(&renamed, &failed, false), [true]);
        // found again but asleep, it says that, and no longer that it couldn't be read
        let found = digest(&renamed, vec![None], &failed, &mut Store::default(), 20_800, 0).0;
        assert_eq!(found[0].reading.gap, Gap::Unsupported(ASLEEP.into()));
    }

    #[test]
    fn a_snapshot_is_of_the_day_the_drive_was_read() {
        let hdd = |day: u64, hour: u64, bad: u64| Reading { at: (day * 24 + hour) * 3600, failing: Some(false), bad_sectors: Some(bad), ..Default::default() };
        let days = |store: &Store| store.drives[0].days.iter().map(|d| d.day).collect::<Vec<_>>();
        let mut store = Store::default();
        let mut pass = |read: Option<Reading>, before: &[Drive], today: u32| digest(&[disk(1)], vec![read], before, &mut store, today, 0).0;
        // read on one day, not asked on the next, read again on the third with more bad sectors: grown since the first
        let first = pass(Some(hdd(20_800, 9, 5)), &[], 20_800);
        let kept = pass(None, &first, 20_801);
        assert_eq!((kept[0].reading.clone(), kept[0].days.len()), (hdd(20_800, 9, 5), 1), "the old reading is shown, and saved once");
        // (and the third day's first pass, which didn't ask it either, doesn't take the place of the reading that did)
        let kept = pass(None, &kept, 20_802);
        let read = pass(Some(hdd(20_802, 15, 8)), &kept, 20_802);
        assert!(read[0].warnings[0].text.contains(": 8, 3 more than on Dec 13, 2026."), "{:?}", read[0].warnings);
        assert_eq!(days(&store), [20_800, 20_802]);
        // the same for what UDisks2 still holds of a drive that has slept since
        digest(&[disk(1)], vec![Some(hdd(20_802, 15, 8))], &[], &mut store, 20_803, 0);
        assert_eq!(days(&store), [20_800, 20_802]);
        // the day is this PC's own: 01:00 UTC on the 17th is still the 16th five hours west of it
        assert_eq!([day_of(20_804 * 86400 + 3600, 0), day_of(20_804 * 86400 + 3600, -5 * 3600), day_of(20_804 * 86400 - 60, 3600)], [20_804, 20_803, 20_804]);
        digest(&[disk(1)], vec![Some(hdd(20_804, 1, 8))], &[], &mut store, 20_803, -5 * 3600);
        assert_eq!(days(&store), [20_800, 20_802, 20_803]);
    }

    #[test]
    fn a_reading_without_the_wear_log_leaves_the_day_open() {
        let mut store = Store::default();
        // UDisks2 gave the drive's properties and not its attributes: the hours alone
        assert!(!store.record("key-1", &Reading { nvme_warn: Some(0), power_on_h: Some(1234), ..Default::default() }, 20_800));
        assert!(store.record("key-1", &nvme_log(&log(0, 310, 100, 10, 3)).unwrap(), 20_800));
        assert_eq!((store.drives[0].days.len(), store.drives[0].days[0].used, store.drives[0].days[0].hours), (1, Some(3), Some(1234)));
    }

    #[test]
    fn keys_of_one_run_dont_push_out_the_saved_history() {
        let path = crate::settings::home().join(format!("drive-health-salt-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let good = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        // a start: reads the file, then takes a reading of four drives
        let start = |keys: &str, day: u32, temporary: Option<&str>| {
            let mut store = Store::load_from(path.clone());
            let added = (0..4).filter(|n| store.record(&format!("{keys}-{n}"), &good, day)).count() == 4;
            assert!(added);
            settle(&mut store, added, temporary)
        };
        assert_eq!(start("real", 21_000, None), Vec::<String>::new());
        let saved = std::fs::read(&path).unwrap();
        // the salt can't be read, or a new one can't be saved, for ten starts: other keys each time, enough of them to
        // fill every place
        for n in 1..=10 {
            let what = if n % 2 == 0 { "read" } else { "write" };
            let said = start(&format!("run{n}"), 21_000 + n, Some(what));
            assert!(said.len() == 1 && said[0].starts_with(&format!("Cinder can't {what} ")) && said[0].contains("drive-salt") && said[0].ends_with(&format!("can {what} that file and Cinder is restarted.")), "{said:?}");
        }
        assert!(std::fs::read(&path).unwrap() == saved, "the real history is as it was");
        // and it goes on once the salt is back
        assert_eq!(start("real", 21_020, None), Vec::<String>::new());
        let back = Store::load_from(path.clone());
        assert!(back.drives.len() == 4 && back.drives.iter().all(|d| d.drive.starts_with("real") && d.days.len() == 2));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn snapshots_survive_a_restart_and_stay_bounded() {
        let path = crate::settings::home().join(format!("drive-health-test-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = Store::load_from(path.clone());
        assert!(store.drives.is_empty() && store.load_error.is_none(), "no file yet is no problem");
        let good = nvme_log(&log(0, 310, 100, 10, 3)).unwrap();
        for day in 0..KEEP_DAYS as u32 + 40 {
            assert!(store.record("key-1", &Reading { used: Some((day / 100) as u8), ..good.clone() }, 20_000 + day));
        }
        assert!(!store.record("key-1", &good, 20_000), "a clock set back adds nothing");
        store.memory.add(&Errors { corrected: 2, epoch: "boot-1".into(), ..Default::default() }, 100);
        store.past("key-1").critical = true;
        store.save();
        assert_eq!(store.save_error, None);
        let back = Store::load_from(path.clone());
        assert_eq!((back.drives.len(), back.drives[0].days.len(), back.drives[0].days[0].day, back.drives[0].critical, back.memory.total), (1, KEEP_DAYS, 20_040, true, [2, 0]));
        assert_eq!(back.drives[0].days.last().unwrap(), &Day { day: 20_000 + KEEP_DAYS as u32 + 39, used: Some(7), written: Some(2_048_000_000_000), media: Some(0), spare: Some(100), hours: Some(1234), bad: None });
        // no serial number, model or name is in the file: a drive is its key
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with(r#"{"version":1,"drives":[{"drive":"key-1","critical":true,"days":[{"day":20040,"#), "{}", &text[..120]);
        // more drives than are remembered: the one unseen for longest goes
        for n in 0..KEEP_DRIVES as u32 + 3 {
            store.record(&format!("extra-{n}"), &good, 30_000 + n);
        }
        assert!(store.drives.len() == KEEP_DRIVES && store.drives.iter().all(|d| d.drive != "key-1" && d.drive != "extra-0") && store.drives.iter().any(|d| d.drive == "extra-3"));
        // a file with unreadable entries is copied aside before the rest is used; odd ones are tamed
        std::fs::write(&path, r#"{"version":1,"drives":[{"drive":"key-1","days":[{"day":5},{"day":3,"used":"x"},{"day":5,"used":9},{"day":4,"future":1}]},{"drive":7},{"drive":""},"junk"],"memory":{"total":[4,1]}}"#).unwrap();
        let odd = Store::load_from(path.clone());
        assert_eq!(odd.drives.len(), 0, "an entry with a field of the wrong type is unreadable as a whole");
        assert!(odd.load_error.as_deref().is_some_and(|e| e.starts_with("3 drives' saved health history couldn't be read") && e.contains("bad.json")), "{:?}", odd.load_error);
        assert_eq!(odd.memory.total, [4, 1]);
        assert!(path.with_extension("bad.json").exists());
        std::fs::write(&path, r#"{"drives":[{"drive":"key-1","days":[{"day":5},{"day":3},{"day":5,"used":9},{"day":4,"future":1}]}]}"#).unwrap();
        let tamed = Store::load_from(path.clone());
        assert_eq!(tamed.drives[0].days.iter().map(|d| d.day).collect::<Vec<_>>(), [3, 4, 5]);
        // garbage, a newer format: set aside, starting empty, with a notice that says where the old file went
        for damaged in ["not json", "", "[1,2]", r#"{"version":99}"#] {
            std::fs::write(&path, damaged).unwrap();
            let _ = std::fs::remove_file(path.with_extension("bad.json"));
            let s = Store::load_from(path.clone());
            assert!(s.drives.is_empty() && s.load_error.as_deref().is_some_and(|e| e.contains("couldn't be read") && e.contains("was kept as")), "{damaged:?}: {:?}", s.load_error);
            assert!(!path.exists() && std::fs::read_to_string(path.with_extension("bad.json")).unwrap() == damaged);
        }
        // one that can't be set aside (a folder in its place) is left alone, and nothing is saved over it
        std::fs::create_dir_all(path.join("kept")).unwrap();
        let _ = std::fs::remove_file(path.with_extension("bad.json"));
        std::fs::create_dir_all(path.with_extension("bad.json").join("in the way")).unwrap();
        let mut stuck = Store::load_from(path.clone());
        assert!(stuck.load_error.as_deref().is_some_and(|e| e.contains("nothing is saved until Cinder is restarted")), "{:?}", stuck.load_error);
        stuck.record("key-1", &good, 1);
        stuck.save();
        assert!(path.join("kept").is_dir());
        let _ = std::fs::remove_dir_all(&path);
        let _ = std::fs::remove_dir_all(path.with_extension("bad.json"));
        // the default store is memory only
        let mut memory_only = Store::default();
        memory_only.record("key-1", &good, 1);
        memory_only.save();
        assert!(!path.exists());
    }

    #[test]
    fn words_and_the_worst_verdict() {
        assert_eq!([date(20_800), date(0), date(19_782)], ["Dec 13, 2026", "Jan 1, 1970", "Feb 29, 2024"]);
        assert_eq!([span(59), span(60), span(7199), span(7200), span(86400 * 2 - 1), span(86400 * 3)], ["0 minutes", "1 minute", "119 minutes", "2 hours", "47 hours", "3 days"]);
        assert_eq!([kelvin(0.0), kelvin(313.0), kelvin(309.15), kelvin(65535.0)].map(|c| c.map(|c| (c * 100.0).round())), [None, Some(3985.0), Some(3600.0), None]);
        assert_eq!(Attr { id: 200, name: "multi-zone-error-rate".into(), ..Default::default() }.label(), "200 multi zone error rate");
        assert_eq!(Attr { id: 200, name: "attribute-200".into(), ..Default::default() }.label(), "200 (maker-specific)");
        assert_eq!(Attr { id: 5, name: "reallocated-sector-count".into(), ..Default::default() }.label(), "5 Reallocated sectors");
        // the worst of what was read, when it's a problem
        assert_eq!(Health::default().alarm(), None);
        let demo = demo(1_800_000_000);
        assert_eq!(demo.alarm(), Some(Verdict::Critical));
        assert_eq!(demo.drives.iter().map(|d| d.verdict).collect::<Vec<_>>(), [Verdict::Good, Verdict::Attention, Verdict::Critical, Verdict::Unknown]);
    }

    /// The health thread's own pass against this PC's real drives (see live.rs for how to run it): the page's copy
    /// is filled, drive-health.json names every drive by its key with today's snapshot and holds nothing that tells
    /// a drive apart, and neither a second pass nor a restart the same day adds a second snapshot.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "reads the health of this PC's real drives"]
    fn live_pass_saves_one_snapshot_a_day() {
        let mut rig = crate::live::Rig::new();
        let path = crate::settings::health_path();
        let mut store = Store::load_from(path.clone());
        let had = store.drives.len();
        // before the sampler's first sample there are no drives to read: nothing is read, nothing written
        assert!(!pass(&rig.app.shared, &rig.app.ctl, &mut store, true) && store.drives.len() == had);
        (0..2).for_each(|_| rig.tick());
        let (now, offset) = crate::history::clock();
        let (disks, today) = (rig.disks(), day_of(now, offset));
        let began = Instant::now();
        assert!(pass(&rig.app.shared, &rig.app.ctl, &mut store, true));
        let took = began.elapsed();
        {
            let g = rig.app.shared.lock().unwrap();
            let h = &g.health;
            assert!(h.read_at != 0 && !h.busy && h.problems.is_empty() && h.drives.len() == disks.len(), "{:?}", h.problems);
            for (d, disk) in h.drives.iter().zip(&disks) {
                assert!(d.key == disk.key && d.reading.at != 0 && d.verdict != Verdict::Unknown && d.days.len() == 1 && d.days[0].day == today, "{}: read, judged, one snapshot", disk.name);
            }
            println!("the pass took {} ms: {} drives, verdicts {:?}, memory {:?}", took.as_millis(), h.drives.len(), h.drives.iter().map(|d| d.verdict).collect::<Vec<_>>(), h.memory.verdict());
        }
        let text = std::fs::read_to_string(&path).expect("drive-health.json");
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        let saved = v["drives"].as_array().unwrap();
        assert!(v["version"] == 1 && v["memory"].is_object() && saved.len() == disks.len());
        for disk in &disks {
            let past = saved.iter().find(|p| p["drive"] == disk.key.as_str()).unwrap_or_else(|| panic!("{} isn't in the file by its key", disk.name));
            let days = past["days"].as_array().unwrap();
            assert!(days.len() == 1 && days[0]["day"] == today, "{}: today's snapshot, once", disk.name);
            // (every drive of this PC is an NVMe drive that reports these)
            assert!(["used", "written", "media", "spare", "hours"].iter().all(|k| days[0][*k].is_u64()), "{}: the daily counters", disk.name);
        }
        // nothing that tells a drive apart but its key: no serial number, no name, no model
        let serials = crate::live::serials();
        assert!(!serials.is_empty() && serials.iter().all(|s| !crate::live::holds(&text, s)), "a drive's identifier is in the file");
        assert!(disks.iter().all(|d| !text.contains(&d.name) && (d.model.is_empty() || !text.contains(&d.model))));
        println!("drive-health.json: {} bytes, {} drives by key, 1 snapshot each, none of {} identifiers", text.len(), saved.len(), serials.len());

        // the same day again: nothing new, and the file isn't written again
        let written = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(1100));
        assert!(pass(&rig.app.shared, &rig.app.ctl, &mut store, false));
        // and after a restart
        let mut again = Store::load_from(path.clone());
        assert!(again.load_error.is_none() && pass(&rig.app.shared, &rig.app.ctl, &mut again, true));
        assert!(store.drives.iter().chain(&again.drives).all(|p| p.days.len() == 1));
        assert!(std::fs::read_to_string(&path).unwrap() == text && std::fs::metadata(&path).unwrap().modified().unwrap() == written, "the file is as it was");
    }
}
