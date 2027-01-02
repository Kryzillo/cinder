//! Linux: CPU, memory, drives and network from /proc and /sys; graphics from amdgpu, i915/xe and nouveau sysfs, NVML
//! for NVIDIA; everything else hwmon has. `CINDER_FAKE_ROOT` points this file's /sys and /proc reads at a fake tree, for
//! the hardware simulations the tests and beta testers run (tune.rs, which the root helper shares, reads the real ones).

use crate::nvml::{self, Nvml};
use crate::health::Gap;
use crate::hw::boards;
use crate::sampler::{AMD_CPU_ONLY, AMD_LIMIT_C, Core, Dimm, Disk, DiskStat, Info, Reading, Sample, Sensor, Throttle, amd_can, amd_cpu_why, amd_limit, cpu_limit_of, m, nvidia_sample, why, why_chip};
use crate::tune::{asleep, by_label, is_apu};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Instant;

mod display;
pub use display::{displays, displays_with_vrr};
pub mod battery;
pub mod crashes;
pub mod gameprocs;
pub mod health;
pub mod net;
mod throttle;
pub mod volumes;

#[cfg(test)]
thread_local! {
    /// A fake tree for the test on this thread alone, before CINDER_FAKE_ROOT (which is one for the whole process).
    static TEST_ROOT: std::cell::Cell<Option<&'static Path>> = const { std::cell::Cell::new(None) };
}

fn root() -> &'static Path {
    #[cfg(test)]
    if let Some(fake) = TEST_ROOT.get() {
        return fake;
    }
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

fn labeled(hw: &Path, kind: &str, labels: &[&str]) -> Option<PathBuf> {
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

/// Puts the names a driver has for its cards (`name`, by PCI address) in place of the ID list's: the list tells
/// versions of a card apart that are one name to NVIDIA's driver, and its OpenGL answers with the driver's.
fn driver_names(gpus: &mut [(String, String)], name: impl Fn(&str) -> Option<String>) {
    for (key, listed) in gpus {
        if let Some(n) = name(key) {
            *listed = n;
        }
    }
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

/// An AMD graphics card (not integrated graphics) that GPU tuning can work with.
/// shortcut: found once per run; a card plugged in while Cinder runs (eGPU) shows after a restart
pub fn amd_graphics_card() -> bool {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| find_gpus().iter().any(|f| f.driver == "amdgpu" && !f.integrated))
}

/// Every PCI graphics card, cards before integrated graphics.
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

/// Each client's render engine time and cycles so far (0 for the one its driver doesn't count), by client id.
type Clients = HashMap<u64, (u64, u64)>;

/// Intel graphics busy time from DRM fdinfo: their drivers have no busy-% file, so this adds up the render engine
/// time of every client of the card. Only this user's processes are readable, which covers games.
#[derive(Default)]
struct Busy {
    /// pid -> fd numbers that point at /dev/dri, looked for again every few seconds.
    fds: HashMap<u32, Vec<String>>,
    scanned: Option<Instant>,
    /// A client of this card has had a time or cycle count. Until one does nothing is known about the card's load:
    /// older kernels give none, and newer ones not for every chip.
    counted: bool,
    /// The clients as last read, the card's own cycle count and when.
    prev: Option<(Clients, u64, Instant)>,
}

/// What the clients in both readings did in between: one that ended takes nothing back, and one first seen now
/// doesn't bring along everything it did before.
fn grown(was: &Clients, now: &Clients) -> (u64, u64) {
    now.iter().filter_map(|(id, n)| Some((n, was.get(id)?))).fold((0, 0), |sum, (n, w)| (sum.0 + n.0.saturating_sub(w.0), sum.1 + n.1.saturating_sub(w.1)))
}

impl Busy {
    fn percent(&mut self, pci: &str) -> f32 {
        let now = Instant::now();
        let rescan = self.scanned.is_none_or(|t| now.duration_since(t).as_secs() >= 5);
        if rescan {
            self.scanned = Some(now);
        }
        let (mut clients, mut total) = (Clients::new(), 0u64);
        let mut alive = HashSet::new();
        for e in fs::read_dir(sys("/proc")).into_iter().flatten().flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            alive.insert(pid);
            if rescan || !self.fds.contains_key(&pid) {
                let fds = fs::read_dir(e.path().join("fd")).into_iter().flatten().flatten();
                let fds = fds.filter(|f| fs::read_link(f.path()).is_ok_and(|l| l.starts_with("/dev/dri/")));
                self.fds.insert(pid, fds.map(|f| f.file_name().to_string_lossy().into_owned()).collect());
            }
            for fd in &self.fds[&pid] {
                let Ok(info) = fs::read_to_string(e.path().join("fdinfo").join(fd)) else { continue };
                let (mut client, mut mine, mut counts, mut c_ns, mut c_cyc, mut c_tot) = (None, false, false, 0, 0, 0);
                for line in info.lines() {
                    let Some((k, v)) = line.split_once(':') else { continue };
                    let v = v.trim();
                    let n = v.split_ascii_whitespace().next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                    match k {
                        "drm-pdev" => mine = v.eq_ignore_ascii_case(pci),
                        "drm-client-id" => client = Some(n),
                        "drm-engine-render" => (c_ns, counts) = (n, true),
                        "drm-cycles-rcs" => c_cyc = n,
                        "drm-total-cycles-rcs" => (c_tot, counts) = (n, true),
                        _ => {}
                    }
                }
                if mine {
                    // one client open through several fds has one id
                    let id = client.unwrap_or_else(|| (pid as u64) << 32 | fd.parse::<u32>().unwrap_or(0) as u64);
                    clients.insert(id, (c_ns, c_cyc));
                    total = total.max(c_tot);
                    self.counted |= counts;
                }
            }
        }
        self.fds.retain(|p, _| alive.contains(p));
        let out = self.prev.as_ref().filter(|_| self.counted).map_or(f32::NAN, |(was, pt, at)| {
            let (ns, cycles) = grown(was, &clients);
            match total {
                // xe counts GPU cycles against a timestamp; i915 counts nanoseconds
                0 => ns as f32 / now.duration_since(*at).as_nanos().max(1) as f32 * 100.0,
                _ if total > *pt => cycles as f32 / (total - pt) as f32 * 100.0,
                _ => f32::NAN,
            }
        });
        self.prev = Some((clients, total, now));
        out.clamp(0.0, 100.0)
    }
}

enum Kind {
    /// `limits`: the card's own temperature limits, as `AMD_LIMIT_C` lists them.
    Amd { edge: Option<PathBuf>, hot: Option<PathBuf>, mem: Option<PathBuf>, sclk: Option<PathBuf>, mclk: Option<PathBuf>, limits: [f32; 3] },
    Nvidia(Option<(Nvml, nvml::Device)>),
    Intel { act: Option<PathBuf>, temp: Option<PathBuf>, vram_temp: Option<PathBuf>, busy: Busy },
    /// nouveau, radeon and virtual GPUs: whatever hwmon has.
    Other,
}

/// An AMD card's temperature limits from its hwmon folder (the driver answers without waking the card). The usual one
/// stands in where a card gives none (an APU's graphics), or a figure above the usual or too low to be a limit.
fn amd_limits(hw: &Path) -> [f32; 3] {
    let [hot, edge, mem] = AMD_LIMIT_C;
    [(2, hot), (1, edge), (3, mem)].map(|(n, usual)| Some(num(hw.join(format!("temp{n}_crit"))) / 1000.0).filter(|c| (60.0..=usual).contains(c)).unwrap_or(usual))
}

struct Gpu {
    f: Found,
    hw: Option<PathBuf>,
    kind: Kind,
    /// Energy counter reading (µJ) and when (on `Sample::t`'s clock, which goes on while the PC sleeps), for cards
    /// that report energy rather than power (Intel).
    energy: Option<(f64, f64)>,
    /// The last fan speed read. Intel's drivers count pulses since the previous read of the file, so a second
    /// reader in the same second would get next to nothing: the Sensors page shows this instead.
    fan: f32,
    /// AMD: follows the firmware's throttle table from read to read, and what the last read of it gave (the bits in
    /// force and the bits it can report), which an APU's processor shares.
    amd: throttle::Amd,
    amd_bits: Option<(u64, u64)>,
    /// Intel: the driver's throttle reason files, where it makes them.
    gt: Option<throttle::IntelGt>,
    /// NVIDIA: asked for the power the usual call doesn't give.
    nv_power: crate::nvpower::Power,
}

impl Gpu {
    fn open(f: Found, safe: bool) -> Gpu {
        // also for a card that's asleep: the drivers' labels are fixed texts, so looking them up doesn't wake it, and
        // nothing opens it again once it's awake
        let hw = crate::tune::hwmon(&f.dev);
        let h = hw.clone().unwrap_or_default();
        let kind = match f.driver.as_str() {
            "amdgpu" => Kind::Amd {
                edge: by_label(&h, "temp", "edge"),
                hot: by_label(&h, "temp", "junction"),
                mem: by_label(&h, "temp", "mem"),
                sclk: by_label(&h, "freq", "sclk"),
                mclk: by_label(&h, "freq", "mclk"),
                limits: amd_limits(&h),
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
        let gt = if matches!(kind, Kind::Intel { .. }) { throttle::IntelGt::open(&f.card, &f.dev) } else { None };
        let nv_power = crate::nvpower::Power::new(f.key.clone());
        Gpu { f, hw, kind, energy: None, fan: f32::NAN, amd: throttle::Amd::default(), amd_bits: None, gt, nv_power }
    }

    /// Where this card's throttle reasons come from, or why it gives none (for the Thermal history page).
    fn throttle_note(&self) -> String {
        match &self.kind {
            Kind::Amd { .. } if asleep(&self.f.dev) => "The graphics card was asleep when Cinder started. Its firmware's throttle reasons are read while it's awake.".into(),
            Kind::Amd { .. } => {
                let table = fs::read(self.f.dev.join("gpu_metrics")).ok();
                // a throwaway reader: this look mustn't become the baseline the first real sample is compared with
                match table.as_deref().and_then(|b| throttle::Amd::default().bits(b)) {
                    Some(_) => "Read from the graphics card's own firmware (the driver's gpu_metrics table).".into(),
                    None => throttle::amd_gap(table.as_deref(), "graphics card"),
                }
            }
            Kind::Nvidia(Some(_)) if asleep(&self.f.dev) => "The graphics card was asleep when Cinder started. NVIDIA's driver is asked what limits it while it's awake.".into(),
            Kind::Nvidia(Some((nv, d))) if nv.limit_reasons(*d).is_some() => "Read from NVIDIA's driver (its clock event reasons).".into(),
            Kind::Nvidia(Some(_)) => "NVIDIA's driver doesn't say what limits this card.".into(),
            Kind::Nvidia(None) => "NVIDIA's driver library (libnvidia-ml) isn't loaded, and only it says what limits the card.".into(),
            Kind::Intel { .. } if self.gt.is_some() => "Read from Intel's graphics driver (its throttle reason files).".into(),
            Kind::Intel { .. } => "Intel's graphics driver has no throttle reasons for this card.".into(),
            Kind::Other => format!("The {} driver doesn't report throttling.", if self.f.driver.is_empty() { "graphics" } else { &self.f.driver }),
        }
    }

    /// The NVIDIA card's tuning controls (reading them needs no root). Not while it sleeps: NVML would wake it.
    fn nv_tune(&self) -> Option<crate::tune::NvState> {
        match &self.kind {
            _ if asleep(&self.f.dev) => None,
            Kind::Nvidia(Some((nv, d))) => Some(crate::tune::nv_state(nv, *d, &self.f.key)),
            _ => None,
        }
    }

    /// The temperatures (`m` indexes) this card gives while it's awake.
    fn temps(&self) -> Vec<usize> {
        let has = match &self.kind {
            Kind::Amd { edge, hot, mem, .. } => [edge.is_some(), hot.is_some(), mem.is_some()],
            Kind::Intel { temp, vram_temp, .. } => [temp.is_some(), false, vram_temp.is_some()],
            Kind::Nvidia(nv) => [nv.is_some(), false, false],
            Kind::Other => [self.hw.as_ref().is_some_and(|h| h.join("temp1_input").exists()), false, false],
        };
        [m::GPU_EDGE, m::GPU_HOT, m::GPU_MEMT].into_iter().zip(has).filter(|t| t.1).map(|t| t.0).collect()
    }

    /// Fills the GPU metrics of `s`.
    fn sample(&mut self, s: &mut Sample) {
        self.amd_bits = None;
        if asleep(&self.f.dev) {
            (s.gpu_asleep, s.asleep_temps) = (true, self.temps());
            return;
        }
        let v = &mut s.v;
        let hw = self.hw.clone().unwrap_or_default();
        let t = |p: &Option<PathBuf>| p.as_ref().map_or(f32::NAN, |p| num(p) / 1000.0);
        let dev = &self.f.dev;
        match &mut self.kind {
            Kind::Amd { edge, hot, mem, sclk, mclk, limits } => {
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
                // what the firmware says is holding it back; an APU's table also carries bits that are only about its
                // processor cores
                self.amd_bits = fs::read(dev.join("gpu_metrics")).ok().and_then(|b| self.amd.bits(&b));
                if let Some((bits, known)) = self.amd_bits {
                    let own = if self.f.integrated { !AMD_CPU_ONLY } else { u64::MAX };
                    let (now, chip) = amd_limit(bits & own, v, *limits);
                    (s.gpu_thr, s.gpu_limit) = (Throttle { can: amd_can(known & own), now }, chip);
                }
            }
            Kind::Nvidia(Some((nv, d))) => {
                nvidia_sample(nv, *d, s);
                // (with no temperature either, the driver isn't answering at all)
                if s.v[m::GPU_W].is_nan() && s.v[m::GPU_EDGE].is_finite() {
                    s.v[m::GPU_W] = self.nv_power.watts();
                }
                return; // the proprietary driver has no hwmon
            }
            Kind::Nvidia(None) => return,
            Kind::Intel { act, temp, vram_temp, busy } => {
                v[m::GPU_SCLK] = act.as_ref().map_or(f32::NAN, num);
                v[m::GPU_EDGE] = t(temp);
                v[m::GPU_MEMT] = t(vram_temp);
                v[m::GPU_USE] = busy.percent(&self.f.key);
                if let Some((gt, now)) = self.gt.as_ref().and_then(|gt| Some((gt, gt.now()?))) {
                    // a limit on an idle card holds nothing back (load is only known for this user's programs)
                    let now = if v[m::GPU_USE] < 15.0 { 0 } else { now };
                    (s.gpu_thr, s.gpu_limit) = (Throttle { can: gt.can(), now }, why_chip(now));
                }
                // i915 numbers its readings from the start; xe puts the whole card first and the GPU package second, and
                // which of them it has depends on the card. A limit of 0 means none is set
                let first = |files: [&str; 2]| files.map(|f| num(hw.join(f))).into_iter().find(|x| *x > 0.0).unwrap_or(f32::NAN);
                v[m::GPU_MV] = first(["in0_input", "in1_input"]);
                s.gpu_cap_w = first(["power1_max", "power2_max"]) / 1e6;
                // only discrete Arc cards report energy; integrated graphics are part of the CPU package
                let energy = ["energy1_input", "energy2_input"].iter().find_map(|f| rd(hw.join(f))?.parse::<f64>().ok());
                if let Some(e) = energy {
                    // like the processor's: what the card used while the PC slept isn't a second's power
                    v[m::GPU_W] = self.energy.and_then(|(pe, pt)| crate::tune::watts(pe, e, 0.0, s.t - pt, crate::sampler::GAP_S)).map_or(f32::NAN, |w| w as f32);
                    self.energy = Some((e, s.t));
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

/// The physical network adapters: those with a device behind them, by name.
fn nics() -> Vec<String> {
    let mut nics: Vec<String> = fs::read_dir(sys("/sys/class/net")).into_iter().flatten().flatten()
        .filter(|e| e.path().join("device").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    nics.sort();
    nics
}

/// Each logical processor's idle and total time from /proc/stat, by its number plus one (0 is all of them together).
/// One that's switched off (SMT off, a parked core) has no line there and is None: every row keeps its own number.
fn cpu_times(stat: &str) -> Vec<Option<(u64, u64)>> {
    let mut out = Vec::new();
    for l in stat.lines().take_while(|l| l.starts_with("cpu")) {
        let mut f = l.split_ascii_whitespace();
        let i = match f.next().and_then(|n| n.strip_prefix("cpu")) {
            Some("") => 0,
            Some(n) => match n.parse::<usize>() {
                Ok(n) => n + 1,
                Err(_) => continue,
            },
            None => continue,
        };
        let f: Vec<u64> = f.take(8).map(|x| x.parse().unwrap_or(0)).collect();
        if out.len() <= i {
            out.resize(i + 1, None);
        }
        out[i] = Some((f.get(3).unwrap_or(&0) + f.get(4).unwrap_or(&0), f.iter().sum()));
    }
    out
}

/// Each one's usage between two `cpu_times`, in the same places: NaN for one that wasn't on both times.
fn cpu_usage(was: &[Option<(u64, u64)>], now: &[Option<(u64, u64)>]) -> Vec<f32> {
    now.iter().enumerate().map(|(i, n)| match (was.get(i).copied().flatten(), n) {
        (Some((pi, pt)), &Some((idle, tot))) if tot > pt => 100.0 * (1.0 - (idle - pi.min(idle)) as f32 / (tot - pt) as f32),
        _ => f32::NAN,
    }).collect()
}

/// A battery, while it's powering the machine.
fn battery_w(bat: &Path) -> f32 {
    if rd(bat.join("status")).as_deref() != Some("Discharging") {
        return f32::NAN;
    }
    let p = num(bat.join("power_now"));
    let w = if p.is_finite() { p / 1e6 } else { num(bat.join("current_now")) * num(bat.join("voltage_now")) / 1e12 };
    if w > 0.0 && w < 500.0 { w } else { f32::NAN }
}

pub struct Sampler {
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
    /// The graphics cards' names by device, for `sensors`: looking one up reads whole ID lists.
    gpu_names: Vec<(PathBuf, String)>,
    /// The device whose link files `gpu_link` reads.
    gpu_port: Option<PathBuf>,
    gpu_link: String,
    fan_hw: Option<PathBuf>,
    board_found: boards::Found,
    fans: Vec<u8>,
    /// Some laptops have two and drain one after the other. Listed again with `power`: one can be taken out.
    batteries: Vec<PathBuf>,
    /// Whether the PC ran from its battery when that was last looked at (on `Sample::t`'s clock).
    power: (f64, Option<bool>),
    disks: Vec<(String, Option<PathBuf>)>,
    /// Each drive's name and key as found, and for how many looks in a row /sys/block has held others (`drives_look`).
    disk_ids: Vec<(String, String)>,
    disk_looks: u8,
    /// Each drive's NVMe controller (its PCI device), whose link files `disk_links` reads.
    links: Vec<Option<PathBuf>>,
    disk_links: Vec<String>,
    /// Memory module temperature sensors (spd5118, jc42) and their last readings.
    dimm_sensors: Vec<PathBuf>,
    dimm_temps: Vec<f32>,
    nics: Vec<String>,
    prev_stat: Vec<Option<(u64, u64)>>,
    /// The energy counter as last read, and when on `Sample::t`'s clock, which goes on while the PC sleeps.
    prev_energy: Option<(f64, f64)>,
    /// Each drive's counters (its stat line) as last read, for its rates; None where they couldn't be read.
    prev_disk: Option<(Vec<Option<[u64; 17]>>, Instant)>,
    prev_net: Option<(f64, f64, Instant)>,
    cpu_throttle: u64,
    cpu_throttling: bool,
    /// Intel's thermal throttle counters: whether this PC has them, the per-core counts' last total, the time counted
    /// so far, and where they stand.
    heat_counted: bool,
    core_throttles: u64,
    cpu_throttle_ms: Option<u64>,
    cpu_heat: throttle::CpuHeat,
    /// An AMD APU's graphics device, whose firmware table also says what holds the processor back, with a reader of
    /// its own for when another card is the one shown.
    apu: Option<(PathBuf, throttle::Amd)>,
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
        // a row for each one the PC has, those switched off included, so a row's place is always the processor's number
        let online = cpu_times(&stat);
        let threads = online.iter().skip(1).flatten().count();
        let list = |p: &str| crate::tune::cpulist(&rd(sys(p)).unwrap_or_default());
        let rows = list("/sys/devices/system/cpu/present").into_iter().max().map_or(0, |last| last + 1).max(online.len().saturating_sub(1));
        let (p, e) = (list("/sys/devices/cpu_core/cpus"), list("/sys/devices/cpu_atom/cpus"));
        let kinds: Vec<u8> = (0..rows).map(|c| if p.contains(&c) { 1 } else if e.contains(&c) { 2 } else { 0 }).collect();
        // (socket, core): the kernel numbers the cores of every socket from 0
        let topology = |c: usize, f: &str| rd(sys(&format!("/sys/devices/system/cpu/cpu{c}/topology/{f}")));
        let core_ids: Vec<Option<(String, String)>> = (0..rows).map(|c| Some((topology(c, "physical_package_id").unwrap_or_default(), topology(c, "core_id")?))).collect();
        // each socket has a coretemp chip of its own, whose device carries the socket's number (so does its package
        // sensor's label, but older Xeons have no such sensor)
        let sockets: Vec<&PathBuf> = chips.iter().filter(|(_, n)| n == "coretemp").map(|c| &c.0).collect();
        let core_temps: Vec<Option<PathBuf>> = core_ids
            .iter()
            .map(|id| {
                let (socket, core) = id.as_ref()?;
                let hw = if sockets.len() > 1 { *sockets.iter().find(|h| fs::canonicalize(h.join("device")).is_ok_and(|d| d.ends_with(format!("coretemp.{socket}"))))? } else { cpu_hw.as_ref()? };
                by_label(hw, "temp", &format!("Core {core}"))
            })
            .collect();
        // Tdie before Tctl: early Ryzen X chips add an offset to Tctl
        let pkg_temp = cpu_hw.as_ref().and_then(|hw| labeled(hw, "temp", &["Package id 0", "Tdie", "Tctl"]));
        // coretemp reports TjMax as temp*_crit; Ryzen's drivers don't. Desktop Ryzens hold at 95 °C under load,
        // laptop and handheld ones run to 100-105 °C by design.
        // shortcut: 95 also for the Zen 3 parts that stop at 90, and 100 for laptop parts that stop at 95; read the
        // SMU's limit if testers see that
        let ryzen = chips.iter().any(|(_, n)| n == "k10temp" || n == "zenpower");
        let model = rd(sys("/proc/cpuinfo")).unwrap_or_default().lines().find_map(|l| l.strip_prefix("model name").and_then(|r| r.split_once(':')).map(|(_, v)| v.trim().to_string())).unwrap_or_else(|| "CPU".into());
        let (cpu_limit, cpu_limit_est) = pkg_temp.as_ref().map_or((f32::NAN, false), |t| {
            let crit = num(t.with_file_name(t.file_name().unwrap_or_default().to_string_lossy().replace("_input", "_crit"))) / 1000.0;
            cpu_limit_of(crit, ryzen, &model)
        });
        let ccd_temps: Vec<PathBuf> = cpu_hw.as_ref().map_or_else(Vec::new, |hw| (1..=12).filter_map(|i| by_label(hw, "temp", &format!("Tccd{i}"))).collect());
        let svi2: Vec<PathBuf> = cpu_hw.as_ref().map_or_else(Vec::new, |hw| ["SVI2_P_Core", "SVI2_P_SoC"].iter().filter_map(|l| by_label(hw, "power", l)).collect());
        let rapl = crate::tune::energy_zone(&sys("/sys/class/powercap"));
        // (not through `num`: an f32 holds this many microjoules to the nearest 16384)
        let rapl_range = rapl.as_ref().and_then(|z| rd(z.join("max_energy_range_uj"))?.parse::<f64>().ok()).unwrap_or(0.0);

        let found = find_gpus();
        let names: Vec<(String, String, String)> = found.iter().map(|f| gpu_names(&f.dev)).collect(); // reads whole ID lists
        let chosen = pref.and_then(|k| found.iter().find(|f| f.key == k)).or(found.first()).cloned();
        let gpu = chosen.map(|f| Gpu::open(f, safe));
        let heat_counted = ["package", "core"].iter().any(|k| sys(&format!("/sys/devices/system/cpu/cpu0/thermal_throttle/{k}_throttle_count")).exists());
        let apu = found.iter().find(|f| f.driver == "amdgpu" && f.integrated).map(|f| f.dev.clone());
        let apu_table = apu.as_ref().and_then(|dev| fs::read(dev.join("gpu_metrics")).ok());
        let cpu_note = if heat_counted {
            "Thermal throttling is counted by the processor itself (Linux's thermal_throttle counters).".to_string()
        } else if apu_table.as_deref().is_some_and(|b| throttle::Amd::default().bits(b).is_some()) {
            "Read from the processor's own firmware (the graphics driver's gpu_metrics table).".into()
        } else if apu.is_some() {
            throttle::amd_gap(apu_table.as_deref(), "processor")
        } else if rd(sys("/proc/cpuinfo")).is_some_and(|c| c.contains(" hypervisor")) {
            "Virtual machines don't pass the processor's throttling through.".into()
        } else if chips.iter().any(|(_, n)| n == "k10temp" || n == "zenpower") {
            "AMD desktop processors don't tell Linux when or why they throttle.".into()
        } else {
            "This processor doesn't tell Linux when it throttles.".into()
        };
        let throttle_notes = [cpu_note, gpu.as_ref().map_or_else(|| "No graphics card found.".into(), Gpu::throttle_note)];
        let dmi = |f: &str| rd(sys(&format!("/sys/class/dmi/id/{f}"))).unwrap_or_default();
        let kernel = rd(sys("/proc/sys/kernel/osrelease")).unwrap_or_else(|| "unknown".into());
        let board_found = boards::Found::new(&dmi("board_vendor"), &dmi("board_name"), chips.iter().map(|c| c.1.as_str()), &kernel);
        // the chip whose fans can be set comes first, then any other of the board's that measures some. Not ASUS's embedded
        // controller: it sits beside the case-fan chip, and Linux loads its driver by itself but that chip's only after Setup
        let has_fans = |h: &Path| (1..=8).any(|n| h.join(format!("fan{n}_input")).exists());
        let fan_chip = chips.iter().find(|(h, n)| n.starts_with("nct67") && has_fans(h)).or_else(|| chips.iter().find(|(h, n)| n != "asusec" && boards::chip_of(n).is_some() && has_fans(h)));
        let fan_hw = fan_chip.map(|c| c.0.clone());
        let fans: Vec<u8> = (1..=8).filter(|n| fan_hw.as_ref().is_some_and(|h| h.join(format!("fan{n}_input")).exists())).collect();
        let blocks = block_names(&sys("/sys/block"));
        let disk_temp = |b: &str| -> Option<PathBuf> {
            // not a spinning hard drive's: reading it (drivetemp) can restart some drives' spin-down timer, every 10th pass
            if rd(sys("/sys/block").join(b).join("queue/rotational")).as_deref() == Some("1") {
                return None;
            }
            drive_hwmon(&sys("/sys/block").join(b)).map(|h| h.join("temp1_input"))
        };
        let disks: Vec<(String, Option<PathBuf>)> = blocks.iter().map(|b| (b.clone(), disk_temp(b))).collect();
        let links = blocks.iter().map(|b| if b.starts_with("nvme") { nvme_link(&sys("/sys/block").join(b)) } else { None }).collect();
        let dimm_sensors = chips.iter().filter(|(_, n)| n == "spd5118" || n == "jc42").map(|(h, _)| h.join("temp1_input")).collect();
        let (dimms, dimm_slots) = dimms_from_udev(&rd(sys("/run/udev/data/+dmi:id")).unwrap_or_default());

        let osr: HashMap<String, String> = rd(sys("/etc/os-release")).or_else(|| rd(sys("/usr/lib/os-release"))).unwrap_or_default().lines()
            .filter_map(|l| l.split_once('=').map(|(k, v)| (k.to_string(), v.trim_matches('"').to_string())))
            .collect();
        let n_cores = core_ids.iter().flatten().collect::<HashSet<_>>().len();
        let (pc, ec) = (core_ids.iter().zip(&kinds).filter(|(_, k)| **k == 1).filter_map(|(i, _)| i.as_ref()).collect::<HashSet<_>>().len(), core_ids.iter().zip(&kinds).filter(|(i, k)| i.is_some() && **k == 2).count());
        let cpu_cores = if ec > 0 { format!("{n_cores} cores ({pc}P + {ec}E) · {threads} threads") } else { format!("{n_cores} cores · {threads} threads") };
        let g = gpu.as_ref();
        let (mut gpu_name, gpu_vendor, gpu_ids) = g.map_or(("No graphics card found".into(), String::new(), String::new()), |g| found.iter().position(|f| f.key == g.f.key).map_or_else(Default::default, |i| names[i].clone()));
        let mut vram_total_gb = g.map_or(f32::NAN, |g| num(g.f.dev.join("mem_info_vram_total")) / 1073741824.0);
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
        // what this PC is without, for the pages to ask (`Info::gap`): wherever a look above found no source.
        // (Power that only root may read isn't here: that changes while Cinder runs, and `Sample::cpu_locked` says it.)
        let mut gaps: Vec<(Reading, Gap)> = Vec::new();
        let mut gap = |readings: &[Reading], why: &str| gaps.extend(readings.iter().map(|r| (*r, Gap::Unsupported(why.into()))));
        if cpu_hw.is_none() {
            gap(&[Reading::CpuTemp, Reading::CoreTemp], if rd(sys("/proc/cpuinfo")).is_some_and(|c| c.contains(" hypervisor")) {
                "Virtual machines don't pass the processor's temperature through."
            } else {
                "No CPU temperature driver (coretemp, k10temp or zenpower) is loaded."
            });
        } else {
            if pkg_temp.is_none() {
                gap(&[Reading::CpuTemp], "This processor's sensor driver doesn't give a temperature for the whole processor.");
            }
            if core_temps.iter().all(Option::is_none) {
                gap(&[Reading::CoreTemp], "This processor's sensor driver doesn't give a temperature for each core.");
            }
        }
        if rapl.is_none() && svi2.is_empty() {
            gap(&[Reading::CpuPower], "Linux shows no energy counter for this processor.");
        }
        if board_found.chips.is_empty() {
            gap(&[Reading::BoardTemps], "Linux shows no motherboard sensor chip that Cinder knows. Many boards need its driver loaded first (nct6775, nct6683, it87 or asus-ec-sensors).");
        }
        // (the service and Settings only ever set fans on these: `tune::case_fan_hwmon`)
        let settable = fan_chip.is_some_and(|c| c.1.starts_with("nct67"));
        let fan_ctl: Vec<u8> = fans.iter().copied().filter(|_| settable).filter(|n| fan_hw.as_ref().is_some_and(|h| h.join(format!("pwm{n}")).exists())).collect();
        if fans.is_empty() {
            gap(&[Reading::CaseFans, Reading::FanControl], "Linux shows no motherboard chip that runs case fans. Cinder's setup loads the driver for Nuvoton NCT67xx chips; other chips need theirs loaded (it87 or nct6683).");
        } else if !settable {
            gap(&[Reading::FanControl], &format!("Cinder sets case fans on Nuvoton NCT67xx chips only. It just reads this board's chip ({}).", fan_chip.and_then(|c| boards::chip_of(&c.1)).map_or("unknown", |c| c.name)));
        } else if fan_ctl.is_empty() {
            gap(&[Reading::FanControl], "This board's fan chip only measures speeds here: Linux shows no speed control for its headers.");
        }
        // The link the GPU negotiated with the CPU is on the first device below the root port
        // (RDNA3 cards sit behind their own PCIe switch, which always reports full speed).
        let gpu_port = g.and_then(|g| {
            g.f.dev.ancestors().find(|a| a.parent().and_then(Path::parent).and_then(Path::file_name).is_some_and(|n| n.to_string_lossy().starts_with("pci"))).map(Path::to_path_buf)
        });
        let mut info = Info {
            cpu_name: crate::sampler::cpu_name(&model),
            cpu_cores,
            cpu_limit_c: cpu_limit,
            cpu_limit_est,
            cpu_dies: core_temps.iter().all(Option::is_none) && !ccd_temps.is_empty(),
            cpu_max_mhz: (0..rows).map(|c| num(sys(&format!("/sys/devices/system/cpu/cpu{c}/cpufreq/cpuinfo_max_freq"))) / 1000.0).fold(f32::NAN, f32::max),
            gpu_name,
            gpu_vendor,
            gpu_ids,
            gpu_driver,
            gpu_dev: g.map(|g| g.f.dev.clone()),
            gpu_integrated: g.is_some_and(|g| g.f.integrated),
            vbios: g.and_then(|g| rd(g.f.dev.join("vbios_version"))).unwrap_or_default(),
            vram_total_gb,
            vram_vendor: g.and_then(|g| rd(g.f.dev.join("mem_info_vram_vendor"))).map(|v| capitalize(&v)).unwrap_or_default(),
            gpus: found.iter().zip(&names).map(|(f, n)| (f.key.clone(), format!("{}{}", n.0, if f.integrated { " (integrated)" } else { "" }))).collect(),
            gpu_key: g.map(|g| g.f.key.clone()).unwrap_or_default(),
            gpu_models: Vec::new(),
            gpu_makers: [found.iter().any(|f| f.driver == "amdgpu" && !f.integrated), found.iter().any(|f| rd(f.dev.join("vendor")).as_deref() == Some("0x10de"))],
            board: format!("{} {}", dmi("board_vendor").replace("ASUSTeK COMPUTER INC.", "ASUS"), dmi("board_name")).trim().to_string(),
            board_found: board_found.clone(),
            bios: format!("{} ({})", dmi("bios_version"), dmi("bios_date")),
            os: {
                // most PRETTY_NAMEs already carry the version ("Ubuntu 22.04.5 LTS"); SteamOS's doesn't
                let (pretty, ver) = (osr.get("PRETTY_NAME").map_or("Linux", |s| s), osr.get("VERSION_ID").map_or("", |s| s));
                if pretty.contains(ver) { pretty.to_string() } else { format!("{pretty} {ver}") }
            },
            kernel: if kernel == "unknown" { String::new() } else { kernel },
            disks: {
                let mut list: Vec<Disk> = blocks.iter().map(|b| {
                    let dev = sys("/sys/block").join(b);
                    // a drive's warning temperature sits beside its reading; some report nonsense like 65535 °C
                    let warn_c = disks.iter().find(|d| &d.0 == b).and_then(|d| d.1.as_ref()).map(|t| num(t.with_file_name("temp1_max")) / 1000.0).filter(|w| (40.0..=110.0).contains(w));
                    let (model, key) = drive_id(root(), b);
                    Disk { name: b.clone(), model, size_gb: num(dev.join("size")) * 512.0 / 1e9, warn_c, kind: crate::format::drive_kind(b), key }
                }).collect();
                crate::drivekey::dedup(list.iter_mut().map(|d| &mut d.key));
                list
            },
            dimms,
            dimm_slots,
            fan_headers: fans.clone(),
            fan_ctl,
            missing,
            gaps,
            throttle_notes,
        };
        if let Some(Gpu { kind: Kind::Nvidia(Some((nv, _))), .. }) = g {
            driver_names(&mut info.gpus, |key| nv.name(nv.by_pci(key)?));
        }
        let s = Sampler {
            // identical drives end in "#2", "#3" in the list: the check compares each with its own key
            disk_ids: info.disks.iter().map(|d| (d.name.clone(), d.key.split('#').next().unwrap_or_default().to_string())).collect(),
            disk_looks: 0,
            pkg_temp,
            cpu_limit,
            core_temps,
            ccd_temps,
            kinds,
            rapl,
            rapl_range,
            svi2,
            gpu,
            gpu_names: found.into_iter().zip(names).map(|(f, n)| (f.dev, n.0)).collect(),
            gpu_port,
            gpu_link: String::new(),
            fan_hw,
            board_found,
            fans,
            batteries: Vec::new(),
            power: (f64::NEG_INFINITY, None),
            disks,
            links,
            disk_links: Vec::new(),
            dimm_sensors,
            dimm_temps: Vec::new(),
            nics: nics(),
            prev_stat: Vec::new(),
            prev_energy: None,
            prev_disk: None,
            prev_net: None,
            cpu_throttle: 0,
            cpu_throttling: false,
            heat_counted,
            core_throttles: 0,
            cpu_throttle_ms: None,
            cpu_heat: throttle::CpuHeat::default(),
            apu: apu.map(|dev| (dev, throttle::Amd::default())),
            disk_temps: Vec::new(),
            fan_rpm: [f32::NAN; 8],
            tick: 0,
        };
        (s, info)
    }

    /// Takes over the counters `old` last read, when the hardware is found again in the middle of a run: the second in
    /// between is then measured like any other (for the drives: operations, response times and busy time, not the bytes
    /// alone), instead of being a first reading. With them the processor's throttling event that's going on, and the
    /// fan speeds held until their next read, which is up to a minute away behind a hidden window.
    pub fn carry(&mut self, old: &Sampler) {
        if let Some((prev, at)) = &old.prev_disk {
            self.prev_disk = Some((carried(prev, &old.disk_ids, &self.disk_ids), *at));
        }
        self.cpu_heat = old.cpu_heat;
        self.prev_stat.clone_from(&old.prev_stat);
        (self.nics, self.prev_net) = (old.nics.clone(), old.prev_net); // (other adapters now: `sample` starts over)
        if self.fan_hw == old.fan_hw {
            self.fan_rpm = old.fan_rpm;
        }
        if self.rapl == old.rapl {
            self.prev_energy = old.prev_energy;
        }
    }

    /// The NVIDIA card's tuning controls, if the card shown is one.
    pub fn nv_tune(&self) -> Option<crate::tune::NvState> {
        self.gpu.as_ref().and_then(Gpu::nv_tune)
    }

    /// `read_fans` is off in most passes (`sampler::reads_fans`): a case-fan read makes the
    /// Super I/O driver refresh every register once its 1.5 s cache expires, which on ASUS boards goes through ACPI and
    /// costs about 60 ms of CPU.
    /// `helper_cpu_w` is CPU power from the root helper, for when the energy counter is root-only.
    pub fn sample(&mut self, read_fans: bool, helper_cpu_w: Option<f32>) -> Sample {
        let now = Instant::now();
        let mut s = Sample { t: crate::sampler::clock(now), ..Sample::default() };

        let stat = cpu_times(&rd(sys("/proc/stat")).unwrap_or_default());
        let usage = cpu_usage(&self.prev_stat, &stat);
        self.prev_stat = stat;
        let v = &mut s.v;
        v[m::CPU_USE] = usage.first().copied().unwrap_or(f32::NAN);
        s.cores = (0..self.kinds.len()).map(|c| Core {
            mv: f32::NAN,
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
        // the hottest core's own, or where the processor has a sensor for each core complex die instead (AMD), the
        // hottest die's (`Info::cpu_dies`). A heat limit goes by this and the package's (`Sample::cpu_hottest`).
        // (`f32::max` passes over the ones that read nothing)
        let hottest = s.cores.iter().map(|c| c.temp).chain(self.ccd_temps.iter().map(|p| num(p) / 1000.0));
        v[m::CPU_HOT] = hottest.fold(f32::NAN, f32::max);
        if let Some(z) = &self.rapl {
            match rd(z.join("energy_uj")).and_then(|e| e.parse::<f64>().ok()) {
                Some(e) => {
                    // by the clock that goes on in sleep: what the PC used asleep isn't a second's power
                    if let Some(w) = self.prev_energy.and_then(|(pe, pt)| crate::tune::watts(pe, e, self.rapl_range, s.t - pt, crate::sampler::GAP_S)) {
                        v[m::CPU_W] = w as f32;
                    }
                    self.prev_energy = Some((e, s.t));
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
        if self.heat_counted {
            // the package's two counters every pass; the per-core ones (a file per thread) every 10th
            // shortcut: the first package only; add the others' if a multi-socket PC ever matters
            let counter = |cpu: usize, f: &str| rd(sys(&format!("/sys/devices/system/cpu/cpu{cpu}/thermal_throttle/{f}"))).and_then(|n| n.parse::<u64>().ok());
            if self.tick % 10 == 0 {
                self.core_throttles = (0..self.kinds.len()).filter_map(|c| counter(c, "core_throttle_count")).sum();
            }
            self.cpu_throttle = self.core_throttles + counter(0, "package_throttle_count").unwrap_or(0);
            self.cpu_throttle_ms = counter(0, "package_throttle_total_time_ms").or_else(|| counter(0, "core_throttle_total_time_ms"));
            self.cpu_throttling = self.cpu_heat.step(self.cpu_throttle, self.cpu_throttle_ms.unwrap_or(0), v[m::CPU_TEMP] >= self.cpu_limit - 3.0);
            s.cpu_thr = Throttle { can: why::THERMAL, now: if self.cpu_throttling { why::THERMAL } else { 0 } };
        }
        s.cpu_throttle = self.heat_counted.then_some(self.cpu_throttle);
        s.cpu_throttle_ms = self.cpu_throttle_ms;
        s.cpu_hot = self.cpu_throttling;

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
        // an AMD APU's firmware also says what holds its processor back: read from the table the graphics just read
        // when they are the card shown, else from the APU's own
        if let Some((dev, own)) = &mut self.apu {
            let bits = match &self.gpu {
                Some(g) if g.f.dev == *dev => g.amd_bits,
                _ if asleep(dev) => None,
                _ => fs::read(dev.join("gpu_metrics")).ok().and_then(|b| own.bits(&b)),
            };
            if let Some((bits, known)) = bits {
                s.cpu_thr = Throttle { can: amd_cpu_why(known), now: amd_cpu_why(bits) };
                s.cpu_hot |= s.cpu_thr.now & why::THERMAL != 0;
            }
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

        // drives: everything comes from each one's stat line. The counters are the kernel's own: reading them sends
        // the drive nothing, so a sleeping hard drive stays asleep.
        let io: Vec<Option<[u64; 17]>> = self.disks.iter().map(|(b, _)| read_stat(&sys("/sys/block"), b)).collect();
        // NVMe temperatures are SMART queries that wake the drive: every 10th pass is plenty. The same for the links and
        // memory temperatures.
        if self.tick % 10 == 0 {
            self.disk_temps = self.disks.iter().map(|(_, t)| t.as_ref().map_or(f32::NAN, |p| num(p) / 1000.0)).collect();
            self.disk_links = self.links.iter().map(|l| l.as_deref().map_or_else(String::new, link_at)).collect();
            self.dimm_temps = self.dimm_sensors.iter().map(|p| num(p) / 1000.0).collect();
            // a drive plugged in, pulled out or swapped: the list is made again (procio.rs passes this on to the sampler)
            let again;
            (self.disk_looks, again) = drives_look(root(), &self.disk_ids, self.disk_looks);
            if again {
                DRIVES_CHANGED.store(true, Relaxed);
            }
        }
        // never a sleeping card's link: newer kernels power the card up to read it, older ones read nonsense
        if s.gpu_asleep {
            self.gpu_link.clear();
        } else if self.tick.is_multiple_of(10) {
            self.gpu_link = self.gpu_port.as_deref().map_or_else(String::new, link_at);
        }
        s.gpu_link = self.gpu_link.clone();
        s.disk_temps = self.disk_temps.clone();
        s.disk_links = self.disk_links.clone();
        s.dimm_temps = self.dimm_temps.clone();
        if let Some((prev, pt)) = &self.prev_disk {
            let dt = now.duration_since(*pt).as_secs_f64().max(0.05);
            (s.disk_io, s.disk_stat) = prev.iter().zip(&io).map(|(p, n)| disk_delta(p.as_ref(), n.as_ref(), dt)).unzip();
            // a drive whose counters can't be read leaves the totals to the others; none readable is "not reported"
            for (k, slot) in [m::DISK_R, m::DISK_W].into_iter().enumerate() {
                v[slot] = s.disk_io.iter().map(|d| d[k]).filter(|x| x.is_finite()).fold(f32::NAN, |a, x| if a.is_nan() { x } else { a + x });
            }
        } else {
            // the first reading has no rates yet, only where the counters stand
            s.disk_stat = io.iter().map(|n| disk_delta(None, n.as_ref(), 1.0).1).collect();
        }
        self.prev_disk = Some((io, now));
        // an adapter plugged in or pulled out (a dock, a USB one) starts the measuring over, so what a new one has
        // moved so far doesn't read as traffic of this second
        let nics = nics();
        if nics != self.nics {
            (self.nics, self.prev_net) = (nics, None);
        }
        let (mut rx, mut tx) = (0.0, 0.0);
        for n in &self.nics {
            // f64: these counters outgrow f32 precision after ~100 GB
            let bytes = |f: &str| rd(sys(&format!("/sys/class/net/{n}/statistics/{f}"))).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
            rx += bytes("rx_bytes");
            tx += bytes("tx_bytes");
        }
        if let (Some((prx, ptx, pt)), false) = (self.prev_net, self.nics.is_empty()) {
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
        if s.t - self.power.0 >= 5.0 {
            self.power = (s.t, battery::on_battery());
            self.batteries = battery::dirs();
        }
        s.on_battery = self.power.1;
        let bat = self.batteries.iter().map(|b| battery_w(b)).filter(|w| w.is_finite()).reduce(|a, b| a + b).unwrap_or(f32::NAN);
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
        let mut chips: Vec<(PathBuf, String, Option<&boards::Chip>)> = hwmons().into_iter().filter_map(|h| {
            let name = rd(h.join("name")).unwrap_or_default();
            // a spinning hard drive's (see disk_temp): listed, it would be read again and again, hidden window included
            if name == "drivetemp" && spinning(&h) {
                return None;
            }
            let model = || rd(h.join("device/model")).filter(|m| !m.is_empty()).unwrap_or_else(|| h.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
            let chip = match name.as_str() {
                "coretemp" | "k10temp" | "zenpower" => format!("Processor ({name})"),
                "amdgpu" | "nouveau" | "i915" | "xe" | "radeon" => {
                    let known = fs::canonicalize(h.join("device")).ok().and_then(|dev| self.gpu_names.iter().find(|g| g.0 == dev));
                    format!("Graphics ({})", known.map_or_else(|| gpu_names(&h.join("device")).0, |g| g.1.clone()))
                }
                "nvme" => format!("NVMe · {}", model()),
                "drivetemp" => format!("SATA · {}", model()),
                n if boards::chip_of(n).is_some() => crate::sampler::board_heading(boards::chip_of(n).map_or(n, |c| c.name)),
                "acpitz" => "ACPI thermal zone".into(),
                n if n.starts_with("iwlwifi") => "Wi-Fi".into(),
                n if n.starts_with("BAT") => "Battery".into(),
                _ => name.clone(),
            };
            Some((h, chip, boards::chip_of(&name)))
        }).collect();
        // several of one name (two drives of a model, memory modules, two sockets) each say which device they are
        let names: Vec<String> = chips.iter().map(|c| c.1.clone()).collect();
        for (h, chip, _) in &mut chips {
            if names.iter().filter(|n| *n == chip).count() > 1 {
                let dev = fs::canonicalize(h.join("device")).unwrap_or_else(|_| h.clone());
                *chip += &format!(" · {}", dev.file_name().unwrap_or_default().to_string_lossy());
            }
        }
        for (h, chip, known) in chips {
            let mut fed: Vec<String> = Vec::new();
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
                let raw = rd(h.join(format!("{stem}_label")));
                // the nct6775 driver labels a temperature with the source it is set to: one label twice is one sensor,
                // but for "Virtual_TEMP", which three sources share
                if kind == "temp" && known.is_some_and(|c| c.driver == "nct6775") && let Some(l) = raw.as_ref().filter(|l| *l != "Virtual_TEMP") {
                    if fed.contains(l) {
                        continue;
                    }
                    fed.push(l.clone());
                }
                let board = known.map(|c| self.board_found.tag(c, &kind, stem[kind.len()..].parse().unwrap_or(0), raw.as_deref(), self.fan_hw.as_ref() == Some(&h)));
                let div = div / board.as_ref().map_or(1.0, |b| b.scale);
                let label = match &raw {
                    Some(l) => pretty(l),
                    None => generic(&kind, &stem[kind.len()..]),
                };
                let label = if avg { format!("{label} (average)") } else { label };
                out.push(Sensor { div, path: h.join(&f), pm: pm.clone(), board, ..Sensor::new(&chip, &label, unit) });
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
        if let Some(Gpu { kind: Kind::Nvidia(Some((n, d))), f, nv_power, .. }) = &self.gpu
            && !asleep(&f.dev)
        {
            let w = Some(n.power_w(*d)).filter(|w| w.is_finite()).unwrap_or_else(|| nv_power.watts());
            nv = Some([n.temp(*d), w, n.clock_mhz(*d, nvml::GRAPHICS), n.clock_mhz(*d, nvml::MEM), n.fan_pct(*d)]);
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
        "PPT" => "Power", // the board's on newer cards, the chip's on older ones, an APU's with its processor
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

/// Unlabeled inputs: "fan2" becomes "Fan 2", "in5" becomes "Voltage 5".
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
    unsafe extern "C" {
        fn tzset(); // the libc crate has it for Windows only
    }
    // SAFETY: tzset takes nothing; localtime_r fills the zeroed struct it's given
    unsafe {
        tzset(); // localtime_r alone stays in the zone the PC was in when Cinder started
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [tm.tm_year as u32 + 1900, tm.tm_mon as u32 + 1, tm.tm_mday as u32, tm.tm_hour as u32, tm.tm_min as u32, tm.tm_sec as u32]
    }
}

/// How many seconds local time is ahead of Unix time at `t`: where clocks change it isn't the same all year.
pub fn local_offset(t: i64) -> i64 {
    // SAFETY: localtime_r fills the zeroed struct it's given
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&(t as libc::time_t), &mut tm);
        tm.tm_gmtoff as i64
    }
}

pub fn uptime_s() -> u64 {
    rd(sys("/proc/uptime")).and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) as u64
}

pub const NO_NOTIFY: &str = "Alerts need the notify-send program, which isn't installed or didn't answer. It comes with the libnotify package.";

fn notify_failed(r: &std::io::Result<std::process::ExitStatus>) -> bool {
    !r.as_ref().is_ok_and(|s| s.success())
}

/// A desktop notification. Runs on its own thread so a slow notification daemon never stalls sampling. The log says
/// once when they don't work.
pub fn notify(title: &str, body: &str, urgent: bool) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        let urgency = if urgent { "critical" } else { "normal" };
        let r = std::process::Command::new("notify-send").args(["-a", "Cinder", "-i", crate::settings::APP_ID, "-u", urgency, &title, &body]).status();
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if notify_failed(&r) && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            crate::diag::log(NO_NOTIFY);
        }
    });
}

/// Open a folder or file in the desktop's file manager.
pub fn open(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || std::process::Command::new("xdg-open").arg(p).status()); // reaped, so no zombie
}

/// Starts a game, or asks its launcher to, on a thread of its own; `done` hears whether that worked, which takes a few
/// seconds to tell. `safe`: Cinder is in safe mode, and the game isn't handed what that set.
pub fn start(what: crate::games::start::Start, safe: bool, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    use crate::games::start::{Start, folder};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    std::thread::spawn(move || {
        let (program, args) = match what {
            Start::Link(link) => ("xdg-open".into(), link),
            Start::Program(program, args) => (program, args),
            Start::App(_) | Start::In(..) => return done(Err("that is a Windows game".into())),
        };
        let mut c = Command::new(&program);
        // a group of its own: what ends Cinder in a terminal doesn't end the game
        c.args(args.split_whitespace()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
        if safe {
            crate::app::SOFTWARE_VARS.iter().for_each(|v| _ = c.env_remove(v));
        }
        if let Some(dir) = folder(&program) {
            c.current_dir(dir);
        }
        let mut child = match c.spawn() {
            Ok(child) => child,
            Err(e) => return done(Err(format!("{}: {e}", program.display()))),
        };
        // one that fails does so soon; a game that fails later isn't one that didn't start
        for _ in 0..50 {
            match child.try_wait() {
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
                Ok(Some(s)) if !s.success() => return done(Err(format!("{} gave up ({s})", program.display()))),
                _ => break,
            }
        }
        done(Ok(()));
        let _ = child.wait(); // reaped, so no zombie
    });
}

/// Ask a process to quit (SIGTERM). `start`: when it started, as the list had it. Its pid may be another program's by
/// now, and that one is left alone.
pub fn end_process(pid: u32, start: u64) -> std::io::Result<()> {
    if crate::procs::started(pid) != Some(start) {
        return Err(std::io::Error::other("it has already closed"));
    }
    let pid = libc::pid_t::try_from(pid).map_err(|_| std::io::Error::other("bad process id"))?;
    // SAFETY: plain syscall
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

pub fn autostart_path() -> PathBuf {
    dirs::config_dir().filter(|_| !cfg!(test)).unwrap_or_else(|| crate::settings::home().join(".config")).join("autostart").join(format!("{}.desktop", crate::settings::APP_ID))
}

pub fn autostart_enabled() -> bool {
    autostart_path().exists()
}

pub fn set_autostart(on: bool) -> std::io::Result<()> {
    if on {
        // the installed copy, also from the download it was installed from: that one may be deleted
        let installed = crate::setup::install_dir().join("cinder");
        let exe = if installed.exists() { installed } else { crate::setup::program()? };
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

/// The hwmon folder of the drive at `block` (/sys/block/nvme0n1). SATA drives (drivetemp) keep theirs in
/// device/hwmon/hwmonN, NVMe drives in device/hwmonN. With native multipath an NVMe drive's device is its subsystem,
/// and the folder is in one of the controllers listed there.
fn drive_hwmon(block: &Path) -> Option<PathBuf> {
    let starting = |dir: &Path, with: &str| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(with)).map(|e| e.path()).collect();
        v.sort();
        v
    };
    let dev = block.join("device");
    let own = |d: &Path| crate::tune::hwmon(d).or_else(|| starting(d, "hwmon").into_iter().find(|p| !p.ends_with("hwmon")));
    own(&dev).or_else(|| starting(&dev, "nvme").iter().find_map(|c| own(c)))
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

/// Whether a name under /sys/block is a whole drive's: NVMe, SATA and USB (sd), SD and eMMC (mmcblk) and virtual
/// disks. Never an eMMC's boot areas (mmcblk0boot0), or the hidden twin of an NVMe drive under native multipath
/// (nvme0c0n1), which would show one drive twice and count its work twice.
pub(crate) fn is_drive(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    if let Some(n) = name.strip_prefix("mmcblk") {
        return digits(n);
    }
    if let Some(n) = name.strip_prefix("nvme") {
        return n.split_once('n').is_some_and(|(ctrl, ns)| digits(ctrl) && digits(ns));
    }
    ["sd", "vd", "xvd"].iter().any(|p| name.starts_with(p))
}

/// The whole drives under `blocks` (/sys/block), by name; never the stacked or made-up devices (dm, md, loop, zram),
/// which would count their drives' work twice.
fn block_names(blocks: &Path) -> Vec<String> {
    let mut blocks: Vec<String> = fs::read_dir(blocks).into_iter().flatten().flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_drive(n))
        .collect();
    blocks.sort();
    blocks
}

/// The model and key (drivekey.rs) of /sys/block/`block` under `root`, as the drive there is now.
fn drive_id(root: &Path, block: &str) -> (String, String) {
    let dev = root.join("sys/block").join(block);
    let model = rd(dev.join("device/model")).unwrap_or_default();
    let sectors: u64 = rd(dev.join("size")).and_then(|s| s.parse().ok()).unwrap_or(0);
    let key = crate::drivekey::linux_key(root, crate::drivekey::salt(), block, &model, sectors * 512);
    (model, key)
}

/// One look at the drives under `root`, every ten samples. `known` is what the sampler found (each drive's name and
/// key) and `looks` how many looks in a row have found something else: a drive plugged in or pulled out, or another
/// drive under an old name (one pulled out and another plugged in between two looks). Returns the new count and
/// whether the hardware should be found again now. A new drive's key comes from what udev records about it
/// (`drivekey::linux_key`), which is there a moment after the drive itself: found before that, the drive would get
/// another key than at every later start and its history would split in two. So this waits until udev has a record
/// of every drive, for three looks at most; a PC without udev has nothing to wait for.
fn drives_look(root: &Path, known: &[(String, String)], looks: u8) -> (u8, bool) {
    let blocks = root.join("sys/block");
    let names = block_names(&blocks);
    if names.iter().eq(known.iter().map(|d| &d.0)) && known.iter().all(|(b, key)| drive_id(root, b).1 == *key) {
        return (0, false);
    }
    let udev = root.join("run/udev/data");
    let recorded = !udev.is_dir() || names.iter().all(|b| rd(blocks.join(b).join("dev")).is_some_and(|dev| udev.join(format!("b{dev}")).exists()));
    (looks.saturating_add(1), recorded || looks >= 2)
}

/// Set when the drives of /sys/block are no longer the ones this sampler found.
static DRIVES_CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether a drive was plugged in or pulled out since this was last asked: the caller has the hardware found again.
pub fn drives_changed() -> bool {
    DRIVES_CHANGED.swap(false, Relaxed)
}

/// A drive's counters as they stand, from its stat file under `blocks` (/sys/block). None when there is no such line,
/// and when the kernel was told not to count for this drive (queue/iostats is 0): its counters stand still then, which
/// must not read as a drive that does nothing.
fn read_stat(blocks: &Path, name: &str) -> Option<[u64; 17]> {
    let dir = blocks.join(name);
    if rd(dir.join("queue/iostats")).as_deref() == Some("0") {
        return None;
    }
    stat_fields(&rd(dir.join("stat"))?)
}

/// A drive's stat line (the kernel's Documentation/block/stat.rst): reads completed, reads merged, sectors read,
/// ms spent reading, the same four for writes, requests in flight, ms with any request in flight, ms weighted by
/// the requests waiting, then discards and flushes. Kernels before 4.18 have 11 fields, before 5.5 15: the missing
/// ones read 0. Anything else isn't a stat line.
fn stat_fields(line: &str) -> Option<[u64; 17]> {
    let mut f = [0u64; 17];
    let mut n = 0;
    for (slot, x) in f.iter_mut().zip(line.split_ascii_whitespace()) {
        *slot = x.parse().ok()?;
        n += 1;
    }
    (n >= 11).then_some(f)
}

/// The stat lines the drives of `old` last gave (`prev`, in its order), for the drives of `new`: a drive keeps its
/// line when it is the same drive (its key) under the same name. Any other has no earlier reading, so a drive that
/// took another's name never has its counters measured against the other's.
fn carried(prev: &[Option<[u64; 17]>], old: &[(String, String)], new: &[(String, String)]) -> Vec<Option<[u64; 17]>> {
    new.iter().map(|d| old.iter().position(|o| o == d).and_then(|i| prev.get(i).copied().flatten())).collect()
}

#[test]
fn drive_counters_cross_the_hardware_found_again() {
    let id = |name: &str, key: &str| (name.to_string(), key.to_string());
    let line = |reads: u64| { let mut f = [0u64; 17]; (f[0], f[2], f[3], f[9]) = (reads, reads * 8, reads / 2, reads / 4); Some(f) };
    let old = [id("nvme0n1", "key-a"), id("sda", "key-b"), id("sdb", "key-c")];
    let prev = [line(1000), line(400), None];
    // found again with a stick plugged in (it sorts in the middle), and another drive under the old name sdb
    let new = [id("nvme0n1", "key-a"), id("nvme1n1", "key-d"), id("sda", "key-b"), id("sdb", "key-e")];
    let kept = carried(&prev, &old, &new);
    assert_eq!(kept, [line(1000), None, line(400), None]);
    // the drive that was there all along: the second across the new sampler has its operations, response time and
    // busy time, not only its bytes
    let (io, st) = disk_delta(kept[0].as_ref(), line(1200).as_ref(), 1.0);
    assert_eq!((io[0], st.r_iops, st.r_ms, st.busy_pct, st.read_bytes), (0.8192, 200.0, 0.5, 5.0, Some(1200 * 8 * 512)));
    // the new ones start with a first reading: where the counters stand, and no rates made from another drive's
    for n in [1, 3] {
        let (io, st) = disk_delta(kept[n].as_ref(), line(50).as_ref(), 1.0);
        assert!(io[0].is_nan() && st.r_iops.is_nan() && st.busy_pct.is_nan() && st.read_bytes == Some(50 * 8 * 512));
    }
    // a list that didn't change keeps every line; a drive whose line couldn't be read has none to keep
    assert_eq!(carried(&prev, &old, &old), prev);
}

/// A drive's MB/s read and written and its `DiskStat`, from its stat line read twice `dt` seconds apart. Without
/// an earlier reading there are only the counters since boot; without one now, nothing. A counter that went down
/// means the drive was attached again and counts from 0: that interval can't be measured and reads "not reported",
/// never 0. The four time counters are 32-bit milliseconds and wrap (after 49 days of work, sooner for the queue's):
/// those are followed through.
fn disk_delta(prev: Option<&[u64; 17]>, now: Option<&[u64; 17]>, dt: f64) -> ([f32; 2], DiskStat) {
    let Some(now) = now else { return ([f32::NAN; 2], DiskStat::default()) };
    let st = DiskStat { read_bytes: Some(now[2] * 512), write_bytes: Some(now[6] * 512), ..Default::default() };
    let Some(prev) = prev else { return ([f32::NAN; 2], st) };
    let grew = |i: usize| now[i].checked_sub(prev[i]);
    let ms = |i: usize| grew(i).or_else(|| (prev[i] <= u32::MAX as u64 && prev[i] - now[i] > 1 << 31).then(|| now[i] + (1 << 32) - prev[i]));
    let (Some(reads), Some(writes), Some(read), Some(written)) = (grew(0), grew(4), grew(2), grew(6)) else { return ([f32::NAN; 2], st) };
    let (Some(read_ms), Some(write_ms), Some(busy), Some(queue)) = (ms(3), ms(7), ms(9), ms(10)) else { return ([f32::NAN; 2], st) };
    // the time one operation took on average; none ran = no figure, which is not 0 ms
    let each = |ms: u64, n: u64| if n == 0 { f32::NAN } else { (ms as f64 / n as f64) as f32 };
    let st = DiskStat {
        r_iops: (reads as f64 / dt) as f32,
        w_iops: (writes as f64 / dt) as f32,
        r_ms: each(read_ms, reads),
        w_ms: each(write_ms, writes),
        // the kernel counts a jiffy as busy when a request started or ended in it, so this can run a little over
        busy_pct: (busy as f64 / (dt * 10.0)).min(100.0) as f32,
        queue: (queue as f64 / (dt * 1000.0)) as f32,
        ..st
    };
    ([read, written].map(|sectors| (sectors as f64 * 512.0 / 1e6 / dt) as f32), st)
}

#[test]
fn drive_counters() {
    // a line as today's kernels write it (the shape of a real one, the figures made up), and older kernels' 11 fields
    let line = "  357284     2142 44796482   139300       81      109     1496      330        0   372131   139667        0        0        0        0       17       36";
    let a = stat_fields(line).unwrap();
    assert_eq!((a[0], a[2], a[3], a[4], a[9], a[16]), (357284, 44796482, 139300, 81, 372131, 36));
    assert_eq!(stat_fields("1 2 3 4 5 6 7 8 9 10 11").unwrap()[10], 11);
    assert!(stat_fields("").is_none() && stat_fields("1 2 3").is_none() && stat_fields("1 2 x 4 5 6 7 8 9 10 11").is_none());
    // half a second later: 100 reads of 10,000 sectors that took 40 ms in all, 20 writes of 2,000 sectors in 300 ms,
    // 250 ms busy, 600 ms of queue
    let mut b = a;
    for (i, add) in [(0, 100), (2, 10_000), (3, 40), (4, 20), (6, 2_000), (7, 300), (9, 250), (10, 600)] {
        b[i] += add;
    }
    let (io, st) = disk_delta(Some(&a), Some(&b), 0.5);
    assert_eq!(io, [10.24, 2.048]);
    assert_eq!((st.r_iops, st.w_iops, st.r_ms, st.w_ms, st.busy_pct, st.queue), (200.0, 40.0, 0.4, 15.0, 50.0, 1.2));
    assert_eq!((st.read_bytes, st.write_bytes), (Some(b[2] * 512), Some(b[6] * 512)));
    // an idle interval: no rates, and no time per operation at all (never 0 ms)
    let (io, st) = disk_delta(Some(&b), Some(&b), 1.0);
    assert_eq!((io, st.r_iops, st.busy_pct, st.queue), ([0.0, 0.0], 0.0, 0.0, 0.0));
    assert!(st.r_ms.is_nan() && st.w_ms.is_nan());
    // the first reading: only where the counters stand
    let (io, st) = disk_delta(None, Some(&a), 1.0);
    assert!(io[0].is_nan() && st.r_iops.is_nan() && st.read_bytes == Some(a[2] * 512));
    // no line at all (the counters are switched off, the drive is gone): nothing, not zeros
    let (io, st) = disk_delta(Some(&a), None, 1.0);
    assert!(io[1].is_nan() && st.w_iops.is_nan() && st.read_bytes.is_none());
    // the 32-bit millisecond counters wrap: 100 ms before the wrap to 150 ms after it is 250 ms, not a reset
    let (mut c, mut d) = (a, a);
    (c[3], c[9], c[10], d[0], d[3], d[9], d[10]) = (u32::MAX as u64 - 99, u32::MAX as u64 - 99, u32::MAX as u64 - 99, a[0] + 10, 150, 150, 150);
    let st = disk_delta(Some(&c), Some(&d), 1.0).1;
    assert_eq!((st.r_ms, st.busy_pct, st.queue), (25.0, 25.0, 0.25));
    // a counter that went down otherwise is a drive attached again: the interval isn't measured, the new count stands
    let mut e = a;
    (e[0], e[2]) = (5, 400);
    let (io, st) = disk_delta(Some(&a), Some(&e), 1.0);
    assert!(io[0].is_nan() && io[1].is_nan() && st.r_iops.is_nan() && st.busy_pct.is_nan());
    assert_eq!(st.read_bytes, Some(400 * 512));
    let mut e = a;
    e[3] -= 5; // the time alone going back a little is no wrap either
    assert!(disk_delta(Some(&a), Some(&e), 1.0).1.r_ms.is_nan());

    // a made-up /sys/block: three drives of the kinds Cinder lists, and the stacked and made-up devices it doesn't
    let blocks = std::env::temp_dir().join(format!("cinder-test-{}-blockstat", std::process::id()));
    let _ = fs::remove_dir_all(&blocks);
    let add = |name: &str, files: &[(&str, &str)]| {
        fs::create_dir_all(blocks.join(name).join("queue")).unwrap();
        for (file, text) in files {
            fs::write(blocks.join(name).join(file), text).unwrap();
        }
    };
    add("nvme0n1", &[("stat", line), ("queue/iostats", "1\n")]);
    // counting switched off for this one: its line is there and stands still
    add("sda", &[("stat", line), ("queue/iostats", "0\n")]);
    // an old kernel's line and no iostats file; a drive with no line at all; a line that isn't one
    add("mmcblk0", &[("stat", "1 2 3 4 5 6 7 8 9 10 11\n")]);
    add("vda", &[]);
    add("xvda", &[("stat", "not a stat line\n")]);
    for other in ["dm-0", "md0", "loop0", "zram0", "sr0", "nbd0", "mmcblk0boot0", "mmcblk0boot1", "mmcblk0rpmb", "nvme0c0n1"] {
        add(other, &[("stat", line)]);
    }
    assert_eq!(block_names(&blocks), ["mmcblk0", "nvme0n1", "sda", "vda", "xvda"]);
    assert_eq!(read_stat(&blocks, "nvme0n1"), Some(a));
    assert_eq!((read_stat(&blocks, "sda"), read_stat(&blocks, "vda"), read_stat(&blocks, "xvda"), read_stat(&blocks, "gone")), (None, None, None, None));
    assert_eq!(read_stat(&blocks, "mmcblk0").map(|f| (f[0], f[10], f[16])), Some((1, 11, 0)));
    // a stick plugged in: the list is no longer the one the sampler started with, which is what asks for a fresh look
    let before = block_names(&blocks);
    add("sdb", &[("stat", line)]);
    assert!(block_names(&blocks).iter().ne(before.iter()) && block_names(&blocks.join("none")).is_empty());
    let _ = fs::remove_dir_all(&blocks);
}

/// A made-up /sys/block and udev database: the ten-sample look notices a drive swapped under its name, and waits for
/// udev before a new drive is keyed.
#[test]
fn the_drive_check_sees_a_swap_and_waits_for_udev() {
    let root = std::env::temp_dir().join(format!("cinder-test-{}-drivelook", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let put = |file: &str, text: &str| {
        fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        fs::write(root.join(file), text).unwrap();
    };
    for (file, text) in [
        ("sys/block/nvme0n1/dev", "259:0\n"),
        ("sys/block/nvme0n1/size", "1953525168\n"),
        ("sys/block/nvme0n1/device/model", "Example SSD 1TB\n"),
        ("run/udev/data/b259:0", "E:ID_SERIAL=Example_SSD_1TB_TEST0001\nE:ID_WWN=eui.0000000000000001\n"),
        ("sys/block/sda/dev", "8:0\n"),
        ("sys/block/sda/size", "62500000\n"),
        ("sys/block/sda/device/model", "Example Stick\n"),
        ("run/udev/data/b8:0", "E:ID_SERIAL=Example_Stick_TEST0002\n"),
    ] {
        put(file, text);
    }
    let found = |root: &Path| -> Vec<(String, String)> { block_names(&root.join("sys/block")).into_iter().map(|b| { let key = drive_id(root, &b).1; (b, key) }).collect() };
    let known = found(&root);
    assert_eq!(known.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["nvme0n1", "sda"]);
    // nothing changed: no look counts, however many came before
    assert_eq!((drives_look(&root, &known, 0), drives_look(&root, &known, 2)), ((0, false), (0, false)));
    // the stick is pulled out and another of the same model plugged in between two looks: the same name, another
    // drive. Found again at once, since udev knows it
    put("run/udev/data/b8:0", "E:ID_SERIAL=Example_Stick_TEST0003\n");
    assert_eq!(drives_look(&root, &known, 0), (1, true));
    // a card in a reader swapped for a bigger one is another drive too
    put("run/udev/data/b8:0", "E:ID_SERIAL=Example_Stick_TEST0002\n");
    put("sys/block/sda/size", "125000000\n");
    assert_eq!(drives_look(&root, &known, 0), (1, true));
    put("sys/block/sda/size", "62500000\n");
    assert_eq!(drives_look(&root, &known, 1), (0, false));
    // a drive is plugged in and udev hasn't looked at it yet: its key now is not the one every later start gives it,
    // so the look waits
    put("sys/block/sdb/dev", "8:16\n");
    put("sys/block/sdb/size", "7814037168\n");
    put("sys/block/sdb/device/model", "Example HDD 4TB\n");
    let early = drive_id(&root, "sdb").1;
    assert_eq!((drives_look(&root, &known, 0), drives_look(&root, &known, 1)), ((1, false), (2, false)));
    // udev's record is there: found again, with the key it keeps
    put("run/udev/data/b8:16", "E:ID_SERIAL=Example_HDD_4TB_TEST0004\n");
    assert_eq!(drives_look(&root, &known, 1), (2, true));
    let known = found(&root);
    assert!(known.len() == 3 && known[2].1 != early && drives_look(&root, &known, 2) == (0, false));
    // a record that never comes isn't waited for beyond the third look
    fs::remove_file(root.join("run/udev/data/b8:16")).unwrap();
    assert_eq!((drives_look(&root, &known[..2], 1), drives_look(&root, &known[..2], 2)), ((2, false), (3, true)));
    // a drive pulled out leaves nothing to wait for; nor does a PC without udev
    fs::remove_dir_all(root.join("sys/block/sdb")).unwrap();
    assert_eq!(drives_look(&root, &known, 0), (1, true));
    put("sys/block/sdb/dev", "8:16\n");
    fs::remove_dir_all(root.join("run/udev")).unwrap();
    assert_eq!(drives_look(&root, &known[..2], 0), (1, true));
    let _ = fs::remove_dir_all(&root);
}

/// What this PC's drives say over three seconds: run by hand on real hardware. Reads only.
#[test]
#[ignore = "reads the real /sys of the PC it runs on"]
fn this_pcs_drive_counters_parse() {
    let blocks = Path::new("/sys/block");
    let names = block_names(blocks);
    assert!(!names.is_empty(), "no drive under /sys/block");
    let first: Vec<_> = names.iter().map(|n| read_stat(blocks, n)).collect();
    std::thread::sleep(std::time::Duration::from_secs(3));
    for (n, was) in names.iter().zip(&first) {
        let now = read_stat(blocks, n);
        let (io, st) = disk_delta(was.as_ref(), now.as_ref(), 3.0);
        println!("{n}: {io:?} MB/s, {}/{} operations a second, {}/{} ms, busy {} %, queue {}, {:?}/{:?} bytes so far", st.r_iops, st.w_iops, st.r_ms, st.w_ms, st.busy_pct, st.queue, st.read_bytes, st.write_bytes);
        assert!(was.is_some() && now.is_some(), "{n} has no stat line (or its counters are switched off)");
        // every figure is a real one or "not reported": none is negative, the busy share stays a share
        assert!(io.iter().all(|x| *x >= 0.0) && st.r_iops >= 0.0 && st.w_iops >= 0.0 && (0.0..=100.0).contains(&st.busy_pct) && st.queue >= 0.0, "{n}");
        assert!([st.r_ms, st.w_ms].iter().all(|ms| ms.is_nan() || *ms >= 0.0) && (st.r_ms.is_nan() == (st.r_iops == 0.0)) && (st.w_ms.is_nan() == (st.w_iops == 0.0)), "{n}: a response time exactly when an operation ran");
        assert!(st.read_bytes >= was.map(|w| w[2] * 512) && st.write_bytes >= was.map(|w| w[6] * 512), "{n}");
    }
}

// ---- network page ----

/// The system's curl, for the speed test.
pub fn curl() -> std::process::Command {
    std::process::Command::new("curl")
}

/// Physical network adapters (the same set as `nics`, which the sampler counts), with their addresses and link details.
pub fn net_adapters() -> Vec<crate::net::Adapter> {
    let addrs = if_addresses();
    // default routes: "Iface Destination Gateway ..." with addresses as little-endian hex
    let route = rd(sys("/proc/net/route")).unwrap_or_default();
    let gateway = |n: &str| {
        route.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>()).find(|f| f.len() > 2 && f[0] == n && f[1] == "00000000")
            .and_then(|f| u32::from_str_radix(f[2], 16).ok()).map(|g| std::net::Ipv4Addr::from(g.swap_bytes()).to_string())
    };
    let wireless = rd(sys("/proc/net/wireless")).unwrap_or_default();
    let dns = net::dns();
    let mut out: Vec<crate::net::Adapter> = fs::read_dir(sys("/sys/class/net")).into_iter().flatten().flatten()
        .filter(|e| e.path().join("device").exists())
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let dir = e.path();
            let wifi = dir.join("wireless").exists() || dir.join("phy80211").exists();
            let ips = addrs.get(&n).cloned().unwrap_or_default();
            let up = rd(dir.join("operstate")).is_some_and(|s| s == "up");
            let driver = fs::read_link(dir.join("device/driver")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
            let (rate, ssid, band) = if wifi && up { net::wifi(&n) } else { Default::default() };
            let (signal_dbm, quality_pct) = if wifi && up { net::signal(&wireless, &n) } else { Default::default() };
            // the hardware database's name, which udev keeps for every adapter, else the driver's
            let model = rd(dir.join("ifindex")).and_then(|i| rd(sys(&format!("/run/udev/data/n{i}")))).and_then(|db| udev_model(&db))
                .unwrap_or_else(|| driver.clone());
            crate::net::Adapter {
                up,
                link_mbps: if wifi { rate } else { rd(dir.join("speed")).and_then(|s| s.parse::<i64>().ok()).filter(|s| *s > 0).map(|s| s as u32) },
                model,
                driver,
                // (all zeros: an adapter without one)
                mac: rd(dir.join("address")).filter(|a| a.len() == 17 && a.bytes().any(|b| !matches!(b, b'0' | b':'))).map(|a| a.to_uppercase()),
                dns: if up { dns.clone() } else { Vec::new() },
                ssid,
                band,
                quality_pct,
                signal_dbm,
                ipv4: ips.iter().filter(|a| a.is_ipv4()).map(|a| a.to_string()).collect(),
                ipv6: ips.iter().filter(|a| a.is_ipv6()).map(|a| a.to_string()).collect(),
                gateway: gateway(&n),
                rx: rd(dir.join("statistics/rx_bytes")).and_then(|s| s.parse().ok()).unwrap_or(0),
                tx: rd(dir.join("statistics/tx_bytes")).and_then(|s| s.parse().ok()).unwrap_or(0),
                name: n,
                wifi,
                wifi_denied: false,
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

// ---- appearance ----

static SCHEME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0); // 0 unknown, 1 dark, 2 light
static NEXT_ASK: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
#[cfg(test)]
thread_local!(pub static ASKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) }); // calls by this test

/// The desktop's light/dark preference from the desktop portal, None until known. Asked on a thread: every 10 s
/// while the portal answers, once a minute while it doesn't. The first ask waits up to 300 ms, so the window
/// normally opens in the right colors without a slow portal holding it up.
pub fn desktop_light() -> Option<bool> {
    use std::sync::atomic::Ordering::Relaxed;
    #[cfg(test)]
    ASKED.set(ASKED.get() + 1);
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
            // a failed ask keeps the last answer, so a portal hiccup doesn't flip the colors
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
    socket_in(std::env::var_os("XDG_RUNTIME_DIR"))
}

/// In a folder only this user can write to: whoever answers there counts as a running Cinder.
fn socket_in(runtime: Option<std::ffi::OsString>) -> PathBuf {
    runtime.filter(|d| !d.is_empty()).map_or_else(crate::settings::cache_dir, PathBuf::from).join(format!("{}.sock", crate::settings::APP_ID))
}

/// Makes this launch the running Cinder, long before its window can answer others. False: another copy already is.
pub fn claim() -> bool {
    static HELD: std::sync::OnceLock<crate::update::Lock> = std::sync::OnceLock::new(); // until Cinder ends, however it ends
    match claim_at(&socket_path().with_extension("lock")) {
        Ok(Some(f)) => HELD.set(f).is_ok(),
        Ok(None) => true,
        Err(()) => false,
    }
}

/// The lock on `path`, Ok(None) where there can't be one (nothing to wait for), Err while another copy has it.
fn claim_at(path: &Path) -> Result<Option<crate::update::Lock>, ()> {
    match crate::update::lock(path) {
        None if fs::OpenOptions::new().write(true).open(path).is_ok() => Err(()),
        f => Ok(f),
    }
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
    let _ = path.parent().map(fs::create_dir_all);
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
    use std::path::{Path, PathBuf};

    /// A made-up system for the test on this thread: every read through `sys` goes there until it's dropped.
    pub(super) struct Fake(&'static Path);

    impl Fake {
        pub fn new(name: &str) -> Fake {
            let root = std::env::temp_dir().join(format!("cinder-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let fake = Fake(Box::leak(root.canonicalize().unwrap().into_boxed_path()));
            super::TEST_ROOT.set(Some(fake.0));
            fake
        }

        pub fn at(&self, file: &str) -> PathBuf {
            let path = self.0.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            path
        }

        pub fn put(&self, file: &str, text: &str) {
            std::fs::write(self.at(file), text).unwrap();
        }

        fn link(&self, file: &str, to: impl AsRef<Path>) {
            std::os::unix::fs::symlink(to, self.at(file)).unwrap();
        }

        fn gone(&self, dir: &str) {
            std::fs::remove_dir_all(self.0.join(dir)).unwrap();
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            super::TEST_ROOT.set(None);
            let _ = std::fs::remove_dir_all(self.0);
        }
    }

    #[test]
    fn one_cinder_at_a_time() {
        let f = Fake::new("claim");
        let lock = f.at("run/cinder.lock");
        let first = super::claim_at(&lock).unwrap();
        assert!(first.is_some());
        assert!(super::claim_at(&lock).is_err(), "a second launch while the first is still starting");
        drop(first); // it ended or crashed
        assert!(matches!(super::claim_at(&lock), Ok(Some(_))));
        // no folder to keep a lock in: nothing to wait for
        f.put("file", "");
        assert!(super::claim_at(&f.0.join("file/cinder.lock")).unwrap().is_none());
    }

    #[test]
    fn the_running_cinder_is_only_looked_for_where_no_other_user_can_answer() {
        let own = crate::settings::cache_dir();
        assert_eq!(super::socket_in(Some("/run/user/1000".into())), Path::new("/run/user/1000").join(format!("{}.sock", crate::settings::APP_ID)));
        for unset in [None, Some("".into())] {
            assert_eq!(super::socket_in(unset).parent(), Some(own.as_path()), "never the shared temp folder");
        }
    }

    #[test]
    fn a_notification_that_cant_be_shown_is_noticed() {
        use std::os::unix::process::ExitStatusExt;
        assert!(super::notify_failed(&Err(std::io::ErrorKind::NotFound.into())));
        assert!(super::notify_failed(&Ok(std::process::ExitStatus::from_raw(1 << 8))));
        assert!(!super::notify_failed(&Ok(std::process::ExitStatus::from_raw(0))));
    }

    #[test]
    fn only_the_process_that_was_listed_is_ended() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let start = crate::procs::started(child.id()).unwrap();
        // the same number, but listed for a process from another time
        let refused = super::end_process(child.id(), start + 1);
        let runs_on = child.try_wait().unwrap().is_none();
        let ended = super::end_process(child.id(), start);
        if ended.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().unwrap();
        assert_eq!((refused.unwrap_err().to_string().as_str(), runs_on), ("it has already closed", true));
        assert_eq!((ended.is_ok(), std::os::unix::process::ExitStatusExt::signal(&status)), (true, Some(libc::SIGTERM)));
        assert!(super::end_process(child.id(), start).is_err(), "nothing has its number now");
    }

    /// In a process of its own: other tests read the time while this one changes the zone.
    #[test]
    fn the_time_follows_a_new_time_zone() {
        if std::env::var_os("CINDER_ZONE_CHILD").is_none() {
            let test = ["--exact", "sys::linux::tests::the_time_follows_a_new_time_zone"];
            let out = std::process::Command::new(std::env::current_exe().unwrap()).args(test).env("CINDER_ZONE_CHILD", "1").env("TZ", "UTC0").output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
            return;
        }
        let minutes = || {
            let t = super::local_time();
            t[3] * 60 + t[4]
        };
        let utc = minutes();
        // SAFETY: this process runs only this test
        unsafe { std::env::set_var("TZ", "XXX-5") }; // five hours ahead
        let moved = (minutes() + 24 * 60 - utc) % (24 * 60);
        assert!((300..=301).contains(&moved), "moved by {moved} minutes");
    }

    #[test]
    fn fan_headers_that_only_measure_a_speed_are_told_apart() {
        // (what the driver gives for an nct6776: five speeds, three controls)
        let f = Fake::new("fan-headers");
        f.put("sys/class/hwmon/hwmon2/name", "nct6776\n");
        for n in 1..=5 {
            f.put(&format!("sys/class/hwmon/hwmon2/fan{n}_input"), "900\n");
        }
        for n in 1..=3 {
            f.put(&format!("sys/class/hwmon/hwmon2/pwm{n}"), "128\n");
        }
        let info = super::Sampler::new(None, true).1;
        assert_eq!((info.fan_headers, info.fan_ctl), (vec![1, 2, 3, 4, 5], vec![1, 2, 3]));
    }

    #[test]
    fn readings_this_pc_is_without_say_why() {
        use super::{Gap, Reading::*};
        let f = Fake::new("gaps");
        let missing = |info: &super::Info| info.gaps.iter().map(|g| g.0).collect::<Vec<_>>();
        // nothing at all (a container): each reading Cinder looked for and found no source of, never a fan chip's alone
        let info = super::Sampler::new(None, true).1;
        assert_eq!(missing(&info), [CpuTemp, CoreTemp, CpuPower, BoardTemps, CaseFans, FanControl]);
        assert!(info.gaps.iter().all(|g| matches!(&g.1, Gap::Unsupported(why) if why.ends_with('.'))), "{:?}", info.gaps);
        assert!(matches!(info.gap(CpuTemp), Gap::Unsupported(why) if why.contains("coretemp, k10temp or zenpower")));
        // a virtual machine says so
        f.put("proc/cpuinfo", "flags\t\t: fpu vme hypervisor lahf_lm\n");
        assert!(matches!(super::Sampler::new(None, true).1.gap(CoreTemp), Gap::Unsupported(why) if why.starts_with("Virtual machines")));
        std::fs::remove_file(f.0.join("proc/cpuinfo")).unwrap();
        // a Ryzen (one temperature, none for each core), an energy counter, and a fan chip that only measures
        f.put("sys/class/hwmon/hwmon0/name", "k10temp\n");
        f.put("sys/class/hwmon/hwmon0/temp1_label", "Tctl\n");
        f.put("sys/class/hwmon/hwmon0/temp1_input", "45000\n");
        f.put("sys/class/powercap/intel-rapl:0/name", "package-0\n");
        f.put("sys/class/powercap/intel-rapl:0/energy_uj", "1000\n");
        f.put("sys/class/hwmon/hwmon2/name", "nct6798\n");
        f.put("sys/class/hwmon/hwmon2/fan1_input", "900\n");
        let info = super::Sampler::new(None, true).1;
        assert_eq!(missing(&info), [CoreTemp, FanControl]);
        assert_eq!((info.gap(CpuTemp), info.gap(CpuPower), info.gap(CaseFans)), (&Gap::None, &Gap::None, &Gap::None));
        // with a control for the header nothing of the fans is missing
        f.put("sys/class/hwmon/hwmon2/pwm1", "128\n");
        assert_eq!(missing(&super::Sampler::new(None, true).1), [CoreTemp]);
    }

    #[test]
    fn a_boards_chip_is_read_under_its_own_name_with_the_supplies_its_record_knows() {
        let f = Fake::new("board");
        let put = |n: u8, files: &[(&str, &str)]| files.iter().for_each(|(file, text)| f.put(&format!("sys/class/hwmon/hwmon{n}/{file}"), text));
        f.put("sys/class/dmi/id/board_vendor", "ASUSTeK COMPUTER INC.\n");
        f.put("sys/class/dmi/id/board_name", "TUF GAMING Z690-PLUS WIFI D4\n");
        f.put("proc/sys/kernel/osrelease", "6.12.1\n");
        // made-up values. The second chip is ASUS's embedded controller, whose driver names what it measures
        put(1, &[("name", "asusec\n"), ("temp1_label", "VRM\n"), ("temp1_input", "51000\n"), ("fan1_label", "CPU_Opt\n"), ("fan1_input", "800\n")]);
        put(2, &[
            ("name", "nct6798\n"), ("in4_input", "1000\n"), ("in5_input", "500\n"), ("in7_input", "3300\n"), ("in11_input", "0\n"), ("fan1_input", "900\n"), ("pwm1", "128\n"),
            ("temp1_label", "SYSTIN\n"), ("temp1_input", "30000\n"), ("temp2_label", "AUXTIN4\n"), ("temp2_input", "127000\n"), ("temp3_label", "SYSTIN\n"), ("temp3_input", "30000\n"),
        ]);
        let (mut s, info) = super::Sampler::new(None, true);
        assert_eq!((info.fan_headers.as_slice(), info.fan_ctl.as_slice()), (&[1][..], &[1][..]), "the chip whose fans can be set, not the first found");
        assert_eq!(info.board_found.chips.iter().map(|c| c.hwmon).collect::<Vec<_>>(), ["asusec", "nct6798"]);
        let mut list = s.sensors();
        s.refresh_sensors(&mut list);
        let rows: Vec<_> = list.iter().map(|x| { let t = x.board.as_ref().unwrap(); (x.chip.as_str(), x.label.as_str(), t.name.as_str(), t.known, format!("{}", x.value)) }).collect();
        const NCT: &str = "Motherboard (Nuvoton NCT6798D)";
        const EC: &str = "Motherboard (ASUS embedded controller)";
        assert_eq!(rows, [
            (EC, "CPU_Opt", "CPU_Opt", true, "800".into()), (EC, "VRM", "VRM", true, "51".into()),
            (NCT, "Fan 1", "Fan 1", true, "900".into()), (NCT, "Voltage 4", "+12V", true, "12".into()), (NCT, "Voltage 5", "Voltage 5", false, "0.5".into()),
            (NCT, "Voltage 7", "+3.3V standby · 3VSB", true, "3.3".into()), (NCT, "Voltage 11", "Voltage 11", false, "NaN".into()),
            // the same source twice is one row; an input with nothing connected has no reading
            (NCT, "System · SYSTIN", "System · SYSTIN", true, "30".into()), (NCT, "AUXTIN4", "AUXTIN4", false, "NaN".into()),
        ]);
        assert_eq!([0, 2].map(|i| list[i].board.as_ref().unwrap().fan.clone().unwrap()), ["asusec/1", "1"]);
    }

    #[test]
    fn a_chip_cinder_only_reads_shows_its_fans_and_says_why_they_cant_be_set() {
        use super::{Gap, Reading::*};
        for (name, chip) in [("it8689", "ITE IT8689E"), ("nct6687", "Nuvoton NCT6687D")] {
            let f = Fake::new("read-only-chip");
            f.put("sys/class/hwmon/hwmon2/name", name);
            f.put("sys/class/hwmon/hwmon2/fan2_input", "700");
            f.put("sys/class/hwmon/hwmon2/pwm2", "128"); // the driver could; Cinder's service doesn't
            let info = super::Sampler::new(None, true).1;
            assert_eq!((info.fan_headers.as_slice(), info.fan_ctl.len(), info.gap(BoardTemps), info.gap(CaseFans)), (&[2][..], 0, &Gap::None, &Gap::None));
            assert!(matches!(info.gap(FanControl), Gap::Unsupported(why) if why.contains(chip) && why.contains("NCT67xx chips only")), "{:?}", info.gaps);
        }
    }

    #[test]
    fn asus_embedded_controller_alone_is_not_taken_for_the_case_fan_chip() {
        use super::{Gap, Reading::*};
        let f = Fake::new("asusec-first"); // before Setup: only the controller's driver is loaded
        for (file, text) in [("name", "asusec"), ("fan1_label", "CPU_Opt"), ("fan1_input", "800")] {
            f.put(&format!("sys/class/hwmon/hwmon1/{file}"), text);
        }
        let look = || {
            let (s, info) = super::Sampler::new(None, true);
            let keys: Vec<String> = s.sensors().iter().filter_map(|x| x.board.as_ref()?.fan.clone()).collect();
            (info, keys)
        };
        let (info, keys) = look();
        assert!(info.fan_headers.is_empty() && info.fan_ctl.is_empty());
        for r in [CaseFans, FanControl] {
            assert!(matches!(info.gap(r), Gap::Unsupported(why) if why.contains("Cinder's setup loads the driver")), "{:?}", info.gaps);
        }
        assert_eq!(keys, ["asusec/1"]);
        // after Setup the case-fan chip has the plain keys, and a name given to CPU_Opt stays its own
        for (file, text) in [("name", "nct6798"), ("fan1_input", "900"), ("pwm1", "128")] {
            f.put(&format!("sys/class/hwmon/hwmon2/{file}"), text);
        }
        let (info, keys) = look();
        assert_eq!((info.fan_headers.as_slice(), info.fan_ctl.as_slice(), keys), (&[1][..], &[1][..], vec!["asusec/1".to_string(), "1".into()]));
    }

    #[test]
    fn two_virtual_temperatures_of_a_nuvoton_chip_are_two_rows() {
        let f = Fake::new("virtual-temps");
        f.put("sys/class/hwmon/hwmon2/name", "nct6798");
        for (n, label) in [(1, "SYSTIN"), (2, "Virtual_TEMP"), (3, "Virtual_TEMP"), (4, "SYSTIN")] {
            f.put(&format!("sys/class/hwmon/hwmon2/temp{n}_label"), label);
            f.put(&format!("sys/class/hwmon/hwmon2/temp{n}_input"), &format!("{n}0000"));
        }
        let (mut s, _) = super::Sampler::new(None, true);
        let mut list = s.sensors();
        s.refresh_sensors(&mut list);
        assert_eq!(list.iter().map(|x| x.value).collect::<Vec<_>>(), [10.0, 20.0, 30.0], "SYSTIN twice is one sensor");
    }

    #[test]
    fn every_chip_of_the_record_is_read_from_a_simulated_tree() {
        // what the System page's "Simulated readings only" stands on: each chip's name, with made-up values
        for c in crate::hw::boards::CHIPS {
            let f = Fake::new("each-chip");
            for (file, text) in [("name", c.hwmon), ("temp1_input", "40000"), ("fan1_input", "900"), ("in3_input", "1000")] {
                f.put(&format!("sys/class/hwmon/hwmon0/{file}"), text);
            }
            let (mut s, info) = super::Sampler::new(None, true);
            let mut list = s.sensors();
            s.refresh_sensors(&mut list);
            assert_eq!(info.board_found.chips, [c]);
            assert!(list.iter().all(|x| x.chip == crate::sampler::board_heading(c.name) && x.board.is_some()), "{}", c.name);
            assert_eq!(list.iter().map(|x| (x.unit, x.value)).collect::<Vec<_>>(), [("RPM", 900.0), ("V", 1.0), ("°C", 40.0)], "{}", c.name);
        }
    }

    /// A graphics card of the made-up system: its device folder under `key`, which /sys/class/drm lists.
    fn add_card(f: &Fake, key: &str, driver: &str, files: &[(&str, &str)]) -> String {
        let dev = format!("sys/devices/pci0000:00/{key}");
        f.link("sys/class/drm/card1/device", f.0.join(&dev));
        f.link(&format!("{dev}/driver"), format!("/sys/bus/pci/drivers/{driver}"));
        for (file, text) in files {
            f.put(&format!("{dev}/{file}"), text);
        }
        dev
    }

    /// A new sampler's first two samples, long enough apart for rates, with whatever `between` changes.
    fn two_samples(between: impl Fn()) -> (super::Sampler, super::Info, super::Sample) {
        let (mut s, info) = super::Sampler::new(None, true);
        s.sample(true, None);
        between();
        let now = again(&mut s, None);
        (s, info, now)
    }

    fn again(s: &mut super::Sampler, helper_cpu_w: Option<f32>) -> super::Sample {
        std::thread::sleep(std::time::Duration::from_millis(60));
        s.sample(true, helper_cpu_w)
    }

    /// A drive plugged in or pulled out has the hardware found again, in the middle of whatever is going on.
    #[test]
    fn a_throttling_event_and_the_fan_speeds_cross_the_hardware_found_again() {
        use super::m::{CPU_USE, FAN1, NET_RX};
        let f = Fake::new("carry");
        let stat = |busy: u64| f.put("proc/stat", &format!("cpu {busy} 0 0 800 0 0 0 0 0 0\ncpu0 {busy} 0 0 800 0 0 0 0 0 0\n"));
        stat(100);
        f.put("sys/devices/system/cpu/present", "0");
        for (file, text) in [("name", "coretemp"), ("temp1_label", "Package id 0"), ("temp1_input", "100000"), ("temp1_crit", "100000")] {
            f.put(&format!("sys/class/hwmon/hwmon0/{file}"), text);
        }
        f.put("sys/class/hwmon/hwmon2/name", "nct6798");
        f.put("sys/class/hwmon/hwmon2/fan1_input", "900");
        f.put("sys/class/net/eth0/device/x", "");
        for way in ["rx", "tx"] {
            f.put(&format!("sys/class/net/eth0/statistics/{way}_bytes"), "1000");
        }
        let count = "sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count";
        f.put(count, "7");
        let (old, _, now) = two_samples(|| f.put(count, "8"));
        assert!(now.cpu_hot && now.v[FAN1] == 900.0, "the event has started");
        let mut new = super::Sampler::new(None, true).0;
        new.carry(&old);
        for busy in [200, 300] {
            // it goes on, so its counter stands still; the window is hidden, so the fans aren't read
            stat(busy);
            std::thread::sleep(std::time::Duration::from_millis(60));
            let now = new.sample(false, None);
            assert!(now.cpu_hot && now.cpu_thr.now == super::why::THERMAL);
            assert_eq!([FAN1, CPU_USE, NET_RX].map(|i| now.v[i]), [900.0, 100.0, 0.0]);
        }
    }

    #[test]
    fn a_pc_that_reports_nothing_reads_as_nothing() {
        let _f = Fake::new("empty");
        let (_, info, s) = two_samples(|| ());
        assert!(s.v.iter().all(|x| x.is_nan()), "{:?}", s.v);
        assert!(s.ram_total_gb.is_nan() && s.swap_total_gb.is_nan() && s.gpu_cap_w.is_nan() && s.power_parts.is_empty() && s.cores.is_empty() && !s.cpu_locked && !s.gpu_asleep);
        assert_eq!((info.gpu_name.as_str(), info.gpus.len(), info.disks.len()), ("No graphics card found", 0, 0));
    }

    #[test]
    fn processor_power_follows_its_energy_counter() {
        use super::m::{CPU_W, TOTAL_W};
        let f = Fake::new("energy");
        let zone = "sys/class/powercap/intel-rapl:0";
        let energy = |uj: u64| f.put(&format!("{zone}/energy_uj"), &uj.to_string());
        f.put(&format!("{zone}/name"), "package-0\n");
        f.put(&format!("{zone}/max_energy_range_uj"), "262143328850\n");
        // a joule before the counter's end to a joule after its start: two joules, not minus 262 kJ
        energy(262_142_328_850);
        let (mut s, _, now) = two_samples(|| energy(1_000_000));
        assert!(now.v[CPU_W] > 0.0 && now.v[CPU_W] < 34.0 && now.v[TOTAL_W] == now.v[CPU_W], "{}", now.v[CPU_W]);
        assert_eq!(s.rapl_range, 262_143_328_850.0, "to the microjoule");
        // it started over (after a resume): no reading for that second, then right again
        energy(200_000_000_000);
        again(&mut s, None);
        energy(1000);
        assert!(again(&mut s, None).v[CPU_W].is_nan());
        energy(1_001_000);
        assert!(again(&mut s, None).v[CPU_W] > 0.0);
        // the PC slept for ten minutes since the last reading and used 30 J: that isn't 500 W in this pass, so again
        // no reading, then right again
        s.prev_energy = s.prev_energy.map(|(uj, at)| (uj, at - 600.0));
        energy(31_001_000);
        assert!(again(&mut s, None).v[CPU_W].is_nan());
        energy(32_001_000);
        let awake = again(&mut s, None).v[CPU_W];
        assert!(awake > 0.0 && awake < 17.0, "{awake}");
        // only root may read it: said to be locked, never 0 W, and the background service's figure stands in
        std::fs::remove_file(f.0.join(format!("{zone}/energy_uj"))).unwrap();
        let locked = again(&mut s, None);
        assert!(locked.cpu_locked && locked.v[CPU_W].is_nan() && locked.v[TOTAL_W].is_nan());
        let helped = again(&mut s, Some(42.0));
        assert_eq!((helped.cpu_locked, helped.v[CPU_W]), (false, 42.0));
    }

    #[test]
    fn throttle_events_are_only_counted_where_the_processor_counts_them() {
        let f = Fake::new("events");
        // AMD's processors and virtual machines have no such counters: that's no count, not a count of none
        assert_eq!(two_samples(|| ()).2.cpu_throttle, None);
        let count = "sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_count";
        f.put(count, "0");
        assert_eq!(two_samples(|| ()).2.cpu_throttle, Some(0));
        f.put(count, "7");
        assert_eq!(two_samples(|| ()).2.cpu_throttle, Some(7));
    }

    #[test]
    fn processor_power_is_the_first_sockets_whatever_the_order() {
        let f = Fake::new("zones");
        for zone in 0..2 {
            f.put(&format!("sys/class/powercap/intel-rapl:{zone}/energy_uj"), "1");
        }
        // the folder lists the second socket's before the first's
        let listed: Vec<PathBuf> = std::fs::read_dir(f.0.join("sys/class/powercap")).unwrap().map(|e| e.unwrap().path()).collect();
        std::fs::write(listed[0].join("name"), "package-1\n").unwrap();
        std::fs::write(listed[1].join("name"), "package-0\n").unwrap();
        assert_eq!(super::Sampler::new(None, true).0.rapl.as_ref(), Some(&listed[1]));
        // a laptop lists the first socket's counter twice under the same name: always the one the power limits are set on
        f.put("sys/class/powercap/intel-rapl-mmio:0/energy_uj", "1");
        f.put("sys/class/powercap/intel-rapl-mmio:0/name", "package-0\n");
        assert_eq!(super::Sampler::new(None, true).0.rapl.as_ref(), Some(&listed[1]));
    }

    #[test]
    fn a_stress_tests_heat_limit_watches_the_hottest_reading_the_processor_gives() {
        use super::m::{CPU_HOT, CPU_TEMP};
        use crate::stress::{Kind, Safety, blind, reading, watched};
        // the hottest of what a processor test stops on, however many readings that comes to be
        let stops_on = |s: &super::Sample| watched(Kind::Cpu, &Safety::default()).iter().map(|g| reading(s, g.1)).fold(f32::NAN, f32::max);
        let f = Fake::new("hottest");
        f.put("sys/devices/system/cpu/present", "0-1\n");
        f.put("proc/stat", "cpu 1 0 0 1\ncpu0 1 0 0 1\ncpu1 1 0 0 1\n");
        for c in 0..2 {
            f.put(&format!("sys/devices/system/cpu/cpu{c}/topology/core_id"), &c.to_string());
        }
        // Intel: the package's sensor reads at or above every core's, and the test must not wait for a core to catch up
        for (file, text) in [("name", "coretemp"), ("temp1_label", "Package id 0"), ("temp1_input", "71000"), ("temp2_label", "Core 0"), ("temp2_input", "58000"), ("temp3_label", "Core 1"), ("temp3_input", "64000")] {
            f.put(&format!("sys/class/hwmon/hwmon0/{file}"), text);
        }
        let (_, info, now) = two_samples(|| ());
        // (and the hottest core is a core's own reading, not the package's under its name)
        assert_eq!([now.v[CPU_TEMP], now.v[CPU_HOT], stops_on(&now)], [71.0, 64.0, 71.0]);
        assert!(!info.cpu_dies);
        // a core above the package's reading counts, and one whose sensor doesn't answer leaves it to the rest
        f.put("sys/class/hwmon/hwmon0/temp2_input", "76000");
        f.put("sys/class/hwmon/hwmon0/temp3_input", "");
        assert_eq!(stops_on(&two_samples(|| ()).2), 76.0);
        // AMD has no sensor per core: the core complex dies' readings count beside the package's, and are called dies
        f.gone("sys/class/hwmon/hwmon0");
        for (file, text) in [("name", "k10temp"), ("temp1_label", "Tctl"), ("temp1_input", "60000"), ("temp3_label", "Tccd1"), ("temp3_input", "66000")] {
            f.put(&format!("sys/class/hwmon/hwmon0/{file}"), text);
        }
        let (_, info, now) = two_samples(|| ());
        assert_eq!([now.v[CPU_TEMP], now.v[CPU_HOT], stops_on(&now)], [60.0, 66.0, 66.0]);
        assert!(now.cores.iter().all(|c| c.temp.is_nan()) && !blind(Kind::Cpu, &now) && info.cpu_dies);
        // where the package's is the hotter the test stops on that one, and no die is said to be that hot
        f.put("sys/class/hwmon/hwmon0/temp1_input", "70000");
        let now = two_samples(|| ()).2;
        assert_eq!([now.v[CPU_HOT], stops_on(&now)], [66.0, 70.0]);
        // a package reading alone: no hottest core or die, and the test still has its heat limit
        std::fs::remove_file(f.0.join("sys/class/hwmon/hwmon0/temp3_label")).unwrap();
        let (_, info, now) = two_samples(|| ());
        assert!(now.v[CPU_HOT].is_nan() && stops_on(&now) == 70.0 && !blind(Kind::Cpu, &now) && !info.cpu_dies);
    }

    #[test]
    fn a_graphics_card_that_vanishes_reads_as_nothing() {
        use super::m::*;
        let f = Fake::new("vanish");
        f.put("proc/meminfo", "MemTotal: 16777216 kB\nMemAvailable: 4194304 kB\n");
        let dev = add_card(&f, "0000:03:00.0", "amdgpu", &[("gpu_busy_percent", "97"), ("mem_info_vram_used", "2147483648"), ("mem_info_vram_total", "17179869184"), ("hwmon/hwmon3/name", "amdgpu"), ("hwmon/hwmon3/temp1_label", "edge"), ("hwmon/hwmon3/temp1_input", "61000"), ("hwmon/hwmon3/power1_average", "210000000"), ("hwmon/hwmon3/fan1_input", "1400")]);
        let (mut s, info, now) = two_samples(|| ());
        assert_eq!((now.v[GPU_USE], now.v[GPU_EDGE], now.v[GPU_W], now.v[GPU_FAN], now.v[VRAM], now.v[TOTAL_W], info.vram_total_gb), (97.0, 61.0, 210.0, 1400.0, 2.0, 210.0, 16.0));
        assert_eq!((now.v[RAM], now.ram_total_gb), (12.0, 16.0));
        f.gone(&dev);
        let now = again(&mut s, None);
        assert_eq!(now.v.iter().enumerate().filter(|(_, x)| x.is_finite()).map(|(i, _)| i).collect::<Vec<_>>(), [RAM], "{:?}", now.v);
        assert!(now.gpu_cap_w.is_nan() && now.gpu_thr.can == 0 && !now.gpu_asleep);
    }

    #[test]
    fn whose_graphics_cards_are_here_is_read_from_the_hardware() {
        let f = Fake::new("makers");
        let makers = || super::Sampler::new(None, true).1.gpu_makers;
        assert_eq!(makers(), [false, false]);
        // a Ryzen's integrated graphics aren't a Radeon card
        let dev = add_card(&f, "0000:c4:00.0", "amdgpu", &[("vendor", "0x1002\n"), ("gpu_metrics", "\0\0\u{2}\u{1}")]);
        assert_eq!(makers(), [false, false]);
        f.link("sys/class/drm/card2/device", f.0.join("sys/devices/pci0000:00/0000:02:00.0"));
        f.put("sys/devices/pci0000:00/0000:02:00.0/vendor", "0x10de\n");
        assert_eq!(makers(), [false, true]);
        f.put(&format!("{dev}/gpu_metrics"), "\0\0\u{1}\u{3}");
        assert_eq!(makers(), [true, true]);
    }

    #[test]
    fn the_self_test_checks_the_card_thats_shown() {
        let f = Fake::new("self-test");
        let edge = |c: &'static str| [("hwmon/hwmon3/name", "amdgpu"), ("hwmon/hwmon3/temp1_label", "edge"), ("hwmon/hwmon3/temp1_input", c)];
        add_card(&f, "0000:03:00.0", "amdgpu", &edge("61000"));
        f.link("sys/class/drm/card2/device", f.0.join("sys/devices/pci0000:00/0000:07:00.0"));
        f.link("sys/devices/pci0000:00/0000:07:00.0/driver", "/sys/bus/pci/drivers/amdgpu");
        edge("43000").iter().for_each(|(file, text)| f.put(&format!("sys/devices/pci0000:00/0000:07:00.0/{file}"), text));
        // the first card unless another was picked; one that's gone since counts as none picked
        for (gpu, read) in [(None, "61.0"), (Some("0000:07:00.0"), "43.0"), (Some("0000:09:00.0"), "61.0")] {
            let (_, text) = crate::diag::self_test(gpu, true);
            let line = format!("PASS {} = {read}\n", super::m::NAMES[super::m::GPU_EDGE]);
            assert!(text.contains(&line), "{gpu:?}: {text}");
        }
    }

    #[test]
    fn total_power_counts_each_part_once() {
        use super::m::{CPU_W, GPU_W, TOTAL_W};
        let f = Fake::new("total");
        // integrated graphics report the power of the chip they share with the processor
        add_card(&f, "0000:c4:00.0", "amdgpu", &[("gpu_metrics", "\0\0\u{2}\u{1}"), ("hwmon/hwmon3/power1_average", "15000000")]);
        let (mut s, info, now) = two_samples(|| ());
        assert!(info.gpus[0].1.ends_with(" (integrated)"), "{:?}", info.gpus);
        assert_eq!((now.v[GPU_W], now.v[TOTAL_W], now.power_parts), (15.0, 15.0, vec![("Processor".to_string(), 15.0)]));
        // with the processor's own figure there, theirs is part of it
        s.rapl = Some(f.0.join("sys/class/powercap/none"));
        let now = again(&mut s, Some(20.0));
        assert_eq!((now.v[CPU_W], now.v[TOTAL_W]), (20.0, 20.0));
    }

    #[test]
    fn both_batteries_of_a_laptop_count() {
        let f = Fake::new("batteries");
        let bat = |n: u8, status: &str, uw: &str| {
            for (file, text) in [("type", "Battery"), ("status", status), ("power_now", uw)] {
                f.put(&format!("sys/class/power_supply/BAT{n}/{file}"), text);
            }
        };
        bat(0, "Not charging", "0");
        bat(1, "Discharging", "12000000");
        // a wireless mouse's isn't the laptop's
        for (file, text) in [("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("power_now", "3000000")] {
            f.put(&format!("sys/class/power_supply/hidpp_battery_0/{file}"), text);
        }
        let (mut s, _, now) = two_samples(|| ());
        assert_eq!((now.v[super::m::TOTAL_W], now.power_parts), (12.0, vec![("Rest of system".to_string(), 12.0)]));
        bat(0, "Discharging", "5000000");
        assert_eq!(again(&mut s, None).v[super::m::TOTAL_W], 17.0);
        // on the charger the batteries say nothing about what the PC draws
        bat(0, "Charging", "30000000");
        bat(1, "Full", "0");
        assert!(again(&mut s, None).v[super::m::TOTAL_W].is_nan());
    }

    /// Simulated trees only: no Linux laptop was at hand.
    #[test]
    fn a_battery_is_read_from_each_kind_of_driver() {
        use crate::battery::{Status, calculated, reported};
        let f = Fake::new("battery-kinds");
        let put = |name: &str, files: &[(&str, &str)]| files.iter().for_each(|(file, text)| f.put(&format!("sys/class/power_supply/{name}/{file}"), text));
        assert!(super::battery::batteries().is_empty() && super::battery::on_battery().is_none(), "a desktop");
        // counts energy, and says nearly everything
        put("BAT0", &[("type", "Battery"), ("present", "1"), ("status", "Discharging"), ("capacity", "62"), ("energy_full_design", "90000000"), ("energy_full", "74700000"), ("energy_now", "46300000"), ("voltage_now", "15420000"), ("power_now", "18600000"), ("cycle_count", "212"), ("temp", "314"), ("time_to_empty_now", "8000"), ("manufacturer", "Example Maker"), ("model_name", "EX-90"), ("serial_number", "TEST0001")]);
        // counts current, signs it, and says neither its charge in % nor how long it lasts
        put("BAT1", &[("type", "Battery"), ("status", "Discharging"), ("charge_full_design", "4000000"), ("charge_full", "3000000"), ("charge_now", "1500000"), ("voltage_now", "12000000"), ("current_now", "-1000000"), ("cycle_count", "0"), ("temp", "0")]);
        // an empty bay, a UPS and a mouse
        put("BAT2", &[("type", "Battery"), ("present", "0")]);
        put("ups", &[("type", "UPS"), ("status", "Discharging"), ("capacity", "50"), ("online", "1")]);
        put("hidpp_battery_0", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging"), ("capacity", "50")]);
        let all = super::battery::batteries();
        assert_eq!(all.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["BAT0", "BAT1"]);
        let r = &all[0];
        assert_eq!((r.unit, r.design, r.full, r.now, r.pct, r.volts), ("Wh", Some(90.0), Some(74.7), Some(46.3), Some(reported(62.0)), Some(15.42)));
        assert_eq!((r.watts, r.status, r.left_s, r.cycles, r.maker.as_str(), r.model.as_str()), (Some(reported(18.6)), Status::Discharging, Some(reported(8000.0)), Some(212), "Example Maker", "EX-90"));
        assert!((r.temp_c.unwrap() - 31.4).abs() < 0.01 && (r.wear().unwrap() - 17.0).abs() < 0.01 && !format!("{all:?}").contains("TEST0001"));
        let r = &all[1];
        assert_eq!((r.unit, r.design, r.wear(), r.pct, r.watts, r.left_s, r.cycles, r.temp_c), ("Ah", Some(4.0), Some(25.0), Some(calculated(50.0)), Some(calculated(12.0)), Some(calculated(5400.0)), None, None));
        assert!(r.key.len() == 16 && r.key != all[0].key);
        // swapped for another of the same make: another key. Two that can't be told apart are told apart by their order
        put("BAT0", &[("serial_number", "TEST0002")]);
        assert_ne!(super::battery::batteries()[0].key, all[0].key);
        for name in ["BAT0", "BAT1"] {
            f.gone(&format!("sys/class/power_supply/{name}"));
            put(name, &[("type", "Battery"), ("status", "Full"), ("capacity", "100")]);
        }
        let twins = super::battery::batteries();
        assert_eq!(twins[1].key, format!("{}#2", twins[0].key));
        // junk, impossible figures and a charge past 100: not reported, never shown
        f.gone("sys/class/power_supply/BAT1");
        put("BAT0", &[("status", "?"), ("capacity", "4000000000"), ("energy_full_design", "0"), ("energy_full", "-5"), ("energy_now", "nonsense"), ("voltage_now", "99999999999999"), ("power_now", "inf"), ("cycle_count", "-1"), ("temp", "99999"), ("model_name", "Example\u{7}")]);
        let r = &super::battery::batteries()[0];
        assert_eq!((r.design, r.full, r.now, r.pct, r.volts, r.watts, r.left_s, r.cycles, r.temp_c, r.wear()), (None, None, None, None, None, None, None, None, None, None));
        // listed and nothing readable: said, and it gets no history
        assert!(r.gap.words().is_some_and(|w| w.0 == "Couldn't be read") && r.key.is_empty());
        // taken out
        f.gone("sys/class/power_supply/BAT0");
        assert!(super::battery::batteries().is_empty());
    }

    #[test]
    fn on_battery_goes_by_the_charger_then_by_the_batteries() {
        let f = Fake::new("on-battery");
        let put = |name: &str, file: &str, text: &str| f.put(&format!("sys/class/power_supply/{name}/{file}"), text);
        let on = super::battery::on_battery;
        put("AC", "type", "Mains");
        put("AC", "online", "1");
        assert_eq!(on(), None, "a desktop that lists its mains");
        put("BAT0", "type", "Battery");
        put("BAT0", "status", "Discharging");
        assert_eq!(on(), Some(false), "plugged in, with a charger too weak for the load");
        put("AC", "online", "0");
        assert_eq!(on(), Some(true));
        // the status is a moment behind the plug
        put("BAT0", "status", "Full");
        assert_eq!(on(), Some(true));
        // on a USB-C charger
        put("ucsi-source-psy-1", "type", "USB");
        put("ucsi-source-psy-1", "online", "1");
        assert_eq!(on(), Some(false));
        // only the USB-C ports are listed, and the charger is in another socket
        f.gone("sys/class/power_supply/AC");
        put("ucsi-source-psy-1", "online", "0");
        assert_eq!(on(), Some(false));
        put("BAT0", "status", "Charging");
        assert_eq!(on(), Some(false));
        put("BAT0", "status", "Discharging");
        assert_eq!(on(), Some(true));
        // two batteries, one after the other
        put("BAT1", "type", "Battery");
        put("BAT1", "status", "Not charging");
        assert_eq!(on(), Some(true));
        f.gone("sys/class/power_supply/BAT0");
        put("BAT1", "status", "Unknown");
        assert_eq!(on(), None, "nothing says");
        // and it is in the sample
        put("BAT1", "status", "Discharging");
        assert_eq!(two_samples(|| ()).2.on_battery, Some(true));
    }

    #[test]
    fn traffic_counts_an_adapter_plugged_in_later() {
        use super::m::{NET_RX, NET_TX};
        let f = Fake::new("nics");
        let nic = |name: &str, rx: u64, tx: u64| {
            f.put(&format!("sys/class/net/{name}/device/uevent"), "");
            f.put(&format!("sys/class/net/{name}/statistics/rx_bytes"), &rx.to_string());
            f.put(&format!("sys/class/net/{name}/statistics/tx_bytes"), &tx.to_string());
        };
        f.put("sys/class/net/lo/statistics/rx_bytes", "5000"); // no device behind it
        let (mut s, _, now) = two_samples(|| ());
        assert!(now.v[NET_RX].is_nan() && now.v[NET_TX].is_nan(), "no adapter: no figure, not 0");
        nic("wlan0", 1_000_000, 0);
        again(&mut s, None);
        assert_eq!(again(&mut s, None).v[NET_RX], 0.0);
        // a dock's adapter with traffic behind it: nothing is made of that, and its next megabytes count
        nic("usb0", 900_000_000, 7_000_000);
        assert!(again(&mut s, None).v[NET_RX].is_nan());
        nic("usb0", 910_000_000, 9_000_000);
        let now = again(&mut s, None);
        assert!(now.v[NET_RX] > 0.0 && now.v[NET_RX] <= 10.0 / 0.06 && now.v[NET_TX] > 0.0, "{} {}", now.v[NET_RX], now.v[NET_TX]);
        // pulled out again: the others go on
        f.gone("sys/class/net/usb0");
        assert!(again(&mut s, None).v[NET_RX].is_nan());
        assert_eq!(again(&mut s, None).v[NET_RX], 0.0);
    }

    #[test]
    fn a_processor_thats_off_leaves_the_others_their_own_readings() {
        let f = Fake::new("offline");
        // a Steam Deck with SMT off: 1, 3, 5 and 7 have no line in /proc/stat and no topology or clock
        f.put("sys/devices/system/cpu/present", "0-7\n");
        let stat = |lines: &[(&str, u64, u64)]| f.put("proc/stat", &(lines.iter().map(|(n, busy, idle)| format!("{n} {busy} 0 0 {idle} 0 0 0 0 0 0\n")).collect::<String>() + "intr 1\n"));
        for c in [0, 2, 4, 6] {
            f.put(&format!("sys/devices/system/cpu/cpu{c}/topology/core_id"), &(c / 2).to_string());
            f.put(&format!("sys/devices/system/cpu/cpu{c}/topology/physical_package_id"), "0");
            f.put(&format!("sys/devices/system/cpu/cpu{c}/cpufreq/scaling_cur_freq"), &format!("{}", 1_000_000 + c * 100_000));
        }
        stat(&[("cpu", 400, 400), ("cpu0", 100, 100), ("cpu2", 100, 100), ("cpu4", 100, 100), ("cpu6", 100, 100)]);
        let (mut s, info, now) = two_samples(|| stat(&[("cpu", 500, 700), ("cpu0", 100, 200), ("cpu2", 125, 175), ("cpu4", 150, 150), ("cpu6", 125, 175)]));
        assert_eq!(info.cpu_cores, "4 cores · 4 threads");
        assert_eq!((now.cores.len(), now.threads(), now.v[super::m::CPU_USE]), (8, 4, 25.0));
        let usage = |s: &super::Sample| s.cores.iter().map(|c| c.usage.is_finite().then_some(c.usage)).collect::<Vec<_>>();
        assert_eq!(usage(&now), [Some(0.0), None, Some(25.0), None, Some(50.0), None, Some(25.0), None]);
        assert_eq!((now.cores[4].mhz, now.cores[6].mhz), (1400.0, 1600.0));
        assert!(now.cores[1].mhz.is_nan() && now.v[super::m::CPU_MHZ] == 1300.0);
        // one more goes off while Cinder runs, and one comes on: nobody is measured against another's counters
        stat(&[("cpu", 600, 1000), ("cpu0", 200, 200), ("cpu1", 9000, 10), ("cpu4", 150, 250), ("cpu6", 200, 200)]);
        assert_eq!(usage(&again(&mut s, None)), [Some(100.0), None, None, None, Some(0.0), None, Some(75.0), None]);
        // a kernel without the list of present ones: as many rows as the highest number that's on
        std::fs::remove_file(f.0.join("sys/devices/system/cpu/present")).unwrap();
        assert_eq!(super::Sampler::new(None, true).0.kinds.len(), 7);
    }

    #[test]
    fn cores_are_counted_and_read_by_socket() {
        let f = Fake::new("sockets");
        f.put("sys/devices/system/cpu/present", "0-3\n");
        f.put("proc/stat", "cpu 1 0 0 1\ncpu0 1 0 0 1\ncpu1 1 0 0 1\ncpu2 1 0 0 1\ncpu3 1 0 0 1\n");
        // four sockets of one core each, as virtual machines often have them: every core is its socket's core 0
        for c in 0..4 {
            f.put(&format!("sys/devices/system/cpu/cpu{c}/topology/core_id"), "0");
            f.put(&format!("sys/devices/system/cpu/cpu{c}/topology/physical_package_id"), &c.to_string());
        }
        for socket in 0..2 {
            for (file, text) in [("name", "coretemp".to_string()), ("temp1_label", format!("Package id {socket}")), ("temp1_input", format!("{}", 50_000 + socket * 20_000)), ("temp2_label", "Core 0".into()), ("temp2_input", format!("{}", 45_000 + socket * 20_000))] {
                f.put(&format!("sys/class/hwmon/hwmon{socket}/{file}"), &text);
            }
            let dev = format!("sys/devices/platform/coretemp.{socket}");
            f.put(&format!("{dev}/modalias"), "platform:coretemp");
            f.link(&format!("sys/class/hwmon/hwmon{socket}/device"), f.0.join(dev));
        }
        let (_, info, now) = two_samples(|| ());
        assert_eq!(info.cpu_cores, "4 cores · 4 threads");
        assert_eq!([now.cores[0].temp, now.cores[1].temp, now.v[super::m::CPU_TEMP], now.v[super::m::CPU_HOT]], [45.0, 65.0, 50.0, 65.0]);
        assert!(now.cores[2].temp.is_nan(), "a socket with no sensor chip doesn't borrow another's");
        // two older Xeons: no package sensor, but every core's is there, so a stress test still has its heat limit
        for socket in 0..2 {
            for file in ["temp1_label", "temp1_input"] {
                std::fs::remove_file(f.0.join(format!("sys/class/hwmon/hwmon{socket}/{file}"))).unwrap();
            }
        }
        let (_, _, now) = two_samples(|| ());
        assert_eq!([now.cores[0].temp, now.cores[1].temp, now.v[super::m::CPU_HOT]], [45.0, 65.0, 65.0]);
        assert!(now.v[super::m::CPU_TEMP].is_nan() && now.cores[2].temp.is_nan());
        assert!(!crate::stress::blind(crate::stress::Kind::Cpu, &now));
    }

    #[test]
    fn every_chip_on_the_sensors_page_has_a_name_of_its_own() {
        let f = Fake::new("chips");
        f.put("usr/share/hwdata/pci.ids", "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t13c0  Granite Ridge [Radeon Graphics]\n\t744c  Navi 31 [Radeon RX 7900 XTX]\n");
        let chip = |n: u32, name: &str, dev: &str, files: &[(&str, &str)]| {
            f.put(&format!("sys/class/hwmon/hwmon{n}/name"), name);
            f.put(&format!("sys/class/hwmon/hwmon{n}/temp1_input"), "40000");
            for (file, text) in files {
                f.put(&format!("{dev}/{file}"), text);
            }
            f.link(&format!("sys/class/hwmon/hwmon{n}/device"), f.0.join(dev));
        };
        let gpu = |did| [("vendor", "0x1002\n"), ("device", did)];
        chip(0, "amdgpu", "sys/devices/pci0000:00/0000:03:00.0", &gpu("0x744c\n"));
        chip(1, "amdgpu", "sys/devices/pci0000:00/0000:7c:00.0", &gpu("0x13c0\n"));
        for n in 0..2 {
            chip(2 + n, "nvme", &format!("sys/devices/pci0000:00/nvme/nvme{n}"), &[("model", "Example SSD 1TB")]);
            chip(4 + n, "spd5118", &format!("sys/devices/i2c-0/0-005{}", 1 + n * 2), &[("modalias", "")]);
        }
        chip(6, "drivetemp", "sys/devices/ata1/0:0:0:0", &[("model", "Example SATA SSD"), ("block/sda/queue/rotational", "0")]);
        chip(7, "drivetemp", "sys/devices/ata2/1:0:0:0", &[("model", "Example HDD"), ("block/sdb/queue/rotational", "1")]);
        chip(8, "BAT0", "sys/devices/battery/BAT0", &[("type", "Battery")]);
        let chips: Vec<String> = super::Sampler::new(None, true).0.sensors().into_iter().map(|s| s.chip).collect();
        assert_eq!(chips, ["Graphics (Radeon RX 7900 XTX)", "Graphics (Radeon Graphics)", "NVMe · Example SSD 1TB · nvme0", "NVMe · Example SSD 1TB · nvme1", "spd5118 · 0-0051", "spd5118 · 0-0053", "SATA · Example SATA SSD", "Battery"]);
        assert_eq!((super::pretty("PPT"), super::pretty("edge")), ("Power · PPT".to_string(), "Edge".to_string()), "what the figure covers differs from card to card");
    }

    #[test]
    fn the_sensors_page_takes_a_cards_name_from_the_hardware_search() {
        let f = Fake::new("names");
        f.put("usr/share/hwdata/pci.ids", "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t744c  Navi 31 [Radeon RX 7900 XTX]\n");
        let dev = add_card(&f, "0000:03:00.0", "amdgpu", &[("vendor", "0x1002\n"), ("device", "0x744c\n")]);
        f.put("sys/class/hwmon/hwmon0/name", "amdgpu");
        f.put("sys/class/hwmon/hwmon0/temp1_input", "40000");
        f.link("sys/class/hwmon/hwmon0/device", f.0.join(dev));
        let s = super::Sampler::new(None, true).0;
        // the ID lists aren't read a second time
        f.gone("usr/share/hwdata");
        assert_eq!(s.sensors()[0].chip, "Graphics (Radeon RX 7900 XTX)");
    }

    /// Two passes over `proc`, a little apart, with whatever `between` changes.
    fn intel_usage(busy: &mut super::Busy, between: impl Fn()) -> [f32; 2] {
        let first = busy.percent("0000:00:02.0");
        std::thread::sleep(std::time::Duration::from_millis(20));
        between();
        [first, busy.percent("0000:00:02.0")]
    }

    #[test]
    fn intel_usage_is_unknown_where_the_driver_counts_nothing() {
        let f = Fake::new("busy-none");
        f.link("proc/100/fd/5", "/dev/dri/renderD128");
        let client = "pos:\t0\nflags:\t02100002\nmnt_id:\t9\n";
        // a kernel whose driver tells programs' files nothing (5.15), and one that names the card and the client but
        // counts no time for this chip: not a steady 0 %
        for info in [client.to_string(), format!("{client}drm-driver:\ti915\ndrm-pdev:\t0000:00:02.0\ndrm-client-id:\t7\n")] {
            f.put("proc/100/fdinfo/5", &info);
            let read = intel_usage(&mut super::Busy::default(), || ());
            assert!(read.iter().all(|x| x.is_nan()), "{read:?} from {info}");
        }
        // another card's client says nothing about this one either
        f.put("proc/100/fdinfo/5", "drm-pdev:\t0000:03:00.0\ndrm-client-id:\t7\ndrm-engine-render:\t5000 ns\n");
        assert!(intel_usage(&mut super::Busy::default(), || ())[1].is_nan());
    }

    #[test]
    fn intel_usage_adds_up_only_what_grew() {
        let f = Fake::new("busy");
        let i915 = |pid: u32, client: u32, ns: u64| {
            if !f.0.join(format!("proc/{pid}/fd/5")).is_symlink() {
                f.link(&format!("proc/{pid}/fd/5"), "/dev/dri/renderD128");
            }
            f.put(&format!("proc/{pid}/fdinfo/5"), &format!("drm-pdev:\t0000:00:02.0\ndrm-client-id:\t{client}\ndrm-engine-render:\t{ns} ns\n"));
        };
        let hour = 3_600_000_000_000;
        i915(100, 1, hour);
        i915(200, 2, 5 * hour);
        let mut busy = super::Busy::default();
        // the busiest program so far closes, and one that has been drawing for an hour is first seen: the reading is
        // what the remaining one did (5 ms), neither 0 nor 100 %
        let [first, read] = intel_usage(&mut busy, || {
            f.gone("proc/200");
            i915(300, 3, hour);
            i915(100, 1, hour + 5_000_000);
        });
        assert!(first.is_nan() && read > 0.0 && read < 26.0, "{first} {read}");
        assert_eq!(super::grown(&[(1, (1000, 0)), (2, (5000, 0))].into(), &[(1, (1500, 0)), (3, (9000, 0))].into()), (500, 0));
        assert_eq!(super::grown(&[(1, (0, 40))].into(), &[(1, (0, 70))].into()), (0, 30));

        // a program known from an earlier pass opens the card: seen at the next look at its files, five seconds after
        // the last, not at every pass
        f.put("proc/400/comm", "game");
        busy.percent("0000:00:02.0");
        i915(400, 4, hour);
        busy.percent("0000:00:02.0");
        assert!(!busy.prev.as_ref().unwrap().0.contains_key(&4));
        busy.scanned = busy.scanned.and_then(|t| t.checked_sub(std::time::Duration::from_secs(5)));
        busy.percent("0000:00:02.0");
        assert!(busy.prev.as_ref().unwrap().0.contains_key(&4));

        // xe: cycles against the card's own count
        let xe = |cycles: u64, total: u64| f.put("proc/100/fdinfo/5", &format!("drm-pdev:\t0000:00:02.0\ndrm-client-id:\t1\ndrm-cycles-rcs:\t{cycles}\ndrm-total-cycles-rcs:\t{total}\n"));
        f.gone("proc/300");
        f.gone("proc/400");
        xe(1_000, 10_000);
        let read = intel_usage(&mut super::Busy::default(), || xe(1_250, 11_000));
        assert_eq!(read[1], 25.0);
    }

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
    fn nvidia_cards_go_by_their_drivers_names() {
        let card = |key: &str, name: &str| (key.to_string(), name.to_string());
        let mut gpus = [card("0000:01:00.0", "GeForce RTX 3080"), card("0000:02:00.0", "GeForce RTX 3080 Lite Hash Rate"), card("0000:00:02.0", "UHD Graphics 770 (integrated)")];
        // (the driver knows its own cards only)
        super::driver_names(&mut gpus, |key| (key != "0000:00:02.0").then(|| "NVIDIA GeForce RTX 3080".into()));
        assert_eq!(gpus.map(|g| g.1), ["NVIDIA GeForce RTX 3080", "NVIDIA GeForce RTX 3080", "UHD Graphics 770 (integrated)"]);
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
            // 90 J in the next second is 90 W; 30 J over ten minutes of sleep is no reading, not 30 W for a second
            let energy = files.iter().find(|f| f.0.starts_with("energy")).unwrap().0;
            for (uj, at, w) in [("91000000", 1.0, 90.0), ("121000000", 601.0, f32::NAN), ("211000000", 602.0, 90.0)] {
                fs::write(hw.join(energy), uj).unwrap();
                let mut s = Sample { t: at, ..Sample::default() };
                g.sample(&mut s);
                assert!(same(s.v[m::GPU_W], w), "{driver} {n} at {at}: {}", s.v[m::GPU_W]);
            }
            let _ = fs::remove_dir_all(&dev);
        }
    }

    /// A laptop's card that was powered down when Cinder started: found whole, left alone while it sleeps, and read
    /// like any other once it's awake.
    #[test]
    fn a_card_asleep_at_the_start_reads_once_its_awake() {
        use super::{Found, Gpu, Kind, Sample, m};
        let f = Fake::new("asleep");
        for (file, text) in [("temp1_label", "edge"), ("temp1_input", "41000"), ("temp2_label", "junction"), ("temp2_input", "48000"), ("power1_average", "12000000"), ("fan1_input", "900")] {
            f.put(&format!("card/hwmon/hwmon3/{file}"), text);
        }
        f.put("card/power/runtime_status", "suspended\n");
        let open = |driver: &str| Gpu::open(Found { key: "0000:03:00.0".into(), dev: f.0.join("card"), card: f.0.join("card"), driver: driver.into(), integrated: false }, true);
        let mut g = open("amdgpu");
        let mut s = Sample::default();
        g.sample(&mut s);
        assert!(s.gpu_asleep && s.v.iter().all(|x| x.is_nan()), "{:?}", s.v);
        // it has no memory temperature, awake or not
        assert_eq!(s.asleep_temps, [m::GPU_EDGE, m::GPU_HOT]);
        f.put("card/power/runtime_status", "active\n");
        let mut s = Sample::default();
        g.sample(&mut s);
        assert_eq!((s.gpu_asleep, s.v[m::GPU_EDGE], s.v[m::GPU_HOT], s.v[m::GPU_W], s.v[m::GPU_FAN]), (false, 41.0, 48.0, 12.0, 900.0));
        assert!(s.asleep_temps.is_empty());
        // NVIDIA's without its driver library gives none, asleep or awake; nouveau's has the one
        assert!(matches!(open("nvidia").kind, Kind::Nvidia(None)) && open("nvidia").temps().is_empty());
        assert_eq!(open("nouveau").temps(), [m::GPU_EDGE]);
    }

    /// The card's link is read with its other readings, and never while it sleeps.
    #[test]
    fn a_sleeping_cards_link_is_left_alone() {
        let f = Fake::new("link");
        let dev = add_card(&f, "0000:00:01.0/0000:03:00.0", "amdgpu", &[("max_link_speed", "16.0 GT/s PCIe"), ("max_link_width", "16")]);
        let link = |speed: &str, width: &str| {
            f.put(&format!("{dev}/current_link_speed"), speed);
            f.put(&format!("{dev}/current_link_width"), width);
        };
        link("2.5 GT/s PCIe", "16");
        let (mut s, _, now) = two_samples(|| ());
        assert_eq!(now.gpu_link, "PCIe 4.0 ×16 · running at 1.0 ×16 now");
        // asleep: gone at once, and what a powered-down card answers with isn't read when the links' turn comes
        f.put(&format!("{dev}/power/runtime_status"), "suspended\n");
        link("Unknown", "63");
        assert_eq!(again(&mut s, None).gpu_link, "");
        s.tick = 10;
        let now = again(&mut s, None);
        assert_eq!((now.gpu_asleep, now.gpu_link.as_str()), (true, ""));
        f.put(&format!("{dev}/power/runtime_status"), "active\n");
        link("16.0 GT/s PCIe", "16");
        s.tick = 20;
        assert_eq!(again(&mut s, None).gpu_link, "PCIe 4.0 ×16");
    }

    /// A fake amdgpu card: its firmware's throttle bits reach the sample as reasons, and a table without them leaves
    /// "not reported", never "not throttling".
    #[test]
    fn amd_throttle_bits_reach_the_sample() {
        use super::{Found, Gpu, Sample, Throttle, fs, why};
        use crate::sampler::Level;
        let dev = std::env::temp_dir().join(format!("cinder-test-{}-amdthr", std::process::id()));
        let _ = fs::remove_dir_all(&dev);
        let hw = dev.join("hwmon/hwmon3");
        fs::create_dir_all(&hw).unwrap();
        for (f, text) in [("temp2_label", "junction"), ("temp2_input", "64000")] {
            fs::write(hw.join(f), text).unwrap();
        }
        fs::write(dev.join("gpu_busy_percent"), "99").unwrap();
        let table = |format: u8, revision: u8, len: usize, at: usize, bits: u64| {
            let mut b = vec![0u8; len];
            (b[2], b[3]) = (format, revision);
            b[at..at + 8].copy_from_slice(&bits.to_le_bytes());
            fs::write(dev.join("gpu_metrics"), b).unwrap();
        };
        let all = why::THERMAL | why::POWER | why::CURRENT | why::VOLTAGE | why::OTHER;
        let read = |integrated: bool| {
            let mut g = Gpu::open(Found { key: "0000:03:00.0".into(), dev: dev.clone(), card: dev.clone(), driver: "amdgpu".into(), integrated }, false);
            let mut s = Sample::default();
            g.sample(&mut s);
            (s.gpu_thr, s.gpu_limit, g.amd_bits, g.throttle_note())
        };
        // a graphics card (v1.3): its hotspot flag stuck on while cool counts for nothing; the power limit does
        table(1, 3, 120, 112, 1 << 36 | 1);
        let (thr, chip, _, note) = read(false);
        assert_eq!((thr, chip), (Throttle { can: all, now: why::POWER }, Some((Level::Info, "Limited by power"))));
        assert!(note.starts_with("Read from"), "{note}");
        fs::write(hw.join("temp2_input"), "108000").unwrap();
        assert_eq!(read(false).0, Throttle { can: all, now: why::THERMAL | why::POWER });
        // hot, but short of the limit: the stuck flag still counts for nothing, unless the card's own limit is that low
        fs::write(hw.join("temp2_input"), "104000").unwrap();
        assert_eq!(read(false).0.now, why::POWER);
        for (crit, now) in [("105000", why::THERMAL | why::POWER), ("0", why::POWER), ("255000", why::POWER), ("", why::POWER)] {
            fs::write(hw.join("temp2_crit"), crit).unwrap();
            assert_eq!(read(false).0.now, now, "a limit of {crit:?}");
        }
        fs::write(hw.join("temp1_crit"), "90000").unwrap();
        assert_eq!(super::amd_limits(&hw), [110.0, 90.0, 108.0]);
        // an APU's graphics (v2.3): the bits about its processor cores aren't the graphics' reasons, but stay for the
        // processor's side
        table(2, 3, 136, 120, 1 << 46 | 1 << 21 | 1 << 4);
        let (thr, chip, bits, _) = read(true);
        assert_eq!((thr, chip), (Throttle { can: all, now: why::POWER }, Some((Level::Info, "Limited by power"))));
        assert_eq!(bits, Some((1 << 46 | 1 << 21 | 1 << 4, u64::MAX)));
        // an older table has only a chip-specific status word: nothing is reported, and the page says why
        table(1, 2, 104, 68, u64::MAX);
        let (thr, chip, bits, note) = read(false);
        assert_eq!((thr, chip, bits), (Throttle::default(), None, None));
        assert!(note.contains("version 1.2"), "{note}");
        let _ = fs::remove_dir_all(&dev);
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
        // their temperature: beside the controller (under the subsystem's for the second), a level down for SATA's
        for hwmon in ["nvme0n1/device/hwmon1", "nvme1n1/device/nvme1/hwmon2", "sda/device/hwmon/hwmon3"] {
            std::fs::create_dir_all(dir.join(hwmon)).unwrap();
        }
        std::fs::create_dir_all(dir.join("sdb/device/scsi_disk/hwmon4")).unwrap(); // some other device's, further down
        let temps = ["nvme0n1", "nvme1n1", "sda", "sdb"].map(|b| super::drive_hwmon(&dir.join(b)).and_then(|h| Some(h.file_name()?.to_string_lossy().into_owned())));
        assert_eq!(temps.each_ref().map(|t| t.as_deref()), [Some("hwmon1"), Some("hwmon2"), Some("hwmon3"), None]);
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

    #[test]
    fn a_game_is_started_and_one_that_cant_be_says_so() {
        use crate::games::start::Start;
        let run = |what| {
            let (tx, rx) = std::sync::mpsc::channel();
            super::start(what, false, move |r| drop(tx.send(r)));
            rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap()
        };
        let mark = std::env::temp_dir().join(format!("cinder-start-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        assert_eq!(run(Start::Program("/usr/bin/touch".into(), mark.to_string_lossy().into_owned())), Ok(()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !mark.is_file() {
            assert!(std::time::Instant::now() < until, "the program didn't run");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&mark);
        assert!(run(Start::Program(std::env::temp_dir().join("cinder-no-such-game.exe"), String::new())).is_err());
        assert!(run(Start::Program("false".into(), String::new())).is_err(), "one that gives up at once");
    }
}
