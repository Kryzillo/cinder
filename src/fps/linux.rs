//! Linux: frame times of Steam's games, with nothing added to a game.
//!
//! Steam's overlay is in every game Steam starts. With `STEAM_OVERLAY_FRAME_TIME_LOGGING` set it writes each frame's
//! time to /tmp/gameoverlayrenderer.<process id>.log. Valve doesn't document that: should an update drop it, sessions
//! say "FPS not recorded" again. Games of other launchers have no such overlay, and counting theirs would take a
//! program loaded into the game (MangoHud), which Cinder doesn't do.
//!
//! It needs the user's go-ahead once (`allow`), for `undo` to take back: a file in environment.d, which the next start
//! of the desktop session hands to Steam.
//!
//! The logs would grow by some 40 MB an hour, in memory (/tmp): what was read is given back while the game still
//! writes, and a log whose game is gone is deleted.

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
/// The most read of a log in one look; the rest waits for the next.
const MAX_READ: u64 = 8 << 20;
const BLOCK: u64 = 4096;

/// Where the pieces are; the tests use a made-up home.
/// shortcut: systemd's usual folder, not a moved $XDG_CONFIG_HOME, which a shell profile sets too late for systemd;
/// follow it if a tester has it set for the whole session.
struct Places {
    home: PathBuf,
}

fn places() -> Option<Places> {
    Some(crate::settings::home()).filter(|h| h.is_absolute()).map(|home| Places { home })
}

impl Places {
    fn environment(&self) -> PathBuf {
        self.home.join(".config/environment.d/60-cinder-fps.conf")
    }

    fn set_up(&self) -> bool {
        self.environment().is_file()
    }

    fn allow(&self) -> io::Result<()> {
        crate::settings::save_atomic(&self.environment(), format!("# Written by Cinder: Steam's overlay notes each frame's time, for the frame rates in game sessions.\n# Settings > Frame rates in game sessions, switched off, removes this file.\n{VAR}=1\n").as_bytes())
    }

    fn undo(&self) -> io::Result<()> {
        fs::remove_file(self.environment()).or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    }
}

/// The one-time setup, asked for by the user.
pub fn allow() -> Result<(), String> {
    let p = places().ok_or("Cinder couldn't find your home folder.")?;
    let done = p.allow();
    check();
    done.map_err(|e| format!("Couldn't set up FPS: {e}"))
}

/// Takes back what `allow` set up.
pub fn undo() -> Result<(), String> {
    let done = places().map_or(Ok(()), |p| p.undo());
    check();
    done.map_err(|e| format!("Couldn't undo the FPS setup: {e}"))
}

/// Brings `STATE` up to date.
pub fn check() {
    let Some(p) = places() else { return };
    if !p.set_up() {
        return STATE.store(NOT_SET_UP, Relaxed);
    }
    WAS_SET_UP.store(true, Relaxed);
    // Cinder and Steam get their environment from the same place: without it here, Steam hasn't got it either
    STATE.store(if std::env::var_os(VAR).is_some() { RUNNING } else { 0 }, Relaxed);
}

/// The setup was there in this run: the logs are its doing, not of someone who asked Steam for them.
static WAS_SET_UP: AtomicBool = AtomicBool::new(false);

/// A log that is being written, read from where the last look ended.
struct Tail {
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
        let mut t = Tail { file, at: m.len(), freed: 0, part: Vec::new() };
        t.free();
        Some(t)
    }

    /// The frame times in ms added since the last look.
    fn read(&mut self) -> Vec<f64> {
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
        String::from_utf8_lossy(&lines).lines().filter_map(steam_frame).filter(|ms| *ms > 0.0 && *ms < 1e7).collect()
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

#[derive(Default)]
struct Program {
    log: Option<Tail>,
    /// The frame times so far, added up (ns): this program's frame stamps.
    clock: i64,
    asked: Option<Instant>,
}

struct Reader {
    tmp: PathBuf,
    proc: PathBuf,
    uid: u32,
    programs: BTreeMap<u32, Program>,
}

impl Reader {
    fn steam_log(&self, pid: u32) -> PathBuf {
        self.tmp.join(format!("gameoverlayrenderer.{pid}.log"))
    }

    /// The stamps (ns) of the frames since the last look. The first look only says where the log stands.
    fn since(&mut self, pid: u32) -> Vec<i64> {
        let mut p = self.programs.remove(&pid).unwrap_or_default();
        p.asked = Some(Instant::now());
        let mut out = Vec::new();
        if p.log.is_none() {
            p.log = Tail::open(&self.steam_log(pid), self.uid);
            out.extend(p.log.is_some().then_some(p.clock));
        }
        for ms in p.log.as_mut().map(Tail::read).unwrap_or_default() {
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
        for path in fs::read_dir(&self.tmp).into_iter().flatten().flatten().map(|e| e.path()) {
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
    }
}

static READER: Mutex<Option<(Reader, Option<Instant>)>> = Mutex::new(None);

fn with_reader<T>(f: impl FnOnce(&mut Reader, &mut Option<Instant>) -> T) -> Option<T> {
    let mut g = READER.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        *g = Some((Reader { tmp: sys("/tmp"), proc: sys("/proc"), uid: crate::tune::my_uid(), programs: BTreeMap::new() }, None));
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
        for sub in ["tmp", "proc"] {
            fs::create_dir_all(d.join(sub)).unwrap();
        }
        Reader { tmp: d.join("tmp"), proc: d.join("proc"), uid: crate::tune::my_uid(), programs: BTreeMap::new() }
    }

    const LINE: &str = "Thu Dec 31 04:22:53 2026 UTC - Frame time: ";

    /// A running program's frames for ten seconds, by hand: `CINDER_FPS_PID=… --ignored --nocapture a_running_programs`.
    #[test]
    #[ignore = "reads the log of a program running on the PC"]
    fn a_running_programs_frames() {
        let pid = std::env::var("CINDER_FPS_PID").unwrap().parse().unwrap();
        let mut r = Reader { tmp: "/tmp".into(), proc: "/proc".into(), uid: crate::tune::my_uid(), programs: BTreeMap::new() };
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
        r.since(6);
        writeln!(File::options().append(true).open(r.steam_log(6)).unwrap(), "{LINE}5.0 ms").unwrap();
        r.sweep();
        assert!(!r.steam_log(4).exists(), "its program is gone");
        assert!(fs::metadata(r.steam_log(5)).unwrap().blocks() * 512 <= 2 * BLOCK, "nobody reads it");
        assert_eq!(r.since(6), [5_000_000], "the one being read is left to its reader");
        assert!(r.tmp.join("gameoverlayrenderer.notes.log").exists() && r.tmp.join("other.4.log").exists());
        assert_eq!(fs::read_to_string(d.join("precious")).unwrap(), text);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_setup_is_whole_and_can_be_taken_back() {
        let d = scratch("setup");
        let p = Places { home: d.clone() };
        p.undo().unwrap();
        assert!(!p.set_up());
        p.allow().unwrap();
        assert!(p.set_up() && fs::read_to_string(p.environment()).unwrap().ends_with("\nSTEAM_OVERLAY_FRAME_TIME_LOGGING=1\n"));
        p.undo().unwrap();
        assert!(!p.set_up());
        fs::remove_dir_all(&d).unwrap();
    }
}
