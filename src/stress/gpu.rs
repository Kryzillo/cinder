//! The graphics load: a second copy of Cinder (`cinder --gpu-stress …`) that draws a heavy scene in its own window,
//! so a driver fault there can't take the main window down, and this side can tell a crash or a hang from outside.
//! `child` is that program; here are the levels, the lines the two exchange, and the side that starts and watches it.

mod child;

use super::{Beat, Load};
use crate::sampler::Info;
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// The workloads to pick from: name, and what it does.
pub const LEVELS: [(&str, &str); 4] = [
    ("Light", "A 1280×720 scene, drawn about a third of the time: a gentle warm-up that leaves the card room to spare."),
    ("Medium", "A 1920×1080 scene, drawn about two thirds of the time."),
    ("Heavy", "A 2560×1440 scene, drawn without a pause: the card is kept fully busy."),
    ("Extreme", "A 3840×2160 scene with twice the work in every pixel, drawn without a pause: full load on a high-end card, and the most heat."),
];

/// What one level draws: the off-screen picture's size, the arithmetic steps in every pixel, and the share of the
/// time the card is kept drawing (1.0 = without a pause).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Scene {
    w: u32,
    h: u32,
    steps: u32,
    duty: f32,
}

/// `LEVELS`, as the test program draws them.
const SCENES: [Scene; 4] = [
    Scene { w: 1280, h: 720, steps: 32, duty: 0.35 },
    Scene { w: 1920, h: 1080, steps: 48, duty: 0.7 },
    Scene { w: 2560, h: 1440, steps: 64, duty: 1.0 },
    Scene { w: 3840, h: 2160, steps: 128, duty: 1.0 },
];

/// What `Beat::work` counts: full redraws of the level's scene. The score (passes a second) compares runs of one
/// level on one PC, and nothing else.
pub const UNIT: &str = "passes";

/// What this test can't do, shown on the page.
pub const LIMITS: &[&str] = &[
    "It is one synthetic scene: a game or another test can load the card differently, and fail where this one passes.",
    "Wrong pixels (artefacts) aren't detected: watch the test window for flicker, sparkles or blocks yourself.",
    "Video memory isn't filled or checked for errors.",
    "Crashes, hangs and driver resets are detected; a reset is only confirmed where the system reports one (Linux 6.14 or newer, or Windows' event log).",
    "Scores compare runs of the same level on the same PC. They don't compare between levels, with other PCs' drivers, or with other tools.",
    "It draws with OpenGL on Linux and Direct3D 12 on Windows, so scores from the two systems don't compare either.",
    "Light and Medium pause between frames on purpose, and other programs drawing at the same time take a share of the card.",
    "Leave the test window visible for scores you want to compare: minimised or covered it gets its turn less often, and the score is lower.",
    #[cfg(not(windows))]
    "The PC must stay awake for the whole test: Cinder doesn't keep it from going to sleep, and ends the test if it does. Turn automatic sleep off before you leave a long test alone.",
    #[cfg(not(windows))]
    "On a PC with two graphics cards the desktop decides which one draws. Cinder asks for the card it shows and ends the test if another maker's card, or an NVIDIA card of another name, answered. Between two AMD or two Intel cards it relies on the driver doing as asked.",
    #[cfg(not(windows))]
    "It doesn't run on a PC with two NVIDIA cards that NVIDIA's driver gives the same name, which it also does for some versions of a card (a GeForce RTX 4060 Ti with 8 GB and one with 16 GB): Cinder can't tell which of them would be loaded, so it might watch the wrong one's temperature.",
    #[cfg(windows)]
    "It doesn't run on a PC with two graphics cards of the same model number, which close relatives share too (a Radeon RX 9070 and a 9070 XT): Cinder can't tell which of them Windows would load, so it might watch the wrong one's temperature.",
];

/// The `--gpu-stress` program itself: `Some(exit code)` when `args` asked for it. `--gpu-stress <level> <seconds>
/// [<card>]`, the seconds being the test's length and the card its PCI ids ("1002:744c"); 10 for anything else after
/// the flag, and when it wasn't started by Cinder (its input isn't a pipe).
pub fn run_mode(args: &[String]) -> Option<i32> {
    if args.first()? != "--gpu-stress" {
        return None;
    }
    Some(child::parse(&args[1..]).map_or(10, child::run))
}

/// One line the test program prints for this side.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    /// Drawing has started, on this renderer ("AMD Radeon RX 7900 XTX (radeonsi, …)").
    Ready(String),
    /// Frames shown and passes drawn since the start.
    Beat(u64, u64),
    /// The driver took the drawing away (it reset, or the card went away), as the driver put it.
    Lost(String),
    /// The test can't run, and why, as a sentence for the user; the program exits after saying so.
    Fatal(String),
    /// The user closed the test window.
    Closed,
}

impl Line {
    fn text(&self) -> String {
        // one line each, whatever a driver put in its name
        let flat = |s: &str| s.replace(['\n', '\r'], " ");
        match self {
            Line::Ready(r) => format!("ready {}", flat(r)),
            Line::Beat(frames, passes) => format!("beat {frames} {passes}"),
            Line::Lost(why) => format!("lost {}", flat(why)),
            Line::Fatal(why) => format!("fatal {}", flat(why)),
            Line::Closed => "closed".into(),
        }
    }

    /// None for anything else on the program's output (a driver's own chatter).
    fn parse(line: &str) -> Option<Line> {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        Some(match word {
            "ready" => Line::Ready(rest.into()),
            "beat" => {
                let (frames, passes) = rest.split_once(' ')?;
                Line::Beat(frames.parse().ok()?, passes.parse().ok()?)
            }
            "lost" => Line::Lost(rest.into()),
            "fatal" if !rest.is_empty() => Line::Fatal(rest.into()),
            "closed" if rest.is_empty() => Line::Closed,
            _ => return None,
        })
    }
}

/// How long the program may take to open its window and build its scene, and how long it may go without finishing
/// a pass once it draws, before this side calls it stuck.
const START_S: f32 = 30.0;
const HANG_S: f32 = 10.0;

/// Why a program that has shown no progress for `quiet_s` seconds counts as stuck, if it does.
fn stuck(ready: bool, quiet_s: f32) -> Option<&'static str> {
    match ready {
        false if quiet_s >= START_S => Some("The test window didn't open within 30 seconds."),
        true if quiet_s >= HANG_S => Some("The graphics card or its driver stopped responding: the test drew nothing for 10 seconds."),
        _ => None,
    }
}

/// How the test program ended, as the system reports it: an exit code, or on Linux the signal that killed it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Exit {
    code: Option<i32>,
    signal: Option<i32>,
}

impl From<std::process::ExitStatus> for Exit {
    fn from(status: std::process::ExitStatus) -> Self {
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Exit { code: status.code(), signal }
    }
}

/// What the program said before it ended, that explains the ending.
#[derive(Default)]
struct Said {
    closed: bool,
    fatal: Option<String>,
    lost: Option<String>,
}

/// Why the program ended by itself, as a sentence for the user, and whether that's a fault of the card or its
/// driver (a crash or a reset) rather than something ordinary (the window was closed, the test couldn't run here).
fn ended(exit: Exit, said: &Said) -> (String, bool) {
    if let Some(why) = &said.lost {
        return (format!("The graphics driver took the test's drawing away under load: it reset, or the card stopped answering ({why})."), true);
    }
    if let Some(why) = &said.fatal {
        return (why.clone(), false);
    }
    if said.closed {
        return ("The test window was closed.".into(), false);
    }
    match (exit.signal, exit.code) {
        // ended from outside (the system ran out of memory, a task manager): not the card's doing
        (Some(s @ (9 | 15)), _) => (format!("The test program was ended by the system or another program (signal {s})."), false),
        (Some(s), _) => (format!("The test program crashed (signal {s}): the graphics driver may have failed under load."), true),
        (None, Some(0)) => ("The test program ended by itself.".into(), false),
        // Windows' crash codes (an access violation is 0xC0000005) are the ones from 0xC0000000 up
        (None, Some(c)) if c as u32 >= 0xC000_0000 => (format!("The test program crashed (Windows error 0x{:08X}): the graphics driver may have failed under load.", c as u32), true),
        (None, Some(c)) => (format!("The test program stopped with an error (exit code {c})."), false),
        (None, None) => ("The test program ended, and the system didn't say how.".into(), false),
    }
}

/// A kernel device event (a uevent's NUL-separated `KEY=value` block) saying the driver of the graphics card at
/// PCI address `key` reset it or gave up on it, as a sentence for the user: DRM's `WEDGED=` (Linux 6.14 on; amdgpu
/// sends `none` after a reset it recovered from), or i915's older `RESET=1`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn reset_event(msg: &[u8], key: &str) -> Option<String> {
    let text = String::from_utf8_lossy(msg);
    let field = |name: &str| text.split('\0').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='));
    // the card's own node (…/0000:03:00.0/drm/card0), not a device that merely sits behind the same bridge
    if key.is_empty() || field("SUBSYSTEM") != Some("drm") || !field("DEVPATH")?.contains(&format!("/{key}/drm/")) {
        return None;
    }
    match (field("WEDGED"), field("RESET")) {
        (Some("none"), _) => Some("The system reported that the graphics driver reset the card during the test, and recovered.".into()),
        (Some(needs), _) => Some(format!("The system reported that the graphics driver gave up on the card during the test (to recover it needs: {}).", needs.replace(',', ", "))),
        (None, Some("1")) => Some("The system reported that the graphics driver reset the card during the test.".into()),
        _ => None,
    }
}

/// The kernel's device events, heard on a netlink socket: any user may listen.
#[cfg(target_os = "linux")]
struct Uevents(std::os::fd::OwnedFd);

#[cfg(target_os = "linux")]
impl Uevents {
    /// None when the socket can't be had (a sandbox without netlink): then resets show only through the program.
    fn open() -> Option<Self> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        // SAFETY: plain socket calls; the descriptor is owned (and closed) by the OwnedFd from the moment it exists,
        // and the address is a zeroed, then filled, sockaddr_nl of the size passed
        unsafe {
            let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK, libc::NETLINK_KOBJECT_UEVENT);
            if fd < 0 {
                return None;
            }
            let fd = OwnedFd::from_raw_fd(fd);
            let mut addr: libc::sockaddr_nl = std::mem::zeroed();
            addr.nl_family = libc::AF_NETLINK as libc::sa_family_t;
            addr.nl_groups = 1; // the kernel's own events, not udev's copies of them
            (libc::bind(fd.as_raw_fd(), (&raw const addr).cast(), size_of::<libc::sockaddr_nl>() as libc::socklen_t) == 0).then_some(Uevents(fd))
        }
    }

    /// The events that arrived since the last call. Only the kernel's: another program can't fake a reset.
    fn drain(&self) -> Vec<Vec<u8>> {
        use std::os::fd::AsRawFd;
        let mut out = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            // SAFETY: the buffer and the address are this frame's, with their true sizes; the socket doesn't block
            let (n, from) = unsafe {
                let mut from: libc::sockaddr_nl = std::mem::zeroed();
                let mut len = size_of::<libc::sockaddr_nl>() as libc::socklen_t;
                (libc::recvfrom(self.0.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0, (&raw mut from).cast(), &mut len), from)
            };
            if n <= 0 {
                return out;
            }
            if from.nl_pid == 0 {
                out.push(buf[..n as usize].to_vec());
            }
        }
    }
}

/// The event log filter for Windows' "display driver stopped responding and has successfully recovered" (source
/// Display, event 4101) in the last `age_s` seconds.
#[cfg_attr(not(windows), allow(dead_code))]
fn reset_query(age_s: u64) -> String {
    format!("*[System[Provider[@Name='Display'] and EventID=4101 and TimeCreated[timediff(@SystemTime) <= {}]]]", age_s.saturating_mul(1000))
}

/// From `wevtutil`'s XML for that filter: the sentence for the user, naming the driver the event names. None when
/// the log holds no such event.
#[cfg_attr(not(windows), allow(dead_code))]
fn display_reset(xml: &str) -> Option<String> {
    let event = &xml[xml.find("<Event")?..];
    let driver = event.split_once("<Data>").and_then(|(_, rest)| rest.split_once("</Data>")).map(|(d, _)| d.trim()).filter(|d| !d.is_empty() && d.len() < 64 && !d.contains('<'));
    Some(format!("Windows logged that the display driver{} stopped responding during the test and was restarted (event 4101).", driver.map(|d| format!(" ({d})")).unwrap_or_default()))
}

/// Windows' record of a display driver reset since the test began, if it kept one. Runs `wevtutil`, so it's only
/// asked when the test program has already ended badly.
#[cfg(windows)]
fn windows_reset(began: Instant) -> Option<String> {
    let mut ask = crate::sys::quiet(r"System32\wevtutil.exe");
    ask.args(["qe", "System", "/c:1", "/rd:true", "/f:xml"]).arg(format!("/q:{}", reset_query(began.elapsed().as_secs() + 5)));
    // asked from a thread of its own and given five seconds: an event log that doesn't answer mustn't hang the runner
    let (tx, rx) = channel();
    std::thread::spawn(move || tx.send(ask.output()));
    let out = rx.recv_timeout(Duration::from_secs(5)).ok()?.ok()?;
    display_reset(&String::from_utf8_lossy(&out.stdout)).filter(|_| out.status.success())
}

/// "1002:744c" from `Info::gpu_ids` ("1002:744c rev c8 · board …"), for the program to find the card by.
fn card_ids(gpu_ids: &str) -> Option<&str> {
    gpu_ids.get(..9).filter(|ids| child::card(ids).is_some())
}

/// Whether an OpenGL renderer's name plausibly belongs to a card of PCI vendor `vendor` ("1002"): how a PC with
/// two cards is caught drawing the test on the other one. An unknown maker passes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn renderer_fits(vendor: &str, renderer: &str) -> bool {
    let r = renderer.to_ascii_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| r.contains(w));
    match vendor {
        "1002" => any(&["amd", "radeon", "ati "]),
        "10de" => any(&["nvidia", "geforce", "quadro", "nouveau", "nv"]),
        "8086" => any(&["intel"]),
        _ => true,
    }
}

/// Whether NVIDIA's OpenGL renderer ("NVIDIA GeForce RTX 4070/PCIe/SSE2") is the card its driver library calls `name`:
/// how two NVIDIA cards are told apart. The whole name counts ("RTX 4070" is also the start of "RTX 4070 Ti"); a
/// renderer in any other form passes.
fn nvidia_fits(name: &str, renderer: &str) -> bool {
    renderer.split_once("/PCIe").is_none_or(|(card, _)| card.trim_start_matches("NVIDIA ") == name.trim_start_matches("NVIDIA "))
}

/// The names of the shown card and of a second one in the PC that it can't be told from once the test is sent off: the
/// test would then run with its limits watching what may be the idle one. The test on Windows finds its card by the PCI
/// ids, which different models can share, and NVIDIA's own driver on Linux gives nothing but its name for a card to
/// check; Mesa is given the card's address.
fn twin(info: &Info, windows: bool) -> Option<(&str, &str)> {
    let (key, name) = info.gpus.iter().find(|g| g.0 == info.gpu_key)?;
    let same = |i: usize, other: &str| if windows { info.gpu_models.get(i).map(String::as_str) == card_ids(&info.gpu_ids) } else { info.gpu_driver.starts_with("NVIDIA") && other == name };
    info.gpus.iter().enumerate().find(|(i, g)| g.0 != *key && same(*i, &g.1)).map(|(_, g)| (name.as_str(), g.1.as_str()))
}

/// The environment that makes OpenGL draw on the card at PCI address `key` rather than the desktop's default one:
/// Mesa's DRI_PRIME takes the card's PCI tag, NVIDIA's own driver its render-offload switches.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn offload_env(key: &str, driver: &str) -> Vec<(&'static str, String)> {
    if driver.starts_with("NVIDIA") {
        vec![("__NV_PRIME_RENDER_OFFLOAD", "1".into()), ("__GLX_VENDOR_LIBRARY_NAME", "nvidia".into())]
    } else {
        vec![("DRI_PRIME", format!("pci-{}", key.replace([':', '.'], "_")))]
    }
}

/// The running test program, as the runner holds it.
struct Running {
    child: Child,
    /// Closing it tells the program to leave.
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    ready: bool,
    passes: u64,
    /// When it last showed progress: its start, then each time a pass was finished.
    alive: Instant,
    #[cfg(windows)]
    began: Instant,
    said: Said,
    /// Why it ended by itself, once it has, and whether that was the user closing its window.
    dead: Option<String>,
    closed: bool,
    stopped: bool,
    /// The card's PCI vendor, when the PC has more than one card and the renderer's name is worth checking.
    expect: Option<String>,
    /// The card's name in NVIDIA's words, when the PC has another NVIDIA card that could answer instead.
    named: Option<String>,
    #[cfg(target_os = "linux")]
    key: String,
    #[cfg(target_os = "linux")]
    uevents: Option<Uevents>,
}

impl Running {
    fn hear(&mut self, line: &str) {
        match Line::parse(line) {
            Some(Line::Ready(renderer)) => {
                (self.ready, self.alive) = (true, Instant::now());
                if self.expect.as_deref().is_some_and(|vendor| !renderer_fits(vendor, &renderer)) || self.named.as_deref().is_some_and(|name| !nvidia_fits(name, &renderer)) {
                    // the limits would be watching a card that isn't loaded
                    self.said.fatal = Some(format!("This PC's desktop drew the test on “{renderer}”, which isn't the graphics card Cinder shows. No temperature limit could stop it there, so Cinder ended the test. To test the card it was drawn on, pick that one in Settings → Troubleshooting → Graphics card."));
                    end(&mut self.child);
                }
            }
            Some(Line::Beat(_, passes)) if passes > self.passes => (self.passes, self.alive) = (passes, Instant::now()),
            Some(Line::Lost(why)) => self.said.lost = Some(why),
            Some(Line::Fatal(why)) => self.said.fatal = Some(why),
            Some(Line::Closed) => self.said.closed = true,
            Some(Line::Beat(..)) | None => {}
        }
    }
}

impl Load for Running {
    fn beat(&mut self) -> Beat {
        let mut errors = Vec::new();
        let lines: Vec<String> = self.lines.try_iter().collect();
        for line in lines {
            self.hear(&line);
        }
        if self.dead.is_none() && !self.stopped {
            let ending = match self.child.try_wait() {
                Ok(Some(status)) => {
                    // its last words may still be on their way through the pipe, which closes right after
                    while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(500)) {
                        self.hear(&line);
                    }
                    Some(ended(status.into(), &self.said))
                }
                Ok(None) => stuck(self.ready, self.alive.elapsed().as_secs_f32()).map(|why| {
                    end(&mut self.child);
                    (why.to_string(), true)
                }),
                Err(_) => None,
            };
            if let Some((why, fault)) = ending {
                // a fault is also a problem the test found, not only the reason it's over
                if fault {
                    errors.push(why.clone());
                    // Windows writes its record of a driver reset a moment after the program notices one
                    #[cfg(windows)]
                    {
                        std::thread::sleep(Duration::from_secs(2));
                        errors.extend(windows_reset(self.began));
                    }
                }
                // (`ended` puts a lost device and a test that couldn't run before the window being closed)
                self.closed = !fault && self.said.closed && self.said.fatal.is_none();
                self.dead = Some(why);
            }
        }
        #[cfg(target_os = "linux")]
        errors.extend(self.uevents.iter().flat_map(Uevents::drain).filter_map(|msg| reset_event(&msg, &self.key)));
        Beat { work: self.passes as f64, errors, dead: self.dead.clone(), closed: self.closed }
    }

    fn stop(&mut self) {
        // once is enough, also for a program that `end` couldn't get rid of: the window may be waiting to close
        if std::mem::replace(&mut self.stopped, true) || self.dead.is_some() {
            return;
        }
        self.stdin = None;
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until && matches!(self.child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(20));
        }
        end(&mut self.child);
    }
}

/// Kills the test program and waits for it to be gone, for two seconds at most: a graphics driver that hangs can
/// keep a killed program from leaving, and the runner (which the window waits for when it closes) mustn't hang too.
/// shortcut: a program still held after that is left behind unreaped until Cinder closes; hand it to a thread that
/// waits for it if that is ever seen
fn end(child: &mut Child) {
    let _ = child.kill();
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until && matches!(child.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts the load on the graphics card Cinder shows (`info`), at `LEVELS[level]`, for a test of `secs` seconds.
pub fn start(level: usize, secs: u32, info: &Info) -> Result<Box<dyn Load>, String> {
    if crate::diag::safe_on() {
        return Err("The graphics stress test is off in safe mode, which is there because the graphics driver gave trouble.".into());
    }
    let exe = crate::setup::program().map_err(|e| format!("Couldn't find Cinder's own program to start the test with: {e}."))?;
    spawn(&exe, level, secs, info).map(|r| Box::new(r) as Box<dyn Load>)
}

/// Runs `exe --gpu-stress` for the card in `info`, with its input and output piped here. The program is told the
/// test's length, and leaves by itself a little after it even if this side has hung and can't tell it to.
fn spawn(exe: &std::path::Path, level: usize, secs: u32, info: &Info) -> Result<Running, String> {
    if level >= LEVELS.len() {
        return Err("That graphics test level doesn't exist.".into());
    }
    if info.gpu_key.is_empty() {
        return Err("No graphics card was found to test.".into());
    }
    if let Some((name, other)) = twin(info, cfg!(windows)) {
        return Err(format!("Cinder can't tell this PC's “{name}” from its other graphics card, “{other}”, once the test runs. It might watch the wrong one's temperature, so it doesn't run the test."));
    }
    // (a laptop with one NVIDIA card has nothing to tell apart: the maker is enough there)
    #[cfg(target_os = "linux")]
    let nvidia = |key: &str| std::fs::read_to_string(crate::sys::sys(&format!("/sys/bus/pci/devices/{key}/vendor"))).is_ok_and(|v| v.trim() == "0x10de");
    let mut cmd = Command::new(exe);
    cmd.arg("--gpu-stress").arg(level.to_string()).arg(secs.to_string()).args(card_ids(&info.gpu_ids));
    #[cfg(target_os = "linux")]
    cmd.envs(offload_env(&info.gpu_key, &info.gpu_driver));
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("Couldn't start the test program: {e}."))?;
    let (stdin, out) = (child.stdin.take(), child.stdout.take().expect("piped above"));
    let (tx, lines) = channel();
    std::thread::spawn(move || {
        // bytes, not text: a driver's odd characters mustn't stop the reading
        for line in BufReader::new(out).split(b'\n').map_while(Result::ok) {
            if tx.send(String::from_utf8_lossy(&line).trim_end().to_string()).is_err() {
                break;
            }
        }
    });
    let now = Instant::now();
    Ok(Running {
        child,
        stdin,
        lines,
        ready: false,
        passes: 0,
        alive: now,
        #[cfg(windows)]
        began: now,
        said: Said::default(),
        dead: None,
        closed: false,
        stopped: false,
        expect: (cfg!(target_os = "linux") && info.gpus.len() > 1).then(|| info.gpu_ids.chars().take(4).collect()),
        #[cfg(target_os = "linux")]
        named: (info.gpu_driver.starts_with("NVIDIA") && info.gpus.iter().any(|g| g.0 != info.gpu_key && nvidia(&g.0))).then(|| info.gpu_name.clone()),
        #[cfg(not(target_os = "linux"))]
        named: None,
        #[cfg(target_os = "linux")]
        key: info.gpu_key.clone(),
        #[cfg(target_os = "linux")]
        uevents: Uevents::open(),
    })
}

/// The test window's contents with made-up figures, for the screenshot tests: show it in a 480×320 window.
#[cfg(test)]
pub fn demo(ui: &mut egui::Ui) {
    child::demo(ui);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_get_heavier_and_say_what_they_draw() {
        assert_eq!(LEVELS.len(), SCENES.len());
        for (i, ((name, about), s)) in LEVELS.iter().zip(SCENES).enumerate() {
            assert!(!name.is_empty() && about.ends_with('.'), "{name}");
            // the description names the picture's real size
            assert!(about.contains(&format!("{}×{}", s.w, s.h)), "{name}: {about}");
            assert!(s.duty > 0.0 && s.duty <= 1.0 && s.steps > 0 && s.w <= 8192 && s.h <= 8192, "{name}");
            assert_eq!(about.contains("without a pause"), s.duty == 1.0, "{name}");
            if let Some(prev) = i.checked_sub(1).map(|p| SCENES[p]) {
                assert!(s.w * s.h > prev.w * prev.h && s.steps > prev.steps && s.duty >= prev.duty, "{name} is heavier than the level before");
            }
        }
        // gentle at one end, flat out at the other
        assert!(SCENES[0].duty < 0.5 && SCENES[3].duty == 1.0);
        assert!(!LIMITS.is_empty() && LIMITS.iter().all(|l| l.ends_with('.')) && !UNIT.is_empty());
    }

    #[test]
    fn lines_survive_the_pipe() {
        let lines = [
            Line::Ready("AMD Radeon RX 7900 XTX (radeonsi, navi31, LLVM 20.1, DRM 3.64)".into()),
            Line::Beat(0, 0),
            Line::Beat(1234, u64::MAX),
            Line::Lost("OpenGL reported a lost context".into()),
            Line::Fatal("This PC is drawing with a software renderer.".into()),
            Line::Closed,
        ];
        for l in lines {
            assert_eq!(Line::parse(&l.text()), Some(l.clone()), "{l:?}");
            assert!(!l.text().contains('\n'));
        }
        // a name with a line break in it still makes one line
        assert_eq!(Line::Ready("two\nlines".into()).text(), "ready two lines");
    }

    #[test]
    fn other_output_isnt_taken_for_a_line() {
        for junk in ["", " ", "beat", "beat 1", "beat x 2", "beat 1 -2", "beat 1 2 3", "beat 1 18446744073709551616", "beat 1.5 2", "fatal", "closed now", "BEAT 1 2", "MESA: warning", "libEGL warning: beat 1 2", "ready\0", "\u{0}beat 1 2"] {
            assert_eq!(Line::parse(junk), None, "{junk:?}");
        }
        assert_eq!(Line::parse("ready"), Some(Line::Ready(String::new())));
    }

    #[test]
    fn a_quiet_program_is_given_time_then_called_stuck() {
        // (drawing yet?, seconds without progress) → stuck?
        for (ready, quiet, want) in [(false, 0.0, false), (false, 29.9, false), (false, 30.0, true), (true, 0.4, false), (true, 9.9, false), (true, 10.0, true), (true, 3600.0, true), (true, f32::NAN, false)] {
            assert_eq!(stuck(ready, quiet).is_some(), want, "{ready} {quiet}");
        }
        assert!(stuck(true, 10.0).unwrap().contains("stopped responding"));
        assert!(stuck(false, 30.0).unwrap().contains("didn't open"));
    }

    #[test]
    fn endings_are_told_apart() {
        let exit = |code, signal| Exit { code, signal };
        let said = |closed, fatal: Option<&str>, lost: Option<&str>| Said { closed, fatal: fatal.map(String::from), lost: lost.map(String::from) };
        // (how it ended, what it said) → (words in the reason, a fault?)
        let cases = [
            (exit(Some(0), None), said(true, None, None), "window was closed", false),
            (exit(Some(1), None), said(false, Some("This PC is drawing with a software renderer."), None), "software renderer", false),
            (exit(Some(1), None), said(false, None, Some("OpenGL reported a lost context")), "took the test's drawing away", true),
            // a lost context outranks whatever came after it
            (exit(None, Some(6)), said(true, Some("x"), Some("device removed")), "device removed", true),
            (exit(None, Some(11)), said(false, None, None), "crashed (signal 11)", true),
            (exit(None, Some(6)), said(false, None, None), "crashed (signal 6)", true),
            (exit(None, Some(9)), said(false, None, None), "ended by the system", false),
            (exit(None, Some(15)), said(false, None, None), "ended by the system", false),
            (exit(Some(0xC0000005u32 as i32), None), said(false, None, None), "0xC0000005", true),
            (exit(Some(0xC0000409u32 as i32), None), said(false, None, None), "crashed", true),
            (exit(Some(0), None), said(false, None, None), "ended by itself", false),
            (exit(Some(3), None), said(false, None, None), "exit code 3", false),
            (exit(Some(-1), None), said(false, None, None), "crashed", true),
            (exit(None, None), said(false, None, None), "didn't say how", false),
        ];
        for (e, s, words, fault) in cases {
            let (why, is_fault) = ended(e, &s);
            assert!(why.contains(words) && why.ends_with('.'), "{e:?}: {why}");
            assert_eq!(is_fault, fault, "{e:?}: {why}");
        }
    }

    /// A uevent as the kernel sends it: a header line, then `KEY=value` fields, each ended by a NUL.
    fn uevent(fields: &[&str]) -> Vec<u8> {
        fields.iter().flat_map(|f| f.bytes().chain([0])).collect()
    }

    #[test]
    fn driver_resets_are_heard_for_the_card_under_test() {
        let card = "/devices/pci0000:00/0000:00:01.0/0000:01:00.0/0000:02:00.0/0000:03:00.0/drm/card0";
        let event = |extra: &[&str]| {
            let (head, path) = (format!("change@{card}"), format!("DEVPATH={card}"));
            let mut fields = vec![head.as_str(), "ACTION=change", path.as_str(), "SUBSYSTEM=drm"];
            fields.extend_from_slice(extra);
            fields.extend(["DEVNAME=/dev/dri/card0", "DEVTYPE=drm_minor", "SEQNUM=5120"]);
            uevent(&fields)
        };
        let key = "0000:03:00.0";
        assert!(reset_event(&event(&["WEDGED=none"]), key).unwrap().contains("recovered"));
        assert!(reset_event(&event(&["WEDGED=none", "PID=4321", "TASK=cinder"]), key).unwrap().contains("recovered"));
        assert!(reset_event(&event(&["WEDGED=rebind,bus-reset"]), key).unwrap().contains("rebind, bus-reset"));
        assert!(reset_event(&event(&["ERROR=1"]), key).is_none());
        assert!(reset_event(&event(&["RESET=1"]), key).unwrap().contains("reset the card"));
        // ordinary events on the card: a monitor plugged in, i915's "error cleared"
        for extra in [&["HOTPLUG=1"][..], &["RESET=0"], &["ERROR=0"], &["RESET_COUNT=1"], &["XWEDGED=none"], &[]] {
            assert_eq!(reset_event(&event(extra), key), None, "{extra:?}");
        }
        // another card, a bridge on the way to ours, another subsystem, no card to match
        assert_eq!(reset_event(&event(&["WEDGED=none"]), "0000:04:00.0"), None);
        assert_eq!(reset_event(&event(&["WEDGED=none"]), "0000:02:00.0"), None);
        assert_eq!(reset_event(&event(&["WEDGED=none"]), "0000:03:00"), None);
        assert_eq!(reset_event(&event(&["WEDGED=none"]), ""), None);
        assert_eq!(reset_event(&uevent(&["change@/x", "DEVPATH=/devices/pci0000:00/0000:03:00.0/usb1", "SUBSYSTEM=usb", "WEDGED=none"]), key), None);
    }

    #[test]
    fn broken_device_events_are_ignored() {
        let key = "0000:03:00.0";
        for junk in [&b""[..], b"\0\0\0", b"WEDGED=none", b"SUBSYSTEM=drm\0WEDGED=none\0", b"libudev\0\xfe\xed\xca\xfe", b"\xff\xfe\xfd", b"DEVPATH\0SUBSYSTEM\0WEDGED\0", b"DEVPATH=\0SUBSYSTEM=drm\0WEDGED=none\0"] {
            assert_eq!(reset_event(junk, key), None, "{junk:?}");
        }
        // no trailing NUL, fields in another order
        assert!(reset_event(b"WEDGED=none\0SUBSYSTEM=drm\0DEVPATH=/devices/0000:03:00.0/drm/card1", key).is_some());
    }

    #[test]
    fn windows_event_log_answers_are_read() {
        assert_eq!(reset_query(90), "*[System[Provider[@Name='Display'] and EventID=4101 and TimeCreated[timediff(@SystemTime) <= 90000]]]");
        assert!(reset_query(u64::MAX).contains(&u64::MAX.to_string()));
        let xml = "<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Display'/><EventID Qualifiers='0'>4101</EventID><Level>3</Level><Task>0</Task><Keywords>0x80000000000000</Keywords><TimeCreated SystemTime='2026-01-01T00:00:00.000000000Z'/><EventRecordID>1</EventRecordID><Channel>System</Channel><Computer>PC</Computer><Security/></System><EventData><Data>amdwddmg</Data><Data></Data><Binary>000000000100000000000000050010C0</Binary></EventData></Event>";
        assert_eq!(display_reset(xml).unwrap(), "Windows logged that the display driver (amdwddmg) stopped responding during the test and was restarted (event 4101).");
        // no driver named, or something that isn't a name: still an event
        for odd in ["<Event><System/></Event>", "<Event><EventData><Data></Data></EventData></Event>", "<Event><EventData><Data><Evil/></Data></EventData></Event>", "<Event><Data>"] {
            assert_eq!(display_reset(odd).unwrap(), "Windows logged that the display driver stopped responding during the test and was restarted (event 4101).", "{odd}");
        }
        // nothing logged: wevtutil prints nothing, or an error
        for none in ["", "\r\n", "Failed to open the event query.", "<Even"] {
            assert_eq!(display_reset(none), None, "{none:?}");
        }
    }

    #[test]
    fn the_card_is_named_to_the_program_by_its_ids() {
        assert_eq!(card_ids("1002:744c rev c8 · board 1eae:7901"), Some("1002:744c"));
        assert_eq!(card_ids("10de:2684"), Some("10de:2684"));
        for bad in ["", "1002", "1002:744", "1002-744c rev", "zzzz:744c rev c8", "·········"] {
            assert_eq!(card_ids(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_renderer_on_the_other_card_is_noticed() {
        // (the card's maker, the renderer that answered) → the same card?
        let cases = [
            ("1002", "AMD Radeon RX 7900 XTX (radeonsi, navi31, LLVM 20.1.8, DRM 3.64, 6.16.0)", true),
            ("1002", "Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)", false),
            ("8086", "Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)", true),
            ("8086", "AMD Radeon RX 7900 XTX (radeonsi, navi31, LLVM 20.1.8, DRM 3.64, 6.16.0)", false),
            ("10de", "NVIDIA GeForce RTX 4070/PCIe/SSE2", true),
            ("10de", "NV167", true),
            ("10de", "Mesa Intel(R) Arc(tm) A770 Graphics (DG2)", false),
            ("10de", "AMD Radeon 780M (radeonsi, phoenix, LLVM 19.1.0, DRM 3.59, 6.11.0)", false),
            ("1002", "zink Vulkan 1.4(AMD Radeon RX 7600 (RADV NAVI33) (MESA_RADV))", true),
            // a maker Cinder has no words for is given the benefit of the doubt
            ("1a03", "llvmpipe (LLVM 20.1.8, 256 bits)", true),
            ("", "", true),
        ];
        for (vendor, renderer, same) in cases {
            assert_eq!(renderer_fits(vendor, renderer), same, "{vendor} {renderer}");
        }
    }

    #[test]
    fn two_cards_of_one_maker_are_told_apart_or_the_test_doesnt_run() {
        // (the card's name from NVIDIA's library, the renderer that answered) → the same card?
        for (name, renderer, same) in [
            ("NVIDIA GeForce RTX 4090", "NVIDIA GeForce RTX 4090/PCIe/SSE2", true),
            ("NVIDIA GeForce RTX 4090", "NVIDIA GeForce RTX 3060/PCIe/SSE2", false),
            ("NVIDIA GeForce RTX 4070", "NVIDIA GeForce RTX 4070 Ti/PCIe/SSE2", false),
            ("NVIDIA GeForce RTX 4070 Ti", "NVIDIA GeForce RTX 4070/PCIe/SSE2", false),
            // older drivers leave the maker out
            ("GeForce GTX 1080", "GeForce GTX 1080/PCIe/SSE2", true),
            ("NVIDIA GeForce GTX 1080", "GeForce GTX 1080/PCIe/SSE2", true),
            // not in the form NVIDIA's driver uses: nothing to compare
            ("NVIDIA GeForce RTX 4090", "NV192", true),
        ] {
            assert_eq!(nvidia_fits(name, renderer), same, "{name} {renderer}");
        }
        // the second card is the one shown
        let pc = |driver: &str, cards: [(&str, &str); 2]| Info {
            gpu_key: "0000:02:00.0".into(),
            gpu_ids: format!("{} rev a1 · board 1043:0000", cards[1].1),
            gpu_driver: driver.into(),
            gpus: vec![("0000:01:00.0".into(), cards[0].0.into()), ("0000:02:00.0".into(), cards[1].0.into())],
            gpu_models: cards.map(|c| c.1.to_string()).into(),
            ..Default::default()
        };
        let (nv, amd) = ("NVIDIA 580.95", "32.0.21030.2001");
        let (rtx3060, lhr, rtx4090) = (("NVIDIA GeForce RTX 3060", "10de:2503"), ("NVIDIA GeForce RTX 3060", "10de:2504"), ("NVIDIA GeForce RTX 4090", "10de:2684"));
        let (xt, rx9070, rx7600) = (("AMD Radeon RX 9070 XT", "1002:7550"), ("AMD Radeon RX 9070", "1002:7550"), ("AMD Radeon RX 7600", "1002:7480"));
        // (driver, the two cards, on Windows?) → too alike to run?
        for (driver, cards, windows, alike) in [
            // NVIDIA's driver on Linux answers with a name, the same one for two versions of a card
            (nv, [rtx3060, rtx3060], false, true),
            (nv, [rtx3060, lhr], false, true),
            (nv, [rtx4090, rtx3060], false, false),
            // Mesa is sent to the card's address
            ("nouveau 6.16", [rtx3060, rtx3060], false, false),
            ("amdgpu 6.16", [xt, rx9070], false, false),
            // Windows is asked by the ids: two models can share them, and one name can have two
            (nv, [rtx3060, rtx3060], true, true),
            (nv, [rtx3060, lhr], true, false),
            (nv, [rtx4090, rtx3060], true, false),
            (amd, [xt, rx9070], true, true),
            (amd, [rx7600, rx9070], true, false),
        ] {
            let want = alike.then_some((cards[1].0, cards[0].0));
            assert_eq!(twin(&pc(driver, cards), windows), want, "{driver} {cards:?} {windows}");
        }
        // one card listed twice is one card
        let mut once = pc(nv, [rtx3060, rtx3060]);
        once.gpus[0].0 = once.gpu_key.clone();
        assert!(twin(&once, true).is_none() && twin(&once, false).is_none() && twin(&Info::default(), true).is_none());
        // and nothing is started then
        let why = spawn(std::path::Path::new("/nonexistent/cinder"), 0, 60, &pc(nv, [rtx3060, rtx3060])).err().unwrap();
        assert!(why.starts_with("Cinder can't tell this PC's “NVIDIA GeForce RTX 3060” from its other graphics card"), "{why}");
    }

    #[test]
    fn the_test_is_sent_to_the_card_cinder_shows() {
        assert_eq!(offload_env("0000:03:00.0", "amdgpu 6.16"), [("DRI_PRIME", "pci-0000_03_00_0".to_string())]);
        assert_eq!(offload_env("0000:00:02.0", "i915 6.16"), [("DRI_PRIME", "pci-0000_00_02_0".to_string())]);
        let nv = offload_env("0000:01:00.0", "NVIDIA 580.95");
        assert!(nv.contains(&("__NV_PRIME_RENDER_OFFLOAD", "1".to_string())) && nv.iter().all(|(k, _)| *k != "DRI_PRIME"));
    }

    #[test]
    fn only_its_own_flag_starts_the_test_program() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for other in [&[][..], &["--safe-mode"], &["--self-test"], &["--version"], &["--help"], &["--restart"], &["--gpu-stres"], &["--GPU-STRESS", "0"], &["gpu-stress"], &["--safe-mode", "--gpu-stress", "0"], &["0", "--gpu-stress"]] {
            assert_eq!(run_mode(&args(other)), None, "{other:?}");
        }
        // asked for, but wrongly: refused before any window opens
        for bad in [&["--gpu-stress"][..], &["--gpu-stress", "0"], &["--gpu-stress", "4", "60"], &["--gpu-stress", "-1", "60"], &["--gpu-stress", "light", "60"], &["--gpu-stress", "0", "1002:744c"], &["--gpu-stress", "0", "60", "1002:744c", "extra"], &["--gpu-stress", "0", "--safe-mode"], &["--gpu-stress", "", ""]] {
            assert_eq!(run_mode(&args(bad)), Some(10), "{bad:?}");
        }
    }

    #[test]
    fn a_test_that_cant_start_says_why() {
        let exe = std::path::Path::new("/nonexistent/cinder");
        let info = Info { gpu_key: "0000:03:00.0".into(), gpu_ids: "1002:744c rev c8 · board 1eae:7901".into(), ..Default::default() };
        assert!(spawn(exe, 9, 60, &info).err().unwrap().contains("level"));
        assert!(spawn(exe, 0, 60, &Info::default()).err().unwrap().contains("No graphics card"));
        assert!(spawn(exe, 0, 60, &info).err().unwrap().contains("Couldn't start"));
    }

    /// Asks for beats until `done` says so, and returns that one with every error reported on the way.
    fn until(load: &mut Running, done: &dyn Fn(&Beat) -> bool) -> Beat {
        let mut errors = Vec::new();
        for _ in 0..200 {
            let mut beat = load.beat();
            errors.append(&mut beat.errors);
            if done(&beat) {
                beat.errors = errors;
                return beat;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the stand-in program never got there");
    }

    /// The watching side against a stand-in program (a shell script) that plays the test program's part: its lines
    /// are counted, its ending is explained once, and stopping or dropping the load ends it.
    #[cfg(unix)]
    #[test]
    fn the_watching_side_follows_a_program_from_start_to_end() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cinder-gpu-stress-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| {
            let path = dir.join(name);
            // written by a program of its own: one that another test starts meanwhile would hold a file open here, and
            // the script couldn't run ("Text file busy")
            let wrote = Command::new("sh").args(["-c", "printf '%s\\n' \"$1\" > \"$0\""]).arg(&path).arg(format!("#!/bin/sh\n{body}")).status();
            assert!(wrote.unwrap().success());
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let info = Info { gpu_key: "0000:03:00.0".into(), gpu_ids: "1002:744c rev c8 · board 1eae:7901".into(), ..Default::default() };

        // draws, then crashes: the passes are kept, and the crash is both the ending and a problem found, once
        let mut load = spawn(&script("crash", "echo ready Test renderer; echo beat 3 40; echo driver chatter; echo beat 9 120; kill -SEGV $$"), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert_eq!(beat.work, 120.0);
        assert!(beat.dead.as_deref().unwrap().contains("crashed (signal 11)") && !beat.closed, "{:?}", beat.dead);
        assert_eq!(beat.errors, [beat.dead.clone().unwrap()]);
        let again = load.beat();
        assert!(again.errors.is_empty() && again.dead == beat.dead && again.work == 120.0);

        // says the window was closed and leaves: an ending, not a fault
        let mut load = spawn(&script("closed", "echo ready Test renderer; echo beat 1 5; echo closed"), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert_eq!((beat.dead.as_deref(), beat.errors.len(), beat.work, beat.closed), (Some("The test window was closed."), 0, 5.0, true));

        // can't run here: its own sentence is the reason
        let mut load = spawn(&script("fatal", "echo fatal This PC is drawing with a software renderer.; exit 1"), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert_eq!((beat.dead.as_deref(), beat.errors.len(), beat.closed), (Some("This PC is drawing with a software renderer."), 0, false));

        // the desktop sent it to the other card: ended there and then, and not that card's fault
        let two = Info { gpus: vec![("0000:03:00.0".into(), "AMD Radeon RX 7900 XTX".into()), ("0000:00:02.0".into(), "UHD Graphics 770".into())], ..info.clone() };
        let wrong = script("wrong", "echo 'ready Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)'; echo beat 1 5; exec sleep 600");
        let beat = until(&mut spawn(&wrong, 0, 60, &two).unwrap(), &|b| b.dead.is_some());
        assert!(beat.dead.as_deref().unwrap().contains("drew the test on “Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)”") && beat.errors.is_empty() && !beat.closed, "{:?} {:?}", beat.dead, beat.errors);

        // NVIDIA's driver sent it to its other card
        let mut load = spawn(&script("named", "echo ready NVIDIA GeForce RTX 3060/PCIe/SSE2; exec sleep 600"), 0, 60, &info).unwrap();
        assert!(load.named.is_none(), "nothing to tell apart on a PC with one card");
        load.named = Some("NVIDIA GeForce RTX 4090".into());
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert!(beat.dead.as_deref().unwrap().contains("drew the test on “NVIDIA GeForce RTX 3060/PCIe/SSE2”") && beat.errors.is_empty(), "{:?} {:?}", beat.dead, beat.errors);

        // a lost context is a fault, in the driver's words
        let mut load = spawn(&script("lost", "echo ready Test renderer; echo lost OpenGL reported a lost context; exit 1"), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert!(beat.dead.as_deref().unwrap().contains("OpenGL reported a lost context") && beat.errors.len() == 1, "{:?}", beat.dead);

        // keeps drawing until its input closes: stopping ends it promptly and isn't reported as a crash
        let mut load = spawn(&script("runs", "echo ready Test renderer; echo beat 1 7; cat >/dev/null"), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.work == 7.0);
        assert!(beat.dead.is_none() && beat.errors.is_empty());
        let (pid, t) = (load.child.id() as libc::pid_t, Instant::now());
        load.stop();
        assert!(t.elapsed() < Duration::from_secs(1), "closing its input was enough");
        // SAFETY: signal 0 only asks whether the process exists
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the program is gone");
        let after = load.beat();
        assert!(after.dead.is_none() && after.errors.is_empty() && after.work == 7.0);

        // one that's still there after it was stopped, or killed for hanging, isn't waited for a second time
        for hung in [false, true] {
            let mut load = spawn(&script("stays", "echo ready Test renderer; exec sleep 600"), 0, 60, &info).unwrap();
            (load.stopped, load.dead) = (!hung, hung.then(|| "It stopped responding.".into()));
            let t = Instant::now();
            load.stop();
            assert!(t.elapsed() < Duration::from_secs(1), "hung: {hung}");
            end(&mut load.child);
        }

        // ignores its input closing: it's killed, and dropping the load is enough to do it
        let load = spawn(&script("deaf", "echo ready Test renderer; exec sleep 600"), 0, 60, &info).unwrap();
        let (pid, t) = (load.child.id() as libc::pid_t, Instant::now());
        drop(load);
        assert!(t.elapsed() < Duration::from_secs(4));
        // SAFETY: as above
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the program is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same on Windows, where the pipe, the exit codes and ending a program all work differently; its stand-ins
    /// are batch files.
    #[cfg(windows)]
    #[test]
    fn the_watching_side_follows_a_windows_program_from_start_to_end() {
        let dir = std::env::temp_dir().join(format!("cinder-gpu-stress-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &[&str]| {
            let path = dir.join(format!("{name}.cmd"));
            std::fs::write(&path, format!("@echo off\r\n{}\r\n", body.join("\r\n"))).unwrap();
            path
        };
        let info = Info { gpu_key: "0000:03:00.0".into(), gpu_ids: "1002:744c rev c8 · board 1eae:7901".into(), ..Default::default() };

        // keeps drawing until its input closes: stopping ends it promptly and isn't reported as a crash
        let mut load = spawn(&script("runs", &["echo ready Test renderer", "echo beat 1 7", "set /p x="]), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.work == 7.0);
        assert!(beat.dead.is_none() && beat.errors.is_empty(), "{:?} {:?}", beat.dead, beat.errors);
        let t = Instant::now();
        load.stop();
        assert!(t.elapsed() < Duration::from_secs(2), "closing its input was enough");
        assert!(matches!(load.child.try_wait(), Ok(Some(_))), "the program is gone");
        let after = load.beat();
        assert!(after.dead.is_none() && after.errors.is_empty() && after.work == 7.0);

        // says the window was closed and leaves: an ending, not a fault
        let mut load = spawn(&script("closed", &["echo ready Test renderer", "echo beat 1 5", "echo closed", "exit 0"]), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        assert_eq!((beat.dead.as_deref(), beat.errors.len(), beat.work, beat.closed), (Some("The test window was closed."), 0, 5.0, true));

        // ends with the code of an access violation: a crash, which is both the ending and a problem found
        let mut load = spawn(&script("crash", &["echo ready Test renderer", "echo beat 3 40", "exit -1073741819"]), 0, 60, &info).unwrap();
        let beat = until(&mut load, &|b| b.dead.is_some());
        let why = beat.dead.clone().unwrap();
        assert!(why.contains("0xC0000005") && beat.errors.first() == Some(&why) && !beat.closed && beat.work == 40.0, "{why} {:?}", beat.errors);

        // ignores its input closing: it's killed. (A loop of its own: anything it started would outlive it.)
        let mut load = spawn(&script("deaf", &["echo ready Test renderer", ":again", "goto again"]), 0, 60, &info).unwrap();
        let t = Instant::now();
        load.stop();
        assert!(t.elapsed() < Duration::from_secs(4));
        assert!(matches!(load.child.try_wait(), Ok(Some(_))), "the program is gone");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A real run on this PC's graphics card: `CINDER_BIN=/path/to/cinder cargo test --release live_gpu -- --ignored
    /// --nocapture`, with `CINDER_LEVEL` (0-3, default 0) and `CINDER_SECS` (default 8). It opens the test window, so
    /// run it inside a compositor of its own if the desktop is in use.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn live_gpu_load_runs_and_stops() {
        let var = |name: &str, default: u64| std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default);
        let bin = std::env::var("CINDER_BIN").expect("set CINDER_BIN to the cinder program");
        let (level, secs) = (var("CINDER_LEVEL", 0) as usize, var("CINDER_SECS", 8));
        let card = std::fs::read_dir("/sys/class/drm").unwrap().flatten().map(|e| e.path()).find(|p| p.join("device/vendor").exists() && !p.file_name().unwrap().to_string_lossy().contains('-')).expect("a graphics card");
        let dev = card.join("device").canonicalize().unwrap();
        let read = |f: &str| std::fs::read_to_string(dev.join(f)).unwrap_or_default().trim().trim_start_matches("0x").to_string();
        let info = Info { gpu_key: dev.file_name().unwrap().to_string_lossy().into(), gpu_ids: format!("{}:{}", read("vendor"), read("device")), ..Default::default() };
        let mut load = spawn(std::path::Path::new(&bin), level, secs as u32, &info).unwrap();
        let pid = load.child.id() as libc::pid_t;
        let (began, mut last, mut busiest) = (Instant::now(), 0.0, 0);
        while began.elapsed() < Duration::from_secs(secs) {
            std::thread::sleep(Duration::from_millis(500));
            let beat = load.beat();
            let busy: u32 = read("gpu_busy_percent").parse().unwrap_or(0);
            busiest = busiest.max(busy);
            println!("{:5.1} s  {} {UNIT}  card {busy}% busy  ready {}  {:?} {:?}", began.elapsed().as_secs_f32(), beat.work, load.ready, beat.errors, beat.dead);
            assert!(beat.dead.is_none() && beat.errors.is_empty(), "{:?} {:?}", beat.dead, beat.errors);
            assert!(beat.work >= last);
            last = beat.work;
        }
        assert!(load.ready && last > 0.0, "it drew");
        println!("{} at {:.1} {UNIT}/s, busiest {busiest}%", LEVELS[level].0, last / began.elapsed().as_secs_f64());
        let t = Instant::now();
        load.stop();
        println!("stopped in {:?}", t.elapsed());
        // SAFETY: signal 0 only asks whether the process exists
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1, "the test program is gone");
    }
}
