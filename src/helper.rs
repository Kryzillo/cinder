//! Root daemon behind cinder.service. Applies the GPU and CPU tune at boot, re-applies it if it's reverted
//! (tune guard) and runs the case fans on their custom rules, and the NVIDIA card's fan curve (alpha). It also reads,
//! and only reads, the processor's own registers for the app: each core's voltage and what's holding the processor back.
//! Cinder's one-time setup installs it root-owned at /etc/cinder/cinder-helper.
#![allow(dead_code)] // tune.rs is shared with the app, which uses more of it

#[path = "tune.rs"]
mod tune;
#[path = "nvml.rs"]
mod nvml;

use tune::STATUS_FILE;

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Present while the daemon runs (StateDirectory=cinder); holds the boot it was written in.
const MARKER: &str = "/var/lib/cinder/running";
/// Holds the boot id while clocks and voltage are held back after a crash, so the hold lasts until the tune is applied
/// again, not just one boot.
const HELD: &str = "/var/lib/cinder/held";
/// "header mode" lines: the motherboard's own control mode for each case fan we took over.
const FAN_MODES: &str = "/var/lib/cinder/fan-modes";
/// The CPU settings the BIOS left, recorded at the first start of each boot.
const CPU_STOCK: &str = "/var/lib/cinder/cpu-stock.json";
/// The PCI address of the NVIDIA card whose fans we set, so they're handed back even if the daemon died.
const NV_FANS: &str = "/var/lib/cinder/nvidia-fans";
const TICK: Duration = Duration::from_secs(1);
const GUARD_EVERY: u64 = 10; // ticks between drift checks (10 s)
const GPUS_EVERY: u64 = 10; // ticks between looks for graphics cards to cool
const GUARD_MAX: usize = 5; // restores per 10 minutes before the guard gives up

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::Relaxed);
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    match (args.get(1).map(String::as_str), args.get(3).and_then(|u| u.parse::<u32>().ok())) {
        (Some("daemon"), Some(uid)) if args.len() == 4 => std::process::exit(daemon(Path::new(&args[2]), uid)),
        // ExecStopPost: runs even if the daemon crashed or was killed
        (Some("release-fans"), _) => give_back_fans(),
        (Some("--version"), _) => println!("{}", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("usage: cinder-helper daemon CONFIG.json UID | release-fans");
            std::process::exit(2);
        }
    }
}

/// Sleep up to `d`, returning true as soon as SIGTERM/SIGINT arrives.
fn nap(d: Duration) -> bool {
    let end = Instant::now() + d;
    while Instant::now() < end {
        if STOP.load(Ordering::Relaxed) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    STOP.load(Ordering::Relaxed)
}

/// sd_notify(3) without libsystemd.
fn notify(msg: &str) {
    use std::os::unix::net::UnixDatagram;
    let (Some(path), Ok(sock)) = (std::env::var_os("NOTIFY_SOCKET"), UnixDatagram::unbound()) else { return };
    let bytes = path.as_encoded_bytes();
    let _ = match bytes.strip_prefix(b"@") {
        Some(name) => {
            use std::os::linux::net::SocketAddrExt;
            std::os::unix::net::SocketAddr::from_abstract_name(name).and_then(|a| sock.send_to_addr(msg.as_bytes(), &a))
        }
        None => sock.send_to(msg.as_bytes(), &path),
    };
}

#[derive(Default, Clone, PartialEq)]
struct Status {
    applied_at: u64,
    errors: Vec<String>,
    guard: bool,
    guard_paused: bool,
    restores: u32,
    last_restore: u64,
    last_drift: String,
    /// Case-fan header -> the speed we set, in %.
    fans: BTreeMap<u8, i64>,
    fan_panic: bool,
    safe_start: bool,
    cpu_w: Option<f32>,
    /// Core voltages and limit reasons from the processor's registers (Intel).
    regs: tune::CpuRegs,
    /// What the BIOS left this boot, for the app's "stock" marks.
    cpu_stock: Value,
}

impl Status {
    fn summary(&self) -> String {
        let tune = match (self.safe_start, self.errors.is_empty()) {
            (true, _) => "Clocks and voltage held at stock",
            (false, true) => "Tune applied",
            (false, false) => "Tune applied with problems",
        };
        let guard = match (self.guard, self.guard_paused) {
            (false, _) => "guard off",
            (true, true) => "guard paused",
            (true, false) => "guard on",
        };
        let fans = match (self.fans.len(), self.fan_panic) {
            (0, _) => "case fans on motherboard".to_string(),
            (_, true) => "case fans at 100% (hot)".to_string(),
            (n, false) => format!("{n} case fan{} custom", if n == 1 { "" } else { "s" }),
        };
        format!("{tune} · {guard} · {fans}")
    }

    fn write(&self) {
        let fans: serde_json::Map<String, Value> = self.fans.iter().map(|(n, p)| (n.to_string(), json!(p))).collect();
        let v = json!({
            "version": 3, "src": tune::HELPER_SRC, "pid": std::process::id(), "applied_at": self.applied_at, "errors": self.errors,
            "guard": self.guard, "guard_paused": self.guard_paused, "restores": self.restores,
            "last_restore": self.last_restore, "last_drift": self.last_drift,
            "fans": fans, "fan_panic": self.fan_panic, "safe_start": self.safe_start, "cpu_w": self.cpu_w, "at": tune::unix_now(),
            "core_mv": self.regs.core_mv, "cpu_why_can": self.regs.why_can, "cpu_why": self.regs.why, "cpu_stock": self.cpu_stock,
        });
        let tmp = format!("{STATUS_FILE}.tmp");
        if fs::write(&tmp, v.to_string()).and_then(|_| fs::rename(&tmp, STATUS_FILE)).is_err() {
            eprintln!("can't write {STATUS_FILE}");
        }
    }
}

// ---- case fans ----

/// A case-fan header we run.
struct Fan {
    n: u8,
    pwm: PathBuf,
    rule: tune::FanRule,
    pct: Option<i64>,
}

fn enable_path(pwm: &Path) -> PathBuf {
    PathBuf::from(format!("{}_enable", pwm.display()))
}

fn is_mode(s: &str) -> bool {
    s.len() == 1 && s.as_bytes()[0].is_ascii_digit()
}

fn saved_modes() -> BTreeMap<u8, String> {
    tune::rd(FAN_MODES)
        .lines()
        .filter_map(|l| {
            let (n, m) = l.split_once(' ')?;
            Some((n.parse::<u8>().ok().filter(|n| (1..=9).contains(n))?, m.trim().to_string()))
        })
        .filter(|(_, m)| is_mode(m))
        .collect()
}

/// Switch the header to manual control, first remembering the motherboard's mode so it can be put back.
fn take_over(fan: &Fan, modes: &mut BTreeMap<u8, String>) -> std::io::Result<()> {
    let mode = tune::rd(enable_path(&fan.pwm)).trim().to_string();
    if mode != "1" && is_mode(&mode) {
        // a leftover "1" is ours from a run that couldn't clean up; keep the mode saved back then
        modes.insert(fan.n, mode);
        let text: String = modes.iter().map(|(n, m)| format!("{n} {m}\n")).collect();
        fs::write(FAN_MODES, text)?;
    }
    fs::write(enable_path(&fan.pwm), "1\n")
}

/// Hand every header we took over back to the motherboard, and the NVIDIA card's fans back to the card.
fn give_back_fans() {
    let pci = tune::rd(NV_FANS);
    if !pci.trim().is_empty() {
        if let Some(nv) = nvml::Nvml::load()
            && let Some(d) = nv.by_pci(pci.trim())
        {
            tune::nv_release_fans(&nv, d);
            println!("NVIDIA fans back to the card's control");
        }
        let _ = fs::remove_file(NV_FANS);
    }
    let Some(hw) = tune::case_fan_hwmon() else { return };
    for (n, mode) in saved_modes() {
        let en = hw.join(format!("pwm{n}_enable"));
        if tune::rd(&en).trim() == "1" && fs::write(&en, format!("{mode}\n")).is_ok() {
            println!("case fan {n} back to motherboard control");
        }
    }
}

fn temp_c(p: Option<&PathBuf>) -> f32 {
    p.and_then(|p| tune::rd(p).trim().parse::<f32>().ok()).map_or(f32::NAN, |t| t / 1000.0)
}

// ---- CPU ----

/// The CPU settings the BIOS left this boot. Apply restarts the daemon, so only the first start of a boot reads them.
fn cpu_stock(boot: &str) -> tune::CpuStock {
    if let Ok(v) = serde_json::from_str::<Value>(&tune::rd(CPU_STOCK))
        && v["boot"].as_str() == Some(boot)
    {
        let (mut s, now) = (tune::CpuStock::from_json(&v), tune::read_cpu(Path::new("/")).stock());
        // saved by a helper from before the boost switch, which never changed boost: what's there now is the BIOS's.
        // One from before the top clocks were recorded gets them now, which `stock` only gives while boost is on.
        if (s.turbo.is_none() && now.turbo.is_some()) || (s.tops.is_empty() && !now.tops.is_empty()) {
            s.turbo = s.turbo.or(now.turbo);
            if s.tops.is_empty() {
                s.tops = now.tops;
            }
            save_stock(&s, boot);
        }
        return s;
    }
    let s = tune::read_cpu(Path::new("/")).stock();
    save_stock(&s, boot);
    s
}

fn save_stock(s: &tune::CpuStock, boot: &str) {
    let mut v = s.to_json();
    v["boot"] = json!(boot);
    if fs::write(CPU_STOCK, v.to_string()).is_err() {
        eprintln!("can't write {CPU_STOCK}");
    }
}

/// The CPU package energy counter and its wrap point. Root-only since Linux 5.10 (a power side channel), so the
/// helper reports watts in its status file rather than the app reading the counter.
fn rapl() -> Option<(PathBuf, f64)> {
    let zone = fs::read_dir("/sys/class/powercap").ok()?.flatten().map(|e| e.path()).find(|z| tune::rd(z.join("name")).trim().starts_with("package"))?;
    let range = tune::rd(zone.join("max_energy_range_uj")).trim().parse().unwrap_or(0.0);
    Some((zone.join("energy_uj"), range))
}

fn hold(boot: &str) {
    if fs::write(HELD, boot).is_err() {
        eprintln!("can't write {HELD}");
    }
}

fn report(what: &str, errs: &[String]) {
    for e in errs {
        println!("{what}: {e}");
    }
}

/// An AMD graphics card on the PCI bus (known before its driver loads, which then tells an APU's graphics apart).
fn amd_card() -> bool {
    fs::read_dir("/sys/bus/pci/devices").into_iter().flatten().flatten().any(|e| {
        let rd = |n: &str| tune::rd(e.path().join(n));
        rd("vendor").trim() == "0x1002" && rd("class").starts_with("0x03") && !tune::is_apu(&e.path())
    })
}

fn daemon(cfg_path: &Path, uid: u32) -> i32 {
    unsafe {
        libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
    }
    let root = Path::new("/");
    let mut st = Status::default();
    // A marker from an earlier boot means that boot ended without stopping us: a crash, hang or power cut. Like
    // AMD's own driver after a crash, leave out the settings that can make the GPU unstable, here until the tune is
    // applied again.
    let boot = tune::rd("/proc/sys/kernel/random/boot_id").trim().to_string();
    let (marker, held) = (fs::read_to_string(MARKER).ok(), fs::read_to_string(HELD).ok());
    let held_back = tune::hold_at_start(marker.as_deref().map(str::trim), held.as_deref().map(str::trim), &boot);
    if held_back {
        hold(&boot); // before the marker names this boot, so being killed here can't end the hold
    }
    if tune::write_synced(Path::new(MARKER), &boot).is_err() {
        eprintln!("can't write {MARKER}");
    }
    // the stock record names the boot it was read in: not this one means the service's first start since the PC booted
    let first_start = serde_json::from_str::<Value>(&tune::rd(CPU_STOCK)).map_or(true, |v| v["boot"].as_str() != Some(boot.as_str()));
    let stock = cpu_stock(&boot);
    st.cpu_stock = stock.to_json();
    let mut cfg = tune::load_config(cfg_path, Some(uid));
    let mut dev = None;
    for _ in 0..30 {
        dev = tune::find_gpu(); // at boot the GPU may still be initialising
        if dev.is_some() || !cfg.as_ref().map_or(true, |c| tune::wait_for_amd(c, amd_card())) || nap(TICK) {
            break;
        }
    }
    // NVIDIA tuning is opt-in (alpha): without the switch its settings don't exist here
    if let Ok(c) = &mut cfg
        && !tune::nv_on(c)
    {
        c.retain(|k, _| !tune::NV_KEYS.contains(&k.as_str()));
    }
    match &mut cfg {
        Ok(c) if held_back && tune::RISKY.iter().any(|k| c.contains_key(*k)) => {
            for k in tune::RISKY {
                c.remove(k);
            }
            st.safe_start = true;
            hold(&boot);
            println!("a boot didn't end cleanly since the tune was last applied: starting without clock and voltage changes until it's applied again");
        }
        Err(_) if held_back => hold(&boot), // the tune can't be read, so keep holding
        _ => {
            let _ = fs::remove_file(HELD);
        }
    }
    let nv_pci = cfg.as_ref().ok().filter(|c| tune::nv_on(c)).and_then(|c| c.get("nv_pci")?.as_str().filter(|p| !p.is_empty()).map(String::from));
    match (&dev, &cfg) {
        (_, Err(e)) => st.errors.push(format!("{e}; nothing changed")), // keep whatever the hardware has
        // only a tune for an AMD card misses one: NVIDIA's has its own errors, and CPU and case-fan tunes need no card
        (None, Ok(c)) if tune::GPU_KEYS.iter().any(|k| c.contains_key(*k)) => st.errors.push("no AMD GPU with overdrive found".into()),
        (None, Ok(_)) => {}
        (Some(d), Ok(c)) => {
            st.errors = tune::apply(d, c);
            report("GPU", &st.errors);
            // just the short numeric settings: the file is the user's and could hold any text
            let brief: serde_json::Map<String, Value> = c.iter().filter(|(k, v)| k.len() <= 32 && (v.is_number() || v.is_boolean())).map(|(k, v)| (k.clone(), v.clone())).collect();
            println!("{} on {}: {}", if st.errors.is_empty() { "applied" } else { "applied with problems" }, d.display(), Value::Object(brief));
        }
    }
    // the NVIDIA card named in the tune, when NVIDIA tuning is on (its driver may still be loading at boot)
    let mut nv = None;
    if let Some(pci) = &nv_pci {
        // only worth the wait while the PC is starting and the card is fitted: the service isn't "ready" until this ends
        let fitted = pci.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.') && Path::new("/sys/bus/pci/devices").join(pci).exists();
        let tries = if first_start && fitted { 30 } else { 1 };
        for _ in 0..tries {
            nv = nvml::Nvml::load().and_then(|n| n.by_pci(pci).map(|d| (n, d)));
            if nv.is_some() || nap(TICK) {
                break;
            }
        }
        if nv.is_none() {
            st.errors.push(format!("NVIDIA: no card at {}", pci.chars().take(16).collect::<String>()));
        }
        let other = matches!((&nv, &cfg), (Some((n, d)), Ok(c)) if !tune::nv_same_card(c, &n.pci_ids(*d).unwrap_or_default()));
        if other {
            println!("NVIDIA: {}", tune::NV_OTHER_CARD);
            st.errors.push(format!("NVIDIA: {}", tune::NV_OTHER_CARD));
            nv = None;
        }
    }
    let mut nv_curve = None;
    if let (Some((n, d)), Ok(c)) = (&nv, &cfg) {
        let mut errs = tune::nv_apply(n, *d, c);
        let nst = tune::nv_state(n, *d, "");
        nv_curve = tune::nv_fan_curve(c, &nst, &mut errs).map(|curve| (curve, nst.clone()));
        if nv_curve.is_some() {
            if fs::write(NV_FANS, nv_pci.as_deref().unwrap_or_default()).is_err() {
                eprintln!("can't write {NV_FANS}");
            }
        } else {
            tune::nv_release_fans(n, *d); // no curve: the card's own
        }
        report("NVIDIA", &errs);
        println!("NVIDIA settings {} on {}", if errs.is_empty() { "applied" } else { "applied with problems" }, nv_pci.as_deref().unwrap_or_default());
        st.errors.extend(errs.into_iter().map(|e| format!("NVIDIA: {e}")));
    }
    if let Ok(c) = &cfg {
        let errs = tune::apply_cpu(root, c, &stock);
        report("CPU", &errs);
        st.errors.extend(errs.into_iter().map(|e| format!("CPU: {e}")));
        st.applied_at = tune::unix_now();
    }
    let mut cfg = cfg.unwrap_or_default();
    let has_cpu = tune::has_cpu(&cfg);
    st.guard = (dev.is_some() || has_cpu) && !cfg.is_empty() && cfg.get("guard").and_then(Value::as_bool).unwrap_or(true);

    let mut fan_errs = Vec::new();
    let rules = tune::fan_rules(&cfg, &mut fan_errs);
    let fan_hw = tune::case_fan_hwmon();
    let mut fans: Vec<Fan> = Vec::new();
    for (n, rule) in rules {
        match fan_hw.as_ref().map(|h| h.join(format!("pwm{n}"))).filter(|p| p.exists()) {
            Some(pwm) => fans.push(Fan { n, pwm, rule, pct: None }),
            None => fan_errs.push(format!("case fan header {n} not found")),
        }
    }
    report("case fans", &fan_errs);
    st.errors.extend(fan_errs);
    st.write();
    let mut summary = st.summary();
    notify(&format!("READY=1\nSTATUS={summary}"));

    let cpu_t = tune::cpu_temp_input();
    let (mut gpus, mut nv_temps) = (Vec::new(), None::<nvml::Nvml>); // for the case fans
    let mut modes = saved_modes();
    let (mut restores, mut tick) = (Vec::<Instant>::new(), 0u64);
    let mut tune_live = false; // the GPU has shown the saved clocks and voltage this run
    let mut nv_pct = None; // the speed the NVIDIA fans were last set to
    let mut nv_fan_fails = 0u32; // failed fan steps in a row
    let (rapl, mut energy) = (rapl(), None::<(f64, Instant)>);
    // read-only looks at the processor's own registers: core voltages and what's holding it back
    let msr = tune::msr_plan(&tune::rd("/proc/cpuinfo"));
    let cpus = tune::cpulist(tune::rd("/sys/devices/system/cpu/online").trim());
    while !nap(if tick == 0 { Duration::ZERO } else { TICK }) {
        tick += 1;
        if let Some((path, range)) = &rapl
            && let Ok(e) = tune::rd(path).trim().parse::<f64>()
        {
            let t = Instant::now();
            st.cpu_w = energy.and_then(|(pe, pt)| {
                let de = if e >= pe { e - pe } else { e - pe + range }; // counter wrapped
                let w = de / 1e6 / t.duration_since(pt).as_secs_f64();
                // a counter reset (e.g. after resume) reads as an absurd wrap: no desktop CPU draws 1 kW
                (0.0..1000.0).contains(&w).then(|| (w * 10.0).round() as f32 / 10.0)
            });
            energy = Some((e, t));
        }
        // shortcut: every core is asked every second, which wakes an idle one for a moment; ask only while the app
        // is open if laptops notice it in their idle power
        st.regs = tune::read_regs(root, msr, &cpus);

        // case fans: each header follows its rule; everything custom runs flat out when the CPU or GPU is very hot,
        // or when neither temperature can be read (a fixed low speed must never outlast a sensor going missing)
        if !fans.is_empty() {
            // looked up again every so often: at boot a card's driver may still be loading
            if tick % GPUS_EVERY == 1 {
                tune::keep_gpus(&mut gpus, tune::gpu_temps(root));
                if nv.is_none() && nv_temps.is_none() && gpus.iter().any(|g| g.input.is_none() && !tune::asleep(&g.dev)) {
                    nv_temps = nvml::Nvml::load();
                }
            }
            let nvml = nv.as_ref().map(|n| &n.0).or(nv_temps.as_ref());
            let g = tune::hottest_gpu(&gpus, |pci| nvml.and_then(|n| Some(n.temp(n.by_pci(pci)?))).unwrap_or(f32::NAN));
            let c = temp_c(cpu_t.as_ref());
            st.fan_panic = c >= tune::FAN_PANIC_C.0 || g >= tune::FAN_PANIC_C.1 || (c.is_nan() && g.is_nan());
            for f in &mut fans {
                let mut want = if st.fan_panic { 100 } else { f.rule.pct(c, g).clamp(0, 100) };
                if let Some(prev) = f.pct {
                    want = want.max(prev - tune::EASE_DOWN);
                }
                if f.pct == Some(want) {
                    continue;
                }
                let took = f.pct.is_some() || take_over(f, &mut modes).map_err(|e| eprintln!("case fan {}: {e}", f.n)).is_ok();
                if took && fs::write(&f.pwm, format!("{}\n", (want * 255 + 50) / 100)).is_ok() {
                    f.pct = Some(want);
                    st.fans.insert(f.n, want);
                }
            }
        }

        // the NVIDIA card's fan curve; on a driver error the card gets its fans back
        if let (Some((n, d)), Some((curve, nst))) = (&nv, &nv_curve) {
            match tune::nv_fan_step(n, *d, curve, nst, nv_pct) {
                Ok(p) => {
                    nv_pct = p;
                    if std::mem::take(&mut nv_fan_fails) > 0 {
                        st.errors.retain(|e| !e.ends_with("trying again"));
                    }
                }
                Err(e) => {
                    // the fans must not stay at the last speed: back to the card, and the curve tries again
                    let back = n.auto_fans(*d, nst.fans);
                    (nv_pct, nv_fan_fails) = (None, nv_fan_fails + 1);
                    let line = format!("NVIDIA: {}", tune::nv_fan_fail_text(&e, back));
                    if !st.errors.contains(&line) {
                        println!("{line}");
                        st.errors.retain(|e| !e.ends_with("trying again"));
                        st.errors.push(line);
                    }
                    // Dead keeps trying here: stopping the service runs release-fans with a fresh NVML (NV_FANS stays)
                    if tune::nv_fan_fail(nv_fan_fails, back) == tune::FanFail::Stop {
                        let _ = fs::remove_file(NV_FANS);
                        println!("NVIDIA: {e}; the fan curve is off and the card runs its own fans");
                        st.errors.retain(|e| !e.ends_with("trying again"));
                        st.errors.push(format!("NVIDIA: {e}; the fan curve is off and the card runs its own fans"));
                        nv_curve = None;
                    }
                }
            }
        }

        // tune guard: re-apply if the hardware dropped the tune (a GPU reset, a resume from sleep)
        if let (true, false) = (st.guard, st.guard_paused)
            && tick % GUARD_EVERY == 0
        {
            let state = dev.as_deref().map(tune::read_state);
            if let Some(s) = &state
                && tune::hold_after_reset(&mut cfg, s, &mut tune_live)
            {
                hold(&boot); // until the tune is applied again, like a safe start
                st.safe_start = true;
                println!("tune guard: the GPU's clocks or voltage went back to stock, most likely in a GPU reset: leaving them at stock until the tune is applied again");
            }
            let gpu_drift = state.as_ref().map(|s| tune::drift(s, &cfg)).unwrap_or_default();
            let cpu_drift = if has_cpu { tune::cpu_drift(&tune::read_cpu(root), &cfg) } else { Vec::new() };
            if !gpu_drift.is_empty() || !cpu_drift.is_empty() {
                let drifted = [gpu_drift.as_slice(), cpu_drift.as_slice()].concat().join(", ");
                restores.retain(|t| t.elapsed() < Duration::from_secs(600));
                if restores.len() >= GUARD_MAX {
                    st.guard_paused = true;
                    println!("tune guard paused: the tune keeps reverting ({drifted})");
                } else {
                    let mut errs = Vec::new();
                    if let (false, Some(d)) = (gpu_drift.is_empty(), &dev) {
                        errs.extend(tune::apply(d, &cfg));
                    }
                    if !cpu_drift.is_empty() {
                        errs.extend(tune::apply_cpu(root, &cfg, &stock));
                    }
                    restores.push(Instant::now());
                    st.restores += 1;
                    st.last_restore = tune::unix_now();
                    st.last_drift = drifted;
                    println!("tune guard: {} had reverted; re-applied{}", st.last_drift, if errs.is_empty() { String::new() } else { format!(" with problems: {}", errs.join("; ")) });
                }
            }
        }
        notify("WATCHDOG=1"); // a hung helper gets restarted, and ExecStopPost gives the fans back meanwhile
        st.write(); // every tick: it carries CPU power
        if st.summary() != summary {
            summary = st.summary();
            notify(&format!("STATUS={summary}"));
        }
    }
    give_back_fans(); // NVIDIA's too: a fixed speed must not outlast the curve
    let _ = fs::remove_file(MARKER); // a clean stop, so the next start isn't taken for a crash
    notify("STOPPING=1");
    0
}
