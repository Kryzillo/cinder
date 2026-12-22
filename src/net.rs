//! The Network page's data: adapters (read by the platform layer) and a speed test that runs the system's curl
//! against Cloudflare's public speed-test server. Nothing is sent until the user clicks Start.

use std::io::{Read, Write};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
pub struct Adapter {
    pub name: String,
    pub wifi: bool,
    pub up: bool,
    /// Negotiated link speed in Mb/s (Wi-Fi: the current transmit rate).
    pub link_mbps: Option<u32>,
    /// The hardware's name ("Intel Ethernet Controller I225-V"); the driver's when nothing better is known.
    pub model: String,
    /// Wi-Fi signal strength in dBm (Linux).
    pub signal_dbm: Option<i32>,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub gateway: Option<String>,
    /// Bytes since the adapter came up.
    pub rx: u64,
    pub tx: u64,
}

pub const SERVER: &str = "speed.cloudflare.com";
const DOWN: &str = "https://speed.cloudflare.com/__down?bytes=";
const UP: &str = "https://speed.cloudflare.com/__up";
#[cfg(windows)]
const NULL: &str = "NUL";
#[cfg(not(windows))]
const NULL: &str = "/dev/null";

/// The Network page's state: adapters re-read every 5 s while it's open, and the last speed test.
#[derive(Default)]
pub struct NetPage {
    pub test: Arc<Mutex<SpeedTest>>,
    pub adapters: Arc<Mutex<Vec<Adapter>>>,
    /// When the adapters were last asked for (tests set it to keep their own list).
    pub asked: Option<Instant>,
}

impl NetPage {
    pub fn refresh(&mut self) {
        if self.asked.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.asked = Some(Instant::now());
            let list = self.adapters.clone();
            std::thread::spawn(move || {
                let mut found = crate::sys::net_adapters();
                // the same address first on every read (Windows lists them in a new order each time)
                for a in &mut found {
                    a.ipv4.sort();
                    a.ipv6.sort();
                }
                *list.lock().unwrap() = found;
            });
        }
    }
}

/// The adapter Overview and the Network page describe: the busiest connected one, so a virtual machine's
/// host-only adapter doesn't take the card.
pub fn main_adapter(list: &[Adapter]) -> Option<&Adapter> {
    list.iter().filter(|a| a.up).max_by_key(|a| a.rx + a.tx).or(list.first())
}

/// A link speed as network gear prints it: "2.5 Gb/s", "1 Gb/s", "866 Mb/s".
pub fn link_speed(mbps: u32) -> String {
    if mbps < 1000 {
        return format!("{mbps} Mb/s");
    }
    format!("{} Gb/s", format!("{:.1}", mbps as f32 / 1000.0).trim_end_matches(".0"))
}

#[derive(Clone, Default)]
pub struct SpeedTest {
    pub running: bool,
    /// What's being measured now: "Ping", "Download" or "Upload".
    pub stage: &'static str,
    pub ping_ms: Option<f32>,
    pub jitter_ms: Option<f32>,
    pub down_mbps: Option<f32>,
    pub up_mbps: Option<f32>,
    /// Cloudflare's data centre that answered (an airport code such as "FRA").
    pub server: Option<String>,
    pub error: Option<String>,
    pub finished: Option<Instant>,
}

/// Runs the test on its own thread; a second click while one runs does nothing.
pub fn start(state: Arc<Mutex<SpeedTest>>, ctx: egui::Context) {
    {
        let mut s = state.lock().unwrap();
        if s.running {
            return;
        }
        *s = SpeedTest { running: true, stage: "Ping", ..Default::default() };
    }
    std::thread::spawn(move || {
        let result = run(&state, &ctx);
        let mut s = state.lock().unwrap();
        if let Err(e) = result {
            // a running figure from the stage that failed isn't a result
            match s.stage {
                "Download" => s.down_mbps = None,
                "Upload" => s.up_mbps = None,
                _ => {}
            }
            s.error = Some(e);
        }
        s.running = false;
        s.stage = "";
        s.finished = Some(Instant::now());
        ctx.request_repaint();
    });
}

/// Connections each way: Cloudflare paces each one (350-450 Mbps measured), so one connection under-reports fast
/// lines. shortcut: six fill a line up to about 2 Gbps; scale with the measured rate if faster lines show up.
const STREAMS: usize = 6;
/// Bytes per request: Cloudflare refuses a download of 100 MB or more; uploads use the same size.
const CHUNK: u64 = 90_000_000;
/// Seconds each direction is measured for, once the connections are up to speed. Upload gets longer: it counts
/// what curl has taken, which runs ahead of the line while send buffers are still growing.
/// shortcut: on a slow uplink with deep router buffers that still reads somewhat high; count bytes on the server's
/// side if testers see uploads above their plan
const DOWN_WINDOW: f32 = 2.0;
const UP_WINDOW: f32 = 3.0;

fn run(state: &Mutex<SpeedTest>, ctx: &egui::Context) -> Result<(), String> {
    let set = |f: &dyn Fn(&mut SpeedTest)| {
        f(&mut state.lock().unwrap());
        ctx.request_repaint();
    };
    // ping: empty requests on one connection, headers included for Cloudflare's own round-trip time
    let url0 = format!("{DOWN}0");
    // --fail-early: one failed request ends it, rather than waiting out every connect timeout in turn
    let mut args = vec!["--fail-early", "-D", "-", "-w", "T %{time_pretransfer} %{time_starttransfer}\n"];
    for _ in 0..11 {
        args.extend(["-o", NULL, url0.as_str()]);
    }
    let lat = parse_latency(&curl(&args)?);
    set(&|s| {
        s.ping_ms = lat.ping_ms;
        s.jitter_ms = lat.jitter_ms;
        s.server = lat.server.clone();
        s.stage = "Download";
    });
    // TCP needs a few round trips to reach full speed; that part isn't counted
    let ramp = (8.0 * lat.ping_ms.unwrap_or(50.0) / 1000.0).clamp(0.3, 1.5);
    let down = measure(false, ramp, DOWN_WINDOW, stream, &|v| set(&|s| s.down_mbps = Some(v)))?;
    set(&|s| {
        s.down_mbps = Some(down);
        s.stage = "Upload";
    });
    let up = measure(true, ramp.max(1.0), UP_WINDOW, stream, &|v| set(&|s| s.up_mbps = Some(v)))?;
    set(&|s| s.up_mbps = Some(up));
    Ok(())
}

/// Moves data over STREAMS connections at once and returns the combined Mb/s over `window` seconds, counted from
/// `ramp` seconds after data starts flowing, so connection setup and TCP's slow start are left out. `live` gets
/// the running figure.
fn measure(upload: bool, ramp: f32, window: f32, stream: fn(bool, &AtomicU64, &AtomicBool) -> Result<(), String>, live: &dyn Fn(f32)) -> Result<f32, String> {
    let moved = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let failed = Arc::new(Mutex::new(None::<String>));
    let workers: Vec<_> = (0..STREAMS)
        .map(|_| {
            let (moved, stop, failed) = (moved.clone(), stop.clone(), failed.clone());
            std::thread::spawn(move || {
                while !stop.load(Relaxed) {
                    if let Err(e) = stream(upload, &moved, &stop) {
                        failed.lock().unwrap().get_or_insert(e);
                        break;
                    }
                }
            })
        })
        .collect();
    let dead = || workers.iter().all(|w| w.is_finished());
    let why = || failed.lock().unwrap().clone().unwrap_or_else(|| "The connection dropped during the speed test.".into());
    let result = (|| {
        // more than the pipes can hold, so an upload has really started
        let t0 = Instant::now();
        while moved.load(Relaxed) < STREAMS as u64 * 128 * 1024 {
            if dead() {
                return Err(why());
            }
            if t0.elapsed().as_secs() >= 20 {
                return Err("The speed test timed out. The connection may be very slow or dropping.".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_secs_f32(ramp));
        let (from, t1) = (moved.load(Relaxed), Instant::now());
        let mbps = || (moved.load(Relaxed) - from) as f32 * 8.0 / 1e6 / t1.elapsed().as_secs_f32().max(1e-3);
        while t1.elapsed().as_secs_f32() < window {
            std::thread::sleep(Duration::from_millis(250));
            // one connection turned away leaves the others' total short: no figure rather than a wrong one
            if dead() || failed.lock().unwrap().is_some() {
                return Err(why());
            }
            live(mbps());
        }
        Ok(mbps())
    })();
    // the workers end their transfers on their own; nothing waits for them
    stop.store(true, Relaxed);
    result
}

/// One request on its own connection: downloads or uploads CHUNK bytes, counting them into `moved` as they go
/// (an upload counts what curl has taken, which matches the line once its buffers are full). Ends early, without
/// an error, once `stop` is set.
fn stream(upload: bool, moved: &AtomicU64, stop: &AtomicBool) -> Result<(), String> {
    let mut c = crate::sys::curl();
    c.args(["-sS", "--fail", "--proto", "=https", "--connect-timeout", "8", "--max-time", "60"]);
    let url = format!("{DOWN}{CHUNK}");
    if upload {
        c.args(["-o", NULL, "-X", "POST", "-T", "-", "-H", "Content-Type: application/octet-stream", UP]);
        c.stdin(Stdio::piped()).stdout(Stdio::null());
    } else {
        c.arg(&url).stdin(Stdio::null()).stdout(Stdio::piped());
    }
    let mut child = c.stderr(Stdio::piped()).spawn().map_err(spawn_error)?;
    let mut buf = vec![0u8; 64 * 1024];
    if let Some(mut pipe) = child.stdin.take() {
        let mut sent = 0;
        while sent < CHUNK && !stop.load(Relaxed) {
            let n = (CHUNK - sent).min(buf.len() as u64) as usize;
            if pipe.write_all(&buf[..n]).is_err() {
                break;
            }
            sent += n as u64;
            moved.fetch_add(n as u64, Relaxed);
        }
    } else if let Some(mut pipe) = child.stdout.take() {
        while !stop.load(Relaxed) {
            match pipe.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => _ = moved.fetch_add(n as u64, Relaxed),
            }
        }
    }
    if stop.load(Relaxed) {
        let _ = child.kill();
        let _ = child.wait();
        return Ok(());
    }
    let out = child.wait_with_output().map_err(|e| format!("curl stopped: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(curl_error(out.status.code())) }
}

fn curl(args: &[&str]) -> Result<String, String> {
    let mut c = crate::sys::curl();
    c.args(["-sS", "--fail", "--proto", "=https", "--connect-timeout", "8", "--max-time", "20"]).args(args);
    let out = c.stdin(Stdio::null()).output().map_err(spawn_error)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(curl_error(out.status.code()))
}

/// A release's version as numbers: "v0.19.2" or "0.19.2". None for anything else, the old 3.0.0-beta.N tags included.
pub fn version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.').map(|p| p.parse::<u32>().ok());
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

/// From GitHub's answer about the newest release: its version and page if it's newer than `mine`.
pub fn newer_release(json: &str, mine: &str) -> Result<Option<(String, String)>, String> {
    let unreadable = || "GitHub's answer about the newest release couldn't be read.".to_string();
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| unreadable())?;
    let tag = v["tag_name"].as_str().ok_or_else(unreadable)?;
    let (latest, mine) = (version(tag).ok_or_else(unreadable)?, version(mine).ok_or_else(unreadable)?);
    // only ever open a page of Cinder's own releases, whatever the answer says
    let releases = format!("{}/releases/", crate::pages::prefs::REPO);
    let page = v["html_url"].as_str().filter(|u| u.starts_with(&releases) && !u.chars().any(char::is_whitespace)).map_or(format!("{releases}latest"), str::to_string);
    Ok((latest > mine).then(|| (latest.map(|n| n.to_string()).join("."), page)))
}

/// Asks GitHub for Cinder's newest release (with the system's curl; nothing about this PC is sent).
pub fn check_update() -> Result<Option<(String, String)>, String> {
    let mut c = crate::sys::curl();
    c.args(["-sS", "--fail", "--proto", "=https", "--connect-timeout", "8", "--max-time", "20", "-H", "Accept: application/vnd.github+json", "-A", "Cinder"]);
    c.arg("https://api.github.com/repos/Kryzillo/cinder/releases/latest");
    let out = c.stdin(Stdio::null()).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "Checking for updates needs curl, which isn't installed on this PC.".to_string(),
        _ => format!("Couldn't start curl: {e}"),
    })?;
    if !out.status.success() {
        return Err(match out.status.code() {
            Some(6 | 7 | 28) => "Couldn't reach GitHub. Check that this PC is online.".into(),
            Some(22) => "GitHub turned the check away for now (it limits how often a PC may ask). Try again later.".into(),
            code => format!("Checking for updates failed (curl error {}).", code.map_or("?".into(), |c| c.to_string())),
        });
    }
    newer_release(&String::from_utf8_lossy(&out.stdout), env!("CARGO_PKG_VERSION"))
}

fn spawn_error(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "The speed test needs curl, which isn't installed on this PC.".to_string(),
        _ => format!("Couldn't start curl: {e}"),
    }
}

fn curl_error(code: Option<i32>) -> String {
    match code {
        Some(6 | 7) => format!("Couldn't reach {SERVER}. Check that this PC is online."),
        Some(28) => "The speed test timed out. The connection may be very slow or dropping.".into(),
        Some(22) => "Cloudflare's speed test server is turning tests away for now, as it does after several in a row. Try again later.".into(),
        Some(35 | 51 | 58 | 60) => format!("Couldn't set up a secure connection to {SERVER}."),
        code => format!("The speed test failed (curl error {}).", code.map_or("?".into(), |c| c.to_string())),
    }
}

#[derive(Debug, Default, PartialEq)]
struct Latency {
    ping_ms: Option<f32>,
    jitter_ms: Option<f32>,
    server: Option<String>,
}

/// Reads curl's dumped headers and timing lines. Ping is Cloudflare's measured TCP round trip when its
/// Server-Timing header has one (closest to what ping reports), else the request time; the first request is
/// skipped because it pays for the connection setup.
fn parse_latency(out: &str) -> Latency {
    let (mut rtts, mut reqs, mut server) = (Vec::new(), Vec::new(), None);
    for l in out.lines().map(str::trim) {
        let lower = l.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("colo:") {
            server.get_or_insert_with(|| v.trim().to_ascii_uppercase());
        } else if lower.starts_with("server-timing:")
            && let Some(i) = lower.find("&rtt=").or_else(|| lower.find("?rtt="))
        {
            let digits: String = lower[i + 5..].chars().take_while(char::is_ascii_digit).collect();
            if let Ok(us) = digits.parse::<f32>() {
                rtts.push(us / 1000.0);
            }
        } else if let Some(rest) = l.strip_prefix("T ") {
            let v: Vec<f32> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            if let [pre, start] = v[..] {
                reqs.push((start - pre).max(0.0) * 1000.0);
            }
        }
    }
    let series = if rtts.len() > 1 { &rtts[1..] } else if reqs.len() > 1 { &reqs[1..] } else { &[][..] };
    if series.is_empty() {
        return Latency { server, ..Default::default() };
    }
    let mut sorted = series.to_vec();
    sorted.sort_by(f32::total_cmp);
    let jitter = series.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (series.len() - 1).max(1) as f32;
    Latency { ping_ms: Some(sorted[sorted.len() / 2]), jitter_ms: (series.len() > 1).then_some(jitter), server }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real thing, against Cloudflare: `cargo test --release live_network -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_network() {
        for a in crate::sys::net_adapters() {
            println!("{} wifi={} up={} link={:?} signal={:?} v4={} v6={} gateway={} rx={} tx={}", a.name, a.wifi, a.up, a.link_mbps, a.signal_dbm, a.ipv4.len(), a.ipv6.len(), a.gateway.is_some(), a.rx, a.tx);
        }
        #[cfg(target_os = "linux")]
        println!("desktop prefers light: {:?}", crate::sys::desktop_light());
        let state = Arc::new(Mutex::new(SpeedTest::default()));
        start(state.clone(), egui::Context::default());
        for _ in 0..1200 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if !state.lock().unwrap().running {
                break;
            }
        }
        let s = state.lock().unwrap();
        println!("ping {:?} ms, jitter {:?} ms, down {:?} Mbps, up {:?} Mbps, server {:?}, error {:?}", s.ping_ms, s.jitter_ms, s.down_mbps, s.up_mbps, s.server, s.error);
        assert!(s.error.is_none() && s.down_mbps.is_some() && s.up_mbps.is_some() && s.ping_ms.is_some());
    }

    #[test]
    fn link_speeds_read_like_the_box() {
        assert_eq!([2500, 1000, 10000, 866, 2402, 100].map(link_speed), ["2.5 Gb/s", "1 Gb/s", "10 Gb/s", "866 Mb/s", "2.4 Gb/s", "100 Mb/s"]);
    }

    #[test]
    fn a_failing_connection_reports_why() {
        fn refused(_: bool, _: &AtomicU64, _: &AtomicBool) -> Result<(), String> {
            Err("refused".into())
        }
        assert_eq!(measure(false, 0.3, 2.0, refused, &|_| {}), Err("refused".into()));
    }

    #[test]
    fn latency_from_headers_and_timings() {
        let out = "HTTP/1.1 200 OK\r\ncolo: bos\r\nserver-timing: cfL4;desc=\"?proto=TCP&rtt=30000&min_rtt=16415\"\r\n\r\nT 0.051 0.299\n\
                   HTTP/1.1 200 OK\r\ncolo: BOS\r\nserver-timing: cfL4;desc=\"?proto=TCP&rtt=17000&min_rtt=16415\"\r\n\r\nT 0.0004 0.047\n\
                   HTTP/1.1 200 OK\r\nserver-timing: cfL4;desc=\"?proto=TCP&rtt=19000\"\r\n\r\nT 0.0003 0.038\n\
                   HTTP/1.1 200 OK\r\nserver-timing: cfL4;desc=\"?proto=TCP&rtt=18000\"\r\n\r\nT 0.0003 0.041\n";
        let l = parse_latency(out);
        assert_eq!(l.server.as_deref(), Some("BOS"));
        assert_eq!(l.ping_ms, Some(18.0)); // median of 17, 19, 18 (the first, 30, is the handshake)
        assert_eq!(l.jitter_ms, Some(1.5)); // |19-17| and |18-19|
        // no Server-Timing: request times instead
        let l = parse_latency("T 0.05 0.30\nT 0.001 0.041\nT 0.001 0.045\n");
        assert_eq!(l.ping_ms.map(|p| p.round()), Some(44.0));
        assert_eq!(parse_latency("curl: (6) Could not resolve host"), Latency::default());
    }

    #[test]
    fn newer_releases_are_told_from_older() {
        assert_eq!(version("v0.19.2"), Some([0, 19, 2]));
        assert_eq!(version("0.20.0"), Some([0, 20, 0]));
        for bad in ["", "v3.0.0-beta.18", "0.19", "0.19.1.2", "v0.x.1"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        let answer = |tag: &str, url: &str| format!(r#"{{"tag_name": "{tag}", "html_url": "{url}"}}"#);
        let page = "https://github.com/Kryzillo/cinder/releases/tag/v0.20.0";
        assert_eq!(newer_release(&answer("v0.20.0", page), "0.19.2"), Ok(Some(("0.20.0".into(), page.into()))));
        // 0.19.10 is newer than 0.19.9: numbers, not text
        assert!(newer_release(&answer("v0.19.10", page), "0.19.9").unwrap().is_some());
        assert_eq!(newer_release(&answer("v0.19.2", page), "0.19.2"), Ok(None));
        assert_eq!(newer_release(&answer("v0.19.1", page), "0.19.2"), Ok(None));
        // a page anywhere else is never opened
        let got = newer_release(&answer("v0.20.0", "https://example.com/x"), "0.19.2").unwrap().unwrap();
        assert_eq!(got.1, "https://github.com/Kryzillo/cinder/releases/latest");
        assert!(newer_release("not json", "0.19.2").is_err() && newer_release(&answer("v3.0.0-beta.18", page), "0.19.2").is_err());
    }
}
