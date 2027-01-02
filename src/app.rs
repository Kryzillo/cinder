//! The window: sidebar, page header, banners, toasts, background jobs and keyboard shortcuts.

use crate::keybinds::{self, Action, Caught};
use crate::sampler::{self, Alerts, Control, Recorder, Shared};
use crate::settings::{self, Settings};
use crate::theme::*;
use crate::widgets::{self, Kind, button, nav_item};
use crate::{diag, hw, pages, setup, sys, tune};
use egui::{Align, Align2, Color32, Id, Layout, RichText, Stroke, StrokeKind, pos2, vec2};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Page {
    Overview,
    Performance,
    Processes,
    Network,
    History,
    Games,
    Tuning,
    Stress,
    Overlay,
    Sensors,
    System,
    Display,
    Drives,
    Health,
    Settings,
}

pub const PAGES: [(Page, &str, &str); 15] = [
    (Page::Overview, icon::SQUARES_FOUR, "Overview"),
    (Page::Performance, icon::CHART_LINE, "Performance"),
    (Page::Processes, icon::LIST_BULLETS, "Processes"),
    (Page::Sensors, icon::THERMOMETER, "Sensors"),
    (Page::History, icon::FIRE, "Thermal history"),
    (Page::Games, icon::JOYSTICK, "Games"),
    (Page::System, icon::DESKTOP_TOWER, "System"),
    (Page::Display, icon::MONITOR, "Display"),
    (Page::Drives, icon::HARD_DRIVES, "Drives"),
    (Page::Health, icon::HEARTBEAT, "Health"),
    (Page::Network, icon::WIFI_HIGH, "Network"),
    (Page::Tuning, icon::SLIDERS_HORIZONTAL, "Tuning"),
    (Page::Stress, icon::GAUGE, "Stress test"),
    (Page::Overlay, icon::GAME_CONTROLLER, "Game overlay"),
    (Page::Settings, icon::GEAR_SIX, "Settings"),
];

/// A version as the sidebar shows it: "0.21.4", or "0.22.0 Pre-release 1".
fn version_label(version: &str) -> String {
    match version.split_once("-pre.") {
        Some((version, n)) => format!("{version} Pre-release {n}"),
        None => version.into(),
    }
}

/// The size a version is written at to fit `room`: a pre-release's is long.
fn version_size(p: &egui::Painter, version: &str, room: f32) -> f32 {
    let wide = p.layout_no_wrap(version.into(), regular(SMALL), Color32::WHITE).size().x;
    SMALL * (room / wide).min(1.0)
}

/// The sidebar section a page is listed under (each section's pages sit together in PAGES).
pub fn section(page: Page) -> &'static str {
    match page {
        Page::Overview | Page::Performance | Page::Processes | Page::Sensors | Page::History | Page::Games => "Monitor",
        Page::System | Page::Display | Page::Drives | Page::Health | Page::Network => "Hardware",
        Page::Tuning | Page::Stress | Page::Overlay => "Tools",
        Page::Settings => "",
    }
}

const WAITING_PASSWORD: &str = "Waiting for your password…";
const INSTALLING: &str = "Installing…";
/// A drive is being formatted. (Windows: its Format window is open, maybe still waiting for Start.)
const FORMATTING: &str = if cfg!(windows) { "Windows' Format is open" } else { "Formatting…" };
/// Why the window doesn't close while one is.
const CLOSE_LATER: &str = "A drive is being formatted, and closing Cinder now would leave it without a filesystem. Close Cinder once the drive is done. If a password prompt is open, answer it first.";
/// What End process does, before the user confirms it: `sys::end_process`.
pub const END_BODY: &str = if cfg!(windows) {
    "The app is asked to close. If it has no window it can't be asked, so it's ended at once. Anything unsaved in it may be lost."
} else {
    "The app is asked to quit right away. Anything unsaved in it may be lost. If it's part of your desktop, every open app may close."
};
const WAITING_PERMISSION: &str = "Waiting for permission…";

/// Windows: the experimental AMD tuning switch in Settings (read by the sampler too).
pub static WIN_TUNING: AtomicBool = AtomicBool::new(false);
/// Windows: the NVIDIA tuning (beta) switch in Settings.
pub static WIN_NVIDIA: AtomicBool = AtomicBool::new(false);

/// Tuning is shown wherever Cinder tunes something: Linux, and Windows for the processor's power-plan settings.
pub fn page_shown(page: Page) -> bool {
    page != Page::Tuning || cfg!(any(target_os = "linux", windows))
}

/// Graphics tuning is there to show: always on Linux, on Windows once one of its experimental switches is on.
pub fn gpu_tuning() -> bool {
    cfg!(target_os = "linux") || WIN_TUNING.load(Relaxed) || WIN_NVIDIA.load(Relaxed)
}

pub enum Job {
    Apply(setup::Restart),
    Setup(Result<(), String>),
    SetupNeeded(bool),
    /// How saving the test report went, and what the user wrote for it in Report a bug.
    Report(Result<PathBuf, String>, Option<String>),
    Install(Result<PathBuf, String>),
    Uninstall(Result<(), String>),
    Format(Result<String, String>),
    /// What the Format dialog shows about its drive (`open_format`).
    FormatOpen(Result<crate::format::Target, String>),
    /// How an update went that the last Cinder closed for.
    Updated(String, bool),
    /// Windows: NVIDIA tuning's background task set up (true) or removed.
    #[cfg(windows)]
    Nvidia(bool, Result<(), String>),
    /// Windows: the frame counter was allowed.
    #[cfg(windows)]
    Fps(Result<(), String>),
    /// Windows: the hardware service was set up or removed, or not: what was asked, and how it went.
    Hw(HwJob, Result<(), String>),
}

/// What Settings → Hardware sensors asks of Windows' hardware service. Each brings up Windows' permission prompt.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HwJob {
    /// Set up… or Update…, and the motherboard switch changed while the service is set up: set up again, with or
    /// without the chip. The switch isn't put back when that fails: it shows what the service is set to
    /// (`pages::prefs::hw_board_shown`), which a set-up that failed half way may have changed already.
    SetUp,
    Remove,
}

/// A look at Windows' hardware service (`hw::setup::found`) and when it was taken, in Unix seconds: `hw::setup::state`
/// of the two is the state then. Time 0: never looked, which is every system but Windows.
pub type HwLook = (hw::setup::Found, u64);

fn hw_look() -> HwLook {
    (hw::setup::found(), tune::unix_now())
}

/// Whether opening Cinder asks Windows to start the hardware service. Not in safe mode, which leaves alone what it
/// can do without (the pages then say the readings are off for that: `sampler::hw_facts`).
fn starts_hw(safe: bool) -> bool {
    !safe
}

/// A question that needs a yes before Cinder acts.
#[derive(Clone)]
pub enum Confirm {
    /// Its pid, its name, and when it started (`Proc::start`).
    EndProcess(u32, String, u64),
    Uninstall,
    Format(crate::format::Target),
    /// Start a stress test: the warning every test opens with.
    Stress(crate::stress::Plan),
}

pub struct Toast {
    text: String,
    ok: bool,
    until: f64,
}

/// How the saved GPU tune compares with what the GPU is running.
pub enum TuneStatus {
    /// No GPU tune is saved. (What the card is set to isn't looked at: another program may have tuned it.)
    Stock,
    Active,
    Drifted(Vec<&'static str>),
    /// One is saved, but its card can't be read: another card is shown, it's asleep, or its driver isn't there.
    Unknown,
    Invalid,
    /// Clocks and voltage are held back after a crash, until the tune is applied again.
    SafeStart,
    /// The saved AMD tune was made for another card, so it isn't applied.
    OtherCard,
    /// The card has been powered down since Cinder started: asking what it's set to would wake it.
    Asleep,
}

pub fn tune_status(data: &Shared) -> TuneStatus {
    let cfg = match (&data.tune_saved, &data.tune) {
        (Err(_), _) => return TuneStatus::Invalid,
        (Ok(cfg), _) if !tune::has_gpu(cfg) => return TuneStatus::Stock,
        (Ok(cfg), Some(st)) if tune::amd_other_card(cfg, &st.id) => return TuneStatus::OtherCard,
        _ if data.helper.as_ref().is_some_and(|h| h["safe_start"] == true) => return TuneStatus::SafeStart,
        (Ok(cfg), _) => cfg,
    };
    // each card is checked against its own settings, whichever one is shown: a PC can have one of each make
    let amd = data.tune.as_ref().filter(|_| tune::has_amd(cfg)).map(|st| tune::drift(st, cfg));
    let nv_tuned = tune::nv_on(cfg) && tune::NV_KEYS.iter().any(|k| cfg.contains_key(*k));
    let nv = data.nv.as_ref().filter(|nv| nv_tuned && !tune::nv_other_card(cfg, nv)).map(|nv| tune::nv_drift(nv, cfg));
    if amd.is_none() && nv.is_none() {
        return if data.tune_asleep && tune::has_amd(cfg) { TuneStatus::Asleep } else { TuneStatus::Unknown };
    }
    let mut lost = amd.unwrap_or_default();
    for name in nv.unwrap_or_default() {
        if !lost.contains(&name) {
            lost.push(name);
        }
    }
    if lost.is_empty() { TuneStatus::Active } else { TuneStatus::Drifted(lost) }
}

/// What's said of a tune that was applied with errors: the first, and how many more there are.
fn problems(errors: &[String]) -> Option<String> {
    let (first, rest) = errors.split_first()?;
    let more = if rest.is_empty() { String::new() } else { format!(" (and {} more)", rest.len()) };
    Some(format!("Applied with a problem: {first}{more}"))
}

/// The saved tune in a few words, for what's filed with it (`Shared::labels`): the processor profile's name and the
/// graphics preset's (`cpu_label`, `gpu_label`). An unreadable tune file leaves both empty: nothing can be said.
/// (Whether the tune is in force is `tune_status`'s business.)
fn tune_labels(saved: &Result<tune::Cfg, String>, cpu_presets: &[settings::Preset], gpu_presets: &[settings::Preset], makers: [bool; 2]) -> [String; 2] {
    match saved {
        Ok(cfg) => [pages::tuning::cpu_label(cfg, cpu_presets), pages::tuning::gpu_label(cfg, gpu_presets, makers)],
        Err(_) => Default::default(),
    }
}

pub struct App {
    pub shared: Arc<Mutex<Shared>>,
    pub ctl: Arc<Control>,
    pub page: Page,
    pub settings: Settings,
    pub autostart: bool,
    pub tuning: pages::tuning::TuneUi,
    pub overlay: pages::overlay::OverlayUi,
    /// Looking for, downloading and installing a newer Cinder (in the background).
    pub update: crate::update::Updater,
    /// "Later" on the update notice: this version's stays away until the next start.
    pub update_later: Option<semver::Version>,
    pub closing_for_update: bool,
    /// Why the update that Cinder last closed for didn't happen.
    pub update_failed: Option<String>,
    /// The saved settings couldn't be used: why, and where they are.
    pub settings_error: Option<String>,
    /// The Settings page scrolls to its Updates card for this many more frames.
    pub show_update: u8,
    /// Settings opens at its Experimental Features box: how many more frames it scrolls there.
    pub show_experimental: u8,
    /// Windows: what the game overlay's window shows (`sync_settings` keeps it current).
    pub hud: Arc<Mutex<crate::hud::Cfg>>,
    pub procs: pages::processes::ProcsUi,
    pub net: crate::net::NetPage,
    /// The network monitor (running in the background), and what the Network page keeps for it.
    pub netmon: Arc<crate::netmon::NetMon>,
    pub net_ui: pages::network::NetUi,
    pub displays: crate::display::Displays,
    pub format: crate::format::Drives,
    /// A drive is being read for its Format dialog.
    pub format_opening: bool,
    pub history: pages::history::HistoryUi,
    /// The stress tests (running in the background) and the page's own state.
    pub stress: crate::stress::Stress,
    pub stress_ui: pages::stress::StressUi,
    /// The Drives page's tab (Drives, Activity, Benchmark), and the state of the last two.
    pub drives_tab: usize,
    pub storage_ui: pages::storage::StorageUi,
    /// The drive benchmark (running in the background) and its tab's own state.
    pub bench: crate::bench::Bench,
    pub bench_ui: pages::bench::BenchUi,
    pub health_ui: pages::health::HealthUi,
    /// The game library, shared with the session detector (`Control::lib`).
    pub lib: crate::games::Lib,
    /// The Games page: its tab and the game that's open, then the state of its Library and Sessions tabs.
    pub games: pages::GamesUi,
    pub library_ui: pages::games::LibraryUi,
    pub sessions_ui: pages::sessions::SessionsUi,
    /// Report a bug: the description while its dialog is open.
    pub bug: Option<String>,
    /// Settings → Keybinds: the one that waits for new keys, and what to say about the last ones.
    pub key_edit: Option<Action>,
    pub key_note: Option<String>,
    pub query: String,
    /// The page goes to its top with the next frame.
    pub(crate) to_top: bool,
    pub busy: Option<&'static str>,
    pub setup_needed: bool,
    /// Windows: the hardware service as a thread last found it, every 2 s. The pages are drawn under the lock on
    /// `Shared`, so they read this and never the service's files.
    pub hw: Arc<Mutex<HwLook>>,
    pub confirm: Option<Confirm>,
    /// When the confirm dialog opened (egui's clock), for its red button's wait.
    confirm_opened: Option<f64>,
    /// What draws the window ("AMD Radeon RX 7900 XTX (OpenGL 4.6)"…), for the test report.
    pub renderer: String,
    /// Why this launch is in safe mode, if it is.
    pub safe: Option<&'static str>,
    /// The window has been fitted to the screen (first frame with a known monitor).
    fitted: bool,
    /// Running from somewhere other than the install folder (Linux: a download), so offer to install.
    pub offer_install: bool,
    /// The start-up marker is still down: until Cinder has run for a few seconds after its first frame.
    starting: bool,
    /// When that frame was drawn.
    drawn: Option<std::time::Instant>,
    /// A new copy has been started, and this one is closing for it.
    restarting: bool,
    /// Current sidebar width, so floating bars can center on the content area.
    pub sidebar_w: f32,
    toasts: Vec<Toast>,
    jobs: (Sender<Job>, Receiver<Job>),
    show_request: Arc<AtomicBool>,
}

/// Linux: what makes Mesa draw in software, whichever driver is installed. main.rs sets them in safe mode.
pub const SOFTWARE_VARS: [&str; 3] = ["LIBGL_ALWAYS_SOFTWARE", "__GLX_VENDOR_LIBRARY_NAME", "__EGL_VENDOR_LIBRARY_FILENAMES"];

/// Starts a new copy of Cinder, which waits for this one to close. `safe`: this one is in safe mode, so the new one
/// isn't handed what that set (in safe mode again, it sets them itself).
pub fn restart(safe: bool) -> std::io::Result<()> {
    let mut new = std::process::Command::new(setup::program()?);
    if safe {
        SOFTWARE_VARS.iter().for_each(|v| _ = new.env_remove(v));
    }
    new.arg("--restart").spawn().map(drop)
}

/// The window's size at the first start, and the smallest it can be made.
pub const WINDOW: egui::Vec2 = vec2(1320.0, 860.0);
pub const WINDOW_MIN: egui::Vec2 = vec2(760.0, 520.0);

/// The size a window opened at `inner`, with `chrome` for its frame and title bar, should have on a screen of `mon`.
/// One the user made that fits the screen stays as it was left, up to its edges too (a snapped window). The size
/// Cinder came with, and one bigger than the screen, leave room for a taskbar or panel.
fn fit(inner: egui::Vec2, chrome: egui::Vec2, mon: egui::Vec2) -> egui::Vec2 {
    // Windows saves one that was closed while minimized as next to nothing
    let want = inner.max(WINDOW_MIN);
    if (want - WINDOW).length() >= 2.0 && (want + chrome).x <= mon.x && (want + chrome).y <= mon.y {
        return want;
    }
    vec2(want.x.min(mon.x * 0.92), want.y.min(mon.y * 0.86 - chrome.y))
}

const VIEW_UPDATE: &str = "View update";

/// The GPU and API the window is drawn with.
fn renderer(cc: &eframe::CreationContext) -> String {
    #[cfg(target_os = "linux")]
    if let Some(gl) = &cc.gl {
        use eframe::glow::HasContext;
        // SAFETY: plain queries on the context eframe just made current
        let (name, version) = unsafe { (gl.get_parameter_string(eframe::glow::RENDERER), gl.get_parameter_string(eframe::glow::VERSION)) };
        return format!("{name} (OpenGL {version})");
    }
    #[cfg(windows)]
    if let Some(rs) = &cc.wgpu_render_state {
        let a = rs.adapter.get_info();
        return format!("{} ({:?}, {:?}, driver {})", a.name, a.backend, a.device_type, format!("{} {}", a.driver, a.driver_info).trim());
    }
    let _ = cc;
    "unknown".into()
}

impl App {
    pub fn new(cc: &eframe::CreationContext, safe: Option<&'static str>) -> Self {
        let mut app = Self::build(&cc.egui_ctx, true, safe);
        app.renderer = renderer(cc);
        diag::log(&format!("drawing with {}", app.renderer));
        app
    }

    /// `live: false` skips the sampling thread and single-instance socket (screenshot tests feed data themselves).
    pub fn build(ctx: &egui::Context, live: bool, safe: Option<&'static str>) -> Self {
        crate::theme::install(ctx);
        let (settings, settings_error) = Settings::load();
        crate::theme::follow(ctx, settings.appearance);
        // safe mode keeps vendor libraries out, AMD's tuning one included
        WIN_TUNING.store(cfg!(windows) && settings.amd_tuning && safe.is_none(), Relaxed);
        WIN_NVIDIA.store(cfg!(windows) && settings.nvidia_tuning && safe.is_none(), Relaxed);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let ctl = Arc::new(Control::new(settings.interval_ms, settings.gpu.clone(), safe.is_some()));
        // before any thread that reads them is started: a first pass must not run as if everything were switched off
        Self::sync_recording(&settings, &ctl);
        let netmon = Arc::new(crate::netmon::NetMon::default());
        netmon.set(&settings);
        let show_request = Arc::new(AtomicBool::new(false));
        let jobs = channel();
        let hud = Arc::new(Mutex::new(crate::hud::Cfg::default()));
        #[cfg(windows)]
        if live {
            crate::hud::spawn(shared.clone(), hud.clone(), safe.is_some());
        }
        if live {
            sys::listen(ctx.clone(), show_request.clone());
            sampler::spawn(ctx.clone(), shared.clone(), ctl.clone());
            crate::health::spawn(shared.clone(), ctl.clone());
            crate::netmon::spawn(netmon.clone());
            crate::games::spawn(ctl.lib.clone());
            // reads files, and may wait: keep it off the first frame
            let (tx, ctx) = (jobs.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                // opened at login, Cinder can be ahead of the background service, whose version is known once it runs
                for _ in 0..20 {
                    if !setup::installed() || std::path::Path::new(tune::STATUS_FILE).exists() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                let _ = tx.send(Job::SetupNeeded(setup::needed()));
                ctx.request_repaint();
            });
        }
        let hw: Arc<Mutex<HwLook>> = Default::default();
        if live && cfg!(windows) {
            let (hw, safe) = (hw.clone(), safe.is_some());
            std::thread::spawn(move || {
                *hw.lock().unwrap() = hw_look();
                // asks Windows to start the service, which does nothing unless it is set up
                if starts_hw(safe) {
                    hw::setup::start();
                }
                loop {
                    *hw.lock().unwrap() = hw_look();
                    std::thread::sleep(std::time::Duration::from_secs(2));
                }
            });
        }
        let update = crate::update::Updater::default();
        if live {
            update.pre_releases(settings.update_pre);
            update.auto(settings.update_check);
            let (tx, ctx2, update) = (jobs.0.clone(), ctx.clone(), update.clone());
            std::thread::spawn(move || {
                if let Some((text, ok)) = update.after_restart() {
                    let _ = tx.send(Job::Updated(text, ok));
                    ctx2.request_repaint();
                }
                update.check_by_itself(&ctx2);
            });
        }
        let app = App {
            lib: ctl.lib.clone(),
            shared,
            ctl,
            page: Page::Overview,
            autostart: sys::autostart_enabled(),
            settings,
            tuning: Default::default(),
            overlay: Default::default(),
            update,
            update_later: None,
            closing_for_update: false,
            update_failed: None,
            settings_error,
            to_top: false,
            show_update: 0,
            show_experimental: 0,
            hud,
            procs: Default::default(),
            net: Default::default(),
            netmon,
            net_ui: Default::default(),
            displays: Default::default(),
            format: Default::default(),
            format_opening: false,
            history: Default::default(),
            stress: Default::default(),
            stress_ui: Default::default(),
            drives_tab: 0,
            storage_ui: Default::default(),
            bench: Default::default(),
            bench_ui: Default::default(),
            health_ui: Default::default(),
            games: Default::default(),
            library_ui: Default::default(),
            sessions_ui: Default::default(),
            bug: None,
            key_edit: None,
            key_note: None,
            query: String::new(),
            busy: None,
            setup_needed: false,
            hw,
            confirm: None,
            confirm_opened: None,
            renderer: String::new(),
            safe,
            fitted: false,
            offer_install: live && setup::offer_install(),
            starting: live,
            drawn: None,
            restarting: false,
            sidebar_w: 232.0,
            toasts: Vec::new(),
            jobs,
            show_request,
        };
        app.ctl.interval_ms.store(app.settings.interval_ms, Relaxed);
        app.sync_hud();
        app
    }

    /// Hand the code that runs off the window's thread (sampler, health thread) what Settings lets Cinder keep.
    fn sync_recording(s: &Settings, c: &Control) {
        c.storage_days.store(s.storage_days, Relaxed);
        c.storage_procs.store(s.storage_procs, Relaxed);
        c.games_record.store(s.games_record, Relaxed);
        c.games_fps.store(s.games_fps, Relaxed);
        c.health_alerts.store(s.health_alerts, Relaxed);
        c.trail.store(s.trail, Relaxed);
        // off stops a download that is going on, too
        crate::games::lock(&c.lib).download = s.epic_covers;
    }

    /// Windows: hand the game overlay's window the layout, the temperature unit and whether it's on.
    fn sync_hud(&self) {
        let s = &self.settings;
        let on = cfg!(windows) && s.overlay_on;
        self.ctl.hud.store(on, Relaxed);
        let hotkey = keybinds::of(&s.keybinds, Action::Overlay).filter(|_| self.key_edit.is_none()).and_then(|c| c.windows());
        if let Ok(mut c) = self.hud.lock() {
            *c = crate::hud::Cfg { on, overlay: s.overlay.clone(), fahrenheit: s.fahrenheit, hotkey };
        }
    }

    /// Persist preferences and push the update rate to the sampling thread.
    /// (Alert settings are copied into `Shared` every frame by `ui`, which already holds the lock.)
    pub fn sync_settings(&mut self) {
        let s = &self.settings;
        self.ctl.interval_ms.store(s.interval_ms, Relaxed);
        Self::sync_recording(s, &self.ctl);
        self.netmon.set(s);
        self.sync_hud();
        if let Err(e) = s.save() {
            self.toast(format!("Couldn't save settings: {e}"), false);
        }
    }

    /// A failure also goes in cinder.log, and with it in the test report, which names no program, game or preset: a
    /// text that does goes to `toast_unlogged`.
    pub fn toast(&mut self, text: impl Into<String>, ok: bool) {
        let text = text.into();
        if !ok {
            diag::log(&text);
        }
        self.toasts.push(Toast { text, ok, until: f64::NAN });
    }

    /// A failure whose text names a program, a game or a preset: shown, and kept out of the log.
    pub fn toast_unlogged(&mut self, text: impl Into<String>) {
        self.toasts.push(Toast { text: text.into(), ok: false, until: f64::NAN });
    }

    fn spawn_job(&mut self, ctx: &egui::Context, label: &'static str, work: impl FnOnce() -> Job + Send + 'static) {
        self.busy = Some(label);
        let (tx, ctx) = (self.jobs.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    /// Reads a drive for its Format dialog, which `poll_jobs` opens. On a thread, and not as `busy`: a drive that has
    /// stopped answering would hold up the window, or every other job, until Cinder is restarted.
    pub fn open_format(&mut self, ctx: &egui::Context, d: &crate::sampler::Disk) {
        self.format_opening = true;
        let (tx, ctx, d) = (self.jobs.0.clone(), ctx.clone(), d.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Job::FormatOpen(crate::format::read(&d)));
            ctx.request_repaint();
        });
    }

    /// Linux: restart cinder.service so the root helper applies the saved tune (Windows applies it right here).
    pub fn apply_tune(&mut self, ctx: &egui::Context) {
        if self.busy.is_none() {
            self.spawn_job(ctx, "Applying…", || Job::Apply(setup::restart_service()));
        }
    }

    /// Windows: set up (or update) NVIDIA tuning's background task, or remove it. Windows asks for permission.
    #[cfg(windows)]
    pub fn nvidia_task(&mut self, ctx: &egui::Context, on: bool) {
        if self.busy.is_none() {
            self.spawn_job(ctx, WAITING_PERMISSION, move || Job::Nvidia(on, if on { crate::nvtask::set_up() } else { crate::nvtask::remove() }));
        }
    }

    /// Windows: set up (or update) the hardware service, or remove it. Windows asks for permission; on a thread,
    /// which also looks at what that left, so the card doesn't wait for the next look. `board`: a set-up also reads
    /// the motherboard's sensor chip. `fans`: and sets the case fans by this tune file.
    pub fn hw_job(&mut self, ctx: &egui::Context, what: HwJob, board: bool, fans: Option<String>) {
        if self.busy.is_none() {
            let look = self.hw.clone();
            self.spawn_job(ctx, WAITING_PERMISSION, move || {
                // (started here too, in case setting it up left it stopped: the next start would be Cinder's next opening)
                let r = if what == HwJob::Remove { hw::setup::remove() } else { hw::setup::set_up(board, fans).inspect(|_| hw::setup::start()) };
                *look.lock().unwrap() = hw_look();
                Job::Hw(what, r)
            });
        }
    }

    /// Windows: the hardware service's state at the last look, and its document when that was of then.
    pub fn hw_state(&self) -> (hw::setup::State, Option<hw::status::Status>) {
        let look = self.hw.lock().unwrap();
        (hw::setup::state(&look.0, look.1), look.0.status.clone().filter(|st| st.live(look.1)))
    }

    /// Why Cinder shouldn't close for an update right now.
    pub fn update_blocked(&self) -> Option<&'static str> {
        if self.busy.is_some() {
            Some("Wait for what Cinder is doing now to finish, then restart.")
        } else if self.stress.status().is_some() {
            Some("A stress test is running. Stop it or let it finish, then restart.")
        } else if self.bench.status().is_some() {
            Some("A drive benchmark is running. Stop it or let it finish, then restart.")
        } else {
            None
        }
    }

    #[cfg(windows)]
    pub fn allow_fps(&mut self, ctx: &egui::Context) {
        if self.busy.is_none() {
            self.spawn_job(ctx, WAITING_PERMISSION, || Job::Fps(crate::fps::allow()));
        }
    }

    /// `applying`: Apply's restart was refused, so this setup stands in for it.
    pub fn run_setup(&mut self, ctx: &egui::Context, applying: bool) {
        if self.busy.is_none() {
            self.spawn_job(ctx, WAITING_PASSWORD, move || Job::Setup(setup::run(applying)));
        }
    }

    /// Starts a stress test, unless a drive is being formatted: one heavy job at a time (`stress::start` itself
    /// refuses beside a drive benchmark).
    fn start_stress(&self, plan: &crate::stress::Plan, ctx: &egui::Context) -> Result<(), String> {
        if self.busy == Some(FORMATTING) {
            return Err("A drive is being formatted. Wait for that to finish before starting a stress test.".into());
        }
        crate::stress::start(&self.stress, plan.clone(), self.shared.clone(), ctx.clone())
    }

    /// Linux: UDisks2 is formatting a drive, in two steps that Cinder asks for one after the other. (On Windows it's
    /// Windows' own Format window, which may only be open.)
    fn formatting(&self) -> bool {
        cfg!(target_os = "linux") && self.busy == Some(FORMATTING)
    }

    /// Keeps the window open while a drive is being formatted: closed between the two steps, Cinder would leave the
    /// drive erased and without a filesystem. (A killed process or a logout that ends it still does; formatting the
    /// drive again repairs it.) One that has just failed holds it once more, for its message. Gives what a minimized
    /// window has to say about that on the desktop: Wayland lets no app bring its window back.
    fn hold_for_format(&mut self, ctx: &egui::Context) -> Vec<String> {
        if !self.formatting() || !ctx.input(|i| i.viewport().close_requested()) {
            return Vec::new();
        }
        // a minimized window only runs `logic`, so a format that has ended may not have been noticed yet
        let seen = self.toasts.len();
        self.poll_jobs(ctx);
        if self.formatting() {
            self.toast_formatting();
        } else if self.toasts[seen..].iter().all(|t| t.ok) {
            return Vec::new();
        }
        for cmd in [egui::ViewportCommand::CancelClose, egui::ViewportCommand::Minimized(false), egui::ViewportCommand::Focus] {
            ctx.send_viewport_cmd(cmd);
        }
        self.toasts[seen..].iter().filter(|t| !t.ok).map(|t| t.text.clone()).collect()
    }

    /// Said once at a time, however often the window is asked to close.
    fn toast_formatting(&mut self) {
        if !self.toasts.iter().any(|t| t.text == CLOSE_LATER) {
            self.toast(CLOSE_LATER, false);
        }
    }

    /// The window has closed: what the recorders still hold in memory is written before the process ends. The minute
    /// of drive activity in the making, a throttling event that is going on, and a game that is still running (the next
    /// start files both as cut short). The sensor log's last minute, too. And the last click in the game library or among the benchmark results.
    pub fn closing(&self) {
        diag::log("closing"); // a log that ends without it: Cinder crashed, or was ended with the session
        let (storage, sessions, history, trail) = {
            let mut g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            (g.storage.closing(), g.sessions.closing(), g.history.closing(), g.trail.closing())
        };
        // with the lock released, and waited for: the sampler's writer threads die with the process
        // shortcut: only a closed window gets here; a killed process or a logout that ends it loses up to five
        // minutes of drive activity and of a throttling event, and a minute of the session, catch the signal if that
        // turns out to matter
        if let Some(due) = sessions {
            crate::sessions::write(due);
        }
        crate::sessions::flush();
        crate::battery::closing();
        let library = crate::games::lock(&self.lib).closing();
        for writer in [history, library, self.bench.closing()].into_iter().flatten() {
            crate::sessions::wait(|| writer.is_finished(), std::time::Duration::from_secs(3));
        }
        if let Some(due) = storage {
            crate::storage::write_and_wait(due);
        }
        if let Some(due) = trail {
            crate::trail::write_and_wait(due);
        }
    }

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs.1.try_recv() {
            if !matches!(job, Job::SetupNeeded(_) | Job::Updated(..) | Job::FormatOpen(_)) {
                self.busy = None;
                self.ctl.refresh_tune.store(true, Relaxed);
            }
            // the Processor tab's before/after comparison starts when an apply has worked, and not after one that failed
            let applied = match &job {
                Job::Apply(setup::Restart::Ok) | Job::Setup(Ok(())) => Some(true),
                // Windows applies the processor's settings apart from the graphics card's tune: that one failing leaves them in force
                Job::Apply(setup::Restart::Failed(_)) => Some(crate::powerplan::APPLIED.load(Relaxed)),
                Job::Setup(Err(_)) => Some(false),
                _ => None,
            };
            if let Some(ok) = applied {
                self.tuning.cpu.applied(&self.shared.lock().unwrap(), ok);
            }
            match job {
                Job::SetupNeeded(n) => self.setup_needed = n,
                Job::Apply(setup::Restart::Ok) => {
                    diag::log_tune();
                    #[cfg(windows)]
                    let status = crate::nvtask::merge(WIN_TUNING.load(Relaxed).then(crate::sys::adlx::status), WIN_NVIDIA.load(Relaxed).then(crate::nvtask::status));
                    #[cfg(not(windows))]
                    let status = std::fs::read(tune::STATUS_FILE).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
                    let mut errors: Vec<String> = status
                        .and_then(|v| v["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect()))
                        .unwrap_or_default();
                    // Windows: the case fans' own (None elsewhere, and while their control is off)
                    errors.extend(hw::setup::status().filter(|st| st.live(crate::tune::unix_now())).map(|st| st.fan_errors).unwrap_or_default());
                    match problems(&errors) {
                        None => self.toast("Tune applied", true),
                        Some(text) => self.toast(text, false),
                    }
                }
                Job::Apply(setup::Restart::NeedsSetup) => {
                    self.setup_needed = true;
                    self.run_setup(ctx, true);
                }
                Job::Apply(setup::Restart::Failed(e)) => self.toast(format!("Couldn't apply the tune: {e}"), false),
                Job::Setup(Ok(())) => {
                    self.setup_needed = false;
                    settings::forget_old(); // the old service that read it is gone
                    self.ctl.rediscover.store(true, Relaxed); // setup may have loaded the fan controller driver
                    let how = std::fs::read_to_string(setup::BOOT_OPTION).unwrap_or_default();
                    if crate::tune::overdrive_off() && how.starts_with("manual") {
                        self.toast("Setup complete. GPU tuning needs one boot option Cinder couldn't add: the Tuning page shows how.", true);
                    } else if crate::tune::overdrive_off() && !how.is_empty() {
                        self.toast("Setup complete. Restart the PC to turn GPU tuning on.", true);
                    } else if crate::tune::overdrive_off() {
                        self.toast("Setup complete. Your fans and CPU settings are handled at boot.", true);
                    } else {
                        self.toast("Setup complete. Your tune now applies at boot and is guarded.", true);
                    }
                }
                Job::Setup(Err(e)) => self.toast(e, false),
                #[cfg(windows)]
                Job::Fps(r) => match r {
                    Ok(()) => {
                        // tried at once: it counts from now on
                        crate::fps::ALLOWED.store(true, std::sync::atomic::Ordering::Relaxed);
                        crate::fps::PROBE.store(true, std::sync::atomic::Ordering::Relaxed);
                        self.toast("FPS is on", true);
                    }
                    Err(e) => self.toast(e, false),
                },
                #[cfg(windows)]
                Job::Nvidia(on, r) => match r {
                    Ok(()) => self.toast(if on { "NVIDIA tuning is set up" } else { "NVIDIA tuning is off" }, true),
                    Err(e) => self.toast(e, false),
                },
                Job::Hw(what, Ok(())) => {
                    self.ctl.rediscover.store(true, Relaxed); // what this PC can read has changed
                    self.toast(if what == HwJob::Remove { "The hardware service is removed" } else { "The hardware service is set up" }, true);
                }
                // `hw::setup`'s own sentence, which says what became of the service. (The card is drawn from the look
                // the job took afterwards, so its motherboard switch shows what the service is set to now)
                Job::Hw(_, Err(e)) => self.toast(e, false),
                Job::Report(Ok(path), _) => {
                    self.toast(format!("Saved {}. Send that file to whoever asked for it; Cinder never uploads it.", path.display()), true);
                    if let Some(dir) = path.parent() {
                        sys::open(dir);
                    }
                }
                Job::Report(Err(e), None) => self.toast(e, false),
                Job::Report(Err(e), text) => {
                    // (the dialog is the Settings page's: it opens again there)
                    self.bug = self.bug.take().or(text);
                    self.toast(format!("{e}. What you wrote is kept: Report a bug, in Settings, still has it."), false);
                }
                Job::Install(Err(e)) | Job::Uninstall(Err(e)) => self.toast(e, false),
                Job::Install(Ok(dir)) => {
                    self.offer_install = false;
                    self.autostart = sys::autostart_enabled();
                    self.toast(format!("Installed to {}. Cinder is in your app menu{}.", dir.display(), if self.autostart { " and opens at login" } else { "" }), true);
                }
                Job::Uninstall(Ok(())) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Job::Updated(text, true) => self.toast(text, true),
                // stays until it's been read
                Job::Updated(text, false) => self.update_failed = Some(text),
                Job::FormatOpen(r) => {
                    self.format_opening = false;
                    match r {
                        // (the click may be a while ago: not over another page or another question)
                        Ok(t) if self.page == Page::Drives && self.drives_tab == 0 && self.confirm.is_none() => self.confirm = Some(Confirm::Format(t)),
                        Ok(_) => {}
                        Err(e) => self.toast(e, false),
                    }
                }
                Job::Format(r) => {
                    self.format.forget(); // which drives may be formatted can change with it
                    let ok = r.is_ok();
                    self.toast(r.unwrap_or_else(|e| e), ok);
                }
            }
        }
    }

    /// Saves the test report zip on a worker thread (it runs the self-test, which takes a second).
    pub fn create_report(&mut self, ctx: &egui::Context, data: &Shared, description: Option<String>) {
        if self.busy.is_some() {
            return;
        }
        let input = diag::ReportInput {
            info: data.info.clone(),
            now: data.now.clone(),
            sensors: data.sensors.clone(),
            renderer: self.renderer.clone(),
            safe: self.safe.map(String::from),
            description,
            counts: diag::counts(&data.health, self.bench.view().records.len()),
            crashes: data.crashes.clone(),
            battery: crate::battery::report(&data.batteries),
            netmon: self.netmon.clone(),
        };
        self.spawn_job(ctx, "Creating test report…", move || {
            let text = input.description.clone();
            Job::Report(diag::test_report(input), text)
        });
    }

    pub fn install(&mut self, ctx: &egui::Context) {
        if self.busy.is_none() {
            self.spawn_job(ctx, INSTALLING, || Job::Install(setup::install()));
        }
    }

    /// The default and saved sizes can be bigger than a small or scaled screen, or next to nothing: `fit` and center,
    /// once.
    fn fit_to_screen(&mut self, ctx: &egui::Context) {
        let vp = ctx.input(|i| i.viewport().clone());
        let (Some(inner), Some(outer), Some(mon)) = (vp.inner_rect, vp.outer_rect, vp.monitor_size) else { return };
        self.fitted = true;
        if vp.maximized == Some(true) || vp.fullscreen == Some(true) {
            return;
        }
        let chrome = outer.size() - inner.size();
        let fit = fit(inner.size(), chrome, mon);
        if fit != inner.size() {
            // a screen smaller than the usual minimum (1280×720 at 150%) still gets the whole window on it
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(fit.min(WINDOW_MIN)));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit));
            // shortcut: centers in the primary monitor's coordinates; a window on another screen may jump. Fine until reported
            // centered above the bottom 6%, where the taskbar usually is
            let pos = (egui::vec2(mon.x, mon.y * 0.94) - fit - chrome) * 0.5;
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.max(egui::Vec2::ZERO).to_pos2()));
        }
    }

    /// Safe mode on or off from the next start, which happens right away.
    pub fn restart_with_safe_mode(&mut self, ctx: &egui::Context, on: bool) {
        // (the window wouldn't close, and the new copy would ask this one to restart again and again)
        if self.formatting() {
            return self.toast_formatting();
        }
        // once: the new copy asks this one to show itself until it has closed, which looks like the menu's request
        if std::mem::replace(&mut self.restarting, true) {
            return;
        }
        let was = diag::safe_on();
        diag::set_safe(on);
        diag::started_ok();
        self.starting = false;
        if let Err(e) = restart(self.safe.is_some()) {
            diag::set_safe(was);
            self.restarting = false;
            return self.toast(format!("Cinder couldn't restart: {e}. Close it, open it again, then try once more."), false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn toggle_recording(&mut self, data: &mut Shared) {
        match data.rec.take() {
            Some(r) => self.toast(format!("Saved {} samples to {}", r.rows, r.path.display()), true),
            None => match Recorder::start(&settings::recordings_dir()) {
                Ok(r) => data.rec = Some(r),
                Err(e) => self.toast(format!("Couldn't start recording: {e}"), false),
            },
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, data: &mut Shared) {
        ctx.options_mut(|o| o.zoom_with_keyboard = false); // egui's own keys for it; Cinder's can be changed
        if self.key_edit.is_some() {
            if self.page == Page::Settings {
                return self.catch_keys(ctx);
            }
            self.edit_key(None);
        }
        let keys = keybinds::resolve(&self.settings.keybinds);
        for action in ctx.input_mut(|i| keybinds::take(&mut i.events, &keys)) {
            match action {
                Action::Open(page) => {
                    self.open(page, data);
                }
                Action::Record => self.toggle_recording(data),
                Action::ZoomIn => egui::gui_zoom::zoom_in(ctx),
                Action::ZoomOut => egui::gui_zoom::zoom_out(ctx),
                Action::ZoomReset => ctx.set_zoom_factor(1.0),
                Action::Overlay => {} // hud.rs hears it from Windows
                Action::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    /// Settings waits for new keys for this keybind; None = no longer.
    pub fn edit_key(&mut self, action: Option<Action>) {
        self.key_edit = action;
        self.key_note = None;
        self.sync_hud(); // Windows gives the overlay's keys to nobody else, so they're let go of meanwhile
    }

    fn catch_keys(&mut self, ctx: &egui::Context) {
        let Some(action) = self.key_edit else { return };
        match ctx.input_mut(|i| keybinds::catch(&mut i.events)) {
            None => {}
            Some(Caught::Cancel) => self.edit_key(None),
            Some(Caught::Clipboard) => self.key_note = Some("Text fields need those keys to copy and paste. Try other keys.".into()),
            Some(Caught::Keys(keys)) => match keys.refused(action) {
                Some(why) => self.key_note = Some(why.into()),
                None => self.set_key(action, Some(keys)),
            },
        }
    }

    /// Gives a keybind these keys (or none), and says so when another one had them.
    pub fn set_key(&mut self, action: Action, keys: Option<keybinds::Chord>) {
        let before = keybinds::assign(&mut self.settings.keybinds, action, keys);
        self.edit_key(None);
        self.key_note = before.zip(keys).map(|(b, k)| format!("{k} was “{}”, which has no keybind now.", b.name()));
        self.sync_settings();
    }

    /// Goes to a page. Health opens on the part its mark in the sidebar is about, when that is the system's log.
    /// Asked for again while it's open, a page goes back to how it starts: out of a game or a drive, on its first tab and
    /// at its top. What was being edited stays.
    fn open(&mut self, page: Page, data: &Shared) {
        let again = self.page == page;
        self.page = page;
        self.query.clear(); // Processes and Sensors each search their own list
        if again {
            self.to_top = true;
            match page {
                Page::Games => {
                    self.games = Default::default();
                    self.library_ui.restart();
                    self.sessions_ui.unask();
                    self.sessions_ui.close();
                }
                Page::Drives => self.drives_tab = 0,
                Page::Health => (self.health_ui.section, self.health_ui.open) = Default::default(),
                Page::History => self.history = Default::default(),
                Page::Stress => (self.stress_ui.tab, self.stress_ui.open) = Default::default(),
                // (the dialog that names a profile saves the tab it was opened on)
                Page::Tuning if !self.tuning.naming => self.tuning.tab = 0,
                _ => {}
            }
        } else if page == Page::Health && data.health.alarm() != Some(crate::health::Verdict::Critical) && data.crashes.alarm(crate::tune::unix_now()) {
            self.health_ui.section = pages::health::Section::Crashes;
        }
    }

    /// `compact`: icons only, for narrow windows (labels move into tooltips).
    fn sidebar(&mut self, ui: &mut egui::Ui, data: &Shared, compact: bool) {
        let keys = keybinds::resolve(&self.settings.keybinds);
        let page_key = |page| keys.iter().find(|k| k.0 == Action::Open(page)).and_then(|k| k.1).map(|c| c.to_string()).unwrap_or_default();
        // identity
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), egui::Sense::hover());
        let logo = if compact {
            egui::Rect::from_center_size(r.center(), vec2(30.0, 30.0))
        } else {
            egui::Rect::from_min_size(pos2(r.left() + 6.0, r.center().y - 15.0), vec2(30.0, 30.0))
        };
        let p = ui.painter();
        // the icon's tile fills 108 of its 128 px, so the image overhangs the 30 px tile by 3 px each side
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        p.image(crate::chrome::logo(ui.ctx()).id(), logo.expand(3.0), uv, Color32::WHITE);
        if !compact {
            let name = p.text(pos2(logo.right() + 11.0, r.center().y - 8.0), Align2::LEFT_CENTER, "Cinder", semibold(TITLE), pal().text);
            let (at, version) = (pos2(name.right() + 7.0, name.center().y + 1.0), version_label(env!("CARGO_PKG_VERSION")));
            let size = version_size(p, &version, r.right() - at.x);
            p.text(at, Align2::LEFT_CENTER, version, regular(size), pal().text3);
            p.text(pos2(logo.right() + 11.0, r.center().y + 9.0), Align2::LEFT_CENTER, "Hardware monitor", regular(SMALL), pal().text3);
        }
        ui.add_space(10.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let shown: Vec<_> = PAGES.iter().filter(|p| page_shown(p.0)).collect();
        let mut go = None;
        // section names when the window is tall enough to keep Settings clear of the list, else hairlines, else nothing
        let items = shown.iter().filter(|p| p.0 != Page::Settings);
        let sections = items.clone().map(|p| section(p.0)).collect::<std::collections::BTreeSet<_>>().len() as f32;
        // the status block above Settings goes first
        let status = self.status_lines(data).len() as f32;
        let room = ui.available_height() - 46.0 - items.count() as f32 * 40.0 - if status > 0.0 { 26.0 + 24.0 * status } else { 0.0 };
        let (named, lines) = (!compact && room >= sections * 30.0, room >= (sections - 1.0) * 13.0);
        let mut last = "";
        // a drive or the memory with a problem marks the Health entry, with the Health page's own mark and color
        // (and a serious hardware error of the last day, until the page's list of them has been looked at)
        let logged = data.crashes.alarm(crate::tune::unix_now());
        let alarm = match data.health.alarm() {
            Some(crate::health::Verdict::Critical) => Some((icon::WARNING_CIRCLE, pal().crit, "A drive or the memory reports a critical problem")),
            _ if logged => Some((icon::WARNING_CIRCLE, pal().crit, "The system logged a serious hardware error in the last 24 hours")),
            Some(_) => Some((icon::WARNING, pal().warn, "A drive or the memory needs attention")),
            None => None,
        };
        // a short window scrolls the list, so the pages never run under Settings, nor under the status block: what
        // is running (a stress test, a benchmark, a recording) stays in sight on every page
        // (while that leaves the list five pages high: shorter still, the block gives way as before)
        let (list_h, block) = (ui.available_height() - 46.0, if status > 0.0 { 30.0 + 24.0 * status } else { 0.0 });
        let list_h = if list_h - block >= 200.0 { list_h - block } else { list_h.max(40.0) };
        egui::ScrollArea::vertical().id_salt("nav-list").max_height(list_h).auto_shrink([false, true]).show(ui, |ui| {
        for (page, ic, name) in shown.iter().filter(|p| p.0 != Page::Settings) {
            if section(*page) != last {
                let w = ui.available_width();
                if named {
                    if !last.is_empty() {
                        ui.add_space(6.0);
                    }
                    // add_space, not allocate: headings come and go with the window's height, and allocating would shift
                    // the nav items' automatic ids (losing keyboard focus); a stable id gives screen readers the name
                    let r = egui::Rect::from_min_size(ui.cursor().min, vec2(w, 20.0));
                    ui.add_space(24.0); // with the 4 px gap an allocation would leave
                    let name = section(*page);
                    ui.interact(r, Id::unique("section").with(name), egui::Sense::hover()).widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
                    ui.painter().text(pos2(r.left() + 14.0, r.center().y), Align2::LEFT_CENTER, name, medium(SMALL), pal().text3);
                } else if lines && !last.is_empty() {
                    let y = ui.cursor().top() + 4.5;
                    ui.add_space(13.0);
                    ui.painter().hline(ui.max_rect().x_range().shrink(10.0), y, Stroke::new(1.0, pal().border));
                }
                last = section(*page);
            }
            let mut item = nav_item(ui, ic, name, self.page == *page, &page_key(*page), compact);
            if let Some((mark, color, what)) = alarm.filter(|_| *page == Page::Health) {
                // at the row's right end, where a page with a shortcut shows its key; beside the icon when there are no labels
                let (at, size) = if compact { (item.rect.center() + vec2(13.0, -9.0), 13.0) } else { (pos2(item.rect.right() - 20.0, item.rect.center().y), 16.0) };
                ui.painter().text(at, Align2::CENTER_CENTER, mark, regular(size), color);
                item = item.on_hover_text(what);
            }
            if item.clicked() {
                go = Some(*page);
            }
        }
        });

        // Settings pinned to the bottom, with the status block above it
        let avail = ui.available_rect_before_wrap();
        let settings_r = egui::Rect::from_min_max(pos2(avail.left(), (avail.bottom() - 36.0).max(avail.top())), avail.max);
        if ui.scope_builder(egui::UiBuilder::new().max_rect(settings_r), |ui| nav_item(ui, icon::GEAR_SIX, "Settings", self.page == Page::Settings, &page_key(Page::Settings), compact)).inner.clicked() {
            go = Some(Page::Settings);
        }
        if let Some(page) = go {
            self.open(page, data);
        }
        let lines = self.status_lines(data);
        let h = 18.0 + lines.len() as f32 * 24.0;
        let avail = egui::Rect::from_min_max(avail.min, pos2(avail.right(), settings_r.top() - 10.0));
        // a short window keeps the pages reachable instead
        if lines.is_empty() || avail.height() < h + 8.0 {
            return;
        }
        let block = egui::Rect::from_min_max(pos2(avail.left(), avail.bottom() - h), avail.max);
        let p = ui.painter();
        p.rect(block, 10, pal().card, Stroke::new(1.0, pal().border), StrokeKind::Inside);
        for (i, (color, ic, text)) in lines.iter().enumerate() {
            let y = block.top() + 21.0 + i as f32 * 24.0;
            if compact {
                let cell = egui::Rect::from_center_size(pos2(block.center().x, y), vec2(block.width(), 24.0));
                ui.painter().text(cell.center(), Align2::CENTER_CENTER, *ic, regular(15.0), *color);
                ui.interact(cell, Id::unique("status").with(i), egui::Sense::hover()).on_hover_text(text);
            } else {
                p.text(pos2(block.left() + 12.0, y), Align2::LEFT_CENTER, *ic, regular(BODY), *color);
                p.text(pos2(block.left() + 34.0, y), Align2::LEFT_CENTER, text, medium(SMALL), pal().text2);
            }
        }
    }

    fn status_lines(&self, data: &Shared) -> Vec<(Color32, &'static str, String)> {
        let mut out = Vec::new();
        if let Some(r) = &data.rec {
            let s = r.started.elapsed().as_secs();
            out.push((pal().crit, icon::RECORD, format!("Recording {:02}:{:02}", s / 60, s % 60)));
        }
        if let Some(b) = self.busy {
            out.push((pal().text2, icon::CIRCLE_NOTCH, b.to_string()));
        }
        if let crate::update::Stage::Downloading(_) = self.update.view().stage {
            out.push((pal().text2, icon::DOWNLOAD_SIMPLE, "Downloading update".into()));
        }
        // a stress test in progress, with its time left, on whatever page the user is
        if let Some(test) = self.stress.status() {
            out.push((pal().warn, icon::GAUGE, test));
        }
        // and a drive benchmark
        if let Some(bench) = self.bench.status() {
            out.push((pal().warn, icon::HARD_DRIVES, bench));
        }
        if self.safe.is_some() {
            out.push((pal().warn, icon::LIFEBUOY, "Safe mode".into()));
        }
        let fans = data.fans().and_then(|h| {
            let custom = h["fans"].as_object().map_or(0, |f| f.len());
            if h["fan_panic"].as_bool() == Some(true) && custom > 0 {
                Some((pal().warn, icon::FAN, "Case fans at 100% (safety)".into()))
            } else if custom > 0 {
                Some((pal().aqua, icon::FAN, format!("{custom} case fan{} custom", if custom == 1 { "" } else { "s" })))
            } else {
                None
            }
        });
        if !gpu_tuning() {
            out.extend(fans);
            return out;
        }
        out.push(match tune_status(data) {
            TuneStatus::Active => (pal().good, icon::CHECK_CIRCLE, "GPU tune active".into()),
            TuneStatus::Drifted(_) => (pal().warn, icon::WARNING, "GPU tune not applied".into()),
            TuneStatus::Stock => (pal().text3, icon::CIRCLE, "No GPU tune".into()),
            TuneStatus::Invalid => (pal().warn, icon::WARNING, "Tune file unreadable".into()),
            TuneStatus::Unknown => (pal().text3, icon::CIRCLE, "GPU tune can't be checked".into()),
            TuneStatus::SafeStart => (pal().warn, icon::SHIELD_WARNING, "Clocks held at stock".into()),
            TuneStatus::OtherCard => (pal().warn, icon::WARNING, "Tune is for another card".into()),
            TuneStatus::Asleep => (pal().text3, icon::CIRCLE, "Graphics card asleep".into()),
        });
        if let Some(h) = &data.helper
            && h["guard"].as_bool() == Some(true)
        {
            let paused = h["guard_paused"].as_bool() == Some(true);
            out.push(if paused { (pal().warn, icon::SHIELD_WARNING, "Tune guard paused".into()) } else { (pal().good, icon::SHIELD_CHECK, "Tune guard on".into()) });
        }
        out.extend(fans);
        out
    }

    fn header(&mut self, ui: &mut egui::Ui, data: &mut Shared) {
        let (_, _, title) = PAGES.iter().find(|p| p.0 == self.page).copied().unwrap_or(PAGES[0]);
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui.label(RichText::new(title).font(semibold(PAGE)).color(pal().text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if crate::chrome::OWN {
                    widgets::window_controls(ui);
                    ui.add_space(4.0); // with the item spacing, a gap before the page's own buttons
                }
                ui.spacing_mut().item_spacing.x = 8.0;
                match self.page {
                    Page::Overview | Page::Performance => {
                        self.record_button(ui, data);
                        if self.page == Page::Performance {
                            let mut i = pages::performance::RANGES.iter().position(|r| r.0 == self.settings.chart_range_s).unwrap_or(1);
                            let labels: Vec<&str> = pages::performance::RANGES.iter().map(|r| r.1).collect();
                            if widgets::segmented(ui, "range", &mut i, &labels) {
                                self.settings.chart_range_s = pages::performance::RANGES[i].0;
                                self.sync_settings();
                            }
                        } else if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Reset peaks", Kind::Ghost)
                            .on_hover_text("Start session averages and peaks over from now")
                            .clicked()
                        {
                            data.reset_stats();
                        }
                    }
                    Page::Processes | Page::Sensors => {
                        widgets::search(ui, &mut self.query, if self.page == Page::Processes { "Search processes" } else { "Search sensors" }, 240.0);
                    }
                    Page::Tuning => pages::tuning::header_actions(self, ui, data),
                    Page::History => pages::history::header_actions(self, ui, data),
                    Page::Stress => pages::stress::header_actions(self, ui, data),
                    Page::Overlay => pages::overlay::header_actions(self, ui),
                    Page::System => {
                        if button(ui, Some(icon::FILE_ZIP), "Create test report", Kind::Secondary)
                            .on_hover_text("Saves a zip with this PC's hardware, readings and Cinder's logs to your Desktop. Nothing is uploaded.")
                            .clicked()
                        {
                            self.create_report(ui.ctx(), data, None);
                        }
                        if button(ui, Some(icon::COPY), "Copy system info", Kind::Secondary).clicked() {
                            let displays = self.displays.list.lock().unwrap().clone();
                            let adapters = self.net.adapters.lock().unwrap().clone();
                            ui.ctx().copy_text(diag::scrub(&pages::system::summary(data, &displays, &adapters, self.settings.fahrenheit))); // testers paste this into bug reports
                            self.toast("System info copied to the clipboard", true);
                        }
                    }
                    Page::Drives => pages::drives::header_actions(self, ui, data),
                    Page::Health => pages::health::header_actions(self, ui, data),
                    Page::Games => pages::games_header(self, ui, data),
                    Page::Network | Page::Display | Page::Settings => {}
                }
            });
        });
    }

    fn record_button(&mut self, ui: &mut egui::Ui, data: &mut Shared) {
        let (label, kind) = match &data.rec {
            Some(r) => {
                let s = r.started.elapsed().as_secs();
                (format!("Stop  {:02}:{:02}", s / 60, s % 60), Kind::Danger)
            }
            None => ("Record".to_string(), Kind::Secondary),
        };
        let r = button(ui, Some(if data.rec.is_some() { icon::STOP } else { icon::RECORD }), &label, kind)
            .on_hover_text(format!("Log every sample to a CSV file in {}{}", settings::recordings_dir().display(), keybinds::hint(&self.settings.keybinds, Action::Record)));
        if r.clicked() {
            self.toggle_recording(data);
        }
    }

    /// Safe mode and "install me" notices, above every page.
    fn notices(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(why) = self.safe {
            let body = format!("{why} Cinder draws in software and leaves out graphics driver add-ons, so some GPU readings may be missing.");
            if notice(ui, icon::LIFEBUOY, "Safe mode", &body, &["Try normal mode"], self.busy.is_none()).is_some() {
                self.restart_with_safe_mode(&ctx, false);
            }
        }
        if self.offer_install {
            let label = if self.busy == Some(INSTALLING) { INSTALLING } else { "Install" };
            if notice(ui, icon::DOWNLOAD_SIMPLE, "Install Cinder for this account?", "Adds it to your app menu. No password needed.", &[label], self.busy.is_none()).is_some() {
                self.install(&ctx);
            }
        }
        if let Some(why) = &self.update_failed
            && notice(ui, icon::WARNING_CIRCLE, "Update failed", why, &["OK"], true).is_some()
        {
            self.update_failed = None;
        }
        // stays until it's been read
        if let Some(why) = &self.settings_error
            && notice(ui, icon::WARNING_CIRCLE, "Settings couldn't be read", why, &["OK"], true).is_some()
        {
            self.settings_error = None;
        }
        // the Settings page has the whole card
        if self.page != Page::Settings {
            self.update_notice(ui);
        }
    }

    fn update_notice(&mut self, ui: &mut egui::Ui) {
        use crate::update::Stage;
        let v = self.update.view();
        let Some(new) = v.found.map(|r| r.version) else { return };
        let mine = env!("CARGO_PKG_VERSION");
        let clicked = match v.stage {
            // ("Later" is about this version: a PC that stays on still hears of the next one)
            Stage::Available if self.update_later.as_ref() != Some(&new) => {
                notice(ui, icon::DOWNLOAD_SIMPLE, "Update available", &format!("Cinder {new} is out. You have {mine}."), &[VIEW_UPDATE, "Later"], true)
            }
            // (a check that failed has no release to it, and stays silent)
            Stage::Failed(why) if self.update_later.as_ref() != Some(&new) => notice(ui, icon::WARNING_CIRCLE, "Update failed", &why, &[VIEW_UPDATE, "Later"], true),
            Stage::Ready => notice(ui, icon::ARROW_CLOCKWISE, "Restart to finish updating", &format!("Cinder {new} is downloaded. You're still running {mine}."), &[VIEW_UPDATE], true),
            _ => None,
        };
        match clicked {
            Some(0) => {
                self.page = Page::Settings;
                self.query.clear();
                self.show_update = 4;
            }
            Some(_) => self.update_later = Some(new),
            None => {}
        }
    }

    /// Banner shown until the one-time setup has installed the root helper. `running`: there is one, from before an update.
    pub fn setup_banner(&mut self, ui: &mut egui::Ui, running: bool) {
        if !self.setup_needed {
            return;
        }
        let ctx = ui.ctx().clone();
        let label = if self.busy == Some(WAITING_PASSWORD) { WAITING_PASSWORD } else { "Set up…" };
        let (title, body) = setup_text(running, setup::installed(), setup::boot_option_due());
        egui::Frame::new()
            .fill(mix_accent())
            .stroke(Stroke::new(1.0, pal().accent.gamma_multiply(0.6)))
            .corner_radius(RADIUS)
            .inner_margin(egui::Margin::symmetric(20, 16))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon::SHIELD_CHECK).font(regular(26.0)).color(pal().accent_fg));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(ui.available_width() - widgets::button_w(ui, None, label) - 24.0);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
                        ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let enabled = self.busy.is_none();
                        if ui.add_enabled_ui(enabled, |ui| button(ui, None, label, Kind::Primary)).inner.clicked() {
                            self.run_setup(&ctx, false);
                        }
                    });
                });
            });
        ui.add_space(GAP);
    }

    fn draw_toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        for t in &mut self.toasts {
            if t.until.is_nan() {
                t.until = now + 5.0;
            }
        }
        // (a minimized window draws nothing: the format it was kept open for may be over by the time it does)
        let formatting = self.formatting();
        self.toasts.retain(|t| t.until > now && (formatting || t.text != CLOSE_LATER));
        if self.toasts.is_empty() {
            return;
        }
        // above the Tuning and Overlay pages' save bar, so they never hide Apply
        let lift = if matches!(self.page, Page::Tuning | Page::Overlay) { 72.0 } else { 0.0 };
        egui::Area::new(Id::unique("toasts")).anchor(Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0 - lift)).order(egui::Order::Foreground).show(ctx, |ui| {
            for t in &self.toasts {
                egui::Frame::new()
                    .fill(pal().popup)
                    .stroke(Stroke::new(1.0, pal().border_hi))
                    .corner_radius(12)
                    .inner_margin(egui::Margin::symmetric(16, 12))
                    .shadow(egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(pal().shadow) })
                    .show(ui, |ui| {
                        ui.set_max_width(420.0);
                        ui.horizontal(|ui| {
                            let (ic, c) = if t.ok { (icon::CHECK_CIRCLE, pal().good) } else { (icon::WARNING_CIRCLE, pal().crit) };
                            ui.label(RichText::new(ic).font(regular(18.0)).color(c));
                            ui.add(egui::Label::new(RichText::new(&t.text).font(regular(BODY)).color(pal().text)).wrap());
                        });
                    });
                ui.add_space(8.0);
            }
        });
        let next = self.toasts.iter().map(|t| t.until).fold(f64::INFINITY, f64::min);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((next - now).max(0.05)));
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(what) = self.confirm.clone() else {
            self.confirm_opened = None;
            return;
        };
        let now = ctx.input(|i| i.time);
        let wait = arm_wait(*self.confirm_opened.get_or_insert(now), now, arm_secs());
        if wait > 0.0 {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        let stress_body;
        let (title, body, action) = match &what {
            Confirm::EndProcess(_, name, _) => (format!("End “{name}”?"), END_BODY, "End process".to_string()),
            Confirm::Uninstall => (
                "Uninstall Cinder?".to_string(),
                if cfg!(windows) { UNINSTALL_WINDOWS } else { "Removes Cinder, its app menu entry, start at login and game overlay, and its background service (asks for your password). Your GPU and CPU go back to stock at the next restart. Your settings stay in case you reinstall." },
                "Uninstall".to_string(),
            ),
            Confirm::Format(t) => {
                let (title, action) = crate::format::words(t);
                (title, "", action)
            }
            Confirm::Stress(plan) => {
                // (the page's lock on the readings was dropped before the dialogs are drawn)
                stress_body = stress_warning(plan, crate::stress::blind(plan.kind, &self.shared.lock().unwrap().now));
                let part = if plan.kind == crate::stress::Kind::Cpu { "processor" } else { "graphics" };
                (format!("Start the {part} stress test?"), stress_body.as_str(), "Start test".to_string())
            }
        };
        let filesystems = self.format.filesystems();
        let resp = widgets::modal("confirm").show(ctx, |ui| {
            ui.set_width(if matches!(what, Confirm::Format(_)) { 500.0 } else { 420.0 });
            ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
            ui.add_space(6.0);
            // edited in place, so what's picked and typed outlives this frame's copy
            let ready = match &mut self.confirm {
                // taller than the smallest window: the middle scrolls so the title, warning and buttons stay on
                // screen (egui keeps a scroll offset, so a warning inside could open scrolled out of view)
                Some(Confirm::Format(t)) => {
                    crate::format::warning(ui);
                    ui.add_space(12.0);
                    let h = ctx.content_rect().height() - 300.0;
                    // a bar that shows when the body overflows (the theme's floating one hides until hovered), so the
                    // Name and ERASE fields below a small window's fold can be found; its handle in the text color,
                    // as the floating one's, since a button's fill (solid's) is the dialog's own in dark mode
                    ui.spacing_mut().scroll = egui::style::ScrollStyle { foreground_color: true, ..egui::style::ScrollStyle::solid() };
                    // one heavy job at a time: not while anything else runs, a benchmark or a stress test included
                    egui::ScrollArea::vertical().id_salt("format-body").max_height(h).show(ui, |ui| crate::format::body(ui, t, &filesystems)).inner && self.busy.is_none() && self.bench.status().is_none() && self.stress.status().is_none()
                }
                _ => true,
            };
            if !body.is_empty() {
                ui.add(egui::Label::new(RichText::new(body).font(regular(BODY)).color(pal().text2)).wrap());
            }
            ui.add_space(18.0);
            let mut close = false;
            // Min, not Center: a centered row fills the height the dialog had last time, so it could never shrink
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                // disabled, it can't take focus or clicks, so neither Enter nor Space presses it early
                if ui.add_enabled_ui(ready && wait == 0.0, |ui| button(ui, None, &action, Kind::Danger)).inner.clicked() {
                    match &what {
                        Confirm::EndProcess(pid, name, start) => match sys::end_process(*pid, *start) {
                            Ok(()) => self.toast(format!("Told {name} to quit"), true),
                            Err(e) => self.toast_unlogged(format!("Couldn't end {name}: {e}")),
                        },
                        Confirm::Uninstall => {
                            if self.busy.is_none() {
                                self.spawn_job(ctx, "Uninstalling…", || Job::Uninstall(setup::uninstall()));
                            }
                        }
                        Confirm::Format(_) => {
                            let work = match &self.confirm {
                                Some(Confirm::Format(t)) => Some(crate::format::job(t)),
                                _ => None,
                            };
                            if let Some(work) = work {
                                self.spawn_job(ctx, FORMATTING, move || Job::Format(work()));
                            }
                        }
                        Confirm::Stress(plan) => match self.start_stress(plan, ctx) {
                            Ok(()) => self.page = Page::Stress,
                            Err(e) => self.toast(e, false),
                        },
                    }
                    close = true;
                }
                if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                    close = true;
                }
            });
            close
        });
        if resp.inner || resp.should_close() {
            self.confirm = None;
        }
    }
}

/// What cinder.iss's uninstaller does.
const UNINSTALL_WINDOWS: &str = "Closes Cinder and removes it, its shortcuts, start at login, logs, crash reports and downloaded game covers.\n\n\
    The processor's power settings go back to what they were, and an AMD card Cinder tuned goes back to AMD's defaults.\n\n\
    If NVIDIA tuning, the hardware service or frame rates are set up, Windows asks for permission to remove each: say no, and it stays on this PC. \
    Every account on this PC shares the hardware service.\n\n\
    PawnIO isn't removed.\n\n\
    Your settings and what Cinder recorded stay in case you reinstall.";

/// What a stress test does to the PC, said before every one starts. `blind`: this PC reports none of the
/// temperatures the test would stop at, so the promise to stop for heat can't be made.
fn stress_warning(plan: &crate::stress::Plan, blind: bool) -> String {
    let (part, extra) = match plan.kind {
        crate::stress::Kind::Cpu => ("processor", ""),
        crate::stress::Kind::Gpu => ("graphics card", " A window with the test's picture opens while it runs."),
    };
    let watch = if blind {
        format!("This PC doesn't report the {part}'s temperature to Cinder, so Cinder can't stop the test for heat: only the {part}'s own protection will. A")
    } else {
        "Cinder watches the temperatures and stops the test at the limits you set, but a".to_string()
    };
    format!(
        "This runs the {part} at full load for {}. It gets as hot as it ever will, the fans speed up and the PC draws its full power.{extra}\n\n\
         {watch} PC with weak cooling, a weak power supply or an unstable overclock can still freeze, restart or switch off. Save your work first.",
        crate::stress::duration_text(plan.secs)
    )
}

/// Seconds until a confirm dialog opened at `opened` may be confirmed. Its red button opens where the button that
/// opened it was, so without the wait a double-click's second click would press it and skip the warning.
fn arm_wait(opened: f64, now: f64, secs: f64) -> f64 {
    (opened + secs - now).max(0.0)
}

/// The banner's title, and what Setup is for and what it changes, said before the password is asked for. `running`: a
/// service from before an update still runs. `installed`: there is one, running or not. `boot_option`: Setup also edits
/// the kernel's boot options (`setup::boot_option_due`).
fn setup_text(running: bool, installed: bool, boot_option: bool) -> (&'static str, String) {
    let boot = if boot_option { " It also adds a kernel boot option that unlocks graphics tuning, where it can; that takes effect after a restart." } else { "" };
    let (title, what) = if running {
        ("Set up Cinder again", "Cinder's background service has to be set up again, most likely after an update. The one that's running keeps your tune and fans going until then. Asks for your password once.")
    } else if installed {
        ("Cinder's background service isn't running", "It applies your tune at boot, puts it back if the driver drops it, runs your case-fan curves and reads processor power. Set up installs it again and starts it. Asks for your password once.")
    } else {
        ("Finish setting up Cinder", "Optional: monitoring works without it. Installs the background service that applies your tune at boot, puts it back if the driver drops it, runs your case-fan curves and reads processor power. Asks for your password once.")
    };
    (title, format!("{what}{boot}"))
}

/// Longer than a double-click: 0.6 s covers the defaults (Windows 500 ms, KDE and GNOME 400 ms); on Windows, a slower
/// setting of the user's own too.
fn arm_secs() -> f64 {
    #[cfg(windows)]
    let ms = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() };
    // shortcut: Linux desktops' own double-click time (KDE kdeglobals, GNOME gsettings) isn't read; read it if a tester double-clicks through
    #[cfg(not(windows))]
    let ms = 0;
    (ms as f64 / 1000.0 + 0.1).max(0.6)
}

fn mix_accent() -> Color32 {
    widgets::mix(pal().card, pal().accent, 0.16)
}

/// A full-width notice with its buttons.
/// Gives the number of the action that was clicked; the first one is the rightmost.
fn notice(ui: &mut egui::Ui, ic: &str, title: &str, body: &str, actions: &[&str], enabled: bool) -> Option<usize> {
    let mut clicked = None;
    egui::Frame::new()
        .fill(widgets::mix(pal().card, pal().warn, 0.10))
        .stroke(Stroke::new(1.0, pal().warn.gamma_multiply(0.5)))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(ic).font(regular(24.0)).color(pal().warn));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - actions.iter().map(|a| widgets::button_w(ui, None, a) + 8.0).sum::<f32>() - 16.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
                    ui.add(egui::Label::new(RichText::new(body).font(regular(BODY)).color(pal().text2)).wrap());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (i, action) in actions.iter().enumerate() {
                        if ui.add_enabled_ui(enabled, |ui| button(ui, None, action, Kind::Secondary)).inner.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            });
        });
    ui.add_space(GAP);
    clicked
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // here, not in `ui`, which a window that is minimized right away never runs again (nor does egui's clock)
        if self.starting && self.drawn.is_some_and(|t| t.elapsed().as_secs_f32() > 3.0) {
            self.starting = false;
            diag::started_ok();
        }
        for text in self.hold_for_format(ctx) {
            sys::notify("Cinder", &text, true);
        }
        if self.show_request.swap(false, Relaxed) {
            // the Start menu's safe-mode entry was used while this copy runs in normal mode
            // (not during a format: the window is shown then, and the next start is in safe mode)
            if self.safe.is_none() && diag::safe_on() && !self.formatting() {
                self.restart_with_safe_mode(ctx, true);
                if self.restarting {
                    return;
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // an update is in place, or Windows' updater is waiting to put it there: close like any closed window, so
        // everything is saved, and the new version takes over
        if let crate::update::Stage::Restart(start) = self.update.view().stage
            // work started since the click finishes first (Windows' updater is already waiting, but only for a minute)
            && (start.is_none() || self.update_blocked().is_none())
            && !std::mem::replace(&mut self.closing_for_update, true)
        {
            if let Some(exe) = start {
                let _ = std::process::Command::new(exe).arg("--restart").spawn();
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if !self.fitted {
            self.fit_to_screen(ctx);
        }
        crate::theme::follow(ctx, self.settings.appearance);
    }

    /// Scroll offsets aren't worth keeping between runs (a restart would open halfway down a page).
    fn persist_egui_memory(&self) -> bool {
        false
    }

    /// Also runs when the window closes, so closing in the first few seconds doesn't count as a failed start.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        if self.starting {
            self.starting = false;
            diag::started_ok();
        }
    }

    // (eframe's Linux build hands its drawing context over here; Windows' has none to hand)
    #[cfg(target_os = "linux")]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.closing();
    }

    #[cfg(not(target_os = "linux"))]
    fn on_exit(&mut self) {
        self.closing();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        pages::games::say_failed(self);
        let ctx = ui.ctx().clone();
        self.poll_jobs(&ctx);
        self.drawn.get_or_insert_with(std::time::Instant::now);
        let shared = self.shared.clone();
        let mut data = shared.lock().unwrap();
        crate::theme::set_gpu_maker(&data.info.gpu_ids);
        pages::overlay::follow(self, &data);
        let s = &self.settings;
        data.alerts = Alerts { enabled: s.alerts, gpu_c: s.alert_gpu_c, cpu_c: s.alert_cpu_c, tune: s.alert_tune, fahrenheit: s.fahrenheit };
        data.labels = tune_labels(&data.tune_saved, &s.cpu_presets, &s.presets, pages::tuning::makers(&data));
        data.tune_ids = data.tune_saved.as_ref().map(pages::tuning::tune_ids).unwrap_or_default();
        self.shortcuts(&ctx, &mut data);
        if let Some(e) = data.rec_error.take() {
            self.toast(e, false);
        }
        self.ctl.want_procs.store(self.page == Page::Processes, Relaxed);
        self.ctl.want_tune.store(self.page == Page::Tuning, Relaxed);
        self.ctl.want_sensors.store(matches!(self.page, Page::Sensors | Page::Overlay), Relaxed);
        self.ctl.seen();

        let compact = ui.max_rect().width() < 1120.0;
        self.sidebar_w = if compact { 72.0 } else { 232.0 };
        crate::chrome::drag_area(ui);
        egui::Panel::left("nav")
            .exact_size(self.sidebar_w)
            .resizable(false)
            .frame(egui::Frame::new().fill(pal().sidebar).inner_margin(egui::Margin { left: 12, right: 12, top: 16, bottom: 14 }))
            .show(ui, |ui| self.sidebar(ui, &data, compact));
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(pal().bg)).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 32, right: 32, top: 22, bottom: 14 }).show(ui, |ui| self.header(ui, &mut data));
            if self.page == Page::Tuning {
                pages::tuning::footer(self, ui, &mut data);
            }
            if self.page == Page::Overlay {
                pages::overlay::footer(self, ui, &data);
                pages::overlay::preview(self, ui, &data);
            }
            // the Games page's tabs and its games' pages each keep their own place
            let view = (self.page == Page::Games).then(|| (self.games.tab, self.games.open.clone()));
            let mut area = egui::ScrollArea::vertical().id_salt((self.page, view)).auto_shrink([false, false]);
            if std::mem::take(&mut self.to_top) {
                area = area.vertical_scroll_offset(0.0);
            }
            area.show(ui, |ui| {
                egui::Frame::new().inner_margin(egui::Margin { left: 32, right: 32, top: 6, bottom: 32 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.notices(ui);
                    match self.page {
                        Page::Overview => pages::overview::show(self, ui, &mut data),
                        Page::Performance => pages::performance::show(self, ui, &data),
                        Page::Processes => pages::processes::show(self, ui, &data),
                        Page::Network => pages::network::show(self, ui, &data),
                        Page::Tuning => pages::tuning::show(self, ui, &mut data),
                        Page::History => pages::history::show(self, ui, &mut data),
                        Page::Stress => pages::stress::show(self, ui, &data),
                        Page::Overlay => pages::overlay::show(self, ui, &data),
                        Page::Sensors => pages::sensors::show(self, ui, &data),
                        Page::System => pages::system::show(self, ui, &data),
                        Page::Display => pages::display::show(self, ui),
                        Page::Drives => pages::drives::show(self, ui, &mut data),
                        Page::Health => pages::health::show(self, ui, &mut data),
                        Page::Games => pages::games_page(self, ui, &mut data),
                        Page::Settings => pages::prefs::show(self, ui, &mut data),
                    }
                });
            });
        });
        crate::chrome::edges(ui);
        drop(data);
        self.draw_toasts(&ctx);
        self.confirm_dialog(&ctx);
        if self.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_beside_the_name_fits() {
        assert_eq!((version_label("0.21.4"), version_label("0.22.0-pre.1")), ("0.21.4".into(), "0.22.0 Pre-release 1".into()));
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut sizes = Vec::new();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            // the room beside the name in the sidebar's 208 px
            let room = 208.0 - 47.0 - 7.0 - ui.painter().layout_no_wrap("Cinder".into(), semibold(TITLE), Color32::WHITE).size().x;
            sizes = ["0.21.4", "0.22.10-pre.12"].map(|v| version_size(ui.painter(), &version_label(v), room)).to_vec();
        });
        out.textures_delta.clear(); // (dropped unapplied, it asserts)
        assert!(sizes[0] == SMALL && sizes[1] >= 9.5, "{sizes:?}");
    }

    #[test]
    fn a_page_asked_for_again_goes_back_to_its_start() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let data = Shared::default();
        app.page = Page::Overview;
        (app.games.tab, app.games.open) = (1, Some("steam:1".into()));
        app.open(Page::Games, &data);
        assert_eq!((app.games.tab, app.games.open.as_deref()), (1, Some("steam:1")), "coming back finds it as it was left");
        app.open(Page::Games, &data);
        assert_eq!((app.page, app.games.tab, app.games.open.as_deref(), app.to_top), (Page::Games, 0, None, true));
        for page in [Page::Drives, Page::Health, Page::Stress, Page::Tuning] {
            app.open(page, &data);
            (app.drives_tab, app.stress_ui.tab, app.stress_ui.open, app.tuning.tab) = (2, 1, Some(5), 1);
            (app.health_ui.section, app.health_ui.open) = (pages::health::Section::Crashes, Some("drive".into()));
            app.open(page, &data);
            match page {
                Page::Drives => assert_eq!(app.drives_tab, 0),
                Page::Stress => assert_eq!((app.stress_ui.tab, app.stress_ui.open), (0, None)),
                Page::Tuning => assert_eq!(app.tuning.tab, 0),
                _ => assert_eq!((app.health_ui.section, app.health_ui.open.as_deref()), (pages::health::Section::Drives, None)),
            }
        }
    }

    #[test]
    fn the_pages_are_in_order() {
        assert_eq!(PAGES.last().map(|p| p.0), Some(Page::Settings));
        // every page is listed once, under its own name
        for (i, p) in PAGES.iter().enumerate() {
            assert!(PAGES[..i].iter().all(|q| q.0 != p.0 && q.2 != p.2), "{p:?}");
        }
        // each sidebar section is one run of pages, so it gets one heading
        let mut runs: Vec<&str> = PAGES.iter().map(|p| section(p.0)).collect();
        runs.dedup();
        assert_eq!(runs, ["Monitor", "Hardware", "Tools", ""]);
    }

    #[test]
    fn a_keybind_is_changed_by_pressing_it() {
        use egui::{Key, Modifiers};
        use egui_kittest::kittest::Queryable;
        let mut app = App::build(&egui::Context::default(), false, None);
        app.settings = Settings::default();
        app.page = Page::Settings;
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1024.0, 3000.0)).with_accessibility_check(false).build_ui_state(
            |ui, (app, data): &mut (App, Shared)| {
                crate::theme::install(ui.ctx());
                app.shortcuts(&ui.ctx().clone(), data);
                pages::prefs::show(app, ui, data);
            },
            (app, Shared::default()),
        );
        let click = |h: &mut egui_kittest::Harness<(App, Shared)>, label: &str| {
            h.run_steps(2);
            h.get_by_label(label).click();
            h.run_steps(2);
        };
        let press = |h: &mut egui_kittest::Harness<(App, Shared)>, m: Modifiers, key: Key| {
            h.key_press_modifiers(m, key);
            h.run_steps(2);
        };
        // Performance gets Settings' own page's keys: pressing them while it waits opens nothing
        click(&mut h, "Performance: Ctrl+2");
        assert_eq!(h.state().0.key_edit, Some(Action::Open(Page::Performance)));
        press(&mut h, Modifiers::NONE, Key::G);
        assert!(h.state().0.key_edit.is_some() && h.state().0.key_note.as_ref().is_some_and(|n| n.contains("Hold Ctrl or Alt")));
        press(&mut h, Modifiers::COMMAND, Key::Num1);
        let app = &h.state().0;
        assert_eq!((app.page, app.key_edit), (Page::Settings, None));
        assert!(app.key_note.as_ref().is_some_and(|n| n.contains("Overview")), "{:?}", app.key_note);
        // the old keys do nothing, the new ones open it
        press(&mut h, Modifiers::COMMAND, Key::Num2);
        assert_eq!(h.state().0.page, Page::Settings);
        press(&mut h, Modifiers::COMMAND, Key::Num1);
        assert_eq!(h.state().0.page, Page::Performance);
        h.state_mut().0.page = Page::Settings;
        // Esc, and a click somewhere else, leave a keybind as it was
        click(&mut h, "Quit Cinder: Ctrl+Q");
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert_eq!(h.state().0.key_edit, None);
        click(&mut h, "Quit Cinder: Ctrl+Q");
        click(&mut h, "Quit Cinder: Press keys…");
        assert_eq!(h.state().0.key_edit, None);
        click(&mut h, "Quit Cinder: Ctrl+Q");
        h.drag_at(pos2(1000.0, 10.0));
        h.drop_at(pos2(1000.0, 10.0));
        h.run_steps(2);
        assert_eq!(h.state().0.key_edit, None);
        // none, back again, and all of them
        click(&mut h, "Remove keybind: Quit Cinder");
        assert_eq!(keybinds::of(&h.state().0.settings.keybinds, Action::Quit), None);
        click(&mut h, "Reset keybind: Quit Cinder");
        assert_eq!(keybinds::of(&h.state().0.settings.keybinds, Action::Quit), Action::Quit.default());
        click(&mut h, "Reset all");
        assert!(h.state().0.settings.keybinds.is_empty());
        // zoom
        press(&mut h, Modifiers::COMMAND, Key::Plus);
        assert_eq!(h.ctx.zoom_factor(), 1.1);
        press(&mut h, Modifiers::COMMAND, Key::Num0);
        assert_eq!(h.ctx.zoom_factor(), 1.0);
        // the tests share a home: leave no settings behind in it
        h.state_mut().0.settings = Default::default();
        h.state_mut().0.sync_settings();
    }

    #[test]
    fn the_health_entry_is_marked_while_something_is_wrong() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut marks = |data: &Shared, compact: bool| {
            let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(if compact { 72.0 } else { 232.0 }, 1200.0))), ..Default::default() };
            ctx.run_ui(input(), |ui| app.sidebar(ui, data, compact)).textures_delta.clear();
            let mut out = ctx.run_ui(input(), |ui| app.sidebar(ui, data, compact));
            out.textures_delta.clear();
            let drawn = |mark: &str| out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == mark));
            (drawn(icon::WARNING), drawn(icon::WARNING_CIRCLE))
        };
        let mut data = Shared::default();
        // nothing read yet, and nothing wrong: no mark
        assert_eq!(marks(&data, false), (false, false));
        data.health = crate::health::demo(1_800_000_000);
        data.health.drives.truncate(1);
        data.health.memory = Default::default();
        assert_eq!((data.health.alarm(), marks(&data, false)), (None, (false, false)));
        // a worn drive is a warning, a failing one critical, with labels and without
        data.health = crate::health::demo(1_800_000_000);
        for compact in [false, true] {
            assert_eq!(marks(&data, compact), (false, true), "compact {compact}");
        }
        data.health.drives.truncate(2);
        assert_eq!((data.health.alarm(), marks(&data, true)), (Some(crate::health::Verdict::Attention), (true, false)));
        // a serious hardware error the system logged today marks it, until the list has been looked at; an old one never
        let now = crate::tune::unix_now();
        data.health = Default::default();
        data.crashes = crate::crashes::demo(now);
        assert_eq!(marks(&data, false), (false, true));
        data.crashes.seen(now);
        assert_eq!(marks(&data, false), (false, false));
        data.crashes = crate::crashes::demo(now - 2 * 86400);
        assert_eq!(marks(&data, false), (false, false));
    }

    #[test]
    fn the_status_block_stays_in_a_window_too_short_for_the_whole_list() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, Some("test"));
        let data = Shared::default();
        // 640 is short of the 14 pages, Settings and one status line together; 300 has no room for the block at all
        for (height, shown) in [(1200.0, true), (640.0, true), (300.0, false)] {
            let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(232.0, height))), ..Default::default() };
            ctx.run_ui(input(), |ui| app.sidebar(ui, &data, false)).textures_delta.clear();
            let mut out = ctx.run_ui(input(), |ui| app.sidebar(ui, &data, false));
            out.textures_delta.clear();
            let drawn = |what: &str| out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == what));
            assert_eq!((drawn("Safe mode"), drawn("Settings")), (shown, true), "at {height}");
        }
    }

    #[test]
    fn the_saved_tune_is_summed_up_for_what_is_filed_with_it() {
        let tune_labels = |saved: &Result<tune::Cfg, String>, cpu: &[settings::Preset], gpu: &[settings::Preset]| super::tune_labels(saved, cpu, gpu, [true; 2]);
        let cfg = |v: serde_json::Value| Ok::<tune::Cfg, String>(serde_json::from_value(v).unwrap());
        let preset = |name: &str, v: serde_json::Value| settings::Preset { name: name.into(), cfg: serde_json::from_value(v).unwrap() };
        let daily = [preset("Daily", serde_json::json!({"cpu_turbo": false}))];
        let gpu = [preset("Quiet", serde_json::json!({"power_w": 250})), preset("Fast", serde_json::json!({"power_w": 300, "sclk_max": 2800}))];
        assert_eq!(tune_labels(&cfg(serde_json::json!({})), &[], &[]), ["Stock", "Stock"]);
        assert_eq!(tune_labels(&cfg(serde_json::json!({"cpu_turbo": false})), &daily, &gpu), ["Daily", "Stock"]);
        // the graphics part goes by its preset's name, so sessions under two presets can be told apart
        assert_eq!(tune_labels(&cfg(serde_json::json!({"cpu_turbo": false, "power_w": 250})), &daily, &gpu), ["Daily", "Quiet"]);
        assert_eq!(tune_labels(&cfg(serde_json::json!({"power_w": 300, "sclk_max": 2800, "case_fans": {}})), &daily, &gpu), ["Stock", "Fast"]);
        // settings saved under no name: all that can be said is that it's tuned
        assert_eq!(tune_labels(&cfg(serde_json::json!({"cpu_turbo": false, "power_w": 300})), &daily, &gpu), ["Daily", "Tuned"]);
        // NVIDIA's settings count only while NVIDIA tuning is on, as everywhere else
        assert_eq!(tune_labels(&cfg(serde_json::json!({"nv_power_w": 250})), &[], &[preset("Cool", serde_json::json!({"nv_power_w": 250}))]), ["Stock", "Stock"]);
        assert_eq!(tune_labels(&cfg(serde_json::json!({"nv_power_w": 250, "nvidia_alpha": true})), &[], &[preset("Cool", serde_json::json!({"nv_power_w": 250}))]), ["Stock", "Cool"]);
        // a tune file that can't be read says nothing about either part
        assert_eq!(tune_labels(&Err("it isn't JSON".into()), &[], &[]), ["", ""]);
    }

    #[test]
    fn the_recording_settings_reach_the_threads_side() {
        let c = Control::new(1000, None, false);
        let read = |c: &Control| (c.storage_days.load(Relaxed), c.storage_procs.load(Relaxed), c.games_record.load(Relaxed), c.games_fps.load(Relaxed), c.health_alerts.load(Relaxed));
        assert_eq!(read(&c), (0, false, false, false, false), "nothing is kept before a window says so");
        App::sync_recording(&Settings { storage_days: 365, storage_procs: false, games_fps: false, ..Default::default() }, &c);
        assert_eq!(read(&c), (365, false, true, false, true));
        // covers are only downloaded once a window says so, and no longer when it says otherwise
        assert!(crate::games::lock(&c.lib).download, "the settings a new user has");
        App::sync_recording(&Settings { epic_covers: false, ..Default::default() }, &c);
        assert!(!crate::games::lock(&c.lib).download);
        // and a window hands them over as it is built, before it could start a thread that reads them
        let app = App::build(&egui::Context::default(), false, None);
        let s = &app.settings;
        assert_eq!(read(&app.ctl), (s.storage_days, s.storage_procs, s.games_record, s.games_fps, s.health_alerts));
    }

    #[test]
    fn the_format_dialog_opens_once_its_drive_has_been_read() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        (app.page, app.drives_tab) = (Page::Drives, 0);
        let read = |app: &mut App, r: Result<(), &str>| {
            app.format_opening = true;
            app.jobs.0.send(Job::FormatOpen(r.map(|_| Default::default()).map_err(String::from))).unwrap();
            app.poll_jobs(&ctx);
            assert!(!app.format_opening);
        };
        // another job that runs meanwhile stays the one in hand
        app.busy = Some(INSTALLING);
        read(&mut app, Ok(()));
        assert!(matches!(app.confirm, Some(Confirm::Format(_))) && app.busy == Some(INSTALLING));
        // never in place of another question, nor over another page or tab
        app.confirm = Some(Confirm::Uninstall);
        read(&mut app, Ok(()));
        assert!(matches!(app.confirm, Some(Confirm::Uninstall)));
        for (page, tab) in [(Page::Overview, 0), (Page::Drives, 2)] {
            (app.confirm, app.page, app.drives_tab) = (None, page, tab);
            read(&mut app, Ok(()));
            assert!(app.confirm.is_none());
        }
        // a drive that can't be formatted after all says why
        (app.page, app.drives_tab) = (Page::Drives, 0);
        read(&mut app, Err("Can't format sdb"));
        assert!(app.confirm.is_none() && app.toasts.last().is_some_and(|t| t.text == "Can't format sdb" && !t.ok));
    }

    #[test]
    fn the_window_stays_open_until_a_format_is_done() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        // what the window is told when the user asks it to close, minimized; and what the desktop says
        let said = std::cell::RefCell::new(Vec::new());
        let held = |app: &mut App| {
            let mut input = egui::RawInput::default();
            input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
            let out = ctx.run_logic(&input, |ctx| said.borrow_mut().extend(app.hold_for_format(ctx)));
            let told = |cmd| out.viewport_commands.get(&egui::ViewportId::ROOT).is_some_and(|c| c.contains(&cmd));
            let held = told(egui::ViewportCommand::CancelClose);
            assert_eq!((told(egui::ViewportCommand::Minimized(false)), told(egui::ViewportCommand::Focus)), (held, held), "it comes back to say why");
            held
        };
        assert!(!held(&mut app), "nothing is running");
        app.busy = Some(INSTALLING);
        assert!(!held(&mut app), "another job doesn't hold it");
        app.busy = Some(FORMATTING);
        // (Windows' own Format window belongs to Windows)
        let linux = cfg!(target_os = "linux");
        assert_eq!((held(&mut app), held(&mut app)), (linux, linux));
        assert_eq!((app.toasts.len(), said.take().len()), (linux as usize, linux as usize), "said once");
        if linux {
            // a restart would close it too: it waits as well, and changes nothing
            let safe = diag::safe_on();
            app.restart_with_safe_mode(&egui::Context::default(), !safe);
            assert!(diag::safe_on() == safe && app.toasts.len() == 1);
        }
        // opened during the format, the window says why it is still there
        let shown = |app: &mut App| {
            ctx.run_ui(egui::RawInput::default(), |ui| app.draw_toasts(ui.ctx())).textures_delta.clear();
            app.toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>()
        };
        assert_eq!(shown(&mut app), [CLOSE_LATER; 1][..linux as usize]);
        // the format ended while the window was minimized: found out here, and it closes
        app.jobs.0.send(Job::Format(Ok("Erased it".into()))).unwrap();
        assert!(!held(&mut app) && app.busy.is_none() == linux);
        // opened only now, it no longer says that a drive is being formatted
        assert_eq!(shown(&mut app), ["Erased it"; 1][..linux as usize]);
        // one that failed meanwhile is told first; the next time it closes
        app.busy = Some(FORMATTING);
        app.jobs.0.send(Job::Format(Err("The drive was erased, but making its new partition failed".into()))).unwrap();
        assert_eq!((held(&mut app), held(&mut app)), (linux, false));
        assert_eq!(said.take().len(), linux as usize);
        assert!(!linux || app.toasts.last().is_some_and(|t| t.text.starts_with("The drive was erased") && !t.ok));
    }

    /// In a process of its own, whose program file goes away while it runs, as when the download is deleted after
    /// Install: what needs that file goes on with the installed copy.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_restart_finds_the_installed_copy_and_starts_it_once() {
        use std::fs;
        use std::process::Command;
        if std::env::var_os("CINDER_RESTART_CHILD").is_none() {
            // (beside this program, so that a second name for it does instead of a copy)
            let me = std::env::current_exe().unwrap();
            let d = me.with_file_name(format!("cinder-restart-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(d.join("download")).unwrap();
            fs::create_dir_all(d.join("tmp")).unwrap();
            fs::hard_link(&me, d.join("download/cinder")).unwrap();
            let test = ["--exact", "app::tests::a_restart_finds_the_installed_copy_and_starts_it_once"];
            let out = Command::new(d.join("download/cinder")).args(test).envs(SOFTWARE_VARS.map(|v| (v, "set"))).env("CINDER_RESTART_CHILD", "1").env("TMPDIR", d.join("tmp"))
                .env("PATH", d.join("tmp")).output(); // (Install has the desktop's own programs refresh its menus: not from a test)
            let _ = fs::remove_dir_all(&d);
            let out = out.unwrap();
            let text = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && text.contains("1 passed"), "{text}");
            return;
        }
        let exe = std::env::current_exe().unwrap();
        fs::remove_file(&exe).unwrap();
        fs::write(&exe, "a newer version, put there by install.sh").unwrap();
        assert_eq!(setup::program().unwrap(), exe, "replaced while it runs");
        // Install takes what's there now, and with nothing there it says so and adds nothing
        let installed = setup::install_dir();
        assert_eq!(setup::install().as_ref(), Ok(&installed));
        assert_eq!(fs::read_to_string(installed.join("cinder")).unwrap(), "a newer version, put there by install.sh");
        fs::remove_dir_all(installed.parent().unwrap()).unwrap();
        fs::remove_dir_all(exe.parent().unwrap()).unwrap();
        assert!(setup::install().is_err_and(|e| e.contains("is gone")) && !installed.parent().unwrap().exists());

        let ctx = egui::Context::default();
        let closes = |app: &mut App, what: &dyn Fn(&mut App, &egui::Context)| {
            let out = ctx.run_logic(&egui::RawInput::default(), |ctx| what(app, ctx));
            out.viewport_commands.get(&egui::ViewportId::ROOT).is_some_and(|c| c.contains(&egui::ViewportCommand::Close))
        };
        // nothing to start: the window stays, says so, and the next start is what it would have been
        diag::set_safe(true);
        let mut app = App::build(&ctx, false, Some("test"));
        assert!(!closes(&mut app, &|app, ctx| app.restart_with_safe_mode(ctx, false)));
        assert!(diag::safe_on() && app.toasts.last().is_some_and(|t| !t.ok && t.text.starts_with("Cinder couldn't restart")));

        // installed: a program that notes how it was started
        fs::create_dir_all(&installed).unwrap();
        fs::write(installed.join("cinder"), format!("#!/bin/sh\necho \"$*{}\" >> \"$0.started\"\n", SOFTWARE_VARS.map(|v| format!(" ${{{v}-none}}")).concat())).unwrap();
        fs::set_permissions(installed.join("cinder"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        fs::write(installed.join("cinder-helper"), "").unwrap();
        assert_eq!(setup::bundled_helper(), Some(installed.join("cinder-helper")), "Set up finds the helper");
        assert!(setup::install().is_err_and(|e| e.contains("is gone")), "an older copy isn't what was to be installed");
        sys::set_autostart(true).unwrap();
        let entry = fs::read_to_string(sys::autostart_path()).unwrap();
        assert!(entry.contains(&format!("Exec=\"{}\"\n", installed.join("cinder").display())), "{entry}");
        let started = |n: usize| {
            let read = || fs::read_to_string(installed.join("cinder.started")).unwrap_or_default().lines().map(String::from).collect::<Vec<_>>();
            for _ in 0..500 {
                if read().len() >= n {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            std::thread::sleep(std::time::Duration::from_millis(300)); // one too many would show by now
            read()
        };
        // out of safe mode: without what draws in software
        assert!(closes(&mut app, &|app, ctx| app.restart_with_safe_mode(ctx, false)) && !diag::safe_on());
        assert_eq!(started(1), ["--restart none none none"]);
        // into it: the new copy asks this one to show itself before it has closed, and that starts no other. What
        // the user set themselves stays set
        let mut app = App::build(&ctx, false, None);
        assert!(closes(&mut app, &|app, ctx| app.restart_with_safe_mode(ctx, true)) && diag::safe_on());
        app.show_request.store(true, Relaxed);
        closes(&mut app, &|app, ctx| eframe::App::logic(app, ctx, &mut eframe::Frame::_new_kittest()));
        assert_eq!(started(2), ["--restart none none none", "--restart set set set"]);
    }

    #[test]
    fn a_stress_test_waits_for_a_format_to_end() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.busy = Some(FORMATTING);
        let refused = app.start_stress(&crate::stress::Plan::default(), &ctx).unwrap_err();
        assert_eq!(refused, "A drive is being formatted. Wait for that to finish before starting a stress test.");
        assert!(app.stress.status().is_none());
    }

    #[test]
    fn a_hardware_service_job_says_how_it_went_and_leaves_this_accounts_choice_alone() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.settings = Settings::default();
        let said = |app: &mut App, job: Job| {
            app.toasts.clear();
            app.busy = Some(WAITING_PERMISSION);
            app.jobs.0.send(job).unwrap();
            app.poll_jobs(&ctx);
            assert!(app.busy.is_none());
            app.toasts.iter().map(|t| (t.text.clone(), t.ok)).collect::<Vec<_>>()
        };
        // set up, updated or removed: said, and the hardware is found again at once
        for (what, text) in [(HwJob::SetUp, "The hardware service is set up"), (HwJob::Remove, "The hardware service is removed")] {
            app.ctl.rediscover.store(false, Relaxed);
            assert_eq!(said(&mut app, Job::Hw(what, Ok(()))), [(text.to_string(), true)]);
            assert!(app.ctl.rediscover.load(Relaxed), "{what:?}");
        }
        // a "no" at Windows' prompt: the service's own sentence, and nothing is found again
        let no = "Windows didn't get permission, so the hardware service isn't set up.";
        app.ctl.rediscover.store(false, Relaxed);
        app.settings.hw_board = true;
        assert_eq!(said(&mut app, Job::Hw(HwJob::SetUp, Err(no.into()))), [(no.to_string(), false)]);
        assert!(app.settings.hw_board && !app.ctl.rediscover.load(Relaxed));
        // nor is this account's choice flipped by a set-up that failed, whichever way: the switch is drawn from what
        // the service is set to, and a failure after the setting was written (the service didn't start) has changed it
        for code in [1223, 14] {
            let e = hw::setup::set_up_error(code, true);
            assert_eq!(said(&mut app, Job::Hw(HwJob::SetUp, Err(e.clone()))), [(e, false)]);
            assert!(app.settings.hw_board, "{code}");
        }
        // opening Cinder starts the service, but not in safe mode
        assert!(starts_hw(false) && !starts_hw(true));
        // never looked: no state is made up, and no document is passed off as of now
        assert_eq!(app.hw_state(), (hw::setup::State::NoDriver, None));
        // the tests share a home: leave no settings behind in it
        app.settings = Default::default();
        app.sync_settings();
    }

    #[test]
    fn the_stress_warning_never_promises_a_stop_it_cannot_make() {
        use crate::stress::{Kind, Plan};
        let plan = |kind| Plan { kind, secs: 600, ..Default::default() };
        let watched = stress_warning(&plan(Kind::Cpu), false);
        assert!(watched.starts_with("This runs the processor at full load for 10 minutes.") && watched.contains("stops the test at the limits you set") && watched.ends_with("Save your work first."), "{watched}");
        // Windows without a kernel driver: no processor temperature to stop at, and the dialog says so
        let blind = stress_warning(&plan(Kind::Cpu), true);
        assert!(blind.contains("Cinder can't stop the test for heat") && !blind.contains("stops the test at the limits you set") && blind.contains("A PC with weak cooling"), "{blind}");
        let gpu = stress_warning(&plan(Kind::Gpu), true);
        assert!(gpu.contains("graphics card's temperature") && gpu.contains("A window with the test's picture opens"), "{gpu}");
    }

    #[test]
    fn a_before_and_after_starts_only_once_the_apply_worked() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        crate::pages::cputune::demo_data(&mut app.shared.lock().unwrap());
        let change: tune::Cfg = serde_json::from_value(serde_json::json!({"cpu_turbo": false})).unwrap();
        // (how the apply ended) → a comparison is shown?
        for (job, starts) in [(Job::Apply(setup::Restart::Failed("the service didn't restart".into())), false), (Job::Setup(Err("canceled".into())), false), (Job::Apply(setup::Restart::Ok), true)] {
            app.tuning.cpu = Default::default();
            app.tuning.cpu.applying(&tune::Cfg::new(), &change, &[]);
            assert!(!app.tuning.cpu.comparing(), "saved isn't applied yet");
            app.jobs.0.send(job).unwrap();
            app.poll_jobs(&ctx);
            assert_eq!(app.tuning.cpu.comparing(), starts);
        }
        // Windows: the graphics card's tune failed but the processor's settings went on the power plan, so there is
        // a change to compare. (Only this test touches the flag.)
        crate::powerplan::APPLIED.store(true, Relaxed);
        app.tuning.cpu = Default::default();
        app.tuning.cpu.applying(&tune::Cfg::new(), &change, &[]);
        app.jobs.0.send(Job::Apply(setup::Restart::Failed("the graphics driver refused the tune".into()))).unwrap();
        app.poll_jobs(&ctx);
        crate::powerplan::APPLIED.store(false, Relaxed);
        assert!(app.tuning.cpu.comparing());
    }

    #[test]
    fn failures_and_the_close_are_in_the_log() {
        let mut app = App::build(&egui::Context::default(), false, None);
        let mark = format!("test {} {}", std::process::id(), tune::unix_now());
        app.toast(format!("Setup failed: {mark}"), false);
        app.toast(format!("Tune applied: {mark}"), true);
        app.toast_unlogged(format!("Couldn't end Example Game: {mark}"));
        app.closing();
        assert_eq!(app.toasts.iter().map(|t| t.ok).collect::<Vec<_>>(), [false, true, false]);
        // (the tests share a log, which may start a new file at any line)
        let log = ["cinder.log.1", "cinder.log"].map(|f| std::fs::read_to_string(settings::log_dir().join(f)).unwrap_or_default()).concat();
        let (_, after) = log.split_once(&format!("Setup failed: {mark}\n")).expect("the failure is in the log");
        assert!(after.lines().any(|l| l.ends_with(" closing")));
        // no success, which needs no looking into, and nothing that names a program
        assert!(!after.contains(&mark), "{after}");
    }

    #[test]
    fn a_bug_report_that_cant_be_saved_keeps_what_was_typed() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut fails = |text: Option<&str>| {
            app.jobs.0.send(Job::Report(Err("Couldn't write the test report: the disk is full".into()), text.map(String::from))).unwrap();
            app.poll_jobs(&ctx);
            (app.bug.take(), app.toasts.pop().unwrap().text.contains("What you wrote is kept"))
        };
        assert_eq!(fails(Some("The fans stop")), (Some("The fans stop".to_string()), true));
        assert_eq!(fails(None), (None, false), "a test report has no text to keep");
    }

    #[test]
    fn the_setup_banner_says_what_setup_changes() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.setup_needed = true;
        let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0))), ..Default::default() };
        ctx.run_ui(input(), |ui| app.setup_banner(ui, false)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| app.setup_banner(ui, false));
        out.textures_delta.clear();
        let (_, said) = setup_text(false, false, setup::boot_option_due());
        assert!(said.starts_with("Optional") && out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == said)));
        // the boot options are only spoken of where Setup changes them
        for (running, installed) in [(false, false), (false, true), (true, true)] {
            let said = |boot| setup_text(running, installed, boot).1;
            assert!(said(true).contains("boot option") && said(true).ends_with("after a restart.") && !said(false).contains("boot option"));
        }
        // a service that's set up and stopped isn't one that was never set up, nor one from before an update
        let (title, said) = setup_text(false, true, false);
        assert!(title == "Cinder's background service isn't running" && !said.starts_with("Optional") && !said.contains("after an update"));
    }

    #[test]
    fn lost_settings_are_told_until_its_read_and_never_saved_over() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1400.0)).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
        h.state_mut().settings_error = Some("Your settings couldn't be read. Why.".into());
        h.state_mut().settings.unsaved = true;
        h.run_steps(3);
        h.get_by_label("Settings couldn't be read");
        h.get_by_label("Your settings couldn't be read. Why.");
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert!(h.query_by_label("Settings couldn't be read").is_none());
        h.state_mut().sync_settings();
        assert!(h.state().toasts.last().is_some_and(|t| !t.ok && t.text.starts_with("Couldn't save settings: the saved ones couldn't be read")));
    }

    #[test]
    fn a_window_that_fits_the_screen_opens_as_it_was_left() {
        let at = |w: f32, h: f32, mon: (f32, f32)| fit(vec2(w, h), vec2(16.0, 39.0), mon.into());
        let (full_hd, small) = ((1920.0, 1080.0), (1280.0, 720.0));
        // snapped to half of the screen, as tall as it, or as wide
        for (w, h) in [(960.0, 1008.0), (1000.0, 1041.0), (1904.0, 700.0), (1500.0, 800.0)] {
            assert_eq!(at(w, h, full_hd), vec2(w, h));
        }
        // closed while minimized
        assert_eq!(at(64.0, 64.0, full_hd), WINDOW_MIN);
        assert_eq!(at(0.0, 0.0, full_hd), WINDOW_MIN);
        // bigger than the screen, or than a smaller one it's opened on now
        assert_eq!(at(1500.0, 1000.0, small), vec2(1280.0 * 0.92, 720.0 * 0.86 - 39.0));
        // the first start keeps clear of the taskbar, also where the window would just fit
        assert_eq!(at(WINDOW.x, WINDOW.y, full_hd), WINDOW);
        assert_eq!(at(WINDOW.x, WINDOW.y, (1440.0, 900.0)), vec2(WINDOW.x, 900.0 * 0.86 - 39.0));
        assert_eq!(at(WINDOW.x, WINDOW.y, small), vec2(1280.0 * 0.92, 720.0 * 0.86 - 39.0));
        // a screen smaller than the smallest window still gets all of it
        assert!(at(760.0, 520.0, (640.0, 480.0)).x < 640.0);
    }

    #[test]
    fn a_window_minimized_at_once_has_started_all_the_same() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.starting = true;
        // a minimized window runs this and never `ui`
        let logic = |app: &mut App| _ = ctx.run_logic(&egui::RawInput::default(), |ctx| eframe::App::logic(app, ctx, &mut eframe::Frame::_new_kittest()));
        logic(&mut app);
        assert!(app.starting, "nothing has been drawn: the graphics driver may still fail");
        ctx.run_ui(egui::RawInput::default(), |ui| eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest())).textures_delta.clear();
        logic(&mut app);
        assert!(app.starting, "drawn once, a moment ago");
        app.drawn = app.drawn.unwrap().checked_sub(std::time::Duration::from_secs(4));
        logic(&mut app);
        assert!(!app.starting);
    }

    #[test]
    fn confirm_waits_out_a_double_click() {
        assert_eq!(arm_wait(0.0, 0.0, 0.6), 0.6);
        assert!(arm_wait(0.0, 0.5, 0.6) > 0.0, "a double-click's second click comes within half a second");
        assert_eq!((arm_wait(0.0, 0.6, 0.6), arm_wait(0.0, 42.0, 0.6)), (0.0, 0.0));
        assert!(arm_wait(0.0, 0.8, 1.0) > 0.0, "a slow double-click setting waits longer");
        assert!(arm_secs() >= 0.6);
    }

    #[test]
    fn a_tune_applied_with_several_problems_says_how_many() {
        let errors = ["a refused".to_string(), "b refused".into(), "c refused".into()];
        assert_eq!(problems(&[]), None);
        assert_eq!(problems(&errors[..1]).as_deref(), Some("Applied with a problem: a refused"));
        assert_eq!(problems(&errors).as_deref(), Some("Applied with a problem: a refused (and 2 more)"));
    }

    #[test]
    fn nvidia_tune_status() {
        let nv = tune::NvState { power_w: Some(300), power_range: Some((100, 400)), power_default: Some(350), core_offset: Some(100), core_range: Some((-500, 500)), ..Default::default() };
        let mut data = Shared::default();
        data.nv = Some(nv);
        let mut tuned = |cfg: serde_json::Value| {
            data.tune_saved = Ok(serde_json::from_value(cfg).unwrap());
            tune_status(&data)
        };
        assert!(matches!(tuned(serde_json::json!({"nvidia_alpha": true, "nv_power_w": 300, "nv_core_offset_mhz": 100})), TuneStatus::Active));
        assert!(matches!(tuned(serde_json::json!({"nvidia_alpha": true, "nv_power_w": 250})), TuneStatus::Drifted(d) if d == ["power limit", "core clock offset"]));
        // switched off: the values are kept, but nothing is tuned
        assert!(matches!(tuned(serde_json::json!({"nv_power_w": 250})), TuneStatus::Stock));
    }

    #[test]
    fn each_makers_card_is_checked_against_its_own_settings() {
        let mut data = Shared::default();
        let nv = tune::NvState { pci: "0000:01:00.0".into(), power_w: Some(300), power_range: Some((100, 400)), power_default: Some(350), core_offset: Some(0), core_range: Some((-500, 500)), ..Default::default() };
        let radeon = tune::State { power_w: Some(280), power_default: Some(300), sclk_max: Some(2500), ..Default::default() };
        let mut status = |tune: Option<&tune::State>, nv: Option<&tune::NvState>, cfg: serde_json::Value| {
            (data.tune, data.nv, data.tune_saved) = (tune.cloned(), nv.cloned(), Ok(serde_json::from_value(cfg).unwrap()));
            tune_status(&data)
        };
        let nv_only = serde_json::json!({"nvidia_alpha": true, "nv_pci": "0000:01:00.0", "nv_power_w": 250});
        // the NVIDIA card dropped its tune while a Radeon nobody tuned is there too
        assert!(matches!(status(Some(&radeon), Some(&nv), nv_only.clone()), TuneStatus::Drifted(d) if d == ["power limit"]));
        // only the Radeon is tuned: the NVIDIA card's own power limit says nothing about that
        assert!(matches!(status(Some(&radeon), Some(&nv), serde_json::json!({"nvidia_alpha": true, "power_w": 280})), TuneStatus::Active));
        // both are, and both dropped it: each setting is named once
        let both = serde_json::json!({"nvidia_alpha": true, "nv_power_w": 250, "nv_core_offset_mhz": 100, "power_w": 310, "sclk_max": 2700});
        assert!(matches!(status(Some(&radeon), Some(&nv), both), TuneStatus::Drifted(d) if d == ["power limit", "core clock", "core clock offset"]));
        // the tuned card isn't the one shown, so it can't be read: that isn't "active", nor a PC without one
        let second = tune::NvState { pci: "0000:02:00.0".into(), ..nv };
        for (tune, nv) in [(None, None), (Some(&radeon), None), (None, Some(&second)), (Some(&radeon), Some(&second))] {
            assert!(matches!(status(tune, nv, nv_only.clone()), TuneStatus::Unknown));
        }
    }

    #[test]
    fn health_opens_on_what_its_mark_is_about() {
        use pages::health::Section;
        let mut app = App::build(&egui::Context::default(), false, None);
        let now = crate::tune::unix_now();
        let mut data = Shared::default();
        let mut opened = |data: &Shared, page: Page| {
            (app.health_ui.section, app.page) = (Section::Drives, Page::Overview);
            app.open(page, data);
            app.health_ui.section == Section::Crashes
        };
        assert!(!opened(&data, Page::Health), "nothing is wrong");
        data.crashes = crate::crashes::demo(now);
        assert!(opened(&data, Page::Health) && !opened(&data, Page::Drives));
        // a failing drive is the worse of the two, and what the mark says
        data.health = crate::health::demo(now);
        assert!(!opened(&data, Page::Health));
        data.health.drives.truncate(2); // only a worn one: the mark is the log's
        assert!(opened(&data, Page::Health));
        data.crashes.seen(now);
        assert!(!opened(&data, Page::Health));
    }

    #[test]
    fn the_sidebar_claims_nothing_about_a_card_it_hasnt_read() {
        let app = App::build(&egui::Context::default(), false, None);
        let mut data = Shared::default();
        let last = |data: &Shared| app.status_lines(data).pop().map(|l| l.2);
        if gpu_tuning() {
            data.tune_saved = Ok(Default::default());
            assert_eq!(last(&data).as_deref(), Some("No GPU tune"), "nothing was read that says it runs at stock");
            data.tune_saved = Ok(serde_json::from_value(serde_json::json!({"nvidia_alpha": true, "nv_power_w": 300})).unwrap());
            assert_eq!(last(&data).as_deref(), Some("GPU tune can't be checked"), "there is one, on a card that isn't shown");
        }
    }

    #[test]
    fn an_amd_tune_for_another_card_isnt_called_active_or_dropped() {
        let mut data = Shared::default();
        data.tune = Some(tune::State { id: "10027550:1da2e489".into(), power_w: Some(300), ..Default::default() });
        let mut tuned = |cfg: serde_json::Value| {
            data.tune_saved = Ok(serde_json::from_value(cfg).unwrap());
            tune_status(&data)
        };
        assert!(matches!(tuned(serde_json::json!({"power_w": 300, "amd_id": "1002744c:1da2e471"})), TuneStatus::OtherCard));
        assert!(matches!(tuned(serde_json::json!({"power_w": 300, "amd_id": "10027550:1da2e489"})), TuneStatus::Active));
        assert!(matches!(tuned(serde_json::json!({"power_w": 300})), TuneStatus::Active), "one from before 1.0 names no card");
    }

    #[test]
    fn a_card_asleep_since_the_start_isnt_called_untunable() {
        let mut data = Shared::default();
        let mut status = |asleep: bool, tune: Option<tune::State>, cfg: serde_json::Value| {
            (data.tune_asleep, data.tune, data.tune_saved) = (asleep, tune, Ok(serde_json::from_value(cfg).unwrap()));
            tune_status(&data)
        };
        let tuned = serde_json::json!({"power_w": 300});
        assert!(matches!(status(true, None, tuned.clone()), TuneStatus::Asleep));
        assert!(matches!(status(false, None, tuned.clone()), TuneStatus::Unknown), "no card");
        assert!(matches!(status(true, None, serde_json::json!({})), TuneStatus::Stock));
        // asleep again: what was read while it was awake still stands
        assert!(matches!(status(true, Some(tune::State { power_w: Some(300), ..Default::default() }), tuned), TuneStatus::Active));
    }
}
