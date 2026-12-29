//! The Drives page's Activity tab: what each drive read and wrote over time, its operations and how long they took,
//! totals for the range, periods of unusually long response times, and which programs were busy. The last hour comes
//! from memory (`Shared::storage`), sample by sample; anything longer is read from the saved months by a worker
//! thread, never by the window's.

use crate::app::App;
use crate::history::{MONTHS, date_of, day_number};
use crate::procio::{self, Prog};
use crate::sampler::Shared;
use crate::storage::{self, Acc, DriveSeries, Period, Series};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, Color32, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use std::sync::{Arc, Mutex};

/// The ranges offered, and how far back each goes (seconds); "Custom" follows them.
const RANGES: [(&str, i64); 4] = [("Last hour", 3600), ("24 hours", 86400), ("7 days", 7 * 86400), ("30 days", 30 * 86400)];
const CUSTOM: usize = RANGES.len();
/// Where recording is switched on.
const SETTING: &str = "Settings, under History and recording: Drive activity";
/// The table and the lists drop to a narrow layout below this width.
const WIDE: f32 = 860.0;
/// Slow response periods listed, newest first: a year of a slow drive's would be a list nobody scrolls through.
const LISTED: usize = 200;

/// A stretch of time and the length of a graph's points: from, to, step (Unix seconds).
type Ask = (i64, i64, i64);

/// Now (Unix seconds), and how many seconds local time is ahead of a Unix time: where clocks change, that depends on
/// which time.
pub(super) type Clock = (i64, fn(i64) -> i64);

/// What the user picked: the range, the closer look and the custom range. As time passes the same view asks for a
/// later stretch.
type View = (usize, Option<(i64, i64)>, Option<(i64, i64)>);

/// What the worker was last asked to read (see `request`), and what it last read.
#[derive(Default)]
struct Slot {
    asked: Option<(View, Ask, i64)>,
    got: Option<Read>,
}

/// The saved history as last read: for which view and stretch, and when. The figures are as old as that.
#[derive(Clone)]
struct Read {
    view: View,
    ask: Ask,
    at: i64,
    series: Result<Series, String>,
}

/// The tab's own state.
#[derive(Default)]
pub struct StorageUi {
    /// The drive shown, by its key; None = all drives together.
    drive: Option<String>,
    /// An index into `RANGES`, or `CUSTOM`.
    range: usize,
    /// The custom range as typed, the one in force, and whether what was typed couldn't be read.
    from_text: String,
    to_text: String,
    custom: Option<(i64, i64)>,
    custom_error: bool,
    /// A closer look inside the range, after a click on a graph or a period.
    zoom: Option<(i64, i64)>,
    slot: Arc<Mutex<Slot>>,
    /// The tests' clock.
    #[cfg(test)]
    clock: Option<Clock>,
}

pub(super) fn clock() -> Clock {
    (crate::tune::unix_now() as i64, crate::sys::local_offset)
}

/// A Unix time as local [year, month, day, hour, minute].
fn local(t: i64, offset: fn(i64) -> i64) -> [u32; 5] {
    let t = t + offset(t);
    let (day, s) = (t.div_euclid(86400), t.rem_euclid(86400));
    let (y, m, d) = date_of(day);
    [y, m, d, (s / 3600) as u32, (s % 3600 / 60) as u32]
}

/// "Today 21:04", "Yesterday 21:04", "12 Dec 21:04", with the year when it isn't this one.
pub(super) fn when(t: i64, (now, offset): Clock) -> String {
    let (at, today) = (local(t, offset), local(now, offset));
    let day = match day_number(today[0], today[1], today[2]) - day_number(at[0], at[1], at[2]) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if at[0] == today[0] => format!("{} {}", at[2], MONTHS[at[1].clamp(1, 12) as usize - 1]),
        _ => format!("{} {} {}", at[2], MONTHS[at[1].clamp(1, 12) as usize - 1], at[0]),
    };
    format!("{day} {:02}:{:02}", at[3], at[4])
}

/// "2026-12-01 18:30": how the custom range is typed.
fn stamp(t: i64, offset: fn(i64) -> i64) -> String {
    let l = local(t, offset);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", l[0], l[1], l[2], l[3], l[4])
}

/// The Unix time of a local "2026-12-01" or "2026-12-01 18:30"; None for anything else, a day that doesn't exist too.
fn parse_when(text: &str, offset: fn(i64) -> i64) -> Option<i64> {
    let mut parts = text.split_whitespace();
    let date: Vec<u32> = parts.next()?.split('-').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let (h, min) = match parts.next() {
        Some(t) => t.split_once(':').and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?)))?,
        None => (0, 0),
    };
    let &[y, m, d] = date.as_slice() else { return None };
    if parts.next().is_some() || !(2000..=2100).contains(&y) || !(1..=12).contains(&m) || d == 0 || h > 23 || min > 59 || date_of(day_number(y, m, d)) != (y, m, d) {
        return None;
    }
    let typed = day_number(y, m, d) * 86400 + (h * 3600 + min * 60) as i64;
    // the offset wanted is the one at the answer: a first guess lands on the right side of a clock change
    Some(typed - offset(typed - offset(typed)))
}

/// "42 s", "6 min", "1 h 29 min", "3 days".
fn span_text(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match (s / 86400, s % 86400 / 3600, s % 3600 / 60, s % 60) {
        (0, 0, 0, s) => format!("{s} s"),
        (0, 0, m, 0) => format!("{m} min"),
        (0, 0, m, s) => format!("{m} min {s} s"),
        (0, h, 0, _) => format!("{h} h"),
        (0, h, m, _) => format!("{h} h {m} min"),
        (1, 0, ..) => "1 day".into(),
        (d, 0, ..) => format!("{d} days"),
        (d, h, ..) => format!("{d} d {h} h"),
    }
}

/// "12 KB", "340 MB", "1.2 GB", "3.45 TB".
fn bytes_text(b: u64) -> String {
    let x = b as f64;
    match b {
        1_000_000_000_000.. => format!("{} TB", num((x / 1e12) as f32, 2)),
        1_000_000_000.. => format!("{} GB", num((x / 1e9) as f32, 1)),
        1_000_000.. => format!("{} MB", num((x / 1e6) as f32, 0)),
        1000.. => format!("{} KB", num((x / 1e3) as f32, 0)),
        _ => format!("{b} B"),
    }
}

/// A program's `bytes` over `secs` as a rate. A few bytes are not nothing: below 1 KB/s it says so, and only a
/// program that moved nothing reads "0 KB/s".
fn moved_rate(bytes: u64, secs: f32) -> String {
    let mbs = (bytes as f64 / 1e6 / secs.max(0.1) as f64) as f32;
    if bytes > 0 && mbs < 0.001 { "under 1 KB/s".into() } else { rate(mbs) }
}

/// "0.25 ms", "12.5 ms", "250 ms".
fn ms_text(ms: f32) -> String {
    format!("{} ms", num(ms, if ms >= 100.0 { 0 } else if ms >= 10.0 { 1 } else { 2 }))
}

fn view(state: &StorageUi) -> View {
    (state.range, state.zoom, state.custom.filter(|_| state.range == CUSTOM))
}

/// What tells one request to the worker from the next. A stretch that reaches up to now is a new one every five
/// minutes, so its figures keep up; one that is over is read once.
fn request(state: &StorageUi, ask: Ask, now: i64) -> (View, Ask, i64) {
    (view(state), ask, if ask.1 > now - 300 { now.div_euclid(300) } else { 0 })
}

/// The stretch of time the page shows and how its graphs are cut, and whether it comes from memory (the last hour)
/// or from the saved months.
fn window(state: &StorageUi, now: i64) -> (Ask, bool) {
    let live = state.range == 0;
    let (from, to) = match (state.zoom, state.custom.filter(|_| state.range == CUSTOM)) {
        (Some(z), _) => z,
        (None, Some(c)) => c,
        (None, None) => (now - RANGES[state.range.min(CUSTOM - 1)].1, now),
    };
    let span = (to - from).max(60);
    if live {
        // every second of the hour: the samples as they were taken
        return ((from, from + span, (span / 3600).max(1)), true);
    }
    // saved minutes: whole minutes, a few hundred points, on the step's own marks so the same range is asked for
    // again until the next mark
    let step = ((span as f64 / 28800.0).ceil() as i64).max(1) * 60;
    let to = to.div_euclid(step) * step + if to.rem_euclid(step) == 0 { 0 } else { step };
    ((to - (span + step - 1) / step * step, to, step), false)
}

/// A quarter of `from..to` around `at`, at least `least` seconds long and inside the range.
fn zoomed((from, to): (i64, i64), at: i64, least: i64) -> (i64, i64) {
    let span = ((to - from) / 4).max(least).min(to - from);
    let start = (at - span / 2).clamp(from, to - span);
    (start, start + span)
}

/// For screenshots and the page's tests: made-up drives ("Example …") with a busy last hour in memory, a period of
/// long response times and programs, at a fixed made-up time. With `days` above 0 the page shows that many days of
/// saved history instead (7 or 30 are ranges of their own).
#[cfg(test)]
pub fn demo(state: &mut StorageUi, data: &mut Shared, days: i64) {
    let disk = |name: &str, model: &str, kind: &'static str, key: &str| crate::sampler::Disk { name: name.into(), model: model.into(), size_gb: 1000.2, warn_c: None, kind, key: key.into() };
    data.info.disks = vec![disk("nvme0n1", "Example SSD 1TB", "NVMe SSD", "example-key-1"), disk("nvme1n1", "Example SSD 2TB", "NVMe SSD", "example-key-2"), disk("sda", "Example HDD 4TB", "Hard drive", "example-key-3")];
    // 12 December 2026, 21:04 where the PC is, an hour ahead of UTC
    let clock: Clock = (day_number(2026, 12, 12) * 86400 + 20 * 3600 + 240, |_| 3600);
    data.storage = storage::tests::demo(&data.info.disks, clock.0);
    *state = StorageUi { clock: Some(clock), range: RANGES.iter().position(|r| r.1 == days * 86400).unwrap_or(0), ..Default::default() };
    if days > 0 {
        let (ask, _) = window(state, clock.0);
        let mut recs = storage::tests::demo_recs(&data.info.disks, clock.0, days);
        recs.extend(data.storage.unsaved());
        state.put(ask, Ok(storage::series(&recs, ask.0, ask.1, ask.2)));
    }
}

#[cfg(test)]
impl StorageUi {
    /// What the worker would have read for `ask` just now.
    fn put(&self, ask: Ask, series: Result<Series, String>) {
        self.slot.lock().unwrap().got = Some(Read { view: view(self), ask, at: self.clock.unwrap().0, series });
    }
}

/// A minute's programs are kept by this rule (storage.rs: `NOTABLE`, `top_programs`).
const PROGRAMS_RULE: &str = "A minute's three busiest programs are kept when all programs together moved 64 MB or more in it";

/// What the Programs card's figures cover, under its title. Windows' are everything a program reads and writes, not
/// its drive activity; a saved range holds its busy minutes only.
fn programs_scope(windows: bool, live: bool) -> &'static str {
    match (live, windows) {
        (false, _) => "Busiest minutes recorded in this range",
        (true, true) => "Busiest right now, all reading and writing together",
        (true, false) => "Busiest right now, all drives together",
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    #[cfg(test)]
    let now = app.storage_ui.clock.unwrap_or_else(clock);
    #[cfg(not(test))]
    let now = clock();
    page(&mut app.storage_ui, ui, data, now, crate::drivekey::temporary());
}

/// A card with one message: a mark (never colour alone) and the words.
fn notice(ui: &mut Ui, mark: &str, color: Color32, text: &str) {
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(mark).font(regular(16.0)).color(color));
            ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
        });
    });
    ui.add_space(GAP);
}

/// A paragraph of muted text.
fn note(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).font(regular(SMALL)).color(pal().text3)).wrap());
}

/// The saved history of the view picked: None while the worker reads it for the first time. Asks the worker when the
/// request is new; what it read last for the same view stays up meanwhile, or the page would collapse and jump to
/// its top every few minutes.
fn saved(state: &StorageUi, ask: Ask, now: i64, data: &Shared, ctx: &egui::Context) -> Option<Read> {
    let mut slot = state.slot.lock().unwrap_or_else(|e| e.into_inner());
    let asked = request(state, ask, now);
    // the tests put what they want shown in the slot themselves: no thread, no files
    if slot.asked != Some(asked) && !cfg!(test) {
        slot.asked = Some(asked);
        let read = move |series: Result<Series, String>| Some(Read { view: asked.0, ask, at: now, series: series.map_err(|e| format!("The saved drive activity couldn't be read: {e}.")) });
        // what isn't in the files yet goes with the request: a few minutes of lines, copied under the lock
        let (unsaved, shared, ctx) = (data.storage.unsaved(), state.slot.clone(), ctx.clone());
        let work = move || {
            let series = storage::load(&crate::settings::storage_dir(), ask.0, ask.1).map(|mut l| {
                l.recs.extend(unsaved);
                Series { damaged: l.damaged, newer: l.newer, ..storage::series(&l.recs, ask.0, ask.1, ask.2) }
            });
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            // the range may have changed while this was read: only what's still wanted is kept
            if slot.asked == Some(asked) {
                slot.got = read(series);
                ctx.request_repaint();
            }
        };
        if std::thread::Builder::new().name("storage-read".into()).spawn(work).is_err() {
            slot.got = read(Err("Cinder could not start a thread for it".into()));
        }
    }
    slot.got.as_ref().filter(|got| got.view == asked.0).cloned()
}

/// What a drive is called on this page: its model, with the system's name for it when two share a model.
fn drive_label(key: &str, model: &str, data: &Shared, all: &[DriveSeries]) -> String {
    let twins = all.iter().filter(|d| d.model == model).count() > 1;
    let model = if model.is_empty() { "Unknown drive" } else { model };
    match data.info.disks.iter().find(|d| d.key == key) {
        Some(d) if twins && !d.name.is_empty() => format!("{model} ({})", d.name),
        _ => model.into(),
    }
}

/// `temporary`: this run's drive keys match no other run's (`drivekey::temporary`).
fn page(state: &mut StorageUi, ui: &mut Ui, data: &mut Shared, clock: Clock, temporary: Option<&str>) {
    let (now, offset) = clock;
    if let Some(e) = data.storage.error() {
        notice(ui, icon::WARNING, pal().warn, &format!("Cinder couldn't save the drive activity history: {e}. It tries again every five minutes and keeps the newest lines in memory until then; if Cinder is closed first, they are lost."));
    }
    if !data.storage.recording() {
        notice(ui, icon::INFO, pal().text2, &format!("Drive activity isn't being recorded. Turn it on in {SETTING}. Until then this page only has the last hour, from memory, and nothing is saved. Anything recorded earlier is still under the longer ranges."));
    }
    let (mut ask, live) = window(state, now);
    if let Some(what) = temporary.filter(|_| data.storage.recording()) {
        notice(ui, icon::WARNING, pal().warn, &format!("Cinder can't {what} {}, so it can't tell which saved history belongs to which drive. What it records now is kept apart, as if from other drives, until your account can {what} that file and Cinder is restarted.", crate::settings::drive_salt_path().display()));
    }
    // when the figures are from: the graphs and the heading end there
    let mut read_at = now;
    // the last hour is drawn from memory, which has nothing from before this start of Cinder (the saved minutes of
    // an earlier start are only read for the longer ranges): until Cinder has run for the hour, it is headed as
    // what it is. (A minute short of the hour: the first samples of an hour-old memory are a few seconds late.)
    let since = data.storage.started().filter(|s| live && (now - 3540..=now).contains(s));
    let ago = |s: i64| span_text((if now - s < 60 { now - s } else { (now - s) / 60 * 60 }) as f64);
    let mut series = if live {
        Some(Ok(data.storage.recent(ask.0, ask.1, ask.2)))
    } else {
        saved(state, ask, now, data, ui.ctx()).map(|read| {
            (ask, read_at) = (read.ask, read.at);
            read.series
        })
    };
    // the drives to choose from: the PC's own, in its order, then those only the history knows
    let mut drives: Vec<DriveSeries> = data.info.disks.iter().filter(|d| !d.key.is_empty()).map(|d| DriveSeries { key: d.key.clone(), model: d.model.clone(), size_gb: d.size_gb, kind: d.kind.into(), points: Vec::new() }).collect();
    if let Some(Ok(s)) = &mut series {
        for d in std::mem::take(&mut s.drives) {
            match drives.iter_mut().find(|x| x.key == d.key) {
                Some(x) => x.points = d.points,
                None => drives.push(d),
            }
        }
    }
    let labels: Vec<String> = drives.iter().map(|d| drive_label(&d.key, &d.model, data, &drives)).collect();

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        let current = state.drive.as_ref().map_or("All drives", |k| drives.iter().position(|d| d.key == *k).map_or("A drive that isn't here", |i| labels[i].as_str()));
        egui::ComboBox::from_id_salt("storage-drive").width(240.0).icon(caret).selected_text(current).show_ui(ui, |ui| {
            if ui.selectable_label(state.drive.is_none(), "All drives").clicked() {
                state.drive = None;
            }
            for (d, label) in drives.iter().zip(&labels) {
                if ui.selectable_label(state.drive.as_ref() == Some(&d.key), label).clicked() {
                    state.drive = Some(d.key.clone());
                }
            }
        });
        let mut names: Vec<&str> = RANGES.iter().map(|r| r.0).collect();
        names.push("Custom");
        if segmented(ui, "storage-range", &mut state.range, &names) {
            state.zoom = None;
            // a custom range starts as the last 24 hours, ready to be changed
            if state.range == CUSTOM && state.custom.is_none() {
                (state.from_text, state.to_text, state.custom) = (stamp(now - 86400, offset), stamp(now, offset), Some((now - 86400, now)));
            }
        }
        if state.zoom.is_some() && button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Whole range", Kind::Secondary).clicked() {
            state.zoom = None;
        }
    });
    if state.range == CUSTOM {
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (label, text) in [("From", &mut state.from_text), ("To", &mut state.to_text)] {
                ui.label(RichText::new(label).font(regular(BODY)).color(pal().text2));
                ui.add(egui::TextEdit::singleline(text).desired_width(140.0).char_limit(16).margin(egui::Margin::symmetric(8, 7)).font(regular(BODY)));
            }
            if button(ui, None, "Show", Kind::Secondary).clicked() {
                let range = parse_when(&state.from_text, offset).zip(parse_when(&state.to_text, offset)).filter(|(a, b)| a < b && b - a <= 366 * 86400);
                state.custom_error = range.is_none();
                if range.is_some() {
                    (state.custom, state.zoom) = (range, None);
                    // read again even when the dates are the same
                    state.slot.lock().unwrap_or_else(|e| e.into_inner()).asked = None;
                }
            }
        });
        if state.custom_error {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).font(regular(14.0)).color(pal().warn));
                ui.add(egui::Label::new(RichText::new("Cinder couldn't read that range. Type each date as 2026-12-01 or 2026-12-01 18:30, the start before the end, at most a year apart.").font(regular(SMALL)).color(pal().text)).wrap());
            });
        } else {
            note(ui, "Dates as 2026-12-01 or 2026-12-01 18:30, in your local time.");
        }
    }
    ui.add_space(GAP);

    let series = match series {
        None => {
            card(ui, |ui| {
                card_title(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Reading the saved history…", "");
                note(ui, "Longer ranges are read from the files Cinder keeps on this PC. This takes a moment.");
            });
            return;
        }
        Some(Err(e)) => return notice(ui, icon::WARNING, pal().warn, &e),
        Some(Ok(s)) => s,
    };
    if series.newer {
        notice(ui, icon::INFO, pal().text2, "Part of the saved history was written by a newer version of Cinder, and this version can't read it. It is left as it is.");
    }
    if series.damaged > 0 {
        notice(ui, icon::INFO, pal().text2, &format!("{} damaged {} skipped. Everything else is shown.", num(series.damaged as f32, 0), if series.damaged == 1 { "line in the saved history was" } else { "lines in the saved history were" }));
    }
    if drives.is_empty() {
        card(ui, |ui| {
            card_title(ui, icon::HARD_DRIVES, "No drives found", "");
            note(ui, if live { "Cinder found no drive to watch on this PC." } else { "Cinder found no drive on this PC, and nothing was recorded in this range." });
        });
        return;
    }

    if let Some(s) = since {
        notice(ui, icon::INFO, pal().text2, &format!("Cinder started {} ago, and the last hour only has what it has read since then. What was recorded before that is under the longer ranges.", ago(s)));
    }

    // what's shown: one drive, or all of them added up
    let shown: Vec<(&DriveSeries, &str)> = drives.iter().zip(&labels).filter(|(d, _)| state.drive.as_ref().is_none_or(|k| *k == d.key)).map(|(d, l)| (d, l.as_str())).collect();
    let n = ((ask.1 - ask.0) / ask.2).max(1) as usize;
    let mut sum: Vec<Option<Acc>> = vec![None; n];
    for (d, _) in &shown {
        for (to, p) in sum.iter_mut().zip(&d.points) {
            if let Some(p) = p {
                // the drives were watched side by side, not one after the other: the time is the longest any of them
                // was watched, or every rate would be the average per drive
                let to = to.get_or_insert_default();
                let secs = to.secs.max(p.secs);
                to.add(p);
                to.secs = secs;
            }
        }
    }
    let mut total = Acc::default();
    sum.iter().flatten().for_each(|p| total.add(p));
    let any = sum.iter().any(Option::is_some);
    let periods: Vec<&Period> = series.periods.iter().filter(|p| shown.iter().any(|(d, _)| d.key == p.key)).collect();
    let marks: Vec<(i64, i64)> = periods.iter().map(|p| (p.start, p.start + p.secs as i64)).collect();
    let nothing = if !any && live && state.zoom.is_none() {
        "No readings yet: they start a few seconds after Cinder does"
    } else if !any && live && data.storage.started().is_some_and(|s| s <= ask.0) {
        // a closer look at a part of the hour while Cinder ran: the PC was asleep, or the drive wasn't there
        "No readings at this time"
    } else if !any && live {
        // one from before this start of Cinder (what an earlier start saved then is in the files, so not "no readings")
        "Nothing since Cinder started. Earlier readings: see the longer ranges"
    } else if !any && state.drive.is_some() {
        "Nothing was recorded for this drive in this range"
    } else {
        "Nothing was recorded in this range"
    };
    let range_text = match since.filter(|_| state.zoom.is_none()) {
        Some(s) => format!("Since Cinder started {} ago", ago(s)),
        None => format!("{} to {}", when(ask.0, clock), when(ask.1.min(read_at), clock)),
    };
    let mut clicked = None;

    let speeds = [0, 1].map(|i| sum.iter().map(|p| p.map(|a| a.rate(i))).collect::<Vec<_>>());
    let graph = Graph { ask, clock, read_at, marks: &marks, fmt: &rate };
    card(ui, |ui| {
        card_title(ui, icon::ARROWS_HORIZONTAL, "Read and write speed", &range_text);
        let avg = |i: usize| if any { rate(total.rate(i)) } else { "—".into() };
        clicked = clicked.or(graph.draw(ui, "Read and write speed", [("Read", pal().aqua, &speeds[0], avg(0)), ("Write", pal().yellow, &speeds[1], avg(1))], nothing));
    });
    ui.add_space(GAP);
    let ops = [0, 1].map(|i| sum.iter().map(|p| p.and_then(|a| a.iops(i))).collect::<Vec<_>>());
    let counted = [0, 1].map(|i| total.ops[i].is_some());
    let graph = Graph { fmt: &|x: f32| num(x, if x < 10.0 { 1 } else { 0 }), ..graph };
    card(ui, |ui| {
        card_title(ui, icon::PULSE, "Operations per second", "How many reads and writes the drive was asked for");
        let avg = |i: usize| if !any { "—".to_string() } else { total.iops(i).map_or("Not reported".into(), |x| num(x, if x < 10.0 { 1 } else { 0 })) };
        let empty = if any && counted == [false, false] { "Not reported on this PC" } else { nothing };
        clicked = clicked.or(graph.draw(ui, "Operations per second", [("Reads", pal().aqua, &ops[0], avg(0)), ("Writes", pal().yellow, &ops[1], avg(1))], empty));
    });
    ui.add_space(GAP);
    let waits = [0, 1].map(|i| sum.iter().map(|p| p.and_then(|a| a.latency(i))).collect::<Vec<_>>());
    let graph = Graph { fmt: &ms_text, ..graph };
    card(ui, |ui| {
        card_title(ui, icon::TIMER, "Response time", "How long one read or write took on average");
        // no operation is "none ran"; operations without a time is "not reported": neither is 0 ms
        let avg = |i: usize| if !any { "—".to_string() } else { total.latency(i).map_or(if total.untimed(i) { "Not reported".into() } else { ["No reads", "No writes"][i].into() }, ms_text) };
        let empty = if !any {
            nothing
        } else if total.untimed(0) && total.untimed(1) {
            "Not reported on this PC"
        } else {
            "No reads or writes in this range"
        };
        clicked = clicked.or(graph.draw(ui, "Response time", [("Reads", pal().aqua, &waits[0], avg(0)), ("Writes", pal().yellow, &waits[1], avg(1))], empty));
        if !marks.is_empty() {
            ui.horizontal(|ui| {
                legend(ui, pal().warn, "Shaded: a slow response period, listed below", "");
            });
        }
    });
    if let Some(at) = clicked {
        state.zoom = Some(zoomed((ask.0, ask.1), at, if live { 120 } else { 1800 }));
    }
    ui.add_space(GAP);

    card(ui, |ui| {
        card_title(ui, icon::LIST_BULLETS, "Totals", &range_text);
        ui.spacing_mut().item_spacing.y = 0.0;
        totals(ui, &shown);
    });
    ui.add_space(GAP);

    card(ui, |ui| {
        let count = match periods.len() {
            0 => String::new(),
            1 => "1 period".into(),
            n => format!("{n} periods"),
        };
        card_title(ui, icon::WARNING_CIRCLE, "Slow response periods", &count);
        let mut kinds: Vec<&str> = shown.iter().map(|(d, _)| d.kind.as_str()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let lines: Vec<String> = kinds.iter().map(|k| format!("{}: reads {}, writes {}", if k.is_empty() { "other drives" } else { k }, ms_text(storage::slow_ms(k)[0]), ms_text(storage::slow_ms(k)[1]))).collect();
        note(ui, &format!("This is Cinder's own rule of thumb, not a standard and not a fault report. A period is listed when a drive's average response time stays above the line for its kind for 30 seconds or more while it is busy: in every 10 seconds, 50 or more operations, or fewer that took 5 seconds or more between them. The lines: {}.", lines.join("; ")));
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        if periods.is_empty() {
            let text = if !any {
                nothing
            } else if total.untimed(0) && total.untimed(1) {
                "Response times aren't reported on this PC, so slow periods can't be found"
            } else {
                "No slow response periods in this range"
            };
            ui.add_space(6.0);
            ui.label(RichText::new(text).font(regular(BODY)).color(pal().text2));
        }
        for (i, p) in periods.iter().take(LISTED).enumerate() {
            let label = shown.iter().find(|(d, _)| d.key == p.key).map_or("", |(_, l)| l);
            let kind = shown.iter().find(|(d, _)| d.key == p.key).map_or("", |(d, _)| d.kind.as_str());
            if period_row(ui, p, label, kind, clock).clicked() {
                // the period with some time around it
                let around = if live { 120 } else { 900 };
                state.zoom = Some((p.start - around, p.start + p.secs as i64 + around));
            }
            if i + 1 < periods.len().min(LISTED) {
                let line = ui.available_rect_before_wrap();
                ui.painter().hline(line.x_range(), line.top().round() - 0.5, Stroke::new(1.0, pal().border));
            }
        }
        if periods.len() > LISTED {
            note(ui, &format!("Only the newest {LISTED} are listed. The graphs shade all of them: click a graph for a closer look at an earlier time, and its periods are listed here."));
        }
    });
    ui.add_space(GAP);

    card(ui, |ui| {
        let p = data.storage.programs();
        card_title(ui, icon::LIST_CHECKS, "Programs", programs_scope(cfg!(windows), live));
        note(ui, &procio::honesty(cfg!(windows), p));
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        // live: what each moved since the last look, as a rate; history: what the busy minutes' top three moved in all
        let (rows, empty): (Vec<(&str, [String; 2])>, String) = if !live {
            (series.programs.iter().map(|p| (p.name.as_str(), p.bytes.map(bytes_text))).collect(), format!("No busy minutes with programs were recorded in this range. {PROGRAMS_RULE}, while Programs using the drives is on in Settings."))
        } else if !data.storage.recording() {
            (Vec::new(), format!("Programs are only read while drive activity is recorded. Turn it on in {SETTING}."))
        } else if !data.storage.recording_programs() {
            (Vec::new(), "Programs aren't being read. Turn on Programs using the drives in Settings, under History and recording.".into())
        } else {
            match p {
                None => (Vec::new(), "Reading programs: the first figures come after about ten seconds.".into()),
                Some(p) => (p.list.iter().take(8).map(|g: &Prog| (g.name.as_str(), g.bytes.map(|b| moved_rate(b, p.secs)))).collect(), format!("No program read or wrote anything in the last {} seconds.", num(p.secs, 0))),
            }
        };
        if rows.is_empty() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(RichText::new(empty).font(regular(BODY)).color(pal().text2)).wrap());
        } else if !live {
            // a row is not all a program read and wrote in the range, and must not read as that
            note(ui, &format!("Each line adds up a program's busy minutes only, not everything it read and wrote in this range. {PROGRAMS_RULE}."));
            ui.add_space(4.0);
        }
        for (i, (name, [read, written])) in rows.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, format!("{name}: read {read}, wrote {written}")));
            let (p, y) = (ui.painter(), rect.center().y);
            let side = (rect.width() * 0.28).clamp(96.0, 190.0);
            cell(p, rect.left(), rect.width() - 2.0 * side - 12.0, y, name, regular(BODY), pal().text);
            p.text(pos2(rect.right() - side, y), Align2::RIGHT_CENTER, format!("{read} read"), regular(BODY), pal().text2);
            p.text(pos2(rect.right(), y), Align2::RIGHT_CENTER, format!("{written} written"), regular(BODY), pal().text2);
            if i + 1 < rows.len() {
                p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
            }
        }
    });
}

/// What a line graph needs besides its lines.
#[derive(Clone, Copy)]
struct Graph<'a> {
    ask: Ask,
    clock: Clock,
    /// When the figures are from.
    read_at: i64,
    /// Stretches to shade: slow response periods.
    marks: &'a [(i64, i64)],
    /// A value in words.
    fmt: &'a dyn Fn(f32) -> String,
}

/// A round number at or above `x` for the top of a graph: 1, 2 or 5 times a power of ten.
fn ceiling(x: f32) -> f32 {
    let p = 10f32.powf(x.max(1e-6).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * p).find(|c| *c >= x * 0.999).unwrap_or(10.0 * p)
}

/// The unbroken stretches of a graph's points, each point as (index, value). Where there are more than two points to
/// one of the plot's `cols` pixel columns, a column keeps its lowest and highest (as in `widgets::chart`): a peak
/// stays, and so does every gap.
fn stretches(vals: &[Option<f32>], cols: usize) -> Vec<Vec<(usize, f32)>> {
    let mut runs: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
    for (i, v) in vals.iter().enumerate() {
        match v {
            Some(v) => runs.last_mut().unwrap().push((i, *v)),
            None if !runs.last().unwrap().is_empty() => runs.push(Vec::new()),
            None => {}
        }
    }
    runs.retain(|r| !r.is_empty());
    if vals.len() > cols * 2 {
        let col = |p: &(usize, f32)| p.0 * cols / vals.len();
        for run in &mut runs {
            *run = run.chunk_by(|a, b| col(a) == col(b)).flat_map(|c| {
                let low = c.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
                let high = c.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
                // in the order they came, and once where the column has a single point
                let (first, last) = if low.map(|p| p.0) <= high.map(|p| p.0) { (low, high) } else { (high, low) };
                first.into_iter().chain(last.filter(|_| c.len() > 1))
            }).collect();
        }
    }
    runs
}

impl Graph<'_> {
    /// Draws two lines over time, each with its legend and the range's own figure beside it. A point that is None
    /// is a gap: nothing is drawn there, never a zero. With no point at all, `empty` says why. Returns the time
    /// that was clicked.
    fn draw(&self, ui: &mut Ui, title: &str, lines: [(&str, Color32, &Vec<Option<f32>>, String); 2], empty: &str) -> Option<i64> {
        let (from, to, step) = self.ask;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            for (name, color, _, value) in &lines {
                legend(ui, *color, name, value);
            }
        });
        ui.add_space(6.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, format!("{title}: {}", lines.iter().map(|l| format!("{} {}", l.0, l.3)).collect::<Vec<_>>().join(", "))));
        let p = ui.painter();
        let plot = Rect::from_min_max(pos2(rect.left() + 76.0, rect.top() + 8.0), pos2(rect.right(), rect.bottom() - 22.0));
        let peak = lines.iter().flat_map(|l| l.2.iter().flatten()).copied().fold(0.0, f32::max);
        let drawn = lines.iter().any(|l| l.2.iter().any(Option::is_some));
        let top = ceiling(if peak > 0.0 { peak } else { 1.0 });
        for (frac, label) in [(0.0, (self.fmt)(0.0)), (1.0, (self.fmt)(top))] {
            let y = (plot.bottom() - frac * plot.height()).round() + 0.5;
            p.hline(plot.x_range(), y, Stroke::new(1.0, pal().grid));
            if drawn {
                p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, label, regular(SMALL), pal().text3);
            }
        }
        // the range's ends under the plot, and the middle where there's room
        let ends = [(from, Align2::LEFT_TOP, plot.left()), ((from + to) / 2, Align2::CENTER_TOP, plot.center().x), (to.min(self.read_at), Align2::RIGHT_TOP, plot.right())];
        for (t, align, x) in ends.into_iter().filter(|e| e.1 != Align2::CENTER_TOP || plot.width() >= 420.0) {
            p.text(pos2(x, plot.bottom() + 6.0), align, when(t, self.clock), regular(SMALL), pal().text3);
        }
        if !drawn {
            p.text(pos2(rect.center().x, plot.center().y), Align2::CENTER_CENTER, empty, regular(BODY), pal().text3);
            return None;
        }
        let x_of = |t: f64| plot.left() + ((t - from as f64) / (to - from).max(1) as f64) as f32 * plot.width();
        for (a, b) in self.marks {
            let (x0, x1) = (x_of(*a as f64).clamp(plot.left(), plot.right()), x_of(*b as f64).clamp(plot.left(), plot.right()));
            if b > &from && a < &to {
                p.rect_filled(Rect::from_min_max(pos2(x0, plot.top()), pos2(x1.max(x0 + 2.0).min(plot.right()), plot.bottom())), 0, pal().warn.gamma_multiply(0.25));
            }
        }
        for (_, color, vals, _) in &lines {
            let at = |i: usize, v: f32| pos2(x_of(from as f64 + (i as f64 + 0.5) * step as f64), plot.bottom() - (v / top).min(1.0) * plot.height());
            // each unbroken stretch is a line of its own; a lone point is a dot
            for run in stretches(vals, plot.width().max(1.0) as usize) {
                match run[..] {
                    [(i, v)] => p.circle_filled(at(i, v), 1.5, *color),
                    _ => p.add(Shape::line(run.into_iter().map(|(i, v)| at(i, v)).collect(), Stroke::new(1.5, *color))),
                };
            }
        }
        let n = lines[0].2.len().max(1);
        if let Some(i) = resp.hover_pos().filter(|at| plot.x_range().contains(at.x)).map(|at| (((at.x - plot.left()) / plot.width() * n as f32) as usize).min(n - 1)) {
            let t = from + i as i64 * step;
            p.vline(x_of(t as f64 + step as f64 / 2.0), plot.y_range(), Stroke::new(1.0, pal().border_hi));
            let values: Vec<String> = lines.iter().map(|l| format!("{} {}", l.0, l.2.get(i).copied().flatten().map_or("no figure".into(), self.fmt))).collect();
            let slow = if self.marks.iter().any(|(a, b)| *a < t + step && *b > t) { " · in a slow response period" } else { "" };
            resp.clone().on_hover_text_at_pointer(format!("{}: {}{slow}. Click for a closer look.", when(t, self.clock), values.join(" · ")));
        }
        let at = resp.interact_pointer_pos().filter(|at| resp.clicked() && plot.x_range().contains(at.x))?;
        Some(from + ((at.x - plot.left()) / plot.width() * (to - from) as f32) as i64)
    }
}

/// What a drive did in the range, in words: (heading, value) pairs.
fn total_facts(d: &DriveSeries) -> Option<[(&'static str, String); 7]> {
    let mut t = Acc::default();
    d.points.iter().flatten().for_each(|p| t.add(p));
    d.points.iter().any(Option::is_some).then(|| {
        let wait = |i: usize| t.latency(i).map_or_else(|| String::from(if t.untimed(i) { "not reported" } else { "none ran" }), ms_text);
        // (neither reported is said once: twice is wider than the column)
        let waits = if t.untimed(0) && t.untimed(1) { "Not reported".to_string() } else { format!("{} / {}", wait(0), wait(1)) };
        let busy = t.busy_s.map_or("Not reported".to_string(), |b| format!("{} ({} %)", span_text(b), num(t.busy_pct().unwrap_or(0.0), if b < t.secs / 10.0 { 1 } else { 0 })));
        // the queue length, as the system counts it; a little is not none
        let waiting = match t.queue() {
            None => "Not reported".to_string(),
            Some(q) if q <= 0.0 => "None".into(),
            // (short: this is the table's last column, and it must fit where the table just does)
            Some(q) if q < 0.01 => "Under 0.01".into(),
            Some(q) => format!("{} on average", num(q, if q < 10.0 { 2 } else { 1 })),
        };
        [("Read", bytes_text(t.bytes[0])), ("Written", bytes_text(t.bytes[1])), ("Fastest read", rate(t.peak[0])), ("Fastest write", rate(t.peak[1])), ("Response, read / write", waits), ("Time busy", busy), ("Operations waiting", waiting)]
    })
}

/// The per-drive summary: a table when there's room, a block per drive when there isn't.
fn totals(ui: &mut Ui, shown: &[(&DriveSeries, &str)]) {
    let wide = ui.available_width() >= WIDE;
    if wide {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
        let p = ui.painter();
        for (x, w, text) in columns(rect, ["Drive", "Read", "Written", "Fastest read", "Fastest write", "Response, read / write", "Time busy", "Operations waiting"]) {
            cell(p, x, w, rect.center().y, text, regular(SMALL), pal().text3);
        }
        p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
    }
    for (i, &(d, label)) in shown.iter().enumerate() {
        let facts = total_facts(d);
        let last = i + 1 == shown.len();
        if wide {
            // the name wraps and is never cut: a long model stays whole, and so does the system's name at its end,
            // which is all that tells two drives of one model apart. The row grows with it.
            let width = columns(ui.available_rect_before_wrap(), [""; 8])[0].1;
            let name = ui.painter().layout_job(egui::text::LayoutJob::simple(label.to_owned(), medium(BODY), pal().text, width));
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), (name.size().y + 18.0).max(36.0)), Sense::hover());
            let said = facts.as_ref().map_or("nothing recorded in this range".to_string(), |f| f.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, format!("{label}: {said}")));
            let p = ui.painter();
            let cols = columns(rect, [""; 8]);
            p.galley(pos2(cols[0].0, rect.center().y - name.size().y / 2.0), name, pal().text);
            match &facts {
                Some(f) => {
                    for ((x, w, _), (_, v)) in cols.iter().skip(1).zip(f) {
                        cell(p, *x, *w, rect.center().y, v, regular(BODY), pal().text);
                    }
                }
                None => cell(p, cols[1].0, rect.right() - cols[1].0, rect.center().y, "Nothing recorded in this range", regular(BODY), pal().text2),
            }
            if !last {
                p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
            }
        } else {
            ui.add_space(if i == 0 { 2.0 } else { 12.0 });
            ui.add(egui::Label::new(RichText::new(label).font(medium(BODY)).color(pal().text)).wrap());
            match &facts {
                Some(f) => {
                    for (k, (name, v)) in f.iter().enumerate() {
                        kv(ui, name, v, k + 1 == f.len() && last);
                    }
                }
                None => {
                    ui.add_space(6.0);
                    ui.label(RichText::new("Nothing recorded in this range").font(regular(BODY)).color(pal().text2));
                }
            }
        }
    }
}

/// Where the table's eight columns start and how wide they are: the drive's name takes what the figures leave. The
/// figures' columns stop growing at a table 900 wide, where the longest of each fits: all the width past that goes to
/// the name.
fn columns(rect: Rect, texts: [&str; 8]) -> Vec<(f32, f32, &str)> {
    let figures = [0.09, 0.09, 0.105, 0.105, 0.18, 0.14, 0.14].map(|share| share * rect.width().min(900.0));
    let name = rect.width() - figures.iter().sum::<f32>();
    let mut x = rect.left();
    std::iter::once(name).chain(figures).zip(texts).map(|(w, text)| {
        x += w;
        (x - w, w - 10.0, text)
    }).collect()
}

/// A row of the list of slow response periods: when, how long and which drive on a line that can be clicked (it shows
/// the period on the graphs), and the measured figures under it.
fn period_row(ui: &mut Ui, per: &Period, drive: &str, kind: &str, clock: Clock) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
    let lasted = format!("{}{}", span_text(per.secs as f64), if per.open { " so far" } else { "" });
    let line = storage::slow_ms(kind)[per.write as usize];
    let figures = format!("{} averaged {} (line: {}), worst 10 s {}, {} operations", if per.write { "Writes" } else { "Reads" }, ms_text(per.avg_ms), ms_text(line), ms_text(per.peak_ms), num(per.ops as f32, 0));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, format!("{}, {lasted}, {drive}, {figures}", when(per.start, clock))));
    if ui.is_rect_visible(rect) {
        let (p, y) = (ui.painter(), rect.center().y);
        if resp.hovered() {
            p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, pal().hover);
        }
        if focus_visible(&resp) {
            p.rect_stroke(rect.expand2(vec2(8.0, 0.0)), 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
        }
        // a different mark while it is still going on: colour is never the only sign
        p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, if per.open { icon::WARNING } else { icon::WARNING_CIRCLE }, regular(16.0), pal().warn);
        cell(p, rect.left() + 24.0, 136.0, y, &when(per.start, clock), regular(BODY), pal().text);
        cell(p, rect.left() + 166.0, 110.0, y, &lasted, regular(BODY), pal().text);
        cell(p, rect.left() + 282.0, rect.right() - 24.0 - (rect.left() + 282.0), y, drive, regular(BODY), pal().text2);
        p.text(pos2(rect.right(), y), Align2::RIGHT_CENTER, icon::CARET_RIGHT, regular(14.0), pal().text3);
    }
    ui.horizontal(|ui| {
        ui.add_space(24.0);
        ui.add(egui::Label::new(RichText::new(figures).font(regular(SMALL)).color(pal().text2)).wrap());
    });
    ui.add_space(8.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Show this period on the graphs")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::procio::Programs;
    use crate::storage::Rec;
    use egui::Pos2;

    /// Every text the page draws at this width with where it is, and the cards' rectangles (two passes: egui sizes
    /// things on the first).
    fn drawn(ctx: &egui::Context, width: f32, state: &mut StorageUi, data: &mut Shared) -> (Vec<(String, Rect)>, Vec<Rect>) {
        let clock = state.clock.expect("the tests set the clock");
        // (tall enough for the longest page: what lies outside isn't painted)
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 20_000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| page(state, ui, data, clock, None)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| page(state, ui, data, clock, None));
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect();
        let cards: Vec<Rect> = out.shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { Some(r) } else { None }).filter(|r| r.fill == pal().card && r.rect.width() > 200.0).map(|r| r.rect).collect();
        assert!(!cards.is_empty(), "every state of the page has a card");
        (texts, cards)
    }

    /// The texts alone, after checking that each one drawn on a card lies within the card's padding.
    fn texts(ctx: &egui::Context, width: f32, state: &mut StorageUi, data: &mut Shared) -> Vec<String> {
        let (texts, cards) = drawn(ctx, width, state, data);
        for (text, r) in &texts {
            if let Some(card) = cards.iter().find(|c| c.intersects(*r)) {
                assert!(card.shrink(PAD - 2.0).contains_rect(*r), "at {width}: {text:?} at {r:?} leaves its card {card:?}");
            }
        }
        texts.into_iter().map(|t| t.0).collect()
    }

    fn has(texts: &[String], what: &str) -> bool {
        texts.iter().any(|t| t.contains(what))
    }

    fn ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx
    }

    #[test]
    fn times_sizes_and_ranges_read_plainly() {
        // 12 December 2026 21:04 local, an hour ahead of UTC
        let offset: fn(i64) -> i64 = |_| 3600;
        let now = day_number(2026, 12, 12) * 86400 + 20 * 3600 + 240;
        assert_eq!((local(now, offset), stamp(now, offset)), ([2026, 12, 12, 21, 4], "2026-12-12 21:04".into()));
        for (t, want) in [(now, "Today 21:04"), (now - 21 * 3600 - 300, "Yesterday 23:59"), (now - 86400 * 3, "9 Dec 21:04"), (now - 86400 * 400, "7 Nov 2025 21:04")] {
            assert_eq!(when(t, (now, offset)), want);
        }
        // what's typed for a custom range comes back as the same moment; a date alone is its midnight
        assert_eq!(parse_when(&stamp(now, offset), offset), Some(now));
        assert_eq!(parse_when(" 2026-12-12 ", offset), Some(day_number(2026, 12, 12) * 86400 - 3600));
        assert_eq!(parse_when("2026-2-1 7:05", |_| 0), Some(day_number(2026, 2, 1) * 86400 + 7 * 3600 + 300));
        for bad in ["", "yesterday", "2026-12", "2026-12-12-1", "2026-06-31", "2026-13-01", "2026-12-00", "1999-01-01", "2026-12-12 24:00", "2026-12-12 21:60", "2026-12-12 21", "2026-12-12 21:04 x", "12/12/2026"] {
            assert_eq!(parse_when(bad, |_| 0), None, "{bad}");
        }
        for (secs, want) in [(0.0, "0 s"), (42.4, "42 s"), (360.0, "6 min"), (412.0, "6 min 52 s"), (3600.0, "1 h"), (5340.0, "1 h 29 min"), (86400.0, "1 day"), (86400.0 * 3.0, "3 days"), (86400.0 * 2.0 + 7200.0, "2 d 2 h"), (-5.0, "0 s")] {
            assert_eq!(span_text(secs), want, "{secs}");
        }
        for (b, want) in [(0, "0 B"), (999, "999 B"), (12_300, "12 KB"), (340_400_000, "340 MB"), (1_240_000_000, "1.2 GB"), (3_450_000_000_000, "3.45 TB")] {
            assert_eq!(bytes_text(b), want);
        }
        assert_eq!([ms_text(0.254), ms_text(12.54), ms_text(250.4), ms_text(1500.0)], ["0.25 ms", "12.5 ms", "250 ms", "1,500 ms"]);
        // a program's rate over ten seconds: a few bytes aren't "0 KB/s", and only nothing is
        assert_eq!([moved_rate(0, 10.0), moved_rate(40, 10.0), moved_rate(9000, 10.0), moved_rate(20_000, 10.0), moved_rate(12_000_000, 10.0)], ["0 KB/s", "under 1 KB/s", "under 1 KB/s", "2 KB/s", "1.2 MB/s"]);
        for (x, want) in [(0.0004, 0.0005), (0.8, 1.0), (1.0, 1.0), (1.2, 2.0), (3.0, 5.0), (7.5, 10.0), (180.0, 200.0), (5000.0, 5000.0)] {
            assert!((ceiling(x) / want - 1.0).abs() < 1e-4, "{x}: {}", ceiling(x));
        }
    }

    #[test]
    fn times_across_a_clock_change_keep_their_own_offset() {
        // 1 November 2026 06:00 UTC in New York: from four hours behind to five
        const CHANGE: i64 = 1_793_512_800;
        let offset: fn(i64) -> i64 = |t| if t < CHANGE { -4 * 3600 } else { -5 * 3600 };
        assert_eq!((stamp(CHANGE - 60, offset), stamp(CHANGE, offset)), ("2026-11-01 01:59".into(), "2026-11-01 01:00".into()));
        // a time from before the change, seen from December: as the clock showed it then, and typed it is that moment
        assert_eq!(when(CHANGE - 86400, (CHANGE + 40 * 86400, offset)), "31 Oct 02:00");
        // on both sides, up to the hour the clock shows twice
        for t in (-48..48).map(|h| CHANGE + h * 1800).filter(|t| !(-3600..3600).contains(&(t - CHANGE))) {
            assert_eq!(parse_when(&stamp(t, offset), offset), Some(t), "{}", stamp(t, offset));
        }
        // the same where local time is ahead, when the hour is skipped: Berlin, 29 March 2026 01:00 UTC
        let berlin: fn(i64) -> i64 = |t| if t < 1_774_746_000 { 3600 } else { 7200 };
        for t in (-48..48).map(|h| 1_774_746_000 + h * 1800) {
            assert_eq!(parse_when(&stamp(t, berlin), berlin), Some(t), "{}", stamp(t, berlin));
        }
    }

    #[test]
    fn the_systems_offset_is_the_one_at_the_time_asked() {
        // whatever the time zone here: the present one agrees with the clock on the wall, and a year of them are
        // whole quarter hours
        let (now, offset) = clock();
        assert_eq!(offset(now), crate::history::clock().1);
        assert!((0..366).map(|d| offset(now - d * 86400)).all(|o| o % 900 == 0 && o.abs() <= 14 * 3600));
        // a time zone with summer time is the whole process's, so the test runs itself once more in one
        #[cfg(target_os = "linux")]
        {
            const ZONE: &str = "EST5EDT,M3.2.0,M11.1.0";
            if std::env::var("TZ").is_ok_and(|z| z == ZONE) {
                assert_eq!([1_793_512_799, 1_793_512_800, 1_772_953_199, 1_772_953_200].map(offset), [-4 * 3600, -5 * 3600, -5 * 3600, -4 * 3600]);
                return;
            }
            let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "pages::storage::tests::the_systems_offset_is_the_one_at_the_time_asked"]).env("TZ", ZONE).output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
        }
    }

    #[test]
    fn the_range_decides_where_the_figures_come_from() {
        let now = 1_797_109_440; // not on any step's mark
        let mut s = StorageUi::default();
        // the last hour: from memory, every second of it, zoomed in or not
        assert_eq!(window(&s, now), ((now - 3600, now, 1), true));
        s.zoom = Some(zoomed((now - 3600, now), now - 600, 120));
        assert_eq!((s.zoom, window(&s, now)), (Some((now - 1050, now - 150)), ((now - 1050, now - 150, 1), true)));
        // never closer than two minutes, and never outside the range
        assert_eq!((zoomed((0, 400), 390, 120), zoomed((0, 400), 5, 120), zoomed((0, 100), 50, 120)), ((280, 400), (0, 120), (0, 100)));
        // longer ranges come from the files: whole minutes, ending on the step's next mark, so the same stretch is
        // asked for until that mark passes
        for (range, span, step) in [(1, 86400, 180), (2, 7 * 86400, 1260), (3, 30 * 86400, 5400)] {
            let s = StorageUi { range, ..Default::default() };
            let ((from, to, got), live) = window(&s, now);
            assert_eq!((got, live, to - from, to % step, (now..now + step).contains(&to)), (step, false, span, 0, true), "{range}");
            assert_eq!(window(&s, to - 1).0, (from, to, step));
            assert_ne!(window(&s, to + 1).0, (from, to, step));
        }
        // a custom range is taken as typed; zoomed into the files it is cut by the minute
        let s = StorageUi { range: CUSTOM, custom: Some((now - 86400 * 90, now - 86400 * 60)), ..Default::default() };
        assert_eq!(window(&s, now), ((5400 * ((now - 86400 * 90) / 5400 + 1), 5400 * ((now - 86400 * 60) / 5400 + 1), 5400), false));
        let s = StorageUi { zoom: Some((7200, 9000)), ..s };
        assert_eq!(window(&s, now), ((7200, 9000, 60), false));
    }

    #[test]
    fn the_page_draws_every_state() {
        let ctx = ctx();
        for width in [1100.0, 600.0] {
            // nothing at all: no drives, recording off (a `Shared` as tests and the screenshots start with)
            let (mut state, mut data) = (StorageUi { clock: Some((1_797_109_440, |_| 0)), ..Default::default() }, Shared::default());
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Drive activity isn't being recorded") && has(&t, SETTING) && has(&t, "No drives found") && has(&t, "Last hour") && has(&t, "Custom") && has(&t, "All drives"), "{t:?}");
            assert!(!has(&t, "MB/s") && !has(&t, "Totals"), "nothing is charted without a drive: {t:?}");

            // drives, but no reading yet: said so on every graph, never a flat zero line
            data.info.disks = vec![crate::sampler::Disk { name: "nvme0n1".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, warn_c: None, kind: "NVMe SSD", key: "example-key-1".into() }];
            let t = texts(&ctx, width, &mut state, &mut data);
            assert_eq!(t.iter().filter(|t| t.contains("No readings yet")).count(), 4, "{t:?}");
            assert!(has(&t, "Nothing recorded") && has(&t, "Programs are only read while drive activity is recorded") && !has(&t, "0 KB/s"), "{t:?}");
            // a closer look at a part of the hour from before Cinder ran: nothing "yet" about it
            state.zoom = Some((state.clock.unwrap().0 - 1300, state.clock.unwrap().0 - 900));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(t.iter().filter(|t| t.contains("Nothing since Cinder started. Earlier readings: see the longer ranges")).count() == 4 && !has(&t, "No readings yet"), "{t:?}");
            state.zoom = None;

            // the demo: a busy hour from memory
            demo(&mut state, &mut data, 0);
            let t = texts(&ctx, width, &mut state, &mut data);
            for want in ["Read and write speed", "Operations per second", "Response time", "Totals", "Slow response periods", "Programs", "Example SSD 1TB", "Example SSD 2TB", "Example HDD 4TB", "MB/s", "Time busy", "Operations waiting", "on average", "1 period", "Reads averaged", "(line: 5.00 ms)", "rule of thumb", "NVMe SSD: reads 5.00 ms, writes 50.0 ms", "Hard drive: reads 50.0 ms, writes 200 ms", "example-game", "read", "written", "Busiest right now", "Shaded: a slow response period", "Today 20:04"] {
                assert!(has(&t, want), "{want} at {width}: {t:?}");
            }
            assert!(!has(&t, "isn't being recorded") && !has(&t, "Not reported") && !has(&t, "No readings yet"), "{t:?}");
            // the platform's own sentence about what the programs' figures are, with the count that couldn't be read
            assert!(has(&t, &procio::honesty(cfg!(windows), data.storage.programs())) && has(&t, "37 of 212"), "{t:?}");
            // one drive chosen: only its line in the table, and a quiet drive has no slow periods to list
            state.drive = Some("example-key-3".into());
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(t.iter().filter(|t| *t == "Example HDD 4TB").count() >= 2 && !t.iter().any(|t| t == "Example SSD 1TB") && has(&t, "No slow response periods in this range") && has(&t, "Hard drive: reads 50.0 ms") && !has(&t, "NVMe SSD: reads"), "{t:?}");
            // a drive that is chosen but gone from this PC and from the range
            state.drive = Some("gone".into());
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "A drive that isn't here") && has(&t, "No readings yet"), "{t:?}");
            // zoomed in: the way back is offered
            state.drive = None;
            state.zoom = Some((state.clock.unwrap().0 - 1300, state.clock.unwrap().0 - 900));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Whole range") && has(&t, "Today 20:42") && has(&t, "Today 20:49"), "{t:?}");

            // a PC whose system gives rates and nothing else (no operation counts, no times): each says "not
            // reported" in words, and no response time or period is made up from it
            let (mut state, mut data) = (StorageUi::default(), Shared::default());
            demo(&mut state, &mut data, 0);
            let disks = data.info.disks.clone();
            let mut bare = storage::Activity::default();
            for t in 0..600 {
                let s = crate::sampler::Sample { t: t as f64, disk_io: vec![[2.0, 1.0]; 3], disk_stat: vec![Default::default(); 3], ..Default::default() };
                bare.feed_for_tests(&s, &disks, state.clock.unwrap().0 - 600 + t);
            }
            data.storage = bare;
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(t.iter().filter(|t| *t == "Not reported on this PC").count() == 2 && has(&t, "Response times aren't reported on this PC, so slow periods can't be found") && t.iter().filter(|t| *t == "Not reported").count() >= 3 * 3 && !has(&t, "not reported /") && has(&t, "MB/s"), "{t:?}");
            assert!(!has(&t, " ms /") && !has(&t, "0.00 ms"), "{t:?}");

            // a longer range while the worker reads the files: said, with nothing charted
            let (mut state, mut data) = (StorageUi::default(), Shared::default());
            demo(&mut state, &mut data, 0);
            state.range = 1;
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Reading the saved history") && !has(&t, "Totals") && !has(&t, "MB/s"), "{t:?}");
            // the files couldn't be read: the reason, and nothing charted
            let ask = window(&state, state.clock.unwrap().0).0;
            state.put(ask, Err("The saved drive activity couldn't be read: permission denied.".into()));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "couldn't be read: permission denied") && !has(&t, "Totals"), "{t:?}");
            // read, with damaged lines skipped and a month from a newer Cinder left alone: both said, the rest shown
            let recs = storage::tests::demo_recs(&data.info.disks, state.clock.unwrap().0, 1);
            state.put(ask, Ok(Series { damaged: 3, newer: true, ..storage::series(&recs, ask.0, ask.1, ask.2) }));
            let t = texts(&ctx, width, &mut state, &mut data);
            for want in ["3 damaged lines in the saved history were skipped", "newer version of Cinder", "Totals", "GB", "Busiest minutes recorded in this range", "example-launcher", "Yesterday 21:0", "Reads averaged 11.5 ms (line: 5.00 ms), worst 10 s 19.0 ms, 31,000 operations"] {
                assert!(has(&t, want), "{want} at {width}: {t:?}");
            }
            // the programs' figures of a saved range are sums over busy minutes, and the card says so beside them
            assert!(has(&t, "busy minutes only") && has(&t, "64 MB or more"), "{t:?}");
            // a range with nothing in it
            state.put(ask, Ok(storage::series(&[], ask.0, ask.1, ask.2)));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(t.iter().filter(|t| *t == "Nothing was recorded in this range").count() == 4 && has(&t, "No busy minutes with programs were recorded") && has(&t, "Nothing recorded in this range"), "{t:?}");

            // the history can't be saved: said once, at the top, with the system's reason
            let (mut state, mut data) = (StorageUi::default(), Shared::default());
            demo(&mut state, &mut data, 0);
            data.storage.fail_for_tests("No space left on device (os error 28)");
            let t = texts(&ctx, width, &mut state, &mut data);
            assert_eq!(t.iter().filter(|t| t.contains("couldn't save the drive activity history: No space left on device")).count(), 1, "{t:?}");
            // programs switched off on their own, then not read yet, then idle
            data.storage.procs(crate::procio::Pass { days: 90, procs_on: false, programs: None });
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "Programs aren't being read. Turn on Programs using the drives"));
            data.storage.procs(crate::procio::Pass { days: 90, procs_on: true, programs: None });
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "Reading programs: the first figures come after about ten seconds"));
            data.storage.procs(crate::procio::Pass { days: 90, procs_on: true, programs: Some(Programs { secs: 5.0, list: Vec::new(), unreadable: 0, total: 40 }) });
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "No program read or wrote anything in the last 5 seconds") && !has(&t, "running programs"), "{t:?}");

            // a custom range: its fields and how to fill them; what can't be read is said, and changes nothing
            state.range = CUSTOM;
            state.custom = Some((0, 60));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "From") && has(&t, "Show") && has(&t, "Dates as 2026-12-01 or 2026-12-01 18:30") && has(&t, "Reading the saved history"), "{t:?}");
            state.custom_error = true;
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "Cinder couldn't read that range"));
        }
    }

    #[test]
    fn all_drives_together_are_added_up_not_averaged() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        let now = state.clock.unwrap().0;
        // ten minutes in which the first of three drives reads 800 and 1,000 MB/s by turns with 4,321 operations a
        // second, and the other two do nothing
        let feed = |a: &mut storage::Activity, disks: &[crate::sampler::Disk]| {
            for t in 0..=600 {
                let busy = crate::sampler::DiskStat { r_iops: 4321.0, w_iops: 0.0, busy_pct: 50.0, ..Default::default() };
                let idle = crate::sampler::DiskStat { r_iops: 0.0, w_iops: 0.0, busy_pct: 0.0, ..Default::default() };
                let s = crate::sampler::Sample { t: t as f64, disk_io: vec![[if t % 2 == 0 { 800.0 } else { 1000.0 }, 0.0], [0.0, 0.0], [0.0, 0.0]], disk_stat: vec![busy, idle, idle], ..Default::default() };
                a.feed_for_tests(&s, disks, now - 600 + t);
            }
        };
        let mut live = storage::Activity::default();
        feed(&mut live, &data.info.disks);
        data.storage = live;
        // the PC as a whole read 900 MB/s on average with 4,321 operations a second, not a third of that
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(t.iter().any(|t| t == "900 MB/s") && t.iter().any(|t| t == "4,321") && has(&t, "1,000 MB/s"), "{t:?}");
        assert!(!has(&t, "300 MB/s") && !has(&t, "1,440"), "{t:?}");
        // and the same as the busy drive alone
        state.drive = Some("example-key-1".into());
        let alone = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(alone.iter().any(|t| t == "900 MB/s") && alone.iter().any(|t| t == "4,321"), "{alone:?}");
        // a saved range is added up the same way
        state.drive = None;
        state.range = 1;
        let ask = window(&state, now).0;
        let recs: Vec<Rec> = data.info.disks.iter().enumerate().flat_map(|(i, d)| {
            let acc = Acc { secs: 60.0, bytes: [if i == 0 { 54_000_000_000 } else { 0 }, 0], ops: [Some(if i == 0 { 259_260.0 } else { 0.0 }), Some(0.0)], ..Default::default() };
            [Rec::Temp { t: ask.0, key: d.key.clone(), from: 0, to: 600, temp: None }, Rec::Io { t: ask.0, span: 60, key: d.key.clone(), acc }]
        }).collect();
        state.put(ask, Ok(storage::series(&recs, ask.0, ask.1, ask.2)));
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        // 54 GB and 259,260 operations in the minute, over the ten minutes all three were watched
        assert!(t.iter().any(|t| t == "90.0 MB/s") && t.iter().any(|t| t == "432"), "{t:?}");
    }

    #[test]
    fn drives_that_cant_be_recognised_after_a_restart_are_said() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        let clock = state.clock.unwrap();
        let mut said = |data: &mut Shared, temporary: Option<&str>| {
            let mut out = ctx.run_ui(Default::default(), |ui| page(&mut state, ui, data, clock, temporary));
            out.textures_delta.clear();
            out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().starts_with("Cinder can't read ") && t.galley.text().contains("drive-salt")))
        };
        assert_eq!((said(&mut data, None), said(&mut data, Some("read"))), (false, true));
        assert!(!said(&mut Shared::default(), Some("read")), "nothing is recorded, so nothing is kept apart");
    }

    #[test]
    fn a_long_drive_name_and_two_drives_of_one_model_stay_readable() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        // two drives of one model with a name 25 characters long: only the system's name for each tells them apart
        let model = "Example Drive Model 25 Ch";
        assert_eq!(model.len(), 25);
        (data.info.disks[0].model, data.info.disks[1].model) = (model.into(), model.into());
        let clock = state.clock.unwrap();
        data.storage = storage::tests::demo(&data.info.disks, clock.0);
        for width in [600.0, 900.0, 1000.0, 1100.0, 1400.0] {
            let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
            ctx.run_ui(input(), |ui| page(&mut state, ui, &mut data, clock, None)).textures_delta.clear();
            let mut out = ctx.run_ui(input(), |ui| page(&mut state, ui, &mut data, clock, None));
            out.textures_delta.clear();
            let texts: Vec<&egui::epaint::TextShape> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t) } else { None }).filter(|t| !t.galley.text().trim().is_empty()).collect();
            // the Totals' names are the only texts in this weight that start with the model
            let names: Vec<&egui::epaint::TextShape> = texts.iter().copied().filter(|t| t.galley.text().starts_with(model) && t.galley.job.sections[0].format.font_id == medium(BODY)).collect();
            assert_eq!(names.iter().map(|t| t.galley.text()).collect::<Vec<_>>(), [format!("{model} (nvme0n1)"), format!("{model} (nvme1n1)")], "at {width}");
            for name in names.iter().copied() {
                // whole, down to what tells the two apart, and in nothing else's way
                assert!(!name.galley.elided, "at {width}: {:?} is cut", name.galley.text());
                let rect = name.visual_bounding_rect();
                let over: Vec<&str> = texts.iter().copied().filter(|t| !std::ptr::eq(*t, name) && t.visual_bounding_rect().intersects(rect)).map(|t| t.galley.text()).collect();
                assert!(over.is_empty(), "at {width}: {:?} at {rect:?} runs into {over:?}", name.galley.text());
            }
            // a wide window gives the width to the name: on one line there, with every figure still in its column
            assert!(width < 1400.0 || names.iter().all(|t| t.galley.rows.len() == 1), "at {width}: the name wraps although there is room");
        }
    }

    #[test]
    fn drives_without_a_model_are_told_apart_by_their_name() {
        // virtual disks, memory cards and eMMC give no model
        let disk = |name: &str| crate::sampler::Disk { name: name.into(), model: String::new(), size_gb: 32.0, warn_c: None, kind: "", key: format!("key-{name}") };
        let labels = |names: &[&str]| {
            let mut data = Shared::default();
            data.info.disks = names.iter().map(|n| disk(n)).collect();
            let all: Vec<DriveSeries> = data.info.disks.iter().map(|d| DriveSeries { key: d.key.clone(), ..Default::default() }).collect();
            all.iter().map(|d| drive_label(&d.key, &d.model, &data, &all)).collect::<Vec<_>>()
        };
        assert_eq!(labels(&["vda", "vdb"]), ["Unknown drive (vda)", "Unknown drive (vdb)"]);
        assert_eq!(labels(&["mmcblk0"]), ["Unknown drive"]);
    }

    #[test]
    fn the_last_hour_of_a_fresh_start_is_headed_as_since_cinder_started() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        let now = state.clock.unwrap().0;
        // the demo's memory is an hour old: the hour is headed as the hour, with nothing about a start
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(t.iter().filter(|t| *t == "Today 20:04 to Today 21:04").count() == 2 && !has(&t, "Cinder started"), "{t:?}");
        // Cinder started 12 minutes and a few seconds ago: the graphs and the totals are of those minutes only,
        // whatever earlier starts saved for the rest of the hour, and both say so, with where the rest is
        let disks = data.info.disks.clone();
        let fed = |from: i64| {
            let mut a = storage::Activity::default();
            for t in from..=now {
                a.feed_for_tests(&crate::sampler::Sample { t: (t - from) as f64, disk_io: vec![[2.0, 1.0]; 3], disk_stat: vec![Default::default(); 3], ..Default::default() }, &disks, t);
            }
            a
        };
        let fresh = fed(now - 12 * 60 - 7);
        assert_eq!(fresh.started(), Some(now - 12 * 60 - 7));
        data.storage = fresh;
        for width in [1100.0, 600.0] {
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(t.iter().filter(|t| *t == "Since Cinder started 12 min ago").count() == 2 && !has(&t, "Today 20:04 to"), "at {width}: {t:?}");
            assert!(has(&t, "Cinder started 12 min ago, and the last hour only has what it has read since then. What was recorded before that is under the longer ranges."), "at {width}: {t:?}");
        }
        // a closer look is headed by its own times, and the page still says where the hour begins
        state.zoom = Some((now - 600, now - 300));
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(t.iter().filter(|t| *t == "Today 20:54 to Today 20:59").count() == 2 && has(&t, "Cinder started 12 min ago, and"), "{t:?}");
        // a part of the hour while Cinder ran that has nothing (here for a drive that wasn't there): not "since Cinder
        // started", which has readings; a part from before the start is still that
        state.drive = Some("gone".into());
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(t.iter().filter(|t| *t == "No readings at this time").count() == 4 && !has(&t, "Nothing since Cinder started"), "{t:?}");
        state.zoom = Some((now - 1300, now - 900));
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(has(&t, "Nothing since Cinder started. Earlier readings") && !has(&t, "No readings at this time"), "{t:?}");
        (state.zoom, state.drive) = (None, None);
        // under a minute it is said in seconds; a saved range is headed by its times, and says nothing of the start
        data.storage = fed(now - 42);
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(has(&t, "Since Cinder started 42 s ago"), "{t:?}");
        state.range = 1;
        let ask = window(&state, now).0;
        state.put(ask, Ok(storage::series(&[], ask.0, ask.1, ask.2)));
        let t = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(!has(&t, "Cinder started") && has(&t, "Yesterday 21:0"), "{t:?}");
    }

    #[test]
    fn a_graph_with_more_points_than_pixels_keeps_its_peaks_and_gaps() {
        // an hour of seconds on 700 pixels: a second of 900 among small waves, 20 s without a reading, and one second
        // alone between two more gaps
        let mut vals: Vec<Option<f32>> = (0..3600).map(|i| Some(5.0 + (i % 7) as f32)).collect();
        vals[1234] = Some(900.0);
        vals[2000..2020].fill(None);
        (vals[3000], vals[3002]) = (None, None);
        let runs = stretches(&vals, 700);
        assert_eq!(runs.iter().map(|r| (r[0].0 / 100, r[r.len() - 1].0 / 100)).collect::<Vec<_>>(), [(0, 19), (20, 29), (30, 30), (30, 35)]);
        assert_eq!((runs[2].as_slice(), runs[0].iter().filter(|p| **p == (1234, 900.0)).count()), ([(3001, 5.0 + (3001 % 7) as f32)].as_slice(), 1));
        let kept: Vec<(usize, f32)> = runs.concat();
        assert!(kept.len() <= 1400 && kept.is_sorted_by(|a, b| a.0 < b.0) && kept.iter().all(|p| vals[p.0] == Some(p.1)), "{}", kept.len());
        // a quiet drive's flat line stays a line, and with room for every point every point is kept
        assert!(stretches(&[Some(0.0); 3600], 700).iter().all(|r| r.len() == 1400));
        assert_eq!(stretches(&[None, Some(1.0), Some(2.0), None, None, Some(3.0)], 3), [vec![(1, 1.0), (2, 2.0)], vec![(5, 3.0)]]);
        assert!(stretches(&[None; 5], 2).is_empty() && stretches(&[], 2).is_empty());
    }

    #[test]
    fn a_long_list_of_slow_periods_stops_at_the_newest() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        state.range = 3;
        let now = state.clock.unwrap().0;
        let ask = window(&state, now).0;
        let period = |i: i64| Rec::Slow(Period { key: "example-key-1".into(), write: false, start: now - i * 1200, secs: 60, avg_ms: 12.0, peak_ms: 20.0, ops: 5000 + i as u64, open: false });
        for (many, listed) in [(1000, 200), (200, 200)] {
            state.put(ask, Ok(storage::series(&(1..=many).map(period).collect::<Vec<_>>(), ask.0, ask.1, ask.2)));
            let t = texts(&ctx, 1100.0, &mut state, &mut data);
            assert_eq!((t.iter().filter(|t| t.contains("Reads averaged")).count(), has(&t, "Only the newest 200 are listed")), (listed, many > 200), "{many}");
            // the title still counts all of them, and the ones listed are the newest
            assert!(has(&t, &format!("{many} periods")) && has(&t, "5,001 operations") && has(&t, "5,200 operations") && !has(&t, "5,201 operations"), "{many}: {t:?}");
        }
    }

    #[test]
    fn a_saved_range_stays_up_while_it_is_read_again() {
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        state.range = 1;
        let (now, offset) = state.clock.unwrap();
        let ask = window(&state, now).0;
        state.put(ask, Ok(storage::series(&storage::tests::demo_recs(&data.info.disks, now, 1), ask.0, ask.1, ask.2)));
        let before = texts(&ctx, 1100.0, &mut state, &mut data);
        // the range's end moves on, and the reading for it isn't there yet: what was read stays, over its own hours
        state.clock = Some((now + 181, offset));
        assert_ne!(window(&state, now + 181).0, ask);
        let after = texts(&ctx, 1100.0, &mut state, &mut data);
        assert!(has(&after, "Totals") && !has(&after, "Reading the saved history"), "{after:?}");
        let ends = |t: &[String]| t.iter().filter(|t| t.contains("Today 21:0")).cloned().collect::<Vec<_>>();
        assert!(!ends(&before).is_empty() && ends(&before) == ends(&after), "headed by when it was read: {:?}, then {:?}", ends(&before), ends(&after));
        // another range, a closer look, or other dates are another view: nothing of the last one is shown for it
        for (range, zoom, custom) in [(2, None, None), (1, Some((now - 7200, now - 3600)), None), (CUSTOM, None, Some((now - 86400, now)))] {
            (state.range, state.zoom, state.custom) = (range, zoom, custom);
            let t = texts(&ctx, 1100.0, &mut state, &mut data);
            assert!(has(&t, "Reading the saved history") && !has(&t, "Totals"), "{range}: {t:?}");
        }
    }

    #[test]
    fn a_saved_range_up_to_now_is_read_again() {
        let now = 1_797_109_500; // on a five-minute mark
        let until = |to: i64| StorageUi { range: CUSTOM, custom: Some((now - 86400, to)), ..Default::default() };
        let key = |s: &StorageUi, at: i64| request(s, window(s, at).0, at);
        // dates that end tomorrow stay the same stretch, but there is more in it every five minutes
        let s = until(now + 86400);
        assert!(window(&s, now) == window(&s, now + 300) && key(&s, now) == key(&s, now + 299) && key(&s, now) != key(&s, now + 300));
        // seven days and thirty move on only every 21 and 90 minutes, and are read again in between
        for range in [2, 3] {
            let s = StorageUi { range, ..Default::default() };
            assert_ne!(key(&s, now), key(&s, now + 300));
        }
        // dates that are over are read once
        let s = until(now - 86400 / 2);
        assert_eq!(key(&s, now), key(&s, now + 86400));

        // Show with the same dates reads them again, which is also the way out of a reading that failed
        let ctx = ctx();
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        let clock = state.clock.unwrap();
        (state.range, state.custom) = (CUSTOM, Some((clock.0 - 86400, clock.0)));
        (state.from_text, state.to_text) = (stamp(clock.0 - 86400, clock.1), stamp(clock.0, clock.1));
        let ask = window(&state, clock.0).0;
        state.slot.lock().unwrap().asked = Some(request(&state, ask, clock.0));
        let show = drawn(&ctx, 1100.0, &mut state, &mut data).0.into_iter().find(|t| t.0 == "Show").unwrap().1.center();
        assert!(state.slot.lock().unwrap().asked.is_some());
        for pressed in [true, false] {
            let events = vec![egui::Event::PointerMoved(show), egui::Event::PointerButton { pos: show, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }];
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 6000.0))), events, ..Default::default() };
            ctx.run_ui(input, |ui| page(&mut state, ui, &mut data, clock, None)).textures_delta.clear();
        }
        assert!(state.slot.lock().unwrap().asked.is_none() && !state.custom_error);
    }

    #[test]
    fn the_programs_card_says_what_its_figures_cover() {
        // Windows' figures are every kind of reading and writing: never "drives" in the card's own words
        assert_eq!((programs_scope(false, true), programs_scope(true, true)), ("Busiest right now, all drives together", "Busiest right now, all reading and writing together"));
        // a saved range's lines are sums over busy minutes, on either system
        assert_eq!((programs_scope(false, false), programs_scope(true, false)), ("Busiest minutes recorded in this range", "Busiest minutes recorded in this range"));
        assert!(!programs_scope(true, true).contains("drive") && !programs_scope(true, false).contains("drive"));
    }

    #[test]
    fn the_demo_shows_saved_days() {
        let ctx = ctx();
        for (days, range) in [(7, "7 days"), (30, "30 days")] {
            let (mut state, mut data) = (StorageUi::default(), Shared::default());
            demo(&mut state, &mut data, days);
            assert_eq!(RANGES[state.range].0, range);
            for width in [1100.0, 600.0] {
                let t = texts(&ctx, width, &mut state, &mut data);
                assert!(has(&t, "Totals") && has(&t, "TB") && has(&t, "periods") && has(&t, "example-game") && !has(&t, "Reading the saved history"), "{days} at {width}: {t:?}");
                // the busy drive's queue as an average, and the idle drives' as a little, never as none
                assert!(has(&t, "Operations waiting") && has(&t, "on average") && t.iter().any(|t| t == "Under 0.01") && !t.iter().any(|t| t == "None"), "{days} at {width}: {t:?}");
            }
        }
        // what the page asks the files for includes what isn't saved yet: the minute in the making is in the series
        let (mut state, mut data) = (StorageUi::default(), Shared::default());
        demo(&mut state, &mut data, 0);
        assert!(data.storage.unsaved().iter().any(|r| matches!(r, Rec::Io { .. })));
    }

    /// "12.3 MB/s" or "450 KB/s" as MB/s.
    #[cfg(target_os = "linux")]
    fn mbs(text: &str) -> f64 {
        let (n, unit) = text.rsplit_once(' ').unwrap_or_else(|| panic!("{text:?} is no speed"));
        n.replace(',', "").parse::<f64>().unwrap_or_else(|_| panic!("{text:?} is no speed")) / if unit == "KB/s" { 1000.0 } else { 1.0 }
    }

    /// Run by hand on a real Linux PC (live.rs says how; CINDER_READ_FILE is a large file, which is only read): the
    /// page itself over the real sampler's figures while a known load reads one drive. All drives together are the
    /// drives added up and what the kernel counted, in the last hour and in a saved range; a drive that did nothing
    /// in a saved range reads as idle, with nothing "not reported".
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "reads a large file of this PC for a minute or two"]
    fn live_all_drives_add_up_and_an_idle_drive_reads_idle() {
        use crate::live::{Load, Rig, stat};
        use std::time::{Duration, Instant};
        let file = std::path::PathBuf::from(std::env::var_os("CINDER_READ_FILE").expect("set CINDER_READ_FILE to a large file on a real drive (it is only read)"));
        let ctx = ctx();
        let mut rig = Rig::new();
        let disks = rig.disks();
        let kernel = || -> Vec<Vec<u64>> { disks.iter().map(|d| stat(&d.name)).collect() };
        // the first sample only says where the counters stand
        let took = rig.sample();
        let (k0, began, from) = (kernel(), Instant::now(), crate::tune::unix_now() as i64);
        rig.rest(took);
        (0..2).for_each(|_| rig.tick());
        let mut load = Load::start(&file, 600_000);
        let mut ended = None;
        // past the load's end and a minute's end
        while !(began.elapsed() >= Duration::from_secs(70) && ended.is_some_and(|e: Instant| e.elapsed() >= Duration::from_secs(5))) {
            rig.tick();
            if ended.is_none() && load.done() {
                ended = Some(Instant::now());
            }
            assert!(began.elapsed() < Duration::from_secs(300), "the read load never ended");
        }
        rig.sample();
        let (k1, secs) = (kernel(), began.elapsed().as_secs_f64());
        // the kernel's stat line: reads and sectors read are its 1st and 3rd numbers, writes and sectors written its 5th and 7th
        let grew = |d: usize, field: usize| (k1[d][field] - k0[d][field]) as f64;
        let all_drives = |field: usize| (0..disks.len()).map(|d| grew(d, field)).sum::<f64>();
        let counted = [all_drives(2) * 512.0 / 1e6 / secs, all_drives(6) * 512.0 / 1e6 / secs, all_drives(0) / secs, all_drives(4) / secs];
        let idle: Vec<usize> = (0..disks.len()).filter(|&d| grew(d, 0) + grew(d, 4) == 0.0).collect();
        println!("{} drives watched for {secs:.1} s, {} of them idle throughout; the kernel counted {:.3} MB/s read, {:.3} MB/s written, {:.1} reads/s, {:.1} writes/s over all of them", disks.len(), idle.len(), counted[0], counted[1], counted[2], counted[3]);

        // what the page says above its first three graphs: MB/s read and written, reads and writes a second
        let figures = |state: &mut StorageUi, data: &mut Shared| -> [f64; 4] {
            let t = texts(&ctx, 1100.0, state, data);
            let after = |label: &str| t.iter().position(|x| x == label).map(|i| t[i + 1].clone()).unwrap_or_else(|| panic!("the page has no {label:?}"));
            let count = |text: String| text.replace(',', "").parse::<f64>().unwrap_or_else(|_| panic!("operations a second read {text:?}"));
            [mbs(&after("Read")), mbs(&after("Write")), count(after("Reads")), count(after("Writes"))]
        };
        let mut g = rig.app.shared.lock().unwrap();
        let mut state = StorageUi { clock: Some(clock()), ..Default::default() };
        for range in ["the last hour", "a saved range"] {
            if range == "a saved range" {
                // this run's minutes (nothing else may have been recorded in them), read the way the page's own
                // worker reads a saved range: the files, and what isn't in them yet
                state.range = CUSTOM;
                state.custom = Some((from, state.clock.unwrap().0 + 1));
                let ask = window(&state, state.clock.unwrap().0).0;
                let mut loaded = storage::load(&crate::settings::storage_dir(), ask.0, ask.1).expect("the saved history");
                loaded.recs.extend(g.storage.unsaved());
                state.put(ask, Ok(storage::series(&loaded.recs, ask.0, ask.1, ask.2)));
            }
            state.drive = None;
            // the Programs card says what its figures cover; a saved range lists the load's program for its busy minute
            let t = texts(&ctx, 1100.0, &mut state, &mut g);
            let scope = if range == "the last hour" { "Busiest right now, all drives together" } else { "Busiest minutes recorded in this range" };
            assert!(has(&t, scope) && (range == "the last hour" || t.iter().any(|t| t == "dd")), "{range}: the Programs card");
            let all = figures(&mut state, &mut g);
            let mut each = Vec::new();
            for d in &disks {
                state.drive = Some(d.key.clone());
                each.push(figures(&mut state, &mut g));
            }
            println!("{range}: all drives {all:?}; each drive alone {each:?}");
            for (k, what) in ["MB/s read", "MB/s written", "reads a second", "writes a second"].iter().enumerate() {
                let sum: f64 = each.iter().map(|e| e[k]).sum();
                // (each figure is rounded as the page writes it)
                let slack = |x: f64, part: f64| x * part + if k < 2 { 0.003 } else { 2.0 };
                assert!((all[k] - sum).abs() <= slack(sum, 0.02), "{range}, {what}: all drives together {} against {sum} added up", all[k]);
                assert!((all[k] - counted[k]).abs() <= slack(counted[k], 0.05), "{range}, {what}: {} against the kernel's {}", all[k], counted[k]);
            }
            // a drive that did nothing: no bytes, no operation ran, never busy, and nothing "not reported"
            for &d in &idle {
                state.drive = Some(disks[d].key.clone());
                let t = texts(&ctx, 1100.0, &mut state, &mut g);
                let has_all = ["0 B", "none ran / none ran", "No reads", "No writes", "None"].map(|x| t.iter().any(|t| t == x));
                let busy = t.iter().find(|t| t.starts_with("0 s (")).cloned();
                let unreported = t.iter().filter(|t| t.to_lowercase().contains("not reported")).count();
                println!("{range}, an idle drive: {:?} read and written a second, 0 B / none ran / No reads / No writes / None there: {has_all:?}, time busy {busy:?}, texts saying \"not reported\": {unreported}", each[d]);
                assert!(each[d] == [0.0; 4] && has_all == [true; 5] && busy.is_some() && unreported == 0, "{range}: an idle drive doesn't read as idle");
            }
        }
    }
}
