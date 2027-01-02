//! Cinder: hardware monitor and tuner for Linux and Windows.
#![cfg_attr(windows, windows_subsystem = "windows")] // no console window; --self-test attaches to the caller's
// MangoHud's overlay files, the root helper and most of the tuning code are Linux-only but compiled everywhere (Windows tunes through sys/adlx.rs)
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod activity;
mod app;
mod battery;
mod bench;
mod chrome;
mod crashes;
mod degrade;
mod diag;
mod display;
mod drivekey;
mod edid;
mod extras;
mod format;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' frame counter; its counting is tested everywhere
mod fps;
mod games;
mod health;
mod history;
#[cfg_attr(not(windows), allow(dead_code))] // the Windows hardware service; its readers are tested everywhere
mod hw;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' game overlay; its drawing is tested everywhere
mod hud;
#[cfg_attr(not(windows), allow(dead_code))] // Windows only; compiled and tested everywhere
mod igcl;
mod keybinds;
mod net;
mod netmon;
mod netprocs;
mod nvml;
mod nvpower;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' NVIDIA display state; compiled and tested everywhere
mod nvapi;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' NVIDIA tuning task; its pure parts are tested everywhere
mod nvtask;
mod overlay;
mod pages;
mod powerplan;
mod procio;
mod procs;
mod sampler;
mod sessions;
mod settings;
mod setup;
mod storage;
mod stress;
#[cfg(any(windows, test))]
mod smbios;
mod sys;
mod theme;
mod trail;
#[allow(dead_code)] // also compiled into the root helper, which uses the rest
mod tune;
mod update;
mod vrr;
mod widgets;

#[cfg(all(test, target_os = "linux"))]
mod live;
#[cfg(test)]
mod shots;

/// The program and its version, as `--version` prints them. Nothing may follow the version: the updaters released since
/// Beta 0.20.0 take the last word for it, and refuse the update when it isn't. "Beta" goes at 1.0.0 (a test says so).
pub const NAME: &str = concat!("Cinder Beta ", env!("CARGO_PKG_VERSION"));

#[cfg(not(windows))]
const USAGE: &str = "Usage: cinder [option]
  --safe-mode   start with software drawing and without vendor GPU libraries
  --self-test   check that Cinder can read this PC, print the result and exit (0 = passed)
  --install     add Cinder to the app menu and start it at login
  --uninstall   remove Cinder and its background service
  --version     print the version";
#[cfg(windows)]
const USAGE: &str = "Usage: cinder [option]
  --safe-mode   start with software drawing and without vendor GPU libraries
  --self-test   check that Cinder can read this PC and exit (0 = passed); the result is also saved to
                %LOCALAPPDATA%\\Cinder\\logs\\self-test.txt
  --version     print the version
Command Prompt doesn't wait for windowed programs: use  start /b /wait cinder --self-test  to get the output
and the exit code.";

/// Prints a line; a reader that went away (a closed pipe) isn't worth a panic message.
fn out(s: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "{s}");
}

fn main() -> eframe::Result {
    #[cfg(windows)]
    sys::system_dlls_only();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    // NVIDIA tuning's elevated setup and its scheduled task, the hardware service and its setup, and the updater: no
    // window, nothing else of the app
    #[cfg(windows)]
    if let Some(code) = nvtask::run_mode(&args).or_else(|| hw::setup::run_mode(&args)).or_else(|| fps::run_mode(&args)).or_else(|| update::run_mode(&args)).or_else(|| extras::run_mode(&args)) {
        std::process::exit(code);
    }
    // the uninstaller: the power plan's processor settings go back to what they were before Cinder changed them
    #[cfg(windows)]
    if has("--cpu-restore") {
        std::process::exit(powerplan::restore().is_err() as i32);
    }
    // the uninstaller again: an AMD card's tune stays in AMD's driver without Cinder. It waits for this, so not for
    // ever if that driver hangs
    #[cfg(windows)]
    if has("--amd-restore") {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(sys::adlx::restore()));
        std::process::exit(!matches!(rx.recv_timeout(std::time::Duration::from_secs(30)), Ok(Ok(()))) as i32);
    }
    // the GPU stress test's own window: a separate program, so a driver fault there can't take Cinder down
    if let Some(code) = stress::gpu::run_mode(&args) {
        std::process::exit(code);
    }
    let known = ["--safe-mode", "--self-test", "--install", "--uninstall", "--version", "--help", "-h", "--restart"];
    if let Some(bad) = args.iter().find(|a| !known.contains(&a.as_str())) {
        sys::attach_console();
        eprintln!("Unknown option {bad}\n{USAGE}");
        std::process::exit(2);
    }
    if has("--help") || has("-h") || has("--version") {
        sys::attach_console();
        out(if has("--version") { NAME } else { USAGE });
        return Ok(());
    }
    // (not for the modes above: they run beside a Cinder that says how they went, or as SYSTEM, in its own profile)
    diag::install_panic_hook();
    if has("--self-test") {
        sys::attach_console();
        let gpu = settings::Settings::read(&settings::Settings::path()).ok().flatten().and_then(|s| s.gpu); // the card picked in Settings
        let (ok, text) = diag::self_test(gpu.as_deref(), has("--safe-mode"));
        out(text.trim_end());
        std::process::exit(if ok { 0 } else { 1 });
    }
    if has("--install") || has("--uninstall") {
        sys::attach_console();
        // (Settings asks first, and says what goes)
        #[cfg(windows)]
        if has("--uninstall") {
            eprintln!("On Windows, uninstall Cinder from its Settings > Troubleshooting, or from Windows' Settings > Apps");
            std::process::exit(1);
        }
        let done = if has("--install") { setup::install().map(|p| format!("Installed Cinder to {}", p.display())) } else { setup::uninstall().map(|()| "Removed Cinder".into()) };
        match done {
            Ok(msg) => out(&msg),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }
    settings::migrate();

    // Plasma starts apps without WAYLAND_DISPLAY; winit, unlike libwayland, won't assume the default socket
    #[cfg(target_os = "linux")]
    if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"].iter().all(|v| std::env::var_os(v).is_none())
        && std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("wayland-0").exists())
    {
        // SAFETY: nothing else is running yet
        unsafe { std::env::set_var("WAYLAND_DISPLAY", "wayland-0") };
    }
    // from SSH or a text console: not a graphics problem, so don't let it switch safe mode on
    #[cfg(target_os = "linux")]
    if ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"].iter().all(|v| std::env::var_os(v).is_none()) {
        eprintln!("Cinder needs a desktop session to open its window. --self-test works from here.");
        std::process::exit(1);
    }
    // the safe-mode shortcut: on until "Try normal mode", and a copy that's already running restarts into it
    if has("--safe-mode") {
        diag::set_safe(true);
    }
    // a restart waits for the old window to close, which can take a while: up to 3 s for each file it saves to a drive
    // that doesn't answer, 8 s for a graphics test whose driver hangs. Any other launch hands over to a running one
    let tries = if has("--restart") { 300 } else { 1 };
    let running = (0..tries).all(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        sys::forward_to_running()
    });
    if running {
        return Ok(());
    }
    // another copy is still starting (its window answers above once it's there): wait for it instead of taking its
    // unfinished start for a failed one. Not for ever: if it hangs, this one goes on, in safe mode
    #[cfg(target_os = "linux")]
    for _ in 0..100 {
        if sys::claim() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        if sys::forward_to_running() {
            return Ok(());
        }
    }

    let safe = diag::safe_mode();
    if diag::cut_short() {
        diag::log("the last run ended without closing: it crashed or was ended, or the PC went down");
    }
    diag::log(&format!("{NAME} starting{}", if safe.is_some() { " in safe mode" } else { "" }));
    let result = run(safe);
    if let Err(e) = &result {
        let (opened, session) = (OPENED.load(std::sync::atomic::Ordering::Relaxed), matches!(e, eframe::Error::WinitEventLoop(_)));
        diag::log(&format!("{}: {e}", what_ended(opened, session)));
        // no display server to talk to (a stale DISPLAY over SSH, or too early at login): not a graphics problem
        if session {
            diag::started_ok();
            // nor is one that went away while Cinder ran, as when the user logs out: everything is saved by now
            if opened {
                return Ok(());
            }
            eprintln!("Cinder couldn't reach the desktop session: {e}");
            std::process::exit(1);
        }
        if safe.is_none() {
            // the graphics driver refused: try once more drawing in software
            diag::set_safe(true);
            diag::started_ok();
            match app::restart(false) {
                Ok(()) => return Ok(()),
                Err(e) => diag::log(&format!("couldn't start again in safe mode: {e}")),
            }
        }
    }
    result
}

/// The window has been open: `run` lasts until it's gone.
static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What cinder.log says about the error the window ended with. `session`: it's the connection to the desktop session.
fn what_ended(opened: bool, session: bool) -> &'static str {
    match (opened, session) {
        (false, _) => "couldn't open the window",
        (true, true) => "the connection to the desktop session ended",
        (true, false) => "the window closed on an error",
    }
}

#[test]
fn a_window_that_was_open_isnt_said_to_have_failed_to_open() {
    assert_eq!([(false, true), (false, false)].map(|(o, s)| what_ended(o, s)), ["couldn't open the window"; 2]);
    assert!([true, false].iter().all(|s| !what_ended(true, *s).contains("open the window")));
}

fn run(safe: Option<&'static str>) -> eframe::Result {
    #[cfg(target_os = "linux")]
    if safe.is_some() {
        // Mesa's software renderer, even where an NVIDIA driver would otherwise be picked
        let [software, glx, egl] = app::SOFTWARE_VARS;
        // SAFETY: nothing else is running yet
        unsafe {
            std::env::set_var(software, "1");
            std::env::set_var(glx, "mesa");
            let mesa = ["/usr/share/glvnd/egl_vendor.d/50_mesa.json", "/usr/share/glvnd/egl_vendor.d/51_mesa.json"];
            if let Some(json) = mesa.iter().find(|p| std::path::Path::new(p).exists()) {
                std::env::set_var(egl, json);
            }
        }
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/cinder-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cinder")
            .with_app_id(settings::APP_ID)
            .with_icon(icon)
            // Linux: Cinder draws its own title bar (src/chrome.rs), as KWin's can't match its colors or drop the icon
            .with_decorations(!chrome::OWN)
            .with_inner_size(app::WINDOW)
            .with_min_inner_size(app::WINDOW_MIN),
        persist_window: true,
        // safe mode opens whatever is wrong with this PC's fonts; names in scripts Cinder's own don't have show as boxes
        system_font_fallback: safe.is_none(),
        // window state next to the settings, so there's one folder to back up or remove
        persistence_path: Some(settings::config_dir().join("window.ron")), // a file, though eframe's doc says folder
        #[cfg(windows)]
        wgpu_options: wgpu_options(safe.is_some()),
        ..Default::default()
    };
    // a Cinder that was killed leaves the overlay's frame counter listening, and the Network page's list of programs
    #[cfg(windows)]
    {
        fps::stop();
        sys::net::stop();
    }
    let run = eframe::run_native("Cinder", options, Box::new(move |cc| {
        OPENED.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(Box::new(app::App::new(cc, safe)))
    }));
    // Windows keeps the overlay's frame counter listening after Cinder is gone unless it's told to stop
    #[cfg(windows)]
    if fps::STATE.load(std::sync::atomic::Ordering::Relaxed) == fps::RUNNING {
        fps::stop();
    }
    #[cfg(windows)]
    sys::net::stop();
    run
}

/// Which of the adapters Windows lists Cinder draws with, much as wgpu itself would choose (the first of the kind the
/// power preference asks for, then the next kind), with one exception: Intel's Vulkan driver is passed over. It
/// crashed Cinder at every start on a 12th-generation laptop (igvk64.dll 30.0.101.1994, an access violation inside
/// the driver), where the same graphics chip's Direct3D 12 adapter draws fine.
/// `infos`: each adapter's vendor, backend and kind; `fits`: whether an adapter can draw to the window.
#[cfg(windows)]
fn pick_adapter(infos: &[(u32, eframe::wgpu::Backend, eframe::wgpu::DeviceType)], fast_first: bool, fits: impl Fn(usize) -> bool) -> Option<usize> {
    use eframe::wgpu;
    use wgpu::DeviceType::*;
    let rank = |kind: wgpu::DeviceType| match (kind, fast_first) {
        (IntegratedGpu, false) | (DiscreteGpu, true) => 0,
        (IntegratedGpu, true) | (DiscreteGpu, false) => 1,
        (Cpu, _) => 3,
        _ => 2,
    };
    let intel_vulkan = |i: &usize| infos[*i].0 == 0x8086 && infos[*i].1 == wgpu::Backend::Vulkan;
    (0..infos.len()).filter(|i| !intel_vulkan(i)).filter(|i| fits(*i)).min_by_key(|i| rank(infos[*i].2))
}

/// Direct3D 12 on the power-saving GPU (a monitor shouldn't keep a laptop's fast GPU awake); safe mode draws with
/// WARP, Windows' software renderer.
#[cfg(windows)]
fn wgpu_options(safe: bool) -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu;
    let mut setup = WgpuSetupCreateNew::without_display_handle(); // eframe fills in the display
    if wgpu::PowerPreference::from_env().is_none() {
        setup.power_preference = wgpu::PowerPreference::LowPower;
    }
    let fast_first = setup.power_preference == wgpu::PowerPreference::HighPerformance;
    setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| {
        let picked = if safe {
            adapters.iter().find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu)
        } else {
            let infos: Vec<(u32, wgpu::Backend, wgpu::DeviceType)> = adapters.iter().map(|a| (a.get_info().vendor, a.get_info().backend, a.get_info().device_type)).collect();
            // (an adapter that is left out is not asked about the window either: asking is a call into its driver)
            pick_adapter(&infos, fast_first, |i| surface.is_none_or(|s| adapters[i].is_surface_supported(s))).map(|i| &adapters[i])
        };
        // (when nothing else can draw to the window, the first adapter Windows lists is used as before, Intel's
        // Vulkan one included)
        picked.or(adapters.first()).cloned().ok_or_else(|| "no graphics adapter".to_string())
    }));
    WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}

#[cfg(all(test, windows))]
mod adapter_tests {
    use super::pick_adapter;
    use eframe::wgpu::{Backend::*, DeviceType::*};

    #[test]
    fn intels_vulkan_driver_is_passed_over_and_every_other_choice_is_wgpus() {
        let (intel, amd, nvidia, microsoft) = (0x8086, 0x1002, 0x10de, 0x1414);
        // the laptop that crashed: Intel graphics under Vulkan and Direct3D 12, and Windows' software renderer
        let laptop = [(intel, Vulkan, IntegratedGpu), (intel, Dx12, IntegratedGpu), (microsoft, Dx12, Cpu)];
        assert_eq!(pick_adapter(&laptop, false, |_| true), Some(1));
        // only its Vulkan adapter: the software renderer rather than the driver that crashes
        assert_eq!(pick_adapter(&[laptop[0], laptop[2]], false, |_| true), Some(1));
        // other makers keep the first adapter of the kind asked for, Vulkan included
        let desktop = [(nvidia, Vulkan, DiscreteGpu), (amd, Vulkan, IntegratedGpu), (nvidia, Dx12, DiscreteGpu), (amd, Dx12, IntegratedGpu)];
        assert_eq!((pick_adapter(&desktop, false, |_| true), pick_adapter(&desktop, true, |_| true)), (Some(1), Some(0)));
        // a laptop with Intel graphics and a second card: the power-saving one, by Direct3D 12
        let two = [(intel, Vulkan, IntegratedGpu), (nvidia, Vulkan, DiscreteGpu), (intel, Dx12, IntegratedGpu), (nvidia, Dx12, DiscreteGpu)];
        assert_eq!((pick_adapter(&two, false, |_| true), pick_adapter(&two, true, |_| true)), (Some(2), Some(1)));
        // one that can't draw to the window is left out, and Intel's Vulkan adapter isn't even asked
        assert_eq!(pick_adapter(&desktop, false, |i| i != 1), Some(3));
        assert_eq!(pick_adapter(&laptop, false, |i| { assert_ne!(i, 0); true }), Some(1));
        assert_eq!(pick_adapter(&[], false, |_| true), None);
    }
}
