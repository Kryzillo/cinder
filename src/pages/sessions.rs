//! The Games page's Sessions tab (every recorded session, the game running now) and one game's history (its sessions,
//! one session's figures and graphs, and two sessions side by side), from `Shared::sessions`. They say that sessions
//! are recorded only while Cinder runs, and "FPS not recorded" where it wasn't: never 0. A reading the PC didn't
//! report during a session says "Not reported".

use crate::app::{App, Page};
use crate::history::MONTHS;
use crate::sampler::{Shared, m, why};
use crate::sessions::{CORE, Detail, FPS, FpsStats, FpsWhy, Held, Seen, Session};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align, Align2, Color32, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// A session's graphs as the window holds them: `None` while its file is being read.
type Graphs = Option<Result<Arc<Detail>, String>>;

/// The tab's and the game view's own state.
#[derive(Default)]
pub struct SessionsUi {
    /// The Sessions tab's order (newest, longest, game, average FPS) and filters.
    sort: usize,
    range: usize,
    of_game: Option<String>,
    with_fps: bool,
    cut_short: bool,
    /// The session that's open in a list, and the one it is compared with.
    open: Option<u64>,
    compare: Option<u64>,
    /// The session whose row to bring into view: opening one closes another, which moves the rows.
    reveal: Option<u64>,
    /// The comparison offers every game's sessions, not only this game's.
    any_game: bool,
    /// What a dialog is asking about.
    asking: Option<Ask>,
    /// Sessions' graphs by session id, read from their files by a worker thread.
    details: Arc<Mutex<BTreeMap<u64, Graphs>>>,
    /// The list of running programs is open, and what its search box holds.
    adding: bool,
    find: String,
    /// What adding a program to the library came to, from its thread.
    added: Arc<Mutex<Option<Result<String, String>>>>,
    /// Windows was asked once whether it lets Cinder count frames.
    #[cfg(windows)]
    probed: bool,
}

impl SessionsUi {
    /// Folds up the session that's open.
    pub fn close(&mut self) {
        (self.open, self.compare, self.reveal) = (None, None, None);
    }

    /// Back in the Sessions tab from a game's page: the session that's open is in view there too. One that is still being
    /// recorded isn't in that list.
    pub fn back(&mut self, data: &Shared) {
        match self.open.filter(|id| data.sessions.list.iter().any(|s| s.id == *id)) {
            Some(id) => self.reveal = Some(id),
            None => self.close(),
        }
    }

    /// Drops a question that is open.
    pub fn unask(&mut self) {
        self.asking = None;
    }
}

#[derive(Clone, PartialEq)]
enum Ask {
    /// One session, by id.
    One(u64),
    /// A game's sessions: its library id and name.
    Game(String, String),
    All,
}

/// What the pages are drawn with besides the sessions themselves, so every state can be drawn on any PC.
struct Env {
    /// Settings → Game sessions is on.
    record: bool,
    /// Whether frames can be counted now, and whether the "Allow FPS" step was done in this run.
    fps: FpsWhy,
    fps_allowed: bool,
    fahrenheit: bool,
    /// The sessions were recorded by Windows: what holds its processor back is known from thermal zones only.
    windows: bool,
    /// The running programs no library game claims, while their list is open.
    seen: Vec<Seen>,
    now: u64,
    today: [u32; 6],
}

/// What a click asks the app to do.
enum Act {
    /// Open this game's history.
    Game(String),
    /// Start this game.
    Play(String),
    /// Open this event on the Thermal history page.
    Event((u64, u8, bool)),
    AllowFps,
    /// Add this running program to the library.
    Add(Seen),
    Toast(String),
}

const RANGES: [(&str, u64); 4] = [("All", u64::MAX), ("30 days", 30 * 86400), ("7 days", 7 * 86400), ("24 hours", 86400)];
const RECORD_OFF: &str = "Game sessions aren't being recorded. Turn on Game sessions in Settings, under History and recording, to keep when each game runs and how the PC does while it runs.";
const ONLY_WHILE_RUNNING: &str = "Sessions are recorded only while Cinder is running: a game played with Cinder closed leaves no session. A game still running when Cinder is closed is kept up to that moment and marked cut short. If Cinder crashes or is ended by the system, the last minute at most is lost.";
const LINUX_FPS: &str = "Sessions are being recorded without frame rates. Cinder can keep them for games started by Steam (not its Flatpak or Snap): the overlay Steam puts in its games then notes each frame's time, and Cinder reads those notes. Nothing more is put inside a game, so games from other launchers aren't counted. This adds one small settings file, which switching off Settings → Frame rates in game sessions takes back.";

/// "42 s", "6 min", "1 h 29 min".
fn span(secs: u64) -> String {
    match (secs / 3600, secs % 3600 / 60, secs % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, _) => format!("{m} min"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// "Today 21:04", "Yesterday 21:04", "Dec 12 21:04", with the year when it isn't this one; "—" for a date a
/// hand-edited file made up.
fn date(at: [u32; 6], today: [u32; 6]) -> String {
    if !(1..=12).contains(&at[1]) || !(1..=31).contains(&at[2]) {
        return "—".into();
    }
    let day = |d: [u32; 6]| crate::history::day_number(d[0], d[1], d[2]);
    let name = match day(today) - day(at) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if at[0] == today[0] => format!("{} {}", MONTHS[at[1] as usize - 1], at[2]),
        _ => format!("{} {}, {}", MONTHS[at[1] as usize - 1], at[2], at[0]),
    };
    format!("{name} {:02}:{:02}", at[3].min(23), at[4].min(59))
}

/// "18.4 GB", "640 MB".
fn bytes(n: u64) -> String {
    let gb = n as f32 / 1e9;
    if gb >= 1.0 { format!("{} GB", num(gb, 1)) } else { format!("{} MB", num(gb * 1000.0, 0)) }
}

#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Pct,
    Temp,
    Watt,
    Mhz,
    Gb,
    Rpm,
    Fps,
    Ms,
    Secs,
}

fn shown(v: f32, unit: Unit, f: bool) -> String {
    match unit {
        Unit::Pct => format!("{}%", num(v, 0)),
        Unit::Temp => temp(v, f),
        Unit::Watt => format!("{} W", num(v, 0)),
        Unit::Mhz => clock_text(v),
        Unit::Gb => format!("{} GB", num(v, 1)),
        Unit::Rpm => format!("{} RPM", num(v, 0)),
        Unit::Fps => format!("{} FPS", num(v, if v < 100.0 { 1 } else { 0 })),
        Unit::Ms => format!("{} ms", num(v, 1)),
        Unit::Secs => span(v.max(0.0) as u64),
    }
}

/// The difference between two sessions' values in the unit's words: "+4 °C", "−0.12 GHz", "no difference".
fn delta(a: f32, b: f32, unit: Unit, f: bool) -> String {
    let d = b - a;
    let text = match unit {
        // a difference between temperatures has no 32° in it
        Unit::Temp => format!("{} {}", num(d.abs() * if f { 1.8 } else { 1.0 }, 0), temp_unit(f)),
        other => shown(d.abs(), other, f),
    };
    // what rounds to nothing isn't a difference worth a sign
    if text.chars().all(|c| !c.is_ascii_digit() || c == '0') { "No difference".into() } else { format!("{}{text}", if d > 0.0 { "+" } else { "−" }) }
}

/// One line of a session's summary: what it is, its value when there is one, and what to say when there isn't.
struct Line {
    label: &'static str,
    value: Option<f32>,
    unit: Unit,
    missing: &'static str,
}

/// The readings in a summary: label, the reading's name in the session, whether the peak (else the average) is shown.
const READINGS: [(&str, &str, bool, Unit); 18] = [
    ("Graphics card usage, average", "gpu_use", false, Unit::Pct),
    ("Graphics card temperature, peak", "gpu_temp", true, Unit::Temp),
    ("Graphics card hotspot, peak", "gpu_hot", true, Unit::Temp),
    ("Graphics memory temperature, peak", "gpu_mem_temp", true, Unit::Temp),
    ("Graphics card power, average", "gpu_w", false, Unit::Watt),
    ("Graphics card power, peak", "gpu_w", true, Unit::Watt),
    ("Graphics card clock, average", "gpu_clock", false, Unit::Mhz),
    ("Graphics memory clock, average", "gpu_mem_clock", false, Unit::Mhz),
    ("Graphics card fan, peak", "gpu_fan", true, Unit::Rpm),
    ("Graphics memory used, peak", "vram", true, Unit::Gb),
    ("Processor usage, average", "cpu_use", false, Unit::Pct),
    ("Busiest core's usage, average", CORE, false, Unit::Pct),
    ("Processor temperature, peak", "cpu_temp", true, Unit::Temp),
    // (AMD has a sensor for each core complex die, not each core; a session doesn't say which processor it was)
    ("Processor's hottest core or die, peak", "cpu_hot", true, Unit::Temp),
    ("Processor clock, average", "cpu_clock", false, Unit::Mhz),
    ("Processor power, average", "cpu_w", false, Unit::Watt),
    ("Processor power, peak", "cpu_w", true, Unit::Watt),
    ("Memory used, peak", "ram", true, Unit::Gb),
];

/// A session's frame-rate figures. Without frames every line says "Not recorded"; a low that needs more frames than
/// there were says so.
fn fps_lines(fps: Option<FpsStats>) -> Vec<Line> {
    let line = |label, value: Option<f32>, unit| Line { label, value, unit, missing: if fps.is_some() { "Too few frames" } else { "Not recorded" } };
    vec![
        line("Average FPS", fps.map(|f| f.avg), Unit::Fps),
        line("1% low", fps.and_then(|f| f.low1), Unit::Fps),
        line("0.1% low", fps.and_then(|f| f.low01), Unit::Fps),
        line("Frame time, median", fps.map(|f| f.p50_ms), Unit::Ms),
        line("Frame time, 95th percentile", fps.map(|f| f.p95_ms), Unit::Ms),
        line("Frame time, 99th percentile", fps.map(|f| f.p99_ms), Unit::Ms),
        line("Frame time, 99.9th percentile", fps.map(|f| f.p999_ms), Unit::Ms),
    ]
}

/// A session's readings: averages and peaks.
fn reading_lines(s: &Session) -> Vec<Line> {
    let line = |(label, key, peak, unit): &(&'static str, &str, bool, Unit)| {
        // a card that gives its fan's speed only as a share of full speed (NVIDIA): that share is the reading
        let (key, unit) = if *key == "gpu_fan" && s.stat(key).is_none() && s.stat("gpu_fan_pct").is_some() { ("gpu_fan_pct", Unit::Pct) } else { (*key, *unit) };
        Line { label, value: s.stat(key).map(|st| if *peak { st.max } else { st.avg }), unit, missing: "Not reported" }
    };
    READINGS.iter().map(line).collect()
}

const CANT_TELL: &str = "Can't be told on this PC";

/// What the processor's time held back is called, and what is said when there is none on record. Windows passes on
/// only that a thermal zone of the PC (its firmware's heat control) limits, which may not be the processor's own
/// doing, and a zone that limits nothing reports nothing: there the time is the zone's, as the stress test and the
/// thermal history call it, and without any it is "not reported", which is not "none".
fn cpu_held(windows: bool) -> (&'static str, &'static str) {
    if windows { ("Limited by a thermal zone of this PC", "Not reported") } else { ("Processor held back", CANT_TELL) }
}

/// Whether a session's processor time is a thermal zone's word: one recorded by Windows, unless the hardware service
/// read the processor's own reasons then. Those can tell a power limit, which no zone can.
fn zone_only(windows: bool, held: &Held) -> bool {
    windows && held.can & why::POWER == 0
}

/// How long each part was held back, for two sessions side by side (one session alone says it in sentences).
fn held_lines(s: &Session, windows: bool) -> Vec<Line> {
    [(cpu_held(zone_only(windows, &s.held[0])), &s.held[0]), (("Graphics card held back", CANT_TELL), &s.held[1])].map(|((label, missing), held)| Line { label, value: held.secs.filter(|_| held.can != 0), unit: Unit::Secs, missing }).into()
}

/// How long a part was held back, as a session says it. `None` is `missing` ("can't be told"), which is not "none";
/// and "none" names the reasons this PC could report, because the others weren't ruled out.
fn held_text(h: &Held, secs: u64, missing: &str) -> String {
    match h.secs.filter(|_| h.can != 0) {
        None => missing.into(),
        Some(s) if s <= 0.0 && h.why == 0 => format!("None of: {} (the reasons this PC reports)", why::text(h.can).to_lowercase()),
        Some(s) => {
            // (another graphics card was shown for part of the session, or the PC slept)
            let partly = h.of > 0.0 && h.of < secs as f32 * 0.95;
            let (whole, what) = if partly { (h.of, "time with readings") } else { (secs as f32, "session") };
            let share = if secs > 0 { format!(" ({}% of the {what})", num((s / whole * 100.0).clamp(0.0, 100.0), 0)) } else { String::new() };
            let by = why::text(h.why).to_lowercase();
            format!("About {}{share}{}", span(s as u64), if by.is_empty() { String::new() } else { format!(": {by}") })
        }
    }
}

/// Why a session has no frame rates.
pub fn fps_missing(why: FpsWhy) -> String {
    let because = match why {
        FpsWhy::Linux => "frame rates weren't set up yet.".into(),
        FpsWhy::Off => "Settings → Frame rates in game sessions was off.".into(),
        FpsWhy::Waiting => "the frame counter hadn't started.".into(),
        FpsWhy::Denied => "Windows hadn't been told to let Cinder count frames.".into(),
        FpsWhy::Failed(code) => format!("Windows refused to count frames (code {code})."),
        FpsWhy::Ran => "the frame counter ran, but saw no frames from this game.".into(),
        FpsWhy::Unknown => return "FPS not recorded.".into(),
    };
    format!("FPS not recorded: {because}")
}

/// The same for this session: on Linux only Steam's games are counted.
fn no_fps(a: &Session, env: &Env) -> String {
    if matches!(a.fps_why, FpsWhy::Ran | FpsWhy::Waiting | FpsWhy::Linux) && !env.windows && a.game.split_once(':').is_some_and(|(launcher, _)| launcher != "steam") {
        return "FPS not recorded: on Linux only games started by Steam are counted.".into();
    }
    fps_missing(a.fps_why)
}

/// Whether two sessions ran on the same processor settings (`part` 0) or graphics settings (1), whatever their names;
/// `None` when that can't be told: one is of an older Cinder, which filed only the name.
pub fn same_tune(a: &Session, b: &Session, part: usize) -> Option<bool> {
    let known = a.tune_ids[part] != 0 && b.tune_ids[part] != 0;
    // (stock is the one name that always stood for the same settings)
    if known { Some(a.tune_ids[part] == b.tune_ids[part]) } else { (a.labels[part] == "Stock" && b.labels[part] == "Stock").then_some(true) }
}

/// What differs between the PCs two sessions ran on: "Graphics driver: amdgpu 6.17 → amdgpu 6.18". Only what both
/// sessions know.
fn changes(a: &Session, b: &Session) -> Vec<String> {
    let line = |what: &str, a: &str, b: &str| (a != b && !a.is_empty() && !b.is_empty()).then(|| format!("{what}: {a} → {b}"));
    let tune = |what: &str, part: usize| match same_tune(a, b, part) {
        // the same settings, saved under a name in between
        Some(true) => None,
        Some(false) if a.labels[part] == b.labels[part] => Some(format!("{what}: {} in both, with different settings", a.labels[part])),
        _ => line(what, &a.labels[part], &b.labels[part]),
    };
    let lines = [
        line("Graphics driver", &a.hw.driver, &b.hw.driver),
        line("System", &a.hw.os, &b.hw.os),
        line("Kernel", &a.hw.kernel, &b.hw.kernel),
        tune("Processor profile", 0),
        tune("Graphics tune", 1),
        line("Processor", &a.hw.cpu, &b.hw.cpu),
        line("Graphics card", &a.hw.gpu, &b.hw.gpu),
        line("Graphics card firmware", &a.hw.vbios, &b.hw.vbios),
        line("Motherboard", &a.hw.board, &b.hw.board),
        line("BIOS", &a.hw.bios, &b.hw.bios),
        line("Display", &a.display, &b.display),
    ];
    lines.into_iter().flatten().collect()
}

/// What the comparison says when `changes` has nothing. That the tune was the same is only said when it was.
fn unchanged(a: &Session, b: &Session) -> &'static str {
    if a.retuned || b.retuned {
        "Same hardware, driver and system in both sessions, as far as they were recorded."
    } else if (0..2).all(|part| same_tune(a, b, part) == Some(true)) {
        "Same hardware, driver, system and tune in both sessions, as far as they were recorded."
    } else {
        "Same hardware, driver and system in both sessions, as far as they were recorded. Whether the tune was the same can't be told: its settings weren't recorded for both."
    }
}

/// The finished sessions the Sessions tab lists, filtered and in order.
fn listed<'a>(list: &'a [Session], state: &SessionsUi, now: u64) -> Vec<&'a Session> {
    let mut out: Vec<&Session> = list
        .iter()
        .filter(|s| state.of_game.as_ref().is_none_or(|g| *g == s.game))
        .filter(|s| now.saturating_sub(s.start) <= RANGES[state.range.min(3)].1)
        .filter(|s| (!state.with_fps || s.fps.is_some()) && (!state.cut_short || s.cut_short))
        .collect();
    let newest = |s: &&Session| std::cmp::Reverse(s.start);
    match state.sort {
        1 => out.sort_by_key(|s| (std::cmp::Reverse(s.secs()), newest(s))),
        2 => out.sort_by_cached_key(|s| (s.name.to_lowercase(), newest(s))),
        // sessions without frame rates come last, not first as if they were zero
        3 => out.sort_by(|a, b| b.fps.map(|f| f.avg).partial_cmp(&a.fps.map(|f| f.avg)).unwrap_or(std::cmp::Ordering::Equal).then(b.start.cmp(&a.start))),
        _ => out.sort_by_key(newest),
    }
    out
}

impl SessionsUi {
    /// A session's graphs, asking a worker thread for its file the first time. The window never reads the disk.
    fn graphs(&self, ctx: &egui::Context, dir: Option<&std::path::Path>, id: u64) -> Graphs {
        let mut held = self.details.lock().unwrap();
        if let Some(have) = held.get(&id) {
            return have.clone();
        }
        let Some(dir) = dir.map(|d| d.to_path_buf()) else { return Some(Err("it wasn't saved".into())) };
        // only the sessions on screen are kept
        if held.len() >= 6 {
            held.clear();
        }
        held.insert(id, None);
        let (details, ctx) = (self.details.clone(), ctx.clone());
        let work = move || {
            let read = crate::sessions::read_detail(&dir, id).map(Arc::new);
            details.lock().unwrap().insert(id, Some(read));
            ctx.request_repaint();
        };
        if std::thread::Builder::new().name("session-graphs".into()).spawn(work).is_err() {
            held.insert(id, Some(Err("Cinder couldn't start a thread to read it".into())));
        }
        held.get(&id).cloned().flatten()
    }
}

// ---------------------------------------------------------------- entry points

fn env(app: &App) -> Env {
    use std::sync::atomic::Ordering::Relaxed;
    let s = &app.settings;
    let fps = crate::sessions::fps_why(s.games_fps, crate::fps::STATE.load(Relaxed), crate::fps::TRIED.load(Relaxed));
    // asking for the running programs keeps the process pass going, so only while their list is open
    let seen = if app.sessions_ui.adding { crate::sessions::Detector::seen() } else { Vec::new() };
    #[cfg(windows)]
    let fps_allowed = app.overlay.fps_allowed;
    #[cfg(not(windows))]
    let fps_allowed = false;
    Env { record: s.games_record, fps, fps_allowed, fahrenheit: s.fahrenheit, windows: cfg!(windows), seen, now: crate::tune::unix_now(), today: crate::sys::local_time() }
}

/// Buttons at the right of the page's title while this tab, or a game's history, is open.
pub fn header_actions(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let (label, hint, ask, any) = match app.games.open.clone() {
        Some(id) => {
            let name = data.sessions.list.iter().rev().find(|s| s.game == id).map(|s| s.name.clone());
            let any = name.is_some();
            ("Clear this game's history", "Forget this game's recorded sessions", Ask::Game(id, name.unwrap_or_default()), any)
        }
        None => ("Clear all sessions", "Forget every recorded session", Ask::All, !data.sessions.list.is_empty()),
    };
    if ui.add_enabled_ui(any, |ui| button(ui, Some(icon::TRASH), label, Kind::Secondary)).inner.on_hover_text(hint).clicked() {
        app.sessions_ui.asking = Some(ask);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    // Windows says whether Cinder may count frames only when asked: asked once, so the card below can say it
    #[cfg(windows)]
    if !app.sessions_ui.probed && app.settings.games_record && app.settings.games_fps {
        app.sessions_ui.probed = true;
        if crate::fps::TRIED.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            crate::fps::PROBE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let env = env(app);
    let acts = page(&mut app.sessions_ui, ui, data, &env);
    run(app, ui, acts);
}

/// One game's history, in place of the Games page's tabs while `app.games.open` holds its library id (the page
/// draws the way back above it). A game the library no longer has still shows the sessions recorded for it.
pub fn game(app: &mut App, ui: &mut Ui, data: &mut Shared, id: &str) {
    let in_library = app.lib.lock().ok().and_then(|lib| lib.get(id).map(|g| g.name.clone()));
    let name = in_library.or_else(|| data.sessions.open.iter().map(|l| &l.s).chain(data.sessions.list.iter().rev()).find(|s| s.game == id).map(|s| s.name.clone()));
    let env = env(app);
    let top = crate::pages::games::top(app, ui.ctx(), id);
    let acts = game_page(&mut app.sessions_ui, ui, data, &env, id, name.as_deref(), &top);
    run(app, ui, acts);
}

fn run(app: &mut App, ui: &Ui, acts: Vec<Act>) {
    let added = app.sessions_ui.added.lock().unwrap().take();
    if let Some(done) = added {
        match done {
            Ok(_) => app.toast("Added to the library. Its sessions start the next time it's seen running.", true),
            Err(e) => app.toast_unlogged(e), // it may name a game
        }
    }
    for act in acts {
        match act {
            Act::Game(id) => (app.games.open, app.to_top) = (Some(id), true),
            Act::Play(id) => crate::pages::games::play(app, ui.ctx(), &id),
            Act::Event(key) => {
                app.history.open_event(key);
                app.page = Page::History;
            }
            Act::AllowFps => {
                #[cfg(windows)]
                app.allow_fps(&ui.ctx().clone());
                #[cfg(target_os = "linux")]
                match crate::fps::allow() {
                    Ok(()) => app.toast("FPS is set up. Restart the PC to start it.", true),
                    Err(e) => app.toast(e, false),
                }
            }
            Act::Add(seen) => {
                // the library checks the program on the disk, on a thread of its own, before it takes its lock
                let answer = Answer(app.sessions_ui.added.clone(), ui.ctx().clone(), None);
                let done = move |done| answer.give(done);
                match seen.exe {
                    // (unnamed: the library names it after its folder, as Add game does, not after its .exe)
                    Some(exe) => crate::games::add(&app.lib, String::new(), exe, None, done),
                    None => done(Err("That program's file couldn't be found.".to_string())),
                }
            }
            Act::Toast(text) => app.toast(text, true),
        }
    }
}

/// Where adding a program puts what it came to. `games::add` only logs when it can't start its thread, and lets go
/// of the closure it was to call: an answer let go of without being given tells the user that nothing was added.
struct Answer(Arc<Mutex<Option<Result<String, String>>>>, egui::Context, Option<Result<String, String>>);

impl Answer {
    fn give(mut self, done: Result<String, String>) {
        self.2 = Some(done);
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = Some(self.2.take().unwrap_or_else(|| Err("Cinder couldn't start a thread to add it.".into())));
        self.1.request_repaint();
    }
}

// ---------------------------------------------------------------- shared pieces

fn note(ui: &mut Ui, mark: &str, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(mark).font(regular(16.0)).color(color));
        ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
    });
}

/// What went wrong with the saved sessions, and that recording is off: at the top of both views.
fn notices(ui: &mut Ui, data: &Shared, env: &Env) {
    for problem in data.sessions.load_error.iter().cloned().chain(data.sessions.save_error()) {
        card(ui, |ui| note(ui, icon::WARNING, pal().warn, &problem));
        ui.add_space(GAP);
    }
    if !env.record {
        card(ui, |ui| note(ui, icon::INFO, pal().text2, RECORD_OFF));
        ui.add_space(GAP);
    }
}

/// A switch with its label as one piece: a wrapped row moves it to the next line whole.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) {
    let w = 40.0 + ui.spacing().item_spacing.x + galley(ui.painter(), label, regular(BODY), pal().text2).size().x;
    ui.allocate_ui_with_layout(vec2(w, 24.0), Layout::left_to_right(Align::Center), |ui| {
        toggle(ui, on, label);
        ui.label(RichText::new(label).font(regular(BODY)).color(pal().text2));
    });
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    When,
    Game,
    Lasted,
    Fps,
    Peaks,
    Tune,
}

/// A session list's columns for a row this wide: where each starts and how wide it is. The less telling ones are
/// left out of a narrow window; the game's name (or the tune) takes what is left.
fn columns(rect: Rect, with_game: bool) -> Vec<(Col, f32, f32)> {
    let w = rect.width() - 24.0;
    let mut cols = vec![(Col::When, 136.0)];
    if with_game {
        cols.push((Col::Game, 0.0));
    }
    cols.push((Col::Lasted, 150.0));
    if w >= 480.0 {
        cols.push((Col::Fps, 118.0));
    }
    if w >= 780.0 {
        cols.push((Col::Peaks, 176.0));
    }
    if !with_game && w >= 900.0 {
        cols.push((Col::Tune, 0.0));
    }
    let rest = (w - cols.iter().map(|c| c.1).sum::<f32>()).max(70.0);
    let mut x = rect.left();
    cols.into_iter()
        .map(|(col, width)| {
            let width = if width == 0.0 { rest } else { width };
            x += width;
            (col, x - width, width - 12.0)
        })
        .collect()
}

fn list_head(ui: &mut Ui, with_game: bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    for (col, x, w) in columns(rect, with_game) {
        let name = match col {
            Col::When => "Started",
            Col::Game => "Game",
            Col::Lasted => "Lasted",
            Col::Fps => "Average FPS",
            Col::Peaks => "Peak: graphics / processor",
            Col::Tune => "Tune",
        };
        cell(ui.painter(), x, w, rect.center().y, name, regular(SMALL), pal().text3);
    }
}

/// A row of a list of sessions. A click opens it.
fn session_row(ui: &mut Ui, s: &Session, fps: Option<FpsStats>, live: bool, open: bool, with_game: bool, env: &Env) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
    // (its own id: rows change places as sessions open and close, and the keyboard stays on this one)
    let resp = ui.interact(rect, ui.scope_id().with(("session", s.id)), Sense::click());
    let when = if live { "Playing now".to_string() } else { date(s.when, env.today) };
    let lasted = format!("{}{}", span(if live { env.now.saturating_sub(s.start) } else { s.secs() }), if live { " so far" } else if s.cut_short { ", cut short" } else { "" });
    let rate = fps.map_or("Not recorded".to_string(), |f| shown(f.avg, Unit::Fps, false));
    let peak = |key: &str| s.stat(key).map_or("—".to_string(), |st| temp(st.max, env.fahrenheit));
    let peaks = format!("{} / {}", peak("gpu_temp"), peak("cpu_temp"));
    let tune = s.labels.iter().filter(|l| !l.is_empty()).cloned().collect::<Vec<_>>().join(" · ");
    resp.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, open, format!("{}, {when}, {lasted}, average FPS {rate}, peak temperatures {peaks}", s.name)));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    if resp.hovered() || open {
        p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, if open { pal().selected } else { pal().hover });
    }
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand2(vec2(8.0, 0.0)), 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
    }
    p.hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
    for (col, x, w) in columns(rect, with_game) {
        let (text, color) = match col {
            Col::When => (when.as_str(), pal().text),
            Col::Game => (s.name.as_str(), pal().text),
            Col::Lasted => (lasted.as_str(), pal().text),
            Col::Fps => (rate.as_str(), if fps.is_some() { pal().text } else { pal().text3 }),
            Col::Peaks => (peaks.as_str(), pal().text),
            Col::Tune => (tune.as_str(), pal().text2),
        };
        cell(p, x, w, rect.center().y, text, if col == Col::When { medium(BODY) } else { regular(BODY) }, color);
    }
    p.text(pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, regular(14.0), pal().text3);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A list's rows, newest or whichever first, each with its session under it when it's open.
fn session_rows<'a>(state: &mut SessionsUi, ui: &mut Ui, data: &Shared, env: &Env, rows: impl Iterator<Item = (&'a Session, Option<FpsStats>, bool)>, with_game: bool, acts: &mut Vec<Act>) {
    for (s, fps, live) in rows {
        let open = state.open == Some(s.id);
        let row = session_row(ui, s, fps, live, open, with_game, env);
        if state.reveal == Some(s.id) {
            state.reveal = None;
            // left where it is when it and what opened under it are in sight
            let (top, view) = (row.rect.top(), ui.clip_rect());
            if top < view.top() || row.rect.bottom() > view.bottom() || (open && top > view.center().y) {
                ui.scroll_to_rect(row.rect.expand2(vec2(0.0, 8.0)), Some(Align::TOP));
            }
        }
        if row.clicked() {
            (state.open, state.compare, state.reveal) = ((!open).then_some(s.id), None, Some(s.id));
        }
        if open {
            ui.scope(|ui| {
                ui.add_space(10.0);
                open_session(state, ui, data, env, s.id, with_game, acts);
                ui.add_space(6.0);
                if button(ui, Some(icon::CARET_UP), "Close this session", Kind::Ghost).clicked() {
                    (state.open, state.compare, state.reveal) = (None, None, Some(s.id));
                    row.request_focus();
                }
                ui.add_space(10.0);
            });
        }
    }
}

/// Asks before forgetting anything, and forgets on a yes.
fn dialog(state: &mut SessionsUi, ui: &Ui, data: &mut Shared, acts: &mut Vec<Act>) {
    let Some(ask) = state.asking.clone() else { return };
    let list = &data.sessions.list;
    let (title, body, yes, said) = match &ask {
        Ask::One(_) => ("Delete this session?".to_string(), "Forgets this one session and its graphs on this PC.".to_string(), "Delete session", "Session deleted"),
        Ask::Game(id, name) => {
            let n = list.iter().filter(|s| s.game == *id).count();
            (format!("Clear {}'s history?", if name.is_empty() { "this game" } else { name }), format!("Forgets {} recorded for this game on this PC.", if n == 1 { "the one session".to_string() } else { format!("all {n} sessions") }), "Clear history", "This game's sessions cleared")
        }
        Ask::All => ("Clear all sessions?".to_string(), format!("Forgets {} on this PC, for every game.", if list.len() == 1 { "the one recorded session".to_string() } else { format!("all {} recorded sessions", list.len()) }), "Clear all", "All sessions cleared"),
    };
    let going = if data.sessions.open.is_empty() { "" } else { " A session that's being recorded right now stays." };
    let resp = modal("clear-sessions").show(ui.ctx(), |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(format!("{body} This can't be undone.{going}")).font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(18.0);
        let mut done = None;
        // Min, not Center: a centered row fills the height the dialog had last time, so it could never shrink
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if button(ui, None, yes, Kind::Danger).clicked() {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    if resp.inner.is_some() || resp.should_close() {
        state.asking = None;
    }
    if resp.inner == Some(true) {
        match &ask {
            Ask::One(id) => data.sessions.forget(|s| s.id == *id),
            Ask::Game(game, _) => data.sessions.forget(|s| s.game == *game),
            Ask::All => data.sessions.forget(|_| true),
        }
        (state.open, state.compare) = (state.open.filter(|id| data.sessions.list.iter().any(|s| s.id == *id) || data.sessions.open.iter().any(|l| l.s.id == *id)), None);
        acts.push(Act::Toast(said.into()));
    }
}

// ---------------------------------------------------------------- the Sessions tab

fn page(state: &mut SessionsUi, ui: &mut Ui, data: &mut Shared, env: &Env) -> Vec<Act> {
    let mut acts = Vec::new();
    notices(ui, data, env);
    about_card(ui, env, &mut acts);
    ui.add_space(GAP);
    if env.record {
        now_card(state, ui, data, env, &mut acts);
        ui.add_space(GAP);
    }
    let sessions = &data.sessions;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        segmented(ui, "sessions-sort", &mut state.sort, &["Newest", "Longest", "By game", "Highest FPS"]);
        segmented(ui, "sessions-range", &mut state.range, &RANGES.map(|r| r.0));
        // the games that have sessions, by name
        let mut games: Vec<(&str, &str)> = sessions.list.iter().map(|s| (s.game.as_str(), s.name.as_str())).collect();
        games.sort_by_key(|g| g.0);
        games.dedup_by_key(|g| g.0);
        games.sort_by_key(|g| g.1.to_lowercase());
        // the game whose last session went (its history was cleared) can't be picked any more: every game's are shown
        if state.of_game.as_ref().is_some_and(|id| !games.iter().any(|g| g.0 == id.as_str())) {
            state.of_game = None;
        }
        let chosen = state.of_game.as_ref().and_then(|id| games.iter().find(|g| g.0 == id.as_str())).map_or("All games", |g| g.1).to_string();
        egui::ComboBox::from_id_salt("sessions-game").width(200.0).icon(caret).selected_text(chosen).show_ui(ui, |ui| {
            if ui.selectable_label(state.of_game.is_none(), "All games").clicked() {
                state.of_game = None;
            }
            for (id, name) in &games {
                if ui.selectable_label(state.of_game.as_deref() == Some(*id), *name).clicked() {
                    state.of_game = Some(id.to_string());
                }
            }
        });
        switch(ui, &mut state.with_fps, "With FPS only");
        switch(ui, &mut state.cut_short, "Cut short only");
    });
    ui.add_space(GAP);
    let shown = listed(&sessions.list, state, env.now);
    card(ui, |ui| {
        let count = match shown.len() {
            0 => String::new(),
            1 => "1 session".into(),
            n => format!("{n} sessions"),
        };
        card_title(ui, icon::LIST_BULLETS, "Sessions", &count);
        ui.spacing_mut().item_spacing.y = 0.0;
        if shown.is_empty() {
            let text = if !sessions.list.is_empty() {
                "No sessions match these filters."
            } else if env.record {
                "No sessions recorded yet. One starts once a game in the library has been running for 15 seconds, and ends 15 seconds after it closes."
            } else {
                "No sessions recorded."
            };
            ui.add_space(10.0);
            ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
            return;
        }
        ui.add_space(6.0);
        list_head(ui, true);
        session_rows(state, ui, data, env, shown.into_iter().map(|s| (s, s.fps, false)), true, &mut acts);
    });
    if env.record {
        ui.add_space(GAP);
        add_card(state, ui, env, &mut acts);
    }
    dialog(state, ui, data, &mut acts);
    acts
}

/// What a session is and isn't, said once: only while Cinder runs, and whether frame rates are part of it.
fn about_card(ui: &mut Ui, env: &Env, acts: &mut Vec<Act>) {
    card(ui, |ui| {
        card_title(ui, icon::INFO, "What gets recorded", "");
        ui.add(egui::Label::new(RichText::new(ONLY_WHILE_RUNNING).font(regular(BODY)).color(pal().text2)).wrap());
        if !env.record {
            return; // no session is recorded, with frame rates or without: `notices` says so
        }
        let small = |ui: &mut Ui, text: &str, color: Color32| _ = ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(color)).wrap());
        match env.fps {
            FpsWhy::Unknown => {}
            FpsWhy::Linux => {
                crate::pages::prefs::divider(ui);
                ui.label(RichText::new("Frame rates need a one-time setup").font(medium(BODY)).color(pal().text));
                small(ui, LINUX_FPS, pal().text3);
                if button(ui, None, "Set up FPS", Kind::Primary).clicked() {
                    acts.push(Act::AllowFps);
                }
            }
            FpsWhy::Off => small(ui, "Frame rates aren't being recorded: Settings → Frame rates in game sessions is off.", pal().text2),
            FpsWhy::Waiting if !env.windows => small(ui, "FPS is set up. Restart the PC once so Steam starts counting. If this still shows after a restart, your desktop doesn't pass on ~/.config/environment.d, and Steam's games can't be counted.", pal().text2),
            FpsWhy::Ran if !env.windows => small(ui, "Frame rates are recorded for games started by Steam (not its Flatpak or Snap), as its overlay notes them (the overlay has to be on for the game). Games from other launchers aren't counted.", pal().text2),
            FpsWhy::Waiting => small(ui, "Frame rates are recorded once Windows' frame counter starts, which it does when a game is seen.", pal().text2),
            FpsWhy::Ran => small(ui, "Frame rates are recorded from Windows' own record of every frame; nothing is put inside the game.", pal().text2),
            FpsWhy::Denied if env.fps_allowed => small(ui, "FPS is allowed. Sign out of Windows and back in to start it; until then sessions are recorded without frame rates.", pal().text2),
            FpsWhy::Denied => {
                crate::pages::prefs::divider(ui);
                let why = "Sessions are being recorded without frame rates: Windows only lets accounts in its Performance Log Users group count a game's frames. Cinder can add your account (Windows asks for permission). Programs you run can then read Windows' performance records too, and your account stays in the group until you take it out, also after uninstalling Cinder. It takes effect the next time you sign in.";
                ui.label(RichText::new("Frame rates need a one-time permission").font(medium(BODY)).color(pal().text));
                small(ui, why, pal().text3);
                if button(ui, None, "Allow FPS…", Kind::Primary).clicked() {
                    acts.push(Act::AllowFps);
                }
            }
            FpsWhy::Failed(code) => small(ui, &format!("Windows refused to count frames (code {code}), so sessions are recorded without frame rates."), pal().warn),
        }
    });
}

/// The games being recorded right now, with the PC's readings this second.
fn now_card(state: &mut SessionsUi, ui: &mut Ui, data: &Shared, env: &Env, acts: &mut Vec<Act>) {
    card(ui, |ui| {
        card_title(ui, icon::GAME_CONTROLLER, "Playing now", "");
        if data.sessions.open.is_empty() {
            ui.label(RichText::new("No game from the library is running.").font(regular(BODY)).color(pal().text2));
        }
        for live in &data.sessions.open {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&live.s.name).font(semibold(BODY)).color(pal().text));
                ui.label(RichText::new(format!("for {}", span(env.now.saturating_sub(live.s.start)))).font(regular(BODY)).color(pal().text2));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if button(ui, None, "Open", Kind::Secondary).clicked() {
                        (state.open, state.compare) = (Some(live.s.id), None);
                        acts.push(Act::Game(live.s.game.clone()));
                    }
                });
            });
            let v = &data.now.v;
            let fps = live.detail.frames.stats().map(|f| f.avg);
            let figures = [
                ("Average FPS so far", fps, Unit::Fps, "Not recorded"),
                ("Graphics card usage", Some(v[m::GPU_USE]), Unit::Pct, "Not reported"),
                ("Graphics card temperature", Some(v[m::GPU_EDGE]), Unit::Temp, "Not reported"),
                ("Graphics card power", Some(v[m::GPU_W]), Unit::Watt, "Not reported"),
                ("Processor usage", Some(v[m::CPU_USE]), Unit::Pct, "Not reported"),
                ("Processor temperature", Some(v[m::CPU_TEMP]), Unit::Temp, "Not reported"),
                ("Memory used", Some(v[m::RAM]), Unit::Gb, "Not reported"),
            ];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                for (label, value, unit, missing) in figures {
                    let (rect, resp) = ui.allocate_exact_size(vec2(172.0, 58.0), Sense::hover());
                    let value = value.filter(|v| v.is_finite()).map(|v| shown(v, unit, env.fahrenheit));
                    let said = format!("{label}: {}", value.as_deref().unwrap_or(missing));
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, &said));
                    let p = ui.painter();
                    cell(p, rect.left(), rect.width() - 8.0, rect.top() + 8.0, label, medium(SMALL), pal().text2);
                    match value {
                        Some(value) => cell(p, rect.left(), rect.width() - 8.0, rect.top() + 34.0, &value, semibold(20.0), pal().text),
                        // never a zero or a dash that reads like one: the words
                        None => cell(p, rect.left(), rect.width() - 8.0, rect.top() + 34.0, missing, regular(SMALL), pal().text3),
                    }
                }
            });
        }
    });
}

/// For a game that runs without a session: the running programs no library game claims, to add one to the library.
fn add_card(state: &mut SessionsUi, ui: &mut Ui, env: &Env, acts: &mut Vec<Act>) {
    card(ui, |ui| {
        card_title(ui, icon::PLUS, "A game that isn't recognized", "");
        ui.add(egui::Label::new(RichText::new("Cinder knows a game by where its program is installed. If a game is running now and isn't under Playing now, add its program to the library: its sessions start the next time it's seen.").font(regular(BODY)).color(pal().text2)).wrap());
        if !state.adding {
            if button(ui, None, "Show running programs", Kind::Secondary).clicked() {
                state.adding = true;
            }
            return;
        }
        ui.horizontal(|ui| {
            search(ui, &mut state.find, "Find a program", (ui.available_width() - 90.0).clamp(120.0, 280.0));
            if button(ui, None, "Hide", Kind::Ghost).clicked() {
                state.adding = false;
            }
        });
        let find = state.find.to_lowercase();
        let matching: Vec<&Seen> = env.seen.iter().filter(|s| find.is_empty() || s.name.to_lowercase().contains(&find) || s.exe.as_ref().is_some_and(|e| e.to_string_lossy().to_lowercase().contains(&find))).collect();
        if matching.is_empty() {
            let none = if env.seen.is_empty() { "No programs to show yet. The list is read every few seconds; system programs are left out." } else { "No running program matches." };
            ui.label(RichText::new(none).font(regular(BODY)).color(pal().text3));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for s in matching.iter().take(12) {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            ui.painter().hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
            let path = s.exe.as_ref().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            let name_w = (rect.width() * 0.3).clamp(90.0, 220.0);
            cell(ui.painter(), rect.left(), name_w - 12.0, rect.center().y, &s.name, medium(BODY), pal().text);
            cell(ui.painter(), rect.left() + name_w, rect.width() - name_w - 80.0, rect.center().y, &path, regular(SMALL), pal().text3);
            let at = Rect::from_min_max(pos2(rect.right() - 64.0, rect.top() + 4.0), rect.right_bottom() - vec2(0.0, 4.0));
            if ui.put(at, |ui: &mut Ui| button(ui, None, "Add", Kind::Secondary)).on_hover_text(&path).clicked() {
                acts.push(Act::Add((*s).clone()));
            }
        }
        if matching.len() > 12 {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{} more: type part of the program's name to find it.", matching.len() - 12)).font(regular(SMALL)).color(pal().text3));
        }
    });
}

// ---------------------------------------------------------------- one game

fn game_page(state: &mut SessionsUi, ui: &mut Ui, data: &mut Shared, env: &Env, id: &str, name: Option<&str>, top: &crate::pages::games::Top) -> Vec<Act> {
    let mut acts = Vec::new();
    notices(ui, data, env);
    let sessions = &data.sessions;
    let live = sessions.open.iter().find(|l| l.s.game == id);
    // newest first
    let past: Vec<&Session> = sessions.list.iter().rev().filter(|s| s.game == id).collect();
    let count = past.len() + live.is_some() as usize;
    card(ui, |ui| {
        let played: u64 = past.iter().map(|s| s.secs()).sum::<u64>() + live.map_or(0, |l| env.now.saturating_sub(l.s.start));
        let last = if live.is_some() { "Now".to_string() } else { past.first().map_or("No session kept".to_string(), |s| date(s.when, env.today)) };
        let rows = [("Time played", if count == 0 { "None recorded".to_string() } else { span(played) }), ("Sessions", count.to_string()), ("Last played", last)];
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            let (cover, resp) = ui.allocate_exact_size(vec2(124.0, 186.0), Sense::hover());
            match &top.cover {
                Some(picture) => {
                    let size = picture.resolution_vec2();
                    let fit = size * (cover.width() / size.x).min(cover.height() / size.y);
                    egui::Image::from_texture(picture).corner_radius(10).paint_at(ui, Rect::from_center_size(cover.center(), fit));
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, "The game's cover"));
                }
                None => {
                    ui.painter().rect(cover, 10, pal().raised, Stroke::new(1.0, pal().border), egui::StrokeKind::Inside);
                    ui.painter().text(cover.center(), Align2::CENTER_CENTER, icon::GAME_CONTROLLER, regular(36.0), pal().text3);
                }
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(name.unwrap_or("A game that's no longer in the library")).font(semibold(20.0)).color(pal().text)).truncate());
                ui.scope(|ui| crate::pages::kv_rows(ui, &rows));
                ui.add_space(6.0);
                if top.starts {
                    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().min(180.0), crate::pages::games::PLAY_H), Sense::hover());
                    let p = ui.painter().clone();
                    if crate::pages::games::play_button(ui, &p, rect, 0.0, name.unwrap_or_default(), live.is_some(), top.starting, Some(ui.scope_id().with("play")), pal().accent_fg) {
                        acts.push(Act::Play(id.to_string()));
                    }
                } else if top.known {
                    ui.add(egui::Label::new(RichText::new("Cinder doesn't know how to start this game.").font(regular(SMALL)).color(pal().text3)).wrap());
                }
            });
        });
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(format!("Counted from the sessions kept here: time played while Cinder was closed isn't in it, and only the newest {} sessions of all games are kept.", crate::sessions::KEEP)).font(regular(SMALL)).color(pal().text3)).wrap());
    });
    ui.add_space(GAP);
    card(ui, |ui| {
        card_title(ui, icon::LIST_BULLETS, "Sessions", if count == 0 { "" } else { "newest first · click one to open it" });
        ui.spacing_mut().item_spacing.y = 0.0;
        if count == 0 {
            let none = if env.record { "No sessions recorded for this game yet. One starts once the game has been running for 15 seconds while Cinder is open." } else { "No sessions recorded for this game." };
            ui.add_space(10.0);
            ui.add(egui::Label::new(RichText::new(none).font(regular(BODY)).color(pal().text2)).wrap());
            return;
        }
        ui.add_space(6.0);
        list_head(ui, false);
        let rows = live.map(|l| (&l.s, l.detail.frames.stats(), true)).into_iter().chain(past.iter().map(|s| (*s, s.fps, false)));
        session_rows(state, ui, data, env, rows, false, &mut acts);
    });
    dialog(state, ui, data, &mut acts);
    acts
}

/// A session's figures and graphs, or it and the one it's compared with. `with_game`: the list has every game's
/// sessions, so there is a way to this one's game.
fn open_session(state: &mut SessionsUi, ui: &mut Ui, data: &Shared, env: &Env, id: u64, with_game: bool, acts: &mut Vec<Act>) {
    let sessions = &data.sessions;
    let live = sessions.open.iter().find(|l| l.s.id == id);
    // the open session as it is filed (a live one with its figures so far), and its graphs
    let dir = sessions.dir();
    // the file of a session that has just closed may still be an older copy (`Recorder::last`)
    let graphs = |id: u64| match sessions.last.as_ref().filter(|d| d.id == id) {
        Some(d) => Some(Ok(d.clone())),
        None => state.graphs(ui.ctx(), dir.as_deref(), id),
    };
    let picked: Option<(Session, Graphs)> = match live {
        Some(l) => Some((Session { fps: l.detail.frames.stats(), end: env.now, ..l.s.clone() }, Some(Ok(Arc::new(l.graphs()))))),
        None => sessions.list.iter().find(|s| s.id == id).map(|s| (s.clone(), graphs(s.id))),
    };
    let Some((a, a_graphs)) = picked else { return };
    // what it can be compared with: this game's other sessions, or every game's
    let others: Vec<&Session> = sessions.list.iter().rev().filter(|s| s.id != a.id && (state.any_game || s.game == a.game)).collect();
    let b: Option<(Session, Graphs)> = state.compare.and_then(|c| others.iter().find(|s| s.id == c)).map(|s| ((*s).clone(), graphs(s.id)));
    ui.spacing_mut().item_spacing.y = ITEM_GAP;
    session_controls(state, ui, &a, live.is_some(), &others, b.as_ref().map(|b| &b.0), env);
    if with_game && button(ui, Some(icon::GAME_CONTROLLER), "Show this game", Kind::Secondary).clicked() {
        state.reveal = Some(id);
        acts.push(Act::Game(a.game.clone()));
    }
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 0.0; // the cards keep their own distance
    match &b {
        None => {
            fps_card(ui, &a, env);
            ui.add_space(GAP);
            readings_card(ui, &a, env);
            ui.add_space(GAP);
            if cores_card(ui, &a.cores) {
                ui.add_space(GAP);
            }
            graph_cards(ui, &a, &a_graphs, None, env);
            ui.add_space(GAP);
            throttle_card(ui, &a, data, env, acts);
            ui.add_space(GAP);
            hardware_card(ui, &a);
        }
        Some((b, b_graphs)) => {
            // the earlier session first, whichever of the two was opened: differences and arrows read forward in time
            let ((first, first_graphs), second) = if a.start <= b.start { ((&a, &a_graphs), (b, b_graphs)) } else { ((b, b_graphs), (&a, &a_graphs)) };
            compare_card(ui, first, second.0, env);
            ui.add_space(GAP);
            graph_cards(ui, first, first_graphs, Some(second), env);
        }
    }
}

/// What to know about the open session, and its controls: compare with another, delete.
fn session_controls(state: &mut SessionsUi, ui: &mut Ui, a: &Session, live: bool, others: &[&Session], b: Option<&Session>, env: &Env) {
    if a.cut_short {
        note(ui, icon::WARNING, pal().warn, "Cut short: Cinder stopped while the game was running, so this record ends where it was last written down, not where the game ended.");
    }
    if live {
        ui.add(egui::Label::new(RichText::new("Still being recorded: the figures and graphs are as of now.").font(regular(BODY)).color(pal().text2)).wrap());
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        ui.label(RichText::new("Compare with").font(regular(BODY)).color(pal().text2));
        let label = |s: &Session| format!("{} · {}{}", date(s.when, env.today), span(s.secs()), if state.any_game { format!(" · {}", s.name) } else { String::new() });
        let chosen = b.map_or("Nothing".to_string(), label);
        let mut pick = None;
        egui::ComboBox::from_id_salt("session-compare").width(260.0).icon(caret).selected_text(chosen).show_ui(ui, |ui| {
            if ui.selectable_label(b.is_none(), "Nothing").clicked() {
                pick = Some(None);
            }
            for s in others {
                if ui.selectable_label(b.is_some_and(|b| b.id == s.id), label(s)).clicked() {
                    pick = Some(Some(s.id));
                }
            }
        });
        if let Some(pick) = pick {
            state.compare = pick;
        }
        switch(ui, &mut state.any_game, "Other games' sessions too");
        if !live && button(ui, Some(icon::TRASH), "Delete this session", Kind::Ghost).clicked() {
            state.asking = Some(Ask::One(a.id));
        }
    });
    if others.is_empty() {
        ui.label(RichText::new(if state.any_game { "There is no other session to compare with yet." } else { "This game has no other session to compare with yet." }).font(regular(SMALL)).color(pal().text3));
    }
}

fn lines_card(ui: &mut Ui, mark: &str, title: &str, detail: &str, lines: &[Line], f: bool, foot: &str) {
    card(ui, |ui| {
        card_title(ui, mark, title, detail);
        let rows: Vec<(&str, String)> = lines.iter().map(|l| (l.label, l.value.map_or(l.missing.to_string(), |v| shown(v, l.unit, f)))).collect();
        crate::pages::kv_rows(ui, &rows);
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(foot).font(regular(SMALL)).color(pal().text3)).wrap());
    });
}

/// The frame-rate figures, or the reason there are none. No figure is shown without frames behind it.
fn fps_card(ui: &mut Ui, a: &Session, env: &Env) {
    let Some(fps) = a.fps else {
        return card(ui, |ui| {
            card_title(ui, icon::GAUGE, "Frame rate", "");
            ui.add(egui::Label::new(RichText::new(no_fps(a, env)).font(regular(BODY)).color(pal().text2)).wrap());
        });
    };
    let foot = "1% low: 99 in 100 frames were at least this fast. 0.1% low: 999 in 1000 were. Lows and percentiles are within 1.5%; waits of over a second between frames (loading screens) aren't counted as frames. Counted from about 20 seconds into the session.";
    lines_card(ui, icon::GAUGE, "Frame rate", &format!("from {} frames", num(fps.frames as f32, 0)), &fps_lines(Some(fps)), env.fahrenheit, foot);
}

fn readings_card(ui: &mut Ui, a: &Session, env: &Env) {
    lines_card(ui, icon::THERMOMETER, "Averages and peaks", "", &reading_lines(a), env.fahrenheit, "From Cinder's sensor readings while the game ran. A reading this PC doesn't have says so.");
}

/// Each thread's average usage over the session as a strip of bars, the way the Overview draws their usage now; they
/// are named and numbered (from 0) as on the Processor tab. Drawn (and `true`) only where the PC reported per-thread
/// usage. A thread that reported nothing is a hollow bar, not an empty one: that would read as 0%.
fn cores_card(ui: &mut Ui, cores: &[Option<f32>]) -> bool {
    let Some((busiest, top)) = cores.iter().enumerate().filter_map(|(i, c)| Some((i, (*c)?))).max_by(|a, b| a.1.total_cmp(&b.1)) else { return false };
    let pct = |c: &Option<f32>| c.map_or("not reported".to_string(), |v| format!("{}%", num(v, 0)));
    card(ui, |ui| {
        card_title(ui, icon::CPU, "Each thread's usage", "average over the session");
        let (strip, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        let said = format!("Each thread's average usage: {}", cores.iter().enumerate().map(|(i, c)| format!("thread {i} {}", pct(c))).collect::<Vec<_>>().join(", "));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, &said));
        let n = cores.len() as f32;
        // a processor with very many cores gets thinner bars with thinner gaps, never a strip wider than its card
        let gap = if n > 48.0 { 1.0 } else { 3.0 };
        let bw = ((strip.width() - gap * (n - 1.0)) / n).max(1.0);
        let p = ui.painter().with_clip_rect(strip);
        for (i, c) in cores.iter().enumerate() {
            let bar = Rect::from_min_size(pos2(strip.left() + i as f32 * (bw + gap), strip.top()), vec2(bw, strip.height()));
            match c {
                Some(u) => {
                    p.rect_filled(bar, 3, pal().cpu.gamma_multiply(0.16));
                    let h = (bar.height() * u.clamp(0.0, 100.0) / 100.0).max(3.0);
                    p.rect_filled(Rect::from_min_max(pos2(bar.left(), bar.bottom() - h), bar.max), 3, pal().cpu);
                }
                None => _ = p.rect_stroke(bar, 3, Stroke::new(1.0, pal().border), egui::StrokeKind::Inside),
            }
            ui.interact(bar, ui.scope_id().with(("core", i)), Sense::hover()).on_hover_text(format!("Thread {i}: {}", pct(c)));
        }
        ui.add_space(6.0);
        let silent = cores.iter().filter(|c| c.is_none()).count();
        let hollow = match silent {
            0 => String::new(),
            1 => " The hollow bar is a thread that reported nothing.".to_string(),
            _ => format!(" The {silent} hollow bars are threads that reported nothing."),
        };
        ui.add(egui::Label::new(RichText::new(format!("{} threads, in the system's order. The busiest: thread {busiest}, {}% on average.{hollow}", cores.len(), num(top, 0))).font(regular(SMALL)).color(pal().text3)).wrap());
    });
    true
}

/// Two sessions side by side: every figure with its difference where both have it, and what changed between them.
fn compare_card(ui: &mut Ui, a: &Session, b: &Session, env: &Env) {
    let f = env.fahrenheit;
    card(ui, |ui| {
        card_title(ui, icon::SCALES, "Side by side", "");
        let changed = changes(a, b);
        if changed.is_empty() {
            ui.add(egui::Label::new(RichText::new(unchanged(a, b)).font(regular(BODY)).color(pal().text2)).wrap());
        } else {
            ui.label(RichText::new("What changed between them").font(semibold(SMALL)).color(pal().text3));
            for line in &changed {
                ui.add(egui::Label::new(RichText::new(line).font(regular(BODY)).color(pal().text)).wrap());
            }
        }
        if a.retuned || b.retuned {
            ui.add(egui::Label::new(RichText::new("The tune was changed during one of these sessions: they are compared by the tune each one started with.").font(regular(SMALL)).color(pal().text3)).wrap());
        }
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        // label, A, B, difference; the difference gives way first in a narrow window
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        let wide = head.width() >= 600.0;
        let label_w = (head.width() * if wide { 0.34 } else { 0.46 }).max(110.0); // the longest label fits the smallest window
        let col_w = (head.width() - label_w) / if wide { 3.0 } else { 2.0 };
        let x = |i: usize| head.left() + label_w + col_w * i as f32;
        let title = |s: &Session| if a.game == b.game { date(s.when, env.today) } else { format!("{} · {}", s.name, date(s.when, env.today)) };
        let p = ui.painter();
        cell(p, x(0), col_w - 10.0, head.center().y, &title(a), semibold(SMALL), pal().text);
        cell(p, x(1), col_w - 10.0, head.center().y, &title(b), semibold(SMALL), pal().text);
        if wide {
            cell(p, x(2), col_w - 10.0, head.center().y, "Difference", semibold(SMALL), pal().text3);
        }
        let duration = |s: &Session| Line { label: "Lasted", value: Some(s.secs() as f32), unit: Unit::Secs, missing: "" };
        let side = |s: &Session| -> Vec<Line> { [duration(s)].into_iter().chain(fps_lines(s.fps)).chain(reading_lines(s)).chain(held_lines(s, env.windows)).collect() };
        for (la, lb) in side(a).iter().zip(side(b).iter()) {
            // a reading neither session has says nothing about either
            if la.value.is_none() && lb.value.is_none() && la.missing == "Not reported" {
                continue;
            }
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
            let text = |l: &Line| l.value.map_or(l.missing.to_string(), |v| shown(v, l.unit, f));
            // only where both sessions have the figure
            let diff = la.value.zip(lb.value).filter(|_| la.unit == lb.unit).map_or("—".to_string(), |(va, vb)| delta(va, vb, la.unit, f));
            let said = format!("{}: {}, {}, difference {diff}", la.label, text(la), text(lb));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, &said));
            let p = ui.painter();
            p.hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
            let y = rect.center().y;
            cell(p, rect.left(), label_w - 12.0, y, la.label, regular(BODY), pal().text2);
            for (i, l) in [la, lb].into_iter().enumerate() {
                cell(p, x(i), col_w - 10.0, y, &text(l), regular(BODY), if l.value.is_some() { pal().text } else { pal().text3 });
            }
            if wide {
                cell(p, x(2), col_w - 10.0, y, &diff, medium(BODY), pal().text);
            }
        }
        if !wide {
            ui.add_space(8.0);
            ui.label(RichText::new("Widen the window to see the difference column.").font(regular(SMALL)).color(pal().text3));
        }
    });
}

/// One graph card: its title, its unit, and the readings drawn in it (key, name).
type Graph = (&'static str, Unit, &'static [(&'static str, &'static str)]);

/// The graphs. "frame_ms" is worked out from the FPS graph.
const GRAPHS: [Graph; 7] = [
    ("Frame rate", Unit::Fps, &[(FPS, "FPS")]),
    ("Frame time", Unit::Ms, &[("frame_ms", "Frame time")]),
    ("Usage", Unit::Pct, &[("gpu_use", "Graphics card"), ("cpu_use", "Processor"), (CORE, "Busiest core")]),
    ("Temperature", Unit::Temp, &[("gpu_temp", "Graphics card"), ("gpu_hot", "Hotspot"), ("gpu_mem_temp", "Graphics memory"), ("cpu_temp", "Processor")]),
    ("Power", Unit::Watt, &[("gpu_w", "Graphics card"), ("cpu_w", "Processor")]),
    ("Clock", Unit::Mhz, &[("gpu_clock", "Graphics card"), ("gpu_mem_clock", "Graphics memory"), ("cpu_clock", "Processor")]),
    ("Memory", Unit::Gb, &[("vram", "Graphics memory"), ("ram", "Memory")]),
];

/// One reading's points over a session; the frame time is the frame rate's turned over.
fn points(d: &Detail, key: &str) -> Vec<Option<f32>> {
    match key {
        "frame_ms" => d.traces.get(FPS).map(|row| row.iter().map(|p| p.filter(|fps| *fps > 0.0).map(|fps| 1000.0 / fps)).collect()),
        _ => d.traces.get(key).cloned(),
    }
    .unwrap_or_default()
}

struct Series {
    name: String,
    color: Color32,
    dashed: bool,
    pts: Vec<Option<f32>>,
}

/// The performance graphs of one session, or of two laid over each other (the second dashed), two to a row where
/// there's room.
fn graph_cards(ui: &mut Ui, a: &Session, a_graphs: &Graphs, b: Option<(&Session, &Graphs)>, env: &Env) {
    // loading and failing are said once, in place of the graphs
    for graphs in [Some(a_graphs), b.map(|b| b.1)].into_iter().flatten() {
        let said = match graphs {
            None => "Loading this session's graphs…".to_string(),
            Some(Err(e)) => format!("This session's graphs couldn't be read ({e}). Its figures above are whole."),
            Some(Ok(_)) => continue,
        };
        return card(ui, |ui| {
            card_title(ui, icon::CHART_LINE, "Graphs", "");
            ui.add(egui::Label::new(RichText::new(said).font(regular(BODY)).color(pal().text2)).wrap());
        });
    }
    let Some(Ok(da)) = a_graphs else { return };
    let db = b.and_then(|(s, g)| Some((s, g.as_ref()?.as_ref().ok()?)));
    let colors = [gpu_color(), pal().cpu, pal().aqua, pal().magenta];
    let wide = ui.available_width() >= 900.0;
    let draw = |ui: &mut Ui, (title, unit, readings): &Graph| {
        let mut series = Vec::new();
        for (i, (key, name)) in readings.iter().enumerate() {
            // the processor keeps its color whichever place it has in the graph
            let color = if name.starts_with("Processor") { pal().cpu } else if i == 0 { colors[0] } else { colors[(i + 1).min(3)] };
            series.push(Series { name: if db.is_some() { format!("{name}, first") } else { name.to_string() }, color, dashed: false, pts: points(da, key) });
            if let Some((_, d)) = db {
                series.push(Series { name: format!("{name}, second"), color, dashed: true, pts: points(d, key) });
            }
        }
        let none = if matches!(unit, Unit::Fps | Unit::Ms) && a.fps.is_none() && db.is_none_or(|(s, _)| s.fps.is_none()) { no_fps(a, env) } else { "Not reported during this session.".to_string() };
        graph_card(ui, title, *unit, &series, &none, env.fahrenheit);
    };
    if wide {
        ui.columns(2, |cols| {
            for (i, g) in GRAPHS.iter().enumerate() {
                if i >= 2 {
                    cols[i % 2].add_space(GAP);
                }
                draw(&mut cols[i % 2], g);
            }
        });
    } else {
        for (i, g) in GRAPHS.iter().enumerate() {
            if i > 0 {
                ui.add_space(GAP);
            }
            draw(ui, g);
        }
    }
    if let Some((b, _)) = db {
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new(format!("Solid: the session of {}. Dashed: the session of {}. Each runs from its start at the left to its end at the right, whatever its length.", date(a.when, env.today), date(b.when, env.today))).font(regular(SMALL)).color(pal().text3)).wrap());
    }
}

/// One graph: its lines on a shared scale, each named with its range. Gaps stay gaps.
fn graph_card(ui: &mut Ui, title: &str, unit: Unit, series: &[Series], none: &str, f: bool) {
    card(ui, |ui| {
        ui.label(RichText::new(title).font(semibold(BODY)).color(pal().text));
        let range = |s: &Series| s.pts.iter().flatten().fold(None, |r: Option<(f32, f32)>, v| Some(r.map_or((*v, *v), |(lo, hi)| (lo.min(*v), hi.max(*v)))));
        let drawn: Vec<(&Series, (f32, f32))> = series.iter().filter_map(|s| Some((s, range(s)?))).collect();
        if drawn.is_empty() {
            ui.add(egui::Label::new(RichText::new(none).font(regular(BODY)).color(pal().text3)).wrap());
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 2.0);
            for (s, (lo, hi)) in &drawn {
                legend(ui, s.color, &s.name, &if lo == hi { shown(*lo, unit, f) } else { format!("{} to {}", shown(*lo, unit, f), shown(*hi, unit, f)) });
            }
        });
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 130.0), Sense::hover());
        let said = format!("{title} over the session: {}", drawn.iter().map(|(s, (lo, hi))| format!("{} {} to {}", s.name, shown(*lo, unit, f), shown(*hi, unit, f))).collect::<Vec<_>>().join("; "));
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, &said));
        let plot = Rect::from_min_max(rect.left_top() + vec2(0.0, 6.0), rect.right_bottom() - vec2(0.0, 20.0));
        let p = ui.painter().with_clip_rect(rect);
        let (lo, hi) = drawn.iter().fold((f32::MAX, f32::MIN), |r, (_, (lo, hi))| (r.0.min(*lo), r.1.max(*hi)));
        // a flat line sits in the middle rather than on an edge
        let pad = ((hi - lo) * 0.12).max(hi.abs() * 0.01).max(0.5);
        let y = |v: f32| plot.bottom() - (v - (lo - pad)) / (hi - lo + 2.0 * pad) * plot.height();
        p.hline(plot.x_range(), plot.bottom().round() + 0.5, Stroke::new(1.0, pal().grid));
        for (s, _) in &drawn {
            let n = s.pts.len();
            let x = |i: usize| plot.left() + if n > 1 { i as f32 / (n - 1) as f32 } else { 0.5 } * plot.width();
            // a run of points is a line; a point with nothing either side of it is a dot
            let mut run: Vec<egui::Pos2> = Vec::new();
            for (i, v) in s.pts.iter().map(Some).chain([None]).enumerate() {
                if let Some(Some(v)) = v {
                    run.push(pos2(x(i), y(*v)));
                    continue;
                }
                if run.len() == 1 {
                    p.circle_filled(run[0], 2.0, s.color);
                } else if s.dashed {
                    p.extend(Shape::dashed_line(&run, Stroke::new(1.5, s.color), 5.0, 3.0));
                } else if run.len() > 1 {
                    p.add(Shape::line(run.clone(), Stroke::new(1.8, s.color)));
                }
                run.clear();
            }
        }
        p.text(pos2(plot.left(), plot.bottom() + 5.0), Align2::LEFT_TOP, "Start", regular(SMALL), pal().text3);
        p.text(pos2(plot.right(), plot.bottom() + 5.0), Align2::RIGHT_TOP, "End", regular(SMALL), pal().text3);
    });
}

/// How long each part was held back, and the thermal history's events that overlap the session: a click opens one
/// on the Thermal history page.
fn throttle_card(ui: &mut Ui, a: &Session, data: &Shared, env: &Env, acts: &mut Vec<Act>) {
    card(ui, |ui| {
        card_title(ui, icon::THERMOMETER, "Throttling", "");
        let (cpu, cpu_missing) = cpu_held(zone_only(env.windows, &a.held[0]));
        let mut rows = vec![(cpu, held_text(&a.held[0], a.secs(), cpu_missing)), ("Graphics card held back", held_text(&a.held[1], a.secs(), CANT_TELL))];
        if let Some(s) = a.thermal_s {
            rows.push(("Processor thermal throttling", format!("{} s, as the system itself counted", num(s, 1))));
        }
        // the answers are sentences: each under its label, wrapped, not cut off at the card's edge
        for (label, text) in &rows {
            ui.label(RichText::new(*label).font(medium(SMALL)).color(pal().text2));
            ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
            ui.add_space(4.0);
        }
        // read off once per sample, so "about"
        ui.add(egui::Label::new(RichText::new("Counted from what each part reported while the game ran, once per reading.").font(regular(SMALL)).color(pal().text3)).wrap());
        let h = &data.history;
        let during: Vec<&crate::history::Event> = h.live().chain(h.events.iter().rev()).filter(|e| e.start < a.end.max(a.start + 1) && e.start + e.secs.max(0.0) as u64 > a.start).collect();
        crate::pages::prefs::divider(ui);
        ui.label(RichText::new("Events in the thermal history during this session").font(semibold(SMALL)).color(pal().text3));
        if during.is_empty() {
            ui.label(RichText::new("None recorded.").font(regular(BODY)).color(pal().text2));
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for e in during.iter().take(20) {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
            let part = if e.device == crate::history::CPU { "Processor" } else { "Graphics card" };
            let reason = if e.detail.is_empty() { why::text(e.why) } else { e.detail.clone() };
            let text = format!("{part} · {reason} · {} · {}", span(e.secs.max(0.0) as u64), date(e.at, env.today));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, format!("{text}. Opens it in the thermal history.")));
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, pal().hover);
            }
            if focus_visible(&resp) {
                p.rect_stroke(rect.expand2(vec2(8.0, 0.0)), 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
            }
            cell(p, rect.left(), rect.width() - 28.0, rect.center().y, &text, regular(BODY), pal().text);
            p.text(pos2(rect.right(), rect.center().y), Align2::RIGHT_CENTER, icon::ARROW_SQUARE_OUT, regular(14.0), pal().text3);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open this event in the thermal history").clicked() {
                acts.push(Act::Event((e.start, e.device, e.thermal())));
            }
        }
        if during.len() > 20 {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("And {} more, on the Thermal history page.", during.len() - 20)).font(regular(SMALL)).color(pal().text3));
        }
    });
}

/// What the session ran on. A line Cinder didn't learn says so.
fn hardware_card(ui: &mut Ui, a: &Session) {
    card(ui, |ui| {
        card_title(ui, icon::CPU, "What it ran on", "");
        let known = |text: &str| if text.is_empty() { "Not recorded".to_string() } else { text.to_string() };
        let tune = |label: &str| if label.is_empty() { "Not recorded".to_string() } else if a.retuned { format!("{label} at the start, changed while playing") } else { label.to_string() };
        let moved = |n: Option<u64>| n.map_or("Not reported on this PC".to_string(), bytes);
        let rows = [
            ("Processor", known(&a.hw.cpu)),
            ("Graphics card", known(&a.hw.gpu)),
            ("Graphics driver", known(&a.hw.driver)),
            ("Graphics card firmware", known(&a.hw.vbios)),
            ("Motherboard", known(&a.hw.board)),
            ("BIOS", known(&a.hw.bios)),
            ("System", known(&a.hw.os)),
            ("Kernel", known(&a.hw.kernel)),
            ("Processor profile", tune(&a.labels[0])),
            ("Graphics tune", tune(&a.labels[1])),
            ("Display", known(&a.display)),
            ("Program", known(&a.exe)),
            ("Drive the game is on", if a.drive.is_empty() { "Not known".to_string() } else { a.drive.clone() }),
            ("Read from that drive", moved(a.read_bytes)),
            ("Written to that drive", moved(a.write_bytes)),
        ];
        crate::pages::kv_rows(ui, &rows);
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new("The drive's figures are everything read and written on it, by any program, from about 20 seconds into the session.").font(regular(SMALL)).color(pal().text3)).wrap());
    });
}

// ---------------------------------------------------------------- made-up state for tests and screenshots

/// Fills the Games page with made-up sessions for the page's tests and the screenshots (`sessions::demo`): two
/// games, Example Racing 4 running now, its newest finished session open in its history. `compare` also lays its
/// oldest session beside it (another driver, another tune). Nothing is read or saved.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, compare: bool) {
    let details = crate::sessions::demo(data);
    app.settings.games_record = true;
    let mut lib = app.lib.lock().unwrap();
    for (id, name) in [("example-racing-4", "Example Racing 4"), ("example-quest-ii", "Example Quest II")] {
        if lib.get(id).is_none() {
            lib.games.push(crate::games::Game { id: id.into(), name: name.into(), ..Default::default() });
        }
    }
    drop(lib);
    let racing: Vec<u64> = data.sessions.list.iter().rev().filter(|s| s.game == "example-racing-4").map(|s| s.id).collect();
    app.sessions_ui = SessionsUi { open: Some(racing[0]), compare: compare.then_some(*racing.last().unwrap()), ..Default::default() };
    *app.sessions_ui.details.lock().unwrap() = details.into_iter().map(|d| (d.id, Some(Ok(Arc::new(d))))).collect();
    app.games.open = Some("example-racing-4".into());
}

/// For the screenshots: the "Clear all sessions?" question, open.
#[cfg(test)]
pub fn demo_clear(app: &mut App) {
    app.sessions_ui.asking = Some(Ask::All);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Pos2;

    fn env(record: bool, fps: FpsWhy) -> Env {
        Env { record, fps, fps_allowed: false, fahrenheit: false, windows: false, seen: Vec::new(), now: crate::tune::unix_now(), today: crate::sys::local_time() }
    }

    /// Every text a view draws at this width (two passes: egui sizes things on the first), after checking that each
    /// one lies inside the card it is drawn in, and inside the window when it is in none.
    fn texts(ctx: &egui::Context, width: f32, mut draw: impl FnMut(&mut Ui)) -> Vec<String> {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), &mut draw).textures_delta.clear();
        let mut out = ctx.run_ui(input(), &mut draw);
        out.textures_delta.clear();
        let cards: Vec<Rect> = out.shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { Some(r) } else { None }).filter(|r| r.fill == pal().card && r.rect.width() > 200.0).map(|r| r.rect).collect();
        // a dialog floats over the page, behind it a shade over the whole window: what is drawn after that shade is
        // in the dialog, not in the card behind it
        let is_text = |s: &egui::epaint::ClippedShape| matches!(s.shape, Shape::Text(_));
        let shade = out.shapes.iter().rposition(|s| matches!(&s.shape, Shape::Rect(r) if r.rect.width() >= width && r.rect.height() >= 6000.0)).filter(|at| out.shapes[..*at].iter().any(is_text));
        let mut said = Vec::new();
        for (i, s) in out.shapes.iter().enumerate() {
            let Shape::Text(t) = &s.shape else { continue };
            let text = t.galley.text().to_string();
            if text.trim().is_empty() {
                continue;
            }
            // what a clip rectangle cuts off isn't drawn
            let r = t.visual_bounding_rect().intersect(s.clip_rect);
            match cards.iter().find(|c| c.contains(r.center())).filter(|_| shade.is_none_or(|at| i < at)) {
                Some(card) => assert!(card.shrink(PAD - 2.0).contains_rect(r), "at {width}: {text:?} at {r:?} leaves its card {card:?}"),
                None => assert!(r.left() >= 0.0 && r.right() <= width, "at {width}: {text:?} at {r:?} leaves the window"),
            }
            said.push(text);
        }
        assert!(cards.len() >= 2, "{} cards found", cards.len());
        said
    }

    fn has(texts: &[String], what: &str) -> bool {
        texts.iter().any(|t| t.contains(what))
    }

    /// A frame rate is drawn somewhere: a number before "FPS", not the words of a label.
    fn fps_figure(texts: &[String]) -> bool {
        texts.iter().any(|t| t.match_indices(" FPS").any(|(at, _)| t[..at].ends_with(|c: char| c.is_ascii_digit())))
    }

    #[test]
    fn words_for_times_sizes_and_differences() {
        assert_eq!([span(42), span(60), span(412), span(3600), span(5340)], ["42 s", "1 min", "6 min", "1 h", "1 h 29 min"]);
        let today = [2026, 12, 14, 9, 0, 0];
        assert_eq!(date([2026, 12, 14, 21, 4, 0], today), "Today 21:04");
        assert_eq!(date([2026, 12, 13, 7, 5, 0], today), "Yesterday 07:05");
        assert_eq!((date([2026, 11, 30, 0, 0, 0], today), date([2025, 12, 31, 23, 59, 0], today)), ("Nov 30 00:00".to_string(), "Dec 31, 2025 23:59".to_string()));
        assert_eq!((date([0; 6], today), date([2026, 13, 40, 99, 99, 0], today)), ("—".to_string(), "—".to_string()), "a made-up date isn't shown as one");
        assert_eq!((bytes(18_400_000_000), bytes(640_000_000), bytes(0)), ("18.4 GB".to_string(), "640 MB".to_string(), "0 MB".to_string()));
        assert_eq!((shown(118.4, Unit::Fps, false), shown(4650.0, Unit::Mhz, false), shown(71.0, Unit::Temp, true), shown(5340.0, Unit::Secs, false)), ("118 FPS".to_string(), "4.65 GHz".to_string(), "160 °F".to_string(), "1 h 29 min".to_string()));
        // a difference: signed, in the reading's unit, and a temperature's without the 32° of the scale
        assert_eq!((delta(70.0, 74.0, Unit::Temp, false), delta(70.0, 60.0, Unit::Temp, true), delta(118.0, 133.2, Unit::Fps, false)), ("+4 °C".to_string(), "−18 °F".to_string(), "+15.2 FPS".to_string()));
        assert_eq!((delta(96.0, 96.2, Unit::Pct, false), delta(4650.0, 4500.0, Unit::Mhz, false)), ("No difference".to_string(), "−150 MHz".to_string()));
    }

    #[test]
    fn nothing_missing_reads_as_zero() {
        // no frames: every frame-rate line says so, and the reason is the session's own
        assert!(fps_lines(None).iter().all(|l| l.value.is_none() && l.missing == "Not recorded"));
        assert_eq!(fps_missing(FpsWhy::Linux), "FPS not recorded: frame rates weren't set up yet.");
        let of = |game: &str| Session { game: game.into(), fps_why: FpsWhy::Ran, ..Default::default() };
        assert!(no_fps(&of("epic:x"), &env(true, FpsWhy::Ran)).contains("only games started by Steam") && no_fps(&of("steam:1"), &env(true, FpsWhy::Ran)).contains("saw no frames"));
        assert!(no_fps(&of("epic:x"), &Env { windows: true, ..env(true, FpsWhy::Ran) }).contains("saw no frames"));
        assert!(fps_missing(FpsWhy::Failed(1450)).contains("code 1450") && fps_missing(FpsWhy::Unknown) == "FPS not recorded.");
        // some frames, too few for the lows
        let few = FpsStats { frames: 150, avg: 60.0, p50_ms: 16.6, p95_ms: 18.0, p99_ms: 20.0, p999_ms: 21.0, ..Default::default() };
        let lines = fps_lines(Some(few));
        assert_eq!((lines[0].value, lines[1].value, lines[1].missing, lines[2].missing), (Some(60.0), None, "Too few frames", "Too few frames"));
        // a reading the PC never reported, and a part that doesn't say when it is held back
        let s = Session { stats: [("gpu_temp".to_string(), crate::sessions::Stat { min: 60.0, avg: 68.0, max: 74.0, n: 9 })].into(), held: [Held { can: why::THERMAL | why::POWER, why: why::POWER, secs: Some(90.0), ..Default::default() }, Held::default()], start: 1000, end: 1600, ..Default::default() };
        let lines: Vec<Line> = reading_lines(&s).into_iter().chain(held_lines(&s, false)).collect();
        let line = |label: &str| lines.iter().find(|l| l.label == label).unwrap();
        assert_eq!((line("Graphics card temperature, peak").value, line("Graphics card power, average").value, line("Graphics card power, average").missing), (Some(74.0), None, "Not reported"));
        assert_eq!((line("Processor held back").value, line("Graphics card held back").value, line("Graphics card held back").missing), (Some(90.0), None, "Can't be told on this PC"));
        assert_eq!(held_text(&s.held[0], s.secs(), CANT_TELL), "About 1 min (15% of the session): power limit");
        // read for half of the session only (another card was shown for the rest): the share is of that half
        assert_eq!(held_text(&Held { of: 300.0, ..s.held[0] }, s.secs(), CANT_TELL), "About 1 min (30% of the time with readings): power limit");
        assert_eq!(held_text(&Held { of: 590.0, ..s.held[0] }, s.secs(), CANT_TELL), "About 1 min (15% of the session): power limit");
        assert_eq!(held_text(&s.held[1], s.secs(), CANT_TELL), "Can't be told on this PC");
        assert_eq!(held_text(&Held { can: why::THERMAL, why: 0, secs: Some(0.0), ..Default::default() }, 600, CANT_TELL), "None of: temperature (the reasons this PC reports)");
        // Windows knows only that a thermal zone of the PC limited, which may not be the processor's doing: the time
        // is filed under the zone, and a session without any says "not reported", not that the PC can't tell
        let zone = Session { held: [Held { can: why::THERMAL | why::CURRENT, why: why::THERMAL, secs: Some(40.0), ..Default::default() }, Held::default()], start: 1000, end: 1400, ..Default::default() };
        let cpu = |s: &Session, windows| held_lines(s, windows).into_iter().next().map(|l| (l.label, l.value, l.missing)).unwrap();
        assert_eq!((cpu(&zone, true), cpu(&Session::default(), true)), (("Limited by a thermal zone of this PC", Some(40.0), "Not reported"), ("Limited by a thermal zone of this PC", None, "Not reported")));
        assert_eq!((cpu(&zone, false).0, held_lines(&zone, true)[1].label), ("Processor held back", "Graphics card held back"));
        // with Windows' hardware service the reasons are the processor's own: a power limit is one no zone reports
        let own = Session { held: [Held { can: why::THERMAL | why::POWER, ..zone.held[0] }, Held::default()], ..zone.clone() };
        assert_eq!(cpu(&own, true), ("Processor held back", Some(40.0), "Can't be told on this PC"));
        assert_eq!((cpu_held(true), cpu_held(false)), (("Limited by a thermal zone of this PC", "Not reported"), ("Processor held back", "Can't be told on this PC")));
        assert_eq!(held_text(&zone.held[0], zone.secs(), cpu_held(true).1), "About 40 s (10% of the session): temperature");
        // held back in the one reading that had it: not "none of"
        assert_eq!(held_text(&Held { can: why::THERMAL, why: why::THERMAL, secs: Some(0.0), ..Default::default() }, 600, CANT_TELL), "About 0 s (0% of the session): temperature");
        // a card that reports its fan as a share of full speed only (NVIDIA): that is what the session has
        let fan = |stats: &[(&str, f32)]| {
            let s = Session { stats: stats.iter().map(|(k, max)| (k.to_string(), crate::sessions::Stat { min: 0.0, avg: *max / 2.0, max: *max, n: 9 })).collect(), ..Default::default() };
            reading_lines(&s).into_iter().find(|l| l.label == "Graphics card fan, peak").map(|l| (l.value, l.unit == Unit::Pct)).unwrap()
        };
        assert_eq!((fan(&[("gpu_fan_pct", 58.0)]), fan(&[("gpu_fan", 1650.0), ("gpu_fan_pct", 58.0)]), fan(&[])), ((Some(58.0), true), (Some(1650.0), false), (None, false)));
        // a zero filed without the reasons it covers isn't "none"
        assert_eq!(held_text(&Held { can: 0, why: 0, secs: Some(0.0), ..Default::default() }, 600, CANT_TELL), "Can't be told on this PC");
    }

    #[test]
    fn what_changed_between_two_sessions() {
        let hw = |driver: &str, kernel: &str| crate::sessions::Hw { cpu: "Example CPU".into(), gpu: "Example GPU".into(), driver: driver.into(), kernel: kernel.into(), ..Default::default() };
        let a = Session { hw: hw("example 1.0", "6.1"), labels: ["Balanced".into(), "Stock".into()], ..Default::default() };
        let b = Session { hw: hw("example 1.1", "6.1"), labels: ["Balanced".into(), "Quiet".into()], display: "2560×1440 @ 165 Hz".into(), ..Default::default() };
        // the driver and the tune differ; the display is known for one only, so nothing is said about it
        assert_eq!(changes(&a, &b), ["Graphics driver: example 1.0 → example 1.1", "Graphics tune: Stock → Quiet"]);
        assert!(changes(&a, &a).is_empty());
        let same = "Same hardware, driver, system and tune in both sessions";
        assert!(unchanged(&a, &Session { labels: ["Stock".into(), "Stock".into()], ..Default::default() }).contains("can't be told"), "Balanced is a name that can be saved over");

        // two unsaved graphics tunes are both called "Tuned", and a preset saved over keeps its name: told apart by
        // their settings
        let on = |cpu: &str, gpu: &str, tune_ids| Session { labels: [cpu.into(), gpu.into()], tune_ids, ..Default::default() };
        let (first, second) = (on("Balanced", "Tuned", [1, 2]), on("Balanced", "Tuned", [1, 3]));
        assert_eq!(changes(&first, &second), ["Graphics tune: Tuned in both, with different settings"]);
        assert_eq!(changes(&first, &on("Balanced", "Tuned", [4, 2])), ["Processor profile: Balanced in both, with different settings"]);
        // the same settings are the same tune, also when they were saved under a name in between
        assert!(changes(&first, &on("Balanced", "Quiet", [1, 2])).is_empty() && unchanged(&first, &on("Balanced", "Quiet", [1, 2])).starts_with(same));
        // sessions of an older Cinder kept the name alone: two names are two tunes, one name says nothing for sure
        let old = |gpu: &str| on("Stock", gpu, [0; 2]);
        assert_eq!(changes(&old("Stock"), &old("Quiet")), ["Graphics tune: Stock → Quiet"]);
        assert!(changes(&old("Tuned"), &old("Tuned")).is_empty() && unchanged(&old("Tuned"), &old("Tuned")).contains("Whether the tune was the same can't be told"));
        assert!(unchanged(&old("Stock"), &old("Stock")).starts_with(same));
        // one that was changed halfway wasn't the same tune, whatever it started with
        let retuned = Session { retuned: true, ..first.clone() };
        assert!(!unchanged(&first, &retuned).contains("tune"));
    }

    #[test]
    fn the_list_sorts_and_filters() {
        let s = |id: u64, game: &str, start: u64, secs: u64, fps: Option<f32>, cut_short| Session { id, game: game.into(), name: format!("Example {game}"), start, end: start + secs, fps: fps.map(|avg| FpsStats { frames: 9, avg, ..Default::default() }), cut_short, ..Default::default() };
        let now = 10_000_000;
        let list = [s(1, "b", now - 40 * 86400, 600, Some(90.0), false), s(2, "a", now - 3 * 86400, 7200, None, true), s(3, "b", now - 3600, 1800, Some(140.0), false), s(4, "a", now - 60, 30, None, false)];
        let ids = |state: &SessionsUi| listed(&list, state, now).iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(&SessionsUi::default()), [4, 3, 2, 1], "newest first");
        assert_eq!(ids(&SessionsUi { sort: 1, ..Default::default() }), [2, 3, 1, 4], "longest first");
        assert_eq!(ids(&SessionsUi { sort: 2, ..Default::default() }), [4, 2, 3, 1], "by game, each game's newest first");
        assert_eq!(ids(&SessionsUi { sort: 3, ..Default::default() }), [3, 1, 4, 2], "fastest first; the ones without frame rates last");
        assert_eq!(ids(&SessionsUi { range: 2, ..Default::default() }), [4, 3, 2]);
        assert_eq!(ids(&SessionsUi { range: 3, ..Default::default() }), [4, 3]);
        assert_eq!(ids(&SessionsUi { of_game: Some("a".into()), ..Default::default() }), [4, 2]);
        assert_eq!(ids(&SessionsUi { with_fps: true, ..Default::default() }), [3, 1]);
        assert_eq!(ids(&SessionsUi { cut_short: true, ..Default::default() }), [2]);
        assert!(ids(&SessionsUi { cut_short: true, with_fps: true, ..Default::default() }).is_empty());
    }

    #[test]
    fn the_sessions_tab_draws_every_state() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        for width in [1100.0, 1000.0, 600.0] {
            let tab = |state: &mut SessionsUi, data: &mut Shared, env: &Env| texts(&ctx, width, |ui| _ = page(state, ui, data, env));
            // recording off, nothing recorded: said, with where to turn it on; no "playing now", nothing to add
            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            let t = tab(&mut state, &mut data, &env(false, FpsWhy::Linux));
            assert!(has(&t, "Game sessions aren't being recorded. Turn on Game sessions in Settings, under History and recording, to keep") && has(&t, "No sessions recorded.") && has(&t, "only while Cinder is running"), "{width}: {t:?}");
            // closing Cinder writes the running game down as it stands; only a crash or a kill loses its last minute
            assert!(has(&t, "when Cinder is closed is kept up to that moment") && has(&t, "the last minute at most is lost") && !has(&t, "kept up to its last minute"), "{width}: {t:?}");
            assert!(!has(&t, "Playing now") && !has(&t, "isn't recognized") && !has(&t, "0 FPS"), "{width}: {t:?}");
            // …and nothing about frame rates, whatever the counter last said: the card would say sessions are recorded
            for why in [FpsWhy::Denied, FpsWhy::Ran, FpsWhy::Waiting, FpsWhy::Failed(1450)] {
                let t = tab(&mut state, &mut data, &env(false, why));
                assert!(has(&t, "aren't being recorded. Turn on"), "{width}: {t:?}");
                assert!(!["Sessions are being recorded", "Frame rates are recorded", "sessions are recorded without", "Allow FPS"].iter().any(|s| has(&t, s)), "{width}: {t:?}");
            }
            // on, nothing yet, on Linux: the empty state says when a session starts, and why there are no frame rates
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Linux));
            assert!(has(&t, "No sessions recorded yet. One starts once a game in the library has been running for 15 seconds") && has(&t, "No game from the library is running.") && has(&t, "Frame rates need a one-time setup") && has(&t, "Set up FPS"), "{width}: {t:?}");
            assert!(!has(&t, "aren't being recorded. Turn on") && !has(&t, "Allow FPS"), "{width}: {t:?}");
            // set up, before and after the restart it takes
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Waiting));
            assert!(has(&t, "Restart the PC once") && !has(&t, "Windows") && !has(&t, "Set up FPS"), "{width}: {t:?}");
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "as its overlay notes them") && !has(&t, "Windows"), "{width}: {t:?}");
            // Windows, not allowed yet: the one-time permission, with its button; allowed but not signed in again; refused
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Denied));
            assert!(has(&t, "Frame rates need a one-time permission") && has(&t, "Allow FPS…") && has(&t, "Performance Log Users") && has(&t, "until you take it out, also after uninstalling Cinder."), "{width}: {t:?}");
            let t = tab(&mut state, &mut data, &Env { fps_allowed: true, ..env(true, FpsWhy::Denied) });
            assert!(has(&t, "FPS is allowed. Sign out of Windows and back in") && !has(&t, "Allow FPS…"), "{width}: {t:?}");
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Failed(1450))), "Windows refused to count frames (code 1450)"));
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Off)), "Settings → Frame rates in game sessions is off"));
            assert!(has(&tab(&mut state, &mut data, &Env { windows: true, ..env(true, FpsWhy::Ran) }), "Windows' own record of every frame"));
            // files that couldn't be read or written are said at the top
            data.sessions.load_error = Some("The list of saved game sessions couldn't be read (it was damaged) and is left out.".into());
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Linux)), "couldn't be read (it was damaged)"));

            // two games' sessions, one running now
            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            // as Linux records them before FPS is set up: the picture shows no frame rate
            crate::sessions::demo_on(&mut data, false);
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Linux));
            assert!(has(&t, "Frame rates need a one-time setup") && has(&t, "7 sessions") && has(&t, "Not recorded"), "{width}: {t:?}");
            assert!(!fps_figure(&t) && !t.iter().any(|t| t == "0"), "{width}: {t:?}");
            state.with_fps = true;
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Linux)), "No sessions match these filters."));
            // as Windows records them once it counts frames
            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            crate::sessions::demo_on(&mut data, true);
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "7 sessions") && has(&t, "Example Racing 4") && has(&t, "Example Quest II") && has(&t, "Playing now") && has(&t, "for 40 min") && has(&t, "Average FPS so far") && has(&t, ", cut short") && has(&t, "Yesterday"), "{width}: {t:?}");
            // the running game's readings this second; the ones this PC doesn't have say so
            assert!(has(&t, "97%") && has(&t, "311 W") && !has(&t, "Not reported"), "{width}: {t:?}");
            data.now.v[m::GPU_W] = f32::NAN;
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Ran)), "Not reported"));
            // sessions without frame rates say so: never a zero
            assert!(has(&t, "Not recorded"), "{width}: {t:?}");
            assert!(!has(&t, "0 FPS") && !t.iter().any(|t| t == "0"), "{width}: {t:?}");
            // filters
            state.with_fps = true;
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "4 sessions") && !has(&t, ", cut short"), "{width}: {t:?}");
            (state.with_fps, state.cut_short) = (false, true);
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Ran)), "1 session"));
            state.range = 3;
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Ran)), "No sessions match these filters."));
            (state.range, state.cut_short) = (0, false);

            // a game that isn't recognized: the running programs, once asked for
            assert!(has(&t, "A game that isn't recognized") && has(&t, "Show running programs"));
            state.adding = true;
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "No programs to show yet"), "{width}: {t:?}");
            let seen = (0..15).map(|i| Seen { pid: 100 + i, name: format!("example-program-{i}"), exe: Some(format!("/home/alex/Games/Example Program {i}/a/rather/long/folder/name/example-program-{i}").into()) }).collect();
            let t = tab(&mut state, &mut data, &Env { seen, ..env(true, FpsWhy::Ran) });
            assert!(has(&t, "example-pro") && has(&t, "/home/alex/Games/Example") && has(&t, "Add") && has(&t, "3 more: type part of the program's name"), "{width}: {t:?}");

            // clearing asks first, and changes nothing by being asked
            state.asking = Some(Ask::All);
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "Clear all sessions?") && has(&t, "all 7 recorded sessions") && has(&t, "can't be undone") && has(&t, "being recorded right now stays"), "{width}: {t:?}");
            assert!(state.asking.is_some() && data.sessions.list.len() == 7);

            // the game the list is filtered by loses its history: the list goes back to every game's, as its box says
            (state.asking, state.of_game) = (None, Some("example-quest-ii".into()));
            assert!(has(&tab(&mut state, &mut data, &env(true, FpsWhy::Ran)), "3 sessions"));
            data.sessions.forget(|s| s.game == "example-quest-ii");
            let t = tab(&mut state, &mut data, &env(true, FpsWhy::Ran));
            assert!(has(&t, "All games") && has(&t, "4 sessions") && !has(&t, "No sessions match these filters."), "{width}: {t:?}");
        }
    }

    #[test]
    fn a_games_history_draws_every_state() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        for width in [1100.0, 1000.0, 600.0] {
            let view = |state: &mut SessionsUi, data: &mut Shared, env: &Env, id: &str, name: Option<&str>| texts(&ctx, width, |ui| _ = game_page(state, ui, data, env, id, name, &Default::default()));
            // a game with nothing recorded, and one the library no longer has
            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            let t = view(&mut state, &mut data, &env(true, FpsWhy::Linux), "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Example Racing 4") && has(&t, "None recorded") && has(&t, "No session kept") && has(&t, "only the newest 500 sessions of all games are kept") && has(&t, "No sessions recorded for this game yet"), "{width}: {t:?}");
            let t = view(&mut state, &mut data, &env(false, FpsWhy::Linux), "gone", None);
            assert!(has(&t, "no longer in the library") && has(&t, "aren't being recorded") && has(&t, "No sessions recorded for this game."), "{width}: {t:?}");

            // its sessions, the one running first; nothing is open until one is picked
            // as Linux records it: the reason in place of every frame-rate figure and graph, and the rest whole
            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            let details = crate::sessions::demo_on(&mut data, false);
            state.open = data.sessions.list.iter().rev().find(|s| s.game == "example-racing-4").map(|s| s.id);
            *state.details.lock().unwrap() = details.into_iter().map(|d| (d.id, Some(Ok(Arc::new(d))))).collect();
            let t = view(&mut state, &mut data, &env(true, FpsWhy::Linux), "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "FPS not recorded: frame rates weren't set up") && has(&t, "Averages and peaks") && has(&t, "Throttling") && !has(&t, "from 6,000 frames") && !fps_figure(&t), "{width}: {t:?}");

            let (mut state, mut data) = (SessionsUi::default(), Shared::default());
            let details = crate::sessions::demo_on(&mut data, true);
            let racing: Vec<Session> = data.sessions.list.iter().rev().filter(|s| s.game == "example-racing-4").cloned().collect();
            let on = env(true, FpsWhy::Ran);
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Playing now") && has(&t, "so far") && has(&t, "Sessions") && has(&t, "5") && has(&t, "Now") && !has(&t, "Frame rate"), "{width}: {t:?}");
            assert_eq!(has(&t, "Quiet undervolt"), width >= 1000.0, "the tune's column shows where there's room");

            // a finished session whose graphs are still being read, then one whose file is damaged
            state.open = Some(racing[0].id);
            state.details.lock().unwrap().insert(racing[0].id, None);
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Loading this session's graphs…") && has(&t, "Average FPS") && has(&t, "1% low"), "{width}: {t:?}");
            state.details.lock().unwrap().insert(racing[0].id, Some(Err("it was damaged".into())));
            assert!(has(&view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4")), "graphs couldn't be read (it was damaged). Its figures above are whole."));
            // (without files to read them from, as here, that is said too)
            state.details.lock().unwrap().clear();
            assert!(has(&view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4")), "couldn't be read (it wasn't saved)"));

            // one that closed a moment ago: its graphs come from memory, not from a file that is still being written
            data.sessions.last = details.iter().find(|d| d.id == racing[0].id).cloned().map(Arc::new);
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Hotspot") && !has(&t, "couldn't be read") && state.details.lock().unwrap().is_empty(), "{width}: {t:?}");
            data.sessions.last = None;

            // the session whole: figures, frame rates, every graph, throttling, what it ran on
            *state.details.lock().unwrap() = details.iter().cloned().map(|d| (d.id, Some(Ok(Arc::new(d))))).collect();
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            for what in ["Frame rate", "from 6,000 frames", "0.1% low", "Frame time, 99.9th percentile", "Averages and peaks", "Graphics card hotspot, peak", "Busiest core's usage, average", "Processor's hottest core or die, peak", "Each thread's usage", "20 threads, in the system's order. The busiest: thread 0, ", "Usage", "Temperature", "Power", "Clock", "Memory", "Hotspot", "Start", "End", "Throttling", "None of: temperature, power limit (the reasons this PC reports)", "None recorded.", "What it ran on", "Example Radeon RX 7900 XTX", "amdgpu 6.18", "Quiet undervolt", "3840×2160 @ 144 Hz", "Example SSD 2TB", "GB", "aren't counted as frames. Counted from about 20 seconds into the session.", "by any program, from about 20 seconds into the session.", "Compare with", "Delete this session"] {
                assert!(has(&t, what), "{width}: no {what:?} in {t:?}");
            }
            assert!(!has(&t, "Not reported") && !has(&t, "Not recorded") && !has(&t, "Cut short") && !has(&t, "hollow"), "{width}: {t:?}");
            // an event in the thermal history that overlaps the session is listed, and names its part
            let s = racing[0].clone();
            data.history.events.push(crate::history::Event { device: crate::history::GPU, start: s.start + 60, at: s.when, secs: 42.0, why: why::THERMAL, ..Default::default() });
            data.history.events.push(crate::history::Event { device: crate::history::CPU, start: s.end + 600, at: s.when, secs: 42.0, why: why::POWER, ..Default::default() });
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Graphics card · Temperature · 42 s") && !has(&t, "Processor · Power limit"), "{width}: {t:?}");

            // a session of a PC that reported little, without frame rates, cut short: every gap is said in words
            let bare = Session { id: 5, game: "example-bare".into(), name: "Example Bare".into(), start: s.start, end: s.start + 900, when: s.when, cut_short: true, fps_why: FpsWhy::Linux, stats: [("cpu_use".to_string(), crate::sessions::Stat { min: 10.0, avg: 30.0, max: 60.0, n: 5 })].into(), ..Default::default() };
            data.sessions.list.push(bare);
            state.details.lock().unwrap().insert(5, Some(Ok(Arc::new(Detail { id: 5, step: 1, traces: [("cpu_use".to_string(), vec![Some(10.0), None, Some(60.0), Some(30.0)])].into(), ..Default::default() }))));
            state.open = Some(5);
            // recorded by Windows: what held the processor back is a thermal zone's word, and it says so
            let t = view(&mut state, &mut data, &Env { windows: true, ..env(true, FpsWhy::Ran) }, "example-bare", Some("Example Bare"));
            assert!(has(&t, "Limited by a thermal zone of this PC") && !has(&t, "Processor held back") && has(&t, "Graphics card held back"), "{width}: {t:?}");
            let t = view(&mut state, &mut data, &on, "example-bare", Some("Example Bare"));
            for what in ["Cut short: Cinder stopped while the game was running", "FPS not recorded: frame rates weren't set up", "Not reported", "Can't be told on this PC", "Not reported during this session.", "Not recorded", "Not known", "Not reported on this PC", "This game has no other session to compare with yet.", "Processor held back"] {
                assert!(has(&t, what), "{width}: no {what:?} in {t:?}");
            }
            // a PC that reports no per-thread usage has no card for it; one whose thread went silent says so, never 0%
            assert!(!has(&t, "Each thread's usage"), "{width}: {t:?}");
            data.sessions.list.last_mut().unwrap().cores = vec![Some(31.0), None, Some(64.4), Some(12.0)];
            let t = view(&mut state, &mut data, &on, "example-bare", Some("Example Bare"));
            assert!(has(&t, "4 threads, in the system's order. The busiest: thread 2, 64% on average. The hollow bar is a thread that reported nothing."), "{width}: {t:?}");
            assert!(!has(&t, "0 FPS") && !has(&t, "0 °C") && !has(&t, "0 W") && !has(&t, "0 MB"), "nothing missing is shown as zero: {t:?}");

            // two sessions side by side: figures with their differences, what changed, both lines in each graph
            (state.open, state.compare) = (Some(racing[0].id), Some(racing[3].id));
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            for what in ["Side by side", "What changed between them", "Graphics driver: amdgpu 6.17 → amdgpu 6.18", "Kernel: 6.17.4-example → 6.18.2-example", "Graphics tune: Stock → Quiet undervolt", "Lasted", "Average FPS", "Graphics card hotspot, peak", "FPS, first", "FPS, second", "Solid: the session of"] {
                assert!(has(&t, what), "{width}: no {what:?} in {t:?}");
            }
            assert_eq!(has(&t, "Difference") && has(&t, "−14 °C") && t.iter().any(|t| t.starts_with('+') && t.ends_with("FPS")), width >= 700.0, "{width}: {t:?}");
            assert_eq!(has(&t, "Widen the window to see the difference column."), width < 700.0);
            assert!(!has(&t, "Throttling") && !has(&t, "What it ran on"), "the comparison takes the single session's cards' place");
            // against a session without frame rates (another game's): no difference is made up for what one lacks
            (state.any_game, state.compare) = (true, data.sessions.list.iter().find(|s| s.game == "example-quest-ii").map(|s| s.id));
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Example Quest II") && has(&t, "Not recorded") && (width < 700.0 || t.iter().any(|t| t == "—")), "{width}: {t:?}");
            assert!(!t.iter().any(|t| t.contains("FPS") && (t.starts_with('+') || t.starts_with('−'))), "no FPS difference without both: {t:?}");

            // deleting asks first
            state.asking = Some(Ask::One(racing[0].id));
            let t = view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4"));
            assert!(has(&t, "Delete this session?") && has(&t, "can't be undone"), "{width}: {t:?}");
            state.asking = Some(Ask::Game("example-racing-4".into(), "Example Racing 4".into()));
            assert!(has(&view(&mut state, &mut data, &on, "example-racing-4", Some("Example Racing 4")), "Clear Example Racing 4's history?"));
            assert_eq!(data.sessions.list.len(), 8, "asking changes nothing");
        }
    }

    /// One frame of a page in a window 800 px high that scrolls: what it asks for, and its texts with their places.
    fn scrolled(ctx: &egui::Context, events: Vec<egui::Event>, mut draw: impl FnMut(&mut Ui) -> Vec<Act>) -> (Vec<Act>, Vec<(String, Rect)>) {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 800.0))), events, ..Default::default() };
        let mut acts = Vec::new();
        let mut out = ctx.run_ui(input, |ui| _ = egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| acts.extend(draw(ui))));
        out.textures_delta.clear();
        (acts, out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect())
    }

    #[test]
    fn a_session_opens_under_its_own_row() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // years of playing: 300 sessions of one game
        let mut data = Shared::default();
        let now = crate::tune::unix_now();
        data.sessions.list = (1..=300).map(|n| Session { id: n, game: "example".into(), name: "Example".into(), start: now - 400_000 + n * 1000, end: now - 400_000 + n * 1000 + n * 60, when: [2026, 1, 1, 1, 1, 0], ..Default::default() }).collect();
        let top = crate::pages::games::Top { known: true, starts: true, ..Default::default() };
        let on = env(true, FpsWhy::Ran);
        for tab in [false, true] {
            let mut state = SessionsUi::default();
            let mut go = |state: &mut SessionsUi, events| scrolled(&ctx, events, |ui| if tab { page(state, ui, &mut data, &on) } else { game_page(state, ui, &mut data, &on, "example", Some("Example"), &top) });
            let click = |at: Pos2| [true, false].map(|pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            let place = |t: &[(String, Rect)], what: &str| t.iter().find(|(s, _)| s == what).map(|(_, r)| *r);
            let mut settle = |state: &mut SessionsUi, go: &mut dyn FnMut(&mut SessionsUi, Vec<egui::Event>) -> (Vec<Act>, Vec<(String, Rect)>)| (0..90).map(|_| go(state, Vec::new())).last().unwrap().1;
            settle(&mut state, &mut go);
            // far down the list
            state.reveal = Some(150);
            let t = settle(&mut state, &mut go);
            let (row, next) = (place(&t, &span(150 * 60)).unwrap(), place(&t, &span(149 * 60)).unwrap());
            assert!((0.0..760.0).contains(&row.top()) && (next.top() - row.top() - 42.0).abs() < 1.0, "{tab}: {row:?} {next:?}");
            for e in click(row.center()) {
                go(&mut state, vec![egui::Event::PointerMoved(row.center()), e]);
            }
            assert_eq!(state.open, Some(150));
            let t = settle(&mut state, &mut go);
            let (row, under) = (place(&t, &span(150 * 60)).unwrap(), place(&t, "Compare with").unwrap());
            assert!(under.top() > row.bottom() && under.top() - row.bottom() < 60.0 && (0.0..780.0).contains(&under.top()), "{tab}: right under its row: {row:?} {under:?}");
            assert!(place(&t, &span(149 * 60)).is_none_or(|next| next.top() > under.bottom() + 500.0), "{tab}: the next row is below it all");
            // another one further down, with this one open above it: its row stays in sight as the first folds up
            (state.open, state.reveal) = (Some(100), Some(100));
            let t = settle(&mut state, &mut go);
            let row = place(&t, &span(100 * 60)).unwrap();
            assert!((0.0..400.0).contains(&row.top()), "{tab}: {row:?}");
            // and the way to fold it up from its end is back at its row
            let end = (0..400).find_map(|_| {
                let t = go(&mut state, vec![egui::Event::PointerMoved(pos2(500.0, 400.0)), egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -60.0), phase: egui::TouchPhase::Move, modifiers: Default::default(), source: egui::MouseWheelSource::Unknown }]).1;
                place(&t, "Close this session").filter(|r| r.top() < 600.0)
            });
            assert!(end.is_some(), "{tab}");
            let at = place(&settle(&mut state, &mut go), "Close this session").unwrap().center();
            for e in click(at) {
                go(&mut state, vec![egui::Event::PointerMoved(at), e]);
            }
            assert_eq!(state.open, None);
            let row = place(&settle(&mut state, &mut go), &span(100 * 60)).unwrap();
            assert!((0.0..760.0).contains(&row.top()), "{tab}: {row:?}");
            assert_eq!(state.reveal, None);
            // the keyboard is on that row, and stays on a row while one above it opens or closes
            let focused = || ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.rect);
            assert!(focused().is_some_and(|r| r.contains(row.center())), "{tab}: {:?} {row:?}", focused());
            state.open = Some(102);
            let row = place(&settle(&mut state, &mut go), &span(100 * 60));
            assert!(row.is_none_or(|row| focused().is_some_and(|r| r.contains(row.center()))), "{tab}");
        }
    }

    #[test]
    fn back_in_the_tab_the_open_session_is_in_view() {
        let mut data = Shared::default();
        crate::sessions::demo_on(&mut data, true);
        let (live, past) = (data.sessions.open[0].s.id, data.sessions.list[0].id);
        let mut state = SessionsUi { open: Some(past), ..Default::default() };
        state.back(&data);
        assert_eq!((state.open, state.reveal), (Some(past), Some(past)));
        // (the one being recorded would unfold by itself once it ends)
        state.open = Some(live);
        state.back(&data);
        assert_eq!((state.open, state.reveal), (None, None));
    }

    #[test]
    fn a_games_page_has_its_cover_and_play() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (mut state, mut data, on) = (SessionsUi::default(), Shared::default(), env(true, FpsWhy::Ran));
        let ready = crate::pages::games::Top { known: true, starts: true, ..Default::default() };
        let mut draw = |top: &crate::pages::games::Top, events| scrolled(&ctx, events, |ui| game_page(&mut state, ui, &mut data, &on, "example", Some("Example"), top));
        let at = draw(&ready, Vec::new()).1.iter().find(|t| t.0 == "Play").unwrap().1.center();
        let events = |pressed| vec![egui::Event::PointerMoved(at), egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
        draw(&ready, events(true));
        let (acts, t) = draw(&ready, events(false));
        assert!(matches!(&acts[..], [Act::Play(id)] if id == "example"));
        for what in ["Time played", "Sessions", "Last played"] {
            assert!(t.iter().any(|t| t.0 == what), "{t:?}");
        }
        let says = |t: Vec<(String, Rect)>, what: &str| t.iter().any(|t| t.0.contains(what));
        assert!(says(draw(&crate::pages::games::Top { starting: true, ..ready }, Vec::new()).1, "Starting…"));
        assert!(says(draw(&crate::pages::games::Top { known: true, ..Default::default() }, Vec::new()).1, "doesn't know how to start"));
        assert!(!says(draw(&Default::default(), Vec::new()).1, "to start"), "a game the library no longer has");
    }

    #[test]
    fn the_demo_fills_the_real_page() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, true);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 6000.0))), ..Default::default() };
        ctx.run_ui(input(), |ui| crate::pages::games_page(&mut app, ui, &mut data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| crate::pages::games_page(&mut app, ui, &mut data));
        out.textures_delta.clear();
        let t: Vec<String> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect();
        assert!(has(&t, "Back to Games") && has(&t, "Example Racing 4") && has(&t, "Side by side") && has(&t, "Graphics card, second"), "{t:?}");
        // the fixture is this system's: frame rates where it records them, none where it says it doesn't
        assert_eq!(has(&t, "FPS, second"), cfg!(windows), "{t:?}");
        // the title bar's button for this view
        ctx.run_ui(input(), |ui| header_actions(&mut app, ui, &mut data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| header_actions(&mut app, ui, &mut data));
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == "Clear this game's history")));
        assert!(app.sessions_ui.asking.is_none(), "drawing the button asks nothing");
    }

    #[test]
    fn an_added_program_is_named_after_its_folder() {
        let dir = crate::tune::TestDir::new("sessions-add");
        let exe = dir.join("Example Quest/Binaries/Win64/Quest-Win64-Shipping.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut act = vec![Act::Add(Seen { pid: 1, name: "Quest-Win64-Shipping.exe".into(), exe: Some(exe) })];
        // once: egui draws the first frame twice where the desktop says light or dark, and a second `run` would make
        // a toast of an answer that's already in
        let once = |ui: &mut Ui| {
            if !act.is_empty() {
                run(&mut app, ui, std::mem::take(&mut act));
            }
        };
        ctx.run_ui(Default::default(), once).textures_delta.clear();
        let added = app.sessions_ui.added.clone();
        let began = std::time::Instant::now();
        let id = loop {
            let answer = added.lock().unwrap().take();
            if let Some(answer) = answer {
                break answer.unwrap();
            }
            assert!(began.elapsed().as_secs() < 20, "no answer");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(app.lib.lock().unwrap().get(&id).unwrap().name, "Example Quest");
    }

    #[test]
    fn adding_a_program_always_gets_an_answer() {
        let slot = Arc::new(Mutex::new(None));
        // the thread that checks the program was never started, so the closure that holds the answer is dropped
        // uncalled (`games::add` only logs it): the user is told
        let answer = Answer(slot.clone(), egui::Context::default(), None);
        drop(move |done| answer.give(done));
        assert_eq!(slot.lock().unwrap().take(), Some(Err("Cinder couldn't start a thread to add it.".to_string())));
        // one that was given stays as it was given
        Answer(slot.clone(), egui::Context::default(), None).give(Ok("example-game".into()));
        assert_eq!(slot.lock().unwrap().take(), Some(Ok("example-game".to_string())));
    }
}
