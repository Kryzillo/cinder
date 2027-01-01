//! The Health page's Performance part: whether games, the cooling and the drives do worse than in this PC's own earlier
//! sessions (degrade.rs has the rules). It says what the sessions show, how sure that is and what changed along with it;
//! never that a part is failing, and never that nothing is wrong where nothing was recorded.

use super::prefs::{divider, row as setting};
use crate::app::{App, Page};
use crate::degrade::{BASE_MAX, Change, Confidence, DISK, DRIVE_BACK, DRIVE_DAYS, DRIVE_NOW, DROP, DriveOutcome, Few, Found, Game, Kind as What, LOW01, LOW1, Limits, NEED, Outcome, RISE, Report, drive_days, games, judge_drive};
use crate::sampler::Shared;
use crate::sessions::{FANS, FPS, HEAT, POWER};
use crate::theme::*;
use crate::widgets::*;
use egui::accesskit::Role;
use egui::{Align, Align2, Color32, FontId, Label, Layout, Rect, RichText, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

/// Each drive's verdict by its key, or why the saved activity couldn't be read.
type Drives = Arc<Result<BTreeMap<String, DriveOutcome>, String>>;

/// The drives' saved days: the hour they were last asked for, and what the worker read.
#[derive(Default)]
struct Slot {
    asked: u64,
    got: Option<Drives>,
}

/// The part's own state.
#[derive(Default)]
pub struct PerfUi {
    /// The games whose details the user opened or closed: those with a finding start open, the others closed.
    turned: BTreeSet<String>,
    limits_open: bool,
    /// The verdicts, and what they were worked out from (`Recorder::rev` and the thresholds).
    judged: Option<((u64, Limits), Vec<Game>)>,
    slot: Arc<Mutex<Slot>>,
}

/// What the part is drawn with besides the sessions, so every state can be drawn on any PC.
struct Env {
    record: bool,
    drives_on: bool,
    linux: bool,
    fahrenheit: bool,
    now: u64,
}

enum Act {
    /// Note on this session that the game's settings changed after it, or take that back.
    Mark(u64, bool),
    Sessions(String),
    Save,
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let s = &mut app.settings;
    let env = Env { record: s.games_record, drives_on: s.storage_days != 0, linux: cfg!(target_os = "linux"), fahrenheit: s.fahrenheit, now: crate::tune::unix_now() };
    let mut limits = [s.perf_drop_pct, s.perf_rise_c];
    let acts = page(&mut app.health_ui.perf, ui, data, &env, &mut limits);
    [s.perf_drop_pct, s.perf_rise_c] = limits;
    for act in acts {
        match act {
            Act::Mark(id, on) => data.sessions.new_settings_after(id, on),
            Act::Sessions(id) => {
                (app.games.open, app.page, app.to_top) = (Some(id), Page::Games, true);
                app.sessions_ui.close();
            }
            Act::Save => app.sync_settings(),
        }
    }
}

/// The drives' saved days, read by a worker once an hour while the part is open; None until the first are there.
fn drives(state: &PerfUi, data: &Shared, now: u64, ctx: &egui::Context) -> Option<Drives> {
    let mut slot = state.slot.lock().unwrap_or_else(|e| e.into_inner());
    // the tests put what they want drawn in the slot themselves: no thread, no files
    if slot.asked != now / 3600 && !cfg!(test) {
        slot.asked = now / 3600;
        let (shared, ctx, unsaved) = (state.slot.clone(), ctx.clone(), data.storage.unsaved());
        let read = move || {
            let got = crate::storage::load(&crate::settings::storage_dir(), now as i64 - DRIVE_BACK * 86400, now as i64 + 1).map(|mut l| {
                l.recs.extend(unsaved);
                drive_days(&l.recs, now as i64).into_iter().map(|(key, d)| (key, judge_drive(&d))).collect()
            });
            shared.lock().unwrap_or_else(|e| e.into_inner()).got = Some(Arc::new(got.map_err(|e| format!("The saved drive activity couldn't be read: {e}."))));
            ctx.request_repaint();
        };
        if std::thread::Builder::new().name("perf-drives".into()).spawn(read).is_err() {
            slot.got = Some(Arc::new(Err("The saved drive activity couldn't be read: Cinder couldn't start a thread for it.".into())));
        }
    }
    slot.got.clone()
}

// ---------------------------------------------------------------- words

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Slower,
    Changed,
    Steady,
    Few,
    Off,
}

impl State {
    fn of(g: &Game) -> State {
        match &g.outcome {
            Outcome::Judged(r) if r.slower() => State::Slower,
            Outcome::Judged(r) if !r.found.is_empty() => State::Changed,
            Outcome::Judged(_) => State::Steady,
            Outcome::NotEnough(_) => State::Few,
        }
    }

    fn words(self) -> (&'static str, Color32) {
        match self {
            State::Slower => ("Slower than before", pal().warn),
            State::Changed => ("Changed", pal().warn),
            State::Steady => ("Steady", pal().good),
            State::Few => ("Not enough sessions yet", pal().text3),
            State::Off => ("Not recorded", pal().text3),
        }
    }
}

fn label(key: &str) -> String {
    match key {
        FPS => "Average FPS",
        LOW1 => "1% low",
        LOW01 => "0.1% low",
        "gpu_clock" => "Graphics card clock",
        // (the clock the system reports, with idle cores in it: not the work-weighted one some tools call effective)
        "cpu_clock" => "Processor clock",
        "gpu_use" => "Graphics card usage",
        "cpu_use" => "Processor usage",
        "gpu_w" => "Graphics card power",
        "cpu_w" => "Processor power",
        "gpu_temp" => "Graphics card temperature",
        "gpu_hot" => "Graphics card hotspot",
        "gpu_mem_temp" => "Graphics memory temperature",
        "cpu_temp" => "Processor temperature",
        "cpu_hot" => "Hottest core or die",
        "gpu_fan" => "Graphics card fans",
        "gpu_fan_pct" => "Graphics card fans, share",
        "vram" => "Graphics memory used",
        "ram" => "Memory used",
        _ if key == HEAT[0] => "Processor held back by heat",
        _ if key == HEAT[1] => "Card held back by heat",
        _ if key == POWER[0] => "Processor at a power limit",
        _ if key == POWER[1] => "Card at a power limit",
        _ if key == DISK[0] => "Drive, time per read",
        _ if key == DISK[1] => "Drive, time per write",
        _ => return FANS.iter().position(|k| *k == key).map_or_else(|| key.into(), |i| format!("Case fan {}", i + 1)),
    }
    .into()
}

fn shown(key: &str, v: f32, f: bool) -> String {
    match key {
        FPS | LOW1 | LOW01 => format!("{} FPS", num(v, if v < 100.0 { 1 } else { 0 })),
        "gpu_clock" | "cpu_clock" => clock_text(v),
        "gpu_w" | "cpu_w" => format!("{} W", num(v, 0)),
        "vram" | "ram" => format!("{} GB", num(v, 1)),
        _ if is_temp(key) => temp(v, f),
        _ if DISK.contains(&key) => format!("{} ms", num(v, if v < 10.0 { 2 } else { 0 })),
        _ if key == "gpu_fan" || FANS.contains(&key) => format!("{} RPM", num(v, 0)),
        _ => format!("{}%", num(v, 0)),
    }
}

fn is_temp(key: &str) -> bool {
    key.ends_with("temp") || key.ends_with("hot")
}

/// "9 °C", "16 °F": a difference between temperatures has no 32° in it.
fn degrees(c: f32, f: bool) -> String {
    format!("{} {}", num(c * if f { 1.8 } else { 1.0 }, 0), temp_unit(f))
}

/// "−12%", "+9 °C", "No change". Shares of time and of use change by points.
fn change(r: &Change, f: bool) -> String {
    let d = r.now - r.was;
    let sign = if d > 0.0 { "+" } else { "−" };
    let share = ["gpu_use", "cpu_use", "gpu_fan_pct"].contains(&r.key) || HEAT.contains(&r.key) || POWER.contains(&r.key);
    let text = match r.pct() {
        _ if is_temp(r.key) => degrees(d.abs(), f),
        _ if share => format!("{} point{}", num(d.abs(), 0), if d.abs().round() == 1.0 { "" } else { "s" }),
        Some(p) => format!("{}%", num(p.abs(), 0)),
        None => return "—".into(),
    };
    if text.starts_with("0 ") || text == "0%" { "No change".into() } else { format!("{sign}{text}") }
}

/// A finding in a sentence.
fn sentence(r: &Report, x: &Found, f: bool) -> String {
    let Some(c) = r.row(x.key) else { return String::new() };
    let pct = num(c.pct().unwrap_or(0.0).abs(), 0);
    let than = format!("than in your previous {} comparable sessions", c.base_n);
    let alike = if x.at_power { "at similar power" } else { "at a similar load" };
    let part = |i: usize| ["processor", "GPU"][i];
    match x.kind {
        What::Fps if r.gpu_bound => format!("Your GPU averages {pct}% lower performance in this game {than}{}.", if x.at_power { ", at similar power" } else { "" }),
        What::Fps => format!("This game averages {pct}% fewer frames per second {than}."),
        What::Low1 => format!("The 1% low frame rate is {pct}% lower {than}."),
        What::Low01 => format!("The 0.1% low frame rate is {pct}% lower {than}."),
        What::GpuClock => format!("Your GPU averages a {pct}% lower clock in this game {than}{}.", if x.at_power { ", at similar power" } else { "" }),
        What::CpuClock => format!("Your processor averages a {pct}% lower clock in this game {than}, at a similar load."),
        What::Hotter(i) => format!("Your {} runs {} hotter in this game {than}, {alike}.", part(i), degrees(c.now - c.was, f)),
        What::Fan => format!("{} turn{} {pct}% faster for the same temperature {than}.", if x.key.starts_with("gpu") { "The graphics card's fans".into() } else { label(x.key) }, if x.key.starts_with("gpu") { "" } else { "s" }),
        What::Held(i) => format!("Heat holds your {} back for {}% of its time under load, up from {}% in your previous {} comparable sessions.", part(i), num(c.now, 0), num(c.was, 0), c.base_n),
        What::Drive(i) => format!("The game's drive takes {pct}% longer to answer a {} {than}.", ["read", "write"][i]),
    }
}

/// Why a game can't be compared yet.
fn few_text(x: &Few, marked: bool) -> String {
    let mut out = format!("{} of {NEED} comparable sessions{}", x.have, if marked { " since its settings changed" } else { "" });
    let left: Vec<String> = [(x.short, "under 10 minutes"), (x.other, "with another or an unknown tune, screen mode, part or power source"), (x.bare, "without readings under load")].iter().filter(|(n, _)| *n > 0).map(|(n, why)| format!("{n} {why}")).collect();
    if !left.is_empty() {
        out += &format!(". Not counted: {}", left.join(", "));
    }
    out
}

// ---------------------------------------------------------------- drawing

fn para(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
}

fn head(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(semibold(BODY)).color(pal().text));
}

fn notice(ui: &mut Ui, glyph: &str, color: Color32, text: &str) {
    // (as high as its text, not as a button)
    ui.spacing_mut().interact_size.y = 0.0;
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).font(regular(16.0)).color(color));
        ui.add(Label::new(RichText::new(text).font(medium(BODY)).color(pal().text)).wrap());
    });
}

/// A card's title with its state as a chip at the right.
fn titled(ui: &mut Ui, glyph: &str, name: &str, state: State) {
    let (word, color) = state.words();
    let w = chip_width(ui.painter(), word);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Heading, true, format!("{name}: {word}")));
    let (p, y) = (ui.painter(), rect.center().y);
    p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, glyph, regular(16.0), pal().text2);
    cell(p, rect.left() + 24.0, rect.width() - 24.0 - w - 12.0, y, name, semibold(TITLE), pal().text);
    chip_at(p, pos2(rect.right(), y), word, color);
}

fn page(state: &mut PerfUi, ui: &mut Ui, data: &Shared, env: &Env, limits: &mut [u32; 2]) -> Vec<Act> {
    let mut acts = Vec::new();
    let key = (data.sessions.rev, Limits::new(limits[0], limits[1]));
    if state.judged.as_ref().is_none_or(|j| j.0 != key) {
        state.judged = Some((key, games(&data.sessions.list, key.1)));
    }
    let read = drives(state, data, env.now, ui.ctx());
    let PerfUi { turned, limits_open, judged, .. } = state;
    let all = &judged.as_ref().unwrap().1;
    let (read, none) = (read.as_deref(), DriveOutcome::NotEnough([0; 2]));
    // the drives this PC has now, by what was saved of them
    let disks: Vec<(&str, &DriveOutcome)> = match read {
        Some(Ok(saved)) => data.info.disks.iter().filter(|d| !d.key.is_empty()).map(|d| (if d.model.is_empty() { d.name.as_str() } else { &d.model }, saved.get(&d.key).unwrap_or(&none))).collect(),
        _ => Vec::new(),
    };
    let disk_state = |o: &DriveOutcome| match o {
        DriveOutcome::NotEnough(_) if !env.drives_on => State::Off,
        DriveOutcome::NotEnough(_) => State::Few,
        DriveOutcome::Judged(c) if c.iter().flatten().any(|c| c.1) => State::Slower,
        DriveOutcome::Judged(_) => State::Steady,
    };
    let slow_disk = disks.iter().any(|d| disk_state(d.1) == State::Slower);
    let count = |s: State| all.iter().filter(|g| State::of(g) == s).count();
    let [slower, changed, steady] = [State::Slower, State::Changed, State::Steady].map(count);
    let state = match () {
        _ if slower > 0 || slow_disk => State::Slower,
        _ if changed > 0 => State::Changed,
        _ if steady > 0 => State::Steady,
        _ if !env.record => State::Off,
        _ => State::Few,
    };
    card(ui, |ui| {
        titled(ui, icon::TREND_DOWN, "Performance over time", state);
        let n = |n: usize| if n == 1 { "1 game".to_string() } else { format!("{n} games") };
        para(ui, &match state {
            State::Slower if slower == 0 => "A drive takes longer to answer than it did: see below. No game with enough sessions runs slower.".into(),
            State::Slower => format!("{} slower than in this PC's own earlier sessions. What changed along with it, and what to try, is below.", if slower == 1 { "1 game runs".to_string() } else { format!("{slower} games run") }),
            State::Changed => format!("No game runs slower, but the PC runs differently in {}: see below.", n(changed)),
            State::Steady => format!("Nothing got worse in the {} with enough sessions to compare.", n(steady)),
            State::Few => format!("Cinder compares a game's newest 3 sessions with up to {BASE_MAX} before them. It takes {NEED} sessions of 10 minutes or more of one game, on the same hardware, tune, screen mode and power source, before it can say anything."),
            State::Off => "Game sessions aren't being recorded, so there is nothing to compare. Turn on Game sessions in Settings, under History and recording.".into(),
        });
        if !env.record && state != State::Off {
            para(ui, "Game sessions aren't being recorded now: this is about the ones already saved. Turn them on in Settings, under History and recording.");
        }
        if let Some(e) = &data.sessions.load_error {
            notice(ui, icon::WARNING, pal().warn, e);
        }
        para(ui, "Cinder can't read a game's own settings. After you change its resolution, quality or frame limit, press \"I changed this game's settings\" under that game, and the comparison starts over.");
        if env.linux && data.sessions.list.iter().all(|s| s.fps.is_none()) {
            para(ui, "None of the saved sessions has frame rates; the Games page's Sessions tab says how to get them. Clocks, temperatures, power, fans and throttling under load are compared instead.");
        }
        fold(ui, limits_open, "What counts as a change", |ui| {
            para(ui, "The median of the newest 3 sessions, and each of them, has to be past these, and the change bigger than your earlier sessions differ among themselves.");
            // (no height of its own: a centered row fills what it is given. And as narrow as in Settings)
            ui.allocate_ui_with_layout(vec2(ui.available_width().min(720.0), 0.0), Layout::top_down(Align::Min), |ui| {
                for (i, (title, what, range)) in [("Performance drop", "Frame rates and clocks this far below earlier sessions", DROP), ("Temperature rise", "Temperatures this far above earlier sessions at similar power", RISE)].into_iter().enumerate() {
                    divider(ui);
                    let mut v = (limits[i] as i64).clamp(range.0, range.1);
                    setting(ui, title, what, |ui| {
                        let text = if i == 0 { format!("{v}%") } else { degrees(v as f32, env.fahrenheit) };
                        ui.add_sized([60.0, 20.0], Label::new(RichText::new(text).font(medium(BODY)).color(pal().text)));
                        ui.add_space(8.0);
                        ui.allocate_ui(vec2(200.0, 28.0), |ui| {
                            let r = slider(ui, &mut v, range, 1, None, title);
                            if r.changed() {
                                limits[i] = v as u32;
                            }
                            // saved once it's let go of, not at every step on the way
                            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                                acts.push(Act::Save);
                            }
                        });
                    });
                }
            });
        });
    });
    for g in all {
        let Outcome::Judged(r) = &g.outcome else { continue };
        ui.add_space(GAP);
        card(ui, |ui| game(ui, g, r, turned, env, &mut acts));
    }
    if all.iter().any(|g| State::of(g) == State::Few) {
        ui.add_space(GAP);
        card(ui, |ui| {
            titled(ui, icon::HOURGLASS, "Other games", State::Few);
            const SHOWN: usize = 12;
            let few: Vec<(&Game, &Few)> = all.iter().filter_map(|g| if let Outcome::NotEnough(x) = &g.outcome { Some((g, x)) } else { None }).collect();
            for (g, x) in few.iter().take(SHOWN) {
                ui.add_space(4.0);
                ui.add(Label::new(RichText::new(&g.name).font(medium(BODY)).color(pal().text)).truncate());
                para(ui, &format!("{}.", few_text(x, g.marked.is_some())));
                ui.push_id(&g.id, |ui| ui.horizontal_wrapped(|ui| marks(ui, g, &mut acts)));
            }
            if few.len() > SHOWN {
                para(ui, &format!("And {} more.", few.len() - SHOWN));
            }
        });
    }
    ui.add_space(GAP);
    card(ui, |ui| {
        let state = [State::Slower, State::Steady, State::Few].into_iter().find(|s| disks.iter().any(|d| disk_state(d.1) == *s)).unwrap_or(if env.drives_on { State::Few } else { State::Off });
        titled(ui, icon::HARD_DRIVES, "Drive response times", state);
        para(ui, &format!("The last {DRIVE_NOW} days against the time before that, up to {DRIVE_BACK} days back, from the drive activity Cinder saves."));
        if !env.drives_on {
            para(ui, "Drive activity isn't being recorded now. Turn it on in Settings, under History and recording.");
        }
        match read {
            None => para(ui, "Reading the saved drive activity…"),
            Some(Err(e)) => notice(ui, icon::WARNING, pal().warn, e),
            Some(Ok(_)) if disks.is_empty() => para(ui, "No drives were found on this PC."),
            Some(Ok(_)) => {}
        }
        for (name, o) in &disks {
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(*name).font(medium(BODY)).color(pal().text)).truncate());
            match o {
                DriveOutcome::NotEnough([now, before]) => para(ui, &format!("Not enough busy days yet: {now} of {} in the last {DRIVE_NOW} days, {before} of {} before.", DRIVE_DAYS[0], DRIVE_DAYS[1])),
                DriveOutcome::Judged(c) => {
                    for (i, (c, slow)) in c.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_ref()?))) {
                        let (what, text) = (["read", "write"][i], format!("{} before, {} now", shown(c.key, c.was, false), shown(c.key, c.now, false)));
                        if *slow {
                            notice(ui, icon::WARNING, pal().warn, &format!("A {what} takes {}% longer than before: {text}. The drive may be fuller or busier than it was. See Drives and memory for its own health report.", num(c.pct().unwrap_or(0.0), 0)));
                        } else {
                            para(ui, &format!("Time per {what}: {text}."));
                        }
                    }
                }
            }
        }
    });
    acts
}

/// The two buttons about the game's own settings: they changed, and (once said) take it back.
fn marks(ui: &mut Ui, g: &Game, acts: &mut Vec<Act>) {
    if let Some(id) = g.mark.filter(|id| g.marked != Some(*id))
        && button(ui, Some(icon::SLIDERS_HORIZONTAL), "I changed this game's settings", Kind::Secondary).on_hover_text("Earlier sessions are kept, but no longer compared with the ones after the change").clicked()
    {
        acts.push(Act::Mark(id, true));
    }
    if let Some(id) = g.marked
        && button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Compare with older sessions again", Kind::Ghost).on_hover_text("Takes back that this game's settings changed").clicked()
    {
        acts.push(Act::Mark(id, false));
    }
}

/// A game with enough sessions.
fn game(ui: &mut Ui, g: &Game, r: &Report, turned: &mut BTreeSet<String>, env: &Env, acts: &mut Vec<Act>) {
    titled(ui, icon::GAME_CONTROLLER, &g.name, State::of(g));
    if r.found.is_empty() {
        para(ui, &format!("The newest 3 sessions run like the {} comparable ones before them.", r.base_n));
    }
    for x in &r.found {
        notice(ui, icon::WARNING, pal().warn, &sentence(r, x, env.fahrenheit));
    }
    if !r.found.is_empty() {
        if let Some((from, to)) = &r.driver {
            para(ui, &format!("It began with the graphics driver update from {from} to {to}: the sessions just before and just after it are what is compared."));
        }
        if !r.slower() {
            para(ui, if r.row(FPS).is_some() { "The frame rate is where it was." } else { "The clocks under load are where they were." });
        }
        let word = match r.confidence {
            Confidence::Low => "Low",
            Confidence::Medium => "Medium",
            Confidence::High => "High",
        };
        head(ui, &format!("Confidence: {word}"));
        para(ui, &r.why);
        head(ui, "What may have contributed");
        if r.factors.is_empty() {
            para(ui, "Nothing else Cinder records changed along with it. The game's own settings, an update of the game or what you played in it may explain it.");
        } else {
            para(ui, "These changed along with it. That doesn't prove they are the cause.");
        }
        for x in &r.factors {
            notice(ui, icon::DOT_OUTLINE, pal().text2, &x.what);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                para(ui, &format!("To try: {}", x.step));
            });
        }
    }
    let usual = !r.found.is_empty();
    let mut open = turned.contains(&g.id) != usual;
    let was = open;
    ui.push_id(&g.id, |ui| fold(ui, &mut open, "Before and now", |ui| table(ui, r, env.fahrenheit)));
    if open != was && !turned.remove(&g.id) {
        turned.insert(g.id.clone());
    }
    ui.add_space(4.0);
    ui.push_id((&g.id, 1), |ui| ui.horizontal_wrapped(|ui| {
        if button(ui, Some(icon::CLOCK_COUNTER_CLOCKWISE), "See its sessions", Kind::Secondary).clicked() {
            acts.push(Act::Sessions(g.id.clone()));
        }
        marks(ui, g, acts);
    }));
}

/// Each reading before and now, with its course over the comparable sessions.
fn table(ui: &mut Ui, r: &Report, f: bool) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let w = ui.available_width();
    // the figures in columns at the right, the name at the left, the graph gets the rest
    let (name_w, cols) = (200.0, [170.0, 85.0, 0.0]);
    let line = |ui: &mut Ui, h: f32, cells: [&str; 4], font: FontId, color: Color32, strong: bool, last: bool| -> Rect {
        let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: before {}, now {}, change {}", cells[0], cells[1], cells[2], cells[3])));
        let (p, y) = (ui.painter(), rect.center().y);
        cell(p, rect.left(), name_w - 8.0, y, cells[0], if strong { semibold(BODY) } else { font.clone() }, color);
        for (i, (text, right)) in cells[1..].iter().zip(cols).enumerate() {
            p.text(pos2(rect.right() - right, y), Align2::RIGHT_CENTER, text, if strong && i == 2 { semibold(BODY) } else { font.clone() }, color);
        }
        if !last {
            p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
        }
        Rect::from_min_max(pos2(rect.left() + name_w, rect.top() + 7.0), pos2(rect.right() - 255.0, rect.bottom() - 7.0))
    };
    line(ui, 28.0, ["Under load", "Before", "Now", "Change"], regular(SMALL), pal().text3, false, false);
    for (n, row) in r.rows.iter().enumerate() {
        let found = r.found.iter().any(|x| x.key == row.key);
        let plot = line(ui, 38.0, [&label(row.key), &shown(row.key, row.was, f), &shown(row.key, row.now, f), &change(row, f)], regular(BODY), pal().text, found, n + 1 == r.rows.len());
        // at least a tenth of the value from bottom to top, so a steady reading looks steady
        let (lo, hi) = row.points.iter().filter(|v| v.is_finite()).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let room = ((hi * 0.2 - (hi - lo)) / 2.0).max((hi - lo) * 0.1).max(0.01);
        sparkline(ui.painter(), plot.shrink2(vec2(6.0, 2.0)), &row.points, if found { pal().warn } else { pal().text2 }, lo - room, hi + room);
    }
    ui.add_space(8.0);
    para(ui, "Medians of the newest 3 sessions and of the ones before. The line runs over the comparable sessions, oldest to newest. 1% and 0.1% lows and drive times are over the whole session.");
}

/// Made-up sessions and drives for the screenshots and the tests: a game that lost performance with a driver update and
/// runs hotter, one whose drive and fans changed little, a steady one and one that is too new.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, windows: bool) {
    demo_data(&mut app.health_ui.perf, data, windows);
    app.health_ui.section = super::health::Section::Performance;
    app.settings.games_record = true;
}

#[cfg(test)]
fn demo_data(state: &mut PerfUi, data: &mut Shared, windows: bool) {
    use crate::degrade::sim::{SAME, Shift, history};
    let named = |seed, n, id: &str, name: &str, at, x| -> Vec<crate::sessions::Session> { history(seed, n, windows, at, x).into_iter().map(|s| crate::sessions::Session { id: s.id + seed, game: id.into(), name: name.into(), ..s }).collect() };
    let mut worse = named(1, 14, "example-racing-4", "Example Racing 4", 11, Shift { fps: 0.8, clock: 0.84, temp: 14.0, ..SAME });
    worse[11..].iter_mut().for_each(|s| s.hw.driver = "example 2.0".into());
    let list = [worse, named(2, 12, "example-quest-ii", "Example Quest II", 9, Shift { temp: 15.0, ..SAME }), named(3, 16, "example-tactics", "Example Tactics", 99, SAME), named(4, 2, "example-golf", "Example Golf", 99, SAME)].concat();
    data.sessions = Default::default();
    data.sessions.list = list;
    data.info.disks = [("a", "Example SSD 2TB"), ("b", "Example HDD 4TB")].map(|(key, model)| crate::sampler::Disk { key: key.into(), model: model.into(), ..Default::default() }).into();
    let days = crate::degrade::DriveDays { kind: "NVMe SSD".into(), days: (0..30).map(|d| (d, crate::storage::Acc { bytes: [300_000_000, 0], ops: [Some(5000.0), None], lat_ms: [Some(if d < 7 { 12_000.0 } else { 2000.0 }), None], ..Default::default() })).collect() };
    // (the thresholds folded out in one of the two)
    *state = PerfUi { limits_open: !windows, ..Default::default() };
    state.slot.lock().unwrap().got = Some(Arc::new(Ok(BTreeMap::from([("a".to_string(), judge_drive(&days))]))));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Shape};

    const ENV: Env = Env { record: true, drives_on: true, linux: false, fahrenheit: false, now: 1_800_000_000 };

    /// Draws the part at `width` (twice, the first pass sizes things): its texts, each checked to lie inside a card.
    fn draw(width: f32, state: &mut PerfUi, data: &Shared, env: &Env) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 9000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| _ = page(state, ui, data, env, &mut [10, 8])).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| _ = page(state, ui, data, env, &mut [10, 8]));
        out.textures_delta.clear();
        let cards: Vec<Rect> = out.shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { Some(r) } else { None }).filter(|r| r.fill == pal().card && r.rect.width() > 200.0).map(|r| r.rect).collect();
        let texts: Vec<(String, Rect)> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect();
        for (i, (text, r)) in texts.iter().enumerate() {
            assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{width}: {text:?} at {r:?} is outside every card");
            // no two texts on top of each other
            assert!(texts[..i].iter().all(|(_, o)| !o.shrink(1.0).intersects(r.shrink(1.0))), "{width}: {text:?} at {r:?} is drawn over another text");
        }
        // (the first card holds the thresholds, whose rows must not stretch)
        assert!(cards[0].height() < 500.0, "{width}: {:?}", cards[0]);
        texts.into_iter().map(|t| t.0).collect()
    }

    fn has(texts: &[String], what: &str) -> bool {
        texts.iter().any(|t| t.contains(what))
    }

    #[test]
    fn findings_are_told_with_their_figures() {
        let mut data = Shared::default();
        let mut state = PerfUi::default();
        demo_data(&mut state, &mut data, true);
        for width in [624.0, 1100.0, 2264.0] {
            let t = draw(width, &mut state, &data, &ENV);
            for what in ["Slower than before", "Your GPU averages ", "% lower performance in this game than in your previous 10 comparable sessions", "from example 1.0 to example 2.0", "Confidence: High", "That doesn't prove they are the cause", "To try: ", "Average FPS", "Processor clock", "The newest 3 sessions run like the 10 comparable ones before them.", "2 of 6 comparable sessions", "I changed this game's settings", "Cinder can't read a game's own settings", "Changed", "Steady", "A read takes ", "0.40 ms before, 2.40 ms now", "Not enough busy days yet", "Your GPU runs ", "The frame rate is where it was."] {
                assert!(has(&t, what), "{width}: {what} in {t:?}");
            }
            // never a verdict on a part, never what isn't known on this system
            assert!(!t.iter().any(|x| x.to_lowercase().contains("failing") || x.contains("NaN") || x.contains("inf")) && !has(&t, "None of the saved sessions") && !has(&t, "ffective"), "{t:?}");
        }
        // in Fahrenheit a difference has no 32° in it
        let t = draw(1100.0, &mut state, &data, &Env { fahrenheit: true, ..ENV });
        assert!(has(&t, "°F hotter in this game") && !has(&t, "°C"), "{t:?}");
        // on Linux: no frame rates, and it says so
        demo_data(&mut state, &mut data, false);
        let t = draw(624.0, &mut state, &data, &Env { linux: true, ..ENV });
        assert!(has(&t, "Performance drop") && has(&t, "Temperature rise"), "{t:?}");
        assert!(has(&t, "None of the saved sessions has frame rates") && has(&t, "% lower clock in this game") && has(&t, "The clocks under load are where they were.") && !has(&t, "FPS"), "{t:?}");
    }

    #[test]
    fn nothing_recorded_is_said_as_that() {
        let empty = Shared::default();
        let t = draw(624.0, &mut PerfUi::default(), &empty, &ENV);
        assert!(has(&t, "Not enough sessions yet") && has(&t, "It takes 6 sessions") && has(&t, "Reading the saved drive activity") && !has(&t, "Steady"), "{t:?}");
        let t = draw(624.0, &mut PerfUi::default(), &empty, &Env { record: false, drives_on: false, ..ENV });
        assert!(has(&t, "Not recorded") && has(&t, "Game sessions aren't being recorded, so there is nothing to compare. Turn on Game sessions in Settings, under History and recording.") && has(&t, "Drive activity isn't being recorded now") && !has(&t, "Steady"), "{t:?}");
        let state = PerfUi::default();
        state.slot.lock().unwrap().got = Some(Arc::new(Err("The saved drive activity couldn't be read: permission denied.".into())));
        assert!(has(&draw(624.0, &mut { state }, &empty, &ENV), "permission denied"));
        // recording was switched off later: what is saved is still compared, and it says so
        let (mut data, mut state) = (Shared::default(), PerfUi::default());
        demo_data(&mut state, &mut data, true);
        assert!(has(&draw(624.0, &mut state, &data, &Env { record: false, ..ENV }), "Game sessions aren't being recorded now: this is about the ones already saved"));
    }

    #[test]
    fn a_change_of_the_games_settings_starts_over() {
        let (mut data, mut state) = (Shared::default(), PerfUi::default());
        demo_data(&mut state, &mut data, true);
        draw(1100.0, &mut state, &data, &ENV);
        let mark = state.judged.as_ref().unwrap().1[0].mark.unwrap();
        // noted on the last session before the drop: the three after it are the first of the new ones
        assert_eq!(mark, data.sessions.list[10].id);
        data.sessions.new_settings_after(mark, true);
        let t = draw(1100.0, &mut state, &data, &ENV);
        assert!(has(&t, "3 of 6 comparable sessions since its settings changed") && has(&t, "Compare with older sessions again") && !has(&t, "lower performance"), "{t:?}");
        data.sessions.new_settings_after(mark, false);
        assert!(has(&draw(1100.0, &mut state, &data, &ENV), "lower performance"));
        // a long name and a long driver version stay in their card
        data.sessions.list.iter_mut().for_each(|s| (s.name, s.hw.driver) = (format!("{} with a very long name that goes on and on and on, Definitive Anniversary Edition", s.name), format!("{} (a long version text 32.0.15.6614)", s.hw.driver)));
        data.sessions.rev += 1;
        draw(624.0, &mut state, &data, &ENV);
    }

    #[test]
    fn figures_in_words() {
        let c = |key, was, now| { let mut c = crate::degrade::tests::change(was, now); c.key = key; change(&c, false) };
        assert_eq!([c(FPS, 100.0, 88.0), c("gpu_temp", 70.0, 79.0), c("gpu_use", 97.0, 90.0), c(HEAT[1], 0.0, 12.0), c("ram", 10.0, 10.02), c("gpu_temp", 70.0, 70.2)], ["−12%", "+9 °C", "−7 points", "+12 points", "No change", "No change"]);
        assert_eq!([shown("cpu_clock", 4650.0, false), shown("fan2", 1200.0, false), shown(DISK[0], 0.4, false), shown("gpu_hot", 50.0, true)], ["4.65 GHz", "1,200 RPM", "0.40 ms", "122 °F"]);
        assert_eq!((label("fan2"), degrees(5.0, true)), ("Case fan 2".into(), "9 °F".into()));
        assert_eq!(few_text(&Few { have: 2, short: 3, other: 0, bare: 1 }, false), "2 of 6 comparable sessions. Not counted: 3 under 10 minutes, 1 without readings under load");
        // (an older Cinder's sessions on a laptop don't say what powered it)
        assert_eq!(few_text(&Few { have: 3, other: 20, ..Default::default() }, false), "3 of 6 comparable sessions. Not counted: 20 with another or an unknown tune, screen mode, part or power source");
    }
}
