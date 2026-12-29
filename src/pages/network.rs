//! Network: a speed test (only when asked), live traffic, each adapter's details and counters, latency to the targets
//! the user chose, and the programs that use the network.

use super::cols;
use super::prefs::divider;
use crate::app::App;
use crate::net::{self, Adapter, SpeedTest};
use crate::netmon::{self, LinkLive, Live, Stats, Target, slot};
use crate::netprocs::{Known, Programs};
use crate::sampler::{Frame, Shared, m};
use crate::settings::Settings;
use crate::theme::*;
use crate::widgets::*;
use egui::accesskit::Role;
use egui::{Align, Align2, Color32, Label, Layout, Rect, RichText, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::VecDeque;

/// The page's own state for the network monitor.
#[derive(Default)]
pub struct NetUi {
    /// The adapter the details and counters are about; None: the one in use.
    adapter: Option<String>,
    /// The hardware address and the Wi-Fi network's name are readable: hidden at first, for screenshots.
    reveal: bool,
    /// The latency graphs: 0 live, else the saved history (`BACK`).
    back: usize,
    /// What's typed under "Other…" while it's open, and what is wrong with it.
    typed: Option<String>,
    wrong: &'static str,
    notify_open: bool,
    events_open: bool,
}

/// The saved history's views: how far back, and the seconds each point of the graph covers.
const BACK: [(&str, u64, u64); 3] = [("Live", 0, 1), ("24 hours", 86400, 900), ("7 days", netmon::BACK_S, 3600)];
/// Events, and programs, listed at the most (more events are in a fold).
const EVENTS: usize = 8;
const PROGRAMS: usize = 15;

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    page(app, ui, data);
}

/// Draws the page and returns its cards' outlines, for the tests.
fn page(app: &mut App, ui: &mut Ui, data: &Shared) -> Vec<Rect> {
    app.net.refresh();
    let mon = app.netmon.clone();
    mon.page_drawn();
    let never_read = mon.live().saved.at.is_none();
    if app.net_ui.back > 0 || never_read {
        mon.read_saved();
    }
    // the counters move once a second, however rarely the rest of Cinder is told to
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    let test = app.net.test.lock().unwrap().clone();
    let adapters = app.net.adapters.lock().unwrap().clone();
    let main = net::main_adapter(&adapters);

    let mut rects = cols(ui, 280.0, 2, 420.0);
    card_at(ui, rects[0], |ui| speed_card(app, ui, &test));
    card_at(ui, rects[1], |ui| connection_card(ui, main));
    ui.add_space(GAP);
    let range = app.settings.chart_range_s as f64;
    let r = row(ui, 300.0, &[1.0])[0];
    card_at(ui, r, |ui| traffic_card(ui, data, range));
    rects.push(r);
    let mut boxed = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
        ui.add_space(GAP);
        let r = ui.scope(|ui| card(ui, add)).response.rect;
        rects.push(r);
        r
    };

    let now = crate::sampler::clock(std::time::Instant::now());
    let live = mon.live();
    let (mut changed, mut allow) = (false, false);
    let shown = app.net_ui.adapter.as_ref().and_then(|n| adapters.iter().find(|a| a.name == *n)).or(main);
    if let Some(a) = shown {
        let link = live.links.iter().find(|l| l.link.name == a.name);
        boxed(ui, &mut |ui| details_card(ui, &mut app.net_ui, &adapters, a, link));
    }
    boxed(ui, &mut |ui| changed |= latency_card(ui, &mut app.net_ui, &mut app.settings, &live, now, range));
    boxed(ui, &mut |ui| events_card(ui, &mut app.net_ui, shown.map(|a| a.name.as_str()), &live, now, range));
    #[cfg(windows)]
    let allowed = app.overlay.fps_allowed;
    #[cfg(not(windows))]
    let allowed = false;
    let r = boxed(ui, &mut |ui| allow |= programs_card(ui, &live.programs, allowed));
    if ui.is_rect_visible(r) {
        mon.list_drawn();
    }
    if adapters.len() > 1 {
        boxed(ui, &mut |ui| adapters_card(ui, &adapters));
    }
    drop(live);
    if changed {
        app.sync_settings();
    }
    #[cfg(windows)]
    if allow {
        app.allow_fps(&ui.ctx().clone());
    }
    rects
}

// ---------------------------------------------------------------- pieces

fn note(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).font(regular(SMALL)).color(pal().text3)).wrap());
}

fn problem(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(format!("{} {text}", icon::WARNING_CIRCLE)).font(regular(BODY)).color(pal().crit)).wrap());
}

/// A setting's row as Settings has it. In a space of no height: the row centers in what there is, which grows from there.
fn setting(ui: &mut Ui, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 0.0), Layout::top_down(Align::Min), |ui| super::prefs::row(ui, title, desc, control));
}

fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(medium(BODY)).color(pal().text));
}

/// `n` parts of a card side by side where there's room for `min_w` each, else below each other.
fn panes(ui: &mut Ui, h: f32, n: usize, min_w: f32, mut add: impl FnMut(&mut Ui, usize)) {
    for (i, r) in cols(ui, h, n, min_w).into_iter().enumerate() {
        let mut part = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)));
        part.spacing_mut().item_spacing.y = 4.0;
        add(&mut part, i);
    }
}

/// Label and value lines: in two columns where there's room, else one list.
fn facts(ui: &mut Ui, rows: &[(&str, String)]) {
    const LEAST: f32 = 340.0;
    let n = if ui.available_width() >= 2.0 * LEAST { 2 } else { 1 };
    let each = rows.len().div_ceil(n);
    let parts: Vec<_> = rows.chunks(each.max(1)).collect();
    // (a value at the end of one column and the next column's label would read as one phrase at the cards' own gap)
    side_by_side(ui, &vec![1.0; parts.len()], 32.0, |ui, i| super::kv_rows(ui, parts[i]));
}

/// One line of a table: a name with a smaller line under it, and figures in columns of these widths at the right,
/// `keep` px from the edge. The head has no `sub` and says what each column is.
fn table_row(ui: &mut Ui, (name, sub): (&str, &str), cells: &[(String, f32)], head: Option<&[&str]>, keep: f32, last: bool) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if sub.is_empty() { 30.0 } else { 46.0 }), Sense::hover());
    if let Some(head) = head {
        let said: Vec<String> = head.iter().zip(cells).map(|(h, c)| format!("{h} {}", c.0)).collect();
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}, {sub}: {}", said.join(", "))));
    }
    let (p, y) = (ui.painter(), rect.center().y);
    let (font, ink) = if head.is_none() { (medium(SMALL), pal().text3) } else { (regular(BODY), pal().text) };
    let mut right = rect.right() - keep;
    for (text, w) in cells.iter().rev() {
        p.text(pos2(right, y), Align2::RIGHT_CENTER, text, font.clone(), ink);
        right -= w;
    }
    let w = right - rect.left() - 8.0;
    if sub.is_empty() {
        cell(p, rect.left(), w, y, name, font, ink);
    } else {
        cell(p, rect.left(), w, y - 8.0, name, font, ink);
        cell(p, rect.left(), w, y + 10.0, sub, regular(SMALL), pal().text2);
    }
    if !last {
        p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
    }
    rect
}

/// A line graph with its name and present value above it.
fn small_chart(ui: &mut Ui, id: &str, title: &str, series: &[(&str, Color32, usize)], value: &dyn Fn(f32) -> String, floor: Option<f32>, (frames, now, range): (&VecDeque<Frame>, f64, f64)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.add(Label::new(RichText::new(title).font(medium(SMALL)).color(pal().text2)).truncate());
        if series.len() > 1 {
            for (name, color, _) in series {
                legend(ui, *color, name, "");
            }
        }
    });
    let c = Chart {
        id,
        series: series.iter().map(|(n, c, i)| Series { name: n.to_string(), color: *c, idx: *i }).collect(),
        height: ui.available_height().max(80.0),
        floor,
        ceil: floor.map(|_| 1.0),
        conv: |x| x,
        axis: value,
        value,
    };
    chart(ui, &c, frames, now, range);
}

fn ms(v: f32) -> String {
    if v.is_finite() { format!("{} ms", num(v, if v == 0.0 { 0 } else if v < 1.0 { 2 } else if v < 10.0 { 1 } else { 0 })) } else { "—".into() }
}

/// A loss too small for a decimal isn't 0.
fn loss_text(pct: f32) -> String {
    match pct {
        x if !x.is_finite() => "—".into(),
        x if x > 0.0 && x < 0.1 => "<0.1%".into(),
        x => format!("{}%", num(x, if x > 0.0 && x < 10.0 { 1 } else { 0 })),
    }
}

fn bytes(b: u64) -> String {
    match b as f32 {
        x if x < 1e3 => format!("{b} B"),
        x if x < 1e6 => format!("{} KB", num(x / 1e3, 0)),
        x if x < 1e9 => format!("{} MB", num(x / 1e6, 1)),
        x => format!("{} GB", num(x / 1e9, 2)),
    }
}

/// A count with its thousands apart: "48,312".
fn count(n: u64) -> String {
    let s = n.to_string();
    s.bytes().enumerate().flat_map(|(i, b)| (i > 0 && (s.len() - i).is_multiple_of(3)).then_some(',').into_iter().chain([b as char])).collect()
}

// ---------------------------------------------------------------- the adapter's details

fn details_card(ui: &mut Ui, state: &mut NetUi, all: &[Adapter], a: &Adapter, link: Option<&LinkLive>) {
    let secret = a.mac.is_some() || a.ssid.is_some();
    ui.horizontal(|ui| {
        card_title(ui, icon::IDENTIFICATION_CARD, "Connection details", "");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if secret {
                let (glyph, label) = if state.reveal { (icon::EYE_SLASH, "Hide") } else { (icon::EYE, "Show") };
                if button(ui, Some(glyph), label, Kind::Secondary).on_hover_text("The hardware address and the Wi-Fi name, hidden so a screenshot doesn't give them away").clicked() {
                    state.reveal = !state.reveal;
                }
            }
            if all.len() > 1 {
                egui::ComboBox::from_id_salt("net-adapter").width(210.0).icon(caret).truncate().selected_text(RichText::new(&a.name).font(regular(BODY))).show_ui(ui, |ui| {
                    for x in all {
                        if ui.selectable_label(x.name == a.name, &x.name).clicked() {
                            state.adapter = Some(x.name.clone());
                        }
                    }
                });
            }
        });
    });
    let rows = details(a, link, state.reveal);
    facts(ui, &rows);
    ui.add_space(4.0);
    note(ui, "Link speed is what this adapter agreed on with your router or switch. It isn't your internet speed: the speed test measures that.");
}

fn details(a: &Adapter, link: Option<&LinkLive>, reveal: bool) -> Vec<(&'static str, String)> {
    let missing = || "Not reported".to_string();
    let hidden = |v: &Option<String>| v.as_ref().map_or_else(missing, |v| if reveal { v.clone() } else { "Hidden".into() });
    let now = link.and_then(|l| l.frames.back()).map(|f| [f.v[slot::RATE], f.v[slot::RATE + 1]]).filter(|v| v.iter().all(|x| x.is_finite()));
    let mut rows = vec![
        ("Adapter", if a.model.is_empty() { a.name.clone() } else { a.model.clone() }),
        ("Type", if a.wifi { "Wi-Fi".into() } else { "Ethernet".into() }),
        ("Status", if a.up { "Connected".into() } else { "Not connected".into() }),
    ];
    if !a.driver.is_empty() {
        rows.push(("Driver", a.driver.clone()));
    }
    if a.up {
        rows.push(("Link speed (negotiated)", a.link_mbps.map_or_else(missing, net::link_speed)));
        rows.push(("Traffic now", now.map_or_else(missing, |[d, u]| format!("{} Mbps down · {} Mbps up", mbps(d * 8.0), mbps(u * 8.0)))));
    }
    if a.wifi && a.up {
        let denied = || "Location access is off in Windows".to_string();
        rows.push(("Wi-Fi name", if a.wifi_denied { denied() } else { hidden(&a.ssid) }));
        rows.push(("Band", if a.wifi_denied { denied() } else { a.band.clone().unwrap_or_else(missing) }));
        rows.push(("Signal", if a.wifi_denied { denied() } else { signal(a).unwrap_or_else(missing) }));
    }
    rows.push(("MAC address", hidden(&a.mac)));
    if a.up {
        rows.push(("IPv4 address", if a.ipv4.is_empty() { missing() } else { a.ipv4.join(", ") }));
        if let Some(v6) = global_v6(a) {
            rows.push(("IPv6 address", v6.clone()));
        }
        rows.push(("Router", a.gateway.clone().unwrap_or_else(missing)));
        rows.push(("DNS servers", if a.dns.is_empty() { missing() } else { a.dns.join(", ") }));
    }
    rows
}

/// Link-local fe80:: addresses are on every adapter and say nothing.
fn global_v6(a: &Adapter) -> Option<&String> {
    a.ipv6.iter().find(|x| !x.starts_with("fe80"))
}

/// "-56 dBm · Good · 77%": what of it the system gives.
fn signal(a: &Adapter) -> Option<String> {
    let word = a.signal_dbm.map(|d| match d {
        d if d >= -55 => "Excellent",
        d if d >= -67 => "Good",
        d if d >= -75 => "Fair",
        _ => "Weak",
    });
    let parts: Vec<String> = [a.signal_dbm.map(|d| format!("{} dBm", num(d as f32, 0))), word.map(String::from), a.quality_pct.map(|q| format!("{q}%"))].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

// ---------------------------------------------------------------- latency

/// Targets offered beside the router, with whose they are.
const OFFERED: [(&str, &str); 2] = [("1.1.1.1", "Cloudflare's public name server"), ("8.8.8.8", "Google's public name server")];

const LATENCY_COLS: [(&str, f32); 6] = [("Average", 64.0), ("Lowest", 64.0), ("Highest", 64.0), ("Jitter", 64.0), ("Loss", 52.0), ("Interruptions", 88.0)];

/// Returns whether a setting changed.
fn latency_card(ui: &mut Ui, state: &mut NetUi, s: &mut Settings, live: &Live, now: f64, range: f64) -> bool {
    let mut changed = false;
    card_title(ui, icon::PULSE, "Latency", "How long the network takes to answer");
    ui.add_space(4.0);
    setting(ui, "Monitor latency", "Asks each target below for an answer every few seconds while Cinder is open, and saves the figures on this PC for 30 days. Every target sees this PC's address, like any website you visit.", |ui| {
        changed |= toggle(ui, &mut s.net_monitor, "Monitor latency").changed();
    });
    if s.net_monitor {
        divider(ui);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 8.0);
            segmented(ui, "net-back", &mut state.back, &BACK.map(|b| b.0));
            ui.label(RichText::new("Ask every").font(regular(BODY)).color(pal().text2));
            let mut i = netmon::EVERY_S.iter().rposition(|e| *e <= s.net_every_s).unwrap_or(0);
            if segmented(ui, "net-every", &mut i, &["1 s", "2 s", "5 s", "10 s"]) {
                s.net_every_s = netmon::EVERY_S[i];
                changed = true;
            }
        });
    }
    ui.add_space(4.0);

    let (_, back, step) = BACK[state.back];
    let unix = crate::tune::unix_now();
    let saved = s.net_monitor && back > 0;
    let from = (unix - back.min(unix)) / step * step;
    // (what the monitor has is about the targets it last heard of: a new one has nothing yet)
    let place = |t: &Target| live.targets.iter().position(|x| x == t);
    let views: Vec<(Vec<f32>, Stats)> = s.net_targets.iter().map(|t| if saved { netmon::curve(&live.saved.lines, t, from, unix, step) } else { (Vec::new(), place(t).filter(|_| s.net_monitor).map_or_else(|| netmon::stats(std::iter::empty()), |i| live.stats(i, now, range))) }).collect();

    let mut remove = None;
    if !s.net_targets.is_empty() {
        ui.spacing_mut().item_spacing.y = 0.0;
        table_row(ui, ("Target", ""), &LATENCY_COLS.map(|c| (c.0.to_string(), c.1)), None, 36.0, false);
        for (i, t) in s.net_targets.iter().enumerate() {
            let v = &views[i].1;
            let state = if !s.net_monitor { "Not monitored".into() } else { place(t).map_or("Waiting for an answer…".into(), |i| live.aims[i].text(t.port)) };
            let loss = v.loss_pct();
            let figures = [ms(v.avg), ms(v.min), ms(v.max), ms(v.jitter), loss_text(loss), if v.sent == 0 { "—".into() } else { v.interruptions.to_string() }];
            let cells: Vec<(String, f32)> = figures.into_iter().zip(LATENCY_COLS).map(|(f, c)| (f, c.1)).collect();
            let r = table_row(ui, (&t.label(), &state), &cells, Some(&LATENCY_COLS.map(|c| c.0)), 36.0, i + 1 == s.net_targets.len());
            let x = Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), vec2(28.0, 28.0));
            let b = ui.interact(x, ui.scope_id().with(("net-remove", i)), Sense::click()).on_hover_text("Remove").on_hover_cursor(egui::CursorIcon::PointingHand);
            b.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Remove {}", t.label())));
            let p = ui.painter();
            if b.hovered() {
                p.rect_filled(x, 7, pal().hover);
            }
            if focus_visible(&b) {
                p.rect_stroke(x, 7, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
            }
            p.text(x.center(), Align2::CENTER_CENTER, icon::X, regular(14.0), if b.hovered() { pal().text } else { pal().text2 });
            if b.clicked() {
                remove = Some(i);
            }
        }
        ui.spacing_mut().item_spacing.y = ITEM_GAP;
    }

    if s.net_monitor && !s.net_targets.is_empty() {
        ui.add_space(6.0);
        let n = s.net_targets.len();
        for pair in (0..n).step_by(2) {
            panes(ui, if saved { 128.0 } else { 150.0 }, (n - pair).min(2), 400.0, |ui, k| {
                let (t, i) = (&s.net_targets[pair + k], pair + k);
                let name = t.label();
                if saved {
                    ui.add(Label::new(RichText::new(&name).font(medium(SMALL)).color(pal().text2)).truncate());
                    // a line needs two points
                    if views[i].0.iter().filter(|v| v.is_finite()).count() >= 2 {
                        super::health::graph(ui, &views[i].0, &name, ms, pal().cpu);
                        let r = ui.available_rect_before_wrap();
                        ui.painter().text(r.left_top(), Align2::LEFT_TOP, format!("{} ago", BACK[state.back].0), regular(SMALL), pal().text3);
                        ui.painter().text(pos2(r.right() - 64.0, r.top()), Align2::RIGHT_TOP, "Now", regular(SMALL), pal().text3);
                    } else {
                        note(ui, "Not enough saved yet. One point is added every five minutes while latency is monitored.");
                    }
                } else if let Some(at) = place(t) {
                    small_chart(ui, &format!("net-latency-{at}"), &name, &[("Latency", pal().cpu, at)], &ms, Some(0.0), (&live.frames, now, range));
                }
            });
            ui.add_space(8.0);
        }
        note(ui, &format!("{} Loss counts only targets that have answered before; many routers and servers never do, and that says nothing about your connection. Sleep and time without a network don't count. An interruption is three or more answers missing in a row. Pings and TCP connections take different times, so compare a target only with itself.", if saved { "A gap in a line is time that wasn't monitored, or without any answer." } else { "A gap in a line is an answer that never came." }));
        for e in [&live.saved.error, &live.save_error].into_iter().flatten() {
            problem(ui, e);
        }
    }
    if let Some(i) = remove {
        s.net_targets.remove(i);
        changed = true;
    }

    changed |= add_target(ui, state, s);

    ui.add_space(4.0);
    fold(ui, &mut state.notify_open, "Notifications", |ui| {
        setting(ui, "Network notifications", "Notify me when answers get lost or slow, when an adapter disconnects or disappears, and when its link speed changes. They come only while latency is monitored.", |ui| {
            changed |= toggle(ui, &mut s.net_alerts, "Network notifications").changed();
        });
        if !s.net_alerts {
            return;
        }
        for (name, desc, value, limits, step, unit) in [
            ("Lost answers", "Over the last minute, for each target", &mut s.net_alert_loss, (1, 100), 1, "%"),
            ("Slow answers", "Average over the last minute, for each target", &mut s.net_alert_ms, (10, 1000), 10, " ms"),
            ("Quiet time", "The least between two notifications of the same kind about the same thing", &mut s.net_alert_every_min, (5, 120), 5, " min"),
        ] {
            divider(ui);
            let mut v = *value as i64;
            setting(ui, name, desc, |ui| {
                ui.add_sized([64.0, 20.0], Label::new(RichText::new(format!("{v}{unit}")).font(medium(BODY)).color(pal().text)));
                ui.add_space(8.0);
                ui.allocate_ui(vec2(200.0, 28.0), |ui| {
                    let r = slider(ui, &mut v, limits, step, None, name);
                    if r.changed() {
                        *value = v as u32;
                    }
                    // saved once it's let go of, as in Settings
                    changed |= r.drag_stopped() || (r.changed() && !r.dragged());
                });
            });
        }
    });
    changed
}

/// The buttons that add a target, and the field behind "Other…". Returns whether one was added.
fn add_target(ui: &mut Ui, state: &mut NetUi, s: &mut Settings) -> bool {
    if s.net_targets.len() >= netmon::MAX_TARGETS {
        state.typed = None;
        note(ui, &format!("Up to {} targets. Remove one to add another.", netmon::MAX_TARGETS));
        return false;
    }
    let mut new = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(RichText::new("Add").font(regular(BODY)).color(pal().text2));
        let router = Target::gateway();
        if !s.net_targets.contains(&router) && button(ui, Some(icon::PLUS), "Router", Kind::Secondary).clicked() {
            new = Some(router);
        }
        for (host, whose) in OFFERED {
            let t = Target { host: host.into(), port: None };
            if !s.net_targets.contains(&t) && button(ui, Some(icon::PLUS), host, Kind::Secondary).on_hover_text(whose).clicked() {
                new = Some(t);
            }
        }
        if state.typed.is_none() && button(ui, Some(icon::PLUS), "Other…", Kind::Secondary).clicked() {
            (state.typed, state.wrong) = (Some(String::new()), "");
        }
    });
    if let Some(text) = &mut state.typed {
        let mut done = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let field = ui.add(egui::TextEdit::singleline(text).hint_text(RichText::new("example.com or 192.168.1.1:443").color(pal().text3)).char_limit(260).desired_width(260.0).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)));
            field.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, "Name or address"));
            if field.changed() {
                state.wrong = "";
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if button(ui, None, "Add", Kind::Primary).clicked() || enter {
                match Target::parse(text) {
                    Ok(t) if s.net_targets.contains(&t) => state.wrong = "That one is in the list already.",
                    Ok(t) => new = Some(t),
                    Err(e) => state.wrong = e,
                }
            }
            done = button(ui, None, "Cancel", Kind::Ghost).clicked();
        });
        if !state.wrong.is_empty() {
            problem(ui, state.wrong);
        }
        note(ui, "A name or an address. Add a port after a colon to time a TCP connection to it instead of a ping.");
        if done || new.is_some() {
            state.typed = None;
        }
    }
    let added = new.is_some();
    s.net_targets.extend(new);
    added
}

// ---------------------------------------------------------------- errors and events

fn events_card(ui: &mut Ui, state: &mut NetUi, adapter: Option<&str>, live: &Live, now: f64, range: f64) {
    card_title(ui, icon::WARNING_DIAMOND, "Errors and events", "");
    let whole = |v: f32| if v.is_finite() { num(v, if v.fract() == 0.0 { 0 } else { 1 }) } else { "—".into() };
    let link = live.links.iter().find(|l| Some(l.link.name.as_str()) == adapter);
    match link {
        Some(l) => {
            let c = &l.link.counts;
            let pair = |v: [Option<u64>; 2], f: fn(u64) -> String| match v {
                [None, None] => "Not reported".to_string(),
                [a, b] => [a, b].map(|x| x.map_or("—".into(), f)).join(" · "),
            };
            let mut rows = vec![("Data received · sent", pair(c.bytes, bytes)), ("Packets received · sent", pair(c.packets, count)), ("Errors received · sent", pair(c.errors, count)), ("Drops received · sent", pair(c.drops, count))];
            if let Some(n) = c.changes {
                rows.push(("Times connected or disconnected", count(n)));
            }
            note(ui, &format!("{} since it was last started. Errors are damaged packets; drops are packets thrown away, for example when the PC was too busy or didn't need them. A few of either are normal.", l.link.name));
            facts(ui, &rows);
        }
        None => note(ui, if live.links.is_empty() { "Waiting for the adapters' counters…" } else { "Counters are read for network cards only, and this adapter isn't one." }),
    }
    if let Some(t) = live.tcp {
        ui.add_space(4.0);
        super::kv_rows(ui, &[("Whole PC: TCP connections reset", count(t.resets)), ("Whole PC: TCP packets sent again", count(t.resent))]);
        note(ui, "Counted since the PC started, for all adapters together: neither Windows nor Linux splits these by adapter.");
    }
    ui.add_space(6.0);
    let with_signal = link.filter(|l| l.link.signal.is_some() || l.frames.iter().any(|f| f.v[slot::SIGNAL].is_finite()));
    panes(ui, 150.0, 1 + link.is_some() as usize, 400.0, |ui, i| match link.filter(|_| i == 0) {
        Some(l) => small_chart(ui, "net-errors", "Errors and drops each second", &[("Errors", pal().magenta, slot::ERR), ("Drops", pal().cpu, slot::DROP)], &whole, Some(0.0), (&l.frames, now, range)),
        None => small_chart(ui, "net-tcp", "Whole PC, each second", &[("Reset", pal().magenta, slot::RESETS), ("Sent again", pal().cpu, slot::RESENT)], &whole, Some(0.0), (&live.tcp_frames, now, range)),
    });
    if let Some(l) = with_signal {
        ui.add_space(8.0);
        let strength = |v: f32| if cfg!(windows) { format!("{}%", num(v, 0)) } else { format!("{} dBm", num(v, 0)) };
        panes(ui, 150.0, 1, 0.0, |ui, _| small_chart(ui, "net-signal", "Wi-Fi signal", &[("Signal", pal().cpu, slot::SIGNAL)], &strength, None, (&l.frames, now, range)));
    }

    divider(ui);
    heading(ui, "Events");
    if live.events.is_empty() {
        note(ui, "No disconnection or change of link speed seen. Cinder notices them while this page is open or latency is monitored.");
        return;
    }
    let clock = super::storage::clock();
    ui.spacing_mut().item_spacing.y = 0.0;
    let list = |ui: &mut Ui, from: usize, n: usize| {
        let shown: Vec<_> = live.events.iter().rev().skip(from).take(n).collect();
        for (i, e) in shown.iter().enumerate() {
            kv(ui, &e.text(), &super::storage::when(e.at as i64, clock), i + 1 == shown.len());
        }
    };
    list(ui, 0, EVENTS);
    if live.events.len() > EVENTS {
        fold(ui, &mut state.events_open, &format!("{} earlier", live.events.len() - EVENTS), |ui| list(ui, EVENTS, usize::MAX));
    }
}

// ---------------------------------------------------------------- programs

const PROGRAM_COLS: [(&str, f32); 5] = [("PID", 62.0), ("Down", 78.0), ("Up", 78.0), ("Total", 78.0), ("Connections", 86.0)];

/// Returns whether the permission was asked for. `allowed`: it was given since Cinder started, and Windows wants a new
/// sign-in for it.
fn programs_card(ui: &mut Ui, p: &Programs, allowed: bool) -> bool {
    let mut allow = false;
    card_title(ui, icon::APP_WINDOW, "Programs using the network", "Read only while this list is on the screen");
    match p.known {
        Known::Counts(5) if allowed => note(ui, "The permission is given. Sign out of Windows and back in to see how much each program moves; until then only its connections are shown."),
        Known::Counts(5) => {
            let why = "Windows only tells accounts in its Performance Log Users group how much each program moves. It's the same permission Cinder's FPS counter uses. Cinder can add your account (Windows asks for permission). Programs you run can then read Windows' performance records too, and your account stays in the group until you take it out, also after uninstalling Cinder. It takes effect when you next sign in to Windows.";
            setting(ui, "Traffic needs a one-time permission", why, |ui| allow = button(ui, None, "Allow…", Kind::Primary).clicked());
        }
        Known::Counts(0) => note(ui, "This system doesn't say how much each program moves, so only connections are shown."),
        Known::Counts(code) => note(ui, &format!("Windows refused to say how much each program moves (code {code}), so only connections are shown.")),
        Known::Nothing => problem(ui, "The list of connections couldn't be read."),
        Known::Waiting | Known::Bytes => {}
    }
    if p.known == Known::Waiting {
        note(ui, "Looking…");
        return allow;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    if !p.list.is_empty() {
        table_row(ui, ("Name", ""), &PROGRAM_COLS.map(|c| (c.0.to_string(), c.1)), None, 0.0, false);
        let n = p.list.len().min(PROGRAMS);
        for (i, x) in p.list.iter().take(PROGRAMS).enumerate() {
            let bytes_known = p.known == Known::Bytes;
            let speed = |k: usize| x.rate.map_or("—".into(), |r| rate(r[k] / 1e6));
            let total = if bytes_known { bytes(x.total[0].saturating_add(x.total[1])) } else { "—".into() };
            let cells: Vec<(String, f32)> = [x.pid.to_string(), speed(0), speed(1), total, x.conns.to_string()].into_iter().zip(PROGRAM_COLS).map(|(f, c)| (f, c.1)).collect();
            table_row(ui, (&x.name, ""), &cells, Some(&PROGRAM_COLS.map(|c| c.0)), 0.0, i + 1 == n);
        }
    } else if p.known != Known::Nothing {
        note(ui, "No program has a connection right now.");
    }
    ui.spacing_mut().item_spacing.y = ITEM_GAP;
    ui.add_space(6.0);
    if p.missed {
        note(ui, "Some traffic came faster than Windows could report it, so these figures are too low.");
    }
    if p.list.len() > PROGRAMS {
        note(ui, &format!("The busiest {PROGRAMS} of {}.", p.list.len()));
    }
    note(ui, &scope(p, cfg!(windows)));
    allow
}

/// What the list leaves out.
fn scope(p: &Programs, windows: bool) -> String {
    if windows {
        return match p.known {
            Known::Bytes => "Total is down and up together since this list came on the screen. Traffic that stays on this PC isn't included. Windows reports a second or two late, so a program that has ended by then is missed.".into(),
            _ => "Connections are open TCP connections to other computers. UDP, which most online games and voice chats use, has none.".into(),
        };
    }
    let others = match p.others {
        0 => String::new(),
        1 => " 1 connection of such programs is left out now.".into(),
        n => format!(" {n} connections of such programs are left out now."),
    };
    format!("Your own programs' TCP connections, with the total down and up together since this list came on the screen. Not included: UDP, which most online games, voice chats and some browser traffic use; programs of the system and of other accounts; traffic that stays on this PC; and connections that open and close between two looks, two seconds apart.{others}")
}

pub fn mbps(v: f32) -> String {
    match v {
        x if !x.is_finite() => "—".into(),
        x if x >= 100.0 => num(x, 0),
        x if x >= 10.0 => num(x, 1),
        x => num(x, 2),
    }
}

fn speed_card(app: &mut App, ui: &mut Ui, t: &SpeedTest) {
    card_title(ui, icon::GAUGE, "Speed test", "");
    ui.add_space(14.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.0), Sense::hover());
    let p = ui.painter();
    // a figure being measured shows "…", one not reached yet "—"
    let shown = |v: Option<f32>, stage: &str, f: fn(f32) -> String| match v {
        Some(x) => f(x),
        None if t.running && t.stage == stage => "…".into(),
        None => "—".into(),
    };
    let jitter = t.jitter_ms.map_or(String::new(), |j| format!("Jitter {} ms", num(j, 1)));
    let figs = [
        ("Download", shown(t.down_mbps, "Download", mbps), "Mbps", String::new()),
        ("Upload", shown(t.up_mbps, "Upload", mbps), "Mbps", String::new()),
        ("Ping", shown(t.ping_ms, "Ping", |x| num(x, 0)), "ms", jitter),
    ];
    let w = r.width() / 3.0;
    for (i, (label, value, unit, sub)) in figs.iter().enumerate() {
        metric(p, egui::pos2(r.left() + i as f32 * w, r.top()), label, value, unit, sub, FIGURE, pal().text);
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_enabled_ui(!t.running, |ui| {
            let label = if t.running { "Testing…" } else if t.finished.is_some() { "Test again" } else { "Start" };
            if button(ui, Some(icon::PLAY), label, Kind::Primary).clicked() {
                net::start(app.net.test.clone(), ui.ctx().clone());
            }
        });
        if t.running {
            ui.add(egui::Spinner::new().size(14.0).color(pal().text2));
            ui.label(egui::RichText::new(format!("Measuring {}…", t.stage.to_lowercase())).font(regular(BODY)).color(pal().text2));
        } else if let (None, Some(at)) = (&t.error, t.finished) {
            let server = t.server.as_ref().map_or(String::new(), |s| format!(" · Cloudflare {s}"));
            ui.label(egui::RichText::new(format!("Tested {}{server}", ago(crate::tune::unix_now().saturating_sub(at) as f64).to_lowercase())).font(regular(BODY)).color(pal().text2));
        }
    });
    if t.finished.is_some() && !t.running {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1)); // keeps "Tested … ago" current
    }
    ui.add_space(8.0);
    // an error takes the note's place, wrapped, so a long one never runs off the card
    let note = match (&t.error, t.running) {
        (Some(e), false) => egui::RichText::new(format!("{} {e}", icon::WARNING_CIRCLE)).font(regular(BODY)).color(pal().crit),
        _ => egui::RichText::new(format!(
            "Runs only when you start it. Uses up to about 800 MB on a gigabit line. Cloudflare's server ({}) sees this PC's public IP address, like any website.",
            net::SERVER
        ))
        .font(regular(SMALL))
        .color(pal().text3),
    };
    ui.add(egui::Label::new(note).wrap());
}

fn connection_card(ui: &mut Ui, a: Option<&Adapter>) {
    let Some(a) = a else {
        card_title(ui, icon::GLOBE, "Connection", "");
        ui.add_space(8.0);
        ui.label(egui::RichText::new("No network adapter found.").font(regular(BODY)).color(pal().text3));
        return;
    };
    // the card's rows fill its height: the hardware's name goes beside the title
    let detail = if a.model.is_empty() { a.name.clone() } else { format!("{} · {}", a.model, a.name) };
    card_title(ui, if a.wifi { icon::WIFI_HIGH } else { icon::PLUGS_CONNECTED }, "Connection", &detail);
    ui.add_space(8.0);
    super::kv_rows(ui, &adapter_rows(a));
}

fn adapter_rows(a: &Adapter) -> Vec<(&'static str, String)> {
    let kind = if a.wifi { "Wi-Fi" } else { "Ethernet" };
    // the link speed shares the status line, so Wi-Fi's extra signal row still fits the card
    let speed = a.link_mbps.map_or(String::new(), |s| format!(" · {}", net::link_speed(s)));
    let mut rows = vec![("Status", if a.up { format!("Connected · {kind}{speed}") } else { format!("Not connected · {kind}") })];
    if let Some(s) = signal(a) {
        rows.push(("Signal", s));
    }
    rows.push(("IPv4 address", a.ipv4.first().cloned().unwrap_or_else(|| "—".into())));
    if let Some(g) = &a.gateway {
        rows.push(("Router", g.clone()));
    }
    if let Some(v6) = global_v6(a) {
        rows.push(("IPv6 address", v6.clone()));
    }
    let gb = |b: u64| format!("{} GB", num(b as f32 / 1e9, if b < 10_000_000_000 { 2 } else { 1 }));
    rows.push(("Received · sent", format!("{} · {}", gb(a.rx), gb(a.tx))));
    rows
}

fn traffic_card(ui: &mut Ui, data: &Shared, range: f64) {
    card_title(ui, icon::ARROWS_DOWN_UP, "Traffic", "All adapters");
    ui.add_space(2.0);
    let series = [("Download", pal().magenta, m::NET_RX), ("Upload", pal().green, m::NET_TX)];
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for (name, color, idx) in series {
            legend(ui, color, name, &format!("{} Mbps", mbps(data.now.v[idx] * 8.0)));
        }
    });
    ui.add_space(10.0);
    // ticks under 1 Mbps need their decimals (0.25, 0.5, …), or they all read "0 Mbps" or "1 Mbps"
    let axis = |x: f32| {
        let places = if (x * 10.0).fract().abs() > 1e-3 { 2 } else if x.fract().abs() > 1e-3 { 1 } else { 0 };
        if x <= 0.0 { "0".into() } else { format!("{} Mbps", num(x, places)) }
    };
    let value = |x: f32| format!("{} Mbps", mbps(x));
    let c = Chart {
        id: "net-traffic",
        series: series.iter().map(|(n, c, i)| Series { name: n.to_string(), color: *c, idx: *i }).collect(),
        height: ui.available_height().max(120.0),
        floor: Some(0.0),
        ceil: Some(1.0),
        conv: |x| x * 8.0, // stored in MB/s
        axis: &axis,
        value: &value,
    };
    chart(ui, &c, &data.hist, data.now.t, range);
}

fn adapters_card(ui: &mut Ui, list: &[Adapter]) {
    card_title(ui, icon::NETWORK, "Adapters", "");
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, a) in list.iter().enumerate() {
        let kind = if a.wifi { "Wi-Fi" } else { "Ethernet" };
        let state = if a.up { "connected" } else { "not connected" };
        let addr = a.ipv4.first().map_or(String::new(), |ip| format!(" · {ip}"));
        let link = a.link_mbps.map_or(String::new(), |s| format!(" · {}", net::link_speed(s)));
        kv(ui, &a.name, &format!("{kind}, {state}{addr}{link}"), i + 1 == list.len());
    }
}

/// Fills the page with a made-up network for the tests and the screenshots.
#[cfg(test)]
pub fn demo(app: &mut App, on: bool, back: usize) {
    app.settings.net_targets = vec![Target::gateway(), Target { host: "1.1.1.1".into(), port: None }, Target { host: "vpn.example".into(), port: Some(443) }, Target { host: "a-rather-long-name-of-a-server.somewhere.example".into(), port: None }];
    (app.settings.net_monitor, app.settings.net_alerts, app.settings.chart_range_s) = (on, on, 900);
    app.netmon.fake(netmon::demo(&app.settings.net_targets));
    let a = Adapter {
        name: "enp5s0".into(), up: true, link_mbps: Some(2500), model: "Example 2.5G Ethernet Controller".into(), driver: "example".into(), mac: Some("02:00:5E:00:53:01".into()), ipv4: vec!["192.0.2.20".into()], ipv6: vec!["fe80::1".into(), "2001:db8::20".into()],
        gateway: Some("192.0.2.1".into()), dns: vec!["192.0.2.1".into(), "2001:db8::1".into()], rx: 48_300_000_000, tx: 6_100_000_000, ..Default::default()
    };
    let w = Adapter { name: "wlan0".into(), wifi: true, up: true, link_mbps: Some(866), model: "Example Wi-Fi 6E".into(), driver: "example".into(), mac: Some("02:00:5E:00:53:02".into()), ssid: Some("Example Network".into()), band: Some("5 GHz".into()), signal_dbm: Some(-61), quality_pct: Some(70), ipv4: vec!["192.0.2.21".into()], ..Default::default() };
    *app.net.adapters.lock().unwrap() = vec![a, w];
    app.net.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    app.net_ui = NetUi { back, notify_open: on, ..Default::default() };
}

/// The demo's Wi-Fi adapter, with its names shown.
#[cfg(test)]
pub fn demo_wifi(app: &mut App) {
    (app.net_ui.adapter, app.net_ui.reveal, app.net_ui.typed, app.net_ui.wrong) = (Some("wlan0".into()), true, None, "");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netprocs::Known;
    use egui::{Pos2, Shape};

    #[test]
    fn speeds_read_naturally() {
        assert_eq!(mbps(941.6), "942");
        assert_eq!(mbps(94.27), "94.3");
        assert_eq!(mbps(9.421), "9.42");
        assert_eq!(mbps(f32::NAN), "—");
    }

    #[test]
    fn a_speed_tests_age_counts_the_time_the_pc_slept() {
        let ctx = egui::Context::default();
        let mut app = crate::app::App::build(&ctx, false, None);
        app.net.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600)); // leaves this PC's adapters alone
        // by the clock on the wall, which runs on through standby
        *app.net.test.lock().unwrap() = crate::net::SpeedTest { down_mbps: Some(941.0), finished: Some(crate::tune::unix_now() - 8 * 3600), ..Default::default() };
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| show(app, ui, data));
        assert!(drawn.iter().any(|t| t.starts_with("Tested 480 min")), "{drawn:?}");
    }

    type Drawn = (Vec<(String, Rect)>, Vec<Rect>);

    fn draw(app: &mut App, width: f32) -> Drawn {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 9000.0))), ..Default::default() };
        let data = Shared::default();
        // dropping an output with its font upload unapplied asserts in debug builds
        let mut cards = Vec::new();
        // in a scroll area, as in the app
        let mut pass = |app: &mut App| ctx.run_ui(input(), |ui| cards = egui::ScrollArea::vertical().show(ui, |ui| page(app, ui, &data)).inner);
        pass(app).textures_delta.clear();
        let mut out = pass(app);
        out.textures_delta.clear();
        (out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect(), cards)
    }

    fn app() -> App {
        App::build(&egui::Context::default(), false, None)
    }

    fn has((texts, _): &Drawn, what: &str) -> bool {
        texts.iter().any(|t| t.0.contains(what))
    }

    #[test]
    fn everything_stays_inside_its_card_at_every_width_and_off_every_other_text() {
        let mut app = app();
        for (on, back, wifi) in [(false, 0, false), (true, 0, true), (true, 1, false), (true, 2, true)] {
            demo(&mut app, on, back);
            if wifi {
                demo_wifi(&mut app);
            }
            app.net_ui.events_open = on;
            for width in [624.0, 760.0, 1000.0, 1440.0, 2264.0] {
                let (texts, cards) = draw(&mut app, width);
                for (i, (text, r)) in texts.iter().enumerate() {
                    assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{width} on {on} back {back}: {text:?} at {r:?} is outside every card");
                    for (other, o) in &texts[i + 1..] {
                        let both = r.shrink(2.0).intersect(o.shrink(2.0));
                        assert!(!both.is_positive(), "{width} on {on} back {back}: {text:?} at {r:?} is over {other:?} at {o:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_two_columns_of_details_keep_apart() {
        let mut app = app();
        demo(&mut app, true, 0);
        for width in [760.0, 1000.0, 2264.0] {
            let (texts, _) = draw(&mut app, width);
            let label = texts.iter().find(|t| t.0 == "MAC address").unwrap().1;
            let end = texts.iter().filter(|t| (t.1.center().y - label.center().y).abs() < 4.0 && t.1.right() < label.left()).map(|t| t.1.right()).fold(0.0, f32::max);
            assert!(end > 0.0 && label.left() - end > 28.0, "{width}: {} px", label.left() - end);
        }
    }

    #[test]
    fn a_mac_address_and_a_wifi_name_wait_for_the_eye() {
        let mut app = app();
        demo(&mut app, true, 0);
        app.net_ui.adapter = Some("wlan0".into());
        let d = draw(&mut app, 1000.0);
        assert!(has(&d, "Hidden") && has(&d, "Show") && !has(&d, "02:00:5E") && !has(&d, "Example Network"));
        demo_wifi(&mut app);
        let d = draw(&mut app, 1000.0);
        assert!(has(&d, "02:00:5E:00:53:02") && has(&d, "Example Network") && has(&d, "5 GHz") && has(&d, "-61 dBm · Good · 70%") || has(&d, "\u{2212}61 dBm · Good · 70%"));
        // Windows keeps the Wi-Fi details back while location access is off; what isn't known isn't made up
        let a = Adapter { wifi: true, up: true, wifi_denied: true, ..Default::default() };
        let rows = details(&a, None, true);
        let of = |k: &str| rows.iter().find(|r| r.0 == k).unwrap().1.clone();
        assert_eq!((of("Wi-Fi name"), of("Link speed (negotiated)"), of("Traffic now"), of("MAC address")), ("Location access is off in Windows".into(), "Not reported".into(), "Not reported".into(), "Not reported".into()));
        assert!(!details(&Adapter::default(), None, true).iter().any(|r| r.0 == "Traffic now" || r.0 == "Router"), "nothing about a connection there isn't");
    }

    #[test]
    fn latency_says_what_it_knows() {
        let mut app = app();
        demo(&mut app, false, 0);
        let d = draw(&mut app, 1000.0);
        assert!(has(&d, "Not monitored") && !has(&d, "Ask every") && has(&d, "Up to 4 targets"));
        assert!(!d.0.iter().any(|t| t.0.ends_with(" ms")), "old figures look current beside \"Not monitored\"");
        demo(&mut app, true, 0);
        let d = draw(&mut app, 1000.0);
        for what in ["Doesn't answer", "TCP port 443 · no answer", "Ping", "Ask every", "Interruptions", "stopped answering", "Lost answers", "Slow answers", "Quiet time"] {
            assert!(has(&d, what), "{what}");
        }
        assert!(!has(&d, "100%"), "a target that never answers has lost nothing");
        // nothing measured yet
        app.netmon.fake(Live::default());
        app.settings.net_targets.truncate(1);
        let d = draw(&mut app, 1000.0);
        assert!(has(&d, "Waiting for an answer…") && has(&d, "No disconnection") && has(&d, "Waiting for the adapters' counters…") && has(&d, "Looking…") && has(&d, "8.8.8.8"));
        app.net_ui.back = 2;
        assert!(has(&draw(&mut app, 1000.0), "Not enough saved yet"));
        assert_eq!([loss_text(0.0), loss_text(0.04), loss_text(1.25), loss_text(50.4), ms(0.0), ms(0.31), ms(4.26), ms(141.7), ms(f32::NAN), bytes(999), bytes(1_500_000), count(48_312), count(7), count(1_000_000)], ["0%", "<0.1%", "1.2%", "50%", "0 ms", "0.31 ms", "4.3 ms", "142 ms", "—", "999 B", "1.5 MB", "48,312", "7", "1,000,000"]);
    }

    #[test]
    fn the_programs_card_says_what_it_cant_see() {
        let mut app = app();
        demo(&mut app, true, 0);
        for (known, what) in [(Known::Bytes, "184"), (Known::Counts(5), "one-time permission"), (Known::Counts(0), "This system doesn't say"), (Known::Counts(1450), "(code 1450)"), (Known::Nothing, "couldn't be read")] {
            let mut live = netmon::demo(&app.settings.net_targets);
            live.programs.known = known;
            if known != Known::Bytes {
                live.programs.list.iter_mut().for_each(|p| p.rate = None);
            }
            app.netmon.fake(live);
            let d = draw(&mut app, 624.0);
            assert!(has(&d, what) || (known == Known::Bytes && has(&d, "190.0 MB")), "{known:?}");
        }
        let p = Programs { others: 1, ..Default::default() };
        assert!(scope(&p, false).ends_with("1 connection of such programs is left out now.") && !scope(&p, true).contains("such programs"));
    }
}
