//! Linux tuning (amdgpu overdrive, CPU limits, case fans, and NVIDIA through NVML in alpha), shared by the app
//! (reads state) and the root helper (applies settings). Windows uses the shared parts (the saved tune, its checks,
//! NVIDIA through NVML); the amdgpu, case-fan and /sys code finds nothing there: sys/adlx.rs tunes AMD's cards and
//! powerplan.rs the processor.
//!
//! Root never runs user-writable code: the helper reads only numbers from the user's JSON and
//! rejects any value outside the range the GPU itself reports. A missing key means "stock".

use serde_json::{Map, Value};

/// Fingerprint of the root helper's source. The helper reports it, so the app knows whether the installed helper is
/// current; comparing binaries doesn't work because rebuilding the same source gives different bytes.
pub const HELPER_SRC: u64 = fnv1a(concat!(include_str!("helper.rs"), include_str!("tune.rs"), include_str!("nvml.rs")).as_bytes());

/// FNV-1a, 64 bits. Saved drive keys and game ids are built from it too, so what it gives must never change.
pub const fn fnv1a(b: &[u8]) -> u64 {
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

/// The amdgpu card with overdrive and the most VRAM, whatever its number is this boot. Never an APU's graphics: they have
/// the overdrive file too, but refuse what's written to it, and a handheld's power limit is its system's to set.
pub fn find_gpu() -> Option<PathBuf> {
    find_gpu_in(Path::new("/"))
}

fn find_gpu_in(root: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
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
        let driver = fs::read_link(dev.join("driver")).ok();
        if !dev.join("pp_od_clk_voltage").exists() || driver.as_deref().and_then(Path::file_name).is_none_or(|n| n != "amdgpu") {
            continue;
        }
        let vram = rd(dev.join("mem_info_vram_total")).trim().parse().unwrap_or(0);
        if !is_apu(&dev) && best.as_ref().is_none_or(|(most, _)| vram > *most) {
            best = Some((vram, dev));
        }
    }
    best.map(|b| b.1)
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

/// A processor's or graphics chip's temperature as a fan rule may use it: NaN (no reading, so full speed) for 0 °C
/// or less. No running chip is that cold; it's what a sensor that has stopped answering gives, and a curve would
/// take it for a cool part.
pub fn chip_temp(c: f32) -> f32 {
    if c > 0.0 { c } else { f32::NAN }
}

/// The hottest graphics card, °C. NaN (fans go to 100%) when there's none or a running one can't be read; a
/// powered-down card counts as cold. `nvidia` reads the card at a PCI address through NVML.
pub fn hottest_gpu(cards: &[GpuTemp], nvidia: impl Fn(&str) -> f32) -> f32 {
    let one = |c: &GpuTemp| match &c.input {
        _ if asleep(&c.dev) => 0.0,
        Some(p) => chip_temp(rd(p).trim().parse::<f32>().map_or(f32::NAN, |t| t / 1000.0)),
        None => chip_temp(nvidia(&c.dev.file_name().unwrap_or_default().to_string_lossy())),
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
    /// The card's model (`amd_id`); on Windows AMD's name for it.
    pub id: String,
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

/// The card's maker, model and board ("1002744c:1da2e471"); empty when they can't be read. Asking doesn't wake the card.
pub fn amd_id(dev: &Path) -> String {
    let [vendor, device, board_vendor, board] = ["vendor", "device", "subsystem_vendor", "subsystem_device"].map(|f| rd(dev.join(f)).trim().trim_start_matches("0x").to_string());
    if vendor.is_empty() || device.is_empty() { String::new() } else { format!("{vendor}{device}:{board_vendor}{board}") }
}

pub fn read_state(dev: &Path) -> State {
    let hw = hwmon(dev).unwrap_or_default();
    let od = sections(&rd(dev.join("pp_od_clk_voltage")));
    let fc = dev.join("gpu_od/fan_ctrl");
    let curve = sections(&rd(fc.join("fan_curve")));
    let minp = sections(&rd(fc.join("fan_minimum_pwm")));
    let zero = sections(&rd(fc.join("fan_zero_rpm_enable")));
    let rng = ranges(&od);
    // RX 400/500 and Vega 56/64 list every clock step with its voltage ("1: 600MHz 769mV") instead of a minimum and a
    // maximum. Setting one takes the voltage too, so their clocks aren't offered
    let steps = ["OD_SCLK", "OD_MCLK"].iter().any(|k| od.get(*k).is_some_and(|l| l.iter().any(|l| ints(l).len() > 2)));
    let mut frng = ranges(&curve);
    frng.extend(ranges(&minp));
    let watts = |f: &str| rd(hw.join(f)).trim().parse::<f64>().ok().map(|v| (v / 1e6).round() as i64);
    let first = |s: &HashMap<String, Vec<String>>, k: &str| s.get(k).and_then(|l| ints(&l.join(" ")).first().copied());
    let level1 = |k: &str| od.get(k).filter(|_| !steps)?.iter().map(|l| ints(l)).find(|n| n.len() >= 2 && n[0] == 1).map(|n| n[1]);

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
        id: amd_id(dev),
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
        sclk_range: rng.get("SCLK").copied().filter(|_| !steps),
        sclk_min_range: None,
        mclk_range: rng.get("MCLK").copied().filter(|_| !steps),
        vo_range: rng.get("VDDGFX_OFFSET").copied(),
        fan_min_range: frng.get("MINIMUM_PWM").copied(),
        fan_temp_range: frng.get("FAN_CURVE(hotspot temp)").copied(),
        fan_pct_range: frng.get("FAN_CURVE(fan speed)").copied(),
        profiles,
        power_default: watts("power1_cap_default"),
    }
}

/// `read_state`, unless the card is powered down. Reading its tables would wake it, or fail on kernels from 6.13 (then
/// one that fell asleep halfway through counts as asleep too).
pub fn read_awake(dev: &Path) -> Option<State> {
    let st = (!asleep(dev)).then(|| read_state(dev))?;
    (!asleep(dev)).then_some(st)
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
            errs.push(match rng {
                Some((lo, hi)) => format!("{key}={shown} rejected (allowed {lo}..{hi})"),
                None => not_offered(&format!("{key}={shown}")),
            });
            None
        }
    }
}

/// A saved setting without a control: an earlier version showed one that did nothing, or the tune came from another card.
fn not_offered(setting: &str) -> String {
    format!("{setting} left out, as this graphics card doesn't offer it. Stock settings on the Graphics tab clears it")
}

#[cfg(test)]
thread_local! {
    /// Everything `put` was asked to write, as "file text": a fake file only keeps the last of it.
    static PUT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn put(errs: &mut Vec<String>, path: &Path, text: impl std::fmt::Display) {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    #[cfg(test)]
    PUT.with_borrow_mut(|p| p.push(format!("{name} {text}")));
    if let Err(e) = fs::write(path, format!("{text}\n")) {
        errs.push(format!("{name} <- {text}: {e}"));
    }
}

/// Write a CPU setting and read it back: firmware can lock a control or quietly keep its own value, and the user is
/// told which. `unit` is (what one shown unit is in the file's own, its name), e.g. (1000, " MHz") for a kHz file.
fn put_checked(errs: &mut Vec<String>, path: &Path, text: impl std::fmt::Display, what: &str, unit: (i64, &str)) {
    let text = text.to_string();
    if let Err(e) = fs::write(path, format!("{text}\n")) {
        errs.push(match e.kind() {
            // RAPL limits locked in the BIOS, turbo disabled there
            std::io::ErrorKind::PermissionDenied => format!("{what} is locked by the firmware (BIOS), so it wasn't changed"),
            _ => format!("{what} couldn't be set: {e}"),
        });
        return;
    }
    let got = rd(path);
    match (got.trim().parse::<i64>(), text.parse::<i64>()) {
        // the kernel may round to its own steps
        (Ok(a), Ok(b)) if a.abs_diff(b) >= 1000.min(unit.0 as u64) => errs.push(format!("{what}: asked for {}{}, the processor kept {}{}", b / unit.0, unit.1, a / unit.0, unit.1)),
        (Ok(_), Ok(_)) => {}
        _ if got.trim() != text => errs.push(format!("{what}: the processor didn't take the new value")),
        _ => {}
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
            // the card would take one that slows its fan as it gets hotter
            .filter(|p| p.windows(2).all(|w| w[0][0] <= w[1][0] && w[0][1] <= w[1][1]))
    });
    match pts {
        None if n == 0 => errs.push(not_offered("fan_curve")),
        None => errs.push(format!("fan_curve must be {n} [temp, %] pairs within range, with temperatures and speeds that don't fall")),
        Some(_) => {}
    }
    pts
}

/// Apply `cfg` (missing keys -> stock). Returns the problems; empty means everything applied.
pub fn apply(dev: &Path, cfg: &Cfg) -> Vec<String> {
    if asleep(dev) {
        // a write wakes the card, and it stays up for a few seconds: without this the ranges below can't be read and
        // every value is refused. The same file is written again below, which reports a failure.
        let _ = fs::write(dev.join("power_dpm_force_performance_level"), "auto\n");
    }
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

    // fan last, so nothing above overrides it. RX 6000 and older have none of these files, and kernels before 6.13 no
    // Zero RPM. A Zero RPM saved there does nothing and isn't reported: earlier versions showed its switch on every card
    let zf = fc.join("fan_zero_rpm_enable");
    let zero = cfg.get("zero_rpm").and_then(|v| match v {
        Value::Bool(b) => Some(*b as i64),
        _ => check(&mut errs, "zero_rpm", v, Some((0, 1))),
    });
    if zf.exists() {
        put(&mut errs, &zf, zero.map_or("r".to_string(), |z| z.to_string()));
        put(&mut errs, &zf, "c");
    }
    let mf = fc.join("fan_minimum_pwm");
    let minimum = cfg.get("fan_min_pwm").and_then(|v| check(&mut errs, "fan_min_pwm", v, st.fan_min_range));
    if mf.exists() {
        put(&mut errs, &mf, minimum.map_or("r".to_string(), |m| m.to_string()));
        put(&mut errs, &mf, "c");
    }
    let cf = fc.join("fan_curve");
    let curve = cfg.get("fan_curve").and_then(|v| valid_curve(&mut errs, v, &st));
    if cf.exists() {
        match curve {
            Some(pts) => {
                for (i, [t, p]) in pts.iter().enumerate() {
                    put(&mut errs, &cf, format!("{i} {t} {p}"));
                }
            }
            None => put(&mut errs, &cf, "r"),
        }
        put(&mut errs, &cf, "c");
    }
    errs
}

/// Settings in `cfg` the GPU no longer has (a GPU reset reverts them). Keys missing from `cfg`
/// are stock and only the power limit's stock value is known, so the rest are skipped. So is what the card doesn't
/// report: a failed read isn't a setting it dropped.
pub fn drift(st: &State, cfg: &Cfg) -> Vec<&'static str> {
    let want = |k: &str| cfg.get(k).and_then(int_of);
    let differs = |k: &str, live: Option<i64>| want(k).zip(live).is_some_and(|(v, l)| v != l);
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
    if cfg.get("zero_rpm").and_then(Value::as_bool).is_some_and(|z| st.zero_rpm.is_some_and(|live| live != z)) {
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
/// It's only a reset once the card has shown the saved values (`live`, kept by the caller across checks). One it refused
/// (`refused`, by `drift`'s names) never shows, so the others decide. Only values the card reported count: a failed read
/// (a runtime-suspended GPU) isn't a reset, and Linux never reads the minimum core clock. AMD only: NVIDIA's offsets
/// aren't read back here (the guard doesn't re-apply NVIDIA settings), though a hold drops them from `cfg` with the rest
/// of RISKY.
pub fn hold_after_reset(cfg: &mut Cfg, st: &State, refused: &[&str], live: &mut bool) -> bool {
    let read: Vec<(i64, i64)> = [("sclk_max", st.sclk_max, "core clock"), ("mclk_max", st.mclk_max, "memory clock"), ("voltage_offset_mv", st.voltage_offset_mv, "voltage offset")]
        .into_iter()
        .filter(|(_, _, name)| !refused.contains(name))
        .filter_map(|(k, got, _)| Some((cfg.get(k).and_then(int_of)?, got?)))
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
        if meta.mode() & 0o022 != 0 {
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

/// CPU power limits the helper accepts, in watts. The app offers a narrower range worked out from the processor's rating.
pub const CPU_POWER: (i64, i64) = (5, 300);
/// intel_pstate energy/performance preferences, fastest first.
pub const EPPS: [&str; 4] = ["performance", "balance_performance", "balance_power", "power"];
pub const CPU_KEYS: [&str; 6] = ["cpu_pl1_w", "cpu_pl2_w", "cpu_p_max_mhz", "cpu_e_max_mhz", "cpu_turbo", "cpu_epp"];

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
    /// The top clock isn't known (Windows), so a clock limit is a switch and a number, not "below the top".
    pub open_top: bool,
}

/// What the BIOS set, recorded once per boot so removing a setting puts it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuStock {
    pub pl1_uw: Option<i64>,
    pub pl2_uw: Option<i64>,
    pub turbo: Option<bool>,
    pub epp: Option<String>,
    /// Each group's top clock in MHz (P-cores first); empty when it wasn't recorded. The kernel reports a lower top
    /// while boost is off, so a slider's "stock" has to come from here, not from the live range.
    pub tops: Vec<i64>,
}

impl CpuStock {
    pub fn to_json(&self) -> Value {
        serde_json::json!({"pl1_uw": self.pl1_uw, "pl2_uw": self.pl2_uw, "turbo": self.turbo, "epp": self.epp, "tops": self.tops})
    }

    /// From the helper's own record or its status file; anything that isn't a clock leaves `tops` empty.
    pub fn from_json(v: &Value) -> CpuStock {
        let tops = v["tops"].as_array().and_then(|a| a.iter().map(|m| int_of(m).filter(|m| (400..=7000).contains(m))).collect::<Option<Vec<_>>>());
        CpuStock { pl1_uw: v["pl1_uw"].as_i64(), pl2_uw: v["pl2_uw"].as_i64(), turbo: v["turbo"].as_bool(), epp: v["epp"].as_str().map(String::from), tops: tops.unwrap_or_default() }
    }
}

impl CpuState {
    pub fn stock(&self) -> CpuStock {
        // with boost off the range tops are the base clocks, not the processor's own tops
        let tops = if self.turbo == Some(false) { Vec::new() } else { self.groups.iter().map(|g| g.range.1).collect() };
        CpuStock { pl1_uw: self.pl1_uw, pl2_uw: self.pl2_uw, turbo: self.turbo, epp: self.epp.clone(), tops }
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

/// The zone in `powercap` (/sys/class/powercap) whose energy counter is the processor's package power: the first
/// socket's, by the name the kernel gives it ("package-0"), never by the order the folder lists them in. Laptops
/// carry that name twice, once for the processor's registers ("intel-rapl:0", the zone the power limits are set on)
/// and once for the same counter reached another way ("intel-rapl-mmio:0"): the registers' comes first. The app and
/// the helper both ask here, so they read the same one.
/// shortcut: the first socket's only; add the others' if a multi-socket PC ever matters
pub fn energy_zone(powercap: &Path) -> Option<PathBuf> {
    let zones = fs::read_dir(powercap).ok()?.flatten().map(|e| e.path()).filter(|z| z.join("energy_uj").exists());
    let named = zones.map(|z| (rd(z.join("name")).trim().to_string(), z)).filter(|(name, _)| name.starts_with("package"));
    named.min_by_key(|(name, z)| (name.clone(), z.file_name().is_some_and(|d| d.to_string_lossy().contains("mmio")), z.clone())).map(|(_, z)| z)
}

/// Average power in watts between two readings of an energy counter (in microjoules, starting over at `range`) that
/// are `secs` apart by a clock that goes on while the PC sleeps. None, never a guess, when the two don't make a
/// reading: taken too close together, or more than `gap` seconds apart (the PC slept in between, and what it used
/// asleep isn't the power now), or a counter that was reset (after a resume), which reads as an absurd wrap: no
/// desktop CPU draws 1 kW.
pub fn watts(prev: f64, now: f64, range: f64, secs: f64, gap: f64) -> Option<f64> {
    let used = if now >= prev { now - prev } else { now - prev + range }; // counter wrapped
    let w = used / 1e6 / secs;
    (secs > 0.05 && secs <= gap && (0.0..1000.0).contains(&w)).then_some(w)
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
        open_top: false,
    }
}

/// The wanted max clock for group `i` (None = stock, the group's top clock), clamped to what the kernel allows now.
fn want_mhz(errs: &mut Vec<String>, cfg: &Cfg, i: usize, g: &CpuGroup) -> Option<i64> {
    // a driver that gives a top below the bottom: nothing in between to set (and `clamp` panics on it, which would have
    // the root service start over and over)
    if g.range.0 > g.range.1 {
        if cfg.contains_key(["cpu_p_max_mhz", "cpu_e_max_mhz"][i]) {
            errs.push(format!("{} couldn't be set: the system gives no usable clock range for these cores", ["P-core max clock", "E-core max clock"][i]));
        }
        return None;
    }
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

/// The saved power limits [PL1, PL2] in microwatts: None for one that isn't saved or isn't allowed. A boost limit
/// below the sustained one is a pair the page never saves, so it's a damaged or hand-made file: neither is set.
fn want_limits(errs: &mut Vec<String>, cfg: &Cfg) -> [Option<i64>; 2] {
    let w = ["cpu_pl1_w", "cpu_pl2_w"].map(|key| cfg.get(key).and_then(|v| check(errs, key, v, Some(CPU_POWER))));
    if let [Some(pl1), Some(pl2)] = w
        && pl2 < pl1
    {
        errs.push(format!("cpu_pl2_w={pl2} rejected (below cpu_pl1_w={pl1}): neither power limit was changed"));
        return [None, None];
    }
    w.map(|w| w.map(|w| w * 1_000_000))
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
        put_checked(&mut errs, &f, i64::from(t == on), "boost", (1, ""));
    }
    let st = read_cpu(root);
    // AMD processors have the energy counter without the limits
    match rapl_zone(root).filter(|z| z.join("constraint_0_power_limit_uw").exists()) {
        Some(z) => {
            let saved = want_limits(&mut errs, cfg);
            for (key, c, stock_uw) in [("cpu_pl1_w", 0, stock.pl1_uw), ("cpu_pl2_w", 1, stock.pl2_uw)] {
                let want = if cfg.contains_key(key) { saved[c] } else { stock_uw };
                let f = z.join(format!("constraint_{c}_power_limit_uw"));
                if let Some(w) = want
                    && rd(&f).trim().parse::<i64>().ok() != Some(w)
                {
                    put_checked(&mut errs, &f, w, ["sustained power limit (PL1)", "boost power limit (PL2)"][c], (1_000_000, " W"));
                }
            }
            // the limits only bite while the firmware has them switched on; say so rather than switch it for the user
            if (cfg.contains_key("cpu_pl1_w") || cfg.contains_key("cpu_pl2_w")) && rd(z.join("enabled")).trim() == "0" {
                errs.push("the processor's power limits are switched off in the firmware (BIOS), so the limit has no effect".into());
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
                let (file, what) = (f.join("scaling_max_freq"), ["P-core max clock", "E-core max clock"][i]);
                if khz("scaling_max_freq") == Some(want) {
                    continue;
                }
                if cfg.contains_key(["cpu_p_max_mhz", "cpu_e_max_mhz"][i]) {
                    put_checked(&mut errs, &file, want, what, (1000, " MHz"));
                } else if let Err(e) = fs::write(&file, format!("{want}\n")) {
                    // no limit saved, so what it keeps isn't compared: acpi-cpufreq names a top clock with boost in
                    // it, and then keeps the highest step it has below that
                    errs.push(format!("{what} couldn't be set: {e}"));
                }
            }
        }
    }
    let epp = if cfg.contains_key("cpu_epp") { want_epp(&mut errs, cfg, &st) } else { stock.epp.clone().filter(|e| EPPS.contains(&e.as_str())) };
    if let Some(e) = epp {
        for c in st.groups.iter().flat_map(|g| &g.cpus) {
            let f = cpufreq(root, *c).join("energy_performance_preference");
            if rd(&f).trim() != e {
                put_checked(&mut errs, &f, &e, "energy preference", (1, ""));
            }
        }
    }
    errs.dedup(); // one line per setting, not one per core
    errs
}

/// CPU settings in `cfg` the CPU no longer has (a resume from sleep can reset power limits), each by its own name: the
/// tune guard tells the ones the hardware refused from the ones it lost by them.
pub fn cpu_drift(st: &CpuState, cfg: &Cfg) -> Vec<&'static str> {
    let mut out = Vec::new();
    if cfg.get("cpu_turbo").and_then(Value::as_bool).is_some_and(|t| st.turbo.is_some_and(|now| now != t)) {
        out.push("turbo");
    }
    let mut errs = Vec::new();
    let want = want_limits(&mut errs, cfg);
    for (want, now, name) in [(want[0], st.pl1_uw, "sustained power limit (PL1)"), (want[1], st.pl2_uw, "boost power limit (PL2)")] {
        if want.is_some_and(|w| now != Some(w)) {
            out.push(name);
        }
    }
    for (i, g) in st.groups.iter().enumerate().take(2) {
        if cfg.contains_key(["cpu_p_max_mhz", "cpu_e_max_mhz"][i]) && want_mhz(&mut errs, cfg, i, g).is_some_and(|m| g.max != Some(m)) {
            out.push(if st.groups.len() < 2 { "CPU clocks" } else { ["P-core max clock", "E-core max clock"][i] });
        }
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

/// Just the processor's settings of a tune: what a saved CPU profile holds.
pub fn cpu_only(cfg: &Cfg) -> Cfg {
    cfg.iter().filter(|(k, _)| CPU_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect()
}

// ---- processor registers (Intel, read-only) ----

/// The app's `sampler::why` bits, repeated because the helper is built without the app's modules (a test keeps them equal).
pub const WHY_THERMAL: u8 = 1;
pub const WHY_POWER: u8 = 2;
pub const WHY_CURRENT: u8 = 4;

/// IA32_PERF_STATUS: bits 47:32 hold the core's voltage.
pub const MSR_PERF_STATUS: u64 = 0x198;
/// IA32_PACKAGE_THERM_STATUS.
pub const MSR_PKG_THERM: u64 = 0x1b1;
/// The performance-limit-reasons register of Skylake and later.
pub const MSR_PERF_LIMIT: u64 = 0x64f;

/// Status bits of IA32_PACKAGE_THERM_STATUS that mean the processor is held back right now: thermal status, PROCHOT,
/// critical temperature; power limit. The odd bits beside them are sticky logs: they say nothing about now, and
/// clearing them takes a write, which Cinder never does.
const PKG_THERM_BITS: [(u32, u8); 4] = [(0, WHY_THERMAL), (2, WHY_THERMAL), (4, WHY_THERMAL), (10, WHY_POWER)];
/// Status bits of the limit-reasons register: PROCHOT, thermal, running-average thermal limit, regulator too hot;
/// regulator current (TDC), other electrical; PL1, PL2. Left out: what's normal running (4 residency regulation,
/// 12 the turbo table's own ceiling, 13 turbo transition attenuation) and the sticky log copies 16 bits up.
const PERF_LIMIT_BITS: [(u32, u8); 8] =
    [(0, WHY_THERMAL), (1, WHY_THERMAL), (5, WHY_THERMAL), (6, WHY_THERMAL), (7, WHY_CURRENT), (8, WHY_CURRENT), (10, WHY_POWER), (11, WHY_POWER)];
/// Family-6 models with the limit-reasons register at 0x64F: Skylake to Arrow Lake desktop and laptop parts.
/// shortcut: a fixed list, so a newer model reports only what the package thermal register says; add it here once
/// Intel's manual lists the register for it
const PERF_LIMIT_MODELS: [i64; 20] = [0x4e, 0x5e, 0x8e, 0x9e, 0xa5, 0xa6, 0x7d, 0x7e, 0x8c, 0x8d, 0xa7, 0x97, 0x9a, 0xb7, 0xba, 0xbf, 0xaa, 0xac, 0xc5, 0xc6];

/// Family-6 models from before Skylake whose IA32_PERF_STATUS carries the core voltage: Sandy Bridge, Ivy Bridge,
/// Haswell and Broadwell. With `PERF_LIMIT_MODELS` these are the ones Intel's manual documents the field for; an
/// older Core 2 or an Atom keeps other things in those bits, which would read as a voltage that isn't one.
/// shortcut: a fixed list, so a model missing from it shows no core voltage; add it once the manual lists the field
const VOLTAGE_MODELS: [i64; 12] = [0x2a, 0x2d, 0x3a, 0x3e, 0x3c, 0x3f, 0x45, 0x46, 0x3d, 0x47, 0x4f, 0x56];

fn why_bits(reg: u64, table: &[(u32, u8)]) -> u8 {
    table.iter().filter(|(bit, _)| reg >> bit & 1 == 1).fold(0, |all, (_, why)| all | why)
}

/// Why the package is held back now, from IA32_PACKAGE_THERM_STATUS.
pub fn why_pkg_therm(reg: u64) -> u8 {
    why_bits(reg, &PKG_THERM_BITS)
}

/// Why the cores are held back now, from the limit-reasons register.
pub fn why_perf_limit(reg: u64) -> u8 {
    why_bits(reg, &PERF_LIMIT_BITS)
}

/// A core's voltage in mV from IA32_PERF_STATUS (the field counts 1/8192 V). None when the processor leaves the
/// field empty or it isn't a voltage a core can run at.
pub fn core_mv(perf_status: u64) -> Option<i64> {
    let mv = ((perf_status >> 32) & 0xffff) as i64 * 1000 / 8192;
    (200..=2000).contains(&mv).then_some(mv)
}

/// Which of the registers this processor has, worked out once from /proc/cpuinfo. All false off Intel: AMD documents
/// no per-core voltage or limit-reason register Cinder could rely on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MsrPlan {
    pub voltage: bool,
    pub pkg_therm: bool,
    pub perf_limit: bool,
}

pub fn msr_plan(cpuinfo: &str) -> MsrPlan {
    // the first processor's entry speaks for all of them
    let field = |name: &str| cpuinfo.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim()));
    let intel = field("vendor_id") == Some("GenuineIntel") && field("cpu family") == Some("6");
    let model = field("model").and_then(|m| m.parse::<i64>().ok()).filter(|_| intel);
    // "pts" is the kernel's name for package thermal status (CPUID leaf 6)
    msr_plan_for(model, intel && field("flags").is_some_and(|f| f.split_whitespace().any(|x| x == "pts")))
}

/// The same from what CPUID says, for a system with no /proc/cpuinfo (the Windows hardware service): the model of an
/// Intel family-6 processor (None for any other) and whether it reports package thermal status (leaf 6 EAX bit 6).
pub fn msr_plan_for(model: Option<i64>, pkg_therm: bool) -> MsrPlan {
    MsrPlan {
        voltage: model.is_some_and(|m| PERF_LIMIT_MODELS.contains(&m) || VOLTAGE_MODELS.contains(&m)),
        pkg_therm,
        perf_limit: model.is_some_and(|m| PERF_LIMIT_MODELS.contains(&m)),
    }
}

/// One register of logical CPU `cpu`, read through the kernel's msr driver (root only). None when the driver isn't
/// loaded or the processor doesn't have the register: the read fails, which is never taken for a zero.
pub fn rdmsr(root: &Path, cpu: usize, reg: u64) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        let mut b = [0u8; 8];
        fs::File::open(root.join(format!("dev/cpu/{cpu}/msr"))).ok()?.read_exact_at(&mut b, reg).ok()?;
        Some(u64::from_le_bytes(b))
    }
    #[cfg(not(unix))]
    {
        let _ = (root, cpu, reg); // no msr driver outside Linux
        None
    }
}

/// What the helper reads from the registers every second, for its status file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CpuRegs {
    /// mV per logical CPU (0 where a core didn't answer); empty when none reports a voltage.
    pub core_mv: Vec<i64>,
    /// The reasons this PC can report (`WHY_*` bits); 0 when no register could be read, which means "can't tell".
    pub why_can: u8,
    /// The reasons in force now.
    pub why: u8,
}

pub fn read_regs(root: &Path, plan: MsrPlan, cpus: &[usize]) -> CpuRegs {
    read_regs_with(plan, cpus, |cpu, reg| rdmsr(root, cpu, reg))
}

/// `read_regs` over any way of reading register `reg` of logical CPU `cpu` (the Windows hardware service reads through
/// its driver): one decoding for both systems.
pub fn read_regs_with(plan: MsrPlan, cpus: &[usize], mut rd: impl FnMut(usize, u64) -> Option<u64>) -> CpuRegs {
    let mut out = CpuRegs::default();
    let cpus: Vec<usize> = cpus.iter().copied().filter(|c| *c < 4096).collect();
    if plan.voltage {
        out.core_mv = vec![0; cpus.iter().max().map_or(0, |m| m + 1)];
        for &c in &cpus {
            out.core_mv[c] = rd(c, MSR_PERF_STATUS).and_then(core_mv).unwrap_or(0);
        }
        if out.core_mv.iter().all(|mv| *mv == 0) {
            out.core_mv.clear();
        }
    }
    // shortcut: both registers are per package and only the first one is asked; read one core per package for
    // multi-socket boards
    let first = cpus.first().copied().unwrap_or(0);
    if plan.pkg_therm
        && let Some(reg) = rd(first, MSR_PKG_THERM)
    {
        out.why_can |= WHY_THERMAL | WHY_POWER;
        out.why |= why_pkg_therm(reg);
    }
    if plan.perf_limit
        && let Some(reg) = rd(first, MSR_PERF_LIMIT)
    {
        out.why_can |= WHY_THERMAL | WHY_POWER | WHY_CURRENT;
        out.why |= why_perf_limit(reg);
    }
    out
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

/// True when `cfg` sets anything on an AMD card.
pub fn has_amd(cfg: &Cfg) -> bool {
    GPU_KEYS.iter().any(|k| cfg.contains_key(*k))
}

/// True when `cfg` changes the graphics card (AMD keys, or NVIDIA ones while NVIDIA tuning is on).
pub fn has_gpu(cfg: &Cfg) -> bool {
    has_amd(cfg) || (nv_on(cfg) && NV_KEYS.iter().any(|k| cfg.contains_key(*k)))
}

/// Whether the helper waits for an AMD card's driver at start: when the tune sets that card, or a case fan follows a
/// graphics card's temperature and there is one (`present`). Only while the PC is starting (`first_start`): the
/// service isn't "ready" until the wait ends, and Apply waits for that. And not with overdrive off (`no_od`), when no
/// card ever shows up as tunable.
pub fn wait_for_amd(cfg: &Cfg, present: bool, first_start: bool, no_od: bool) -> bool {
    let fans = || fan_rules(cfg, &mut Vec::new()).values().any(|r| matches!(r, FanRule::Curve(Src::Gpu | Src::Both, _)));
    first_start && !no_od && (has_amd(cfg) || (present && fans()))
}

/// Why a case fan without a rule isn't under the motherboard's control: the helper's words, which the page looks for.
pub const FAN_NOT_BACK: &str = "the driver wouldn't put it back on motherboard control";

/// Why a tune for another AMD card isn't applied: what was stable there can crash this one.
pub const AMD_OTHER_CARD: &str = "the saved graphics settings were made for another card, so they weren't applied to this one. Open Tuning and its Graphics tab to use them here or to start over.";

/// The AMD settings in `cfg` belong to another card than the one with model `id` ("amd_id"; tunes from before 1.0 have
/// none and pass).
pub fn amd_other_card(cfg: &Cfg, id: &str) -> bool {
    has_amd(cfg) && cfg.get("amd_id").and_then(Value::as_str).is_some_and(|saved| saved != id)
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
    let temp = chip_temp(temp);
    let want = if !temp.is_finite() || temp >= FAN_PANIC_C.1 { 100 } else { curve_at(curve, temp).round() as i64 };
    prev.map_or(want, |p| want.max(p - EASE_DOWN)).clamp(lo, hi.max(lo))
}

/// Hand the fans back to the card's own control: with no curve, when the curve stops, and after a driver error. True
/// when every fan took it; false too when the driver doesn't answer (or the card has no fans to set).
pub fn nv_release_fans(nv: &Nvml, d: Device) -> bool {
    nv.fan_range(d).is_some_and(|(_, fans)| nv.auto_fans(d, fans))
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

/// A test's own folder, gone when the test is over. The process is in its name, as another test run may be going on.
#[cfg(test)]
pub struct TestDir(PathBuf);

#[cfg(test)]
impl TestDir {
    pub fn new(tag: &str) -> TestDir {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        TestDir(d)
    }
}

#[cfg(test)]
impl std::ops::Deref for TestDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const FILES: &[(&str, &str)] = &[
        ("vendor", "0x1002\n"),
        ("device", "0x744c\n"),
        ("subsystem_vendor", "0x1da2\n"),
        ("subsystem_device", "0xe471\n"),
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

    fn fake_gpu(tag: &str) -> TestDir {
        let d = TestDir::new(tag);
        for (rel, text) in FILES {
            let p = d.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        d
    }

    #[test]
    fn a_tests_folder_goes_with_it() {
        let d = fake_gpu("gone");
        let path = d.to_path_buf();
        assert!(path.join("vendor").exists());
        drop(d);
        assert!(!path.exists());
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
        assert_eq!(st.id, "1002744c:1da2e471");
    }

    /// Everything `put` wrote since the last look.
    fn written() -> Vec<String> {
        PUT.take()
    }

    #[test]
    fn applies_valid_and_stock() {
        let d = fake_gpu("valid");
        let cfg = obj(json!({"power_w": 460, "sclk_max": 3160, "mclk_max": 1250, "voltage_offset_mv": -75, "profile": 1,
                             "zero_rpm": false, "fan_min_pwm": 20, "fan_curve": [[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]]}));
        assert_eq!(apply(&d, &cfg), Vec::<String>::new());
        assert_eq!(cap(&d), "460000000");
        assert_eq!(written(), [
            "power_dpm_force_performance_level manual", "pp_power_profile_mode 1", "power1_cap 460000000",
            "pp_od_clk_voltage r", "pp_od_clk_voltage vo -75", "pp_od_clk_voltage s 1 3160", "pp_od_clk_voltage m 1 1250", "pp_od_clk_voltage c",
            "fan_zero_rpm_enable 0", "fan_zero_rpm_enable c", "fan_minimum_pwm 20", "fan_minimum_pwm c",
            "fan_curve 0 40 20", "fan_curve 1 60 35", "fan_curve 2 75 55", "fan_curve 3 85 100", "fan_curve 4 95 100", "fan_curve c",
        ]);
        let d = fake_gpu("stock");
        assert_eq!(apply(&d, &Cfg::new()), Vec::<String>::new());
        assert_eq!(cap(&d), "400000000"); // empty config = stock
        let stock = ["pp_od_clk_voltage r", "pp_od_clk_voltage c", "fan_zero_rpm_enable r", "fan_zero_rpm_enable c", "fan_minimum_pwm r", "fan_minimum_pwm c", "fan_curve r", "fan_curve c"];
        assert_eq!(written(), [&["power_dpm_force_performance_level auto", "power1_cap 400000000"][..], &stock[..]].concat());
    }

    #[test]
    fn a_card_without_fan_files_applies_cleanly() {
        // RX 6000 and older have no fan_ctrl files at all
        let d = fake_gpu("rx6000");
        fs::remove_dir_all(d.join("gpu_od")).unwrap();
        let tuned = obj(json!({"power_w": 460, "zero_rpm": true})); // earlier versions offered Zero RPM on every card
        for cfg in [&Cfg::new(), &tuned] {
            assert_eq!(apply(&d, cfg), Vec::<String>::new());
        }
        assert!(!d.join("gpu_od").exists() && !written().iter().any(|w| w.starts_with("fan_")));
        let st = read_state(&d);
        assert_eq!((st.zero_rpm, drift(&st, &tuned)), (None, vec![]), "so the guard has nothing to put back");
        // a fan setting from another card is named, with the way to get rid of it
        let errs = apply(&d, &obj(json!({"power_w": 460, "fan_min_pwm": 30, "fan_curve": [[40, 20], [60, 35]]})));
        assert!(errs.len() == 2 && errs[0].starts_with("fan_min_pwm=30 left out") && errs[1].starts_with("fan_curve left out"), "{errs:?}");
        // RX 7000 before kernel 6.13: a fan curve, but no Zero RPM
        let d = fake_gpu("rx7000-6.8");
        fs::remove_file(d.join("gpu_od/fan_ctrl/fan_zero_rpm_enable")).unwrap();
        written();
        assert_eq!(apply(&d, &tuned), Vec::<String>::new());
        assert!(!d.join("gpu_od/fan_ctrl/fan_zero_rpm_enable").exists());
        assert!(written().ends_with(&["fan_minimum_pwm r", "fan_minimum_pwm c", "fan_curve r", "fan_curve c"].map(String::from)));
    }

    #[test]
    fn cards_that_list_clock_steps_get_no_clock_limits() {
        // an RX 580: every step with its voltage, and no fan files
        let d = fake_gpu("rx580");
        fs::remove_dir_all(d.join("gpu_od")).unwrap();
        fs::write(d.join("pp_od_clk_voltage"), "OD_SCLK:\n0:        300MHz        750mV\n1:        600MHz        769mV\n2:        900MHz        887mV\n7:       1366MHz       1150mV\nOD_MCLK:\n0:        300MHz        750mV\n1:       1000MHz        800mV\n2:       2000MHz        950mV\nOD_RANGE:\nSCLK:     300MHz       2000MHz\nMCLK:     300MHz       2250MHz\nVDDC:     750mV        1200mV\n").unwrap();
        let st = read_state(&d);
        assert_eq!((st.sclk_max, st.mclk_max, st.sclk_range, st.mclk_range), (None, None, None, None));
        assert_eq!((st.power_w, st.power_range), (Some(460), Some((360, 460))), "the power limit works");
        // a clock an earlier version saved: the guard has nothing to compare, and applying says it's left out
        let saved = obj(json!({"power_w": 460, "sclk_max": 1400}));
        assert_eq!(drift(&st, &saved), Vec::<&str>::new());
        written();
        let errs = apply(&d, &saved);
        assert!(errs.len() == 1 && errs[0].starts_with("sclk_max=1400 left out"), "{errs:?}");
        assert_eq!(written(), ["power_dpm_force_performance_level auto", "power1_cap 460000000", "pp_od_clk_voltage r", "pp_od_clk_voltage c"]);
    }

    #[test]
    fn rejects_bad_values() {
        let d = fake_gpu("bad");
        let bad = obj(json!({"power_w": 9999, "sclk_max": "3000; rm -rf /", "mclk_max": 1.5, "voltage_offset_mv": 50, "profile": 6,
                             "zero_rpm": 2, "fan_min_pwm": 5, "fan_curve": [[40, 20]]}));
        let errs = apply(&d, &bad);
        assert_eq!(errs.len(), 8, "{errs:?}"); // every bad value rejected...
        assert_eq!(cap(&d), "460000000"); // ...and nothing out of range written
        let written = written();
        assert!(written.iter().all(|w| w.ends_with(" auto") || w.ends_with(" r") || w.ends_with(" c")), "{written:?}");
    }

    #[test]
    fn a_fan_curve_that_slows_down_as_it_heats_up_is_refused() {
        let st = read_state(&fake_gpu("curve"));
        let mut errs = Vec::new();
        for falling in [json!([[95, 16], [85, 16], [75, 100], [60, 100], [40, 100]]), json!([[40, 20], [60, 35], [75, 55], [85, 50], [95, 100]]), json!([[40, 20], [75, 35], [60, 55], [85, 60], [95, 100]])] {
            assert_eq!(valid_curve(&mut errs, &falling, &st), None);
        }
        assert!(errs.len() == 3 && errs.iter().all(|e| e.contains("don't fall")), "{errs:?}");
        // a card's own curve can hold a temperature or a speed over two points
        assert!(valid_curve(&mut errs, &json!([[40, 20], [40, 20], [75, 55], [85, 100], [95, 100]]), &st).is_some());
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
    fn a_sleeping_card_is_left_alone_and_its_tune_isnt_lost() {
        let d = fake_gpu("asleep-tune");
        let cfg = obj(json!({"power_w": 460, "sclk_max": 3160, "mclk_max": 1250, "voltage_offset_mv": -75, "profile": 1, "zero_rpm": false,
                             "fan_min_pwm": 20, "fan_curve": [[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]]}));
        assert!(read_awake(&d).is_some_and(|st| st == read_state(&d) && drift(&st, &cfg).is_empty())); // no power folder: always on
        fs::create_dir_all(d.join("power")).unwrap();
        fs::write(d.join("power/runtime_status"), "suspended\n").unwrap();
        assert_eq!(read_awake(&d), None);
        // what a kernel that refuses such reads gives: nothing is known, so nothing was dropped
        assert_eq!(drift(&State::default(), &cfg), Vec::<&str>::new());
        // applying wakes the card before anything is read from it. Here the file that does it is also the one the
        // stock power limit is read from: read first, the limit would go back to 400 W
        let level = d.join("power_dpm_force_performance_level");
        fs::remove_file(&level).unwrap();
        fs::hard_link(d.join("hwmon/hwmon9/power1_cap_default"), &level).unwrap();
        apply(&d, &Cfg::new());
        assert_eq!((rd(&level).trim(), cap(&d).as_str()), ("auto", "460000000"));
        fs::write(d.join("power/runtime_status"), "active\n").unwrap();
        assert!(read_awake(&d).is_some());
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
            assert!(!hold_after_reset(&mut cfg, st, &[], &mut seen));
            assert_eq!(cfg, tuned);
        }
        assert!(seen);
        assert!(hold_after_reset(&mut cfg, &reset, &[], &mut seen));
        assert_eq!(cfg, obj(json!({"power_w": 430})));
        assert!(drift(&reset, &cfg).is_empty()); // so the guard puts nothing back
    }

    #[test]
    fn a_refused_clock_doesnt_hide_a_gpu_reset() {
        // a memory clock saved on a bigger card is above this one's range; the voltage offset was taken
        let tuned = obj(json!({"power_w": 430, "mclk_max": 2600, "voltage_offset_mv": -100}));
        let applied = State { power_w: Some(430), mclk_max: Some(1250), voltage_offset_mv: Some(-100), ..Default::default() };
        let refused = drift(&applied, &tuned);
        assert_eq!(refused, ["memory clock"]);
        let (mut cfg, mut seen) = (tuned.clone(), false);
        assert!(!hold_after_reset(&mut cfg, &applied, &refused, &mut seen) && cfg == tuned);
        let reset = State { voltage_offset_mv: Some(0), ..applied.clone() };
        assert!(hold_after_reset(&mut cfg, &reset, &refused, &mut seen), "what most likely crashed the card stays off");
        assert_eq!(cfg, obj(json!({"power_w": 430})));
        // a card that took none of them has nothing to show a reset by
        let (mut cfg, mut seen) = (tuned.clone(), false);
        for _ in 0..2 {
            assert!(!hold_after_reset(&mut cfg, &reset, &["memory clock", "voltage offset"], &mut seen) && !seen);
        }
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

    #[test]
    fn the_energy_zone_is_picked_by_its_name_not_by_the_folders_order() {
        // (the tests' folders can't be named "intel-rapl:0" on Windows)
        for order in [["intel-rapl-mmio-0", "intel-rapl-0", "intel-rapl-1", "intel-rapl-0-0"], ["intel-rapl-0-0", "intel-rapl-1", "intel-rapl-0", "intel-rapl-mmio-0"]] {
            let d = TestDir::new("energy-zone");
            for zone in order {
                fs::create_dir_all(d.join(zone)).unwrap();
                let name = match zone {
                    "intel-rapl-1" => "package-1",
                    "intel-rapl-0-0" => "core",
                    _ => "package-0", // the laptop's two ways to the same counter
                };
                fs::write(d.join(zone).join("name"), format!("{name}\n")).unwrap();
                fs::write(d.join(zone).join("energy_uj"), "1\n").unwrap();
            }
            assert_eq!(energy_zone(&d), Some(d.join("intel-rapl-0")), "the zone the power limits are set on");
            // a zone that can't be read as one (no counter) isn't picked for its name
            fs::remove_file(d.join("intel-rapl-0/energy_uj")).unwrap();
            assert_eq!(energy_zone(&d), Some(d.join("intel-rapl-mmio-0")));
            fs::remove_file(d.join("intel-rapl-mmio-0/energy_uj")).unwrap();
            assert_eq!(energy_zone(&d), Some(d.join("intel-rapl-1")), "another socket's before none");
        }
        assert_eq!(energy_zone(&TestDir::new("energy-zone-none")), None);
    }

    #[test]
    fn processor_power_from_two_readings_of_the_energy_counter() {
        assert_eq!(watts(1e6, 66e6, 262e9, 1.0, 5.0), Some(65.0));
        assert_eq!(watts(1e6, 66e6, 262e9, 2.0, 5.0), Some(32.5));
        assert_eq!(watts(262e9 - 5e6, 60e6, 262e9, 1.0, 5.0), Some(65.0), "the counter started over");
        assert_eq!(watts(100e9, 5e6, 262e9, 1.0, 5.0), None, "reset by a sleep, not a 162 kW processor");
        assert_eq!([watts(5e6, 5e6, 262e9, 0.0, 5.0), watts(5e6, 6e6, 262e9, 0.01, 5.0)], [None, None], "too close together to measure");
        // the PC slept for ten minutes at 2 W: that isn't 1200 W for a second, and it isn't the power now either
        assert_eq!(watts(1e6, 1201e6, 262e9, 601.0, 5.0), None);
        assert_eq!(watts(1e6, 1201e6, 262e9, 601.0, 30.0), None);
        // a short one inside the limit is averaged over all of its time, asleep included
        assert_eq!(watts(1e6, 41e6, 262e9, 20.0, 30.0), Some(2.0));
    }

    #[cfg(unix)]
    fn fake_cpu(tag: &str) -> TestDir {
        let d = TestDir::new(&format!("cpu-{tag}"));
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

    #[cfg(unix)]
    #[test]
    fn a_clock_range_upside_down_doesnt_stop_the_service() {
        let d = fake_cpu("upside-down");
        for c in [0, 1] {
            fs::write(cpufreq(&d, c).join("cpuinfo_max_freq"), "400000\n").unwrap(); // the bottom is 800000
        }
        let (st, cfg) = (read_cpu(&d), [("cpu_p_max_mhz".to_string(), 4700.into()), ("cpu_e_max_mhz".to_string(), 3000.into())].into_iter().collect::<Cfg>());
        assert_eq!(st.groups.iter().map(|g| (g.range, g.cpus.len())).collect::<Vec<_>>(), [((800, 400), 2), ((800, 3900), 1)]);
        assert_eq!(cpu_drift(&st, &cfg), ["E-core max clock"], "nothing can be set on the P-cores");
        assert_eq!(apply_cpu(&d, &cfg, &st.stock()).len(), 1, "and that is said");
        let max = |c| rd(cpufreq(&d, c).join("scaling_max_freq")).trim().to_string();
        assert_eq!([max(0), max(1), max(2)], ["5100000", "5100000", "3000000"]);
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
        assert_eq!(cpu_drift(&st, &obj(json!({"cpu_pl1_w": 100, "cpu_pl2_w": 190, "cpu_e_max_mhz": 2000}))), ["sustained power limit (PL1)", "E-core max clock"]);
        assert_eq!(cpu_drift(&st, &obj(json!({"cpu_pl1_w": 125, "cpu_pl2_w": 200, "cpu_p_max_mhz": 3000}))), ["boost power limit (PL2)", "P-core max clock"]);
        // hostile values: nothing written
        let bad = obj(json!({"cpu_pl1_w": 5000, "cpu_pl2_w": "190; reboot", "cpu_p_max_mhz": -1, "cpu_turbo": "yes", "cpu_epp": "../../x"}));
        assert_eq!(apply_cpu(&d, &bad, &stock).len(), 5);
        assert_eq!(read_cpu(&d).pl1_uw, Some(125_000_000));
        // a boost limit below the sustained one: the page never saves that pair, and the helper sets neither of it
        let upside_down = obj(json!({"cpu_pl1_w": 150, "cpu_pl2_w": 95, "cpu_turbo": false, "cpu_p_max_mhz": 4700, "cpu_e_max_mhz": 4500, "cpu_epp": "balance_power"}));
        assert_eq!(apply_cpu(&d, &upside_down, &stock), ["cpu_pl2_w=95 rejected (below cpu_pl1_w=150): neither power limit was changed"]);
        let st = read_cpu(&d);
        assert_eq!((st.pl1_uw, st.pl2_uw), (Some(125_000_000), Some(190_000_000)), "what was in force stays");
        assert!(cpu_drift(&st, &upside_down).is_empty(), "and the guard has nothing to put back");
        // equal limits are a pair like any other, and one limit alone is checked on its own
        assert_eq!(apply_cpu(&d, &obj(json!({"cpu_pl1_w": 120, "cpu_pl2_w": 120})), &stock), Vec::<String>::new());
        assert_eq!(apply_cpu(&d, &obj(json!({"cpu_pl2_w": 60})), &stock), Vec::<String>::new());
        assert_eq!((read_cpu(&d).pl1_uw, read_cpu(&d).pl2_uw), (Some(4_095_000_000), Some(60_000_000)));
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

    #[cfg(unix)]
    #[test]
    fn a_top_clock_the_kernel_rounds_down_is_no_error() {
        // acpi-cpufreq names 5100 MHz as the top and keeps the 3700 MHz of its table: /dev/null stands in for a file
        // that doesn't read back what was written
        let d = fake_cpu("acpi");
        let stock = read_cpu(&d).stock();
        for c in [0, 1] {
            fs::remove_file(cpufreq(&d, c).join("scaling_max_freq")).unwrap();
            std::os::unix::fs::symlink("/dev/null", cpufreq(&d, c).join("scaling_max_freq")).unwrap();
        }
        assert_eq!(apply_cpu(&d, &Cfg::new(), &stock), Vec::<String>::new());
        assert_eq!(apply_cpu(&d, &obj(json!({"cpu_p_max_mhz": 4500})), &stock), ["P-core max clock: the processor didn't take the new value"], "a limit the user set");
        // a write that fails still says so, once for all cores
        for c in [0, 1] {
            fs::remove_file(cpufreq(&d, c).join("scaling_max_freq")).unwrap();
            fs::create_dir(cpufreq(&d, c).join("scaling_max_freq")).unwrap();
        }
        let errs = apply_cpu(&d, &Cfg::new(), &stock);
        assert!(errs.len() == 1 && errs[0].starts_with("P-core max clock couldn't be set"), "{errs:?}");
    }

    #[cfg(unix)]
    #[test]
    fn stock_top_clocks_are_recorded_while_boost_is_on() {
        let d = fake_cpu("tops");
        let stock = read_cpu(&d).stock();
        assert_eq!(stock.tops, vec![5100, 3900]);
        assert_eq!(CpuStock::from_json(&stock.to_json()), stock);
        // boost off: the kernel now reports the base clocks as each core's top, which isn't the processor's stock
        fs::write(d.join("sys/devices/system/cpu/intel_pstate/no_turbo"), "1\n").unwrap();
        for (c, base) in [(0, 3600000), (1, 3600000), (2, 2700000)] {
            fs::write(cpufreq(&d, c).join("cpuinfo_max_freq"), format!("{base}\n")).unwrap();
        }
        let off = read_cpu(&d);
        assert_eq!((off.groups[0].range.1, off.stock().tops), (3600, Vec::<i64>::new()));
        // a saved P-core limit above the lowered top is clamped to it, and that isn't drift
        let cfg = obj(json!({"cpu_turbo": false, "cpu_p_max_mhz": 4700}));
        assert_eq!(apply_cpu(&d, &cfg, &stock), Vec::<String>::new());
        assert!(cpu_drift(&read_cpu(&d), &cfg).is_empty());
        // a record that isn't one gives no tops rather than odd ones
        for bad in [json!({"tops": [5100, "x"]}), json!({"tops": [99999, 3900]}), json!({"tops": 5}), json!([1, 2]), json!(null)] {
            assert_eq!(CpuStock::from_json(&bad).tops, Vec::<i64>::new(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_setting_the_firmware_refuses_is_reported_not_swallowed() {
        let d = fake_cpu("locked");
        let stock = read_cpu(&d).stock();
        let zone = d.join("sys/class/powercap/intel-rapl:0");
        // PL1 takes the write and keeps its own value; PL2 can't be written at all; the limits are switched off
        fs::remove_file(zone.join("constraint_0_power_limit_uw")).unwrap();
        std::os::unix::fs::symlink("/dev/null", zone.join("constraint_0_power_limit_uw")).unwrap();
        fs::remove_file(zone.join("constraint_1_power_limit_uw")).unwrap();
        fs::create_dir(zone.join("constraint_1_power_limit_uw")).unwrap();
        fs::write(zone.join("enabled"), "0\n").unwrap();
        // both P-cores refuse a clock limit: one line, not one per core
        for c in [0, 1] {
            fs::remove_file(cpufreq(&d, c).join("scaling_max_freq")).unwrap();
            fs::create_dir(cpufreq(&d, c).join("scaling_max_freq")).unwrap();
        }
        let errs = apply_cpu(&d, &obj(json!({"cpu_pl1_w": 95, "cpu_pl2_w": 140, "cpu_p_max_mhz": 4500})), &stock);
        assert_eq!(errs.len(), 4, "{errs:?}");
        assert_eq!(errs[0], "sustained power limit (PL1): the processor didn't take the new value");
        assert!(errs[1].starts_with("boost power limit (PL2) couldn't be set"), "{errs:?}");
        assert!(errs[2].contains("switched off in the firmware"), "{errs:?}");
        assert!(errs[3].starts_with("P-core max clock couldn't be set"), "{errs:?}");
        // root ignores file modes, so the locked case only shows when the tests run as a user
        if my_uid() != 0 {
            use std::os::unix::fs::PermissionsExt;
            let f = d.join("sys/devices/system/cpu/intel_pstate/no_turbo");
            fs::set_permissions(&f, fs::Permissions::from_mode(0o444)).unwrap();
            assert_eq!(apply_cpu(&d, &obj(json!({"cpu_turbo": false})), &stock)[0], "boost is locked by the firmware (BIOS), so it wasn't changed");
        } else {
            eprintln!("skipped: the locked case can't be tested as root");
        }
        // a file that takes the value raises nothing
        let f = d.join("value");
        let mut errs = Vec::new();
        fs::write(&f, "0\n").unwrap();
        put_checked(&mut errs, &f, 4_700_000, "P-core max clock", (1000, " MHz"));
        assert_eq!(errs, Vec::<String>::new());
    }

    #[test]
    fn registers_decode_to_limit_reasons_and_voltage() {
        let (t, p, c) = (WHY_THERMAL, WHY_POWER, WHY_CURRENT);
        // package thermal status: status bits count, the sticky logs beside them and the temperature readout don't
        for (reg, want) in [(0u64, 0u8), (1, t), (1 << 1, 0), (1 << 2, t), (1 << 3, 0), (1 << 4, t), (1 << 5, 0), (1 << 10, p), (1 << 11, 0), (0x7f << 16, 0), (1 | 1 << 10, t | p), (u64::MAX, t | p)] {
            assert_eq!(why_pkg_therm(reg), want, "{reg:#x}");
        }
        // limit reasons: normal running (bits 4, 12, 13) and the log half aren't reasons
        for (reg, want) in [(0u64, 0u8), (1, t), (1 << 1, t), (1 << 4, 0), (1 << 5, t), (1 << 6, t), (1 << 7, c), (1 << 8, c), (1 << 10, p), (1 << 11, p), (1 << 12, 0), (1 << 13, 0), (0xffff << 16, 0), (u64::MAX, t | p | c)] {
            assert_eq!(why_perf_limit(reg), want, "{reg:#x}");
        }
        // voltage: bits 47:32 in 1/8192 V; the clock ratio below and anything above are ignored
        for (reg, want) in [(0u64, None), (8192 << 32, Some(1000)), (10240 << 32 | 0x2f00, Some(1250)), (0xffff_0000_0000_0000 | 9830 << 32, Some(1199)), (0xffff << 32, None), (1000 << 32, None)] {
            assert_eq!(core_mv(reg), want, "{reg:#x}");
        }
    }

    #[test]
    fn only_intel_core_processors_are_asked_for_their_registers() {
        let info = |vendor: &str, family: u32, model: u32, flags: &str| format!("processor\t: 0\nvendor_id\t: {vendor}\ncpu family\t: {family}\nmodel\t\t: {model}\nmodel name\t: Some CPU\nflags\t\t: fpu {flags} sse2\n\nprocessor\t: 1\nvendor_id\t: Other\n");
        let all = MsrPlan { voltage: true, pkg_therm: true, perf_limit: true };
        assert_eq!(msr_plan(&info("GenuineIntel", 6, 151, "dts pts hwp")), all);
        // before Skylake: no limit-reasons register at 0x64F
        assert_eq!(msr_plan(&info("GenuineIntel", 6, 42, "pts")), MsrPlan { perf_limit: false, ..all });
        assert_eq!(msr_plan(&info("GenuineIntel", 6, 151, "dts hwp_pts")), MsrPlan { pkg_therm: false, ..all });
        // before Sandy Bridge (a Core 2), an Atom, a model newer than the list: the voltage field isn't documented
        // for them, so no core voltage is read (and none shown) rather than whatever else those bits hold
        for model in [23, 15, 26, 55, 92, 190, 0, 9999] {
            assert_eq!(msr_plan(&info("GenuineIntel", 6, model, "pts")), MsrPlan { pkg_therm: true, ..Default::default() }, "model {model}");
        }
        for other in [info("AuthenticAMD", 25, 97, "pts"), info("GenuineIntel", 15, 6, "pts"), String::new(), "vendor_id\ncpu family : six\n:::\n".to_string()] {
            assert_eq!(msr_plan(&other), MsrPlan::default(), "{other:?}");
        }
    }

    /// A stand-in for /dev/cpu/N/msr: a sparse file with each register's 8 bytes at its own number, read like the device.
    #[cfg(unix)]
    fn fake_msr(d: &Path, cpu: usize, regs: &[(u64, u64)]) {
        use std::os::unix::fs::FileExt;
        fs::create_dir_all(d.join(format!("dev/cpu/{cpu}"))).unwrap();
        let f = fs::File::create(d.join(format!("dev/cpu/{cpu}/msr"))).unwrap();
        for (reg, value) in regs {
            f.write_all_at(&value.to_le_bytes(), *reg).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn registers_are_read_per_core_and_a_failed_read_means_cannot_tell() {
        let d = TestDir::new("msr");
        let all = MsrPlan { voltage: true, pkg_therm: true, perf_limit: true };
        // no msr driver at all: nothing known, which isn't "not limited"
        assert_eq!(read_regs(&d, all, &[0, 1]), CpuRegs::default());
        fake_msr(&d, 0, &[(MSR_PERF_STATUS, 10240 << 32 | 0x2f00), (MSR_PKG_THERM, 1 << 10 | 1 << 1), (MSR_PERF_LIMIT, 1 << 7 | 1 << 12 | 1 << 16)]);
        fake_msr(&d, 1, &[(MSR_PERF_STATUS, 0x2f00)]); // answers, with the voltage field empty
        fake_msr(&d, 3, &[]); // an empty file: every read comes up short
        let regs = read_regs(&d, all, &[0, 1, 2, 3, usize::MAX]);
        assert_eq!(regs, CpuRegs { core_mv: vec![1250, 0, 0, 0], why_can: WHY_THERMAL | WHY_POWER | WHY_CURRENT, why: WHY_POWER | WHY_CURRENT });
        // a processor without the registers isn't asked
        assert_eq!(read_regs(&d, MsrPlan::default(), &[0, 1]), CpuRegs::default());
        // the package registers unreadable: voltages still come, the reasons stay unknown
        assert_eq!(read_regs(&d, all, &[1]), CpuRegs { core_mv: vec![], why_can: 0, why: 0 });
        fake_msr(&d, 1, &[(MSR_PERF_STATUS, 9011 << 32)]);
        assert_eq!(read_regs(&d, all, &[1, 0]), CpuRegs { core_mv: vec![1250, 1099], why_can: 0, why: 0 });
        assert_eq!((rdmsr(&d, 0, MSR_PERF_LIMIT), rdmsr(&d, 3, MSR_PERF_STATUS), rdmsr(&d, 9, 0)), (Some(1 << 7 | 1 << 12 | 1 << 16), None, None));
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
    fn fake_root(tag: &str) -> TestDir {
        let mut d = TestDir::new(tag);
        d.0 = d.canonicalize().unwrap();
        d
    }

    #[cfg(unix)]
    #[test]
    fn an_apu_isnt_tuned() {
        let d = fake_root("apu");
        let apu = fake_card(&d, 1, "amdgpu", &[("temp1_input", "40000")]);
        fs::write(apu.join("pp_od_clk_voltage"), "OD_SCLK:\n").unwrap(); // every APU has the file, and refuses what's written to it
        fs::write(apu.join("gpu_metrics"), [0u8, 1, 2, 1]).unwrap();
        fs::write(apu.join("mem_info_vram_total"), "17163091968").unwrap(); // the BIOS can give it more than a card has
        assert_eq!(find_gpu_in(&d), None);
        fake_card(&d, 2, "nvidia", &[]);
        assert_eq!(find_gpu_in(&d), None);
        let card = |n: u32, vram: &str| {
            let card = fake_card(&d, n, "amdgpu", &[]);
            fs::write(card.join("pp_od_clk_voltage"), "OD_SCLK:\n").unwrap();
            fs::write(card.join("gpu_metrics"), [0u8, 1, 1, 3]).unwrap();
            fs::write(card.join("mem_info_vram_total"), vram).unwrap();
            card
        };
        let small = card(3, "8573157376");
        assert_eq!(find_gpu_in(&d), Some(small));
        let big = card(4, "17163091968");
        card(5, "4286578688");
        assert_eq!(find_gpu_in(&d), Some(big), "the one with the most memory");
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
        // a running card that reads 0 °C or less isn't answering: that's no reading either, never a cold card
        assert!(hottest_gpu(&gpu_temps(&d), |_| 0.0).is_nan());
        fs::write(d.join("sys/bus/pci/devices/0000:02:00.0/hwmon/hwmon2/temp1_input"), "0\n").unwrap();
        assert!(hottest_gpu(&gpu_temps(&d), |_| 71.0).is_nan());
        fs::write(d.join("sys/bus/pci/devices/0000:02:00.0/hwmon/hwmon2/temp1_input"), "61000\n").unwrap();
        assert_eq!([chip_temp(0.5), chip_temp(104.0)], [0.5, 104.0]);
        assert!(chip_temp(0.0).is_nan() && chip_temp(-40.0).is_nan() && chip_temp(f32::NAN).is_nan());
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
        let dir = TestDir::new("cfg");
        let p = dir.join("gpu-tune.json");
        fs::write(&p, r#"{"power_w": 400}"#).unwrap();
        let me = unsafe { libc::getuid() };
        assert_eq!(load_config(&p, Some(me)).unwrap().get("power_w"), Some(&json!(400)));
        assert!(load_config(&p, Some(me + 1)).is_err()); // not owned by the desktop user
        let link = dir.join("link.json");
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
    fn a_config_others_can_write_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let p = std::env::temp_dir().join(format!("cinder-ww-{}.json", std::process::id()));
        fs::write(&p, "{}").unwrap();
        let uid = unsafe { libc::getuid() };
        for mode in [0o666, 0o664, 0o646] {
            fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
            assert!(load_config(&p, Some(uid)).unwrap_err().contains("other users"), "{mode:o}");
        }
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_config(&p, Some(uid)).is_ok());
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn an_amd_tune_stays_with_its_card() {
        let tuned = obj(json!({"amd_id": "1002744c:1da2e471", "voltage_offset_mv": -75}));
        assert!(!amd_other_card(&tuned, "1002744c:1da2e471"));
        assert!(amd_other_card(&tuned, "10027550:1da2e489") && amd_other_card(&tuned, "1002744c:1eae7901"), "another model, or the same one from another maker");
        // one from before 1.0 names no card, and without graphics settings there's nothing to keep apart
        assert!(!amd_other_card(&obj(json!({"voltage_offset_mv": -75})), "1002744c:1da2e471"));
        assert!(!amd_other_card(&obj(json!({"amd_id": "1002744c:1da2e471", "cpu_pl1_w": 125})), "10027550:1da2e489"));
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
    }

    #[test]
    fn only_a_starting_pc_waits_for_its_amd_card() {
        let follows = |src: Src| obj(json!({"nv_pci": "0000:01:00.0", "case_fans": {"2": {"mode": "curve", "source": src.key(), "points": [[30, 30], [80, 100]]}}}));
        let tuned = obj(json!({"power_w": 300}));
        // at boot the card's driver may still be loading
        assert!(wait_for_amd(&tuned, false, true, false) && wait_for_amd(&follows(Src::Both), true, true, false));
        // nothing here uses the card, or there is none
        for (cfg, present) in [(Cfg::new(), true), (obj(json!({"nv_pci": "0000:01:00.0"})), true), (obj(json!({"cpu_pl1_w": 125})), true), (follows(Src::Cpu), true), (follows(Src::Both), false)] {
            assert!(!wait_for_amd(&cfg, present, true, false), "{cfg:?}");
        }
        // Apply and later starts look once, and with overdrive off the first Setup does too
        assert!(!wait_for_amd(&tuned, true, false, false) && !wait_for_amd(&tuned, true, true, true));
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
        assert!(hold_after_reset(&mut cfg, &State { sclk_max: Some(3160), ..Default::default() }, &[], &mut live));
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
        assert_eq!(nv_fan_pct(&curve, range, 0.0, None), 100, "0 °C is a sensor that isn't answering, not a cold card");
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
