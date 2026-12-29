//! The Thermal history page: what the processor and graphics card report right now, the time they spent throttled on
//! each of the last 30 days, and a timeline of events with filters and each event's readings.

use crate::app::App;
use crate::history::{CPU, Event, GPU, MONTHS, Severity, date_of, day_number, severity};
use crate::sampler::{Shared, Throttle, why};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align, Align2, Color32, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

/// The page's own state (filters, the event that's open).
#[derive(Default)]
pub struct HistoryUi {
    /// Filters: the part (all, processor, graphics card), the kind (temperature limits, every limit), how far back.
    part: usize,
    kind: usize,
    range: usize,
    /// The event whose readings are open: when it started, its part, and whether it's a thermal one.
    open: Option<(u64, u8, bool)>,
    /// "Clear history" is asking whether to.
    clearing: bool,
}

impl HistoryUi {
    /// Opens one event's readings from another page (a game session lists the events it overlapped), with the
    /// filters set so that the event is in the list.
    pub fn open_event(&mut self, key: (u64, u8, bool)) {
        *self = HistoryUi { kind: if key.2 { self.kind } else { 1 }, open: Some(key), ..Default::default() };
    }
}

/// How far back the timeline goes, in seconds.
const RANGES: [(&str, u64); 4] = [("All", u64::MAX), ("30 days", 30 * 86400), ("7 days", 7 * 86400), ("24 hours", 86400)];
const PARTS: [&str; 2] = ["Processor", "Graphics card"];

/// "42 s", "6 min 52 s", "1 h 29 min".
fn dur(secs: f32) -> String {
    let s = secs.max(0.0).round() as u64;
    match (s / 3600, s % 3600 / 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, 0) => format!("{m} min"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// "Dec 12", with the year when it isn't this one.
fn date(at: [u32; 6], today: [u32; 6]) -> String {
    let month = MONTHS[at[1].clamp(1, 12) as usize - 1];
    if at[0] == today[0] { format!("{month} {}", at[2]) } else { format!("{month} {}, {}", at[2], at[0]) }
}

/// "Today 21:04", "Yesterday 21:04", "Dec 12 21:04".
fn when(at: [u32; 6], today: [u32; 6]) -> String {
    let day = match day_number(today[0], today[1], today[2]) - day_number(at[0], at[1], at[2]) {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => date(at, today),
    };
    format!("{day} {:02}:{:02}", at[3], at[4])
}

/// What a part reports this second: an icon, the words, and the icon's color. A part that reports nothing says
/// exactly that: silence never reads as "not throttling". `said`: whose word it is where it isn't the part's own
/// (a thermal zone of the PC), which is then named instead of calling it the part's throttling.
fn status(thr: Throttle, asleep: bool, said: Option<&str>) -> (&'static str, String, Color32) {
    let now = thr.now & thr.can;
    if asleep {
        (icon::MOON, "Asleep".into(), pal().text3)
    } else if thr.can == 0 {
        (icon::QUESTION, "Not reported".into(), pal().text3)
    } else if now & why::THERMAL != 0 {
        (icon::FIRE, said.map_or("Thermal throttling now".into(), |said| format!("{said}: {}", why::text(now).to_lowercase())), pal().crit)
    } else if now != 0 {
        (icon::GAUGE, format!("{}: {}", said.unwrap_or("Held back by a limit"), why::text(now).to_lowercase()), pal().warn)
    } else {
        (icon::CHECK_CIRCLE, "Not throttling".into(), pal().good)
    }
}

/// The sentence under a part's status: where its reasons come from, or why there are none, and what's going on.
fn explain(thr: Throttle, asleep: bool, note: &str, live: &[&Event], said: Option<&str>) -> String {
    if asleep {
        return "It's powered down to save energy. What limits it is read while it's awake.".into();
    }
    if thr.can == 0 {
        let gap = if note.is_empty() { "This PC doesn't report what holds it back." } else { note };
        return format!("{gap} Cinder can't tell whether it throttles, so none of its own throttling is recorded.");
    }
    let mut text = format!("Watching for: {}. {note}", why::text(thr.can).to_lowercase());
    for e in live {
        let what = said.unwrap_or(if e.thermal() { "Thermal throttling" } else { "At a limit" });
        let during = e.activity.as_ref().map_or(String::new(), |a| format!(", since {a} was running"));
        // an event stays open for a while after the limit lets go, when the status already says so
        let on = thr.now & thr.can & if e.thermal() { why::THERMAL } else { !why::THERMAL } != 0;
        text += &format!(" {what} for {} {}{during}.", dur(e.secs), if on { "so far" } else { "until a moment ago" });
    }
    text
}

fn severity_mark(s: Severity) -> (&'static str, &'static str, Color32) {
    match s {
        Severity::Severe => (icon::FIRE, "Severe", pal().crit),
        Severity::Moderate => (icon::WARNING, "Moderate", pal().warn),
        Severity::Minor => (icon::INFO, "Minor", pal().text2),
    }
}

/// Minutes throttled on each of the last 30 days, today last: [at a temperature limit, at other limits].
/// shortcut: an event counts whole on the day it started; split it at midnight if that ever misleads
fn per_day<'a>(events: impl Iterator<Item = &'a Event>, today: i64) -> [[f32; 2]; 30] {
    let mut days = [[0.0; 2]; 30];
    for e in events {
        let ago = today - day_number(e.at[0], e.at[1], e.at[2]);
        if (0..30).contains(&ago) {
            days[29 - ago as usize][!e.thermal() as usize] += e.held_s() / 60.0;
        }
    }
    days
}

/// An event's readings as label and value. A line with no value is a heading: what was measured and what is an
/// estimate are kept under their own.
fn facts(e: &Event, live: bool, today: [u32; 6], f: bool) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = vec![
        ("Started".into(), format!("{}, {:02}:{:02}:{:02}", date(e.at, today), e.at[3], e.at[4], e.at[5])),
        ("Lasted".into(), if live { format!("{} so far", dur(e.secs)) } else if e.cut_short { format!("{} or more (Cinder stopped during it)", dur(e.secs)) } else { dur(e.secs) }),
        ("Part".into(), if e.name.is_empty() { PARTS[e.device.min(1) as usize].into() } else { e.name.clone() }),
        ("Reasons reported".into(), why::text(e.why)),
    ];
    if !e.detail.is_empty() {
        // a processor's is Windows' word on the PC's thermal zones: no driver said it
        rows.push(((if e.device == CPU { "Reported as" } else { "The driver said" }).into(), e.detail.clone()));
    }
    rows.push(("Running".into(), e.activity.clone().unwrap_or_else(|| "Not known".into())));
    rows.push(("Measured while throttled".into(), String::new()));
    let measured = rows.len();
    for (label, t) in [("Highest temperature", e.temp_max), ("Hottest spot", e.hot_max), ("Highest memory temperature", e.mem_temp_max)] {
        rows.extend(t.map(|t| (label.to_string(), temp(t, f))));
    }
    rows.extend(e.clock_before.map(|c| ("Clock just before".into(), clock_text(c))));
    rows.extend(e.clock_avg.zip(e.clock_min).map(|(avg, min)| ("Clock".into(), format!("{} average, {} lowest", clock_text(avg), clock_text(min)))));
    rows.extend(e.power_avg.zip(e.power_max).map(|(avg, max)| ("Power".into(), format!("{} W average, {} W highest", num(avg, 0), num(max, 0)))));
    rows.extend(e.use_avg.map(|u| ("Load".into(), format!("{}% average", num(u, 0)))));
    rows.extend(e.throttled_ms.map(|ms| ("Throttled, by the processor's own count".into(), dur(ms as f32 / 1000.0))));
    if rows.len() == measured {
        rows.push(("Readings".into(), "None reported for this part".into()));
    }
    rows.push(("Estimate".into(), String::new()));
    rows.push(("Performance lost".into(), match e.lost_pct {
        Some(lost) => format!("About {}%: the clock under load, against just before", num(lost, 0)),
        None => "Unknown: not enough load just before to compare with".into(),
    }));
    rows
}

/// For screenshots, after `history::demo`: every limit shown, and the newest severe thermal event open.
#[cfg(test)]
pub fn demo(state: &mut HistoryUi, data: &Shared) {
    let severe = data.history.events.iter().rev().find(|e| e.thermal() && severity(e) == Severity::Severe);
    *state = HistoryUi { kind: 1, open: severe.map(|e| (e.start, e.device, true)), ..Default::default() };
}

/// Buttons at the right of the page's title.
pub fn header_actions(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let any = !data.history.events.is_empty();
    if ui.add_enabled_ui(any, |ui| button(ui, Some(icon::TRASH), "Clear history", Kind::Secondary)).inner.on_hover_text("Forget every recorded event").clicked() {
        app.history.clearing = true;
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    if page(&mut app.history, ui, data, app.settings.fahrenheit) {
        app.toast("Thermal history cleared", true);
    }
}

/// Draws the page; true when the history was just cleared.
fn page(state: &mut HistoryUi, ui: &mut Ui, data: &mut Shared, f: bool) -> bool {
    let (now, today) = (crate::tune::unix_now(), crate::sys::local_time());
    let h = &data.history;
    for problem in h.load_error.iter().cloned().chain(h.save_error()) {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).font(regular(16.0)).color(pal().warn));
                ui.add(egui::Label::new(RichText::new(problem).font(regular(BODY)).color(pal().text)).wrap());
            });
        });
        ui.add_space(GAP);
    }
    now_card(ui, data);
    ui.add_space(GAP);
    tabs(ui, "history-part", &mut state.part, &[(icon::STACK, "All parts"), (icon::CPU, PARTS[0]), (icon::GRAPHICS_CARD, PARTS[1])]);
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(12.0, 8.0);
        segmented(ui, "history-kind", &mut state.kind, &["Temperature limits", "All limits"]);
        segmented(ui, "history-range", &mut state.range, &RANGES.map(|r| r.0));
    });
    ui.add_space(GAP);
    // what's going on first, then the newest
    let mut all: Vec<(&Event, bool)> = h.live().map(|e| (e, true)).chain(h.events.iter().map(|e| (e, false))).collect();
    all.sort_by_key(|(e, live)| (!live, std::cmp::Reverse(e.start)));
    let of_part: Vec<(&Event, bool)> = all.iter().copied().filter(|(e, _)| state.part == 0 || e.device as usize == state.part - 1).collect();
    let of_kind: Vec<(&Event, bool)> = of_part.iter().copied().filter(|(e, _)| state.kind == 1 || e.thermal()).collect();
    let shown: Vec<(&Event, bool)> = of_kind.iter().copied().filter(|(e, live)| *live || now.saturating_sub(e.start) <= RANGES[state.range].1).collect();
    // whether the parts chosen report at all: where they don't, an empty chart or list proves nothing, and says so
    let reports = [data.now.cpu_thr.can != 0 || data.now.gpu_thr.can != 0, data.now.cpu_thr.can != 0, data.now.gpu_thr.can != 0][state.part];
    // with all parts chosen and only one of them reporting, a zero is that one's alone: the other is named beside it,
    // unless it has events on record (it does report, just nothing this second) or is asleep (it has none to report)
    let quiet = (data.now.cpu_thr.can != 0) as usize;
    let silent = (state.part == 0 && (data.now.cpu_thr.can == 0) != (data.now.gpu_thr.can == 0) && !(quiet == GPU as usize && data.now.gpu_asleep) && !all.iter().any(|(e, _)| e.device as usize == quiet))
        .then(|| format!("The {} doesn't report when it's held back right now", PARTS[quiet].to_lowercase()));
    day_chart(ui, &of_kind, state.kind == 1, reports, silent.as_deref(), today);
    ui.add_space(GAP);
    card(ui, |ui| {
        let count = match shown.len() {
            0 => String::new(),
            1 => "1 event".into(),
            n => format!("{n} events"),
        };
        card_title(ui, icon::LIST_BULLETS, "Events", &count);
        ui.spacing_mut().item_spacing.y = 0.0;
        if shown.is_empty() {
            let other_limits = of_part.len() - of_kind.len();
            let mut text = if of_part.is_empty() && !reports {
                format!("Nothing can be recorded here right now: {} when it's held back. The card at the top says why.", ["neither part reports", "the processor doesn't report", "the graphics card doesn't report"][state.part])
            } else if of_part.is_empty() {
                "No throttling recorded yet. An event is added whenever a part reports being held back for more than a few seconds while Cinder is running.".into()
            } else if of_kind.is_empty() && other_limits > 0 {
                format!("No thermal throttling recorded for this choice. {other_limits} {} at other limits (power, current, voltage): choose All limits to see {}.", if other_limits == 1 { "event was" } else { "events were" }, if other_limits == 1 { "it" } else { "them" })
            } else {
                "No events match these filters.".into()
            };
            if let Some(silent) = &silent {
                text += &format!(" {silent}: the card at the top says why.");
            }
            ui.add_space(10.0);
            ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
        }
        for (i, (e, live)) in shown.iter().enumerate() {
            let key = (e.start, e.device, e.thermal());
            let open = state.open == Some(key);
            if event_row(ui, e, *live, open, today).clicked() {
                state.open = (!open).then_some(key);
            }
            if open {
                detail(ui, e, *live, today, f);
            }
            if i + 1 < shown.len() {
                let line = ui.available_rect_before_wrap();
                ui.painter().hline(line.x_range(), line.top().round() - 0.5, Stroke::new(1.0, pal().border));
            }
        }
    });
    if !state.clearing {
        return false;
    }
    let (n, live_now) = (data.history.events.len(), data.history.live().next().is_some());
    let resp = modal("clear-history").show(ui.ctx(), |ui| {
        ui.set_width(400.0);
        ui.label(RichText::new("Clear the thermal history?").font(semibold(TITLE)).color(pal().text));
        ui.add_space(6.0);
        let which = if n == 1 { "the one recorded event".to_string() } else { format!("all {n} recorded events") };
        let going = if live_now { " What's going on right now stays." } else { "" };
        ui.add(egui::Label::new(RichText::new(format!("Forgets {which} on this PC. This can't be undone.{going}")).font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(18.0);
        let mut done = None;
        // Min, not Center: a centered row fills the height the dialog had last time, so it could never shrink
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
    if resp.inner == Some(true) {
        data.history.clear();
        state.open = None;
    }
    resp.inner == Some(true)
}

/// What each part reports this second, apart from the history below: a part that reports nothing says so, with why.
fn now_card(ui: &mut Ui, data: &Shared) {
    card(ui, |ui| {
        card_title(ui, icon::PULSE, "Now", "What each part itself reports, this second");
        let (cpu_thr, cpu_zone) = data.now.cpu_held();
        let parts = [(CPU, icon::CPU, cpu_thr, false, &data.info.cpu_name, cpu_zone.map(|l| l.1)), (GPU, icon::GRAPHICS_CARD, data.now.gpu_thr, data.now.gpu_asleep, &data.info.gpu_name, None)];
        for (device, part_icon, thr, asleep, name, said) in parts {
            if device == GPU {
                let line = ui.available_rect_before_wrap();
                ui.painter().hline(line.x_range(), line.top().round() + 2.5, Stroke::new(1.0, pal().border));
                ui.add_space(6.0);
            }
            let (mark, words, color) = status(thr, asleep, said);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(part_icon).font(regular(16.0)).color(pal().text2));
                ui.label(RichText::new(PARTS[device as usize]).font(medium(BODY)).color(pal().text));
                // the state in words, with its icon: the color only repeats it
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(words).font(medium(BODY)).color(pal().text));
                    ui.label(RichText::new(mark).font(regular(16.0)).color(color));
                });
            });
            let live: Vec<&Event> = data.history.live().filter(|e| e.device == device).collect();
            let note = &data.info.throttle_notes[device as usize];
            // with no part found its name is "No … found", which the note already says
            let text = if name.is_empty() || note.starts_with(name.as_str()) { explain(thr, asleep, note, &live, said) } else { format!("{name}. {}", explain(thr, asleep, note, &live, said)) };
            ui.add(egui::Label::new(RichText::new(text).font(regular(SMALL)).color(pal().text2)).wrap());
        }
    });
}

/// Time throttled on each of the last 30 days as bars: temperature limits, and beside them the other limits when
/// they're shown.
fn day_chart(ui: &mut Ui, events: &[(&Event, bool)], other_limits: bool, reports: bool, silent: Option<&str>, today: [u32; 6]) {
    let day0 = day_number(today[0], today[1], today[2]);
    let mins = per_day(events.iter().map(|e| e.0), day0);
    let peak = mins.iter().flatten().copied().fold(0.0, f32::max);
    // nothing on record from parts that don't report is "unknown", never "0 s"
    let unknown = peak <= 0.0 && !reports;
    let total = |k: usize| if unknown { "—".to_string() } else { dur(mins.iter().map(|d| d[k]).sum::<f32>() * 60.0) };
    let colors = [pal().crit, pal().text3];
    card(ui, |ui| {
        card_title(ui, icon::CHART_BAR, "Throttled time per day", "The last 30 days, for the parts and limits chosen above");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            legend(ui, colors[0], "At a temperature limit", &total(0));
            if other_limits {
                legend(ui, colors[1], "At other limits", &total(1));
            }
        });
        if let Some(silent) = silent {
            ui.add(egui::Label::new(RichText::new(format!("{silent}, so its time isn't counted here.")).font(regular(SMALL)).color(pal().text3)).wrap());
        }
        ui.add_space(6.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::hover());
        let p = ui.painter();
        let plot = Rect::from_min_max(pos2(rect.left() + 64.0, rect.top() + 8.0), pos2(rect.right(), rect.bottom() - 22.0));
        for (frac, label) in [(0.0, "0".to_string()), (1.0, if peak > 0.0 { dur(peak * 60.0) } else { String::new() })] {
            let y = (plot.bottom() - frac * plot.height()).round() + 0.5;
            p.hline(plot.x_range(), y, Stroke::new(1.0, pal().grid));
            p.text(pos2(plot.left() - 8.0, y), Align2::RIGHT_CENTER, label, regular(SMALL), pal().text3);
        }
        let slot = plot.width() / 30.0;
        let day = |i: usize| date_of(day0 - 29 + i as i64);
        let name = |i: usize| if i == 29 { "Today".to_string() } else { date([day(i).0, day(i).1, day(i).2, 0, 0, 0], today) };
        for (i, align) in [(0, Align2::LEFT_TOP), (15, Align2::CENTER_TOP), (29, Align2::RIGHT_TOP)] {
            let x = if i == 0 { plot.left() } else if i == 29 { plot.right() } else { plot.left() + slot * (i as f32 + 0.5) };
            p.text(pos2(x, plot.bottom() + 6.0), align, name(i), regular(SMALL), pal().text3);
        }
        if peak <= 0.0 {
            let text = if unknown { "Not reported on this PC, so there's nothing to chart" } else { "No throttled time recorded in the last 30 days" };
            p.text(plot.center(), Align2::CENTER_CENTER, text, regular(BODY), pal().text3);
            return;
        }
        let hovered = resp.hover_pos().filter(|at| plot.x_range().contains(at.x)).map(|at| (((at.x - plot.left()) / slot) as usize).min(29));
        if let Some(i) = hovered {
            p.rect_filled(Rect::from_min_max(pos2(plot.left() + slot * i as f32, plot.top()), pos2(plot.left() + slot * (i + 1) as f32, plot.bottom())), 4, pal().hover);
        }
        let series = if other_limits { 2 } else { 1 };
        let bar = ((slot - 4.0) / series as f32).clamp(1.5, 14.0);
        for (i, d) in mins.iter().enumerate() {
            let left = plot.left() + slot * (i as f32 + 0.5) - bar * series as f32 / 2.0;
            for k in (0..series).filter(|&k| d[k] > 0.0) {
                // a short event on a day with a long one elsewhere still shows
                let height = (d[k] / peak * plot.height()).max(2.0);
                p.rect_filled(Rect::from_min_max(pos2(left + bar * k as f32, plot.bottom() - height), pos2(left + bar * (k as f32 + 1.0) - 1.0, plot.bottom())), 2, colors[k]);
            }
        }
        if let Some(i) = hovered {
            let d = mins[i];
            let text = match (d[0] > 0.0, d[1] > 0.0 && other_limits) {
                (false, false) => "nothing recorded".to_string(),
                (true, false) => format!("{} at a temperature limit", dur(d[0] * 60.0)),
                (false, true) => format!("{} at other limits", dur(d[1] * 60.0)),
                (true, true) => format!("{} at a temperature limit, {} at other limits", dur(d[0] * 60.0), dur(d[1] * 60.0)),
            };
            resp.on_hover_text_at_pointer(format!("{}: {text}", name(i)));
        }
    });
}

/// A row of the timeline: severity, when, how long, which part, why, and what was running. Clicking opens its readings.
fn event_row(ui: &mut Ui, e: &Event, live: bool, open: bool, today: [u32; 6]) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let (mark, level, color) = severity_mark(severity(e));
    let reason = if e.detail.is_empty() { why::text(e.why) } else { e.detail.clone() };
    let lasted = format!("{}{}", dur(e.secs), if live { " so far" } else if e.cut_short { " or more" } else { "" });
    let part = PARTS[e.device.min(1) as usize];
    let running = e.activity.as_deref().unwrap_or("");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, format!("{level}, {}, {lasted}, {part}, {reason}{}{running}", when(e.at, today), if running.is_empty() { "" } else { ", " })));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter();
    if resp.hovered() || open {
        p.rect_filled(rect.expand2(vec2(8.0, 0.0)), 8, pal().hover);
    }
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand2(vec2(8.0, 0.0)), 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
    }
    let y = rect.center().y;
    // columns: fixed for the short ones, the reason takes what's left, what was running sits at the right
    let roomy = rect.width() >= 820.0;
    let part_w = if roomy { 136.0 } else { 30.0 };
    let (x_when, x_lasted, x_part) = (rect.left() + 112.0, rect.left() + 252.0, rect.left() + 372.0);
    let x_reason = x_part + part_w;
    let running_w = if rect.width() >= 640.0 && !running.is_empty() { (rect.width() * 0.26).min(240.0) } else { 0.0 };
    p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, mark, regular(16.0), color);
    cell(p, rect.left() + 24.0, 84.0, y, level, medium(BODY), pal().text);
    cell(p, x_when, 134.0, y, &when(e.at, today), regular(BODY), pal().text);
    cell(p, x_lasted, 114.0, y, &lasted, regular(BODY), pal().text);
    p.text(pos2(x_part, y), Align2::LEFT_CENTER, if e.device == CPU { icon::CPU } else { icon::GRAPHICS_CARD }, regular(16.0), pal().text2);
    if roomy {
        cell(p, x_part + 24.0, part_w - 30.0, y, part, regular(BODY), pal().text2);
    }
    cell(p, x_reason, rect.right() - 28.0 - running_w - x_reason - 8.0, y, &reason, regular(BODY), pal().text);
    if running_w > 0.0 {
        let mut job = egui::text::LayoutJob::simple_singleline(running.to_owned(), regular(BODY), pal().text2);
        job.wrap = egui::text::TextWrapping::truncate_at_width(running_w);
        let g = p.layout_job(job);
        p.galley(pos2(rect.right() - 28.0 - g.size().x, y - g.size().y / 2.0), g, pal().text2);
    }
    p.text(pos2(rect.right(), y), Align2::RIGHT_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, regular(14.0), pal().text3);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// An open event: its readings on the left, its graph on the right (below, when the window is narrow).
fn detail(ui: &mut Ui, e: &Event, live: bool, today: [u32; 6], f: bool) {
    let rows = facts(e, live, today, f);
    let h = rows.len() as f32 * 26.0 + 8.0;
    let rects = if ui.available_width() >= 720.0 { row(ui, h.max(200.0), &[1.0, 1.0]) } else { vec![row(ui, h, &[1.0])[0], row(ui, 200.0, &[1.0])[0]] };
    // painted text: give screen readers the lines
    let said = rows.iter().map(|(label, value)| if value.is_empty() { format!("{label}.") } else { format!("{label}: {value}.") }).collect::<Vec<_>>().join(" ");
    ui.interact(rects[0], ui.scope_id().with(("facts", e.start, e.device)), Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, &said));
    let p = ui.painter();
    for (i, (label, value)) in rows.iter().enumerate() {
        let y = rects[0].top() + 13.0 + i as f32 * 26.0;
        if value.is_empty() {
            p.text(pos2(rects[0].left(), y + 3.0), Align2::LEFT_CENTER, label, semibold(SMALL), pal().text3);
        } else {
            line(p, rects[0].left(), rects[0].right(), y, label, value);
        }
    }
    graph(ui, rects[1].shrink2(vec2(0.0, 8.0)), e, f);
    ui.add_space(10.0);
}

/// Temperature and clock around an event, each on its own scale, with the throttled stretch shaded. The legend names
/// the lines and their ranges; the clock is the dashed one.
fn graph(ui: &Ui, rect: Rect, e: &Event, f: bool) {
    let p = ui.painter().with_clip_rect(rect.expand(2.0));
    let series = |k: usize| -> Vec<(f32, f32)> { e.trace.iter().filter_map(|pt| Some((pt[0]?, pt[k]?))).collect() };
    let (temps, clocks) = (series(1), series(2));
    let (from, to) = e.trace.iter().filter_map(|pt| pt[0]).fold((f32::MAX, f32::MIN), |a, t| (a.0.min(t), a.1.max(t)));
    if (temps.len() < 2 && clocks.len() < 2) || to <= from {
        p.text(rect.center(), Align2::CENTER_CENTER, "No graph: this part's temperature and clock weren't reported", regular(SMALL), pal().text3);
        return;
    }
    let plot = Rect::from_min_max(pos2(rect.left(), rect.top() + 26.0), pos2(rect.right(), rect.bottom() - 20.0));
    let x = |t: f32| plot.left() + (t - from) / (to - from) * plot.width();
    let stretch = Rect::from_min_max(pos2(x(0.0f32.max(from)), plot.top()), pos2(x(e.secs.min(to)), plot.bottom()));
    p.rect_filled(stretch, 0, if e.thermal() { pal().crit } else { pal().text3 }.gamma_multiply(0.12));
    p.text(pos2(stretch.left() + 4.0, plot.top() + 2.0), Align2::LEFT_TOP, if e.thermal() { "throttling" } else { "at its limit" }, regular(SMALL), pal().text3);
    p.hline(plot.x_range(), plot.bottom().round() + 0.5, Stroke::new(1.0, pal().grid));
    let temp_color = if e.device == CPU { pal().cpu } else { gpu_color() };
    let mut key_x = rect.left();
    for (points, color, dashed, name) in [(&temps, temp_color, false, "Temperature"), (&clocks, pal().text2, true, "Clock")] {
        if points.len() < 2 {
            continue;
        }
        let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |a, pt| (a.0.min(pt.1), a.1.max(pt.1)));
        // a flat line sits in the middle rather than on an edge
        let pad = ((hi - lo) * 0.12).max(hi.abs() * 0.01).max(0.5);
        let y = |v: f32| plot.bottom() - (v - (lo - pad)) / (hi - lo + 2.0 * pad) * plot.height();
        let path: Vec<egui::Pos2> = points.iter().map(|pt| pos2(x(pt.0), y(pt.1))).collect();
        let sample = [pos2(key_x, rect.top() + 9.0), pos2(key_x + 18.0, rect.top() + 9.0)];
        if dashed {
            p.extend(Shape::dashed_line(&path, Stroke::new(1.5, color), 5.0, 3.0));
            p.extend(Shape::dashed_line(&sample, Stroke::new(1.5, color), 5.0, 3.0));
        } else {
            p.add(Shape::line(path, Stroke::new(2.0, color)));
            p.line_segment(sample, Stroke::new(2.0, color));
        }
        let range = if dashed {
            let ((a, a_unit), (b, b_unit)) = (clock(lo), clock(hi));
            format!("{name} {a} {a_unit} to {b} {b_unit}")
        } else {
            format!("{name} {} to {}", num(temp_val(lo, f), 0), temp(hi, f))
        };
        key_x = p.text(pos2(key_x + 24.0, rect.top() + 9.0), Align2::LEFT_CENTER, range, regular(SMALL), pal().text2).right() + 18.0;
    }
    let before = if from < 0.0 { format!("{} before", dur(-from)) } else { "Start".into() };
    p.text(pos2(plot.left(), plot.bottom() + 5.0), Align2::LEFT_TOP, before, regular(SMALL), pal().text3);
    p.text(pos2(plot.right(), plot.bottom() + 5.0), Align2::RIGHT_TOP, format!("{} after the start", dur(to)), regular(SMALL), pal().text3);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Pos2;

    #[test]
    fn durations_and_dates_read_plainly() {
        for (secs, want) in [(0.0, "0 s"), (0.4, "0 s"), (42.0, "42 s"), (59.6, "1 min"), (60.0, "1 min"), (412.0, "6 min 52 s"), (3600.0, "1 h"), (5340.0, "1 h 29 min"), (86400.0 * 2.0, "48 h"), (-3.0, "0 s"), (f32::NAN, "0 s")] {
            assert_eq!(dur(secs), want, "{secs}");
        }
        let today = [2026, 12, 22, 9, 30, 0];
        for (at, want) in [([2026, 12, 22, 0, 5, 59], "Today 00:05"), ([2026, 12, 21, 21, 4, 0], "Yesterday 21:04"), ([2026, 12, 12, 21, 4, 0], "Dec 12 21:04"), ([2025, 12, 31, 23, 59, 0], "Dec 31, 2025 23:59"), ([0, 0, 0, 0, 0, 0], "Jan 0, 0 00:00"), ([2026, 99, 1, 0, 0, 0], "Dec 1 00:00")] {
            assert_eq!(when(at, today), want);
        }
        // across a new year, yesterday is still yesterday
        assert_eq!(when([2026, 12, 31, 23, 0, 0], [2027, 1, 1, 8, 0, 0]), "Yesterday 23:00");
    }

    #[test]
    fn a_part_that_reports_nothing_never_reads_as_not_throttling() {
        let all = why::THERMAL | why::POWER | why::CURRENT;
        for thr in [Throttle::default(), Throttle { can: 0, now: why::THERMAL }, Throttle { can: 0, now: all }] {
            assert_eq!(status(thr, false, None).1, "Not reported");
            let text = explain(thr, false, "AMD desktop processors don't tell Linux when or why they throttle.", &[], None);
            assert!(text.starts_with("AMD desktop") && text.contains("can't tell whether it throttles"), "{text}");
            assert!(!text.contains("Watching"));
        }
        assert!(explain(Throttle::default(), false, "", &[], None).starts_with("This PC doesn't report"));
        // Windows, with no zone limiting: a zone's limits are recorded, so it can't say that nothing is
        let text = explain(Throttle::default(), false, "When a zone does limit, that is recorded here.", &[], None);
        assert!(text.ends_with("so none of its own throttling is recorded."), "{text}");
        // only a part that reports, and reports nothing in force, is "not throttling"
        assert_eq!(status(Throttle { can: all, now: 0 }, false, None).1, "Not throttling");
        assert_eq!(status(Throttle { can: all, now: why::THERMAL | why::POWER }, false, None).1, "Thermal throttling now");
        assert_eq!(status(Throttle { can: all, now: why::POWER | why::CURRENT }, false, None).1, "Held back by a limit: power limit, current limit");
        // a reason outside what the part can report isn't taken as in force
        assert_eq!(status(Throttle { can: why::POWER, now: why::THERMAL }, false, None).1, "Not throttling");
        assert_eq!(status(Throttle { can: all, now: why::THERMAL }, true, None).1, "Asleep");
        // every state has its own icon: the color is never the only sign
        let icons: std::collections::HashSet<_> = [status(Throttle::default(), false, None), status(Throttle { can: all, now: 0 }, false, None), status(Throttle { can: all, now: 1 }, false, None), status(Throttle { can: all, now: 2 }, false, None), status(Throttle::default(), true, None)].map(|s| s.0).into();
        assert_eq!(icons.len(), 5);
        let live = Event { why: why::THERMAL, secs: 182.0, activity: Some("Example Quest II".into()), ..Default::default() };
        let text = explain(Throttle { can: why::THERMAL | why::POWER, now: why::THERMAL }, false, "Read from the firmware.", &[&live], None);
        assert_eq!(text, "Watching for: temperature, power limit. Read from the firmware. Thermal throttling for 3 min 2 s so far, since Example Quest II was running.");
        // the limit has let go and the event is still open: not "so far" under a status of "Not throttling"
        let text = |now: u8, e: &Event| explain(Throttle { can: why::THERMAL | why::POWER, now }, false, "Read from the firmware.", &[e], None);
        assert!(text(0, &live).ends_with(" Thermal throttling for 3 min 2 s until a moment ago, since Example Quest II was running."), "{}", text(0, &live));
        assert!(text(why::POWER, &live).contains("until a moment ago"), "another limit isn't heat");
        let power = Event { why: why::POWER, ..live.clone() };
        assert!(text(why::POWER, &power).contains("At a limit for 3 min 2 s so far") && text(why::THERMAL, &power).contains("until a moment ago"));
        // Windows' thermal zones are the PC's word, not the processor's: what limits is called a zone, never its throttling
        let zone = Some("Limited by a thermal zone of this PC");
        assert_eq!(status(Throttle { can: all, now: why::THERMAL }, false, zone).1, "Limited by a thermal zone of this PC: temperature");
        assert_eq!(status(Throttle { can: all, now: why::CURRENT }, false, zone).1, "Limited by a thermal zone of this PC: current limit");
        assert_eq!(status(Throttle::default(), false, zone).1, "Not reported");
        let text = explain(Throttle { can: all, now: why::THERMAL }, false, "Windows only says when a zone limits.", &[&live], zone);
        assert!(text.ends_with("Limited by a thermal zone of this PC for 3 min 2 s so far, since Example Quest II was running.") && !text.contains("hrottling"), "{text}");
    }

    #[test]
    fn throttled_minutes_land_on_their_day() {
        let e = |date: (u32, u32, u32), secs: f32, why: u8| Event { at: [date.0, date.1, date.2, 23, 50, 0], secs, why, ..Default::default() };
        let events = [e((2026, 12, 22), 120.0, why::THERMAL), e((2026, 12, 22), 60.0, why::THERMAL | why::POWER), e((2026, 12, 21), 600.0, why::POWER), e((2026, 11, 23), 30.0, why::THERMAL), e((2026, 11, 22), 999.0, why::THERMAL), e((2026, 12, 23), 999.0, why::THERMAL)];
        let days = per_day(events.iter(), day_number(2026, 12, 22));
        assert_eq!((days[29], days[28], days[0]), ([3.0, 0.0], [0.0, 10.0], [0.5, 0.0]));
        assert_eq!(days.iter().flatten().sum::<f32>(), 13.5, "31 days ago and tomorrow (a clock set back) are outside");
        // an hour of short spikes counts for the time they lasted
        let spikes = Event { held: 300.0, ..e((2026, 12, 22), 3600.0, why::THERMAL) };
        assert_eq!(per_day([spikes].iter(), day_number(2026, 12, 22))[29], [5.0, 0.0]);
    }

    #[test]
    fn readings_say_what_was_measured_and_what_is_an_estimate() {
        let today = [2026, 12, 22, 9, 30, 0];
        let e = Event {
            device: GPU, name: "Example GPU".into(), at: [2026, 12, 12, 21, 4, 33], secs: 412.0, why: why::THERMAL | why::POWER, detail: "Limited by hotspot temp".into(), activity: Some("Example Quest II".into()),
            temp_max: Some(88.0), hot_max: Some(110.0), clock_before: Some(2710.0), clock_avg: Some(2400.0), clock_min: Some(2050.0), power_avg: Some(318.4), power_max: Some(349.0), use_avg: Some(98.2), lost_pct: Some(11.4), ..Default::default()
        };
        let rows = facts(&e, false, today, false);
        let get = |label: &str| rows.iter().find(|r| r.0 == label).map(|r| r.1.as_str());
        assert_eq!(get("Started"), Some("Dec 12, 21:04:33"));
        assert_eq!((get("Lasted"), get("Part"), get("Reasons reported"), get("The driver said"), get("Running")), (Some("6 min 52 s"), Some("Example GPU"), Some("Temperature, Power limit"), Some("Limited by hotspot temp"), Some("Example Quest II")));
        assert_eq!((get("Highest temperature"), get("Hottest spot"), get("Highest memory temperature")), (Some("88 °C"), Some("110 °C"), None), "what the card doesn't report has no line");
        assert_eq!((get("Clock just before"), get("Clock")), (Some("2.71 GHz"), Some("2.40 GHz average, 2.05 GHz lowest")));
        assert_eq!((get("Power"), get("Load"), get("Throttled, by the processor's own count")), (Some("318 W average, 349 W highest"), Some("98% average"), None));
        // the estimate sits under its own heading, after everything measured
        let at = |label: &str| rows.iter().position(|r| r.0 == label).unwrap();
        assert!(at("Measured while throttled") < at("Highest temperature") && at("Load") < at("Estimate") && at("Estimate") + 1 == at("Performance lost"));
        assert!(get("Performance lost").unwrap().starts_with("About 11%"));
        assert_eq!(facts(&e, false, today, true).iter().find(|r| r.0 == "Hottest spot").unwrap().1, "230 °F");
        // a processor on Windows: no readings at all, no estimate, cut short
        let bare = Event { device: CPU, at: [2026, 12, 22, 8, 0, 0], secs: 30.0, why: why::THERMAL, cut_short: true, throttled_ms: None, ..Default::default() };
        let rows = facts(&bare, false, today, false);
        let get = |label: &str| rows.iter().find(|r| r.0 == label).map(|r| r.1.as_str());
        assert_eq!((get("Lasted"), get("Part"), get("Running"), get("Readings")), (Some("30 s or more (Cinder stopped during it)"), Some("Processor"), Some("Not known"), Some("None reported for this part")));
        assert!(get("Performance lost").unwrap().starts_with("Unknown"), "no estimate is never shown as 0%");
        let zone = facts(&Event { detail: "Limited by a thermal zone of this PC".into(), ..bare.clone() }, false, today, false);
        assert!(zone.contains(&("Reported as".into(), "Limited by a thermal zone of this PC".into())) && zone.iter().all(|r| r.0 != "The driver said"), "no driver said it: {zone:?}");
        assert_eq!(facts(&Event { throttled_ms: Some(18_400), ..bare.clone() }, true, today, false).iter().filter(|r| r.0 == "Lasted" || r.0.starts_with("Throttled")).map(|r| r.1.as_str()).collect::<Vec<_>>(), ["30 s so far", "18 s"]);
    }

    /// Pictures of the page with the demo history, to look at: `cargo test -- --ignored history_shots` writes them
    /// to SHOTS_DIR (or ./shots). Drawn off screen; nothing is read from or written to the PC's own history.
    #[test]
    #[ignore = "renders pictures of the page"]
    fn history_shots() {
        use crate::app::Page;
        let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1500.0)).with_pixels_per_point(1.5).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
        let shared = h.state().shared.clone();
        crate::history::demo(&mut shared.lock().unwrap());
        (h.state_mut().page, h.state_mut().setup_needed, h.state_mut().settings.appearance) = (Page::History, false, 2);
        let shoot = |h: &mut egui_kittest::Harness<App>, name: &str| {
            h.run_steps(4);
            h.render().expect("render").save(dir.join(format!("{name}.png"))).unwrap();
        };
        shoot(&mut h, "history");
        demo(&mut h.state_mut().history, &shared.lock().unwrap());
        assert!(h.state().history.open.is_some());
        shoot(&mut h, "history-open");
        h.state_mut().settings.appearance = 1;
        h.set_size(vec2(760.0, 1700.0));
        shoot(&mut h, "history-light-narrow");
        h.set_size(vec2(1320.0, 900.0));
        h.state_mut().history.clearing = true;
        shoot(&mut h, "history-clear");
        // a PC that reports nothing
        (h.state_mut().history, h.state_mut().settings.appearance) = (HistoryUi::default(), 2);
        {
            let mut d = shared.lock().unwrap();
            d.history = Default::default();
            (d.now.cpu_thr, d.now.gpu_thr, d.now.gpu_limit) = (Throttle::default(), Throttle::default(), None);
            d.info.throttle_notes = ["AMD desktop processors don't tell Linux when or why they throttle.".into(), "The nouveau driver doesn't report throttling.".into()];
        }
        shoot(&mut h, "history-unreported");
    }

    /// Every text the page draws at this width (two passes: egui sizes things on the first).
    fn texts(ctx: &egui::Context, width: f32, state: &mut HistoryUi, data: &mut Shared) -> Vec<String> {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 4000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| _ = page(state, ui, data, false)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| _ = page(state, ui, data, false));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    #[test]
    fn the_page_draws_every_state() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let has = |texts: &[String], what: &str| texts.iter().any(|t| t.contains(what));
        for width in [1100.0, 600.0] {
            // a PC that reports nothing: said for both parts, with why, and no "not throttling" anywhere
            let (mut state, mut data) = (HistoryUi::default(), Shared::default());
            data.info.throttle_notes = ["AMD desktop processors don't tell Linux when or why they throttle.".into(), "The nouveau driver doesn't report throttling.".into()];
            let t = texts(&ctx, width, &mut state, &mut data);
            assert_eq!(t.iter().filter(|t| *t == "Not reported").count(), 2, "{width}: {t:?}");
            assert!(has(&t, "AMD desktop processors don't tell") && has(&t, "nouveau") && has(&t, "Nothing can be recorded here right now: neither part reports") && has(&t, "Not reported on this PC, so there's nothing to chart"), "{width}: {t:?}");
            assert!(!has(&t, "Not throttling") && !has(&t, "0 s") && !has(&t, "No throttled time") && !has(&t, "isn't counted here"), "silence is never shown as zero: {t:?}");
            // a PC that reports, with nothing recorded yet, and the graphics card asleep
            (data.now.cpu_thr, data.now.gpu_asleep) = (Throttle { can: why::THERMAL, now: 0 }, true);
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Not throttling") && has(&t, "Asleep") && has(&t, "No throttling recorded yet") && has(&t, "Watching for: temperature") && has(&t, "No throttled time recorded"), "{width}: {t:?}");
            assert!(!has(&t, "doesn't report when"), "a part that's asleep has nothing left out: {t:?}");
            // awake and silent: with all parts chosen that zero is the processor's alone, so the chart and the list name the part that's silent
            data.now.gpu_asleep = false;
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "The graphics card doesn't report when it's held back right now, so its time isn't counted here.") && has(&t, "running. The graphics card doesn't report when it's held back right now: the card at the top says why."), "{width}: {t:?}");
            state.part = 1;
            assert!(!has(&texts(&ctx, width, &mut state, &mut data), "graphics card doesn't report"), "the processor's own list is whole");
            // the graphics card alone still reports nothing: its own list says so
            state.part = 2;
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "the graphics card doesn't report"));
            state.part = 0;
            // a part with an event on record is counted here, whatever it reports this second (a thermal zone that
            // stopped limiting, a card that reported yesterday): nothing says its time is left out
            data.history.events.push(Event { device: GPU, at: crate::sys::local_time(), secs: 60.0, why: why::THERMAL, ..Default::default() });
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "1 event") && !has(&t, "doesn't report when") && !has(&t, "isn't counted here"), "{width}: {t:?}");
            data.history.events.clear();
            // a file that couldn't be read is said at the top
            data.history.load_error = Some("The saved history couldn't be read (it was damaged), so this list starts empty.".into());
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "couldn't be read"));

            // a month of events: thermal ones by default, the live one first
            let (mut state, mut data) = (HistoryUi::default(), Shared::default());
            crate::history::demo(&mut data);
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Thermal throttling now") && has(&t, "11 events") && has(&t, "so far") && has(&t, "Severe") && has(&t, "Limited by hotspot temp") && has(&t, "Today"), "{width}: {t:?}");
            assert!(!has(&t, "doesn't report when"), "both parts report: nothing is left out");
            assert!(!has(&t, "Limited by power"), "power limits stay out of the thermal list");
            assert_eq!(has(&t, "Example Racing 4"), width >= 640.0, "what was running shows where there's room");
            state.kind = 1;
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "14 events") && has(&t, "Limited by power") && has(&t, "At other limits"), "{width}: {t:?}");
            (state.kind, state.part) = (0, 1);
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "4 events"));
            state.range = 3; // the last 24 hours: only the processor's event of last night, if it's within them
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "1 event") || has(&t, "No events match these filters"), "{width}: {t:?}");
            // only other limits on record for the processor: the thermal list says where they are
            (state.part, state.range) = (1, 0);
            data.history.events.retain(|e| !(e.device == CPU && e.thermal()));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "1 event was at other limits") && has(&t, "choose All limits to see it"), "{width}: {t:?}");

            // an open event shows its readings, with the estimate under its own heading, and its graph
            (state.part, state.kind) = (0, 0);
            let first = data.history.events.iter().find(|e| e.thermal() && e.lost_pct.is_some()).unwrap().clone();
            state.open = Some((first.start, first.device, true));
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Measured while throttled") && has(&t, "Estimate") && has(&t, "Performance lost") && has(&t, "Hottest spot") && has(&t, "Temperature ") && has(&t, "Clock ") && has(&t, "throttling"), "{width}: {t:?}");
            // one whose readings weren't reported says so instead of drawing an empty graph
            data.history.events.iter_mut().for_each(|e| e.trace.iter_mut().for_each(|p| (p[1], p[2]) = (None, None)));
            assert!(has(&texts(&ctx, width, &mut state, &mut data), "No graph"));

            // an event opened from a game session: the filters give way so that it is in the list
            let power = data.history.events.iter().find(|e| !e.thermal()).unwrap().clone();
            state = HistoryUi { part: 2, kind: 0, range: 3, clearing: false, open: None };
            state.open_event((power.start, power.device, false));
            assert_eq!((state.part, state.kind, state.range, state.open), (0, 1, 0, Some((power.start, power.device, false))));
            state.open_event((first.start, first.device, true));
            assert_eq!((state.kind, state.open), (1, Some((first.start, first.device, true))), "a thermal event shows under either kind: the choice stays");

            // clearing asks first, and changes nothing by being asked
            state.clearing = true;
            let t = texts(&ctx, width, &mut state, &mut data);
            assert!(has(&t, "Clear the thermal history?") && has(&t, "can't be undone"), "{width}: {t:?}");
            assert!(state.clearing && !data.history.events.is_empty());
        }
    }
}
