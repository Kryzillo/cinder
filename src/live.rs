//! End-to-end checks on a real Linux PC, run by hand: the sampler's own loop, what it saves, what a pass costs and
//! what a support report gives away. Every test here is `#[ignore]`d. They read this PC's real drives, programs and
//! game library and write nothing outside the tests' own home, so point TMPDIR at a throwaway folder and run one test
//! per process (they share the writers' threads and the detector's state):
//!   CINDER_LIVE_HOME=/home/you TMPDIR=$(mktemp -d) cinder-<hash> --ignored --nocapture --exact live::<name>
//! They print counts and figures only: never a drive's identifier, a game's or a program's name, or a path.

use crate::app::App;
use crate::sampler::{Control, Disk, Feeder, LOCK_HELD_NS};
use crate::storage::{self, Acc, Rec};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

/// The real home folder whose launchers are read (`CINDER_LIVE_HOME`); the tests' own home is a throwaway one.
pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("CINDER_LIVE_HOME").expect("set CINDER_LIVE_HOME to the home folder whose game library is read"))
}

fn env_num(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn unix_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()
}

/// The window's own set-up without a window (`App::build` with its threads left out), the real game library, and the
/// sampler's `Feeder` as `sampler::spawn` makes and drives it.
pub struct Rig {
    pub app: App,
    feeder: Feeder,
}

impl Rig {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    /// `set` changes what Settings handed over before the sampler is made, as a user's saved choice would.
    pub fn with(set: impl FnOnce(&Control)) -> Self {
        let app = App::build(&egui::Context::default(), false, None);
        set(&app.ctl);
        crate::games::tests::live_spawn(&app.lib, &home());
        let feeder = Feeder::new(&app.shared, &app.ctl);
        Rig { app, feeder }
    }

    /// One pass with the window on screen (hidden with CINDER_HIDDEN set, as when it is minimized); gives
    /// how long it took.
    pub fn sample(&mut self) -> Duration {
        let t0 = Instant::now();
        if std::env::var_os("CINDER_HIDDEN").is_none() {
            self.app.ctl.seen();
        }
        self.feeder.tick(&self.app.shared, &self.app.ctl);
        t0.elapsed()
    }

    /// The rest of the sampler's interval after a pass that took `took`.
    pub fn rest(&self, took: Duration) {
        std::thread::sleep(Duration::from_millis(self.app.ctl.interval_ms.load(Relaxed).clamp(250, 5000)).saturating_sub(took));
    }

    /// One turn of `sampler::spawn`'s loop.
    pub fn tick(&mut self) {
        let took = self.sample();
        self.rest(took);
    }

    pub fn disks(&self) -> Vec<Disk> {
        self.app.shared.lock().unwrap().info.disks.clone()
    }
}

/// What tells this PC's drives apart, read only to be searched for: serial numbers and world-wide names as the
/// kernel and udev have them. Never printed.
pub fn serials() -> Vec<String> {
    let rd = |p: PathBuf| std::fs::read_to_string(p).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut out = BTreeSet::new();
    for dir in std::fs::read_dir("/sys/block").into_iter().flatten().flatten().map(|e| e.path()) {
        let wwid = rd(dir.join("wwid"));
        // "eui.0123…", "naa.…", or "nvme.<vendor>-<serial in hex>-<model in hex>-<namespace>"
        out.extend(wwid.split(['.', '-']).skip(1).map(String::from));
        out.extend([wwid, rd(dir.join("device/serial")), rd(dir.join("device/wwid"))]);
        let udev = rd(Path::new("/run/udev/data").join(format!("b{}", rd(dir.join("dev")))));
        out.extend(udev.lines().filter_map(|l| ["E:ID_SERIAL_SHORT=", "E:ID_SERIAL=", "E:ID_WWN="].iter().find_map(|k| l.strip_prefix(k))).map(String::from));
    }
    // (a namespace number or a vendor id is no identifier)
    out.into_iter().filter(|s| s.len() >= 8).collect()
}

/// Whether `text` holds `word`, whatever the letters' case.
pub fn holds(text: &str, word: &str) -> bool {
    !word.is_empty() && text.to_lowercase().contains(&word.to_lowercase())
}

/// Whether `text` holds `name` as a word of its own, in its own case: for names that are also parts of other words.
fn names(text: &str, name: &str) -> bool {
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(name).any(|(at, _)| edge(text[..at].chars().next_back()) && edge(text[at + name.len()..].chars().next()))
}

/// A drive's stat line as the kernel has it now: this file's own reading, to hold Cinder's against.
pub fn stat(name: &str) -> Vec<u64> {
    std::fs::read_to_string(format!("/sys/block/{name}/stat")).unwrap().split_whitespace().map(|x| x.parse().unwrap()).collect()
}

/// A known read load: `blocks` reads of 4 KiB from the start of `file`, past the system's cache, by a `dd` of its
/// own. Reads only; ended when dropped.
pub struct Load(std::process::Child);

impl Load {
    pub fn start(file: &Path, blocks: u64) -> Self {
        assert!(std::fs::metadata(file).unwrap().len() >= blocks * 4096, "the file is too small for the load");
        let dd = std::process::Command::new("dd").arg(format!("if={}", file.display())).args(["of=/dev/null", "bs=4k", "iflag=direct", "status=none"]).arg(format!("count={blocks}")).spawn();
        Load(dd.expect("dd"))
    }

    pub fn done(&mut self) -> bool {
        self.0.try_wait().unwrap().inspect(|s| assert!(s.success(), "dd failed")).is_some()
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn total(points: &[Option<Acc>]) -> Acc {
    let mut all = Acc::default();
    points.iter().flatten().for_each(|p| all.add(p));
    all
}

/// The saved months' files: how many, and their size together.
fn saved_files(dir: &Path) -> (usize, u64) {
    let sizes: Vec<u64> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).collect();
    (sizes.len(), sizes.iter().sum())
}

/// What Cinder counts for every drive over CINDER_SECS seconds (default 20), printed beside the kernel's counters at
/// the first and the last sample, for a script to hold against its own reading of /sys/block/*/stat over the same
/// seconds (and to run a load in between). One line per drive, by its kernel name.
#[test]
#[ignore = "samples this PC's real drives"]
fn drive_activity_over_a_window() {
    let secs = env_num("CINDER_SECS", 20) as i64;
    let mut rig = Rig::new();
    let raw = |rig: &Rig| -> Vec<[Option<u64>; 2]> { rig.app.shared.lock().unwrap().now.disk_stat.iter().map(|s| [s.read_bytes, s.write_bytes]).collect() };
    // the first sample only says where the counters stand: the window starts with it
    let took = rig.sample();
    let (first_ms, first) = (unix_ms(), raw(&rig));
    rig.rest(took);
    for _ in 1..secs {
        rig.tick();
    }
    rig.sample();
    let (last_ms, last) = (unix_ms(), raw(&rig));
    println!("WINDOW {first_ms} {last_ms}");
    let g = rig.app.shared.lock().unwrap();
    let now = (last_ms / 1000) as i64;
    // the Activity tab's own source for the last hour, as one point
    let series = g.storage.recent(now - secs - 30, now + 2, secs + 32);
    for (i, d) in g.info.disks.iter().enumerate() {
        let t = total(&series.drives.iter().find(|s| s.key == d.key).expect("every drive is watched").points);
        let opt = |x: Option<f64>| x.map_or("none".to_string(), |x| format!("{x:.3}"));
        let raw = |r: &[Option<u64>; 2]| format!("{} {}", r[0].map_or(-1, |x| x as i64), r[1].map_or(-1, |x| x as i64));
        println!("DRIVE {} raw {} {} secs {:.3} bytes {} {} ops {} {} ms {} {} avg_ms {} {} untimed {} {} busy_s {}", d.name, raw(&first[i]), raw(&last[i]), t.secs, t.bytes[0], t.bytes[1], opt(t.ops[0]), opt(t.ops[1]), opt(t.lat_ms[0]), opt(t.lat_ms[1]), opt(t.latency(0).map(f64::from)), opt(t.latency(1).map(f64::from)), t.untimed(0), t.untimed(1), opt(t.busy_s));
        // what the page adds up is what the kernel's counters moved between the two samples, to the byte
        if let ([Some(r0), Some(w0)], [Some(r1), Some(w1)]) = (first[i], last[i]) {
            assert_eq!(t.bytes, [r1 - r0, w1 - w0], "{}: the last hour's total against the drive's own counters", d.name);
        }
        // a drive that did nothing reads as no activity, and its response time as not there at all: never 0 ms
        for w in 0..2 {
            assert_eq!(t.latency(w).is_none(), t.ops[w].is_none_or(|n| n == 0.0), "{}: a response time exactly when operations ran", d.name);
            assert!(t.latency(w).is_none_or(|ms| ms > 0.0), "{}: no response time of 0 ms", d.name);
        }
    }
}

/// With recording switched off (Settings → keep drive activity: don't record), a load that would fill the history
/// leaves no file behind, also across a minute's end and through the closing path; the last hour in memory still
/// has it. Needs CINDER_READ_FILE: a large file on a real drive, which is only read.
#[test]
#[ignore = "reads a large file of this PC for a minute"]
fn nothing_is_saved_while_recording_is_off() {
    let file = PathBuf::from(std::env::var_os("CINDER_READ_FILE").expect("set CINDER_READ_FILE to a large file on a real drive (it is only read)"));
    let dir = crate::settings::storage_dir();
    assert!(!dir.exists(), "run this in a fresh throwaway TMPDIR");
    let mut rig = Rig::with(|ctl| ctl.storage_days.store(0, Relaxed));
    (0..3).for_each(|_| rig.tick());
    let name = crate::sys::gameprocs::drive_of(&file).expect("the file is on one local drive");
    let key = rig.disks().iter().find(|d| d.name == name).expect("that drive is listed").key.clone();
    let from = crate::tune::unix_now() as i64;
    let mut load = Load::start(&file, env_num("CINDER_READ_BLOCKS", 150_000));
    // past the load's end and a minute's end, which is when a recording would hand over its first lines
    let began = Instant::now();
    while !(load.done() && crate::tune::unix_now() as i64 / 60 > from / 60 && began.elapsed() > Duration::from_secs(12)) {
        assert!(began.elapsed() < Duration::from_secs(180), "the read load never ended");
        rig.tick();
    }
    {
        let g = rig.app.shared.lock().unwrap();
        assert!(!g.storage.recording() && !g.storage.recording_programs() && g.storage.programs().is_none() && g.storage.error().is_none());
        assert!(g.storage.unsaved().iter().all(|r| matches!(r, Rec::Drive { .. })), "nothing waits to be saved");
        let now = crate::tune::unix_now() as i64;
        let read = total(&g.storage.recent(from - 5, now + 2, now + 7 - from).drives.iter().find(|s| s.key == key).unwrap().points).bytes[0];
        println!("in memory: {} MiB read from the load's drive in {} s; saved: {:?} files", read >> 20, began.elapsed().as_secs(), saved_files(&dir));
        assert!(read >= env_num("CINDER_READ_BLOCKS", 150_000) * 4096, "the last hour in memory has the load all the same");
    }
    rig.app.closing();
    std::thread::sleep(Duration::from_secs(1));
    assert!(!dir.exists(), "nothing was written, not even the folder");
}

/// The real sampler loop with the settings a new user has (drive activity kept 90 days, programs too), at its real
/// pace for 70 s and more while a known load reads a drive, then the window's closing path: the month's file holds
/// what the kernel counted, a line per drive and busy minute, and the Activity tab's sources give it back. Needs
/// CINDER_READ_FILE: a large file on a real drive, which is only read.
#[test]
#[ignore = "reads a large file of this PC for a minute or two"]
fn the_sampler_loop_saves_drive_activity() {
    let file = PathBuf::from(std::env::var_os("CINDER_READ_FILE").expect("set CINDER_READ_FILE to a large file on a real drive (it is only read)"));
    let blocks = env_num("CINDER_READ_BLOCKS", 600_000);
    let known = blocks * 4096;
    let dir = crate::settings::storage_dir();
    let before_files = saved_files(&dir);
    let mut rig = Rig::new();
    assert_eq!((rig.app.ctl.storage_days.load(Relaxed), rig.app.ctl.storage_procs.load(Relaxed)), (90, true), "the settings a new user has");
    // this file's own readings of the kernel's counters: just before and just after the sample Cinder counts from,
    // and the same around the last. Cinder reads somewhere inside each of those passes, so what it counted lies
    // between what the counters moved from after the first to before the last and from before the first to after
    // the last (a busy drive moves in between: the system's own writes come in bursts).
    let disks = rig.disks();
    let read_all = || -> Vec<Vec<u64>> { disks.iter().map(|d| stat(&d.name)).collect() };
    let outer = read_all();
    let took = rig.sample();
    let inner = read_all();
    rig.rest(took);
    (0..2).for_each(|_| rig.tick());
    let name = crate::sys::gameprocs::drive_of(&file).expect("the file is on one local drive");
    let at = disks.iter().position(|d| d.name == name).expect("that drive is listed");
    let key = disks[at].key.clone();
    assert!(disks.iter().all(|d| !d.key.is_empty()) && disks.iter().map(|d| &d.key).collect::<BTreeSet<_>>().len() == disks.len(), "every drive has a key of its own");

    let from = crate::tune::unix_now() as i64;
    let mut load = Load::start(&file, blocks);
    let (began, mut ended, mut last, mut mine) = (Instant::now(), None::<Instant>, stat(&name)[2], BTreeMap::<i64, u64>::new());
    let (mut live_passes, mut live_most) = (0, 0u64);
    loop {
        let took = rig.sample();
        let sectors = stat(&name)[2];
        *mine.entry(crate::tune::unix_now() as i64 / 60 * 60).or_default() += (sectors - last) * 512;
        last = sectors;
        rig.rest(took);
        if ended.is_none() && load.done() {
            ended = Some(Instant::now());
        }
        // the Activity tab's "programs right now": the last 5 s pass
        if let Some(dd) = rig.app.shared.lock().unwrap().storage.programs().and_then(|p| p.list.iter().find(|p| p.name == "dd").cloned()) {
            (live_passes, live_most) = (live_passes + 1, live_most.max(dd.bytes[0]));
        }
        if began.elapsed() >= Duration::from_secs(70) && ended.is_some_and(|e| e.elapsed() >= Duration::from_secs(12)) {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(300), "the read load never ended");
    }
    let grown = |now: Vec<Vec<u64>>, was: &[Vec<u64>]| -> Vec<Vec<u64>> { now.iter().zip(was).map(|(n, w)| n.iter().zip(w).map(|(n, w)| n - w).collect()).collect() };
    let inner = grown(read_all(), &inner);
    rig.sample();
    let outer = grown(read_all(), &outer);
    let (to, ran) = (crate::tune::unix_now() as i64 + 1, began.elapsed().as_secs_f64());
    let memory = total(&rig.app.shared.lock().unwrap().storage.recent(from - 5, to, to + 5 - from).drives.iter().find(|s| s.key == key).unwrap().points);

    rig.app.closing();

    // the file itself: this month's, a version line first, every line readable
    let files: Vec<PathBuf> = std::fs::read_dir(&dir).expect("the storage folder").flatten().map(|e| e.path()).collect();
    assert!(!files.is_empty() && files.iter().all(|f| f.file_name().unwrap().to_string_lossy().starts_with("storage-") && f.extension().is_some_and(|x| x == "jsonl")), "only month files in the folder");
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        assert!(text.starts_with("[\"v\",1]\n") && text.ends_with('\n'), "a version line, and whole lines");
        assert!(text.lines().filter(|l| !l.is_empty()).all(|l| serde_json::from_str::<Vec<serde_json::Value>>(l).is_ok()), "every line is a list");
    }
    let loaded = storage::load(&dir, from - 8, to).unwrap();
    assert_eq!((loaded.damaged, loaded.newer), (0, false));
    let by_key = |k: &str| disks.iter().position(|d| d.key == k).unwrap_or_else(|| panic!("a line names a drive this PC doesn't have"));
    // (an earlier run in the same home may have left lines for the same minute and the same ten minutes: a minute's
    // lines are added up as the graphs do, and never cover more than the minute; the ten minutes' don't overlap)
    let (mut minutes, mut temps, mut index, mut programs, mut slow) = (BTreeMap::<(usize, i64), Acc>::new(), BTreeMap::<(usize, i64), Vec<(u32, u32)>>::new(), vec![0; disks.len()], Vec::new(), 0);
    for r in &loaded.recs {
        match r {
            Rec::Io { t, span, key, acc } => {
                assert!(t % 60 == 0 && *span == 60 && acc.secs > 0.0 && acc.active(), "a minute on its mark, with activity: {r:?}");
                let minute = minutes.entry((by_key(key), *t)).or_default();
                minute.add(acc);
                assert!(minute.secs <= 61.5, "a drive's minute is at most a minute long");
            }
            Rec::Temp { t, key, from: a, to: b, temp } => {
                assert!(t % 600 == 0 && a < b && *b <= 600, "{r:?}");
                // every drive of this PC has a sensor
                assert!(temp.is_some_and(|[min, avg, max]| 5.0 < min && min <= avg && avg <= max && max < 100.0), "{r:?}");
                let stretches = temps.entry((by_key(key), *t)).or_default();
                assert!(stretches.iter().all(|(x, y)| b <= x || y <= a), "a drive's ten minutes aren't covered twice");
                stretches.push((*a, *b));
            }
            Rec::Drive { key, model, kind, size_gb, .. } => {
                let d = &disks[by_key(key)];
                assert!(*model == d.model && *kind == d.kind && (size_gb - d.size_gb).abs() < 0.1, "the index line describes the drive");
                index[by_key(key)] += 1;
            }
            Rec::Prog { t, name, bytes } => {
                assert!(t % 60 == 0 && *bytes != [0, 0]);
                programs.push((*t, name == "dd", *bytes));
            }
            Rec::Slow(_) => slow += 1,
        }
    }
    println!("{:.0} s, {} drives; saved: {} minute lines, {} temperature lines, {} program lines, {} slow periods, {:?} files and bytes (before the run: {:?})", ran, disks.len(), minutes.len(), temps.len(), programs.len(), slow, saved_files(&dir), before_files);
    for (d, disk) in disks.iter().enumerate() {
        // watched the whole time, busy or not: its ten minutes are there, with its index line once
        assert!(temps.keys().any(|(i, _)| *i == d) && index[d] >= 1, "{}: a temperature line and an index line", disk.name);
        let saved = minutes.iter().filter(|((i, _), _)| *i == d).fold(Acc::default(), |mut all, (_, a)| {
            all.add(a);
            all
        });
        let lines = minutes.keys().filter(|(i, _)| *i == d).count();
        // the kernel's stat line: reads, sectors read and ms reading are its 1st, 3rd and 4th numbers; writes its 5th, 7th, 8th
        let kernel = |field: usize, unit: u64| (inner[d][field] * unit, outer[d][field] * unit);
        let (reads, writes, read, written, read_ms, write_ms) = (kernel(0, 1), kernel(4, 1), kernel(2, 512), kernel(6, 512), kernel(3, 1), kernel(7, 1));
        println!("{}: {lines} minute lines; read {} (kernel {read:?}) bytes in {:.0} (kernel {reads:?}) operations taking {:.0} (kernel {read_ms:?}) ms; written {} (kernel {written:?}) bytes in {:.0} (kernel {writes:?}) operations taking {:.0} (kernel {write_ms:?}) ms", disk.name, saved.bytes[0], saved.ops[0].unwrap_or(-1.0), saved.lat_ms[0].unwrap_or(-1.0), saved.bytes[1], saved.ops[1].unwrap_or(-1.0), saved.lat_ms[1].unwrap_or(-1.0));
        // bytes to the byte; operations and their time are saved rounded, each minute's line on its own
        let within = |x: f64, (lo, hi): (u64, u64), slack: f64| lo as f64 - slack <= x && x <= hi as f64 + slack;
        let rounding = lines as f64;
        assert!(within(saved.bytes[0] as f64, read, 0.0) && within(saved.bytes[1] as f64, written, 0.0), "{}: bytes", disk.name);
        assert!(within(saved.ops[0].unwrap_or(0.0), reads, rounding) && within(saved.ops[1].unwrap_or(0.0), writes, rounding), "{}: operations", disk.name);
        assert!(within(saved.lat_ms[0].unwrap_or(0.0), read_ms, rounding) && within(saved.lat_ms[1].unwrap_or(0.0), write_ms, rounding), "{}: time taken", disk.name);
        if reads.1 + writes.1 == 0 {
            assert!(lines == 0, "{}: an idle drive has no minute lines", disk.name);
        }
        assert!(lines as f64 <= ran / 60.0 + 2.0, "{}: no more lines than minutes", disk.name);
    }
    // the load's drive: everything the load read is there, minute by minute
    let saved: u64 = minutes.iter().filter(|((i, _), _)| *i == at).map(|(_, a)| a.bytes[0]).sum();
    assert!(saved >= known && memory.bytes[0] >= known, "the load read {known} bytes: saved {saved}, in memory {}", memory.bytes[0]);
    for (minute, bytes) in &mine {
        let line = minutes.get(&(at, *minute)).map_or(0, |a| a.bytes[0]);
        println!("  minute {}: saved {line}, kernel {bytes}", (minute - from / 60 * 60) / 60);
        assert!((line as f64 - *bytes as f64).abs() <= (*bytes as f64 * 0.05).max(64e6), "the minute's line holds what the kernel counted in it");
    }
    let lat = minutes.iter().filter(|((i, _), _)| *i == at).filter_map(|(_, a)| a.latency(0)).fold(0f32, f32::max);
    assert!(lat > 0.0 && lat < 50.0, "a sane response time for 4 KiB reads: {lat} ms");

    // the busiest programs: the load's is named for the minutes it read in, with most of what it read (its last
    // seconds before it ended are never seen: procio.rs says so)
    let dd: u64 = programs.iter().filter(|p| p.1).map(|p| p.2[0]).sum();
    println!("the load's program: seen in {live_passes} live passes (most {live_most} bytes in one), saved {dd} of {known} bytes");
    assert!(live_passes > 0 && live_most > 0, "the live list held the load's program");
    assert!(dd >= known / 2 && dd <= known + known / 100, "the saved minutes hold the load's program");
    let per_minute = programs.iter().fold(BTreeMap::<i64, usize>::new(), |mut m, p| {
        *m.entry(p.0).or_default() += 1;
        m
    });
    assert!(per_minute.values().all(|n| *n <= 3), "three programs a minute at most");

    // what the Activity tab draws a saved range from, and the Health page's temperature history
    let series = storage::series(&loaded.recs, from / 60 * 60, to, 60);
    let drawn = total(&series.drives.iter().find(|s| s.key == key).expect("the load's drive is in the series").points);
    assert!((drawn.bytes[0] as i64 - saved as i64).abs() <= 1000, "the series adds up to the lines: {} against {saved}", drawn.bytes[0]);
    assert!(series.programs.iter().any(|p| p.name == "dd") && series.damaged == 0);
    let history = storage::temp_history(&key, from - 600, to, Vec::new()).unwrap();
    assert!(!history.is_empty() && history.iter().all(|p| p.min > 5.0 && p.max < 100.0 && p.secs > 0));
}

/// What one pass costs on this PC with its real programs and library, over CINDER_SECS seconds (default 300) at the
/// sampler's own pace: the session detector's pass, the per-program pass, a whole `Feeder::tick` and how long it
/// holds the lock the window draws under; then this process's memory, and what the drive activity history wrote.
/// (With the window on screen one pass in 5 also reads the case fans, which on some boards takes tens of ms:
/// sys/linux.rs says why. CINDER_HIDDEN=1 makes that one in 60, as a hidden window does.)
#[test]
#[ignore = "ticks the real sampler for five minutes"]
fn what_a_pass_costs() {
    let secs = env_num("CINDER_SECS", 300) as usize;
    let dir = crate::settings::storage_dir();
    let before = saved_files(&dir);
    let mut rig = Rig::new();
    let (mut detector, mut procio) = (crate::sessions::Detector::default(), crate::procio::ProcIo::default());
    (0..3).for_each(|_| rig.tick());
    let rss = || std::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()).unwrap();
    let pids = std::fs::read_dir("/proc").unwrap().flatten().filter(|e| e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())).count();
    println!("{} processes, {} library games, {} drives, the window {}; memory at the start: {} MiB", pids, crate::games::lock(&rig.app.lib).games.len(), rig.disks().len(), if std::env::var_os("CINDER_HIDDEN").is_some() { "hidden" } else { "on screen" }, rss() >> 10);
    let (began, rss0) = (Instant::now(), rss());
    let mut took: [Vec<Duration>; 4] = Default::default();
    for _ in 0..secs {
        // passes of their own, timed alone (the Feeder's tick below runs its own as well)
        let t = Instant::now();
        drop(detector.tick(&rig.app.ctl));
        took[0].push(t.elapsed());
        let t = Instant::now();
        drop(procio.tick(&rig.app.ctl));
        took[1].push(t.elapsed());
        let whole = rig.sample();
        took[2].push(whole);
        took[3].push(Duration::from_nanos(LOCK_HELD_NS.load(Relaxed)));
        rig.rest(whole);
    }
    let ran = began.elapsed().as_secs_f64();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let figures = |v: &[Duration]| {
        let mut s = v.to_vec();
        s.sort();
        (ms(s[s.len() / 2]), ms(s[s.len() * 9 / 10]), ms(s[s.len() - 1]))
    };
    for (what, v) in ["the session detector's pass", "the per-program pass", "a whole Feeder::tick", "the lock held"].iter().zip(&took) {
        let (first, all) = (figures(&v[..v.len().min(60)]), figures(v));
        println!("{what}: first 60 ticks: median {:.3} ms, 9 in 10 under {:.3} ms, worst {:.3} ms; all {}: median {:.3} ms, 9 in 10 under {:.3} ms, worst {:.3} ms", first.0, first.1, first.2, v.len(), all.0, all.1, all.2);
    }
    let rss1 = rss();
    println!("memory after {ran:.0} s: {} MiB ({:+} kB since the start)", rss1 >> 10, rss1 as i64 - rss0 as i64);
    rig.app.closing();
    let after = saved_files(&dir);
    let wrote = after.1 - before.1;
    println!("drive activity history: {wrote} bytes in {ran:.0} s with nothing but this PC's own background work: {:.0} bytes an hour, {:.1} MB in 90 days", wrote as f64 * 3600.0 / ran, wrote as f64 * 86400.0 * 90.0 / ran / 1e6);
    // the window draws under that lock: a pass may not hold it for a frame
    let lock = figures(&took[3]);
    assert!(lock.0 < 1.0 && lock.2 < 16.0, "the lock is held for {:.3} ms (worst {:.3} ms)", lock.0, lock.2);
    // (on average, not the middle one: that is a fast pass even where the board's sensor chip makes some wait for it)
    let (slow, mean) = (took[2].iter().filter(|d| ms(**d) > 10.0).count(), took[2].iter().map(|d| ms(*d)).sum::<f64>() / took[2].len() as f64);
    println!("a whole Feeder::tick: {slow} of {} took over 10 ms; {mean:.1} ms on average", took[2].len());
    assert!(mean < 100.0, "a pass takes a small part of its second: {mean:.1} ms on average");
    assert!(rss1 < rss0 + (64 << 10), "memory doesn't grow by the minute");
}

/// After the other live checks have filled the tests' home (the same TMPDIR): the support report as the window builds
/// it, the log, and every file Cinder keeps, searched for this PC's drive identifiers, the home folder, the user's
/// name and the names of real games and programs. The report and the log hold none; the files that are there to
/// hold names (the library, the sessions, the drive activity history) stay out of the report.
#[test]
#[ignore = "builds a support report from this PC"]
fn the_support_report_names_nothing() {
    let real = home();
    let mut rig = Rig::new();
    (0..3).for_each(|_| rig.tick());
    let user = real.file_name().unwrap().to_string_lossy().into_owned();
    // real games' names, folders and program files, and the names of the user's own running programs
    let (mut games, mut programs) = (BTreeSet::new(), BTreeSet::new());
    {
        let mut lib = crate::games::lock(&rig.app.lib);
        for g in &lib.games {
            let file = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            games.extend([g.name.clone(), file(&g.dir), g.exe.as_deref().map(file).unwrap_or_default()]);
        }
        // a choice that names a real game, saved the way the Games page saves it
        let first = lib.games.first().cloned().expect("a real installed game");
        lib.rename(&first.id, &format!("{} again", first.name));
        lib.hide(&first.id, true);
    }
    crate::games::tests::live_flush(&rig.app.lib);
    let mut scanner = crate::sys::gameprocs::Scanner;
    programs.extend(scanner.running().into_iter().filter(|p| p.exe.as_ref().is_some_and(|e| !e.starts_with("/usr") && !e.starts_with("/tmp"))).map(|p| p.name));
    let saved_programs = storage::load(&crate::settings::storage_dir(), 0, i64::MAX / 2).map(|l| l.recs).unwrap_or_default();
    programs.extend(saved_programs.iter().filter_map(|r| if let Rec::Prog { name, .. } = r { Some(name.clone()) } else { None }));
    // (a name of a few letters is found in any text)
    let long = |set: BTreeSet<String>| -> Vec<String> { set.into_iter().filter(|n| n.chars().count() >= 5).collect() };
    let (games, programs) = (long(games), long(programs));
    let (serials, keys) = (serials(), rig.disks().into_iter().map(|d| d.key).collect::<Vec<_>>());
    let salt = std::fs::read_to_string(crate::settings::drive_salt_path()).unwrap_or_default().trim().to_string();
    assert!(!serials.is_empty() && !games.is_empty() && !keys.is_empty() && salt.len() >= 16, "there is something to look for");
    println!("looking for {} drive identifiers, {} drive keys, the salt, the home folder, the user's name, {} names of games and {} of programs", serials.len(), keys.len(), games.len(), programs.len());
    // how often each kind of thing is in a text: [identifiers, keys or salt, home folder, user's name, games, programs]
    let search = |text: &str| -> [usize; 6] {
        let count = |words: &[String], word: bool| words.iter().filter(|w| if word { names(text, w) } else { holds(text, w) }).count();
        [count(&serials, false), count(&keys, false) + holds(text, &salt) as usize, holds(text, &real.to_string_lossy()) as usize, names(text, &user) as usize, count(&games, true), count(&programs, true)]
    };

    let (info, now, sensors, counts) = {
        let g = rig.app.shared.lock().unwrap();
        (g.info.clone(), g.now.clone(), g.sensors.clone(), crate::diag::counts(&g.health, rig.app.bench.view().records.len()))
    };
    let zip = crate::diag::test_report(crate::diag::ReportInput { info, now, sensors, renderer: "none: a live check".into(), safe: None, description: None, counts, crashes: rig.app.shared.lock().unwrap().crashes.clone(), battery: Vec::new(), netmon: rig.app.netmon.clone() }).unwrap();
    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
    let allowed = ["report.txt", "cinder.log", "cinder.log.1", "settings.json", "tune.json", "helper-status.json", "thermal-history.json", "stress-results.json", "drive-health.json", "benchmark-results.json"];
    let mut in_zip = Vec::new();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).unwrap();
        let (name, mut text) = (f.name().unwrap().to_string(), String::new());
        std::io::Read::read_to_string(&mut f, &mut text).unwrap();
        assert!(allowed.contains(&name.as_str()) || name.starts_with("crash-") || name.starts_with("sensor-log-"), "a file in the report that shouldn't be there");
        let found = search(&text);
        println!("in the report, {name} ({} bytes): {found:?}", text.len());
        // (the account's name: a default one that names nobody is left in, see diag::scrub)
        assert!(found[..3] == [0, 0, 0] && found[4..] == [0, 0], "{name} in the report gives something away");
        in_zip.push((name, found[3]));
    }
    // (whether the account's name is one of the stock ones that `diag::scrub` leaves in: by asking it)
    let generic = std::env::var("USER").is_ok_and(|u| u == user) && crate::diag::scrub(&user) == user;
    println!("the user's name is one of the stock ones: {generic}; files in the report that hold it as a word: {}", in_zip.iter().filter(|f| f.1 > 0).count());
    assert!(generic || in_zip.iter().all(|f| f.1 == 0), "the user's name is in the report");

    let logs = crate::settings::log_dir();
    for name in ["cinder.log", "cinder.log.1", "self-test.txt"] {
        if let Ok(text) = std::fs::read_to_string(logs.join(name)) {
            let found = search(&text);
            println!("on disk, {name} ({} lines): {found:?}", text.lines().count());
            assert!(found[..3] == [0, 0, 0] && found[4..] == [0, 0] && (generic || found[3] == 0), "{name} gives something away");
        }
    }

    // everything Cinder keeps: which files hold names at all, and that only the ones made for it do
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().is_dir() { walk(&e.path(), out) } else { out.push(e.path()) }
        }
    }
    let (config, mut files) = (crate::settings::config_dir(), Vec::new());
    walk(&config, &mut files);
    files.sort();
    let mut named = 0;
    for f in &files {
        let rel = f.strip_prefix(&config).unwrap().to_string_lossy().into_owned();
        let found = search(&String::from_utf8_lossy(&std::fs::read(f).unwrap()));
        // the stores that are there to hold games' and programs' names, and drives by their key; none goes in a report
        let names_things = rel == "games.json" || rel.starts_with("game-sessions") || rel.starts_with("sessions/") || rel.starts_with("storage/") || rel == "crash-history.json";
        let keyed = names_things || ["drive-health.json", "battery-health.json", "benchmark-results.json", "drive-salt"].contains(&rel.as_str());
        println!("kept: {} ({} bytes): {found:?}", if rel.starts_with("sessions/") { "sessions/<a session>".to_string() } else { rel.clone() }, std::fs::metadata(f).map_or(0, |m| m.len()));
        assert!(found[0] == 0 && found[2] == 0, "{rel} holds a drive's identifier or the home folder");
        assert!(keyed || found[1] == 0, "{rel} holds a drive's key");
        assert!(names_things || found[4..] == [0, 0], "{rel} holds a game's or a program's name");
        assert!(!names_things || !allowed.contains(&rel.as_str()), "{rel} would go in the report");
        named += (found[4] > 0) as usize;
    }
    assert!(named > 0, "the library's saved choices name a real game: the search finds names where they are");
    // (CINDER_KEEP_REPORT leaves the report where it was made, for a search of one's own)
    if std::env::var_os("CINDER_KEEP_REPORT").is_none() {
        let _ = std::fs::remove_file(zip);
    }
}

/// The real library, for a script to hold against its own reading of Steam's files: every entry's Steam app id, one
/// per line, in the file CINDER_OUT (ids, never names). Entries are also checked here to be one per game.
#[test]
#[ignore = "reads this PC's real game library"]
fn the_library_lists_each_game_once() {
    let lib = crate::games::Lib::default();
    crate::games::tests::live_spawn(&lib, &home());
    let lib = crate::games::lock(&lib);
    let unique = |v: Vec<String>| v.iter().collect::<BTreeSet<_>>().len() == v.len();
    assert!(unique(lib.games.iter().map(|g| g.id.clone()).collect()), "an id twice");
    assert!(unique(lib.games.iter().map(|g| g.dir.to_string_lossy().into_owned()).collect()), "an install folder twice");
    assert!(unique(lib.games.iter().map(|g| crate::games::name_key(&g.name)).collect()), "a name twice");
    assert!(unique(lib.games.iter().filter_map(|g| g.steam_app).map(|a| a.to_string()).collect()), "a Steam app twice");
    println!("{} entries, {} from Steam, {} hidden; launchers: {:?}", lib.games.len(), lib.games.iter().filter(|g| g.steam_app.is_some()).count(), lib.games.iter().filter(|g| g.hidden).count(), lib.status.iter().map(|s| (s.name, s.found)).collect::<Vec<_>>());
    if let Some(out) = std::env::var_os("CINDER_OUT") {
        std::fs::write(out, lib.games.iter().filter_map(|g| g.steam_app).map(|a| format!("{a}\n")).collect::<String>()).unwrap();
    }
}

/// A harmless stand-in for a game Steam started: a shell that waits on a pipe, whose command line reads like
/// Steam's launch wrapper for `app`. Ends when asked, when dropped, and by itself if this test dies (the pipe
/// closes). Keep it under 90 s: other tools take a "SteamLaunch" command line for a game being played.
struct StandIn(std::process::Child);

impl StandIn {
    fn start(app: u32) -> Self {
        let sh = std::process::Command::new("/bin/sh").args(["-c", "read line", "reaper", "SteamLaunch", &format!("AppId={app}"), "--", "/nowhere/game"]).stdin(std::process::Stdio::piped()).spawn();
        StandIn(sh.expect("sh"))
    }

    fn end(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A real installed Steam game for a stand-in, under a made-up Steam number in this test's library only: the user's own
/// Cinder, open meanwhile, sees the stand-in too and would save sessions of a game nobody played.
fn stand_in_game(rig: &Rig) -> (u32, String) {
    let mut lib = crate::games::lock(&rig.app.lib);
    let g = lib.games.iter_mut().find(|g| g.steam_app.is_some()).expect("a real installed Steam game");
    g.steam_app = Some(u32::MAX);
    (u32::MAX, g.id.clone())
}

/// A game session from start to end with the real detector and recorder at the sampler's pace: the real Steam
/// library (read only), and a stand-in whose command line is Steam's wrapper (see `stand_in_game`). One session
/// opens after the 15 s, is written down while it runs, ends where the stand-in ended and is saved with this PC's
/// real readings and no frame rates; then a second one is left open by a Cinder that never closes, and the next
/// start files it as cut short.
#[test]
#[ignore = "runs a stand-in for a Steam game for 45 s, twice"]
fn a_game_session_from_start_to_end() {
    use crate::sessions::{FpsWhy, Recorder, Session};
    let (list, journal, traces) = (crate::settings::sessions_path(), crate::settings::sessions_open_path(), crate::settings::sessions_dir());
    let read = |path: &Path| -> Vec<Session> {
        let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
        let v: serde_json::Value = serde_json::from_slice(&bytes).expect("a saved file that parses");
        assert_eq!(v["version"], 1);
        v["sessions"].as_array().unwrap().iter().map(|s| serde_json::from_value(s.clone()).expect("a session")).collect()
    };
    let mut rig = Rig::new();
    assert!(rig.app.ctl.games_record.load(Relaxed) && rig.app.ctl.games_fps.load(Relaxed), "the settings a new user has");
    let (app, game) = stand_in_game(&rig);
    let before = rig.app.shared.lock().unwrap().sessions.list.len();
    let state = |rig: &Rig| {
        let g = rig.app.shared.lock().unwrap();
        (g.sessions.open.len(), g.sessions.list.len() - before)
    };
    // with nothing running nothing opens
    (0..12).for_each(|_| rig.tick());
    assert_eq!(state(&rig), (0, 0), "no game is running: no session");
    assert!(read(&journal).is_empty());

    let (began, t0) = (Instant::now(), crate::tune::unix_now());
    let mut stand_in = StandIn::start(app);
    let (mut opened, mut journalled, mut ended, mut closed) = (None, None, None, None);
    while closed.is_none() || began.elapsed().as_secs_f64() < closed.unwrap() + 25.0 {
        rig.tick();
        let (now, (open, done)) = (began.elapsed().as_secs_f64(), state(&rig));
        assert!(open <= 1 && done <= 1 && open + done <= 1, "one session, once: {open} open, {done} saved at {now:.0} s");
        if open == 1 && opened.is_none() {
            opened = Some(now);
        }
        if opened.is_some() && journalled.is_none() && read(&journal).iter().any(|s| s.game == game) {
            journalled = Some(now);
        }
        if now >= 45.0 && ended.is_none() {
            assert!(open == 1 && journalled.is_some(), "the session is open and written down while the game runs");
            stand_in.end();
            ended = Some((began.elapsed().as_secs_f64(), crate::tune::unix_now()));
        }
        if done == 1 && closed.is_none() {
            closed = Some(now);
        }
        assert!(now < 150.0, "the session never ended");
    }
    let (opened, journalled, (ended, ended_unix), closed) = (opened.unwrap(), journalled.unwrap(), ended.unwrap(), closed.unwrap());
    println!("stand-in started at 0 s; session open at {opened:.0} s; written down at {journalled:.0} s; stand-in ended at {ended:.0} s; session closed at {closed:.0} s; watched until {:.0} s", began.elapsed().as_secs_f64());
    // 15 s of being there before it opens, 15 s of being gone before it ends, each seen by a pass every 5 s; the 15 s
    // of being gone run from the last pass that saw it, up to one pass before it really ended
    assert!((15.0..=27.0).contains(&opened) && journalled - opened <= 3.0 && (9.0..=27.0).contains(&(closed - ended)), "the 15 s either way");
    crate::sessions::flush();
    std::thread::sleep(Duration::from_millis(300));
    crate::sessions::flush();

    // the summary as saved, and its trace file
    let saved = read(&list);
    let s = saved.last().expect("the session is in the list").clone();
    assert_eq!(saved.len(), before + 1);
    assert!(read(&journal).is_empty(), "a closed session leaves the journal");
    assert!(s.game == game && !s.name.is_empty() && !s.cut_short);
    // it starts when the game was first seen and ends when it was last seen, not 15 s later
    assert!(s.start >= t0 && s.start <= t0 + 6 && s.end <= ended_unix && s.end + 6 >= ended_unix, "start {} s after the stand-in's, end {} s before its end", s.start - t0, ended_unix - s.end);
    let secs = s.secs() as u32;
    // its samples are those from the first sighting to the last: not the 15 s and more of idle before it closed,
    // and with the seconds before it opened
    assert!(s.samples.abs_diff(secs + 1) <= 3, "a sample a second from start to end: {} in {secs} s (it was open for {:.0} s)", s.samples, closed - opened);
    let stat = |key: &str| s.stat(key).unwrap_or_else(|| panic!("{key} isn't in the summary"));
    for key in ["gpu_temp", "cpu_temp"] {
        let t = stat(key);
        assert!(20.0 < t.min && t.min <= t.avg && t.avg <= t.max && t.max < 100.0, "{key}: {t:?}");
    }
    // (an idle graphics card is at 0 %: there, not above nothing)
    assert!(stat("gpu_use").min >= 0.0 && stat("cpu_use").min >= 0.0 && stat(crate::sessions::CORE).max >= stat("cpu_use").max);
    for key in ["ram", "vram", "cpu_clock"] {
        assert!(stat(key).min > 0.0, "{key}");
    }
    assert!(s.fps.is_none() && s.stat(crate::sessions::FPS).is_none() && s.fps_why == FpsWhy::Linux, "no frame rates on Linux, and it says why");
    assert_eq!(crate::pages::sessions::fps_missing(s.fps_why), "FPS not recorded: Linux has no reliable way to count another program's frames.");
    // (the screens' modes come from the desktop session, which a test run from a bare shell has none of)
    assert!(!s.hw.cpu.is_empty() && !s.hw.gpu.is_empty() && !s.hw.kernel.is_empty() && !s.drive.is_empty(), "the PC it ran on and the game's drive");
    assert!(s.read_bytes.is_some() && s.write_bytes.is_some());
    let detail = crate::sessions::read_detail(&traces, s.id).expect("the trace file");
    let row = |key: &str| detail.traces.get(key).map_or(0, |r| r.iter().flatten().count());
    assert!(detail.id == s.id && row("gpu_temp") > 0 && row("cpu_temp") > 0 && row(crate::sessions::FPS) == 0 && detail.frames.stats().is_none(), "the graphs have the temperatures and no frame rate");
    println!("saved: {secs} s, {} samples, {} readings in the summary, {} graphs of {} points; GPU {:.0}-{:.0} °C, CPU {:.0}-{:.0} °C; FPS: {:?}; screen mode known: {}; {} trace files", s.samples, s.stats.len(), detail.traces.len(), row("gpu_temp"), stat("gpu_temp").min, stat("gpu_temp").max, stat("cpu_temp").min, stat("cpu_temp").max, s.fps_why, !s.display.is_empty(), std::fs::read_dir(&traces).unwrap().count());
    assert_eq!(state(&rig), (0, 1), "no second session");

    // the game runs again and Cinder is gone without closing: no closing path, as after a crash or a power cut
    let mut stand_in = StandIn::start(app);
    let began = Instant::now();
    let seen = loop {
        rig.tick();
        let open = read(&journal).into_iter().find(|s| s.game == game);
        if let (Some(open), true) = (open, began.elapsed() > Duration::from_secs(30)) {
            break open;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "the second session never opened");
    };
    drop(rig);
    stand_in.end();
    crate::sessions::flush();
    let next = Recorder::load();
    let cut = next.list.last().expect("the session left open");
    println!("left open after {} s: the next start has {} sessions, the last cut short: {}, {} s long; still open: {}", began.elapsed().as_secs(), next.list.len() - before, cut.cut_short, cut.secs(), next.open.len());
    assert!(next.list.len() == before + 2 && next.open.is_empty() && next.load_error.is_none());
    assert!(cut.id == seen.id && cut.game == game && cut.cut_short && cut.end == seen.end && cut.end >= cut.start, "filed as cut short, ending where it was last written down");
    assert!(!next.list[before].cut_short && next.list[before].id == s.id, "the finished one is as it was");
}

/// The hardware found again in the middle of a run, the way the hot-plug check asks for it (procio.rs sets
/// `Control::rediscover` when a drive comes or goes), while a stand-in game's session is open: the samples' clock goes
/// on, the drives keep their keys and their bytes stay the kernel's own, and the session is written down again a
/// minute after it opened and ends as the one session it is. With CINDER_READ_FILE a load reads that file from when the session opens.
#[test]
#[ignore = "runs a stand-in for a Steam game for under 90 s"]
fn the_hardware_found_again_keeps_the_clock_and_the_session() {
    use crate::sessions::Session;
    let (list, journal) = (crate::settings::sessions_path(), crate::settings::sessions_open_path());
    let read = |path: &Path| -> Vec<Session> {
        let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
        let v: serde_json::Value = serde_json::from_slice(&bytes).expect("a saved file that parses");
        v["sessions"].as_array().unwrap().iter().map(|s| serde_json::from_value(s.clone()).expect("a session")).collect()
    };
    let mut rig = Rig::new();
    let (app, game) = stand_in_game(&rig);
    let before = rig.app.shared.lock().unwrap().sessions.list.len();
    let state = |rig: &Rig| {
        let g = rig.app.shared.lock().unwrap();
        (g.sessions.open.len(), g.sessions.list.len() - before)
    };
    // the sample's time on the run's clock, and where each drive's own counters stood at it
    let look = |rig: &Rig| -> (f64, Vec<[Option<u64>; 2]>) {
        let g = rig.app.shared.lock().unwrap();
        (g.now.t, g.now.disk_stat.iter().map(|s| [s.read_bytes, s.write_bytes]).collect())
    };
    // the first sample only says where the counters stand
    let took = rig.sample();
    let (first_at, first_ms, (first_t, first)) = (Instant::now(), unix_ms(), look(&rig));
    rig.rest(took);
    (0..3).for_each(|_| rig.tick());
    let disks = rig.disks();

    let (began, t0) = (Instant::now(), crate::tune::unix_now());
    let mut stand_in = StandIn::start(app);
    let mut load = None;
    let mut times = vec![look(&rig).0];
    let (mut opened, mut again, mut wrote, mut ended, mut closed) = (None, None, Vec::<(f64, u64, u32)>::new(), None, None);
    while closed.is_none() {
        rig.tick();
        let (now, (open, done)) = (began.elapsed().as_secs_f64(), state(&rig));
        times.push(look(&rig).0);
        assert!(open + done <= 1, "one session, once: {open} open, {done} saved at {now:.0} s");
        if open == 1 && opened.is_none() {
            opened = Some(now);
            // (a load that is still reading when the hardware is found again)
            load = std::env::var_os("CINDER_READ_FILE").map(|f| Load::start(Path::new(&f), env_num("CINDER_READ_BLOCKS", 600_000)));
        }
        if let Some(j) = read(&journal).into_iter().find(|s| s.game == game)
            && wrote.last().is_none_or(|w| w.1 != j.end)
        {
            wrote.push((now, j.end, j.samples));
        }
        // ten seconds into the session a drive is "plugged in": the next pass finds the hardware again
        if again.is_none() && opened.is_some_and(|o| now >= o + 10.0) {
            rig.app.ctl.rediscover.store(true, Relaxed);
            again = Some((now, times.len()));
        }
        // the stand-in goes once the session was written down a second time, and at 86 s whatever happened
        if ended.is_none() && (wrote.len() >= 2 || now >= 86.0) {
            stand_in.end();
            ended = Some((began.elapsed().as_secs_f64(), crate::tune::unix_now()));
        }
        if done == 1 {
            closed = Some(now);
        }
        assert!(now < 150.0, "the session never ended");
    }
    drop(load);
    let (opened, (again, again_i), (ended, ended_unix), closed) = (opened.unwrap(), again.expect("the session was open for ten seconds"), ended.unwrap(), closed.unwrap());
    println!("stand-in started at 0 s; session open at {opened:.0} s; hardware found again at {:.0} s; written down at {:?} s; stand-in ended at {ended:.0} s; session closed at {closed:.0} s", again + 1.0, wrote.iter().map(|w| w.0.round()).collect::<Vec<_>>());

    // the clock: a step a second, also across the new sampler, and as long as the run
    rig.sample();
    let (last_ms, (last_t, last)) = (unix_ms(), look(&rig));
    let steps: Vec<f64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let (least, most) = steps.iter().fold((f64::MAX, f64::MIN), |(lo, hi), s| (lo.min(*s), hi.max(*s)));
    let (on_clock, real) = (last_t - first_t, first_at.elapsed().as_secs_f64());
    println!("the clock: {} steps of {least:.3} to {most:.3} s, the one across the new sampler {:.3} s; {on_clock:.2} s on it in {real:.2} s", steps.len(), steps[again_i - 1]);
    assert!(least > 0.5 && most < 2.5, "the clock went back, stood still or jumped: {least} to {most} s");
    assert!((on_clock - real).abs() < 0.5, "{on_clock} s on the clock in {real} s");
    {
        let g = rig.app.shared.lock().unwrap();
        assert!(g.hist.iter().zip(g.hist.iter().skip(1)).all(|(a, b)| a.t < b.t), "the graphs' frames are in order");
        // the drives: the same ones, each once, and what they did is what their counters moved, to the byte
        assert!(g.info.disks.iter().map(|d| &d.key).eq(disks.iter().map(|d| &d.key)), "the drives kept their keys");
        let (now, secs) = ((last_ms / 1000) as i64, ((last_ms - first_ms) / 1000) as i64);
        let series = g.storage.recent(now - secs - 30, now + 2, secs + 32);
        assert_eq!(series.drives.len(), disks.len(), "every drive once");
        for (i, d) in disks.iter().enumerate() {
            let t = total(&series.drives.iter().find(|s| s.key == d.key).expect("every drive is watched").points);
            println!("{}: watched {:.1} of {:.1} s; bytes {} {}; operations {:.0} {}", d.name, t.secs, (last_ms - first_ms) as f64 / 1000.0, t.bytes[0], t.bytes[1], t.ops[0].unwrap_or(-1.0), t.ops[1].map_or(-1.0, f64::round));
            if let ([Some(r0), Some(w0)], [Some(r1), Some(w1)]) = (first[i], last[i]) {
                assert_eq!(t.bytes, [r1 - r0, w1 - w0], "{}: the total against the drive's own counters", d.name);
            }
        }
    }

    // the session: written down when it opened and again a minute later, whatever the sampler in between
    crate::sessions::flush();
    std::thread::sleep(Duration::from_millis(300));
    crate::sessions::flush();
    assert!(wrote.len() >= 2, "the open session wasn't written down again: {wrote:?}");
    println!("the journal: first at {:.0} s, again {:.0} s later with its end {} s on and {} samples", wrote[0].0, wrote[1].0 - wrote[0].0, wrote[1].1 - wrote[0].1, wrote[1].2);
    assert!((wrote[1].0 - wrote[0].0 - 60.0).abs() <= 3.0 && wrote[1].1 >= wrote[0].1 + 55, "a minute after the first time");
    let saved = read(&list);
    let s = saved.last().expect("the session is in the list");
    assert!(saved.len() == before + 1 && read(&journal).is_empty() && s.game == game && !s.cut_short, "one whole session, and the journal is empty again");
    assert!(s.start >= t0 && s.start <= t0 + 6 && s.end <= ended_unix && s.end + 6 >= ended_unix, "start {} s after the stand-in's, end {} s before its end", s.start - t0, ended_unix - s.end);
    let secs = s.secs() as u32;
    println!("saved: {secs} s, {} samples; started {} s after the stand-in, ended {} s before it did", s.samples, s.start - t0, ended_unix - s.end);
    println!("under load: {:?} s, {:?}; drive kind {:?}, operations {:?}, {:?} ms each; share on battery {:?}", s.loaded_s, s.loaded, s.drive_kind, s.disk_ops, s.disk_ms, s.battery);
    assert!(s.samples.abs_diff(secs + 1) <= 3, "a sample a second from start to end: {} in {secs} s", s.samples);
}

/// The motherboard's rows as the Sensors page has them, each beside its file in /sys read again at once: the value is
/// the file's times the board's divider, or nothing where the file's can't be one.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "reads this PC's own motherboard sensors"]
fn board_rows_match_the_kernels_files() {
    let (mut sampler, info) = crate::sys::Sampler::new(None, false);
    println!("{} · kernel {}", info.board, info.kernel);
    println!("fan inputs {:?}, can be set {:?}, missing {:?}", info.fan_headers, info.fan_ctl, info.gaps);
    info.board_found.lines().iter().for_each(|(k, v)| println!("{k}: {v}"));
    let mut rows = sampler.sensors();
    sampler.refresh_sensors(&mut rows);
    let names = crate::settings::Settings::default();
    let mut read = 0;
    for s in rows.iter().filter(|s| s.board.is_some()) {
        let tag = s.board.as_ref().unwrap();
        let raw: f32 = std::fs::read_to_string(&s.path).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(f32::NAN);
        println!("{} {:<34} {:>9.3} {:<3} raw {raw:>6} x{:<5} {}{}", if tag.known { "named  " } else { "unknown" }, s.name(&names), s.value, s.unit, tag.scale, s.path.file_name().unwrap().to_string_lossy(), if s.unit == "V" { format!("  [{}]", tag.note) } else { String::new() });
        let want = raw / s.div;
        let near = match s.unit { "RPM" => 80.0, "°C" => 4.0, _ => 0.05 * want.abs() + 0.02 };
        assert!(s.value.is_nan() || (s.value - want).abs() <= near, "{}: {} here, {want} there", s.label, s.value);
        assert!(s.unit != "°C" || s.value.is_nan() || (s.value > 0.0 && s.value < 125.0));
        read += usize::from(s.value.is_finite());
    }
    assert!(read > 0 || info.board_found.chips.is_empty(), "a chip and no reading");
}

/// What the Performance part of the Health page says about this PC's own saved sessions and drive activity, read and
/// never written (`Recorder::load` could set a damaged file aside, so the list is parsed here). A session saved before
/// readings under load were kept gets them from its own graphs, for this test only. Prints counts and verdicts.
#[test]
#[ignore = "reads this PC's real sessions and drive activity"]
fn performance_over_time_on_real_sessions() {
    use crate::degrade::{DriveOutcome, Limits, Outcome, drive_days, games, judge_drive};
    use crate::sessions::{Session, read_detail};
    let dir = home().join(".config/cinder");
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("game-sessions.json")).expect("saved sessions")).unwrap();
    let mut list: Vec<Session> = v["sessions"].as_array().unwrap().iter().map(|s| serde_json::from_value(s.clone()).expect("a session")).collect();
    let say = |what: &str, list: &[Session]| {
        for (n, g) in games(list, Limits::new(10, 8)).iter().enumerate() {
            match &g.outcome {
                Outcome::NotEnough(few) => println!("{what}: game {n}: not enough: {few:?}"),
                Outcome::Judged(r) => {
                    println!("{what}: game {n}: {} before; slower: {}; found: {:?}; driver named: {}; {:?}", r.base_n, r.slower(), r.found, r.driver.is_some(), r.confidence);
                    r.rows.iter().for_each(|c| println!("    {}: {:.2} -> {:.2} ({:?} %)", c.key, c.was, c.now, c.pct().map(f32::round)));
                }
            }
        }
    };
    println!("{} sessions, {} with readings under load", list.len(), list.iter().filter(|s| !s.loaded.is_empty()).count());
    say("as saved", &list);
    for s in list.iter_mut().filter(|s| s.loaded.is_empty()) {
        let Ok(d) = read_detail(&dir.join("sessions"), s.id) else { continue };
        let each = s.secs() as f32 / d.traces.values().map(Vec::len).max().unwrap_or(1).max(1) as f32;
        for (part, by, from) in [(0, "core_use", 70.0), (1, "gpu_use", 70.0)] {
            let Some(use_of) = d.traces.get(by) else { continue };
            let on: Vec<bool> = use_of.iter().map(|v| v.is_some_and(|v| v >= from)).collect();
            s.loaded_s[part] = on.iter().filter(|on| **on).count() as f32 * each;
            for (key, row) in d.traces.iter().filter(|(k, _)| (k.starts_with("gpu") || *k == "vram") == (part == 1)) {
                let vals: Vec<f32> = row.iter().zip(&on).filter(|(_, on)| **on).filter_map(|(v, _)| *v).collect();
                if !vals.is_empty() {
                    s.loaded.insert(key.clone(), vals.iter().sum::<f32>() / vals.len() as f32);
                }
            }
        }
    }
    say("with the graphs' readings", &list);
    // how much sessions of one game on one tune and screen mode differ: the scatter the rules have to live with
    let mut by_game: BTreeMap<_, Vec<&Session>> = BTreeMap::new();
    list.iter().filter(|s| s.loaded_s[1] >= 300.0 && s.secs() >= 600).for_each(|s| by_game.entry((&s.game, s.tune_ids, &s.labels, &s.display)).or_default().push(s));
    for (n, all) in by_game.values().filter(|a| a.len() >= 3).enumerate() {
        for key in ["gpu_clock", "gpu_w", "gpu_hot", "gpu_use", "cpu_clock", "cpu_temp"] {
            let v: Vec<f32> = all.iter().filter_map(|s| s.loaded.get(key).copied()).collect();
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / (v.len() as f32 - 1.0)).sqrt();
            println!("group {n}: {key}: {} sessions, average {mean:.0}, standard deviation {sd:.1} ({:.1}%)", v.len(), sd / mean * 100.0);
        }
    }
    let (now, t0) = (crate::tune::unix_now() as i64, Instant::now());
    let recs = storage::load(&dir.join("storage"), now - 60 * 86400, now + 1).unwrap().recs;
    for (n, d) in drive_days(&recs, now).values().enumerate() {
        match judge_drive(d) {
            DriveOutcome::NotEnough(have) => println!("drive {n} ({}): not enough busy days {have:?}", d.kind),
            DriveOutcome::Judged(c) => println!("drive {n} ({}): {:?}", d.kind, c.iter().flatten().map(|(c, slow)| (c.key, c.was, c.now, *slow)).collect::<Vec<_>>()),
        }
    }
    println!("{} lines of drive activity in {:.0} ms", recs.len(), t0.elapsed().as_secs_f64() * 1000.0);
}
