//! The Health page: every drive's health at a glance (a drive opens into its details) and the memory's error
//! counts, from `Shared::health`. What a PC doesn't report is said as that, with the reason: never as "no problems".
//! A drive is named by its model, size, kind and the system's name for it; its serial number is never shown or stored.

use super::kv_rows;
use crate::app::App;
use crate::health::{Attr, Drive, Memory, NVME_FLAGS, STALE_S, Tally, Verdict, date, day_of, life_left, span};
use crate::sampler::Shared;
use crate::theme::*;
use crate::widgets::*;
use egui::accesskit::Role;
use egui::{Align2, Color32, FontId, Label, Rect, RichText, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::cell::Cell;
use std::sync::{Arc, Mutex};

/// What stands where a drive (or the memory) gave no value. Never a zero.
pub(super) const NONE: &str = "Not reported";
/// The temperature graph's ranges and how far back each goes (seconds). The first is the hour the sampler keeps in
/// memory, recording or not; the others are read from the saved drive activity.
const RANGES: [(&str, u64); 4] = [("Last hour", 3600), ("24 hours", 86400), ("7 days", 7 * 86400), ("30 days", 30 * 86400)];
/// A saved temperature point covers ten minutes: the graph's step over the longer ranges.
const STEP: u64 = 600;
/// Where recording is switched on.
const SETTING: &str = "Settings, under History and recording: Drive activity";

/// What the worker is asked to read: a drive's key, the range, and which ten minutes it is now (every ten minutes
/// there can be a new saved point).
type Ask = (String, usize, u64);

/// What the worker read: (Unix seconds, °C) for each saved ten minutes, or why it couldn't.
type Saved = Result<Vec<(i64, f32)>, String>;

/// What the worker was last asked to read, and what it last read.
#[derive(Default)]
struct Slot {
    asked: Option<Ask>,
    got: Option<(Ask, Saved)>,
}

/// Now (Unix seconds), and how many seconds local time is ahead of a Unix time, as the Activity page's own.
type Clock = (u64, fn(i64) -> i64);

/// The page's own state.
/// The page's parts, switched at its top. `Battery` is only offered on a PC that has one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Drives,
    Crashes,
    Performance,
    Battery,
}

#[derive(Default)]
pub struct HealthUi {
    /// The part of the page that's shown.
    pub section: Section,
    pub crashes: super::crashes::CrashUi,
    pub perf: super::perfhealth::PerfUi,
    pub battery: super::battery::BatteryUi,
    /// The drive whose details are open, by its key.
    pub open: Option<String>,
    /// The temperature graph's range in the details: an index into `RANGES`.
    range: usize,
    /// The saved temperatures, read by a worker thread: never by the window's.
    slot: Arc<Mutex<Slot>>,
}

/// "last hour", "last 7 days": a range in a sentence.
fn stretch(range: usize) -> String {
    let name = RANGES[range.min(RANGES.len() - 1)].0.to_lowercase();
    if name.starts_with("last") { name } else { format!("last {name}") }
}

/// What the details' temperature card draws for the range picked.
enum Temps {
    /// The points, oldest first and evenly spaced, NaN where nothing was recorded (a gap), and the line under them.
    Graph(Vec<f32>, String),
    /// Why there is no graph.
    Nothing(String),
}

/// Buttons at the right of the page's title.
pub fn header_actions(_app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let busy = data.health.busy || data.crashes.busy;
    let refresh = ui.add_enabled_ui(!busy, |ui| button(ui, Some(icon::ARROWS_CLOCKWISE), if busy { "Reading…" } else { "Refresh" }, Kind::Secondary)).inner;
    if refresh.on_hover_text("Reads every drive's and the memory's health and the system's logs again now. Cinder only reads what they report: it never starts a self-test, and never wakes a sleeping hard drive.").clicked() {
        crate::health::refresh();
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let mut parts = vec![(Section::Drives, icon::HARD_DRIVES, "Drives and memory"), (Section::Crashes, icon::WARNING_OCTAGON, "Crashes and errors"), (Section::Performance, icon::TREND_DOWN, "Performance")];
    if !data.batteries.is_empty() {
        parts.push((Section::Battery, icon::BATTERY_HIGH, "Battery"));
    }
    // (a battery that was taken out takes its part of the page with it)
    let mut at = parts.iter().position(|p| p.0 == app.health_ui.section).unwrap_or(0);
    tabs(ui, "health-part", &mut at, &parts.iter().map(|p| (p.1, p.2)).collect::<Vec<_>>());
    app.health_ui.section = parts[at].0;
    ui.add_space(GAP);
    match app.health_ui.section {
        Section::Drives => {}
        Section::Crashes => return super::crashes::show(app, ui, data),
        Section::Performance => return super::perfhealth::show(app, ui, data),
        Section::Battery => return super::battery::show(app, ui, data),
    }
    page(&mut app.health_ui, ui, data, app.settings.fahrenheit, (crate::tune::unix_now(), crate::sys::local_offset));
}

/// Made-up drives and memory for the screenshots (see `health::demo`): the overview, or with `details` the worn
/// drive's details.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, details: bool) {
    let now = crate::tune::unix_now();
    data.health = crate::health::demo(now);
    demo_temps(data, now);
    app.health_ui = HealthUi { open: details.then(|| data.health.drives[1].key.clone()), ..Default::default() };
}

/// The demo drives' last hour of temperatures, a sample a minute, as the sampler would have fed them; the hard
/// drive reports none.
#[cfg(test)]
fn demo_temps(data: &mut Shared, now: u64) {
    let disks: Vec<crate::sampler::Disk> = data.health.drives.iter().map(|d| crate::sampler::Disk { name: d.name.clone(), model: d.model.clone(), size_gb: d.size_gb, warn_c: None, kind: "", key: d.key.clone() }).collect();
    data.storage = Default::default();
    for i in 0..60u64 {
        let disk_temps = (0..disks.len()).map(|n| if n < 3 { 38.0 + n as f32 * 6.0 + (i as f32 / 9.0).sin() * 3.0 } else { f32::NAN }).collect();
        data.storage.feed_for_tests(&crate::sampler::Sample { t: i as f64 * 60.0, disk_temps, ..Default::default() }, &disks, (now - (59 - i) * 60) as i64);
    }
}

/// For the screenshots: the open drive's details showing a longer range (`RANGES[range]`) as if the worker had
/// read it: warmer through the day with nothing saved for the nights Cinder was closed, or with `saved` off no
/// saved point at all.
#[cfg(test)]
pub fn demo_saved(app: &mut App, range: usize, saved: bool) {
    let (now, back) = (crate::tune::unix_now(), RANGES[range].1);
    let points = (0..back / STEP).filter(|i| saved && (i * STEP + now - back) % 86400 > 8 * 3600).map(|i| ((now - back + i * STEP) as i64, 41.0 + (i as f32 / 23.0).sin() * 4.0 + (i % 7) as f32 * 0.3)).collect();
    app.health_ui.range = range;
    app.health_ui.slot.lock().unwrap().got = Some(((app.health_ui.open.clone().unwrap_or_default(), range, 0), Ok(points)));
}

/// The saved temperatures of `ask`'s drive over `back` seconds up to now: None while the worker reads them. Asks
/// the worker when `ask` is new; what it read last for the same drive and range stays up meanwhile.
fn saved(state: &HealthUi, ask: Ask, back: u64, now: u64, data: &Shared, ctx: &egui::Context) -> Option<Result<Vec<(i64, f32)>, String>> {
    let mut slot = state.slot.lock().unwrap_or_else(|e| e.into_inner());
    // the tests put what they want drawn in the slot themselves: no thread, no files
    if slot.asked.as_ref() != Some(&ask) && !cfg!(test) {
        slot.asked = Some(ask.clone());
        let (shared, ctx, ask, unsaved) = (state.slot.clone(), ctx.clone(), ask.clone(), data.storage.unsaved());
        let failed = ask.clone();
        let read = move || {
            let got = crate::storage::temp_history(&ask.0, (now - back) as i64, now as i64, unsaved).map(|points| points.iter().map(|p| (p.t, p.avg)).collect()).map_err(|e| format!("The saved temperatures couldn't be read: {e}."));
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            // the drive or the range may have changed while this was read: only what's still wanted is kept
            if slot.asked.as_ref() == Some(&ask) {
                slot.got = Some((ask, got));
                ctx.request_repaint();
            }
        };
        if std::thread::Builder::new().name("health-temps".into()).spawn(read).is_err() {
            slot.got = Some((failed, Err("The saved temperatures couldn't be read: Cinder could not start a thread for it.".into())));
        }
    }
    slot.got.as_ref().filter(|(got, _)| got.0 == ask.0 && got.1 == ask.1).map(|(_, read)| read.clone())
}

/// The open drive's temperatures over the range picked: the last hour from the sampler's memory, a longer range
/// from the saved drive activity with what is still only in memory added at its end.
fn temps(state: &HealthUi, key: &str, data: &Shared, now: u64, ctx: &egui::Context) -> Temps {
    let recent = data.storage.recent_temps(key);
    let range = state.range.min(RANGES.len() - 1);
    let back = RANGES[range].1;
    if range == 0 {
        return match by_second(recent) {
            Some((first, vals)) => Temps::Graph(vals, format!("The last {}", span(now.saturating_sub(first as u64).max(60)))),
            None => Temps::Nothing("No temperature graph yet: it fills in while Cinder runs, for drives whose temperature it samples.".into()),
        };
    }
    let on = data.storage.recording();
    let saved = match saved(state, (key.to_string(), range, now / STEP), back, now, data, ctx) {
        None => return Temps::Nothing("Reading the saved temperatures…".into()),
        Some(Err(e)) => return Temps::Nothing(e),
        Some(Ok(saved)) => saved,
    };
    if saved.is_empty() {
        return Temps::Nothing(if on {
            "Nothing is saved for this drive over this time. Cinder saves a drive's temperature every ten minutes while it is open, for drives that report one.".into()
        } else {
            format!("Nothing is saved for this time: drive activity isn't being recorded. Turn it on in {SETTING}, and Cinder keeps each drive's temperature from then on. The last hour is always here.")
        });
    }
    // one point per ten minutes; the newest minutes aren't in the files yet, so the sampler's hour goes over the end
    let from = (now - back) as i64;
    let mut vals = vec![f32::NAN; (back / STEP) as usize];
    for (t, c) in saved.into_iter().chain(recent) {
        if let Some(v) = usize::try_from((t - from).div_euclid(STEP as i64)).ok().and_then(|i| vals.get_mut(i)) {
            *v = c;
        }
    }
    let off = if on { "" } else { " Drive activity isn't being recorded now, so nothing new is saved." };
    Temps::Graph(vals, format!("The {}. Gaps are times Cinder wasn't open or wasn't recording.{off}", stretch(range)))
}

/// The last hour's samples (Unix seconds, °C) as one value per second, with the first one's time: a straight line from
/// each to the next, and more than a minute without one is a gap (the PC slept). None when there are too few to draw.
fn by_second(mut recent: Vec<(i64, f32)>) -> Option<(i64, Vec<f32>)> {
    // samples from while the clock ran ahead have no place among the ones since
    let newest = recent.last()?.0;
    recent.retain(|p| p.0 <= newest && newest - p.0 <= RANGES[0].1 as i64);
    recent.sort_by_key(|p| p.0);
    let first = recent[0].0;
    let mut vals = vec![f32::NAN; (newest - first) as usize + 1];
    for (n, (t, c)) in recent.iter().enumerate() {
        vals[(t - first) as usize] = *c;
        if let Some((next, to)) = recent.get(n + 1).filter(|next| next.0 - t <= 60) {
            (t + 1..*next).for_each(|s| vals[(s - first) as usize] = c + (to - c) * (s - t) as f32 / (next - t) as f32);
        }
    }
    (vals.len() >= 2).then_some((first, vals))
}

/// A verdict's mark, word and color.
fn mark(v: Verdict) -> (&'static str, &'static str, Color32) {
    match v {
        Verdict::Good => (icon::CHECK_CIRCLE, "Good", pal().good),
        Verdict::Attention => (icon::WARNING, "Attention", pal().warn),
        Verdict::Critical => (icon::WARNING_CIRCLE, "Critical", pal().crit),
        Verdict::Unknown => (icon::QUESTION, "Unknown", pal().text3),
    }
}

/// "1,234,567".
fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "512 GB", "38.4 TB": in the thousands drive makers count in.
fn bytes(n: u64) -> String {
    let gb = n as f64 / 1e9;
    if gb >= 1000.0 { format!("{} TB", num((gb / 1000.0) as f32, 1)) } else { format!("{} GB", num(gb as f32, if gb < 10.0 { 1 } else { 0 })) }
}

/// How long ago a reading was taken, and whether that makes it stale. One from the future was taken while the clock ran
/// ahead: nobody knows when.
pub(super) fn read_age(at: u64, now: u64) -> (String, bool) {
    if at > now + 90 {
        return ("at an unknown time".into(), true);
    }
    let age = now.saturating_sub(at);
    (if age < 90 { "just now".into() } else { format!("{} ago", span(age)) }, age > STALE_S)
}

/// The estimate of rated lifetime left, in words. Always called an estimate.
fn life_text(years: f32) -> String {
    match years {
        y if y > 10.0 => "More than 10 years (estimate)".into(),
        y if y >= 1.5 => format!("About {y:.0} years (estimate)"),
        y if y >= 1.0 => "About a year (estimate)".into(),
        y if y * 12.0 >= 1.5 => format!("About {:.0} months (estimate)", y * 12.0),
        _ => "About a month or less (estimate)".into(),
    }
}

/// A drive's name on the page: its model, or the system's name for it where it gives none.
fn title(d: &Drive) -> &str {
    if d.model.is_empty() { &d.name } else { &d.model }
}

/// "2,000 GB · NVMe SSD · nvme0n1".
fn sub(d: &Drive) -> String {
    let size = if d.size_gb > 0.0 { format!("{} GB", num(d.size_gb, 0)) } else { String::new() };
    [size.as_str(), d.kind.as_str(), if d.model.is_empty() { "" } else { &d.name }].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A drive's line on the overview: its worst warning or why nothing was read, and how old the reading is.
fn status(d: &Drive, now: u64) -> String {
    let what = match (d.warnings.first(), d.reading.gap.words()) {
        (Some(w), _) if d.warnings.len() > 1 => format!("{} and {} more", w.title, d.warnings.len() - 1),
        (Some(w), _) => w.title.to_string(),
        (None, Some((state, _))) => state.to_string(),
        (None, None) => "No warnings".into(),
    };
    if d.reading.at == 0 {
        return what;
    }
    let (age, stale) = read_age(d.reading.at, now);
    format!("{what} · read {age}{}", if stale { " (stale)" } else { "" })
}

pub(super) fn para(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
}

/// A card, with its outline noted for the tests.
pub(super) fn boxed(ui: &mut Ui, cards: &mut Vec<Rect>, add: impl FnOnce(&mut Ui)) {
    cards.push(ui.scope(|ui| card(ui, add)).response.rect);
}

/// A mark and a sentence.
pub(super) fn notice(ui: &mut Ui, glyph: &str, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).font(regular(16.0)).color(color));
        ui.add(Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
    });
}

/// A card's title with the verdict as a chip at its right.
fn titled(ui: &mut Ui, glyph: &str, name: &str, detail: &str, v: Verdict) {
    let (_, level, color) = mark(v);
    let ty = card_title_beside(ui, glyph, name, detail, chip_width(ui.painter(), level) + 12.0);
    chip_at(ui.painter(), pos2(ui.max_rect().right(), ty), level, color);
}

/// Draws the page; gives each card's outline. The clock is Unix time and how far local time is ahead of it.
fn page(state: &mut HealthUi, ui: &mut Ui, data: &Shared, f: bool, (now, offset): Clock) -> Vec<Rect> {
    let h = &data.health;
    let mut cards = Vec::new();
    for problem in &h.problems {
        boxed(ui, &mut cards, |ui| notice(ui, icon::WARNING, pal().warn, problem));
        ui.add_space(GAP);
    }
    // the temperature the sampler has for a drive right now
    let live = |key: &str| data.info.disks.iter().position(|d| d.key == key).and_then(|i| data.now.disk_temps.get(i)).copied().filter(|t| t.is_finite());
    let open = state.open.as_ref().and_then(|key| h.drives.iter().find(|d| &d.key == key));
    if let Some(d) = open {
        if button(ui, Some(icon::ARROW_LEFT), "Back to Health", Kind::Ghost).clicked() {
            state.open = None;
        }
        ui.add_space(8.0);
        let (temps, range) = (temps(state, &d.key, data, now, ui.ctx()), Cell::new(state.range));
        details(ui, &mut cards, d, (&temps, &range), live(&d.key), f, (now, offset));
        state.range = range.get();
        return cards;
    }
    state.open = None; // the drive it named is gone
    if h.read_at == 0 {
        boxed(ui, &mut cards, |ui| {
            card_title(ui, icon::HEARTBEAT, "Reading drive and memory health…", "");
            para(ui, "Cinder is asking this PC's drives and memory how they're doing. This takes a few seconds.");
        });
        return cards;
    }
    // what can't wait, once, above everything: each drive's card below has the rest
    let urgent: Vec<String> = h.drives.iter().filter(|d| d.verdict == Verdict::Critical).map(|d| format!("{} ({})", title(d), d.warnings.first().map_or("critical", |w| w.title)))
        .chain((h.memory.verdict() == Verdict::Critical).then(|| "the memory (errors it couldn't correct)".to_string()))
        .collect();
    if !urgent.is_empty() {
        boxed(ui, &mut cards, |ui| notice(ui, icon::WARNING_CIRCLE, pal().crit, &format!("Needs attention now: {}. Back up what matters first.", urgent.join(", "))));
        ui.add_space(GAP);
    }
    if h.drives.is_empty() {
        boxed(ui, &mut cards, |ui| {
            card_title(ui, icon::HARD_DRIVES, "No drives found", "");
            para(ui, "Cinder found no drives on this PC, so there is no drive health to show.");
        });
        ui.add_space(GAP);
    }
    for d in &h.drives {
        let (rect, clicked) = drive_row(ui, d, live(&d.key), f, now);
        cards.push(rect);
        if clicked {
            state.open = Some(d.key.clone());
        }
        ui.add_space(GAP);
    }
    boxed(ui, &mut cards, |ui| memory_card(ui, &h.memory, &h.tally, h.read_at, (now, offset)));
    cards
}

/// A drive on the overview: its verdict, wear, temperature and worst warning. Clicking opens its details.
fn drive_row(ui: &mut Ui, d: &Drive, live: Option<f32>, f: bool, now: u64) -> (Rect, bool) {
    let wide = ui.available_width() >= 760.0;
    let rect = row(ui, if wide { 80.0 } else { 128.0 }, &[1.0])[0];
    let resp = ui.interact(rect, egui::Id::unique("health-drive").with(&d.key), Sense::click());
    let (glyph, level, color) = mark(d.verdict);
    let wear = d.reading.used.map_or(NONE.into(), |u| format!("{u}%"));
    let heat = live.or(d.reading.temp_c).map_or(NONE.into(), |c| temp(c, f));
    // a temperature from the last health read, not a live one, says so, as the drive's details do
    let read = if live.is_none() && d.reading.temp_c.is_some() { " when read" } else { "" };
    let (status, about) = (status(d, now), sub(d));
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}, {about}. Health: {level}. Lifetime used: {wear}. Temperature: {heat}{read}. {status}", title(d))));
    if !ui.is_rect_visible(rect) {
        return (rect, false);
    }
    let p = ui.painter();
    // a critical drive is outlined in its color: it stands out without a wall of red
    p.rect(rect, RADIUS, pal().card, Stroke::new(1.0, if d.verdict == Verdict::Critical { color } else { pal().border }), StrokeKind::Inside);
    if resp.hovered() {
        p.rect_filled(rect.shrink(1.0), RADIUS, pal().hover);
    }
    if focus_visible(&resp) {
        p.rect_stroke(rect, RADIUS, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
    }
    let inner = rect.shrink(PAD);
    let (left, w) = (inner.left() + 32.0, inner.width() - 32.0 - 24.0);
    p.text(pos2(inner.right(), inner.center().y), Align2::RIGHT_CENTER, icon::CARET_RIGHT, regular(14.0), pal().text3);
    if wide {
        let (y1, y2) = (inner.center().y - 10.0, inner.center().y + 11.0);
        p.text(pos2(inner.left(), inner.center().y), Align2::LEFT_CENTER, glyph, regular(20.0), color);
        // name, wear, temperature, then the verdict and what's wrong
        let col = |from: f32, to: f32, top: &str, bottom: &str, font: FontId| {
            cell(p, left + w * from, w * (to - from) - 12.0, y1, top, font, pal().text);
            cell(p, left + w * from, w * (to - from) - 12.0, y2, bottom, regular(SMALL), pal().text3);
        };
        col(0.0, 0.36, title(d), &about, semibold(BODY));
        col(0.36, 0.50, &wear, "Lifetime used", medium(BODY));
        // (under the figure, where it fits at every width: beside it there is no room)
        col(0.50, 0.64, &heat, if read.is_empty() { "Temperature" } else { "When read" }, medium(BODY));
        col(0.64, 1.0, level, &status, medium(BODY));
    } else {
        let y = |line: f32| inner.top() + 10.0 + line * 23.0;
        p.text(pos2(inner.left(), y(0.0)), Align2::LEFT_CENTER, glyph, regular(20.0), color);
        cell(p, left, w, y(0.0), title(d), semibold(BODY), pal().text);
        cell(p, left, w, y(1.0), &about, regular(SMALL), pal().text3);
        cell(p, left, w, y(2.0), &format!("{level} · Lifetime used: {wear} · Temperature: {heat}{read}"), medium(BODY), pal().text);
        cell(p, left, w, y(3.0), &status, regular(SMALL), pal().text3);
    }
    (rect, resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked())
}

/// Whether the memory corrects errors, and its error counts or why there are none to show.
fn memory_card(ui: &mut Ui, m: &Memory, tally: &Tally, read_at: u64, (now, offset): Clock) {
    titled(ui, icon::MEMORY, "Memory", &format!("Read {}", read_age(read_at, now).0), m.verdict());
    let ecc = match m.ecc {
        Some(true) => format!("Yes ({})", m.ecc_kind),
        Some(false) if m.ecc_kind != "None" => format!("No ({} only detects errors)", m.ecc_kind),
        Some(false) => "No".into(),
        None => "The firmware doesn't say".into(),
    };
    let both = |ce: u64, ue: u64| format!("{} corrected, {} not corrected", count(ce), count(ue));
    let mut rows: Vec<(String, String)> = vec![("Error-correcting memory (ECC)".into(), ecc)];
    match &m.errors {
        Some(e) => {
            rows.push(("Corrected errors".into(), format!("{} {}", count(e.corrected), e.span)));
            rows.push(("Errors it couldn't correct".into(), e.uncorrected.map_or("Not counted".into(), |n| format!("{} {}", count(n), e.span))));
            rows.extend(e.modules.iter().filter(|m| m.1 + m.2 > 0).map(|(label, ce, ue)| (label.clone(), both(*ce, *ue))));
            // the system's counts start over (at a restart on Linux); Cinder's tally carries on
            if tally.since > 0 {
                // where the system counts only corrected errors, so does the tally: no zero for what isn't counted
                let seen = if e.uncorrected.is_some() { both(tally.total[0], tally.total[1]) } else { format!("{} corrected", count(tally.total[0])) };
                rows.push((format!("Seen by Cinder since {}", date(day_of(tally.since, offset(tally.since as i64)))), seen));
            }
        }
        None => rows.push(("Error counts".into(), NONE.into())),
    }
    kv_rows(ui, &rows.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>());
    ui.add_space(8.0);
    if let Some((_, why)) = m.gap.words() {
        para(ui, why);
    }
    if m.errors.as_ref().is_some_and(|e| e.uncorrected.is_none()) {
        para(ui, "Windows stops the PC on a memory error it can't correct rather than counting it, so only corrected errors are shown.");
    }
    match m.verdict() {
        Verdict::Critical => para(ui, "The memory reported errors it couldn't correct. Data may have been damaged: test the memory and replace the faulty module."),
        Verdict::Attention => para(ui, "The memory corrected these errors itself and nothing was lost, but a module that keeps reporting them may be failing. Note which one it is and consider replacing it."),
        _ => {}
    }
}

/// An open drive: what it is and how fresh the reading is, its warnings explained, then every reading.
fn details(ui: &mut Ui, cards: &mut Vec<Rect>, d: &Drive, (temps, range): (&Temps, &Cell<usize>), live: Option<f32>, f: bool, (now, offset): Clock) {
    let r = &d.reading;
    boxed(ui, cards, |ui| {
        titled(ui, icon::HARD_DRIVE, title(d), &sub(d), d.verdict);
        let (age, stale) = read_age(r.at, now);
        para(ui, &match d.verdict {
            _ if r.at == 0 => "Nothing could be read from this drive.".to_string(),
            Verdict::Good => format!("The drive reports no problems. Read {age} from {}.", r.source),
            Verdict::Unknown => format!("The drive's own verdict couldn't be read, so Cinder can't say how it's doing. Read {age} from {}.", r.source),
            _ => format!("Read {age} from {}.", r.source),
        });
        if stale && r.at > now {
            notice(ui, icon::WARNING, pal().warn, "Stale: this PC's clock was changed after this reading, so Cinder can't say how old it is. Press Refresh to read the drive again.");
        } else if stale && r.at > 0 {
            notice(ui, icon::WARNING, pal().warn, &format!("Stale: this reading is {} old, so it may no longer be true. A sleeping hard drive isn't woken for a new one.", span(now.saturating_sub(r.at))));
        }
        if let Some((state, why)) = r.gap.words() {
            notice(ui, icon::INFO, pal().text2, &format!("{state}: {why}"));
        }
        for note in &r.notes {
            para(ui, note);
        }
    });
    if !d.warnings.is_empty() {
        ui.add_space(GAP);
        boxed(ui, cards, |ui| {
            card_title(ui, icon::SHIELD_WARNING, "Warnings", "");
            for w in &d.warnings {
                let (glyph, _, color) = mark(w.level);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(glyph).font(regular(16.0)).color(color));
                    ui.add(Label::new(RichText::new(w.title).font(semibold(BODY)).color(pal().text)).wrap());
                });
                para(ui, &w.text);
            }
        });
    }
    ui.add_space(GAP);
    let today = day_of(now, offset(now as i64));
    let wear = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::HEARTBEAT, "Wear and lifetime", "");
            let life = life_left(r, &d.days, today);
            kv_rows(ui, &[
                ("Lifetime used", r.used.map_or(NONE.into(), |u| if u == 255 { "255% or more".into() } else { format!("{u}%") })),
                ("Estimated life left", match &life {
                    Some(Ok((years, _))) => life_text(*years),
                    Some(Err(why)) => why.split(':').next().unwrap_or(why).to_string(),
                    None => NONE.into(),
                }),
                ("Spare storage left", match (r.spare, r.spare_min) {
                    (Some(left), Some(min)) => format!("{left}% (the drive warns at {min}%)"),
                    _ => NONE.into(),
                }),
                ("Total written", r.written_bytes.map_or(NONE.into(), bytes)),
                ("Total read", r.read_bytes.map_or(NONE.into(), bytes)),
            ]);
            ui.add_space(8.0);
            match &life {
                Some(Ok((_, over))) => para(ui, &format!("An estimate, not a promise: the rated lifetime left if the drive keeps being written as it was over the last {over} days of Cinder's readings. Drives often outlast their rating, and can fail before it.")),
                Some(Err(why)) => para(ui, &format!("{why}.")),
                None if !r.attrs.is_empty() => para(ui, "This drive reports its wear only through maker-specific attributes: they're in the table below, as the drive gives them."),
                None => {}
            }
            // one reading a day, kept by Cinder
            let used: Vec<(u32, f32)> = d.days.iter().filter_map(|x| Some((x.day, x.used? as f32))).collect();
            if let [first, .., last] = used[..] {
                graph(ui, &used.iter().map(|u| u.1).collect::<Vec<_>>(), "Lifetime used over time", |v| format!("{v:.0}%"), pal().text2);
                let written = d.days.iter().filter_map(|x| x.written);
                let wrote = written.clone().next_back().zip(written.clone().next()).map_or(String::new(), |(b, a)| format!(" · {} written in that time", bytes(b.saturating_sub(a))));
                ui.label(RichText::new(format!("Lifetime used, {} to {}{wrote}", date(first.0), date(last.0))).font(regular(SMALL)).color(pal().text3));
            } else if r.used.is_some() {
                // only a drive that reports its wear ever gets the graph
                ui.label(RichText::new("Cinder keeps one reading a day: the wear graph starts once it has two days.").font(regular(SMALL)).color(pal().text3));
            }
        });
    };
    let heat = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::THERMOMETER, "Temperature", "");
            let t = |c: Option<f32>| c.map_or(NONE.into(), |c| temp(c, f));
            let minutes = |m: Option<u64>| m.map_or(NONE.into(), |m| format!("{} min", count(m)));
            let mut rows = vec![
                ("Now", live.map(|c| temp(c, f)).or(r.temp_c.map(|c| format!("{} when read", temp(c, f)))).unwrap_or(NONE.into())),
                ("Warning limit", t(r.warn_c)),
                ("Critical limit", t(r.crit_c)),
            ];
            if r.sensors.len() > 1 {
                rows.push(("The drive's sensors", r.sensors.iter().map(|c| temp(*c, f)).collect::<Vec<_>>().join(", ")));
            }
            if r.nvme_warn.is_some() {
                rows.extend([("Time above the warning limit", minutes(r.warm_min)), ("Time above the critical limit", minutes(r.hot_min))]);
            }
            kv_rows(ui, &rows);
            ui.add_space(8.0);
            let mut picked = range.get().min(RANGES.len() - 1);
            if segmented(ui, "health-temps", &mut picked, &RANGES.map(|r| r.0)) {
                range.set(picked);
            }
            ui.add_space(8.0);
            let small = |ui: &mut Ui, text: &str| ui.add(Label::new(RichText::new(text).font(regular(SMALL)).color(pal().text3)).wrap());
            match temps {
                Temps::Graph(vals, under) => {
                    let vals: Vec<f32> = vals.iter().map(|c| temp_val(*c, f)).collect();
                    graph(ui, &vals, &format!("Temperature over the {}", stretch(picked)), |v| format!("{v:.0} {}", temp_unit(f)), pal().text2);
                    small(ui, under);
                }
                Temps::Nothing(why) => {
                    small(ui, why);
                }
            }
        });
    };
    let errors = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::WARNING_CIRCLE, "Errors and use", "");
            let n = |v: Option<u64>| v.map_or(NONE.into(), count);
            let mut rows = Vec::new();
            if let Some(failing) = r.failing {
                rows.push(("The drive's own verdict (SMART)", if failing { "Failing".to_string() } else { "Passing".to_string() }));
                rows.push(("Bad sectors", n(r.bad_sectors)));
            } else {
                rows.extend([("Media and data errors", n(r.media_errors)), ("Error log entries", n(r.error_log)), ("Unsafe shutdowns", n(r.unsafe_shutdowns))]);
            }
            rows.push(("Power cycles", n(r.power_cycles)));
            rows.push(("Power-on time", r.power_on_h.map_or(NONE.into(), |h| format!("{} h ({} days)", count(h), count(h / 24)))));
            kv_rows(ui, &rows);
            if r.error_log.is_some() {
                ui.add_space(8.0);
                para(ui, "Error log entries count every command the drive turned down, harmless ones included, so they aren't a warning. Unsafe shutdowns are times the power went without notice.");
            }
        });
    };
    let flags = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        let Some(set) = r.nvme_warn else { return };
        boxed(ui, cards, |ui| {
            card_title(ui, icon::SHIELD_CHECK, "The drive's own warning flags", "");
            ui.spacing_mut().item_spacing.y = 0.0;
            for (bit, (level, name, _)) in NVME_FLAGS.iter().enumerate() {
                let raised = set & 1 << bit != 0;
                kv_colored(ui, name, if raised { "Raised" } else { "Clear" }, if raised { mark(*level).2 } else { pal().text }, bit + 1 == NVME_FLAGS.len());
            }
        });
    };
    if ui.available_width() >= 900.0 {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |c| {
            wear(&mut c[0], cards);
            c[0].add_space(GAP);
            errors(&mut c[0], cards);
            heat(&mut c[1], cards);
            c[1].add_space(GAP);
            flags(&mut c[1], cards);
        });
    } else {
        for (n, part) in [&wear as &dyn Fn(&mut Ui, &mut Vec<Rect>), &heat, &errors, &flags].into_iter().enumerate() {
            if n > 0 && (n < 3 || r.nvme_warn.is_some()) {
                ui.add_space(GAP);
            }
            part(ui, cards);
        }
    }
    if !r.attrs.is_empty() {
        ui.add_space(GAP);
        boxed(ui, cards, |ui| {
            card_title(ui, icon::LIST_BULLETS, "SMART attributes", "");
            attr_table(ui, &r.attrs, f);
            ui.add_space(8.0);
            para(ui, "A score runs from the drive's best down toward the value it fails at. Attributes marked maker-specific mean different things on different drives: Cinder shows them as the drive reports them and concludes nothing from them.");
        });
    }
}

/// A small line graph with its highest and lowest value at the right.
pub(super) fn graph(ui: &mut Ui, vals: &[f32], what: &str, label: impl Fn(f32) -> String, color: Color32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
    let (lo, hi) = vals.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{what}: between {} and {}, now {}", label(lo), label(hi), label(vals.iter().rev().copied().find(|v| v.is_finite()).unwrap_or(lo)))));
    let plot = Rect::from_min_max(rect.min + vec2(0.0, 10.0), rect.max - vec2(64.0, 10.0));
    let margin = ((hi - lo) * 0.15).max(1.0);
    let p = ui.painter();
    p.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, pal().grid));
    sparkline(p, plot, vals, color, lo - margin, hi + margin);
    p.text(pos2(rect.right(), plot.top()), Align2::RIGHT_TOP, label(hi), regular(SMALL), pal().text3);
    p.text(pos2(rect.right(), plot.bottom()), Align2::RIGHT_BOTTOM, label(lo), regular(SMALL), pal().text3);
}

/// What an attribute counts, in the unit the system says it has.
fn reading_of(a: &Attr, f: bool) -> String {
    match (a.raw, a.unit) {
        (None, _) => NONE.into(),
        (Some(n), "ms") => format!("{} h", count(n / 3_600_000)),
        (Some(n), "mK") => temp(n as f32 / 1000.0 - 273.15, f),
        (Some(n), "sectors") => format!("{} sectors", count(n)),
        (Some(n), _) => count(n),
    }
}

/// A SATA drive's attributes: name, the drive's score now and at its worst, the score it fails at, and the count
/// behind it.
fn attr_table(ui: &mut Ui, attrs: &[Attr], f: bool) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let line = |ui: &mut Ui, cells: [&str; 5], font: FontId, color: Color32, last: bool| {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: score {}, worst {}, fails at {}, reading {}", cells[0], cells[1], cells[2], cells[3], cells[4])));
        let (p, y) = (ui.painter(), rect.center().y);
        // the numbers sit in fixed columns at the right, the name takes what's left
        cell(p, rect.left(), rect.width() - 336.0, y, cells[0], font.clone(), color);
        for (text, right) in cells[1..].iter().zip([266.0, 196.0, 126.0, 0.0]) {
            p.text(pos2(rect.right() - right, y), Align2::RIGHT_CENTER, text, font.clone(), color);
        }
        if !last {
            p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
        }
    };
    line(ui, ["Attribute", "Score", "Worst", "Fails at", "Reading"], regular(SMALL), pal().text3, false);
    for (n, a) in attrs.iter().enumerate() {
        let score = |v: Option<u32>| v.map_or("—".into(), |v| v.to_string());
        line(ui, [&a.label(), &score(a.value), &score(a.worst), &score(a.threshold), &reading_of(a, f)], regular(BODY), pal().text, n + 1 == attrs.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::{Gap, Health, Reading};
    use egui::{Pos2, Shape};

    const NOW: u64 = 1_800_000_000;

    /// Draws the page at `width` as the app does (twice, the first pass sizing things): each text with where it
    /// was drawn, and the cards' outlines.
    fn draw(width: f32, state: &mut HealthUi, data: &Shared) -> (Vec<(String, Rect)>, Vec<Rect>) {
        draw_at((NOW, |_| 0), width, state, data)
    }

    fn draw_at(clock: Clock, width: f32, state: &mut HealthUi, data: &Shared) -> (Vec<(String, Rect)>, Vec<Rect>) {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| drop(page(state, ui, data, false, clock))).textures_delta.clear();
        let mut cards = Vec::new();
        let mut out = ctx.run_ui(input(), |ui| cards = page(state, ui, data, false, clock));
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect();
        (texts, cards)
    }

    /// Every text lies within a card's padding (give or take a glyph's rounding), except the way back above them.
    fn inside(texts: &[(String, Rect)], cards: &[Rect], at: &str) {
        for (text, r) in texts.iter().filter(|t| t.0 != "Back to Health" && t.0 != icon::ARROW_LEFT) {
            assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{at}: {text:?} at {r:?} is outside every card");
        }
    }

    fn has(texts: &[(String, Rect)], what: &str) -> bool {
        texts.iter().any(|t| t.0.contains(what))
    }

    fn demo_data() -> Shared {
        let mut data = Shared::default();
        data.health = crate::health::demo(NOW);
        demo_temps(&mut data, NOW);
        data
    }

    /// One drive with this reading, judged as the health thread would.
    fn one(reading: Reading) -> Shared {
        let (verdict, warnings) = crate::health::judge(&reading, None);
        let drive = Drive { key: "example".into(), name: "sda".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, kind: "SATA SSD".into(), reading, verdict, warnings, days: Vec::new() };
        let mut data = Shared::default();
        data.health = Health { drives: vec![drive], read_at: NOW, ..Default::default() };
        data
    }

    #[test]
    fn the_overview_has_a_row_for_every_drive_and_the_memory() {
        let mut data = demo_data();
        // the two NVMe drives have a live temperature, as the sampler gives one; the SATA drive only its last health read's
        data.info.disks = data.health.drives.iter().map(|d| crate::sampler::Disk { name: d.name.clone(), model: d.model.clone(), size_gb: d.size_gb, warn_c: None, kind: "", key: d.key.clone() }).collect();
        data.now.disk_temps = vec![41.0, 52.0, f32::NAN, f32::NAN];
        for width in [1100.0, 624.0] {
            let mut state = HealthUi::default();
            let (texts, cards) = draw(width, &mut state, &data);
            assert_eq!(cards.len(), 6, "the urgent banner, four drives and the memory");
            inside(&texts, &cards, &format!("overview at {width}"));
            // each drive by model, size, kind and name; never a serial number
            for what in ["Example SSD 2TB", "Example SSD 1TB", "Example SATA SSD 500GB", "Example USB HDD 4TB", "2,000 GB · NVMe SSD · nvme0n1", "500 GB · SATA SSD · sdc"] {
                assert!(has(&texts, what), "{width}: {what} in {texts:?}");
            }
            // the verdicts, the wear and the worst warning of each
            for what in ["Good", "Attention", "Critical", "Unknown", "3%", "64%", "41 °C", "No warnings · read 4 minutes ago", "Spare storage is at its limit and 1 more", "The drive expects to fail and 2 more", "Not available"] {
                assert!(has(&texts, what), "{width}: {what} in {texts:?}");
            }
            // a temperature that is the last health read's, not a live one (the SATA drive's), says so; a live one doesn't
            let read: Vec<&str> = texts.iter().map(|t| t.0.as_str()).filter(|t| t.to_lowercase().contains("when read")).collect();
            assert_eq!(read, [if width > 760.0 { "When read" } else { "Critical · Lifetime used: Not reported · Temperature: 36 °C when read" }], "{width}: {texts:?}");
            // the critical drive is named once at the top, with its worst warning only
            assert_eq!(texts.iter().filter(|t| t.0.starts_with("Needs attention now: Example SATA SSD 500GB (The drive expects to fail).")).count(), 1);
            // the memory: error-correcting, with counts and Cinder's own tally across restarts
            for what in ["Memory", "Yes (Multi-bit ECC)", "2 in the last 3 days", "0 in the last 3 days", "DIMM_A2", "2 corrected, 0 not corrected", "5 corrected, 0 not corrected", "The memory corrected these errors itself"] {
                assert!(has(&texts, what), "{width}: {what} in {texts:?}");
            }
            assert!(!has(&texts, "DIMM_B2"), "a module without errors takes no line");
            assert!(!has(&texts, "TEST0001") && !has(&texts, "erial"));
            assert_eq!(state.open, None);
        }
        // side by side when wide, stacked lines when narrow: the rows are taller
        let (mut a, mut b) = (HealthUi::default(), HealthUi::default());
        assert!(draw(624.0, &mut a, &data).1[1].height() > draw(1100.0, &mut b, &data).1[1].height());
    }

    #[test]
    fn a_drive_opens_into_its_details() {
        let data = demo_data();
        for width in [1100.0, 624.0] {
            for (n, d) in data.health.drives.iter().enumerate() {
                let mut state = HealthUi { open: Some(d.key.clone()), ..Default::default() };
                let (texts, cards) = draw(width, &mut state, &data);
                inside(&texts, &cards, &format!("drive {n} at {width}"));
                assert!(has(&texts, "Back to Health") && has(&texts, &d.model) && has(&texts, "Wear and lifetime") && has(&texts, "Temperature") && has(&texts, "Errors and use"), "{n} at {width}: {texts:?}");
                assert!(!has(&texts, "Memory"), "the overview's cards make way");
                assert_eq!(state.open.as_deref(), Some(d.key.as_str()), "drawing doesn't close it");
            }
        }
        let open = |n: usize| draw(1100.0, &mut HealthUi { open: Some(data.health.drives[n].key.clone()), ..Default::default() }, &data).0;
        // the healthy NVMe drive: every reading, the six flags by name, both graphs, and an estimate called one
        let t = open(0);
        for what in ["The drive reports no problems. Read 4 minutes ago from UDisks2.", "Lifetime used", "3%", "(estimate)", "An estimate, not a promise", "100% (the drive warns at 10%)", "38.4 TB", "115.2 TB", "82 °C", "85 °C", "41 °C, 47 °C", "0 min", "Media and data errors", "318", "14", "812", "6,120 h (255 days)", "Reliability is degraded", "Clear", "Lifetime used, ", "written in that time", "The last 59 minutes"] {
            assert!(has(&t, what), "{what} in {t:?}");
        }
        assert!(!has(&t, "Raised") && !has(&t, "Warnings") && !has(&t, "SMART attributes"));
        // the worn one: its warnings explained, each with what to do
        let t = open(1);
        for what in ["Warnings", "Spare storage is at its limit", "8% of the drive's spare storage is left and its own limit is 10%. Back up what's on it and plan to replace it.", "Data errors", "64%"] {
            assert!(has(&t, what), "{what} in {t:?}");
        }
        // the failing SATA drive: its own verdict, the attribute table with maker-specific ones named as that, no wear percentage
        let t = open(2);
        for what in ["The drive expects to fail", "Failing", "Bad sectors", "72", "SMART attributes", "5 Reallocated sectors", "64 sectors", "177 Wear leveling count (maker-specific)", "21,300 h", "Fails at", "maker-specific attributes: they're in the table below", "36 °C when read"] {
            assert!(has(&t, what), "{what} in {t:?}");
        }
        assert!(has(&t, NONE) && !has(&t, "The drive's own warning flags") && !has(&t, "(estimate)") && !has(&t, "the wear graph starts"));
        // the drive nothing was read from: said so, with the reason, and every value "Not reported" rather than 0
        let t = open(3);
        assert!(has(&t, "Nothing could be read from this drive.") && has(&t, "Not available: The system's UDisks2 service has no health data for this kind of drive") && has(&t, "No temperature graph yet"), "{t:?}");
        assert!(t.iter().filter(|x| x.0 == NONE).count() >= 12 && !t.iter().any(|x| x.0 == "0" || x.0 == "0%"), "{t:?}");
        // a drive that's gone closes the details
        let mut state = HealthUi { open: Some("unplugged".into()), ..Default::default() };
        assert!(has(&draw(1100.0, &mut state, &data).0, "Memory"));
        assert_eq!(state.open, None);
    }

    #[test]
    fn loading_empty_and_what_could_not_be_read_each_say_so() {
        // nothing read yet: not "no drives", not "no problems"
        let (t, cards) = draw(1100.0, &mut HealthUi::default(), &Shared::default());
        assert!(has(&t, "Reading drive and memory health…") && !has(&t, "No drives found") && !has(&t, "Memory") && cards.len() == 1, "{t:?}");
        inside(&t, &cards, "loading");
        // read, and there are no drives; the memory reports nothing, which is not zero errors
        let mut data = Shared::default();
        data.health.read_at = NOW;
        data.health.memory.gap = Gap::Unsupported("Not reported on this PC: its memory isn't error-correcting, so nothing counts its errors.".into());
        data.health.memory.ecc = Some(false);
        data.health.memory.ecc_kind = "None".into();
        for width in [1100.0, 624.0] {
            let (t, cards) = draw(width, &mut HealthUi::default(), &data);
            inside(&t, &cards, &format!("empty at {width}"));
            assert!(has(&t, "No drives found") && has(&t, "Error counts") && has(&t, "Not reported on this PC: its memory isn't error-correcting") && has(&t, "Unknown"), "{t:?}");
            assert!(!t.iter().any(|x| x.0.starts_with("0 ")) && !has(&t, "Needs attention now"), "{t:?}");
        }
        // error-correcting memory with no errors: a real zero, with what it covers
        data.health.memory = Memory { ecc: Some(true), ecc_kind: "Multi-bit ECC".into(), errors: Some(crate::health::Errors { uncorrected: Some(0), span: "in the last 5 hours".into(), ..Default::default() }), gap: Gap::None };
        let (t, _) = draw(1100.0, &mut HealthUi::default(), &data);
        assert!(t.iter().filter(|x| x.0 == "0 in the last 5 hours").count() == 2 && has(&t, "Good") && !has(&t, "Error counts"), "{t:?}");
        // Windows counts no uncorrected errors: said, not shown as 0
        data.health.memory.errors.as_mut().unwrap().uncorrected = None;
        data.health.tally = Tally { total: [3, 0], since: NOW - 86400, ..Default::default() };
        let (t, _) = draw(1100.0, &mut HealthUi::default(), &data);
        assert!(has(&t, "Not counted") && has(&t, "Windows stops the PC") && t.iter().any(|x| x.0 == "3 corrected") && !has(&t, "not corrected"), "{t:?}");
        // the date is this PC's own: NOW is the morning of 15 January in UTC, and still the 14th in Alaska
        assert!(has(&t, "Seen by Cinder since Jan 14, 2027") && has(&draw_at((NOW, |_| -9 * 3600), 1100.0, &mut HealthUi::default(), &data).0, "Seen by Cinder since Jan 13, 2027"), "{t:?}");
        // where the clocks went forward since, it is by that day's time: 23:00 on the 13th, an hour later by today's
        let forward: Clock = (NOW, |t| if t < NOW as i64 - 3600 { -9 * 3600 } else { -8 * 3600 });
        assert!(has(&draw_at(forward, 1100.0, &mut HealthUi::default(), &data).0, "Seen by Cinder since Jan 13, 2027"));
        // unsupported, permission-restricted and failed readings, each in its own words, on the row and in the details
        for (gap, state, why) in [
            (Gap::Unsupported("This drive has no self-check (SMART), so it reports nothing about its health.".into()), "Not available", "has no self-check"),
            (Gap::Restricted("This system only lets an administrator read drive health from its UDisks2 service. Cinder doesn't ask for those rights.".into()), "Needs more rights", "Cinder doesn't ask for those rights"),
            (Gap::Failed("The system's UDisks2 service didn't answer in time. Press Refresh to try again.".into()), "Couldn't be read", "didn't answer in time"),
        ] {
            let data = one(Reading { gap, ..Default::default() });
            for width in [1100.0, 624.0] {
                let (t, cards) = draw(width, &mut HealthUi::default(), &data);
                inside(&t, &cards, &format!("{state} at {width}"));
                assert!(has(&t, state) && has(&t, "Unknown") && has(&t, NONE) && !has(&t, "Good") && !has(&t, "No warnings"), "{state}: {t:?}");
                let (t, cards) = draw(width, &mut HealthUi { open: Some("example".into()), ..Default::default() }, &data);
                inside(&t, &cards, &format!("{state} details at {width}"));
                assert!(has(&t, &format!("{state}: ")) && has(&t, why) && has(&t, "Nothing could be read from this drive."), "{state}: {t:?}");
            }
        }
        // only the temperature could be read (no UDisks2): shown with where it came from, and the health stays unknown
        let hwmon = Reading { at: NOW - 30, source: "Linux's own sensor", temp_c: Some(44.0), warn_c: Some(81.85), gap: Gap::Unsupported("Cinder reads drive health on Linux from the system's UDisks2 service, which isn't installed here (the package is usually called udisks2).".into()), notes: vec!["Only what Linux's own sensor driver passes on is shown.".into()], ..Default::default() };
        let (t, _) = draw(1100.0, &mut HealthUi { open: Some("example".into()), ..Default::default() }, &one(hwmon));
        assert!(has(&t, "The drive's own verdict couldn't be read, so Cinder can't say how it's doing. Read just now from Linux's own sensor.") && has(&t, "44 °C when read") && has(&t, "82 °C") && has(&t, "Only what Linux's own sensor driver passes on is shown."), "{t:?}");
        // a reading older than half an hour is marked stale on the row and explained in the details
        let old = one(Reading { at: NOW - 3 * 3600, source: "UDisks2", failing: Some(false), ..Default::default() });
        assert!(has(&draw(1100.0, &mut HealthUi::default(), &old).0, "No warnings · read 3 hours ago (stale)"));
        let (t, cards) = draw(624.0, &mut HealthUi { open: Some("example".into()), ..Default::default() }, &old);
        inside(&t, &cards, "stale details");
        assert!(has(&t, "Stale: this reading is 3 hours old"), "{t:?}");
        assert!(!has(&draw(1100.0, &mut HealthUi::default(), &one(Reading { at: NOW - 1700, failing: Some(false), ..Default::default() })).0, "stale"));
        // one stamped by a clock that ran ahead: never "just now", and no made-up age
        let ahead = one(Reading { at: NOW + 5 * 3600, source: "Windows", failing: Some(false), ..Default::default() });
        assert!(has(&draw(1100.0, &mut HealthUi::default(), &ahead).0, "No warnings · read at an unknown time (stale)"));
        let (t, _) = draw(1100.0, &mut HealthUi { open: Some("example".into()), ..Default::default() }, &ahead);
        assert!(has(&t, "Read at an unknown time from Windows.") && has(&t, "Stale: this PC's clock was changed after this reading") && !has(&t, "minutes old") && !has(&t, "just now"), "{t:?}");
        // the saved history couldn't be read: its notice heads the page
        let mut data = demo_data();
        data.health.problems = vec!["The saved drive health history couldn't be read (expected value at line 1 column 1), so wear over time starts again from today. The old file was kept as /home/alex/.config/cinder/drive-health.bad.json.".into()];
        for width in [1100.0, 624.0] {
            let (t, cards) = draw(width, &mut HealthUi::default(), &data);
            inside(&t, &cards, &format!("problem at {width}"));
            assert!(t.iter().any(|x| x.0.starts_with("The saved drive health history couldn't be read")) && cards.len() == 7, "{t:?}");
        }
    }

    #[test]
    fn a_longer_temperature_range_comes_from_what_is_saved() {
        let data = demo_data();
        let key = data.health.drives[0].key.clone();
        let open = |range: usize| HealthUi { open: Some(key.clone()), range, ..Default::default() };
        let texts = |state: &mut HealthUi, data: &Shared| draw(1100.0, state, data).0;
        // nothing read yet (a test starts no worker), then nothing saved while recording is off: said, not drawn empty
        let mut state = open(1);
        assert!(has(&texts(&mut state, &data), "Reading the saved temperatures…"));
        state.slot.lock().unwrap().got = Some(((key.clone(), 1, 0), Ok(Vec::new())));
        let t = texts(&mut state, &data);
        assert!(has(&t, "Nothing is saved for this time: drive activity isn't being recorded. Turn it on in Settings, under History and recording: Drive activity") && !has(&t, "Gaps are"), "{t:?}");
        // recording on and still nothing: the drive reports no temperature, or Cinder hasn't been open ten minutes
        let ctl = crate::sampler::Control::new(1000, None, false);
        ctl.storage_days.store(90, std::sync::atomic::Ordering::Relaxed);
        let mut on = demo_data();
        on.storage = crate::storage::Activity::load(&ctl);
        assert!(has(&texts(&mut state, &on), "Nothing is saved for this drive over this time."));
        // a file that couldn't be read is said as that
        state.slot.lock().unwrap().got = Some(((key.clone(), 1, 0), Err("The saved temperatures couldn't be read: Permission denied (os error 13).".into())));
        assert!(has(&texts(&mut state, &data), "Permission denied"));
        // saved points land on their ten minutes, the hour in memory goes over the end, and the rest is a gap
        state.slot.lock().unwrap().got = Some(((key.clone(), 1, 0), Ok(vec![(NOW as i64 - 86400, 30.0), (NOW as i64 - 43200, 35.0), (NOW as i64 + 600, 99.0)])));
        let Temps::Graph(vals, under) = temps(&state, &key, &data, NOW, &egui::Context::default()) else { panic!("no graph") };
        assert_eq!((vals.len(), vals[0], vals[72], vals[143].round()), (144, 30.0, 35.0, 38.0));
        assert_eq!(vals.iter().filter(|v| v.is_finite()).count(), 2 + 6, "two saved points and the last hour's six");
        assert_eq!(under, "The last 24 hours. Gaps are times Cinder wasn't open or wasn't recording. Drive activity isn't being recorded now, so nothing new is saved.");
        let t = texts(&mut state, &data);
        assert!(has(&t, "The last 24 hours. Gaps are times") && has(&t, "30 °C") && !t.iter().any(|x| x.0.contains("NaN")), "{t:?}");
        // another drive's or another range's points are never drawn in their place
        assert!(has(&texts(&mut open(2), &data), "Reading the saved temperatures…"));
        assert_eq!([stretch(0), stretch(2), stretch(9)], ["last hour", "last 7 days", "last 30 days"]);
    }

    #[test]
    fn the_last_hours_graph_leaves_a_gap_where_nothing_was_read() {
        // a minute of samples, 39 minutes of sleep, another minute: as wide on the graph as it was in time
        let (t, line) = (NOW as i64 - 2460, |from: i64, c: f32| (0..=60).map(move |s| (from + s, c)));
        let (first, vals) = by_second(line(t, 40.0).chain(line(t + 2400, 50.0)).collect()).unwrap();
        assert_eq!((first, vals.len(), vals.iter().filter(|v| v.is_nan()).count()), (t, 2461, 2339));
        assert!(vals[..=60].iter().all(|v| *v == 40.0) && vals[61..2400].iter().all(|v| v.is_nan()) && vals[2400..].iter().all(|v| *v == 50.0));
        // samples up to a minute apart, however unevenly, are one line; two in the same second are one value
        let (_, vals) = by_second(vec![(t, 40.0), (t, 41.0), (t + 1, 42.0), (t + 6, 43.0), (t + 66, 44.0)]).unwrap();
        assert_eq!((vals.len(), vals[0], vals[1], vals[6], vals[36], vals[66]), (67, 41.0, 42.0, 43.0, 43.5, 44.0));
        // the clock was set back five hours: only what came since, and never a graph from the future
        let (first, vals) = by_second(line(t + 5 * 3600, 60.0).chain(line(t, 40.0)).collect()).unwrap();
        assert_eq!((first, vals), (t, vec![40.0; 61]));
        assert!(by_second(Vec::new()).is_none() && by_second(vec![(t, 40.0), (t, 40.0)]).is_none());
        // and the page draws it as that
        let mut data = demo_data();
        let key = data.health.drives[0].key.clone();
        let disk = crate::sampler::Disk { name: "nvme0n1".into(), key: key.clone(), ..Default::default() };
        data.storage = Default::default();
        for s in (0..60).chain(2400..2460) {
            data.storage.feed_for_tests(&crate::sampler::Sample { t: s as f64, disk_temps: vec![40.0], ..Default::default() }, std::slice::from_ref(&disk), t + s);
        }
        let Temps::Graph(vals, under) = temps(&HealthUi::default(), &key, &data, NOW, &egui::Context::default()) else { panic!("no graph") };
        assert!(vals[1000].is_nan() && vals[10] == 40.0 && under == "The last 41 minutes", "{under}");
    }

    #[test]
    fn long_names_and_many_warnings_stay_in_their_cards() {
        let mut data = demo_data();
        let d = &mut data.health.drives[1];
        d.model = "Example Solid State Drive With A Very Long Model Name 1TB Rev 2 (OEM)".into();
        d.reading.nvme_warn = Some(0b11_1111);
        d.reading.used = Some(255);
        (d.verdict, d.warnings) = crate::health::judge(&d.reading, None);
        assert_eq!(d.warnings.len(), 8);
        data.health.memory.errors.as_mut().unwrap().modules = (0..6).map(|n| (format!("CPU_SrcID#0_MC#0_Chan#{n}_DIMM#0 (a long label)"), 1_234_567, 2)).collect();
        for width in [1100.0, 624.0] {
            let (t, cards) = draw(width, &mut HealthUi::default(), &data);
            inside(&t, &cards, &format!("overview at {width}"));
            assert!(has(&t, "1,234,567 corrected, 2 not corrected"));
            let (t, cards) = draw(width, &mut HealthUi { open: Some(data.health.drives[1].key.clone()), ..Default::default() }, &data);
            inside(&t, &cards, &format!("details at {width}"));
            assert!(t.iter().filter(|x| x.0 == "Raised").count() == 6 && has(&t, "255% or more"), "{t:?}");
        }
    }

    #[test]
    fn numbers_ages_and_the_estimate_in_words() {
        assert_eq!([count(0), count(999), count(1000), count(1_234_567), count(u64::MAX)], ["0", "999", "1,000", "1,234,567", "18,446,744,073,709,551,615"]);
        assert_eq!([bytes(0), bytes(4_500_000_000), bytes(512_000_000_000), bytes(38_400_000_000_000), bytes(2_048_000_000_000_000)], ["0.0 GB", "4.5 GB", "512 GB", "38.4 TB", "2,048.0 TB"]);
        assert_eq!([read_age(NOW, NOW), read_age(NOW - 89, NOW), read_age(NOW - 240, NOW), read_age(NOW - STALE_S, NOW), read_age(NOW - STALE_S - 1, NOW), read_age(NOW + 5, NOW)], [("just now".to_string(), false), ("just now".into(), false), ("4 minutes ago".into(), false), ("30 minutes ago".into(), false), ("30 minutes ago".into(), true), ("just now".into(), false)]);
        assert_eq!([read_age(NOW + 90, NOW), read_age(NOW + 5 * 3600, NOW)], [("just now".to_string(), false), ("at an unknown time".into(), true)]);
        assert_eq!([life_text(40.0), life_text(6.4), life_text(1.2), life_text(0.5), life_text(0.05)], ["More than 10 years (estimate)", "About 6 years (estimate)", "About a year (estimate)", "About 6 months (estimate)", "About a month or less (estimate)"]);
        let attr = |raw: Option<u64>, unit: &'static str| Attr { raw, unit, ..Default::default() };
        assert_eq!([reading_of(&attr(Some(76_680_000_000), "ms"), false), reading_of(&attr(Some(309_150), "mK"), false), reading_of(&attr(Some(64), "sectors"), false), reading_of(&attr(Some(1880), ""), false), reading_of(&attr(Some(5), "?"), false), reading_of(&attr(None, ""), false)], ["21,300 h", "36 °C", "64 sectors", "1,880", "5", NONE]);
    }
}
