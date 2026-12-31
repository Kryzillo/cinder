//! Linux: frame times of Steam's games and of the Flatpak Heroic's (Epic, GOG), with nothing of Cinder's inside a game.
//!
//! Steam's overlay is in every game Steam starts. With `STEAM_OVERLAY_FRAME_TIME_LOGGING` set it writes each frame's
//! time to /tmp/gameoverlayrenderer.<process id>.log. Valve doesn't document that: should an update drop it, sessions
//! say "FPS not recorded" again. Heroic's games have no such overlay; MangoHud, which is made to be added to the
//! Flatpak, writes its log (a line a frame) into a folder of Cinder's in Heroic's own data.
//!
//! Both need the user's go-ahead once (`allow`), for `undo` to take back: a file in environment.d, which the next start
//! of the desktop session hands to Steam, and two lines in the user's Flatpak settings for Heroic.
//!
//! The logs would grow by some 40 MB an hour, Steam's in memory (/tmp): what was read is given back while the game
//! still writes, and a log whose game is gone is deleted.

use super::{NOT_SET_UP, RUNNING, STATE};
use crate::sys::sys;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

const VAR: &str = "STEAM_OVERLAY_FRAME_TIME_LOGGING";
const HEROIC: &str = "com.heroicgameslauncher.hgl";
const LAYER: &str = "org.freedesktop.Platform.VulkanLayer.MangoHud";
/// The most read of a log in one look; the rest waits for the next.
const MAX_READ: u64 = 8 << 20;
const BLOCK: u64 = 4096;

/// Where the pieces are; the tests use a made-up home.
/// shortcut: systemd's and Flatpak's usual folders, not a moved $XDG_CONFIG_HOME or $XDG_DATA_HOME, which a shell profile
/// sets too late for systemd; follow them if a tester has them set for the whole session.
struct Places {
    home: PathBuf,
}

fn places() -> Option<Places> {
    Some(crate::settings::home()).filter(|h| h.is_absolute()).map(|home| Places { home })
}

/// Held while the setup's files are changed: the window's thread does that, and the sampler's `check`.
static FILES: Mutex<()> = Mutex::new(());

impl Places {
    fn environment(&self) -> PathBuf {
        self.home.join(".config/environment.d/60-cinder-fps.conf")
    }

    fn heroic(&self) -> PathBuf {
        self.home.join(".var/app").join(HEROIC)
    }

    /// MangoHud's logs: a folder that has the same path inside Heroic's sandbox and out here.
    fn frames(&self) -> PathBuf {
        self.heroic().join("cache/cinder-frames")
    }

    /// The user's Flatpak settings for Heroic (what `flatpak override --user` writes).
    fn overrides(&self) -> PathBuf {
        self.home.join(".local/share/flatpak/overrides").join(HEROIC)
    }

    fn set_up(&self) -> bool {
        self.environment().is_file()
    }

    /// Heroic's part, once, for a Heroic that is there. Also run later, for one installed after the setup. Cinder's
    /// folder marks it as done: someone who takes the lines out again by hand (to try a game without) isn't overruled.
    fn set_up_heroic(&self) -> io::Result<()> {
        // a comma would end the folder's name in MangoHud's list of settings
        if !self.heroic().is_dir() || self.frames().exists() || self.frames().to_string_lossy().contains([',', '\n', '\\']) {
            return Ok(());
        }
        let text = read_or_empty(&self.overrides())?;
        // MangoHud set up by hand for every Flatpak
        if fs::read_to_string(self.overrides().with_file_name("global")).is_ok_and(|g| by_hand(&g)) {
            return Ok(());
        }
        // someone who has MangoHud showing in Heroic keeps seeing it
        let config = fs::read(self.heroic().join("config/heroic/config.json")).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let shown = config.is_some_and(|c| c["defaultSettings"]["showMangohud"] == true);
        if !has_ours(&text, &self.frames()) {
            let Some(new) = with_ours(&text, &self.frames(), shown) else { return Ok(()) };
            crate::settings::save_atomic(&self.overrides(), new.as_bytes())?;
        }
        fs::create_dir_all(self.frames())
    }

    fn allow(&self) -> io::Result<()> {
        self.set_up_heroic()?;
        crate::settings::save_atomic(&self.environment(), format!("# Written by Cinder: Steam's overlay notes each frame's time, for the frame rates in game sessions.\n# Settings > Frame rates in game sessions, switched off, removes this file.\n{VAR}=1\n").as_bytes())
    }

    /// All of it is tried, whatever fails. The file that says "set up" goes first: nothing is put back after that.
    fn undo(&self) -> io::Result<()> {
        let gone = |r: io::Result<()>| r.or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
        let steam = gone(fs::remove_file(self.environment()));
        let heroic = read_or_empty(&self.overrides()).and_then(|text| {
            if !has_ours(&text, &self.frames()) {
                return Ok(());
            }
            let rest = without_ours(&text, &self.frames());
            if rest.trim().is_empty() { fs::remove_file(self.overrides()) } else { crate::settings::save_atomic(&self.overrides(), rest.as_bytes()) }
        });
        // with Heroic's lines still there its games go on writing, and the folder is what a next try goes by
        let frames = if heroic.is_ok() { gone(fs::remove_dir_all(self.frames())) } else { Ok(()) };
        steam.and(heroic).and(frames)
    }

    /// The command that adds MangoHud to Heroic, while it's missing: the branch has to be that of Heroic's runtime.
    fn layer_missing(&self) -> Option<String> {
        let roots = [(self.home.join(".local/share/flatpak"), "--user"), (sys("/var/lib/flatpak"), "--system")];
        // where Heroic is, its shop is known too
        let (metadata, place) = roots.iter().find_map(|(r, place)| Some((fs::read_to_string(r.join("app").join(HEROIC).join("current/active/metadata")).ok()?, place)))?;
        let branch = metadata.lines().find_map(|l| l.strip_prefix("runtime="))?.rsplit('/').next()?.trim();
        let plain = !branch.is_empty() && branch.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.');
        let there = roots.iter().any(|(r, _)| r.join("runtime").join(LAYER).join(std::env::consts::ARCH).join(branch).exists());
        (plain && !there).then(|| format!("flatpak install {place} flathub {LAYER}//{branch}"))
    }
}

fn read_or_empty(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Cinder's line in Heroic's Flatpak settings: the one that names its folder.
fn is_ours(line: &str, frames: &Path) -> bool {
    line.starts_with("MANGOHUD_CONFIG=") && line.contains(&format!("output_folder={},", frames.display()))
}

fn has_ours(text: &str, frames: &Path) -> bool {
    text.lines().any(|l| is_ours(l, frames))
}

/// Whether MangoHud is set up in these settings (Cinder's lines aside, which are looked for first).
fn by_hand(text: &str) -> bool {
    text.lines().any(|l| l.trim_start().starts_with("MANGOHUD"))
}

/// The settings with Cinder's two lines. `None`: MangoHud is already set up there by hand, and stays that way.
fn with_ours(text: &str, frames: &Path, shown: bool) -> Option<String> {
    if by_hand(text) {
        return None;
    }
    // `read_cfg`: the user's own MangoHud.conf still counts, but for a time limit on logs
    // hidden by being see-through: with `no_display` MangoHud 0.8.4 never starts its log (its issue #1782)
    let hidden = if shown { "" } else { ",no_display=0,alpha=0" };
    let ours = format!("MANGOHUD=1\nMANGOHUD_CONFIG=read_cfg{hidden},output_folder={},autostart_log=1,log_interval=0,log_duration=0\n", frames.display());
    let mut out = String::new();
    let mut placed = false;
    for l in text.lines() {
        out += l;
        out.push('\n');
        if l.trim() == "[Environment]" && !placed {
            out += &ours;
            placed = true;
        }
    }
    if !placed {
        out += &format!("{}[Environment]\n{ours}", if out.is_empty() { "" } else { "\n" });
    }
    Some(out)
}

fn without_ours(text: &str, frames: &Path) -> String {
    let mut lines: Vec<&str> = text.lines().filter(|l| !is_ours(l, frames) && *l != "MANGOHUD=1").collect();
    // the heading too, if nothing is left under it
    if let Some(i) = lines.iter().position(|l| l.trim() == "[Environment]")
        && lines[i + 1..].iter().find(|l| !l.trim().is_empty()).is_none_or(|l| l.starts_with('['))
    {
        lines.remove(i);
    }
    lines.iter().map(|l| format!("{l}\n")).collect()
}

/// The one-time setup, asked for by the user.
pub fn allow() -> Result<(), String> {
    let p = places().ok_or("Cinder couldn't find your home folder.")?;
    let files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let done = p.allow();
    drop(files);
    check();
    done.map_err(|e| format!("Couldn't set up FPS: {e}"))
}

/// Takes back what `allow` set up.
pub fn undo() -> Result<(), String> {
    let files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let done = places().map_or(Ok(()), |p| p.undo());
    drop(files);
    check();
    done.map_err(|e| format!("Couldn't undo the FPS setup: {e}"))
}

/// Brings `STATE` up to date, and Heroic's part for one that was installed since the setup.
pub fn check() {
    let Some(p) = places() else { return };
    let _files = FILES.lock().unwrap_or_else(|e| e.into_inner());
    if !p.set_up() {
        return STATE.store(NOT_SET_UP, Relaxed);
    }
    WAS_SET_UP.store(true, Relaxed);
    if let Err(e) = p.set_up_heroic() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| crate::diag::log(&format!("frame rates: Heroic's Flatpak settings couldn't be written ({e})")));
    }
    *MISSING.lock().unwrap_or_else(|e| e.into_inner()) = p.layer_missing();
    // Cinder and Steam get their environment from the same place: without it here, Steam hasn't got it either
    STATE.store(if std::env::var_os(VAR).is_some() { RUNNING } else { 0 }, Relaxed);
}

/// The command that adds MangoHud to Heroic, if that is what is missing, as `check` last saw it.
pub fn layer_missing() -> Option<String> {
    MISSING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Runs that command, asked for by the user. Takes as long as the download does.
pub fn install_layer() -> Result<(), String> {
    let Some(command) = layer_missing() else { return Ok(()) };
    let mut words = command.split(' ');
    let said = |e: String| format!("MangoHud couldn't be installed: {e}");
    let out = std::process::Command::new(words.next().unwrap_or_default()).args(words).arg("-y").stdin(std::process::Stdio::null()).output().map_err(|e| said(e.to_string()))?;
    check();
    if out.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(said(why.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("flatpak gave no reason").trim().into()))
}

static MISSING: Mutex<Option<String>> = Mutex::new(None);
/// The setup was there in this run: the logs are its doing, not of someone who asked Steam for them.
static WAS_SET_UP: AtomicBool = AtomicBool::new(false);

/// A log that is being written, read from where the last look ended.
struct Tail {
    path: PathBuf,
    file: File,
    at: u64,
    /// Given back up to here.
    freed: u64,
    /// The start of a line whose end wasn't written yet.
    part: Vec<u8>,
}

impl Tail {
    /// Opens at the end: what was written before the session isn't its frames.
    fn open(path: &Path, uid: u32) -> Option<Tail> {
        let (file, m) = own_log(path, uid)?;
        let mut t = Tail { path: path.to_path_buf(), file, at: m.len(), freed: 0, part: Vec::new() };
        t.free();
        Some(t)
    }

    /// The frame times in ms added since the last look.
    fn read(&mut self, frame: fn(&str) -> Option<f64>) -> Vec<f64> {
        let len = self.file.metadata().map_or(0, |m| m.len());
        if len < self.at {
            (self.at, self.freed) = (len, 0);
            self.part.clear();
        }
        let mut new = vec![0; (len - self.at).min(MAX_READ) as usize];
        let n = self.file.read_at(&mut new, self.at).unwrap_or(0);
        self.at += n as u64;
        self.part.extend_from_slice(&new[..n]);
        let Some(end) = self.part.iter().rposition(|b| *b == b'\n') else {
            if self.part.len() as u64 > BLOCK {
                self.part.clear(); // not a log of lines
            }
            return Vec::new();
        };
        let lines: Vec<u8> = self.part.drain(..=end).collect();
        self.free();
        String::from_utf8_lossy(&lines).lines().filter_map(frame).filter(|ms| *ms > 0.0 && *ms < 1e7).collect()
    }

    /// Gives back the space of what was read; the program writing goes on where it was.
    fn free(&mut self) {
        let upto = self.at / BLOCK * BLOCK;
        if upto > self.freed && punch(&self.file, self.freed, upto) {
            self.freed = upto;
        }
    }
}

/// A log of this user's, opened: a plain file, not a link that somebody else could have put in /tmp.
fn own_log(path: &Path, uid: u32) -> Option<(File, fs::Metadata)> {
    let file = File::options().read(true).write(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).ok()?;
    let m = file.metadata().ok()?;
    (m.is_file() && m.uid() == uid && m.nlink() == 1).then_some((file, m))
}

fn punch(file: &File, from: u64, to: u64) -> bool {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open for the length of the call
    unsafe { libc::fallocate(file.as_raw_fd(), libc::FALLOC_FL_PUNCH_HOLE | libc::FALLOC_FL_KEEP_SIZE, from as _, (to - from) as _) == 0 }
}

/// "Thu Dec 31 04:22:53 2026 UTC - Frame time: 16.647339 ms", written inside the game: maybe with its language's comma.
fn steam_frame(line: &str) -> Option<f64> {
    line.split_once("Frame time: ")?.1.strip_suffix(" ms")?.replace(',', ".").parse().ok()
}

/// "59.9185,16.6893,0.637233,…": MangoHud's columns start with the rate and the frame time. Its heading doesn't parse.
fn mangohud_frame(line: &str) -> Option<f64> {
    let mut c = line.split(',');
    let (rate, ms) = (c.next()?.parse::<f64>().ok()?, c.next()?.parse().ok()?);
    (rate.is_finite() && c.count() >= 8).then_some(ms)
}

#[derive(Default)]
struct Program {
    steam: Option<Tail>,
    mangohud: Option<Tail>,
    /// The frame times so far, added up (ns): this program's frame stamps.
    clock: i64,
    asked: Option<Instant>,
}

struct Reader {
    tmp: PathBuf,
    proc: PathBuf,
    frames: PathBuf,
    uid: u32,
    programs: BTreeMap<u32, Program>,
}

impl Reader {
    fn steam_log(&self, pid: u32) -> PathBuf {
        self.tmp.join(format!("gameoverlayrenderer.{pid}.log"))
    }

    /// The log of MangoHud's that this program has open.
    fn mangohud_log(&self, pid: u32) -> Option<PathBuf> {
        let open = fs::read_dir(self.proc.join(pid.to_string()).join("fd")).ok()?;
        open.flatten().filter_map(|fd| fs::read_link(fd.path()).ok()).find(|p| p.parent() == Some(&self.frames) && p.extension().is_some_and(|e| e == "csv"))
    }

    /// The stamps (ns) of the frames since the last look. The first look only says where the log stands.
    fn since(&mut self, pid: u32) -> Vec<i64> {
        let mut p = self.programs.remove(&pid).unwrap_or_default();
        p.asked = Some(Instant::now());
        let mut out = Vec::new();
        if p.steam.is_none() {
            p.steam = Tail::open(&self.steam_log(pid), self.uid);
            out.extend(p.steam.is_some().then_some(p.clock));
        }
        if p.mangohud.is_none() {
            p.mangohud = self.mangohud_log(pid).and_then(|log| Tail::open(&log, self.uid));
            out.extend(p.mangohud.is_some().then_some(p.clock));
        }
        // a Steam game that shows MangoHud as well has both: one of them counts, the other is only given back
        let steam = p.steam.as_mut().map(|t| t.read(steam_frame)).unwrap_or_default();
        let mangohud = p.mangohud.as_mut().map(|t| t.read(mangohud_frame)).unwrap_or_default();
        // its log was ended and another started (a key of MangoHud's does that)
        if let Some(t) = p.mangohud.as_ref().filter(|_| mangohud.is_empty())
            && let Some(log) = self.mangohud_log(pid).filter(|log| *log != t.path)
        {
            p.mangohud = Tail::open(&log, self.uid);
        }
        for ms in if steam.is_empty() { mangohud } else { steam } {
            p.clock += (ms * 1e6) as i64;
            out.push(p.clock);
        }
        self.programs.insert(pid, p);
        out
    }

    /// Clears up: logs whose program is gone are deleted, and those nobody reads (a program that isn't in the library)
    /// are given back.
    fn sweep(&mut self) {
        self.programs.retain(|_, p| p.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(60)));
        let files = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
        for path in files(&self.tmp) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let Some(pid) = name.strip_prefix("gameoverlayrenderer.").and_then(|n| n.strip_suffix(".log")?.parse::<u32>().ok()) else { continue };
            if self.programs.contains_key(&pid) {
                continue;
            }
            let Some((file, m)) = own_log(&path, self.uid) else { continue };
            if !self.proc.join(pid.to_string()).exists() {
                let _ = fs::remove_file(&path);
            } else if m.len() >= BLOCK {
                punch(&file, 0, m.len() / BLOCK * BLOCK);
            }
        }
        // Heroic's games can write here too: a link in the folder's place would lead to files that aren't logs
        if !fs::symlink_metadata(&self.frames).is_ok_and(|m| m.is_dir()) {
            return;
        }
        for path in files(&self.frames).filter(|p| p.extension().is_some_and(|e| e == "csv")) {
            if self.programs.values().any(|p| p.mangohud.as_ref().is_some_and(|t| t.path == path)) {
                continue;
            }
            let Some((file, m)) = own_log(&path, self.uid) else { continue };
            // MangoHud writes with every frame: one that is still for this long belongs to no running game
            if m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(86400))) {
                let _ = fs::remove_file(&path);
            } else if m.len() >= BLOCK {
                punch(&file, 0, m.len() / BLOCK * BLOCK);
            }
        }
    }
}

static READER: Mutex<Option<(Reader, Option<Instant>)>> = Mutex::new(None);

fn with_reader<T>(f: impl FnOnce(&mut Reader, &mut Option<Instant>) -> T) -> Option<T> {
    let mut g = READER.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let frames = places()?.frames();
        *g = Some((Reader { tmp: sys("/tmp"), proc: sys("/proc"), frames, uid: crate::tune::my_uid(), programs: BTreeMap::new() }, None));
    }
    g.as_mut().map(|(r, swept)| f(r, swept))
}

/// A program's frame stamps since the last look, as Windows' `since` gives them; `freq` of them are a second.
pub fn since(pid: u32, _after: i64) -> Vec<i64> {
    with_reader(|r, _| r.since(pid)).unwrap_or_default()
}

pub fn freq() -> i64 {
    1_000_000_000
}

/// Once a minute, while there are logs to clear up.
pub fn sweep() {
    if !WAS_SET_UP.load(Relaxed) {
        return;
    }
    with_reader(|r, swept| {
        if swept.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            *swept = Some(Instant::now());
            r.sweep();
        }
    });
}

/// The running game's rate, for the Display page: when it was counted, the rate and the game's name.
static LATEST: Mutex<Option<(Instant, f32, String)>> = Mutex::new(None);

/// Called with a game's new frame times.
pub fn drew(name: &str, ms: &[f32]) {
    let total: f32 = ms.iter().sum();
    if total > 0.0 {
        *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), ms.len() as f32 * 1000.0 / total, name.into()));
    }
}

pub fn latest() -> Option<(f32, String)> {
    let g = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    // (Steam's overlay writes 4 KB at a time: at 30 FPS that is every two and a half seconds)
    g.as_ref().filter(|l| l.0.elapsed() < Duration::from_secs(6)).map(|(_, fps, name)| (*fps, name.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-fps-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn reader(d: &Path) -> Reader {
        for sub in ["tmp", "proc", "frames"] {
            fs::create_dir_all(d.join(sub)).unwrap();
        }
        Reader { tmp: d.join("tmp"), proc: d.join("proc"), frames: d.join("frames"), uid: crate::tune::my_uid(), programs: BTreeMap::new() }
    }

    const LINE: &str = "Thu Dec 31 04:22:53 2026 UTC - Frame time: ";

    /// A running program's frames for ten seconds, by hand: `CINDER_FPS_PID=… --ignored --nocapture a_running_programs`.
    #[test]
    #[ignore = "reads the log of a program running on the PC"]
    fn a_running_programs_frames() {
        let pid = std::env::var("CINDER_FPS_PID").unwrap().parse().unwrap();
        let frames = std::env::var_os("CINDER_FPS_FRAMES").map(PathBuf::from).unwrap_or_default();
        let mut r = Reader { tmp: "/tmp".into(), proc: "/proc".into(), frames, uid: crate::tune::my_uid(), programs: BTreeMap::new() };
        let (mut last, mut ms, mut began) = (None, Vec::new(), None);
        for _ in 0..11 {
            let new = r.since(pid);
            if last.is_some() {
                ms.extend(super::super::intervals(last, &new, freq()));
            } else if !new.is_empty() {
                began = Some(Instant::now());
            }
            last = new.last().copied().or(last);
            std::thread::sleep(Duration::from_secs(1));
        }
        let (total, held) = (ms.iter().sum::<f32>() / 1000.0, fs::metadata(r.steam_log(pid)).map_or(0, |m| m.blocks() * 512));
        println!("{} frames, {total:.1} s of them in {:.1} s, {:.1} FPS; the log holds {held} bytes", ms.len(), began.unwrap().elapsed().as_secs_f32(), ms.len() as f32 / total);
        assert!(ms.len() > 100 && held <= 4 * BLOCK);
    }

    #[test]
    fn log_lines_give_frame_times() {
        assert_eq!(steam_frame(&format!("{LINE}16.647339 ms")), Some(16.647339));
        assert_eq!(steam_frame("x - Frame time: 16,5 ms"), Some(16.5));
        for other in ["Thu Dec 31 04:21:19 2026 UTC - ----------------------------", "647339 ms", "", "Frame time: x ms", &format!("{LINE}16.6")] {
            assert_eq!(steam_frame(other), None, "{other}");
        }
        assert_eq!(mangohud_frame("59.9185,16.6893,0.637233,0,0,23,0,0,0,0,0,9.62529,0,0,5100,33121032"), Some(16.6893));
        for other in ["fps,frametime,cpu_load,cpu_power,gpu_load,cpu_temp,gpu_temp,gpu_core_clock,gpu_mem_clock,x", "SteamOS,Example CPU,Example GPU,65618540,7.3.9,,powersave", "59.9,16.6", ""] {
            assert_eq!(mangohud_frame(other), None, "{other}");
        }
    }

    #[test]
    fn a_steam_games_frames_are_read_as_they_are_written() {
        let d = scratch("steam");
        let mut r = reader(&d);
        assert!(r.since(7).is_empty(), "no log yet");
        let log = r.steam_log(7);
        let mut w = File::options().create(true).append(true).open(&log).unwrap();
        // from before the session: 20,000 frames that aren't its own
        w.write_all(format!("{LINE}10.0 ms\n").repeat(20_000).as_bytes()).unwrap();
        assert_eq!(r.since(7), [0], "the first look says where the log stands");
        assert!(fs::metadata(&log).unwrap().blocks() * 512 <= 2 * BLOCK, "and gives back what came before");
        // the overlay's buffer ends in the middle of a line
        write!(w, "{LINE}16.5 ms\n{LINE}8.").unwrap();
        assert_eq!(r.since(7), [16_500_000]);
        assert!(r.since(7).is_empty());
        write!(w, "25 ms\nsomething else\n{LINE}2000.0 ms\n").unwrap();
        let new = r.since(7);
        assert_eq!(new, [24_750_000, 2_024_750_000]);
        assert_eq!(super::super::intervals(Some(16_500_000), &new, freq()), [8.25], "a loading screen isn't a frame");
        // what was read is given back, and the writer goes on behind it
        w.write_all(format!("{LINE}10.0 ms\n").repeat(5000).as_bytes()).unwrap();
        assert_eq!(r.since(7).len(), 5000);
        assert!(fs::metadata(&log).unwrap().blocks() * 512 <= 2 * BLOCK);
        writeln!(w, "{LINE}10.0 ms").unwrap();
        assert_eq!(r.since(7).len(), 1);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_heroic_games_frames_come_from_the_log_it_has_open() {
        let d = scratch("heroic");
        let mut r = reader(&d);
        let fd = d.join("proc/9/fd");
        fs::create_dir_all(&fd).unwrap();
        // a log of another program in the same folder, and a table that isn't MangoHud's
        fs::write(r.frames.join("other.csv"), "").unwrap();
        fs::write(d.join("save.csv"), "").unwrap();
        std::os::unix::fs::symlink(d.join("save.csv"), fd.join("3")).unwrap();
        assert!(r.since(9).is_empty());
        let log = r.frames.join("game.exe_2026-12-30_23-25-25.csv");
        fs::write(&log, "os,cpu\nfps,frametime,cpu_load\n").unwrap();
        std::os::unix::fs::symlink(&log, fd.join("35")).unwrap();
        assert_eq!(r.since(9), [0]);
        let mut w = File::options().append(true).open(&log).unwrap();
        writeln!(w, "100,10.0,0,0,0,0,0,0,0,0,0,0\n50,20.0,0,0,0,0,0,0,0,0,0,0").unwrap();
        assert_eq!(r.since(9), [10_000_000, 30_000_000]);
        // with Steam's log as well, a frame counts once
        let mut s = File::options().create(true).append(true).open(r.steam_log(9)).unwrap();
        assert_eq!(r.since(9), [30_000_000]);
        writeln!(w, "100,10.0,0,0,0,0,0,0,0,0,0,0").unwrap();
        writeln!(s, "{LINE}10.0 ms").unwrap();
        assert_eq!(r.since(9), [40_000_000]);
        // MangoHud ends its log and starts another
        fs::remove_file(fd.join("35")).unwrap();
        let next = r.frames.join("game.exe_2026-12-30_23-40-00.csv");
        fs::write(&next, "os,cpu\n").unwrap();
        std::os::unix::fs::symlink(&next, fd.join("36")).unwrap();
        assert!(r.since(9).is_empty());
        writeln!(File::options().append(true).open(&next).unwrap(), "100,10.0,0,0,0,0,0,0,0,0,0,0").unwrap();
        assert_eq!(r.since(9), [50_000_000]);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn logs_are_cleared_up_and_only_those() {
        let d = scratch("sweep");
        let mut r = reader(&d);
        fs::create_dir_all(d.join("proc/5")).unwrap();
        fs::create_dir_all(d.join("proc/6")).unwrap();
        let text = format!("{LINE}10.0 ms\n").repeat(1000);
        for pid in [4, 5, 6] {
            fs::write(r.steam_log(pid), &text).unwrap();
        }
        fs::write(r.tmp.join("gameoverlayrenderer.notes.log"), "x").unwrap();
        fs::write(r.tmp.join("other.4.log"), "x").unwrap();
        // a link in /tmp is never followed
        fs::write(d.join("precious"), &text).unwrap();
        std::os::unix::fs::symlink(d.join("precious"), r.steam_log(8)).unwrap();
        assert!(r.since(8).is_empty());
        fs::write(r.frames.join("now.csv"), "x").unwrap();
        r.since(6);
        writeln!(File::options().append(true).open(r.steam_log(6)).unwrap(), "{LINE}5.0 ms").unwrap();
        r.sweep();
        assert!(!r.steam_log(4).exists(), "its program is gone");
        assert!(fs::metadata(r.steam_log(5)).unwrap().blocks() * 512 <= 2 * BLOCK, "nobody reads it");
        assert_eq!(r.since(6), [5_000_000], "the one being read is left to its reader");
        assert!(r.tmp.join("gameoverlayrenderer.notes.log").exists() && r.tmp.join("other.4.log").exists() && r.frames.join("now.csv").exists());
        assert_eq!(fs::read_to_string(d.join("precious")).unwrap(), text);
        // MangoHud's: one nobody reads is given back, one from days ago goes
        let days_ago = std::time::SystemTime::now() - Duration::from_secs(3 * 86400);
        let old = |path: &Path| {
            fs::write(path, &text).unwrap();
            File::options().write(true).open(path).unwrap().set_modified(days_ago).unwrap();
        };
        fs::write(r.frames.join("now.csv"), &text).unwrap();
        old(&r.frames.join("old.csv"));
        r.sweep();
        assert!(!r.frames.join("old.csv").exists() && fs::metadata(r.frames.join("now.csv")).unwrap().blocks() * 512 <= 2 * BLOCK);
        // and with a link in the folder's place nothing behind it is touched
        fs::remove_dir_all(&r.frames).unwrap();
        fs::create_dir(d.join("documents")).unwrap();
        old(&d.join("documents/taxes.csv"));
        std::os::unix::fs::symlink(d.join("documents"), &r.frames).unwrap();
        r.sweep();
        assert_eq!(fs::read_to_string(d.join("documents/taxes.csv")).unwrap(), text);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn heroics_flatpak_settings_keep_what_is_the_users() {
        let frames = Path::new("/home/alex/.var/app/x/cache/cinder-frames");
        let ours = "MANGOHUD=1\nMANGOHUD_CONFIG=read_cfg,no_display=0,alpha=0,output_folder=/home/alex/.var/app/x/cache/cinder-frames,autostart_log=1,log_interval=0,log_duration=0\n";
        for (before, after) in [
            ("", format!("[Environment]\n{ours}")),
            ("[Context]\nfilesystems=/games;\n", format!("[Context]\nfilesystems=/games;\n\n[Environment]\n{ours}")),
            ("[Environment]\nFOO=1\n\n[Context]\nshared=network;\n", format!("[Environment]\n{ours}FOO=1\n\n[Context]\nshared=network;\n")),
        ] {
            let with = with_ours(before, frames, false).unwrap();
            assert_eq!(with, after);
            assert!(has_ours(&with, frames) && !has_ours(before, frames));
            assert_eq!(without_ours(&with, frames).trim_end(), before.trim_end());
        }
        assert!(!with_ours("", frames, true).unwrap().contains("alpha=0"), "MangoHud was showing");
        assert_eq!(with_ours("[Environment]\nMANGOHUD=0\n", frames, false), None, "set by hand");
    }

    #[test]
    fn the_setup_is_whole_and_can_be_taken_back() {
        let d = scratch("setup");
        let p = Places { home: d.clone() };
        p.undo().unwrap();
        assert!(!p.set_up());
        p.allow().unwrap();
        assert!(p.set_up() && fs::read_to_string(p.environment()).unwrap().ends_with("\nSTEAM_OVERLAY_FRAME_TIME_LOGGING=1\n"));
        assert!(!p.overrides().exists(), "no Heroic, nothing of it");
        // Heroic comes later, with a runtime that MangoHud isn't there for
        let app = d.join(".local/share/flatpak/app").join(HEROIC).join("current/active");
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("metadata"), "[Application]\nname=x\nruntime=org.freedesktop.Platform/x86_64/26.08\n").unwrap();
        fs::create_dir_all(p.heroic()).unwrap();
        p.set_up_heroic().unwrap();
        assert!(p.frames().is_dir() && has_ours(&fs::read_to_string(p.overrides()).unwrap(), &p.frames()));
        assert_eq!(p.layer_missing().as_deref(), Some("flatpak install --user flathub org.freedesktop.Platform.VulkanLayer.MangoHud//26.08"));
        fs::create_dir_all(d.join(".local/share/flatpak/runtime").join(LAYER).join(std::env::consts::ARCH).join("26.08")).unwrap();
        assert_eq!(p.layer_missing(), None);
        // taken out by hand: not put back, until it is set up anew
        fs::remove_file(p.overrides()).unwrap();
        p.set_up_heroic().unwrap();
        assert!(!p.overrides().exists());
        p.undo().unwrap();
        // MangoHud was showing in Heroic, or is set for every Flatpak
        fs::create_dir_all(p.heroic().join("config/heroic")).unwrap();
        fs::write(p.heroic().join("config/heroic/config.json"), r#"{"defaultSettings":{"showMangohud":true}}"#).unwrap();
        p.allow().unwrap();
        assert!(!fs::read_to_string(p.overrides()).unwrap().contains("alpha=0"));
        p.undo().unwrap();
        let global = p.overrides().with_file_name("global");
        fs::write(&global, "[Environment]\nMANGOHUD=1\n").unwrap();
        p.allow().unwrap();
        assert!(p.set_up() && !p.overrides().exists());
        fs::remove_file(global).unwrap();
        p.allow().unwrap();
        // settings that can't be read: said, and the rest is taken back all the same
        fs::write(p.overrides(), [0xff, 0xfe]).unwrap();
        assert!(p.undo().is_err() && !p.set_up());
        fs::remove_file(p.overrides()).unwrap();
        p.undo().unwrap();
        assert!(!p.set_up() && !p.overrides().exists() && !p.frames().exists() && p.heroic().exists());
        fs::remove_dir_all(&d).unwrap();
    }
}
