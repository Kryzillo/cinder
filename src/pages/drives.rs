//! Drives: one card per drive with its kind, temperature, speeds, partitions and Steam games, and Format… for the
//! drives that hold nothing the running system uses (and why not, for the others). The page's other tabs, Activity
//! and Benchmark, are storage.rs and bench.rs.

use super::overview::{disk_hot, why_icon};
use crate::app::App;
use crate::sampler::{Disk, Shared};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align, Align2, Color32, Layout, RichText, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;

/// A line: its label, value, the value's colour, hover text (also read out), and the red (i)'s text.
type Line = (String, String, Color32, Option<&'static str>, Option<String>);

const HDD_TEMP: &str = "Not read: asking a spinning hard drive for its temperature can keep it from spinning down.";
const NO_TEMP: &str = "No temperature: this drive doesn't report one, or it is a hard drive, which Cinder doesn't ask so that it can stay spun down.";
const LINK: &str = "How the drive connects: its PCIe generation and lanes. If it runs slower than it can, the slot it's in is usually the limit.";

/// The Drives page: the drives themselves, their activity over time (storage.rs) and the benchmark (bench.rs).
pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    tabs(ui, "drives-tab", &mut app.drives_tab, &[(icon::HARD_DRIVES, "Drives"), (icon::PULSE, "Activity"), (icon::GAUGE, "Benchmark")]);
    ui.add_space(GAP);
    match app.drives_tab {
        0 => drives(app, ui, data),
        1 => super::storage::show(app, ui, data),
        _ => super::bench::show(app, ui, data),
    }
}

/// The page's header buttons: those of the tab that's open (only the benchmark's has any).
pub fn header_actions(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    match app.drives_tab {
        0 | 1 => {}
        _ => super::bench::header_actions(app, ui, data),
    }
}

/// Why no drive can be formatted right now, when a drive benchmark or a stress test is running: one heavy job at a
/// time (both of them refuse to start while a drive is being formatted).
fn held(app: &App) -> Option<&'static str> {
    if app.bench.status().is_some() {
        Some("A drive benchmark is running")
    } else if app.stress.status().is_some() {
        Some("A stress test is running")
    } else {
        None
    }
}

fn drives(app: &mut App, ui: &mut Ui, data: &Shared) {
    // Info::disks is the drives as last found: the sampler looks every ten samples for one plugged in, pulled out or
    // swapped (`sys::drives_changed`, passed on by procio.rs), and the hardware is then found again
    let disks = &data.info.disks;
    app.format.refresh(disks);
    if disks.is_empty() {
        card(ui, |ui| card_title(ui, icon::HARD_DRIVES, "No drives found", ""));
        return;
    }
    let side = ui.available_width() >= 900.0;
    let held = held(app);
    let mut open = None;
    for (i, d) in disks.iter().enumerate() {
        let x = app.format.details(&d.name);
        let name = if d.model.is_empty() { &d.name } else { &d.model };
        card(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if held.is_none() && x.as_ref().is_some_and(|x| x.format.is_ok()) {
                    let b = ui.add_enabled_ui(!app.format_opening, |ui| button(ui, Some(icon::ERASER), "Format…", Kind::Secondary)).inner.accessible_name(format!("Format {name}…"));
                    let b = b.on_disabled_hover_text("Cinder is reading the drive you picked. If this doesn't end, that drive has stopped answering.");
                    if b.on_hover_text("Erase this drive and give it a new, empty filesystem").clicked() {
                        open = Some(d);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| card_title(ui, icon::HARD_DRIVE, name, &d.name));
            });
            ui.add_space(4.0);
            let groups = [("Drive", drive_lines(data, i, d, x.as_ref(), held, app.settings.fahrenheit)), (if cfg!(windows) { "Drive letters" } else { "Partitions" }, part_lines(x.as_ref()))];
            if side {
                let w = (ui.available_width() - 2.0 * GAP) / 2.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0 * GAP;
                    for (heading, lines) in &groups {
                        ui.vertical(|ui| {
                            ui.set_width(w);
                            group(ui, i, heading, lines);
                        });
                    }
                });
            } else {
                for (n, (heading, lines)) in groups.iter().enumerate() {
                    if n > 0 {
                        ui.add_space(GAP);
                    }
                    group(ui, i, heading, lines);
                }
            }
        });
        ui.add_space(GAP);
    }
    if let Some(d) = open {
        app.open_format(ui.ctx(), d);
    }
}

/// Size, kind, PCIe link, temperature, speeds now, Steam games and, when it can't be formatted, why. `held`: a
/// drive that could be formatted can't be right now, and why.
fn drive_lines(data: &Shared, i: usize, d: &Disk, x: Option<&crate::format::Details>, held: Option<&'static str>, f: bool) -> Vec<Line> {
    let line = |k: &str, v: String| (k.to_string(), v, pal().text, None, None);
    let mut out = vec![line("Size", format!("{} GB", num(d.size_gb, 0)))];
    if let Some(k) = x.map(|x| x.kind).filter(|k| !k.is_empty()) {
        out.push(line("Kind", k.into()));
    }
    if let Some(l) = data.now.disk_links.get(i).filter(|l| !l.is_empty()) {
        out.push(("Link".into(), l.clone(), pal().text, Some(LINK), None));
    }
    let t = data.now.disk_temps.get(i).copied().unwrap_or(f32::NAN);
    let why = disk_hot(d, t, f);
    let hover = if x.is_some_and(|x| x.kind == "Hard drive") { Some(HDD_TEMP) } else if t.is_nan() { Some(NO_TEMP) } else { None };
    out.push(("Temperature".into(), temp(t, f), if why.is_some() { pal().crit } else { pal().text }, hover, why));
    let [r, w] = data.now.disk_io.get(i).copied().unwrap_or([f32::NAN; 2]);
    out.extend([line("Read", rate(r)), line("Write", rate(w))]);
    if let Some(n) = x.map(|x| x.steam_games).filter(|n| *n > 0) {
        out.push(line("Steam library", format!("{n} game{}", if n == 1 { "" } else { "s" })));
    }
    match (x.map(|x| x.format), held) {
        (Some(Err(why)), _) => out.push(("Can't be formatted".into(), why.into(), pal().text2, None, None)),
        (Some(Ok(())), Some(why)) => out.push(("Can't be formatted now".into(), why.into(), pal().text2, None, None)),
        _ => {}
    }
    out
}

/// One line per partition (Windows: per drive letter), once the worker has looked.
fn part_lines(x: Option<&crate::format::Details>) -> Vec<Line> {
    let Some(x) = x else { return Vec::new() };
    if x.parts.is_empty() {
        let none = if cfg!(windows) { "No drive letter" } else { "No partitions" };
        return vec![(none.into(), String::new(), pal().text, None, None)];
    }
    x.parts.iter().map(|(k, v)| (k.clone(), v.clone(), pal().text, None, None)).collect()
}

fn group(ui: &mut Ui, drive: usize, heading: &str, lines: &[Line]) {
    ui.label(RichText::new(heading).font(medium(SMALL)).color(pal().text3));
    ui.spacing_mut().item_spacing.y = 0.0;
    for (n, (k, v, color, hover, why)) in lines.iter().enumerate() {
        let (resp, vr) = kv_colored(ui, k, v, *color, n + 1 == lines.len());
        if let Some(why) = why {
            why_icon(ui, pos2(vr.left() - 6.0, vr.center().y), Align2::RIGHT_CENTER, ("drive", drive), why);
        }
        if let Some(h) = hover {
            resp.widget_info(|| WidgetInfo::labeled(egui::Role::Label, true, format!("{k}: {v}. {h}")));
            resp.on_hover_text(*h);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_has_its_three_tabs() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        for tab in 0..3 {
            app.drives_tab = tab;
            let drawn = crate::pages::tests::texts(&ctx, &mut app, show);
            assert!(["Drives", "Activity", "Benchmark"].iter().all(|name| drawn.iter().any(|t| t == name)), "{drawn:?}");
            // the first tab is the drives themselves (none, in a test); what the other two say with no drive is theirs
            assert!(tab != 0 || drawn.iter().any(|t| t == "No drives found"), "{drawn:?}");
            crate::pages::tests::texts(&ctx, &mut app, header_actions);
            assert_eq!(app.drives_tab, tab, "drawing doesn't switch tabs");
        }
    }

    #[test]
    fn a_click_on_format_reads_the_drive_away_from_the_window() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        // (a name no real drive has: the read that the click starts finds nothing)
        data.info.disks = vec![Disk { name: "no-drive".into(), model: "Example SSD 1TB".into(), ..Default::default() }];
        app.format.set("no-drive", crate::format::Details { kind: "SATA SSD", parts: Vec::new(), steam_games: 0, format: Ok(()) });
        let mut frame = |app: &mut App, events: Vec<egui::Event>| {
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1024.0, 1000.0))), events, ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| show(app, ui, &mut data));
            // dropping an output with its font upload unapplied asserts in debug builds
            out.textures_delta.clear();
            out.shapes.iter().find_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == "Format…").then(|| t.visual_bounding_rect().center()) } else { None })
        };
        frame(&mut app, Vec::new());
        let at = frame(&mut app, Vec::new()).expect("the Format button");
        let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(at)], vec![button(true)], vec![button(false)]] {
            assert!(!app.format_opening);
            frame(&mut app, events);
        }
        // the dialog waits for the answer, and nothing else has to
        assert!(app.format_opening && app.confirm.is_none() && app.busy.is_none());
    }

    #[test]
    fn a_drive_cant_be_formatted_while_a_benchmark_runs() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        let disk = Disk { name: "sda".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, warn_c: None, kind: "SATA SSD", key: "example".into() };
        let details = |format| crate::format::Details { kind: "SATA SSD", parts: Vec::new(), steam_games: 0, format };
        let last = |app: &App, x: &crate::format::Details| drive_lines(&Shared::default(), 0, &disk, Some(x), held(app), false).pop().map(|l| (l.0, l.1)).unwrap();
        assert_eq!(held(&app), None);
        assert_eq!(last(&app, &details(Ok(()))).0, "Write", "nothing in the way: the Format button is there instead of a line");
        // a benchmark under way: said on the drive, in place of the button
        crate::pages::bench::demo(&mut app, &mut data, crate::bench::Demo::Running);
        assert_eq!(last(&app, &details(Ok(()))), ("Can't be formatted now".to_string(), "A drive benchmark is running".to_string()));
        // a drive that can't be formatted anyway keeps its own reason
        assert_eq!(last(&app, &details(Err("It holds the running system."))), ("Can't be formatted".to_string(), "It holds the running system.".to_string()));
        // and it's back once the run is over
        crate::pages::bench::demo(&mut app, &mut data, crate::bench::Demo::Finished);
        assert_eq!(held(&app), None);
    }
}
