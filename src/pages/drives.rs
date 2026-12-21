//! Drives: one card per drive with its kind, temperature, speeds, partitions and Steam games, and Format… for the
//! drives that hold nothing the running system uses (and why not, for the others).

use super::overview::{disk_hot, why_icon};
use crate::app::{App, Confirm};
use crate::sampler::{Disk, Shared};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align, Align2, Color32, Layout, RichText, Ui, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;

/// A line: its label, value, the value's colour, hover text (also read out), and the red (i)'s text.
type Line = (String, String, Color32, Option<&'static str>, Option<String>);

const HDD_TEMP: &str = "Not read: asking a spinning hard drive for its temperature can keep it from spinning down.";
const NO_TEMP: &str = "This drive doesn't report a temperature.";
const LINK: &str = "How the drive connects: its PCIe generation and lanes. If it runs slower than it can, the slot it's in is usually the limit.";

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    // shortcut: only the drives found at startup (Info::disks) are listed; set ctl.rediscover when /sys/block or Windows' drive count changes if testers plug sticks in later
    let disks = &data.info.disks;
    app.format.refresh(disks);
    if disks.is_empty() {
        card(ui, |ui| card_title(ui, icon::HARD_DRIVES, "No drives found", ""));
        return;
    }
    let side = ui.available_width() >= 900.0;
    let mut open = None;
    for (i, d) in disks.iter().enumerate() {
        let x = app.format.details(&d.name);
        let name = if d.model.is_empty() { &d.name } else { &d.model };
        card(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if x.as_ref().is_some_and(|x| x.format.is_ok()) {
                    let b = button(ui, Some(icon::ERASER), "Format…", Kind::Secondary).accessible_name(format!("Format {name}…"));
                    if b.on_hover_text("Erase this drive and give it a new, empty filesystem").clicked() {
                        open = Some(d);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| card_title(ui, icon::HARD_DRIVE, name, &d.name));
            });
            ui.add_space(4.0);
            let groups = [("Drive", drive_lines(data, i, d, x.as_ref(), app.settings.fahrenheit)), (if cfg!(windows) { "Drive letters" } else { "Partitions" }, part_lines(x.as_ref()))];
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
        match crate::format::read(d) {
            Ok(t) => app.confirm = Some(Confirm::Format(t)),
            Err(e) => app.toast(e, false),
        }
    }
}

/// Size, kind, PCIe link, temperature, speeds now, Steam games and, when it can't be formatted, why.
fn drive_lines(data: &Shared, i: usize, d: &Disk, x: Option<&crate::format::Details>, f: bool) -> Vec<Line> {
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
    if let Some(Err(why)) = x.map(|x| x.format) {
        out.push(("Can't be formatted".into(), why.into(), pal().text2, None, None));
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
