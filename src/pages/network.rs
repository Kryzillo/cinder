//! Network: a speed test (only when asked), live traffic, and each adapter's addresses and link.

use super::cols;
use crate::app::App;
use crate::net::{self, Adapter, SpeedTest};
use crate::sampler::{Shared, m};
use crate::theme::*;
use crate::widgets::*;
use egui::{Sense, Ui, vec2};
use egui_phosphor::regular as icon;

/// The page's own state for the network monitor.
#[derive(Default)]
pub struct NetUi {}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    app.net.refresh();
    let test = app.net.test.lock().unwrap().clone();
    let adapters = app.net.adapters.lock().unwrap().clone();
    let main = net::main_adapter(&adapters);

    let rects = cols(ui, 280.0, 2, 420.0);
    card_at(ui, rects[0], |ui| speed_card(app, ui, &test));
    card_at(ui, rects[1], |ui| connection_card(ui, main));
    ui.add_space(GAP);
    let range = app.settings.chart_range_s as f64;
    let r = row(ui, 300.0, &[1.0])[0];
    card_at(ui, r, |ui| traffic_card(ui, data, range));
    if adapters.len() > 1 {
        ui.add_space(GAP);
        card(ui, |ui| adapters_card(ui, &adapters));
    }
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
    if let Some(d) = a.signal_dbm {
        let q = match d {
            d if d >= -55 => "Excellent",
            d if d >= -67 => "Good",
            d if d >= -75 => "Fair",
            _ => "Weak",
        };
        rows.push(("Signal", format!("{} dBm · {q}", num(d as f32, 0))));
    }
    rows.push(("IPv4 address", a.ipv4.first().cloned().unwrap_or_else(|| "—".into())));
    if let Some(g) = &a.gateway {
        rows.push(("Router", g.clone()));
    }
    // link-local fe80:: addresses are on every adapter and say nothing
    if let Some(v6) = a.ipv6.iter().find(|x| !x.starts_with("fe80")) {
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

#[cfg(test)]
mod tests {
    #[test]
    fn speeds_read_naturally() {
        assert_eq!(super::mbps(941.6), "942");
        assert_eq!(super::mbps(94.27), "94.3");
        assert_eq!(super::mbps(9.421), "9.42");
        assert_eq!(super::mbps(f32::NAN), "—");
    }

    #[test]
    fn a_speed_tests_age_counts_the_time_the_pc_slept() {
        let ctx = egui::Context::default();
        let mut app = crate::app::App::build(&ctx, false, None);
        app.net.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600)); // leaves this PC's adapters alone
        // by the clock on the wall, which runs on through standby
        *app.net.test.lock().unwrap() = crate::net::SpeedTest { down_mbps: Some(941.0), finished: Some(crate::tune::unix_now() - 8 * 3600), ..Default::default() };
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| super::show(app, ui, data));
        assert!(drawn.iter().any(|t| t.starts_with("Tested 480 min")), "{drawn:?}");
    }
}
