//! The batteries as Linux reports them: /sys/class/power_supply, which any account may read. Never through UPower or
//! busctl, whose answers carry the serial number.

use super::{num, rd, sys};
use crate::battery::{Reading, Status, calculated, clean, reported, within};
use crate::health::Gap;
use std::path::{Path, PathBuf};

/// Everything that powers the PC or a device of it, by name.
fn supplies() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(sys("/sys/class/power_supply")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    // a wireless mouse's or a controller's isn't the PC's
    all.retain(|p| rd(p.join("scope")).as_deref() != Some("Device"));
    all.sort();
    all
}

/// The PC's own batteries' folders: some laptops have two. A UPS has a type of its own.
pub fn dirs() -> Vec<PathBuf> {
    supplies().into_iter().filter(|p| rd(p.join("type")).as_deref() == Some("Battery")).collect()
}

fn status(dir: &Path) -> Status {
    match rd(dir.join("status")).as_deref() {
        Some("Charging") => Status::Charging,
        Some("Discharging") => Status::Discharging,
        Some("Full") => Status::Full,
        Some("Not charging") => Status::Idle,
        _ => Status::Unknown,
    }
}

/// Whether the PC runs from its battery. A charger that is online settles it, even one too weak to keep the battery from
/// draining; else what the batteries do, as some laptops list only their USB-C ports and not the charger in use.
pub fn on_battery() -> Option<bool> {
    let (batteries, others): (Vec<_>, Vec<_>) = supplies().into_iter().filter_map(|p| Some((rd(p.join("type"))?, p))).filter(|(ty, _)| ty != "UPS").partition(|(ty, _)| ty == "Battery");
    if batteries.is_empty() {
        return None;
    }
    let online = |p: &Path| rd(p.join("online")).and_then(|s| s.parse::<u32>().ok());
    let doing: Vec<Status> = batteries.iter().map(|b| status(&b.1)).collect();
    if others.iter().any(|(_, p)| online(p).is_some_and(|n| n > 0)) {
        Some(false)
    } else if doing.contains(&Status::Discharging) {
        Some(true)
    } else if doing.contains(&Status::Charging) {
        Some(false)
    } else if others.iter().any(|(ty, p)| ty == "Mains" && online(p) == Some(0)) {
        Some(true)
    } else {
        doing.iter().any(|s| *s != Status::Unknown).then_some(false)
    }
}

/// Every battery that is in (`present` is 0 for an empty bay).
pub fn batteries() -> Vec<Reading> {
    let mut all: Vec<Reading> = dirs().iter().filter(|d| rd(d.join("present")).as_deref() != Some("0")).map(|d| read(d)).collect();
    crate::drivekey::dedup(all.iter_mut().map(|r| &mut r.key).filter(|k| !k.is_empty()));
    all
}

fn read(dir: &Path) -> Reading {
    let micro = |f: &str| num(dir.join(f)) / 1e6;
    let text = |f: &str| clean(&rd(dir.join(f)).unwrap_or_default());
    // a battery counts energy (µWh) or current (µAh)
    let (kind, unit) = if ["energy_full", "energy_full_design", "energy_now"].iter().any(|f| dir.join(f).exists()) { ("energy", "Wh") } else { ("charge", "Ah") };
    let mut r = Reading {
        name: clean(&dir.file_name().unwrap_or_default().to_string_lossy()),
        maker: text("manufacturer"),
        model: text("model_name"),
        unit,
        design: within(micro(&format!("{kind}_full_design")), 1000.0),
        full: within(micro(&format!("{kind}_full")), 1000.0),
        now: Some(micro(&format!("{kind}_now"))).filter(|v| (0.0..1000.0).contains(v)),
        pct: Some(num(dir.join("capacity"))).filter(|v| (0.0..=100.0).contains(v)).map(reported),
        volts: within(micro("voltage_now"), 100.0),
        status: status(dir),
        // tenths of a degree; 0 is a driver that has none
        temp_c: Some(num(dir.join("temp")) / 10.0).filter(|t| *t != 0.0 && (-40.0..=120.0).contains(t)),
        // many batteries give 0 for "not counted"
        cycles: rd(dir.join("cycle_count")).and_then(|s| s.parse().ok()).filter(|n| *n > 0 && *n < 100_000),
        at: crate::tune::unix_now(),
        ..Default::default()
    };
    // some drivers sign what flows, each its own way: `status` has the direction
    let (watts, amps) = (micro("power_now").abs(), micro("current_now").abs());
    let flows = |v: f32| (v < 1000.0).then_some(v);
    r.watts = flows(watts).map(reported).or(r.volts.and_then(|v| flows(amps * v)).map(calculated));
    let secs = |names: [&str; 2]| names.into_iter().find_map(|f| within(num(dir.join(f)), 72.0 * 3600.0)).map(reported);
    r.left_s = match r.status {
        Status::Discharging => secs(["time_to_empty_now", "time_to_empty_avg"]),
        Status::Charging => secs(["time_to_full_now", "time_to_full_avg"]),
        _ => None,
    };
    let rate = if unit == "Wh" { r.watts.map(|w| w.v) } else { flows(amps).or(r.volts.and_then(|v| flows(watts / v))) };
    r.work_out(rate.filter(|v| *v > 0.0));
    if r.design.or(r.full).or(r.now).or(r.volts).is_none() && r.pct.is_none() && r.status == Status::Unknown {
        r.gap = Gap::Failed("Linux lists this battery but gave no reading of it. Cinder tries again every minute.".into());
        return r;
    }
    // hashed here and dropped
    r.key = crate::drivekey::key(crate::drivekey::salt(), &format!("battery\0{}\0{}", r.maker, r.model), 0, &rd(dir.join("serial_number")).unwrap_or_default());
    r
}
