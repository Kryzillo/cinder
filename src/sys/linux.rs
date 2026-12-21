//! Linux: CPU, memory, drives and network from /proc and /sys; graphics from amdgpu, i915/xe and nouveau sysfs, NVML
//! for NVIDIA; everything else hwmon has. `CINDER_FAKE_ROOT` points every /sys and /proc read at a fake tree, for the
//! hardware simulations the tests and beta testers run.

use crate::nvml::{self, Nvml};
use crate::sampler::{Core, Dimm, Disk, Info, Sample, Sensor, amd_limit, m, nvidia_limit};
use crate::tune::{asleep, by_label, is_apu};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Instant;

mod display;
pub use display::displays;

fn root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| std::env::var_os("CINDER_FAKE_ROOT").map_or_else(|| PathBuf::from("/"), PathBuf::from))
}

/// An absolute system path, inside the fake tree when there is one.
pub(crate) fn sys(p: &str) -> PathBuf {
    root().join(p.trim_start_matches('/'))
}

fn rd(p: impl AsRef<Path>) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn num(p: impl AsRef<Path>) -> f32 {
    rd(p).and_then(|s| s.parse::<f64>().ok()).map_or(f32::NAN, |v| v as f32)
}

/// hwmon directories in numeric order (hwmon2 before hwmon10).
fn hwmons() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(sys("/sys/class/hwmon")).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort_by_key(|p| p.to_string_lossy().rsplit("hwmon").next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX));
    v
}

fn labelled(hw: &Path, kind: &str, labels: &[&str]) -> Option<PathBuf> {
    labels.iter().find_map(|l| by_label(hw, kind, l))
}

/// A drivetemp chip's drive is a spinning hard drive: its device (the SCSI disk) lists the drive's block device.
fn spinning(hwmon: &Path) -> bool {
    fs::read_dir(hwmon.join("device/block")).into_iter().flatten().flatten().any(|b| rd(b.path().join("queue/rotational")).as_deref() == Some("1"))
}

fn pci_ids() -> String {
    ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|p| fs::read(sys(p)).ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Marketing name (libdrm's table for AMD, else pci.ids), board vendor and ids.
fn gpu_names(dev: &Path) -> (String, String, String) {
    let id = |f: &str| rd(dev.join(f)).unwrap_or_default().trim_start_matches("0x").to_uppercase();
    let (ven, did, rev, sv, sd) = (id("vendor"), id("device"), id("revision"), id("subsystem_vendor"), id("subsystem_device"));
    let ids = fs::read_to_string(sys("/usr/share/libdrm/amdgpu.ids")).unwrap_or_default();
    let mut name = ids.lines().find_map(|l| {
        let mut p = l.split(',').map(str::trim);
        (p.next()? == did && p.next()? == rev).then(|| p.next().map(str::to_string)).flatten()
    });
    let pci = pci_ids();
    let (mut vendor, mut in_ven) = (String::new(), false);
    for line in pci.lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if !line.starts_with('\t') {
            let (v, rest) = line.split_once("  ").unwrap_or((line, ""));
            if v.eq_ignore_ascii_case(&sv) {
                vendor = rest.trim().to_string();
            }
            in_ven = v.eq_ignore_ascii_case(&ven);
        } else if in_ven && name.is_none() && !line.starts_with("\t\t") {
            let (d, rest) = line.trim().split_once("  ").unwrap_or(("", ""));
            if d.eq_ignore_ascii_case(&did) {
                let rest = rest.trim();
                name = Some(rest.split_once('[').and_then(|(_, r)| r.split_once(']')).map_or(rest, |(n, _)| n).to_string());
            }
        }
    }
    for suffix in [" Incorporation", " Inc.", " Corporation", " Co., Ltd.", " Technology", " International"] {
        vendor = vendor.replace(suffix, "");
    }
    // a card newer than this PC's ID lists still gets a readable name
    let fallback = || format!("{} ({did})", match ven.as_str() { "1002" => "AMD Radeon graphics", "10DE" => "NVIDIA graphics", "8086" => "Intel graphics", _ => "Graphics card" });
    (name.unwrap_or_else(fallback), vendor, format!("{ven}:{did} rev {rev} · board {sv}:{sd}").to_lowercase())
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// A graphics card found under /sys/class/drm.
#[derive(Clone, Debug)]
struct Found {
    /// PCI address, "0000:03:00.0".
    key: String,
    dev: PathBuf,
    /// /sys/class/drm/cardN (Intel keeps its clock files there).
    card: PathBuf,
    driver: String,
    integrated: bool,
}

fn is_pci(k: &str) -> bool {
    let b = k.as_bytes();
    b.len() == 12 && b[4] == b':' && b[7] == b':' && b[10] == b'.'
}

/// Every PCI graphics card, cards before integrated graphics.
/// An AMD graphics card (not integrated graphics) that GPU tuning can work with.
/// shortcut: found once per run; a card plugged in while Cinder runs (eGPU) shows after a restart
pub fn amd_graphics_card() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| find_gpus().iter().any(|f| f.driver == "amdgpu" && !f.integrated))
}

fn find_gpus() -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    for e in fs::read_dir(sys("/sys/class/drm")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.strip_prefix("card").is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let Ok(dev) = fs::canonicalize(e.path().join("device")) else { continue };
        let Some(key) = dev.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|k| is_pci(k)) else { continue };
        if out.iter().any(|f| f.key == key) {
            continue;
        }
        let driver = fs::read_link(dev.join("driver")).ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        let integrated = match driver.as_str() {
            "i915" | "xe" => key.starts_with("0000:00:"),
            "amdgpu" => is_apu(&dev),
            _ => false,
        };
        out.push(Found { key, dev, card: e.path(), driver, integrated });
    }
    let rank = |d: &str| match d {
        "nvidia" | "amdgpu" => 0,
        "xe" | "i915" | "nouveau" => 1,
        "radeon" => 2,
        _ => 3,
    };
    out.sort_by_key(|f| (f.integrated, rank(&f.driver), f.key.clone()));
    out
}

/// Intel graphics busy time from DRM fdinfo: their drivers have no busy-% file, so this adds up the render engine
/// time of every client of the card. Only this user's processes are readable, which covers games.
#[derive(Default)]
struct Busy {
    /// pid -> fd numbers that point at /dev/dri, rescanned every few passes.
    fds: HashMap<u32, Vec<String>>,
    prev: Option<(u64, u64, u64, Instant)>,
    pass: u64,
}

impl Busy {
    fn percent(&mut self, pci: &str) -> f32 {
        let rescan = self.pass % 5 == 0;
        self.pass += 1;
        let (mut ns, mut cycles, mut total, mut seen) = (0u64, 0u64, 0u64, HashSet::new());
        let mut alive = HashSet::new();
        for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            alive.insert(pid);
            if rescan || !self.fds.contains_key(&pid) {
                let fds = fs::read_dir(e.path().join("fd")).into_iter().flatten().flatten();
                let fds = fds.filter(|f| fs::read_link(f.path()).is_ok_and(|l| l.starts_with("/dev/dri/")));
                self.fds.insert(pid, fds.map(|f| f.file_name().to_string_lossy().into_owned()).collect());
            }
            for fd in &self.fds[&pid] {
                let Ok(info) = fs::read_to_string(e.path().join("fdinfo").join(fd)) else { continue };
                let (mut client, mut mine, mut c_ns, mut c_cyc, mut c_tot) = (None, false, 0, 0, 0);
                for line in info.lines() {
                    let Some((k, v)) = line.split_once(':') else { continue };
                    let v = v.trim();
                    let n = v.split_ascii_whitespace().next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                    match k {
                        "drm-pdev" => mine = v.eq_ignore_ascii_case(pci),
                        "drm-client-id" => client = Some(n),
                        "drm-engine-render" => c_ns = n,
                        "drm-cycles-rcs" => c_cyc = n,
                        "drm-total-cycles-rcs" => c_tot = n,
                        _ => {}
                    }
                }
                if mine && client.is_none_or(|c| seen.insert(c)) {
                    ns += c_ns;
                    cycles += c_cyc;
                    total = total.max(c_tot);
                }
            }
        }
        self.fds.retain(|p, _| alive.contains(p));
        let now = Instant::now();
        let out = match self.prev {
            // xe counts GPU cycles against a timestamp; i915 counts nanoseconds
            Some((pc, pt, _, _)) if total > pt && cycles >= pc => (cycles - pc) as f32 / (total - pt) as f32 * 100.0,
            Some((_, _, pns, t)) if total == 0 => ns.saturating_sub(pns) as f32 / now.duration_since(t).as_nanos().max(1) as f32 * 100.0,
            _ => f32::NAN,
        };
        self.prev = Some((cycles, total, ns, now));
        out.clamp(0.0, 100.0)
    }
}

enum Kind {
    Amd { edge: Option<PathBuf>, hot: Option<PathBuf>, mem: Option<PathBuf>, sclk: Option<PathBuf>, mclk: Option<PathBuf> },
    Nvidia(Option<(Nvml, nvml::Device)>),
    Intel { act: Option<PathBuf>, temp: Option<PathBuf>, vram_temp: Option<PathBuf>, busy: Busy },
    /// nouveau, radeon and virtual GPUs: whatever hwmon has.
    Other,
}

struct Gpu {
    f: Found,
    hw: Option<PathBuf>,
    kind: Kind,
    /// Energy counter reading (µJ) and when, for cards that report energy rather than power (Intel).
    energy: Option<(f64, Instant)>,
    /// The last fan speed read. Intel's drivers count pulses since the previous read of the file, so a second
    /// reader in the same second would get next to nothing: the Sensors page shows this instead.
    fan: f32,
}

impl Gpu {
    fn open(f: Found, safe: bool) -> Gpu {
        let hw = if asleep(&f.dev) { None } else { crate::tune::hwmon(&f.dev) };
        let h = hw.clone().unwrap_or_default();
        let kind = match f.driver.as_str() {
            "amdgpu" => Kind::Amd {
                edge: by_label(&h, "temp", "edge"),
                hot: by_label(&h, "temp", "junction"),
                mem: by_label(&h, "temp", "mem"),
                sclk: by_label(&h, "freq", "sclk"),
                mclk: by_label(&h, "freq", "mclk"),
            },
            "nvidia" if !safe => Kind::Nvidia(Nvml::load().and_then(|n| n.by_pci(&f.key).map(|d| (n, d)))),
            "nvidia" => Kind::Nvidia(None),
            "i915" | "xe" => Kind::Intel {
                act: [f.card.join("gt_act_freq_mhz"), f.dev.join("tile0/gt0/freq0/act_freq")].into_iter().find(|p| p.exists()),
                temp: crate::tune::intel_temp(&h),
                vram_temp: by_label(&h, "temp", "vram"),
                busy: Busy::default(),
            },
            _ => Kind::Other,
        };
        Gpu { f, hw, kind, energy: None, fan: f32::NAN }
    }

    /// The NVIDIA card's tuning controls (reading them needs no root). Not while it sleeps: NVML would wake it.
    fn nv_tune(&self) -> Option<crate::tune::NvState> {
        match &self.kind {
            _ if asleep(&self.f.dev) => None,
            Kind::Nvidia(Some((nv, d))) => Some(crate::tune::nv_state(nv, *d, &self.f.key)),
            _ => None,
        }
    }

    /// Fills the GPU metrics of `s`.
    fn sample(&mut self, s: &mut Sample) {
        if asleep(&self.f.dev) {
            s.gpu_asleep = true;
            return;
        }
        let v = &mut s.v;
        let hw = self.hw.clone().unwrap_or_default();
        let t = |p: &Option<PathBuf>| p.as_ref().map_or(f32::NAN, |p| num(p) / 1000.0);
        let dev = &self.f.dev;
        match &mut self.kind {
            Kind::Amd { edge, hot, mem, sclk, mclk } => {
                v[m::GPU_EDGE] = t(edge);
                v[m::GPU_HOT] = t(hot);
                v[m::GPU_MEMT] = t(mem);
                let f = |p: &Option<PathBuf>| p.as_ref().map_or(f32::NAN, |p| num(p) / 1e6);
                v[m::GPU_SCLK] = f(sclk);
                v[m::GPU_MCLK] = f(mclk);
                v[m::GPU_USE] = num(dev.join("gpu_busy_percent"));
                v[m::GPU_MEM_BUSY] = num(dev.join("mem_busy_percent"));
                let pw = num(hw.join("power1_input"));
                v[m::GPU_W] = if pw.is_finite() { pw } else { num(hw.join("power1_average")) } / 1e6;
                v[m::VRAM] = num(dev.join("mem_info_vram_used")) / 1073741824.0;
                v[m::GPU_MV] = num(hw.join("in0_input"));
                s.gpu_cap_w = num(hw.join("power1_cap")) / 1e6;
                // gpu_metrics v1.3+ (RDNA3): independent throttle status bits at byte 112
                if let Ok(b) = fs::read(dev.join("gpu_metrics"))
                    && b.len() >= 120
                    && b[2] == 1
                    && b[3] >= 3
                {
                    s.gpu_limit = amd_limit(u64::from_le_bytes(b[112..120].try_into().unwrap_or_default()), v);
                }
            }
            Kind::Nvidia(Some((nv, d))) => {
                v[m::GPU_EDGE] = nv.temp(*d);
                (v[m::GPU_USE], v[m::GPU_MEM_BUSY]) = nv.util(*d);
                v[m::GPU_SCLK] = nv.clock_mhz(*d, nvml::GRAPHICS);
                v[m::GPU_MCLK] = nv.clock_mhz(*d, nvml::MEM);
                v[m::GPU_W] = nv.power_w(*d);
                v[m::GPU_FAN_PCT] = nv.fan_pct(*d);
                v[m::VRAM] = nv.memory_gb(*d).0;
                s.gpu_cap_w = nv.power_cap_w(*d);
                s.gpu_limit = nvidia_limit(nv.limit_reasons(*d), v[m::GPU_USE]);
                return; // the proprietary driver has no hwmon
            }
            Kind::Nvidia(None) => return,
            Kind::Intel { act, temp, vram_temp, busy } => {
                v[m::GPU_SCLK] = act.as_ref().map_or(f32::NAN, num);
                v[m::GPU_EDGE] = t(temp);
                v[m::GPU_MEMT] = t(vram_temp);
                v[m::GPU_USE] = busy.percent(&self.f.key);
                // i915 numbers its readings from the start; xe puts the whole card first and the GPU package second, and
                // which of them it has depends on the card. A limit of 0 means none is set
                let first = |files: [&str; 2]| files.map(|f| num(hw.join(f))).into_iter().find(|x| *x > 0.0).unwrap_or(f32::NAN);
                v[m::GPU_MV] = first(["in0_input", "in1_input"]);
                s.gpu_cap_w = first(["power1_max", "power2_max"]) / 1e6;
                // only discrete Arc cards report energy; integrated graphics are part of the CPU package
                let energy = ["energy1_input", "energy2_input"].iter().find_map(|f| rd(hw.join(f))?.parse::<f64>().ok());
                if let Some(e) = energy {
                    let now = Instant::now();
                    if let Some((pe, pt)) = self.energy {
                        let w = (e - pe) / 1e6 / now.duration_since(pt).as_secs_f64();
                        v[m::GPU_W] = if (0.0..1000.0).contains(&w) { w as f32 } else { f32::NAN };
                    }
                    self.energy = Some((e, now));
                }
            }
            Kind::Other => {
                v[m::GPU_EDGE] = t(&Some(hw.join("temp1_input")));
                v[m::GPU_W] = num(hw.join("power1_input")) / 1e6;
            }
        }
        self.fan = num(hw.join("fan1_input"));
        v[m::GPU_FAN] = self.fan;
        let pwm_max = num(hw.join("pwm1_max"));
        v[m::GPU_FAN_PCT] = num(hw.join("pwm1")) / if pwm_max > 0.0 { pwm_max } else { 255.0 } * 100.0;
    }
}

/// The battery, while it's powering the machine.
fn battery_w(bat: &Path) -> f32 {
    if rd(bat.join("status")).as_deref() != Some("Discharging") {
        return f32::NAN;
    }
    let p = num(bat.join("power_now"));
    let w = if p.is_finite() { p / 1e6 } else { num(bat.join("current_now")) * num(bat.join("voltage_now")) / 1e12 };
    if w > 0.0 && w < 500.0 { w } else { f32::NAN }
}

pub struct Sampler {
    start: Instant,
    pkg_temp: Option<PathBuf>,
    /// Where the CPU throttles (TjMax), NaN when unknown.
    cpu_limit: f32,
    core_temps: Vec<Option<PathBuf>>,
    /// AMD reports a temperature per chiplet (CCD) rather than per core.
    ccd_temps: Vec<PathBuf>,
    kinds: Vec<u8>,
    rapl: Option<PathBuf>,
    rapl_range: f64,
    /// zenpower's core + SoC power, for Ryzens without a readable energy counter.
    svi2: Vec<PathBuf>,
    gpu: Option<Gpu>,
    fan_hw: Option<PathBuf>,
    fans: Vec<u8>,
    battery: Option<PathBuf>,
    disks: Vec<(String, Option<PathBuf>)>,
    /// Each drive's NVMe controller (its PCI device), whose link files `disk_links` reads.
    links: Vec<Option<PathBuf>>,
    disk_links: Vec<String>,
    /// Memory module temperature sensors (spd5118, jc42) and their last readings.
    dimm_sensors: Vec<PathBuf>,
    dimm_temps: Vec<f32>,
    nics: Vec<String>,
    prev_stat: Vec<(u64, u64)>,
    prev_energy: Option<(f64, Instant)>,
    /// Each drive's bytes read and written so far, for its rates.
    prev_disk: Option<(Vec<[f64; 2]>, Instant)>,
    prev_net: Option<(f64, f64, Instant)>,
    cpu_throttle: u64,
    cpu_throttling: bool,
    disk_temps: Vec<f32>,
    fan_rpm: [f32; 8],
    tick: u64,
}

impl Sampler {
    /// `pref` = the GPU the user picked (its PCI address). `safe` leaves out NVIDIA's library.
    pub fn new(pref: Option<&str>, safe: bool) -> (Sampler, Info) {
        let chips: Vec<(PathBuf, String)> = hwmons().into_iter().map(|h| {
            let n = rd(h.join("name")).unwrap_or_default();
            (h, n)
        }).collect();
        let cpu_hw = chips.iter().find(|(_, n)| ["coretemp", "k10temp", "zenpower"].contains(&n.as_str())).map(|c| c.0.clone());
        let stat = rd(sys("/proc/stat")).unwrap_or_default();
        let threads = stat.lines().filter(|l| l.starts_with("cpu") && !l.starts_with("cpu ")).count();
        let list = |p: &str| crate::tune::cpulist(&rd(sys(p)).unwrap_or_default());
        let (p, e) = (list("/sys/devices/cpu_core/cpus"), list("/sys/devices/cpu_atom/cpus"));
        let kinds: Vec<u8> = (0..threads).map(|c| if p.contains(&c) { 1 } else if e.contains(&c) { 2 } else { 0 }).collect();
        let core_ids: Vec<Option<String>> = (0..threads).map(|c| rd(sys(&format!("/sys/devices/system/cpu/cpu{c}/topology/core_id")))).collect();
        let core_temps = core_ids
            .iter()
            .map(|id| cpu_hw.as_ref().zip(id.as_ref()).and_then(|(hw, id)| by_label(hw, "temp", &format!("Core {id}"))))
            .collect();
        // Tdie before Tctl: early Ryzen X chips add an offset to Tctl
        let pkg_temp = cpu_hw.as_ref().and_then(|hw| labelled(hw, "temp", &["Package id 0", "Tdie", "Tctl"]));
        // coretemp reports TjMax as temp*_crit; Ryzen's drivers don't. Desktop Ryzens hold at 95 °C under load,
        // laptop and handheld ones run to 100-105 °C by design.
        // shortcut: 95 also for the Zen 3 parts that stop at 90, and 100 for laptop parts that stop at 95; read the
        // SMU's limit if testers see that
        let ryzen = chips.iter().any(|(_, n)| n == "k10temp" || n == "zenpower");
        let model = rd(sys("/proc/cpuinfo")).unwrap_or_default().lines().find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string())).unwrap_or_else(|| "CPU".into());
        let cpu_limit = pkg_temp.as_ref().map_or(f32::NAN, |t| {
            let crit = num(t.with_file_name(t.file_name().unwrap_or_default().to_string_lossy().replace("_input", "_crit"))) / 1000.0;
            if (60.0..=125.0).contains(&crit) {
                crit
            } else if ryzen {
                if mobile_ryzen(&model) { 100.0 } else { 95.0 }
            } else {
                f32::NAN
            }
        });
        let ccd_temps: Vec<PathBuf> = cpu_hw.as_ref().map_or_else(Vec::new, |hw| (1..=12).filter_map(|i| by_label(hw, "temp", &format!("Tccd{i}"))).collect());
        let svi2: Vec<PathBuf> = cpu_hw.as_ref().map_or_else(Vec::new, |hw| ["SVI2_P_Core", "SVI2_P_SoC"].iter().filter_map(|l| by_label(hw, "power", l)).collect());
        let rapl = fs::read_dir(sys("/sys/class/powercap")).ok().and_then(|d| {
            d.flatten().map(|e| e.path()).find(|z| z.join("energy_uj").exists() && rd(z.join("name")).is_some_and(|n| n.starts_with("package")))
        });
        let rapl_range = rapl.as_ref().map_or(0.0, |z| num(z.join("max_energy_range_uj")) as f64);

        let found = find_gpus();
        let chosen = pref.and_then(|k| found.iter().find(|f| f.key == k)).or(found.first()).cloned();
        let gpu = chosen.map(|f| Gpu::open(f, safe));
        let fan_hw = chips.iter().find(|(_, n)| n.starts_with("nct67")).map(|c| c.0.clone());
        let fans: Vec<u8> = (1..=8).filter(|n| fan_hw.as_ref().is_some_and(|h| h.join(format!("fan{n}_input")).exists())).collect();
        let battery = fs::read_dir(sys("/sys/class/power_supply")).ok().and_then(|d| {
            d.flatten().map(|e| e.path()).find(|p| rd(p.join("type")).as_deref() == Some("Battery") && rd(p.join("scope")).as_deref() != Some("Device"))
        });
        let mut blocks: Vec<String> = fs::read_dir(sys("/sys/block")).into_iter().flatten().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| ["nvme", "sd", "mmcblk", "vd", "xvd"].iter().any(|p| n.starts_with(p)))
            .collect();
        blocks.sort();
        let disk_temp = |b: &str| -> Option<PathBuf> {
            // not a spinning hard drive's: reading it (drivetemp) can restart some drives' spin-down timer, every 10 s
            if rd(sys("/sys/block").join(b).join("queue/rotational")).as_deref() == Some("1") {
                return None;
            }
            let dev = sys("/sys/block").join(b).join("device");
            // SATA drives (drivetemp) keep theirs a level down, in device/hwmon/hwmonN; NVMe in device/hwmonN
            crate::tune::hwmon(&dev)
                .or_else(|| fs::read_dir(&dev).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hwmon"))))
                .map(|h| h.join("temp1_input"))
        };
        let disks: Vec<(String, Option<PathBuf>)> = blocks.iter().map(|b| (b.clone(), disk_temp(b))).collect();
        let links = blocks.iter().map(|b| if b.starts_with("nvme") { nvme_link(&sys("/sys/block").join(b)) } else { None }).collect();
        let dimm_sensors = chips.iter().filter(|(_, n)| n == "spd5118" || n == "jc42").map(|(h, _)| h.join("temp1_input")).collect();
        let (dimms, dimm_slots) = dimms_from_udev(&rd(sys("/run/udev/data/+dmi:id")).unwrap_or_default());
        let mut nics: Vec<String> = fs::read_dir(sys("/sys/class/net")).into_iter().flatten().flatten()
            .filter(|e| e.path().join("device").exists())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        nics.sort();

        let osr: HashMap<String, String> = rd(sys("/etc/os-release")).or_else(|| rd(sys("/usr/lib/os-release"))).unwrap_or_default().lines()
            .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.trim_matches('"').to_string())))
            .collect();
        let n_cores = core_ids.iter().flatten().collect::<HashSet<_>>().len();
        let (pc, ec) = (core_ids.iter().zip(&kinds).filter(|(_, k)| **k == 1).map(|(i, _)| i).collect::<HashSet<_>>().len(), core_ids.iter().zip(&kinds).filter(|(_, k)| **k == 2).count());
        let cpu_cores = if ec > 0 { format!("{n_cores} cores ({pc}P + {ec}E) · {threads} threads") } else { format!("{n_cores} cores · {threads} threads") };
        let dmi = |f: &str| rd(sys(&format!("/sys/class/dmi/id/{f}"))).unwrap_or_default();
        let g = gpu.as_ref();
        let (mut gpu_name, gpu_vendor, gpu_ids) = g.map_or(("No graphics card found".into(), String::new(), String::new()), |g| gpu_names(&g.f.dev));
        let mut vram_total_gb = g.filter(|g| !asleep(&g.f.dev)).map_or(f32::NAN, |g| num(g.f.dev.join("mem_info_vram_total")) / 1073741824.0);
        let mut gpu_driver = g.map(|g| driver_version(&g.f.driver)).unwrap_or_default();
        if let Some(Gpu { kind: Kind::Nvidia(Some((nv, d))), .. }) = g {
            gpu_name = nv.name(*d).unwrap_or(gpu_name);
            vram_total_gb = nv.memory_gb(*d).1;
            gpu_driver = format!("NVIDIA {}", nv.driver_version());
        }
        let mut missing = Vec::new();
        if g.is_some_and(|g| g.f.driver == "nvidia" && matches!(g.kind, Kind::Nvidia(None))) {
            missing.push(if safe {
                "NVIDIA readings are off in safe mode".into()
            } else if crate::nvml::open_system_lib("libnvidia-ml.so.1").is_some() {
                "NVIDIA's driver library didn't start. If the driver was just updated, restart the PC".to_string()
            } else {
                "NVIDIA readings need libnvidia-ml.so.1: install your distribution's NVIDIA utilities package".to_string()
            });
        }
        if cpu_hw.is_none() {
            missing.push(if rd(sys("/proc/cpuinfo")).is_some_and(|c| c.contains(" hypervisor")) {
                "CPU temperature: virtual machines don't pass it through".into()
            } else {
                "No CPU temperature driver (coretemp, k10temp or zenpower) is loaded".into()
            });
        }
        // The link the GPU negotiated with the CPU is on the first device below the root port
        // (RDNA3 cards sit behind their own PCIe switch, which always reports full speed).
        let gpu_link = g.and_then(|g| {
            g.f.dev.ancestors().find(|a| a.parent().and_then(Path::parent).and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().starts_with("pci"))).map(Path::to_path_buf)
        });
        let info = Info {
            cpu_name: crate::sampler::cpu_name(&model),
            cpu_cores,
            cpu_max_mhz: (0..threads).map(|c| num(sys(&format!("/sys/devices/system/cpu/cpu{c}/cpufreq/cpuinfo_max_freq"))) / 1000.0).fold(f32::NAN, f32::max),
            gpu_name,
            gpu_vendor,
            gpu_ids,
            gpu_driver,
            gpu_dev: g.map(|g| g.f.dev.clone()),
            gpu_link,
            vbios: g.and_then(|g| rd(g.f.dev.join("vbios_version"))).unwrap_or_default(),
            vram_total_gb,
            vram_vendor: g.and_then(|g| rd(g.f.dev.join("mem_info_vram_vendor"))).map(|v| capitalize(&v)).unwrap_or_default(),
            gpus: found.iter().map(|f| (f.key.clone(), format!("{}{}", gpu_names(&f.dev).0, if f.integrated { " (integrated)" } else { "" }))).collect(),
            gpu_key: g.map(|g| g.f.key.clone()).unwrap_or_default(),
            board: format!("{} {}", dmi("board_vendor").replace("ASUSTeK COMPUTER INC.", "ASUS"), dmi("board_name")).trim().to_string(),
            bios: format!("{} ({})", dmi("bios_version"), dmi("bios_date")),
            os: {
                // most PRETTY_NAMEs already carry the version ("Ubuntu 22.04.5 LTS"); SteamOS's doesn't
                let (pretty, ver) = (osr.get("PRETTY_NAME").map_or("Linux", |s| s), osr.get("VERSION_ID").map_or("", |s| s));
                if pretty.contains(ver) { pretty.to_string() } else { format!("{pretty} {ver}") }
            },
            kernel: rd(sys("/proc/sys/kernel/osrelease")).unwrap_or_default(),
            disks: blocks.iter().map(|b| {
                let dev = sys("/sys/block").join(b);
                // a drive's warning temperature sits beside its reading; some report nonsense like 65535 °C
                let warn_c = disks.iter().find(|d| &d.0 == b).and_then(|d| d.1.as_ref()).map(|t| num(t.with_file_name("temp1_max")) / 1000.0).filter(|w| (40.0..=110.0).contains(w));
                Disk { name: b.clone(), model: rd(dev.join("device/model")).unwrap_or_default(), size_gb: num(dev.join("size")) * 512.0 / 1e9, warn_c, kind: crate::format::drive_kind(b) }
            }).collect(),
            dimms,
            dimm_slots,
            nics: nics.clone(),
            fan_headers: fans.clone(),
            missing,
        };
        let s = Sampler {
            start: Instant::now(),
            pkg_temp,
            cpu_limit,
            core_temps,
            ccd_temps,
            kinds,
            rapl,
            rapl_range,
            svi2,
            gpu,
            fan_hw,
            fans,
            battery,
            disks,
            links,
            disk_links: Vec::new(),
            dimm_sensors,
            dimm_temps: Vec::new(),
            nics,
            prev_stat: Vec::new(),
            prev_energy: None,
            prev_disk: None,
            prev_net: None,
            cpu_throttle: 0,
            cpu_throttling: false,
            disk_temps: Vec::new(),
            fan_rpm: [f32::NAN; 8],
            tick: 0,
        };
        (s, info)
    }

    /// The NVIDIA card's tuning controls, if the card shown is one.
    pub fn nv_tune(&self) -> Option<crate::tune::NvState> {
        self.gpu.as_ref().and_then(Gpu::nv_tune)
    }

    /// `read_fans` is off while the window is hidden: a case-fan read makes the Super I/O driver refresh every
    /// register once its 1.5 s cache expires, which on ASUS boards goes through ACPI and costs ~45 ms of CPU.
    /// `helper_cpu_w` is CPU power from the root helper, for when the energy counter is root-only.
    pub fn sample(&mut self, read_fans: bool, helper_cpu_w: Option<f32>) -> Sample {
        let now = Instant::now();
        let mut s = Sample { t: now.duration_since(self.start).as_secs_f64(), ..Sample::default() };

        // CPU usage per logical CPU from /proc/stat (index 0 = all)
        let stat: Vec<(u64, u64)> = rd(sys("/proc/stat")).unwrap_or_default().lines().take_while(|l| l.starts_with("cpu")).map(|l| {
            let f: Vec<u64> = l.split_ascii_whitespace().skip(1).take(8).map(|x| x.parse().unwrap_or(0)).collect();
            (f.get(3).unwrap_or(&0) + f.get(4).unwrap_or(&0), f.iter().sum())
        }).collect();
        let usage: Vec<f32> = stat.iter().enumerate().map(|(i, &(idle, tot))| {
            let (pi, pt) = self.prev_stat.get(i).copied().unwrap_or((idle, tot));
            if tot > pt { 100.0 * (1.0 - (idle - pi.min(idle)) as f32 / (tot - pt) as f32) } else { f32::NAN }
        }).collect();
        self.prev_stat = stat;
        let v = &mut s.v;
        v[m::CPU_USE] = usage.first().copied().unwrap_or(f32::NAN);
        s.cores = (0..self.kinds.len()).map(|c| Core {
            usage: usage.get(c + 1).copied().unwrap_or(f32::NAN),
            mhz: num(sys(&format!("/sys/devices/system/cpu/cpu{c}/cpufreq/scaling_cur_freq"))) / 1000.0,
            temp: self.core_temps[c].as_ref().map_or(f32::NAN, |p| num(p) / 1000.0),
            kind: self.kinds[c],
        }).collect();
        let mhz: Vec<f32> = s.cores.iter().map(|c| c.mhz).filter(|x| x.is_finite()).collect();
        if !mhz.is_empty() {
            v[m::CPU_MHZ] = mhz.iter().sum::<f32>() / mhz.len() as f32;
            v[m::CPU_MHZ_MAX] = mhz.iter().copied().fold(f32::NAN, f32::max);
        }
        v[m::CPU_TEMP] = self.pkg_temp.as_ref().map_or(f32::NAN, |p| num(p) / 1000.0);
        let hottest = s.cores.iter().map(|c| c.temp).chain(self.ccd_temps.iter().map(|p| num(p) / 1000.0));
        v[m::CPU_HOT] = hottest.fold(v[m::CPU_TEMP], |a, b| if b.is_nan() { a } else if a.is_nan() { b } else { a.max(b) });
        if let Some(z) = &self.rapl {
            match rd(z.join("energy_uj")).and_then(|e| e.parse::<f64>().ok()) {
                Some(e) => {
                    if let Some((pe, pt)) = self.prev_energy {
                        let de = if e >= pe { e - pe } else { e - pe + self.rapl_range }; // counter wrapped
                        let dt = now.duration_since(pt).as_secs_f64();
                        let w = de / 1e6 / dt;
                        // a counter reset (e.g. after resume) reads as an absurd wrap: no desktop CPU draws 1 kW
                        if dt > 0.05 && (0.0..1000.0).contains(&w) {
                            v[m::CPU_W] = w as f32;
                        }
                    }
                    self.prev_energy = Some((e, now));
                }
                // root-only since Linux 5.10; the helper reports it instead
                None => match helper_cpu_w {
                    Some(w) => v[m::CPU_W] = w,
                    None => s.cpu_locked = self.svi2.is_empty(),
                },
            }
        }
        if v[m::CPU_W].is_nan() && !self.svi2.is_empty() {
            v[m::CPU_W] = self.svi2.iter().map(|p| num(p) / 1e6).sum();
        }
        if self.tick % 10 == 0 {
            let n = (0..self.kinds.len()).map(|c| num(sys(&format!("/sys/devices/system/cpu/cpu{c}/thermal_throttle/core_throttle_count")))).filter(|x| x.is_finite()).sum::<f32>() as u64
                + num(sys("/sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count")).max(0.0) as u64;
            // the counters hold every event since boot, so the first read is only the baseline
            self.cpu_throttling = self.tick > 0 && n > self.cpu_throttle;
            self.cpu_throttle = n;
        }
        s.cpu_throttle = self.cpu_throttle;
        s.cpu_hot = self.cpu_throttling || v[m::CPU_TEMP] >= self.cpu_limit - 0.5;

        // memory
        let mi: HashMap<String, f32> = rd(sys("/proc/meminfo")).unwrap_or_default().lines().filter_map(|l| {
            let (k, rest) = l.split_once(':')?;
            Some((k.to_string(), rest.split_whitespace().next()?.parse::<f32>().ok()? / 1048576.0))
        }).collect();
        let g = |k: &str| mi.get(k).copied().unwrap_or(f32::NAN);
        s.ram_total_gb = g("MemTotal");
        s.v[m::RAM] = g("MemTotal") - g("MemAvailable");
        s.swap_total_gb = g("SwapTotal");
        s.swap_used_gb = g("SwapTotal") - g("SwapFree");

        if let Some(gpu) = &mut self.gpu {
            gpu.sample(&mut s);
        }
        let v = &mut s.v;

        // case fans, holding the last reading between reads
        if let Some(h) = &self.fan_hw {
            for &n in &self.fans {
                let i = n as usize - 1;
                if read_fans {
                    self.fan_rpm[i] = num(h.join(format!("fan{n}_input")));
                }
                v[m::FAN1 + i] = self.fan_rpm[i];
            }
        }

        // disks and network throughput
        let bytes: Vec<[f64; 2]> = self.disks.iter().map(|(b, _)| {
            let f: Vec<f64> = rd(sys(&format!("/sys/block/{b}/stat"))).unwrap_or_default().split_whitespace().map(|x| x.parse().unwrap_or(0.0)).collect();
            [2usize, 6].map(|i| f.get(i).copied().unwrap_or(0.0) * 512.0)
        }).collect();
        // NVMe temperatures are SMART queries that wake the drive: every 10 s is plenty. The same for the links and
        // memory temperatures.
        if self.tick % 10 == 0 {
            self.disk_temps = self.disks.iter().map(|(_, t)| t.as_ref().map_or(f32::NAN, |p| num(p) / 1000.0)).collect();
            self.disk_links = self.links.iter().map(|l| l.as_deref().map_or_else(String::new, link_at)).collect();
            self.dimm_temps = self.dimm_sensors.iter().map(|p| num(p) / 1000.0).collect();
        }
        s.disk_temps = self.disk_temps.clone();
        s.disk_links = self.disk_links.clone();
        s.dimm_temps = self.dimm_temps.clone();
        if let Some((prev, pt)) = &self.prev_disk {
            s.disk_io = disk_rates(prev, &bytes, now.duration_since(*pt).as_secs_f64().max(0.05));
            v[m::DISK_R] = s.disk_io.iter().map(|d| d[0]).sum();
            v[m::DISK_W] = s.disk_io.iter().map(|d| d[1]).sum();
        }
        self.prev_disk = Some((bytes, now));
        let (mut rx, mut tx) = (0.0, 0.0);
        for n in &self.nics {
            // f64: these counters outgrow f32 precision after ~100 GB
            let bytes = |f: &str| rd(sys(&format!("/sys/class/net/{n}/statistics/{f}"))).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            rx += bytes("rx_bytes");
            tx += bytes("tx_bytes");
        }
        if let Some((prx, ptx, pt)) = self.prev_net {
            let dt = now.duration_since(pt).as_secs_f64().max(0.05);
            v[m::NET_RX] = ((rx - prx).max(0.0) / 1e6 / dt) as f32;
            v[m::NET_TX] = ((tx - ptx).max(0.0) / 1e6 / dt) as f32;
        }
        self.prev_net = Some((rx, tx, now));

        // total power. Integrated graphics are inside the CPU package, so they aren't added twice; on battery the
        // battery's draw is the whole machine, and what CPU and GPU don't account for is the rest of the system.
        let integrated = self.gpu.as_ref().is_some_and(|g| g.f.integrated);
        let mut parts = vec![("CPU".to_string(), v[m::CPU_W])];
        if integrated && v[m::CPU_W].is_nan() {
            parts = vec![("Processor".to_string(), v[m::GPU_W])]; // an APU's graphics power covers the whole chip
        } else if !integrated {
            parts.push(("GPU".to_string(), v[m::GPU_W]));
        }
        parts.retain(|p| p.1.is_finite());
        let bat = self.battery.as_ref().map_or(f32::NAN, |b| battery_w(b));
        let sum: f32 = parts.iter().map(|p| p.1).sum();
        if bat.is_finite() {
            parts.push(("Rest of system".to_string(), (bat - sum).max(0.0)));
        }
        if !parts.is_empty() {
            v[m::TOTAL_W] = parts.iter().map(|p| p.1).sum();
        }
        s.power_parts = parts;
        self.tick += 1;
        s
    }

    /// Every *_input / *_average file of every hwmon chip, in real units.
    pub fn sensors(&self) -> Vec<Sensor> {
        const KINDS: [(&str, f32, &str); 8] = [("temp", 1000.0, "°C"), ("fan", 1.0, "RPM"), ("in", 1000.0, "V"), ("curr", 1000.0, "A"), ("power", 1e6, "W"), ("energy", 1e6, "J"), ("freq", 1e6, "MHz"), ("humidity", 1000.0, "%")];
        let mut out = Vec::new();
        for h in hwmons() {
            let name = rd(h.join("name")).unwrap_or_default();
            // a spinning hard drive's (see disk_temp): listed, it would be read every 30 s, hidden window included
            if name == "drivetemp" && spinning(&h) {
                continue;
            }
            let model = rd(h.join("device/model")).filter(|m| !m.is_empty());
            let chip = match name.as_str() {
                "coretemp" | "k10temp" | "zenpower" => format!("Processor ({name})"),
                "amdgpu" | "nouveau" | "i915" | "xe" | "radeon" => format!("Graphics ({name})"),
                "nvme" => format!("NVMe · {}", model.unwrap_or_else(|| h.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default())),
                n if n.starts_with("nct67") || n.starts_with("it87") => format!("Motherboard ({name})"),
                "acpitz" => "ACPI thermal zone".into(),
                n if n.starts_with("iwlwifi") => "Wi-Fi".into(),
                n if n.starts_with("BAT") => "Battery".into(),
                _ => name.clone(),
            };
            let pm = fs::canonicalize(h.join("device")).ok().map(|d| d.join("power/runtime_status")).filter(|p| p.exists());
            let mut files: Vec<String> = fs::read_dir(&h).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            files.sort_by_key(|f| {
                let digits: String = f.chars().filter(|c| c.is_ascii_digit()).collect();
                (f.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>(), digits.parse::<u32>().unwrap_or(0), f.clone())
            });
            for f in files {
                let Some((stem, avg)) = f.strip_suffix("_input").map(|s| (s, false)).or_else(|| f.strip_suffix("_average").map(|s| (s, true))) else { continue };
                let kind: String = stem.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                let Some(&(_, div, unit)) = KINDS.iter().find(|k| k.0 == kind) else { continue };
                if !stem[kind.len()..].chars().all(|c| c.is_ascii_digit()) || stem.len() == kind.len() {
                    continue;
                }
                let label = match rd(h.join(format!("{stem}_label"))) {
                    Some(l) => pretty(&l),
                    None => generic(&kind, &stem[kind.len()..]),
                };
                let label = if avg { format!("{label} (average)") } else { label };
                out.push(Sensor { div, path: h.join(&f), pm: pm.clone(), ..Sensor::new(&chip, &label, unit) });
            }
        }
        // NVIDIA's driver has no hwmon: its readings come from NVML
        if let Some(Gpu { kind: Kind::Nvidia(Some(_)), .. }) = &self.gpu {
            for (label, unit) in [("Temperature", "°C"), ("Board power", "W"), ("Core clock", "MHz"), ("Memory clock", "MHz"), ("Fan", "%")] {
                out.push(Sensor::new("Graphics (nvidia)", label, unit));
            }
        }
        out
    }

    pub fn refresh_sensors(&mut self, list: &mut [Sensor]) {
        let mut nv = None;
        if let Some(Gpu { kind: Kind::Nvidia(Some((n, d))), f, .. }) = &self.gpu
            && !asleep(&f.dev)
        {
            nv = Some([n.temp(*d), n.power_w(*d), n.clock_mhz(*d, nvml::GRAPHICS), n.clock_mhz(*d, nvml::MEM), n.fan_pct(*d)]);
        }
        let mut nv_i = 0;
        let gpu_fan = self.gpu.as_ref().and_then(|g| Some((g.hw.as_ref()?.file_name()?.to_owned(), g.fan)));
        // the same file as the sampler's, by its hwmon number (the two reach it by different paths)
        let is_gpu_fan = |p: &Path| gpu_fan.as_ref().is_some_and(|(hw, _)| p.file_name().is_some_and(|f| f == "fan1_input") && p.parent().and_then(Path::file_name) == Some(hw.as_os_str()));
        for s in list {
            if s.path.as_os_str().is_empty() {
                let x = nv.map_or(f32::NAN, |v| v.get(nv_i).copied().unwrap_or(f32::NAN));
                nv_i += 1;
                s.update(x);
            } else if s.pm.as_ref().is_some_and(|p| rd(p).as_deref() == Some("suspended")) {
                s.value = f32::NAN; // don't wake a sleeping GPU for its sensors
            } else if is_gpu_fan(&s.path) {
                s.update(gpu_fan.as_ref().map_or(f32::NAN, |g| g.1));
            } else {
                s.update(num(&s.path) / s.div);
            }
        }
    }
}

/// "amdgpu 6.18.2" from the kernel module version, or the kernel's for in-tree drivers.
fn driver_version(driver: &str) -> String {
    let v = rd(sys(&format!("/sys/module/{driver}/version"))).or_else(|| rd(sys("/proc/sys/kernel/osrelease")).map(|k| k.split('-').next().unwrap_or_default().to_string()));
    format!("{driver} {}", v.unwrap_or_default()).trim().to_string()
}

/// A readable name for common hwmon labels, keeping the raw one after it ("Hotspot · junction").
fn pretty(label: &str) -> String {
    let nice = match label {
        "edge" => "Edge",
        "junction" => "Hotspot",
        "mem" => "Memory",
        "vddgfx" => "Core voltage",
        "vddnb" => "SoC voltage",
        "PPT" => "Board power",
        "sclk" => "Core clock",
        "mclk" => "Memory clock",
        "SYSTIN" => "System",
        "CPUTIN" => "CPU socket",
        "PCH_CHIP_TEMP" => "Chipset",
        "Composite" => "Drive",
        "Tctl" => "Control (Tctl)",
        "Tdie" => "Die (Tdie)",
        _ => return label.to_string(),
    };
    // keep the raw name only where it adds something ("Hotspot · junction", not "Edge · edge")
    if nice.to_lowercase().starts_with(&label.to_lowercase()) || nice.contains('(') { nice.to_string() } else { format!("{nice} · {label}") }
}

/// Unlabelled inputs: "fan2" becomes "Fan 2", "in5" becomes "Voltage 5".
fn generic(kind: &str, n: &str) -> String {
    let name = match kind {
        "temp" => "Temperature",
        "fan" => "Fan",
        "in" => "Voltage",
        "curr" => "Current",
        "power" => "Power",
        "energy" => "Energy",
        "freq" => "Clock",
        _ => kind,
    };
    format!("{name} {n}")
}

// ---- glibc ----

// glibc 2.35 gave hypot and hypotf new symbol versions. Cinder's own copies keep the release binaries running on
// glibc 2.34 (RHEL, Alma and Rocky 9); libraries loaded into Cinder (graphics drivers) use them too, within an ulp.
// shortcut: delete these once releases are built against an older glibc.
#[unsafe(no_mangle)]
pub extern "C" fn hypotf(x: f32, y: f32) -> f32 {
    hypot(x as f64, y as f64) as f32
}

#[unsafe(no_mangle)]
pub extern "C" fn hypot(x: f64, y: f64) -> f64 {
    if x.is_infinite() || y.is_infinite() {
        return f64::INFINITY;
    }
    let (a, b) = (x.abs().max(y.abs()), x.abs().min(y.abs()));
    if x.is_nan() || y.is_nan() || a == 0.0 {
        return if a == 0.0 && !x.is_nan() && !y.is_nan() { 0.0 } else { f64::NAN };
    }
    let r = b / a; // scaled, so huge inputs don't overflow
    a * (1.0 + r * r).sqrt()
}

// ---- desktop integration ----

/// Windows needs this for console output; a Linux program always has its terminal.
pub fn attach_console() {}

/// Local time as [year, month, day, hour, minute, second].
pub fn local_time() -> [u32; 6] {
    // SAFETY: localtime_r fills the zeroed struct it's given
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [tm.tm_year as u32 + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32]
    }
}

pub fn uptime_s() -> u64 {
    rd("/proc/uptime").and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) as u64
}

/// A desktop notification. Runs on its own thread so a slow notification daemon never stalls sampling.
pub fn notify(title: &str, body: &str, urgent: bool) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let urgency = if urgent { "critical" } else { "normal" };
        let _ = std::process::Command::new("notify-send").args(["-a", "Cinder", "-i", crate::settings::APP_ID, "-u", urgency, &title, &body]).status();
    });
}

/// Open a folder or file in the desktop's file manager.
pub fn open(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || std::process::Command::new("xdg-open").arg(p).status()); // reaped, so no zombie
}

/// Ask a process to quit (SIGTERM).
pub fn end_process(pid: u32) -> std::io::Result<()> {
    let pid = libc::pid_t::try_from(pid).map_err(|_| std::io::Error::other("bad process id"))?;
    // SAFETY: plain syscall
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

pub fn autostart_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| crate::settings::home().join(".config")).join("autostart").join(format!("{}.desktop", crate::settings::APP_ID))
}

pub fn autostart_enabled() -> bool {
    autostart_path().exists()
}

pub fn set_autostart(on: bool) -> std::io::Result<()> {
    if on {
        let exe = std::env::current_exe()?;
        crate::settings::save_atomic(&autostart_path(), crate::settings::desktop_entry(&exe).as_bytes())
    } else {
        match fs::remove_file(autostart_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// The PCI device of an NVMe drive's controller (/sys/block/nvme0n1 → its device/device), which has the link files.
/// With native multipath the drive's device is its subsystem, which lists its controllers.
fn nvme_link(block: &Path) -> Option<PathBuf> {
    let dev = block.join("device");
    let subsys = fs::read_dir(&dev).into_iter().flatten().flatten().map(|e| e.path().join("device"));
    std::iter::once(dev.join("device")).chain(subsys).find(|p| p.join("current_link_speed").exists())
}

/// A PCI device's link, as `pcie_link` words it.
fn link_at(dev: &Path) -> String {
    let f = |n: &str| rd(dev.join(n)).unwrap_or_default();
    crate::sampler::pcie_link((&f("current_link_speed"), &f("current_link_width")), (&f("max_link_speed"), &f("max_link_width")))
}

/// Installed memory modules and how many slots there are, from udev's copy of the firmware's SMBIOS memory tables
/// (/run/udev/data/+dmi:id, readable without root): `E:MEMORY_DEVICE_<n>_<FIELD>=<value>` lines. Empty slots have
/// PRESENT=0 or no size. Serial numbers and asset tags are never read.
fn dimms_from_udev(db: &str) -> (Vec<Dimm>, u32) {
    let mut slots: BTreeMap<u32, HashMap<&str, &str>> = BTreeMap::new();
    let mut count = None;
    for (k, v) in db.lines().filter_map(|l| l.strip_prefix("E:")?.split_once('=')) {
        if k == "MEMORY_ARRAY_NUM_DEVICES" {
            count = v.parse().ok();
        } else if let Some((n, field)) = k.strip_prefix("MEMORY_DEVICE_").and_then(|r| r.split_once('_')).and_then(|(n, f)| Some((n.parse::<u32>().ok()?, f))) {
            slots.entry(n).or_default().insert(field, v);
        }
    }
    let n_slots = count.unwrap_or_else(|| slots.keys().last().map_or(0, |n| n + 1));
    let dimms = slots.values().filter(|d| d.get("PRESENT") != Some(&"0")).filter_map(|d| {
        let text = |f: &str| d.get(f).filter(|v| !crate::sampler::unset(v)).map_or(String::new(), |v| v.trim().to_string());
        let number = |f: &str| d.get(f).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(0.0);
        let size = number("SIZE");
        (size > 0.0).then(|| Dimm {
            locator: text("LOCATOR"),
            name: [text("MANUFACTURER"), text("PART_NUMBER")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
            size_gb: (size / 1073741824.0) as f32,
            kind: text("TYPE"),
            mts: number("CONFIGURED_SPEED_MTS") as u32,
            rated_mts: number("SPEED_MTS") as u32,
            // udev writes whole tenths with printf "%.1g" (1.2 V → "1"), so only a value with a decimal point is exact
            volts: if d.get("CONFIGURED_VOLTAGE").is_some_and(|v| v.contains('.')) { number("CONFIGURED_VOLTAGE") as f32 } else { 0.0 },
            form: text("FORM_FACTOR"),
            rank: number("RANK") as u32,
        })
    }).collect();
    (dimms, n_slots)
}

/// Each drive's MB/s read and written, from its byte counts `dt` seconds apart. A count that went down (the drive
/// was reset) reads 0.
fn disk_rates(prev: &[[f64; 2]], now: &[[f64; 2]], dt: f64) -> Vec<[f32; 2]> {
    now.iter().zip(prev).map(|(n, p)| [0usize, 1].map(|i| ((n[i] - p[i]).max(0.0) / 1e6 / dt) as f32)).collect()
}

#[test]
fn drive_rates() {
    let prev = [[0.0, 0.0], [4e6, 2e6]];
    let now = [[5e6, 1e6], [1e6, 3e6]];
    assert_eq!(disk_rates(&prev, &now, 0.5), [[10.0, 2.0], [0.0, 2.0]]);
}

// ---- network page ----

/// The system's curl, for the speed test.
pub fn curl() -> std::process::Command {
    std::process::Command::new("curl")
}

/// Physical network adapters (the same set the sampler counts), with their addresses and link details.
pub fn net_adapters() -> Vec<crate::net::Adapter> {
    let addrs = if_addresses();
    // default routes: "Iface Destination Gateway ..." with addresses as little-endian hex
    let route = rd(sys("/proc/net/route")).unwrap_or_default();
    let gateway = |n: &str| {
        route.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.len() > 2 && f[0] == n && f[1] == "00000000")
            .and_then(|f| u32::from_str_radix(f[2], 16).ok()).map(|g| std::net::Ipv4Addr::from(g.swap_bytes()).to_string())
    };
    // "wlan0: 0000   54.  -56.  -256 ..." : the level column is in dBm
    let wireless = rd(sys("/proc/net/wireless")).unwrap_or_default();
    let signal = |n: &str| {
        wireless.lines().find_map(|l| l.trim_start().strip_prefix(n)?.strip_prefix(':').map(str::to_owned))
            .and_then(|rest| rest.split_whitespace().nth(2)?.trim_end_matches('.').parse::<f32>().ok()).map(|d| d as i32)
    };
    let mut out: Vec<crate::net::Adapter> = fs::read_dir(sys("/sys/class/net")).into_iter().flatten().flatten()
        .filter(|e| e.path().join("device").exists())
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            let wifi = dir.join("wireless").exists() || dir.join("phy80211").exists();
            let ips = addrs.get(&n).cloned().unwrap_or_default();
            let up = rd(dir.join("operstate")).is_some_and(|s| s == "up");
            // the hardware database's name, which udev keeps for every adapter, else the driver's
            let model = rd(dir.join("ifindex")).and_then(|i| rd(sys(&format!("/run/udev/data/n{i}")))).and_then(|db| udev_model(&db))
                .or_else(|| fs::read_link(dir.join("device/driver")).ok()?.file_name().map(|d| d.to_string_lossy().into_owned()))
                .unwrap_or_default();
            crate::net::Adapter {
                up,
                link_mbps: if wifi { up.then(|| wifi_rate(&n)).flatten() } else { rd(dir.join("speed")).and_then(|s| s.parse::<i64>().ok()).filter(|s| *s > 0).map(|s| s as u32) },
                model,
                signal_dbm: if wifi { signal(&n) } else { None },
                ipv4: ips.iter().filter(|a| a.is_ipv4()).map(|a| a.to_string()).collect(),
                ipv6: ips.iter().filter(|a| a.is_ipv6()).map(|a| a.to_string()).collect(),
                gateway: gateway(&n),
                rx: rd(dir.join("statistics/rx_bytes")).and_then(|s| s.parse().ok()).unwrap_or(0),
                tx: rd(dir.join("statistics/tx_bytes")).and_then(|s| s.parse().ok()).unwrap_or(0),
                name: n,
                wifi,
            }
        })
        .collect();
    out.sort_by(|a, b| b.up.cmp(&a.up).then_with(|| a.name.cmp(&b.name)));
    out
}

/// "Realtek RTL8125 2.5GbE" from an adapter's udev record (/run/udev/data/n<ifindex>): the hardware database's
/// names, the vendor cut to its first word ("Realtek Semiconductor Co., Ltd.").
fn udev_model(db: &str) -> Option<String> {
    let get = |k: &str| db.lines().find_map(|l| l.strip_prefix("E:")?.strip_prefix(k)?.strip_prefix('=')).map(str::trim).filter(|s| !s.is_empty());
    let model = get("ID_MODEL_FROM_DATABASE")?;
    let model = model.strip_suffix(" Controller").unwrap_or(model);
    let vendor = get("ID_VENDOR_FROM_DATABASE").and_then(|v| v.split_whitespace().next()).unwrap_or_default();
    Some(if vendor.is_empty() || model.to_lowercase().starts_with(&vendor.to_lowercase()) { model.to_string() } else { format!("{vendor} {model}") })
}

#[test]
fn adapter_models_from_udev() {
    let db = "I:5301722\nE:ID_NET_NAME_PATH=enp9s0\nE:ID_VENDOR_FROM_DATABASE=Realtek Semiconductor Co., Ltd.\nE:ID_MODEL_FROM_DATABASE=RTL8125 2.5GbE Controller\n";
    assert_eq!(udev_model(db).as_deref(), Some("Realtek RTL8125 2.5GbE"));
    let db = "E:ID_VENDOR_FROM_DATABASE=Intel Corporation\nE:ID_MODEL_FROM_DATABASE=Ethernet Controller I225-V\n";
    assert_eq!(udev_model(db).as_deref(), Some("Intel Ethernet Controller I225-V"));
    assert_eq!(udev_model("E:ID_MODEL_FROM_DATABASE=Wi-Fi 6 AX200\n").as_deref(), Some("Wi-Fi 6 AX200"));
    assert_eq!(udev_model("E:ID_VENDOR_FROM_DATABASE=Intel Corporation\nE:ID_MODEL_FROM_DATABASE_X=nope\n"), None);
}

/// A Wi-Fi adapter's current transmit rate in Mb/s, from the kernel's wireless extensions (no root needed). None
/// when the driver doesn't say: newer kernels may refuse it for Wi-Fi 7 multi-link connections.
fn wifi_rate(name: &str) -> Option<u32> {
    if name.len() >= libc::IFNAMSIZ {
        return None;
    }
    // SAFETY: a plain socket, closed below; the request is zeroed, so the copied name stays NUL-terminated
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return None;
        }
        let mut req: libc::iwreq = std::mem::zeroed();
        for (d, b) in req.ifr_ifrn.ifrn_name.iter_mut().zip(name.bytes()) {
            *d = b as libc::c_char;
        }
        let ok = libc::ioctl(fd, libc::SIOCGIWRATE as _, &mut req) == 0;
        libc::close(fd);
        if ok { mbps(req.u.bitrate.value) } else { None }
    }
}

/// Mb/s from wireless extensions' rate, which the kernel works out in b/s as a u32 and stores in an s32: read as an
/// i32, rates over 2147 Mb/s would be negative.
/// shortcut: right up to 4294 Mb/s, where the u32 wraps; read NL80211_STA_INFO_TX_BITRATE over nl80211 for faster links
fn mbps(value: i32) -> Option<u32> {
    Some(value as u32 / 1_000_000).filter(|m| *m > 0)
}

#[test]
fn wifi_rates_past_2_gbps() {
    // 2402 Mb/s: Wi-Fi 6 at 160 MHz, the usual AX200/AX210 rate
    assert_eq!(mbps(2_402_000_000u32 as i32), Some(2402));
    assert_eq!((mbps(866_700_000), mbps(0)), (Some(866), None));
}

/// Each interface's IPv4 and IPv6 addresses.
fn if_addresses() -> HashMap<String, Vec<std::net::IpAddr>> {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    let mut out: HashMap<String, Vec<IpAddr>> = HashMap::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills a list that freeifaddrs releases below; entries are read only while it lives
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return out;
    }
    let mut p = head;
    while !p.is_null() {
        // SAFETY: p is a node of the list getifaddrs returned
        let ifa = unsafe { &*p };
        if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
            // SAFETY: the kernel hands back a NUL-terminated name and a sockaddr of the family it states
            let (name, ip) = unsafe {
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy().into_owned();
                let ip = match i32::from((*ifa.ifa_addr).sa_family) {
                    libc::AF_INET => Some(IpAddr::V4(Ipv4Addr::from(u32::from_be((*(ifa.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr)))),
                    libc::AF_INET6 => Some(IpAddr::V6(Ipv6Addr::from((*(ifa.ifa_addr as *const libc::sockaddr_in6)).sin6_addr.s6_addr))),
                    _ => None,
                };
                (name, ip)
            };
            if let Some(ip) = ip {
                out.entry(name).or_default().push(ip);
            }
        }
        p = ifa.ifa_next;
    }
    // SAFETY: head came from getifaddrs and is freed once
    unsafe { libc::freeifaddrs(head) };
    out
}

/// Laptop and handheld Ryzens: U, H, HS and HX parts, Ryzen AI, the Z series, and the Steam Deck's custom APU.
fn mobile_ryzen(model: &str) -> bool {
    ["Ryzen AI", "Ryzen Z", "Custom APU"].iter().any(|k| model.contains(k))
        || model.split_whitespace().any(|w| w.get(..4).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())) && matches!(w.get(4..), Some("U" | "H" | "HS" | "HX")))
}

#[test]
fn laptop_ryzens() {
    for m in ["AMD Ryzen 7 5800H with Radeon Graphics", "AMD Ryzen 7 PRO 7840U w/ Radeon 780M Graphics", "AMD Ryzen 9 7945HX", "AMD Ryzen AI 9 HX 370 w/ Radeon 890M", "AMD Custom APU 0405", "AMD Ryzen Z1 Extreme"] {
        assert!(mobile_ryzen(m), "{m}");
    }
    for m in ["AMD Ryzen 9 7950X3D 16-Core Processor", "AMD Ryzen 5 5600G with Radeon Graphics", "AMD Ryzen 7 5800X 8-Core Processor", "AMD Ryzen 5 3600 6-Core Processor"] {
        assert!(!mobile_ryzen(m), "{m}");
    }
}

// ---- appearance ----

static SCHEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0); // 0 unknown, 1 dark, 2 light
static NEXT_ASK: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);

/// The desktop's light/dark preference from the desktop portal, None until known. Asked on a thread: every 10 s
/// while the portal answers, once a minute while it doesn't. The first ask waits up to 300 ms, so the window
/// normally opens in the right colours without a slow portal holding it up.
pub fn desktop_light() -> Option<bool> {
    use std::sync::atomic::Ordering::Relaxed;
    let ask = {
        let mut next = NEXT_ASK.lock().unwrap();
        let due = next.is_none_or(|t| Instant::now() >= t);
        let first = next.is_none();
        if due {
            *next = Some(Instant::now() + std::time::Duration::from_secs(60));
        }
        due.then_some(first)
    };
    if let Some(first) = ask {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // a failed ask keeps the last answer, so a portal hiccup doesn't flip the colours
            if let Some(light) = read_scheme() {
                SCHEME.store(if light { 2 } else { 1 }, Relaxed);
                *NEXT_ASK.lock().unwrap() = Some(Instant::now() + std::time::Duration::from_secs(10));
            }
            let _ = tx.send(());
        });
        if first {
            let _ = rx.recv_timeout(std::time::Duration::from_millis(300));
        }
    }
    match SCHEME.load(Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

fn read_scheme() -> Option<bool> {
    use std::process::{Command, Stdio};
    let run = |c: &mut Command| c.stdin(Stdio::null()).stderr(Stdio::null()).output();
    let busctl = run(Command::new("busctl").args(["--user", "--timeout=3", "call", "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
        "org.freedesktop.portal.Settings", "Read", "ss", "org.freedesktop.appearance", "color-scheme"]));
    // gdbus only where busctl isn't installed: when busctl ran and failed, gdbus would fail the same way
    let out = match busctl {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => run(Command::new("gdbus").args(["call", "--session", "--timeout", "3", "--dest", "org.freedesktop.portal.Desktop",
            "--object-path", "/org/freedesktop/portal/desktop", "--method", "org.freedesktop.portal.Settings.Read", "org.freedesktop.appearance", "color-scheme"])).ok()?,
        other => other.ok()?,
    };
    if !out.status.success() {
        return None;
    }
    parse_scheme(&String::from_utf8_lossy(&out.stdout))
}

/// The portal's color-scheme as busctl ("v v u 1") or gdbus ("(<<uint32 1>>,)") prints it: 1 prefers dark,
/// 2 light, 0 no preference (light, as GTK and Qt apps take it).
fn parse_scheme(s: &str) -> Option<bool> {
    let n: u32 = s.trim_end_matches(|c: char| !c.is_ascii_digit()).rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    match n {
        1 => Some(false),
        0 | 2 => Some(true),
        _ => None,
    }
}

// ---- single instance ----

fn socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from).join(format!("{}.sock", crate::settings::APP_ID))
}

/// If Cinder is already running, ask it to show its window and return true.
pub fn forward_to_running() -> bool {
    use std::io::Write;
    // a successful connect proves it's running; the message itself is best effort
    std::os::unix::net::UnixStream::connect(socket_path()).map(|mut s| { let _ = s.write_all(b"show"); }).is_ok()
}

/// Listen for later launches; each one sets `flag` and wakes the UI.
pub fn listen(ctx: egui::Context, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let path = socket_path();
    let _ = fs::remove_file(&path);
    if let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) {
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                drop(conn);
                flag.store(true, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn portal_color_scheme() {
        assert_eq!(super::parse_scheme("v v u 1\n"), Some(false));
        assert_eq!(super::parse_scheme("v u 2"), Some(true));
        assert_eq!(super::parse_scheme("(<<uint32 1>>,)\n"), Some(false));
        assert_eq!(super::parse_scheme("(<<<uint32 0>>>,)"), Some(true));
        assert_eq!(super::parse_scheme(""), None);
        assert_eq!(super::parse_scheme("v u 7"), None);
    }

    #[test]
    fn spinning_drives_are_found() {
        let h = std::env::temp_dir().join(format!("cinder-drivetemp-{}", std::process::id()));
        let q = h.join("device/block/sda/queue");
        std::fs::create_dir_all(&q).unwrap();
        std::fs::write(q.join("rotational"), "1\n").unwrap();
        let hdd = super::spinning(&h);
        std::fs::write(q.join("rotational"), "0\n").unwrap();
        let ssd = super::spinning(&h);
        let _ = std::fs::remove_dir_all(&h);
        assert_eq!((hdd, ssd, super::spinning(&h)), (true, false, false));
    }

    /// udev's memory table from a PC with two of four slots filled (serial numbers included: they must stay out).
    #[test]
    fn memory_modules_from_udev() {
        let db = "I:7187704\nE:MEMORY_ARRAY_LOCATION=System Board Or Motherboard\nE:MEMORY_DEVICE_0_PRESENT=0\n\
            E:MEMORY_DEVICE_0_LOCATOR=Controller0-ChannelA-DIMM0\nE:MEMORY_DEVICE_0_TYPE=Unknown\n\
            E:MEMORY_DEVICE_0_MANUFACTURER=Not Specified\nE:MEMORY_DEVICE_1_SIZE=34359738368\nE:MEMORY_DEVICE_1_FORM_FACTOR=DIMM\n\
            E:MEMORY_DEVICE_1_LOCATOR=Controller0-ChannelA-DIMM1\nE:MEMORY_DEVICE_1_BANK_LOCATOR=BANK 0\nE:MEMORY_DEVICE_1_TYPE=DDR4\n\
            E:MEMORY_DEVICE_1_SPEED_MTS=3200\nE:MEMORY_DEVICE_1_MANUFACTURER=Team Group Inc\nE:MEMORY_DEVICE_1_SERIAL_NUMBER=TEST0001\n\
            E:MEMORY_DEVICE_1_PART_NUMBER=TEAMGROUP-UD4-3600\nE:MEMORY_DEVICE_1_RANK=2\nE:MEMORY_DEVICE_1_CONFIGURED_SPEED_MTS=3200\n\
            E:MEMORY_DEVICE_1_CONFIGURED_VOLTAGE=1\nE:MEMORY_DEVICE_1_MAXIMUM_VOLTAGE=1.35\nE:MEMORY_DEVICE_2_PRESENT=0\n\
            E:MEMORY_DEVICE_3_SIZE=8589934592\nE:MEMORY_DEVICE_3_MANUFACTURER=Unknown\nE:MEMORY_DEVICE_3_PART_NUMBER=<OUT OF SPEC>\n\
            E:MEMORY_DEVICE_3_ASSET_TAG=TESTASSET1\nG:systemd\n";
        let (dimms, slots) = super::dimms_from_udev(db);
        assert_eq!(slots, 4); // from the highest index
        let want = super::Dimm {
            locator: "Controller0-ChannelA-DIMM1".into(),
            name: "Team Group Inc TEAMGROUP-UD4-3600".into(),
            size_gb: 32.0,
            kind: "DDR4".into(),
            mts: 3200,
            rated_mts: 3200,
            volts: 0.0, // udev's rounded "1" is not the real 1.2 V
            form: "DIMM".into(),
            rank: 2,
        };
        assert_eq!(dimms, [want, super::Dimm { size_gb: 8.0, ..Default::default() }]);
        assert_eq!(super::dimms_from_udev(&format!("{db}E:MEMORY_ARRAY_NUM_DEVICES=8\n")).1, 8);
        let lpddr = "E:MEMORY_DEVICE_0_SIZE=8589934592\nE:MEMORY_DEVICE_0_CONFIGURED_VOLTAGE=0.6\n";
        assert_eq!(super::dimms_from_udev(lpddr).0[0].volts, 0.6);
        assert_eq!(super::dimms_from_udev(""), (Vec::new(), 0));
    }

    /// Arc cards' hwmon files as i915 and xe name them: i915's have no labels; xe on an A-series card has only the
    /// package's readings (the second of each), and on a B-series card the whole card's too.
    #[test]
    fn arc_readings_from_both_drivers() {
        use super::{Found, Gpu, Sample, fs, m};
        type Files = &'static [(&'static str, &'static str)];
        let i915: Files = &[("temp1_input", "61000"), ("in0_input", "950"), ("power1_max", "190000000"), ("energy1_input", "1000000"), ("fan1_input", "1200")];
        let a_series: Files = &[("temp2_label", "pkg"), ("temp2_input", "62000"), ("temp3_label", "vram"), ("temp3_input", "70000"), ("in1_input", "960"), ("power2_max", "190000000"), ("energy2_input", "1000000")];
        let b_series: Files = &[("temp2_label", "pkg"), ("temp2_input", "63000"), ("power1_max", "0"), ("power2_max", "200000000"), ("energy1_input", "1000000"), ("energy2_input", "5")];
        for (n, (driver, files, temp, vram, mv, cap)) in [("i915", i915, 61.0, f32::NAN, 950.0, 190.0), ("xe", a_series, 62.0, 70.0, 960.0, 190.0), ("xe", b_series, 63.0, f32::NAN, f32::NAN, 200.0)].into_iter().enumerate() {
            let dev = std::env::temp_dir().join(format!("cinder-test-{}-arc{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dev);
            let hw = dev.join("hwmon/hwmon4");
            fs::create_dir_all(&hw).unwrap();
            for (f, text) in files {
                fs::write(hw.join(f), text).unwrap();
            }
            let mut g = Gpu::open(Found { key: "0000:03:00.0".into(), dev: dev.clone(), card: dev.clone(), driver: driver.into(), integrated: false }, false);
            let mut s = Sample::default();
            g.sample(&mut s);
            let same = |a: f32, b: f32| a == b || (a.is_nan() && b.is_nan());
            assert!(same(s.v[m::GPU_EDGE], temp) && same(s.v[m::GPU_MEMT], vram) && same(s.v[m::GPU_MV], mv) && same(s.gpu_cap_w, cap), "{driver} {n}: {:?} {}", s.v, s.gpu_cap_w);
            assert_eq!(g.energy.map(|e| e.0), Some(1_000_000.0), "{driver} {n}: power comes from this counter");
            let _ = fs::remove_dir_all(&dev);
        }
    }

    /// A fake /sys/block: an NVMe drive (its device is the controller; device/device the PCI function), one behind
    /// native multipath (its device is the subsystem, listing the controller) and a SATA drive with no link.
    #[test]
    fn nvme_links_from_sysfs() {
        let dir = std::env::temp_dir().join(format!("cinder-links-{}", std::process::id()));
        let pci = |p: &str, now: &str| {
            let d = dir.join(p);
            std::fs::create_dir_all(&d).unwrap();
            for (f, v) in [("current_link_speed", now), ("current_link_width", "4"), ("max_link_speed", "16.0 GT/s PCIe"), ("max_link_width", "4")] {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        };
        pci("nvme0n1/device/device", "16.0 GT/s PCIe");
        pci("nvme1n1/device/nvme1/device", "8.0 GT/s PCIe");
        std::fs::create_dir_all(dir.join("nvme1n1/device/nvme1n1")).unwrap();
        std::fs::create_dir_all(dir.join("sda/device/scsi_disk")).unwrap();
        let found: Vec<String> = ["nvme0n1", "nvme1n1", "sda"].iter().map(|b| super::nvme_link(&dir.join(b)).map_or_else(String::new, |d| super::link_at(&d))).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found, ["PCIe 4.0 ×4", "PCIe 4.0 ×4 · running at 3.0 ×4 now", ""]);
    }

    #[test]
    fn own_hypot() {
        assert_eq!(super::hypot(3.0, 4.0), 5.0);
        assert_eq!(super::hypotf(-3.0, 4.0), 5.0);
        assert!(super::hypot(1e300, 1e300).is_finite());
        assert_eq!(super::hypot(0.0, -0.0), 0.0);
        assert!(super::hypot(f64::NAN, 1.0).is_nan());
        assert_eq!(super::hypot(f64::INFINITY, f64::NAN), f64::INFINITY);
    }
}
