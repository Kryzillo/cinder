//! Screenshot harness: every page rendered with this machine's real hardware info and a
//! synthetic gaming session for the charts. Needs a GPU, so it's ignored by default:
//! `SHOTS_DIR=/some/dir cargo test --release shots -- --ignored --nocapture`

use crate::app::{App, Page};
use crate::sampler::{Feeder, m};
use egui::vec2;
use serde_json::json;
use std::sync::atomic::Ordering::Relaxed;

/// Deterministic noise in [-1, 1].
fn noise(i: usize, salt: u32) -> f32 {
    let mut x = (i as u32).wrapping_mul(2_654_435_761) ^ salt.wrapping_mul(0x9E37_79B9);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x as f32 / u32::MAX as f32 * 2.0 - 1.0
}

/// Smooth wander in roughly [-amp, amp].
fn wave(i: usize, salt: u32, amp: f32) -> f32 {
    let (t, s) = (i as f32, salt as f32);
    amp * (0.5 * (t / 37.0 + s).sin() + 0.3 * (t / 11.0 + 2.0 * s).sin() + 0.2 * noise(i, salt))
}

/// Replace history with 15 minutes of desktop idle that turns into a game 150 s before "now".
fn seed_session(app: &mut App) {
    const N: usize = 900;
    const GAME_AT: usize = N - 150;
    let mut data = app.shared.lock().unwrap();
    let real = data.now.clone();
    let headers = data.info.fan_headers.clone();
    let drives = data.info.disks.len();
    data.hist.clear();
    data.reset_stats();
    let (mut edge, mut hot, mut memt, mut cpu_t) = (41.0f32, 47.0f32, 52.0f32, 38.0f32);
    for i in 0..N {
        let g = ((i as f32 - GAME_AT as f32) / 8.0).clamp(0.0, 1.0);
        let lerp = |a: f32, b: f32| a + (b - a) * g;
        let mut s = real.clone();
        s.t = real.t - (N - 1 - i) as f64;
        let v = &mut s.v;
        v[m::GPU_USE] = lerp(3.0 + 2.0 * noise(i, 1).abs(), 97.0 + 1.5 * noise(i, 2));
        v[m::GPU_W] = lerp(27.0 + wave(i, 3, 4.0), (347.0 + wave(i, 4, 12.0)).min(360.0));
        v[m::GPU_SCLK] = lerp(45.0 + 300.0 * noise(i, 5).max(0.0), 2650.0 + wave(i, 6, 70.0));
        v[m::GPU_MCLK] = lerp(96.0, 1262.0 + wave(i, 7, 8.0));
        v[m::GPU_MV] = lerp(690.0, 1075.0 + wave(i, 8, 15.0));
        v[m::VRAM] = lerp(1.7, 12.4 + wave(i, 9, 0.2));
        v[m::GPU_MEM_BUSY] = lerp(2.0, 71.0 + wave(i, 10, 8.0));
        // temperatures approach their targets with thermal lag
        edge += (lerp(41.0, 67.0) + wave(i, 11, 0.6) - edge) / 40.0;
        hot += (lerp(47.0, 87.0) + wave(i, 12, 1.5) - hot) / 14.0;
        memt += (lerp(52.0, 82.0) - memt) / 60.0;
        cpu_t += (lerp(38.0, 66.0) + wave(i, 13, 3.0) - cpu_t) / 6.0;
        v[m::GPU_EDGE] = edge;
        v[m::GPU_HOT] = hot;
        v[m::GPU_MEMT] = memt;
        // the saved fan curve: 40°C 20%, 60°C 35%, 75°C 55%, 85°C 100%
        let pct = if hot < 60.0 { 20.0 + (hot - 40.0).max(0.0) * 0.75 } else if hot < 75.0 { 35.0 + (hot - 60.0) * 1.33 } else { (55.0 + (hot - 75.0) * 4.5).min(100.0) };
        v[m::GPU_FAN_PCT] = pct;
        v[m::GPU_FAN] = pct * 46.0 + wave(i, 14, 20.0);
        v[m::CPU_USE] = lerp(4.0 + 2.0 * noise(i, 15).abs(), 38.0 + wave(i, 16, 7.0));
        v[m::CPU_W] = lerp(21.0 + wave(i, 17, 3.0), 86.0 + wave(i, 18, 9.0));
        v[m::CPU_TEMP] = cpu_t;
        v[m::CPU_HOT] = cpu_t + lerp(4.0, 8.0);
        v[m::CPU_MHZ] = lerp(1150.0 + wave(i, 19, 300.0), 4650.0 + wave(i, 20, 80.0));
        v[m::CPU_MHZ_MAX] = lerp(4700.0, 4900.0);
        v[m::RAM] = lerp(7.8, 15.2 + wave(i, 21, 0.1));
        let loading = (GAME_AT..GAME_AT + 7).contains(&i);
        v[m::DISK_R] = if loading { 1450.0 + wave(i, 22, 200.0) } else if noise(i, 23) > 0.93 { 60.0 + 140.0 * noise(i, 24).abs() } else { 0.2 * noise(i, 25).abs() };
        v[m::DISK_W] = if noise(i, 26) > 0.96 { 35.0 } else { 0.8 * noise(i, 27).abs() };
        // the first drive loads the game; any others sit idle
        s.disk_io = (0..drives).map(|k| if k == 0 { [v[m::DISK_R], v[m::DISK_W]] } else { [0.0, 0.1 * noise(i + k, 33).abs()] }).collect();
        v[m::NET_RX] = 0.05 + 0.25 * noise(i, 28).abs() + g * 0.4;
        v[m::NET_TX] = 0.02 + 0.06 * noise(i, 29).abs() + g * 0.1;
        for &h in &headers {
            let k = m::FAN1 + h as usize - 1;
            if h == 2 {
                // the AIO header: boosted to 100% while the GPU edge is at or above 60°C
                v[k] = if edge >= 60.0 { 2050.0 } else { 1150.0 } + wave(i, 30, 15.0);
            } else if real.v[k] > 0.0 {
                v[k] = real.v[k] + wave(i, 31 + h as u32, 12.0);
            }
        }
        let others: Vec<(String, f32)> = real.power_parts.iter().skip(2).cloned().collect();
        s.power_parts = vec![("CPU".into(), v[m::CPU_W]), ("GPU".into(), v[m::GPU_W])];
        s.power_parts.extend(others);
        v[m::TOTAL_W] = s.power_parts.iter().map(|p| p.1).sum();
        s.gpu_limit = (g > 0.5).then_some((crate::sampler::Level::Info, "Limited by power")); // holding at the 360 W limit
        for (c, core) in s.cores.iter_mut().enumerate() {
            let base = if core.kind == 2 { 28.0 } else if c % 2 == 0 { 78.0 - c as f32 * 3.0 } else { 22.0 };
            core.usage = lerp(3.0 * noise(i * 31 + c, 40).abs(), (base + 10.0 * noise(i * 31 + c, 41)).clamp(2.0, 100.0));
        }
        data.push(s);
    }
    data.helper = Some(json!({
        "version": 2, "applied_at": "13:02", "errors": [], "guard": true, "guard_paused": false,
        "restores": 1, "last_drift": "fan curve", "fans": {"2": 100}, "fan_panic": false
    }));
}

#[test]
#[ignore]
fn shots() {
    let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = egui_kittest::Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_pixels_per_point(1.5)
        .build_eframe(|cc| App::build(&cc.egui_ctx, false, None));

    // real hardware discovery and a few live samples (CPU and process usage need two readings)
    let (shared, ctl) = (h.state().shared.clone(), h.state().ctl.clone());
    ctl.want_procs.store(true, Relaxed);
    ctl.want_sensors.store(true, Relaxed);
    let mut feeder = Feeder::new(&shared, &ctl);
    for _ in 0..5 {
        feeder.tick(&shared, &ctl);
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    // made-up drives (before the session, which gives each its speeds), never this PC's own
    let target = crate::format::sample(&h.state().format, &mut shared.lock().unwrap());
    seed_session(h.state_mut());

    let shoot = |h: &mut egui_kittest::Harness<App>, name: &str| {
        h.run_steps(4);
        let img = h.render().expect("render");
        let path = dir.join(format!("{name}.png"));
        img.save(&path).unwrap();
        println!("wrote {}", path.display());
    };
    // a finished speed test and two adapters (the build container has no physical network adapter)
    let wired = crate::net::Adapter {
        name: "enp5s0".into(), up: true, link_mbps: Some(2500), model: "Realtek RTL8125 2.5GbE".into(), ipv4: vec!["192.168.1.20".into()],
        ipv6: vec!["fe80::1".into()], gateway: Some("192.168.1.1".into()), rx: 48_300_000_000, tx: 6_100_000_000, ..Default::default()
    };
    let wifi = crate::net::Adapter { name: "wlan0".into(), wifi: true, model: "Intel Wi-Fi 6E AX210".into(), signal_dbm: Some(-61), ..Default::default() };
    *h.state().net.adapters.lock().unwrap() = vec![wired, wifi];
    h.state_mut().net.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    *h.state().net.test.lock().unwrap() = crate::net::SpeedTest {
        ping_ms: Some(17.0), jitter_ms: Some(1.4), down_mbps: Some(941.3), up_mbps: Some(38.6), server: Some("BOS".into()),
        finished: Some(crate::tune::unix_now()), ..Default::default()
    };
    // two made-up monitors: a DisplayPort gaming screen and an HDMI 2.1 TV
    let edid = |name: &str, native, v_range, size_cm| crate::edid::Edid {
        maker: "XYZ".into(), name: Some(name.into()), year: Some(2023), size_cm: Some(size_cm), native: Some(native), v_range: Some(v_range), version: (1, 4),
        ..Default::default()
    };
    let screen = crate::edid::Edid {
        bpc: Some(10), interface: Some("DisplayPort"), freesync: Some((48, 165)), max_pclk_mhz: Some(690),
        hdr: Some(crate::edid::Hdr { pq: true, max_nits: Some(436.0), avg_nits: Some(270.0), ..Default::default() }),
        ..edid("Example 27Q", (2560, 1440, 165.0), (48, 165), (60, 34))
    };
    let tv = crate::edid::Edid {
        hdr: Some(crate::edid::Hdr { pq: true, hlg: true, max_nits: Some(993.0), avg_nits: Some(604.0), min_nits: Some(0.0005) }),
        bt2020: true, max_tmds_mhz: Some(600), frl: Some((4, 12)), hdmi_vrr: Some((40, 120)), allm: true, dsc: true, freesync: Some((48, 120)),
        ..edid("Example TV 55", (3840, 2160, 60.0), (24, 120), (121, 68))
    };
    *h.state().displays.list.lock().unwrap() = vec![
        crate::display::Monitor {
            connector: "DP-1".into(), port: Some("DisplayPort"), maker: Some("Example Displays".into()), edid: Some(screen),
            mode: Some((2560, 1440, 165.0)), scale: Some(1.0), hdr_on: Some(false), vrr_seen: crate::vrr::Seen { setting: Some(crate::vrr::Setting::Auto), ..Default::default() }, ..Default::default()
        },
        crate::display::Monitor {
            connector: "HDMI-A-1".into(), port: Some("HDMI"), maker: Some("Example Displays".into()), edid: Some(tv),
            mode: Some((3840, 2160, 119.88)), scale: Some(1.5), hdr_on: Some(true), vrr_seen: crate::vrr::Seen { setting: Some(crate::vrr::Setting::On), ..Default::default() }, ..Default::default()
        },
    ];
    h.state_mut().displays.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    let pages = [
        (Page::Overview, "overview"),
        (Page::Performance, "performance"),
        (Page::Processes, "processes"),
        (Page::Network, "network"),
        (Page::History, "history"),
        (Page::Games, "games"),
        (Page::Stress, "stress"),
        (Page::Tuning, "tuning"),
        (Page::Overlay, "overlay"),
        (Page::Sensors, "sensors"),
        (Page::System, "system"),
        (Page::Display, "display"),
        (Page::Drives, "drives"),
        (Page::Health, "health"),
        (Page::Settings, "settings"),
    ];
    h.state_mut().setup_needed = false;
    h.state_mut().settings.appearance = 2; // dark, whatever the desktop prefers
    for (page, name) in pages {
        h.state_mut().page = page;
        shoot(&mut h, name);
    }
    // light mode
    h.state_mut().settings.appearance = 1;
    for (page, name) in [(Page::Overview, "light-overview"), (Page::Performance, "light-performance"), (Page::Network, "light-network"), (Page::Tuning, "light-tuning"), (Page::Display, "light-display"), (Page::Drives, "light-drives"), (Page::System, "light-system"), (Page::Settings, "light-settings")] {
        h.state_mut().page = page;
        shoot(&mut h, name);
    }
    h.state_mut().bug = Some("After a restart the GPU fan stays at 1700 RPM until I open Cinder.".into());
    shoot(&mut h, "light-bug-dialog");
    h.state_mut().settings.appearance = 2;
    shoot(&mut h, "bug-dialog");
    // with nothing typed, Save is disabled: its label must stay readable in both modes
    h.state_mut().bug = Some(String::new());
    shoot(&mut h, "bug-dialog-empty");
    h.state_mut().settings.appearance = 1;
    shoot(&mut h, "light-bug-dialog-empty");
    h.state_mut().settings.appearance = 2;
    h.state_mut().bug = None;
    // formatting a drive: the red warning first, readable in both modes
    h.state_mut().confirm = Some(crate::app::Confirm::Format(target.clone()));
    shoot(&mut h, "format-dialog");
    h.state_mut().settings.appearance = 1;
    shoot(&mut h, "light-format-dialog");
    h.state_mut().settings.appearance = 2;
    h.state_mut().confirm = None;
    h.run_steps(1);
    // just opened, a confirm dialog's red button waits 0.6 s of egui's clock, so a double-click can't press it
    h.state_mut().confirm = Some(crate::app::Confirm::EndProcess(4242, "steam".into(), 0));
    h.run_steps(2);
    h.render().expect("render").save(dir.join("end-process-dialog-opening.png")).unwrap();
    shoot(&mut h, "end-process-dialog");
    h.state_mut().confirm = None;
    // thermal throttling: red readings with an (i), and its bubble
    let calm = {
        let d = shared.lock().unwrap();
        (d.now.gpu_limit, d.now.v[m::GPU_HOT], d.now.cpu_hot, d.now.v[m::CPU_TEMP], d.now.disk_temps.clone())
    };
    {
        let mut d = shared.lock().unwrap();
        d.now.gpu_limit = Some((crate::sampler::Level::Warn, "Limited by hotspot temp"));
        d.now.v[m::GPU_HOT] = 110.0;
        d.now.cpu_hot = true;
        d.now.v[m::CPU_TEMP] = 100.0;
        d.now.disk_temps[0] = 86.0; // past the Steam drive's 84 °C
    }
    h.state_mut().page = Page::Drives;
    shoot(&mut h, "drives-hot");
    h.state_mut().page = Page::Overview;
    shoot(&mut h, "overview-hot");
    h.ctx.all_styles_mut(|s| s.interaction.tooltip_delay = 0.0);
    h.hover_at(egui::pos2(873.0, 180.0));
    h.run_steps(3);
    shoot(&mut h, "overview-hot-hover");
    h.hover_at(egui::pos2(5.0, 840.0));
    {
        let mut d = shared.lock().unwrap();
        (d.now.gpu_limit, d.now.v[m::GPU_HOT], d.now.cpu_hot, d.now.v[m::CPU_TEMP], d.now.disk_temps) = calm;
    }
    seed_session(h.state_mut());
    // whole pages, below the fold
    h.set_size(vec2(1320.0, 1900.0));
    for (page, name) in [(Page::Performance, "performance-full"), (Page::Tuning, "tuning-full"), (Page::Settings, "settings-full"), (Page::Sensors, "sensors-full"), (Page::Network, "network-full"), (Page::Drives, "drives-full")] {
        h.state_mut().page = page;
        shoot(&mut h, name);
    }
    // interaction states: a chart tooltip, and the footer for unsaved tuning changes
    h.set_size(vec2(1320.0, 860.0));
    h.state_mut().page = Page::Performance;
    h.run_steps(2);
    h.hover_at(egui::pos2(560.0, 290.0));
    shoot(&mut h, "performance-hover");
    h.hover_at(egui::pos2(5.0, 840.0));
    h.state_mut().page = Page::Tuning;
    h.run_steps(2);
    if let Some(d) = h.state_mut().tuning.draft.as_mut() {
        d.power_w = Some(380);
    }
    shoot(&mut h, "tuning-dirty");
    h.state_mut().tuning.draft = h.state().tuning.base.clone();
    for (tab, name) in [(1, "tuning-cpu"), (2, "tuning-fans")] {
        h.state_mut().tuning.tab = tab;
        shoot(&mut h, name);
    }
    // a CPU limit and a fixed fan, unsaved
    if let Some(d) = h.state_mut().tuning.draft.as_mut() {
        (d.cpu_pl1_w, d.cpu_pl2_w, d.cpu_turbo) = (Some(125), Some(190), Some(false));
        d.fans.insert(1, crate::tune::FanRule::Fixed(40));
    }
    shoot(&mut h, "tuning-fans-dirty");
    h.state_mut().tuning.tab = 1;
    shoot(&mut h, "tuning-cpu-dirty");
    h.set_size(vec2(1320.0, 1900.0));
    h.state_mut().tuning.tab = 2;
    shoot(&mut h, "tuning-fans-full");
    h.set_size(vec2(1320.0, 860.0));
    h.state_mut().tuning.draft = h.state().tuning.base.clone();
    h.state_mut().tuning.tab = 0;

    h.state_mut().page = Page::Overlay;
    h.set_size(vec2(1320.0, 2900.0));
    shoot(&mut h, "overlay-full");
    h.set_size(vec2(1320.0, 860.0));
    // an edited overlay: horizontal along the bottom, a picked sensor, unsaved
    h.run_steps(2);
    let fan = shared.lock().unwrap().sensors.iter().find(|s| s.unit == "RPM" && s.value > 0.0).cloned();
    if let Some(d) = h.state_mut().overlay.draft.as_mut() {
        (d.horizontal, d.position, d.background, d.font_size) = (true, "bottom-center".into(), 80, 28);
        d.colors.gpu = [0xFF, 0x8A, 0x3D];
        d.parts.insert("gpu_core_clock".into());
        if let Some(s) = fan {
            let sensor = crate::overlay::SensorRef { label: "AIO".into(), chip: s.chip.clone(), name: s.label.clone(), path: s.stable_path().unwrap_or_default(), unit: s.unit.into(), div: s.div };
            d.rows.insert(3, crate::overlay::Row { id: "sensor".into(), on: true, sensor: Some(sensor) });
        }
    }
    let overlay = h.state().overlay.draft.clone().unwrap_or_default();
    h.state_mut().settings.overlay_profiles = vec![crate::settings::OverlayProfile { name: "Racing".into(), overlay }, crate::settings::OverlayProfile { name: "Minimal".into(), overlay: Default::default() }];
    shoot(&mut h, "overlay-custom");
    h.set_size(vec2(760.0, 520.0)); // the minimum window
    shoot(&mut h, "overlay-small");
    h.state_mut().overlay.draft = None;

    // first run, and the smallest window
    h.set_size(vec2(1320.0, 860.0));
    h.state_mut().setup_needed = true;
    h.state_mut().page = Page::Overview;
    let shared = h.state().shared.clone();
    let running = shared.lock().unwrap().helper.take();
    shoot(&mut h, "overview-setup");
    h.state_mut().setup_needed = false;
    // after an unclean shutdown the helper holds back the saved tune's clocks and voltage
    {
        let mut d = shared.lock().unwrap();
        d.helper = running;
        d.helper.as_mut().unwrap()["safe_start"] = json!(true);
        d.tune_saved = Ok([("power_w".to_string(), json!(330))].into_iter().collect());
    }
    shoot(&mut h, "overview-safe-start");
    {
        let mut d = shared.lock().unwrap();
        d.helper.as_mut().unwrap()["safe_start"] = json!(false);
        d.tune_saved = Ok(crate::tune::Cfg::new());
    }
    h.set_size(vec2(1180.0, 681.0)); // Windows' first-run size on a 1080p screen
    h.state_mut().page = Page::Network;
    shoot(&mut h, "network-1180");
    h.state_mut().page = Page::Overview;
    shoot(&mut h, "overview-1180");
    h.set_size(vec2(760.0, 520.0)); // the minimum window
    for (page, name) in [(Page::Overview, "overview-small"), (Page::Tuning, "tuning-small"), (Page::Performance, "performance-small"), (Page::Network, "network-small"), (Page::Display, "display-small"), (Page::Drives, "drives-small"), (Page::System, "system-small")] {
        h.state_mut().page = page;
        shoot(&mut h, name);
    }
    h.state_mut().confirm = Some(crate::app::Confirm::Format(target));
    shoot(&mut h, "format-dialog-small");
    h.state_mut().confirm = None;
    // the whole narrow Overview, down to the memory strip's two-line values
    h.set_size(vec2(760.0, 2400.0));
    h.state_mut().page = Page::Overview;
    shoot(&mut h, "overview-small-full");
}

/// CPU cost of one UI frame per page (layout + tessellation, no GPU), with a full hour of history.
#[test]
#[ignore]
fn frame_cost() {
    let mut h = egui_kittest::Harness::builder()
        .with_size(vec2(1320.0, 860.0))
        .with_pixels_per_point(1.75)
        .build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    let (shared, ctl) = (h.state().shared.clone(), h.state().ctl.clone());
    ctl.want_procs.store(true, Relaxed);
    let mut feeder = Feeder::new(&shared, &ctl);
    for _ in 0..3 {
        feeder.tick(&shared, &ctl);
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    seed_session(h.state_mut());
    h.state_mut().setup_needed = false;
    h.state_mut().settings.chart_range_s = 3600;
    for page in [Page::Overview, Page::Performance, Page::Processes, Page::Network, Page::History, Page::Games, Page::Stress, Page::Tuning, Page::Overlay, Page::Sensors, Page::System, Page::Display, Page::Drives, Page::Health, Page::Settings] {
        h.state_mut().page = page;
        h.run_steps(3);
        let t = std::time::Instant::now();
        let n = 60;
        h.run_steps(n);
        println!("{page:?}: {:.2} ms/frame", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
    }
    // and real sampling passes, which run on their own thread every second. Each waits out the drivers' caches
    // (the Super I/O chip keeps readings 1.5 s), as ticks a second apart mostly do, so this is the honest cost.
    // A hidden window has drawn nothing for 3 s; ticks 3-5 miss the case fans (one pass in 5 with the window on screen,
    // in 60 without) and the sweep of every sensor (one in 30, or in 60), so no figure here has the chip's wait in it.
    let cold_tick = |feeder: &mut Feeder, visible: bool, label: &str| {
        std::thread::sleep(std::time::Duration::from_millis(if visible { 1600 } else { 3100 }));
        if visible {
            ctl.seen();
        }
        let t = std::time::Instant::now();
        feeder.tick(&shared, &ctl);
        println!("{label}: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    };
    cold_tick(&mut feeder, true, "sampler tick, window visible, with processes");
    ctl.want_procs.store(false, Relaxed);
    cold_tick(&mut feeder, true, "sampler tick, window visible");
    cold_tick(&mut feeder, false, "sampler tick, window hidden");
}

/// Settings → Updates in each of its states, and the notice above other pages.
fn update_shots(h: &mut egui_kittest::Harness<App>, shoot: impl Fn(&mut egui_kittest::Harness<App>, &str)) {
    use crate::{pages::update::demo, update::Stage};
    h.state_mut().settings.appearance = 2;
    h.set_size(vec2(1000.0, 760.0));
    let failed = Stage::Failed("The download didn't finish. The connection to GitHub dropped.".into());
    for (stage, file, name) in [(Stage::UpToDate, true, "none"), (Stage::Checking, true, "checking"), (Stage::Available, true, "available"), (Stage::Available, false, "nofile"), (Stage::Downloading(3_100_000), true, "downloading"), (Stage::Ready, true, "ready"), (Stage::Installing, true, "installing"), (failed, true, "failed")] {
        demo(h.state_mut(), stage, file);
        h.state_mut().show_update = 4;
        shoot(h, &format!("update-{name}"));
    }
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 760.0));
    demo(h.state_mut(), Stage::Available, true);
    h.state_mut().show_update = 4;
    shoot(h, "update-available-light-narrow");
    h.state_mut().page = Page::Overview;
    shoot(h, "update-notice-light-narrow");
    h.state_mut().settings.appearance = 2;
    h.set_size(vec2(1320.0, 860.0));
    shoot(h, "update-notice");
}

#[test]
#[ignore]
fn update_pictures() {
    let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1000.0, 760.0)).with_pixels_per_point(1.5).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    h.state_mut().setup_needed = false;
    update_shots(&mut h, |h, name| {
        h.run_steps(6);
        h.render().expect("render").save(dir.join(format!("{name}.png"))).unwrap();
    });
}

/// The Beta 0.20 pages drawn from their made-up fixtures (no hardware is read): the Stress test page in each state,
/// its warning, the Processor tab, the variable refresh rate cards, then Health, the Drives page's Benchmark and
/// Activity tabs, the Games page's library and sessions, and Settings. Thermal history has its own
/// `history_shots`. `SHOTS_DIR=/some/dir cargo test --release feature_shots -- --ignored`
#[test]
#[ignore]
fn feature_shots() {
    use crate::stress::Demo;
    let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1500.0)).with_pixels_per_point(1.5).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    let shared = h.state().shared.clone();
    (h.state_mut().setup_needed, h.state_mut().settings.appearance) = (false, 2);
    let shoot = |h: &mut egui_kittest::Harness<App>, name: &str| {
        h.run_steps(4);
        h.render().expect("render").save(dir.join(format!("{name}.png"))).unwrap();
    };
    for (phase, tab, name) in [(Demo::Idle, 0, "stress-idle"), (Demo::Idle, 1, "stress-gpu-idle"), (Demo::Running, 0, "stress-running"), (Demo::Finished, 0, "stress-finished")] {
        crate::pages::stress::demo(h.state_mut(), &mut shared.lock().unwrap(), phase);
        h.state_mut().stress_ui.tab = tab;
        shoot(&mut h, name);
    }
    h.set_size(vec2(760.0, 1700.0));
    shoot(&mut h, "stress-finished-narrow");
    h.set_size(vec2(1320.0, 860.0));
    let plan = h.state().stress_ui.cpu.clone();
    h.state_mut().confirm = Some(crate::app::Confirm::Stress(plan));
    shoot(&mut h, "stress-confirm");
    h.state_mut().confirm = None;

    crate::pages::cputune::demo(h.state_mut(), &mut shared.lock().unwrap());
    h.state_mut().page = Page::Tuning;
    h.set_size(vec2(1320.0, 2400.0));
    shoot(&mut h, "cputune");
    h.set_size(vec2(1920.0, 1080.0)); // 4K at 200%
    shoot(&mut h, "cputune-wide");
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 3200.0));
    shoot(&mut h, "cputune-light-narrow");
    h.state_mut().settings.appearance = 2;

    *h.state().displays.list.lock().unwrap() = crate::vrr::demo();
    h.state_mut().displays.asked = Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
    h.state_mut().page = Page::Display;
    h.set_size(vec2(1320.0, 3600.0));
    shoot(&mut h, "display-vrr");
    h.set_size(vec2(760.0, 4600.0));
    shoot(&mut h, "display-vrr-narrow");

    *h.state().displays.list.lock().unwrap() = Vec::new();

    // Health: every drive and the memory, then the worn drive's details with each kind of temperature graph. From
    // here on the sidebar's Health entry carries its mark: the demo has a failing drive
    h.state_mut().page = Page::Health;
    crate::pages::health::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(1320.0, 1000.0));
    shoot(&mut h, "health");
    crate::pages::health::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.set_size(vec2(1320.0, 1500.0));
    shoot(&mut h, "health-details");
    crate::pages::health::demo_saved(h.state_mut(), 2, true);
    shoot(&mut h, "health-details-7-days");
    crate::pages::health::demo_saved(h.state_mut(), 3, false);
    shoot(&mut h, "health-details-nothing-saved");
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 2600.0));
    crate::pages::health::demo_saved(h.state_mut(), 1, true);
    shoot(&mut h, "health-details-light-narrow");
    crate::pages::health::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(760.0, 1300.0));
    shoot(&mut h, "health-light-narrow");
    h.state_mut().settings.appearance = 2;

    // Health, Battery: a worn battery in use, then with one that says little and one that couldn't be read
    crate::pages::battery::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(1320.0, 1500.0));
    shoot(&mut h, "health-battery");
    h.state_mut().settings.appearance = 1;
    crate::pages::battery::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.set_size(vec2(760.0, 3600.0));
    shoot(&mut h, "health-battery-two-light-narrow");
    h.state_mut().settings.appearance = 2;

    // Health, Crashes and errors: made-up events, then the blue screen's details with the minutes before it
    crate::pages::crashes::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(1320.0, 1000.0));
    shoot(&mut h, "crashes");
    crate::pages::crashes::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.set_size(vec2(1320.0, 1700.0));
    shoot(&mut h, "crashes-details");
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 1800.0));
    shoot(&mut h, "crashes-details-light-narrow");
    h.state_mut().settings.appearance = 2;
    shared.lock().unwrap().crashes = Default::default();
    h.state_mut().health_ui.section = Default::default();

    // Health, Performance: two games with a finding, a steady one and one that is too new; as Windows and as Linux records them
    crate::pages::perfhealth::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.set_size(vec2(1320.0, 3400.0));
    shoot(&mut h, "health-performance");
    h.state_mut().settings.appearance = 1;
    crate::pages::perfhealth::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(760.0, 4000.0));
    shoot(&mut h, "health-performance-light-narrow");
    h.state_mut().settings.appearance = 2;
    h.state_mut().health_ui.section = Default::default();

    // Drives, Benchmark: each state of the tab
    use crate::bench::Demo as Bench;
    for (phase, name, height) in [(Bench::Idle, "bench-idle", 1300.0), (Bench::Confirm, "bench-confirm", 1300.0), (Bench::Running, "bench-running", 1300.0), (Bench::Finished, "bench-finished", 2400.0), (Bench::Compare, "bench-compare", 2100.0)] {
        crate::pages::bench::demo(h.state_mut(), &mut shared.lock().unwrap(), phase);
        h.set_size(vec2(1320.0, height));
        shoot(&mut h, name);
    }
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 3200.0));
    for (phase, name) in [(Bench::Idle, "bench-idle-light-narrow"), (Bench::Finished, "bench-finished-light-narrow")] {
        crate::pages::bench::demo(h.state_mut(), &mut shared.lock().unwrap(), phase);
        shoot(&mut h, name);
    }
    h.state_mut().settings.appearance = 2;
    // the drives' own tab while a benchmark runs: a drive that could be formatted says why it can't be now
    crate::format::sample(&h.state().format, &mut shared.lock().unwrap());
    crate::pages::bench::demo(h.state_mut(), &mut shared.lock().unwrap(), Bench::Running);
    h.state_mut().drives_tab = 0;
    h.set_size(vec2(1320.0, 1500.0));
    shoot(&mut h, "drives-while-benchmarking");
    crate::pages::bench::demo(h.state_mut(), &mut shared.lock().unwrap(), Bench::Idle);

    // Drives, Activity: the live hour, a saved week, and recording switched off with nothing sampled
    h.state_mut().drives_tab = 1;
    h.set_size(vec2(1320.0, 1750.0));
    crate::pages::storage::demo(&mut h.state_mut().storage_ui, &mut shared.lock().unwrap(), 0);
    shoot(&mut h, "storage-live");
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 3000.0));
    shoot(&mut h, "storage-live-light-narrow");
    crate::pages::storage::demo(&mut h.state_mut().storage_ui, &mut shared.lock().unwrap(), 7);
    shoot(&mut h, "storage-7-days-light-narrow");
    h.state_mut().settings.appearance = 2;
    h.set_size(vec2(1320.0, 2300.0));
    shoot(&mut h, "storage-7-days");
    crate::pages::storage::demo(&mut h.state_mut().storage_ui, &mut shared.lock().unwrap(), 0);
    shared.lock().unwrap().storage = Default::default();
    h.set_size(vec2(1320.0, 1700.0));
    shoot(&mut h, "storage-off");

    // Games, Library: the sessions' play time on the tiles, then each state of the tab
    h.state_mut().page = Page::Games;
    let ctx = h.ctx.clone();
    crate::pages::sessions::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    for (phase, name, size, appearance) in [(0, "library", vec2(1320.0, 1200.0), 2), (0, "library-light-narrow", vec2(760.0, 1500.0), 1), (1, "library-empty", vec2(1320.0, 700.0), 2), (2, "library-loading", vec2(1320.0, 700.0), 2), (3, "library-problems", vec2(1320.0, 1100.0), 2), (4, "library-add", vec2(1320.0, 1000.0), 2), (5, "library-hidden", vec2(1320.0, 800.0), 2), (6, "library-game", vec2(760.0, 1000.0), 1)] {
        crate::pages::games::demo(h.state_mut(), &ctx, phase);
        (h.state_mut().games.open, h.state_mut().games.tab, h.state_mut().settings.appearance) = (None, 0, appearance);
        h.set_size(size);
        shoot(&mut h, name);
    }
    // a game under the pointer
    for (name, game, appearance) in [("library-hover", "Example Quest II", 2), ("library-hover-light", "Example Quest II", 1), ("library-hover-playing", "Example Racing 4", 2), ("library-hover-never", "Example Rogue", 2)] {
        crate::pages::games::demo(h.state_mut(), &ctx, 0);
        crate::pages::sessions::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
        (h.state_mut().games.open, h.state_mut().games.tab, h.state_mut().settings.appearance) = (None, 0, appearance);
        h.set_size(vec2(1320.0, 900.0));
        h.run_steps(3);
        let at = egui_kittest::kittest::Queryable::get_all_by_label(&h, game).next().unwrap().rect().center();
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(30); // (the panel has come in)
        shoot(&mut h, name);
        h.event(egui::Event::PointerGone);
    }
    // one game's history, two of its sessions side by side, and the Sessions tab
    crate::pages::games::demo(h.state_mut(), &ctx, 0);
    h.state_mut().settings.appearance = 2;
    crate::pages::sessions::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    h.set_size(vec2(1320.0, 3900.0));
    shoot(&mut h, "sessions-game");
    crate::pages::sessions::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.set_size(vec2(1320.0, 3600.0));
    shoot(&mut h, "sessions-compare");
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 4200.0));
    shoot(&mut h, "sessions-compare-light-narrow");
    (h.state_mut().games.open, h.state_mut().games.tab) = (None, 1);
    h.state_mut().sessions_ui.close();
    h.set_size(vec2(760.0, 1500.0));
    shoot(&mut h, "sessions-tab-light-narrow");
    h.state_mut().settings.appearance = 2;
    h.set_size(vec2(1320.0, 1300.0));
    shoot(&mut h, "sessions-tab");
    crate::pages::sessions::demo_clear(h.state_mut());
    shoot(&mut h, "sessions-clear");

    // Sensors: a made-up board with a fan named by the user, its unidentified inputs open in the narrow one, and the
    // System page's motherboard card
    h.state_mut().page = Page::Sensors;
    crate::pages::sensors::demo(h.state_mut(), &mut shared.lock().unwrap());
    h.set_size(vec2(1320.0, 1250.0));
    shoot(&mut h, "sensors-board");
    h.state_mut().tuning.renaming = Some(("2".into(), "Example pump".into()));
    shoot(&mut h, "sensors-board-rename");
    h.state_mut().tuning.renaming = None;
    h.state_mut().settings.appearance = 1;
    h.state_mut().query = "motherboard".into();
    h.set_size(vec2(760.0, 1700.0));
    shoot(&mut h, "sensors-board-light-narrow");
    h.state_mut().query.clear();
    h.state_mut().page = Page::System;
    h.set_size(vec2(760.0, 2000.0));
    shoot(&mut h, "system-board-light-narrow");
    h.state_mut().settings.appearance = 2;
    h.state_mut().settings.fan_names.clear();

    // Network: monitored live with the notifications open, the saved week, and as it is before it's switched on
    h.state_mut().page = Page::Network;
    let range = h.state().settings.chart_range_s;
    for (name, on, back, wifi, size, appearance) in [("network-live", true, 0, false, vec2(1320.0, 3000.0), 2), ("network-7-days", true, 2, false, vec2(1920.0, 2700.0), 2), ("network-wifi-light-narrow", true, 0, true, vec2(760.0, 4600.0), 1), ("network-off", false, 0, false, vec2(1320.0, 2500.0), 2)] {
        crate::pages::network::demo(h.state_mut(), on, back);
        if wifi {
            crate::pages::network::demo_wifi(h.state_mut());
        }
        h.state_mut().settings.appearance = appearance;
        h.set_size(size);
        shoot(&mut h, name);
    }
    // (the tests' home is shared: nothing of this is left in its settings)
    let d = crate::settings::Settings::default();
    let s = &mut h.state_mut().settings;
    (s.net_monitor, s.net_alerts, s.net_targets, s.chart_range_s) = (d.net_monitor, d.net_alerts, d.net_targets, range);

    // Settings, down to "History and recording"
    h.state_mut().page = Page::Settings;
    h.set_size(vec2(1320.0, 2400.0));
    shoot(&mut h, "settings-recording");
    // Keybinds: one changed, one taken from another, one waiting for its keys
    let keys = |s: &str| crate::keybinds::Chord::parse(s);
    h.state_mut().set_key(crate::keybinds::Action::Open(Page::Games), keys("Ctrl+Shift+G"));
    h.state_mut().set_key(crate::keybinds::Action::Open(Page::Health), keys("Ctrl+R"));
    shoot(&mut h, "settings-keybinds");
    h.state_mut().edit_key(Some(crate::keybinds::Action::Quit));
    shoot(&mut h, "settings-keybinds-waiting");
    h.state_mut().edit_key(None);
    h.state_mut().settings.appearance = 1;
    h.set_size(vec2(760.0, 3000.0));
    shoot(&mut h, "settings-recording-light-narrow");
    // the pictures share the tests' home: leave no keybinds behind in it
    h.state_mut().settings.keybinds.clear();
    h.state_mut().sync_settings();

    // Windows' hardware sensors, for each state of the service (no PawnIO, not set up, reading): the card in Settings,
    // and the Processor tab of a PC where the power plan is all Cinder sets
    h.state_mut().settings.appearance = 2;
    for (state, name) in [(0, "no-pawnio"), (1, "not-set-up"), (2, "reading")] {
        {
            let mut data = shared.lock().unwrap();
            crate::pages::cputune::demo_data(&mut data);
            (data.cpu, data.helper, data.tune_saved) = (Some(crate::powerplan::state_from([Some([2, 2]), Some([0, 0]), Some([4700, 3900])], &[1; 20])), None, Ok(crate::tune::Cfg::new()));
            crate::pages::prefs::hw_demo(h.state_mut(), &mut data, state);
        }
        h.state_mut().page = Page::Settings;
        h.set_size(vec2(1320.0, 1500.0));
        shoot(&mut h, &format!("settings-hardware-{name}"));
        (h.state_mut().page, h.state_mut().tuning.tab, h.state_mut().tuning.draft) = (Page::Tuning, 1, None);
        h.set_size(vec2(1320.0, 2400.0));
        shoot(&mut h, &format!("cputune-hardware-{name}"));
    }
    *h.state().hw.lock().unwrap() = Default::default();

    // the graphics test's own window
    let mut w = egui_kittest::Harness::builder().with_size(vec2(480.0, 330.0)).with_pixels_per_point(1.5).build_ui(|ui| {
        crate::theme::install(ui.ctx());
        crate::stress::gpu::demo(ui);
    });
    w.run_steps(3);
    w.render().expect("render").save(dir.join("stress-gpu-window.png")).unwrap();
}

/// The Tuning page's three parts at every width where its columns change, and the Stress test page idle, running and
/// with its explanation open: all from made-up fixtures. One dot per point, so a whole wide page stays readable.
/// `SHOTS_DIR=/some/dir cargo test --release feature_shots_of_layouts -- --ignored`
#[test]
#[ignore]
fn feature_shots_of_layouts() {
    use crate::stress::Demo;
    let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1500.0)).with_pixels_per_point(1.0).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    let shared = h.state().shared.clone();
    h.state_mut().setup_needed = false;
    // (on Windows the graphics part shows only with its experimental switches on)
    crate::app::WIN_NVIDIA.store(true, std::sync::atomic::Ordering::Relaxed);
    h.state_mut().settings.amd_tuning = true;
    let shoot = |h: &mut egui_kittest::Harness<App>, name: &str, w: f32, tall: f32| {
        for (appearance, mode) in [(2, "dark"), (1, "light")] {
            h.state_mut().settings.appearance = appearance;
            h.set_size(vec2(w, tall));
            h.run_steps(4);
            h.render().expect("render").save(dir.join(format!("{name}-{w}-{mode}.png"))).unwrap();
        }
    };
    let wide = [760.0, 1100.0, 1130.0, 1320.0, 1500.0, 1920.0, 2560.0];
    for w in wide {
        for (nvidia, tab, name) in [(false, 0, "tuning-graphics"), (true, 0, "tuning-nvidia"), (false, 1, "tuning-processor"), (false, 2, "tuning-fans")] {
            crate::pages::tuning::demo(h.state_mut(), &mut shared.lock().unwrap(), nvidia);
            (h.state_mut().page, h.state_mut().tuning.tab) = (Page::Tuning, tab);
            shoot(&mut h, name, w, if w < 900.0 { 3000.0 } else if tab == 1 { 2200.0 } else { 1500.0 });
        }
    }
    // a PC where nothing has been changed yet, and an NVIDIA card's own curve
    for w in [1100.0, 1320.0, 1920.0, 2560.0] {
        for (nvidia, tab, name) in [(false, 1, "tuning-processor-stock"), (false, 2, "tuning-fans-stock"), (true, 0, "tuning-nvidia-curve")] {
            crate::pages::tuning::demo(h.state_mut(), &mut shared.lock().unwrap(), nvidia);
            let saved = if nvidia { serde_json::json!({"nv_fan_curve": [[30, 30], [45, 40], [60, 60], [70, 85], [80, 100]]}) } else { serde_json::json!({}) };
            shared.lock().unwrap().tune_saved = Ok(serde_json::from_value(saved).unwrap());
            h.state_mut().tuning.cpu = Default::default();
            (h.state_mut().page, h.state_mut().tuning.tab) = (Page::Tuning, tab);
            shoot(&mut h, name, w, if tab == 1 { 2000.0 } else { 1100.0 });
        }
    }
    *shared.lock().unwrap() = Default::default();
    for w in wide {
        for (phase, tab, open, name) in [(Demo::Idle, 0, false, "stress-idle"), (Demo::Idle, 0, true, "stress-open"), (Demo::Idle, 1, false, "stress-graphics"), (Demo::Running, 0, false, "stress-running")] {
            crate::pages::stress::demo(h.state_mut(), &mut shared.lock().unwrap(), phase);
            h.state_mut().stress_ui.tab = tab;
            h.state_mut().stress_ui.about = open;
            shoot(&mut h, name, w, if w < 900.0 { 1900.0 } else { 1300.0 });
        }
    }
    // no processor temperature at all, and a stop limit above the processor's own
    for (blind, name) in [(false, "stress-over-limit"), (true, "stress-blind")] {
        crate::pages::stress::demo(h.state_mut(), &mut shared.lock().unwrap(), Demo::Idle);
        h.run_steps(2); // (the limits are fitted to the PC on the first pass)
        h.state_mut().stress_ui.cpu.stop.cpu_c = 104.0;
        if blind {
            let mut data = shared.lock().unwrap();
            (data.now.v[crate::sampler::m::CPU_TEMP], data.now.v[crate::sampler::m::CPU_HOT]) = (f32::NAN, f32::NAN);
        }
        shoot(&mut h, name, 1320.0, 1000.0);
    }
    // the part buttons of the other pages, with the most a page can have
    *shared.lock().unwrap() = Default::default();
    crate::pages::health::demo(h.state_mut(), &mut shared.lock().unwrap(), false);
    shared.lock().unwrap().batteries.push(Default::default());
    for w in [760.0, 1320.0] {
        for (page, name) in [(Page::Games, "parts-games"), (Page::Drives, "parts-drives"), (Page::Health, "parts-health"), (Page::History, "parts-history")] {
            h.state_mut().page = page;
            shoot(&mut h, name, w, 520.0);
        }
    }
}

/// Settings' experimental box, the way there from Tuning, and the overlay page after a game in exclusive fullscreen.
/// `SHOTS_DIR=/some/dir cargo test experimental_pictures -- --ignored`
#[test]
#[ignore]
fn experimental_pictures() {
    let dir = std::path::PathBuf::from(std::env::var("SHOTS_DIR").unwrap_or_else(|_| "shots".into()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = egui_kittest::Harness::builder().with_size(vec2(1100.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
    let shared = h.state().shared.clone();
    h.state_mut().setup_needed = false;
    h.state_mut().settings = crate::settings::Settings::default();
    crate::pages::tuning::demo(h.state_mut(), &mut shared.lock().unwrap(), true);
    h.state_mut().settings.nvidia_tuning = false;
    {
        let mut data = shared.lock().unwrap();
        crate::pages::prefs::hw_demo(h.state_mut(), &mut data, 2);
        data.info.gpu_makers = [true, true];
    }
    *crate::hud::COVERED.lock().unwrap() = Some("game.exe".into());
    for (page, name) in [(Page::Settings, "experimental"), (Page::Tuning, "tuning-gpu-off"), (Page::Overlay, "overlay-hidden")] {
        (h.state_mut().page, h.state_mut().tuning.tab, h.state_mut().show_experimental) = (page, 0, if name == "experimental" { 4 } else { 0 });
        h.run_steps(8);
        h.render().expect("render").save(dir.join(format!("{name}.png"))).unwrap();
    }
    *crate::hud::COVERED.lock().unwrap() = None;
    // Windows' Case fans tab, on
    let tune = crate::settings::tune_path().to_string_lossy().into_owned();
    h.state_mut().hw.lock().unwrap().0.fans = Some(tune);
    (h.state_mut().page, h.state_mut().tuning.tab) = (Page::Tuning, 2);
    h.run_steps(8);
    h.render().expect("render").save(dir.join("tuning-fans.png")).unwrap();
}
