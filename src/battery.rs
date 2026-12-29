//! The PC's batteries: what they report, how worn they are and how that went over time (the Health page's Battery part).
//! Read on the health thread, never by the window or under the lock on `Shared`: every minute, every 10 seconds while the
//! part is on screen, and on Refresh. The readers are sys/linux/battery.rs (/sys/class/power_supply) and
//! sys/windows/battery.rs (the battery driver's queries); the decoders of what Windows hands over raw are here, so every
//! platform's tests run them. Nothing here ever sets anything: no charge limit, no calibration.
//!
//! What is kept (`settings::battery_path`) is keyed like the drives' (drivekey.rs): a battery's serial number is hashed
//! and dropped where it is read.

use crate::health::{Gap, day_of};
use crate::sampler::Shared;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Seconds between readings, and between them while the page is on screen.
const EVERY_S: u64 = 60;
const WATCHED_S: u64 = 10;
/// Two readings further apart than this have sleep or a closed Cinder between them: nobody knows what the PC did then.
const GAP_S: u64 = 180;
/// The battery's charge is kept once per this many seconds, as a slot of Unix time.
pub const SLOT_S: u64 = 600;
/// How far (in points of charge) a battery has to turn round for it to count: readings waver by a point or two at a
/// charge limit.
const TURN: f32 = 3.0;
/// What is kept: days and charge levels per battery (a week of slots), and batteries remembered.
const KEEP_DAYS: usize = 730;
pub const KEEP_LEVELS: usize = 1008;
const KEEP_BATTERIES: usize = 8;
const MAX_FILE: u64 = 4 << 20;
const VERSION: u32 = 1;
/// Dec 1, 2026: Cinder 1.0 is newer, so an earlier date can't be right (as in health.rs).
const OLDEST: u32 = 20_788;

/// What the battery is doing, as it says itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Status {
    Charging,
    Discharging,
    Full,
    /// Neither charging nor discharging: plugged in at a charge limit, or the other battery of two is in use.
    Idle,
    #[default]
    Unknown,
}

impl Status {
    pub fn words(self) -> &'static str {
        match self {
            Status::Charging => "Charging",
            Status::Discharging => "Discharging",
            Status::Full => "Full",
            Status::Idle => "Not charging",
            Status::Unknown => "Not reported",
        }
    }
}

/// A figure some batteries report and Cinder works out for the others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Figure {
    pub v: f32,
    pub calculated: bool,
}

pub fn reported(v: f32) -> Figure {
    Figure { v, calculated: false }
}

pub fn calculated(v: f32) -> Figure {
    Figure { v, calculated: true }
}

/// What one battery reported; None is "not reported", never 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// A salted hash (drivekey.rs); empty for a battery that couldn't be read. Never the serial number.
    pub key: String,
    /// The system's name for it: "BAT0", "Battery 1".
    pub name: String,
    pub maker: String,
    pub model: String,
    /// What the three capacities are in: "Wh", "Ah" (a battery that counts current), "" when they have no unit.
    pub unit: &'static str,
    pub design: Option<f32>,
    pub full: Option<f32>,
    pub now: Option<f32>,
    pub pct: Option<Figure>,
    pub volts: Option<f32>,
    /// Never negative: `status` says which way it flows.
    pub watts: Option<Figure>,
    pub status: Status,
    /// Seconds until empty while discharging, until full while charging.
    pub left_s: Option<Figure>,
    pub temp_c: Option<f32>,
    pub cycles: Option<u32>,
    /// When it was read (Unix seconds), and why nothing was.
    pub at: u64,
    pub gap: Gap,
}

impl Reading {
    /// How much less the battery holds than when it was new, in % of its design capacity; 0 for one that holds more.
    pub fn wear(&self) -> Option<f32> {
        self.kept().map(|k| (100.0 - k).max(0.0))
    }

    /// The full charge in % of the design capacity. A new battery can hold more than 100.
    pub fn kept(&self) -> Option<f32> {
        Some(self.full? / self.design? * 100.0)
    }

    /// Fills in what the battery left out and the rest gives: its charge in % and the time left. `rate` is what flows, in
    /// the capacities' unit per hour.
    pub fn work_out(&mut self, rate: Option<f32>) {
        if let (None, Some(now), Some(full)) = (self.pct, self.now, self.full) {
            self.pct = Some(calculated((now / full * 100.0).min(100.0)));
        }
        let to_go = match self.status {
            Status::Discharging => self.now,
            Status::Charging => self.full.zip(self.now).map(|(full, now)| (full - now).max(0.0)),
            _ => None,
        };
        if let (None, Some(to_go), Some(rate)) = (self.left_s, to_go, rate) {
            // (next to no current gives weeks: no figure anybody can use)
            self.left_s = Some(to_go / rate * 3600.0).filter(|s| *s < 72.0 * 3600.0).map(calculated);
        }
    }
}

/// Text from a battery's firmware, fit to be shown: printable and of a sane length.
pub fn clean(s: &str) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(64).collect::<String>().trim_end().to_string()
}

/// A figure within what a battery can have, else not reported.
pub fn within(v: f32, most: f32) -> Option<f32> {
    (v > 0.0 && v < most).then_some(v)
}

/// One day of a battery, for as long as Cinder was open.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// Days since 1970 on this PC's calendar.
    pub day: u32,
    /// The day's first reading: the full charge in the battery's unit, and the wear in %.
    pub full: Option<f32>,
    pub wear: Option<f32>,
    /// How often it was charged, how many points of charge were used, and seconds on battery and watched in all.
    pub charges: u32,
    pub used: f32,
    pub battery_s: u32,
    pub watched_s: u32,
}

/// A battery's saved past.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    pub battery: String,
    /// The unit of its days' `full`.
    unit: String,
    /// Where its charge last turned: the lowest since it began to fall, or the highest since it began to rise. Kept, so
    /// that a restart in the middle of a charge doesn't count it twice.
    turn: Option<f32>,
    rising: bool,
    pub days: Vec<Day>,
    /// Its charge over the last days: (Unix time / `SLOT_S`, %), oldest first.
    pub levels: Vec<(u32, u8)>,
    /// The reading before: when, its charge and whether it was discharging.
    #[serde(skip)]
    last: Option<(u64, f32, bool)>,
}

impl Past {
    /// Takes in a reading of `now` on `day`; true when it brought something to save at once (a new day, a charge).
    fn add(&mut self, r: &Reading, now: u64, day: u32) -> bool {
        // days and levels saved while the clock ran ahead go. Only a few days, though: a clock that fell back leaves the
        // whole real past ahead of it, and that stays
        // shortcut: the levels of a clock set back that much are lost with it: a week's graph, not the battery's history
        if self.days.iter().filter(|d| d.day > day + 1).count() <= 3 {
            self.days.retain(|d| d.day <= day + 1);
        }
        let slot = (now / SLOT_S) as u32;
        self.levels.retain(|l| l.0 <= slot);
        if self.unit != r.unit && !r.unit.is_empty() {
            // another driver counts in another unit: the old figures can't stand beside the new ones
            self.days.iter_mut().for_each(|d| d.full = None);
            self.unit = r.unit.into();
        }
        let (at, new) = match self.days.binary_search_by_key(&day, |d| d.day) {
            Ok(i) => (i, false),
            Err(i) => {
                self.days.insert(i, Day { day, ..Default::default() });
                let over = self.days.len().saturating_sub(KEEP_DAYS);
                self.days.drain(..over);
                // (a day before two years of later ones is the one that just went)
                match i.checked_sub(over) {
                    Some(i) => (i, true),
                    None => return false,
                }
            }
        };
        let d = &mut self.days[at];
        d.full = d.full.or(r.full.filter(|_| !r.unit.is_empty()));
        d.wear = d.wear.or(r.wear());
        let mut charged = false;
        let on = r.status == Status::Discharging;
        if let Some(pct) = r.pct.map(|p| p.v) {
            // only what was watched: over a gap nobody knows when the charge was used, nor for how long
            if let Some((then, was, on_then)) = self.last
                && let Some(secs) = now.checked_sub(then).filter(|s| *s <= GAP_S)
            {
                d.watched_s += secs as u32;
                if on && on_then {
                    d.battery_s += secs as u32;
                    d.used += (was - pct).max(0.0);
                }
            }
            let turn = self.turn.get_or_insert(pct);
            if self.rising {
                *turn = turn.max(pct);
                if pct <= *turn - TURN {
                    (self.rising, *turn) = (false, pct);
                }
            } else {
                *turn = turn.min(pct);
                if pct >= *turn + TURN {
                    (self.rising, *turn, charged) = (true, pct, true);
                    d.charges += 1;
                }
            }
            if self.levels.last().is_none_or(|l| l.0 < slot) {
                self.levels.push((slot, pct.round() as u8));
                self.levels.drain(..self.levels.len().saturating_sub(KEEP_LEVELS));
            }
            self.last = Some((now, pct, on));
        }
        new || charged
    }
}

#[derive(Serialize)]
struct Saved<'a> {
    version: u32,
    batteries: &'a [Past],
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Loaded {
    version: u32,
    batteries: Vec<serde_json::Value>, // one by one: a bad entry costs only itself
}

/// battery-health.json. The default keeps it in memory only.
#[derive(Default)]
pub struct Store {
    batteries: Vec<Past>,
    pub load_error: Option<String>,
    save_error: Option<String>,
    path: Option<PathBuf>,
    /// Something isn't in the file yet, and when it was last written.
    unsaved: bool,
    saved: Option<Instant>,
}

impl Store {
    pub fn load_from(path: PathBuf) -> Self {
        let read = crate::settings::read_saved(&path, MAX_FILE).and_then(|b| b.map_or(Ok(Loaded::default()), |b| serde_json::from_slice::<Loaded>(&b).map_err(|e| e.to_string())))
            .and_then(|f| if f.version > VERSION { Err(format!("it was written by a newer Cinder (format {})", f.version)) } else { Ok(f) });
        let aside = path.with_extension("bad.json");
        let kept = |done: bool| if done { format!(" The old file was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
        let (mut batteries, said, keep) = match read {
            Ok(file) => {
                let n = file.batteries.len();
                let good: Vec<Past> = file.batteries.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
                let lost = n - good.len();
                if lost == 0 {
                    (good, None, true)
                } else {
                    let copied = crate::settings::set_aside(&path, &aside, std::fs::copy);
                    (good, Some(format!("The saved history of {lost} batter{} couldn't be read and is left out.{}", if lost == 1 { "y" } else { "ies" }, kept(copied))), copied)
                }
            }
            Err(e) => {
                let moved = crate::settings::set_aside(&path, &aside, std::fs::rename);
                (Vec::new(), Some(format!("The saved battery history couldn't be read ({e}), so it starts again from today.{}", kept(moved))), moved)
            }
        };
        if let Some(said) = &said {
            crate::diag::log(&format!("battery: {said}"));
        }
        // nothing a hand-edited file holds may upset the page: in order, one each, bounded, and figures that can be right
        batteries.retain(|b| !b.battery.is_empty() && b.battery.len() <= 64);
        batteries.truncate(KEEP_BATTERIES);
        for b in &mut batteries {
            b.turn = b.turn.filter(|t| (0.0..=100.0).contains(t));
            b.days.sort_by_key(|d| d.day);
            b.days.dedup_by_key(|d| d.day);
            b.days.drain(..b.days.len().saturating_sub(KEEP_DAYS));
            for d in &mut b.days {
                (d.full, d.wear) = (d.full.and_then(|v| within(v, 1000.0)), d.wear.filter(|w| (0.0..=100.0).contains(w)));
                d.used = if d.used.is_finite() { d.used.clamp(0.0, 1e5) } else { 0.0 };
                (d.battery_s, d.watched_s, d.charges) = (d.battery_s.min(90_000), d.watched_s.min(90_000), d.charges.min(1440));
            }
            b.levels.retain(|l| l.1 <= 100);
            b.levels.sort_by_key(|l| l.0);
            b.levels.dedup_by_key(|l| l.0);
            b.levels.drain(..b.levels.len().saturating_sub(KEEP_LEVELS));
        }
        Store { batteries, load_error: said, path: keep.then_some(path), ..Default::default() }
    }

    /// Takes in one reading of every battery and gives what the page shows. Saves when there is reason to.
    fn take_in(&mut self, readings: Vec<Reading>, now: u64, offset: i64, temporary: Option<&str>) -> Vec<Battery> {
        let (day, mut urgent) = (day_of(now, offset), false);
        let mut out: Vec<Battery> = readings.into_iter().map(|reading| {
            if reading.key.is_empty() {
                return Battery { reading, ..Default::default() };
            }
            let i = self.batteries.iter().position(|b| b.battery == reading.key).unwrap_or_else(|| {
                if self.batteries.len() >= KEEP_BATTERIES
                    && let Some(oldest) = (0..self.batteries.len()).min_by_key(|i| self.batteries[*i].days.last().map_or(0, |d| d.day))
                {
                    self.batteries.remove(oldest);
                }
                self.batteries.push(Past { battery: reading.key.clone(), ..Default::default() });
                self.batteries.len() - 1
            });
            let past = &mut self.batteries[i];
            // (a clock that can't be right adds nothing to the history)
            if day >= OLDEST {
                urgent |= past.add(&reading, now, day);
                self.unsaved = true;
            }
            Battery { days: past.days.iter().filter(|d| d.day <= day + 1).cloned().collect(), levels: past.levels.clone(), reading, problems: Vec::new() }
        }).collect();
        if temporary.is_none() && (urgent || self.saved.is_none_or(|t| t.elapsed() >= Duration::from_secs(3600))) {
            self.save();
        }
        let lost = temporary.map(|what| format!("Cinder can't {what} {}, so it can't tell which saved history belongs to which battery. Nothing here is saved until your account can {what} that file and Cinder is restarted.", crate::settings::drive_salt_path().display()));
        let problems: Vec<String> = self.load_error.iter().chain(&self.save_error).cloned().chain(lost).collect();
        out.iter_mut().for_each(|b| b.problems.clone_from(&problems));
        out
    }

    /// Writes the file, where something isn't in it yet. Never under the lock on `Shared`.
    fn save(&mut self) {
        let Some(path) = self.path.as_ref().filter(|_| self.unsaved) else { return };
        let done = serde_json::to_vec(&Saved { version: VERSION, batteries: &self.batteries }).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(path, &b).map_err(|e| e.to_string()));
        self.unsaved = done.is_err();
        self.saved = Some(Instant::now());
        self.save_error = done.err().map(|e| format!("The battery history couldn't be saved: {e}"));
    }
}

/// One battery (`Shared::batteries`).
#[derive(Clone, Default)]
pub struct Battery {
    pub reading: Reading,
    /// Its saved days and charge levels, oldest first.
    pub days: Vec<Day>,
    pub levels: Vec<(u32, u8)>,
    /// The saved history couldn't be read or written (the same for every battery).
    pub problems: Vec<String>,
}

/// How a battery was used while Cinder watched.
#[derive(Debug, PartialEq)]
pub struct Use {
    /// The first day, and how many days there are from it to today.
    pub since: u32,
    pub span: u32,
    pub watched_s: u64,
    pub battery_s: u64,
    /// Points of charge used on battery (100 = one full charge).
    pub used: f32,
    /// Over the last four weeks, or None before there is a week to judge from.
    pub charges_a_week: Option<f32>,
}

/// What a battery's `days` add up to on the day `today`; None before the first.
pub fn usage(days: &[Day], today: u32) -> Option<Use> {
    let since = days.first()?.day;
    let span = (today + 1).saturating_sub(since).max(1);
    let recent = span.min(28);
    let charges: u32 = days.iter().filter(|d| d.day + recent > today).map(|d| d.charges).sum();
    Some(Use {
        since,
        span,
        watched_s: days.iter().map(|d| d.watched_s as u64).sum(),
        battery_s: days.iter().map(|d| d.battery_s as u64).sum(),
        used: days.iter().map(|d| d.used).sum(),
        charges_a_week: (span >= 7).then(|| charges as f32 * 7.0 / recent as f32),
    })
}

/// When the Battery part was last drawn (Unix seconds).
static WANTED: AtomicU64 = AtomicU64::new(0);

/// The Battery part is on screen: it is read more often from now on, until this stops being called.
pub fn wanted() {
    let now = crate::tune::unix_now();
    if now.abs_diff(WANTED.swap(now, Relaxed)) > WATCHED_S {
        crate::health::wake(); // the thread may be waiting out its minute
    }
}

/// What the health thread has, kept here for `closing`.
static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// The window has closed: what the last hour added is written.
/// shortcut: a killed process loses up to an hour of use and charge levels, save more often if that turns out to matter
pub fn closing() {
    if let Some(store) = STORE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().filter(|_| crate::drivekey::temporary().is_none()) {
        store.save();
    }
}

/// The health thread's side: when the batteries were last read.
pub struct Watch {
    read: Option<Instant>,
}

impl Watch {
    pub fn load() -> Self {
        *STORE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Store::load_from(crate::settings::battery_path()));
        Watch { read: None }
    }

    /// How long until the next reading is due.
    pub fn wait(&self) -> Duration {
        let every = if crate::tune::unix_now().abs_diff(WANTED.load(Relaxed)) <= WATCHED_S { WATCHED_S } else { EVERY_S };
        self.read.map_or(Duration::ZERO, |t| Duration::from_secs(every).saturating_sub(t.elapsed()))
    }

    /// Reads the batteries when it is time to, or when `asked`.
    pub fn pass(&mut self, shared: &Mutex<Shared>, asked: bool) {
        if !asked && !self.wait().is_zero() {
            return;
        }
        self.read = Some(Instant::now());
        let readings = crate::sys::battery::batteries();
        let (now, offset) = crate::history::clock();
        let list = {
            let mut store = STORE.lock().unwrap_or_else(|e| e.into_inner());
            // (the keys' salt is only looked at, and made, on a PC with a battery)
            let temporary = if readings.is_empty() { None } else { crate::drivekey::temporary() };
            store.get_or_insert_default().take_in(readings, now, offset, temporary)
        };
        shared.lock().unwrap().batteries = list;
    }
}

/// The batteries in lines for the test report; one that says so on a PC without. Never a serial number or a key.
pub fn report(batteries: &[Battery]) -> Vec<String> {
    if batteries.is_empty() {
        return vec!["battery: none found".into()];
    }
    batteries.iter().map(|b| {
        let r = &b.reading;
        if let Some((state, why)) = r.gap.words() {
            return format!("battery {}: {state} ({why})", r.name);
        }
        let n = |v: Option<f32>, unit: &str| v.map_or("not reported".into(), |v| format!("{v:.1}{}{unit}", if unit.starts_with('%') { "" } else { " " }));
        let figure = |f: Option<Figure>, unit: &str| f.map_or("not reported".into(), |f| format!("{:.1}{}{unit}{}", f.v, if unit == "%" { "" } else { " " }, if f.calculated { " (calculated)" } else { "" }));
        let who = [r.maker.as_str(), r.model.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        format!(
            "battery {}: {} · {} · charge {} · design {} · full {} · wear {} · {} · rate {} · temperature {} · cycles {} · {} days kept",
            r.name, if who.is_empty() { "maker and model not reported" } else { &who }, r.status.words().to_lowercase(), figure(r.pct, "%"), n(r.design, r.unit), n(r.full, r.unit), n(r.wear(), "% (calculated)"),
            n(r.volts, "V"), figure(r.watts, "W"), n(r.temp_c, "°C"), r.cycles.map_or("not reported".into(), |c| c.to_string()), b.days.len()
        )
    }).collect()
}

/// Windows' numbers for "not known": BATTERY_UNKNOWN_CAPACITY (and _VOLTAGE, _TIME) and BATTERY_UNKNOWN_RATE.
#[cfg(any(windows, test))]
const UNKNOWN: u32 = u32::MAX;
#[cfg(any(windows, test))]
const UNKNOWN_RATE: u32 = 0x8000_0000;

/// A battery from Windows' answers: a BATTERY_INFORMATION (36 bytes), a BATTERY_STATUS (16; None when that failed), the
/// temperature in tenths of a kelvin and the seconds left, where it gives those. None for what isn't the PC's own
/// battery: a UPS on USB.
#[cfg(any(windows, test))]
pub fn windows(info: &[u8], status: Option<&[u8]>, temp: Option<u32>, left: Option<u32>) -> Option<Reading> {
    let u32_at = |b: &[u8], o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap_or_default()));
    let can = u32_at(info, 0)?;
    // BATTERY_SYSTEM_BATTERY, and not BATTERY_IS_SHORT_TERM
    if can & 0x8000_0000 == 0 || can & 0x2000_0000 != 0 || info.len() < 36 {
        return None;
    }
    // BATTERY_CAPACITY_RELATIVE: capacities and rate are shares of something, in no unit
    let relative = can & 0x4000_0000 != 0;
    let amount = |v: Option<u32>| v.filter(|v| *v != UNKNOWN).map(|v| v as f32 / 1000.0);
    let most = if relative { f32::MAX } else { 1000.0 };
    let mut r = Reading {
        unit: if relative { "" } else { "Wh" },
        design: amount(u32_at(info, 12)).and_then(|v| within(v, most)),
        full: amount(u32_at(info, 16)).and_then(|v| within(v, most)),
        // many batteries give 0 for "not counted"
        cycles: u32_at(info, 32).filter(|n| *n > 0 && *n < 100_000),
        temp_c: temp.map(|t| t as f32 / 10.0 - 273.15).filter(|t| (-40.0..=120.0).contains(t)),
        ..Default::default()
    };
    let mut rate = None;
    if let Some(st) = status.filter(|b| b.len() >= 16) {
        let at = |o: usize| u32_at(st, o);
        r.now = amount(at(4)).filter(|v| *v < most);
        r.volts = amount(at(8)).and_then(|v| within(v, 100.0));
        rate = at(12).filter(|v| *v != UNKNOWN_RATE && !relative).map(|v| (v as i32).unsigned_abs() as f32 / 1000.0).filter(|w| *w < 1000.0);
        r.watts = rate.map(reported);
        // BATTERY_CHARGING, BATTERY_DISCHARGING
        r.status = match at(0)? {
            s if s & 4 != 0 => Status::Charging,
            s if s & 2 != 0 => Status::Discharging,
            _ if r.now.zip(r.full).is_some_and(|(now, full)| now >= full) => Status::Full,
            _ => Status::Idle,
        };
    }
    if r.status == Status::Discharging {
        r.left_s = left.filter(|s| *s != UNKNOWN && *s > 0 && *s < 72 * 3600).map(|s| reported(s as f32));
    }
    r.work_out(rate.filter(|w| *w > 0.0));
    Some(r)
}

/// Whether the PC runs from its battery, by GetSystemPowerStatus' ACLineStatus (0 off, 1 on, 255 not known) and
/// BatteryFlag (128 = there is no battery, 255 = not known).
#[cfg(any(windows, test))]
pub fn windows_power(line: u8, flag: u8) -> Option<bool> {
    match line {
        _ if flag != 255 && flag & 128 != 0 => None,
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Made-up batteries for the tests and the screenshots: a worn one in use, a new one that counts current and reports
/// little, and one Windows wouldn't let the account read. `now` is the time they were "read" at.
#[cfg(test)]
pub fn demo(now: u64) -> Vec<Battery> {
    let (today, slot) = ((now / 86400) as u32, (now / SLOT_S) as u32);
    let mut worn = Reading { key: "example-1".into(), name: "BAT0".into(), maker: "Example Maker".into(), model: "EX-90".into(), unit: "Wh", design: Some(90.0), full: Some(74.7), now: Some(46.3), pct: Some(reported(62.0)), volts: Some(15.42), watts: Some(reported(18.6)), status: Status::Discharging, temp_c: Some(31.4), cycles: Some(212), at: now - 4, ..Default::default() };
    worn.work_out(Some(18.6));
    let days = (0..120u32).map(|i| Day { day: today - 119 + i, full: Some(78.0 - i as f32 * 0.0275), wear: Some((90.0 - 78.0 + i as f32 * 0.0275) / 0.9), charges: (i % 3 == 0) as u32, used: 38.0, battery_s: 7_500, watched_s: 21_600 }).collect();
    // two charges a day, and nothing for the nights
    let levels = (0..KEEP_LEVELS as u32).filter(|i| i % 144 > 45).map(|i| (slot - KEEP_LEVELS as u32 + 1 + i, (62.0 + 30.0 * ((KEEP_LEVELS as f32 - 1.0 - i as f32) / 23.0).sin()) as u8)).collect();
    let little = Reading { key: "example-2".into(), name: "BAT1".into(), unit: "Ah", design: Some(3.0), full: Some(3.05), now: Some(3.05), pct: Some(calculated(100.0)), status: Status::Full, at: now - 4, ..Default::default() };
    let refused = Reading { name: "Battery 3".into(), gap: Gap::Restricted("Windows doesn't let this account read the battery.".into()), at: now - 4, ..Default::default() };
    vec![Battery { reading: worn, days, levels, ..Default::default() }, Battery { reading: little, ..Default::default() }, Battery { reading: refused, ..Default::default() }]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;
    const TODAY: u32 = (NOW / 86400) as u32;

    fn at(pct: f32, status: Status) -> Reading {
        Reading { key: "example".into(), unit: "Wh", design: Some(95.0), full: Some(72.0), pct: Some(reported(pct)), status, ..Default::default() }
    }

    fn info(can: u32, design: u32, full: u32, cycles: u32) -> [u8; 36] {
        let mut b = [0u8; 36];
        for (o, v) in [(0, can), (12, design), (16, full), (32, cycles)] {
            b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    fn status(state: u32, now: u32, mv: u32, rate: i32) -> [u8; 16] {
        let mut b = [0u8; 16];
        for (o, v) in [(0, state), (4, now), (8, mv), (12, rate as u32)] {
            b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    /// The numbers of the first case are those of a real MSI laptop's battery, as Windows' own classes give them; the rest are made up.
    #[test]
    fn windows_answers_are_read() {
        let own = 0x8000_0000;
        let r = windows(&info(own, 95_000, 72_762, 0), Some(&status(1, 70_422, 16_220, 0)), None, Some(u32::MAX)).unwrap();
        assert_eq!((r.unit, r.design, r.full, r.now, r.volts, r.status, r.watts), ("Wh", Some(95.0), Some(72.762), Some(70.422), Some(16.22), Status::Idle, Some(reported(0.0))));
        assert_eq!((r.cycles, r.temp_c, r.left_s), (None, None, None), "0 cycles is a battery that doesn't count them");
        let (wear, pct) = (r.wear().unwrap(), r.pct.unwrap());
        assert!((wear - 23.408).abs() < 0.01 && (r.kept().unwrap() + wear - 100.0).abs() < 0.001 && (pct.v - 96.78).abs() < 0.01 && pct.calculated);
        // in use: the time left is the battery's own where it has one, else worked out
        let used = |left| windows(&info(own, 95_000, 72_000, 41), Some(&status(2, 36_000, 15_000, -18_000)), Some(3042), left).unwrap();
        let r = used(Some(5400));
        assert_eq!((r.status, r.watts, r.left_s, r.cycles), (Status::Discharging, Some(reported(18.0)), Some(reported(5400.0)), Some(41)));
        assert!((r.temp_c.unwrap() - 31.05).abs() < 0.01);
        assert_eq!(used(None).left_s, Some(calculated(7200.0)));
        // charging: the time until full
        let r = windows(&info(own, 95_000, 72_000, 0), Some(&status(1 | 4, 36_000, 16_000, 36_000)), None, Some(99)).unwrap();
        assert_eq!((r.status, r.left_s), (Status::Charging, Some(calculated(3600.0))));
        assert_eq!(windows(&info(own, 95_000, 72_000, 0), Some(&status(1, 72_000, 16_000, 0)), None, None).unwrap().status, Status::Full);
        // every "not known", and a battery that answers with zeros: nothing is made of them
        let r = windows(&info(own, u32::MAX, u32::MAX, u32::MAX), Some(&status(2, u32::MAX, u32::MAX, i32::MIN)), Some(u32::MAX), Some(u32::MAX)).unwrap();
        assert_eq!(r, Reading { unit: "Wh", status: Status::Discharging, ..Default::default() });
        let r = windows(&info(own, 0, 0, 0), Some(&status(0, 0, 0, 0)), Some(0), Some(0)).unwrap();
        assert_eq!((r.design, r.full, r.volts, r.wear(), r.pct, r.temp_c), (None, None, None, None, None, None));
        // the status didn't answer: what is known stays
        let r = windows(&info(own, 95_000, 72_000, 0), None, None, None).unwrap();
        assert_eq!((r.status, r.now, r.wear().is_some()), (Status::Unknown, None, true));
        // capacities without a unit: the shares still hold
        let r = windows(&info(own | 0x4000_0000, 100, 80, 0), Some(&status(2, 40, 12_000, -5)), None, None).unwrap();
        assert_eq!((r.unit, r.watts, r.pct, r.left_s, r.wear().unwrap().round()), ("", None, Some(calculated(50.0)), None, 20.0));
        // a UPS on USB isn't the PC's battery, however it presents itself; nor is a short answer
        assert!(windows(&info(0, 95_000, 72_000, 0), None, None, None).is_none() && windows(&info(own | 0x2000_0000, 95_000, 72_000, 0), None, None, None).is_none());
        assert!((0..36).all(|n| windows(&info(own, 95_000, 72_000, 0)[..n], None, None, None).is_none()));
        assert_eq!(windows(&info(own, 95_000, 72_000, 0), Some(&[1; 7]), None, None).unwrap().status, Status::Unknown);
        // on battery or not: a desktop (flag 128) and what Windows doesn't know are neither
        assert_eq!([windows_power(0, 1), windows_power(1, 8), windows_power(1, 128), windows_power(0, 128), windows_power(255, 255), windows_power(0, 255), windows_power(7, 0)], [Some(true), Some(false), None, None, None, Some(true), None]);
    }

    #[test]
    fn a_new_battery_isnt_worn_and_little_current_gives_no_time() {
        let r = Reading { design: Some(50.0), full: Some(52.0), ..Default::default() };
        assert_eq!((r.wear(), r.kept()), (Some(0.0), Some(104.0)));
        assert_eq!((Reading { full: Some(50.0), ..Default::default() }).wear(), None);
        let mut r = Reading { now: Some(50.0), full: Some(48.0), status: Status::Discharging, ..Default::default() };
        r.work_out(Some(0.01));
        assert_eq!((r.pct, r.left_s), (Some(calculated(100.0)), None));
        assert_eq!(clean(&format!(" Example\0\n{} ", "x".repeat(500))).len(), 64);
    }

    #[test]
    fn charges_are_counted_once_and_only_watched_use_counts() {
        let mut p = Past::default();
        let mut t = NOW;
        let mut feed = |p: &mut Past, dt: u64, pct: f32, s: Status| {
            t += dt;
            p.add(&at(pct, s), t, TODAY)
        };
        assert!(feed(&mut p, 0, 60.0, Status::Discharging), "a new day is saved at once");
        for pct in [59.0, 58.0, 57.0] {
            assert!(!feed(&mut p, 60, pct, Status::Discharging));
        }
        assert_eq!((p.days[0].battery_s, p.days[0].watched_s, p.days[0].used, p.days[0].charges), (180, 180, 3.0, 0));
        // plugged in: one charge, counted when it has risen by 3
        assert!(!feed(&mut p, 60, 58.0, Status::Charging) && !feed(&mut p, 60, 59.0, Status::Charging) && feed(&mut p, 60, 60.0, Status::Charging));
        // Cinder is closed and opened in the middle of it: still the same one
        let mut p: Past = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        for pct in [75.0, 80.0, 79.0, 80.0, 79.0, 78.0, 80.0] {
            assert!(!feed(&mut p, 60, pct, Status::Idle), "wavering at a charge limit isn't charging");
        }
        assert_eq!((p.days[0].charges, p.days[0].battery_s), (1, 180));
        // eight hours asleep on battery: neither time nor use is made up, and the charge after it is a new one
        feed(&mut p, 60, 80.0, Status::Discharging);
        let before = p.days[0].clone();
        feed(&mut p, 8 * 3600, 60.0, Status::Discharging);
        assert_eq!(p.days[0], before);
        assert!(feed(&mut p, 60, 90.0, Status::Charging) && p.days[0].charges == 2);
        // the clock is set back an hour: no time runs backwards, and no level lies ahead
        let watched = p.days[0].watched_s;
        p.add(&at(90.0, Status::Charging), NOW - 3600, TODAY);
        assert!(p.days[0].watched_s == watched && p.levels == [(((NOW - 3600) / SLOT_S) as u32, 90)]);
    }

    #[test]
    fn a_long_run_keeps_its_caps_and_wrong_clocks_do_no_harm() {
        let mut p = Past::default();
        // 800 days, a reading every ten minutes for two hours of each
        for day in 0..800u32 {
            for i in 0..12u64 {
                p.add(&at(50.0 + i as f32, Status::Charging), (TODAY + day) as u64 * 86400 + i * SLOT_S, TODAY + day);
            }
        }
        assert_eq!((p.days.len(), p.levels.len(), p.days.last().unwrap().day), (KEEP_DAYS, KEEP_LEVELS, TODAY + 799));
        // and twice in the same ten minutes is one point
        let (now, n) = ((TODAY + 800) as u64 * 86400, p.levels.last().copied());
        p.add(&at(70.0, Status::Idle), now, TODAY + 800);
        p.add(&at(71.0, Status::Idle), now + 60, TODAY + 800);
        assert!(p.levels.last() == Some(&((now / SLOT_S) as u32, 70)) && p.levels.last().copied() != n && p.levels.len() == KEEP_LEVELS);
        // a file of the largest size stays far under what is read back
        let all: Vec<Past> = (0..KEEP_BATTERIES).map(|_| p.clone()).collect();
        let size = serde_json::to_vec(&Saved { version: VERSION, batteries: &all }).unwrap().len() as u64;
        assert!(size < MAX_FILE / 2, "{size}");
        // the clock fell back two years: the past stays, and a day before all of it that has no room is left out
        let kept = p.days.clone();
        p.add(&at(70.0, Status::Idle), NOW, TODAY);
        assert_eq!(p.days, kept);
        // it ran a day or two ahead: those go
        let mut p = Past::default();
        for day in [TODAY, TODAY + 5, TODAY + 1] {
            p.add(&at(50.0, Status::Idle), day as u64 * 86400, day);
        }
        assert_eq!(p.days.iter().map(|d| d.day).collect::<Vec<_>>(), [TODAY, TODAY + 1]);
        // before Cinder existed: shown, never kept
        let mut store = Store::default();
        let shown = store.take_in(vec![at(50.0, Status::Idle)], 86400, 0, None);
        assert!(shown.len() == 1 && shown[0].days.is_empty() && store.batteries[0].days.is_empty());
    }

    #[test]
    fn a_swapped_battery_has_its_own_history() {
        let mut store = Store::default();
        let other = Reading { key: "other".into(), ..at(30.0, Status::Discharging) };
        store.take_in(vec![at(80.0, Status::Discharging)], NOW, 0, None);
        assert!(store.take_in(Vec::new(), NOW + 60, 0, None).is_empty(), "taken out");
        let shown = store.take_in(vec![other.clone()], NOW + 120, 0, None);
        assert_eq!((shown[0].days[0].used, shown[0].levels[0].1), (0.0, 30), "the fall from 80 to 30 is no use of either");
        // two at once, and one that can't be read beside them has no history
        let shown = store.take_in(vec![at(79.0, Status::Discharging), other, Reading { gap: Gap::Failed("why".into()), ..Default::default() }], NOW + 180, 0, None);
        assert_eq!((shown.len(), store.batteries.len(), shown[0].days.len(), shown[2].days.len()), (3, 2, 1, 0));
        // more than are remembered: the one longest unseen goes
        for n in 0..KEEP_BATTERIES as u64 {
            store.take_in(vec![Reading { key: format!("b{n}"), ..at(50.0, Status::Idle) }], NOW + (n + 1) * 86400, 0, None);
        }
        assert!(store.batteries.len() == KEEP_BATTERIES && store.batteries.iter().all(|b| b.battery.starts_with('b')));
        // another driver counts in another unit: the old capacities don't stand beside the new
        let mut p = Past::default();
        p.add(&at(50.0, Status::Idle), NOW, TODAY);
        p.add(&Reading { unit: "Ah", full: Some(4.1), ..at(50.0, Status::Idle) }, NOW + 86400, TODAY + 1);
        assert_eq!(p.days.iter().map(|d| d.full).collect::<Vec<_>>(), [None, Some(4.1)]);
    }

    #[test]
    fn the_file_is_saved_seldom_and_a_damaged_one_is_kept() {
        let dir = crate::settings::home().join(format!("battery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("battery-health.json");
        let mut store = Store::load_from(path.clone());
        assert!(store.load_error.is_none());
        // keys that match no other start's are never saved, and the page says so
        assert!(store.take_in(vec![at(50.0, Status::Idle)], NOW, 0, Some("read"))[0].problems[0].contains("Cinder can't read") && !path.exists());
        let mut store = Store::load_from(path.clone());
        store.take_in(vec![at(50.0, Status::Idle)], NOW, 0, None);
        let first = std::fs::read(&path).unwrap();
        for i in 1..30 {
            store.take_in(vec![at(50.0, Status::Idle)], NOW + i * 60, 0, None);
        }
        assert_eq!(std::fs::read(&path).unwrap(), first, "nothing within the hour");
        store.save(); // as `closing` does
        let back = Store::load_from(path.clone());
        assert!(back.load_error.is_none() && back.batteries[0].days[0].watched_s == 29 * 60 && back.batteries[0].levels.len() == 3);
        let text = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        assert!(!text.contains("erial"), "{text}");
        // one entry of another shape costs only itself; figures that can't be right aren't taken
        std::fs::write(&path, r#"{"version":1,"batteries":[7,{"battery":"a","days":[{"day":20900,"full":-4,"wear":900,"used":1e30,"battery_s":4000000000},{"day":20800},{"day":20900}],"levels":[[5,200],[9,50],[4,40]]}]}"#).unwrap();
        let s = Store::load_from(path.clone());
        assert!(s.load_error.as_ref().is_some_and(|e| e.contains("history of 1 battery")) && path.with_extension("bad.json").exists());
        let d = &s.batteries[0].days;
        assert_eq!((d.len(), d[0].day, d[1].full, d[1].wear, d[1].used, d[1].battery_s, s.batteries[0].levels.clone()), (2, 20800, None, None, 1e5, 90_000, vec![(4, 40), (9, 50)]));
        // not JSON, and a newer Cinder's: set aside, and a new one begins
        for text in ["damaged", r#"{"version":2,"batteries":[]}"#] {
            std::fs::write(&path, text).unwrap();
            let s = Store::load_from(path.clone());
            assert!(s.load_error.is_some() && s.batteries.is_empty() && !path.exists() && std::fs::read_to_string(path.with_extension("bad.json")).unwrap() == text);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn use_adds_up_and_a_rate_takes_a_week() {
        let day = |n: u32, charges| Day { day: TODAY - n, charges, used: 50.0, battery_s: 3600, watched_s: 7200, ..Default::default() };
        assert_eq!(usage(&[], TODAY), None);
        let u = usage(&[day(2, 1), day(0, 2)], TODAY).unwrap();
        assert_eq!(u, Use { since: TODAY - 2, span: 3, watched_s: 14400, battery_s: 7200, used: 100.0, charges_a_week: None });
        // over the last four weeks only, days without Cinder included
        let u = usage(&[day(60, 40), day(27, 3), day(1, 5)], TODAY).unwrap();
        assert_eq!((u.span, u.charges_a_week), (61, Some(2.0)));
        assert_eq!(usage(&[day(6, 1), day(0, 2)], TODAY).unwrap().charges_a_week, Some(3.0));
    }

    #[test]
    fn the_reports_lines_hold_no_key() {
        assert_eq!(report(&[]), ["battery: none found"]);
        let lines = report(&demo(NOW));
        assert_eq!(lines[0], "battery BAT0: Example Maker EX-90 · discharging · charge 62.0% · design 90.0 Wh · full 74.7 Wh · wear 17.0% (calculated) · 15.4 V · rate 18.6 W · temperature 31.4 °C · cycles 212 · 120 days kept");
        assert!(lines[1].contains("maker and model not reported") && lines[1].contains("cycles not reported") && lines[2].contains("Needs more rights") && !lines.concat().contains("example-"), "{lines:?}");
    }

    /// This PC's own batteries, twice, for a comparison with what the system's own tools say.
    #[test]
    #[ignore = "reads this PC's real batteries"]
    fn live_batteries() {
        let started = Instant::now();
        let all = crate::sys::battery::batteries();
        println!("{} batteries in {:?}; on battery: {:?}", all.len(), started.elapsed(), crate::sys::battery::on_battery());
        let again = crate::sys::battery::batteries();
        assert!(all.iter().zip(&again).all(|(a, b)| a.key == b.key && a.name == b.name), "the same battery has the same key");
        let shown: Vec<Battery> = all.into_iter().map(|reading| Battery { reading, ..Default::default() }).collect();
        for (line, b) in report(&shown).iter().zip(&shown) {
            println!("{line}\n  {:?}", Reading { key: "(left out)".into(), ..b.reading.clone() });
        }
    }
    /// The health thread's side on this PC, for half a minute with the page "on screen" (a test's files are in a
    /// temporary home): the readings' pace, what is saved, and the sampler's own word on the power.
    #[test]
    #[ignore = "reads this PC's real batteries for half a minute"]
    fn live_watch() {
        let shared = Mutex::new(Shared::default());
        let mut watch = Watch::load();
        let (started, mut at) = (Instant::now(), Vec::new());
        while started.elapsed() < Duration::from_secs(32) {
            WANTED.store(crate::tune::unix_now(), Relaxed);
            let before = watch.read;
            watch.pass(&shared, false);
            if watch.read != before {
                at.push(started.elapsed().as_secs());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        closing();
        println!("read at {at:?} s; the sampler says on battery: {:?}", crate::sys::Sampler::new(None, true).0.sample(false, None).on_battery);
        for b in &shared.lock().unwrap().batteries {
            println!("{:?} · levels {:?} · problems {:?}", b.days, b.levels, b.problems);
        }
        println!("file: {:?} bytes", std::fs::metadata(crate::settings::battery_path()).map(|m| m.len()));
        assert_eq!(at.len(), 4);
    }
}
