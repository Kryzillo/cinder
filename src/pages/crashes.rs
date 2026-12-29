//! The Health page's Crashes and errors part: what the system's logs hold, newest first, from `Shared::crashes`. An event
//! opens where it is into its facts and what Cinder recorded before it. A log that can't be read is named at the top.
//! Nothing here says why something crashed: a category comes with how sure it is, and what came before is only that.

use crate::app::App;
use crate::crashes::{BEFORE_S, Before, Crashes, Event, Part, Severity};
use crate::health::{Gap, date, day_of, span};
use crate::sampler::{Shared, why};
use crate::theme::*;
use crate::trail::Line;
use crate::widgets::*;
use egui::accesskit::Role;
use egui::{Align, Align2, Color32, Label, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::sync::{Arc, Mutex};

const LEVELS: [&str; 4] = ["All levels", "Critical", "Medium", "Low"];
const TIMES: [(&str, u64); 4] = [("24 hours", 86400), ("7 days", 7 * 86400), ("30 days", 30 * 86400), ("All time", u64::MAX)];
/// Now (unix seconds), and how many seconds local time is ahead of a Unix time.
type Clock = (u64, fn(i64) -> i64);
/// An event's place in the list may change; this doesn't.
type Key = (u64, String);

/// The part's own state.
pub struct CrashUi {
    query: String,
    part: Option<Part>,
    level: usize,
    time: usize,
    open: Option<Key>,
    /// "Clear history" was pressed and waits for an answer.
    clearing: bool,
    /// What a worker thread read of the sensor log for the open event (its key and `last`).
    slot: Arc<Mutex<Option<Slot>>>,
}

/// The event asked for, and what was read once it has been.
type Slot = ((Key, u64), Option<Before>);

impl Default for CrashUi {
    fn default() -> Self {
        CrashUi { query: String::new(), part: None, level: 0, time: 3, open: None, clearing: false, slot: Default::default() }
    }
}

/// What the page's buttons ask for.
#[derive(Default, PartialEq, Debug)]
struct Asked {
    report: bool,
    clear: bool,
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let now = crate::tune::unix_now();
    data.crashes.seen(now);
    let (asked, _) = page(&mut app.health_ui.crashes, ui, data, app.settings.fahrenheit, app.settings.trail, app.busy.is_none(), (now, crate::sys::local_offset));
    if asked.report {
        let ctx = ui.ctx().clone();
        app.create_report(&ctx, data, None);
    }
    if asked.clear {
        data.crashes.clear(now);
    }
}

fn key(e: &Event) -> Key {
    // (`at` can move back as older repeats turn up; together with the title and code that is still one event)
    (e.at, format!("{}{}{}", e.title, e.code, e.program))
}

fn mark(s: Severity) -> (&'static str, &'static str, Color32) {
    match s {
        Severity::Critical => (icon::WARNING_CIRCLE, "Critical", pal().crit),
        Severity::Medium => (icon::WARNING, "Medium", pal().warn),
        Severity::Low => (icon::INFO, "Low", pal().text3),
    }
}

/// "Dec 29, 2026, 14:03".
fn when(unix: u64, offset: fn(i64) -> i64) -> String {
    let local = offset(unix as i64);
    let s = (unix as i64 + local).rem_euclid(86400);
    format!("{}, {:02}:{:02}", date(day_of(unix, local)), s / 3600, s % 3600 / 60)
}

fn para(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
}

fn notice(ui: &mut Ui, glyph: &str, color: Color32, text: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(glyph).font(regular(16.0)).color(color));
        ui.add(Label::new(RichText::new(text).font(regular(BODY)).color(pal().text)).wrap());
    });
}

/// How the list stands with nothing in it to show: never "no problems" while a log is closed to Cinder.
fn nothing(c: &Crashes, filtered: bool, now: u64) -> String {
    if filtered {
        return "Nothing in the list matches these filters.".into();
    }
    if c.read_at == 0 {
        return "Reading the system's logs. The first time takes a few seconds.".into();
    }
    let closed: Vec<&str> = c.sources.iter().filter(|s| s.gap != Gap::None).map(|s| s.name).collect();
    if c.cleared > 0 && closed.is_empty() {
        return "Nothing new since the list was cleared.".into();
    }
    if closed.len() == c.sources.len() {
        return "None of the system's logs could be read, so Cinder can't tell whether there were crashes or errors.".into();
    }
    let since = if c.since == 0 { String::new() } else { format!(" in the last {}", span(now.saturating_sub(c.since))) };
    if closed.is_empty() { format!("The system logged no crashes or errors{since}.") } else { format!("Nothing found{since} in the logs that could be read. Not read: {}.", closed.join(", ")) }
}

/// Draws the part; gives what its buttons ask for and each card's outline. `free`: no other job of Cinder's runs.
fn page(state: &mut CrashUi, ui: &mut Ui, data: &Shared, f: bool, trail: bool, free: bool, (now, offset): Clock) -> (Asked, Vec<Rect>) {
    let c = &data.crashes;
    let (mut asked, mut cards) = (Asked::default(), Vec::new());
    let mut boxed = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        cards.push(ui.scope(|ui| card(ui, |ui| add(ui))).response.rect);
        ui.add_space(GAP);
    };
    for problem in &c.problems {
        boxed(ui, &mut |ui| notice(ui, icon::WARNING, pal().warn, problem));
    }
    boxed(ui, &mut |ui| {
        let read = if c.read_at == 0 { String::new() } else { format!("Read {}", if now.saturating_sub(c.read_at) < 90 { "just now".into() } else { format!("{} ago", span(now.saturating_sub(c.read_at))) }) };
        card_title(ui, icon::WARNING_OCTAGON, "Crashes and errors", &read);
        para(ui, "What the system's own logs hold about crashes, sudden restarts and errors that parts of this PC reported. Cinder only reads them.");
        for s in &c.sources {
            if let Some((state, why)) = s.gap.words() {
                notice(ui, icon::LOCK_SIMPLE, pal().text3, &format!("{}: {state}. {why}", s.name));
            } else if s.full {
                notice(ui, icon::INFO, pal().text3, &format!("{} holds more than Cinder reads at once, so its oldest entries are left out.", s.name));
            }
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            asked.report = ui.add_enabled_ui(free, |ui| button(ui, Some(icon::FILE_ZIP), "Save diagnostic report", Kind::Secondary)).inner.on_hover_text("Saves a zip to your Desktop with this PC's hardware, its drivers, this list, the sensor log's last days and Cinder's logs. Your name, addresses, serial numbers and the names of games and programs are left out. Nothing is uploaded.").clicked();
            state.clearing |= ui.add_enabled_ui(!c.events.is_empty(), |ui| button(ui, Some(icon::TRASH), "Clear history", Kind::Ghost)).inner.clicked();
        });
    });
    let filtered = !state.query.trim().is_empty() || state.part.is_some() || state.level != 0 || state.time != 3;
    let shown: Vec<&Event> = c.events.iter().filter(|e| {
        state.part.is_none_or(|p| e.part == p)
            && [None, Some(Severity::Critical), Some(Severity::Medium), Some(Severity::Low)][state.level.min(3)].is_none_or(|s| e.severity == s)
            // (one from while the clock ran ahead is never too old)
            && now.saturating_sub(e.last / 1000) <= TIMES[state.time.min(3)].1
            && e.matches(&state.query)
    }).collect();
    boxed(ui, &mut |ui| {
        card_title(ui, icon::LIST_BULLETS, "Events", &match shown.len() {
            0 => String::new(),
            1 => "1 event".into(),
            n => format!("{n} events"),
        });
        ui.horizontal(|ui| {
            search(ui, &mut state.query, "Search events", 220.0);
            let label = state.part.map_or("All categories", Part::name);
            egui::ComboBox::from_id_salt("crash-part").width(170.0).icon(caret).selected_text(label).show_ui(ui, |ui| {
                for p in std::iter::once(None).chain(Part::ALL.map(Some)) {
                    if ui.selectable_label(state.part == p, p.map_or("All categories", Part::name)).clicked() {
                        state.part = p;
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            segmented(ui, "crash-level", &mut state.level, &LEVELS);
            segmented(ui, "crash-time", &mut state.time, &TIMES.map(|t| t.0));
        });
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(6.0);
        if shown.is_empty() {
            para(ui, &nothing(c, filtered && !c.events.is_empty(), now));
        }
        for (i, e) in shown.iter().enumerate() {
            let open = state.open.as_ref() == Some(&key(e));
            if event_row(ui, e, open, offset).clicked() {
                state.open = (!open).then(|| key(e));
            }
            if open {
                ui.scope(|ui| detail(state, ui, e, data, f, trail, offset));
            }
            if i + 1 < shown.len() {
                let line = ui.available_rect_before_wrap();
                ui.painter().hline(line.x_range(), line.top().round() - 0.5, Stroke::new(1.0, pal().border));
            }
        }
    });
    if state.clearing {
        let resp = modal("clear-crashes").show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Clear this list?").font(semibold(TITLE)).color(pal().text));
            ui.add_space(6.0);
            para(ui, "This only clears Cinder's list. The system's own logs stay as they are, and Cinder won't list again what they already hold. This can't be undone.");
            ui.add_space(18.0);
            let mut done = None;
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if button(ui, None, "Clear history", Kind::Danger).clicked() {
                    done = Some(true);
                }
                if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                    done = Some(false);
                }
            });
            done
        });
        state.clearing = resp.inner.is_none() && !resp.should_close();
        asked.clear = resp.inner == Some(true);
    }
    (asked, cards)
}

/// An event's row: what happened, and under it when, how often, the category and the program. Clicking opens it.
fn event_row(ui: &mut Ui, e: &Event, open: bool, offset: fn(i64) -> i64) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    let (glyph, level, color) = mark(e.severity);
    let times = if e.count > 1 { format!("{} times", e.count) } else { String::new() };
    let sub = [when(e.last / 1000, offset).as_str(), &times, e.part.name(), &e.code, &e.program].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
    resp.widget_info(|| WidgetInfo::selected(Role::Button, true, open, format!("{level}: {}. {sub}", e.title)));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    if resp.hovered() || open {
        p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, pal().hover);
    }
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand2(vec2(8.0, 0.0)), 8, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
    }
    let (left, right, y) = (rect.left() + 28.0, rect.right() - 98.0, rect.center().y);
    p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, glyph, regular(18.0), color);
    cell(p, left, right - left, y - 9.0, &e.title, medium(BODY), pal().text);
    cell(p, left, right - left, y + 10.0, &sub, regular(SMALL), pal().text2);
    p.text(pos2(rect.right() - 26.0, y), Align2::RIGHT_CENTER, level, medium(SMALL), pal().text2);
    p.text(pos2(rect.right(), y), Align2::RIGHT_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, regular(14.0), pal().text3);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// What the sensor log holds from before `e`, read by a thread: None until it has.
fn read_before(state: &CrashUi, e: &Event, ctx: &egui::Context) -> Option<Before> {
    let want = (key(e), e.last);
    let mut slot = state.slot.lock().unwrap_or_else(|e| e.into_inner());
    // (the tests put what they want drawn in the slot themselves)
    if slot.as_ref().is_none_or(|s| s.0 != want) && !cfg!(test) {
        *slot = Some((want.clone(), None));
        let (shared, ctx, e, for_) = (state.slot.clone(), ctx.clone(), e.clone(), want.clone());
        let read = move || {
            let got = crate::crashes::before(&e, &crate::settings::trail_dir());
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = slot.as_mut().filter(|s| s.0 == for_) {
                s.1 = Some(got);
                ctx.request_repaint();
            }
        };
        if std::thread::Builder::new().name("crash-before".into()).spawn(read).is_err() {
            *slot = Some((want.clone(), Some(Before::default())));
        }
    }
    slot.as_ref().filter(|s| s.0 == want).and_then(|s| s.1.clone())
}

fn detail(state: &CrashUi, ui: &mut Ui, e: &Event, data: &Shared, f: bool, trail: bool, offset: fn(i64) -> i64) {
    ui.add_space(8.0);
    if !e.text.is_empty() {
        para(ui, &e.text);
        ui.add_space(6.0);
    }
    let s = |t: &str| t.to_string();
    let mut rows = vec![("When", when(e.last / 1000, offset))];
    if e.count > 1 {
        rows = vec![("How often", format!("{} times", e.count)), ("First", when(e.at / 1000, offset)), ("Last", when(e.last / 1000, offset))];
    }
    let before = read_before(state, e, ui.ctx());
    if let Some(down) = e.down {
        // the system's last note, or Cinder's own later minutes
        let alive = before.as_ref().map_or(0, |b| b.until).max(down / 1000);
        rows.push(("The PC went down", format!("After {}", when(alive, offset))));
    }
    rows.extend([("Code", s(&e.code)), ("Program", s(&e.program)), ("In the file", s(&e.module))].into_iter().filter(|r| !r.1.is_empty()));
    rows.extend(e.facts.iter().map(|x| (x.0.as_str(), s(&x.1))));
    rows.push(("Category", format!("{} (confidence: {})", e.part.name(), e.confidence.name().to_lowercase())));
    super::kv_rows(ui, &rows);
    ui.add_space(6.0);
    para(ui, &format!("Why this category: {}", e.why));
    ui.add_space(14.0);
    ui.label(RichText::new("What Cinder recorded before this").font(semibold(BODY)).color(pal().text));
    ui.add_space(4.0);
    let Some(b) = before else {
        para(ui, "Reading the sensor log…");
        return ui.add_space(12.0);
    };
    let context = context(&b, data, offset);
    if b.lines.is_empty() && context.is_empty() {
        let mut text = s(if b.closed { "Nothing: Cinder was closed before this happened." } else { "Nothing: Cinder has no readings from before this." });
        if !trail {
            text += " The sensor log is off. Turn it on in Settings, under History and recording.";
        }
        para(ui, &text);
        return ui.add_space(12.0);
    }
    para(ui, "This doesn't show the cause.");
    if b.loose && !b.lines.is_empty() {
        para(ui, &format!("Nothing says exactly when the PC went down. These are the last readings Cinder saved, up to {}.", when(b.until, offset)));
    }
    for line in &context {
        para(ui, line);
    }
    if !b.lines.is_empty() {
        ui.add_space(6.0);
        minutes(ui, &b.lines, f, offset);
    }
    ui.add_space(12.0);
}

/// Throttling, games and Cinder's own tests in the ten minutes before, one sentence each.
fn context(b: &Before, data: &Shared, offset: fn(i64) -> i64) -> Vec<String> {
    let (from, to) = (b.until.saturating_sub(BEFORE_S), b.until);
    let mut out = Vec::new();
    if b.closed {
        return out;
    }
    let tests: std::collections::BTreeSet<&str> = b.lines.iter().filter_map(|l| l.test.as_deref()).collect();
    out.extend(tests.into_iter().map(|t| format!("Cinder was running a test: {t}.")));
    let sessions = data.sessions.open.iter().map(|l| &l.s).chain(&data.sessions.list);
    out.extend(sessions.filter(|s| s.start <= to && s.end >= from).map(|s| format!("A game was running: {}.", s.name)).take(3));
    let events = data.history.live().chain(&data.history.events);
    for e in events.filter(|e| e.start <= to && e.start + e.secs as u64 >= from).take(4) {
        let part = if e.device == crate::history::CPU { "processor" } else { "graphics card" };
        out.push(format!("The {part} was held back from {} for {} seconds: {}.", when(e.start, offset), e.secs.round(), why::text(e.why).to_lowercase()));
    }
    // what the minutes themselves note, where the thermal history has no event for it
    let held = b.lines.iter().filter_map(|l| l.held).fold([0u8; 2], |a, h| [a[0] | h[0], a[1] | h[1]]);
    for (bits, part) in held.into_iter().zip(["processor", "graphics card"]).filter(|h| h.0 != 0 && !out.iter().any(|o| o.starts_with(&format!("The {} was held", h.1)))).collect::<Vec<_>>() {
        out.push(format!("The {part} was held back at times: {}.", why::text(bits).to_lowercase()));
    }
    if b.lines.iter().any(|l| l.battery == Some(true)) {
        out.push("The PC was running from its battery.".into());
    }
    if let Some(mv) = b.lines.iter().filter_map(|l| l.core_mv).reduce(f32::max) {
        out.push(format!("Highest core voltage the processor asked for: {:.3} V.", mv / 1000.0));
    }
    out
}

/// The minutes as a table: each reading's highest in that minute, and the average where the highest says little.
fn minutes(ui: &mut Ui, lines: &[Line], f: bool, offset: fn(i64) -> i64) {
    type Col = (&'static str, &'static str, usize);
    // (the hottest spot where the card has one, called that: it runs well above the card's edge)
    let (gpu, hot) = if lines.iter().any(|l| l.v.contains_key("gpu_hot_c")) { ("Hotspot", "gpu_hot_c") } else { ("GPU temp", "gpu_c") };
    let cols: [Col; 8] = [("CPU temp", "cpu_c", 1), ("CPU power", "cpu_w", 1), ("CPU use", "cpu_pct", 0), ("CPU clock", "cpu_mhz", 0), (gpu, hot, 1), ("GPU power", "gpu_w", 1), ("GPU use", "gpu_pct", 0), ("RAM", "ram_gb", 1)];
    let value = |l: &Line, (_, key, i): Col| -> String {
        let Some(v) = l.v.get(key).map(|v| v[i]) else { return "—".into() };
        match key {
            k if k.ends_with("_c") => temp(v, f),
            k if k.ends_with("_w") => format!("{} W", num(v, 0)),
            k if k.ends_with("_pct") => format!("{}%", num(v, 0)),
            k if k.ends_with("_mhz") => clock_text(v),
            _ => format!("{} GB", num(v, 1)),
        }
    };
    let row = |ui: &mut Ui, cells: &[String], head: bool| {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, cells.join(", ")));
        let w = (rect.width() - 46.0) / (cells.len() - 1) as f32;
        let (font, color) = (regular(SMALL), if head { pal().text3 } else { pal().text });
        for (i, text) in cells.iter().enumerate() {
            if i == 0 {
                cell(ui.painter(), rect.left(), 44.0, rect.center().y, text, font.clone(), color);
            } else {
                ui.painter().text(pos2(rect.left() + 46.0 + w * i as f32, rect.center().y), Align2::RIGHT_CENTER, text, font.clone(), color);
            }
        }
    };
    row(ui, &std::iter::once("Time".to_string()).chain(cols.map(|c| c.0.into())).collect::<Vec<_>>(), true);
    for l in lines {
        let time = when(l.t, offset).rsplit(' ').next().unwrap_or("").to_string();
        row(ui, &std::iter::once(time).chain(cols.map(|c| value(l, c))).collect::<Vec<_>>(), false);
    }
    ui.add(Label::new(RichText::new("One line a minute. Temperatures, power and memory are the highest of each minute, use and clocks its average. A dash means nothing was reported. The last minute or two before a sudden stop can be missing.").font(regular(SMALL)).color(pal().text3)).wrap());
}

/// Made-up events for the screenshots; with `open` the blue screen's details, and the minutes before it.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, open: bool) {
    let now = crate::tune::unix_now();
    data.crashes = crate::crashes::demo(now);
    data.crashes.seen(now);
    app.health_ui.section = super::health::Section::Crashes;
    app.health_ui.crashes = demo_ui(data, open);
}

#[cfg(test)]
fn demo_ui(data: &Shared, open: bool) -> CrashUi {
    let e = data.crashes.events.iter().find(|e| e.code == "0x116").unwrap();
    let end = e.down.unwrap() / 1000;
    let line = |i: u64| {
        let v = [("cpu_c", 71.0), ("cpu_w", 142.0), ("cpu_pct", 38.0), ("cpu_mhz", 4850.0), ("gpu_c", 74.0), ("gpu_hot_c", 92.0), ("gpu_w", 341.0), ("gpu_pct", 98.0), ("gpu_mhz", 2510.0), ("ram_gb", 18.4)];
        Line { t: (end / 60 - 10 + i) * 60, n: 60, boot: None, v: v.iter().map(|(k, x)| (k.to_string(), [x + i as f32 / 4.0, x + 4.0 + i as f32 / 4.0])).collect(), core_mv: Some(1287.0), held: Some([0, why::POWER]), battery: Some(false), test: Some("GPU stress test".into()), closed: false }
    };
    let before = Before { lines: (0..10).map(line).collect(), until: end, loose: false, closed: false };
    CrashUi { open: open.then(|| key(e)), slot: Arc::new(Mutex::new(Some(((key(e), e.last), Some(before))))), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crashes::Source;
    use egui::{Pos2, Shape};

    const NOW: u64 = 1_800_000_000;

    fn draw(width: f32, state: &mut CrashUi, data: &Shared) -> (Vec<(String, Rect)>, Vec<Rect>) {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
        let mut cards = Vec::new();
        for _ in 0..2 {
            ctx.run_ui(input(), |ui| drop(page(state, ui, data, false, true, true, (NOW, |_| 3600)))).textures_delta.clear();
        }
        let mut out = ctx.run_ui(input(), |ui| cards = page(state, ui, data, false, true, true, (NOW, |_| 3600)).1);
        out.textures_delta.clear();
        let texts = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect();
        (texts, cards)
    }

    fn has(texts: &[(String, Rect)], what: &str) -> bool {
        texts.iter().any(|t| t.0.contains(what))
    }

    fn with(crashes: Crashes) -> Shared {
        let mut data = Shared::default();
        data.crashes = crashes;
        data
    }

    fn data() -> Shared {
        with(crate::crashes::demo(NOW))
    }

    #[test]
    fn the_list_and_an_open_event_fit_at_every_width() {
        let data = data();
        for width in [624.0, 1100.0, 2264.0] {
            for open in [false, true] {
                let (texts, cards) = draw(width, &mut demo_ui(&data, open), &data);
                for (text, r) in &texts {
                    assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{width}, open {open}: {text:?} at {r:?} is outside every card");
                }
                // each row in words, a repeat with its count, and the log that is closed by name
                for what in ["Windows stopped with a blue screen", "Hardware error: the processor", "12 times", "All levels", "All time", "Example Game.exe", "Critical", "Program crashes: Needs more rights.", "Jan 15, 2027"] {
                    assert!(has(&texts, what), "{width}: {what} in {texts:?}");
                }
                for what in ["VIDEO_TDR_FAILURE", "Category", "GPU (confidence: high)", "Why this category: ", "The PC went down", "What Cinder recorded before this", "This doesn't show the cause.", "Cinder was running a test: GPU stress test.", "The graphics card was held back at times: power limit.", "1.287 V", "96 °C"] {
                    assert_eq!(has(&texts, what), open, "{width}: {what} in {texts:?}");
                }
                assert!(!has(&texts, "running from its battery"));
                // no two texts of the table run into each other
                let mut row: Vec<&(String, Rect)> = texts.iter().filter(|t| ["Time", "CPU temp", "CPU power", "CPU use", "CPU clock", "Hotspot", "GPU power", "GPU use", "RAM"].contains(&t.0.as_str())).collect();
                assert_eq!(row.len(), if open { 9 } else { 0 });
                row.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
                assert!(row.windows(2).all(|w| w[0].1.right() < w[1].1.left()), "{width}: {row:?}");
            }
        }
    }

    #[test]
    fn the_filters_and_the_search_narrow_the_list() {
        let data = data();
        let titles = |set: &dyn Fn(&mut CrashUi)| {
            let mut state = CrashUi::default();
            set(&mut state);
            let (texts, _) = draw(1100.0, &mut state, &data);
            (texts.iter().filter(|t| data.crashes.events.iter().any(|e| e.title == t.0)).count(), has(&texts, "Nothing in the list matches these filters."))
        };
        assert_eq!(titles(&|_| {}), (5, false));
        assert_eq!(titles(&|s| s.part = Some(Part::Gpu)), (2, false));
        assert_eq!(titles(&|s| s.level = 1), (2, false));
        assert_eq!(titles(&|s| s.time = 0), (2, false));
        assert_eq!(titles(&|s| s.time = 1), (4, false));
        assert_eq!(titles(&|s| s.query = "EXAMPLE game".into()), (1, false));
        assert_eq!(titles(&|s| s.query = "tdr_failure".into()), (1, false));
        assert_eq!(titles(&|s| (s.part, s.level) = (Some(Part::Ram), 1)), (0, true));
    }

    #[test]
    fn silence_is_never_no_problems() {
        let ok = |name| Source { name, ..Default::default() };
        let shut = |name| Source { name, gap: Gap::Restricted("Not this account.".into()), full: false };
        let say = |sources: Vec<Source>, read_at: u64, cleared: u64| {
            let data = with(Crashes { sources, read_at, cleared, since: if read_at == 0 { 0 } else { NOW - 30 * 86400 }, ..Default::default() });
            draw(624.0, &mut CrashUi::default(), &data).0
        };
        assert!(has(&say(vec![], 0, 0), "Reading the system's logs."));
        assert!(has(&say(vec![ok("A"), ok("B")], NOW, 0), "The system logged no crashes or errors in the last 30 days."));
        let texts = say(vec![ok("A"), shut("B")], NOW, 0);
        assert!(has(&texts, "Nothing found in the last 30 days in the logs that could be read. Not read: B.") && has(&texts, "B: Needs more rights. Not this account.") && !has(&texts, "no crashes"));
        let texts = say(vec![shut("A"), shut("B")], NOW, 0);
        assert!(has(&texts, "None of the system's logs could be read") && !has(&texts, "no crashes"));
        assert!(has(&say(vec![ok("A")], NOW, NOW - 60), "Nothing new since the list was cleared."));
    }

    #[test]
    fn an_event_with_nothing_recorded_before_it_says_so() {
        let data = data();
        let mut state = demo_ui(&data, true);
        let set = |state: &CrashUi, b: Before| state.slot.lock().unwrap().as_mut().unwrap().1 = Some(b);
        set(&state, Before { until: NOW, ..Default::default() });
        let texts = draw(624.0, &mut state, &data).0;
        assert!(has(&texts, "Nothing: Cinder has no readings from before this.") && !has(&texts, "doesn't show the cause"));
        set(&state, Before { until: NOW, loose: true, closed: true, ..Default::default() });
        assert!(has(&draw(624.0, &mut state, &data).0, "Cinder was closed before this happened."));
        state.slot.lock().unwrap().as_mut().unwrap().1 = None;
        assert!(has(&draw(624.0, &mut state, &data).0, "Reading the sensor log…"));
        // the game that ran then is named, one that had ended an hour before isn't
        let mut data = data;
        let end = data.crashes.events.iter().find(|e| e.code == "0x116").unwrap().down.unwrap() / 1000;
        let session = |name: &str, start: u64, end: u64| crate::sessions::Session { name: name.into(), start, end, ..Default::default() };
        data.sessions.list = vec![session("Example Racing 4", end - 4000, end - 30), session("Example Quest II", end - 9000, end - 3600)];
        data.history.events = vec![crate::history::Event { device: crate::history::CPU, start: end - 120, secs: 40.0, why: why::THERMAL, ..Default::default() }];
        set(&state, Before { until: end, ..Default::default() });
        let texts = draw(624.0, &mut state, &data).0;
        assert!(has(&texts, "A game was running: Example Racing 4.") && !has(&texts, "Example Quest II") && has(&texts, "The processor was held back from") && has(&texts, "temperature."));
    }

    #[test]
    fn clearing_asks_first_and_touches_only_cinders_list() {
        let data = data();
        let mut state = CrashUi { clearing: true, ..Default::default() };
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 900.0))), ..Default::default() };
        let mut asked = Asked::default();
        ctx.run_ui(input(), |ui| asked = page(&mut state, ui, &data, false, true, true, (NOW, |_| 0)).0).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| asked = page(&mut state, ui, &data, false, true, true, (NOW, |_| 0)).0);
        out.textures_delta.clear();
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().contains("This only clears Cinder's list."))));
        assert_eq!((asked, state.clearing), (Asked::default(), true), "nothing goes until it is answered");
    }
}
