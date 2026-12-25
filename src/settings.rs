//! App preferences and the folders Cinder keeps its files in.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// Reverse-DNS id: the app menu entry, icon, Wayland app id and Windows notification sender.
pub const APP_ID: &str = "io.github.cinder_app.Cinder";

/// Cinder's own tests (the screenshots too) read and write a home in the temp folder, never the real one's settings,
/// log or recordings: test reports include the log.
const TEST_HOME: Option<&str> = if cfg!(test) { Some("cinder-test-home") } else { None };

pub fn home() -> PathBuf {
    match TEST_HOME {
        Some(t) => std::env::temp_dir().join(t),
        None => dirs::home_dir().unwrap_or_else(std::env::temp_dir),
    }
}

/// Settings: ~/.config/cinder on Linux, %APPDATA%\Cinder on Windows.
pub fn config_dir() -> PathBuf {
    let base = dirs::config_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(|| home().join(".config"));
    base.join(if cfg!(windows) { "Cinder" } else { "cinder" })
}

/// Logs and crash reports: ~/.local/state/cinder on Linux, %LOCALAPPDATA%\Cinder\logs on Windows.
pub fn log_dir() -> PathBuf {
    if cfg!(windows) {
        dirs::data_local_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(home).join("Cinder").join("logs")
    } else {
        dirs::state_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(|| home().join(".local/state")).join("cinder")
    }
}

/// What can be made again: ~/.cache/cinder on Linux, %LOCALAPPDATA%\Cinder on Windows.
pub fn cache_dir() -> PathBuf {
    let base = dirs::cache_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(|| home().join(".cache"));
    base.join(if cfg!(windows) { "Cinder" } else { "cinder" })
}

/// The saved tune: the root helper applies it on Linux, sys/adlx.rs on Windows, and both check its values.
pub fn tune_path() -> PathBuf {
    config_dir().join("tune.json")
}

/// Every throttling event Cinder has seen (the Thermal history page), kept across restarts.
pub fn history_path() -> PathBuf {
    config_dir().join("thermal-history.json")
}

/// Past stress test results (the Stress test page, and the Processor tab's comparison).
pub fn stress_path() -> PathBuf {
    config_dir().join("stress-results.json")
}

/// The salt of the drive keys (drivekey.rs): random, made once. Never in a report.
pub fn drive_salt_path() -> PathBuf {
    config_dir().join("drive-salt")
}

/// Each drive's daily health snapshot and the memory's running error tally (health.rs).
pub fn health_path() -> PathBuf {
    config_dir().join("drive-health.json")
}

/// Past drive benchmark results (bench.rs).
pub fn bench_path() -> PathBuf {
    config_dir().join("benchmark-results.json")
}

/// Down while a benchmark's temporary file exists, naming it: a file a power cut left behind is removed at the next
/// start (bench.rs). Not written with `save_atomic` beside benchmark-results.json's: its stem is its own.
pub fn bench_marker_path() -> PathBuf {
    config_dir().join("benchmark-running")
}

/// The folder of the drive activity history's monthly files, storage-YYYY-MM.jsonl (storage.rs).
pub fn storage_dir() -> PathBuf {
    config_dir().join("storage")
}

/// What a rescan of the game library can't rebuild: added games, renames, hidden ones, merges (games.rs).
pub fn games_path() -> PathBuf {
    config_dir().join("games.json")
}

/// Finished game sessions' summaries (sessions.rs), rewritten when a session closes.
pub fn sessions_path() -> PathBuf {
    config_dir().join("game-sessions.json")
}

/// The session in progress, rewritten every minute while a game runs. (Its own stem: `save_atomic`'s temp file is
/// named after it.)
pub fn sessions_open_path() -> PathBuf {
    config_dir().join("game-sessions-open.json")
}

/// The folder of the sessions' trace files, one small file each.
pub fn sessions_dir() -> PathBuf {
    config_dir().join("sessions")
}

pub fn recordings_dir() -> PathBuf {
    dirs::document_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(home).join("Cinder")
}

/// Write via a temp file + rename so readers never see half a file.
pub fn save_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

/// Copies settings from before the rename (HW Stats kept them in ~/.config/hwstats). The old folder stays until
/// Setup has replaced the old service, which still reads its tune from there.
pub fn migrate() {
    let (old, new) = (home().join(".config/hwstats"), config_dir());
    // file by file, not by folder: a self-test or a start marker may already have made the folder
    if cfg!(target_os = "linux") && old.is_dir() && fs::create_dir_all(&new).is_ok() {
        for (from, to) in [("settings.json", "settings.json"), ("gpu-tune.json", "tune.json")] {
            if !new.join(to).exists() && fs::copy(old.join(from), new.join(to)).is_ok() {
                crate::diag::log(&format!("moved {from} over from HW Stats"));
            }
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub cfg: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub interval_ms: u64,
    pub fahrenheit: bool,
    pub alerts: bool,
    pub alert_gpu_c: f32,
    pub alert_cpu_c: f32,
    pub alert_tune: bool,
    pub chart_range_s: u32,
    pub presets: Vec<Preset>,
    /// Saved processor profiles: the CPU keys of a tune under a name the user chose.
    pub cpu_presets: Vec<Preset>,
    /// Case-fan header number -> the name the user gave it.
    pub fan_names: std::collections::BTreeMap<String, String>,
    /// The in-game overlay as last applied.
    pub overlay: crate::overlay::Overlay,
    /// Windows: the overlay is switched on (Cinder draws it there; on Linux, Steam and MangoHud decide).
    pub overlay_on: bool,
    /// The graphics card the app shows (its PCI address), when there's more than one. None = the fastest.
    pub gpu: Option<String>,
    /// Windows: the experimental AMD graphics tuning (off until the user turns it on).
    pub amd_tuning: bool,
    /// NVIDIA graphics tuning, in alpha (off until the user turns it on; also saved in the tune as "nvidia_alpha", so
    /// the root helper and Windows' background task ignore NVIDIA settings without it).
    pub nvidia_tuning: bool,
    /// 0 follows the desktop's light/dark setting, 1 light, 2 dark (a number, so an unknown value can't reset the file).
    pub appearance: u8,
    /// How many days of drive activity history are kept: 30, 90 or 365; 0 = none is recorded.
    pub storage_days: u32,
    /// With the drive activity, the names of the busiest programs.
    pub storage_procs: bool,
    /// Game sessions are recorded while Cinder runs.
    pub games_record: bool,
    /// Windows: a session keeps its frame times, once the frame counter is allowed.
    pub games_fps: bool,
    /// Notify when a drive or the memory reports a problem.
    pub health_alerts: bool,
    /// Ask GitHub for a newer Cinder once when it starts.
    pub update_check: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            interval_ms: 1000,
            fahrenheit: false,
            alerts: true,
            alert_gpu_c: 105.0,
            alert_cpu_c: 95.0,
            alert_tune: true,
            chart_range_s: 300,
            presets: Vec::new(),
            cpu_presets: Vec::new(),
            fan_names: Default::default(),
            overlay: Default::default(),
            overlay_on: false,
            gpu: None,
            amd_tuning: false,
            nvidia_tuning: false,
            appearance: 0,
            storage_days: 90,
            storage_procs: true,
            games_record: true,
            games_fps: true,
            health_alerts: true,
            update_check: true,
        }
    }
}

impl Settings {
    pub fn fan_name(&self, n: u8) -> String {
        self.fan_names.get(&n.to_string()).filter(|s| !s.trim().is_empty()).cloned().unwrap_or_else(|| format!("Fan {n}"))
    }

    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let mut s: Self = fs::read(Self::path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.overlay = s.overlay.normalized();
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        save_atomic(&Self::path(), &serde_json::to_vec_pretty(self).unwrap_or_default())
    }
}

/// Deletes HW Stats' settings folder once the new service no longer needs it (after Setup has replaced the old one).
pub fn forget_old() {
    let old = home().join(".config/hwstats");
    for f in ["settings.json", "gpu-tune.json"] {
        let _ = fs::remove_file(old.join(f));
    }
    let _ = fs::remove_dir(old); // only if nothing else is in it
}

/// The Linux app menu entry, which also serves as the autostart entry.
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Cinder\nGenericName=Hardware Monitor\nComment=CPU and GPU temperatures, power and clocks, tuning, and an in-game overlay\n\
         Exec=\"{}\"\nIcon={APP_ID}\nTerminal=false\nCategories=System;Monitor;\nKeywords=hw stats;hwstats;gpu;cpu;temperature;fan;power;tuning;\nStartupWMClass={APP_ID}\n",
        exe.display()
    )
}

#[test]
fn tests_keep_out_of_the_real_home() {
    let tmp = std::env::temp_dir();
    let new = [drive_salt_path(), health_path(), bench_path(), bench_marker_path(), storage_dir(), games_path(), sessions_path(), sessions_open_path(), sessions_dir()];
    for dir in [home(), config_dir(), cache_dir(), log_dir(), recordings_dir(), tune_path(), history_path(), stress_path(), Settings::path()].iter().chain(&new) {
        assert!(dir.starts_with(&tmp), "{}", dir.display());
    }
    // `save_atomic` names its temp file after the stem: no two saved files may share one
    let mut stems: Vec<_> = [tune_path(), history_path(), stress_path(), Settings::path()].iter().chain(&new).map(|p| p.file_stem().unwrap().to_owned()).collect();
    stems.sort();
    assert!(stems.windows(2).all(|w| w[0] != w[1]), "{stems:?}");
    crate::diag::log("a test's line");
    assert!(log_dir().join("cinder.log").exists());
}

#[test]
fn settings_from_before_a_setting_existed_get_its_default() {
    let old: Settings = serde_json::from_str(r#"{"interval_ms": 500, "alerts": false}"#).unwrap();
    assert_eq!((old.interval_ms, old.alerts), (500, false));
    assert_eq!((old.storage_days, old.storage_procs, old.games_record, old.games_fps, old.health_alerts), (90, true, true, true, true));
    // and what the user chose survives a save and a load
    let chosen = Settings { storage_days: 0, games_record: false, health_alerts: false, ..Default::default() };
    let back: Settings = serde_json::from_slice(&serde_json::to_vec(&chosen).unwrap()).unwrap();
    assert!(back == chosen);
}
