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
use std::time::Duration;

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
/// Hold the boot in which Cinder last tuned the graphics card and the processor (see `touches`).
const GPU_TUNED: &str = "/var/lib/cinder/gpu-tuned";
const CPU_TUNED: &str = "/var/lib/cinder/cpu-tuned";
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
        (Some("daemon"), Some(uid)) if args.len() == 4 => while daemon(Path::new(&args[2]), uid) {},
        // ExecStopPost: runs even if the daemon crashed or was killed
        (Some("release-fans"), _) => give_back_fans(),
        (Some("--version"), _) => println!("{}", env!("CARGO_PKG_VERSION")),
        _ => {
            eprintln!("usage: cinder-helper daemon CONFIG.json UID | release-fans");
            std::process::exit(2);
        }
    }
}

/// Sleep up to `d`, returning true as soon as SIGTERM/SIGINT arrives. It's one sleep, so an idle PC isn't woken to look
/// for them, and unlike the standard library's it ends when a signal comes in. (A signal that lands just before the
/// sleep, or on a thread of NVIDIA's library, is seen when `d` is over.)
fn nap(d: Duration) -> bool {
    if !STOP.load(Ordering::Relaxed) {
        let t = libc::timespec { tv_sec: d.as_secs() as _, tv_nsec: d.subsec_nanos() as _ };
        // SAFETY: a plain call on a local; the time that was left isn't asked for
        unsafe { libc::nanosleep(&t, std::ptr::null_mut()) };
    }
    STOP.load(Ordering::Relaxed)
}

/// Put `text` in place of the file in one step: a full disk or being killed halfway leaves what was there.
fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, text).and_then(|_| fs::rename(&tmp, path))
}

/// `replace` for what only root and the account the service works for (`uid`) may read. The status file carries the
/// processor's power and core voltages, which the kernel keeps to root because power is a side channel: the file is
/// closed to everyone before a byte is in it, then handed to that account, read-only.
/// shortcut: as its owner that account could make its copy writable and write to it (in /run, for the second until
/// the next one replaces it; nothing but that account's own app reads it); keep the file root's with a read ACL for
/// `uid` if that ever matters
fn replace_private(path: &Path, text: &str, uid: u32) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp); // one a run that was killed halfway left: it can't be opened to write
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o400).open(&tmp)?;
    f.write_all(text.as_bytes())?;
    std::os::unix::fs::fchown(&f, Some(uid), None)?;
    fs::rename(&tmp, path)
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
    /// The graphics card temperature the case fans followed last: the hottest card's, 0 while all of them sleep.
    gpu_c: Option<f32>,
    safe_start: bool,
    /// There's no saved tune, or none that can be seen yet.
    no_tune: bool,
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
            (false, true) if self.no_tune => "No saved tune found",
            (false, true) => "Tune applied",
            (false, false) => "Tune applied with problems",
        };
        let guard = match (self.guard, self.guard_paused) {
            (false, _) => "guard off",
            (true, true) => "guard paused",
            (true, false) => "guard on",
        };
        let fans = match (self.fans.len(), self.fan_panic) {
            (0, _) if self.errors.iter().any(|e| e.contains(tune::FAN_NOT_BACK)) => "a case fan not back on motherboard".to_string(),
            (0, _) => "case fans on motherboard".to_string(),
            (_, true) => "case fans at 100% (hot)".to_string(),
            (n, false) => format!("{n} case fan{} custom", if n == 1 { "" } else { "s" }),
        };
        format!("{tune} · {guard} · {fans}")
    }

    /// `uid`: the account the service works for, the only one beside root that may read it.
    fn write(&self, uid: u32) {
        let fans: serde_json::Map<String, Value> = self.fans.iter().map(|(n, p)| (n.to_string(), json!(p))).collect();
        let v = json!({
            "version": 3, "src": tune::HELPER_SRC, "pid": std::process::id(), "applied_at": self.applied_at, "errors": self.errors,
            "guard": self.guard, "guard_paused": self.guard_paused, "restores": self.restores,
            "last_restore": self.last_restore, "last_drift": self.last_drift,
            "fans": fans, "fan_panic": self.fan_panic, "gpu_c": self.gpu_c, "safe_start": self.safe_start, "cpu_w": self.cpu_w, "at": tune::unix_now(),
            "core_mv": self.regs.core_mv, "cpu_why_can": self.regs.why_can, "cpu_why": self.regs.why, "cpu_stock": self.cpu_stock,
        });
        if replace_private(Path::new(STATUS_FILE), &v.to_string(), uid).is_err() {
            eprintln!("can't write {STATUS_FILE}");
        }
    }

    /// A problem for the log and the app, once: what goes wrong every second mustn't fill either.
    fn note(&mut self, line: String) {
        if !self.errors.contains(&line) {
            println!("{line}");
            self.errors.push(line);
        }
    }

    /// The problems `part` ("GPU", "CPU") has now, in place of those from the last time it was set.
    fn note_part(&mut self, part: &str, errs: Vec<String>) {
        let part = format!("{part}: ");
        self.errors.retain(|e| !e.starts_with(&part));
        errs.into_iter().for_each(|e| self.note(format!("{part}{e}")));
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

fn saved_modes(file: &Path) -> BTreeMap<u8, String> {
    tune::rd(file)
        .lines()
        .filter_map(|l| {
            let (n, m) = l.split_once(' ')?;
            Some((n.parse::<u8>().ok().filter(|n| (1..=9).contains(n))?, m.trim().to_string()))
        })
        .filter(|(_, m)| is_mode(m))
        .collect()
}

fn save_modes(file: &Path, modes: &BTreeMap<u8, String>) -> std::io::Result<()> {
    replace(file, &modes.iter().map(|(n, m)| format!("{n} {m}\n")).collect::<String>())
}

/// Switch the header to manual control, first remembering the motherboard's mode so it can be put back.
fn take_over(fan: &Fan, modes: &mut BTreeMap<u8, String>, file: &Path) -> std::io::Result<()> {
    let mode = tune::rd(enable_path(&fan.pwm)).trim().to_string();
    // manual control (the driver reads it back as 0 at full speed) on a header with a saved mode is ours, from a run
    // that couldn't clean up: keep the mode saved back then
    let ours = matches!(mode.as_str(), "0" | "1") && modes.contains_key(&fan.n);
    if !is_mode(&mode) && !modes.contains_key(&fan.n) {
        return Err(std::io::Error::other("its mode can't be read")); // there'd be no record to give it back by
    }
    if is_mode(&mode) && !ours {
        let mut all = modes.clone();
        // without one, a "1" is a fixed speed from the BIOS or another program. Ours takes its place, and nobody watches
        // the temperature once we're gone: that header goes back to full speed
        all.insert(fan.n, if mode == "1" { "0".into() } else { mode });
        // (not written again while it says the same: a header whose speed can't be set is taken over every second)
        if all != *modes {
            save_modes(file, &all)?; // first, or the next try would find it in `modes` and go on without a record
            *modes = all;
        }
    }
    fs::write(enable_path(&fan.pwm), "1\n")
}

/// Hand one header back while the service runs: it's under manual control and its speed can't be set, so it would
/// hold whatever speed it happened to have, with nothing answering to the temperature. Back to the motherboard's own
/// control, or failing that to full speed (0), as when the service stops. Its mode stays on record: the next try
/// takes the header over again. Returns where that leaves the fan.
fn hand_back(f: &Fan, modes: &BTreeMap<u8, String>) -> &'static str {
    let en = enable_path(&f.pwm);
    match modes.get(&f.n) {
        Some(mode) if fs::write(&en, format!("{mode}\n")).is_ok() => if mode == "0" { "at full speed" } else { "back on the motherboard's control" },
        _ if fs::write(&en, "0\n").is_ok() => "at full speed",
        _ => "at its last speed",
    }
}

/// A speed in % as the driver takes it, 0 to 255.
fn duty(pct: i64) -> i64 {
    (pct * 255 + 50) / 100
}

/// Whether the header is still under the manual control Cinder gave it, at the speed it set (firmware can run a header
/// at a fixed speed of its own; some chips may drop the lowest two bits). The driver reads manual control back as 0 at
/// full speed, and for a moment after (it only looks at the chip every 1.5 s).
fn still_ours(f: &Fan) -> bool {
    match tune::rd(enable_path(&f.pwm)).trim() {
        "1" => tune::rd(&f.pwm).trim().parse::<i64>().is_ok_and(|now| f.pct.is_some_and(|p| (now - duty(p)).abs() < 4)),
        "0" => f.pct >= Some(100 - tune::EASE_DOWN),
        _ => false,
    }
}

/// Very hot, or neither temperature can be read: everything custom runs flat out (a fixed low speed must never outlast
/// a sensor going missing, which is why `fan_temps` gives neither once one has).
fn fan_panic(cpu: f32, gpu: f32) -> bool {
    cpu >= tune::FAN_PANIC_C.0 || gpu >= tune::FAN_PANIC_C.1 || (cpu.is_nan() && gpu.is_nan())
}

/// Said while a temperature the case fans went by is missing.
const TEMP_GONE: &str = "case fans: a temperature they went by can't be read any more, so every custom fan runs at full speed until it's back";

/// The two temperatures the case fans go by this second, or None when one that was read earlier in this run (`seen`:
/// the CPU's, the GPU's) can't be read now. A fixed speed follows no temperature, but the panic above is all that
/// lifts it when a part overheats, and that takes a reading: with one gone, a readable (or sleeping) other part
/// would keep a low fixed speed, or a curve on the other part, running blind. (A sleeping card's 0 is no reading:
/// a card that sleeps from the start and can't be read for a moment when it wakes hasn't gone missing.)
/// shortcut: a part that never gave a temperature in this run isn't missed, so a fixed speed on such a PC runs
/// unwatched as it always has; refusing that is the user's to choose, in the app
fn fan_temps(seen: &mut (bool, bool), cpu: f32, gpu: f32) -> Option<(f32, f32)> {
    let gone = (seen.0 && cpu.is_nan()) || (seen.1 && gpu.is_nan());
    *seen = (seen.0 || cpu > 0.0, seen.1 || gpu > 0.0);
    (!gone).then_some((cpu, gpu))
}

/// The speed for a header now, in %: what its rule asks for, up at once and down EASE_DOWN a step from `prev`.
fn fan_want(rule: &tune::FanRule, cpu: f32, gpu: f32, prev: Option<i64>) -> i64 {
    let want = if fan_panic(cpu, gpu) { 100 } else { rule.pct(cpu, gpu).clamp(0, 100) };
    prev.map_or(want, |p| want.max(p - tune::EASE_DOWN))
}

/// Run one header for this second. `check`: see first whether it's still ours, as firmware can put it back on the
/// motherboard's control, or at its own fixed speed, when the PC wakes.
fn fan_step(f: &mut Fan, (cpu, gpu): (f32, f32), check: bool, modes: &mut BTreeMap<u8, String>, file: &Path, st: &mut Status) {
    if check && f.pct.is_some() && !still_ours(f) {
        f.pct = None;
    }
    let want = fan_want(&f.rule, cpu, gpu, f.pct);
    if f.pct == Some(want) {
        return;
    }
    let took = if f.pct.is_none() { take_over(f, modes, file) } else { Ok(()) };
    let manual = took.is_ok();
    match took.and_then(|()| fs::write(&f.pwm, format!("{}\n", duty(want)))) {
        Ok(()) => {
            f.pct = Some(want);
            if st.fans.insert(f.n, want).is_none() {
                let line = format!("case fan {}: ", f.n);
                st.errors.retain(|e| !e.starts_with(&line)); // it works (again)
            }
        }
        Err(e) => {
            f.pct = None; // its speed isn't known now: take it over from the start next time
            st.fans.remove(&f.n);
            // not left under manual control at a speed nobody set
            let meanwhile = if manual { format!("; meanwhile the fan is {}", hand_back(f, modes)) } else { String::new() };
            st.note(format!("case fan {}: Cinder couldn't set its speed and keeps trying{meanwhile}: {e}", f.n));
        }
    }
}

/// Hand every header we took over back to the motherboard, and the NVIDIA card's fans back to the card.
fn give_back_fans() {
    give_back_nv(Path::new(NV_FANS), |pci| nvml::Nvml::load().is_some_and(|nv| nv.by_pci(pci).is_some_and(|d| tune::nv_release_fans(&nv, d))));
    if let Some(hw) = tune::case_fan_hwmon() {
        give_back_case_fans(&hw, Path::new(FAN_MODES), |p, mode| fs::write(p, format!("{mode}\n")));
    }
}

/// `release` hands the fans of the card at a PCI address back. The note stays until that worked: ExecStopPost tries
/// again in a new process, which reaches a driver that no longer answers this one.
fn give_back_nv(note: &Path, release: impl Fn(&str) -> bool) {
    let pci = tune::rd(note);
    if pci.trim().is_empty() {
        return;
    }
    if release(pci.trim()) {
        println!("NVIDIA fans back to the card's control");
        let _ = fs::remove_file(note);
    } else {
        println!("the NVIDIA card didn't take its fans back");
    }
}

/// Only headers in `file`, and only once each: afterwards another fan tool may run them.
fn give_back_case_fans(hw: &Path, file: &Path, write: impl Fn(&Path, &str) -> std::io::Result<()>) {
    let mut kept = BTreeMap::new();
    for (n, mode) in saved_modes(file) {
        let en = hw.join(format!("pwm{n}_enable"));
        let now = tune::rd(&en);
        // manual control reads back as 0 at full speed; any other mode is the motherboard's own already
        if is_mode(now.trim()) && !matches!(now.trim(), "0" | "1") {
            continue;
        }
        match write(&en, &mode) {
            Ok(()) => println!("case fan {n} back to {}", if mode == "0" { "full speed" } else { "motherboard control" }),
            Err(e) => {
                // nobody watches its temperature from here on, so not at whatever speed it had: 0 is full speed
                let now = if write(&en, "0").is_ok() { "full speed" } else { "its last speed" };
                println!("case fan {n}: {} ({e}), so it stays at {now} until the PC restarts", tune::FAN_NOT_BACK);
                kept.insert(n, mode);
            }
        }
    }
    if kept.is_empty() {
        let _ = fs::remove_file(file);
    } else if let Err(e) = save_modes(file, &kept) {
        eprintln!("can't write {}: {e}", file.display());
    }
}

/// The headers `give_back_case_fans` kept the mode of when this service last stopped, unless a rule runs them now
/// (`fans`) or something else gave them back since: nobody controls them.
fn not_given_back(hw: &Path, modes: &BTreeMap<u8, String>, fans: &[Fan]) -> Vec<String> {
    let stuck = modes.iter().filter(|(n, _)| fans.iter().all(|f| f.n != **n)).filter_map(|(n, mode)| {
        let at = match tune::rd(hw.join(format!("pwm{n}_enable"))).trim() {
            now if now == mode => return None,
            "0" => "full speed",
            "1" => "its last speed",
            _ => return None,
        };
        Some(format!("case fan {n}: {}, so it stays at {at} until the PC restarts", tune::FAN_NOT_BACK))
    });
    stuck.collect()
}

fn temp_c(p: Option<&PathBuf>) -> f32 {
    p.and_then(|p| tune::rd(p).trim().parse::<f32>().ok()).map_or(f32::NAN, |t| tune::chip_temp(t / 1000.0))
}

// ---- CPU ----

/// The CPU settings the BIOS left this boot. Apply restarts the daemon, so only the first start of a boot reads them.
fn cpu_stock(root: &Path, file: &Path, boot: &str) -> tune::CpuStock {
    if let Ok(v) = serde_json::from_str::<Value>(&tune::rd(file))
        && v["boot"].as_str() == Some(boot)
    {
        let (mut s, now) = (tune::CpuStock::from_json(&v), tune::read_cpu(root).stock());
        // saved by a helper from before the boost switch, which never changed boost: what's there now is the BIOS's.
        // One from before the top clocks were recorded gets them now, which `stock` only gives while boost is on.
        if (s.turbo.is_none() && now.turbo.is_some()) || (s.tops.is_empty() && !now.tops.is_empty()) {
            s.turbo = s.turbo.or(now.turbo);
            if s.tops.is_empty() {
                s.tops = now.tops;
            }
            save_stock(&s, file, boot);
        }
        return s;
    }
    let s = tune::read_cpu(root).stock();
    save_stock(&s, file, boot);
    s
}

fn save_stock(s: &tune::CpuStock, file: &Path, boot: &str) {
    let mut v = s.to_json();
    v["boot"] = json!(boot);
    if replace(file, &v.to_string()).is_err() {
        eprintln!("can't write {}", file.display());
    }
}

/// The CPU package energy counter and its wrap point. Root-only since Linux 5.10 (a power side channel), so the
/// helper reports watts in its status file rather than the app reading the counter. The first socket's, as in the app.
fn rapl() -> Option<(PathBuf, f64)> {
    let zone = tune::energy_zone(Path::new("/sys/class/powercap"))?;
    let range = tune::rd(zone.join("max_energy_range_uj")).trim().parse().unwrap_or(0.0);
    Some((zone.join("energy_uj"), range))
}

/// A pass longer than this many seconds had a sleep in it and gives no power (the passes are a second apart).
const POWER_GAP_S: f64 = 5.0;

/// Seconds since the PC started, by the clock that goes on while it sleeps: `Instant`'s stops there, which would
/// make everything a sleep used the power of one second.
fn boot_secs() -> f64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: fills the two numbers it's given
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 / 1e9
}

/// The package's power over this pass, to 0.1 W, from the energy counter as read a pass ago and now: each
/// (microjoules, `boot_secs`), None where it couldn't be read. A counter that has stopped answering gives no power:
/// the last figure isn't the power now, and the status file would go on showing it as that.
fn pass_watts(prev: Option<(f64, f64)>, now: Option<(f64, f64)>, range: f64) -> Option<f32> {
    let ((before, then), (after, at)) = (prev?, now?);
    tune::watts(before, after, range, at - then, POWER_GAP_S).map(|w| (w * 10.0).round() as f32 / 10.0)
}

fn hold(boot: &str) {
    if fs::write(HELD, boot).is_err() {
        eprintln!("can't write {HELD}");
    }
}

/// Whether a hold on clocks and voltage goes on: there's something to hold back, or the tune can't be read to tell.
/// `missing`: its file isn't there, which is also what a home folder still locked at boot looks like.
fn hold_lasts(cfg: &Result<tune::Cfg, String>, missing: bool) -> bool {
    cfg.as_ref().map_or(true, |c| missing || tune::RISKY.iter().any(|k| c.contains_key(*k)))
}

/// Whether to set one part of the PC (`file`: GPU_TUNED or CPU_TUNED) at this start: the tune has settings for it
/// (`has`), or had some earlier this boot, which then go back to stock. Otherwise it's left alone, as another program
/// may be running it. The caller removes the file once the part is back at stock.
fn touches(file: &Path, has: bool, boot: &str) -> bool {
    if has && fs::write(file, boot).is_err() {
        eprintln!("can't write {}", file.display());
    }
    has || tune::rd(file).trim() == boot
}

/// What the guard puts back of the settings missing now (`drift`): not those that were missing right after the tune was
/// set (`refused`), as the hardware didn't take them and wouldn't the next time. One that has been in force since is
/// guarded again (a new clock limit can take a moment to show).
fn reverted(mut drift: Vec<&'static str>, refused: &mut Vec<&'static str>) -> Vec<&'static str> {
    refused.retain(|n| drift.contains(n));
    drift.retain(|n| !refused.contains(n));
    drift
}

/// Whether the tune guard gives up: `restores` (unix seconds, so time asleep counts) has GUARD_MAX in the last 10 minutes.
fn gives_up(restores: &mut Vec<u64>, now: u64) -> bool {
    restores.retain(|t| now.abs_diff(*t) < 600);
    restores.len() >= GUARD_MAX
}

/// The AMD graphics on the PCI bus: true for each that's an APU's. (Known before the driver loads, but only the driver
/// tells an APU's apart: until then they count as a card.)
fn amd_graphics(root: &Path) -> Vec<bool> {
    let all = fs::read_dir(root.join("sys/bus/pci/devices")).into_iter().flatten().flatten().map(|e| e.path());
    all.filter(|d| tune::rd(d.join("vendor")).trim() == "0x1002" && tune::rd(d.join("class")).starts_with("0x03")).map(|d| tune::is_apu(&d)).collect()
}

/// Leaves out graphics settings saved for an APU's graphics, which versions before 1.0 offered to tune: they aren't
/// waited for or missed. "amd_id" names a real card, one that's gone when only an APU is there.
fn drop_apu_tune(cfg: &mut tune::Cfg, amd: &[bool]) {
    if !amd.is_empty() && !amd.contains(&false) && !cfg.contains_key("amd_id") {
        cfg.retain(|k, _| !tune::GPU_KEYS.contains(&k.as_str()));
    }
}

/// Runs until the service is stopped; true to run it again from the start, for a tune whose file has only shown up now.
/// (In the same process: systemd would remove the status file and wait 5 s, and an app opening just then, at login, would
/// take the service for one that isn't set up.)
fn daemon(cfg_path: &Path, uid: u32) -> bool {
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
    let stock = cpu_stock(root, Path::new(CPU_STOCK), &boot);
    st.cpu_stock = stock.to_json();
    // no file is a tune nobody saved, or a home folder that's only unlocked at login: the loop below looks again
    let missing = !cfg_path.exists();
    st.no_tune = missing;
    let mut cfg = tune::load_config(cfg_path, Some(uid));
    let mut dev = None;
    for _ in 0..30 {
        dev = tune::find_gpu(); // at boot the GPU may still be initialising
        let amd = amd_graphics(root);
        if let Ok(c) = &mut cfg {
            drop_apu_tune(c, &amd);
        }
        // (a tune that can't be read changes nothing, so it waits for nothing)
        if dev.is_some() || !cfg.as_ref().is_ok_and(|c| tune::wait_for_amd(c, amd.contains(&false), first_start, tune::overdrive_off())) || nap(TICK) {
            break;
        }
    }
    // NVIDIA tuning is opt-in (alpha): without the switch its settings don't exist here
    if let Ok(c) = &mut cfg
        && !tune::nv_on(c)
    {
        c.retain(|k, _| !tune::NV_KEYS.contains(&k.as_str()));
    }
    if held_back && hold_lasts(&cfg, missing) {
        hold(&boot);
        if let Ok(c) = &mut cfg
            && tune::RISKY.iter().any(|k| c.contains_key(*k))
        {
            for k in tune::RISKY {
                c.remove(k);
            }
            st.safe_start = true;
            println!("a boot didn't end cleanly since the tune was last applied: starting without clock and voltage changes until it's applied again");
        }
    } else {
        let _ = fs::remove_file(HELD);
    }
    // a tune for another AMD card isn't applied to this one; it stays in the file, and the Tuning page asks. (After the
    // hold above, which goes on for when that card is back.)
    let other_card = matches!((&dev, &cfg), (Some(d), Ok(c)) if tune::amd_other_card(c, &tune::amd_id(d)));
    if other_card && let Ok(c) = &mut cfg {
        c.retain(|k, _| !tune::GPU_KEYS.contains(&k.as_str()));
    }
    let nv_pci = cfg.as_ref().ok().filter(|c| tune::nv_on(c)).and_then(|c| c.get("nv_pci")?.as_str().filter(|p| !p.is_empty()).map(String::from));
    match (&dev, &cfg) {
        (_, Err(e)) => st.errors.push(format!("{e}; nothing changed")), // keep whatever the hardware has
        // only a tune for an AMD card misses one: NVIDIA's has its own errors, and CPU and case-fan tunes need no card
        (None, Ok(c)) if tune::has_amd(c) => st.note_part("GPU", vec!["no AMD GPU with overdrive found".into()]),
        (Some(d), Ok(c)) if touches(Path::new(GPU_TUNED), tune::has_amd(c), &boot) => {
            st.note_part("GPU", tune::apply(d, c));
            if !tune::has_amd(c) {
                let _ = fs::remove_file(GPU_TUNED);
            }
            // just the short numeric settings: the file is the user's and could hold any text
            let brief: serde_json::Map<String, Value> = c.iter().filter(|(k, v)| k.len() <= 32 && (v.is_number() || v.is_boolean())).map(|(k, v)| (k.clone(), v.clone())).collect();
            println!("{} on {}: {}", if st.errors.is_empty() { "applied" } else { "applied with problems" }, d.display(), Value::Object(brief));
        }
        (_, Ok(_)) => {}
    }
    if other_card {
        st.note(format!("GPU: {}", tune::AMD_OTHER_CARD));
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
        println!("NVIDIA settings {} on {}", if errs.is_empty() { "applied" } else { "applied with problems" }, nv_pci.as_deref().unwrap_or_default());
        st.note_part("NVIDIA", errs);
    }
    if let Ok(c) = &cfg {
        if touches(Path::new(CPU_TUNED), tune::has_cpu(c), &boot) {
            st.note_part("CPU", tune::apply_cpu(root, c, &stock));
            if !tune::has_cpu(c) {
                let _ = fs::remove_file(CPU_TUNED);
            }
        }
        st.applied_at = tune::unix_now();
    }
    let mut cfg = cfg.unwrap_or_default();
    let has_cpu = tune::has_cpu(&cfg);
    st.guard = ((dev.is_some() && tune::has_amd(&cfg)) || has_cpu) && cfg.get("guard").and_then(Value::as_bool).unwrap_or(true);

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
    let modes_file = Path::new(FAN_MODES);
    let mut modes = saved_modes(modes_file);
    // (a restart of the PC resets the headers: from then on another program has it)
    if let Some(hw) = fan_hw.as_ref().filter(|_| !first_start) {
        fan_errs.extend(not_given_back(hw, &modes, &fans));
    }
    fan_errs.into_iter().for_each(|e| st.note(e));
    st.write(uid);
    let mut summary = st.summary();
    notify(&format!("READY=1\nSTATUS={summary}"));

    let cpu_t = tune::cpu_temp_input();
    let (mut gpus, mut nv_temps) = (Vec::new(), None::<nvml::Nvml>); // for the case fans
    let (mut restores, mut tick) = (Vec::<u64>::new(), 0u64);
    let mut tune_live = false; // the GPU has shown the saved clocks and voltage (those it took) this run
    let (mut gpu_refused, mut cpu_refused) = (Vec::new(), Vec::new()); // settings the hardware didn't take, see `reverted`
    if st.guard {
        gpu_refused = dev.as_deref().filter(|_| tune::has_amd(&cfg)).and_then(tune::read_awake).map(|s| tune::drift(&s, &cfg)).unwrap_or_default();
        cpu_refused = tune::cpu_drift(&tune::read_cpu(root), &cfg);
    }
    let mut nv_pct = None; // the speed the NVIDIA fans were last set to
    let mut nv_fan_fails = 0u32; // failed fan steps in a row
    let (rapl, mut energy) = (rapl(), None::<(f64, f64)>);
    let mut temps_seen = (false, false); // see `fan_temps`
    // read-only looks at the processor's own registers: core voltages and what's holding it back
    let msr = tune::msr_plan(&tune::rd("/proc/cpuinfo"));
    let cpus = tune::cpulist(tune::rd("/sys/devices/system/cpu/online").trim());
    while !nap(if tick == 0 { Duration::ZERO } else { TICK }) {
        tick += 1;
        if missing && tick % GUARD_EVERY == 0 && cfg_path.exists() {
            println!("the tune's file is there now: starting again to apply it");
            return true; // the marker stays, which says this wasn't a clean stop: a hold goes on
        }
        if let Some((path, range)) = &rapl {
            let now = tune::rd(path).trim().parse::<f64>().ok().map(|e| (e, boot_secs()));
            st.cpu_w = pass_watts(energy, now, *range);
            energy = now;
        }
        // shortcut: every core is asked every second, which wakes an idle one for a moment; ask only while the app
        // is open if laptops notice it in their idle power
        st.regs = tune::read_regs(root, msr, &cpus);

        // case fans: each header follows its rule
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
            let temps = fan_temps(&mut temps_seen, temp_c(cpu_t.as_ref()), g);
            match temps {
                None => st.note(TEMP_GONE.into()),
                Some(_) => st.errors.retain(|e| e != TEMP_GONE),
            }
            let (c, g) = temps.unwrap_or((f32::NAN, f32::NAN));
            st.fan_panic = fan_panic(c, g);
            st.gpu_c = Some(g).filter(|g| g.is_finite());
            for f in &mut fans {
                fan_step(f, (c, g), tick % GUARD_EVERY == 0, &mut modes, modes_file, &mut st);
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
            let state = dev.as_deref().filter(|_| tune::has_amd(&cfg)).and_then(tune::read_awake);
            if let Some(s) = &state
                && tune::hold_after_reset(&mut cfg, s, &gpu_refused, &mut tune_live)
            {
                hold(&boot); // until the tune is applied again, like a safe start
                st.safe_start = true;
                println!("tune guard: the GPU's clocks or voltage went back to stock, most likely in a GPU reset: leaving them at stock until the tune is applied again");
            }
            let gpu_drift = state.as_ref().map(|s| reverted(tune::drift(s, &cfg), &mut gpu_refused)).unwrap_or_default();
            let cpu_drift = if has_cpu { reverted(tune::cpu_drift(&tune::read_cpu(root), &cfg), &mut cpu_refused) } else { Vec::new() };
            if !gpu_drift.is_empty() || !cpu_drift.is_empty() {
                let drifted = [gpu_drift.as_slice(), cpu_drift.as_slice()].concat().join(", ");
                if gives_up(&mut restores, tune::unix_now()) {
                    st.guard_paused = true;
                    println!("tune guard paused: the tune keeps reverting ({drifted})");
                } else {
                    if let (false, Some(d)) = (gpu_drift.is_empty(), &dev) {
                        st.note_part("GPU", tune::apply(d, &cfg));
                    }
                    if !cpu_drift.is_empty() {
                        st.note_part("CPU", tune::apply_cpu(root, &cfg, &stock));
                    }
                    st.restores += 1;
                    st.last_restore = tune::unix_now();
                    restores.push(st.last_restore);
                    st.last_drift = drifted;
                    println!("tune guard: {} had reverted; re-applied", st.last_drift);
                }
            }
        }
        notify("WATCHDOG=1"); // a hung helper gets restarted, and ExecStopPost gives the fans back meanwhile
        st.write(uid); // every tick: it carries CPU power
        if st.summary() != summary {
            summary = st.summary();
            notify(&format!("STATUS={summary}"));
        }
    }
    give_back_fans(); // NVIDIA's too: a fixed speed must not outlast the curve
    let _ = fs::remove_file(MARKER); // a clean stop, so the next start isn't taken for a crash
    notify("STOPPING=1");
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use tune::FanRule;

    fn temp_dir(tag: &str) -> tune::TestDir {
        tune::TestDir::new(&format!("helper-{tag}"))
    }

    /// Header 2 of a fan controller: its speed (0-255) and who controls it.
    fn header(d: &Path, pwm: &str, enable: &str) {
        fs::write(d.join("pwm2"), pwm).unwrap();
        fs::write(d.join("pwm2_enable"), enable).unwrap();
    }

    fn read(d: &Path, name: &str) -> String {
        tune::rd(d.join(name)).trim().to_string()
    }

    fn fan(d: &Path, rule: FanRule) -> Fan {
        Fan { n: 2, pwm: d.join("pwm2"), rule, pct: None }
    }

    fn plain(p: &Path, mode: &str) -> std::io::Result<()> {
        fs::write(p, mode)
    }

    fn cfg(v: Value) -> tune::Cfg {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_wait_is_one_sleep_that_a_signal_ends() {
        // times this thread went to sleep
        let sleeps = || unsafe {
            let mut u: libc::rusage = std::mem::zeroed();
            libc::getrusage(libc::RUSAGE_THREAD, &mut u);
            u.ru_nvcsw
        };
        let (t, before) = (Instant::now(), sleeps());
        assert!(!nap(Duration::from_millis(600)));
        assert!(t.elapsed() >= Duration::from_millis(600));
        assert!(sleeps() - before <= 2, "woken {} times", sleeps() - before);
        // a stop signal ends it early, and later waits don't start
        unsafe { libc::signal(libc::SIGUSR1, on_signal as *const () as libc::sighandler_t) };
        let me = unsafe { libc::pthread_self() } as usize;
        let t = Instant::now();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            unsafe { libc::pthread_kill(me as libc::pthread_t, libc::SIGUSR1) }
        });
        assert!(nap(Duration::from_secs(30)) && nap(Duration::from_secs(30)));
        assert!(t.elapsed() < Duration::from_secs(20));
        assert_eq!(sender.join().unwrap(), 0);
        STOP.store(false, Ordering::Relaxed);
    }

    #[test]
    fn a_header_at_full_speed_goes_back_to_the_motherboard() {
        let d = temp_dir("full");
        let file = d.join("fan-modes");
        header(&d, "120", "5");
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(100)), saved_modes(&file), Status::default());
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str(), st.fans[&2]), ("255", "1", "2 5", 100));
        // the driver reads manual control at 255 back as 0. A service that starts again on it (it was killed) takes it
        // over without taking that for the motherboard's mode
        header(&d, "255", "0");
        let (mut f, mut modes) = (fan(&d, FanRule::Fixed(60)), saved_modes(&file));
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str()), ("153", "1", "2 5"));
        header(&d, "255", "0");
        give_back_case_fans(&d, &file, plain);
        assert_eq!((read(&d, "pwm2_enable").as_str(), file.exists()), ("5", false));
        // given back once: the header is another fan tool's now, also at later stops
        header(&d, "90", "1");
        give_back_case_fans(&d, &file, plain);
        assert_eq!(read(&d, "pwm2_enable"), "1");
        // a motherboard that runs a header at full speed itself gets that back
        header(&d, "255", "0");
        let (mut f, mut modes) = (fan(&d, FanRule::Fixed(30)), saved_modes(&file));
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str()), ("1", "2 0"));
        give_back_case_fans(&d, &file, plain);
        assert_eq!(read(&d, "pwm2_enable"), "0");
    }

    #[test]
    fn a_header_the_driver_wont_give_back_runs_at_full_speed() {
        let d = temp_dir("refused");
        let file = d.join("fan-modes");
        header(&d, "51", "1");
        fs::write(&file, "2 5\n3 2\n").unwrap();
        fs::write(d.join("pwm3_enable"), "1").unwrap();
        let refuses = |p: &Path, mode: &str| if mode == "5" { Err(std::io::ErrorKind::InvalidInput.into()) } else { fs::write(p, mode) };
        for _ in 0..2 {
            // the service itself, then ExecStopPost
            give_back_case_fans(&d, &file, refuses);
            assert_eq!((read(&d, "pwm2_enable").as_str(), read(&d, "pwm3_enable").as_str()), ("0", "2"));
            assert_eq!(read(&d, "fan-modes"), "2 5", "its mode stays saved, the other header is done");
        }
        // the next service says so, unless a rule has the fan now or it's back after all
        let modes = saved_modes(&file);
        let errs = not_given_back(&d, &modes, &[]);
        assert!(errs.len() == 1 && errs[0].starts_with(&format!("case fan 2: {}, so it stays at full speed", tune::FAN_NOT_BACK)), "{errs:?}");
        let st = Status { errors: errs, ..Default::default() };
        assert!(st.summary().ends_with("a case fan not back on motherboard"), "{}", st.summary());
        assert_eq!(not_given_back(&d, &modes, &[fan(&d, FanRule::Fixed(40))]), Vec::<String>::new());
        for (now, text) in [("1", Some("its last speed")), ("5", None), ("2", None)] {
            fs::write(d.join("pwm2_enable"), now).unwrap();
            assert_eq!(not_given_back(&d, &modes, &[]).first().map(|e| text.is_some_and(|t| e.contains(t))), text.map(|_| true), "{now}");
        }
        // a board that runs a header at full speed itself
        fs::write(d.join("pwm2_enable"), "0").unwrap();
        assert_eq!(not_given_back(&d, &[(2, "0".to_string())].into(), &[]), Vec::<String>::new());
    }

    #[test]
    fn saved_modes_survive_a_write_that_fails() {
        let d = temp_dir("modes");
        let file = d.join("fan-modes");
        fs::write(&file, "1 5\n").unwrap();
        fs::create_dir(d.join("fan-modes.tmp")).unwrap(); // stands in for a full disk
        header(&d, "120", "4");
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(40)), saved_modes(&file), Status::default());
        // the header isn't taken over without its mode on record; it's tried every second and said once
        for _ in 0..3 {
            fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
            assert_eq!((read(&d, "fan-modes").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "pwm2").as_str()), ("1 5", "4", "120"));
        }
        assert!(st.fans.is_empty() && st.errors.len() == 1 && st.errors[0].starts_with("case fan 2: "), "{:?}", st.errors);
        st.errors.push("case fan header 7 not found".into());
        fs::remove_dir(d.join("fan-modes.tmp")).unwrap();
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "fan-modes").as_str(), read(&d, "pwm2").as_str(), st.fans[&2]), ("1 5\n2 4", "102", 40));
        assert_eq!(st.errors, ["case fan header 7 not found"], "it works now");
        // a speed that can't be set isn't shown as the fan's speed
        fs::remove_file(d.join("pwm2")).unwrap();
        fs::create_dir(d.join("pwm2")).unwrap();
        f.rule = FanRule::Fixed(80);
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert!(st.fans.is_empty() && st.errors.len() == 2, "{:?}", st.errors);
        // junk in the file is left out
        fs::write(&file, "2 5\n12 5\nx\n3 99\n4\n0 1\n").unwrap();
        assert_eq!(saved_modes(&file), BTreeMap::from([(2, "5".to_string())]));
    }

    #[test]
    fn a_header_someone_else_had_set_by_hand_goes_back_at_full_speed() {
        let d = temp_dir("by-hand");
        let file = d.join("fan-modes");
        header(&d, "153", "1"); // manual already, and not Cinder's doing: there's no record of it
        fs::create_dir(d.join("fan-modes.tmp")).unwrap(); // stands in for a full disk
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(20)), saved_modes(&file), Status::default());
        for _ in 0..3 {
            fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
            assert_eq!((read(&d, "pwm2").as_str(), modes.len()), ("153", 0), "not taken over without a record");
        }
        fs::remove_dir(d.join("fan-modes.tmp")).unwrap();
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str()), ("51", "1", "2 0"));
        // it doesn't stay at Cinder's 20% with nobody watching the temperature
        give_back_case_fans(&d, &file, plain);
        assert_eq!((read(&d, "pwm2_enable").as_str(), file.exists()), ("0", false));
    }

    #[test]
    fn a_header_whose_mode_cant_be_read_isnt_taken_over_without_a_record() {
        let d = temp_dir("unread");
        let file = d.join("fan-modes");
        header(&d, "120", "");
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(20)), saved_modes(&file), Status::default());
        for _ in 0..3 {
            fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
            assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), file.exists(), st.errors.len()), ("120", "", false, 1));
        }
        header(&d, "120", "5");
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str(), st.errors.len()), ("51", "1", "2 5", 0));
        // with a record nothing is lost by going on, and a hot PC needs it
        header(&d, "51", "");
        fan_step(&mut f, (95.0, 40.0), true, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str()), ("255", "1", "2 5"));
        // a mode that can't be read isn't taken for the motherboard's own when the fan is given back
        header(&d, "51", "");
        give_back_case_fans(&d, &file, plain);
        assert_eq!((read(&d, "pwm2_enable").as_str(), file.exists()), ("5", false));
    }

    #[test]
    fn a_header_the_firmware_took_back_is_taken_over_again() {
        let d = temp_dir("resume");
        let file = d.join("fan-modes");
        header(&d, "120", "5");
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(60)), BTreeMap::new(), Status::default());
        let mut step = |check| fan_step(&mut f, (40.0, 40.0), check, &mut modes, &file, &mut st);
        step(false);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str()), ("153", "1"));
        // the PC slept, and the firmware set the chip up again: on its own curve, flat out, or at a fixed speed
        for (woke, pwm) in [("5", "255"), ("0", "255"), ("1", "51")] {
            header(&d, pwm, woke);
            step(false);
            assert_eq!(read(&d, "pwm2_enable"), woke, "not looked at every second");
            step(true);
            assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str()), ("153", "1", "2 5"));
        }
        // nothing to do while it's still ours: no write (a chip that drops the lowest bits shows that there was none)
        fs::write(d.join("pwm2"), "152").unwrap();
        step(true);
        assert_eq!(read(&d, "pwm2"), "152");
        // 0 is ours at full speed, and for a moment after it starts to slow down; 1 is at the speed Cinder set
        for (pct, pwm, mode, ours) in [
            (100, "255", "0", true),
            (97, "247", "0", true),
            (96, "245", "0", false),
            (100, "255", "1", true),
            (30, "77", "1", true),
            (30, "74", "1", true),
            (30, "73", "1", false),
            (30, "81", "1", false),
            (30, "", "1", false),
            (30, "77", "", false),
            (100, "255", "5", false),
        ] {
            header(&d, pwm, mode);
            assert_eq!(still_ours(&Fan { pct: Some(pct), ..fan(&d, FanRule::Fixed(pct)) }), ours, "{pct}% {pwm:?} {mode:?}");
        }
    }

    #[test]
    fn case_fan_speeds() {
        let d = temp_dir("speeds");
        let (nan, curve) = (f32::NAN, FanRule::Curve(tune::Src::Cpu, vec![[30, 20], [60, 80]]));
        // (rule, CPU, GPU, speed before) → %
        for (rule, c, g, prev, want) in [
            (&curve, 45.0, 40.0, None, 50),
            (&curve, 45.0, 40.0, Some(20), 50), // up at once
            (&curve, 30.0, 40.0, Some(80), 80 - tune::EASE_DOWN),
            (&curve, 30.0, 40.0, Some(21), 20),
            (&curve, nan, 40.0, None, 100), // the temperature it follows can't be read
            (&FanRule::Fixed(30), 89.9, 89.9, None, 30),
            (&FanRule::Fixed(30), 90.0, 40.0, Some(30), 100),
            (&FanRule::Fixed(30), 40.0, 90.0, Some(30), 100),
            (&FanRule::Fixed(30), nan, 40.0, None, 30),
            (&FanRule::Fixed(30), nan, nan, None, 100),
            (&FanRule::Fixed(30), 40.0, 40.0, Some(100), 100 - tune::EASE_DOWN),
        ] {
            assert_eq!(fan_want(rule, c, g, prev), want, "{rule:?} {c} {g} {prev:?}");
        }
        for (pct, duty) in [(0, "0"), (1, "3"), (50, "128"), (100, "255")] {
            header(&d, "77", "5");
            fan_step(&mut fan(&d, FanRule::Fixed(pct)), (40.0, 40.0), false, &mut BTreeMap::new(), &d.join("fan-modes"), &mut Status::default());
            assert_eq!(read(&d, "pwm2"), duty);
        }
    }

    #[test]
    fn nvidia_fans_stay_on_the_list_until_they_are_handed_back() {
        let d = temp_dir("nvidia");
        let note = d.join("nvidia-fans");
        fs::write(&note, "0000:01:00.0\n").unwrap();
        give_back_nv(&note, |_| false);
        assert!(note.exists(), "the next process tries again");
        give_back_nv(&note, |pci| pci == "0000:01:00.0");
        assert!(!note.exists());
        give_back_nv(&note, |_| panic!("no card of ours"));
    }

    #[test]
    fn processor_power_from_the_energy_counter() {
        let range = 262e9;
        assert_eq!(pass_watts(Some((1e6, 100.0)), Some((66.04e6, 101.0)), range), Some(65.0), "to 0.1 W");
        assert_eq!(pass_watts(Some((1e6, 100.0)), Some((66e6, 102.0)), range), Some(32.5));
        assert_eq!(pass_watts(Some((range - 5e6, 100.0)), Some((60e6, 101.0)), range), Some(65.0), "the counter started over");
        assert_eq!(pass_watts(Some((100e9, 100.0)), Some((5e6, 101.0)), range), None, "reset by a sleep, not a 162 kW processor");
        assert_eq!(pass_watts(None, Some((5e6, 100.0)), range), None, "the first reading");
        // the PC slept ten minutes between two passes and used 30 J: not 30 W, and no reading of now at all
        assert_eq!(pass_watts(Some((1e6, 100.0)), Some((31e6, 701.0)), range), None);
        // the counter stopped answering: no power, not the last figure for as long as the service runs
        assert_eq!(pass_watts(Some((1e6, 100.0)), None, range), None);
        let (a, b) = (boot_secs(), boot_secs());
        assert!(a > 0.0 && b >= a);
    }

    #[test]
    fn the_status_file_is_for_root_and_the_services_account_only() {
        use std::os::unix::fs::MetadataExt;
        let d = temp_dir("status");
        let (file, me) = (d.join("status.json"), tune::my_uid());
        let state = || {
            let m = fs::metadata(&file).unwrap();
            (m.mode() & 0o7777, m.uid(), read(&d, "status.json"))
        };
        replace_private(&file, r#"{"cpu_w":65.5}"#, me).unwrap();
        assert_eq!(state(), (0o400, me, r#"{"cpu_w":65.5}"#.to_string()), "no group, no others; its owner reads it");
        // the next second's takes its place, also past a half-written one that a killed run left
        fs::write(d.join("status.tmp"), "{\"cpu").unwrap();
        replace_private(&file, r#"{"cpu_w":null}"#, me).unwrap();
        assert_eq!(state(), (0o400, me, r#"{"cpu_w":null}"#.to_string()));
        assert!(!d.join("status.tmp").exists());
    }

    #[test]
    fn a_header_whose_speed_cant_be_set_goes_back_to_the_motherboard() {
        let d = temp_dir("unset");
        let file = d.join("fan-modes");
        header(&d, "120", "5");
        let (mut f, mut modes, mut st) = (fan(&d, FanRule::Fixed(40)), saved_modes(&file), Status::default());
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), st.fans[&2]), ("102", "1", 40));
        // the chip stops taking speeds (a folder stands in for its file): the fan isn't left under manual control
        // at the 40% it had, and Cinder tries again every second
        fs::remove_file(d.join("pwm2")).unwrap();
        fs::create_dir(d.join("pwm2")).unwrap();
        f.rule = FanRule::Fixed(80);
        for _ in 0..3 {
            fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
            assert_eq!((read(&d, "pwm2_enable").as_str(), read(&d, "fan-modes").as_str(), st.fans.len()), ("5", "2 5", 0));
        }
        assert!(st.errors.len() == 1 && st.errors[0].starts_with("case fan 2: Cinder couldn't set its speed and keeps trying; meanwhile the fan is back on the motherboard's control: "), "{:?}", st.errors);
        // it takes speeds again: taken over anew, and the problem is gone
        fs::remove_dir(d.join("pwm2")).unwrap();
        header(&d, "120", "5");
        fan_step(&mut f, (40.0, 40.0), false, &mut modes, &file, &mut st);
        assert_eq!((read(&d, "pwm2").as_str(), read(&d, "pwm2_enable").as_str(), st.fans[&2], st.errors.len()), ("204", "1", 80, 0));
        // a header that had a fixed speed before Cinder goes to full speed, as it does when the service stops; so
        // does one that won't take its mode back
        assert_eq!((hand_back(&f, &[(2, "0".to_string())].into()), read(&d, "pwm2_enable").as_str()), ("at full speed", "0"));
        assert_eq!((hand_back(&f, &BTreeMap::new()), read(&d, "pwm2_enable").as_str()), ("at full speed", "0"));
        fs::remove_file(d.join("pwm2_enable")).unwrap();
        fs::create_dir(d.join("pwm2_enable")).unwrap();
        assert_eq!(hand_back(&f, &modes), "at its last speed");
    }

    #[test]
    fn a_fixed_speed_doesnt_outlast_a_temperature_that_went_missing() {
        let (nan, fixed) = (f32::NAN, FanRule::Fixed(30));
        let mut seen = (false, false);
        let mut speed = |cpu: f32, gpu: f32| {
            let (c, g) = fan_temps(&mut seen, cpu, gpu).unwrap_or((nan, nan));
            fan_want(&fixed, c, g, None)
        };
        // a PC whose processor has never given a temperature: a fixed speed runs as it always did
        assert_eq!([speed(nan, 40.0), speed(nan, 40.0)], [30, 30]);
        // it gives one, then that is gone: a graphics card that reads fine, or sleeps (0), says nothing about the
        // processor, and nothing else would lift the fixed speed
        assert_eq!([speed(50.0, 40.0), speed(nan, 40.0), speed(nan, 0.0)], [30, 100, 100]);
        assert_eq!([speed(50.0, nan), speed(50.0, 0.0)], [100, 30], "the same for the card's; then both are back");
        // a card asleep since the start that can't be read for a moment as it wakes was never read: nothing went missing
        let mut seen = (false, false);
        assert_eq!([(50.0, 0.0), (50.0, nan), (50.0, 45.0)].map(|(c, g)| fan_temps(&mut seen, c, g).is_some()), [true; 3]);
        assert!(fan_temps(&mut seen, 50.0, nan).is_none());
        // a reading of 0 °C isn't one: the sensor stopped answering
        let d = temp_dir("cpu-temp");
        let input = d.join("temp1_input");
        for (text, c) in [("45000\n", Some(45.0)), ("0\n", None), ("-1000\n", None), ("", None)] {
            fs::write(&input, text).unwrap();
            assert_eq!(Some(temp_c(Some(&input))).filter(|c| !c.is_nan()), c, "{text:?}");
        }
        assert!(temp_c(None).is_nan());
    }

    #[test]
    fn the_processors_stock_settings_are_read_once_a_boot() {
        let d = temp_dir("stock");
        let (file, boost) = (d.join("cpu-stock.json"), d.join("sys/devices/system/cpu/cpufreq/boost"));
        for (rel, text) in [("cpufreq/boost", "1"), ("online", "0"), ("cpu0/cpufreq/cpuinfo_min_freq", "400000"), ("cpu0/cpufreq/cpuinfo_max_freq", "5000000"), ("cpu0/cpufreq/energy_performance_preference", "balance_performance")] {
            let p = d.join("sys/devices/system/cpu").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        let stock = |boot: &str| cpu_stock(&d, &file, boot);
        let first = stock("boot-1");
        assert_eq!((first.turbo, first.epp.as_deref(), first.tops.as_slice()), (Some(true), Some("balance_performance"), &[5000][..]));
        // Cinder's own changes aren't the BIOS's, and the next boot starts over
        fs::write(&boost, "0").unwrap();
        assert_eq!(stock("boot-1"), first);
        assert_eq!(stock("boot-2").turbo, Some(false));
        // a record from before the boost switch and the top clocks is completed
        fs::write(&boost, "1").unwrap();
        fs::write(&file, r#"{"boot": "boot-2", "pl1_uw": 125000000, "epp": "power"}"#).unwrap();
        let done = tune::CpuStock { pl1_uw: Some(125_000_000), epp: Some("power".into()), ..first };
        assert_eq!(stock("boot-2"), done);
        assert_eq!(tune::CpuStock::from_json(&serde_json::from_str(&tune::rd(&file)).unwrap()), done);
    }

    #[test]
    fn a_part_without_settings_is_left_to_other_programs() {
        let d = temp_dir("touches");
        let file = d.join("gpu-tuned");
        assert!(!touches(&file, false, "boot-1"), "case fans only: LACT's settings stay");
        assert!(touches(&file, true, "boot-1"));
        assert!(touches(&file, false, "boot-1"), "the last setting was removed: back to stock");
        assert!(!touches(&file, false, "boot-2"), "a restart did that");
        // the service removes it once the part is back at stock
        fs::remove_file(&file).unwrap();
        assert!(!touches(&file, false, "boot-1"));
    }

    #[test]
    fn a_hold_outlasts_a_tune_that_cant_be_seen() {
        let risky = cfg(json!({"sclk_max": 2800}));
        assert!(hold_lasts(&Ok(risky), false));
        assert!(hold_lasts(&Err("tune settings can't be opened".into()), false));
        assert!(hold_lasts(&Ok(tune::Cfg::new()), true), "the home folder is still locked");
        assert!(!hold_lasts(&Ok(tune::Cfg::new()), false) && !hold_lasts(&Ok(cfg(json!({"power_w": 300}))), false));
    }

    #[test]
    fn the_guard_leaves_what_the_hardware_refused() {
        // a power limit the BIOS locked: the value written doesn't read back. Boost works
        let d = temp_dir("refused-limit");
        for (rel, text) in [("sys/class/powercap/intel-rapl:0/name", "package-0"), ("sys/class/powercap/intel-rapl:0/constraint_1_power_limit_uw", "253000000"), ("sys/devices/system/cpu/cpufreq/boost", "1"), ("sys/devices/system/cpu/online", "0")] {
            fs::create_dir_all(d.join(rel).parent().unwrap()).unwrap();
            fs::write(d.join(rel), text).unwrap();
        }
        std::os::unix::fs::symlink("/dev/null", d.join("sys/class/powercap/intel-rapl:0/constraint_0_power_limit_uw")).unwrap();
        let tuned = cfg(json!({"cpu_pl1_w": 95, "cpu_pl2_w": 120, "cpu_turbo": false}));
        assert_eq!(tune::apply_cpu(&d, &tuned, &tune::CpuStock::default()).len(), 1, "said once, when it's applied");
        let missing = || tune::cpu_drift(&tune::read_cpu(&d), &tuned);
        let mut refused = missing();
        assert_eq!(refused, ["sustained power limit (PL1)"]);
        assert!(reverted(missing(), &mut refused).is_empty() && reverted(missing(), &mut refused).is_empty());
        // the PC slept and boost is back on: that's put back, without the limit
        fs::write(d.join("sys/devices/system/cpu/cpufreq/boost"), "1").unwrap();
        assert_eq!(reverted(missing(), &mut refused), ["turbo"]);
        // and so is the other power limit, which this BIOS leaves open
        fs::write(d.join("sys/devices/system/cpu/cpufreq/boost"), "0").unwrap();
        fs::write(d.join("sys/class/powercap/intel-rapl:0/constraint_1_power_limit_uw"), "253000000").unwrap();
        assert_eq!(reverted(missing(), &mut refused), ["boost power limit (PL2)"]);
        // a clock limit that only showed a moment after it was set is guarded from then on
        let mut refused = vec!["CPU clocks", "sustained power limit (PL1)"];
        assert!(reverted(vec!["sustained power limit (PL1)"], &mut refused).is_empty());
        assert_eq!(reverted(vec!["CPU clocks", "sustained power limit (PL1)"], &mut refused), ["CPU clocks"]);
    }

    #[test]
    fn a_tune_saved_for_built_in_graphics_is_left_out() {
        let d = temp_dir("apu");
        let add = |pci: &str, vendor: &str, metrics: Option<u8>| {
            let dev = d.join("sys/bus/pci/devices").join(pci);
            fs::create_dir_all(&dev).unwrap();
            fs::write(dev.join("vendor"), vendor).unwrap();
            fs::write(dev.join("class"), "0x030000\n").unwrap();
            if let Some(format) = metrics {
                fs::write(dev.join("gpu_metrics"), [0, 1, format, 1]).unwrap();
            }
        };
        let old = cfg(json!({"power_w": 15, "profile": 1, "cpu_turbo": false}));
        let left = |tuned: &tune::Cfg| {
            let mut c = tuned.clone();
            drop_apu_tune(&mut c, &amd_graphics(&d));
            c.len()
        };
        add("0000:01:00.0", "0x10de\n", None);
        assert_eq!((amd_graphics(&d), left(&old)), (vec![], 3), "no AMD graphics here: the card is missed");
        add("0000:04:00.0", "0x1002\n", None);
        assert_eq!((amd_graphics(&d), left(&old)), (vec![false], 3), "its driver hasn't loaded: it could be a card");
        add("0000:04:00.0", "0x1002\n", Some(2));
        assert_eq!((amd_graphics(&d), left(&old)), (vec![true], 1));
        // a tune that names its card is missed when the card is gone (an eGPU left at home)
        let mut named = old.clone();
        named.insert("amd_id".into(), json!("1002744c:1da2e471"));
        assert_eq!(left(&named), 4);
        add("0000:03:00.0", "0x1002\n", Some(1));
        assert_eq!(left(&old), 3, "the card beside it is what's tuned");
    }

    #[test]
    fn the_guard_counts_restores_in_real_time() {
        let now = 1_800_000_000;
        let mut hourly: Vec<u64> = (1..=5).map(|h| now - h * 3600).collect(); // one each time the PC woke for a minute
        assert!(!gives_up(&mut hourly, now) && hourly.is_empty());
        assert!(gives_up(&mut (0..5).map(|n| now - n * 10).collect(), now));
        assert!(!gives_up(&mut (0..4).map(|n| now - n * 10).collect(), now));
    }

    #[test]
    fn a_problem_is_listed_once_and_until_its_part_is_set_again() {
        let mut st = Status::default();
        st.note_part("GPU", vec!["a".into()]);
        st.note_part("CPU", vec!["b".into(), "b".into()]);
        st.note("case fan header 3 not found".into());
        assert_eq!(st.errors, ["GPU: a", "CPU: b", "case fan header 3 not found"]);
        st.note_part("GPU", vec![]);
        st.note_part("CPU", vec!["c".into()]);
        assert_eq!(st.errors, ["case fan header 3 not found", "CPU: c"]);
    }
}
