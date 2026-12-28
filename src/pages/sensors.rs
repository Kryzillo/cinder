//! Sensors: every hwmon reading, grouped by chip, with the lowest and highest Cinder has read.

use crate::app::App;
use crate::sampler::{Reading, Sensor, Shared};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

fn show_value(s: &Sensor, v: f32, f: bool) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    match s.unit {
        "°C" => temp(v, f),
        "V" => format!("{} V", num(v, 3)),
        "A" => format!("{} A", num(v, 2)),
        "W" => format!("{} W", num(v, 1)),
        "GB" => format!("{} GB", num(v, 1)),
        u => format!("{} {u}", num(v, 0)),
    }
}

/// Processor, graphics and board first; ACPI's coarse zone last.
fn chip_rank(chip: &str) -> u8 {
    match chip {
        c if c.starts_with("Processor") => 0,
        c if c.starts_with("Graphics") => 1,
        c if c.starts_with("Motherboard") => 2,
        c if c.starts_with("NVMe") || c.starts_with("SATA") => 3,
        "Wi-Fi" => 4,
        "ACPI thermal zone" => 6,
        _ => 5,
    }
}

fn chip_icon(chip: &str) -> &'static str {
    match chip {
        c if c.starts_with("Processor") => icon::CPU,
        c if c.starts_with("Graphics") => icon::GRAPHICS_CARD,
        c if c.starts_with("NVMe") || c.starts_with("SATA") => icon::HARD_DRIVE,
        c if c.starts_with("Motherboard") => icon::CIRCUITRY,
        c if c.starts_with("Wi-Fi") => icon::WIFI_HIGH,
        _ => icon::THERMOMETER,
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    let f = app.settings.fahrenheit;
    let q = app.query.trim().to_lowercase();
    let matches = |s: &Sensor| q.is_empty() || s.label.to_lowercase().contains(&q) || s.chip.to_lowercase().contains(&q);
    let mut groups: Vec<(&str, Vec<&Sensor>)> = Vec::new();
    for s in data.sensors.iter().filter(|s| matches(s)) {
        match groups.iter_mut().find(|g| g.0 == s.chip) {
            Some(g) => g.1.push(s),
            None => groups.push((&s.chip, vec![s])),
        }
    }
    groups.sort_by_key(|g| chip_rank(g.0)); // stable, so drives keep their order
    let empty = if data.sensors.is_empty() {
        // the first sample comes with the list, so an empty one after it is all there is
        Some(if data.hist.is_empty() { "Reading sensors…" } else { "This PC doesn't report any sensors." })
    } else if groups.is_empty() {
        Some("No sensors match your search.")
    } else {
        None
    };
    if let Some(msg) = empty {
        ui.label(RichText::new(msg).font(regular(BODY)).color(pal().text3));
        ui.add_space(GAP);
        return without(ui, data);
    }
    if ui.available_width() < 900.0 {
        for (chip, rows) in &groups {
            chip_card(ui, chip, rows, f);
            ui.add_space(GAP);
        }
        return without(ui, data);
    }
    // two columns, each card going to the shorter one
    let mut split: [Vec<usize>; 2] = Default::default();
    let mut height = [0usize; 2];
    for (i, g) in groups.iter().enumerate() {
        let c = usize::from(height[1] < height[0]);
        split[c].push(i);
        height[c] += g.1.len() + 3;
    }
    ui.spacing_mut().item_spacing.x = GAP;
    ui.columns(2, |cols| {
        for (col, idx) in cols.iter_mut().zip(&split) {
            for &i in idx {
                chip_card(col, groups[i].0, &groups[i].1, f);
                col.add_space(GAP);
            }
        }
    });
    without(ui, data);
}

/// Under the list: the sensors this PC is without that a user would look for here, each with why (the same words for
/// two of them are said once).
fn without(ui: &mut Ui, data: &Shared) {
    let why = |reading| data.info.gap(reading).words().map(|w| w.1);
    let lines = match (why(Reading::CpuTemp), why(Reading::BoardTemps)) {
        (Some(cpu), Some(board)) if cpu == board => vec![format!("Processor temperature, motherboard temperatures and fan speeds: {cpu}")],
        (cpu, board) => cpu.map(|w| format!("Processor temperature: {w}")).into_iter().chain(board.map(|w| format!("Motherboard temperatures and fan speeds: {w}"))).collect(),
    };
    for line in lines {
        ui.add(egui::Label::new(RichText::new(line).font(regular(SMALL)).color(pal().text3)).wrap());
    }
}

/// What Low and High leave out on Linux, where reading every sensor costs too much to do each second.
const LOW_HIGH: &str = "Low and High are the lowest and highest Cinder has read. While this page is closed it reads the sensors far less often, so a short peak can be missed.";

fn chip_card(ui: &mut Ui, chip: &str, rows: &[&Sensor], f: bool) {
    card(ui, |ui| {
        let n = rows.len();
        card_title(ui, chip_icon(chip), chip, &format!("{n} sensor{}", if n == 1 { "" } else { "s" }));
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let w = ui.available_width();
        let (hr, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::hover());
        // (on Windows they're taken from every reading)
        if cfg!(target_os = "linux") {
            resp.on_hover_text(LOW_HIGH);
        }
        let colx = [hr.right() - 168.0, hr.right() - 84.0, hr.right()];
        let p = ui.painter();
        p.text(pos2(hr.left(), hr.center().y), Align2::LEFT_CENTER, "Sensor", medium(SMALL), pal().text3);
        for (x, h) in colx.iter().zip(["Now", "Low", "High"]) {
            p.text(pos2(*x, hr.center().y), Align2::RIGHT_CENTER, h, medium(SMALL), pal().text3);
        }
        for s in rows {
            let (rr, resp) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(rr.expand2(vec2(6.0, 0.0)), 6, pal().hover);
            }
            p.hline(rr.x_range(), rr.top().round() + 0.5, Stroke::new(1.0, pal().border));
            let label_clip = Rect::from_min_max(rr.min, pos2(colx[0] - 76.0, rr.max.y));
            p.with_clip_rect(label_clip.intersect(p.clip_rect())).text(pos2(rr.left(), rr.center().y), Align2::LEFT_CENTER, &s.label, regular(BODY), pal().text);
            // motherboard inputs with nothing plugged in read 0 °C or 127 °C (and up) the whole time
            if s.unit == "°C" && s.max.is_finite() && (s.max <= 0.0 || s.min >= 127.0) {
                p.text(pos2(colx[0], rr.center().y), Align2::RIGHT_CENTER, "Not connected", regular(BODY), pal().text3);
                continue;
            }
            p.text(pos2(colx[0], rr.center().y), Align2::RIGHT_CENTER, show_value(s, s.value, f), medium(BODY), pal().text);
            p.text(pos2(colx[1], rr.center().y), Align2::RIGHT_CENTER, show_value(s, s.min, f), regular(BODY), pal().text2);
            p.text(pos2(colx[2], rr.center().y), Align2::RIGHT_CENTER, show_value(s, s.max, f), regular(BODY), pal().text2);
        }
    });
}

#[test]
fn sensors_this_pc_is_without_say_why_under_the_list() {
    use crate::health::Gap;
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
        data.push(Default::default());
        data.sensors = vec![Sensor { value: 41.0, ..Sensor::new("Graphics", "Temperature", "°C") }];
        data.info.gaps = vec![(Reading::CpuTemp, Gap::Restricted("Needs the service: see Settings → Hardware sensors.".into())), (Reading::BoardTemps, Gap::Restricted("Needs the service: see Settings → Hardware sensors.".into()))];
        show(app, ui, data);
    });
    assert!(drawn.contains(&"Processor temperature, motherboard temperatures and fan speeds: Needs the service: see Settings → Hardware sensors.".to_string()), "{drawn:?}");
    // each for its own reason
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
        data.push(Default::default());
        data.info.gaps = vec![(Reading::BoardTemps, Gap::Unsupported("Reading the motherboard's sensor chip is switched off.".into()))];
        show(app, ui, data);
    });
    assert_eq!(drawn, ["This PC doesn't report any sensors.", "Motherboard temperatures and fan speeds: Reading the motherboard's sensor chip is switched off."]);
}

#[test]
fn a_pc_without_sensors_isnt_read_forever() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| show(app, ui, data));
    assert_eq!(drawn, ["Reading sensors…"]);
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
        data.push(Default::default());
        show(app, ui, data);
    });
    assert_eq!(drawn, ["This PC doesn't report any sensors."]);
    // nor in the overlay's list of sensors to add
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
        data.push(Default::default());
        super::overlay::show(app, ui, data);
    });
    assert!(drawn.iter().any(|t| t.ends_with("No sensors on this PC")) && !drawn.iter().any(|t| t.contains("Reading sensors")), "{drawn:?}");
}
