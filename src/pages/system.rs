//! System: hardware and software details, copyable as plain text.

use super::cols;
use crate::app::App;
use crate::display::Monitor;
use crate::net::Adapter;
use crate::sampler::{Dimm, Shared};
use crate::theme::*;
use crate::widgets::*;
use egui::Ui;
use egui_phosphor::regular as icon;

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
        ("Configured voltage", if d.volts > 0.0 { format!("{} V", d.volts) } else { String::new() }),
    ]
}

fn uptime() -> String {
    let s = crate::sys::uptime_s();
    let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if d > 0 { format!("{d} d {h} h {m} min") } else { format!("{h} h {m} min") }
}

/// The power limits the card takes: watts, or on Windows (`percent`) AMD's percentages of its stock limit.
fn board_power((lo, hi): (i64, i64), stock: i64, percent: bool) -> String {
    if percent { format!("{lo:+}% to {hi:+}%, relative to the stock limit") } else { format!("{stock} W stock · {lo}–{hi} W allowed") }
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

/// Linux: the desktop and the session it runs in, "KDE Plasma · Wayland". None where the system doesn't say, as on Windows.
pub fn desktop() -> Option<String> {
    let env = |key: &str| std::env::var(key).unwrap_or_default();
    desktop_text(&env("XDG_CURRENT_DESKTOP"), &env("XDG_SESSION_TYPE"))
}

fn desktop_text(de: &str, session: &str) -> Option<String> {
    let de = de.replace("KDE", "KDE Plasma");
    let session = match session {
        "wayland" => "Wayland",
        "x11" => "X11",
        _ => "",
    };
    match (de.is_empty(), session.is_empty()) {
        (true, _) => None,
        (false, true) => Some(de),
        (false, false) => Some(format!("{de} · {session}")),
    }
}

#[test]
fn the_desktop_is_named_with_its_session() {
    assert_eq!(desktop_text("KDE", "wayland").as_deref(), Some("KDE Plasma · Wayland"));
    assert_eq!(desktop_text("ubuntu:GNOME", "x11").as_deref(), Some("ubuntu:GNOME · X11"));
    assert_eq!((desktop_text("KDE", "tty").as_deref(), desktop_text("", "wayland")), (Some("KDE Plasma"), None));
}

/// The page's cards: title, icon and lines. `f` = temperatures in °F.
fn sections(data: &Shared, displays: &[Monitor], adapters: &[Adapter], f: bool) -> Vec<(&'static str, &'static str, Vec<(&'static str, String)>)> {
    let i = &data.info;
    let gb = |x: f32| format!("{} GB", num(x, 1));
    // boost off, and no higher clock known than what the processor may run at now: that isn't its boost
    let top = data.cpu_top_mhz();
    let unboosted = data.cpu.as_ref().is_some_and(|c| c.turbo == Some(false) && c.groups.iter().any(|g| g.range.1 as f32 >= top));
    // (on a PC with two cards the one that's tuned can be another than the one named here)
    let cap = data.tune.as_ref().filter(|_| !super::tuning::another_card_shown(data)).and_then(|t| t.power_range.zip(t.power_default)).map_or("—".into(), |(range, stock)| board_power(range, stock, cfg!(windows)));
    let mut out = vec![
        ("Processor", icon::CPU, vec![
            ("Model", i.cpu_name.clone()),
            ("Cores", i.cpu_cores.clone()),
            (if unboosted { "Max clock (boost off)" } else { "Max boost" }, format!("{} GHz", num(top / 1000.0, 1))),
            ("Thermal throttle events", data.now.cpu_throttle.map_or("—".into(), |n| n.to_string())),
        ]
        .into_iter()
        .filter(|r| !r.1.starts_with('—')) // not reported on this PC
        .collect()),
        ("Graphics", icon::GRAPHICS_CARD, vec![
            ("Model", if i.gpu_vendor.is_empty() { i.gpu_name.clone() } else { format!("{} · {}", i.gpu_name, i.gpu_vendor) }),
            ("VRAM", {
                let size = super::overview::vram_gb(i.vram_total_gb);
                if i.vram_vendor.is_empty() { size } else { format!("{size} · {}", i.vram_vendor) }
            }),
            ("Link", data.now.gpu_link.clone()),
            ("Driver", i.gpu_driver.clone()),
            ("VBIOS", i.vbios.clone()),
            ("Power limit", cap),
            ("PCI IDs", i.gpu_ids.clone()),
        ]
        .into_iter()
        .chain(i.gpus.iter().filter(|g| g.0 != i.gpu_key).map(|g| ("Also installed", g.1.clone())))
        .filter(|r| !r.1.is_empty() && !r.1.starts_with('—'))
        .collect()),
        ("Motherboard", icon::CIRCUITRY, {
            let mut v = vec![("Motherboard", i.board.clone()), ("BIOS", i.bios.clone()), ("Network adapters", adapters.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "))];
            v.retain(|r| !r.1.is_empty() && !r.1.starts_with('—')); // not reported on this PC
            v.extend(i.board_found.lines());
            // how many, not the readings: away from the Sensors page they are read too seldom to show as current
            let count = |unit: &str, one: &str| {
                let n = data.sensors.iter().filter(|s| s.unit == unit && s.value.is_finite() && s.board.as_ref().is_some_and(|b| b.known) && (unit != "RPM" || s.max > 0.0)).count();
                (n > 0).then(|| format!("{n} {one}{}", if n == 1 { "" } else { "s" }))
            };
            let counts: Vec<String> = [count("°C", "temperature"), count("V", "voltage"), count("RPM", "fan")].into_iter().flatten().collect();
            if !counts.is_empty() {
                v.push(("On the Sensors page", counts.join(", ")));
            }
            v
        }),
        ("Memory", icon::MEMORY, {
            let total = data.now.ram_total_gb;
            // the modules' own sizes: what's set aside for integrated graphics isn't in the total
            let fitted: f32 = i.dimms.iter().map(|d| d.size_gb).sum();
            let installed = if fitted >= total { fitted } else { super::overview::installed_gb(total) };
            let mut v = vec![("Installed", format!("{} GB · {} usable", num(installed, 0), gb(total)))];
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
            if let Some(d) = desktop() {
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

pub fn summary(data: &Shared, displays: &[Monitor], adapters: &[Adapter], f: bool) -> String {
    let mut out = String::new();
    for (title, _, rows) in sections(data, displays, adapters, f) {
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
    app.net.refresh();
    let adapters = app.net.adapters.lock().unwrap().clone();
    let secs = sections(data, &displays, &adapters, app.settings.fahrenheit);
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
fn the_top_clock_is_the_processors_own_whatever_boost_is_set_to() {
    use crate::tune::{CpuGroup, CpuState};
    let mut data = Shared::default();
    data.info.cpu_max_mhz = 3600.0; // boost was off when Cinder started
    let row = |data: &Shared| sections(data, &[], &[], false)[0].2.iter().find(|r| r.0.starts_with("Max")).map(|r| (r.0, r.1.clone()));
    let cpu = |turbo| Some(CpuState { turbo: Some(turbo), groups: vec![CpuGroup { cpus: vec![0], range: (800, 3600), base: None, max: None }], ..Default::default() });
    data.cpu = cpu(false);
    assert_eq!(row(&data), Some(("Max clock (boost off)", "3.6 GHz".into())), "nothing noted what boost reaches");
    data.helper = Some(serde_json::json!({"cpu_stock": {"tops": [4900, 3800]}}));
    assert_eq!(row(&data), Some(("Max boost", "4.9 GHz".into())));
    // boost turned off after the start: what was read then is still the boost clock
    (data.helper, data.info.cpu_max_mhz) = (None, 4900.0);
    assert_eq!(row(&data), Some(("Max boost", "4.9 GHz".into())));
    (data.cpu, data.info.cpu_max_mhz) = (cpu(true), 3600.0);
    assert_eq!(row(&data), Some(("Max boost", "3.6 GHz".into())), "a processor without boost clocks");
    data.info.cpu_max_mhz = f32::NAN; // Windows
    assert_eq!(row(&data), None);
}

#[test]
fn throttle_events_that_nothing_counts_have_no_row() {
    let mut data = Shared::default();
    let row = |data: &Shared| sections(data, &[], &[], false)[0].2.iter().find(|r| r.0 == "Thermal throttle events").map(|r| r.1.clone());
    assert_eq!(row(&data), None);
    data.now.cpu_throttle = Some(0); // counted, and there were none
    assert_eq!(row(&data).as_deref(), Some("0"));
}

#[test]
fn the_network_adapters_are_those_there_now() {
    let row = |names: &[&str]| {
        let adapters: Vec<Adapter> = names.iter().map(|n| Adapter { name: (*n).into(), ..Default::default() }).collect();
        sections(&Shared::default(), &[], &adapters, false)[2].2.iter().find(|r| r.0 == "Network adapters").map(|r| r.1.clone())
    };
    assert_eq!((row(&["enp5s0"]), row(&["enp5s0", "wlan0"]), row(&[])), (Some("enp5s0".into()), Some("enp5s0, wlan0".into()), None));
}

#[test]
fn the_motherboard_card_names_its_sensor_chip_and_how_sure_the_names_are() {
    let mut data = Shared::default();
    let rows = |data: &Shared| sections(data, &[], &[], false)[2].2.clone();
    assert!(rows(&data).is_empty(), "no chip, no lines about one");
    data.info.board_found = crate::hw::boards::Found::new("ASRock", "Example board", ["it8689"], "7.0");
    // (made-up rows: one named, one not, one without a reading)
    data.sensors = [("Temperature 5", "°C", 40.0), ("Voltage 7", "V", 3.3), ("Voltage 8", "V", f32::NAN), ("Fan 1", "RPM", 900.0), ("Fan 2", "RPM", 0.0)]
        .map(|(label, unit, x)| crate::sampler::Sensor { value: x, max: x, board: data.info.board_found.row(label, unit), ..crate::sampler::Sensor::new("Motherboard", label, unit) }).to_vec();
    let rows = rows(&data);
    let row = |k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.as_str());
    assert!(row("Sensor chip").unwrap().starts_with("ITE IT8689E"));
    assert_eq!((row("Cinder reads its"), row("Tested with")), (Some("fans, temperatures, voltages"), Some("Simulated readings only")));
    assert_eq!((row("Sensor names"), row("On the Sensors page")), (Some("The chip's own: board not in Cinder's list"), Some("1 voltage, 1 fan")));
}

#[test]
fn a_percentage_isnt_called_watts() {
    assert_eq!(board_power((-10, 15), 0, true), "-10% to +15%, relative to the stock limit");
    assert_eq!(board_power((280, 340), 304, false), "304 W stock · 280–340 W allowed");
}

#[test]
fn the_power_limit_is_the_named_cards() {
    let mut data = Shared::default();
    data.tune = Some(crate::tune::State { power_range: Some((100, 300)), power_default: Some(250), ..Default::default() });
    let row = |data: &Shared| sections(data, &[], &[], false)[1].2.iter().find(|r| r.0 == "Power limit").map(|r| r.1.clone());
    (data.info.gpu_key, data.tune_key) = ("0000:0a:00.0".into(), "0000:0a:00.0".into());
    assert_eq!(row(&data), Some(board_power((100, 300), 250, cfg!(windows))));
    data.info.gpu_key = "0000:03:00.0".into();
    assert_eq!(row(&data), None, "another card's");
}

#[test]
fn installed_memory_is_what_the_modules_add_up_to() {
    let mut data = Shared::default();
    let row = |data: &Shared| sections(data, &[], &[], false)[3].2[0].clone();
    // 16 GB, 4 of them set aside for the processor's graphics
    data.now.ram_total_gb = 11.6;
    data.info.dimms = vec![Dimm { size_gb: 8.0, ..Default::default() }; 2];
    assert_eq!(row(&data), ("Installed", "16 GB · 11.6 GB usable".into()));
    // firmware that lists one module of two, or none: the usual size above what's usable
    for modules in [1, 0] {
        data.info.dimms.truncate(modules);
        assert_eq!(row(&data).1, "12 GB · 11.6 GB usable");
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
