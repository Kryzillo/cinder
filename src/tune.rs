//! Linux tuning (amdgpu overdrive, CPU limits, case fans, and NVIDIA through NVML in alpha), shared by the app
//! (reads state) and the root helper (applies settings). On Windows this compiles but finds nothing to tune; the
//! Tuning page is hidden there. The NVIDIA part takes an NVML handle, so it works on any OS.
//!
//! Root never runs user-writable code: the helper reads only numbers from the user's JSON and
//! rejects any value outside the range the GPU itself reports. A missing key means "stock".

use serde_json::{Map, Value};

/// Fingerprint of the root helper's source. The helper reports it, so the app knows whether the installed helper is
/// current; comparing binaries doesn't work because rebuilding the same source gives different bytes.
pub const HELPER_SRC: u64 = fnv1a(concat!(include_str!("helper.rs"), include_str!("tune.rs"), include_str!("nvml.rs")).as_bytes());

const fn fnv1a(b: &[u8]) -> u64 {
    let (mut h, mut i) = (0xcbf2_9ce4_8422_2325u64, 0);
    while i < b.len() {
        h = (h ^ b[i] as u64).wrapping_mul(0x100_0000_01b3);
        i += 1;
    }
    h
}
use std::collections::HashMap;
use std::fs;
use std::io::Read;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::nvml::{Device, Nvml};

pub type Cfg = Map<String, Value>;
pub type Range = Option<(i64, i64)>;

pub fn rd(p: impl AsRef<Path>) -> String {
    fs::read_to_string(p).unwrap_or_default()
}

/// The root helper's status (Linux): tune state, guard, case fans and CPU power.
pub const STATUS_FILE: &str = "/run/cinder/status.json";

pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Every integer in `s`, like the regex `-?\d+`.
pub fn ints(s: &str) -> Vec<i64> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let (neg, start) = (i > 0 && b[i - 1] == b'-', i);
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if let Ok(v) = s[start..i].parse::<i64>() {
            out.push(if neg { -v } else { v });
        }
    }
    out
}

/// "OD_SCLK:\n0: 500Mhz\n1: 3160Mhz" -> {"OD_SCLK": ["0: 500Mhz", "1: 3160Mhz"]}
fn sections(text: &str) -> HashMap<String, Vec<String>> {
    let (mut out, mut cur) = (HashMap::<String, Vec<String>>::new(), None::<String>);
    for line in text.lines().map(str::trim) {
        let head = line.strip_suffix(':').filter(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_uppercase() || c == b'_'));
        if let Some(h) = head {
            out.entry(h.to_string()).or_default();
            cur = Some(h.to_string());
        } else if let (Some(k), false) = (&cur, line.is_empty()) {
            out.entry(k.clone()).or_default().push(line.to_string());
        }
    }
    out
}

/// OD_RANGE lines like "SCLK: 500Mhz 5000Mhz" -> {"SCLK": (500, 5000)}
fn ranges(secs: &HashMap<String, Vec<String>>) -> HashMap<String, (i64, i64)> {
    let lines = secs.get("OD_RANGE").map(Vec::as_slice).unwrap_or_default();
    lines
        .iter()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            let n = ints(v);
            (n.len() >= 2 && n[0] <= n[1]).then(|| (k.to_string(), (n[0], n[1])))
        })
        .collect()
}

/// hwmon directories in numeric order (hwmon2 before hwmon10).
pub fn hwmons() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir("/sys/class/hwmon").map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort_by_key(|p| p.to_string_lossy().rsplit("hwmon").next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX));
    v
}

/// The desktop user, whose settings file the helper trusts (0 outside Unix, where nothing checks it).
pub fn my_uid() -> u32 {
    // SAFETY: getuid can't fail
    #[cfg(unix)]
    return unsafe { libc::getuid() };
    #[cfg(not(unix))]
    0
}

/// amdgpu is loaded but booted without the overdrive bit (0x4000); SteamOS updates reset the boot options.
pub fn overdrive_off() -> bool {
    let mask = rd("/sys/module/amdgpu/parameters/ppfeaturemask");
    u64::from_str_radix(mask.trim().trim_start_matches("0x"), 16).is_ok_and(|m| m & 0x4000 == 0)
}

/// The hwmon `{kind}N_input` file whose label is `label`.
pub fn by_label(hw: &Path, kind: &str, label: &str) -> Option<PathBuf> {
    fs::read_dir(hw).ok()?.flatten().find_map(|e| {
        let name = e.file_name().to_string_lossy().into_owned();
        let stem = name.strip_suffix("_label").filter(|s| s.starts_with(kind))?;
        (rd(e.path()).trim() == label).then(|| hw.join(format!("{stem}_input")))
    })
}

/// A powered-down device (an idle dGPU): reading most of its files would wake it up.
pub fn asleep(dev: &Path) -> bool {
    rd(dev.join("power/runtime_status")).trim() == "suspended"
}

/// An AMD APU's graphics: their gpu_metrics tables are format 2 (3 on Ryzen AI 300), a graphics card's format 1.
pub fn is_apu(dev: &Path) -> bool {
    if asleep(dev) {
        return false; // only graphics cards power down
    }
    match fs::read(dev.join("gpu_metrics")) {
        Ok(b) if b.len() >= 4 => b[2] >= 2,
        _ => hwmon(dev).is_some_and(|hw| by_label(&hw, "in", "vddnb").is_some()),
    }
}

/// Intel graphics' temperature: labelled "pkg" by xe; i915's is its only one and has no label.
pub fn intel_temp(hw: &Path) -> Option<PathBuf> {
    by_label(hw, "temp", "pkg").or_else(|| Some(hw.join("temp1_input")).filter(|p| p.exists()))
}

/// The amdgpu card with overdrive and the most VRAM, whatever its number is this boot. An APU's graphics also have the
/// overdrive file, so they only count when the PC has no other graphics card (of any make).
pub fn find_gpu() -> Option<PathBuf> {
    find_gpu_in(Path::new("/"))
}

fn find_gpu_in(root: &Path) -> Option<PathBuf> {
    let mut best: Option<((bool, u64), PathBuf)> = None;
    let mut cards = std::collections::HashSet::new();
    for e in fs::read_dir(root.join("sys/class/drm")).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let Ok(dev) = fs::canonicalize(e.path().join("device")) else { continue };
        // a dock's or USB adapter's display driver (evdi, udl) is a "card" too, but not a graphics card
        if !rd(dev.join("class")).starts_with("0x03") {
            continue;
        }
        cards.insert(dev.clone());
        let driver = fs::read_link(dev.join("driver")).ok();
        if !dev.join("pp_od_clk_voltage").exists() || driver.as_deref().and_then(Path::file_name).is_none_or(|n| n != "amdgpu") {
            continue;
        }
        // a real card beats an APU's graphics, however much memory the BIOS gives those
        let key = (!is_apu(&dev), rd(dev.join("mem_info_vram_total")).trim().parse().unwrap_or(0));
        if best.as_ref().is_none_or(|(k, _)| key > *k) {
            best = Some((key, dev));
        }
    }
    best.map(|b| b.1).filter(|d| cards.len() < 2 || !is_apu(d))
}

/// A graphics card's temperature for the case fans. `input` is None for NVIDIA's own driver, which NVML reads.
#[derive(Debug, PartialEq)]
pub struct GpuTemp {
    pub dev: PathBuf,
    pub input: Option<PathBuf>,
    /// A processor's built-in AMD graphics: it warms with the processor, so it only counts when no other card is running.
    pub apu: bool,
}

/// Every graphics card with a temperature (integrated Intel graphics have none of their own).
pub fn gpu_temps(root: &Path) -> Vec<GpuTemp> {
    let mut v: Vec<GpuTemp> = fs::read_dir(root.join("sys/bus/pci/devices"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| rd(e.path().join("class")).starts_with("0x03"))
        .filter_map(|e| {
            let dev = e.path();
            let driver = fs::read_link(dev.join("driver")).ok()?.file_name()?.to_string_lossy().into_owned();
            let input = match driver.as_str() {
                "nvidia" => None,
                "i915" | "xe" => Some(intel_temp(&hwmon(&dev)?)?),
                _ => Some(hwmon(&dev)?.join("temp1_input")).filter(|p| p.exists()), // amdgpu's edge, nouveau's only one
            };
            let apu = driver == "amdgpu" && is_apu(&dev);
            (driver == "nvidia" || input.is_some()).then_some(GpuTemp { dev, input, apu })
        })
        .collect();
    v.sort_by(|a, b| a.dev.cmp(&b.dev));
    v
}

/// Updates `known` with the cards found now. One that's gone stays, unreadable, so its fans run at full speed.
pub fn keep_gpus(known: &mut Vec<GpuTemp>, found: Vec<GpuTemp>) {
    known.retain(|k| found.iter().all(|f| f.dev != k.dev));
    known.extend(found);
}

/// The hottest graphics card, °C. NaN (fans go to 100%) when there's none or a running one can't be read; a
/// powered-down card counts as cold. `nvidia` reads the card at a PCI address through NVML.
pub fn hottest_gpu(cards: &[GpuTemp], nvidia: impl Fn(&str) -> f32) -> f32 {
    let one = |c: &GpuTemp| match &c.input {
        _ if asleep(&c.dev) => 0.0,
        Some(p) => rd(p).trim().parse::<f32>().map_or(f32::NAN, |t| t / 1000.0),
        None => nvidia(&c.dev.file_name().unwrap_or_default().to_string_lossy()),
    };
    let only_apus = cards.iter().all(|c| c.apu || asleep(&c.dev));
    cards.iter().filter(|c| only_apus || !c.apu).map(one).reduce(|a, b| if a.is_nan() || b.is_nan() { f32::NAN } else { a.max(b) }).unwrap_or(f32::NAN)
}

pub fn hwmon(dev: &Path) -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dev.join("hwmon")).ok()?.flatten().map(|e| e.path()).collect();
    v.sort();
    v.into_iter().next()
}

/// Current overdrive values (None = not reported) and the range the GPU accepts for each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub power_w: Option<i64>,
    pub sclk_max: Option<i64>,
    /// Windows (ADLX) only.
    pub sclk_min: Option<i64>,
    pub mclk_max: Option<i64>,
    pub voltage_offset_mv: Option<i64>,
    pub profile: Option<i64>,
    pub zero_rpm: Option<bool>,
    pub fan_min_pwm: Option<i64>,
    pub fan_curve: Vec<[i64; 2]>,
    pub power_range: Range,
    pub sclk_range: Range,
    pub sclk_min_range: Range,
    pub mclk_range: Range,
    pub vo_range: Range,
    pub fan_min_range: Range,
    pub fan_temp_range: Range,
    pub fan_pct_range: Range,
    pub profiles: Vec<(i64, String)>,
    pub power_default: Option<i64>,
}

pub fn read_state(dev: &Path) -> State {
    let hw = hwmon(dev).unwrap_or_default();
    let od = sections(&rd(dev.join("pp_od_clk_voltage")));
    let fc = dev.join("gpu_od/fan_ctrl");
    let curve = sections(&rd(fc.join("fan_curve")));
    let minp = sections(&rd(fc.join("fan_minimum_pwm")));
    let zero = sections(&rd(fc.join("fan_zero_rpm_enable")));
    let rng = ranges(&od);
    let mut frng = ranges(&curve);
    frng.extend(ranges(&minp));
    let watts = |f: &str| rd(hw.join(f)).trim().parse::<f64>().ok().map(|v| (v / 1e6).round() as i64);
    let first = |s: &HashMap<String, Vec<String>>, k: &str| s.get(k).and_then(|l| ints(&l.join(" ")).first().copied());
    let level1 = |k: &str| od.get(k)?.iter().map(|l| ints(l)).find(|n| n.len() >= 2 && n[0] == 1).map(|n| n[1]);

    let (mut profiles, mut profile) = (Vec::new(), None);
    for line in rd(dev.join("pp_power_profile_mode")).lines() {
        let Some(body) = line.trim().strip_suffix(':') else { continue };
        let Some((idx, rest)) = body.split_once(char::is_whitespace) else { continue };
        let Ok(idx) = idx.parse::<i64>() else { continue };
        let name = rest.replace('*', "");
        let name = name.trim();
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
            continue;
        }
        if rest.contains('*') {
            profile = Some(idx);
        }
        if name != "CUSTOM" {
            profiles.push((idx, name.to_string())); // CUSTOM needs extra parameters
        }
    }
    let curve_pts = curve.get("OD_FAN_CURVE").map(Vec::as_slice).unwrap_or_default();
    State {
        power_w: watts("power1_cap"),
        sclk_max: level1("OD_SCLK"),
        sclk_min: None,
        mclk_max: level1("OD_MCLK"),
        voltage_offset_mv: first(&od, "OD_VDDGFX_OFFSET"),
        profile,
        zero_rpm: first(&zero, "FAN_ZERO_RPM_ENABLE").map(|v| v != 0),
        fan_min_pwm: first(&minp, "FAN_MINIMUM_PWM"),
        fan_curve: curve_pts.iter().map(|l| ints(l)).filter(|n| n.len() >= 3).map(|n| [n[1], n[2]]).collect(),
        power_range: watts("power1_cap_min").zip(watts("power1_cap_max")).filter(|(a, b)| a <= b),
        sclk_range: rng.get("SCLK").copied(),
        sclk_min_range: None,
        mclk_range: rng.get("MCLK").copied(),
        vo_range: rng.get("VDDGFX_OFFSET").copied(),
        fan_min_range: frng.get("MINIMUM_PWM").copied(),
        fan_temp_range: frng.get("FAN_CURVE(hotspot temp)").copied(),
        fan_pct_range: frng.get("FAN_CURVE(fan speed)").copied(),
        profiles,
        power_default: watts("power1_cap_default"),
    }
}

/// Settings that can crash the GPU if pushed too far. After a crash they're left out until the tune is applied
/// again (fans and power limit still apply), like AMD's own driver does.
pub const RISKY: [&str; 6] = ["sclk_max", "sclk_min", "mclk_max", "voltage_offset_mv", "nv_core_offset_mhz", "nv_mem_offset_mhz"];

/// The graphics card's keys in the settings file.
pub const GPU_KEYS: [&str; 9] = ["power_w", "sclk_max", "sclk_min", "mclk_max", "voltage_offset_mv", "profile", "zero_rpm", "fan_min_pwm", "fan_curve"];

/// What Windows does with the saved tune when Cinder starts (it opens at sign-in).
#[derive(Debug, PartialEq)]
pub enum Start {
    Full,
    /// Without RISKY: Windows hasn't shut down cleanly since the tune was applied.
    Safe,
    /// Same boot as the last apply (Cinder was restarted): the driver still has it, or reset it on purpose.
    Leave,
}

/// `applied`: when the full tune was last applied; `boot`: this boot; `clean_shutdown`: Windows' last clean shutdown
/// (all unix seconds). A clean shutdown since applying wins, so Windows' Fast Startup (which keeps the boot clock)
/// still gets the full tune back. `held`: an earlier start held clocks and voltage back, and the tune hasn't been
/// applied since.
pub fn start_mode(applied: Option<u64>, boot: u64, clean_shutdown: Option<u64>, held: bool) -> Start {
    match applied {
        _ if held => Start::Safe,
        None => Start::Full,
        Some(a) if clean_shutdown.is_some_and(|s| s >= a) => Start::Full,
        Some(a) if a >= boot => Start::Leave,
        Some(_) => Start::Safe,
    }
}

/// Linux: whether the helper starts without RISKY. `marker`: the boot id its last run left behind (None after a clean
/// stop); `held`: the boot id saved while clocks and voltage are held back. A boot that ended without stopping the
/// helper (a crash, hang or power cut) starts a hold. It lasts through clean shutdowns, the helper restarting after it
/// died and Set up (which writes "setup" into the held file), and ends at a clean restart in the same boot, which is
/// what Apply does.
pub fn hold_at_start(marker: Option<&str>, held: Option<&str>, boot: &str) -> bool {
    marker.is_some_and(|m| m != boot) || held.is_some_and(|h| h != boot || marker.is_some())
}

/// Writes a crash marker and waits until it's on the disk: the settings applied next may freeze the PC within seconds.
pub fn write_synced(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    f.sync_all()?;
    #[cfg(unix)] // a new file's name is only safe once its folder is synced too
    if let Some(dir) = path.parent() {
        fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// A plain JSON integer (not a bool, float or string).
pub fn int_of(v: &Value) -> Option<i64> {
    if v.is_boolean() { None } else { v.as_i64() }
}

pub fn check(errs: &mut Vec<String>, key: &str, v: &Value, rng: Range) -> Option<i64> {
    match (int_of(v), rng) {
        (Some(n), Some((lo, hi))) if lo <= n && n <= hi => Some(n),
        _ => {
            let shown: String = v.to_string().chars().take(40).collect(); // never split a UTF-8 character
            let allowed = rng.map_or("unavailable".to_string(), |(lo, hi)| format!("{lo}..{hi}"));
            errs.push(format!("{key}={shown} rejected (allowed {allowed})"));
            None
        }
    }
}

fn put(errs: &mut Vec<String>, path: &Path, text: impl std::fmt::Display) {
    if let Err(e) = fs::write(path, format!("{text}\n")) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        errs.push(format!("{name} <- {text}: {e}"));
    }
}

pub fn valid_curve(errs: &mut Vec<String>, v: &Value, st: &State) -> Option<Vec<[i64; 2]>> {
    let n = st.fan_curve.len();
    let pts = v.as_array().filter(|a| n > 0 && a.len() == n).and_then(|a| {
        a.iter()
            .map(|pt| {
                let pt = pt.as_array().filter(|p| p.len() == 2)?;
                Some([check(errs, "fan temp", &pt[0], st.fan_temp_range)?, check(errs, "fan %", &pt[1], st.fan_pct_range)?])
            })
            .collect::<Option<Vec<_>>>()
    });
    if pts.is_none() {
        errs.push(format!("fan_curve must be {n} [temp, %] pairs within range"));
    }
    pts
}

/// Apply `cfg` (missing keys -> stock). Returns the problems; empty means everything applied.
pub fn apply(dev: &Path, cfg: &Cfg) -> Vec<String> {
    let st = read_state(dev);
    let mut errs = Vec::new();
    let Some(hw) = hwmon(dev) else { return vec!["GPU has no hwmon sensors".into()] };
    let fc = dev.join("gpu_od/fan_ctrl");

    let prof_range = st.profiles.iter().map(|p| p.0).min().zip(st.profiles.iter().map(|p| p.0).max());
    let prof = cfg.get("profile").and_then(|v| check(&mut errs, "profile", v, prof_range));
    let prof = prof.filter(|p| {
        let ok = st.profiles.iter().any(|q| q.0 == *p);
        if !ok {
            errs.push(format!("profile={p} is not a selectable profile"));
        }
        ok
    });
    let level = dev.join("power_dpm_force_performance_level");
    match prof {
        Some(p) => {
            put(&mut errs, &level, "manual"); // profiles only stick in manual mode
            put(&mut errs, &dev.join("pp_power_profile_mode"), p);
        }
        None => put(&mut errs, &level, "auto"),
    }

    let power = match cfg.get("power_w") {
        None => st.power_default,
        Some(v) => check(&mut errs, "power_w", v, st.power_range),
    };
    if let Some(p) = power {
        put(&mut errs, &hw.join("power1_cap"), p * 1_000_000);
    }

    let od = dev.join("pp_od_clk_voltage");
    put(&mut errs, &od, "r");
    for (key, cmd, rng) in [("voltage_offset_mv", "vo", st.vo_range), ("sclk_max", "s 1", st.sclk_range), ("mclk_max", "m 1", st.mclk_range)] {
        if let Some(n) = cfg.get(key).and_then(|v| check(&mut errs, key, v, rng)) {
            put(&mut errs, &od, format!("{cmd} {n}"));
        }
    }
    put(&mut errs, &od, "c");

    // fan last, so nothing above overrides it
    let zf = fc.join("fan_zero_rpm_enable");
    let zero = cfg.get("zero_rpm").and_then(|v| match v {
        Value::Bool(b) => Some(*b as i64),
        _ => check(&mut errs, "zero_rpm", v, Some((0, 1))),
    });
    put(&mut errs, &zf, zero.map_or("r".to_string(), |z| z.to_string()));
    put(&mut errs, &zf, "c");
    let mf = fc.join("fan_minimum_pwm");
    let minimum = cfg.get("fan_min_pwm").and_then(|v| check(&mut errs, "fan_min_pwm", v, st.fan_min_range));
    put(&mut errs, &mf, minimum.map_or("r".to_string(), |m| m.to_string()));
    put(&mut errs, &mf, "c");
    let cf = fc.join("fan_curve");
    match cfg.get("fan_curve").map(|v| valid_curve(&mut errs, v, &st)) {
        Some(Some(pts)) => {
            for (i, [t, p]) in pts.iter().enumerate() {
                put(&mut errs, &cf, format!("{i} {t} {p}"));
            }
        }
        _ => put(&mut errs, &cf, "r"),
    }
    put(&mut errs, &cf, "c");
    errs
}

/// Settings in `cfg` the GPU no longer has (a GPU reset reverts them). Keys missing from `cfg`
/// are stock and only the power limit's stock value is known, so the rest are skipped.
pub fn drift(st: &State, cfg: &Cfg) -> Vec<&'static str> {
    let want = |k: &str| cfg.get(k).and_then(int_of);
    let differs = |k: &str, live: Option<i64>| want(k).is_some_and(|v| Some(v) != live);
    let mut out = Vec::new();
    let power = want("power_w").or(st.power_default);
    if power.is_some() && st.power_w.is_some() && power != st.power_w {
        out.push("power limit");
    }
    for (k, live, name) in [
        ("sclk_max", st.sclk_max, "core clock"),
        ("sclk_min", st.sclk_min, "minimum core clock"),
        ("mclk_max", st.mclk_max, "memory clock"),
        ("voltage_offset_mv", st.voltage_offset_mv, "voltage offset"),
        ("profile", st.profile, "power profile"),
        ("fan_min_pwm", st.fan_min_pwm, "minimum fan speed"),
    ] {
        if differs(k, live) {
            out.push(name);
        }
    }
    if cfg.get("zero_rpm").and_then(Value::as_bool).is_some_and(|z| Some(z) != st.zero_rpm) {
        out.push("zero RPM");
    }
    if let Some(curve) = cfg.get("fan_curve").and_then(Value::as_array) {
        let want: Vec<[i64; 2]> = curve
            .iter()
            .filter_map(|p| {
                let p = p.as_array()?;
                Some([int_of(p.first()?)?, int_of(p.get(1)?)?])
            })
            .collect();
        if want.len() == st.fan_curve.len() && want != st.fan_curve {
            out.push("fan curve");
        }
    }
    out
}

/// After a GPU reset put the clocks and voltage back to stock, drop them from `cfg`, so the tune guard doesn't put
/// back what most likely crashed the GPU. True if it did; applying the tune again brings them back.
/// It's only a reset once the card has shown the saved values (`live`, kept by the caller across checks), so a value
/// the card refused isn't one. Only values the card reported count: a failed read (a runtime-suspended GPU) isn't
/// one either, and Linux never reads the minimum core clock. AMD only: NVIDIA's offsets aren't read back here (the
/// guard doesn't re-apply NVIDIA settings), though a hold drops them from `cfg` with the rest of RISKY.
pub fn hold_after_reset(cfg: &mut Cfg, st: &State, live: &mut bool) -> bool {
    let read: Vec<(i64, i64)> = [("sclk_max", st.sclk_max), ("mclk_max", st.mclk_max), ("voltage_offset_mv", st.voltage_offset_mv)]
        .into_iter()
        .filter_map(|(k, got)| Some((cfg.get(k).and_then(int_of)?, got?)))
        .collect();
    if read.is_empty() {
        return false;
    }
    if read.iter().all(|(want, got)| want == got) {
        *live = true;
        return false;
    }
    if *live {
        cfg.retain(|k, _| !RISKY.contains(&k.as_str()));
    }
    *live
}

/// The user's settings JSON. Never follows a symlink at the final path, refuses non-regular files
/// and (for root) files the desktop user doesn't own. A missing file means stock.
pub fn load_config(path: &Path, owner: Option<u32>) -> Result<Cfg, String> {
    let mut open = fs::OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    // Windows, where the NVIDIA task reads it as SYSTEM: not through a link at the final path
    // (FILE_FLAG_OPEN_REPARSE_POINT), and a pipe planted in its place can't act as the reader (SECURITY_IDENTIFICATION)
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.custom_flags(0x0020_0000).security_qos_flags(0x0001_0000);
    }
    let f = match open.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Cfg::new()),
        Err(_) => return Err("tune settings can't be opened".into()),
    };
    let meta = f.metadata().map_err(|_| "tune settings unreadable")?;
    if !meta.is_file() {
        return Err("tune settings path is not a regular file".into());
    }
    #[cfg(unix)]
    {
        if owner.is_some_and(|uid| meta.uid() != uid) {
            return Err("tune settings file is not owned by the desktop user".into());
        }
        if meta.mode() & 0o002 != 0 {
            return Err("tune settings file is writable by other users".into());
        }
    }
    #[cfg(not(unix))]
    let _ = owner; // no root helper outside Linux
    let mut buf = Vec::new();
    f.take(65537).read_to_end(&mut buf).map_err(|_| "tune settings unreadable")?;
    if buf.len() > 65536 {
        return Err("tune settings file is too large".into());
    }
    match serde_json::from_slice::<Value>(&buf) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err("tune settings are not valid JSON".into()),
    }
}

/// Motherboard Super I/O fan controller (nct6775 family), if its driver is loaded.
pub fn case_fan_hwmon() -> Option<PathBuf> {
    hwmons().into_iter().find(|h| rd(h.join("name")).starts_with("nct67"))
}

// ---- processor ----

/// CPU power limits the app offers and the helper accepts, in watts.
pub const CPU_POWER: (i64, i64) = (25, 300);
/// intel_pstate energy/performance preferences, fastest first.
pub const EPPS: [&str; 4] = ["performance", "balance_performance", "balance_power", "power"];
const CPU_KEYS: [&str; 6] = ["cpu_pl1_w", "cpu_pl2_w", "cpu_p_max_mhz", "cpu_e_max_mhz", "cpu_turbo", "cpu_epp"];

/// One kind of core (P-cores, E-cores, or every core on a non-hybrid CPU). Clocks in MHz.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuGroup {
    pub cpus: Vec<usize>,
    pub range: (i64, i64),
    pub base: Option<i64>,
    pub max: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuState {
    pub pl1_uw: Option<i64>,
    pub pl2_uw: Option<i64>,
    /// The package's rated power (RAPL long-term max), in watts.
    pub tdp_w: Option<i64>,
    pub turbo: Option<bool>,
    pub epp: Option<String>,
    pub epps: Vec<String>,
    /// P-cores first, then E-cores.
    pub groups: Vec<CpuGroup>,
}

/// What the BIOS set, recorded once per boot so removing a setting puts it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuStock {
    pub pl1_uw: Option<i64>,
    pub pl2_uw: Option<i64>,
    pub turbo: Option<bool>,
    pub epp: Option<String>,
}

impl CpuState {
    pub fn stock(&self) -> CpuStock {
        CpuStock { pl1_uw: self.pl1_uw, pl2_uw: self.pl2_uw, turbo: self.turbo, epp: self.epp.clone() }
    }
}

/// "0-15,18" -> [0, 1, ..., 15, 18]
pub fn cpulist(s: &str) -> Vec<usize> {
    s.split(',')
        .filter_map(|part| {
            let (a, b) = part.split_once('-').unwrap_or((part, part));
            Some(a.trim().parse::<usize>().ok()?..=b.trim().parse::<usize>().ok()?)
        })
        .flatten()
        .collect()
}

fn cpufreq(root: &Path, cpu: usize) -> PathBuf {
    root.join(format!("sys/devices/system/cpu/cpu{cpu}/cpufreq"))
}

fn rapl_zone(root: &Path) -> Option<PathBuf> {
    let z = root.join("sys/class/powercap/intel-rapl:0");
    rd(z.join("name")).starts_with("package").then_some(z)
}

/// The turbo switch: intel_pstate's own (1 = off), or the kernel's boost file (1 = on: AMD, and Intel without intel_pstate).
fn turbo_file(root: &Path) -> Option<(PathBuf, bool)> {
    let cpu = root.join("sys/devices/system/cpu");
    [(cpu.join("intel_pstate/no_turbo"), false), (cpu.join("cpufreq/boost"), true)].into_iter().find(|f| f.0.exists())
}

/// `root` is "/" except in tests.
pub fn read_cpu(root: &Path) -> CpuState {
    let int = |p: PathBuf| rd(p).trim().parse::<i64>().ok();
    let (p, e) = (cpulist(rd(root.join("sys/devices/cpu_core/cpus")).trim()), cpulist(rd(root.join("sys/devices/cpu_atom/cpus")).trim()));
    let all = cpulist(rd(root.join("sys/devices/system/cpu/online")).trim());
    let groups = if p.is_empty() { vec![all] } else { vec![p, e] };
    let groups = groups
        .into_iter()
        .filter_map(|cpus| {
            // the group's fastest core: favoured cores can clock higher than the rest
            let f = cpufreq(root, *cpus.iter().rev().max_by_key(|&&c| int(cpufreq(root, c).join("cpuinfo_max_freq")))?);
            let mhz = |n: &str| int(f.join(n)).map(|k| k / 1000);
            Some(CpuGroup { range: (mhz("cpuinfo_min_freq")?, mhz("cpuinfo_max_freq")?), base: mhz("base_frequency"), max: mhz("scaling_max_freq"), cpus })
        })
        .collect::<Vec<_>>();
    let zone = rapl_zone(root);
    let first = groups.first().and_then(|g| g.cpus.first()).map(|&c| cpufreq(root, c));
    let epp = first.as_ref().map(|f| rd(f.join("energy_performance_preference")).trim().to_string()).filter(|e| !e.is_empty());
    CpuState {
        pl1_uw: zone.as_ref().and_then(|z| int(z.join("constraint_0_power_limit_uw"))),
        pl2_uw: zone.as_ref().and_then(|z| int(z.join("constraint_1_power_limit_uw"))),
        tdp_w: zone.as_ref().and_then(|z| int(z.join("constraint_0_max_power_uw"))).filter(|w| *w > 0).map(|w| w / 1_000_000),
        turbo: turbo_file(root).and_then(|(f, on)| Some((int(f)? != 0) == on)),
        epps: first.map(|f| rd(f.join("energy_performance_available_preferences")).split_whitespace().filter(|e| EPPS.contains(e)).map(String::from).collect()).unwrap_or_default(),
        epp,
        groups,
    }
}

/// The wanted max clock for group `i` (None = stock, the group's top clock), clamped to what the kernel allows now.
fn want_mhz(errs: &mut Vec<String>, cfg: &Cfg, i: usize, g: &CpuGroup) -> Option<i64> {
    match cfg.get(["cpu_p_max_mhz", "cpu_e_max_mhz"][i]) {
        None => Some(g.range.1),
        // turbo off lowers cpuinfo_max_freq, so accept any sane clock and let the current range clamp it
        Some(v) => check(errs, ["cpu_p_max_mhz", "cpu_e_max_mhz"][i], v, Some((400, 7000))).map(|m| m.clamp(g.range.0, g.range.1)),
    }
}

fn want_epp(errs: &mut Vec<String>, cfg: &Cfg, st: &CpuState) -> Option<String> {
    let v = cfg.get("cpu_epp")?;
    let e = v.as_str().filter(|e| EPPS.contains(e) && st.epps.iter().any(|a| a == e)).map(String::from);
    if e.is_none() {
        errs.push(format!("cpu_epp={} rejected", v.to_string().chars().take(40).collect::<String>()));
    }
    e
}

/// Apply the CPU part of `cfg`; missing keys go back to `stock`. Returns the problems.
pub fn apply_cpu(root: &Path, cfg: &Cfg, stock: &CpuStock) -> Vec<String> {
    let mut errs = Vec::new();
    // turbo first: it moves the clock limits below
    let turbo = match cfg.get("cpu_turbo") {
        None => stock.turbo,
        Some(Value::Bool(b)) => Some(*b),
        Some(v) => check(&mut errs, "cpu_turbo", v, Some((0, 1))).map(|n| n != 0),
    };
    let st = read_cpu(root);
    if let Some(t) = turbo
        && st.turbo.is_some_and(|now| now != t)
        && let Some((f, on)) = turbo_file(root)
    {
        put(&mut errs, &f, i64::from(t == on));
    }
    let st = read_cpu(root);
    // AMD processors have the energy counter without the limits
    match rapl_zone(root).filter(|z| z.join("constraint_0_power_limit_uw").exists()) {
        Some(z) => {
            for (key, c, stock_uw) in [("cpu_pl1_w", 0, stock.pl1_uw), ("cpu_pl2_w", 1, stock.pl2_uw)] {
                let want = match cfg.get(key) {
                    None => stock_uw,
                    Some(v) => check(&mut errs, key, v, Some(CPU_POWER)).map(|w| w * 1_000_000),
                };
                let f = z.join(format!("constraint_{c}_power_limit_uw"));
                if let Some(w) = want
                    && rd(&f).trim().parse::<i64>().ok() != Some(w)
                {
                    put(&mut errs, &f, w);
                }
            }
        }
        None if cfg.contains_key("cpu_pl1_w") || cfg.contains_key("cpu_pl2_w") => errs.push("no CPU power limit control (RAPL) found".into()),
        None => {}
    }
    for (i, g) in st.groups.iter().enumerate().take(2) {
        if let Some(mhz) = want_mhz(&mut errs, cfg, i, g) {
            for &c in &g.cpus {
                let f = cpufreq(root, c);
                let khz = |n: &str| rd(f.join(n)).trim().parse::<i64>().ok();
                let want = (mhz * 1000).min(khz("cpuinfo_max_freq").unwrap_or(i64::MAX)); // this core's own top
                if khz("scaling_max_freq") != Some(want) {
                    put(&mut errs, &f.join("scaling_max_freq"), want);
                }
            }
        }
    }
    let epp = if cfg.contains_key("cpu_epp") { want_epp(&mut errs, cfg, &st) } else { stock.epp.clone().filter(|e| EPPS.contains(&e.as_str())) };
    if let Some(e) = epp {
        for c in st.groups.iter().flat_map(|g| &g.cpus) {
            let f = cpufreq(root, *c).join("energy_performance_preference");
            if rd(&f).trim() != e {
                put(&mut errs, &f, &e);
            }
        }
    }
    errs
}

/// CPU settings in `cfg` the CPU no longer has (a resume from sleep can reset power limits).
pub fn cpu_drift(st: &CpuState, cfg: &Cfg) -> Vec<&'static str> {
    let mut out = Vec::new();
    if cfg.get("cpu_turbo").and_then(Value::as_bool).is_some_and(|t| st.turbo.is_some_and(|now| now != t)) {
        out.push("turbo");
    }
    let w = |k: &str| cfg.get(k).and_then(int_of).filter(|w| (CPU_POWER.0..=CPU_POWER.1).contains(w)).map(|w| w * 1_000_000);
    if w("cpu_pl1_w").is_some_and(|w| st.pl1_uw != Some(w)) || w("cpu_pl2_w").is_some_and(|w| st.pl2_uw != Some(w)) {
        out.push("CPU power limits");
    }
    let mut errs = Vec::new();
    if st.groups.iter().enumerate().take(2).any(|(i, g)| cfg.contains_key(["cpu_p_max_mhz", "cpu_e_max_mhz"][i]) && want_mhz(&mut errs, cfg, i, g).is_some_and(|m| g.max != Some(m))) {
        out.push("CPU clocks");
    }
    if want_epp(&mut errs, cfg, st).is_some_and(|e| st.epp.as_ref() != Some(&e)) {
        out.push("energy preference");
    }
    out
}

/// True when `cfg` sets anything on the CPU.
pub fn has_cpu(cfg: &Cfg) -> bool {
    CPU_KEYS.iter().any(|k| cfg.contains_key(*k))
}

// ---- case fans ----

/// Temperature a case-fan curve follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Src {
    Cpu,
    Gpu,
    /// Whichever asks for more speed.
    Both,
}

impl Src {
    pub const ALL: [Src; 3] = [Src::Cpu, Src::Gpu, Src::Both];
    pub fn key(self) -> &'static str {
        match self {
            Src::Cpu => "cpu",
            Src::Gpu => "gpu",
            Src::Both => "both",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FanRule {
    Fixed(i64),
    Curve(Src, Vec<[i64; 2]>),
}

/// Case-fan header number -> rule. Headers left out stay on the motherboard's own curve.
pub type FanRules = std::collections::BTreeMap<u8, FanRule>;

/// Case-fan curve temperatures the app offers and the helper accepts.
pub const FAN_TEMP: (i64, i64) = (20, 100);
/// Above either temperature every custom fan runs flat out, whatever its rule says.
pub const FAN_PANIC_C: (f32, f32) = (90.0, 90.0); // CPU package, GPU edge
/// % per second a fan on a custom curve may slow down, so it doesn't pulse (it speeds up at once).
pub const EASE_DOWN: i64 = 3;

/// Fan speed the curve gives at `c` degrees (flat beyond its first and last points).
pub fn curve_at(pts: &[[i64; 2]], c: f32) -> f32 {
    let (Some(first), Some(last)) = (pts.first(), pts.last()) else { return 0.0 };
    if c <= first[0] as f32 {
        return first[1] as f32;
    }
    for w in pts.windows(2) {
        let ([t0, p0], [t1, p1]) = (w[0], w[1]);
        if c <= t1 as f32 {
            let k = if t1 > t0 { (c - t0 as f32) / (t1 - t0) as f32 } else { 1.0 };
            return p0 as f32 + k * (p1 - p0) as f32;
        }
    }
    last[1] as f32
}

impl FanRule {
    /// Percent this rule asks for. An unreadable temperature it depends on means 100%.
    pub fn pct(&self, cpu: f32, gpu: f32) -> i64 {
        let at = |pts: &[[i64; 2]], t: f32| if t.is_finite() { curve_at(pts, t).round() as i64 } else { 100 };
        match self {
            FanRule::Fixed(p) => *p,
            FanRule::Curve(Src::Cpu, pts) => at(pts, cpu),
            FanRule::Curve(Src::Gpu, pts) => at(pts, gpu),
            FanRule::Curve(Src::Both, pts) => at(pts, cpu).max(at(pts, gpu)),
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            FanRule::Fixed(p) => serde_json::json!({"mode": "fixed", "pct": p}),
            FanRule::Curve(s, pts) => serde_json::json!({"mode": "curve", "source": s.key(), "points": pts}),
        }
    }
}

fn pct_of(v: &Value) -> Option<i64> {
    int_of(v).filter(|p| (0..=100).contains(p))
}

/// A fan curve: 2 to 8 [°C, %] points, temperatures rising within FAN_TEMP, speeds 0-100.
pub fn curve_points(v: &Value) -> Option<Vec<[i64; 2]>> {
    let pts = v.as_array().filter(|a| (2..=8).contains(&a.len()))?;
    let pts = pts
        .iter()
        .map(|p| {
            let p = p.as_array().filter(|p| p.len() == 2)?;
            Some([int_of(&p[0]).filter(|t| (FAN_TEMP.0..=FAN_TEMP.1).contains(t))?, pct_of(&p[1])?])
        })
        .collect::<Option<Vec<_>>>()?;
    pts.windows(2).all(|w| w[0][0] < w[1][0]).then_some(pts)
}

fn fan_rule(v: &Value) -> Option<FanRule> {
    match v.get("mode")?.as_str()? {
        "fixed" => Some(FanRule::Fixed(pct_of(v.get("pct")?)?)),
        "curve" => {
            let src = Src::ALL.into_iter().find(|s| v.get("source").and_then(Value::as_str) == Some(s.key()))?;
            Some(FanRule::Curve(src, curve_points(v.get("points")?)?))
        }
        _ => None,
    }
}

/// The case-fan rules in `cfg`; anything invalid is dropped (that fan stays on the motherboard) and reported.
/// Older settings had one header boosted to 100% while the GPU was hot; that becomes a curve on the hotter of CPU
/// and GPU that reaches 100% at the same temperature.
pub fn fan_rules(cfg: &Cfg, errs: &mut Vec<String>) -> FanRules {
    let mut out = FanRules::new();
    match cfg.get("case_fans") {
        Some(Value::Object(m)) => {
            for (k, v) in m {
                match (k.parse::<u8>().ok().filter(|n| (1..=9).contains(n)), fan_rule(v)) {
                    (Some(n), Some(r)) => {
                        out.insert(n, r);
                    }
                    _ => errs.push(format!("case fan {} rejected", k.chars().take(8).collect::<String>())),
                }
            }
        }
        Some(_) => errs.push("case_fans must be an object".into()),
        None => {
            if let Some(n) = cfg.get("case_fan_header").and_then(int_of).filter(|n| (1..=9).contains(n)) {
                let on = cfg.get("case_fan_above_c").and_then(int_of).filter(|t| (51..=99).contains(t)).unwrap_or(60);
                out.insert(n as u8, FanRule::Curve(Src::Both, vec![[30, 33], [45, 40], [on - 5, 55], [on, 100], [100, 100]]));
            }
        }
    }
    out
}

/// CPU package temperature input (Intel coretemp, AMD k10temp or zenpower). Tdie before Tctl: some Ryzens add a
/// fixed offset to Tctl for their own fan control.
pub fn cpu_temp_input() -> Option<PathBuf> {
    let hw = hwmons().into_iter().find(|h| matches!(rd(h.join("name")).trim(), "coretemp" | "k10temp" | "zenpower"))?;
    let labels: Vec<(String, String)> = fs::read_dir(&hw).ok()?.flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        Some((rd(e.path()).trim().to_string(), name.strip_suffix("_label")?.to_string()))
    }).collect();
    let input = ["Package id 0", "Tdie", "Tctl"].iter().find_map(|want| labels.iter().find(|(l, _)| l == want)).map(|(_, b)| hw.join(format!("{b}_input")));
    input.or_else(|| Some(hw.join("temp1_input")))
}

// ---- NVIDIA (alpha) ----
// Opt-in: the helper ignores these keys unless "nvidia_alpha" is true, and "nv_pci" names the card. Missing keys
// mean stock. Values come from a user-writable file, so each is clamped into the range the driver reports.

/// The NVIDIA card's keys in the settings file.
pub const NV_KEYS: [&str; 4] = ["nv_power_w", "nv_core_offset_mhz", "nv_mem_offset_mhz", "nv_fan_curve"];

/// The user turned on NVIDIA tuning (alpha) when the tune was last applied.
pub fn nv_on(cfg: &Cfg) -> bool {
    cfg.get("nvidia_alpha").and_then(Value::as_bool) == Some(true)
}

/// True when `cfg` changes the graphics card (AMD keys, or NVIDIA ones while NVIDIA tuning is on).
pub fn has_gpu(cfg: &Cfg) -> bool {
    GPU_KEYS.iter().any(|k| cfg.contains_key(*k)) || (nv_on(cfg) && NV_KEYS.iter().any(|k| cfg.contains_key(*k)))
}

/// The tune was saved with an NVIDIA card and has nothing for an AMD one.
pub fn nv_only(cfg: &Cfg) -> bool {
    cfg.contains_key("nv_pci") && !GPU_KEYS.iter().any(|k| cfg.contains_key(*k))
}

/// Whether the helper waits for an AMD card's driver at start: when the tune or a case fan uses that card, or there is
/// one (`present`) and the tune isn't for an NVIDIA card alone.
pub fn wait_for_amd(cfg: &Cfg, present: bool) -> bool {
    let fans = fan_rules(cfg, &mut Vec::new()).values().any(|r| matches!(r, FanRule::Curve(Src::Gpu | Src::Both, _)));
    GPU_KEYS.iter().any(|k| cfg.contains_key(*k)) || (present && (fans || !nv_only(cfg)))
}

/// The helper's (and the Windows task's) words for a tune made for another card.
pub const NV_OTHER_CARD: &str = "the card in that slot isn't the one this tune was made for, so nothing changed. Open Tuning to tune this card.";

/// The card with model `id` is the one the tune was saved for ("nv_id"; tunes from before beta.19 have none and
/// pass). A tune must not follow its PCI address onto a card swapped into the slot.
pub fn nv_same_card(cfg: &Cfg, id: &str) -> bool {
    cfg.get("nv_id").and_then(Value::as_str).is_none_or(|want| want == id)
}

/// The saved NVIDIA settings belong to another card than `st` (the one shown): a second NVIDIA card, or one that
/// was swapped. The app then leaves them alone instead of moving them to the shown card.
pub fn nv_other_card(cfg: &Cfg, st: &NvState) -> bool {
    NV_KEYS.iter().any(|k| cfg.contains_key(*k)) && cfg.get("nv_pci").and_then(Value::as_str).is_some_and(|p| !p.eq_ignore_ascii_case(&st.pci) || !nv_same_card(cfg, &st.id))
}

/// An NVIDIA card's controls now and their ranges (None = the driver doesn't offer it). Watts, MHz, %.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NvState {
    /// PCI address, Linux style ("0000:01:00.0").
    pub pci: String,
    /// The card's model (`Nvml::pci_ids`); empty when it can't be read.
    pub id: String,
    pub power_w: Option<i64>,
    pub power_range: Range,
    pub power_default: Option<i64>,
    pub core_offset: Option<i64>,
    pub core_range: Range,
    pub mem_offset: Option<i64>,
    pub mem_range: Range,
    pub fan_range: Range,
    pub fans: u32,
}

/// Reading needs no root (or administrator).
pub fn nv_state(nv: &Nvml, d: Device, pci: &str) -> NvState {
    let (p, core, mem, fan) = (nv.power_limits(d), nv.offset(d, false), nv.offset(d, true), nv.fan_range(d));
    NvState {
        pci: pci.to_string(),
        id: nv.pci_ids(d).unwrap_or_default(),
        power_w: p.map(|p| p.0),
        power_range: p.map(|p| p.1),
        power_default: p.map(|p| p.2),
        // a reading outside the range is the driver misreporting (negative offsets): unknown
        core_offset: core.map(|c| c.0).filter(|n| core.is_some_and(|c| (c.1.0..=c.1.1).contains(n))),
        core_range: core.map(|c| c.1),
        mem_offset: mem.map(|m| m.0).filter(|n| mem.is_some_and(|m| (m.1.0..=m.1.1).contains(n))),
        mem_range: mem.map(|m| m.1),
        fan_range: fan.map(|f| f.0),
        fans: fan.map_or(0, |f| f.1),
    }
}

/// What `cfg` asks of the card, clamped into its ranges: power limit, core offset, memory offset. Each is None when
/// the card already has it or the driver doesn't offer it; a value that isn't a whole number is reported and skipped.
pub fn nv_plan(st: &NvState, cfg: &Cfg, errs: &mut Vec<String>) -> [Option<i64>; 3] {
    let mut want = |key: &str, rng: Range, stock: Option<i64>, now: Option<i64>| {
        let (lo, hi) = match (cfg.get(key), rng) {
            (None, None) => return None,
            (Some(_), None) => {
                errs.push(format!("{key}: this card's driver doesn't offer it"));
                return None;
            }
            (_, Some(r)) => r,
        };
        let v = match cfg.get(key) {
            None => stock?,
            Some(v) => match int_of(v) {
                Some(n) => n,
                None => {
                    errs.push(format!("{key}={} rejected (not a whole number)", v.to_string().chars().take(40).collect::<String>()));
                    return None;
                }
            },
        };
        Some(v.clamp(lo, hi)).filter(|v| Some(*v) != now)
    };
    [
        want("nv_power_w", st.power_range, st.power_default, st.power_w),
        want("nv_core_offset_mhz", st.core_range, Some(0), st.core_offset),
        want("nv_mem_offset_mhz", st.mem_range, Some(0), st.mem_offset),
    ]
}

/// The NVIDIA settings in `cfg` the card doesn't have now.
pub fn nv_drift(st: &NvState, cfg: &Cfg) -> Vec<&'static str> {
    let plan = nv_plan(st, cfg, &mut Vec::new());
    // a value the driver can't report (Apply still writes it) isn't known to have drifted
    let known = [st.power_w, st.core_offset, st.mem_offset];
    ["power limit", "core clock offset", "memory clock offset"].into_iter().zip(plan).zip(known).filter(|((_, p), now)| p.is_some() && now.is_some()).map(|((n, _), _)| n).collect()
}

/// Set the card's power limit and clock offsets from `cfg` (needs root, or an administrator on Windows). Returns the
/// problems. The fan curve runs separately, a step a second (`nv_fan_step`).
pub fn nv_apply(nv: &Nvml, d: Device, cfg: &Cfg) -> Vec<String> {
    let mut errs = Vec::new();
    let [power, core, mem] = nv_plan(&nv_state(nv, d, ""), cfg, &mut errs);
    let done = [power.map(|w| nv.set_power_limit(d, w)), core.map(|o| nv.set_offset(d, false, o)), mem.map(|o| nv.set_offset(d, true, o))];
    errs.extend(done.into_iter().flatten().filter_map(Result::err));
    errs
}

/// The fan curve in `cfg`, if there is a usable one.
pub fn nv_fan_curve(cfg: &Cfg, st: &NvState, errs: &mut Vec<String>) -> Option<Vec<[i64; 2]>> {
    let v = cfg.get("nv_fan_curve")?;
    if st.fan_range.is_none() {
        errs.push("nv_fan_curve: this card's driver doesn't offer fan control".into());
        return None;
    }
    let pts = curve_points(v);
    if pts.is_none() {
        errs.push("nv_fan_curve must be 2 to 8 [temp, %] pairs with rising temperatures".into());
    }
    pts
}

/// Fan speed for `temp` on `curve` within the card's `range`: flat out at the panic temperature or with no reading;
/// it rises at once but falls at most EASE_DOWN a step from `prev`, so it doesn't hunt.
pub fn nv_fan_pct(curve: &[[i64; 2]], (lo, hi): (i64, i64), temp: f32, prev: Option<i64>) -> i64 {
    let want = if !temp.is_finite() || temp >= FAN_PANIC_C.1 { 100 } else { curve_at(curve, temp).round() as i64 };
    prev.map_or(want, |p| want.max(p - EASE_DOWN)).clamp(lo, hi.max(lo))
}

/// Hand the fans back to the card's own control: with no curve, when the curve stops, and after a driver error.
pub fn nv_release_fans(nv: &Nvml, d: Device) {
    if let Some((_, fans)) = nv.fan_range(d) {
        let _ = nv.auto_fans(d, fans);
    }
}

/// How many failed fan steps in a row (one a second) end the curve.
pub const NV_FAN_TRIES: u32 = 30;

/// What the caller of `nv_fan_step` does after `fails` failed steps in a row; `back`: the hand-back worked this time.
#[derive(Debug, PartialEq)]
pub enum FanFail {
    /// Try the step again next second (the driver may be resetting).
    Retry,
    /// The driver keeps refusing the speed but took its fans back: stop the curve.
    Stop,
    /// Nothing gets through to the driver: it needs a fresh start (a new process on Windows).
    Dead,
}

pub fn nv_fan_fail(fails: u32, back: bool) -> FanFail {
    match (fails >= NV_FAN_TRIES, back) {
        (false, _) => FanFail::Retry,
        (true, true) => FanFail::Stop,
        (true, false) => FanFail::Dead,
    }
}

/// The status line for a failed fan step.
pub fn nv_fan_fail_text(e: &str, back: bool) -> String {
    format!("{e}; {}, trying again", if back { "fans handed back to the card" } else { "the card didn't take its fans back either" })
}

/// One step of the fan curve, once a second: every fan to the speed for the card's temperature now. Returns the
/// speed set (`prev` when nothing changed). On an error the caller hands the fans back with the fan count it has
/// (`Nvml::auto_fans(d, st.fans)`: reading the count again would fail with the driver) and follows `nv_fan_fail`.
pub fn nv_fan_step(nv: &Nvml, d: Device, curve: &[[i64; 2]], st: &NvState, prev: Option<i64>) -> Result<Option<i64>, String> {
    let Some(range) = st.fan_range else { return Ok(prev) };
    let want = nv_fan_pct(curve, range, nv.temp(d), prev);
    if prev == Some(want) {
        return Ok(prev);
    }
    nv.set_fans(d, st.fans, want).map(|()| Some(want))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FILES: &[(&str, &str)] = &[
        ("pp_od_clk_voltage", "OD_SCLK:\n0: 500Mhz\n1: 3160Mhz\nOD_MCLK:\n0: 97Mhz\n1: 1250MHz\nOD_RANGE:\nSCLK:     500Mhz       5000Mhz\nMCLK:      97Mhz       1500Mhz\nVDDGFX_OFFSET:    -450mv          0mv\nOD_VDDGFX_OFFSET:\n-75mV\n"),
        ("pp_power_profile_mode", "PROFILE_INDEX(NAME) CLOCK_TYPE(NAME) FPS\n 0 BOOTUP_DEFAULT :\n                    0(       GFXCLK)     0     5\n 1 3D_FULL_SCREEN*:\n 2   POWER_SAVING :\n 6         CUSTOM :\n"),
        ("power_dpm_force_performance_level", "manual\n"),
        ("hwmon/hwmon9/power1_cap", "460000000\n"),
        ("hwmon/hwmon9/power1_cap_min", "360000000\n"),
        ("hwmon/hwmon9/power1_cap_max", "460000000\n"),
        ("hwmon/hwmon9/power1_cap_default", "400000000\n"),
        ("gpu_od/fan_ctrl/fan_curve", "OD_FAN_CURVE:\n0: 40C 20%\n1: 60C 35%\n2: 75C 55%\n3: 85C 100%\n4: 95C 100%\nOD_RANGE:\nFAN_CURVE(hotspot temp): 25C 100C\nFAN_CURVE(fan speed): 16% 100%\n"),
        ("gpu_od/fan_ctrl/fan_minimum_pwm", "FAN_MINIMUM_PWM:\n20\nOD_RANGE:\nMINIMUM_PWM: 16 100\n"),
        ("gpu_od/fan_ctrl/fan_zero_rpm_enable", "FAN_ZERO_RPM_ENABLE:\n0\nOD_RANGE:\nZERO_RPM_ENABLE: 0 1\n"),
    ];

    fn fake_gpu(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for (rel, text) in FILES {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        d
    }

    fn cap(d: &Path) -> String {
        rd(d.join("hwmon/hwmon9/power1_cap")).trim().to_string()
    }

    fn obj(v: Value) -> Cfg {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn parses_state() {
        let st = read_state(&fake_gpu("parse"));
        assert_eq!((st.power_w, st.sclk_max, st.mclk_max, st.voltage_offset_mv), (Some(460), Some(3160), Some(1250), Some(-75)));
        assert_eq!((st.profile, st.zero_rpm, st.fan_min_pwm), (Some(1), Some(false), Some(20)));
        assert_eq!(st.fan_curve, vec![[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]]);
        assert_eq!((st.vo_range, st.fan_temp_range, st.power_range), (Some((-450, 0)), Some((25, 100)), Some((360, 460))));
        let names: Vec<&str> = st.profiles.iter().map(|p| p.1.as_str()).collect();
        assert_eq!(names, ["BOOTUP_DEFAULT", "3D_FULL_SCREEN", "POWER_SAVING"]);
        assert_eq!(ints("VDDGFX_OFFSET:    -450mv          0mv"), vec![-450, 0]);
    }

    #[test]
    fn applies_valid_and_stock() {
        let d = fake_gpu("valid");
        let cfg = obj(json!({"power_w": 460, "sclk_max": 3160, "mclk_max": 1250, "voltage_offset_mv": -75, "profile": 1,
                             "zero_rpm": false, "fan_min_pwm": 20, "fan_curve": [[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]]}));
        assert_eq!(apply(&d, &cfg), Vec::<String>::new());
        assert_eq!(cap(&d), "460000000");
        let d = fake_gpu("stock");
        assert_eq!(apply(&d, &Cfg::new()), Vec::<String>::new());
        assert_eq!(cap(&d), "400000000"); // empty config = stock
    }

    #[test]
    fn rejects_bad_values() {
        let d = fake_gpu("bad");
        let bad = obj(json!({"power_w": 9999, "sclk_max": "3000; rm -rf /", "mclk_max": 1.5, "voltage_offset_mv": 50, "profile": 6,
                             "zero_rpm": 2, "fan_min_pwm": 5, "fan_curve": [[40, 20]]}));
        let errs = apply(&d, &bad);
        assert_eq!(errs.len(), 8, "{errs:?}"); // every bad value rejected...
        assert_eq!(cap(&d), "460000000"); // ...and nothing out of range written
    }

    #[test]
    fn detects_drift() {
        let st = read_state(&fake_gpu("drift"));
        let same = obj(json!({"power_w": 460, "fan_curve": [[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]], "zero_rpm": false}));
        assert!(drift(&st, &same).is_empty());
        let other = obj(json!({"sclk_max": 2800, "fan_curve": [[40, 30], [60, 35], [75, 55], [85, 100], [95, 100]]}));
        assert_eq!(drift(&st, &other), vec!["power limit", "core clock", "fan curve"]); // missing power_w = stock 400
    }

    #[test]
    fn guard_holds_clocks_and_voltage_after_a_gpu_reset() {
        let tuned = obj(json!({"power_w": 430, "sclk_max": 2800, "sclk_min": 500, "mclk_max": 1300, "voltage_offset_mv": -100}));
        let live = State { power_w: Some(430), sclk_max: Some(2800), mclk_max: Some(1300), voltage_offset_mv: Some(-100), ..Default::default() };
        // after a reset the card is back at its boot clocks and voltage, and keeps the power limit
        let reset = State { sclk_max: Some(3160), mclk_max: Some(1250), voltage_offset_mv: Some(0), ..live.clone() };
        let (mut cfg, mut seen) = (tuned.clone(), false);
        // not resets: stock values before the card ever showed the tune (it refused a value), a failed read (all None)
        // before or after, the tune itself, and the minimum core clock, which Linux never reads
        for st in [&reset, &State::default(), &live, &State::default()] {
            assert!(!hold_after_reset(&mut cfg, st, &mut seen));
            assert_eq!(cfg, tuned);
        }
        assert!(seen);
        assert!(hold_after_reset(&mut cfg, &reset, &mut seen));
        assert_eq!(cfg, obj(json!({"power_w": 430})));
        assert!(drift(&reset, &cfg).is_empty()); // so the guard puts nothing back
    }

    #[test]
    fn fan_rules_parse_and_reject() {
        let mut errs = Vec::new();
        let cfg = obj(json!({"case_fans": {
            "2": {"mode": "curve", "source": "both", "points": [[30, 30], [60, 100]]},
            "1": {"mode": "fixed", "pct": 40},
            "3": {"mode": "fixed", "pct": 140},
            "4": {"mode": "curve", "source": "gpu", "points": [[60, 30], [50, 100]]},
            "5": {"mode": "curve", "source": "../x", "points": [[30, 30], [60, 100]]},
            "../../pwm1": {"mode": "fixed", "pct": 40},
            "0": {"mode": "fixed", "pct": 40}
        }}));
        let r = fan_rules(&cfg, &mut errs);
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(r[&1], FanRule::Fixed(40));
        assert_eq!(errs.len(), 5, "{errs:?}");
        // the old one-header boost becomes a curve on the hotter of CPU and GPU
        let old = fan_rules(&obj(json!({"case_fan_header": 2, "case_fan_above_c": 60})), &mut errs);
        assert_eq!(old[&2], FanRule::Curve(Src::Both, vec![[30, 33], [45, 40], [55, 55], [60, 100], [100, 100]]));
    }

    #[test]
    fn curve_interpolates() {
        let pts = [[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]];
        assert_eq!(curve_at(&pts, 30.0), 20.0);
        assert_eq!(curve_at(&pts, 50.0), 27.5);
        assert_eq!(curve_at(&pts, 80.0), 77.5);
        assert_eq!(curve_at(&pts, 99.0), 100.0);
        assert_eq!(curve_at(&[], 50.0), 0.0);
    }

    #[test]
    fn fan_rule_speeds() {
        let c = FanRule::Curve(Src::Both, vec![[30, 20], [60, 100]]);
        assert_eq!(c.pct(30.0, 45.0), 60); // GPU is the hotter one here
        assert_eq!(c.pct(70.0, 20.0), 100);
        assert_eq!(c.pct(30.0, f32::NAN), 100); // unreadable sensor: full speed
        assert_eq!(FanRule::Curve(Src::Cpu, vec![[30, 20], [60, 100]]).pct(30.0, f32::NAN), 20);
        assert_eq!(FanRule::Fixed(35).pct(f32::NAN, f32::NAN), 35);
        assert_eq!(fan_rule(&c.to_value()), Some(c));
    }

    #[cfg(unix)]
    fn fake_cpu(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-cpu-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let mut files = vec![
            ("sys/devices/cpu_core/cpus".to_string(), "0-1\n".to_string()),
            ("sys/devices/cpu_atom/cpus".into(), "2\n".into()),
            ("sys/devices/system/cpu/intel_pstate/no_turbo".into(), "0\n".into()),
            ("sys/class/powercap/intel-rapl:0/name".into(), "package-0\n".into()),
            ("sys/class/powercap/intel-rapl:0/constraint_0_power_limit_uw".into(), "4095000000\n".into()),
            ("sys/class/powercap/intel-rapl:0/constraint_1_power_limit_uw".into(), "4095000000\n".into()),
            ("sys/class/powercap/intel-rapl:0/constraint_0_max_power_uw".into(), "125000000\n".into()),
        ];
        for (c, max) in [(0, 5100000), (1, 5100000), (2, 3900000)] {
            let f = format!("sys/devices/system/cpu/cpu{c}/cpufreq/");
            files.push((f.clone() + "cpuinfo_min_freq", "800000\n".into()));
            files.push((f.clone() + "cpuinfo_max_freq", format!("{max}\n")));
            files.push((f.clone() + "scaling_max_freq", format!("{max}\n")));
            files.push((f.clone() + "energy_performance_preference", "balance_performance\n".into()));
            files.push((f + "energy_performance_available_preferences", "default performance balance_performance balance_power power \n".into()));
        }
        for (rel, text) in files {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        d
    }

    #[cfg(unix)] // the fake sysfs has "intel-rapl:0", which Windows can't name a folder; tuning is Linux-only
    #[test]
    fn cpu_tune_applies_validates_and_restores() {
        let d = fake_cpu("apply");
        let st = read_cpu(&d);
        assert_eq!(st.groups.len(), 2);
        assert_eq!((st.groups[0].cpus.clone(), st.groups[1].range, st.tdp_w), (vec![0, 1], (800, 3900), Some(125)));
        let stock = st.stock();
        let cfg = obj(json!({"cpu_pl1_w": 125, "cpu_pl2_w": 190, "cpu_p_max_mhz": 4700, "cpu_e_max_mhz": 4500, "cpu_turbo": false, "cpu_epp": "balance_power"}));
        assert_eq!(apply_cpu(&d, &cfg, &stock), Vec::<String>::new());
        let st = read_cpu(&d);
        assert_eq!((st.pl1_uw, st.pl2_uw, st.turbo, st.epp.as_deref()), (Some(125_000_000), Some(190_000_000), Some(false), Some("balance_power")));
        assert_eq!((st.groups[0].max, st.groups[1].max), (Some(4700), Some(3900))); // 4500 clamped to the E-core top
        assert!(cpu_drift(&st, &cfg).is_empty());
        assert_eq!(cpu_drift(&st, &obj(json!({"cpu_pl1_w": 100}))), vec!["CPU power limits"]);
        // hostile values: nothing written
        let bad = obj(json!({"cpu_pl1_w": 5000, "cpu_pl2_w": "190; reboot", "cpu_p_max_mhz": -1, "cpu_turbo": "yes", "cpu_epp": "../../x"}));
        assert_eq!(apply_cpu(&d, &bad, &stock).len(), 5);
        assert_eq!(read_cpu(&d).pl1_uw, Some(125_000_000));
        // empty config = what the BIOS had
        assert_eq!(apply_cpu(&d, &Cfg::new(), &stock), Vec::<String>::new());
        let st = read_cpu(&d);
        assert_eq!((st.pl1_uw, st.turbo, st.epp.as_deref(), st.groups[0].max), (Some(4_095_000_000), Some(true), Some("balance_performance"), Some(5100)));
    }

    #[cfg(unix)]
    #[test]
    fn favoured_cores_keep_their_own_top_clock() {
        // core 0 is slower than core 1, as on Intel CPUs with Turbo Boost Max 3.0
        let d = fake_cpu("favoured");
        let f = |c: usize, n: &str| cpufreq(&d, c).join(n);
        for n in ["cpuinfo_max_freq", "scaling_max_freq"] {
            fs::write(f(0, n), "4900000\n").unwrap();
        }
        let st = read_cpu(&d);
        assert_eq!((st.groups[0].range.1, st.groups[0].max), (5100, Some(5100)));
        let stock = st.stock();
        assert_eq!(apply_cpu(&d, &obj(json!({"cpu_turbo": true})), &stock), Vec::<String>::new());
        assert_eq!((rd(f(0, "scaling_max_freq")).trim(), rd(f(1, "scaling_max_freq")).trim()), ("4900000", "5100000"));
        let cfg = obj(json!({"cpu_p_max_mhz": 5000}));
        assert_eq!(apply_cpu(&d, &cfg, &stock), Vec::<String>::new());
        assert_eq!((rd(f(0, "scaling_max_freq")).trim(), rd(f(1, "scaling_max_freq")).trim()), ("4900000", "5000000"));
        assert!(cpu_drift(&read_cpu(&d), &cfg).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn amd_cpu_has_boost_but_no_power_limits() {
        let d = fake_cpu("amd");
        for gone in ["sys/devices/cpu_core", "sys/devices/cpu_atom", "sys/devices/system/cpu/intel_pstate", "sys/class/powercap/intel-rapl:0"] {
            fs::remove_dir_all(d.join(gone)).unwrap();
        }
        for (rel, text) in [("sys/devices/system/cpu/online", "0-2"), ("sys/devices/system/cpu/cpufreq/boost", "1"), ("sys/class/powercap/intel-rapl:0/name", "package-0")] {
            fs::create_dir_all(d.join(rel).parent().unwrap()).unwrap();
            fs::write(d.join(rel), text).unwrap();
        }
        let st = read_cpu(&d);
        assert_eq!((st.groups.len(), st.turbo, st.pl1_uw), (1, Some(true), None));
        let boost = || rd(d.join("sys/devices/system/cpu/cpufreq/boost")).trim().to_string();
        let off = obj(json!({"cpu_turbo": false}));
        assert_eq!(apply_cpu(&d, &off, &st.stock()), Vec::<String>::new());
        assert_eq!((boost().as_str(), read_cpu(&d).turbo), ("0", Some(false)));
        assert!(cpu_drift(&read_cpu(&d), &off).is_empty());
        assert_eq!(apply_cpu(&d, &Cfg::new(), &st.stock()), Vec::<String>::new());
        assert_eq!(boost(), "1");
        // a power limit says why it can't be set, and creates no file
        assert_eq!(apply_cpu(&d, &obj(json!({"cpu_pl1_w": 90})), &st.stock()).len(), 1);
        assert!(!d.join("sys/class/powercap/intel-rapl:0/constraint_0_power_limit_uw").exists());
    }

    /// A graphics card in a fake /sys: its PCI device, driver link, DRM card and hwmon files.
    #[cfg(unix)]
    fn fake_card(d: &Path, n: u32, driver: &str, hw: &[(&str, &str)]) -> PathBuf {
        use std::os::unix::fs::symlink;
        let dev = d.join(format!("sys/bus/pci/devices/0000:0{n}:00.0"));
        fs::create_dir_all(d.join(format!("drivers/{driver}"))).unwrap();
        fs::create_dir_all(&dev).unwrap();
        fs::write(dev.join("class"), "0x030000\n").unwrap();
        symlink(d.join(format!("drivers/{driver}")), dev.join("driver")).unwrap();
        let card = d.join(format!("sys/class/drm/card{n}"));
        fs::create_dir_all(&card).unwrap();
        symlink(&dev, card.join("device")).unwrap();
        for (f, text) in hw {
            let p = dev.join(format!("hwmon/hwmon{n}"));
            fs::create_dir_all(&p).unwrap();
            fs::write(p.join(f), text).unwrap();
        }
        dev
    }

    #[cfg(unix)]
    fn fake_root(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn an_apu_beside_another_card_isnt_tuned() {
        let d = fake_root("apu");
        let apu = fake_card(&d, 1, "amdgpu", &[("temp1_input", "40000")]);
        fs::write(apu.join("pp_od_clk_voltage"), "OD_SCLK:\n").unwrap(); // every APU has the file
        fs::write(apu.join("gpu_metrics"), [0u8, 1, 2, 1]).unwrap();
        assert_eq!(find_gpu_in(&d), Some(apu.clone())); // alone, it's the one shown
        fake_card(&d, 2, "nvidia", &[]);
        assert_eq!(find_gpu_in(&d), None);
        let card = fake_card(&d, 3, "amdgpu", &[]);
        fs::write(card.join("pp_od_clk_voltage"), "OD_SCLK:\n").unwrap();
        fs::write(card.join("gpu_metrics"), [0u8, 1, 1, 3]).unwrap();
        fs::write(card.join("mem_info_vram_total"), "8573157376").unwrap();
        fs::write(apu.join("mem_info_vram_total"), "17163091968").unwrap(); // the BIOS gave the APU more than the card has
        assert_eq!(find_gpu_in(&d), Some(card));
        // a dock's display driver isn't another graphics card
        let d = fake_root("apu-dock");
        let apu = fake_card(&d, 1, "amdgpu", &[]);
        fs::write(apu.join("pp_od_clk_voltage"), "OD_SCLK:\n").unwrap();
        fs::write(apu.join("gpu_metrics"), [0u8, 1, 2, 1]).unwrap();
        let dock = d.join("sys/devices/platform/evdi.0");
        fs::create_dir_all(&dock).unwrap();
        fs::create_dir_all(d.join("sys/class/drm/card5")).unwrap();
        std::os::unix::fs::symlink(&dock, d.join("sys/class/drm/card5/device")).unwrap();
        assert_eq!(find_gpu_in(&d), Some(apu));
    }

    #[cfg(unix)]
    #[test]
    fn case_fans_read_every_makes_gpu() {
        let d = fake_root("gputemp");
        fake_card(&d, 1, "i915", &[]); // integrated: no sensors
        assert_eq!(gpu_temps(&d), vec![]);
        assert!(hottest_gpu(&gpu_temps(&d), |_| 50.0).is_nan());
        fake_card(&d, 2, "i915", &[("temp1_input", "61000")]);
        fake_card(&d, 3, "xe", &[("temp1_label", "card"), ("temp2_label", "pkg"), ("temp2_input", "64000"), ("temp3_label", "vram"), ("temp3_input", "80000")]);
        assert_eq!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN), 64.0);
        let nv = fake_card(&d, 4, "nvidia", &[]);
        assert_eq!(hottest_gpu(&gpu_temps(&d), |pci| if pci == "0000:04:00.0" { 71.0 } else { f32::NAN }), 71.0);
        assert!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN).is_nan()); // running but unreadable: full speed
        fs::create_dir_all(nv.join("power")).unwrap();
        fs::write(nv.join("power/runtime_status"), "suspended\n").unwrap();
        assert_eq!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN), 64.0); // powered down
        // a card whose driver goes away isn't forgotten in favour of a cooler one
        let mut known = gpu_temps(&d);
        fs::remove_dir_all(d.join("sys/bus/pci/devices/0000:03:00.0")).unwrap();
        keep_gpus(&mut known, gpu_temps(&d));
        assert_eq!(known.len(), 3);
        assert!(hottest_gpu(&known, |_| 50.0).is_nan());
        // a Ryzen's own graphics beside a card: the card alone sets the fans
        let d = fake_root("gputemp-apu");
        let apu = fake_card(&d, 1, "amdgpu", &[("temp1_input", "85000")]);
        fs::write(apu.join("gpu_metrics"), [0u8, 1, 2, 1]).unwrap();
        assert_eq!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN), 85.0, "alone, it's the one");
        let card = fake_card(&d, 2, "amdgpu", &[("temp1_input", "52000")]);
        assert_eq!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN), 52.0);
        fs::create_dir_all(card.join("power")).unwrap();
        fs::write(card.join("power/runtime_status"), "suspended\n").unwrap();
        assert_eq!(hottest_gpu(&gpu_temps(&d), |_| f32::NAN), 85.0, "the card sleeps: the built-in graphics do the work");
    }

    #[cfg(unix)]
    #[test]
    fn config_file_rules() {
        let dir = std::env::temp_dir().join(format!("cinder-test-{}-cfg", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("gpu-tune.json");
        fs::write(&p, r#"{"power_w": 400}"#).unwrap();
        let me = unsafe { libc::getuid() };
        assert_eq!(load_config(&p, Some(me)).unwrap().get("power_w"), Some(&json!(400)));
        assert!(load_config(&p, Some(me + 1)).is_err()); // not owned by the desktop user
        let link = dir.join("link.json");
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(&p, &link).unwrap();
        assert!(load_config(&link, None).is_err()); // symlink refused
        assert!(load_config(&dir.join("missing.json"), None).unwrap().is_empty()); // missing = stock
        fs::write(&p, "[1, 2]").unwrap();
        assert!(load_config(&p, None).is_err());
    }

    #[test]
    fn hostile_strings_dont_panic() {
        let mut errs = Vec::new();
        let v = serde_json::json!("éééééééééééééééééééééééééééééééééééééééé");
        assert_eq!(check(&mut errs, "power_w", &v, Some((1, 2))), None);
        assert!(errs[0].starts_with("power_w=\"ééé"));
    }

    #[cfg(unix)]
    #[test]
    fn world_writable_config_refused() {
        use std::os::unix::fs::PermissionsExt;
        let p = std::env::temp_dir().join(format!("cinder-ww-{}.json", std::process::id()));
        fs::write(&p, "{}").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o666)).unwrap();
        let uid = unsafe { libc::getuid() };
        assert!(load_config(&p, Some(uid)).unwrap_err().contains("other users"));
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_config(&p, Some(uid)).is_ok());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn nv_tune_stays_with_its_card() {
        let cfg: Cfg = serde_json::from_value(json!({"nv_pci": "0000:01:00.0", "nv_id": "10de2684:16f31043", "nv_core_offset_mhz": 150})).unwrap();
        let card = NvState { pci: "0000:01:00.0".into(), id: "10de2684:16f31043".into(), ..Default::default() };
        assert!(nv_same_card(&cfg, &card.id) && !nv_other_card(&cfg, &card));
        assert!(!nv_same_card(&cfg, "10de2206:38971462") && !nv_same_card(&cfg, ""), "another model in the slot, or one that can't be read");
        assert!(nv_other_card(&cfg, &NvState { id: "10de2206:38971462".into(), ..card.clone() }), "swapped");
        assert!(nv_other_card(&cfg, &NvState { pci: "0000:02:00.0".into(), ..card.clone() }), "a second card of the same model");
        // a tune from before beta.19 names no model: the address alone decides
        let old: Cfg = serde_json::from_value(json!({"nv_pci": "0000:01:00.0", "nv_power_w": 300})).unwrap();
        assert!(nv_same_card(&old, "anything") && !nv_other_card(&old, &card));
        // nothing saved for a card: nothing to keep apart
        let empty: Cfg = serde_json::from_value(json!({"nv_pci": "0000:02:00.0", "nv_id": "x"})).unwrap();
        assert!(!nv_other_card(&empty, &card));
    }

    #[test]
    fn nv_fan_failures() {
        assert_eq!(nv_fan_fail(1, false), FanFail::Retry);
        assert_eq!(nv_fan_fail(NV_FAN_TRIES - 1, true), FanFail::Retry);
        assert_eq!(nv_fan_fail(NV_FAN_TRIES, true), FanFail::Stop, "the driver refuses the speed but has its fans");
        assert_eq!(nv_fan_fail(NV_FAN_TRIES, false), FanFail::Dead, "nothing gets through");
        assert!(nv_fan_fail_text("x", true).ends_with("trying again") && nv_fan_fail_text("x", false).ends_with("trying again"));
    }

    #[test]
    fn windows_start_mode() {
        let (applied, boot) = (1_000, 2_000);
        assert_eq!(start_mode(None, boot, None, false), Start::Full);
        // restarted or shut down cleanly after applying (also Fast Startup, where the boot clock keeps running)
        assert_eq!(start_mode(Some(applied), boot, Some(1_500), false), Start::Full);
        assert_eq!(start_mode(Some(applied), 500, Some(1_500), false), Start::Full);
        // rebooted without a clean shutdown since: a crash or power loss
        assert_eq!(start_mode(Some(applied), boot, Some(900), false), Start::Safe);
        assert_eq!(start_mode(Some(applied), boot, None, false), Start::Safe);
        // only Cinder restarted
        assert_eq!(start_mode(Some(applied), 500, Some(900), false), Start::Leave);
        // held back after that crash: clean shutdowns and restarts since don't bring clocks and voltage back
        assert_eq!(start_mode(Some(applied), boot, Some(1_500), true), Start::Safe);
        assert_eq!(start_mode(Some(applied), 500, Some(900), true), Start::Safe);
    }

    fn nv_card() -> NvState {
        NvState {
            power_w: Some(320),
            power_range: Some((100, 400)),
            power_default: Some(320),
            core_offset: Some(0),
            core_range: Some((-200, 1000)),
            mem_offset: Some(0),
            mem_range: Some((-500, 1500)),
            fan_range: Some((30, 100)),
            fans: 2,
            ..Default::default()
        }
    }

    #[test]
    fn nvidia_plan_clamps_and_skips() {
        let st = nv_card();
        let mut errs = Vec::new();
        // in range, out of range (clamped), not a number (skipped)
        let cfg = obj(json!({"nv_power_w": 9999, "nv_core_offset_mhz": 150, "nv_mem_offset_mhz": "500; reboot"}));
        assert_eq!(nv_plan(&st, &cfg, &mut errs), [Some(400), Some(150), None]);
        assert_eq!(errs.len(), 1, "{errs:?}");
        // missing keys are stock, and what the card already has isn't set again
        errs.clear();
        let tuned = NvState { power_w: Some(250), core_offset: Some(-300), mem_offset: Some(0), ..st.clone() };
        assert_eq!(nv_plan(&tuned, &Cfg::new(), &mut errs), [Some(320), Some(0), None]);
        assert_eq!(nv_plan(&st, &Cfg::new(), &mut errs), [None, None, None]);
        assert!(errs.is_empty());
        // an older driver without offsets or fan control: those are reported, never sent
        let old = NvState { core_range: None, core_offset: None, mem_range: None, fan_range: None, fans: 0, ..st.clone() };
        let cfg = obj(json!({"nv_core_offset_mhz": 100, "nv_fan_curve": [[30, 40], [80, 100]]}));
        assert_eq!(nv_plan(&old, &cfg, &mut errs), [None, None, None]);
        assert_eq!(nv_fan_curve(&cfg, &old, &mut errs), None);
        assert_eq!(errs.len(), 2, "{errs:?}");
        // drift: what the card doesn't have now
        assert_eq!(nv_drift(&tuned, &obj(json!({"nv_power_w": 250}))), vec!["core clock offset"]);
        assert!(nv_drift(&st, &Cfg::new()).is_empty());
        // the driver can't report the offset: Apply writes it, the status doesn't call it drifted
        let blind = NvState { core_offset: None, ..st.clone() };
        let cfg: Cfg = serde_json::from_value(json!({"nv_core_offset_mhz": -50})).unwrap();
        assert_eq!(nv_plan(&blind, &cfg, &mut Vec::new())[1], Some(-50));
        assert!(!nv_drift(&blind, &cfg).contains(&"core clock offset"));
    }

    #[test]
    fn nvidia_needs_the_alpha_switch() {
        let mut cfg = obj(json!({"nv_power_w": 300}));
        assert!(!nv_on(&cfg) && !has_gpu(&cfg));
        cfg.insert("nvidia_alpha".into(), json!(true));
        assert!(nv_on(&cfg) && has_gpu(&cfg));
        assert!(has_gpu(&obj(json!({"power_w": 300}))));
        assert!(!nv_on(&obj(json!({"nvidia_alpha": "true"}))));
        // the tune is for an NVIDIA card alone, switched on or off
        assert!(nv_only(&obj(json!({"nv_pci": "0000:01:00.0", "nvidia_alpha": true}))) && nv_only(&obj(json!({"nv_pci": "0000:01:00.0"}))));
        assert!(!nv_only(&obj(json!({"nv_pci": "0000:01:00.0", "power_w": 300}))) && !nv_only(&Cfg::new()));
        // the 30 s wait for an AMD card: not without one, nor for an NVIDIA tune unless a case fan follows the GPU
        let (nv, both) = (obj(json!({"nv_pci": "0000:01:00.0"})), obj(json!({"nv_pci": "0000:01:00.0", "case_fans": {"2": {"mode": "curve", "source": Src::Both.key(), "points": [[30, 30], [80, 100]]}}})));
        assert!(!wait_for_amd(&Cfg::new(), false) && wait_for_amd(&Cfg::new(), true) && wait_for_amd(&obj(json!({"power_w": 300})), false));
        assert!(!wait_for_amd(&nv, true) && wait_for_amd(&both, true) && !wait_for_amd(&both, false));
    }

    #[test]
    fn nvidia_offsets_are_risky() {
        let tuned = obj(json!({"nvidia_alpha": true, "nv_power_w": 300, "nv_core_offset_mhz": 150, "nv_mem_offset_mhz": 500, "nv_fan_curve": [[30, 40], [80, 100]]}));
        for k in ["nv_core_offset_mhz", "nv_mem_offset_mhz"] {
            assert!(RISKY.contains(&k));
        }
        // an AMD reset hold drops them along with AMD's clocks; power and fans stay
        let mut cfg = tuned.clone();
        cfg.insert("sclk_max".into(), json!(2800));
        let mut live = true;
        assert!(hold_after_reset(&mut cfg, &State { sclk_max: Some(3160), ..Default::default() }, &mut live));
        assert_eq!(cfg, obj(json!({"nvidia_alpha": true, "nv_power_w": 300, "nv_fan_curve": [[30, 40], [80, 100]]})));
        // and held offsets go back to stock (0) on the card
        let st = NvState { core_offset: Some(150), mem_offset: Some(500), power_w: Some(300), ..nv_card() };
        assert_eq!(nv_plan(&st, &cfg, &mut Vec::new()), [None, Some(0), Some(0)]);
    }

    #[test]
    fn nvidia_fan_curve() {
        let mut errs = Vec::new();
        let st = nv_card();
        let curve = nv_fan_curve(&obj(json!({"nv_fan_curve": [[30, 20], [60, 50], [80, 100]]})), &st, &mut errs).unwrap();
        for bad in [json!([[30, 20]]), json!([[60, 20], [50, 100]]), json!([[30, 120], [60, 100]]), json!("x")] {
            assert_eq!(nv_fan_curve(&obj(json!({"nv_fan_curve": bad})), &st, &mut errs), None);
        }
        assert_eq!(errs.len(), 4);
        assert_eq!(nv_fan_curve(&Cfg::new(), &st, &mut errs), None); // no curve: the card's own
        let range = (30, 100);
        assert_eq!(nv_fan_pct(&curve, range, 45.0, None), 35);
        assert_eq!(nv_fan_pct(&curve, range, 20.0, None), 30); // 20% clamped up to the card's minimum
        assert_eq!(nv_fan_pct(&curve, range, 92.0, None), 100); // panic temperature
        assert_eq!(nv_fan_pct(&curve, range, f32::NAN, None), 100); // no reading
        assert_eq!(nv_fan_pct(&curve, (30, 90), f32::NAN, None), 90);
        // up at once, down EASE_DOWN at a time
        assert_eq!(nv_fan_pct(&curve, range, 70.0, Some(40)), 75);
        assert_eq!(nv_fan_pct(&curve, range, 45.0, Some(75)), 72);
        assert_eq!(nv_fan_pct(&curve, range, 45.0, Some(36)), 35);
    }

    #[test]
    fn linux_safe_start_lasts_until_applied() {
        let (b1, b2, b3) = ("boot-1", "boot-2", "boot-3");
        assert!(!hold_at_start(None, None, b1)); // the last stop was clean
        assert!(!hold_at_start(Some(b1), None, b1)); // the helper died and restarted, nothing was held
        assert!(hold_at_start(Some(b1), None, b2)); // boot 1 ended without stopping the helper
        assert!(hold_at_start(None, Some(b2), b3)); // a clean shutdown since doesn't end the hold
        assert!(hold_at_start(Some(b3), Some(b3), b3)); // nor does the helper dying and restarting
        assert!(hold_at_start(None, Some("setup"), b3)); // nor Set up, which marks the hold before it restarts us
        assert!(!hold_at_start(None, Some(b3), b3)); // Apply: a clean restart in the same boot
    }
}
