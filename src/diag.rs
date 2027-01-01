//! Logs, crash files, safe mode, `--self-test` and the test report. Nothing here is ever uploaded: the report is a
//! zip on the Desktop that the tester sends on themselves.

use crate::sampler::{Info, Sample, Sensor, m, stamp};
use crate::settings;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const LOG_MAX: u64 = 512 * 1024;

/// Appends a timestamped line to cinder.log, keeping one older file (cinder.log.1).
pub fn log(msg: &str) {
    static LOCK: Mutex<()> = Mutex::new(());
    let _g = LOCK.lock();
    let dir = settings::log_dir();
    let path = dir.join("cinder.log");
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = fs::rename(&path, dir.join("cinder.log.1"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {msg}", stamp(false));
        // a PC that is reset right after would lose the lines that say why. On a thread: the window may be waiting on this one
        let _ = std::thread::Builder::new().spawn(move || f.sync_data());
    }
}

/// The run before this one wrote no last word: Cinder crashed or was ended, or the PC went down. Asked before this
/// start is logged.
pub fn cut_short() -> bool {
    fs::read(settings::log_dir().join("cinder.log")).is_ok_and(|b| ended_open(&String::from_utf8_lossy(&b)))
}

fn ended_open(log: &str) -> bool {
    let last = log.lines().rev().take_while(|l| !l.contains(" starting")).collect::<Vec<_>>();
    let started = last.len() < log.lines().count();
    started && !last.iter().any(|l| [" closing", " crashed: ", "couldn't open the window", "desktop session ended", "closed on an error"].iter().any(|end| l.contains(end)))
}

/// Logs the saved tune, if it can be read.
pub fn log_tune() {
    if let Ok(tune) = crate::tune::load_config(&settings::tune_path(), None) {
        log(&tune_line(&tune));
    }
}

/// The saved tune's numbers for the log: which clocks and limits the PC was to run with when something went wrong. Numbers
/// only: the card's ID and anything typed is text.
fn tune_line(tune: &serde_json::Map<String, serde_json::Value>) -> String {
    let set: Vec<String> = tune.iter().filter(|(_, v)| v.is_number()).map(|(k, v)| format!("{k} {v}")).collect();
    format!("saved tune: {}", if set.is_empty() { "no numbers set".into() } else { set.join(", ") })
}

/// Every panic writes crash-<time>.txt next to the log (the release build aborts right after, so this is the record).
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let text = format!(
            "{} crashed\nSystem: {} {}\nThread: {thread}\n{info}\n\nBacktrace:\n{}\n",
            crate::NAME,
            std::env::consts::OS,
            std::env::consts::ARCH,
            backtrace()
        );
        let dir = settings::log_dir();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(format!("crash-{}.txt", stamp(true))), scrub(&text));
        log(&format!("crashed: {}", info.to_string().replace('\n', " ")));
        default(info);
    }));
}

/// Windows: the function names are in cinder.pdb (attached to each release), not in the program, so frames are given as
/// addresses, with where the program starts in memory: the difference is what a symbolizer looks up in that file.
fn backtrace() -> String {
    let trace = std::backtrace::Backtrace::force_capture();
    #[cfg(windows)]
    // SAFETY: null asks for this program's own module, which stays loaded
    return format!("{trace:#}\ncinder.exe starts at {:p}", unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) });
    #[cfg(not(windows))]
    trace.to_string()
}

// ---- safe mode ----

// (both in Cinder's settings folder, `dir`)
fn sticky(dir: &Path) -> PathBuf {
    dir.join("safe-mode")
}

fn marker(dir: &Path) -> PathBuf {
    dir.join("starting")
}

/// Whether this launch uses safe mode, and why. A start that never got a few seconds past its first frame (a crash or hang
/// in the graphics driver) leaves its marker behind, which turns safe mode on until the user tries normal mode again.
pub fn safe_mode() -> Option<&'static str> {
    safe_mode_in(&settings::config_dir())
}

fn safe_mode_in(dir: &Path) -> Option<&'static str> {
    let why = if sticky(dir).exists() {
        Some("Safe mode is on.")
    } else if marker(dir).exists() {
        let _ = settings::save_atomic(&sticky(dir), b"");
        log("the last start didn't finish: safe mode on");
        Some("Cinder didn't start properly last time, so it's in safe mode.")
    } else {
        None
    };
    let _ = settings::save_atomic(&marker(dir), b"");
    why
}

/// Cinder ran on for a few seconds after its first frame (or closed normally): the start worked.
pub fn started_ok() {
    started_ok_in(&settings::config_dir());
}

fn started_ok_in(dir: &Path) {
    let _ = fs::remove_file(marker(dir));
}

pub fn safe_on() -> bool {
    sticky(&settings::config_dir()).exists()
}

/// Safe mode on or off for the next start.
pub fn set_safe(on: bool) {
    set_safe_in(&settings::config_dir(), on);
}

fn set_safe_in(dir: &Path, on: bool) {
    let _ = if on { settings::save_atomic(&sticky(dir), b"") } else { fs::remove_file(sticky(dir)) };
}

// ---- self-test ----

struct Checks {
    ok: bool,
    text: String,
}

impl Checks {
    fn check(&mut self, pass: bool, what: impl AsRef<str>) {
        self.ok &= pass;
        self.text += &format!("{} {}\n", if pass { "PASS" } else { "FAIL" }, what.as_ref());
    }

    fn info(&mut self, what: impl AsRef<str>) {
        self.text += &format!("INFO {}\n", what.as_ref());
    }

    /// A reading that's either missing (fine: not every PC has it) or within `range`.
    fn reading(&mut self, s: &Sample, idx: usize, range: (f32, f32)) {
        let (v, name) = (s.v[idx], m::NAMES[idx]);
        if v.is_finite() {
            self.check((range.0..=range.1).contains(&v), format!("{name} = {v:.1}"));
        } else {
            self.info(format!("{name} not available"));
        }
    }
}

/// `--self-test`: finds the hardware, takes three samples a moment apart and checks they make sense. Missing
/// readings are listed, not failed: what a PC exposes varies. Also checks Cinder can write its folders. `gpu`: the
/// graphics card to check, by its PCI address (else the one Cinder shows when none was picked).
pub fn self_test(gpu: Option<&str>, safe: bool) -> (bool, String) {
    let mut c = Checks { ok: true, text: format!("{} self-test, {}\n", crate::NAME, stamp(false)) };
    let t0 = Instant::now();
    let (mut sampler, info) = crate::sys::Sampler::new(gpu, safe);
    let took = t0.elapsed();
    c.check(took < Duration::from_secs(10), format!("hardware found in {} ms", took.as_millis()));
    c.info(format!("system: {} · {}", info.os, info.kernel));
    c.check(!info.cpu_name.is_empty(), format!("processor: {} · {}", info.cpu_name, info.cpu_cores));
    c.info(format!("graphics: {}", [&info.gpu_name, &info.gpu_driver, &info.gpu_ids].iter().filter(|s| !s.is_empty()).map(|s| s.as_str()).collect::<Vec<_>>().join(" · ")));
    for (key, name) in &info.gpus {
        c.info(format!("graphics card {key}: {name}"));
    }
    for why in &info.missing {
        c.info(format!("missing: {why}"));
    }
    // read-only: which controls AMD's driver offers, so a tester can check without changing anything
    #[cfg(windows)]
    c.info(format!("AMD tuning: {}", if safe { "skipped in safe mode".into() } else { crate::sys::adlx::describe() }));
    #[cfg(windows)]
    c.info(format!("hardware service: {}", hw_line(&crate::hw::setup::found(), crate::tune::unix_now(), safe)));
    let cpu_w = || crate::sampler::helper_cpu_w(crate::sampler::helper_status().as_ref());
    let mut s = sampler.sample(true, cpu_w());
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(500));
        s = sampler.sample(true, cpu_w());
    }
    c.check(!s.cores.is_empty(), format!("{} logical processors", s.threads()));
    c.reading(&s, m::CPU_USE, (0.0, 100.0));
    c.check(s.v[m::CPU_USE].is_finite(), "processor usage is measured");
    c.check(s.ram_total_gb > 0.0 && (0.0..=s.ram_total_gb).contains(&s.v[m::RAM]), format!("memory {:.1} of {:.1} GB in use", s.v[m::RAM], s.ram_total_gb));
    for idx in [m::CPU_TEMP, m::CPU_HOT, m::GPU_EDGE, m::GPU_HOT, m::GPU_MEMT] {
        c.reading(&s, idx, (-20.0, 150.0));
    }
    for idx in [m::CPU_W, m::GPU_W, m::TOTAL_W] {
        c.reading(&s, idx, (0.0, 2000.0));
    }
    c.reading(&s, m::CPU_MHZ, (100.0, 10000.0));
    c.reading(&s, m::GPU_USE, (0.0, 100.0));
    c.reading(&s, m::GPU_SCLK, (0.0, 10000.0));
    let mut sensors = sampler.sensors();
    sampler.refresh_sensors(&mut sensors);
    c.info(format!("{} sensors, {} with a reading", sensors.len(), sensors.iter().filter(|x| x.value.is_finite()).count()));
    // the Overview's Disk and Network cards: models and rates only (no serials, names or addresses)
    for (i, d) in info.disks.iter().enumerate() {
        let io = s.disk_io.get(i).filter(|io| io.iter().all(|x| x.is_finite())).map_or("no rates".into(), |[r, w]| format!("{r:.1} / {w:.1} MB/s"));
        let t = s.disk_temps.get(i).copied().filter(|t| t.is_finite()).map_or("no temperature".into(), |t| format!("{t:.0} °C"));
        c.info(format!("drive {}: {} · {:.0} GB · {io} · {t}", d.name, d.model, d.size_gb));
    }
    for a in crate::sys::net_adapters() {
        let link = if a.up { a.link_mbps.map_or("connected".into(), crate::net::link_speed) } else { "not connected".into() };
        c.info(format!("adapter: {} · {} · {link}", if a.wifi { "Wi-Fi" } else { "Ethernet" }, a.model));
    }
    let procs = crate::procs::ProcSampler::new().sample();
    c.check(!procs.is_empty(), format!("{} processes listed", procs.len()));
    let displays = crate::sys::displays();
    if displays.is_empty() {
        c.info("display: none found");
    }
    for d in displays {
        c.info(format!("display: {}{}", d.line(), if d.edid.is_some() { "" } else { " (no EDID)" }));
    }
    for (what, dir) in [("settings", settings::config_dir()), ("log", settings::log_dir())] {
        let probe = dir.join(".write-test");
        let ok = fs::create_dir_all(&dir).and_then(|_| fs::write(&probe, b"ok")).and_then(|_| fs::remove_file(&probe)).is_ok();
        c.check(ok, format!("{what} folder is writable"));
    }
    c.text += &format!("Result: {}\n", if c.ok { "PASS" } else { "FAIL" });
    let _ = fs::create_dir_all(settings::log_dir());
    let _ = fs::write(settings::log_dir().join("self-test.txt"), &c.text);
    (c.ok, c.text)
}

// ---- test report ----

/// What the test report describes besides what it measures itself.
pub struct ReportInput {
    pub info: Info,
    pub now: Sample,
    pub sensors: Vec<Sensor>,
    pub renderer: String,
    pub safe: Option<String>,
    /// What the user wrote in Report a bug.
    pub description: Option<String>,
    /// What the Health page and the benchmark hold, in counts (`counts`).
    pub counts: String,
    /// What the system's logs hold; the names of programs are left out here.
    pub crashes: crate::crashes::Crashes,
    /// `battery::report`: no serial number.
    pub battery: Vec<String>,
    pub netmon: std::sync::Arc<crate::netmon::NetMon>,
}

/// The report's first lines: what a reader needs to know before anything else. Only what is known, and what isn't by name.
fn summary(info: &Info, crashes: &crate::crashes::Crashes, now: u64) -> String {
    use crate::crashes::{Kind, Severity};
    let mut r = format!("Summary\n  This PC: {} · {} · {}\n", info.cpu_name, info.gpu_name, info.os);
    if crashes.read_at == 0 {
        return r + "  Crashes and errors: the system's logs haven't been read yet\n";
    }
    let mut kinds = std::collections::BTreeMap::<Kind, u32>::new();
    let recent: Vec<_> = crashes.events.iter().filter(|e| now.saturating_sub(e.last / 1000) <= 30 * 86400).collect();
    recent.iter().for_each(|e| *kinds.entry(e.kind).or_default() += e.count);
    let list = kinds.iter().map(|(k, n)| format!("{n} {}{}", k.name(), if *n == 1 { "" } else if *k == Kind::Program { "es" } else { "s" })).collect::<Vec<_>>().join(", ");
    r += &format!("  Crashes and errors in the last 30 days: {}\n", if list.is_empty() { "none in the logs that could be read" } else { &list });
    if crashes.cleared > 0 {
        r += &format!("  The list was cleared on {}: nothing from before is in it\n", utc(crashes.cleared));
    }
    for e in recent.iter().filter(|e| e.severity == Severity::Critical).take(5) {
        r += &format!("  Critical, {}: {}{} ({}, confidence {})\n", utc(e.last / 1000), e.title, if e.code.is_empty() { String::new() } else { format!(" [{}]", e.code) }, e.part.name(), e.confidence.name().to_lowercase());
    }
    for s in &crashes.sources {
        if let Some((state, _)) = s.gap.words() {
            r += &format!("  Not known: {} ({})\n", s.name, state.to_lowercase());
        }
    }
    r
}

/// "2026-12-29 14:03 UTC".
pub fn utc(unix: u64) -> String {
    let ((y, m, d), s) = (crate::history::date_of((unix / 86400) as i64), unix % 86400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", s / 3600, s % 3600 / 60)
}

/// The crashes and errors as the report's text has them: a program is never named, and a module only when it is a
/// driver's or the system's own.
fn crash_lines(crashes: &crate::crashes::Crashes) -> String {
    let mut r = String::from("Crashes and errors in the system's logs (a category is a guess with the reason beside it, not a cause):\n");
    for s in &crashes.sources {
        r += &format!("  {}: {}{}\n", s.name, s.gap.words().map_or("read".to_string(), |(state, why)| format!("{state}. {why}")), if s.full { ", the newest entries only" } else { "" });
    }
    for e in &crashes.events {
        r += &format!("  {} · {:?} · {}{}{}\n", utc(e.last / 1000), e.severity, e.title, if e.code.is_empty() { String::new() } else { format!(" [{}]", e.code) }, if e.count > 1 { format!(" · {} times since {}", e.count, utc(e.at / 1000)) } else { String::new() });
        r += &format!("    {}, confidence {}: {}\n", e.part.name(), e.confidence.name().to_lowercase(), e.why);
        let module = Some(&e.module).filter(|m| !m.is_empty()).map(|m| if crate::crashes::known_module(m) { m.as_str() } else { "<name>" });
        let down = e.down.map(|d| format!("after {}", utc(d / 1000)));
        let program = (!e.program.is_empty()).then_some("<name>");
        for (name, value) in [("The PC went down", down.as_deref()), ("Program", program), ("In the file", module)].into_iter().filter_map(|(n, v)| Some((n, v?))).chain(e.facts.iter().map(|f| (f.0.as_str(), f.1.as_str()))) {
            r += &format!("    {name}: {value}\n");
        }
    }
    r
}

/// The drives' and the memory's health and the saved benchmark runs as the report's text has them: counts only, no
/// drive is named.
pub fn counts(health: &crate::health::Health, bench_runs: usize) -> String {
    use crate::health::Verdict::{Attention, Critical, Good, Unknown};
    if health.read_at == 0 {
        return format!("  drive and memory health: not read yet\n  saved benchmark runs: {bench_runs}\n");
    }
    let n = |v| health.drives.iter().filter(|d| d.verdict == v).count();
    let read = health.drives.iter().filter(|d| d.reading.at != 0).count();
    let drives = format!("{read} of {} drives read · {} good, {} attention, {} critical, {} unknown", health.drives.len(), n(Good), n(Attention), n(Critical), n(Unknown));
    format!("  drive health: {drives}\n  memory health: {}\n  saved benchmark runs: {bench_runs}\n", format!("{:?}", health.memory.verdict()).to_lowercase())
}

/// The drive activity history in counts: how many monthly files and how big they are together. The files stay out.
fn storage_counts(dir: &Path) -> String {
    let sizes: Vec<u64> = fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("storage-")).filter_map(|e| e.metadata().ok()).map(|m| m.len()).collect();
    format!("  drive activity history: {} monthly files, {} KB\n", sizes.len(), sizes.iter().sum::<u64>().div_ceil(1024))
}

/// The files Cinder keeps that go in the report, under the name each has there. Nothing else it keeps does: the
/// drive activity history (storage/), the game library (games.json) and the game sessions (game-sessions*.json,
/// sessions/) name programs, games and folders, and the drive keys' salt and the benchmark's marker are no one's to
/// read.
fn kept() -> [(&'static str, PathBuf); 7] {
    [
        ("settings.json", settings::Settings::path()),
        ("tune.json", settings::tune_path()),
        ("helper-status.json", PathBuf::from(crate::tune::STATUS_FILE)),
        ("thermal-history.json", settings::history_path()),
        ("stress-results.json", settings::stress_path()),
        ("drive-health.json", settings::health_path()),
        ("benchmark-results.json", settings::bench_path()),
    ]
}

/// Windows' hardware service in one line, for the self-test and the report: its state in the words Settings uses,
/// with PawnIO's version and the service's where they are known and the service's first error where it has one.
/// `safe`: Cinder is in safe mode.
#[cfg(any(windows, test))]
fn hw_line(found: &crate::hw::setup::Found, now: u64, safe: bool) -> String {
    let (title, body) = crate::pages::prefs::hw_words(&crate::hw::setup::state(found, now), found, found.status.as_ref().filter(|st| st.live(now)), safe);
    format!("{title}. {body}")
}

/// What Windows' hardware service left for the report: its last status document, however old (every error it has is
/// in there), and its own log with the one before it, from its folder `dir`. They are the service's words, written as
/// SYSTEM from its own program, and in the log the elevated set-up's when it failed (the call and Windows' error
/// code, nothing else): they hold no path of any account's, and like every file of the report they lose this
/// account's and this PC's names on the way into the zip.
#[cfg(any(windows, test))]
fn hw_files(found: &crate::hw::setup::Found, dir: Option<&Path>) -> Vec<(String, Vec<u8>)> {
    let status = found.status.as_ref().and_then(|st| serde_json::to_vec_pretty(st).ok()).map(|b| ("hardware-status.json".to_string(), b));
    // (the service keeps its log short: a file this big isn't it)
    let log = |name: &str| Some((format!("hardware-{name}"), fs::read(dir?.join(name)).ok().filter(|b| b.len() <= 1 << 20)?));
    status.into_iter().chain(["service.log", "service.old.log"].into_iter().filter_map(log)).collect()
}

/// A kept file as it goes in the report.
fn cleaned(name: &str, b: Vec<u8>) -> Vec<u8> {
    match name {
        "settings.json" => without_names(&b),
        "thermal-history.json" => without_key(&b, "activity"), // the games that were running
        "stress-results.json" => without_key(&b, "label"),     // profile names the user typed
        // the drives' keys, and the piece of the boot's id the memory's error tally is filed under
        "drive-health.json" => without_key(&without_key(&b, "drive"), "epoch"),
        "benchmark-results.json" => without_key(&b, "drive"),
        "nvidia-status.json" => without_key(&b, "tune"), // its path names the Windows account that set the task up
        _ => b,
    }
}

/// Builds Cinder-test-report-<time>.zip on the Desktop (or in the home folder; beside the log if it can't be saved
/// there) and returns its path: the test report, and what the Health page saves as a diagnostic report. Everything in it
/// goes through `scrub`.
pub fn test_report(input: ReportInput) -> Result<PathBuf, String> {
    let ReportInput { info, now, sensors, renderer, safe, description, counts, crashes, battery, netmon } = input;
    let (_, selftest) = self_test(Some(&info.gpu_key), safe.is_some());
    let mut r = format!("{} test report, {}\n\n", crate::NAME, stamp(false));
    r += &summary(&info, &crashes, crate::tune::unix_now());
    r += &format!("\nSystem: {} · {}\nProcessor: {} · {}\nBoard: {} · BIOS {}\n", info.os, info.kernel, info.cpu_name, info.cpu_cores, info.board, info.bios);
    r += &format!("Graphics: {} ({}) · driver {} · {}\n", info.gpu_name, info.gpu_vendor, info.gpu_driver, info.gpu_ids);
    for (key, name) in &info.gpus {
        r += &format!("  card {key}: {name}{}\n", if *key == info.gpu_key { " (shown)" } else { "" });
    }
    if let Some(desktop) = crate::pages::system::desktop() {
        r += &format!("Desktop: {desktop}\n");
    }
    r += &format!("Drawing with: {renderer}\nSafe mode: {}\n", safe.as_deref().unwrap_or("off"));
    #[cfg(windows)]
    let hw = crate::hw::setup::found();
    #[cfg(windows)]
    {
        r += &format!("Hardware service: {}\n", hw_line(&hw, crate::tune::unix_now(), safe.is_some()));
    }
    r += "\n";
    r += &format!("Kept on this PC, in counts only:\n{counts}{}", storage_counts(&settings::storage_dir()));
    r += "  (not in this report: the drive activity history, the battery history, the network history, the game library, the game sessions and the names of programs that crashed; drives are not identified in drive-health.json and benchmark-results.json)\n\n";
    r += &crash_lines(&crashes);
    r += "\nDrivers:\n";
    for line in crate::sys::crashes::drivers() {
        r += &format!("  {line}\n");
    }
    for (what, lines) in [("Battery", &battery), ("Network", &crate::netmon::report(&netmon))].into_iter().filter(|w| !w.1.is_empty()) {
        r += &format!("\n{what}:\n");
        lines.iter().for_each(|l| r += &format!("  {l}\n"));
    }
    r += "\nMissing:\n";
    for why in &info.missing {
        r += &format!("  {why}\n");
    }
    r += &format!("\n{selftest}\nReadings now:\n");
    for (name, v) in m::NAMES.iter().zip(now.v) {
        r += &format!("  {name}: {}\n", if v.is_finite() { format!("{v:.1}") } else { "-".into() });
    }
    r += &format!("  power parts: {:?}\n  GPU limit: {:?} · asleep: {}\n", now.power_parts, now.gpu_limit, now.gpu_asleep);
    // what each part can report about being held back (nothing = this PC doesn't say), and what it reports now
    for (part, thr, note) in [("CPU", now.cpu_thr, &info.throttle_notes[0]), ("GPU", now.gpu_thr, &info.throttle_notes[1])] {
        r += &format!("  {part} throttle: can report [{}] · now [{}] · {note}\n", crate::sampler::why::text(thr.can), crate::sampler::why::text(thr.now));
    }
    r += &format!("  CPU thermal throttle count: {:?} ms\n\nSensors ({}):\n", now.cpu_throttle_ms, sensors.len());
    for s in &sensors {
        r += &format!("  {} · {}: {:.2} {} (low {:.2}, high {:.2})\n", s.chip, s.label, s.value, s.unit, s.min, s.max);
    }

    let mut files: Vec<(String, Vec<u8>)> = vec![("report.txt".into(), r.into_bytes())];
    if let Some(d) = &description {
        files.insert(0, ("bug.txt".into(), format!("What went wrong:\n\n{d}\n").into_bytes()));
    }
    let logs = settings::log_dir();
    for name in ["cinder.log", "cinder.log.1"] {
        if let Ok(b) = fs::read(logs.join(name)) {
            files.push((name.into(), b));
        }
    }
    let mut crashes: Vec<PathBuf> = fs::read_dir(&logs).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("crash-"))).collect();
    crashes.sort();
    for p in crashes.iter().rev().take(5) {
        if let (Some(n), Ok(b)) = (p.file_name(), fs::read(p)) {
            files.push((n.to_string_lossy().into_owned(), b));
        }
    }
    for (name, p) in kept() {
        if let Ok(b) = fs::read(p) {
            files.push((name.into(), cleaned(name, b)));
        }
    }
    // the sensor log's newest days: readings only
    for p in crate::trail::files(&settings::trail_dir()).iter().rev().take(3) {
        if let (Some(n), Ok(Some(b))) = (p.file_name(), settings::read_saved(p, 2 << 20)) {
            files.push((n.to_string_lossy().replace("trail-", "sensor-log-"), b));
        }
    }
    #[cfg(windows)]
    if let Some(b) = crate::nvtask::status_path().and_then(|p| fs::read(p).ok()) {
        files.push(("nvidia-status.json".into(), cleaned("nvidia-status.json", b)));
    }
    #[cfg(windows)]
    files.extend(hw_files(&hw, crate::nvtask::program_files().map(|p| p.join(r"Cinder\Hardware")).as_deref()));

    let dir = dirs::desktop_dir().filter(|d| d.is_dir()).unwrap_or_else(settings::home);
    let kind = if description.is_some() { "bug-report" } else { "test-report" };
    let path = save_zip(&dir, &logs, &format!("Cinder-{kind}-{}.zip", stamp(true)), &files)?;
    // just the name: a redirected or OneDrive Desktop path can contain a full or employer name
    log(&format!("test report saved: {}", path.file_name().unwrap_or_default().to_string_lossy()));
    Ok(path)
}

/// settings.json without the names the user typed (fans, overlay presets), which can be anything, and without the
/// network monitor's targets: a server someone uses says who they are.
fn without_names(json: &[u8]) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    if let Some(f) = v.get_mut("fan_names").and_then(|f| f.as_object_mut()) {
        f.values_mut().for_each(|n| *n = "<name>".into());
    }
    for key in ["presets", "cpu_presets", "overlay_profiles"] {
        for p in v.get_mut(key).and_then(|p| p.as_array_mut()).into_iter().flatten().filter_map(|p| p.as_object_mut()) {
            p.insert("name".into(), "<name>".into());
        }
    }
    for t in v.get_mut("net_targets").and_then(|t| t.as_array_mut()).into_iter().flatten().filter_map(|t| t.as_object_mut()).filter(|t| t.get("host").is_none_or(|h| h != crate::netmon::GATEWAY)) {
        t.insert("host".into(), "<name>".into());
    }
    let nameless = |o: &mut serde_json::Value| {
        let rows = o.get_mut("rows").and_then(|r| r.as_array_mut());
        for s in rows.into_iter().flatten().filter_map(|r| r.get_mut("sensor")).filter_map(|s| s.as_object_mut()) {
            s.insert("label".into(), "<name>".into());
        }
    };
    v.get_mut("overlay").into_iter().for_each(nameless);
    v.get_mut("overlay_profiles").and_then(|p| p.as_array_mut()).into_iter().flatten().filter_map(|p| p.get_mut("overlay")).for_each(nameless);
    serde_json::to_vec_pretty(&v).unwrap_or_default()
}

/// A saved file with every string under `key` replaced, at any depth.
fn without_key(json: &[u8], key: &str) -> Vec<u8> {
    fn walk(v: &mut serde_json::Value, key: &str) {
        match v {
            serde_json::Value::Object(o) => o.iter_mut().for_each(|(k, x)| if k == key && x.is_string() { *x = "<name>".into() } else { walk(x, key) }),
            serde_json::Value::Array(a) => a.iter_mut().for_each(|x| walk(x, key)),
            _ => {}
        }
    }
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    walk(&mut v, key);
    serde_json::to_vec(&v).unwrap_or_default()
}

/// Writes the zip in `dir`, or in `or` when that fails: a full disk, or a folder that Windows keeps programs out of.
/// One that was only written in part is removed, or it would be sent as if it were whole.
fn save_zip(dir: &Path, or: &Path, name: &str, files: &[(String, Vec<u8>)]) -> Result<PathBuf, String> {
    let save = |dir: &Path| {
        let path = dir.join(name);
        match write_zip(&path, files) {
            Ok(()) => Ok(path),
            Err(e) => {
                let _ = fs::remove_file(&path);
                Err(format!("Couldn't write the test report: {e}"))
            }
        }
    };
    save(dir).or_else(|e| {
        let _ = fs::create_dir_all(or);
        let path = save(or).map_err(|_| e.clone())?;
        log(&format!("{e}. It was saved beside this log instead"));
        Ok(path)
    })
}

fn write_zip(path: &Path, files: &[(String, Vec<u8>)]) -> zip::result::ZipResult<()> {
    let mut z = zip::ZipWriter::new(fs::File::create(path)?);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files {
        z.start_file(name.as_str(), opts)?;
        z.write_all(scrub(&String::from_utf8_lossy(bytes)).as_bytes())?;
    }
    z.finish()?;
    Ok(())
}

// ---- personal details ----

/// Removes the home folder, user and computer names, e-mail, MAC and IP addresses, serial numbers, Wi-Fi names, account
/// numbers (SIDs) and unique identifiers.
pub fn scrub(text: &str) -> String {
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
    let host = std::env::var("COMPUTERNAME").ok().or_else(|| fs::read_to_string("/proc/sys/kernel/hostname").ok()).unwrap_or_default();
    scrub_with(text, &settings::home().to_string_lossy(), &user, host.trim(), cfg!(windows))
}

/// `ci`: match names in any letter case, as Windows treats them.
/// shortcut: 8.3 short names (C:\Users\ALEXRI~1) aren't caught; they don't appear in anything Cinder collects today
fn scrub_with(text: &str, home: &str, user: &str, host: &str, ci: bool) -> String {
    let mut s = text.to_string();
    if home.len() >= 3 {
        // as written, JSON-escaped, and with forward slashes
        for h in [home.replace('\\', "\\\\"), home.replace('\\', "/"), home.to_string()] {
            s = replace_word(&s, &h, "~", ci);
        }
    }
    s = labeled(&identifiers(&accounts(&mac_names(&macs(&emails(&s)))))); // before names: an address can contain the user name
    // the profile folder can differ from the account name (a renamed account, or "Alex Rivera")
    let profile = home.rsplit(['/', '\\']).next().unwrap_or("");
    for (word, with) in [(user, "<user>"), (profile, "<user>"), (host, "<computer>")] {
        // default account and computer names identify nobody and are everyday words in a description ("my Steam
        // Deck's fan", "the owner"); a PC with SteamOS on it is named "steamos", which is also the system's name
        let generic = ["deck", "steamdeck", "steamos", "user", "owner", "admin", "administrator", "guest", "default", "public", "root"];
        if word.len() >= 3 && !generic.iter().any(|g| g.eq_ignore_ascii_case(word)) {
            s = replace_word(&s, word, with, ci);
        }
    }
    s
}

/// Other accounts' folders: "/home/<user>/…", "C:\Users\<user>\…", also where the backslashes are doubled (JSON).
fn accounts(s: &str) -> String {
    let mut out = s.to_string();
    for root in ["/home/", "\\Users\\", "/Users/", "\\\\Users\\\\"] {
        let (mut done, mut rest) = (String::new(), out.as_str());
        while let Some(i) = rest.to_ascii_lowercase().find(&root.to_ascii_lowercase()) {
            let at = i + root.len();
            let end = rest[at..].find(|c: char| (root == "/home/" && c.is_whitespace()) || ['/', '\\', '"', '\'', '\n', '<', '>', ':', ';', ','].contains(&c)).map_or(rest.len(), |n| at + n);
            done += &rest[..at];
            // (a Windows account's name can hold spaces: the end of a sentence can lose a word or two with it)
            if end > at {
                done += "<user>";
            }
            rest = &rest[end..];
        }
        out = done + rest;
    }
    out
}

/// IP addresses, UUIDs, 32-digit ids (a machine's, a boot's) and Windows' account numbers, each on its own. An address
/// right after "version" or "driver" is a version number.
fn identifiers(s: &str) -> String {
    let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_');
    let hex = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_hexdigit());
    let what = |t: &str, before: &str| -> Option<&'static str> {
        let uuid = |t: &str| t.len() == 36 && t.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && t.split('-').all(hex);
        if t.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("S-1-")) && t[4..].split('-').all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            Some("<sid>")
        } else if uuid(t) || uuid(t.trim_start_matches("GPU-")) || (t.len() == 32 && hex(t)) {
            Some("<id>")
        } else if t.contains("::") && t.len() > 2 || t.matches(':').count() == 7 {
            t.parse::<std::net::Ipv6Addr>().is_ok().then_some("<ip>")
        } else {
            let version = ["version", "driver", "v"].iter().any(|w| before.rsplit(|c: char| !c.is_alphanumeric()).find(|w| !w.is_empty()).is_some_and(|b| b.eq_ignore_ascii_case(w)));
            // (with its port, too)
            let host = t.split_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(t, |h| h.0);
            (!version && host.parse::<std::net::Ipv4Addr>().is_ok()).then_some("<ip>")
        }
    };
    let (mut out, mut rest) = (String::with_capacity(s.len()), s);
    while let Some(i) = rest.find(part) {
        let end = rest[i..].find(|c| !part(c)).map_or(rest.len(), |n| i + n);
        // (the end of a sentence isn't part of an address)
        let t = rest[i..end].trim_end_matches(['.', '-']);
        let t = if t.ends_with("::") { t } else { t.trim_end_matches(':') };
        out += &rest[..i];
        // (letters of another alphabet beside it: a longer word)
        match what(t, &out[out.char_indices().rev().nth(15).map_or(0, |c| c.0)..]) {
            Some(with) if !out.ends_with(char::is_alphanumeric) => {
                out += with;
                out += &rest[i + t.len()..end];
            }
            _ => out += &rest[i..end],
        }
        rest = &rest[end..];
    }
    out + rest
}

/// What stands after "serial number:", "SSID=", "hostname:" and the like, also as JSON: nothing in its own form gives
/// those away. A Wi-Fi's name can hold spaces: it goes to the end of the line or its quotes.
fn labeled(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for line in s.split_inclusive('\n') {
        let mut rest = line;
        while let Some((at, with, whole)) = [("serial number", "<serial>", false), ("serialnumber", "<serial>", false), ("serial_number", "<serial>", false), ("serial no", "<serial>", false), ("serial", "<serial>", false), ("ssid", "<network>", true), ("hostname", "<computer>", false), ("host name", "<computer>", false), ("computer name", "<computer>", false)].iter().filter_map(|(label, with, whole)| {
            // the label, its closing quote, ':' or '=', and the value's opening quote
            let low = rest.to_ascii_lowercase();
            let (i, _) = low.match_indices(label).find(|(i, _)| rest[i + label.len()..].trim_start_matches(['"', '\'', ' ', '.']).starts_with([':', '=']))?;
            let after = i + label.len();
            let sep = after + rest[after..].find([':', '='])? + 1;
            Some((sep + rest[sep..].len() - rest[sep..].trim_start_matches([' ', '"', '\'', '\t']).len(), *with, *whole))
        }).min_by_key(|f| f.0) {
            let quote = rest[..at].chars().next_back().filter(|c| ['"', '\''].contains(c));
            let end = rest[at..].find(|c: char| c == '\n' || c == '\r' || (if quote.is_some() { Some(c) == quote } else { !whole && (c.is_whitespace() || c == ',') })).map_or(rest.len(), |n| at + n);
            out += &rest[..at];
            if end > at && !rest[at..end].starts_with('<') {
                out += with;
            } else {
                out += &rest[at..end];
            }
            rest = &rest[end..];
        }
        out += rest;
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Replaces `word` where it isn't part of a longer word. ASCII lower-casing keeps byte offsets, so matches found
/// in the lower-cased copy map straight back.
/// shortcut: on Windows a non-ASCII name in other case ("ünal" for "Ünal") isn't caught; fold Unicode case if it matters
fn replace_word(s: &str, word: &str, with: &str, ci: bool) -> String {
    let (hay, needle) = if ci { (s.to_ascii_lowercase(), word.to_ascii_lowercase()) } else { (s.to_string(), word.to_string()) };
    let (mut out, mut last, mut from) = (String::with_capacity(s.len()), 0, 0);
    while let Some(i) = hay[from..].find(&needle).map(|i| i + from) {
        let end = i + needle.len();
        if !(s[..i].chars().next_back().is_some_and(is_word) || s[end..].chars().next().is_some_and(is_word)) {
            out += &s[last..i];
            out += with;
            last = end;
        }
        from = end;
    }
    out + &s[last..]
}

fn emails(s: &str) -> String {
    let local = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    let domain = |c: char| c.is_alphanumeric() || ".-".contains(c);
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find('@') {
        let start = rest[..at].rfind(|c: char| !local(c)).map_or(0, |i| i + rest[i..].chars().next().map_or(1, char::len_utf8));
        let end = rest[at + 1..].find(|c: char| !domain(c)).map_or(rest.len(), |i| at + 1 + i);
        let dom = rest[at + 1..end].trim_end_matches('.');
        // a real top-level domain is letters: "5800X3D@4.7GHz" is a clock speed, not an address
        let tld = dom.rsplit('.').next().unwrap_or("");
        if start < at && dom.contains('.') && tld.chars().count() >= 2 && tld.chars().all(char::is_alphabetic) {
            out += &rest[..start];
            out += "<email>";
            rest = &rest[at + 1 + dom.len()..];
        } else {
            out += &rest[..=at];
            rest = &rest[at + 1..];
        }
    }
    out + rest
}

/// aa:bb:cc:dd:ee:ff or aa-bb-cc-dd-ee-ff, on its own (not part of a longer run of hex groups).
fn macs(s: &str) -> String {
    let b = s.as_bytes();
    let edge = |c: &u8| !(c.is_ascii_alphanumeric() || *c == b':' || *c == b'-');
    let is_mac = |i: usize| {
        i + 17 <= b.len()
            && (0..6).all(|k| b[i + 3 * k].is_ascii_hexdigit() && b[i + 3 * k + 1].is_ascii_hexdigit())
            && (0..5).all(|k| b[i + 3 * k + 2] == b[i + 2] && matches!(b[i + 2], b':' | b'-'))
            && (i == 0 || edge(&b[i - 1]))
            && b.get(i + 17).is_none_or(edge)
    };
    let (mut out, mut i) = (String::new(), 0);
    let mut last = 0;
    while i < b.len() {
        if is_mac(i) {
            out += &s[last..i];
            out += "<mac>";
            i += 17;
            last = i;
        } else {
            i += 1;
        }
    }
    out + &s[last..]
}

/// USB network adapters are named after their MAC: enx001122334455, wlx001122334455.
fn mac_names(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut last, mut i) = (String::new(), 0, 0);
    while i + 15 <= b.len() {
        if (b[i..].starts_with(b"enx") || b[i..].starts_with(b"wlx"))
            && b[i + 3..i + 15].iter().all(u8::is_ascii_hexdigit)
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && b.get(i + 15).is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            out += &s[last..i + 3];
            out += "<mac>";
            i += 15;
            last = i;
        } else {
            i += 1;
        }
    }
    out + &s[last..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_crash_report_has_what_looking_it_up_needs() {
        let t = backtrace();
        let (frames, start) = t.split_once("cinder.exe starts at 0x").unwrap();
        assert!(frames.contains(" 0x") && start.len() > 4, "{t}");
    }

    #[test]
    fn a_start_that_failed_turns_safe_mode_on_until_its_turned_off() {
        // (a folder of its own: other tests start Cinder in the shared one)
        let d = std::env::temp_dir().join(format!("cinder-diag-safe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (failed, on) = (Some("Cinder didn't start properly last time, so it's in safe mode."), Some("Safe mode is on."));
        // the first start, and one after a start that worked
        for _ in 0..2 {
            assert_eq!(safe_mode_in(&d), None);
            assert!(marker(&d).exists(), "down until this start has worked");
            started_ok_in(&d);
        }
        // one that didn't get that far; from then on it's on, also after starts that worked
        assert_eq!((safe_mode_in(&d), safe_mode_in(&d)), (None, failed));
        for _ in 0..2 {
            started_ok_in(&d);
            assert_eq!(safe_mode_in(&d), on);
        }
        // "Try normal mode", which restarts Cinder; and turned on by hand
        set_safe_in(&d, false);
        started_ok_in(&d);
        assert_eq!(safe_mode_in(&d), None);
        started_ok_in(&d);
        set_safe_in(&d, true);
        assert_eq!(safe_mode_in(&d), on);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_report_that_cant_be_saved_on_the_desktop_goes_beside_the_log() {
        let d = std::env::temp_dir().join(format!("cinder-diag-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (desktop, logs) = (d.join("Desktop"), d.join("logs"));
        fs::create_dir_all(&desktop).unwrap();
        let files = [("report.txt".to_string(), format!("in {}/x", settings::home().display()).into_bytes()), ("cinder.log".into(), b"me@example.com, 0a:1b:2c:3d:4e:5f".to_vec())];
        let inside = |path: &Path| -> Vec<String> {
            let mut zip = zip::ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
            (0..zip.len()).map(|i| std::io::read_to_string(zip.by_index(i).unwrap()).unwrap()).collect()
        };
        // every file in it loses its personal details, whatever put it there
        let path = save_zip(&desktop, &logs, "a.zip", &files).unwrap();
        assert_eq!((path.clone(), inside(&path)), (desktop.join("a.zip"), vec!["in ~/x".to_string(), "<email>, <mac>".into()]));
        assert!(!logs.exists());
        // a Desktop that can't be written to
        let path = save_zip(&d.join("missing"), &logs, "b.zip", &files).unwrap();
        assert_eq!((path.clone(), inside(&path).len()), (logs.join("b.zip"), 2));
        // one on a disk that fills up on the way: nothing half written stays there
        #[cfg(target_os = "linux")]
        {
            std::os::unix::fs::symlink("/dev/full", desktop.join("c.zip")).unwrap();
            assert_eq!(save_zip(&desktop, &logs, "c.zip", &files), Ok(logs.join("c.zip")));
            assert!(fs::symlink_metadata(desktop.join("c.zip")).is_err() && inside(&logs.join("c.zip")).len() == 2);
        }
        // nowhere at all
        assert!(save_zip(&d.join("missing"), &desktop.join("a.zip"), "d.zip", &files).is_err_and(|e| e.starts_with("Couldn't write the test report: ")));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn personal_details_are_removed() {
        let text = "log /home/alex/.config/cinder/x and C:\\\\Users\\\\alex\\\\AppData by alex on alexpc, not alexander. \
                    mail alex.r+x@example.co.uk or a@b, mac 0a:1B:2c:3d:4e:5f and 00-11-22-33-44-55, not 00:11:22:33:44:55:66";
        let out = scrub_with(text, "/home/alex", "alex", "alexpc", false);
        assert_eq!(
            out,
            "log ~/.config/cinder/x and C:\\\\Users\\\\<user>\\\\AppData by <user> on <computer>, not alexander. \
             mail <email> or a@b, mac <mac> and <mac>, not 00:11:22:33:44:55:66"
        );
        assert_eq!(scrub_with("C:\\Users\\Kim\\x", "C:\\Users\\Kim", "Kim", "", true), "~\\x");
        assert_eq!(scrub_with("ab here", "/x", "ab", "ab", false), "ab here"); // too short to replace safely
        // Windows: any case, forward slashes, a profile folder that isn't the account name
        let win = scrub_with("c:/users/alex rivera/x on desktop-7qk2m by ARIVERA", "C:\\Users\\Alex Rivera", "arivera", "DESKTOP-7QK2M", true);
        assert_eq!(win, "~/x on <computer> by <user>");
        assert_eq!(scrub_with("Alex Rivera's PC", "C:\\Users\\Alex Rivera", "kc", "", true), "<user>'s PC");
        // non-ASCII before an address used to panic; adapter names carry MACs
        assert_eq!(scrub_with("café@example.com 🔥me@example.com", "/x", "", "", false), "<email> 🔥<email>");
        assert_eq!(scrub_with("enx001122334455, wlxa1b2c3d4e5f6 up", "/x", "", "", false), "enx<mac>, wlx<mac> up");
        // a tuning report's facts survive: default names and clock speeds aren't personal
        let deck = scrub_with("my deck's fan at 5800X3D@4.7GHz and 2600MHz@1.05V, logs in /home/deck/x", "/home/deck", "deck", "steamdeck", false);
        assert_eq!(deck, "my deck's fan at 5800X3D@4.7GHz and 2600MHz@1.05V, logs in ~/x");
        assert_eq!(scrub_with("the user and owner", "C:\\Users\\User", "User", "DESKTOP-7QK2M", true), "the user and owner");
        // a PC named after its system keeps the system's name in the report's first line
        assert_eq!(scrub_with("System: SteamOS 3.10.3", "/home/deck", "deck", "SteamOS", false), "System: SteamOS 3.10.3");
    }

    #[test]
    fn what_identifies_a_pc_a_network_or_an_account_is_removed() {
        // (made-up values of every kind)
        let gone = |text: &str, want: &str| assert_eq!(scrub_with(text, "/home/alex", "alex", "alexpc", true), want, "{text}");
        gone("at 192.168.1.20 and 10.0.0.1:8080, then 8.8.8.8.", "at <ip> and <ip>, then <ip>.");
        gone("fe80::1c2:3d4 [2001:db8::7]:443 2001:db8:0:1:2:3:4:5, ::1", "<ip> [<ip>]:443 <ip>, <ip>");
        gone("user S-1-5-21-1004336348-1177238915-682003330-1001 (S-1-5-18)", "user <sid> (<sid>)");
        gone("{1e46cf9d-d0b4-4b3e-93c2-b7aaab8622b4} GPU-1e46cf9d-d0b4-4b3e-93c2-b7aaab8622b4", "{<id>} <id>");
        gone("boot 214d59a70c6f43a6be1cbe36c9546d37 ended", "boot <id> ended");
        gone("Serial Number: S5GXNX0T12345Z, next", "Serial Number: <serial>, next");
        gone(r#"{"serial":"ABC 123","SSID": "Alex's Wi-Fi 5","x":1}"#, r#"{"serial":"<serial>","SSID": "<network>","x":1}"#);
        gone("SSID=My home net\nserial=X1 ok", "SSID=<network>\nserial=<serial> ok");
        gone("hostname: gaming-rig", "hostname: <computer>");
        gone("D:\\Users\\Sam Doe\\x, /home/sam/y, C:\\\\Users\\\\Sam\\\\z", "D:\\Users\\<user>\\x, /home/<user>/y, C:\\\\Users\\\\<user>\\\\z");
        // what a report is for stays: versions, times, PCI addresses, stop codes, code paths, prose
        for keep in [
            "chipset: Example Management Engine, version 10.1.16.8", "Graphics: Example (AMD) · driver 31.0.24.1 · 1002:744c", "10.0.26100.10248 and 2.2.0",
            "2026-12-29T03:42:14Z 12:34:56", "0000:03:00.0: PCIe Bus Error", "0x124 (0x0000000000000000, 0xffffa30fd2c4f028)", "std::fs::read at a::b::c", "3f9c2a7e11d04b6a",
            "its serial number is never shown", "a serial port", "S-1-x", "é1.2.3.4é",
        ] {
            gone(keep, keep);
        }
    }

    #[test]
    fn the_report_starts_with_a_summary_and_names_no_program() {
        let now = 1_800_000_000;
        let mut c = crate::crashes::demo(now);
        let info = Info { cpu_name: "Example CPU".into(), gpu_name: "Example GPU".into(), os: "Example OS".into(), ..Default::default() };
        let text = summary(&info, &c, now);
        assert!(text.starts_with("Summary\n  This PC: Example CPU · Example GPU · Example OS\n"), "{text}");
        assert!(text.contains("in the last 30 days: 1 blue screen, 13 hardware errors, 1 graphics driver error, 1 program crash\n"), "{text}");
        assert!(text.contains("Critical, 2027-01-15 06:00 UTC: Windows stopped with a blue screen [0x116] (GPU, confidence high)") && text.contains("Not known: Program crashes (needs more rights)"), "{text}");
        let text = crash_lines(&c);
        assert!(!text.contains("Example Game") && !text.contains("Example.dll") && text.contains("Program: <name>\n    In the file: <name>\n"), "{text}");
        assert!(text.contains("12 times since") && text.contains("Stop code: VIDEO_TDR_FAILURE") && text.contains("Program crashes: Needs more rights."), "{text}");
        // a driver's and the system's own files are named
        c.events.iter_mut().filter(|e| !e.module.is_empty()).for_each(|e| e.module = "nvlddmkm.sys".into());
        assert!(crash_lines(&c).contains("In the file: nvlddmkm.sys"));
        c.events.iter_mut().filter(|e| e.kind == crate::crashes::Kind::Program).for_each(|e| e.count = 2);
        assert!(summary(&info, &c, now).contains(", 2 program crashes\n"));
        // not read, and read with nothing in it, are two things
        assert!(summary(&info, &Default::default(), now).contains("haven't been read yet"));
        let none = crate::crashes::Crashes { read_at: now, cleared: now - 60, ..Default::default() };
        let text = summary(&info, &none, now);
        assert!(text.contains("none in the logs that could be read") && text.contains("The list was cleared on 2027-01-15"), "{text}");
    }

    #[test]
    fn report_settings_lose_typed_names() {
        let out = String::from_utf8(without_names(br#"{"net_targets":[{"host":"gateway","port":null},{"host":"work.example.com","port":443}]}"#)).unwrap();
        assert!(!out.contains("work") && out.contains("gateway") && out.contains("443"), "{out}");
        let s = br#"{"fan_names":{"2":"Alex's AIO"},"presets":[{"name":"Alex","x":1}],"theme":"dark",
            "overlay":{"rows":[{"id":"cpu","sensor":null},{"id":"s","sensor":{"chip":"nct6798","label":"Alex's pump"}}]}}"#;
        let out = String::from_utf8(without_names(s)).unwrap();
        assert!(!out.contains("Alex") && out.contains("dark") && out.contains("\"x\": 1"), "{out}");
        let out = String::from_utf8(without_names(br#"{"cpu_presets":[{"name":"Alex's quiet","cfg":{"cpu_pl1_w":80}}]}"#)).unwrap();
        assert!(!out.contains("Alex") && out.contains("80"), "{out}");
        let out = String::from_utf8(without_names(br#"{"overlay_profiles":[{"name":"Alex","overlay":{"font_size":33,"rows":[{"id":"s","sensor":{"label":"Alex's pump"}}]}}]}"#)).unwrap();
        assert!(!out.contains("Alex") && out.contains("33"), "{out}");
        let out = String::from_utf8(without_names(br#"{"net_targets":[{"host":"gateway","port":null},{"host":"nas.alex.example","port":8443}]}"#)).unwrap();
        assert!(!out.contains("alex") && out.contains("gateway") && out.contains("<name>"), "{out}");
        let out = String::from_utf8(without_key(br#"{"events":[{"activity":"Some Game","secs":3}],"open":[{"activity":null}]}"#, "activity")).unwrap();
        assert_eq!(out, r#"{"events":[{"activity":"<name>","secs":3}],"open":[{"activity":null}]}"#);
        // the NVIDIA task's status, which may serve another Windows account than the one making the report
        let status = br#"{"applied_ms":1800000000000,"errors":[],"tune":"C:\\Users\\Other Person\\AppData\\Roaming\\Cinder\\tune.json"}"#;
        let out = String::from_utf8(cleaned("nvidia-status.json", status.to_vec())).unwrap();
        assert_eq!(out, r#"{"applied_ms":1800000000000,"errors":[],"tune":"<name>"}"#);
    }

    #[test]
    fn the_report_holds_these_saved_files_and_no_drive_can_be_told_from_them() {
        // exactly these, each from its own place: a file added to the report is added here on purpose
        let kept = kept();
        assert_eq!(kept.iter().map(|k| k.0).collect::<Vec<_>>(), ["settings.json", "tune.json", "helper-status.json", "thermal-history.json", "stress-results.json", "drive-health.json", "benchmark-results.json"]);
        assert_eq!(kept[5].1, settings::health_path());
        assert_eq!(kept[6].1, settings::bench_path());
        // never the drive activity history, the game library, the game sessions, the keys' salt or the benchmark's marker
        let (storage, sessions) = (settings::storage_dir(), settings::sessions_dir());
        let out = [settings::games_path(), settings::games_path().with_extension("bad.json"), settings::sessions_path(), settings::sessions_path().with_extension("bad.json"), settings::sessions_open_path(), settings::sessions_open_path().with_extension("bad.json"), settings::drive_salt_path(), settings::bench_marker_path()];
        for (name, path) in &kept {
            assert!(!out.contains(path) && !path.starts_with(&storage) && !path.starts_with(&sessions), "{name}");
            assert!(!["games", "game-sessions", "sessions", "storage", "drive-salt", "benchmark-running"].iter().any(|stem| name.starts_with(stem)), "{name}");
        }
        // the drive keys go, and the piece of the boot's id; the figures stay
        let health = br#"{"version":1,"drives":[{"drive":"3f9c2a7e11d04b6a","critical":false,"days":[{"day":20800,"used":3}]},{"drive":"77aa01bc93e2f4d5#2","critical":true,"days":[]}],"memory":{"epoch":"a1b2c3d4","last":[2,0],"total":[5,0],"since":1800000000}}"#;
        let out = String::from_utf8(cleaned("drive-health.json", health.to_vec())).unwrap();
        assert_eq!(out, r#"{"drives":[{"critical":false,"days":[{"day":20800,"used":3}],"drive":"<name>"},{"critical":true,"days":[],"drive":"<name>"}],"memory":{"epoch":"<name>","last":[2,0],"since":1800000000,"total":[5,0]},"version":1}"#);
        let bench = br#"{"version":1,"records":[{"at":1800000000,"drive":"3f9c2a7e11d04b6a","model":"Example SSD 1TB","fs":"ext4","size_mib":1024,"tests":[{"mbs":3400.5}]}]}"#;
        let out = String::from_utf8(cleaned("benchmark-results.json", bench.to_vec())).unwrap();
        assert!(!out.contains("3f9c2a7e") && out.contains(r#""drive":"<name>""#) && out.contains("Example SSD 1TB") && out.contains("3400.5"), "{out}");
        // a file that isn't what Cinder writes goes in empty rather than as it is
        assert!(cleaned("drive-health.json", b"3f9c2a7e11d04b6a".to_vec()).is_empty());
    }

    #[test]
    fn the_hardware_service_is_in_the_report_with_its_state_and_what_it_left() {
        use crate::hw::{setup::Found, status::{LAYOUT, Status}};
        let ours = env!("CARGO_PKG_VERSION");
        // one line each: the state in words, and the versions that are known
        assert!(hw_line(&Found::default(), 1000, false).starts_with("PawnIO isn't installed. "));
        let not_set_up = hw_line(&Found { driver: Some("2.2.0".into()), ..Default::default() }, 1000, false);
        assert!(not_set_up.starts_with("Not set up. PawnIO 2.2.0 is installed."), "{not_set_up}");
        let failed = Status { hw: LAYOUT, at: 1000, errors: vec!["PawnIO didn't take its module on this PC.".into(), "second".into()], ..Default::default() };
        let found = Found { driver: Some("2.2.0".into()), service: Some(ours.into()), status: Some(failed), board: None, fans: None };
        assert_eq!(hw_line(&found, 1001, false), format!("Running, with a problem. PawnIO didn't take its module on this PC. (PawnIO 2.2.0, service from Cinder {ours})"));
        assert!(hw_line(&found, 2000, false).starts_with("Set up, not running. Cinder starts the service when it opens"), "a document from long ago says nothing about now");
        assert!(hw_line(&found, 2000, true).starts_with("Set up, not running. Cinder doesn't start the service in safe mode"));
        // exactly these files, each only when it is there: the status however old, with every error, and the two logs
        let dir = std::env::temp_dir().join(format!("cinder-diag-hw-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let names = |files: Vec<(String, Vec<u8>)>| files.into_iter().map(|f| f.0).collect::<Vec<_>>();
        assert_eq!(names(hw_files(&Found::default(), Some(&dir))), [""; 0]);
        fs::write(dir.join("service.log"), "2026-12-28T10:00:00Z started\n").unwrap();
        fs::write(dir.join("service.old.log"), "older\n").unwrap();
        fs::write(dir.join("config.json"), "{}").unwrap();
        let files = hw_files(&found, Some(&dir));
        assert!(String::from_utf8_lossy(&files[0].1).contains("second") && files[1].1.ends_with(b"started\n"));
        assert_eq!(names(files), ["hardware-status.json", "hardware-service.log", "hardware-service.old.log"]);
        assert_eq!(names(hw_files(&found, None)), ["hardware-status.json"]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_reports_text_counts_without_naming() {
        let mut health = crate::health::Health::default();
        assert_eq!(counts(&health, 0), "  drive and memory health: not read yet\n  saved benchmark runs: 0\n");
        health = crate::health::demo(1_800_000_000);
        let text = counts(&health, 3);
        assert_eq!(text, "  drive health: 3 of 4 drives read · 1 good, 1 attention, 1 critical, 1 unknown\n  memory health: attention\n  saved benchmark runs: 3\n");
        assert!(!text.contains("Example") && !text.contains("example-"), "{text}");
        // the history's files are counted, never read or named
        let dir = std::env::temp_dir().join(format!("cinder-diag-counts-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(storage_counts(&dir), "  drive activity history: 0 monthly files, 0 KB\n");
        fs::write(dir.join("storage-2026-11.jsonl"), vec![b'x'; 3000]).unwrap();
        fs::write(dir.join("storage-2026-12.jsonl"), vec![b'x'; 100]).unwrap();
        fs::write(dir.join("notes.txt"), b"not the history's").unwrap();
        assert_eq!(storage_counts(&dir), "  drive activity history: 2 monthly files, 4 KB\n");
        assert_eq!(storage_counts(&dir.join("missing")), "  drive activity history: 0 monthly files, 0 KB\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_run_without_a_last_word_is_noticed() {
        let log = |tail: &str| format!("2027-01-15 08:00:00 Cinder Beta 0.1.0 starting\n2027-01-15 08:00:01 drawing with x\n{tail}");
        assert!(ended_open(&log("")) && ended_open(&log("2027-01-15 08:01:00 installed\n")));
        for end in ["closing", "crashed: x", "the connection to the desktop session ended: x", "the window closed on an error: x", "closing\n2027-01-15 08:02:00 game sessions: save failed"] {
            assert!(!ended_open(&log(&format!("2027-01-15 08:01:00 {end}\n"))), "{end}");
        }
        assert!(!ended_open("") && !ended_open("2027-01-15 08:00:00 installed\n"), "nothing ran before");
        assert!(ended_open(&format!("{}{}", log("2027-01-15 08:01:00 closing\n"), log(""))), "only the last run counts");
    }

    #[test]
    fn the_tunes_line_is_numbers_only() {
        let tune = serde_json::json!({"sclk_max": 3000, "power_w": 300, "card": "1002:744c", "name": "Someone's", "zero_rpm": true});
        assert_eq!(tune_line(tune.as_object().unwrap()), "saved tune: power_w 300, sclk_max 3000");
        assert_eq!(tune_line(&Default::default()), "saved tune: no numbers set");
    }
}
