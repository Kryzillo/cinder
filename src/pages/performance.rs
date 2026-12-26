//! Performance: history charts for power, temperatures, load, clocks, memory, fans, disk and network.

use super::cols;
use crate::app::App;
use crate::sampler::{Shared, m};
use crate::theme::*;
use crate::widgets::*;
use egui::{Color32, Rect, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

pub const RANGES: [(u32, &str); 4] = [(60, "1 min"), (300, "5 min"), (900, "15 min"), (3600, "1 hour")];

/// A line chart card. Series colours keep one hue per entity across the app (CPU blue, the GPU its maker's colour from
/// gpu_color, a second GPU line gpu_partner),
/// and no chart mixes colours that fail the colour-vision check against each other.
struct Spec {
    icon: &'static str,
    title: &'static str,
    series: Vec<(&'static str, Color32, usize)>,
    floor: Option<f32>,
    ceil: Option<f32>,
    temp: bool,
    axis: Box<dyn Fn(f32) -> String>,
    value: Box<dyn Fn(f32) -> String>,
}

enum Card {
    Chart(Spec),
    Fans,
}

fn mbs_axis() -> Box<dyn Fn(f32) -> String> {
    Box::new(|x| match x {
        x if x <= 0.0 => "0".into(),
        x if x >= 1000.0 => format!("{} GB/s", num(x / 1000.0, if (x / 1000.0).fract() == 0.0 { 0 } else { 1 })),
        x => format!("{} MB/s", num(x, if x < 10.0 && x.fract() != 0.0 { 1 } else { 0 })),
    })
}

fn cards(f: bool) -> Vec<Card> {
    let unit = temp_unit(f);
    let watts = || -> Box<dyn Fn(f32) -> String> { Box::new(|x| format!("{} W", num(x, 0))) };
    let pct = || -> Box<dyn Fn(f32) -> String> { Box::new(|x| format!("{}%", num(x, 0))) };
    vec![
        Card::Chart(Spec { icon: icon::LIGHTNING, title: "Power", series: vec![("CPU", pal().cpu, m::CPU_W), ("GPU", gpu_color(), m::GPU_W), ("Total", gpu_partner(), m::TOTAL_W)], floor: Some(0.0), ceil: None, temp: false, axis: watts(), value: watts() }),
        // VRAM temperature lives on Overview and Sensors: a third GPU line has no colour left that stays clear of every
        // maker's pair
        Card::Chart(Spec {
            icon: icon::THERMOMETER,
            title: "Temperature",
            series: vec![("CPU", pal().cpu, m::CPU_TEMP), ("GPU hotspot", gpu_color(), m::GPU_HOT), ("GPU edge", gpu_partner(), m::GPU_EDGE)],
            floor: None,
            ceil: None,
            temp: true,
            axis: Box::new(|x| format!("{}°", num(x, 0))),
            value: Box::new(move |x| format!("{} {unit}", num(x, 0))),
        }),
        Card::Chart(Spec { icon: icon::GAUGE, title: "Usage", series: vec![("CPU", pal().cpu, m::CPU_USE), ("GPU", gpu_color(), m::GPU_USE)], floor: Some(0.0), ceil: Some(100.0), temp: false, axis: pct(), value: pct() }),
        Card::Chart(Spec {
            icon: icon::WAVE_SINE,
            title: "Clocks",
            series: vec![("CPU", pal().cpu, m::CPU_MHZ), ("GPU core", gpu_color(), m::GPU_SCLK), ("GPU memory", gpu_partner(), m::GPU_MCLK)],
            floor: Some(0.0),
            ceil: None,
            temp: false,
            axis: Box::new(|x| if x <= 0.0 { "0".into() } else { format!("{} GHz", num(x / 1000.0, if (x / 1000.0).fract() == 0.0 { 0 } else { 1 })) }),
            value: Box::new(|x| format!("{} GHz", num(x / 1000.0, 2))),
        }),
        Card::Chart(Spec {
            icon: icon::MEMORY,
            title: "Memory",
            series: vec![("System RAM", gpu_partner(), m::RAM), ("VRAM", gpu_color(), m::VRAM)],
            floor: Some(0.0),
            ceil: None,
            temp: false,
            axis: Box::new(|x| format!("{} GB", num(x, 0))),
            value: Box::new(|x| format!("{} GB", num(x, 1))),
        }),
        Card::Fans,
        // separate charts: disk bursts run ~1000x higher than network traffic
        Card::Chart(Spec { icon: icon::HARD_DRIVES, title: "Disk", series: vec![("Read", pal().aqua, m::DISK_R), ("Write", pal().yellow, m::DISK_W)], floor: Some(0.0), ceil: Some(1.0), temp: false, axis: mbs_axis(), value: Box::new(rate) }),
        Card::Chart(Spec { icon: icon::WIFI_HIGH, title: "Network", series: vec![("Download", pal().magenta, m::NET_RX), ("Upload", pal().green, m::NET_TX)], floor: Some(0.0), ceil: Some(1.0), temp: false, axis: mbs_axis(), value: Box::new(rate) }),
    ]
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    let f = app.settings.fahrenheit;
    let range = app.settings.chart_range_s as f64;
    let cards = cards(f);
    let locked = super::overview::locked_power(data, app.setup_needed).map_or("", |why| why[1]);
    for pair in cards.chunks(2) {
        let rects = cols(ui, 290.0, pair.len(), 420.0);
        for (card, rect) in pair.iter().zip(rects) {
            card_at(ui, rect, |ui| match card {
                Card::Chart(spec) => chart_card(ui, spec, data, f, range, locked),
                Card::Fans => fans_card(ui, data, range, &app.settings),
            });
        }
        ui.add_space(GAP);
    }
}

/// `locked`: why the processor's power is missing, when that's known.
fn chart_card(ui: &mut Ui, spec: &Spec, data: &Shared, f: bool, range: f64, locked: &str) {
    card_title(ui, spec.icon, spec.title, if spec.title == "Power" { locked } else { "" });
    ui.add_space(2.0);
    // sensors this PC doesn't have get no legend entry or line; a lone GPU temperature is just "GPU"
    // (nor does a total of the graphics card alone: it's the GPU's line again, under a name that promises more)
    let whole = data.now.power_parts.iter().any(|p| p.0 != "GPU");
    let has = |i: usize| (data.now.v[i].is_finite() || data.stats[i].max.is_finite()) && (i != m::TOTAL_W || whole);
    let series: Vec<(&str, Color32, usize)> =
        spec.series.iter().filter(|s| has(s.2)).map(|&(n, c, i)| if i == m::GPU_EDGE && !has(m::GPU_HOT) { ("GPU", gpu_color(), i) } else { (n, c, i) }).collect();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for (name, color, idx) in &series {
            let raw = data.now.v[*idx];
            let shown = (spec.value)(temp_val(raw, spec.temp && f));
            legend(ui, *color, name, if raw.is_finite() { &shown } else { "—" });
        }
    });
    ui.add_space(10.0);
    let c = Chart {
        id: spec.title,
        series: series.iter().map(|(n, c, i)| Series { name: n.to_string(), color: *c, idx: *i }).collect(),
        height: ui.available_height().max(120.0),
        floor: spec.floor,
        ceil: spec.ceil,
        conv: if spec.temp && f { |x| temp_val(x, true) } else { |x| x },
        axis: &*spec.axis,
        value: &*spec.value,
    };
    chart(ui, &c, &data.hist, data.now.t, range);
}

/// One row per fan: name, current speed and its own self-scaled sparkline, so identity never rests on colour.
fn fans_card(ui: &mut Ui, data: &Shared, range: f64, names: &crate::settings::Settings) {
    card_title(ui, icon::FAN, "Fans", "");
    ui.add_space(6.0);
    let mut rows: Vec<(String, usize, Color32)> = Vec::new();
    if data.now.v[m::GPU_FAN].is_finite() {
        rows.push(("GPU".into(), m::GPU_FAN, gpu_color()));
    } else if data.now.v[m::GPU_FAN_PCT].is_finite() {
        rows.push(("GPU".into(), m::GPU_FAN_PCT, gpu_color())); // all NVIDIA's driver gives
    }
    for &n in data.info.fan_headers.iter().filter(|n| super::has_fan(data, **n)) {
        rows.push((names.fan_name(n), m::FAN1 + n as usize - 1, pal().aqua));
    }
    if rows.is_empty() {
        ui.label(egui::RichText::new(super::no_fans(data)).font(regular(BODY)).color(pal().text3));
        return;
    }
    let t0 = data.now.t - range;
    let start = data.hist.partition_point(|fr| fr.t < t0);
    let frames = data.hist.range(start..);
    let row_h = (ui.available_height() / rows.len() as f32).clamp(28.0, 52.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, (name, k, color)) in rows.iter().enumerate() {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
        let p = ui.painter();
        let now = data.now.v[*k];
        let unit = if *k == m::GPU_FAN_PCT { "%" } else { " RPM" };
        line(p, rect.left(), rect.left() + 150.0, rect.center().y, name, &bare(&format!("{}{unit}", num(now, 0))));
        let spark = Rect::from_min_max(pos2(rect.left() + 170.0, rect.top() + 7.0), pos2(rect.right() - 4.0, rect.bottom() - 7.0));
        let vals: Vec<f32> = frames.clone().map(|fr| fr.v[*k]).collect();
        let peak = vals.iter().copied().fold(0.0f32, f32::max);
        // scaled from zero, so a steady fan reads as a flat line instead of magnified noise
        let (lo, hi) = (0.0, (peak * 1.15).max(1.0));
        p.hline(spark.x_range(), spark.bottom().round() + 0.5, Stroke::new(1.0, pal().grid));
        sparkline(p, spark, &vals, *color, lo, hi);
        if i + 1 < rows.len() {
            p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
        }
        if let Some(ptr) = resp.hover_pos().filter(|ptr| spark.contains(*ptr))
            && !vals.is_empty()
        {
            let j = (((ptr.x - spark.left()) / spark.width()) * (vals.len() - 1) as f32).round() as usize;
            let j = j.min(vals.len() - 1);
            let x = spark.left() + spark.width() * j as f32 / (vals.len() - 1).max(1) as f32;
            p.vline(x, spark.y_range(), Stroke::new(1.0, pal().border_hi));
            let ago = data.now.t - data.hist.get(start + j).map_or(data.now.t, |fr| fr.t);
            resp.on_hover_text_at_pointer(format!("{name}: {}{unit} · {}", num(vals[j], 0), crate::widgets::ago(ago)));
        }
    }
}

#[test]
fn the_fans_card_lists_a_stopped_fan_and_one_given_in_percent() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut data = Shared::default();
    (data.now.v[m::GPU_FAN_PCT], data.now.v[m::FAN1], data.now.v[m::FAN1 + 1]) = (45.0, 0.0, 0.0);
    data.info.fan_headers = vec![1, 2];
    data.fan_turned[0] = true;
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 300.0))), ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| fans_card(ui, &data, 60.0, &Default::default()));
    out.textures_delta.clear();
    let mut drawn: Vec<String> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect();
    drawn.sort();
    for want in ["45%", "GPU", "Fan 1", "0 RPM"] {
        assert!(drawn.iter().any(|t| t == want), "no {want} in {drawn:?}");
    }
    assert!(!drawn.iter().any(|t| t == "Fan 2"), "{drawn:?}");
}

#[test]
fn the_power_card_says_whats_missing_and_calls_no_lone_part_the_total() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let drawn = |data: &Shared, n: usize| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(500.0, 300.0))), ..Default::default() };
        let cards = cards(false);
        let Card::Chart(spec) = &cards[n] else { unreachable!() };
        let mut out = ctx.run_ui(input, |ui| chart_card(ui, spec, data, false, 60.0, "CPU power needs setup"));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n")
    };
    // no power figure at all, though a minute of samples came
    let mut data = Shared::default();
    data.hist = (0..60).map(|i| crate::sampler::Frame { t: i as f64, v: [f32::NAN; m::N] }).collect();
    data.now.t = 59.0;
    let t = drawn(&data, 0);
    assert!(t.contains("CPU power needs setup") && t.contains("No readings") && !t.contains("Not reported on this PC"), "{t}");
    assert!(!drawn(&data, 1).contains("CPU power"), "the reason is the Power card's alone");
    (data.now.v[m::GPU_W], data.now.v[m::TOTAL_W]) = (210.0, 210.0);
    for (parts, total) in [(&[("GPU", 210.0)][..], false), (&[("CPU", 60.0), ("GPU", 210.0)], true), (&[("Rest of system", 12.0)], true)] {
        data.now.power_parts = parts.iter().map(|p| (p.0.to_string(), p.1)).collect();
        let t = drawn(&data, 0);
        assert!(t.lines().any(|l| l == "GPU") && t.contains("Total") == total, "{parts:?}: {t}");
    }
}
