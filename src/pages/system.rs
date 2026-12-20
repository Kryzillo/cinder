//! System: hardware and software details, copyable as plain text.

use super::cols;
use crate::app::App;
use crate::display::Monitor;
use crate::sampler::Shared;
use crate::theme::*;
use crate::widgets::*;
use egui::Ui;
use egui_phosphor::regular as icon;
use std::fs;
use std::path::Path;

fn rd(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn pcie_gen(speed: &str) -> &'static str {
    match speed.split_whitespace().next().unwrap_or("") {
        "2.5" => "1.0",
        "5.0" => "2.0",
        "8.0" => "3.0",
        "16.0" => "4.0",
        "32.0" => "5.0",
        "64.0" => "6.0",
        _ => "?",
    }
}

/// "PCIe 4.0 ×16 (now 1.0 ×16)" from the link the GPU negotiated with the CPU.
fn pcie(data: &Shared) -> String {
    let Some(l) = &data.info.gpu_link else { return "—".into() };
    let (cs, cw, ms, mw) = (rd(l.join("current_link_speed")), rd(l.join("current_link_width")), rd(l.join("max_link_speed")), rd(l.join("max_link_width")));
    if cs.is_empty() {
        return "—".into();
    }
    let max = format!("PCIe {} ×{mw}", pcie_gen(&ms));
    if cs == ms && cw == mw { max } else { format!("{max} · running at {} ×{cw} now", pcie_gen(&cs)) }
}

fn uptime() -> String {
    let s = crate::sys::uptime_s();
    let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if d > 0 { format!("{d} d {h} h {m} min") } else { format!("{h} h {m} min") }
}

fn sections(data: &Shared, displays: &[Monitor]) -> Vec<(&'static str, &'static str, Vec<(&'static str, String)>)> {
    let i = &data.info;
    let gb = |x: f32| format!("{} GB", num(x, 1));
    let de = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().replace("KDE", "KDE Plasma");
    let session = match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => "Wayland",
        Ok("x11") => "X11",
        _ => "",
    };
    let desktop = match (de.is_empty(), session.is_empty()) {
        (true, _) => None,
        (false, true) => Some(de),
        (false, false) => Some(format!("{de} · {session}")),
    };
    let cap = data.tune.as_ref().and_then(|t| t.power_range.zip(t.power_default)).map_or("—".into(), |((lo, hi), d)| format!("{d} W stock · {lo}–{hi} W allowed"));
    let mut out = vec![
        ("Processor", icon::CPU, vec![
            ("Model", i.cpu_name.clone()),
            ("Cores", i.cpu_cores.clone()),
            ("Max boost", format!("{} GHz", num(i.cpu_max_mhz / 1000.0, 1))),
            ("Thermal throttle events", if cfg!(windows) { "—".into() } else { data.now.cpu_throttle.to_string() }), // Windows doesn't count them
        ]
        .into_iter()
        .filter(|r| !r.1.starts_with('—')) // not reported on this PC
        .collect()),
        ("Graphics", icon::GRAPHICS_CARD, vec![
            ("Model", if i.gpu_vendor.is_empty() { i.gpu_name.clone() } else { format!("{} · {}", i.gpu_name, i.gpu_vendor) }),
            ("VRAM", if i.vram_vendor.is_empty() { format!("{} GB", num(i.vram_total_gb, 0)) } else { format!("{} GB · {}", num(i.vram_total_gb, 0), capitalize(&i.vram_vendor)) }),
            ("Link", pcie(data)),
            ("Driver", i.gpu_driver.clone()),
            ("VBIOS", i.vbios.clone()),
            ("Board power", cap),
            ("PCI IDs", i.gpu_ids.clone()),
        ]
        .into_iter()
        .chain(i.gpus.iter().filter(|g| g.0 != i.gpu_key).map(|g| ("Also installed", g.1.clone())))
        .filter(|r| !r.1.is_empty() && !r.1.starts_with('—'))
        .collect()),
        ("Motherboard, memory & storage", icon::HARD_DRIVES, {
            let total = data.now.ram_total_gb;
            let mut v = vec![("Motherboard", i.board.clone()), ("BIOS", i.bios.clone()), ("System memory", format!("{} GB · {} usable", num(super::overview::installed_gb(total), 0), gb(total))), ("Swap", gb(data.now.swap_total_gb))];
            for d in &i.disks {
                v.push(("Drive", format!("{} · {} GB", if d.model.is_empty() { &d.name } else { &d.model }, num(d.size_gb, 0))));
            }
            if !i.nics.is_empty() {
                v.push(("Network adapters", i.nics.join(", ")));
            }
            v.retain(|r| !r.1.is_empty() && !r.1.starts_with('—')); // not reported on this PC
            v
        }),
        ("Software", icon::DESKTOP_TOWER, {
            let mut v = vec![("Operating system", i.os.clone()), (if cfg!(windows) { "Version" } else { "Kernel" }, i.kernel.clone())];
            if let Some(d) = desktop {
                v.push(("Desktop", d));
            }
            v.push(("Uptime", uptime()));
            for m in &i.missing {
                v.push(("Not available", m.clone()));
            }
            v
        }),
    ];
    if !displays.is_empty() {
        out.push(("Displays", icon::MONITOR, displays.iter().map(|m| ("Monitor", m.line())).collect()));
    }
    out
}

pub fn summary(data: &Shared, displays: &[Monitor]) -> String {
    let mut out = String::new();
    for (title, _, rows) in sections(data, displays) {
        out.push_str(&format!("{title}\n"));
        for (k, v) in rows {
            out.push_str(&format!("  {k}: {v}\n"));
        }
    }
    out
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    app.displays.refresh(ui.ctx());
    let displays = app.displays.list.lock().unwrap().clone();
    let secs = sections(data, &displays);
    app.format.refresh(&data.info.disks);
    for pair in secs.chunks(2) {
        let h = pair.iter().map(|s| s.2.len()).max().unwrap_or(1) as f32 * 34.0 + 2.0 * PAD + 40.0;
        let rects = cols(ui, h, pair.len(), 420.0);
        for ((title, ic, rows), rect) in pair.iter().zip(rects) {
            card_at(ui, rect, |ui| {
                card_title(ui, ic, title, "");
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                // the Drive rows follow data.info.disks
                let mut disks = data.info.disks.iter();
                for (n, (k, v)) in rows.iter().enumerate() {
                    let disk = if *k == "Drive" { disks.next() } else { None };
                    match disk {
                        Some(d) => crate::format::drive_row(app, ui, d, k, v, n + 1 == rows.len()),
                        None => kv(ui, k, v, n + 1 == rows.len()),
                    }
                }
            });
        }
        ui.add_space(GAP);
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}
