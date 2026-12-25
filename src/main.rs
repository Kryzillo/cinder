//! Cinder: hardware monitor and tuner for Linux and Windows.
#![cfg_attr(windows, windows_subsystem = "windows")] // no console window; --self-test attaches to the caller's
// MangoHud's overlay files, the root helper and most of the tuning code are Linux-only but compiled everywhere (Windows tunes through sys/adlx.rs)
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

mod activity;
mod app;
mod bench;
mod chrome;
mod diag;
mod display;
mod drivekey;
mod edid;
mod format;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' frame counter; its counting is tested everywhere
mod fps;
mod games;
mod health;
mod history;
#[cfg_attr(not(windows), allow(dead_code))] // Windows' game overlay; its drawing is tested everywhere
mod hud;
#[cfg_attr(not(windows), allow(dead_code))] // Windows only; compiled and tested everywhere
mod igcl;
mod net;
mod nvml;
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
#[allow(dead_code)] // also compiled into the root helper, which uses the rest
mod tune;
mod update;
mod vrr;
mod widgets;

#[cfg(all(test, target_os = "linux"))]
mod live;
#[cfg(test)]
mod shots;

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
    // NVIDIA tuning's elevated setup and its scheduled task, and the updater: no window, nothing else of the app
    #[cfg(windows)]
    if let Some(code) = nvtask::run_mode(&args).or_else(|| fps::run_mode(&args)).or_else(|| update::run_mode(&args)) {
        std::process::exit(code);
    }
    // the uninstaller: the power plan's processor settings go back to what they were before Cinder changed them
    #[cfg(windows)]
    if has("--cpu-restore") {
        std::process::exit(powerplan::restore().is_err() as i32);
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
        out(if has("--version") { concat!("Cinder Beta ", env!("CARGO_PKG_VERSION")) } else { USAGE });
        return Ok(());
    }
    if has("--self-test") {
        sys::attach_console();
        let (ok, text) = diag::self_test(has("--safe-mode"));
        out(text.trim_end());
        std::process::exit(if ok { 0 } else { 1 });
    }
    if has("--install") || has("--uninstall") {
        sys::attach_console();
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
    diag::install_panic_hook();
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
    // a restart waits for the old window to close; any other launch hands over to a running one
    let tries = if has("--restart") { 50 } else { 1 };
    let running = (0..tries).all(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        sys::forward_to_running()
    });
    if running {
        return Ok(());
    }

    let safe = diag::safe_mode();
    diag::log(&format!("Cinder Beta {} starting{}", env!("CARGO_PKG_VERSION"), if safe.is_some() { " in safe mode" } else { "" }));
    let result = run(safe);
    if let Err(e) = &result {
        diag::log(&format!("couldn't open the window: {e}"));
        // no display server to talk to (a stale DISPLAY over SSH, or too early at login): not a graphics problem
        if matches!(e, eframe::Error::WinitEventLoop(_)) {
            diag::started_ok();
            eprintln!("Cinder couldn't reach the desktop session: {e}");
            std::process::exit(1);
        }
        if safe.is_none() {
            // the graphics driver refused: try once more drawing in software
            diag::set_safe(true);
            diag::started_ok();
            return app::restart();
        }
    }
    result
}

fn run(safe: Option<&'static str>) -> eframe::Result {
    #[cfg(target_os = "linux")]
    if safe.is_some() {
        // Mesa's software renderer, even where an NVIDIA driver would otherwise be picked
        // SAFETY: nothing else is running yet
        unsafe {
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
            std::env::set_var("__GLX_VENDOR_LIBRARY_NAME", "mesa");
            let mesa = ["/usr/share/glvnd/egl_vendor.d/50_mesa.json", "/usr/share/glvnd/egl_vendor.d/51_mesa.json"];
            if let Some(json) = mesa.iter().find(|p| std::path::Path::new(p).exists()) {
                std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", json);
            }
        }
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/cinder-256.png")).unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Cinder")
            .with_app_id(settings::APP_ID)
            .with_icon(icon)
            // Linux: Cinder draws its own title bar (src/chrome.rs), as KWin's can't match its colours or drop the icon
            .with_decorations(!chrome::OWN)
            .with_inner_size([1320.0, 860.0])
            .with_min_inner_size([760.0, 520.0]),
        persist_window: true,
        // window state next to the settings, so there's one folder to back up or remove
        persistence_path: Some(settings::config_dir().join("window.ron")), // a file, though eframe's doc says folder
        #[cfg(windows)]
        wgpu_options: wgpu_options(safe.is_some()),
        ..Default::default()
    };
    // a Cinder that was killed (or a sign-out) leaves the overlay's frame counter listening
    #[cfg(windows)]
    fps::stop();
    let run = eframe::run_native("Cinder", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, safe)))));
    // Windows keeps the overlay's frame counter listening after Cinder is gone unless it's told to stop
    #[cfg(windows)]
    if fps::STATE.load(std::sync::atomic::Ordering::Relaxed) == fps::RUNNING {
        fps::stop();
    }
    run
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
    if safe {
        setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters: &[wgpu::Adapter], _surface: Option<&wgpu::Surface<'_>>| {
            let soft = adapters.iter().find(|a| a.get_info().device_type == wgpu::DeviceType::Cpu);
            soft.or(adapters.first()).cloned().ok_or_else(|| "no graphics adapter".to_string())
        }));
    }
    WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() }
}
