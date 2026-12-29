//! Whether a game, the cooling or a drive does worse than this PC's own earlier sessions (the Health page's Performance
//! part): arithmetic over what sessions.rs and storage.rs have saved, no file or thread of its own.
//!
//! A game's newest three comparable sessions are held against up to ten before them, by medians. Comparable: the same
//! game, processor, graphics card, screen mode, tune and power source, ten minutes or longer, and nothing the user said
//! about the game's own settings in between, which can't be read. A reading counts as changed only when the median and
//! each of the three are past the user's threshold, and the change is more than the earlier sessions differ among
//! themselves. What changed with it is named as possible, never as the cause: these figures only show what moved together.

use crate::pages::sessions::same_tune;
use crate::sessions::{FANS, FPS, HEAT, Hw, POWER, Session};
use crate::storage::{Acc, Rec, slow_ms};
use std::collections::BTreeMap;

/// The sessions looked at as "now", and how many before them are needed and used.
pub const RECENT: usize = 3;
pub const BASE_MIN: usize = 3;
pub const BASE_MAX: usize = 10;
pub const NEED: usize = RECENT + BASE_MIN;
/// A shorter session is mostly loading and menus.
const MIN_S: u64 = 600;
/// A part's readings under load count once it was loaded this long.
const LOAD_S: f32 = 300.0;
/// How many of a game's sessions the small graphs go back.
const GRAPH: usize = 40;
/// Readings this close count as similar (%), and temperatures this close as the same (°C).
const SIMILAR: f32 = 10.0;
const SAME_C: f32 = 3.0;
/// The card is what limits the frame rate from this use on: below it a lower clock can simply mean less to do.
const BOUND: f32 = 90.0;
/// Fans have to be this much faster (%), and heat has to hold a part back for so many more points of the loaded time.
const FAN_PCT: f32 = 20.0;
const HEAT_POINTS: f32 = 10.0;
/// A drive has to take this much longer (%) to answer, and at least a fifth of what counts as slow for its kind: a
/// fast drive's tenth of a millisecond doubles with the kind of work alone.
const DRIVE_PCT: f32 = 50.0;
const DRIVE_FLOOR: f32 = 0.2;
/// Operations behind a session's or a day's response time.
const DRIVE_OPS: f64 = 2000.0;
/// The drive history: the days that are "now", how far back "before" goes, and how many days with enough operations it takes.
pub const DRIVE_NOW: i64 = 7;
pub const DRIVE_BACK: i64 = 60;
pub const DRIVE_DAYS: [usize; 2] = [3, 5];

/// The user's thresholds (`Settings::perf_drop_pct` and `perf_rise_c`), kept in range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub drop_pct: f32,
    pub rise_c: f32,
}

pub const DROP: (i64, i64) = (5, 30);
pub const RISE: (i64, i64) = (4, 20);

impl Limits {
    pub fn new(drop_pct: u32, rise_c: u32) -> Self {
        Limits { drop_pct: (drop_pct as i64).clamp(DROP.0, DROP.1) as f32, rise_c: (rise_c as i64).clamp(RISE.0, RISE.1) as f32 }
    }
}

/// One reading before and now.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    /// `Session::loaded`'s names, `LOW1`, `LOW01`, `DISK`.
    pub key: &'static str,
    pub was: f32,
    pub now: f32,
    /// How many earlier sessions (days, for a drive) have the reading.
    pub base_n: usize,
    /// The newest three on their own.
    each: [f32; RECENT],
    /// How far the earlier ones differ among themselves: twice their spread (as a standard deviation, from the median
    /// absolute deviation, which one odd session doesn't move), and more with few of them, whose spread is a guess.
    noise: f32,
    /// The lowest and highest earlier one, with a quarter of them left out at each end.
    band: [f32; 2],
    /// The reading over the comparable sessions, oldest first; NaN where one has none.
    pub points: Vec<f32>,
}

fn median(mut v: Vec<f32>) -> f32 {
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n == 0 { f32::NAN } else { (v[(n - 1) / 2] + v[n / 2]) / 2.0 }
}

impl Change {
    /// None without enough readings on either side. `now` can hold more than three: the last three have to agree.
    fn of(key: &'static str, before: &[f32], now: &[f32]) -> Option<Change> {
        let base: Vec<f32> = before.iter().copied().filter(|v| v.is_finite()).collect();
        let each: [f32; RECENT] = now.get(now.len().checked_sub(RECENT)?..)?.try_into().ok()?;
        if base.len() < BASE_MIN || now.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let was = median(base.clone());
        let mut order = base.clone();
        order.sort_by(f32::total_cmp);
        let out = base.len() / 4;
        let band = [order[out], order[base.len() - 1 - out]];
        let noise = 2.0 * 1.4826 * (BASE_MAX as f32 / base.len() as f32).sqrt() * median(base.iter().map(|v| (v - was).abs()).collect());
        Some(Change { key, was, now: median(now.to_vec()), base_n: base.len(), each, noise, band, points: Vec::new() })
    }

    /// The change in %; None from nothing.
    pub fn pct(&self) -> Option<f32> {
        (self.was > 0.0).then(|| (self.now / self.was - 1.0) * 100.0)
    }

    /// Whether the median and each of the newest three are at or past `limit`, up or down, by more than the noise, and
    /// outside what the earlier ones were: with few of them, or ones all over the place, the spread alone says too little.
    fn past(&self, limit: f32, up: bool) -> bool {
        let over = |v: f32| if up { v >= limit && v > self.band[1] } else { v <= limit && v < self.band[0] };
        over(self.now) && self.each.iter().all(|v| over(*v)) && (self.now - self.was).abs() > self.noise
    }

    fn fell(&self, pct: f32) -> bool {
        self.was > 0.0 && self.past(self.was * (1.0 - pct / 100.0), false)
    }

    fn rose(&self, pct: f32) -> bool {
        self.was > 0.0 && self.past(self.was * (1.0 + pct / 100.0), true)
    }

    fn rose_by(&self, step: f32) -> bool {
        self.past(self.was + step, true)
    }

    fn within(&self, pct: f32) -> bool {
        self.pct().is_some_and(|p| p.abs() <= pct)
    }
}

pub const LOW1: &str = "low1";
pub const LOW01: &str = "low01";
/// The game's drive: the average time a read and a write took.
pub const DISK: [&str; 2] = ["read_ms", "write_ms"];

/// Every reading compared, in the page's order.
fn keys() -> impl Iterator<Item = &'static str> {
    [FPS, LOW1, LOW01, "gpu_clock", "cpu_clock", "gpu_use", "cpu_use", "gpu_w", "cpu_w", "gpu_temp", "gpu_hot", "gpu_mem_temp", "cpu_temp", "cpu_hot", "gpu_fan", "gpu_fan_pct"].into_iter().chain(FANS).chain([HEAT[1], HEAT[0], POWER[1], POWER[0]]).chain(DISK).chain(["vram", "ram"])
}

/// A session's reading; NaN when it has none, or not enough behind it. `whole`: the frame rate over the whole session.
fn value(s: &Session, key: &str, whole: bool) -> f32 {
    let disk = |i: usize| s.disk_ms[i].filter(|_| s.disk_ops[i] as f64 >= DRIVE_OPS);
    let v = match key {
        LOW1 => s.fps.and_then(|f| f.low1),
        LOW01 => s.fps.and_then(|f| f.low01),
        FPS if whole => s.fps.map(|f| f.avg),
        _ if key == DISK[0] => disk(0),
        _ if key == DISK[1] => disk(1),
        _ => s.loaded.get(key).copied().filter(|_| s.loaded_s[(key == FPS || key == "vram" || key.starts_with("gpu")) as usize] >= LOAD_S),
    };
    v.unwrap_or(f32::NAN)
}

/// What was found. The first four (and, without frame rates, the clocks) are a loss of performance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fps,
    Low1,
    Low01,
    GpuClock,
    CpuClock,
    /// A part is hotter: processor, graphics card.
    Hotter(usize),
    /// Fans turn faster for the same temperature: the graphics card's, or a case fan's.
    Fan,
    /// Heat holds a part back for more of the time.
    Held(usize),
    /// The game's drive takes longer to answer: reads, writes.
    Drive(usize),
}

impl Kind {
    /// Whether one session's reading is as far from what it `was` as `compare` asks for.
    fn reached(self, was: f32, v: f32, l: Limits) -> bool {
        match self {
            Kind::Fps | Kind::Low1 | Kind::Low01 | Kind::GpuClock | Kind::CpuClock => v <= was * (1.0 - l.drop_pct / 100.0),
            Kind::Hotter(_) => v >= was + l.rise_c,
            Kind::Fan => v >= was * (1.0 + FAN_PCT / 100.0),
            Kind::Held(_) => v >= was + HEAT_POINTS,
            Kind::Drive(_) => v >= was * (1.0 + DRIVE_PCT / 100.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub kind: Kind,
    /// The reading it was found in: its line in `Report::rows`.
    pub key: &'static str,
    /// The part drew about the same power (true), or there is no reading of it and its use was about the same (false).
    pub at_power: bool,
}

/// Something that changed along with it, and what to try.
#[derive(Clone, Debug, PartialEq)]
pub struct Factor {
    pub what: String,
    pub step: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// A game's comparison.
#[derive(Clone, Debug)]
pub struct Report {
    pub base_n: usize,
    /// Every reading both sides have.
    pub rows: Vec<Change>,
    pub found: Vec<Found>,
    /// The card was busy enough to be what limits the frame rate, before and now.
    pub gpu_bound: bool,
    /// The change came with this graphics driver update: from, to.
    pub driver: Option<(String, String)>,
    pub factors: Vec<Factor>,
    pub confidence: Confidence,
    pub why: String,
}

impl Report {
    pub fn row(&self, key: &str) -> Option<&Change> {
        self.rows.iter().find(|r| r.key == key)
    }

    fn has(&self, kind: Kind) -> bool {
        self.found.iter().any(|f| f.kind == kind)
    }

    /// Whether what was found is a loss of performance. A lower clock with the frame rate where it was isn't.
    pub fn slower(&self) -> bool {
        [Kind::Fps, Kind::Low1, Kind::Low01].iter().any(|k| self.has(*k)) || (self.row(FPS).is_none() && (self.has(Kind::GpuClock) || self.has(Kind::CpuClock)))
    }
}

/// Why there aren't enough sessions: how many there are, and what the others were left out for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Few {
    pub have: usize,
    pub short: usize,
    /// Played with another (or an unknown) tune, screen mode, part or power source than the newest, or retuned on the way.
    pub other: usize,
    /// Recorded by an older Cinder without readings under load, or never loaded long enough.
    pub bare: usize,
}

pub enum Outcome {
    NotEnough(Few),
    Judged(Box<Report>),
}

/// One game with sessions.
pub struct Game {
    pub id: String,
    pub name: String,
    pub outcome: Outcome,
    /// The session the user's "settings changed" would be noted on, and the one it was last noted on.
    pub mark: Option<u64>,
    pub marked: Option<u64>,
}

/// Mostly on battery; `None` where nothing says.
fn on_battery(s: &Session) -> Option<bool> {
    s.battery.map(|share| share >= 0.5)
}

fn comparable(a: &Session, b: &Session) -> bool {
    a.hw.cpu == b.hw.cpu && a.hw.gpu == b.hw.gpu && a.display == b.display && on_battery(a) == on_battery(b) && (0..2).all(|part| same_tune(a, b, part).unwrap_or(a.labels[part] == b.labels[part]))
}

/// Every game with a finished session: what was found first, then the steady ones, then those without enough sessions.
pub fn games(list: &[Session], l: Limits) -> Vec<Game> {
    let mut by_game: BTreeMap<&str, Vec<&Session>> = BTreeMap::new();
    // (in the order they were recorded: a clock that was set back doesn't turn it around)
    list.iter().for_each(|s| by_game.entry(&s.game).or_default().push(s));
    let mut out: Vec<Game> = by_game.into_values().map(|all| judge(&all, l)).collect();
    out.sort_by_cached_key(|g| {
        let rank = match &g.outcome {
            Outcome::Judged(r) if r.slower() => 0,
            Outcome::Judged(r) if !r.found.is_empty() => 1,
            Outcome::Judged(_) => 2,
            Outcome::NotEnough(_) => 3,
        };
        (rank, g.name.to_lowercase())
    });
    out
}

/// One game's sessions, oldest first (never empty).
fn judge(all: &[&Session], l: Limits) -> Game {
    let last = all[all.len() - 1];
    let from = all.iter().rposition(|s| s.new_settings_after);
    let mut few = Few::default();
    let mut game = Game { id: last.game.clone(), name: last.name.clone(), outcome: Outcome::NotEnough(few), mark: Some(last.id), marked: from.map(|i| all[i].id) };
    let mut usable: Vec<&Session> = Vec::new();
    for s in &all[from.map_or(0, |i| i + 1)..] {
        if s.secs() < MIN_S {
            few.short += 1;
        } else if s.retuned {
            few.other += 1;
        } else if s.fps.is_none() && s.loaded_s.iter().all(|s| *s < LOAD_S) {
            few.bare += 1;
        } else {
            usable.push(s);
        }
    }
    let n = usable.len();
    if let Some(newest) = usable.last().copied() {
        usable.retain(|s| comparable(s, newest));
    }
    (few.other, few.have) = (few.other + n - usable.len(), usable.len());
    if usable.len() < NEED {
        game.outcome = Outcome::NotEnough(few);
        return game;
    }
    let at = usable.len() - RECENT;
    let recent = &usable[at..];
    let before = |at: usize| &usable[at.saturating_sub(BASE_MAX)..at];
    let mut report = compare(before(at), recent, l);
    let mut from = at;
    // each side of the last graphics driver update, which may lie further back than the newest three. It is only named when
    // the drop was there in the first three sessions after it and still is
    if let Some(d) = (BASE_MIN..=at).rev().find(|d| usable[*d].hw.driver != usable[d - 1].hw.driver) {
        let still = compare(before(d), recent, l);
        let first = compare(before(d), &usable[d..d + RECENT], l);
        let mut shared = still.found.iter().filter(|f| first.has(f.kind)).peekable();
        if shared.peek().is_some() {
            let names = (usable[d - 1].hw.driver.clone(), usable[d].hw.driver.clone());
            // (nor is it named when the last session before it was already past the limit)
            let whole = whole_fps(before(d)) || whole_fps(recent);
            let already = shared.any(|f| still.row(f.key).zip(before(d).iter().rev().map(|s| value(s, f.key, whole)).find(|v| v.is_finite())).is_some_and(|(r, v)| f.kind.reached(r.was, v, l)));
            // (a driver that went unread for a while isn't an update)
            report = Report { driver: Some(names).filter(|(a, b)| !already && !a.is_empty() && !b.is_empty()), ..still };
            from = d;
        }
    }
    let graph = &usable[usable.len().saturating_sub(GRAPH)..];
    let whole = whole_fps(graph);
    for r in &mut report.rows {
        r.points = graph.iter().map(|s| value(s, r.key, whole)).collect();
    }
    if !report.found.is_empty() {
        // the user's word goes before the sessions that differ
        game.mark = Some(usable[from - 1].id);
        explain(&mut report, before(from), recent);
    }
    game.outcome = Outcome::Judged(Box::new(report));
    game
}

/// The frame rate under load is only held against itself: with a session that has just the whole one, all go by that.
fn whole_fps(sessions: &[&Session]) -> bool {
    sessions.iter().any(|s| s.fps.is_some() && !value(s, FPS, false).is_finite())
}

/// The rules: `before` against `recent` (three sessions).
fn compare(before: &[&Session], recent: &[&Session], l: Limits) -> Report {
    let whole = whole_fps(before) || whole_fps(recent);
    let of = |list: &[&Session], key| -> Vec<f32> { list.iter().map(|s| value(s, key, whole)).collect() };
    let rows: Vec<Change> = keys().filter_map(|key| Change::of(key, &of(before, key), &of(recent, key))).collect();
    let row = |key: &str| rows.iter().find(|r| r.key == key);
    // about the same power, else (not reported) about the same use; None when neither can be said
    let alike = |part: usize| match row(["cpu_w", "gpu_w"][part]) {
        Some(w) => w.within(SIMILAR).then_some(true),
        None => row(["cpu_use", "gpu_use"][part]).filter(|u| u.within(SIMILAR)).map(|_| false),
    };
    let gpu_bound = row("gpu_use").is_some_and(|u| u.was >= BOUND && u.now >= BOUND);
    let mut found = Vec::new();
    let mut add = |kind, key, at_power| found.push(Found { kind, key, at_power });
    for (kind, key) in [(Kind::Fps, FPS), (Kind::Low1, LOW1), (Kind::Low01, LOW01)] {
        // a thousandth of the frames is a figure that jumps about by itself: it only counts when the 1% low goes along
        let along = key != LOW01 || row(LOW1).and_then(Change::pct).is_some_and(|p| p <= -l.drop_pct / 2.0);
        if along && row(key).is_some_and(|r| r.fell(l.drop_pct)) {
            add(kind, key, alike(1) == Some(true));
        }
    }
    if gpu_bound && row("gpu_clock").is_some_and(|r| r.fell(l.drop_pct)) {
        add(Kind::GpuClock, "gpu_clock", alike(1) == Some(true));
    }
    if row("cpu_use").is_some_and(|r| r.within(SIMILAR)) && row("cpu_clock").is_some_and(|r| r.fell(l.drop_pct)) {
        add(Kind::CpuClock, "cpu_clock", alike(0) == Some(true));
    }
    let hottest = |keys: &[&str]| keys.iter().filter_map(|k| row(k)).filter(|r| r.rose_by(l.rise_c)).max_by(|a, b| (a.now - a.was).total_cmp(&(b.now - b.was)));
    for (part, keys) in [(1, &["gpu_hot", "gpu_temp", "gpu_mem_temp"][..]), (0, &["cpu_temp", "cpu_hot"][..])] {
        if let (Some(r), Some(at_power)) = (hottest(keys), alike(part)) {
            add(Kind::Hotter(part), r.key, at_power);
        }
    }
    // case fans go by the processor's temperature on most boards, by the card's on some: neither may be hotter
    for (key, part) in ["gpu_fan", "gpu_fan_pct"].into_iter().map(|k| (k, 1)).chain(FANS.map(|k| (k, 0))) {
        let heat = |part: usize| [["cpu_temp", "cpu_hot"], ["gpu_temp", "gpu_hot"]][part].iter().find_map(|k| row(k)).map(|t| t.now - t.was);
        let same = heat(part).is_some_and(|d| d.abs() <= SAME_C) && heat(1).is_none_or(|d| d <= SAME_C);
        // (one finding for the card's fans: its speed, or its share of full speed where that's all it gives)
        if let (Some(r), Some(at_power), true) = (row(key).filter(|r| r.rose(FAN_PCT)), alike(part), same)
            && !(key == "gpu_fan_pct" && row("gpu_fan").is_some())
        {
            add(Kind::Fan, r.key, at_power);
        }
    }
    for part in [1, 0] {
        if row(HEAT[part]).is_some_and(|r| r.rose_by(HEAT_POINTS)) {
            add(Kind::Held(part), HEAT[part], alike(part) == Some(true));
        }
    }
    let kind = recent.last().map_or("", |s| s.drive_kind.as_str());
    for i in 0..2 {
        // how much one operation moves decides how long it takes: only the same kind of work is compared
        let size = |list: &[&Session]| median(list.iter().filter(|s| s.disk_ops[i] > 0).filter_map(|s| Some([s.read_bytes, s.write_bytes][i]? as f32 / s.disk_ops[i] as f32)).collect());
        // (and the same drive: a game that was moved has another)
        if before.iter().chain(recent).all(|s| s.drive == recent[0].drive) && row(DISK[i]).is_some_and(|r| slower_drive(r, kind, i, size(before), size(recent))) {
            add(Kind::Drive(i), DISK[i], false);
        }
    }
    Report { base_n: before.len(), rows, found, gpu_bound, driver: None, factors: Vec::new(), confidence: Confidence::Medium, why: String::new() }
}

fn slower_drive(r: &Change, kind: &str, i: usize, size_was: f32, size_now: f32) -> bool {
    r.rose(DRIVE_PCT) && r.now >= slow_ms(kind)[i] * DRIVE_FLOOR && size_was > 0.0 && (1.0 / 1.5..=1.5).contains(&(size_now / size_was))
}

/// What changed along with a finding, how sure it is, and why.
fn explain(r: &mut Report, before: &[&Session], recent: &[&Session]) {
    let mut out: Vec<Factor> = Vec::new();
    let mut add = |what: String, step| out.push(Factor { what, step });
    let row = |key: &str| r.row(key);
    if let Some((from, to)) = &r.driver {
        add(format!("The graphics driver changed from {from} to {to} right before this began."), "Look for a newer graphics driver, or go back to the earlier one, and see if the figures return.");
    }
    let fell = |key: &str| row(key).and_then(Change::pct).is_some_and(|p| p < -SIMILAR);
    // (five points too: a limit just below what the card managed leaves it nearly as busy)
    let idler = |key: &str| fell(key) || row(key).is_some_and(|u| u.now <= u.was - 5.0);
    const NAMES: [&str; 2] = ["processor", "graphics card"];
    for part in [1, 0] {
        let hotter = r.has(Kind::Hotter(part));
        if hotter || r.has(Kind::Held(part)) {
            add(format!("The {} is {}.", NAMES[part], if hotter { "hotter" } else { "held back by heat more often" }), "Clean the fans, filters and heatsinks, make sure air can get in and out, and check the fan curves. A warmer room does this too.");
        }
        // (a part with less to do draws less by itself)
        if (fell(["cpu_w", "gpu_w"][part]) && !idler(["cpu_use", "gpu_use"][part])) || row(POWER[part]).is_some_and(|p| p.now - p.was >= HEAT_POINTS) {
            add(format!("The {} draws less power, or its power limit holds it back more often.", NAMES[part]), "Check the power limit, the system's power mode and, on a laptop, that its own charger is plugged in.");
        }
    }
    if let Some(fan) = row("gpu_fan").or(row("gpu_fan_pct")).filter(|f| r.has(Kind::Hotter(1)) && f.pct().is_some_and(|p| p <= -FAN_PCT)) {
        add(format!("The graphics card is hotter while its fans turn {:.0}% slower.", -fan.pct().unwrap_or(0.0)), "Look whether every fan of the graphics card turns freely, and check its fan curve.");
    }
    if r.has(Kind::Fan) {
        add("Fans turn faster to hold the same temperature.".into(), "Dust or dried-out thermal paste does this, and so does a changed fan curve: check the curve first, then clean the cooler.");
    }
    if r.has(Kind::Drive(0)) || r.has(Kind::Drive(1)) {
        add("The game's drive takes longer to answer.".into(), "See how the drive is doing under Drives and memory on this page, and whether another program or a nearly full drive keeps it busy.");
    }
    let busier = row("cpu_use").zip(row("gpu_use")).is_some_and(|(c, g)| c.pct().is_some_and(|p| p >= FAN_PCT) && g.now <= g.was - 5.0);
    if busier {
        add("The processor is busier while the graphics card has less to do.".into(), "Look for a program working in the background on the Processes page or in the system's task manager.");
    }
    let more = |key: &str| row(key).and_then(Change::pct).is_some_and(|p| p.abs() >= SIMILAR);
    if row("ram").and_then(Change::pct).is_some_and(|p| p >= FAN_PCT) {
        add("The PC uses more memory.".into(), "Close programs you don't need while you play.");
    }
    if more("vram") {
        add("The game uses a different amount of graphics memory, as it does with other settings or after an update.".into(), "Compare the game's settings with what they were. If you changed them, say so with the button below.");
    }
    // software and firmware that changed exactly between the two groups
    type Of = fn(&Hw) -> &str;
    for (what, get) in [("graphics card's firmware", (|h| &h.vbios) as Of), ("BIOS", |h| &h.bios), ("system", |h| &h.os), ("kernel", |h| &h.kernel)] {
        let (Some(was), now) = (before.last().map(|s| get(&s.hw)), get(&recent[0].hw)) else { continue };
        if !was.is_empty() && !now.is_empty() && was != now && recent.iter().all(|s| get(&s.hw) == now) && before.iter().all(|s| get(&s.hw) != now) {
            add(format!("The {what} changed from {was} to {now}."), "Read what the update changed, and look for a newer one.");
        }
    }
    // how many different things say so: several readings of one of them are one
    let groups = [&[Kind::Fps, Kind::Low1, Kind::Low01][..], &[Kind::GpuClock], &[Kind::CpuClock], &[Kind::Hotter(0), Kind::Hotter(1), Kind::Fan], &[Kind::Held(0), Kind::Held(1)], &[Kind::Drive(0), Kind::Drive(1)]];
    let agree = groups.iter().filter(|g| g.iter().any(|k| r.has(*k))).count();
    let fps = groups[0].iter().any(|k| r.has(*k));
    let still = ["gpu_clock", "gpu_w", "gpu_use"].iter().all(|k| row(k).is_none_or(|c| c.within(5.0)));
    // barely more than these sessions differ anyway, in every reading it was found in
    let close = r.found.iter().filter_map(|x| row(x.key)).all(|c| (c.now - c.was).abs() < c.noise * 1.5);
    (r.confidence, r.why) = if close {
        (Confidence::Low, "Your earlier sessions of this game differ nearly as much among themselves, so this can be chance. A few more sessions will show.".into())
    } else if fps && agree == 1 && idler("gpu_use") && !busier {
        (Confidence::Low, "The frame rate fell and the graphics card had less to do. A frame limit, V-Sync or another change of the game's settings looks the same.".into())
    } else if fps && agree == 1 && (still || more("vram")) {
        (Confidence::Low, "The frame rate fell while the hardware ran as before, as far as Cinder recorded it. A change of the game's settings, an update of the game or another part of it looks the same.".into())
    } else if r.base_n < 5 && agree == 1 {
        (Confidence::Low, format!("Only {} earlier sessions to compare with, and one kind of reading says so.", r.base_n))
    } else if r.base_n >= 5 && agree >= 2 && !out.is_empty() {
        (Confidence::High, format!("{} earlier sessions to compare with, and {agree} kinds of readings changed together.", r.base_n))
    } else {
        (Confidence::Medium, format!("{} earlier sessions to compare with, and {agree} {} so.", r.base_n, if agree == 1 { "kind of reading says" } else { "kinds of readings say" }))
    };
    r.factors = out;
}

// ---------------------------------------------------------------- the drives, by their own history

/// One drive's saved activity by day: 0 is the last 24 hours.
#[derive(Clone, Debug, Default)]
pub struct DriveDays {
    pub kind: String,
    pub days: BTreeMap<i64, Acc>,
}

/// Adds the saved lines up by drive and day. Megabytes of lines: on a worker thread.
pub fn drive_days(recs: &[Rec], now: i64) -> BTreeMap<String, DriveDays> {
    let mut out: BTreeMap<String, DriveDays> = BTreeMap::new();
    for r in recs {
        match r {
            Rec::Drive { key, kind, .. } => out.entry(key.clone()).or_default().kind.clone_from(kind),
            // (one from after now was written while the clock ran ahead)
            Rec::Io { t, key, acc, .. } if *t <= now => out.entry(key.clone()).or_default().days.entry((now - t) / 86400).or_default().add(acc),
            _ => {}
        }
    }
    out
}

pub enum DriveOutcome {
    /// Days with enough reads (or writes, whichever has more) in the last week, and before.
    NotEnough([usize; 2]),
    /// Reads and writes, where there was enough of them, and whether each is slower.
    Judged([Option<(Change, bool)>; 2]),
}

/// The last 7 days against the 8th to the 60th before, each day by its average response time.
pub fn judge_drive(d: &DriveDays) -> DriveOutcome {
    let mut most = [0; 2];
    let out = [0, 1].map(|i| {
        // oldest first
        let days = |from: i64, to: i64| -> Vec<(f32, f32)> { d.days.range(from..to).rev().filter(|(_, a)| a.ops[i].is_some_and(|n| n >= DRIVE_OPS)).filter_map(|(_, a)| Some((a.latency(i)?, (a.bytes[i] as f64 / a.ops[i]?) as f32))).collect() };
        let (now, before) = (days(0, DRIVE_NOW), days(DRIVE_NOW, DRIVE_BACK));
        most = most.max([now.len(), before.len()]);
        if now.len() < DRIVE_DAYS[0] || before.len() < DRIVE_DAYS[1] {
            return None;
        }
        let ms = |v: &[(f32, f32)]| v.iter().map(|x| x.0).collect::<Vec<_>>();
        let size = |v: &[(f32, f32)]| median(v.iter().map(|x| x.1).collect());
        let mut c = Change::of(DISK[i], &ms(&before), &ms(&now))?;
        c.points = ms(&before).into_iter().chain(ms(&now)).collect();
        let slower = slower_drive(&c, &d.kind, i, size(&before), size(&now));
        Some((c, slower))
    });
    if out.iter().all(Option::is_none) { DriveOutcome::NotEnough(most) } else { DriveOutcome::Judged(out) }
}

// ---------------------------------------------------------------- made-up sessions for tests and screenshots

/// Made-up sessions with the scatter real ones have: a seed gives the same ones every time.
#[cfg(test)]
pub mod sim {
    use super::*;
    use crate::sessions::FpsStats;

    pub struct Rng(u64);

    impl Rng {
        pub fn new(seed: u64) -> Self {
            Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
        }

        fn unit(&mut self) -> f32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
        }

        /// About normal, with this standard deviation.
        pub fn gauss(&mut self, sd: f32) -> f32 {
            ((0..12).map(|_| self.unit()).sum::<f32>() - 6.0) * sd
        }
    }

    /// What is different about a session: factors on its frame rates, graphics clock, power, fan speed and drive
    /// response time, and degrees on its temperatures.
    #[derive(Clone, Copy)]
    pub struct Shift {
        pub fps: f32,
        pub clock: f32,
        pub power: f32,
        pub fan: f32,
        pub disk: f32,
        pub temp: f32,
        pub heat: f32,
        /// The average frame rate's scatter (one standard deviation).
        pub scatter: f32,
        /// Times the usual scatter on the clocks, power, temperatures, fans and lows.
        pub rough: f32,
    }

    pub const SAME: Shift = Shift { fps: 1.0, clock: 1.0, power: 1.0, fan: 1.0, disk: 1.0, temp: 0.0, heat: 0.0, scatter: 0.03, rough: 1.0 };

    /// Session `i` of an example game, a day after the one before. The scatter (one standard deviation): 3% on the
    /// average frame rate, 5% and 8% on the lows, 1% on clocks, 3% on power, 2.5 °C on all temperatures together (the
    /// room, the scenes) and 1 °C on each, 4% on fans beyond what the temperature does, 30% on the drive.
    pub fn session(r: &mut Rng, i: usize, windows: bool, x: Shift) -> Session {
        let scene = r.gauss(x.scatter);
        let room = r.gauss(2.5 * x.rough) + x.temp;
        let fps = 120.0 * x.fps * (1.0 + scene);
        let fps = FpsStats { frames: 400_000, avg: fps, low1: Some(fps * 0.7 * (1.0 + r.gauss(0.04 * x.rough))), low01: Some(fps * 0.5 * (1.0 + r.gauss(0.074 * x.rough))), p50_ms: 1000.0 / fps, ..Default::default() };
        let start = 1_700_000_000 + i as u64 * 86400;
        let mut s = Session { id: start, game: "example-racing-4".into(), name: "Example Racing 4".into(), start, end: start + 1800 + (r.unit() * 5000.0) as u64, display: "3840×2160 @ 144 Hz".into(), tune_ids: [1, 2], drive: "Example SSD 2TB".into(), drive_kind: "NVMe SSD".into(), loaded_s: [1500.0; 2], fps: windows.then_some(fps), ..Default::default() };
        s.hw = Hw { cpu: "Example CPU".into(), gpu: "Example GPU".into(), driver: "example 1.0".into(), kernel: "6.17-example".into(), ..Default::default() };
        let mut put = |key: &str, v: f32| _ = s.loaded.insert(key.into(), v.max(0.0));
        if windows {
            put(FPS, fps.avg * (1.0 + r.gauss(0.005)));
        }
        for (key, v, sd) in [("gpu_clock", 2500.0 * x.clock, 0.01), ("cpu_clock", 4650.0, 0.012), ("gpu_w", 300.0 * x.power, 0.03), ("cpu_w", 90.0, 0.06), ("cpu_use", 38.0, 0.08), ("vram", 11.0, 0.03), ("ram", 15.0, 0.08), ("gpu_fan", 1600.0 * x.fan * (1.0 + (room - x.temp) * 0.02), 0.04), ("fan1", 900.0 * (1.0 + room * 0.02), 0.04)] {
            put(key, v * (1.0 + r.gauss(sd * x.rough)));
        }
        for (key, c) in [("gpu_temp", 68.0), ("gpu_hot", 84.0), ("cpu_temp", 70.0)] {
            let own = if key == "cpu_temp" { room - x.temp } else { room };
            put(key, c + own + r.gauss(x.rough));
        }
        put("gpu_use", (97.0 + r.gauss(1.0)).min(100.0));
        put(HEAT[1], x.heat + r.gauss(1.5).abs());
        put(HEAT[0], r.gauss(1.0).abs());
        s.disk_ops = [200_000, 20_000];
        s.read_bytes = Some((200_000.0 * 60_000.0 * (1.0 + r.gauss(0.12)).max(0.3)) as u64);
        s.write_bytes = Some(2_000_000_000);
        s.disk_ms = [Some(0.4 * x.disk * r.gauss(0.3).exp()), Some(1.5 * r.gauss(0.3).exp())];
        s
    }

    /// `n` sessions, the ones from `at` on shifted.
    pub fn history(seed: u64, n: usize, windows: bool, at: usize, x: Shift) -> Vec<Session> {
        let mut r = Rng::new(seed);
        (0..n).map(|i| session(&mut r, i, windows, if i >= at { x } else { SAME })).collect()
    }
}

#[cfg(test)]
pub mod tests {
    use super::sim::{SAME, Shift, history};
    use super::*;

    const USUAL: Limits = Limits { drop_pct: 10.0, rise_c: 8.0 };

    fn one(list: &[Session]) -> Game {
        let mut g = games(list, USUAL);
        assert_eq!(g.len(), 1);
        g.remove(0)
    }

    fn report(list: &[Session]) -> Report {
        match one(list).outcome {
            Outcome::Judged(r) => *r,
            Outcome::NotEnough(few) => panic!("{few:?}"),
        }
    }

    fn few(list: &[Session]) -> Few {
        match one(list).outcome {
            Outcome::NotEnough(few) => few,
            Outcome::Judged(r) => panic!("judged: {:?}", r.found),
        }
    }

    /// A change from three steady sessions to three others.
    pub fn change(was: f32, now: f32) -> Change {
        Change::of(FPS, &[was; 3], &[now; 3]).unwrap()
    }

    #[test]
    fn a_change_needs_all_three_and_more_than_the_scatter() {
        let of = |before: &[f32], now: &[f32]| Change::of(FPS, before, now);
        assert!(change(100.0, 89.0).fell(10.0) && !change(100.0, 91.0).fell(10.0) && !change(100.0, 121.0).fell(10.0) && change(100.0, 121.0).rose(20.0));
        // one session that doesn't agree, whichever it is
        for one in 0..3 {
            let mut now = [80.0; 3];
            now[one] = 97.0;
            assert!(!of(&[100.0; 5], &now).unwrap().fell(10.0));
        }
        // earlier sessions that differ by more than the change
        assert!(!of(&[70.0, 130.0, 100.0, 75.0, 125.0, 100.0], &[85.0; 3]).unwrap().fell(10.0));
        // too few on either side, or a reading missing now
        assert!(of(&[100.0, 100.0, f32::NAN], &[80.0; 3]).is_none() && of(&[100.0; 5], &[80.0; 2]).is_none() && of(&[100.0; 5], &[80.0, f32::NAN, 80.0]).is_none() && of(&[], &[]).is_none());
        // from nothing there is no percentage
        assert!(change(0.0, 5.0).pct().is_none() && !change(0.0, 5.0).rose(20.0) && !change(0.0, 0.0).fell(10.0));
        assert_eq!((Limits::new(0, 900), Limits::new(10, 8)), (Limits { drop_pct: 5.0, rise_c: 20.0 }, USUAL));
    }

    #[test]
    fn only_comparable_sessions_are_compared() {
        let list = |edit: &dyn Fn(usize, &mut Session)| {
            let mut list = history(7, 12, true, usize::MAX, SAME);
            list.iter_mut().enumerate().for_each(|(i, s)| edit(i, s));
            list
        };
        assert_eq!(report(&list(&|_, _| ())).base_n, 9);
        // each of these makes the last five another kind of session than the seven before
        let others: [&dyn Fn(&mut Session); 7] = [&|s| s.hw.gpu = "Example GPU 2".into(), &|s| s.hw.cpu = "Example CPU 2".into(), &|s| s.display = "1920×1080 @ 60 Hz".into(), &|s| s.tune_ids = [1, 9], &|s| s.tune_ids = [9, 2], &|s| s.battery = Some(0.9), &|s| (s.tune_ids, s.labels) = ([0; 2], ["Eco".into(), "Quiet".into()])];
        for other in others {
            assert_eq!(few(&list(&|i, s| if i >= 7 { other(s) })), Few { have: 5, other: 7, ..Default::default() });
        }
        // plugged in for most of it is plugged in
        assert!(matches!(one(&list(&|i, s| s.battery = Some(if i % 2 == 0 { 0.0 } else { 0.3 }))).outcome, Outcome::Judged(_)));
        assert_eq!(few(&list(&|i, s| if i < 7 { s.end = s.start + 599 })), Few { have: 5, short: 7, ..Default::default() });
        assert_eq!(few(&list(&|i, s| s.retuned = i < 7)), Few { have: 5, other: 7, ..Default::default() });
        // an older Cinder's sessions on Linux have neither frame rates nor readings under load
        assert_eq!(few(&list(&|i, s| if i < 7 { (s.fps, s.loaded_s, s.loaded) = (None, [0.0; 2], BTreeMap::new()) })), Few { have: 5, bare: 7, ..Default::default() });
        // on Windows they have the frame rate over the whole session: then that is held against the same
        let mixed = report(&list(&|i, s| {
            if i < 9 {
                (s.loaded_s, s.loaded) = ([0.0; 2], BTreeMap::new());
            }
            s.loaded.insert(FPS.into(), 400.0);
        }));
        assert!(mixed.found.is_empty() && mixed.row(FPS).is_some_and(|r| r.now < 200.0) && mixed.row("gpu_clock").is_none());
        // the user's word
        let marked = list(&|i, s| s.new_settings_after = i == 6);
        assert_eq!((few(&marked), one(&marked).marked), (Few { have: 5, ..Default::default() }, Some(marked[6].id)));
        assert!(matches!(one(&list(&|i, s| s.new_settings_after = i == 11)).outcome, Outcome::NotEnough(x) if x == Few::default()));
        // nothing at all, and games kept apart
        assert!(games(&[], USUAL).is_empty());
        assert_eq!(games(&list(&|i, s| s.game = format!("example-{}", i % 2)), USUAL).len(), 2);
    }

    #[test]
    fn a_finding_names_what_changed_with_it() {
        // the driver update and the drop come together, five sessions ago: named, and each side of it is compared
        let mut list = history(3, 15, true, 10, Shift { fps: 0.75, ..SAME });
        list[10..].iter_mut().for_each(|s| s.hw.driver = "example 2.0".into());
        let r = report(&list);
        assert_eq!((r.driver.clone(), r.base_n), (Some(("example 1.0".into(), "example 2.0".into())), 10));
        assert!(r.slower() && r.factors[0].what.contains("example 2.0") && one(&list).mark == Some(list[9].id));
        // the frame rate fell and the hardware ran as before: the game's settings may be all there is to it
        assert_eq!(r.confidence, Confidence::Low);
        // an update well before the drop isn't named
        let mut list = history(3, 15, true, 12, Shift { fps: 0.75, ..SAME });
        list[6..].iter_mut().for_each(|s| s.hw.driver = "example 2.0".into());
        let r = report(&list);
        assert!(r.slower() && r.driver.is_none() && !r.factors.iter().any(|f| f.what.contains("driver")));
        // nor is one that came when the game was already slower
        for (from, named) in [(8, false), (9, false), (10, true)] {
            let mut list = history(3, 13, true, from, Shift { fps: 0.75, ..SAME });
            list[10..].iter_mut().for_each(|s| s.hw.driver = "example 2.0".into());
            let r = report(&list);
            assert!(r.slower() && r.driver.is_some() == named && r.factors.iter().any(|f| f.what.contains("driver")) == named, "slower from {from}: {:?}", r.driver);
        }
        // hotter, held back by heat, lower clocks and fewer frames: many readings agree
        let list = history(4, 13, true, 10, Shift { fps: 0.8, clock: 0.82, temp: 15.0, heat: 40.0, ..SAME });
        let r = report(&list);
        assert!(r.confidence == Confidence::High && r.has(Kind::Hotter(1)) && r.has(Kind::Held(1)) && r.gpu_bound && r.factors.iter().any(|f| f.what.contains("hotter")), "{:?}", r.found);
        // hotter because it draws more is no finding; a lower clock at the same frame rate is one, but not a slower game
        assert!(!report(&history(5, 13, true, 10, Shift { temp: 15.0, power: 1.3, ..SAME })).has(Kind::Hotter(1)));
        let r = report(&history(5, 13, true, 10, Shift { clock: 0.8, ..SAME }));
        assert!(r.has(Kind::GpuClock) && !r.slower());
        // a case fan that turns faster because the card is hotter, not for the same temperature
        for (temp, found) in [(15.0, false), (0.0, true)] {
            let mut list = history(5, 13, true, 99, SAME);
            for (i, s) in list.iter_mut().enumerate() {
                let new = i >= 10;
                s.loaded.extend([("fan1", if new { 1400.0 } else { 900.0 }), ("cpu_temp", 70.0), ("gpu_temp", if new { 68.0 + temp } else { 68.0 }), ("cpu_w", 90.0)].map(|(k, v)| (k.to_string(), v)));
            }
            assert_eq!(report(&list).has(Kind::Fan), found);
        }
        // a card with little to do clocks down: that says nothing
        let mut list = history(5, 13, false, 10, Shift { clock: 0.8, ..SAME });
        list.iter_mut().for_each(|s| _ = s.loaded.insert("gpu_use".into(), 78.0));
        assert!(report(&list).found.is_empty());
        // the kernel changed between the two
        let mut list = history(3, 13, false, 10, Shift { clock: 0.8, ..SAME });
        list[10..].iter_mut().for_each(|s| s.hw.kernel = "6.18-example".into());
        assert!(report(&list).factors.iter().any(|f| f.what == "The kernel changed from 6.17-example to 6.18-example."));
        // the game was moved to another, slower drive: not a drive that got slower
        let mut list = history(3, 13, false, 10, Shift { disk: 20.0, ..SAME });
        assert!(report(&list).has(Kind::Drive(0)));
        list[10..].iter_mut().for_each(|s| s.drive = "Example HDD 4TB".into());
        assert!(report(&list).found.is_empty());
    }

    /// Simulated: V-Sync or a frame limit switched on for the last three sessions. The card has less to do and draws less.
    #[test]
    fn a_frame_limit_is_not_taken_for_a_power_limit() {
        let limited = |gpu_use: f32, cpu_use: f32| {
            let mut list = history(3, 13, true, 10, Shift { fps: 0.72, power: 0.75, ..SAME });
            list.iter_mut().for_each(|s| _ = s.loaded.insert("cpu_use".into(), 38.0));
            list[10..].iter_mut().for_each(|s| s.loaded.extend([("gpu_use".to_string(), gpu_use), ("cpu_use".to_string(), cpu_use)]));
            report(&list)
        };
        let power = |r: &Report| r.factors.iter().any(|f| f.what.contains("draws less power"));
        for gpu_use in [77.0, 88.0] {
            let r = limited(gpu_use, 38.0);
            assert!(r.slower() && r.confidence == Confidence::Low && r.why.contains("frame limit") && !power(&r), "{gpu_use}: {:?} {} {:?}", r.confidence, r.why, r.factors);
        }
        // as busy as before on less power: the power limit is worth a look
        let r = limited(97.0, 38.0);
        assert!(r.confidence == Confidence::Medium && power(&r), "{:?} {} {:?}", r.confidence, r.why, r.factors);
        // something else keeps the processor busy: that is no frame limit
        let r = limited(77.0, 60.0);
        assert!(r.confidence == Confidence::Medium && !power(&r) && r.factors.iter().any(|f| f.what.contains("processor is busier")), "{:?} {} {:?}", r.confidence, r.why, r.factors);
    }

    #[test]
    fn junk_and_long_lists_are_survived() {
        let mut list = history(9, 500, true, usize::MAX, SAME);
        for (i, s) in list.iter_mut().enumerate() {
            match i % 5 {
                0 => s.loaded.values_mut().for_each(|v| *v = 0.0),
                1 => s.loaded.values_mut().for_each(|v| *v = f32::MAX),
                2 => (s.disk_ops, s.read_bytes) = ([u64::MAX; 2], None),
                3 => s.end = s.start,
                _ => s.fps = Some(Default::default()),
            }
        }
        let r = one(&list);
        let Outcome::Judged(r) = r.outcome else { panic!() };
        assert!(r.rows.iter().all(|r| r.points.len() == GRAPH));
    }

    /// Simulated: 60 days of a drive's activity.
    #[test]
    fn a_slower_drive_is_found_by_its_own_history() {
        const NOW: i64 = 1_800_000_000;
        let days = |seed: u64, ms: &dyn Fn(i64) -> f64, ops: f64, size: &dyn Fn(i64) -> f64, kind: &str| {
            let mut r = sim::Rng::new(seed);
            let mut recs = vec![Rec::Drive { t: NOW - 60 * 86400, key: "a".into(), model: "Example SSD".into(), size_gb: 1000.0, kind: kind.into() }];
            for d in 0..60 {
                let ms = ms(d) * r.gauss(0.25).exp() as f64;
                // two lines a day
                for half in [100, 40_000] {
                    recs.push(Rec::Io { t: NOW - d * 86400 - half, span: 60, key: "a".into(), acc: Acc { bytes: [(ops * size(d)) as u64, 0], ops: [Some(ops), None], lat_ms: [Some(ops * ms), None], ..Default::default() } });
                }
            }
            judge_drive(&drive_days(&recs, NOW)["a"])
        };
        let slower = |o: DriveOutcome| match o {
            DriveOutcome::Judged([Some((_, slow)), None]) => slow,
            _ => panic!("not judged"),
        };
        let (same, after) = (|_| 60_000.0, |d: i64| if d < 7 { 3.0 } else { 0.4 });
        let wrong = (0..3000).filter(|seed| slower(days(*seed, &|_| 1.0, 5000.0, &same, "NVMe SSD"))).count();
        println!("drives: {wrong} of 3000 unchanged histories");
        assert!(wrong <= 6);
        assert!((0..200).all(|seed| slower(days(seed, &after, 5000.0, &same, "NVMe SSD"))));
        // three times nothing is nothing, bigger operations take longer, and a hard drive's 3 ms are quick
        assert!(!slower(days(1, &|d| if d < 7 { 0.3 } else { 0.1 }, 5000.0, &same, "NVMe SSD")));
        assert!(!slower(days(1, &after, 5000.0, &|d| if d < 7 { 900_000.0 } else { 60_000.0 }, "NVMe SSD")));
        assert!(!slower(days(1, &after, 5000.0, &same, "Hard drive")));
        // too few operations, and nothing from a clock that ran ahead
        assert!(matches!(days(1, &after, 100.0, &same, "NVMe SSD"), DriveOutcome::NotEnough([0, 0])));
        assert!(drive_days(&[Rec::Io { t: NOW + 5000, span: 60, key: "a".into(), acc: Acc::default() }], NOW).is_empty());
    }

    /// Simulated histories in which nothing changes, looked at after every session as a user would: the share of looks,
    /// and of whole histories of 30 sessions, that say something changed.
    #[test]
    fn unchanged_histories_are_steady() {
        const SEEDS: u64 = 3000;
        // (and with three times the scatter: a game played in very different places every time)
        for (windows, x) in [true, false].into_iter().flat_map(|w| [(w, SAME), (w, Shift { scatter: 0.09, rough: 3.0, ..SAME })]) {
            let (mut looks, mut wrong, mut unsure, mut histories, mut kinds) = (0, 0, 0, 0, BTreeMap::new());
            let seeds = if x.rough > 1.0 { SEEDS / 5 } else { SEEDS };
            for seed in 0..seeds {
                let list = history(seed, 30, windows, 0, x);
                let mut any = false;
                for n in NEED..=list.len() {
                    let r = report(&list[..n]);
                    looks += 1;
                    wrong += !r.found.is_empty() as u32;
                    unsure += (!r.found.is_empty() && r.confidence == Confidence::Low) as u32;
                    any |= !r.found.is_empty();
                    r.found.iter().for_each(|f| *kinds.entry(f.key).or_insert(0) += 1);
                }
                histories += any as u32;
            }
            println!("windows {windows}, scatter x{}: {wrong} of {looks} looks ({:.3}%; {unsure} of them with low confidence), {histories} of {seeds} histories of 30 sessions ({:.2}%): {kinds:?}", x.rough, wrong as f32 * 100.0 / looks as f32, histories as f32 * 100.0 / seeds as f32);
            let most = if x.rough > 1.0 { (0.03, 0.45) } else { (0.001, 0.015) };
            assert!((wrong as f32) < looks as f32 * most.0 && (histories as f32) < seeds as f32 * most.1);
            assert!(unsure * 2 >= wrong, "most of them say themselves that it can be chance");
        }
    }

    /// Simulated: from the 13th session on something is worse. How often it has been said once 3, and 8, such sessions were played.
    #[test]
    fn a_drop_is_found() {
        const SEEDS: u64 = 1000;
        let gone = |x: Shift, windows: bool, kind: fn(&Report) -> bool| {
            let mut found = [0; 8];
            for seed in 0..SEEDS {
                let list = history(seed, 20, windows, 12, x);
                if let Some(at) = (0..8).find(|n| kind(&report(&list[..13 + n]))) {
                    found[at..].iter_mut().for_each(|f| *f += 1);
                }
            }
            println!("after 1 to 8 worse sessions, % found: {:?}", found.map(|f| f as f32 * 100.0 / SEEDS as f32));
            (found[2] as f32 / SEEDS as f32, found[7] as f32 / SEEDS as f32)
        };
        // a 12% drop is close to the 10% each session has to be past: how surely it is found hangs on how much the game's
        // sessions differ anyway
        let twelve = |scatter| gone(Shift { fps: 0.88, scatter, ..SAME }, true, |r| r.slower());
        let (tight, usual) = (twelve(0.01), twelve(0.03));
        assert!(tight.0 > 0.8 && tight.1 > 0.9 && usual.0 > 0.5 && usual.1 > 0.7);
        // a clock differs by 1% between sessions
        let clock = gone(Shift { clock: 0.88, ..SAME }, false, |r| r.slower() && r.has(Kind::GpuClock));
        let fifth = gone(Shift { fps: 0.8, ..SAME }, true, |r| r.has(Kind::Fps));
        let hot = gone(Shift { temp: 14.0, ..SAME }, false, |r| r.has(Kind::Hotter(1)) && !r.slower());
        let fan = gone(Shift { fan: 1.4, ..SAME }, false, |r| r.has(Kind::Fan));
        let disk = gone(Shift { disk: 8.0, ..SAME }, false, |r| r.has(Kind::Drive(0)));
        let heat = gone(Shift { heat: 25.0, ..SAME }, false, |r| r.has(Kind::Held(1)));
        assert!([clock, fifth, hot, fan, disk, heat].iter().all(|f| f.0 > 0.75 && f.1 > 0.95), "{:?}", [clock, fifth, hot, fan, disk, heat]);
    }
}
