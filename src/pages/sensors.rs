//! Sensors: every hwmon reading, grouped by chip, with the lowest and highest Cinder has read. The motherboard's chip
//! has its temperatures, voltages and fans apart, its fan inputs can be named here, and what nothing identifies is in a
//! fold of its own.

use crate::app::App;
use crate::sampler::{Reading, Sensor, Shared};
use crate::settings::Settings;
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, CursorIcon, Id, Rect, RichText, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};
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
    let (names, renaming) = (&app.settings, &mut app.tuning.renaming);
    let matches = |s: &Sensor| q.is_empty() || s.name(names).to_lowercase().contains(&q) || s.label.to_lowercase().contains(&q) || s.chip.to_lowercase().contains(&q);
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
            chip_card(ui, chip, rows, names, renaming, !q.is_empty(), f);
            ui.add_space(GAP);
        }
        without(ui, data);
        return super::tuning::rename_dialog(app, ui);
    }
    // two columns, each card going to the shorter one
    let mut split: [Vec<usize>; 2] = Default::default();
    let mut height = [0usize; 2];
    for (i, g) in groups.iter().enumerate() {
        let c = usize::from(height[1] < height[0]);
        split[c].push(i);
        // (the board's unidentified inputs are folded away)
        height[c] += g.1.iter().filter(|s| known(s)).count() + 3;
    }
    ui.spacing_mut().item_spacing.x = GAP;
    ui.columns(2, |cols| {
        for (col, idx) in cols.iter_mut().zip(&split) {
            for &i in idx {
                chip_card(col, groups[i].0, &groups[i].1, names, renaming, !q.is_empty(), f);
                col.add_space(GAP);
            }
        }
    });
    without(ui, data);
    super::tuning::rename_dialog(app, ui);
}

/// Everything but an input of the motherboard's chip that nothing says the meaning of.
fn known(s: &Sensor) -> bool {
    s.board.as_ref().is_none_or(|b| b.known)
}

/// Under the list: the sensors this PC is without that a user would look for here, each with why (the same words for
/// two of them are said once).
fn without(ui: &mut Ui, data: &Shared) {
    let why = |reading| data.info.gap(reading).words().map(|w| w.1);
    let volts = why(Reading::BoardVolts).map(|w| format!("Motherboard voltages: {w}"));
    let lines = match (why(Reading::CpuTemp), why(Reading::BoardTemps)) {
        (Some(cpu), Some(board)) if cpu == board => vec![format!("Processor temperature, motherboard temperatures, voltages and fan speeds: {cpu}")],
        (cpu, board) => cpu.map(|w| format!("Processor temperature: {w}")).into_iter().chain(board.map(|w| format!("Motherboard temperatures, voltages and fan speeds: {w}"))).collect(),
    };
    for line in lines.into_iter().chain(volts) {
        ui.add(egui::Label::new(RichText::new(line).font(regular(SMALL)).color(pal().text3)).wrap());
    }
}

/// What Low and High leave out on Linux, where reading every sensor costs too much to do each second.
const LOW_HIGH: &str = "Low and High are the lowest and highest Cinder has read. While this page is closed it reads the sensors far less often, so a short peak can be missed.";

const UNKNOWN: &str = "Unidentified inputs: may not be connected to anything";

/// `searching`: what was searched for may be among the folded inputs, so they are open.
fn chip_card(ui: &mut Ui, chip: &str, rows: &[&Sensor], names: &Settings, renaming: &mut Option<(String, String)>, searching: bool, f: bool) {
    card(ui, |ui| {
        let n = rows.len();
        card_title(ui, chip_icon(chip), chip, &format!("{n} sensor{}", if n == 1 { "" } else { "s" }));
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        if rows.iter().all(|s| s.board.is_none()) {
            heading(ui, "Sensor");
            rows.iter().for_each(|s| sensor_row(ui, s, names, renaming, f));
            return;
        }
        // (the chip measures its voltages, unlike the one the processor asks for or memory is set to)
        let parts = [("Temperatures", "°C"), ("Voltages · measured", "V"), ("Fans and pumps", "RPM")];
        let known_rows = || rows.iter().filter(|s| known(s));
        for (title, unit) in parts {
            if known_rows().any(|s| s.unit == unit) {
                heading(ui, title);
                known_rows().filter(|s| s.unit == unit).for_each(|s| sensor_row(ui, s, names, renaming, f));
                ui.add_space(8.0);
            }
        }
        let rest: Vec<&&Sensor> = known_rows().filter(|s| parts.iter().all(|p| p.1 != s.unit)).collect();
        if !rest.is_empty() {
            heading(ui, "Other");
            rest.iter().for_each(|s| sensor_row(ui, s, names, renaming, f));
            ui.add_space(8.0);
        }
        if rows.iter().any(|s| !known(s)) {
            let id = Id::unique(("unidentified", chip));
            let mut open = searching || ui.data(|d| d.get_temp(id)).unwrap_or(false);
            fold(ui, &mut open, UNKNOWN, |ui| {
                heading(ui, "Input");
                rows.iter().filter(|s| !known(s)).for_each(|s| sensor_row(ui, s, names, renaming, f));
            });
            if !searching {
                ui.data_mut(|d| d.insert_temp(id, open));
            }
        }
    });
}

/// Where the Now, Low and High columns end.
fn columns(r: Rect) -> [f32; 3] {
    [r.right() - 168.0, r.right() - 84.0, r.right()]
}

fn heading(ui: &mut Ui, title: &str) {
    let (hr, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, title));
    // (on Windows they're taken from every reading)
    if cfg!(target_os = "linux") {
        resp.on_hover_text(LOW_HIGH);
    }
    let p = ui.painter();
    p.text(pos2(hr.left(), hr.center().y), Align2::LEFT_CENTER, title, medium(SMALL), pal().text3);
    for (x, h) in columns(hr).iter().zip(["Now", "Low", "High"]) {
        p.text(pos2(*x, hr.center().y), Align2::RIGHT_CENTER, h, medium(SMALL), pal().text3);
    }
}

fn sensor_row(ui: &mut Ui, s: &Sensor, names: &Settings, renaming: &mut Option<(String, String)>, f: bool) {
    let (rr, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let (colx, y, name) = (columns(rr), rr.center().y, s.name(names));
    // an input of the board's chip that never gave a possible value (`boards::reading`)
    let silent = s.board.is_some() && s.max.is_nan();
    let now = if silent { "No reading".into() } else { show_value(s, s.value, f) };
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {now}")));
    if resp.contains_pointer() {
        ui.painter().rect_filled(rr.expand2(vec2(6.0, 0.0)), 6, pal().hover);
    }
    let p = ui.painter();
    p.hline(rr.x_range(), rr.top().round() + 0.5, Stroke::new(1.0, pal().border));
    let fan = s.board.as_ref().and_then(|b| b.fan.as_ref());
    // a name that doesn't fit ends in "…" before the readings, and before the pencil where there is one
    let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), regular(BODY), if known(s) { pal().text } else { pal().text2 });
    job.wrap = egui::text::TextWrapping::truncate_at_width((colx[0] - 76.0 - rr.left() - if fan.is_some() { 30.0 } else { 0.0 }).max(0.0));
    let g = p.layout_job(job);
    let (end, elided) = (rr.left() + g.size().x, g.elided);
    p.galley(pos2(rr.left(), y - g.size().y / 2.0), g, pal().text);
    p.text(pos2(colx[0], y), Align2::RIGHT_CENTER, &now, if silent { regular(BODY) } else { medium(BODY) }, if silent { pal().text3 } else { pal().text });
    if !silent {
        for (x, v) in [(colx[1], s.min), (colx[2], s.max)] {
            p.text(pos2(x, y), Align2::RIGHT_CENTER, show_value(s, v, f), regular(BODY), pal().text2);
        }
    }
    if let Some(key) = fan {
        let at = Rect::from_center_size(pos2(end + 18.0, y), vec2(24.0, 24.0));
        let what = format!("Rename {name}");
        let r = ui.interact(at, resp.id.with("rename"), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, &what));
        let p = ui.painter();
        p.text(at.center(), Align2::CENTER_CENTER, icon::PENCIL_SIMPLE, regular(15.0), if r.hovered() { pal().text } else { pal().text2 });
        if focus_visible(&r) {
            p.rect_stroke(at, 6, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
        }
        if r.on_hover_text(what).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            *renaming = Some((key.clone(), name));
        }
        return;
    }
    let note = s.board.as_ref().map_or("", |b| b.note.as_str());
    match (elided, note.is_empty()) {
        (true, true) => resp.on_hover_text(name),
        (true, false) => resp.on_hover_text(format!("{name}\n{note}")),
        (false, false) => resp.on_hover_text(note),
        (false, true) => resp,
    };
}

/// A made-up board for tests and pictures: every kind of row the motherboard's card has. No value was read anywhere.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared) {
    use crate::hw::boards::Found;
    data.push(Default::default());
    let found = Found::new("ASUSTeK COMPUTER INC.", "TUF GAMING Z690-PLUS WIFI D4", ["nct6798", "asusec"], "7.0");
    let board = |chip: usize, kind: &str, n: u8, label: Option<&str>, x: f32| {
        let (c, unit) = (found.chips[chip], match kind { "temp" => "°C", "fan" => "RPM", _ => "V" });
        let mut s = Sensor { board: Some(found.tag(c, kind, n, label, chip == 0)), ..Sensor::new(&crate::sampler::board_heading(c.name), &label.map_or_else(|| format!("{kind} {n}"), Into::into), unit) };
        // (an unconnected input gives the same impossible value every time)
        for v in if crate::hw::boards::reading(unit, x).is_nan() { [x; 3] } else { [x * 0.98, x * 1.02, x] } {
            s.update(v);
        }
        s
    };
    data.sensors = vec![Sensor { value: 45.0, min: 40.0, max: 61.0, ..Sensor::new("Processor (example)", "Package", "°C") }];
    for (n, x) in [(1, 1111.0), (2, 2222.0), (7, 0.0)] {
        data.sensors.push(board(0, "fan", n, None, x));
    }
    for (n, x) in [(0, 1.0), (1, 5.0), (3, 3.3), (4, 12.0), (5, 0.4), (6, 0.0), (7, 3.3), (8, 3.1), (10, 1.35)] {
        data.sensors.push(board(0, "in", n, None, x));
    }
    for (n, label, x) in [(1, "SYSTIN", 33.0), (2, "CPUTIN", 34.0), (3, "AUXTIN1", 7.0), (4, "AUXTIN4", 127.0), (5, "PCH_CHIP_TEMP", 0.0)] {
        data.sensors.push(board(0, "temp", n, Some(label), x));
    }
    for (kind, label, x) in [("temp", "VRM", 44.0), ("temp", "Chipset", 50.0), ("fan", "CPU_Opt", 999.0)] {
        data.sensors.push(board(1, kind, 1, Some(label), x));
    }
    data.info.board_found = found;
    data.info.board = "ASUS TUF GAMING Z690-PLUS WIFI D4".into();
    // (all of them: another test may just have saved one where this app read its settings)
    app.settings.fan_names = [("2".to_string(), "Example pump".to_string())].into();
}

#[test]
fn the_boards_card_has_named_inputs_apart_from_unidentified_ones() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let page = |app: &mut App, ui: &mut Ui, data: &mut Shared| {
        demo(app, data);
        show(app, ui, data);
    };
    let drawn = crate::pages::tests::texts(&ctx, &mut app, page);
    let has = |d: &[String], what: &str| d.iter().any(|t| t == what);
    for what in ["Motherboard (Nuvoton NCT6798D)", "Motherboard (ASUS embedded controller)", "System · SYSTIN", "Voltages · measured", "+12V", "12.000 V", "Example pump", "Fan 1", "VRM", "CPU_Opt", UNKNOWN] {
        assert!(has(&drawn, what), "{what}: {drawn:?}");
    }
    // the fold is closed: what nothing identifies isn't among the board's temperatures and voltages
    assert!(!drawn.iter().any(|t| t.contains("AUXTIN") || t.contains("Voltage 5")), "{drawn:?}");
    // a named input that only gave an impossible value says so and shows no number
    let at = drawn.iter().position(|t| t == "Chipset · PCH_CHIP_TEMP").unwrap();
    assert_eq!(drawn[at + 1], "No reading");
    // a search goes by the shown name and the chip's own, and opens the fold for what is in it
    for (q, finds, not) in [("pump", "Example pump", "Fan 1"), ("auxtin1", "AUXTIN1", "System · SYSTIN"), ("fan 2", "Example pump", "Fan 1")] {
        app.query = q.into();
        // (the demo's fan rows are labeled "fan 2", as a system's are "Fan 2")
        let drawn = crate::pages::tests::texts(&ctx, &mut app, page);
        assert!(has(&drawn, finds) && !has(&drawn, not), "{q}: {drawn:?}");
    }
    app.settings.fan_names.clear();
}

#[test]
fn a_fan_is_renamed_from_its_row_with_the_keyboard_and_by_any_chips_key() {
    use egui_kittest::kittest::Queryable;
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1000.0, 1500.0)).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    h.state_mut().setup_needed = false;
    h.state_mut().page = crate::app::Page::Sensors;
    let shared = h.state().shared.clone();
    demo(h.state_mut(), &mut shared.lock().unwrap());
    for (row, key, title) in [("Rename Example pump", "2", "Rename fan header 2"), ("Rename CPU_Opt", "asusec/1", "Rename fan header 1")] {
        h.run_steps(3);
        h.get_by_label(row).focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().tuning.renaming.as_ref().map(|r| r.0.as_str()), Some(key));
        h.get_by_label(title);
        h.state_mut().tuning.renaming = Some((key.into(), "Made-up name".into()));
        h.run_steps(2);
        h.get_by_label("Save").click();
        h.run_steps(3);
        assert_eq!((h.state().settings.fan_named(key).as_deref(), h.state().tuning.renaming.is_none()), (Some("Made-up name"), true));
        h.get_by_label("Rename Made-up name");
        h.state_mut().settings.fan_names.remove(key);
    }
    // the tests share a home: leave no names behind in it
    h.state_mut().settings.fan_names.clear();
    h.state_mut().sync_settings();
}

#[test]
fn every_row_stays_inside_its_card_at_every_width() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    for width in [624.0, 899.0, 900.0, 2264.0] {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 4000.0))), ..Default::default() };
        let mut data = Shared::default();
        demo(&mut app, &mut data);
        app.settings.fan_names.insert("1".into(), "A made-up name of forty characters, about".into());
        app.query = "motherboard".into(); // opens the folds
        ctx.run_ui(input(), |ui| show(&mut app, ui, &data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| show(&mut app, ui, &data));
        out.textures_delta.clear();
        let (mut texts, mut cards) = (Vec::new(), Vec::new());
        for s in &out.shapes {
            match &s.shape {
                egui::Shape::Text(t) => texts.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                egui::Shape::Rect(r) if r.rect.height() > 60.0 => cards.push(r.rect),
                _ => {}
            }
        }
        assert!(texts.len() > 60);
        for (text, r) in &texts {
            assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{width}: {text:?} at {r:?} is outside every card");
        }
        // a name ends before its reading
        for name in texts.iter().filter(|t| t.0.starts_with("A made-up")) {
            let reading = texts.iter().filter(|t| t.0.ends_with("RPM") && (t.1.center().y - name.1.center().y).abs() < 4.0 && t.1.left() > name.1.left()).map(|t| t.1.left()).fold(f32::MAX, f32::min);
            assert!(name.1.right() + 30.0 < reading, "{width}: {name:?} runs into {reading}");
        }
    }
    app.settings.fan_names.clear();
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
    assert!(drawn.contains(&"Processor temperature, motherboard temperatures, voltages and fan speeds: Needs the service: see Settings → Hardware sensors.".to_string()), "{drawn:?}");
    // each for its own reason
    let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
        data.push(Default::default());
        data.info.gaps = vec![(Reading::BoardTemps, Gap::Unsupported("Reading the motherboard's sensor chip is switched off.".into()))];
        show(app, ui, data);
    });
    assert_eq!(drawn, ["This PC doesn't report any sensors.", "Motherboard temperatures, voltages and fan speeds: Reading the motherboard's sensor chip is switched off."]);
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
