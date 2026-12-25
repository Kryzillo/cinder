//! Drive and memory health on Linux, for the health thread (src/health.rs). Drives: what the system's UDisks2
//! service already holds, asked over D-Bus with `busctl --json=short`: an NVMe drive's health log (UDisks2 2.10 or
//! newer), a SATA drive's SMART verdict and attributes. UDisks2 reads its drives itself about every 10 minutes and
//! never wakes a sleeping hard drive for it; Cinder only reads what it has, and never calls `SmartUpdate`, a
//! self-test or anything else that makes a drive do something. Without UDisks2 the kernel's own sensor (hwmon) still
//! gives the temperature, its limits and the too-hot alarm. Memory: the kernel's EDAC counters, and whether the
//! memory is error-correcting from udev's copy of the firmware tables. Nothing here needs root.

use super::rd;
use crate::health::{Attr, Errors, Gap, Memory, Reading, ecc_of, kelvin, span, spare};
use crate::sampler::Disk;
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const BUS: &str = "org.freedesktop.UDisks2";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
/// UDisks2's names for an NVMe drive's critical-warning bits, bit 0 first.
const FLAGS: [&str; 6] = ["spare", "temperature", "degraded", "readonly", "volatile_mem", "pmr_readonly"];

/// Why UDisks2 gave nothing. busctl's own words are never shown or logged: they name the drive's D-Bus path,
/// which carries its serial number.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fail {
    NoBusctl,
    OldBusctl,
    NoService,
    Denied,
    Timeout,
    /// No NVMe support in this UDisks2.
    Old,
    /// UDisks2 hasn't read the drive.
    NotYet,
    Simulated,
    Other,
}

impl Fail {
    /// What busctl's error output means.
    fn of(stderr: &str) -> Fail {
        let has = |words: &[&str]| words.iter().any(|w| stderr.contains(w));
        if has(&["not activatable", "ServiceUnknown", "not provided by any .service"]) {
            Fail::NoService
        } else if has(&["Access denied", "AccessDenied", "Permission denied", "Not authorized", "NotAuthorized"]) {
            Fail::Denied
        } else if has(&["No such interface", "Unknown method", "UnknownMethod", "UnknownInterface"]) {
            Fail::Old
        } else if has(&["SMART data not collected"]) {
            Fail::NotYet
        } else if has(&["unrecognized option", "invalid option"]) {
            Fail::OldBusctl
        } else if has(&["timed out", "Timeout", "NoReply"]) {
            Fail::Timeout
        } else {
            Fail::Other
        }
    }

    fn gap(self) -> Gap {
        match self {
            Fail::NoBusctl => Gap::Unsupported("Cinder reads drive health on Linux from the system's UDisks2 service with systemd's busctl tool, and busctl isn't on this system.".into()),
            Fail::OldBusctl => Gap::Unsupported("Cinder reads drive health on Linux with systemd's busctl tool, and the one on this system is too old to answer in the form Cinder reads.".into()),
            Fail::NoService => Gap::Unsupported("Cinder reads drive health on Linux from the system's UDisks2 service, which isn't installed here (the package is usually called udisks2).".into()),
            Fail::Denied => Gap::Restricted("This system only lets an administrator read drive health from its UDisks2 service. Cinder doesn't ask for those rights.".into()),
            Fail::Timeout => Gap::Failed("The system's UDisks2 service didn't answer in time. Press Refresh to try again.".into()),
            Fail::Old => Gap::Unsupported("The system's UDisks2 service is too old to read an NVMe drive's health (version 2.10 is the first that does).".into()),
            Fail::NotYet => Gap::Unsupported("The system's UDisks2 service hasn't read this drive's health yet. It reads about every 10 minutes and never wakes a sleeping hard drive to do it: press Refresh later.".into()),
            Fail::Simulated => Gap::Unsupported("This is a simulated PC, so the system's UDisks2 service isn't asked.".into()),
            Fail::Other => Gap::Failed("The system's UDisks2 service answered with something Cinder couldn't read. Press Refresh to try again.".into()),
        }
    }
}

/// Runs a command to its end and gives what it printed; one that takes longer than `limit` is killed.
fn run(mut cmd: Command, limit: Duration) -> Result<String, Fail> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| Fail::NoBusctl)?;
    let (Some(mut out), Some(mut err)) = (child.stdout.take(), child.stderr.take()) else { return Err(Fail::Other) };
    let (tx, rx) = std::sync::mpsc::channel();
    // read while it runs: the list of every object is bigger than a pipe holds
    std::thread::spawn(move || {
        let mut said = (String::new(), String::new());
        let _ = out.read_to_string(&mut said.0);
        let _ = err.read_to_string(&mut said.1);
        let _ = tx.send(said);
    });
    match rx.recv_timeout(limit) {
        Ok((out, err)) => {
            if child.wait().is_ok_and(|s| s.success()) { Ok(out) } else { Err(Fail::of(&err)) }
        }
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(Fail::Timeout)
        }
    }
}

fn busctl(args: &[&str]) -> Result<String, Fail> {
    let mut cmd = Command::new("busctl");
    cmd.args(["--system", "--json=short", "--timeout=5"]).args(args);
    run(cmd, Duration::from_secs(10))
}

/// Every drive's health in `disks` order. Always `Some`: what UDisks2 holds is read without touching the drive,
/// so there's no drive to leave alone (`_asked` matters on Windows only).
pub fn drives(disks: &[Disk], _asked: bool) -> Vec<Option<Reading>> {
    let simulated = std::env::var_os("CINDER_FAKE_ROOT").is_some();
    read(disks, super::root(), crate::tune::unix_now(), &|args| if simulated { Err(Fail::Simulated) } else { busctl(args) })
}

fn read(disks: &[Disk], root: &Path, now: u64, call: &dyn Fn(&[&str]) -> Result<String, Fail>) -> Vec<Option<Reading>> {
    let objects = call(&["call", BUS, "/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager", "GetManagedObjects"]).and_then(|out| serde_json::from_str::<Value>(&out).ok().map(|v| v["data"][0].clone()).filter(Value::is_object).ok_or(Fail::Other));
    let one = |d: &Disk| {
        let mut r = match &objects {
            Ok(objects) => drive(objects, &d.name, call),
            Err(fail) => Reading { gap: fail.gap(), ..Default::default() },
        };
        r.source = if r.at > 0 { "UDisks2" } else { "" };
        let had = r.at > 0;
        if sensor(root, &d.name, &mut r) && !had {
            (r.at, r.source) = (now, "Linux's own sensor");
            r.notes.push("Only what Linux's own sensor driver passes on is shown: the temperature, its limits and whether the drive says it's too hot.".into());
        }
        Some(r)
    };
    disks.iter().map(one).collect()
}

/// One drive's health out of UDisks2's objects: the block device named `name` leads to its drive object, whose
/// NVMe or ATA interface holds what UDisks2 last read.
fn drive(objects: &Value, name: &str, call: &dyn Fn(&[&str]) -> Result<String, Fail>) -> Reading {
    let lost = |gap: Gap| Reading { gap, ..Default::default() };
    let dev = format!("/dev/{name}\0"); // a byte string, with its end
    let path = objects.as_object().into_iter().flatten().find_map(|(_, ifaces)| {
        let block = &ifaces["org.freedesktop.UDisks2.Block"];
        let bytes: Vec<u8> = block["Device"]["data"].as_array()?.iter().filter_map(|b| b.as_u64().map(|b| b as u8)).collect();
        (bytes == dev.as_bytes()).then(|| block["Drive"]["data"].as_str())?
    });
    // the path stays in memory: it is made of the drive's model and serial number
    let Some(path) = path.filter(|p| p.starts_with("/org/freedesktop/UDisks2/drives/")) else { return lost(Gap::Unsupported("The system's UDisks2 service doesn't list this drive, so it has no health data for it.".into())) };
    let ifaces = &objects[path];
    let attrs = |iface: &str, options: &[&str]| call(&[&["call", BUS, path, iface, "SmartGetAttributes", "a{sv}"][..], options].concat());
    if let Some(props) = ifaces.get(NVME) {
        nvme(props, || attrs(NVME, &["0"]))
    } else if let Some(props) = ifaces.get(ATA) {
        // it only hands over what UDisks2 already holds; the option says so too
        ata(props, || attrs(ATA, &["1", "nowakeup", "b", "true"]))
    } else if name.starts_with("nvme") {
        lost(Fail::Old.gap())
    } else {
        lost(Gap::Unsupported("The system's UDisks2 service has no health data for this kind of drive (USB enclosures and card readers often pass none on).".into()))
    }
}

/// The `data` of a call's answer.
fn answer(out: Result<String, Fail>) -> Result<Value, Fail> {
    serde_json::from_str::<Value>(&out?).ok().map(|v| v["data"][0].clone()).filter(|v| !v.is_null()).ok_or(Fail::Other)
}

fn nvme(props: &Value, attrs: impl FnOnce() -> Result<String, Fail>) -> Reading {
    let int = |v: &Value, k: &str| v[k]["data"].as_u64();
    // 0 = UDisks2 never read it, and its other figures mean nothing
    let Some(at) = int(props, "SmartUpdated").filter(|at| *at > 0) else { return Reading { gap: Fail::NotYet.gap(), ..Default::default() } };
    let warn = props["SmartCriticalWarning"]["data"].as_array().map(|set| set.iter().filter_map(Value::as_str).fold(0u8, |w, flag| w | FLAGS.iter().position(|f| *f == flag).map_or(0, |bit| 1 << bit)));
    let mut r = Reading { at, nvme_warn: warn, temp_c: int(props, "SmartTemperature").and_then(|k| kelvin(k as f64)), power_on_h: int(props, "SmartPowerOnHours"), ..Default::default() };
    match answer(attrs()) {
        Ok(a) => {
            let n = |k: &str| int(&a, k);
            if let (Some(left), Some(min)) = (n("avail_spare"), n("spare_thresh")) {
                (r.spare, r.spare_min) = spare(left.min(255) as u8, min.min(255) as u8, warn.unwrap_or(0));
            }
            r.used = n("percent_used").map(|u| u.min(255) as u8);
            // UDisks2 gives these in bytes already
            (r.read_bytes, r.written_bytes) = (n("total_data_read"), n("total_data_written"));
            (r.power_cycles, r.unsafe_shutdowns, r.media_errors, r.error_log) = (n("power_cycles"), n("unsafe_shutdowns"), n("media_errors"), n("num_err_log_entries"));
            (r.warm_min, r.hot_min) = (n("warning_temp_time"), n("critical_temp_time"));
            (r.warn_c, r.crit_c) = (n("wctemp").and_then(|k| kelvin(k as f64)), n("cctemp").and_then(|k| kelvin(k as f64)));
            r.sensors = a["temp_sensors"]["data"].as_array().into_iter().flatten().filter_map(|k| kelvin(k.as_u64()? as f64)).collect();
        }
        Err(_) => r.notes.push("The drive's wear, spare storage and counters couldn't be read from UDisks2 this time, so only its warning flags, temperature and power-on time are shown.".into()),
    }
    r
}

fn ata(props: &Value, attrs: impl FnOnce() -> Result<String, Fail>) -> Reading {
    let lost = |why: &str| Reading { gap: Gap::Unsupported(why.into()), ..Default::default() };
    let flag = |k: &str| props[k]["data"].as_bool();
    if flag("SmartSupported") == Some(false) {
        return lost("This drive has no self-check (SMART), so it reports nothing about its health.");
    }
    if flag("SmartEnabled") == Some(false) {
        return lost("This drive's self-check (SMART) is switched off, so it reports nothing about its health. Cinder doesn't change a drive's settings.");
    }
    let Some(at) = props["SmartUpdated"]["data"].as_u64().filter(|at| *at > 0) else { return Reading { gap: Fail::NotYet.gap(), ..Default::default() } };
    let mut r = Reading {
        at,
        failing: flag("SmartFailing"),
        temp_c: props["SmartTemperature"]["data"].as_f64().and_then(kelvin),
        power_on_h: props["SmartPowerOnSeconds"]["data"].as_u64().filter(|s| *s > 0).map(|s| s / 3600),
        bad_sectors: props["SmartNumBadSectors"]["data"].as_i64().and_then(|n| u64::try_from(n).ok()),
        ..Default::default()
    };
    match answer(attrs()).ok().as_ref().and_then(Value::as_array) {
        Some(list) => {
            r.attrs = list.iter().filter_map(attr).collect();
            r.power_cycles = r.attrs.iter().find(|a| a.id == 12 && a.unit.is_empty()).and_then(|a| a.raw);
        }
        None => r.notes.push("The drive's attribute table couldn't be read from UDisks2 this time, so only its own verdict, temperature and power-on time are shown.".into()),
    }
    r
}

/// One entry of UDisks2's attribute list: (id, name, flags, value, worst, threshold, pretty value, its unit,
/// more). -1 is "not known"; the units are 1 a plain number, 2 milliseconds, 3 sectors, 4 millikelvin.
fn attr(a: &Value) -> Option<Attr> {
    let n = |i: usize| a[i].as_i64().filter(|v| *v >= 0);
    let unit = match a[7].as_i64()? {
        1 => "",
        2 => "ms",
        3 => "sectors",
        4 => "mK",
        _ => "?",
    };
    Some(Attr { id: u8::try_from(a[0].as_u64()?).ok()?, name: a[1].as_str()?.to_string(), value: n(3).map(|v| v as u32), worst: n(4).map(|v| v as u32), threshold: n(5).map(|v| v as u32), raw: n(6).map(|v| v as u64), unit })
}

/// Adds what the kernel's own sensor for the drive gives: the temperature (where UDisks2 gave none), the drive's
/// limits and its too-hot alarm. True when it gave anything. A spinning hard drive's is never read: asking it
/// can wake the drive or keep it from going to sleep.
fn sensor(root: &Path, name: &str, r: &mut Reading) -> bool {
    let block = root.join("sys/block").join(name);
    if rd(block.join("queue/rotational")).as_deref() == Some("1") {
        return false;
    }
    let dev = block.join("device");
    // SATA drives (drivetemp) keep theirs in device/hwmon/hwmonN, NVMe drives in device/hwmonN
    let Some(hw) = crate::tune::hwmon(&dev).or_else(|| std::fs::read_dir(&dev).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hwmon")))) else { return false };
    let c = |f: &str| rd(hw.join(f)).and_then(|s| s.parse::<f32>().ok()).map(|milli| milli / 1000.0);
    // a limit outside 40 to 110 °C is a drive that didn't fill it in
    let limit = |f: &str| c(f).filter(|t| (40.0..=110.0).contains(t));
    let (temp, warn, crit, alarm) = (c("temp1_input").filter(|t| (-40.0..=150.0).contains(t)), limit("temp1_max"), limit("temp1_crit"), rd(hw.join("temp1_alarm")).map(|a| a == "1"));
    (r.temp_c, r.warn_c, r.crit_c) = (r.temp_c.or(temp), r.warn_c.or(warn), r.crit_c.or(crit));
    // the alarm is the drive's temperature warning flag, which UDisks2's reading already carries
    if r.nvme_warn.is_none() {
        r.temp_alarm = alarm;
    }
    temp.is_some() || warn.is_some() || crit.is_some() || alarm.is_some()
}

/// Whether the memory is error-correcting, and the kernel's error counts.
pub fn memory() -> Memory {
    memory_at(super::root())
}

fn memory_at(root: &Path) -> Memory {
    // udev's copy of the firmware's memory array (see `dimms_from_udev`): it leaves the line out for "None"
    let db = rd(root.join("run/udev/data/+dmi:id")).unwrap_or_default();
    let field = |k: &str| db.lines().find_map(|l| l.strip_prefix("E:")?.strip_prefix(k)?.strip_prefix('='));
    let ecc_kind = field("MEMORY_ARRAY_EC_TYPE").map_or(if field("MEMORY_ARRAY_LOCATION").is_some() { "None" } else { "" }, str::trim).to_string();
    let ecc = ecc_of(&ecc_kind);
    // one mcN folder per memory controller an EDAC driver watches
    let numbered = |p: &PathBuf, prefix: &str| p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix(prefix)).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    let list = |dir: &Path| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        v.sort();
        v
    };
    let mcs: Vec<PathBuf> = list(&root.join("sys/devices/system/edac/mc")).into_iter().filter(|p| numbered(p, "mc")).collect();
    let count = |p: PathBuf| rd(p).and_then(|s| s.parse::<u64>().ok());
    let totals: Vec<(u64, Option<u64>)> = mcs.iter().filter_map(|mc| Some((count(mc.join("ce_count"))?, count(mc.join("ue_count"))))).collect();
    if totals.is_empty() {
        let gap = if !mcs.is_empty() {
            Gap::Failed("Linux's memory error counters are there but couldn't be read.".into())
        } else if ecc == Some(false) {
            Gap::Unsupported("Not reported on this PC: its memory isn't error-correcting, so nothing counts its errors.".into())
        } else {
            Gap::Unsupported("Not reported on this PC: Linux has no memory error driver (EDAC) loaded for it.".into())
        };
        return Memory { ecc, ecc_kind, errors: None, gap };
    }
    let modules = mcs.iter().flat_map(|mc| list(mc)).filter(|p| numbered(p, "dimm") || numbered(p, "rank")).filter_map(|m| {
        let label = ["dimm_label", "dimm_location"].iter().find_map(|f| rd(m.join(f)).filter(|l| !l.is_empty())).or_else(|| Some(m.file_name()?.to_string_lossy().into_owned()))?;
        Some((label, count(m.join("dimm_ce_count"))?, count(m.join("dimm_ue_count")).unwrap_or(0)))
    }).collect();
    let since = mcs.iter().filter_map(|mc| count(mc.join("seconds_since_reset"))).min();
    let errors = Errors {
        corrected: totals.iter().map(|t| t.0).sum(),
        uncorrected: totals.iter().map(|t| t.1).sum(),
        span: since.map_or("since Linux started counting".into(), |s| format!("in the last {}", span(s))),
        modules,
        // the counters start over at every boot; a few characters of the boot's random id tell boots apart
        epoch: rd(root.join("proc/sys/kernel/random/boot_id")).map(|id| id.chars().take(8).collect()).unwrap_or_default(),
    };
    Memory { ecc, ecc_kind, errors: Some(errors), gap: Gap::None }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::{Verdict, judge};
    use serde_json::json;
    use std::fs;

    fn var(ty: &str, data: Value) -> Value {
        json!({ "type": ty, "data": data })
    }

    fn bytes(s: &str) -> Value {
        var("ay", json!(s.bytes().chain([0]).collect::<Vec<u8>>()))
    }

    const DRIVES: &str = "/org/freedesktop/UDisks2/drives";

    /// UDisks2's objects as `busctl --json=short` prints GetManagedObjects, for one NVMe drive (nvme0n1, with a
    /// partition), one SATA SSD (sda) and one USB stick with no health interface (sdb). The shapes are the ones a
    /// real UDisks2 2.11 answers with; every value is made up.
    fn objects(nvme_updated: u64, warn: &[&str], ata: Value) -> String {
        let block = |dev: &str, drive: &str| json!({ "org.freedesktop.UDisks2.Block": { "Device": bytes(dev), "Drive": var("o", json!(drive)), "Size": var("t", json!(1_000_204_886_016u64)) } });
        let nvme = json!({
            "org.freedesktop.UDisks2.Drive": { "Model": var("s", json!("Example SSD 1TB")), "Serial": var("s", json!("TEST0001")), "RotationRate": var("i", json!(0)) },
            NVME: { "State": var("s", json!("live")), "SmartUpdated": var("t", json!(nvme_updated)), "SmartCriticalWarning": var("as", json!(warn)), "SmartPowerOnHours": var("t", json!(6120)), "SmartTemperature": var("q", json!(313)), "SmartSelftestStatus": var("s", json!("success")) },
        });
        let map = json!({
            "/org/freedesktop/UDisks2/Manager": { "org.freedesktop.UDisks2.Manager": { "Version": var("s", json!("2.11.0")) } },
            "/org/freedesktop/UDisks2/block_devices/nvme0n1p1": block("/dev/nvme0n1p1", &format!("{DRIVES}/Example_SSD_1TB_TEST0001")),
            "/org/freedesktop/UDisks2/block_devices/nvme0n1": block("/dev/nvme0n1", &format!("{DRIVES}/Example_SSD_1TB_TEST0001")),
            "/org/freedesktop/UDisks2/block_devices/sda": block("/dev/sda", &format!("{DRIVES}/Example_SATA_SSD_500GB_TEST0002")),
            "/org/freedesktop/UDisks2/block_devices/sdb": block("/dev/sdb", &format!("{DRIVES}/Example_USB_Stick_TEST0003")),
            "/org/freedesktop/UDisks2/block_devices/loop0": block("/dev/loop0", "/"),
            format!("{DRIVES}/Example_SSD_1TB_TEST0001"): nvme,
            format!("{DRIVES}/Example_SATA_SSD_500GB_TEST0002"): { "org.freedesktop.UDisks2.Drive": {}, ATA: ata },
            format!("{DRIVES}/Example_USB_Stick_TEST0003"): { "org.freedesktop.UDisks2.Drive": {} },
        });
        json!({ "type": "a{oa{sa{sv}}}", "data": [map] }).to_string()
    }

    fn ata_props(updated: u64, failing: bool) -> Value {
        json!({ "SmartSupported": var("b", json!(true)), "SmartEnabled": var("b", json!(true)), "SmartUpdated": var("t", json!(updated)), "SmartFailing": var("b", json!(failing)), "SmartPowerOnSeconds": var("t", json!(76_680_000u64)), "SmartTemperature": var("d", json!(309.15)), "SmartNumAttributesFailing": var("i", json!(0)), "SmartNumBadSectors": var("x", json!(72)), "SmartSelftestStatus": var("s", json!("success")) })
    }

    /// An NVMe drive's attributes as NVMe.Controller.SmartGetAttributes answers (a{sv}).
    fn nvme_attrs() -> String {
        let a = json!({
            "avail_spare": var("y", json!(100)), "spare_thresh": var("y", json!(10)), "percent_used": var("y", json!(7)),
            "total_data_read": var("t", json!(115_200_000_000_000u64)), "total_data_written": var("t", json!(38_400_000_000_000u64)), "ctrl_busy_time": var("t", json!(900)),
            "power_cycles": var("t", json!(812)), "unsafe_shutdowns": var("t", json!(14)), "media_errors": var("t", json!(0)), "num_err_log_entries": var("t", json!(318)),
            "temp_sensors": var("aq", json!([313, 320, 0, 0, 0, 0, 0, 0])), "wctemp": var("q", json!(355)), "cctemp": var("q", json!(358)), "warning_temp_time": var("u", json!(21)), "critical_temp_time": var("u", json!(0)),
        });
        json!({ "type": "a{sv}", "data": [a] }).to_string()
    }

    /// A SATA drive's attributes as Drive.Ata.SmartGetAttributes answers: a(ysqiiixia{sv}), built from the UDisks2
    /// API reference.
    fn ata_attrs() -> String {
        let list = json!([
            [5, "reallocated-sector-count", 51, 1, 1, 10, 64, 3, {}],
            [9, "power-on-hours", 50, 71, 71, 0, 76_680_000_000u64, 2, {}],
            [12, "power-cycle-count", 50, 98, 98, 0, 2140, 1, {}],
            [177, "wear-leveling-count", 19, 62, 62, 0, 1880, 1, {}],
            [194, "temperature-celsius-2", 34, 64, 48, 0, 309_150, 4, {}],
            [197, "current-pending-sector", 50, 100, 100, 0, 8, 3, {}],
            [230, "attribute-230", 50, -1, -1, -1, 5, 0, {}],
            [999, "not-an-attribute", 0, 1, 1, 1, 1, 1, {}],
            "junk",
        ]);
        json!({ "type": "a(ysqiiixia{sv})", "data": [list] }).to_string()
    }

    fn disks(names: &[&str]) -> Vec<Disk> {
        names.iter().map(|n| Disk { name: n.to_string(), ..Default::default() }).collect()
    }

    /// A stand-in for busctl: the object list, then each drive's attributes by interface.
    fn bus(objects: String) -> impl Fn(&[&str]) -> Result<String, Fail> {
        move |args: &[&str]| {
            assert_eq!(&args[..2], ["call", BUS], "only method calls on UDisks2");
            assert!(!args.iter().any(|a| a.contains("SmartUpdate") || a.contains("Selftest") || a.contains("Set")), "nothing that makes a drive do something: {args:?}");
            match (args[3], args[4]) {
                ("org.freedesktop.DBus.ObjectManager", "GetManagedObjects") => Ok(objects.clone()),
                (NVME, "SmartGetAttributes") => {
                    assert_eq!((args[2], &args[5..]), (&*format!("{DRIVES}/Example_SSD_1TB_TEST0001"), &["a{sv}", "0"][..]));
                    Ok(nvme_attrs())
                }
                (ATA, "SmartGetAttributes") => {
                    assert_eq!((args[2], &args[5..]), (&*format!("{DRIVES}/Example_SATA_SSD_500GB_TEST0002"), &["a{sv}", "1", "nowakeup", "b", "true"][..]));
                    Ok(ata_attrs())
                }
                other => panic!("unexpected call {other:?}"),
            }
        }
    }

    fn empty_root(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-health-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(root: &Path, file: &str, text: &str) {
        let p = root.join(file);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    #[test]
    fn an_nvme_drives_health_from_udisks2() {
        let root = empty_root("nvme");
        let r = read(&disks(&["nvme0n1"]), &root, 9_000, &bus(objects(8_400, &[], ata_props(8_400, false))));
        let r = r[0].clone().unwrap();
        assert_eq!((r.at, r.source, &r.gap, r.notes.len()), (8_400, "UDisks2", &Gap::None, 0), "the time UDisks2 read the drive, not the time Cinder asked");
        assert_eq!((r.nvme_warn, r.spare, r.spare_min, r.used), (Some(0), Some(100), Some(10), Some(7)));
        assert_eq!((r.read_bytes, r.written_bytes), (Some(115_200_000_000_000), Some(38_400_000_000_000)), "bytes as UDisks2 gives them");
        assert_eq!((r.power_cycles, r.power_on_h, r.unsafe_shutdowns, r.media_errors, r.error_log, r.warm_min, r.hot_min), (Some(812), Some(6120), Some(14), Some(0), Some(318), Some(21), Some(0)));
        let whole = |c: Option<f32>| c.map(|c| (c * 100.0).round() as i32);
        assert_eq!((whole(r.temp_c), whole(r.warn_c), whole(r.crit_c), r.sensors.len()), (Some(3985), Some(8185), Some(8485), 2), "kelvin to °C; a sensor at 0 isn't there");
        assert_eq!(judge(&r, None).0, Verdict::Good);
        // UDisks2's flag names are the warning bits
        let flagged = read(&disks(&["nvme0n1"]), &root, 9_000, &bus(objects(8_400, &["spare", "temperature", "degraded", "readonly", "volatile_mem", "pmr_readonly", "something_new"], json!({}))));
        assert_eq!(flagged[0].as_ref().unwrap().nvme_warn, Some(0b11_1111));
        assert_eq!(judge(&read(&disks(&["nvme0n1"]), &root, 9_000, &bus(objects(8_400, &["degraded"], json!({}))))[0].clone().unwrap(), None).0, Verdict::Critical);
        // UDisks2 hasn't read the drive yet: nothing is shown as a reading, and the verdict is unknown
        let unread = read(&disks(&["nvme0n1"]), &root, 9_000, &bus(objects(0, &[], json!({}))))[0].clone().unwrap();
        assert!(unread.at == 0 && unread.nvme_warn.is_none() && matches!(&unread.gap, Gap::Unsupported(why) if why.contains("hasn't read this drive's health yet")), "{unread:?}");
        assert_eq!(judge(&unread, None).0, Verdict::Unknown);
        // the attributes call fails: the properties still count, and the page is told what's missing
        let objs = objects(8_400, &["temperature"], json!({}));
        let half = read(&disks(&["nvme0n1"]), &root, 9_000, &|args: &[&str]| if args[4] == "GetManagedObjects" { Ok(objs.clone()) } else { Err(Fail::Timeout) });
        let half = half[0].clone().unwrap();
        assert!(half.nvme_warn == Some(2) && half.used.is_none() && half.spare.is_none() && half.power_on_h == Some(6120) && half.notes.len() == 1, "{half:?}");
        assert_eq!(judge(&half, None).0, Verdict::Attention);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sata_drives_health_from_udisks2() {
        let root = empty_root("sata");
        let all = read(&disks(&["sda", "sdb", "sdc", "nvme0n1"]), &root, 9_000, &bus(objects(8_400, &[], ata_props(8_000, false))));
        let r = all[0].clone().unwrap();
        assert_eq!((r.at, r.source, r.failing, r.power_on_h, r.power_cycles, r.bad_sectors, r.nvme_warn, r.used), (8_000, "UDisks2", Some(false), Some(21_300), Some(2140), Some(72), None, None));
        assert_eq!(r.temp_c.map(|c| c.round()), Some(36.0));
        assert_eq!(r.attrs.iter().map(|a| (a.id, a.unit, a.raw)).collect::<Vec<_>>(), [(5, "sectors", Some(64)), (9, "ms", Some(76_680_000_000)), (12, "", Some(2140)), (177, "", Some(1880)), (194, "mK", Some(309_150)), (197, "sectors", Some(8)), (230, "?", Some(5))], "an id past 255 and junk are left out");
        assert_eq!(r.attrs[0], Attr { id: 5, name: "reallocated-sector-count".into(), value: Some(1), worst: Some(1), threshold: Some(10), raw: Some(64), unit: "sectors" });
        assert_eq!((r.attrs[6].value, r.attrs[6].worst, r.attrs[6].threshold), (None, None, None), "-1 is not known");
        let (verdict, warnings) = judge(&r, None);
        assert_eq!((verdict, warnings.iter().map(|w| w.title).collect::<Vec<_>>()), (Verdict::Attention, vec!["Reallocated sectors", "Sectors waiting to be remapped"]));
        // a USB stick UDisks2 has no health interface for, and a drive it doesn't list at all
        assert!(matches!(&all[1].as_ref().unwrap().gap, Gap::Unsupported(why) if why.contains("this kind of drive")));
        assert!(matches!(&all[2].as_ref().unwrap().gap, Gap::Unsupported(why) if why.contains("doesn't list this drive")));
        assert_eq!(all[3].as_ref().unwrap().used, Some(7), "each drive by its own name");
        // the drive says it is failing
        let failing = read(&disks(&["sda"]), &root, 9_000, &bus(objects(8_400, &[], ata_props(8_000, true))))[0].clone().unwrap();
        assert_eq!(judge(&failing, None).0, Verdict::Critical);
        // SMART switched off, absent, or not read yet: each its own sentence, none a reading
        for (props, words) in [
            (json!({ "SmartSupported": var("b", json!(true)), "SmartEnabled": var("b", json!(false)), "SmartUpdated": var("t", json!(8_000)) }), "switched off"),
            (json!({ "SmartSupported": var("b", json!(false)), "SmartEnabled": var("b", json!(false)) }), "has no self-check"),
            (ata_props(0, false), "hasn't read this drive's health yet"),
        ] {
            let r = read(&disks(&["sda"]), &root, 9_000, &bus(objects(8_400, &[], props)))[0].clone().unwrap();
            assert!(r.at == 0 && r.failing.is_none() && r.attrs.is_empty() && matches!(&r.gap, Gap::Unsupported(why) if why.contains(words)), "{words}: {r:?}");
        }
        // an NVMe drive on a UDisks2 from before 2.10: no NVMe interface
        let old = objects(8_400, &[], json!({})).replace(NVME, "org.freedesktop.UDisks2.Other");
        assert!(matches!(&read(&disks(&["nvme0n1"]), &root, 9_000, &bus(old))[0].as_ref().unwrap().gap, Gap::Unsupported(why) if why.contains("2.10")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn without_udisks2_the_kernels_sensor_is_what_there_is() {
        let root = empty_root("hwmon");
        // an NVMe drive (hwmon beside the controller), a SATA SSD (drivetemp, a level down), a hard drive, a bare stick
        put(&root, "sys/block/nvme0n1/queue/rotational", "0\n");
        for (f, v) in [("temp1_input", "41850\n"), ("temp1_max", "81850\n"), ("temp1_crit", "84850\n"), ("temp1_alarm", "0\n")] {
            put(&root, &format!("sys/block/nvme0n1/device/hwmon3/{f}"), v);
        }
        put(&root, "sys/block/sda/queue/rotational", "0\n");
        put(&root, "sys/block/sda/device/hwmon/hwmon5/temp1_input", "36000\n");
        put(&root, "sys/block/sda/device/hwmon/hwmon5/temp1_max", "65261850\n"); // a drive that left its limit unset
        put(&root, "sys/block/sdb/queue/rotational", "1\n");
        put(&root, "sys/block/sdb/device/hwmon/hwmon6/temp1_input", "33000\n");
        put(&root, "sys/block/sdc/queue/rotational", "0\n");
        let names = disks(&["nvme0n1", "sda", "sdb", "sdc"]);
        for (fail, state, words) in [(Fail::NoService, "Not available", "isn't installed"), (Fail::NoBusctl, "Not available", "busctl isn't on this system"), (Fail::Denied, "Needs more rights", "administrator"), (Fail::Timeout, "Couldn't be read", "in time"), (Fail::Simulated, "Not available", "simulated")] {
            let all = read(&names, &root, 9_000, &|_: &[&str]| Err(fail));
            let nvme = all[0].clone().unwrap();
            assert_eq!((nvme.at, nvme.source, nvme.temp_c, nvme.warn_c, nvme.crit_c, nvme.temp_alarm), (9_000, "Linux's own sensor", Some(41.85), Some(81.85), Some(84.85), Some(false)), "{fail:?}");
            let (name, why) = nvme.gap.words().unwrap();
            assert!(name == state && why.contains(words) && nvme.notes.len() == 1 && nvme.nvme_warn.is_none() && nvme.used.is_none(), "{fail:?}: {name}: {why}");
            assert_eq!(judge(&nvme, None).0, Verdict::Unknown, "a temperature alone is never 'good'");
            let sata = all[1].clone().unwrap();
            assert_eq!((sata.temp_c, sata.warn_c, sata.temp_alarm), (Some(36.0), None, None));
            // the hard drive's sensor is never read, and a drive with none says nothing was read
            for (n, bare) in all[2..].iter().enumerate() {
                let bare = bare.clone().unwrap();
                assert!(bare.at == 0 && bare.source.is_empty() && bare.temp_c.is_none() && bare.notes.is_empty() && bare.gap != Gap::None, "drive {n}: {bare:?}");
            }
        }
        // the kernel's alarm is the drive's temperature warning
        put(&root, "sys/block/nvme0n1/device/hwmon3/temp1_alarm", "1\n");
        let hot = read(&names, &root, 9_000, &|_: &[&str]| Err(Fail::NoService))[0].clone().unwrap();
        assert_eq!(judge(&hot, None).0, Verdict::Attention);
        // with UDisks2 answering, its reading stands; the sensor only fills what it left out
        let with = read(&disks(&["nvme0n1", "sda"]), &root, 9_000, &bus(objects(8_400, &[], ata_props(8_000, false))));
        let (nvme, sata) = (with[0].clone().unwrap(), with[1].clone().unwrap());
        assert_eq!((nvme.at, nvme.source, nvme.temp_alarm, nvme.notes.len()), (8_400, "UDisks2", None, 0));
        assert_eq!((nvme.temp_c.map(|c| c.round()), nvme.warn_c.map(|c| c.round())), (Some(40.0), Some(82.0)), "UDisks2's own, taken when `at` says");
        assert_eq!((sata.at, sata.temp_c.map(|c| c.round())), (8_000, Some(36.0)));
        // answers that aren't what UDisks2 sends: an error, not a panic
        for junk in ["", "not json", "{}", r#"{"type":"a{oa{sa{sv}}}","data":[]}"#, r#"{"data":[5]}"#] {
            let r = read(&disks(&["sdc"]), &root, 9_000, &|_: &[&str]| Ok(junk.to_string()))[0].clone().unwrap();
            assert!(matches!(&r.gap, Gap::Failed(_)), "{junk:?}: {:?}", r.gap);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn busctls_errors_are_classified_and_a_hung_one_is_killed() {
        // the real words, with the object path (which carries a serial number) as busctl prints it
        for (stderr, fail) in [
            ("Call failed: The name is not activatable\n", Fail::NoService),
            ("Call failed: No such interface “org.freedesktop.UDisks2.Drive.Ata” on object at path /org/freedesktop/UDisks2/drives/Example_SSD_1TB_TEST0001\n", Fail::Old),
            ("Call failed: Access denied\n", Fail::Denied),
            ("Call failed: SMART data not collected\n", Fail::NotYet),
            ("busctl: unrecognized option '--json=short'\n", Fail::OldBusctl),
            ("Call failed: Connection timed out\n", Fail::Timeout),
            ("Failed to connect to bus: No such file or directory\n", Fail::Other),
        ] {
            assert_eq!(Fail::of(stderr), fail, "{stderr}");
            let (_, why) = fail.gap().words().map(|(n, w)| (n, w.to_string())).unwrap();
            assert!(!why.contains("TEST0001") && !why.contains("/org/") && why.ends_with('.'), "{why}");
        }
        // a stand-in command: its output comes back whole (more than a pipe holds), its failure by what it said
        let sh = |script: &str| {
            let mut c = Command::new("sh");
            c.args(["-c", script]);
            c
        };
        const LINE: &str = "a line of the object list";
        let big = run(sh(&format!("i=0; while [ $i -lt 4000 ]; do echo '{LINE}'; i=$((i+1)); done")), Duration::from_secs(20)).unwrap();
        assert_eq!(big.len(), 4000 * (LINE.len() + 1));
        assert_eq!(run(sh("echo 'Call failed: The name is not activatable' >&2; exit 1"), Duration::from_secs(20)), Err(Fail::NoService));
        assert_eq!(run(sh("echo half; exit 1"), Duration::from_secs(20)), Err(Fail::Other));
        assert_eq!(run(Command::new("/nonexistent/cinder-no-busctl"), Duration::from_secs(20)), Err(Fail::NoBusctl));
        let started = std::time::Instant::now();
        assert_eq!(run(sh("exec sleep 30"), Duration::from_millis(300)), Err(Fail::Timeout));
        assert!(started.elapsed() < Duration::from_secs(10), "the hung command was killed, not waited for");
    }

    #[test]
    fn memory_errors_from_edac_and_ecc_from_the_firmware() {
        // a PC without error-correcting memory: udev lists the array with no EC_TYPE line; EDAC has no controller
        let root = empty_root("mem");
        put(&root, "run/udev/data/+dmi:id", "E:MEMORY_ARRAY_LOCATION=System Board Or Motherboard\nE:MEMORY_ARRAY_NUM_DEVICES=4\nE:MEMORY_DEVICE_0_SERIAL_NUMBER=TEST0001\n");
        fs::create_dir_all(root.join("sys/devices/system/edac/mc/power")).unwrap();
        let m = memory_at(&root);
        assert_eq!((m.ecc, m.ecc_kind.as_str(), &m.errors), (Some(false), "None", &None));
        assert!(matches!(&m.gap, Gap::Unsupported(why) if why.contains("isn't error-correcting")), "{:?}", m.gap);
        assert_eq!(m.verdict(), Verdict::Unknown, "not reported is not 'no errors'");
        // error-correcting memory with no EDAC driver loaded: also not reported, for the other reason
        put(&root, "run/udev/data/+dmi:id", "E:MEMORY_ARRAY_LOCATION=System Board Or Motherboard\nE:MEMORY_ARRAY_EC_TYPE=Multi-bit ECC\n");
        let m = memory_at(&root);
        assert!(m.ecc == Some(true) && m.ecc_kind == "Multi-bit ECC" && m.errors.is_none() && matches!(&m.gap, Gap::Unsupported(why) if why.contains("EDAC")), "{m:?}");
        // two controllers, one with a corrected error on a labelled module
        for (mc, ce, ue, since) in [("mc0", "2", "0", "260000"), ("mc1", "0", "0", "259000")] {
            for (f, v) in [("ce_count", ce), ("ue_count", ue), ("ce_noinfo_count", "0"), ("seconds_since_reset", since), ("mc_name", "Example memory controller")] {
                put(&root, &format!("sys/devices/system/edac/mc/{mc}/{f}"), &format!("{v}\n"));
            }
        }
        for (m, label, location, ce) in [("mc0/dimm0", "DIMM_A1", "channel 0 slot 0", "2"), ("mc0/dimm1", "", "channel 1 slot 0", "0"), ("mc1/rank0", "", "", "0")] {
            for (f, v) in [("dimm_label", label), ("dimm_location", location), ("dimm_ce_count", ce), ("dimm_ue_count", "0"), ("dimm_edac_mode", "SECDED")] {
                put(&root, &format!("sys/devices/system/edac/mc/{m}/{f}"), &format!("{v}\n"));
            }
        }
        put(&root, "sys/devices/system/edac/mc/mc0/csrow0/ce_count", "2\n"); // the old layout beside it isn't counted twice
        put(&root, "proc/sys/kernel/random/boot_id", "0123abcd-0000-4000-8000-000000000000\n");
        let m = memory_at(&root);
        let e = m.errors.clone().unwrap();
        assert_eq!((e.corrected, e.uncorrected, e.span.as_str(), e.epoch.as_str(), &m.gap), (2, Some(0), "in the last 2 days", "0123abcd", &Gap::None));
        assert_eq!(e.modules, [("DIMM_A1".to_string(), 2, 0), ("channel 1 slot 0".to_string(), 0, 0), ("rank0".to_string(), 0, 0)]);
        assert_eq!(m.verdict(), Verdict::Attention);
        // an error the memory couldn't correct
        put(&root, "sys/devices/system/edac/mc/mc1/ue_count", "1\n");
        assert_eq!(memory_at(&root).verdict(), Verdict::Critical);
        // counters that are there but unreadable: an error, not zero
        let _ = fs::remove_dir_all(root.join("sys/devices/system/edac/mc/mc1"));
        put(&root, "sys/devices/system/edac/mc/mc0/ce_count", "?\n");
        let m = memory_at(&root);
        assert!(m.errors.is_none() && matches!(m.gap, Gap::Failed(_)), "{m:?}");
        // no firmware tables at all: whether it's error-correcting isn't known
        let bare = empty_root("mem-bare");
        let m = memory_at(&bare);
        assert!(m.ecc.is_none() && m.ecc_kind.is_empty() && m.errors.is_none() && matches!(&m.gap, Gap::Unsupported(why) if why.contains("EDAC")), "{m:?}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bare);
    }

    /// Reads this PC's real drives and memory through the real busctl, changing nothing. Run by hand:
    /// `cargo test --release live_health -- --ignored --nocapture`. What it prints has no serial number or model.
    #[test]
    #[ignore = "reads the PC it runs on"]
    fn live_health_of_this_pc() {
        let mut names: Vec<String> = fs::read_dir("/sys/block").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("nvme") || n.starts_with("sd")).collect();
        names.sort();
        let now = crate::tune::unix_now();
        let all = read(&disks(&names.iter().map(String::as_str).collect::<Vec<_>>()), Path::new("/"), now, &busctl);
        assert_eq!(all.len(), names.len());
        for (name, r) in names.iter().zip(all) {
            let r = r.unwrap();
            let (verdict, warnings) = judge(&r, None);
            println!("{name}: {verdict:?}, {} warnings, read {} s ago from {:?}\n  {r:?}", warnings.len(), now.saturating_sub(r.at), r.source);
            assert!(r.gap != Gap::None || r.nvme_warn.is_some() || r.failing.is_some(), "a reading without a gap carries the drive's own verdict");
            assert!(r.gap == Gap::None || verdict == Verdict::Unknown || verdict == Verdict::Attention);
        }
        let m = memory_at(Path::new("/"));
        println!("memory: {:?}, {m:?}", m.verdict());
    }
}
