//! System: hardware and software details, copyable as plain text.

use super::cols;
use crate::app::App;
use crate::display::Monitor;
use crate::sampler::{Dimm, Shared};
use crate::theme::*;
use crate::widgets::*;
use egui::Ui;
use egui_phosphor::regular as icon;
use std::fs;
use std::path::Path;

fn rd(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// "PCIe 4.0 ×16 · running at 1.0 ×16 now" from the link the GPU negotiated with the CPU.
fn pcie(data: &Shared) -> String {
    let Some(l) = &data.info.gpu_link else { return "—".into() };
    let f = |n: &str| rd(l.join(n));
    let link = crate::sampler::pcie_link((&f("current_link_speed"), &f("current_link_width")), (&f("max_link_speed"), &f("max_link_width")));
    if link.is_empty() { "—".into() } else { link }
}

/// "3200 MT/s", or "2133 MT/s now · rated 3200 MT/s" when a module runs below its rated speed.
fn dimm_speed(now: u32, rated: u32) -> String {
    match (now, rated) {
        (0, 0) => String::new(),
        (0, r) => format!("{r} MT/s"),
        // at or above the firmware's figure (XMP/EXPO): nothing is held back
        (n, r) if n >= r => format!("{n} MT/s"),
        (n, r) => format!("{n} MT/s now · rated {r} MT/s"),
    }
}

/// What the Memory card lists for one installed module.
fn dimm_rows(d: &Dimm) -> Vec<(&'static str, String)> {
    let rank = match d.rank {
        0 => String::new(),
        1 => "single rank".into(),
        2 => "dual rank".into(),
        4 => "quad rank".into(),
        n => format!("{n} ranks"),
    };
    let size = format!("{} GB", num(d.size_gb, 0));
    let join = |parts: &[&str]| parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ");
    let name = join(&[&d.name, &d.locator]);
    vec![
        ("Module", if name.is_empty() { "Memory module".into() } else { name }),
        ("Size", join(&[&size, &d.kind, &d.form, &rank])),
        ("Speed", dimm_speed(d.mts, d.rated_mts)),
        ("Voltage", if d.volts > 0.0 { format!("{} V", d.volts) } else { String::new() }),
    ]
}

fn uptime() -> String {
    let s = crate::sys::uptime_s();
    let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if d > 0 { format!("{d} d {h} h {m} min") } else { format!("{h} h {m} min") }
}

/// "Not read on Windows", one sensor's temperature, or the hottest of several (they can't be matched to slots).
fn dimm_temp(temps: &[f32], f: bool) -> String {
    match temps {
        [] if cfg!(windows) => "Not read on Windows".into(),
        [] => "Not reported by these modules".into(),
        [t] => temp(*t, f),
        _ => format!("{} hottest of {} sensors", temp(temps.iter().copied().fold(f32::NAN, f32::max), f), temps.len()),
    }
}

/// The page's cards: title, icon and lines. `f` = temperatures in °F.
fn sections(data: &Shared, displays: &[Monitor], f: bool) -> Vec<(&'static str, &'static str, Vec<(&'static str, String)>)> {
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
            ("VRAM", if i.vram_vendor.is_empty() { format!("{} GB", num(i.vram_total_gb, 0)) } else { format!("{} GB · {}", num(i.vram_total_gb, 0), i.vram_vendor) }),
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
        ("Motherboard", icon::CIRCUITRY, {
            let mut v = vec![("Motherboard", i.board.clone()), ("BIOS", i.bios.clone()), ("Network adapters", i.nics.join(", "))];
            v.retain(|r| !r.1.is_empty() && !r.1.starts_with('—')); // not reported on this PC
            v
        }),
        ("Memory", icon::MEMORY, {
            let total = data.now.ram_total_gb;
            let mut v = vec![("Installed", format!("{} GB · {} usable", num(super::overview::installed_gb(total), 0), gb(total)))];
            if i.dimm_slots > 0 && !i.dimms.is_empty() {
                v.push(("Slots", format!("{} of {} used", i.dimms.len(), i.dimm_slots)));
            }
            v.extend(i.dimms.iter().flat_map(dimm_rows));
            if !i.dimms.is_empty() || !data.now.dimm_temps.is_empty() {
                v.push(("Temperature", dimm_temp(&data.now.dimm_temps, f)));
            }
            v.push(("Swap", gb(data.now.swap_total_gb)));
            v.retain(|r| !r.1.is_empty() && !r.1.starts_with('—'));
            v
        }),
        ("Storage", icon::HARD_DRIVES, {
            let mut v = Vec::new();
            for (n, d) in i.disks.iter().enumerate() {
                let size = format!("{} GB", num(d.size_gb, 0));
                v.push(("Drive", [if d.model.is_empty() { &d.name } else { &d.model }, size.as_str(), d.kind].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")));
                v.push(("Link", data.now.disk_links.get(n).cloned().unwrap_or_default()));
            }
            v.retain(|r| !r.1.is_empty());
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

pub fn summary(data: &Shared, displays: &[Monitor], f: bool) -> String {
    let mut out = String::new();
    for (title, _, rows) in sections(data, displays, f) {
        out.push_str(&format!("{title}\n"));
        for (k, v) in rows {
            out.push_str(&format!("  {k}: {v}\n"));
        }
    }
    out
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    // false: this page shows names and modes only, and never has the graphics driver asked about variable refresh
    app.displays.refresh(ui.ctx(), app.safe.is_some(), false);
    let displays = app.displays.list.lock().unwrap().clone();
    let secs = sections(data, &displays, app.settings.fahrenheit);
    for pair in secs.chunks(2) {
        let h = pair.iter().map(|s| s.2.len()).max().unwrap_or(1) as f32 * 34.0 + 2.0 * PAD + 40.0;
        let rects = cols(ui, h, pair.len(), 420.0);
        for ((title, ic, rows), rect) in pair.iter().zip(rects) {
            card_at(ui, rect, |ui| {
                card_title(ui, ic, title, "");
                ui.add_space(8.0);
                super::kv_rows(ui, rows);
            });
        }
        ui.add_space(GAP);
    }
}

#[test]
fn memory_module_lines() {
    let d = Dimm { locator: "DIMM_A2".into(), name: "Team Group Inc TEAMGROUP-UD4-3600".into(), size_gb: 32.0, kind: "DDR4".into(), mts: 2133, rated_mts: 3200, volts: 1.2, form: "DIMM".into(), rank: 2 };
    let rows = dimm_rows(&d);
    assert_eq!(rows.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["Team Group Inc TEAMGROUP-UD4-3600 · DIMM_A2", "32 GB · DDR4 · DIMM · dual rank", "2133 MT/s now · rated 3200 MT/s", "1.2 V"]);
    // what the firmware leaves out stays out
    let bare = dimm_rows(&Dimm { size_gb: 8.0, ..Default::default() });
    assert_eq!(bare.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["Memory module", "8 GB", "", ""]);
    assert_eq!((dimm_temp(&[41.0], false), dimm_temp(&[41.0, 45.0, 39.0], false)), ("41 °C".into(), "45 °C hottest of 3 sensors".into()));
    assert!(!dimm_temp(&[], false).is_empty());
    assert_eq!((dimm_speed(3200, 3200), dimm_speed(3200, 0), dimm_speed(0, 4800)), ("3200 MT/s".into(), "3200 MT/s".into(), "4800 MT/s".into()));
    assert_eq!(dimm_speed(6000, 4800), "6000 MT/s", "XMP/EXPO: faster than the firmware's standard speed");
}
