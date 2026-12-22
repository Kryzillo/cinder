//! The window: sidebar, page header, banners, toasts, background jobs and keyboard shortcuts.

use crate::sampler::{self, Alerts, Control, Recorder, Shared};
use crate::settings::{self, Settings};
use crate::theme::*;
use crate::widgets::{self, Kind, button, nav_item};
use crate::{diag, pages, setup, sys, tune};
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
    Tuning,
    Overlay,
    Sensors,
    System,
    Display,
    Drives,
    Settings,
}

pub const PAGES: [(Page, &str, &str); 11] = [
    (Page::Overview, icon::SQUARES_FOUR, "Overview"),
    (Page::Performance, icon::CHART_LINE, "Performance"),
    (Page::Processes, icon::LIST_BULLETS, "Processes"),
    (Page::Sensors, icon::THERMOMETER, "Sensors"),
    (Page::Network, icon::WIFI_HIGH, "Network"),
    (Page::System, icon::DESKTOP_TOWER, "System"),
    (Page::Display, icon::MONITOR, "Display"),
    (Page::Drives, icon::HARD_DRIVES, "Drives"),
    (Page::Tuning, icon::SLIDERS_HORIZONTAL, "Tuning"),
    (Page::Overlay, icon::GAME_CONTROLLER, "Game overlay"),
    (Page::Settings, icon::GEAR_SIX, "Settings"),
];

/// The sidebar section a page is listed under (each section's pages sit together in PAGES).
pub fn section(page: Page) -> &'static str {
    match page {
        Page::Overview | Page::Performance | Page::Processes | Page::Sensors | Page::Network => "Monitor",
        Page::System | Page::Display | Page::Drives => "Hardware",
        Page::Tuning | Page::Overlay => "Tools",
        Page::Settings => "",
    }
}

/// The shown pages' shortcuts but Settings', in order. Not Ctrl+0, which resets egui's zoom (Ctrl+Plus and Minus zoom).
/// shortcut: with tuning shown there are ten pages besides Settings, so the tenth (Game overlay) has no number key;
/// give it another key if people ask for one
pub const PAGE_KEYS: [(egui::Key, &str); 9] = [
    (egui::Key::Num1, "Ctrl+1"),
    (egui::Key::Num2, "Ctrl+2"),
    (egui::Key::Num3, "Ctrl+3"),
    (egui::Key::Num4, "Ctrl+4"),
    (egui::Key::Num5, "Ctrl+5"),
    (egui::Key::Num6, "Ctrl+6"),
    (egui::Key::Num7, "Ctrl+7"),
    (egui::Key::Num8, "Ctrl+8"),
    (egui::Key::Num9, "Ctrl+9"),
];

/// Settings' shortcut, Ctrl+, as in many apps (spelled out: "Ctrl+, Settings" reads like punctuation).
pub const SETTINGS_KEY: (egui::Key, &str) = (egui::Key::Comma, "Ctrl+Comma");

/// How Settings → About sums up the page shortcuts for `n` pages besides Settings.
pub fn page_keys_text(n: usize) -> String {
    format!("Ctrl+1–{} switch pages · {} Settings", n.min(PAGE_KEYS.len()), SETTINGS_KEY.1)
}

const WAITING_PASSWORD: &str = "Waiting for your password…";
const INSTALLING: &str = "Installing…";
#[cfg(windows)]
const WAITING_PERMISSION: &str = "Waiting for permission…";

/// Windows: the experimental AMD tuning switch in Settings (read by the sampler too).
pub static WIN_TUNING: AtomicBool = AtomicBool::new(false);
/// Windows: the NVIDIA tuning (alpha) switch in Settings.
pub static WIN_NVIDIA: AtomicBool = AtomicBool::new(false);

/// Tuning on Windows waits for its experimental switches.
pub fn page_shown(page: Page) -> bool {
    match page {
        _ if cfg!(target_os = "linux") => true,
        Page::Tuning => WIN_TUNING.load(Relaxed) || WIN_NVIDIA.load(Relaxed),
        _ => true,
    }
}

pub enum Job {
    Apply(setup::Restart),
    Setup(Result<(), String>),
    SetupNeeded(bool),
    Report(Result<PathBuf, String>),
    Install(Result<PathBuf, String>),
    Uninstall(Result<(), String>),
    Format(Result<String, String>),
    /// The newest release on GitHub, if it's newer than this build: its version and page.
    Update(Result<Option<(String, String)>, String>),
    /// Windows: NVIDIA tuning's background task set up (true) or removed.
    #[cfg(windows)]
    Nvidia(bool, Result<(), String>),
    /// Windows: the overlay's frame counter was allowed (this account joined Performance Log Users).
    #[cfg(windows)]
    Fps(Result<(), String>),
}

/// A question that needs a yes before Cinder acts.
#[derive(Clone)]
pub enum Confirm {
    EndProcess(u32, String),
    Uninstall,
    Format(crate::format::Target),
}

pub struct Toast {
    text: String,
    ok: bool,
    until: f64,
}

/// How the saved GPU tune compares with what the GPU is running.
pub enum TuneStatus {
    Stock,
    Active,
    Drifted(Vec<&'static str>),
    Unknown,
    Invalid,
    /// Clocks and voltage are held back after a crash, until the tune is applied again.
    SafeStart,
}

pub fn tune_status(data: &Shared) -> TuneStatus {
    let status = |d: Vec<&'static str>| if d.is_empty() { TuneStatus::Active } else { TuneStatus::Drifted(d) };
    match (&data.tune_saved, &data.tune, &data.nv) {
        (Err(_), ..) => TuneStatus::Invalid,
        (Ok(cfg), ..) if !tune::has_gpu(cfg) => TuneStatus::Stock,
        _ if data.helper.as_ref().is_some_and(|h| h["safe_start"] == true) => TuneStatus::SafeStart,
        (Ok(cfg), Some(st), _) => status(tune::drift(st, cfg)),
        (Ok(cfg), None, Some(nv)) if tune::nv_on(cfg) && !tune::nv_other_card(cfg, nv) => status(tune::nv_drift(nv, cfg)),
        _ => TuneStatus::Unknown,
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
    /// A newer release that "Check for updates" found: its version and page.
    pub update: Option<(String, String)>,
    /// Windows: what the game overlay's window shows (`sync_settings` keeps it current).
    pub hud: Arc<Mutex<crate::hud::Cfg>>,
    pub procs: pages::processes::ProcsUi,
    pub net: crate::net::NetPage,
    pub displays: crate::display::Displays,
    pub format: crate::format::Drives,
    /// Report a bug: the description while its dialog is open.
    pub bug: Option<String>,
    pub query: String,
    pub busy: Option<&'static str>,
    pub setup_needed: bool,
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
    /// The start-up marker is still down until the window has drawn for a few seconds.
    starting: bool,
    /// Current sidebar width, so floating bars can centre on the content area.
    pub sidebar_w: f32,
    toasts: Vec<Toast>,
    jobs: (Sender<Job>, Receiver<Job>),
    show_request: Arc<AtomicBool>,
}

/// Starts a new copy of Cinder, which waits for this one to close.
pub fn restart() -> eframe::Result {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--restart").spawn();
    }
    Ok(())
}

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
        let settings = Settings::load();
        crate::theme::follow(ctx, settings.appearance);
        // safe mode keeps vendor libraries out, AMD's tuning one included
        WIN_TUNING.store(cfg!(windows) && settings.amd_tuning && safe.is_none(), Relaxed);
        WIN_NVIDIA.store(cfg!(windows) && settings.nvidia_tuning && safe.is_none(), Relaxed);
        let shared = Arc::new(Mutex::new(Shared::default()));
        let ctl = Arc::new(Control::new(settings.interval_ms, settings.gpu.clone(), safe.is_some()));
        let show_request = Arc::new(AtomicBool::new(false));
        let jobs = channel();
        let hud = Arc::new(Mutex::new(crate::hud::Cfg::default()));
        #[cfg(windows)]
        if live {
            crate::hud::spawn(shared.clone(), hud.clone());
        }
        if live {
            sys::listen(ctx.clone(), show_request.clone());
            sampler::spawn(ctx.clone(), shared.clone(), ctl.clone());
            // compares two binaries on disk: keep it off the first frame
            let (tx, ctx) = (jobs.0.clone(), ctx.clone());
            std::thread::spawn(move || {
                let _ = tx.send(Job::SetupNeeded(setup::needed()));
                ctx.request_repaint();
            });
        }
        let app = App {
            shared,
            ctl,
            page: Page::Overview,
            autostart: sys::autostart_enabled(),
            settings,
            tuning: Default::default(),
            overlay: Default::default(),
            update: None,
            hud,
            procs: Default::default(),
            net: Default::default(),
            displays: Default::default(),
            format: Default::default(),
            bug: None,
            query: String::new(),
            busy: None,
            setup_needed: false,
            confirm: None,
            confirm_opened: None,
            renderer: String::new(),
            safe,
            fitted: false,
            offer_install: live && setup::offer_install(),
            starting: live,
            sidebar_w: 232.0,
            toasts: Vec::new(),
            jobs,
            show_request,
        };
        app.ctl.interval_ms.store(app.settings.interval_ms, Relaxed);
        app.sync_hud();
        app
    }

    /// Windows: hand the game overlay's window the layout, the temperature unit and whether it's on.
    fn sync_hud(&self) {
        let s = &self.settings;
        let on = cfg!(windows) && s.overlay_on;
        self.ctl.hud.store(on, Relaxed);
        if let Ok(mut c) = self.hud.lock() {
            *c = crate::hud::Cfg { on, overlay: s.overlay.clone(), fahrenheit: s.fahrenheit };
        }
    }

    /// Persist preferences and push the update rate to the sampling thread.
    /// (Alert settings are copied into `Shared` every frame by `ui`, which already holds the lock.)
    pub fn sync_settings(&mut self) {
        let s = &self.settings;
        self.ctl.interval_ms.store(s.interval_ms, Relaxed);
        self.sync_hud();
        if let Err(e) = s.save() {
            self.toast(format!("Couldn't save settings: {e}"), false);
        }
    }

    pub fn toast(&mut self, text: impl Into<String>, ok: bool) {
        self.toasts.push(Toast { text: text.into(), ok, until: f64::NAN });
    }

    fn spawn_job(&mut self, ctx: &egui::Context, label: &'static str, work: impl FnOnce() -> Job + Send + 'static) {
        self.busy = Some(label);
        let (tx, ctx) = (self.jobs.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    /// Restart gpu-fan.service so the root helper applies the saved tune.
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

    /// "Check for updates": asks GitHub only when clicked. Once a newer release is found it opens that release's page.
    pub fn update_button(&mut self, ui: &mut egui::Ui) {
        if let Some((version, page)) = &self.update {
            if button(ui, Some(icon::DOWNLOAD_SIMPLE), &format!("Get Beta {version}"), Kind::Primary).on_hover_text(page).clicked() {
                sys::open(std::path::Path::new(page));
            }
        } else if button(ui, Some(icon::ARROWS_CLOCKWISE), "Check for updates", Kind::Secondary)
            .on_hover_text("Asks GitHub for Cinder's newest release. Nothing about this PC is sent.")
            .clicked()
            && self.busy.is_none()
        {
            let ctx = ui.ctx().clone();
            self.spawn_job(&ctx, "Checking for updates…", || Job::Update(crate::net::check_update()));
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

    fn poll_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(job) = self.jobs.1.try_recv() {
            if !matches!(job, Job::SetupNeeded(_)) {
                self.busy = None;
                self.ctl.refresh_tune.store(true, Relaxed);
            }
            match job {
                Job::SetupNeeded(n) => self.setup_needed = n,
                Job::Apply(setup::Restart::Ok) => {
                    #[cfg(windows)]
                    let status = crate::nvtask::merge(WIN_TUNING.load(Relaxed).then(crate::sys::adlx::status), WIN_NVIDIA.load(Relaxed).then(crate::nvtask::status));
                    #[cfg(not(windows))]
                    let status = std::fs::read(tune::STATUS_FILE).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
                    let errors: Vec<String> = status
                        .and_then(|v| v["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect()))
                        .unwrap_or_default();
                    match errors.first() {
                        None => self.toast("GPU tune applied", true),
                        Some(e) => self.toast(format!("Applied with a problem: {e}"), false),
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
                        self.overlay.fps_allowed = true;
                        self.toast("Done. Sign out of Windows and back in, and the overlay shows FPS.", true);
                    }
                    Err(e) => self.toast(e, false),
                },
                #[cfg(windows)]
                Job::Nvidia(on, r) => match r {
                    Ok(()) => self.toast(if on { "NVIDIA tuning is set up" } else { "NVIDIA tuning is off" }, true),
                    Err(e) => self.toast(e, false),
                },
                Job::Report(Ok(path)) => {
                    self.toast(format!("Saved {}. Send that file to whoever asked for it; Cinder never uploads it.", path.display()), true);
                    if let Some(dir) = path.parent() {
                        sys::open(dir);
                    }
                }
                Job::Report(Err(e)) | Job::Install(Err(e)) | Job::Uninstall(Err(e)) => self.toast(e, false),
                Job::Install(Ok(dir)) => {
                    self.offer_install = false;
                    self.autostart = sys::autostart_enabled();
                    self.toast(format!("Installed to {}. Cinder is in your app menu and opens at login.", dir.display()), true);
                }
                Job::Uninstall(Ok(())) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Job::Update(Ok(Some(found))) => {
                    self.toast(format!("Cinder Beta {} is out. Click Get Beta {} for its download page.", found.0, found.0), true);
                    self.update = Some(found);
                }
                Job::Update(Ok(None)) => self.toast(format!("Cinder Beta {} is the newest release.", env!("CARGO_PKG_VERSION")), true),
                Job::Update(Err(e)) => self.toast(e, false),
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
        };
        self.spawn_job(ctx, "Creating test report…", move || Job::Report(diag::test_report(input)));
    }

    pub fn install(&mut self, ctx: &egui::Context) {
        if self.busy.is_none() {
            self.spawn_job(ctx, INSTALLING, || Job::Install(setup::install()));
        }
    }

    /// The default and saved sizes can be bigger than a small or scaled screen: shrink to fit and centre, once.
    fn fit_to_screen(&mut self, ctx: &egui::Context) {
        let vp = ctx.input(|i| i.viewport().clone());
        let (Some(inner), Some(outer), Some(mon)) = (vp.inner_rect, vp.outer_rect, vp.monitor_size) else { return };
        self.fitted = true;
        if vp.maximized == Some(true) || vp.fullscreen == Some(true) {
            return;
        }
        // room for the title bar, and for a taskbar or panel at the bottom
        let chrome = outer.size() - inner.size();
        let fit = egui::vec2(inner.width().min(mon.x * 0.92), inner.height().min(mon.y * 0.86 - chrome.y));
        if fit != inner.size() {
            // a screen smaller than the usual minimum (1280×720 at 150%) still gets the whole window on it
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(fit.min(egui::vec2(760.0, 520.0))));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(fit));
            // shortcut: centres in the primary monitor's coordinates; a window on another screen may jump. Fine until reported
            // centred above the bottom 6%, where the taskbar usually is
            let pos = (egui::vec2(mon.x, mon.y * 0.94) - fit - chrome) * 0.5;
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.max(egui::Vec2::ZERO).to_pos2()));
        }
    }

    /// Safe mode on or off from the next start, which happens right away.
    pub fn restart_with_safe_mode(&mut self, ctx: &egui::Context, on: bool) {
        diag::set_safe(on);
        diag::started_ok();
        self.starting = false;
        let _ = restart();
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
        use egui::{Key, Modifiers};
        let pages = PAGES.iter().filter(|p| page_shown(p.0) && p.0 != Page::Settings).map(|p| p.0);
        for (k, page) in PAGE_KEYS.iter().map(|k| k.0).zip(pages).chain([(SETTINGS_KEY.0, Page::Settings)]) {
            if ctx.input_mut(|inp| inp.consume_key(Modifiers::COMMAND, k)) {
                self.page = page;
                self.query.clear();
            }
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::R)) {
            self.toggle_recording(data);
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Q)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// `compact`: icons only, for narrow windows (labels move into tooltips).
    fn sidebar(&mut self, ui: &mut egui::Ui, data: &Shared, compact: bool) {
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
            p.text(pos2(logo.right() + 11.0, r.center().y - 8.0), Align2::LEFT_CENTER, "Cinder", semibold(TITLE), pal().text);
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
        for (i, (page, ic, name)) in shown.iter().enumerate().filter(|(_, p)| p.0 != Page::Settings) {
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
            if nav_item(ui, ic, name, self.page == *page, PAGE_KEYS.get(i).map_or("", |k| k.1), compact).clicked() {
                go = Some(*page);
            }
        }

        // Settings pinned to the bottom, with the status block above it
        let avail = ui.available_rect_before_wrap();
        let settings_r = egui::Rect::from_min_max(pos2(avail.left(), (avail.bottom() - 36.0).max(avail.top())), avail.max);
        if ui.scope_builder(egui::UiBuilder::new().max_rect(settings_r), |ui| nav_item(ui, icon::GEAR_SIX, "Settings", self.page == Page::Settings, SETTINGS_KEY.1, compact)).inner.clicked() {
            go = Some(Page::Settings);
        }
        if let Some(page) = go {
            self.page = page;
            self.query.clear(); // Processes and Sensors each search their own list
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
        if self.safe.is_some() {
            out.push((pal().warn, icon::LIFEBUOY, "Safe mode".into()));
        }
        if !page_shown(Page::Tuning) {
            return out;
        }
        out.push(match tune_status(data) {
            TuneStatus::Active => (pal().good, icon::CHECK_CIRCLE, "GPU tune active".into()),
            TuneStatus::Drifted(_) => (pal().warn, icon::WARNING, "GPU tune not applied".into()),
            TuneStatus::Stock => (pal().text3, icon::CIRCLE, "Stock GPU settings".into()),
            TuneStatus::Invalid => (pal().warn, icon::WARNING, "Tune file unreadable".into()),
            TuneStatus::Unknown => (pal().text3, icon::CIRCLE, "No tunable GPU".into()),
            TuneStatus::SafeStart => (pal().warn, icon::SHIELD_WARNING, "Clocks held at stock".into()),
        });
        if let Some(h) = &data.helper {
            if h["guard"].as_bool() == Some(true) {
                let paused = h["guard_paused"].as_bool() == Some(true);
                out.push(if paused { (pal().warn, icon::SHIELD_WARNING, "Tune guard paused".into()) } else { (pal().good, icon::SHIELD_CHECK, "Tune guard on".into()) });
            }
            let custom = h["fans"].as_object().map_or(0, |f| f.len());
            if h["fan_panic"].as_bool() == Some(true) && custom > 0 {
                out.push((pal().warn, icon::FAN, "Case fans at 100% (safety)".into()));
            } else if custom > 0 {
                out.push((pal().aqua, icon::FAN, format!("{custom} case fan{} custom", if custom == 1 { "" } else { "s" })));
            }
        }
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
                            ui.ctx().copy_text(diag::scrub(&pages::system::summary(data, &displays, self.settings.fahrenheit))); // testers paste this into bug reports
                            self.toast("System info copied to the clipboard", true);
                        }
                    }
                    Page::Network | Page::Display | Page::Drives | Page::Settings => {}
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
            .on_hover_text(format!("Log every sample to a CSV file in {} (Ctrl+R)", settings::recordings_dir().display()));
        if r.clicked() {
            self.toggle_recording(data);
        }
    }

    /// Safe mode and "install me" notices, above every page.
    fn notices(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some(why) = self.safe {
            let body = format!("{why} Cinder draws in software and leaves out graphics driver add-ons, so some GPU readings may be missing.");
            if notice(ui, icon::LIFEBUOY, "Safe mode", &body, "Try normal mode", self.busy.is_none()) {
                self.restart_with_safe_mode(&ctx, false);
            }
        }
        if self.offer_install {
            let label = if self.busy == Some(INSTALLING) { INSTALLING } else { "Install" };
            if notice(ui, icon::DOWNLOAD_SIMPLE, "Install Cinder for this account?", "Adds it to your app menu and opens it at login. No password needed.", label, self.busy.is_none()) {
                self.install(&ctx);
            }
        }
    }

    /// Banner shown until the one-time setup has installed the root helper.
    pub fn setup_banner(&mut self, ui: &mut egui::Ui) {
        if !self.setup_needed {
            return;
        }
        let ctx = ui.ctx().clone();
        let label = if self.busy == Some(WAITING_PASSWORD) { WAITING_PASSWORD } else { "Set up…" };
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
                        ui.label(RichText::new("Finish setting up Cinder").font(semibold(TITLE)).color(pal().text));
                        ui.label(RichText::new("Installs the background service that applies your GPU tune at boot, puts it back if the GPU drops it, and runs the case-fan boost. Asks for your password once.").font(regular(BODY)).color(pal().text2));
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
        self.toasts.retain(|t| t.until > now);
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
        let (title, body, action) = match &what {
            Confirm::EndProcess(_, name) => (format!("End “{name}”?"), "The app is asked to quit right away. Anything unsaved in it may be lost.", "End process".to_string()),
            Confirm::Uninstall => (
                "Uninstall Cinder?".to_string(),
                "Removes Cinder, its app menu entry and start at login, and its background service (asks for your password). Your GPU and CPU go back to stock at the next restart. Your settings stay in case you reinstall.",
                "Uninstall".to_string(),
            ),
            Confirm::Format(t) => {
                let (title, action) = crate::format::words(t);
                (title, "", action)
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
                    // Name and ERASE fields below a small window's fold can be found; its handle in the text colour,
                    // as the floating one's, since a button's fill (solid's) is the dialog's own in dark mode
                    ui.spacing_mut().scroll = egui::style::ScrollStyle { foreground_color: true, ..egui::style::ScrollStyle::solid() };
                    egui::ScrollArea::vertical().id_salt("format-body").max_height(h).show(ui, |ui| crate::format::body(ui, t, &filesystems)).inner && self.busy.is_none()
                }
                _ => true,
            };
            if !body.is_empty() {
                ui.add(egui::Label::new(RichText::new(body).font(regular(BODY)).color(pal().text2)).wrap());
            }
            ui.add_space(18.0);
            let mut close = false;
            // Min, not Center: a centred row fills the height the dialog had last time, so it could never shrink
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                // disabled, it can't take focus or clicks, so neither Enter nor Space presses it early
                if ui.add_enabled_ui(ready && wait == 0.0, |ui| button(ui, None, &action, Kind::Danger)).inner.clicked() {
                    match &what {
                        Confirm::EndProcess(pid, name) => match sys::end_process(*pid) {
                            Ok(()) => self.toast(format!("Asked {name} to quit"), true),
                            Err(e) => self.toast(format!("Couldn't end {name}: {e}"), false),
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
                                // Windows: its Format window is open, maybe still waiting for Start
                                let label = if cfg!(windows) { "Windows' Format is open" } else { "Formatting…" };
                                self.spawn_job(ctx, label, move || Job::Format(work()));
                            }
                        }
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

/// Seconds until a confirm dialog opened at `opened` may be confirmed. Its red button opens where the button that
/// opened it was, so without the wait a double-click's second click would press it and skip the warning.
fn arm_wait(opened: f64, now: f64, secs: f64) -> f64 {
    (opened + secs - now).max(0.0)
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

/// A full-width notice with one action; true when the action was clicked.
fn notice(ui: &mut egui::Ui, ic: &str, title: &str, body: &str, action: &str, enabled: bool) -> bool {
    let mut clicked = false;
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
                    ui.set_max_width(ui.available_width() - widgets::button_w(ui, None, action) - 24.0);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
                    ui.add(egui::Label::new(RichText::new(body).font(regular(BODY)).color(pal().text2)).wrap());
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    clicked = ui.add_enabled_ui(enabled, |ui| button(ui, None, action, Kind::Secondary)).inner.clicked();
                });
            });
        });
    ui.add_space(GAP);
    clicked
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.show_request.swap(false, Relaxed) {
            // the Start menu's safe-mode entry was used while this copy runs in normal mode
            if self.safe.is_none() && diag::safe_on() {
                self.restart_with_safe_mode(ctx, true);
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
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

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_jobs(&ctx);
        if self.starting && ctx.input(|i| i.time) > 3.0 {
            self.starting = false;
            diag::started_ok();
        }
        let shared = self.shared.clone();
        let mut data = shared.lock().unwrap();
        crate::theme::set_gpu_maker(&data.info.gpu_ids);
        let s = &self.settings;
        data.alerts = Alerts { enabled: s.alerts, gpu_c: s.alert_gpu_c, cpu_c: s.alert_cpu_c, tune: s.alert_tune, fahrenheit: s.fahrenheit };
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
            egui::ScrollArea::vertical().id_salt(self.page).auto_shrink([false, false]).show(ui, |ui| {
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
                        Page::Overlay => pages::overlay::show(self, ui, &data),
                        Page::Sensors => pages::sensors::show(self, ui, &data),
                        Page::System => pages::system::show(self, ui, &data),
                        Page::Display => pages::display::show(self, ui),
                        Page::Drives => pages::drives::show(self, ui, &data),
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
    fn every_page_has_a_shortcut() {
        // Settings has its own key and sits last; the others take Ctrl+1 onwards, all but the tenth (Game overlay)
        let content = |shows: fn(Page) -> bool| PAGES.iter().filter(|p| p.0 != Page::Settings && shows(p.0)).count();
        assert!(content(|_| true) <= PAGE_KEYS.len() + 1, "add a shortcut key for the new page");
        assert!(content(|p| p != Page::Overlay) <= PAGE_KEYS.len(), "every page but Game overlay has a key");
        assert_eq!(PAGES.last().map(|p| p.0), Some(Page::Settings));
        // each sidebar section is one run of pages, so it gets one heading
        let mut runs: Vec<&str> = PAGES.iter().map(|p| section(p.0)).collect();
        runs.dedup();
        assert_eq!(runs, ["Monitor", "Hardware", "Tools", ""]);
        // Ctrl+0 stays egui's zoom reset
        assert!(PAGE_KEYS.iter().chain([&SETTINGS_KEY]).all(|k| k.0 != egui::Key::Num0));
        assert_eq!(page_keys_text(9), "Ctrl+1–9 switch pages · Ctrl+Comma Settings");
        assert_eq!(page_keys_text(10), page_keys_text(9));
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
}
