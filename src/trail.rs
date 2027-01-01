//! The sensor log: one line a minute with the main readings, kept for a week (`settings::trail_dir`), so that a crash or
//! a hardware error can be shown with what the PC was doing before it. A line is about 250 bytes and is added without
//! waiting for the disk, by a thread of its own: what a crash can take with it is the last minute or two. It holds
//! readings only: no program, no game, no name.

use crate::sampler::{Control, Sample, m};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{Sender, channel};

const DAYS: i64 = 7;
/// A day's file is about 350 KB: one this big isn't added to, and one twice this isn't read.
const MAX_FILE: u64 = 1 << 20;

/// One minute. A reading that wasn't there is left out of the line, never 0.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    /// The minute's start (unix seconds), and how many samples it is made of.
    pub t: u64,
    pub n: u32,
    /// When the PC had been started, by its clock in this minute (unix seconds): which side of a restart this is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boot: Option<u64>,
    /// Average and highest, by the names in `KEYS`.
    #[serde(flatten)]
    pub v: std::collections::BTreeMap<String, [f32; 2]>,
    /// The highest core voltage the processor asked for, mV.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub core_mv: Option<f32>,
    /// What held the processor and the graphics card back at some point (`sampler::why` bits).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<[u8; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battery: Option<bool>,
    /// The stress test or drive benchmark of Cinder's that was running.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    /// Cinder was closed in this minute: that nothing follows says nothing about the PC.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

/// The readings of a line and where a sample has them.
pub const KEYS: [(&str, usize); 10] = [("cpu_c", m::CPU_TEMP), ("cpu_w", m::CPU_W), ("cpu_pct", m::CPU_USE), ("cpu_mhz", m::CPU_MHZ), ("gpu_c", m::GPU_EDGE), ("gpu_hot_c", m::GPU_HOT), ("gpu_w", m::GPU_W), ("gpu_pct", m::GPU_USE), ("gpu_mhz", m::GPU_SCLK), ("ram_gb", m::RAM)];

/// The minute being put together, and the lines due.
#[derive(Default)]
pub struct Trail {
    /// The minute's number since 1970.
    minute: u64,
    n: u32,
    boot: Option<u64>,
    /// Sum, count and highest, in `KEYS` order.
    acc: [(f64, u32, f32); KEYS.len()],
    mv: f32,
    held: [u8; 2],
    can: bool,
    battery: Option<bool>,
    test: Option<&'static str>,
    lines: Vec<Line>,
    /// This run has had the old files removed.
    tidied: bool,
}

/// Lines on their way to the file.
pub struct Due {
    dir: PathBuf,
    lines: Vec<Line>,
    now: u64,
    /// Dropped once they are in it.
    done: Option<Sender<()>>,
}

impl Trail {
    /// Takes in a sample. Runs under the lock the window draws under: arithmetic, and the PC's uptime once a minute.
    pub fn feed(&mut self, s: &Sample) {
        self.feed_at(s, crate::tune::unix_now(), crate::activity::heavy());
    }

    fn feed_at(&mut self, s: &Sample, now: u64, test: Option<&'static str>) {
        if now / 60 != self.minute {
            self.finish(false);
            self.minute = now / 60;
            self.boot = now.checked_sub(crate::sys::uptime_s());
        }
        self.n += 1;
        for (acc, (_, i)) in self.acc.iter_mut().zip(KEYS) {
            let x = s.v[i];
            if x.is_finite() {
                *acc = (acc.0 + x as f64, acc.1 + 1, if acc.1 == 0 { x } else { acc.2.max(x) });
            }
        }
        self.mv = s.cores.iter().map(|c| c.mv).filter(|v| v.is_finite()).fold(self.mv, f32::max);
        let cpu = s.cpu_held().0;
        (self.held[0], self.held[1]) = (self.held[0] | cpu.now, self.held[1] | s.gpu_thr.now);
        self.can |= cpu.can | s.gpu_thr.can != 0;
        self.battery = s.on_battery.or(self.battery);
        self.test = test.or(self.test);
    }

    /// The minute so far becomes a line.
    fn finish(&mut self, closed: bool) {
        let next = Trail { lines: std::mem::take(&mut self.lines), tidied: self.tidied, minute: self.minute, ..Default::default() };
        let was = std::mem::replace(self, next);
        if was.n == 0 {
            return;
        }
        let round = |x: f32| (x * 10.0).round() / 10.0;
        let v = was.acc.iter().zip(KEYS).filter(|(a, _)| a.1 > 0).map(|(a, (key, _))| (key.to_string(), [round((a.0 / a.1 as f64) as f32), round(a.2)])).collect();
        self.lines.push(Line { t: was.minute * 60, n: was.n, boot: was.boot, v, core_mv: (was.mv > 0.0).then_some(was.mv.round()), held: was.can.then_some(was.held), battery: was.battery, test: was.test.map(String::from), closed });
        // (nobody took them: the window's tests)
        self.lines.drain(..self.lines.len().saturating_sub(60));
    }

    /// What is to be written now, once a minute; None while the log is switched off (`Control::trail`).
    pub fn due(&mut self, ctl: &Control) -> Option<Due> {
        if !ctl.trail.load(Relaxed) {
            *self = Trail { tidied: self.tidied, ..Default::default() };
        }
        // each run's first hand-over removes what is older than a week, also when the log is off now
        let tidy = !std::mem::replace(&mut self.tidied, true);
        (tidy || !self.lines.is_empty()).then(|| self.hand_over())
    }

    fn hand_over(&mut self) -> Due {
        Due { dir: crate::settings::trail_dir(), lines: std::mem::take(&mut self.lines), now: crate::tune::unix_now(), done: None }
    }

    /// Cinder is closing: the minute so far is written as well, marked as the last one.
    pub fn closing(&mut self) -> Option<Due> {
        self.finish(true);
        (!self.lines.is_empty()).then(|| self.hand_over())
    }
}

/// Writes what is `due`, on a thread of its own. Called without any lock held; never waits for the disk.
pub fn write(due: Due) {
    static WRITER: std::sync::OnceLock<Sender<Due>> = std::sync::OnceLock::new();
    let tx = WRITER.get_or_init(|| {
        let (tx, rx) = channel::<Due>();
        let run = move || {
            let mut failed = false;
            for due in rx {
                match save(&due) {
                    Ok(()) => failed = false,
                    // shortcut: a minute that can't be written is lost, keep them for the next try if full disks turn out to matter here
                    Err(e) if !std::mem::replace(&mut failed, true) => crate::diag::log(&format!("sensor log: couldn't be written: {e}")),
                    Err(_) => {}
                }
            }
        };
        // (without a thread the lines have nowhere to go: the log is a help, not worth making the sampler wait)
        let _ = std::thread::Builder::new().name("trail".into()).spawn(run);
        tx
    });
    let _ = tx.send(due);
}

/// As `write`, but back only once it is written (three seconds at most): nothing is written after the process ends.
pub fn write_and_wait(mut due: Due) {
    let (tx, rx) = channel();
    due.done = Some(tx);
    write(due);
    let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
}

fn day_name(day: i64) -> String {
    let (y, m, d) = crate::history::date_of(day);
    format!("trail-{y:04}-{m:02}-{d:02}.jsonl")
}

/// The day of one of the log's files (in UTC, as they are named); None for any other file.
fn day_of(name: &str) -> Option<i64> {
    let mut n = name.strip_prefix("trail-")?.strip_suffix(".jsonl")?.split('-').map(|p| p.parse::<u32>().ok());
    let (y, m, d) = (n.next()??, n.next()??, n.next()??);
    let day = crate::history::day_number(y, m, d);
    (day_name(day) == name).then_some(day)
}

fn save(due: &Due) -> std::io::Result<()> {
    let today = (due.now / 86400) as i64;
    let mut done = Ok(());
    for line in &due.lines {
        done = done.and(append(&due.dir.join(day_name((line.t / 86400) as i64)), line));
    }
    // a week of them. Files from days that haven't come (the clock ran ahead) go when there are too many
    let mut days: Vec<i64> = std::fs::read_dir(&due.dir).into_iter().flatten().flatten().filter_map(|e| day_of(&e.file_name().to_string_lossy())).collect();
    days.sort();
    let over = days.len().saturating_sub(DAYS as usize + 1);
    for (i, day) in days.iter().enumerate() {
        if *day <= today - DAYS || i < over {
            let _ = std::fs::remove_file(due.dir.join(day_name(*day)));
        }
    }
    done
}

fn append(path: &Path, line: &Line) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).read(true).open(path)?;
    let len = f.metadata()?.len();
    if len >= MAX_FILE {
        return Ok(());
    }
    let mut text = serde_json::to_string(line)? + "\n";
    // a crash can leave half a line: the next one starts on a line of its own
    let mut last = *b"\n";
    if len > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    if last != *b"\n" {
        text.insert(0, '\n');
    }
    f.write_all(text.as_bytes())?;
    f.sync_data() // (the minute before a crash is the one that matters, and it would still be in memory)
}

/// The log's files, oldest day first: for the test report.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<(i64, PathBuf)> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((day_of(&e.file_name().to_string_lossy())?, e.path()))).collect();
    all.sort();
    all.into_iter().map(|f| f.1).collect()
}

/// The saved minutes that began in `from..=to`, in order. Reads files: never on the window's thread. A damaged line is
/// passed over.
pub fn read(dir: &Path, from: u64, to: u64) -> Vec<Line> {
    let days = (from / 86400) as i64..=(to / 86400) as i64;
    let mut out = Vec::new();
    for path in files(dir).into_iter().filter(|p| p.file_name().and_then(|n| day_of(&n.to_string_lossy())).is_some_and(|d| days.contains(&d))) {
        if let Ok(Some(b)) = crate::settings::read_saved(&path, 2 * MAX_FILE) {
            out.extend(b.split(|c| *c == b'\n').filter_map(|l| serde_json::from_slice::<Line>(l).ok()).filter(|l| l.t >= from && l.t <= to));
        }
    }
    out.sort_by_key(|l| l.t);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::{Core, Throttle, why};

    const T: u64 = 1_800_000_000; // a whole minute

    fn sample(cpu_c: f32) -> Sample {
        let mut s = Sample { cores: vec![Core { mv: 1210.0, ..Default::default() }, Core { mv: f32::NAN, ..Default::default() }], gpu_thr: Throttle { can: why::POWER, now: 0 }, ..Default::default() };
        (s.v[m::CPU_TEMP], s.v[m::GPU_W]) = (cpu_c, 200.0);
        s
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("cinder-trail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_minute_is_one_line_with_what_was_there() {
        // (made-up samples)
        let mut t = Trail::default();
        for i in 0..60 {
            t.feed_at(&Sample { gpu_thr: Throttle { can: why::POWER, now: if i == 30 { why::POWER } else { 0 } }, on_battery: Some(true), ..sample(if i == 59 { 90.0 } else { 60.0 }) }, T + i, None);
        }
        assert!(t.lines.is_empty(), "the minute isn't over");
        t.feed_at(&sample(50.0), T + 60, None);
        let l = &t.lines[0];
        assert_eq!((l.t, l.n, l.v["cpu_c"], l.v["gpu_w"], l.core_mv, l.held, l.battery, l.closed), (T, 60, [60.5, 90.0], [200.0, 200.0], Some(1210.0), Some([0, why::POWER]), Some(true), false));
        // what wasn't read isn't in the line at all
        let json = serde_json::to_string(l).unwrap();
        assert!(!json.contains("ram_gb") && !json.contains("null") && !json.contains("test") && json.len() < 300, "{json}");
        assert_eq!(serde_json::from_str::<Line>(&json).unwrap(), *l);
        // a PC that reports nothing still says that Cinder ran
        let mut t = Trail::default();
        t.feed_at(&Sample::default(), T, None);
        t.finish(false);
        assert!(t.lines[0].boot.is_some_and(|b| b < T), "and when it was started");
        assert_eq!(serde_json::to_string(&Line { boot: None, ..t.lines[0].clone() }).unwrap(), format!(r#"{{"t":{T},"n":1}}"#));
        // a test that ran for part of the minute is noted
        let mut t = Trail::default();
        t.feed_at(&sample(50.0), T, Some("GPU stress test"));
        t.feed_at(&sample(50.0), T + 1, None);
        t.finish(false);
        assert_eq!(t.lines[0].test.as_deref(), Some("GPU stress test"));
        // the PC slept, and the clock was set back: each its own line, none made up in between
        let mut t = Trail::default();
        for at in [T, T + 3600, T + 7200, T + 60] {
            t.feed_at(&sample(50.0), at, None);
        }
        assert_eq!(t.lines.iter().map(|l| (l.t, l.n)).collect::<Vec<_>>(), [(T, 1), (T + 3600, 1), (T + 7200, 1)]);
    }

    #[test]
    fn switched_off_nothing_is_kept_and_closing_ends_the_minute() {
        let ctl = Control::new(1000, None, false);
        let mut t = Trail::default();
        t.feed_at(&sample(50.0), T, None);
        t.feed_at(&sample(50.0), T + 60, None);
        // off: the first hand-over only tidies, after it there is none, and the minute in the making is forgotten
        assert!(t.due(&ctl).is_some_and(|d| d.lines.is_empty()));
        t.feed_at(&sample(50.0), T + 120, None);
        assert!(t.due(&ctl).is_none() && t.closing().is_none());
        ctl.trail.store(true, Relaxed);
        t.feed_at(&sample(50.0), T + 180, None);
        assert!(t.due(&ctl).is_none(), "not a minute yet");
        t.feed_at(&sample(50.0), T + 240, None);
        assert_eq!(t.due(&ctl).unwrap().lines.len(), 1);
        t.feed_at(&sample(70.0), T + 241, None);
        let last = t.closing().unwrap().lines;
        assert!((last.len(), last[0].t, last[0].n, last[0].closed) == (1, T + 240, 2, true));
        assert!(t.closing().is_none());
    }

    #[test]
    fn a_week_is_kept_and_a_damaged_file_does_no_harm() {
        let d = folder("week");
        let line = |t: u64| Line { t, n: 60, ..Default::default() };
        let put = |t: u64| save(&Due { dir: d.clone(), lines: vec![line(t)], now: t, done: None }).unwrap();
        for day in 0..20 {
            put(T + day * 86400);
        }
        std::fs::write(d.join("notes.txt"), "the user's").unwrap();
        std::fs::write(d.join("trail-2026-13-40.jsonl"), "not a day").unwrap();
        put(T + 20 * 86400);
        assert_eq!(files(&d).len(), 7);
        assert!(d.join("notes.txt").exists() && d.join("trail-2026-13-40.jsonl").exists(), "only its own files are removed");
        // the PC lost power in the middle of a line
        let now = T + 20 * 86400;
        let path = d.join(day_name((now / 86400) as i64));
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"t\":18\xff").unwrap();
        put(now + 60);
        assert_eq!(read(&d, now - 60, now + 600).iter().map(|l| l.t).collect::<Vec<_>>(), [now, now + 60]);
        // across midnight, and nothing outside what was asked
        assert_eq!(read(&d, now - 86400, now).len(), 2);
        assert!(read(&d.join("missing"), 0, u64::MAX / 2).is_empty());
        // a file that is full takes no more
        std::fs::write(&path, vec![b'\n'; MAX_FILE as usize]).unwrap();
        put(now + 120);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_FILE);
        // a clock years ahead leaves files that go in the end, whatever it says later
        for day in 0..12 {
            save(&Due { dir: d.clone(), lines: vec![line(T + (4000 + day) * 86400)], now: T + 20 * 86400, done: None }).unwrap();
        }
        assert!(files(&d).len() <= 8);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_writer_puts_it_in_the_folder_before_closing() {
        let d = folder("close");
        write_and_wait(Due { dir: d.clone(), lines: vec![Line { t: T, n: 3, closed: true, ..Default::default() }], now: T, done: None });
        assert!(read(&d, T, T)[0].closed);
        // a folder that can't be made: no panic, and the next minute is tried again
        std::fs::write(d.join("file"), "").unwrap();
        write_and_wait(Due { dir: d.join("file"), lines: vec![Line::default()], now: T, done: None });
        write_and_wait(Due { dir: d.clone(), lines: vec![Line { t: T + 60, ..Default::default() }], now: T, done: None });
        assert_eq!(read(&d, T, T + 60).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
