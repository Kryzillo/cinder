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
    }
}

/// Every panic writes crash-<time>.txt next to the log (the release build aborts right after, so this is the record).
pub fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_string();
        let text = format!(
            "Cinder Beta {} crashed\nSystem: {} {}\nThread: {thread}\n{info}\n\nBacktrace:\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::backtrace::Backtrace::force_capture()
        );
        let dir = settings::log_dir();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(format!("crash-{}.txt", stamp(true))), scrub(&text));
        log(&format!("crashed: {}", info.to_string().replace('\n', " ")));
        default(info);
    }));
}

// ---- safe mode ----

fn sticky() -> PathBuf {
    settings::config_dir().join("safe-mode")
}

fn marker() -> PathBuf {
    settings::config_dir().join("starting")
}

/// Whether this launch uses safe mode, and why. A start that never reached a few seconds of drawing (a crash or hang
/// in the graphics driver) leaves its marker behind, which turns safe mode on until the user tries normal mode again.
pub fn safe_mode() -> Option<&'static str> {
    let why = if sticky().exists() {
        Some("Safe mode is on.")
    } else if marker().exists() {
        let _ = settings::save_atomic(&sticky(), b"");
        log("the last start didn't finish: safe mode on");
        Some("Cinder didn't start properly last time, so it's in safe mode.")
    } else {
        None
    };
    let _ = settings::save_atomic(&marker(), b"");
    why
}

/// The window has drawn for a few seconds (or closed normally): the start worked.
pub fn started_ok() {
    let _ = fs::remove_file(marker());
}

pub fn safe_on() -> bool {
    sticky().exists()
}

/// Safe mode on or off for the next start.
pub fn set_safe(on: bool) {
    let _ = if on { settings::save_atomic(&sticky(), b"") } else { fs::remove_file(sticky()) };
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
/// readings are listed, not failed: what a PC exposes varies. Also checks Cinder can write its folders.
pub fn self_test(safe: bool) -> (bool, String) {
    let mut c = Checks { ok: true, text: format!("Cinder Beta {} self-test, {}\n", env!("CARGO_PKG_VERSION"), stamp(false)) };
    let t0 = Instant::now();
    let (mut sampler, info) = crate::sys::Sampler::new(None, safe);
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
    let cpu_w = || crate::sampler::helper_cpu_w(crate::sampler::helper_status().as_ref());
    let mut s = sampler.sample(true, cpu_w());
    for _ in 0..2 {
        std::thread::sleep(Duration::from_millis(500));
        s = sampler.sample(true, cpu_w());
    }
    c.check(!s.cores.is_empty(), format!("{} logical processors", s.cores.len()));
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
        let io = s.disk_io.get(i).map_or("no rates".into(), |[r, w]| format!("{r:.1} / {w:.1} MB/s"));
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
}

/// Builds Cinder-test-report-<time>.zip on the Desktop (or in the home folder) and returns its path. Names, the
/// home folder, e-mail and network addresses are removed from everything in it.
pub fn test_report(input: ReportInput) -> Result<PathBuf, String> {
    let ReportInput { info, now, sensors, renderer, safe, description } = input;
    let (_, selftest) = self_test(safe.is_some());
    let mut r = format!("Cinder Beta {} test report, {}\n\n", env!("CARGO_PKG_VERSION"), stamp(false));
    r += &format!("System: {} · {}\nProcessor: {} · {}\nBoard: {} · BIOS {}\n", info.os, info.kernel, info.cpu_name, info.cpu_cores, info.board, info.bios);
    r += &format!("Graphics: {} ({}) · driver {} · {}\n", info.gpu_name, info.gpu_vendor, info.gpu_driver, info.gpu_ids);
    for (key, name) in &info.gpus {
        r += &format!("  card {key}: {name}{}\n", if *key == info.gpu_key { " (shown)" } else { "" });
    }
    r += &format!("Drawing with: {renderer}\nSafe mode: {}\n\n", safe.as_deref().unwrap_or("off"));
    r += "Missing:\n";
    for why in &info.missing {
        r += &format!("  {why}\n");
    }
    r += &format!("\n{selftest}\nReadings now:\n");
    for (name, v) in m::NAMES.iter().zip(now.v) {
        r += &format!("  {name}: {}\n", if v.is_finite() { format!("{v:.1}") } else { "-".into() });
    }
    r += &format!("  power parts: {:?}\n  GPU limit: {:?} · asleep: {}\n\nSensors ({}):\n", now.power_parts, now.gpu_limit, now.gpu_asleep, sensors.len());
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
    let extra = [("settings.json", settings::Settings::path()), ("tune.json", settings::tune_path()), ("helper-status.json", PathBuf::from(crate::tune::STATUS_FILE))];
    for (name, p) in extra {
        if let Ok(b) = fs::read(p) {
            files.push((name.into(), if name == "settings.json" { without_names(&b) } else { b }));
        }
    }
    #[cfg(windows)]
    if let Some(b) = crate::nvtask::status_path().and_then(|p| fs::read(p).ok()) {
        files.push(("nvidia-status.json".into(), b));
    }

    let dir = dirs::desktop_dir().filter(|d| d.is_dir()).unwrap_or_else(settings::home);
    let kind = if description.is_some() { "bug-report" } else { "test-report" };
    let path = dir.join(format!("Cinder-{kind}-{}.zip", stamp(true)));
    write_zip(&path, &files).map_err(|e| format!("Couldn't write the test report: {e}"))?;
    // just the name: a redirected or OneDrive Desktop path can contain a full or employer name
    log(&format!("test report saved: {}", path.file_name().unwrap_or_default().to_string_lossy()));
    Ok(path)
}

/// settings.json without the names the user typed (fans, overlay presets), which can be anything.
fn without_names(json: &[u8]) -> Vec<u8> {
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(json) else { return Vec::new() };
    if let Some(f) = v.get_mut("fan_names").and_then(|f| f.as_object_mut()) {
        f.values_mut().for_each(|n| *n = "<name>".into());
    }
    for p in v.get_mut("presets").and_then(|p| p.as_array_mut()).into_iter().flatten().filter_map(|p| p.as_object_mut()) {
        p.insert("name".into(), "<name>".into());
    }
    let rows = v.pointer_mut("/overlay/rows").and_then(|r| r.as_array_mut());
    for s in rows.into_iter().flatten().filter_map(|r| r.get_mut("sensor")).filter_map(|s| s.as_object_mut()) {
        s.insert("label".into(), "<name>".into());
    }
    serde_json::to_vec_pretty(&v).unwrap_or_default()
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

/// Removes the home folder, user and computer names, e-mail addresses and MAC addresses.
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
    s = mac_names(&macs(&emails(&s))); // before names: an address can contain the user name
    // the profile folder can differ from the account name (a renamed account, or "Alex Rivera")
    let profile = home.rsplit(['/', '\\']).next().unwrap_or("");
    for (word, with) in [(user, "<user>"), (profile, "<user>"), (host, "<computer>")] {
        // default account and computer names identify nobody and are everyday words in a description ("my Steam
        // Deck's fan", "the owner")
        let generic = ["deck", "steamdeck", "user", "owner", "admin", "administrator", "guest", "default", "public", "root"];
        if word.len() >= 3 && !generic.iter().any(|g| g.eq_ignore_ascii_case(word)) {
            s = replace_word(&s, word, with, ci);
        }
    }
    s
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
    }

    #[test]
    fn report_settings_lose_typed_names() {
        let s = br#"{"fan_names":{"2":"Alex's AIO"},"presets":[{"name":"Alex","x":1}],"theme":"dark",
            "overlay":{"rows":[{"id":"cpu","sensor":null},{"id":"s","sensor":{"chip":"nct6798","label":"Alex's pump"}}]}}"#;
        let out = String::from_utf8(without_names(s)).unwrap();
        assert!(!out.contains("Alex") && out.contains("dark") && out.contains("\"x\": 1"), "{out}");
    }
}
