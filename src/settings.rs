//! App preferences and the folders Cinder keeps its files in.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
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

/// The sensor log's daily files (trail.rs).
pub fn trail_dir() -> PathBuf {
    config_dir().join("sensor-log")
}

/// The crashes and errors found in the system's logs (crashes.rs).
pub fn crashes_path() -> PathBuf {
    config_dir().join("crash-history.json")
}

/// Each battery's daily capacity and use (battery.rs).
pub fn battery_path() -> PathBuf {
    config_dir().join("battery-health.json")
}

/// The network monitor's daily files (netmon.rs).
pub fn net_dir() -> PathBuf {
    config_dir().join("network")
}

pub fn recordings_dir() -> PathBuf {
    dirs::document_dir().filter(|_| TEST_HOME.is_none()).unwrap_or_else(home).join("Cinder")
}

/// Write via a temp file + rename so readers never see half a file. It waits for the disk, so a file that is written
/// again and again without a click goes through a thread of its own.
pub fn save_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut new = fs::OpenOptions::new();
    new.write(true).create(true).truncate(true);
    // never for others to change, whatever the umask: the root service refuses such a tune. (A leftover would keep the
    // mode it was made with.)
    #[cfg(unix)]
    {
        let _ = fs::remove_file(&tmp);
        std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o644);
    }
    let mut f = new.open(&tmp)?;
    f.write_all(bytes)?;
    // on the disk before its name is: a freeze or power cut soon after (a tune that isn't stable) would leave the
    // new name on an empty file
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

/// A tune saved by a version before 1.0 where new files are group-writable (umask 002): the root service would refuse it.
/// One that anybody could change stays as it is, and refused.
#[cfg(unix)]
fn close_to_group(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_file()
        && meta.permissions().mode() & 0o022 == 0o020
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(meta.permissions().mode() & !0o020));
    }
}

/// A saved file's bytes; none when nothing was saved yet. A file far larger than what Cinder writes isn't read.
pub fn read_saved(path: &Path, max: u64) -> Result<Option<Vec<u8>>, String> {
    match fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
        Ok(m) if !m.is_file() => Err("it isn't a file".into()),
        Ok(m) if m.len() > max => Err(format!("it is {} MB, far larger than Cinder writes", m.len() >> 20)),
        Ok(_) => fs::read(path).map(Some).map_err(|e| e.to_string()),
    }
}

/// A saved list, oldest first, down to its newest `keep`. A missing, oversized or unreadable file gives none, and
/// entries that don't parse are left out: an old result is never worth failing over. With them, how many entries were
/// left out, and why the whole file couldn't be read if it couldn't.
pub fn read_list<T: serde::de::DeserializeOwned>(path: &Path, max: u64, keep: usize) -> (Vec<T>, usize, Option<String>) {
    let all = read_saved(path, max).and_then(|b| b.map_or(Ok(Vec::new()), |b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).map_err(|e| e.to_string())));
    let (all, broken) = all.map_or_else(|e| (Vec::new(), Some(e)), |all| (all, None));
    let n = all.len();
    let mut recs: Vec<T> = all.into_iter().filter(|v| v.is_object()).filter_map(|v| serde_json::from_value(v).ok()).collect();
    let lost = n - recs.len();
    recs.drain(..recs.len().saturating_sub(keep));
    (recs, lost, broken)
}

/// Keeps a damaged file as `aside` (its "bad.json") with `put`, a rename or a copy; true when that worked. The user was
/// told an earlier one was kept there too, so that one moves to a dated name first. Not when it holds the same: a file
/// that is only copied is copied again at every start until something new is saved.
pub fn set_aside<'a, T>(path: &'a Path, aside: &'a Path, put: impl FnOnce(&'a Path, &'a Path) -> std::io::Result<T>) -> bool {
    let len = |p: &Path| fs::metadata(p).map(|m| m.len()).ok();
    // (a file far larger than Cinder writes isn't read into memory to compare it)
    let same = || len(path) == len(aside) && len(path).is_some_and(|n| n <= 16 << 20) && fs::read(path).is_ok_and(|b| fs::read(aside).is_ok_and(|a| a == b));
    if aside.is_file() && !same() {
        let free = (crate::tune::unix_now()..).map(|t| path.with_extension(format!("bad-{t}.json"))).find(|p| !p.exists());
        let _ = free.map(|free| fs::rename(aside, free));
    }
    put(path, aside).is_ok()
}

/// HW Stats' files and what they're called now.
const OLD_FILES: [(&str, &str); 2] = [("settings.json", "settings.json"), ("gpu-tune.json", "tune.json")];

fn old_dir() -> PathBuf {
    home().join(".config/hwstats")
}

/// Copies settings from before the rename (HW Stats kept them in ~/.config/hwstats). The old folder stays until
/// Setup has replaced the old service, which still reads its tune from there.
pub fn migrate() {
    if cfg!(target_os = "linux") {
        import(&old_dir(), &config_dir());
    }
    #[cfg(unix)]
    close_to_group(&tune_path());
}

fn import(old: &Path, new: &Path) {
    // file by file, not by folder: a self-test or a start marker may already have made the folder
    for (name, to) in OLD_FILES {
        let (from, to) = (old.join(name), new.join(to));
        if to.exists() || !from.exists() {
            continue;
        }
        // whole or not at all: half a file under its name would never be copied again. (Not with `save_atomic`: a tune
        // that anybody could change would then look trusted)
        let tmp = to.with_extension("tmp");
        let done = fs::create_dir_all(new).and_then(|()| fs::copy(&from, &tmp)).and_then(|_| fs::File::open(&tmp)?.sync_all()).and_then(|()| fs::rename(&tmp, &to));
        crate::diag::log(&match done {
            Ok(()) => format!("moved {name} over from HW Stats"),
            Err(e) => format!("couldn't move {name} over from HW Stats ({e}), so the next start tries again"),
        });
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub cfg: serde_json::Map<String, serde_json::Value>,
}

/// A saved overlay layout under a name the user chose.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OverlayProfile {
    pub name: String,
    pub overlay: crate::overlay::Overlay,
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
    /// Case-fan header number -> the name the user gave it. A second sensor chip's fan inputs: "asusec/1".
    pub fan_names: std::collections::BTreeMap<String, String>,
    /// The in-game overlay as last applied.
    pub overlay: crate::overlay::Overlay,
    pub overlay_profiles: Vec<OverlayProfile>,
    /// Windows: the overlay is switched on (Cinder draws it there; on Linux, Steam and MangoHud decide).
    pub overlay_on: bool,
    /// The graphics card the app shows (its PCI address), when there's more than one. None = the fastest.
    pub gpu: Option<String>,
    /// Windows: the experimental AMD graphics tuning (off until the user turns it on).
    pub amd_tuning: bool,
    /// NVIDIA graphics tuning, in beta (off until the user turns it on; also saved in the tune as "nvidia_alpha", so
    /// the root helper and Windows' background task ignore NVIDIA settings without it).
    pub nvidia_tuning: bool,
    /// Windows: the hardware service also reads the motherboard's sensor chip (experimental; off until the user turns
    /// it on). What the next set-up of the service is asked for.
    pub hw_board: bool,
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
    /// Once a minute the main readings are written down for a week, so a crash can be shown with what came before it.
    pub trail: bool,
    /// How far a game's performance has to fall below its earlier sessions (%), and temperatures rise above theirs (°C),
    /// before the Health page says so (degrade.rs, which keeps them in range).
    pub perf_drop_pct: u32,
    pub perf_rise_c: u32,
    /// The network monitor measures `net_targets` every `net_every_s` seconds (netmon.rs, which keeps the figures in
    /// range). Off until the user turns it on: a target can be a server on the internet.
    pub net_monitor: bool,
    pub net_targets: Vec<crate::netmon::Target>,
    pub net_every_s: u32,
    /// Notify about the network, past these: average latency in ms, loss in %, and once per target and kind in so many
    /// minutes at most.
    pub net_alerts: bool,
    pub net_alert_ms: u32,
    pub net_alert_loss: u32,
    pub net_alert_every_min: u32,
    /// The keybinds the user changed (keybinds.rs): the action's id -> its keys, "" for none.
    pub keybinds: crate::keybinds::Saved,
    /// Ask GitHub for a newer Cinder once when it starts.
    pub update_check: bool,
    /// Offer Cinder's pre-releases as updates too.
    pub update_pre: bool,
    /// Windows: once when Cinder starts, the Epic Games covers that aren't on this PC are downloaded from Epic's server
    /// (games/covers.rs).
    pub epic_covers: bool,
    /// Linux: `overlay` started over with damaged settings, so games may still have the layout that was lost. Their files
    /// are left alone until the user applies one.
    pub overlay_lost: bool,
    /// The saved file is still there, and these aren't what's in it: nothing is saved over it (`load`).
    #[serde(skip)]
    pub unsaved: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            interval_ms: 1000,
            fahrenheit: false,
            alerts: true,
            alert_gpu_c: 105.0,
            alert_cpu_c: 100.0,
            alert_tune: true,
            chart_range_s: 300,
            presets: Vec::new(),
            cpu_presets: Vec::new(),
            fan_names: Default::default(),
            overlay: Default::default(),
            overlay_profiles: Vec::new(),
            overlay_on: false,
            gpu: None,
            amd_tuning: false,
            nvidia_tuning: false,
            hw_board: false,
            appearance: 0,
            storage_days: 90,
            storage_procs: true,
            games_record: true,
            games_fps: true,
            health_alerts: true,
            trail: true,
            perf_drop_pct: 10,
            perf_rise_c: 8,
            net_monitor: false,
            net_targets: vec![crate::netmon::Target::gateway()],
            net_every_s: 2,
            net_alerts: false,
            net_alert_ms: 150,
            net_alert_loss: 10,
            net_alert_every_min: 15,
            keybinds: Default::default(),
            update_check: true,
            update_pre: false,
            epic_covers: true,
            overlay_lost: false,
            unsaved: false,
        }
    }
}

impl Settings {
    pub fn fan_name(&self, n: u8) -> String {
        self.fan_named(&n.to_string()).unwrap_or_else(|| format!("Fan {n}"))
    }

    /// The user's name for the fan input `key`, if any.
    pub fn fan_named(&self, key: &str) -> Option<String> {
        self.fan_names.get(key).filter(|s| !s.trim().is_empty()).cloned()
    }

    pub fn path() -> PathBuf {
        config_dir().join("settings.json")
    }

    /// What's saved; None before anything was. The error says why it can't be read, and whether the file is damaged
    /// (or only couldn't be opened just now).
    pub fn read(path: &Path) -> Result<Option<Self>, (String, bool)> {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err((e.to_string(), false)),
        };
        // some editors put a byte order mark first
        let mut s: Self = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            // where, not serde's own words: they quote what's there, which can be a name, and the log goes in test reports
            .map_err(|e| (format!("line {}, column {}", e.line(), e.column()), true))?;
        s.overlay = s.overlay.normalized();
        s.overlay_profiles = s.overlay_profiles.into_iter().map(|p| OverlayProfile { overlay: p.overlay.normalized(), ..p }).collect();
        Ok(Some(s))
    }

    /// The saved settings, or the ones Cinder comes with, and what to tell the user when the saved ones can't be used.
    pub fn load() -> (Self, Option<String>) {
        Self::load_from(&Self::path())
    }

    fn load_from(path: &Path) -> (Self, Option<String>) {
        let (why, damaged) = match Self::read(path) {
            Ok(s) => return (s.unwrap_or_default(), None),
            Err(e) => e,
        };
        crate::diag::log(&format!("settings.json couldn't be read ({why})"));
        let aside = path.with_extension("bad.json");
        // nothing is recorded and neither GitHub nor Epic's server is asked: any of it may have been switched off, and that
        // is worse to undo than to turn on again. Off deletes nothing; at the usual 90 days, this start would delete what
        // was kept for longer
        let mut s = Settings { storage_days: 0, storage_procs: false, games_record: false, trail: false, update_check: false, epic_covers: false, overlay_lost: true, ..Default::default() };
        // saved at once, or the next start would find no file and use the usual ones. Copied, not moved: if that fails,
        // the next start finds the damaged file again
        let replaced = damaged && set_aside(path, &aside, fs::copy) && save_atomic(path, &serde_json::to_vec_pretty(&s).unwrap_or_default()).is_ok();
        s.unsaved = !replaced;
        let kept = if replaced { format!("Your presets, names, switches and overlay layout start over. The old file was kept as {}.", aside.display()) } else { format!("The old file is left as it is ({}), and no setting is saved until Cinder is restarted.", path.display()) };
        (s, Some(format!("Your settings couldn't be read ({why}), so Cinder started with the ones it comes with. {kept} Drive activity and game sessions aren't recorded, and Cinder doesn't look for updates or download game covers by itself, until you turn them on again in Settings. What was recorded before is still there.")))
    }

    pub fn save(&self) -> std::io::Result<()> {
        if self.unsaved {
            return Err(std::io::Error::other("the saved ones couldn't be read, and are left as they are. Restart Cinder to try again"));
        }
        save_atomic(&Self::path(), &serde_json::to_vec_pretty(self).unwrap_or_default())
    }
}

/// Deletes HW Stats' settings folder once the new service no longer needs it (after Setup has replaced the old one).
pub fn forget_old() {
    forget(&old_dir(), &config_dir());
}

fn forget(old: &Path, new: &Path) {
    for (name, to) in OLD_FILES {
        if new.join(to).exists() {
            let _ = fs::remove_file(old.join(name)); // one that couldn't be copied is the only one there is
        }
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
    let new = [drive_salt_path(), health_path(), bench_path(), bench_marker_path(), storage_dir(), games_path(), sessions_path(), sessions_open_path(), sessions_dir(), trail_dir(), crashes_path(), battery_path(), net_dir()];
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
fn a_file_set_aside_never_replaces_an_earlier_one() {
    let dir = home().join(format!("set-aside-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("store.json");
    // what is kept beside the file, whatever each copy is called
    let kept = || {
        let mut all: Vec<String> = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("store.bad")).map(|e| fs::read_to_string(e.path()).unwrap()).collect();
        all.sort();
        all
    };
    type Load = fn(PathBuf) -> Option<String>;
    let loads: [Load; 3] = [|p| crate::health::Store::load_from(p).load_error, |p| crate::history::History::load_from(p).load_error, |p| crate::sessions::Recorder::load_from(p.clone(), p.with_extension("open.json"), p.with_extension("dir")).load_error];
    for load in loads {
        // three files damaged one after the other (within the same second too): every one the user was told of is there
        for text in ["damaged once", "damaged twice", "damaged thrice"] {
            fs::write(&path, text).unwrap();
            let said = load(path.clone()).unwrap();
            assert!(said.contains("store.bad.json") && fs::read_to_string(path.with_extension("bad.json")).unwrap() == text, "{said}");
        }
        assert_eq!(kept(), ["damaged once", "damaged thrice", "damaged twice"]);
        fs::read_dir(&dir).unwrap().flatten().for_each(|e| fs::remove_file(e.path()).unwrap());
    }
    // a copy taken again of the same file, as at every start until it is saved over, is one copy
    fs::write(&path, "partly").unwrap();
    let aside = path.with_extension("bad.json");
    assert!(set_aside(&path, &aside, fs::copy) && set_aside(&path, &aside, fs::copy) && kept() == ["partly"]);
    fs::write(&path, "PARTLY").unwrap();
    assert!(set_aside(&path, &aside, fs::copy) && kept() == ["PARTLY", "partly"]);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settings_from_before_a_setting_existed_get_its_default() {
    let old: Settings = serde_json::from_str(r#"{"interval_ms": 500, "alerts": false}"#).unwrap();
    assert_eq!((old.interval_ms, old.alerts), (500, false));
    // a limit a file already holds stays, also where it was an older default
    assert_eq!(serde_json::from_str::<Settings>(r#"{"alert_cpu_c": 95.0}"#).unwrap().alert_cpu_c, 95.0);
    assert_eq!((old.storage_days, old.storage_procs, old.games_record, old.games_fps, old.health_alerts), (90, true, true, true, true));
    // the two things Cinder asks the internet for by itself are on until they are switched off, in a file from before
    // the second one existed too
    assert_eq!((old.update_check, old.epic_covers, Settings::default().epic_covers), (true, true, true));
    assert!(!serde_json::from_str::<Settings>(r#"{"epic_covers": false}"#).unwrap().epic_covers);
    // and what the user chose survives a save and a load
    let chosen = Settings { storage_days: 0, games_record: false, health_alerts: false, epic_covers: false, ..Default::default() };
    let back: Settings = serde_json::from_slice(&serde_json::to_vec(&chosen).unwrap()).unwrap();
    assert!(back == chosen);
}

#[test]
fn damaged_settings_are_kept_and_said() {
    let dir = home().join(format!("settings-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (path, aside) = (dir.join("settings.json"), dir.join("settings.bad.json"));
    let (s, said) = Settings::load_from(&path);
    assert!(s == Settings::default() && said.is_none(), "a first start has nothing to say");
    let mine = Settings { storage_days: 30, update_check: false, fan_names: [("2".to_string(), "Example pump".to_string())].into(), ..Default::default() };
    let good = serde_json::to_vec_pretty(&mine).unwrap();
    // as Windows' Notepad may save it
    fs::write(&path, [&b"\xef\xbb\xbf"[..], &good].concat()).unwrap();
    let (s, said) = Settings::load_from(&path);
    assert!(s == mine && said.is_none() && !aside.exists(), "{said:?}");
    // a wrong type, a number out of range, a file cut short, one a power cut left empty or full of zeros
    let half = good[..good.len() / 2].to_vec();
    for bad in [br#"{"fan_names": {"2": "Example pump"}, "appearance": "Example"}"#.to_vec(), br#"{"storage_days": -1}"#.to_vec(), half, Vec::new(), vec![0; 64]] {
        fs::write(&path, &bad).unwrap();
        let (s, said) = Settings::load_from(&path);
        let said = said.unwrap();
        assert!(said.starts_with("Your settings couldn't be read (line ") && said.contains("settings.bad.json") && !said.contains("Example"), "{said}");
        assert!(fs::read(&aside).unwrap() == bad);
        // nothing that may have been switched off is on, nor is what was recorded cut down to the usual 90 days; the rest
        // is as new, and can be saved
        assert!(s == Settings { storage_days: 0, storage_procs: false, games_record: false, trail: false, update_check: false, epic_covers: false, overlay_lost: true, ..Default::default() });
        assert!(said.contains("Drive activity and game sessions aren't recorded"), "{said}");
        // nor at the start after that, if the user changed nothing
        let (again, said) = Settings::load_from(&path);
        assert!(again == s && said.is_none() && fs::read(&aside).unwrap() == bad, "{said:?}");
    }
    // one that can't be opened may be fine: it stays, and nothing is saved over it. So does one that can't be set aside
    let stays = |path: &Path| {
        let (s, said) = Settings::load_from(path);
        assert!(s.unsaved && s.overlay_lost && s.save().is_err() && (s.storage_days, s.games_record, s.update_check, s.epic_covers) == (0, false, false, false) && said.is_some_and(|t| t.contains("left as it is") && !t.contains("bad.json")));
    };
    fs::remove_file(&path).unwrap();
    fs::create_dir_all(&path).unwrap();
    stays(&path);
    assert!(path.is_dir());
    fs::remove_dir(&path).unwrap();
    fs::remove_file(&aside).unwrap();
    fs::create_dir_all(aside.join("in the way")).unwrap();
    fs::write(&path, "{").unwrap();
    stays(&path);
    assert_eq!(fs::read(&path).unwrap(), b"{");
    // or one whose replacement can't be saved: the next start must not take it for a first one
    fs::remove_dir_all(&aside).unwrap();
    fs::create_dir_all(path.with_extension("tmp")).unwrap();
    stays(&path);
    assert_eq!(fs::read(&path).unwrap(), b"{");
    let _ = fs::remove_dir_all(&dir);
}

#[cfg(target_os = "linux")]
#[test]
fn settings_from_hw_stats_come_over_whole_or_stay() {
    use std::os::unix::fs::PermissionsExt;
    let d = crate::tune::TestDir::new("hwstats");
    let (old, new) = (d.join("hwstats"), d.join("cinder"));
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("settings.json"), r#"{"fahrenheit": true}"#).unwrap();
    fs::write(old.join("gpu-tune.json"), r#"{"power_w": 300}"#).unwrap();
    fs::set_permissions(old.join("gpu-tune.json"), fs::Permissions::from_mode(0o666)).unwrap();
    // neither can be written (standing in for a full disk): nothing half-done takes their place, and Setup, which cleans
    // up after HW Stats, leaves the only copies there are
    for tmp in ["settings.tmp", "tune.tmp"] {
        fs::create_dir_all(new.join(tmp)).unwrap();
    }
    import(&old, &new);
    forget(&old, &new);
    assert!(!new.join("settings.json").exists() && !new.join("tune.json").exists());
    assert!(old.join("settings.json").exists() && old.join("gpu-tune.json").exists());
    // the next start has room for one of them
    fs::remove_dir(new.join("tune.tmp")).unwrap();
    import(&old, &new);
    let tune = new.join("tune.json");
    // (a tune that anybody could change still looks like one, and is refused)
    assert_eq!((fs::read_to_string(&tune).unwrap().as_str(), fs::metadata(&tune).unwrap().permissions().mode() & 0o777), (r#"{"power_w": 300}"#, 0o666));
    forget(&old, &new);
    assert!(old.join("settings.json").exists() && !old.join("gpu-tune.json").exists());
    // and the one after that for the other. What was changed in Cinder since isn't copied over
    fs::write(&tune, "{}").unwrap();
    fs::remove_dir(new.join("settings.tmp")).unwrap();
    import(&old, &new);
    assert_eq!(fs::read_to_string(new.join("settings.json")).unwrap(), r#"{"fahrenheit": true}"#);
    forget(&old, &new);
    assert!(!old.exists() && fs::read_to_string(&tune).unwrap() == "{}");
}

#[cfg(target_os = "linux")]
#[test]
fn saved_files_are_only_their_owners_to_change() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let dir = home().join(format!("modes-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // SAFETY: plain calls; this thread gets a umask of its own first, so no other test's files change
    assert_eq!(unsafe { libc::unshare(libc::CLONE_FS) }, 0);
    unsafe { libc::umask(0o002) };
    let tune = dir.join("tune.json");
    fs::write(&tune, "{}").unwrap(); // as versions before 1.0 saved it
    assert_eq!(mode(&tune), 0o664);
    close_to_group(&tune);
    assert_eq!(mode(&tune), 0o644);
    fs::write(dir.join("tune.tmp"), "half").unwrap(); // left by a save that was cut short
    save_atomic(&tune, b"{\"power_w\": 300}").unwrap();
    assert_eq!((mode(&tune), fs::read_to_string(&tune).unwrap().as_str()), (0o644, "{\"power_w\": 300}"));
    // stricter stays stricter, and what anybody could have written isn't made to look trusted
    unsafe { libc::umask(0o077) };
    save_atomic(&tune, b"{}").unwrap();
    assert_eq!(mode(&tune), 0o600);
    fs::set_permissions(&tune, fs::Permissions::from_mode(0o666)).unwrap();
    close_to_group(&tune);
    assert_eq!(mode(&tune), 0o666);
    let _ = fs::remove_dir_all(&dir);
}
