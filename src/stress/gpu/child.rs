//! The `--gpu-stress` program: a small window that keeps the graphics card drawing the level's scene into an
//! off-screen picture, and tells the Cinder that started it how that goes, a line at a time on its output. It
//! touches nothing of Cinder's (no settings, no log), and leaves the moment its input closes, so it can't outlive
//! the Cinder that started it. It runs only with a pipe for its input, as Cinder starts it, and leaves by itself a
//! little after the test's length, so it never loads the card with nothing watching.
//!
//! The drawing is done from eframe's `logic` hook, with the window's own OpenGL or Direct3D device, rather than
//! from a paint callback: that hook also runs while the window is covered or minimised, when the desktop stops
//! asking for frames, so the card stays loaded whether or not anyone can see the picture.

#[cfg(windows)]
mod d3d;
#[cfg(target_os = "linux")]
mod gl;

#[cfg(windows)]
use d3d::Renderer;
#[cfg(target_os = "linux")]
use gl::Renderer;

use super::{LEVELS, Line, SCENES, Scene};
use std::time::{Duration, Instant};

const TITLE: &str = "Cinder GPU stress test";

/// Set to let a software renderer through, for trying the program where there's no graphics card (a build machine).
const ALLOW_SOFTWARE: &str = "CINDER_GPU_STRESS_SOFTWARE";

/// What the command line asked for.
#[derive(Debug, PartialEq)]
pub(super) struct Request {
    level: usize,
    /// The test's length in seconds, after which (and a little more) this program leaves by itself.
    secs: u32,
    /// The card to draw on, as PCI vendor and device ids. Windows picks its adapter by it; on Linux the
    /// environment Cinder starts this with has already said which card.
    card: Option<(u32, u32)>,
}

/// "1002:744c" as PCI vendor and device ids.
pub(super) fn card(ids: &str) -> Option<(u32, u32)> {
    let hex = |s: &str| (s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit())).then(|| u32::from_str_radix(s, 16).ok()).flatten();
    let (vendor, device) = ids.split_once(':')?;
    Some((hex(vendor)?, hex(device)?))
}

/// The arguments after `--gpu-stress`: a level's number, the test's length in seconds, then optionally the card.
/// None for anything else.
pub(super) fn parse(args: &[String]) -> Option<Request> {
    let level = args.first().filter(|l| l.len() == 1).and_then(|l| l.parse().ok()).filter(|l| *l < SCENES.len())?;
    let secs = args.get(1).filter(|s| (1..=6).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse().ok())?;
    let card = match args {
        [_, _] => None,
        [_, _, ids] => Some(card(ids)?),
        _ => return None,
    };
    Some(Request { level, secs, card })
}

/// Whether `input` is a pipe, as this program's is when Cinder starts it: not a terminal, a file or nothing at all.
#[cfg(unix)]
fn piped(input: &impl std::os::fd::AsFd) -> bool {
    use std::os::unix::fs::FileTypeExt;
    input.as_fd().try_clone_to_owned().and_then(|fd| std::fs::File::from(fd).metadata()).is_ok_and(|m| m.file_type().is_fifo())
}

#[cfg(windows)]
fn piped(input: &impl std::os::windows::io::AsHandle) -> bool {
    use std::io::IsTerminal;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
    let input = input.as_handle();
    // Git Bash's and Cygwin's terminals give a program a pipe as well: the standard library knows theirs by name
    // SAFETY: only asks what kind of handle this is; one that's missing or closed is answered as "unknown"
    !input.is_terminal() && unsafe { GetFileType(input.as_raw_handle()) == FILE_TYPE_PIPE }
}

/// How long past the test's length this program stays: more than its own start-up and the watching side's last
/// looks take together, so a test that's watched is always ended from there first.
const OVERSTAY: Duration = Duration::from_secs(60);

/// Whether a renderer's name is a software one (Mesa's llvmpipe and softpipe, SwiftShader, Windows' WARP): it
/// would load the processor instead of the graphics card.
fn software(renderer: &str) -> bool {
    let r = renderer.to_ascii_lowercase();
    ["llvmpipe", "softpipe", "swrast", "swiftshader", "software rasterizer", "microsoft basic render"].iter().any(|w| r.contains(w))
}

/// Which of the adapters Direct3D offers (PCI vendor, device, and whether it's a software one) is the card Cinder
/// shows. Without a card to look for, the first real one.
/// shortcut: two cards with the same ids can't be told apart here, so Cinder doesn't start the test on such a PC
/// (`super::twin`); match the adapter's LUID if a tester has one
#[cfg_attr(not(windows), allow(dead_code))]
fn pick_adapter(found: &[(u32, u32, bool)], card: Option<(u32, u32)>, allow_software: bool) -> Result<usize, String> {
    let usable = |a: &(u32, u32, bool)| allow_software || !a.2;
    match card {
        Some(ids) => found.iter().position(|a| (a.0, a.1) == ids && usable(a)).ok_or("Direct3D 12 doesn't offer the graphics card Cinder shows, so the test can't run on it."),
        None => found.iter().position(usable).ok_or("Direct3D 12 offers only a software renderer on this PC, which would load the processor, not a graphics card."),
    }
    .map_err(String::from)
}

/// The shortest turn of drawing on the levels that run without a pause, and the longest: the window is deaf to a
/// click on its close button for that long.
const SLICE: Duration = Duration::from_millis(30);
const LONGEST: Duration = Duration::from_millis(300);
/// The pause between turns on the levels that leave the card time to spare.
const REST: Duration = Duration::from_millis(20);

/// How long to keep the card drawing in this turn, and how much more drawing to leave queued behind it, for a
/// level's `duty`, the time the window is `away` between turns (painting, waiting for the desktop to ask for the
/// next frame), and whether it's being `shown`.
fn plan(duty: f32, away: Duration, shown: bool) -> (Duration, Duration) {
    if duty < 1.0 {
        // drawing / (drawing + away) = duty
        (away.mul_f32(duty / (1.0 - duty)).clamp(Duration::from_millis(1), Duration::from_millis(600)), Duration::ZERO)
    } else if shown {
        // The window's own frame waits behind anything queued, so a queue only delays it (found on KWin: the wait
        // then grows turn by turn). Instead the card idles while the desktop takes its time to show the frame, up
        // to one refresh, and the turn is made long enough for that to be 3% of it.
        (away.mul_f32(32.0).clamp(SLICE, LONGEST), Duration::ZERO)
    } else {
        // hidden or minimised: a turn comes only every 100 to 250 ms and nothing is shown, so nothing waits behind
        // a queue long enough to last until the next one
        (SLICE, away.mul_f32(1.25).min(Duration::from_millis(400)))
    }
}

/// How long a piece of drawing handed to the card in one go is, in seconds. The desktop's own drawing waits its turn
/// behind a piece, so short pieces keep the desktop moving while the card is kept busy. (Found on KWin: with the
/// queue handed over as one 300 ms piece, the desktop got a frame out only every 300 ms.)
const PIECE: f32 = 0.004;
/// The pieces a queue behind a hidden window is handed over in. A driver lets only so many wait their turn before
/// it holds the program back until some are drawn, which would leave the card with little to do while the window is
/// away. (Measured with Mesa on an AMD card: about 20, so 4 ms pieces lasted 30 ms of a 250 ms wait.)
const PIECES: f32 = 16.0;

/// Passes that make one `piece` (seconds) when a pass takes `cost` seconds (0 = not measured yet).
fn batch_for(cost: f32, piece: f32) -> u32 {
    if cost > 0.0 { (piece / cost).round().clamp(1.0, 4096.0) as u32 } else { 1 }
}

/// Draws to cut one pass into when it's longer than a `piece`, each handed over by itself. This also keeps any
/// single draw far from looking like a hang to the system on a slow card (Windows resets the driver after 2 s).
/// Before the first measurement, 64.
fn strips_for(cost: f32, piece: f32) -> u32 {
    if cost > 0.0 { (cost / piece).ceil().clamp(1.0, 256.0) as u32 } else { 64 }
}

/// How many times longer than planned to make the queue behind a hidden window, and its pieces, from the last
/// figure and how long that queue still `waited` to be finished when the window's turn came. None of it left means
/// the card had run out of work, and that feeds itself: a card left idle slows its clock, the next pass is measured
/// slow, and the queue made from that measure is short again.
fn stretch(was: f32, waited: Duration) -> f32 {
    if waited < Duration::from_millis(2) {
        (was * 1.3).min(4.0)
    } else if waited > Duration::from_millis(100) {
        (was * 0.8).max(1.0)
    } else {
        was
    }
}

/// Passes that fill `ahead` at `cost` seconds each: at least one when there's time to fill.
fn passes_for(ahead: Duration, cost: f32) -> u32 {
    if ahead.is_zero() || cost.is_nan() || cost <= 0.0 { 0 } else { (ahead.as_secs_f32() / cost).ceil().clamp(1.0, 4096.0) as u32 }
}

/// Tells the Cinder that started this how it's going. If nobody is listening any more, there's no reason to run.
fn say(line: Line) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{}", line.text()).and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// Runs the test until its window is closed, its input closes or its time is well up; the exit code. 10 when it
/// wasn't started by Cinder.
pub(super) fn run(req: Request) -> i32 {
    // run by hand (a terminal, or no input at all) nothing would watch the card's temperature or end the load
    if !piped(&std::io::stdin()) {
        return 10;
    }
    // the input is Cinder's end of a pipe: it closes when Cinder stops the test, and when Cinder itself is gone
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });
    // a Cinder that has hung keeps the pipe open and stops watching: the load still ends by itself
    let stay = Duration::from_secs(req.secs.into()) + OVERSTAY;
    std::thread::spawn(move || {
        std::thread::sleep(stay);
        std::process::exit(0);
    });
    let soft = std::env::var_os(ALLOW_SOFTWARE).is_some();
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/cinder-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        // small and cheap: the load is the off-screen picture, not this window
        viewport: egui::ViewportBuilder::default().with_title(TITLE).with_app_id(crate::settings::APP_ID).with_icon(icon).with_inner_size([480.0, 330.0]).with_min_inner_size([320.0, 220.0]),
        persist_window: false,
        // it shows Cinder's own words only
        system_font_fallback: false,
        // nothing is kept between runs: naming a file stops eframe making a data folder of its own. It's never
        // written, but eframe reads it at start, so it's named where only this user could put one
        persistence_path: Some(crate::settings::config_dir().join("gpu-stress.ron")),
        #[cfg(target_os = "linux")]
        glow_options: eframe::egui_glow::GlowConfiguration { vsync: false, ..Default::default() },
        #[cfg(windows)]
        wgpu_options: d3d::options(req.card, soft),
        ..Default::default()
    };
    match eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(Tester::new(cc, req.level, soft)?)))) {
        Ok(()) => {
            say(Line::Closed);
            0
        }
        Err(e) => {
            let why = match e {
                eframe::Error::AppCreation(why) => why.to_string(),
                e => format!("The test window couldn't open: {e}."),
            };
            say(Line::Fatal(why));
            1
        }
    }
}

/// The running test: the scene, and how the drawing is paced.
struct Tester {
    level: usize,
    scene: Scene,
    renderer: Renderer,
    /// The renderer's name, as the driver gives it.
    name: String,
    /// The picture as egui knows it, once the window has asked for it.
    picture: Option<egui::TextureId>,
    began: Instant,
    /// Seconds one pass takes, as last measured; 0 before the first measurement.
    cost: f32,
    /// Passes queued for the time away, counted once they're known to be drawn, and how many times longer than
    /// planned that queue is made.
    queued: u32,
    stretch: f32,
    /// When the last turn ended, how long the window is away between turns (smoothed), and whether it was painted
    /// since the last turn: a hidden window isn't.
    left: Instant,
    away: Duration,
    shown: bool,
    turns: u64,
    passes: u64,
    /// When Cinder was last told, the passes then, and the passes a second since the time before.
    told: (Instant, u64),
    rate: f32,
}

impl Tester {
    fn new(cc: &eframe::CreationContext<'_>, level: usize, allow_software: bool) -> Result<Self, String> {
        let scene = SCENES[level];
        let (renderer, name) = Renderer::new(cc, scene)?;
        if software(&name) && !allow_software {
            return Err(format!("This PC is drawing with a software renderer ({name}), so the test would load the processor, not the graphics card. Check that the graphics driver is installed."));
        }
        // Cinder's fonts and its dark colours: the window is mostly the picture
        crate::theme::install(&cc.egui_ctx);
        cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
        say(Line::Ready(name.clone()));
        let now = Instant::now();
        Ok(Tester { level, scene, renderer, name, picture: None, began: now, cost: 0.0, queued: 0, stretch: 1.0, left: now, away: Duration::ZERO, shown: false, turns: 0, passes: 0, told: (now, 0), rate: f32::NAN })
    }

    /// Hands the card `passes` redraws without waiting for them, a `piece` (seconds of drawing) at a time.
    fn queue(&mut self, mut passes: u32, time: f32, piece: f32) {
        while passes > 0 {
            let n = passes.min(batch_for(self.cost, piece));
            self.renderer.queue(n, strips_for(self.cost, piece), time);
            passes -= n;
        }
    }

    /// One turn of loading the card. Err when the driver took the device away, in its words.
    fn work(&mut self) -> Result<(), String> {
        let away = self.left.elapsed();
        // the waits for the desktop vary with where in its refresh a frame lands: their average is what counts
        self.away = if self.turns == 0 { away } else { self.away.mul_f32(0.8) + away.mul_f32(0.2) };
        let waited = Instant::now();
        self.renderer.wait()?;
        if self.queued > 0 {
            self.stretch = stretch(self.stretch, waited.elapsed());
        }
        self.passes += u64::from(std::mem::take(&mut self.queued));
        let shown = std::mem::take(&mut self.shown);
        // a hidden window's waits are steady, and the levels with a pause follow each wait as it comes, which keeps
        // their share of the time steady
        let (busy, ahead) = plan(self.scene.duty, if self.scene.duty < 1.0 || !shown { away } else { self.away }, shown);
        let (start, time) = (Instant::now(), self.began.elapsed().as_secs_f32());
        // the whole turn is handed over before waiting for any of it, so the card never waits for this program
        // between pieces; how long a pass takes is measured again every turn (the first is a single pass)
        let n = passes_for(busy, self.cost).max(1);
        self.queue(n, time, PIECE);
        self.renderer.wait()?;
        self.cost = start.elapsed().as_secs_f32() / n as f32;
        self.passes += u64::from(n);
        let ahead = ahead.mul_f32(self.stretch);
        self.queued = passes_for(ahead, self.cost);
        self.queue(self.queued, time, PIECE.max(ahead.as_secs_f32() / PIECES));
        self.turns += 1;
        self.left = Instant::now();
        Ok(())
    }
}

impl eframe::App for Tester {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Err(why) = self.work() {
            say(Line::Lost(why));
            std::process::exit(1);
        }
        let since = self.told.0.elapsed();
        if since >= Duration::from_millis(250) {
            self.rate = (self.passes - self.told.1) as f32 / since.as_secs_f32();
            self.told = (Instant::now(), self.passes);
            say(Line::Beat(self.turns, self.passes));
        }
        // straight on to the next turn, after a rest on the levels that have one
        if self.scene.duty < 1.0 { ctx.request_repaint_after(REST) } else { ctx.request_repaint() }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.shown = true;
        let picture = *self.picture.get_or_insert_with(|| self.renderer.picture(frame));
        window(ui, self.level, &self.name, self.rate, Some(picture));
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

/// The window's contents: the picture being drawn, and under it what's running and how to stop it. Returns where
/// the picture went.
fn window(ui: &mut egui::Ui, level: usize, renderer: &str, rate: f32, picture: Option<egui::TextureId>) -> egui::Rect {
    use crate::theme::{BODY, SMALL, pal, regular, semibold};
    use egui::{Color32, Rect, RichText, pos2, vec2};
    let scene = SCENES[level];
    let shown = egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal().bg).inner_margin(egui::Margin::same(12))).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        // as large as fits above the three lines of text, in the scene's shape
        let room = (ui.available_size() - vec2(0.0, 70.0)).max(vec2(16.0, 9.0));
        let scale = (room.x / scene.w as f32).min(room.y / scene.h as f32);
        let (slot, _) = ui.allocate_exact_size(vec2(room.x, scene.h as f32 * scale), egui::Sense::hover());
        let at = Rect::from_center_size(slot.center(), vec2(scene.w as f32, scene.h as f32) * scale);
        match picture {
            Some(id) => ui.painter().image(id, at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE),
            None => ui.painter().rect_filled(at, 4.0, pal().well),
        };
        ui.add_space(4.0);
        let line = |ui: &mut egui::Ui, text: String, font, color| ui.add(egui::Label::new(RichText::new(text).font(font).color(color)).truncate());
        line(ui, format!("{} test · {}×{} · {} {} a second", LEVELS[level].0, scene.w, scene.h, crate::widgets::num(rate, 1), super::UNIT), semibold(BODY), pal().text);
        line(ui, format!("Drawn by {renderer}"), regular(SMALL), pal().text2);
        line(ui, "Close this window to stop the test.".into(), regular(SMALL), pal().text3);
        at
    });
    shown.inner
}

/// The window with made-up figures, for the screenshot tests.
#[cfg(test)]
pub(super) fn demo(ui: &mut egui::Ui) {
    window(ui, 3, "AMD Radeon RX 7900 XTX (radeonsi, navi31, LLVM 20.1.8, DRM 3.64)", 412.6, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_takes_a_level_and_maybe_a_card() {
        let parse = |a: &[&str]| parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(parse(&["0", "60"]), Some(Request { level: 0, secs: 60, card: None }));
        assert_eq!(parse(&["3", "3600", "1002:744c"]), Some(Request { level: 3, secs: 3600, card: Some((0x1002, 0x744c)) }));
        assert_eq!(parse(&["2", "0", "10DE:2684"]), Some(Request { level: 2, secs: 0, card: Some((0x10de, 0x2684)) }));
        for bad in [
            &[][..],
            &[""],
            &["4", "60"],
            &["-1", "60"],
            &["+1", "60"],
            &["01", "60"],
            &[" 1", "60"],
            &["1 ", "60"],
            &["１", "60"],
            &["light", "60"],
            &["18446744073709551616", "60"],
            // no length, or one that isn't a plain number of seconds: it never runs without an end
            &["0"],
            &["0", ""],
            &["0", "-60"],
            &["0", "+60"],
            &["0", "60s"],
            &["0", "6e1"],
            &["0", "1.5"],
            &["0", "4294967296"],
            &["0", "1002:744c"],
            &["0", "60", ""],
            &["0", "60", "1002"],
            &["0", "60", "1002:744"],
            &["0", "60", "1002:744cc"],
            &["0", "60", "+002:744c"],
            &["0", "60", "1002:744c:1"],
            &["0", "60", "0x1002:0x744c"],
            &["0", "60", "../../etc/passwd"],
            &["0", "60", "1002:744c", "more"],
            &["0", "60", "--safe-mode"],
            &["0", "--safe-mode"],
        ] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_a_pipe_counts_as_started_by_cinder() {
        // a file, on Linux what a program started with no input gets, and on Windows a terminal that is itself a pipe
        assert!(!piped(&std::fs::File::open(std::env::current_exe().unwrap()).unwrap()));
        #[cfg(unix)]
        {
            assert!(!piped(&std::fs::File::open("/dev/null").unwrap()) && !piped(&std::fs::File::open("/dev/zero").unwrap()));
            // the pipe a program gets from the one that started it, as this program does from Cinder
            let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
            assert!(piped(child.stdin.as_ref().unwrap()));
            drop(child.stdin.take());
            child.wait().unwrap();
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn CreateNamedPipeW(name: *const u16, open: u32, mode: u32, instances: u32, out_size: u32, in_size: u32, timeout: u32, security: *const std::ffi::c_void) -> RawHandle;
            }
            // (the pipe's name) → counts? The first is how Git Bash's terminal names the one it gives a program typed there
            for (name, counts) in [(format!(r"\\.\pipe\msys-{:016x}-pty0-from-master", std::process::id()), false), (format!(r"\\.\pipe\cinder-test-{}", std::process::id()), true)] {
                let wide = crate::sys::wide(&name);
                // SAFETY: makes a new pipe of that name to read from (1), which the handle owns and closes
                let pipe = unsafe { CreateNamedPipeW(wide.as_ptr(), 1, 0, 1, 0, 0, 0, std::ptr::null()) };
                assert!(pipe as isize != -1, "{name}");
                assert_eq!(piped(&unsafe { OwnedHandle::from_raw_handle(pipe) }), counts, "{name}");
            }
        }
        // long enough for the watching side's own limits: 30 s to open the window, 10 s without a pass, its last looks
        assert!(OVERSTAY >= Duration::from_secs(45));
    }

    #[test]
    fn software_renderers_are_recognised() {
        for soft in ["llvmpipe (LLVM 20.1.8, 256 bits)", "softpipe", "Mesa swrast", "Google SwiftShader", "GDI Generic Software Rasterizer", "Microsoft Basic Render Driver"] {
            assert!(software(soft), "{soft}");
        }
        for real in ["AMD Radeon RX 7900 XTX (radeonsi, navi31, LLVM 20.1.8, DRM 3.64)", "Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)", "NVIDIA GeForce RTX 4070/PCIe/SSE2", "Intel(R) Arc(TM) A770 Graphics", ""] {
            assert!(!software(real), "{real}");
        }
    }

    #[test]
    fn the_adapter_of_the_card_cinder_shows_is_picked() {
        let (igpu, card, warp) = ((0x8086, 0xa780, false), (0x1002, 0x744c, false), (0x1414, 0x008c, true));
        // a laptop: Windows lists the integrated one first
        assert_eq!(pick_adapter(&[igpu, card, warp], Some((0x1002, 0x744c)), false), Ok(1));
        assert_eq!(pick_adapter(&[igpu, card, warp], Some((0x8086, 0xa780)), false), Ok(0));
        assert_eq!(pick_adapter(&[igpu, card, warp], None, false), Ok(0));
        // two of the same card: the first
        assert_eq!(pick_adapter(&[card, card], Some((0x1002, 0x744c)), false), Ok(0));
        // a card Direct3D doesn't list, and a PC with nothing but the software renderer
        assert!(pick_adapter(&[igpu, warp], Some((0x1002, 0x744c)), false).unwrap_err().contains("doesn't offer"));
        assert!(pick_adapter(&[warp], None, false).unwrap_err().contains("software"));
        assert!(pick_adapter(&[], None, true).is_err());
        // the software renderer is never taken for a card, unless it's let through
        assert!(pick_adapter(&[warp], Some((0x1414, 0x008c)), false).is_err());
        assert_eq!(pick_adapter(&[warp], Some((0x1414, 0x008c)), true), Ok(0));
        assert_eq!(pick_adapter(&[warp, card], None, true), Ok(0));
    }

    #[test]
    fn turns_are_planned_for_the_level_and_the_window() {
        let ms = Duration::from_millis;
        // without a pause, shown: nothing queued, and a turn long enough that the wait for the desktop is 3% of it
        for (away, busy) in [(0, 30), (1, 32), (4, 128), (8, 256), (16, 300), (5000, 300)] {
            let (drawing, ahead) = plan(1.0, ms(away), true);
            assert!(ahead.is_zero() && drawing.abs_diff(ms(busy)) < Duration::from_micros(100), "{away}: {drawing:?}");
        }
        // without a pause, hidden: a short turn, and a queue a quarter longer than the wait for the next one
        let (busy, ahead) = plan(1.0, ms(100), false);
        assert!(busy == SLICE && ahead.abs_diff(ms(125)) < Duration::from_micros(100), "{ahead:?}");
        assert_eq!(plan(1.0, ms(250), false).1, ms(312) + Duration::from_micros(500));
        assert_eq!(plan(1.0, Duration::ZERO, false), (SLICE, Duration::ZERO));
        // …but never a queue without end
        assert_eq!(plan(1.0, Duration::from_secs(30), false).1, ms(400));
        // a queue that ran out before the next turn is made longer, one that lasted far past it shorter, within bounds
        assert_eq!((stretch(1.0, ms(0)), stretch(1.3, ms(75)), stretch(2.0, ms(150)), stretch(1.0, ms(500))), (1.3, 1.3, 1.6, 1.0));
        assert_eq!((0..40).fold(1.0, |was, _| stretch(was, ms(0))), 4.0);
        // with a pause: nothing queued, and drawing in proportion to the time away, shown or not
        for (duty, away) in [(0.35, 20), (0.35, 36), (0.7, 20), (0.7, 36), (0.5, 100), (0.35, 250)] {
            for shown in [true, false] {
                let (busy, ahead) = plan(duty, ms(away), shown);
                let share = busy.as_secs_f32() / (busy + ms(away)).as_secs_f32();
                assert!(ahead.is_zero() && (share - duty).abs() < 0.01, "{duty} {away}: {share}");
            }
        }
        // a first turn after a slow start, or no wait at all, stays within bounds
        assert_eq!(plan(0.7, Duration::from_secs(5), true).0, ms(600));
        assert_eq!(plan(0.35, Duration::ZERO, true).0, ms(1));
        // every level's turn is far inside the 10 s that Cinder waits before calling the card stuck
        for s in SCENES {
            for away in [0, 1, 16, 250, 60_000] {
                for shown in [true, false] {
                    let (busy, ahead) = plan(s.duty, ms(away), shown);
                    assert!(busy >= ms(1) && busy + ahead <= ms(1000), "{s:?} {away}");
                }
            }
        }
    }

    #[test]
    fn pass_counts_follow_the_measured_cost() {
        // (seconds a pass, passes per piece, strips per pass): a piece is never much longer than 4 ms, while one
        // pass cut 256 ways can be
        for (cost, batch, strips) in [(0.0, 1, 64), (f32::NAN, 1, 64), (-1.0, 1, 64), (0.000_1, 40, 1), (0.001_9, 2, 1), (0.003, 1, 1), (0.005, 1, 2), (0.021, 1, 6), (0.49, 1, 123), (30.0, 1, 256), (f32::INFINITY, 1, 256), (1e-9, 4096, 1)] {
            assert_eq!((batch_for(cost, PIECE), strips_for(cost, PIECE)), (batch, strips), "{cost}");
        }
        // behind a hidden window the pieces are a sixteenth of the queue: 312 ms in pieces of about 20 ms
        assert_eq!((batch_for(0.000_5, 0.312 / PIECES), strips_for(0.000_5, 0.312 / PIECES), strips_for(0.05, 0.312 / PIECES)), (39, 1, 3));
        let ms = Duration::from_millis;
        // (time to fill, seconds a pass) → passes
        for (ahead, cost, passes) in [(0, 0.01, 0), (20, 0.0, 0), (20, f32::NAN, 0), (20, -1.0, 0), (20, 0.0011, 19), (20, 0.003, 7), (20, 2.0, 1), (400, 1e-9, 4096), (20, f32::INFINITY, 1)] {
            assert_eq!(passes_for(ms(ahead), cost), passes, "{ahead} {cost}");
        }
    }

    #[test]
    fn the_window_fits_its_picture_and_text() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // the size it opens at, its smallest, and a tall one
        for (w, h) in [(480.0, 330.0), (320.0, 220.0), (400.0, 900.0)] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
            for level in 0..LEVELS.len() {
                let mut at = egui::Rect::NOTHING;
                let input = || egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                ctx.run_ui(input(), |ui| at = window(ui, level, "A renderer with quite a long name (driver, chip, LLVM 20.1.8, DRM 3.64, 6.16.0)", f32::NAN, None)).textures_delta.clear();
                let mut out = ctx.run_ui(input(), |ui| at = window(ui, level, "A renderer with quite a long name (driver, chip, LLVM 20.1.8, DRM 3.64, 6.16.0)", 412.6, None));
                out.textures_delta.clear();
                // the picture keeps the scene's shape and stays in the window
                let s = SCENES[level];
                assert!(screen.contains_rect(at) && at.width() > 100.0, "{w}×{h}: {at:?}");
                assert!((at.width() / at.height() - s.w as f32 / s.h as f32).abs() < 0.01, "{w}×{h}: {at:?}");
                // the level, the renderer and how to stop are all there, inside the window and under the picture
                let texts: Vec<_> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t) } else { None }).collect();
                assert_eq!(texts.len(), 3, "{w}×{h}");
                assert!(texts[0].galley.text().starts_with(LEVELS[level].0) && texts[2].galley.text().starts_with("Close this window"));
                for t in texts {
                    let r = t.visual_bounding_rect();
                    assert!(screen.contains_rect(r) && r.top() >= at.bottom(), "{w}×{h}: {:?} at {r:?}", t.galley.text());
                }
            }
        }
        // the screenshot fixture draws
        let mut out = ctx.run_ui(Default::default(), super::super::demo);
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
    }
}
