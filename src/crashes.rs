//! Crashes and hardware errors found in the system's own logs (the Health page's Crashes and errors part): blue screens,
//! kernel panics, restarts nobody asked for, errors the hardware reported (WHEA, MCE, EDAC, AER), graphics driver resets,
//! drive errors and programs that crashed.
//!
//! The platform's readers are sys/linux/crashes.rs (journalctl, pstore) and sys/windows/crashes.rs (wevtutil); the
//! decoders of what they hand over are here, so every platform's tests run them. A scan runs on a thread of its own,
//! never under a lock: 30 days back the first time, then every 10 minutes and on Refresh from where the last one ended.
//! What a log says is told apart from what it might mean: every category comes with how sure it is and why, and a log
//! that can't be read is named as that, never as "no problems". Only the file name of a program is kept, never its path,
//! its command line or an account; the test report leaves the names out as well (diag.rs).

use crate::health::Gap;
use crate::sampler::Shared;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(600);
/// How far back the first scan looks, and how much of the time before the last one is read again: a log can be a
/// moment behind. What is read twice is counted once (`Store::take`).
pub const FIRST_S: u64 = 30 * 86400;
const OVERLAP_S: u64 = 120;
/// Events kept; an event's repeats within a day are one event with a count.
const KEEP: usize = 500;
const DAY_MS: u64 = 86_400_000;
/// Everything one restart left in the logs (the blue screen, "rebooted without cleanly shutting down") is one event.
const RESTART_MS: u64 = 600_000;
/// One incident writes several lines at once: those count once.
const BURST_MS: u64 = 10_000;
/// A program that crashed this soon after the graphics card was reset most likely went down with it.
const FALLOUT_MS: u64 = 15_000;
/// The longest text kept of anything a log said, and the most facts per event.
const CLIP: usize = 200;
const FACTS: usize = 14;
const VERSION: u32 = 1;

/// The part of the PC an event is filed under.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    Cpu,
    Gpu,
    Ram,
    Storage,
    Motherboard,
    Pcie,
    Driver,
    Os,
    #[default]
    Unknown,
}

impl Part {
    pub const ALL: [Part; 9] = [Part::Cpu, Part::Gpu, Part::Ram, Part::Storage, Part::Motherboard, Part::Pcie, Part::Driver, Part::Os, Part::Unknown];

    pub fn name(self) -> &'static str {
        ["CPU", "GPU", "RAM", "Storage", "Motherboard", "PCIe", "Drivers", "Operating system", "Unknown"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    #[default]
    Low,
    Medium,
    Critical,
}

/// How sure the category is (not how sure it is that something happened: the system logged that).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Confidence {
    #[default]
    Low,
    Medium,
    High,
}

impl Confidence {
    pub fn name(self) -> &'static str {
        ["Low", "Medium", "High"][self as usize]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    /// A Windows blue screen.
    Bugcheck,
    /// A Linux kernel panic.
    Panic,
    /// The PC went down without shutting down.
    Shutdown,
    /// The hardware reported an error (WHEA, MCE, EDAC, AER).
    Hardware,
    /// The graphics driver reported an error, reset the card or gave up on it.
    Gpu,
    Storage,
    /// The kernel went wrong and carried on.
    Kernel,
    /// The firmware or the processor held the processor back.
    Limit,
    #[default]
    Program,
}

impl Kind {
    /// What the report's summary counts it as.
    pub fn name(self) -> &'static str {
        ["blue screen", "kernel panic", "unexpected shutdown", "hardware error", "graphics driver error", "drive error", "kernel error", "firmware speed limit", "program crash"][self as usize]
    }

    fn restart(self) -> bool {
        matches!(self, Kind::Bugcheck | Kind::Panic | Kind::Shutdown)
    }
}

/// One thing the logs hold. Times are milliseconds since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    /// When it was logged first and last, and how often.
    pub at: u64,
    pub last: u64,
    pub count: u32,
    /// A restart's: when the system last noted that it was running, where it did. The log's own entry is from the start
    /// after it.
    pub down: Option<u64>,
    /// A restart's: which entries it was put together from, so that the same ones aren't taken for another restart.
    pub from: Vec<(String, u64)>,
    pub kind: Kind,
    pub part: Part,
    pub severity: Severity,
    pub confidence: Confidence,
    /// Why it is filed under `part`.
    pub why: String,
    /// "0x124", "Xid 79", "SIGSEGV", "WHEA 19".
    pub code: String,
    /// In Cinder's words: what happened, and what that means.
    pub title: String,
    pub text: String,
    /// File names only. Shown here, left out of the test report.
    pub program: String,
    pub module: String,
    pub facts: Vec<(String, String)>,
}

impl Event {
    fn new(at: u64, kind: Kind, severity: Severity, (part, confidence, why): (Part, Confidence, &str), code: impl Into<String>, title: &str, text: &str) -> Self {
        Event { at, last: at, count: 1, kind, part, severity, confidence, why: why.into(), code: code.into(), title: title.into(), text: text.into(), ..Default::default() }
    }

    fn fact(mut self, name: &str, value: &str) -> Self {
        if !value.trim().is_empty() && self.facts.len() < FACTS {
            self.facts.push((name.into(), clip(value)));
        }
        self
    }

    /// A physical part said this, or Windows stopped because one did: of the stop codes only those that report a hardware
    /// error, as a driver can be behind every other. (One that names no part, like the firmware's, doesn't count.)
    pub fn hardware(&self) -> bool {
        if self.kind == Kind::Bugcheck {
            return ["0x124", "0x9C", "0x80"].contains(&self.code.as_str());
        }
        matches!(self.part, Part::Cpu | Part::Gpu | Part::Ram | Part::Storage | Part::Motherboard | Part::Pcie)
    }

    fn value(&self, fact: &str) -> &str {
        self.facts.iter().find(|f| f.0 == fact).map_or("", |f| &f.1)
    }

    /// The same thing happening again, to the same device. (Older kernels name the graphics card in only some of the
    /// lines about one reset: there, no name is no other card. The same goes for the program, during that reset.)
    fn same(&self, e: &Event) -> bool {
        let one_reset = self.kind == Kind::Gpu && (self.program.is_empty() || e.program.is_empty()) && (self.at.saturating_sub(BURST_MS)..=self.last + BURST_MS).contains(&e.at);
        (self.kind, self.part, self.severity, &self.code, &self.title, &self.module) == (e.kind, e.part, e.severity, &e.code, &e.title, &e.module)
            && (self.program == e.program || one_reset)
            && ["Drive", "Controller", "PCIe address", "Memory module", "Card", "Module"].iter().all(|n| {
                let (a, b) = (self.value(n), e.value(n));
                a == b || (self.kind == Kind::Gpu && (a.is_empty() || b.is_empty()))
            })
    }

    /// The search field's words are all in it.
    pub fn matches(&self, words: &str) -> bool {
        if words.trim().is_empty() {
            return true; // (asked for every event on every frame)
        }
        let all = [self.title.as_str(), &self.text, &self.code, &self.program, &self.module, self.part.name()].into_iter().chain(self.facts.iter().flat_map(|f| [f.0.as_str(), &f.1])).collect::<Vec<_>>().join("\n").to_lowercase();
        words.to_lowercase().split_whitespace().all(|w| all.contains(w))
    }
}

/// One line of printable text, no longer than `CLIP`.
fn clip(s: &str) -> String {
    s.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(CLIP).collect()
}

/// A path's last part: a program's folder can hold a person's name.
fn file_name(path: &str) -> String {
    clip(path.rsplit(['\\', '/']).next().unwrap_or(""))
}

const RESET: (&str, &str) = ("The graphics card stopped answering and was reset", "The driver restarted the card. The screen can go black for a moment, and the program that was drawing often closes.");

/// One log, as a scan found it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub name: &'static str,
    pub gap: Gap,
    /// The log held more than Cinder reads at once: the oldest entries were left out.
    pub full: bool,
}

/// What was found (`Shared::crashes`).
#[derive(Clone, Default)]
pub struct Crashes {
    /// Newest first.
    pub events: Vec<Event>,
    pub sources: Vec<Source>,
    /// When the last scan ended and how far back the logs have been read (unix seconds); 0 = no scan has ended yet.
    pub read_at: u64,
    pub since: u64,
    pub busy: bool,
    /// The saved list couldn't be read or written.
    pub problems: Vec<String>,
    /// Set by the page, saved by the next `Watch::pass` (unix seconds): when the list was cleared and last looked at.
    pub cleared: u64,
    pub viewed: u64,
}

impl Crashes {
    /// A critical hardware event of the last 24 hours that the user hasn't seen: marks the sidebar's Health entry.
    pub fn alarm(&self, now: u64) -> bool {
        self.events.iter().any(|e| e.severity == Severity::Critical && e.hardware() && e.last / 1000 > self.viewed && (e.last / 1000).abs_diff(now) < 86400)
    }

    /// The part of the page is open: what's in the list has been seen.
    pub fn seen(&mut self, now: u64) {
        if self.alarm(now) {
            self.viewed = self.events.iter().map(|e| e.last / 1000).filter(|t| *t <= now + 86400).max().unwrap_or(now).max(now);
            crate::health::wake();
        }
    }

    /// Forgets the list. Cinder's only: the system's logs stay as they are.
    pub fn clear(&mut self, now: u64) {
        (self.events, self.cleared) = (Vec::new(), now);
        crate::health::wake();
    }
}

// ---------------------------------------------------------------- what came before one

/// The sensor log's minutes before an event.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Before {
    pub lines: Vec<crate::trail::Line>,
    /// The ten minutes looked at end here (unix seconds).
    pub until: u64,
    /// Nothing says when the PC went down, so these are the last minutes in the log, however long before.
    pub loose: bool,
    /// The last thing in the log is Cinder closing: it wasn't watching when this happened.
    pub closed: bool,
}

/// How long before an event is looked at.
pub const BEFORE_S: u64 = 600;

/// What the sensor log in `dir` holds from the ten minutes before `e`. Reads files: never on the window's thread.
pub fn before(e: &Event, dir: &std::path::Path) -> Before {
    let mut end = e.down.unwrap_or(e.last) / 1000;
    if e.kind.restart() && e.down.is_some() {
        // Windows' time is when it last noted that it was running, which can be over half an hour early: whole minutes
        // that Cinder saved after it, before the start that logged this, are nearer. Only those of a start before the
        // note: the clock can have run ahead when this was logged, and minutes from after the restart look earlier.
        let same_start = |l: &crate::trail::Line| l.t + 60 <= e.last / 1000 && l.boot.is_some_and(|b| b <= end);
        match crate::trail::read(dir, end, e.last / 1000).iter().rfind(|l| same_start(l)) {
            Some(l) if l.closed => return Before { until: l.t, closed: true, ..Default::default() },
            Some(l) => end = end.max(l.t + 60),
            None => {}
        }
    }
    if !e.kind.restart() || e.down.is_some() {
        return Before { lines: crate::trail::read(dir, end.saturating_sub(BEFORE_S + 59), end), until: end, ..Default::default() };
    }
    // logged at the start after it, which can be hours later: the last minutes of the day before
    let mut lines = crate::trail::read(dir, end.saturating_sub(86400), end);
    let Some((last, closed)) = lines.last().map(|l| (l.t, l.closed)) else { return Before { until: end, loose: true, ..Default::default() } };
    lines.retain(|l| !closed && l.t + BEFORE_S > last);
    Before { lines, until: last + 60, loose: true, closed }
}

// ---------------------------------------------------------------- the saved list

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved<E> {
    version: u32,
    /// Each log's name, and up to when it has been read (unix seconds).
    seen: BTreeMap<String, u64>,
    since: u64,
    cleared: u64,
    viewed: u64,
    events: Vec<E>,
}

#[derive(Default)]
struct Store {
    seen: BTreeMap<String, u64>,
    since: u64,
    cleared: u64,
    viewed: u64,
    /// Oldest first.
    events: Vec<Event>,
    load_error: Option<String>,
    save_error: Option<String>,
    path: Option<PathBuf>,
    saved_at: u64,
}

impl Store {
    fn load_from(path: PathBuf) -> Self {
        let read = || -> Result<Saved<serde_json::Value>, String> {
            let Some(bytes) = crate::settings::read_saved(&path, 4 << 20)? else { return Ok(Saved::default()) };
            let file: Saved<serde_json::Value> = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if file.version > VERSION { Err(format!("it was written by a newer Cinder (format {})", file.version)) } else { Ok(file) }
        };
        let aside = path.with_extension("bad.json");
        let kept = |done: bool| if done { format!(" The old file was kept as {}.", aside.display()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
        match read() {
            Ok(file) => {
                let n = file.events.len();
                let mut events: Vec<Event> = file.events.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
                let unread = n - events.len();
                // nothing a hand-edited file holds may upset the page
                for e in &mut events {
                    for s in [&mut e.why, &mut e.code, &mut e.title, &mut e.program, &mut e.module] {
                        *s = clip(s);
                    }
                    e.text = e.text.chars().take(600).collect();
                    e.facts.truncate(FACTS);
                    e.facts.iter_mut().for_each(|f| *f = (clip(&f.0), clip(&f.1)));
                    e.from.truncate(8);
                    (e.last, e.count) = (e.last.max(e.at), e.count.max(1));
                }
                let (load_error, keep) = if unread == 0 {
                    (None, true)
                } else {
                    let copied = crate::settings::set_aside(&path, &aside, std::fs::copy);
                    crate::diag::log(&format!("crash history: {unread} entries unreadable"));
                    (Some(format!("{unread} saved crashes and errors couldn't be read and are left out.{}", kept(copied))), copied)
                };
                let mut s = Store { seen: file.seen, since: file.since, cleared: file.cleared, viewed: file.viewed, events: corrected(events), load_error, path: keep.then_some(path), ..Default::default() };
                s.trim();
                s
            }
            Err(e) => {
                let moved = crate::settings::set_aside(&path, &aside, std::fs::rename);
                crate::diag::log(&format!("crash history: unreadable ({e})"));
                Store { load_error: Some(format!("The saved list of crashes and errors couldn't be read ({e}), so it was made again from the system's logs.{}", kept(moved))), path: moved.then_some(path), ..Default::default() }
            }
        }
    }

    fn save(&mut self, now: u64) {
        self.saved_at = now;
        let Some(path) = &self.path else { return };
        let file = Saved { version: VERSION, seen: self.seen.clone(), since: self.since, cleared: self.cleared, viewed: self.viewed, events: self.events.iter().collect() };
        let done = serde_json::to_vec(&file).map_err(|e| e.to_string()).and_then(|b| crate::settings::save_atomic(path, &b).map_err(|e| e.to_string()));
        self.save_error = done.err().map(|e| format!("The list of crashes and errors couldn't be saved: {e}"));
    }

    /// From when to read a log. A time in the future is a clock that ran ahead: how far the log was really read isn't
    /// known then, so it is read as the first time.
    fn from(&self, source: &str, now: u64) -> u64 {
        self.seen.get(source).filter(|t| **t <= now).map_or(now.saturating_sub(FIRST_S), |t| t.saturating_sub(OVERLAP_S))
    }

    /// Adds what a scan read, each entry once however often it is read.
    fn take(&mut self, mut found: Vec<Event>) {
        found.sort_by_key(|e| e.at);
        found.retain(|e| e.last / 1000 > self.cleared);
        // (the saved resets too: a scan can start between a reset and what came of it)
        let resets = resets(found.iter().chain(&self.events));
        for mut e in found {
            fallout(&mut e, &resets);
            self.add(e);
        }
        self.trim();
    }

    fn add(&mut self, mut e: Event) {
        if e.kind.restart() {
            let near = |o: &&mut Event| o.kind.restart() && o.at.abs_diff(e.at) <= RESTART_MS;
            for o in self.events.iter_mut().filter(near) {
                if e.from.iter().all(|f| o.from.contains(f)) {
                    return; // read before
                }
                // (two of the same kind of entry at different times are two restarts, however close)
                if e.from.iter().any(|(tag, at)| o.from.iter().any(|(t, a)| t == tag && a != at)) {
                    continue;
                }
                // the entry that says the most names it: a blue screen or panic before "went down unexpectedly"
                let (more, less) = if (e.kind, e.code.is_empty()) < (o.kind, o.code.is_empty()) { (&mut e, &mut *o) } else { (&mut *o, &mut e) };
                more.from.append(&mut less.from);
                (more.at, more.last, more.down) = (more.at.min(less.at), more.at.min(less.at), more.down.or(less.down));
                if more.module.is_empty() {
                    more.module = std::mem::take(&mut less.module);
                }
                for f in std::mem::take(&mut less.facts) {
                    if more.facts.len() < FACTS && !more.facts.iter().any(|m| m.0 == f.0) {
                        more.facts.push(f);
                    }
                }
                let whole = std::mem::take(more);
                *o = whole;
                return;
            }
            return self.events.push(e);
        }
        if self.events.iter().any(|o| o.same(&e) && (o.at..=o.last).contains(&e.at)) {
            return; // read before: a log is always read in whole stretches of time
        }
        match self.events.iter_mut().find(|o| o.same(&e) && o.last.max(e.at) - o.at.min(e.at) <= DAY_MS) {
            Some(o) => {
                let one = matches!(e.kind, Kind::Gpu | Kind::Storage | Kind::Kernel | Kind::Limit) && e.at.abs_diff(o.last) <= BURST_MS;
                o.count = if one { o.count } else { o.count.saturating_add(1) };
                if e.at > o.last {
                    // one reset's lines each say a part of it
                    if e.kind == Kind::Gpu {
                        let missing: Vec<_> = o.facts.iter().filter(|f| (one || f.0 == "PCIe address") && e.value(&f.0).is_empty()).cloned().collect();
                        e.facts.extend(missing);
                    }
                    (o.last, o.facts, o.why) = (e.at, e.facts, e.why);
                }
                o.at = o.at.min(e.at);
                if o.program.is_empty() {
                    o.program = e.program;
                }
            }
            None => self.events.push(e),
        }
    }

    /// In order, and no more than are kept: the oldest of the least serious ones go first.
    fn trim(&mut self) {
        self.events.sort_by_key(|e| e.last);
        while self.events.len() > KEEP {
            let i = self.events.iter().position(|e| e.severity == Severity::Low).unwrap_or(0);
            self.events.remove(i);
        }
    }
}

/// The PCIe slot of an event's device: its address without the function, as a graphics card's sound is part of the card.
fn slot(e: &Event) -> Option<&str> {
    e.value("PCIe address").rsplit_once('.').map(|(slot, _)| slot)
}

/// When graphics cards were reset and came back, and in which slot (empty: the log didn't say). Not every error a driver
/// logs about a card is one.
fn resets<'a>(events: impl Iterator<Item = &'a Event>) -> Vec<(u64, String)> {
    events.filter(|e| e.kind == Kind::Gpu && (e.title.contains("was reset") || e.title.contains("restarted"))).flat_map(|e| [e.at, e.last].map(|at| (at, slot(e).unwrap_or("").to_string()))).collect()
}

/// What a graphics card's reset brings about by itself is said to be that: errors on the card's own PCIe connection,
/// and programs that crash right after it.
fn fallout(e: &mut Event, resets: &[(u64, String)]) {
    // (a saved entry can hold a day of repeats: all of them, or it stays)
    let after = |at: &u64, ms: u64| *at <= e.at && e.last <= at + ms;
    if e.code == "AER" && !e.value("The log's line").contains("(Fatal)") && slot(e).is_some_and(|s| resets.iter().any(|(at, card)| card == s && after(at, BURST_MS))) {
        e.severity = Severity::Low;
        e.title = "PCIe errors while the graphics card was reset".into();
        e.text = "The card's connection reported errors in the seconds after it stopped answering and was reset. A reset can cause these by itself.".into();
        e.why = "The kernel names the PCIe connection, but the card was being reset at that moment. Errors at other times would point to the card, its slot or a riser cable.".into();
    } else if e.kind == Kind::Program && resets.iter().any(|(at, _)| after(at, FALLOUT_MS)) {
        e.why = "It crashed within seconds of the graphics card's reset, which can take down every program that draws. Most likely a result of that, not a fault of its own.".into();
    }
}

/// Up to Beta 0.21.5 a reset's first step that failed was saved as the card not coming back, and what the reset brought
/// about as hardware errors. Put right as the list is loaded; a list without them stays as it is.
fn corrected(mut events: Vec<Event>) -> Vec<Event> {
    for e in events.iter_mut().filter(|e| e.code == "amdgpu" && e.severity == Severity::Critical) {
        let line = e.value("The log's line");
        if (line.contains("Ring ") || line.contains("ring ")) && line.contains("reset failed") {
            (e.severity, e.title, e.text) = (Severity::Medium, RESET.0.into(), RESET.1.into());
        }
    }
    let resets = resets(events.iter());
    let mut out: Vec<Event> = Vec::new();
    for mut e in events {
        fallout(&mut e, &resets);
        let burst = e.kind == Kind::Gpu || e.title.starts_with("PCIe errors while");
        match out.iter_mut().find(|o| burst && o.same(&e) && e.at <= o.last + BURST_MS && o.at <= e.last + BURST_MS) {
            Some(o) => {
                o.count = if e.kind == Kind::Gpu { o.count.max(e.count) } else { o.count.saturating_add(e.count) };
                (o.at, o.last) = (o.at.min(e.at), o.last.max(e.last));
            }
            None => out.push(e),
        }
    }
    out
}

/// What reading one log gave.
#[derive(Clone, Default)]
pub struct Found {
    pub gap: Gap,
    pub full: bool,
    pub events: Vec<Event>,
}

/// A log and how it is read, from a Unix time on.
pub type Reader = (&'static str, fn(u64) -> Found);

/// The health thread's side: when the logs were last read, and what is saved.
pub struct Watch {
    store: Arc<Mutex<Store>>,
    running: Arc<AtomicBool>,
    /// Refresh was pressed while a scan ran.
    again: bool,
    last: Option<Instant>,
}

impl Watch {
    pub fn load() -> Self {
        Watch { store: Arc::new(Mutex::new(Store::load_from(crate::settings::crashes_path()))), running: Default::default(), again: false, last: None }
    }

    /// Reads the logs when it is time to, or when `asked`, and saves what the page did. On a thread of its own, which
    /// ends with the scan: a log that takes its time never holds up the drives' readings.
    pub fn pass(&mut self, shared: &Arc<Mutex<Shared>>, asked: bool) {
        self.again |= asked;
        if self.running.load(Relaxed) {
            return;
        }
        let scan = self.again || self.last.is_none_or(|t| t.elapsed() >= EVERY);
        let clicked = {
            let mut g = shared.lock().unwrap();
            let store = self.store.lock().unwrap();
            // the first time the page gets what was saved, before the logs have been read again
            if self.last.is_none() {
                let c = &mut g.crashes;
                (c.events, c.cleared, c.viewed) = (store.events.iter().rev().cloned().collect(), store.cleared.max(c.cleared), store.viewed.max(c.viewed));
                c.problems = store.load_error.iter().cloned().collect();
            }
            let clicked = g.crashes.cleared > store.cleared || g.crashes.viewed > store.viewed;
            g.crashes.busy |= scan;
            clicked
        };
        if !scan && !clicked {
            return;
        }
        if scan {
            (self.again, self.last) = (false, Some(Instant::now()));
        }
        self.running.store(true, Relaxed);
        let (shared_, store, running) = (shared.clone(), self.store.clone(), self.running.clone());
        let run = move || {
            let read = if scan { crate::sys::crashes::READERS } else { &[] };
            pass(&shared_, &mut store.lock().unwrap(), read, crate::tune::unix_now);
            running.store(false, Relaxed);
        };
        if let Err(e) = std::thread::Builder::new().name("crashes".into()).spawn(run) {
            crate::diag::log(&format!("crash history: the reader couldn't start ({e})"));
            self.running.store(false, Relaxed);
            shared.lock().unwrap().crashes.busy = false;
        }
    }
}

/// One scan of every log in `readers` (none: only what the page did is saved). Holds `Shared`'s lock for copies only.
fn pass(shared: &Mutex<Shared>, store: &mut Store, readers: &[Reader], clock: fn() -> u64) {
    let before = store.events.clone();
    let mut sources = Vec::new();
    for (name, read) in readers {
        // (taken before the reading: what is logged during it is read again next time)
        let now = clock();
        let from = store.from(name, now);
        let found = read(from);
        store.take(found.events);
        if found.gap == Gap::None {
            store.seen.insert(name.to_string(), now);
            store.since = if store.since == 0 { from } else { store.since.min(from) };
        }
        sources.push(Source { name, gap: found.gap, full: found.full });
    }
    let now = clock();
    let (clicked, cleared, viewed) = {
        let g = shared.lock().unwrap();
        let clicked = g.crashes.cleared > store.cleared || g.crashes.viewed > store.viewed;
        // (a clock that ran ahead when the list was cleared must not hide what comes)
        store.cleared = store.cleared.max(g.crashes.cleared).min(now);
        store.viewed = store.viewed.max(g.crashes.viewed);
        (clicked, g.crashes.cleared, g.crashes.viewed)
    };
    store.events.retain(|e| e.last / 1000 > store.cleared);
    // the serious new ones also go in Cinder's own log, beside what it did then. Never a program's name: that log is sent along
    let new = |e: &&Event| e.severity != Severity::Low && (e.hardware() || e.kind.restart()) && now.abs_diff(e.last / 1000) < 86400 && !before.iter().any(|o| o.same(e) && o.last == e.last);
    for e in store.events.iter().filter(new).take(10) {
        crate::diag::log(&format!("in the system's log, {}: {}{}", crate::diag::utc(e.last / 1000), e.title, if e.code.is_empty() { String::new() } else { format!(" [{}]", e.code) }));
    }
    // (nor may one that ran ahead when the list was looked at; what is listed with a later time stays seen)
    store.viewed = store.viewed.min(store.events.iter().map(|e| e.last / 1000).max().unwrap_or(0).max(now));
    // saved on a change, and once a day for how far the logs were read: reading a day of them twice costs nothing
    if clicked || store.events != before || (!readers.is_empty() && now.abs_diff(store.saved_at) >= 86400) {
        store.save(now);
    }
    let events: Vec<Event> = store.events.iter().rev().cloned().collect();
    let mut g = shared.lock().unwrap();
    let c = &mut g.crashes;
    // (cleared or looked at again while this was saved: the next pass has it)
    c.cleared = if c.cleared == cleared { store.cleared } else { c.cleared };
    c.events = events.into_iter().filter(|e| e.last / 1000 > c.cleared).collect();
    c.problems = store.load_error.iter().chain(&store.save_error).cloned().collect();
    (c.viewed, c.since) = (if c.viewed == viewed { store.viewed } else { c.viewed }, store.since);
    if !readers.is_empty() {
        (c.sources, c.read_at, c.busy) = (sources, now, false);
    }
}

// ---------------------------------------------------------------- running the systems' own tools

/// How a command that never got to its end went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ran {
    NotStarted,
    Timeout,
}

/// What a command printed (at most `max` bytes of it: it is ended there), what it said on its error output, and whether
/// it ended well. One that takes longer than `limit` is ended.
pub fn run(mut cmd: Command, limit: Duration, max: u64) -> Result<(Vec<u8>, String, bool), Ran> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| Ran::NotStarted)?;
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else { return Err(Ran::NotStarted) };
    let read = |mut from: Box<dyn Read + Send>, max: u64| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = from.by_ref().take(max).read_to_end(&mut b);
            // (the pipe closes with `from`: a command with more to say ends)
            drop(from);
            let _ = tx.send(b);
        });
        rx
    };
    let until = Instant::now() + limit;
    let (out, err) = (read(Box::new(out), max), read(Box::new(err), 64 << 10));
    let left = || until.saturating_duration_since(Instant::now());
    let Ok(said) = out.recv_timeout(left()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(Ran::Timeout);
    };
    let cut = said.len() as u64 >= max;
    if cut {
        let _ = child.kill();
    }
    let error = err.recv_timeout(left()).unwrap_or_default();
    // it closed its output, so it is ending; one that isn't is ended
    let ended = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if left() > Duration::ZERO => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    Ok((said, String::from_utf8_lossy(&error).into_owned(), ended || cut))
}

// ---------------------------------------------------------------- Windows' event log

/// One event of Windows' log: who logged it, its number, when (ms), and its data, named or not.
#[cfg(any(windows, test))]
#[derive(Debug, Default, PartialEq)]
struct Logged {
    provider: String,
    id: u32,
    at: u64,
    data: Vec<(String, String)>,
    binary: String,
}

#[cfg(any(windows, test))]
impl Logged {
    /// The value called `name`, or the one at `i` where this Windows' event names none.
    fn get(&self, name: &str, i: usize) -> &str {
        self.data.iter().find(|d| d.0 == name).or_else(|| self.data.get(i).filter(|d| d.0.is_empty())).map_or("", |d| &d.1)
    }

    fn named(&self, name: &str) -> &str {
        self.get(name, usize::MAX)
    }

    /// A number, decimal or "0x…".
    fn num(&self, name: &str) -> Option<u64> {
        let s = self.named(name).trim();
        s.strip_prefix("0x").map_or_else(|| s.parse().ok(), |h| u64::from_str_radix(h, 16).ok())
    }
}

/// The events in what `wevtutil … /f:xml` printed. One that was cut short is left out.
#[cfg(any(windows, test))]
fn logged(xml: &str) -> Vec<Logged> {
    let text = |s: &str| s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
    let attr = |tag: &str, name: &str| -> String {
        let quoted = tag.split_once(&format!("{name}=")).map_or("", |(_, r)| r);
        quoted.chars().next().filter(|q| ['\'', '"'].contains(q)).and_then(|q| quoted[1..].split(q).next()).map(text).unwrap_or_default()
    };
    // the first `<name …>` of `s`: its attributes, and what is inside
    let tag = |s: &str, name: &str| -> Option<(String, String)> {
        let (_, rest) = s.split_once(&format!("<{name}")).filter(|(_, r)| r.starts_with([' ', '>', '/']))?;
        let (head, body) = rest.split_once('>')?;
        Some((head.to_string(), if head.ends_with('/') { String::new() } else { body.split(&format!("</{name}>")).next()?.to_string() }))
    };
    let one = |e: &str| -> Option<Logged> {
        let e = e.split_once("</Event>")?.0;
        let mut data = Vec::new();
        let mut rest = e.split_once("</System>")?.1;
        while let Some((_, r)) = rest.split_once("<Data") {
            let (head, body) = r.split_once('>')?;
            let (value, next) = if head.ends_with('/') { ("", body) } else { body.split_once("</Data>")? };
            data.push((attr(head, "Name"), text(value)));
            rest = next;
        }
        Some(Logged { provider: attr(&tag(e, "Provider")?.0, "Name"), id: tag(e, "EventID")?.1.trim().parse().ok()?, at: utc_ms(&attr(&tag(e, "TimeCreated")?.0, "SystemTime"))?, data, binary: tag(e, "Binary").map(|b| b.1).unwrap_or_default() })
    };
    xml.split("<Event ").skip(1).filter_map(one).collect()
}

/// "2026-12-29T03:42:14.1872195Z" in milliseconds since 1970.
#[cfg(any(windows, test))]
fn utc_ms(s: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<u32>().ok();
    let (y, mo, d, h, mi, sec) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    let ms: u64 = s.get(20..).map(|f| f.chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect::<String>()).and_then(|f| f.parse().ok()).unwrap_or(0);
    let ok = (1..=12).contains(&mo) && (1..=31).contains(&d) && h < 24 && mi < 60 && sec < 61;
    ok.then(|| u64::try_from(crate::history::day_number(y, mo, d) * 86400).ok()).flatten().map(|day| (day + (h * 3600 + mi * 60 + sec) as u64) * 1000 + ms)
}

/// When the PC went down, from the binary data of Windows' event 6008: two SYSTEMTIMEs, the first in local time, the
/// second in UTC. Only believed when both are dates, less than a day apart, and before the start that logged them.
#[cfg(any(windows, test))]
fn went_down(hex: &str, logged: u64) -> Option<u64> {
    let b: Vec<u8> = (0..32).map_while(|i| u8::from_str_radix(hex.trim().get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let time = |o: usize| {
        let w = |i: usize| b.get(o + i * 2..o + i * 2 + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
        utc_ms(&format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", w(0)?, w(1)?, w(3)?, w(4)?, w(5)?, w(6)?, w(7)?))
    };
    let (local, utc) = (time(0)?, time(16)?);
    (local.abs_diff(utc) <= DAY_MS && utc <= logged && logged - utc <= 365 * DAY_MS).then_some(utc)
}

/// Windows' stop codes: the number, its name, what it means, and which part it points to, how surely.
#[cfg(any(windows, test))]
const STOPS: &[(u32, &str, &str, Part, Confidence)] = {
    use {Confidence::*, Part::*};
    &[
        (0x0A, "IRQL_NOT_LESS_OR_EQUAL", "A driver or Windows used memory it shouldn't have. Drivers are the usual reason; unstable memory can do it too.", Driver, Low),
        (0x18, "REFERENCE_BY_POINTER", "A driver or Windows lost count of something it was using.", Driver, Low),
        (0x19, "BAD_POOL_HEADER", "Windows' own memory bookkeeping was damaged, by a driver or by faulty memory.", Unknown, Low),
        (0x1A, "MEMORY_MANAGEMENT", "Windows' memory management found something wrong. Faulty or unstable memory is one reason, a driver another.", Ram, Low),
        (0x1E, "KMODE_EXCEPTION_NOT_HANDLED", "A driver or Windows failed in a way nothing handled.", Unknown, Low),
        (0x24, "NTFS_FILE_SYSTEM", "The file system driver failed. The drive or its cable may be at fault, or the file system may be damaged.", Storage, Low),
        (0x3B, "SYSTEM_SERVICE_EXCEPTION", "A driver or Windows failed while serving a program.", Driver, Low),
        (0x4E, "PFN_LIST_CORRUPT", "Windows' list of memory pages was damaged, by a driver or by faulty memory.", Ram, Low),
        (0x50, "PAGE_FAULT_IN_NONPAGED_AREA", "Something read memory that wasn't there: a driver, faulty memory or a damaged file system.", Unknown, Low),
        (0x74, "BAD_SYSTEM_CONFIG_INFO", "Windows couldn't read its registry or start-up settings.", Os, Medium),
        (0x7A, "KERNEL_DATA_INPAGE_ERROR", "Windows couldn't read back its own data from the drive. The drive, its connection or the memory may be at fault.", Storage, Medium),
        (0x7B, "INACCESSIBLE_BOOT_DEVICE", "Windows lost the drive it starts from.", Storage, Medium),
        (0x7E, "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", "A driver or Windows failed in a way nothing handled.", Driver, Low),
        (0x7F, "UNEXPECTED_KERNEL_MODE_TRAP", "The processor hit an error Windows doesn't expect. Hardware, unstable clocks and drivers can all cause it.", Unknown, Low),
        (0x80, "NMI_HARDWARE_FAILURE", "The hardware raised an alarm without saying what failed.", Motherboard, Low),
        (0x9C, "MACHINE_CHECK_EXCEPTION", "The processor reported a hardware error.", Cpu, Medium),
        (0x9F, "DRIVER_POWER_STATE_FAILURE", "A driver didn't finish going to sleep or waking up.", Driver, High),
        (0xA5, "ACPI_BIOS_ERROR", "The PC's firmware (BIOS) doesn't describe its hardware the way Windows needs.", Motherboard, Medium),
        (0xBE, "ATTEMPTED_WRITE_TO_READONLY_MEMORY", "A driver wrote to memory that is read-only.", Driver, Medium),
        (0xC2, "BAD_POOL_CALLER", "A driver asked for memory in a way that isn't allowed.", Driver, Medium),
        (0xC4, "DRIVER_VERIFIER_DETECTED_VIOLATION", "Windows' driver test, which someone switched on, caught a driver breaking the rules.", Driver, High),
        (0xC5, "DRIVER_CORRUPTED_EXPOOL", "A driver damaged Windows' memory bookkeeping.", Driver, Medium),
        (0xD1, "DRIVER_IRQL_NOT_LESS_OR_EQUAL", "A driver used memory it shouldn't have.", Driver, High),
        (0xD8, "DRIVER_USED_EXCESSIVE_PTES", "A driver used up Windows' memory mappings.", Driver, High),
        (0xE2, "MANUALLY_INITIATED_CRASH", "Someone made Windows stop on purpose, with a key combination or a tool.", Os, High),
        (0xEA, "THREAD_STUCK_IN_DEVICE_DRIVER", "The graphics driver waited forever for the card.", Gpu, Medium),
        (0xEF, "CRITICAL_PROCESS_DIED", "A part of Windows that must always run ended. Damaged system files and drive errors are common reasons.", Os, Low),
        (0xF4, "CRITICAL_OBJECT_TERMINATION", "A part of Windows that must always run ended, often because the drive stopped answering.", Storage, Low),
        (0xF7, "DRIVER_OVERRAN_STACK_BUFFER", "A driver wrote past the end of its memory.", Driver, High),
        (0xFC, "ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY", "A driver ran something that isn't a program.", Driver, Medium),
        (0x101, "CLOCK_WATCHDOG_TIMEOUT", "A processor core stopped answering. Unstable clocks or voltage are a common reason.", Cpu, Medium),
        (0x109, "CRITICAL_STRUCTURE_CORRUPTION", "Windows found its own code changed in memory, by a driver or by faulty memory.", Unknown, Low),
        (0x10D, "WDF_VIOLATION", "A driver broke the rules of Windows' driver framework.", Driver, High),
        (0x10E, "VIDEO_MEMORY_MANAGEMENT_INTERNAL", "Windows' handling of graphics memory failed, usually because of the graphics driver.", Gpu, Medium),
        (0x113, "VIDEO_DXGKRNL_FATAL_ERROR", "Windows' graphics system failed.", Gpu, Medium),
        (0x116, "VIDEO_TDR_FAILURE", "The graphics card stopped answering and its driver couldn't bring it back.", Gpu, High),
        (0x117, "VIDEO_TDR_TIMEOUT_DETECTED", "The graphics card stopped answering in time.", Gpu, High),
        (0x119, "VIDEO_SCHEDULER_INTERNAL_ERROR", "The graphics card or its driver broke the order of its work.", Gpu, High),
        (0x124, "WHEA_UNCORRECTABLE_ERROR", "The hardware reported an error that couldn't be corrected. A hardware error entry from the same time says which part reported it.", Unknown, Medium),
        (0x133, "DPC_WATCHDOG_VIOLATION", "A driver kept Windows waiting too long. Storage drivers and drive firmware are common reasons.", Driver, Medium),
        (0x139, "KERNEL_SECURITY_CHECK_FAILURE", "Windows found its own data damaged, by a driver or by faulty memory.", Unknown, Low),
        (0x141, "VIDEO_ENGINE_TIMEOUT_DETECTED", "Part of the graphics card stopped answering in time.", Gpu, High),
        (0x154, "UNEXPECTED_STORE_EXCEPTION", "Windows couldn't read back memory it had compressed or saved. The drive or the memory may be at fault.", Storage, Low),
        (0x15F, "CONNECTED_STANDBY_WATCHDOG_TIMEOUT_LIVEDUMP", "Something kept the PC from sleeping deeply.", Driver, Low),
        (0x193, "VIDEO_DXGKRNL_LIVEDUMP", "Windows' graphics system noted a problem and carried on.", Gpu, Medium),
        (0x1A8, "VIDEO_DXGKRNL_BLACK_SCREEN_LIVEDUMP", "Windows noted that the screen may have gone black.", Gpu, Medium),
        (0x1B0, "VIDEO_MINIPORT_FAILED_LIVEDUMP", "The graphics driver couldn't start.", Gpu, Medium),
    ]
};

/// A stop code's name, meaning, part and how sure that is; an unknown one is said to be that. 0x1000007E is 0x7E, as
/// Windows writes it in a small dump.
#[cfg(any(windows, test))]
fn stop(code: u32) -> (&'static str, &'static str, Part, Confidence) {
    let code = if code >> 28 == 1 { code & 0x0FFF_FFFF } else { code };
    STOPS.iter().find(|s| s.0 == code).map_or(("", "Cinder doesn't know this stop code. Microsoft lists them all under \"bug check code reference\".", Part::Unknown, Confidence::Low), |s| (s.1, s.2, s.3, s.4))
}

#[cfg(any(windows, test))]
fn blue_screen(at: u64, tag: &str, code: u32, params: &str) -> Event {
    let (name, text, part, sure) = stop(code);
    let why = match sure {
        _ if part == Part::Unknown => "The stop code alone doesn't say which part it was.",
        Confidence::High => "The stop code is about this part.",
        Confidence::Medium => "The stop code usually means this part, not always.",
        Confidence::Low => "The stop code often means this part, but others can cause it.",
    };
    Event { from: vec![(tag.into(), at)], ..Event::new(at, Kind::Bugcheck, Severity::Critical, (part, sure, why), format!("0x{code:X}"), "Windows stopped with a blue screen", text) }.fact("Stop code", name).fact("Parameters", params)
}

/// The vendor behind a PCI vendor number, for the makers of what is usually in a PC.
#[cfg(any(windows, test))]
fn vendor(id: u64) -> &'static str {
    [(0x10DE, "NVIDIA"), (0x1002, "AMD"), (0x1022, "AMD"), (0x8086, "Intel"), (0x144D, "Samsung"), (0x15B7, "Western Digital"), (0x1987, "Phison"), (0xC0A9, "Micron"), (0x10EC, "Realtek"), (0x14C3, "MediaTek"), (0x1B21, "ASMedia")].iter().find(|v| v.0 == id).map_or("", |v| v.1)
}

/// The hardware errors Windows calls WHEA. Never the raw record, the serial number or the FRU fields.
#[cfg(any(windows, test))]
fn whea(e: &Logged) -> Option<Event> {
    let (part, sure, why, what) = match e.id {
        16 | 17 | 40 | 41 | 24..=27 | 42..=45 => (Part::Pcie, Confidence::High, "Windows names the PCIe connection. The device, its slot, a riser cable or the board can be behind it.", "a PCIe device or slot"),
        18 | 19 | 28 | 29 => (Part::Cpu, Confidence::Medium, "The processor reported it. Unstable clocks, voltage or memory can cause it as well as the processor itself.", "the processor"),
        20 | 21 => (Part::Cpu, Confidence::Medium, "The processor's memory and bus controller reported it. The memory can be behind it.", "the processor's memory and bus controller"),
        22 | 23 | 46..=49 => (Part::Ram, Confidence::High, "Windows names the memory.", "the memory"),
        1 | 2 => (Part::Unknown, Confidence::Low, "Windows doesn't say which part reported it.", "a part Windows doesn't name"),
        _ => return None,
    };
    let fixed = matches!(e.id, 2 | 17 | 19 | 21 | 23 | 25 | 27 | 28 | 41 | 43 | 45 | 47 | 49);
    let severity = if !fixed { Severity::Critical } else if part == Part::Pcie { Severity::Low } else { Severity::Medium };
    let (title, text) = if fixed {
        (format!("Hardware error corrected: {what}"), "The hardware noticed an error and put it right: nothing was lost. One now and then is harmless; many, or more and more, mean something is wearing out or isn't stable.")
    } else {
        (format!("Hardware error: {what}"), "The hardware reported an error that couldn't be corrected. Windows usually stops or restarts for one, and logs it at the next start.")
    };
    let source = e.num("ErrorSource").and_then(|n| ["Machine check exception", "Corrected machine check", "Corrected platform error", "Non-maskable interrupt", "PCIe root port", "Generic hardware error source"].get(n as usize)).copied().unwrap_or("");
    let mut ev = Event::new(e.at, Kind::Hardware, severity, (part, sure, why), format!("WHEA {}", e.id), &title, text).fact("Reported through", source);
    if part == Part::Pcie {
        let at = |names: [&str; 3]| Some(format!("{:02x}:{:02x}.{:x}", e.num(names[0])?, e.num(names[1])?, e.num(names[2])?));
        let device = e.num("VendorID").or(e.num("VendorId")).zip(e.num("DeviceID").or(e.num("DeviceId"))).filter(|(v, _)| *v != 0);
        ev = ev.fact("PCIe address", &at(["Bus", "Device", "Function"]).or(at(["BusNumber", "DeviceNumber", "FunctionNumber"])).unwrap_or_default());
        ev = ev.fact("Device", &device.map_or(String::new(), |(v, d)| format!("{v:04X}:{d:04X} {}", vendor(v))));
        for (name, key) in [("Corrected errors", "CorrectableErrorStatus"), ("Uncorrected errors", "UncorrectableErrorStatus")] {
            ev = ev.fact(name, &e.num(key).filter(|n| *n != 0).map_or(String::new(), |n| format!("0x{n:X}")));
        }
        return Some(ev);
    }
    for (name, key) in [("Processor (APIC ID)", "ApicId"), ("Bank", "MCABank"), ("Bank", "Bank"), ("Status", "MciStat"), ("Status", "MciStatus"), ("Error type", "ErrorType"), ("Card", "Card"), ("Module", "Module"), ("Rank", "RankNumber")] {
        ev = ev.fact(name, e.named(key));
    }
    Some(ev)
}

/// Graphics drivers' files that run inside programs.
fn gpu_module(name: &str) -> bool {
    let n = name.to_lowercase();
    ["nvwgf2", "nvoglv", "nvd3d", "nvlddmk", "nvgpucomp", "atidxx", "atio6", "atiumd", "amdxc", "amdxx", "amdvlk", "amdkmdag", "amdwddmg", "igd", "ig9icd", "ig11icd", "ig12icd", "igxelp"].iter().any(|p| n.starts_with(p))
}

/// A module that is a driver's or Windows' own, whose name says nothing about what its user runs: the only names the
/// test report holds.
pub fn known_module(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".sys") || n.ends_with(".ko") || gpu_module(&n) || ["ntdll.dll", "kernel32.dll", "kernelbase.dll", "ucrtbase.dll", "msvcrt.dll", "win32u.dll", "user32.dll", "combase.dll", "rpcrt4.dll", "d3d9.dll", "d3d11.dll", "d3d12.dll", "d3d12core.dll", "dxgi.dll", "clr.dll", "coreclr.dll", "vcruntime140.dll", "msvcp140.dll"].contains(&n.as_str())
}

/// A program that crashed. That is the program's own affair, unless the module says otherwise.
fn program(at: u64, code: String, title: &str, text: &str, name: &str, module: &str) -> Event {
    let filed = if gpu_module(module) {
        (Part::Driver, Confidence::Medium, "It crashed inside a file of the graphics driver. The program or the card can still be the reason.")
    } else if code == "0xC0000006" {
        (Part::Storage, Confidence::Low, "Windows couldn't read part of the program from its drive. A network drive or a removed drive does that too.")
    } else {
        (Part::Unknown, Confidence::Low, "A program crashing is usually that program's own fault, and nothing in the log points to a part of the PC.")
    };
    Event { program: file_name(name), module: file_name(module), ..Event::new(at, Kind::Program, Severity::Low, filed, code, title, text) }
}

/// What the events in wevtutil's XML mean; ones that are none of Cinder's business are passed over.
#[cfg(any(windows, test))]
pub fn windows_events(xml: &str) -> Vec<Event> {
    logged(xml).iter().filter_map(windows_event).collect()
}

#[cfg(any(windows, test))]
fn windows_event(e: &Logged) -> Option<Event> {
    let hex = |s: &str| u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok();
    let restart = |tag: &str, down| Event { from: vec![(tag.into(), e.at)], down, ..Event::new(e.at, Kind::Shutdown, Severity::Medium, (Part::Unknown, Confidence::Low, "Windows only says that it wasn't shut down. A power cut, a freeze, the reset button or a hardware fault all look the same here."), "", "The PC went down without shutting down", "Windows found at its start that it hadn't been shut down before: it lost power, froze and was reset, or crashed without leaving a stop code.") };
    match (e.provider.as_str(), e.id) {
        ("Microsoft-Windows-WER-SystemErrorReporting", 1000 | 1001) => {
            // "0x0000009f (0x0000000000000003, 0x…, 0x…, 0x…)"
            let said = e.get("param1", 0);
            let (code, params) = said.split_once('(').unwrap_or((said, ""));
            Some(blue_screen(e.at, "1001", hex(code)?, params.trim_end_matches([')', ' '])))
        }
        ("Microsoft-Windows-WER-SystemErrorReporting", 1019) => Some(Event { module: file_name(e.get("SuspectedDriver", 0)), ..restart("1019", None) }),
        ("Microsoft-Windows-Kernel-Power", 41) => {
            let code = e.num("BugcheckCode").and_then(|c| u32::try_from(c).ok()).unwrap_or(0);
            let ev = if code == 0 {
                restart("41", None)
            } else {
                blue_screen(e.at, "41", code, &(1..=4).map(|i| e.named(&format!("BugcheckParameter{i}"))).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", "))
            };
            let held = e.named("LongPowerButtonPressDetected").eq_ignore_ascii_case("true") || e.num("PowerButtonTimestamp").is_some_and(|t| t != 0);
            Some(ev.fact("Power button", if held { "It was pressed before the PC went down" } else { "" }).fact("Sleep", if e.num("SleepInProgress").is_some_and(|s| s != 0) { "The PC was going to sleep or waking up" } else { "" }))
        }
        ("EventLog", 6008) => Some(restart("6008", went_down(&e.binary, e.at))),
        ("Microsoft-Windows-WHEA-Logger", _) => whea(e),
        ("Display", 4101) => Some(Event { module: file_name(e.get("", 0)), ..Event::new(e.at, Kind::Gpu, Severity::Medium, (Part::Gpu, Confidence::High, "Windows says the graphics driver stopped answering. The driver, the card, its power or unstable clocks can be behind it."), "4101", "The graphics driver stopped answering and was restarted", "The screen goes black for a moment when this happens, and the program that was drawing often closes.") }),
        ("nvlddmkm", id) => Some(Event { module: "nvlddmkm.sys".into(), ..Event::new(e.at, Kind::Gpu, Severity::Medium, (Part::Gpu, Confidence::Medium, "NVIDIA's driver logged it about the card. The driver, a program or unstable clocks can be behind it."), format!("nvlddmkm {id}"), "NVIDIA's graphics driver reported an error", "The driver logged an error on the graphics card. The number is NVIDIA's own.") }),
        ("Windows Error Reporting", 1001) if e.get("EventName", 2) == "LiveKernelEvent" => {
            let code = hex(e.get("P1", 5))?;
            let (name, text, part, sure) = stop(code);
            let gpu = part == Part::Gpu;
            let title = match code {
                0x117 | 0x141 => "The graphics driver was reset",
                _ if gpu => "Windows noted a problem with the graphics and carried on",
                _ => "Windows noted a problem in its core and carried on",
            };
            Some(Event::new(e.at, if gpu { Kind::Gpu } else { Kind::Kernel }, Severity::Medium, (part, sure, if part == Part::Unknown { "The code alone doesn't say which part it was." } else { "The code usually means this part." }), format!("LiveKernelEvent {code:X}"), title, text).fact("Code name", name))
        }
        ("disk" | "storahci" | "stornvme" | "iaStorAC" | "iaStorVD" | "iaStorA" | "Ntfs" | "Microsoft-Windows-Ntfs", id) => {
            let (title, text, severity) = match (e.provider.as_str(), id) {
                ("disk", 7) => ("A drive has a bad block", "The drive couldn't read or write part of itself. Copy what matters and look at the drive's health.", Severity::Critical),
                ("disk", 154) => ("A drive operation failed because of the hardware", "The drive reported a hardware error. Copy what matters and look at the drive's health.", Severity::Critical),
                ("disk", 11) => ("A drive's controller reported an error", "The drive, its cable or its port didn't answer as it should.", Severity::Medium),
                ("disk", 51) => ("An error while Windows moved memory to or from a drive", "The drive or its connection had a problem. A USB drive that is pulled out does this too.", Severity::Medium),
                ("disk", 153) => ("A drive operation had to be tried again", "The drive took too long or its connection had a problem.", Severity::Low),
                ("Ntfs" | "Microsoft-Windows-Ntfs", 55) => ("A drive's file system is damaged", "Windows found the file system's own records wrong. Its \"Check\" tool in the drive's properties repairs that; the drive or a crash can be behind it.", Severity::Medium),
                (_, 129) => ("A drive stopped answering and was reset", "Windows restarted the connection to a drive that didn't answer. The drive, its firmware, its cable or power saving can be behind it.", Severity::Medium),
                (_, 11) => ("A drive's controller reported an error", "The drive, its cable or its port didn't answer as it should.", Severity::Medium),
                _ => return None,
            };
            // (a volume's name is an identifier: only the disk's number is kept)
            let number = |after: &str| e.data.iter().find_map(|d| d.1.split_once(after)).map(|(_, r)| r.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|n| !n.is_empty());
            Some(Event::new(e.at, Kind::Storage, severity, (Part::Storage, Confidence::High, "Windows names the drive or its connection."), format!("{} {id}", e.provider.trim_start_matches("Microsoft-Windows-")), title, text).fact("Drive", &number("Harddisk").map_or(String::new(), |n| format!("Disk {n}, as Windows' Disk Management numbers them"))).fact("Controller", &number("RaidPort").map_or(String::new(), |n| format!("RaidPort{n}, Windows' name for it"))))
        }
        ("Microsoft-Windows-Kernel-Processor-Power", 37) => Some(Event::new(e.at, Kind::Limit, Severity::Low, (Part::Motherboard, Confidence::Medium, "Windows says the firmware set the limit. Heat, the power adapter or the battery can be its reason."), "37", "The PC's firmware held the processor's speed back", "The firmware (BIOS) told Windows to run the processor slower than it can. That protects the PC from heat or too much power draw and isn't a fault by itself. Windows logs it for each thread; Cinder counts that once.").fact("Held back for", &e.num("CapDurationInSeconds").map_or(String::new(), |s| format!("{s} seconds since Windows' last note")))),
        ("Application Error", 1000) => {
            let code = hex(e.get("ExceptionCode", 6)).map_or(String::new(), |c| format!("0x{c:08X}"));
            let what = match code.as_str() {
                "0xC0000005" => "It used memory it had no right to.",
                "0xC00000FD" => "It ran out of stack: its own calls went too deep.",
                "0xC0000409" => "It stopped itself because it found something wrong.",
                "0xC0000006" => "Windows couldn't read part of it from its drive.",
                "0xE06D7363" | "0xE0434352" => "It hit an error of its own that it didn't handle.",
                "0x80000003" => "It stopped at a breakpoint: it found something wrong itself.",
                _ => "",
            };
            Some(program(e.at, code, "A program crashed", what, e.get("AppName", 0), e.get("ModuleName", 3)))
        }
        ("Application Hang", 1002) => Some(program(e.at, "Hang".into(), "A program stopped responding and was closed", "It didn't answer Windows for a while, and Windows or its user closed it.", e.get("AppName", 0), "")),
        _ => None,
    }
}

// ---------------------------------------------------------------- Linux' journal

/// A journal field as text: journald gives one that isn't UTF-8 as a list of bytes, and one that's too long as null.
#[cfg(any(target_os = "linux", test))]
pub fn field(v: &serde_json::Value, name: &str) -> String {
    match &v[name] {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(a) => String::from_utf8_lossy(&a.iter().filter_map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok())).collect::<Vec<_>>()).into_owned(),
        _ => String::new(),
    }
}

/// When a journal entry was written, in ms.
#[cfg(any(target_os = "linux", test))]
pub fn journal_ms(v: &serde_json::Value, name: &str) -> Option<u64> {
    field(v, name).parse::<u64>().ok().or_else(|| v[name].as_u64()).map(|us| us / 1000)
}

/// NVIDIA's Xid numbers worth words of their own: (number, meaning, severity, the card itself for sure).
#[cfg(any(target_os = "linux", test))]
const XIDS: &[(u32, &str, Severity, Confidence)] = &[
    (8, "The card stopped working on what it was given.", Severity::Medium, Confidence::Medium),
    (13, "The card refused what a program asked of it. Usually the program's or the driver's fault.", Severity::Low, Confidence::Low),
    (31, "The card was sent to memory it may not use. Usually the program's or the driver's fault.", Severity::Low, Confidence::Low),
    (43, "The card stopped working on what a program gave it. The program is ended, the card carries on.", Severity::Low, Confidence::Low),
    (48, "The card's memory had an error that couldn't be corrected.", Severity::Critical, Confidence::High),
    (62, "The card's own controller stopped.", Severity::Critical, Confidence::Medium),
    (63, "The card set aside part of its memory after errors.", Severity::Medium, Confidence::High),
    (64, "The card couldn't set aside faulty memory.", Severity::Critical, Confidence::High),
    (74, "The link between graphics cards had an error.", Severity::Medium, Confidence::High),
    (79, "The card disappeared from the PC (\"fallen off the bus\"). Power, heat, the slot or a riser cable are common reasons.", Severity::Critical, Confidence::High),
    (94, "The card's memory had an error that was contained.", Severity::Medium, Confidence::High),
    (95, "The card's memory had an error that wasn't contained.", Severity::Critical, Confidence::High),
    (109, "The card took too long to switch between programs.", Severity::Medium, Confidence::Medium),
    (119, "The card's own controller didn't answer the driver.", Severity::Medium, Confidence::Medium),
    (120, "The card's own controller failed.", Severity::Medium, Confidence::Medium),
];

/// What the kernel's lines mean, in the order they were logged. amdgpu names the program whose work the card was stuck on
/// in a line of its own, after the one that says so: it goes with that event.
#[cfg(any(target_os = "linux", test))]
pub fn kernel_lines(lines: impl Iterator<Item = (u64, String)>) -> Vec<Event> {
    let mut out: Vec<Event> = Vec::new();
    for (at, line) in lines {
        match (kernel_line(at, &line), out.last_mut()) {
            (Some(e), _) => out.push(e),
            (None, Some(e)) if e.code == "amdgpu" && at.abs_diff(e.at) <= BURST_MS => {
                if let Some(program) = stuck_on(&line) {
                    e.program = program;
                } else if let Some((_, said)) = line.split_once("*ERROR* ").filter(|(_, s)| s.contains(" in command stream")) {
                    // ("Illegal opcode in command stream": it was sent work it can't read)
                    *e = std::mem::take(e).fact("The card said", said);
                }
            }
            _ => {}
        }
    }
    out
}

/// "amdgpu 0000:03:00.0:  Process example.exe pid 12 thread vkd3d_queue pid 34" as "example.exe (vkd3d_queue)"; older
/// kernels write "Process information: process example.exe pid …".
#[cfg(any(target_os = "linux", test))]
fn stuck_on(line: &str) -> Option<String> {
    let (_, rest) = line.split_once("Process information: process ").or_else(|| line.split_once(" Process "))?;
    let (program, rest) = rest.split_once(" pid ")?;
    let thread = rest.split_once(" thread ")?.1.rsplit_once(" pid ")?.0.trim();
    let program = file_name(program);
    (!program.is_empty()).then(|| if thread.is_empty() || thread == program { program.clone() } else { format!("{program} ({})", clip(thread)) })
}

/// What one line of the kernel's log means; None for a line that is none of Cinder's business. A program's name in it
/// is cut off or, for one the kernel ended, kept as the program.
#[cfg(any(target_os = "linux", test))]
pub fn kernel_line(at: u64, line: &str) -> Option<Event> {
    let has = |s: &str| line.contains(s);
    let upto = |end: &str| line.split(end).next().unwrap_or("");
    // the PCI address or device a driver puts first: "amdgpu 0000:03:00.0: …" (behind Intel's VMD the first number is longer)
    let pci = || line.split_whitespace().map(|w| w.trim_end_matches(':')).find(|w| matches!(w.as_bytes(), [d @ .., b':', _, _, b':', _, _, b'.', _] if (4..=8).contains(&d.len()) && d.iter().all(u8::is_ascii_hexdigit))).unwrap_or("");
    let ev = |kind, severity, filed, code: &str, title: &str, text: &str, said: &str| Some(Event::new(at, kind, severity, filed, code, title, text).fact("The log's line", said));
    let cpu = (Part::Cpu, Confidence::Medium, "The processor reported it. Unstable clocks, voltage or memory can cause it as well as the processor itself.");
    let fixed = "The hardware noticed an error and put it right: nothing was lost. One now and then is harmless; many, or more and more, mean something is wearing out or isn't stable.";
    let bad = "The hardware reported an error that couldn't be corrected. Data may have been damaged, and the PC often stops for one.";
    // ---- errors the hardware reported
    if has("[Hardware Error]") {
        // "CPU 3: Machine Check: 0 Bank 5: bea0000000000108": bit 61 of the status is "not corrected"
        if let Some((_, rest)) = line.split_once("Machine Check") {
            let status = rest.split("Bank ").nth(1).and_then(|b| b.split(": ").nth(1)).and_then(|s| u64::from_str_radix(s.split_whitespace().next()?, 16).ok());
            let lost = rest.starts_with(" Exception") || status.is_some_and(|s| s >> 61 & 1 == 1);
            // bit 44 is AMD's "deferred"; Intel counts corrected errors there, and the line doesn't say whose it is
            if !lost && status.is_some_and(|s| s >> 44 & 1 == 1) {
                return ev(Kind::Hardware, Severity::Medium, cpu, "MCE", "Hardware error noted: the processor", "The processor reported an error and carried on. From an AMD processor this record means data that couldn't be corrected and that nothing had used yet; from an Intel one, many corrected errors.", line);
            }
            return if lost { ev(Kind::Hardware, Severity::Critical, cpu, "MCE", "Hardware error: the processor", bad, line) } else { ev(Kind::Hardware, Severity::Medium, cpu, "MCE", "Hardware error corrected: the processor", fixed, line) };
        }
        return if has("Corrected error, no action required") {
            ev(Kind::Hardware, Severity::Medium, cpu, "MCE", "Hardware error corrected: the processor", fixed, "")
        } else if has("Uncorrected, software") || has("System Fatal error") {
            ev(Kind::Hardware, Severity::Critical, cpu, "MCE", "Hardware error: the processor", bad, "")
        } else if has("Deferred error") {
            ev(Kind::Hardware, Severity::Medium, cpu, "MCE", "Hardware error set aside: the processor", "The hardware found data it couldn't correct and marked it before anything used it. The PC carries on; if that data is needed later, a program or the PC can stop.", "")
        } else {
            // "{1}[Hardware Error]: event severity: corrected": the firmware's own report (APEI)
            let firmware = (Part::Unknown, Confidence::Low, "The PC's firmware reported it. The lines after it in the system's log can say which part it was.");
            match line.split_once("event severity: ").map_or("", |(_, r)| r.trim()) {
                "corrected" => ev(Kind::Hardware, Severity::Medium, firmware, "APEI", "Hardware error corrected, reported by the firmware", fixed, line),
                "recoverable" | "fatal" => ev(Kind::Hardware, Severity::Critical, firmware, "APEI", "Hardware error, reported by the firmware", bad, line),
                _ => None,
            }
        };
    }
    if has("EDAC MC") && (has(" CE ") || has(" UE ")) {
        let ram = (Part::Ram, Confidence::High, "The memory controller counted it as a memory error.");
        // "… on DIMM_A1 (channel:1 slot:0 page:0x… offset:0x…": what follows the name is different every time
        let module = upto(" (").rsplit_once(" on ").map_or("", |(_, m)| m);
        let e = if has(" UE ") { ev(Kind::Hardware, Severity::Critical, ram, "EDAC UE", "Hardware error: the memory", bad, line) } else { ev(Kind::Hardware, Severity::Medium, ram, "EDAC CE", "Hardware error corrected: the memory", fixed, line) };
        return e.map(|e| e.fact("Memory module", module));
    }
    if let Some((_, rest)) = line.split_once("PCIe Bus Error: severity=") {
        let pcie = (Part::Pcie, Confidence::High, "The kernel names the PCIe connection. The device, its slot, a riser cable or the board can be behind it.");
        let e = if rest.starts_with("Correct") {
            ev(Kind::Hardware, Severity::Low, pcie, "AER", "Hardware error corrected: a PCIe device or slot", fixed, line)
        } else if rest.contains("(Non-Fatal)") {
            ev(Kind::Hardware, Severity::Medium, pcie, "AER", "Hardware error: a PCIe device or slot", "One transfer over the connection failed and couldn't be corrected. The connection itself kept working.", line)
        } else {
            ev(Kind::Hardware, Severity::Critical, pcie, "AER", "Hardware error: a PCIe device or slot", bad, line)
        };
        return e.map(|e| e.fact("PCIe address", pci()));
    }
    // ---- the graphics card
    if let Some((_, rest)) = line.split_once("NVRM: Xid (") {
        // "PCI:0000:01:00): 79, pid=1234, name=…, GPU has fallen off the bus."
        let n: u32 = rest.split("): ").nth(1)?.split(',').next()?.trim().parse().ok()?;
        let (text, severity, sure) = XIDS.iter().find(|x| x.0 == n).map_or(("NVIDIA lists what its Xid numbers mean in its driver's documentation.", Severity::Medium, Confidence::Medium), |x| (x.1, x.2, x.3));
        return ev(Kind::Gpu, severity, (Part::Gpu, sure, "NVIDIA's driver logged it about the card. The driver or a program can be behind it."), &format!("Xid {n}"), "NVIDIA's graphics driver reported an error", text, "").map(|e| e.fact("PCIe address", rest.split(')').next().unwrap_or("").trim_start_matches("PCI:")));
    }
    let gpu = (Part::Gpu, Confidence::High, "The graphics driver named the card. The driver, a program, its power or unstable clocks can be behind it.");
    let driver = ["amdgpu", "i915", "xe", "nouveau", "radeon"].into_iter().find(|d| line.trim_start().starts_with(&format!("{d} ")) || has(&format!("[{d}]")));
    if let Some(driver) = driver {
        // one ring that can't be reset isn't the end: amdgpu then resets the whole card, and says so if that fails too
        let ring = (has("Ring ") || has("ring ")) && has("reset failed");
        let failed = (has("reset failed") && !ring) || has("Recovery Failed") || (has("device wedged") && !has("device wedged, but")) || has("declared wedged") || has("GPU is lost");
        // (i915 names the program after ", in", xe after " in": it ends there)
        let said = upto(" in ").trim_end_matches(',');
        // i915's "Resetting chip for …" and "Resetting rcs0 for …"
        let resetting = line.split_once("Resetting ").is_some_and(|(_, r)| r.split(' ').nth(1) == Some("for"));
        if failed || ring || has("GPU reset begin") || has("GPU HANG") || (has("ring ") && has(" timeout")) || has("ngine reset") || has("Timedout job") || resetting {
            let (severity, title, text) = if failed { (Severity::Critical, "The graphics driver couldn't bring the card back", "The card stopped answering and resetting it didn't help. It usually works again after a restart.") } else if has("soft recovered") || has("Timedout job") { (Severity::Medium, "The graphics card took too long, and its work was ended", "The driver ended the work the card was stuck on. The program that was drawing can close.") } else { (Severity::Medium, RESET.0, RESET.1) };
            return ev(Kind::Gpu, severity, gpu, driver, title, text, said).map(|e| e.fact("PCIe address", pci()));
        }
    }
    // ---- drives
    // (`before`: what stands before the device's name; "ata1.00" and "ata1" are one)
    let drive = |severity, before: &str, code: &str, title: &str, text: &str, said: &str| {
        let name: String = line.split_once(before).map_or("", |(_, r)| r).chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        ev(Kind::Storage, severity, (Part::Storage, Confidence::High, "The kernel names the drive or its connection."), code, title, text, said).map(|e| e.fact("Drive", &name))
    };
    let stuck = "The kernel restarted the connection to a drive that didn't answer. The drive, its firmware, its cable or power saving can be behind it.";
    let slow = "The drive, its firmware, its cable or power saving can be behind it.";
    if has("critical medium error") {
        return drive(Severity::Critical, ", dev ", "Medium error", "A drive couldn't read part of itself", "The drive has a bad spot. Copy what matters and look at the drive's health.", line);
    }
    if (has("I/O error, dev ") || has("I/O Error (sct")) && !has("dev loop") {
        return drive(Severity::Medium, if has(", dev ") { ", dev " } else { "" }, "I/O error", "A drive operation failed", "The drive or its connection had a problem. A USB drive that is pulled out does this too.", line);
    }
    if line.starts_with("nvme ") && ((has("I/O") && has("timeout")) || has("controller is down")) {
        let (title, text) = if has("reset controller") || has("controller is down") { ("A drive stopped answering and was reset", stuck) } else { ("A drive took too long to answer", slow) };
        return drive(Severity::Medium, "nvme ", "nvme", title, text, line);
    }
    if line.starts_with("ata") && (has("exception Emask") || has("hard resetting link")) {
        let (title, text) = if has("hard resetting link") { ("A drive stopped answering and was reset", stuck) } else { ("A drive or its connection had an error", slow) };
        return drive(Severity::Medium, "", "ata", title, text, line);
    }
    if has("EXT4-fs error") || has("BTRFS error") || has("BTRFS critical") || (has("XFS (") && has("orruption")) {
        // (what follows the device can name a file)
        let said = line.split("):").next().map_or(String::new(), |s| format!("{s})"));
        return drive(Severity::Medium, if has("XFS (") { "XFS (" } else { "(device " }, "File system", "A drive's file system reported an error", "The kernel found the file system's own records wrong, or couldn't read them. The drive or a crash can be behind it.", &said);
    }
    // ---- the kernel itself
    let os = (Part::Os, Confidence::Low, "It happened in the kernel. A driver, the kernel or unstable hardware can be behind it.");
    if has("Kernel panic - not syncing") {
        return ev(Kind::Panic, Severity::Critical, os, "Panic", "The Linux kernel stopped", "The kernel met something it couldn't carry on from.", line).map(|e| Event { from: vec![("panic".into(), at)], ..e });
    }
    if has("soft lockup") || has("hard LOCKUP") || has("Hard LOCKUP") {
        return ev(Kind::Kernel, Severity::Medium, os, "Lockup", "A processor core was stuck", "One core did nothing but one job in the kernel for many seconds.", upto(" ["));
    }
    if line.starts_with("BUG: ") || line.starts_with("Oops: ") || has("kernel BUG at") || line.starts_with("general protection fault") || line.starts_with("Internal error: Oops") {
        // (other lines that start with "BUG: " can name a program: of those only what is known not to is kept)
        let whole = !line.starts_with("BUG: ") || line.starts_with("BUG: unable to handle") || line.starts_with("BUG: kernel NULL pointer");
        let said = if whole { line } else { ["BUG: Bad page state", "BUG: Bad page map"].into_iter().find(|f| line.starts_with(f)).unwrap_or("") };
        return ev(Kind::Kernel, Severity::Medium, os, "Oops", "The Linux kernel hit an error", "Something in the kernel or a driver failed. The PC may carry on, but a restart is wise.", said);
    }
    if line.starts_with("INFO: task ") && has("blocked for more than") {
        return ev(Kind::Kernel, Severity::Low, os, "Hung task", "A program waited in the kernel for minutes", "Usually a drive or a network share that didn't answer.", "");
    }
    if has("Out of memory: Killed process") || has("Memory cgroup out of memory: Killed process") {
        let name = line.split_once('(').and_then(|(_, r)| r.split_once(')')).map_or("", |n| n.0);
        return Some(Event { program: file_name(name), ..Event::new(at, Kind::Kernel, Severity::Low, (Part::Os, Confidence::High, "The kernel ended a program to free memory. That says nothing about the memory being faulty."), "Out of memory", "The PC ran out of memory and Linux ended a program", "All the memory was in use, so the kernel ended a program to keep the PC running.") });
    }
    if has("critical temperature reached") {
        return ev(Kind::Limit, Severity::Critical, (Part::Unknown, Confidence::Low, "The kernel names a temperature zone, not the part."), "Too hot", "The PC reached its critical temperature", "The kernel shuts the PC down when this happens, to protect it.", line);
    }
    if has("temperature above threshold") && has("throttled") {
        return ev(Kind::Limit, Severity::Low, (Part::Cpu, Confidence::High, "The processor says it reached its temperature limit."), "Too hot", "The processor slowed down because of heat", "The processor protects itself by running slower. That isn't a fault by itself, but better cooling would make it faster.", "");
    }
    None
}

/// A program's crash as systemd-coredump noted it.
#[cfg(any(target_os = "linux", test))]
pub fn coredump(v: &serde_json::Value) -> Option<Event> {
    let at = journal_ms(v, "COREDUMP_TIMESTAMP").or(journal_ms(v, "__REALTIME_TIMESTAMP"))?;
    let signal = clip(&field(v, "COREDUMP_SIGNAL_NAME"));
    let (exe, comm) = (file_name(&field(v, "COREDUMP_EXE")), field(v, "COREDUMP_COMM"));
    // a Windows program's file is Wine's loader: its own name is the process's
    let name = if exe.is_empty() || exe.contains("wine") || exe.contains("preloader") { comm.as_str() } else { &exe };
    let what = match signal.as_str() {
        "SIGSEGV" | "SIGBUS" => "It used memory it had no right to.",
        "SIGABRT" => "It stopped itself because it found something wrong.",
        "SIGILL" | "SIGTRAP" => "It ran into something that isn't a valid instruction for it, often on purpose after it found something wrong.",
        "SIGFPE" => "It made a calculation that has no result.",
        _ => "",
    };
    if name.trim().is_empty() { None } else { Some(program(at, signal, "A program crashed", what, name, "")) }
}

/// The boots that ended without a word of shutting down, each at the time of its last entry. `boots`: each boot's id and
/// its last entry (ms), oldest first, the present one last; `ended`: the ids with a shutdown note. None where no earlier
/// boot has one, unless this PC's log is known to have had them (`noted`): such a log can't tell the two apart.
#[cfg(any(target_os = "linux", test))]
pub fn unclean(boots: &[(String, u64)], ended: &[String], noted: bool) -> Option<Vec<Event>> {
    let past = &boots[..boots.len().saturating_sub(1)];
    let clean = |id: &String| ended.contains(id);
    (noted || past.iter().any(|b| clean(&b.0))).then(|| past.iter().filter(|b| !clean(&b.0)).map(|b| Event {
        down: Some(b.1),
        from: vec![("boot".into(), b.1)],
        ..Event::new(b.1, Kind::Shutdown, Severity::Medium, (Part::Unknown, Confidence::Low, "The log just stops. A power cut, a freeze, the reset button or a hardware fault all look the same there."), "", "The PC may have gone down without shutting down", "The system's log ends without a word of shutting down. It lost power, froze or was reset, or its last lines weren't saved in time.")
    }).collect())
}

// ---------------------------------------------------------------- made-up events for tests and screenshots

/// Made-up events, sources and a restart, for the page's tests and the screenshots.
#[cfg(test)]
pub fn demo(now: u64) -> Crashes {
    let ms = |ago: u64| (now - ago) * 1000;
    let mut s = Store::default();
    let whea = "<Event xmlns='x'><System><Provider Name='Microsoft-Windows-WHEA-Logger'/><EventID>ID</EventID><TimeCreated SystemTime='2026-01-01T00:00:00Z'/></System><EventData><Data Name='ErrorSource'>4</Data><Data Name='Bus'>0x1</Data><Data Name='Device'>0x0</Data><Data Name='Function'>0x0</Data><Data Name='VendorID'>0x10de</Data><Data Name='DeviceID'>0x1234</Data><Data Name='ApicId'>4</Data><Data Name='MCABank'>5</Data><Data Name='ErrorType'>9</Data></EventData></Event>";
    let hw = |id: &str, ago: u64| Event { at: ms(ago), last: ms(ago), ..windows_events(&whea.replace("ID<", &format!("{id}<"))).remove(0) };
    let stop = Event { down: Some(ms(7500)), ..blue_screen(ms(7200), "1001", 0x116, "0x1, 0x2, 0x3, 0x4") };
    let mut found = vec![stop, hw("18", 5 * 3600), program(ms(90_000), "0xC0000005".into(), "A program crashed", "It used memory it had no right to.", "Example Game.exe", "Example.dll")];
    found.extend((0..12).map(|i| hw("17", 200_000 + i * 60)));
    found.push(Event::new(ms(9 * 86400), Kind::Gpu, Severity::Medium, (Part::Gpu, Confidence::High, "Windows says the graphics driver stopped answering. The driver, the card, its power or unstable clocks can be behind it."), "4101", "The graphics driver stopped answering and was restarted", "The screen goes black for a moment when this happens, and the program that was drawing often closes."));
    s.take(found);
    s.events.reverse();
    let sources = vec![Source { name: "System log", ..Default::default() }, Source { name: "Program crashes", gap: Gap::Restricted("This is made up: the example account may not read this log.".into()), full: false }];
    Crashes { events: s.events, sources, read_at: now - 120, since: now - FIRST_S, ..Default::default() }
}

#[cfg(test)]
mod tests;
