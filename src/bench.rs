//! The drive benchmark: sequential and random reads and writes on a temporary file of its own on the chosen drive,
//! with direct I/O that is checked against the drive's own counters, never a raw device. Results are kept in
//! `settings::bench_path`, keyed by `Disk::key`.
//!
//! Modelled on `stress::Stress`: a shared state the page draws from, `start` (which refuses while another heavy job
//! runs, and tags itself with `activity::set_bench`), `stop`, and a guard that ends a run when the window closes.
//! The file is the platform's (`sys::volumes::open`): unlinked as soon as it's made on Linux, delete-on-close on
//! Windows, so it can't outlive Cinder. Where that isn't enough (a filesystem that loses track of a nameless file
//! in a power cut, a drive unplugged mid-run) a marker names the file until `sweep` has seen it gone. The I/O loops
//! are in bench/engine.rs.

use crate::sampler::{Disk, Shared};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) mod engine;
pub mod win;

pub const MIB: u64 = 1 << 20;
/// The file sizes on offer, in MiB.
pub const SIZES: [u64; 4] = [256, 1024, 4096, 16384];
/// How long one test can be set to measure, in seconds.
pub const TIMES: [u32; 3] = [5, 10, 30];
/// The random tests' higher queue depth, as the user picks it; the sequential tests' is fixed.
pub const DEPTHS: [u32; 4] = [4, 8, 16, 32];
pub const SEQ_QD: u32 = 8;
/// The latency percentiles reported, each with the requests it takes to state it: ten or more past the mark.
pub const PCTS: [(f64, u64); 4] = [(0.5, 20), (0.95, 200), (0.99, 1_000), (0.999, 10_000)];
/// How many results are kept.
const KEEP: usize = 100;
/// What throttling events are tagged with while a benchmark runs, and what a stress test is told is running.
const NAME: &str = "Drive benchmark";
const OS: &str = if cfg!(windows) { "Windows" } else { "Linux" };

/// What a test does. Sequential tests move 1 MiB at a time, random ones 4 KiB.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    SeqRead,
    SeqWrite,
    RndRead,
    RndWrite,
}

impl Kind {
    /// In the order they run and are shown.
    pub const ALL: [Kind; 4] = [Kind::SeqRead, Kind::SeqWrite, Kind::RndRead, Kind::RndWrite];

    pub fn write(self) -> bool {
        matches!(self, Kind::SeqWrite | Kind::RndWrite)
    }

    pub fn random(self) -> bool {
        matches!(self, Kind::RndRead | Kind::RndWrite)
    }

    /// Bytes per request.
    pub fn block(self) -> u64 {
        if self.random() { 4096 } else { MIB }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::SeqRead => "Sequential read",
            Kind::SeqWrite => "Sequential write",
            Kind::RndRead => "Random read",
            Kind::RndWrite => "Random write",
        }
    }
}

/// One test of a run: what it does, with how many requests in flight at once.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Spec {
    pub kind: Kind,
    pub qd: u32,
}

/// A mounted filesystem on a drive, as the platform found it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Volume {
    /// What it's picked by on screen: its mount point, or its drive letter. Never saved: it can hold the user's name.
    pub label: String,
    pub fs: String,
    /// The folder the temporary file goes in. Never saved or shown, for the same reason.
    pub dir: PathBuf,
    /// Bytes this user may still fill, and the filesystem's size.
    pub free: u64,
    pub total: u64,
    /// Why it can't be benchmarked at all, in words for anyone.
    pub refused: Option<String>,
    /// This user may not write anywhere on it that Cinder looked, and Cinder doesn't ask for more rights.
    pub restricted: bool,
    /// The drives it lies on (`Disk::name`); more than one is a spanned volume, whose cache check can't be done.
    pub disks: Vec<String>,
    /// What was found about it that shapes the figures (encrypted…).
    pub notes: Vec<Note>,
}

/// What to run, as the user set it up.
#[derive(Clone, Default)]
pub struct Plan {
    pub disk: Disk,
    pub volume: Volume,
    pub size_mib: u64,
    /// Seconds each test measures for.
    pub secs: u32,
    /// The random tests' higher queue depth.
    pub qd: u32,
    /// Which of `Kind::ALL` run.
    pub tests: [bool; 4],
    /// The most one write test may write, in MiB (`cap_mib`).
    pub cap_mib: u64,
}

impl Plan {
    /// Every test of the run, in order: each kind at queue depth 1, then at its higher one.
    pub fn specs(&self) -> Vec<Spec> {
        let high = |k: Kind| if k.random() { self.qd.max(2) } else { SEQ_QD };
        Kind::ALL.iter().zip(self.tests).filter(|t| t.1).flat_map(|(k, _)| [Spec { kind: *k, qd: 1 }, Spec { kind: *k, qd: high(*k) }]).collect()
    }

    /// The most the whole run writes to the drive, in MiB: the file once, then each write test up to its limit.
    pub fn written_max_mib(&self) -> u64 {
        self.size_mib + self.specs().iter().filter(|s| s.kind.write()).count() as u64 * self.cap_mib
    }

    /// Seconds the tests take (each warms up first); filling the file comes on top and depends on the drive.
    pub fn tests_secs(&self) -> f32 {
        self.specs().len() as f32 * (self.secs as f32 + warm_secs(self.secs))
    }
}

/// Free space the benchmark leaves alone beside its file: a fiftieth of the filesystem, 1 GiB at least.
pub fn margin(total: u64) -> u64 {
    (total / 50).clamp(1 << 30, 20 << 30)
}

/// Whether a file of `size_mib` fits beside the margin.
pub fn fits(size_mib: u64, free: u64, total: u64) -> bool {
    free >= size_mib.saturating_mul(MIB).saturating_add(margin(total))
}

/// Whether the filesystem `fs` (as the platform names it) can hold a file of `size_mib` at all: FAT's largest is one
/// byte short of 4 GiB.
pub fn takes(fs: &str, size_mib: u64) -> bool {
    size_mib < 4096 || !["vfat", "msdos", "fat32", "fat"].contains(&fs.to_ascii_lowercase().as_str())
}

/// Whether a file of `size` bytes fits beside the margin now, with `space` the bytes free and the filesystem's size
/// as just read: the platform asks as it makes the file, since the space may have gone while the dialog was open.
pub fn room(size: u64, space: Option<(u64, u64)>) -> Result<(), String> {
    match space {
        Some((free, total)) if fits(size / MIB, free, total) => Ok(()),
        Some(_) => Err("There's no longer enough free space here for the temporary file and the room Cinder keeps clear beside it.".into()),
        None => Err("The free space here couldn't be read, so the benchmark wasn't started.".into()),
    }
}

/// The most one write test writes, in MiB: four times the file, between 4 and 32 GiB. Time alone would let a fast
/// drive write hundreds of GB in one run.
pub fn cap_mib(size_mib: u64) -> u64 {
    (size_mib.saturating_mul(4)).clamp(4096, 32768)
}

/// Seconds a test runs before it's measured, so the drive and the threads are at speed.
fn warm_secs(secs: u32) -> f32 {
    (secs as f32 / 5.0).min(2.0)
}

/// Something about a result that shapes how its figures should be read.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Note {
    Cached,
    Unverified,
    Busy,
    Capped,
    Hot,
    Full,
    Usb,
    Encrypted,
    Spanned,
    Cow,
    Compressed,
}

impl Note {
    pub fn text(self) -> &'static str {
        match self {
            Note::Cached => "Cached: the drive's own counters show less data than this test moved, so part of it came from memory. The drive is slower than this.",
            Note::Unverified => "Not verified: Cinder couldn't compare this test with the drive's own counters, so it can't rule out that the system's cache helped.",
            Note::Busy => "Other programs were using the drive during this test, so it shows less than the drive alone would.",
            Note::Capped => "Ended early at the write limit, so it measured for less than the set time. The limit is higher with a 4 GiB file, and highest with 16 GiB.",
            Note::Hot => "The drive reached its own warning temperature. A drive that hot may slow itself down, so these figures may be lower than a cool drive's.",
            Note::Full => "The filesystem was nearly full (under 15% free). Many drives write slower then.",
            Note::Usb => "Connected over USB: the port, cable and enclosure limit the speed, not only the drive.",
            Note::Encrypted => "Encrypted: every read and write also passes through the processor, which can hold a fast drive back.",
            Note::Spanned => "This filesystem spans several drives: the figures belong to the set, not to this drive alone, and couldn't be checked against one drive's counters.",
            Note::Cow => "This filesystem writes changed data to a new place every time (copy-on-write), and that couldn't be turned off for the test file: writes include that work.",
            Note::Compressed => "Windows compresses files in this folder, and that couldn't be turned off for the test file: the figures include that work.",
        }
    }

    /// The figures themselves are in doubt, rather than only explained.
    pub fn doubt(self) -> bool {
        matches!(self, Note::Cached | Note::Unverified | Note::Busy | Note::Hot)
    }
}

/// One test's result. A latency there weren't enough requests to state is `None`, never zero.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TestResult {
    pub kind: Kind,
    pub qd: u32,
    /// Bytes moved and requests finished while measuring, and how long that was (the final flush included).
    pub bytes: u64,
    pub ops: u64,
    pub secs: f64,
    /// How long a request took, in ms: on average, and the time 50, 95, 99 and 99.9% of them finished within.
    pub avg_ms: Option<f64>,
    pub p50: Option<f64>,
    pub p95: Option<f64>,
    pub p99: Option<f64>,
    pub p999: Option<f64>,
    pub notes: Vec<Note>,
}

impl TestResult {
    /// MB/s (a million bytes a second, as drives are sold); `None` when nothing was measured.
    pub fn mbs(&self) -> Option<f64> {
        (self.secs > 0.0 && self.ops > 0).then(|| self.bytes as f64 / self.secs / 1e6)
    }

    pub fn iops(&self) -> Option<f64> {
        (self.secs > 0.0 && self.ops > 0).then(|| self.ops as f64 / self.secs)
    }

    /// The percentiles in `PCTS` order.
    pub fn pcts(&self) -> [Option<f64>; 4] {
        [self.p50, self.p95, self.p99, self.p999]
    }
}

/// One finished run, as saved. Never the folder it ran in, nor anything else that names the user.
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// When it started: unix seconds (what the page tells runs apart by) and local time ("2026-12-18 14:30:05").
    pub at: u64,
    pub when: String,
    /// `Disk::key`; blanked in a test report.
    pub drive: String,
    pub model: String,
    pub kind: String,
    pub size_gb: f32,
    pub fs: String,
    pub os: String,
    /// The set-up: file size, seconds per test, the random tests' higher queue depth, one write test's limit.
    pub size_mib: u64,
    pub secs: u32,
    pub qd: u32,
    pub cap_mib: u64,
    pub tests: Vec<TestResult>,
    /// What applies to the whole run; each test has its own besides.
    pub notes: Vec<Note>,
    /// The drive's temperature at the start and at its highest; `None` when this PC doesn't report one.
    pub temp_start: Option<f32>,
    pub temp_max: Option<f32>,
    pub warn_c: Option<f32>,
    /// Free space on the filesystem at the start, in percent.
    pub free_pct: Option<f32>,
    /// The read or write error that ended it; empty when it ran through.
    pub error: String,
    /// The Cinder that measured it.
    pub version: String,
    pub ran_s: f32,
}

impl Record {
    pub fn test(&self, kind: Kind, qd: u32) -> Option<&TestResult> {
        self.tests.iter().find(|t| t.kind == kind && t.qd == qd)
    }

    /// Whether the figure of `t`, one of its tests, is in doubt: by the test's own notes, or by the whole run's.
    pub fn doubts(&self, t: &TestResult) -> bool {
        t.mbs().is_some() && self.notes.iter().chain(&t.notes).any(|n| n.doubt())
    }
}

/// The run in progress.
#[derive(Clone, Default)]
pub struct Live {
    pub plan: Plan,
    pub specs: Vec<Spec>,
    /// The tests finished so far, in `specs` order.
    pub done: Vec<TestResult>,
    /// The file is still being made and filled; no test has started.
    pub filling: bool,
    /// How far the step in hand is, 0 to 1.
    pub frac: f32,
    /// MB/s now, and since the step in hand began (one point per look): the live line.
    pub mbs: Option<f32>,
    pub trace: Vec<f32>,
    /// The drive's temperature now, where this PC reports it.
    pub temp: Option<f32>,
    pub stopping: bool,
}

impl Live {
    /// How far the whole run is, 0 to 1: filling the file is one step, each test another.
    pub fn progress(&self) -> f32 {
        let at = if self.filling { 0.0 } else { 1.0 + self.done.len() as f32 };
        (at + self.frac.clamp(0.0, 1.0)) / (self.specs.len() as f32 + 1.0)
    }
}

/// What the page reads: the run in progress, if any, and past results (newest last).
#[derive(Clone, Default)]
pub struct State {
    pub records: Vec<Record>,
    pub live: Option<Live>,
    /// The run that finished most recently since Cinder started (its `Record::at`).
    pub last: Option<u64>,
    /// Why the last run couldn't start or was ended without a result, or its result couldn't be saved.
    pub error: Option<String>,
    /// The last run was stopped by the user, so it left no result.
    pub stopped: bool,
    /// The saved results couldn't all be read and were set aside (kept apart from `error`, which a start clears).
    pub notice: Option<String>,
}

/// Where results are saved. One writer at a time, and each writes the list as it is by then, so the file never goes
/// back to an older list.
struct Store {
    path: Option<PathBuf>,
    gate: Mutex<()>,
    /// The thread of the newest `save_soon`.
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl Store {
    /// Outside the state's lock, which the window takes every frame: a slow disk mustn't freeze the window.
    fn save(&self, state: &Mutex<State>) -> std::io::Result<()> {
        let Some(path) = &self.path else { return Ok(()) };
        let _one = lock(&self.gate);
        let recs = lock(state).records.clone();
        save(path, &recs)
    }
}

/// The window's handle on the benchmark (`App::bench`). When the last copy goes (the window closing), a running
/// benchmark is ended and its file with it.
#[derive(Clone)]
pub struct Bench {
    pub state: Arc<Mutex<State>>,
    guard: Arc<Guard>,
    store: Arc<Store>,
}

impl Default for Bench {
    /// With the results earlier runs saved (one small file, read once).
    fn default() -> Self {
        let b = Bench::load(crate::settings::bench_path());
        // (not in the tests, which build the window many times over)
        if !cfg!(test) {
            std::thread::spawn(|| sweep(&crate::settings::bench_marker_path(), &|| true));
        }
        b
    }
}

impl Bench {
    /// With the results saved in `path`, and saving there from now on, unless that would lose some that couldn't be read.
    fn load(path: PathBuf) -> Self {
        let (records, notice, keep) = load_kept(&path);
        let b = Bench::with(records, keep.then_some(path));
        lock(&b.state).notice = notice;
        b
    }

    fn with(records: Vec<Record>, path: Option<PathBuf>) -> Self {
        Bench { state: Arc::new(Mutex::new(State { records, ..Default::default() })), guard: Arc::default(), store: Arc::new(Store { path, gate: Mutex::default(), writer: Mutex::default() }) }
    }

    /// A copy of the state to draw from, so the lock is held only for the copy.
    pub fn view(&self) -> State {
        lock(&self.state).clone()
    }

    /// "Drive benchmark 40%" while one runs, for the sidebar (shown on every page).
    pub fn status(&self) -> Option<String> {
        let st = lock(&self.state);
        let l = st.live.as_ref()?;
        Some(if l.stopping { format!("{NAME} stopping") } else { format!("{NAME} {:.0}%", l.progress() * 100.0) })
    }

    /// Forgets one saved result.
    pub fn delete(&self, at: u64) {
        lock(&self.state).records.retain(|r| r.at != at);
        self.save_soon();
    }

    /// Forgets every saved result.
    pub fn clear(&self) {
        lock(&self.state).records.clear();
        self.save_soon();
    }

    /// On a thread: these are called while the window draws.
    fn save_soon(&self) {
        let (state, store) = (self.state.clone(), self.store.clone());
        let writer = std::thread::spawn(move || {
            if let Err(e) = store.save(&state) {
                lock(&state).error = Some(format!("Couldn't save the results: {e}."));
            }
        });
        *lock(&self.store.writer) = Some(writer);
    }

    /// Cinder is closing: the write that is still going on, if any, to wait for. The newest is enough: it writes the
    /// list as it is by then.
    pub fn closing(&self) -> Option<JoinHandle<()>> {
        lock(&self.store.writer).take()
    }
}

/// Why the runner is being asked to end: nothing, the user's Stop, or the window closing.
const ASK_USER: u8 = 1;
const ASK_CLOSING: u8 = 2;

/// Owned by the window's side only, never by the runner: dropping it stops the run and waits until its file is gone.
#[derive(Default)]
struct Guard {
    asked: Arc<AtomicU8>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.asked.store(ASK_CLOSING, Relaxed);
        if let Some(t) = lock(&self.thread).take() {
            let _ = t.join();
        }
    }
}

/// A lock that outlives a panic elsewhere: the state is plain data, never left half-written.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------- the file, as the runner sees it

/// Reads and writes at a place in the benchmark's file, past the system's cache. One per thread.
pub trait Handle: Send {
    fn read_at(&mut self, buf: &mut [u8], at: u64) -> std::io::Result<usize>;
    fn write_at(&mut self, buf: &[u8], at: u64) -> std::io::Result<usize>;
    /// Returns once everything written has reached the drive.
    fn sync(&mut self) -> std::io::Result<()>;
}

/// The benchmark's temporary file on a drive. Dropping it removes whatever is left of the file.
pub trait Target: Send {
    /// One more handle on the file: a queue depth of N is N of them, each on its own thread.
    fn handle(&self) -> Result<Box<dyn Handle>, String>;
    /// The bytes the drive itself has read and written since boot; `None` when the system has no such counter.
    fn counters(&self) -> Option<[u64; 2]>;
    /// What making the file showed (copy-on-write that couldn't be turned off…).
    fn notes(&self) -> Vec<Note>;
}

impl Handle for std::fs::File {
    fn read_at(&mut self, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(self, buf, at);
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(self, buf, at);
    }

    fn write_at(&mut self, buf: &[u8], at: u64) -> std::io::Result<usize> {
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::write_at(self, buf, at);
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_write(self, buf, at);
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.sync_data()
    }
}

/// What the drive's own counters say about a test that moved `moved` bytes, from before and after it: the check
/// that the system's cache was really bypassed. Counters are [read, written].
fn verdict(write: bool, moved: u64, before: Option<[u64; 2]>, after: Option<[u64; 2]>) -> Vec<Note> {
    let (Some(a), Some(b)) = (before, after) else { return vec![Note::Unverified] };
    let (own, other) = (write as usize, !write as usize);
    let grew = |i: usize| b[i].saturating_sub(a[i]);
    let mut notes = Vec::new();
    // a tenth short is more than rounding: memory served the rest
    if (grew(own) as f64) < moved as f64 * 0.9 {
        notes.push(Note::Cached);
    }
    // someone else's work: in the other direction, or far more than the test's own (the filesystem's own
    // bookkeeping stays well under a quarter)
    let slack = (moved / 4).max(8 * MIB);
    if grew(other) > slack || grew(own) > moved.saturating_add(slack) {
        notes.push(Note::Busy);
    }
    notes
}

// ---------------------------------------------------------------- saved results

/// The saved results (see `settings::read_list`).
fn read(path: &Path) -> (Vec<Record>, usize, Option<String>) {
    crate::settings::read_list(path, 8 << 20, KEEP)
}

/// The saved results for the window, which saves over the file after the next run: a file that can't be read is
/// moved aside first, and one with entries that can't be read is copied aside, with a sentence for the page. False
/// when that failed: nothing may be saved over the file then.
fn load_kept(path: &Path) -> (Vec<Record>, Option<String>, bool) {
    let (recs, lost, broken) = read(path);
    let aside = path.with_extension("bad.json");
    // (the copy's name, not its folder: the page may end up in a screenshot)
    let kept = |what: &str, ok: bool| if ok { format!(" {what} was kept as {} beside it.", aside.file_name().unwrap_or_default().to_string_lossy()) } else { " The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.".to_string() };
    let mut keep = true;
    let said = match broken {
        Some(e) => {
            crate::diag::log(&format!("benchmark results: unreadable ({e})"));
            keep = crate::settings::set_aside(path, &aside, std::fs::rename);
            Some(format!("The saved benchmark results couldn't be read ({e}), so the list of past runs starts empty.{}", kept("The old file", keep)))
        }
        None if lost > 0 => {
            crate::diag::log(&format!("benchmark results: {lost} unreadable entries left out"));
            keep = crate::settings::set_aside(path, &aside, std::fs::copy);
            Some(format!("{lost} saved {} couldn't be read and {} left out of the past runs.{}", if lost == 1 { "result" } else { "results" }, if lost == 1 { "was" } else { "were" }, kept("A copy of the file as it was", keep)))
        }
        None => None,
    };
    (recs, said, keep)
}

/// Writes the newest `KEEP` results.
fn save(path: &Path, recs: &[Record]) -> std::io::Result<()> {
    crate::settings::save_atomic(path, &serde_json::to_vec_pretty(&recs[recs.len().saturating_sub(KEEP)..]).unwrap_or_default())
}

/// The temporary file's name; `sweep` removes nothing that isn't called this.
pub fn file_name() -> String {
    format!("cinder-benchmark-{}.tmp", std::process::id())
}

/// Whether a temporary file is known to be gone: its folder can be reached and the file isn't in it. On a drive
/// that's unplugged neither can be looked at, and the file is still there when the drive is back. (A file that
/// keeps its name is in a folder of Cinder's own for this: the folder a drive is mounted at can be there without
/// the drive.)
pub fn gone(file: &Path) -> bool {
    file.parent().is_some_and(|d| d.is_dir()) && matches!(std::fs::symlink_metadata(file), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// Notes in `marker` that the temporary file `file` exists under a name (`on`), or that it no longer does. One
/// file to a line: an earlier run's file may still be noted there, waiting for its drive to come back.
pub fn mark(marker: &Path, file: &Path, on: bool) -> std::io::Result<()> {
    let (name, old) = (file.to_string_lossy(), std::fs::read_to_string(marker).unwrap_or_default());
    let mut lines: Vec<&str> = old.lines().filter(|l| *l != name).collect();
    if on {
        lines.push(&name);
    }
    if lines.is_empty() {
        let _ = std::fs::remove_file(marker);
        return Ok(());
    }
    // (the newest few: `sweep` doesn't read a note that has grown past all sense)
    crate::settings::save_atomic(marker, lines[lines.len().saturating_sub(8)..].join("\n").as_bytes())
}

/// Removes the temporary files that a power cut, a kill or an unplugged drive left behind: `marker` names them, one
/// to a line (the platform writes it while a file exists under a name). The marker is a file anyone can edit, so
/// only a plain file with the benchmark's own kind of name is ever removed. A file that can't be reached or removed
/// yet stays noted for the next look. `idle` is asked once the marker is read: a run that noted its file there
/// had started by then, so its file is never taken for a leftover.
fn sweep(marker: &Path, idle: &dyn Fn() -> bool) {
    let Some(text) = std::fs::metadata(marker).ok().filter(|m| m.len() < 1 << 16).and_then(|_| std::fs::read_to_string(marker).ok()) else { return };
    if !idle() {
        return;
    }
    let mut waiting = Vec::new();
    for line in text.lines() {
        let file = PathBuf::from(line.trim());
        if !(file.is_absolute() && file.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("cinder-benchmark-") && n.ends_with(".tmp"))) {
            continue;
        }
        if std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            match std::fs::remove_file(&file) {
                Ok(()) => crate::diag::log("benchmark: removed the temporary file an earlier run left behind"),
                // (said once: this is tried again at every look)
                Err(_) => FAILED.call_once(|| crate::diag::log("benchmark: couldn't remove the temporary file an earlier run left behind; trying again later")),
            }
        }
        if !gone(&file) {
            waiting.push(line);
            continue;
        }
        // the folder Cinder made for the file (`win::FOLDER`) is gone too once it's empty
        if let Some(dir) = file.parent().filter(|d| d.file_name().is_some_and(|n| n == win::FOLDER)) {
            let _ = std::fs::remove_dir(dir);
        }
    }
    // (unless a run that started meanwhile has put its own there)
    let left = waiting.join("\n");
    if std::fs::read_to_string(marker).is_ok_and(|now| now == text) {
        if waiting.is_empty() {
            let _ = std::fs::remove_file(marker);
        } else if left != text {
            let _ = crate::settings::save_atomic(marker, left.as_bytes());
        }
    }
}

static FAILED: std::sync::Once = std::sync::Once::new();

// ---------------------------------------------------------------- the filesystems to pick from

/// A drive's kernel name (`Disk::name`) and the filesystems mounted from it, for every drive.
type Found = Vec<(String, Vec<Volume>)>;

/// Each drive's mounted filesystems, looked up on a worker thread while the Benchmark tab is open: asking a
/// filesystem for its free space can hang on a dead mount, which must never hold the window up. Each look first
/// removes a temporary file an earlier run had to leave behind (its drive was unplugged, and is back).
#[derive(Default)]
pub struct Volumes {
    found: Arc<Mutex<Option<Found>>>,
    asked: Option<Instant>,
}

impl Volumes {
    pub fn refresh(&mut self, disks: &[Disk], state: &Arc<Mutex<State>>) {
        // not in the tests, which draw the tab: they leave the real drives alone. One worker at a time: it holds
        // the other clone of `found` until it's done, so a lookup stuck on a dead mount can't pile up threads
        if !cfg!(test) && Arc::strong_count(&self.found) == 1 && self.asked.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.asked = Some(Instant::now());
            let (found, state) = (self.found.clone(), state.clone());
            let names: Vec<String> = disks.iter().map(|d| d.name.clone()).collect();
            std::thread::spawn(move || {
                sweep(&crate::settings::bench_marker_path(), &|| lock(&state).live.is_none());
                let all = crate::sys::volumes::scan(&names);
                *lock(&found) = Some(all);
            });
        }
    }

    /// The filesystems on the drive `name` (`Disk::name`); `None` until the first look is back.
    pub fn of(&self, name: &str) -> Option<Vec<Volume>> {
        Some(lock(&self.found).as_ref()?.iter().find(|d| d.0 == name).map(|d| d.1.clone()).unwrap_or_default())
    }

    #[cfg(test)]
    pub fn set(&self, all: Option<Found>) {
        *lock(&self.found) = all;
    }
}

// ---------------------------------------------------------------- the runner

/// How long the runner's waits are: `tick` between two looks at a running test, `unit` for one second of the plan
/// (tests hand in short ones).
#[derive(Clone, Copy)]
struct Timing {
    tick: Duration,
    unit: Duration,
}

const REAL: Timing = Timing { tick: Duration::from_millis(100), unit: Duration::from_secs(1) };

/// Starts the benchmark on its own thread; `Err` says why it can't run. Only ever called from the user's
/// confirmation, and under the window's lock on the readings: it must not take that lock itself (the runner's
/// thread does, briefly, for the drive's temperature).
pub fn start(b: &Bench, plan: Plan, shared: Arc<Mutex<Shared>>, ctx: egui::Context) -> Result<(), String> {
    // one heavy job at a time: a stress test's figures and a benchmark's would spoil each other. (Checked here and
    // not in `launch`, whose tests run beside others that may hold the tag.)
    if let Some(what) = crate::activity::heavy() {
        return Err(format!("{what} is running. Stop it before starting a drive benchmark."));
    }
    let (volume, name, key) = (plan.volume.clone(), plan.disk.name.clone(), plan.disk.key.clone());
    let make = move |size: u64| crate::sys::volumes::open(&volume, &name, size);
    let probe = move || drive_temp(&lock(&shared), &key);
    launch(b, plan, move || ctx.request_repaint(), make, probe, REAL)
}

/// The temperature of the drive `key` (`Disk::key`) as last read, where this PC reports one. By its key, not its
/// place in the list: a drive plugged in mid-run shifts the places.
fn drive_temp(data: &Shared, key: &str) -> Option<f32> {
    data.info.disks.iter().position(|d| d.key == key).and_then(|i| data.now.disk_temps.get(i).copied()).filter(|t| t.is_finite())
}

/// `start`, with the file to make, the temperature to read and the waits to use (tests hand in their own).
fn launch(b: &Bench, plan: Plan, repaint: impl Fn() + Send + 'static, make: impl FnOnce(u64) -> Result<Box<dyn Target>, String> + Send + 'static, probe: impl Fn() -> Option<f32> + Send + 'static, timing: Timing) -> Result<(), String> {
    let specs = plan.specs();
    if specs.is_empty() {
        return Err("Pick at least one test to run.".into());
    }
    let mut state = lock(&b.state);
    if state.live.is_some() {
        return Err("A drive benchmark is already running.".into());
    }
    (state.error, state.stopped) = (None, false);
    state.live = Some(Live { plan: plan.clone(), specs, filling: true, ..Default::default() });
    drop(state);
    b.guard.asked.store(0, Relaxed);
    let (state, asked, store) = (b.state.clone(), b.guard.asked.clone(), b.store.clone());
    let thread = std::thread::Builder::new().name("bench".into()).spawn(move || run(&state, &asked, &plan, &repaint, make, &probe, &store, timing));
    match thread {
        Ok(t) => *lock(&b.guard.thread) = Some(t),
        Err(e) => {
            lock(&b.state).live = None;
            return Err(format!("Couldn't start the benchmark: {e}."));
        }
    }
    Ok(())
}

/// Asks a running benchmark to stop. A stopped run keeps no result: half a run says nothing that can be compared.
pub fn stop(b: &Bench) {
    if let Some(l) = &mut lock(&b.state).live {
        l.stopping = true;
        // the window closing outranks Stop
        let _ = b.guard.asked.compare_exchange(0, ASK_USER, Relaxed, Relaxed);
    }
}

/// However the runner's thread ends, a panic included, no benchmark is running any more. (The file, declared after
/// this in `run`, is dropped first.) Only this clears `live`, as the runner's last act.
struct Cleanup<'a>(&'a Mutex<State>, &'a dyn Fn());

impl Drop for Cleanup<'_> {
    fn drop(&mut self) {
        crate::activity::set_bench(None);
        #[cfg(windows)]
        crate::stress::stay_awake(false);
        lock(self.0).live = None;
        (self.1)();
    }
}

/// The runner's thread: makes and fills the file, runs each test between two looks at the drive's counters, and
/// files the result.
#[allow(clippy::too_many_arguments)]
fn run(state: &Mutex<State>, asked: &AtomicU8, plan: &Plan, repaint: &dyn Fn(), make: impl FnOnce(u64) -> Result<Box<dyn Target>, String>, probe: &dyn Fn() -> Option<f32>, store: &Store, timing: Timing) {
    let _cleanup = Cleanup(state, repaint);
    crate::activity::set_bench(Some(NAME));
    #[cfg(windows)]
    crate::stress::stay_awake(true);
    let (size, specs, began) = (plan.size_mib * MIB, plan.specs(), Instant::now());
    // in the log before the load starts (never the folder or the drive's key: the log goes into test reports)
    crate::diag::log(&format!("drive benchmark starting: {} MiB file, {} tests of {} s", plan.size_mib, specs.len(), plan.secs));
    let target = match make(size) {
        Ok(t) => t,
        Err(e) => {
            crate::diag::log(&format!("drive benchmark couldn't start: {e}"));
            lock(state).error = Some(e);
            return;
        }
    };
    let v = &plan.volume;
    let spanned = v.disks.len() > 1;
    let mut rec = Record {
        // (what the page tells runs apart by: never the same twice)
        at: crate::tune::unix_now().max(lock(state).records.iter().map(|r| r.at + 1).max().unwrap_or(0)),
        when: crate::sampler::stamp(false),
        drive: plan.disk.key.clone(),
        model: plan.disk.model.clone(),
        kind: plan.disk.kind.into(),
        size_gb: plan.disk.size_gb,
        fs: v.fs.clone(),
        os: OS.into(),
        size_mib: plan.size_mib,
        secs: plan.secs,
        qd: plan.qd,
        cap_mib: plan.cap_mib,
        warn_c: plan.disk.warn_c,
        free_pct: (v.total > 0).then(|| v.free as f32 / v.total as f32 * 100.0),
        version: env!("CARGO_PKG_VERSION").into(),
        ..Default::default()
    };
    rec.notes = v.notes.clone();
    rec.notes.extend(target.notes());
    rec.notes.extend((plan.disk.kind == "USB drive").then_some(Note::Usb));
    rec.notes.extend(spanned.then_some(Note::Spanned));
    rec.notes.extend(rec.free_pct.filter(|p| *p < 15.0).map(|_| Note::Full));
    rec.temp_start = probe();
    let mut hottest = rec.temp_start;
    // one look at a running step: how far it is, how fast, and how warm the drive is
    let mut look = |frac: f32, mbs: f32| {
        let temp = probe();
        hottest = match (hottest, temp) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(l) = &mut lock(state).live {
            (l.frac, l.mbs, l.temp) = (frac, Some(mbs), temp);
            // (a point per look: 30 s of test is 300 of them)
            if l.trace.len() < 2000 {
                l.trace.push(mbs);
            }
        }
        repaint();
    };
    let halt = 'run: {
        if let Err(h) = engine::fill(&*target, size, timing.tick, asked, &mut look) {
            break 'run Some(h);
        }
        for (i, spec) in specs.iter().enumerate() {
            if let Some(l) = &mut lock(state).live {
                (l.filling, l.frac, l.mbs) = (false, 0.0, None);
                l.trace.clear();
            }
            let job = engine::Job { spec: *spec, size, secs: timing.unit.mul_f32(plan.secs as f32), warm: timing.unit.mul_f32(warm_secs(plan.secs)), cap: plan.cap_mib * MIB, tick: timing.tick, seed: i as u64 + 1 };
            // a spanned volume's work is spread over drives whose counters this one's can't speak for
            let before = if spanned { None } else { target.counters() };
            match engine::test(&*target, &job, asked, &mut look) {
                Ok((mut t, moved)) => {
                    t.notes.extend(verdict(spec.kind.write(), moved, before, target.counters()));
                    if let Some(l) = &mut lock(state).live {
                        l.done.push(t.clone());
                        l.frac = 0.0;
                    }
                    rec.tests.push(t);
                }
                Err(h) => break 'run Some(h),
            }
        }
        None
    };
    // the file goes before anything is said about the run
    drop(target);
    (rec.ran_s, rec.temp_max) = (began.elapsed().as_secs_f32(), hottest);
    if let (Some(t), Some(warn)) = (rec.temp_max, rec.warn_c) && t >= warn {
        rec.notes.push(Note::Hot);
    }
    match halt {
        Some(engine::Halt::Stopped) => {
            crate::diag::log("drive benchmark stopped: no result kept");
            lock(state).stopped = true;
            return;
        }
        Some(engine::Halt::Slept) => {
            crate::diag::log("drive benchmark ended: the PC slept");
            lock(state).error = Some("The PC slept or stood still for a while during the benchmark, so Cinder ended it. No result was kept.".into());
            return;
        }
        // a drive that fails a read or a write has said something about itself: that is kept
        Some(engine::Halt::Failed(e)) => rec.error = e,
        None => {}
    }
    crate::diag::log(&format!("drive benchmark ended after {:.0} s: {}", rec.ran_s, if rec.error.is_empty() { "ran through" } else { &rec.error }));
    {
        let mut st = lock(state);
        st.records.push(rec.clone());
        let extra = st.records.len().saturating_sub(KEEP);
        st.records.drain(..extra);
        st.last = Some(rec.at);
    }
    if let Err(e) = store.save(state) {
        lock(state).error = Some(format!("Couldn't save the result: {e}."));
    }
}

// ---------------------------------------------------------------- made-up state for tests and screenshots

/// Which state `demo` (and `pages::bench::demo`) puts on screen.
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Demo {
    /// The set-up, with past runs below.
    Idle,
    /// The dialog a run starts through, over the set-up.
    Confirm,
    /// A run three tests in.
    Running,
    /// The newest run's result on top.
    Finished,
    /// Two past runs ticked and compared.
    Compare,
}

/// A made-up finished run on `disk`, `speed` times as fast as the plainest one.
#[cfg(test)]
pub fn demo_record(disk: &Disk, at: u64, when: &str, size_mib: u64, speed: f64) -> Record {
    let test = |kind: Kind, qd: u32, mbs: f64, ms: f64| {
        let secs = 5.0;
        let ops = (mbs * speed * 1e6 * secs / kind.block() as f64) as u64;
        // a slow sequential test finishes too few requests for the far percentiles: they stay unsaid
        let p = |i: usize, x: f64| (ops >= PCTS[i].1).then_some(ms / speed * x);
        TestResult { kind, qd, bytes: ops * kind.block(), ops, secs, avg_ms: Some(ms / speed), p50: p(0, 0.94), p95: p(1, 1.6), p99: p(2, 2.4), p999: p(3, 6.5), notes: Vec::new() }
    };
    let tests = vec![
        test(Kind::SeqRead, 1, 2410.0, 0.43),
        test(Kind::SeqRead, SEQ_QD, 3480.0, 2.4),
        test(Kind::SeqWrite, 1, 1950.0, 0.54),
        test(Kind::SeqWrite, SEQ_QD, 2890.0, 2.9),
        test(Kind::RndRead, 1, 62.0, 0.066),
        test(Kind::RndRead, 32, 1210.0, 0.108),
        test(Kind::RndWrite, 1, 148.0, 0.028),
        test(Kind::RndWrite, 32, 980.0, 0.134),
    ];
    Record {
        at,
        when: when.into(),
        drive: disk.key.clone(),
        model: disk.model.clone(),
        kind: disk.kind.into(),
        size_gb: disk.size_gb,
        fs: "ext4".into(),
        os: "Linux".into(),
        size_mib,
        secs: 5,
        qd: 32,
        cap_mib: cap_mib(size_mib),
        tests,
        temp_start: Some(41.0),
        temp_max: Some(58.0),
        warn_c: disk.warn_c,
        free_pct: Some(52.0),
        version: env!("CARGO_PKG_VERSION").into(),
        ran_s: 51.0,
        ..Default::default()
    }
}

/// A made-up benchmark state on `disk`: three past runs (one cut short by a read error, one with a cached test),
/// and for `Running` a run three tests in. Nothing runs and nothing is saved.
#[cfg(test)]
pub fn demo(phase: Demo, plan: &Plan) -> Bench {
    let d = &plan.disk;
    let mut old = demo_record(d, 1_797_000_000, "2026-12-11 19:02:10", 4096, 0.93);
    old.tests[1].notes = vec![Note::Cached];
    let mut failed = demo_record(d, 1_797_300_000, "2026-12-15 08:40:55", 1024, 1.0);
    failed.tests.truncate(2);
    failed.error = "Reading failed 412 MiB into the file: Input/output error (os error 5)".into();
    let mut new = demo_record(d, 1_797_600_000, "2026-12-18 21:14:31", 1024, 1.0);
    for r in [&mut old, &mut failed, &mut new] {
        r.notes = vec![Note::Encrypted];
    }
    let b = Bench::with(vec![old, failed, new.clone()], None);
    let mut st = lock(&b.state);
    match phase {
        Demo::Idle | Demo::Confirm | Demo::Compare => {}
        Demo::Finished => st.last = Some(new.at),
        Demo::Running => {
            let trace = (0..40).map(|i| 58.0 + ((i * 7) % 11) as f32).collect();
            st.live = Some(Live { plan: plan.clone(), specs: plan.specs(), done: new.tests[..4].to_vec(), filling: false, frac: 0.6, mbs: Some(62.4), trace, temp: Some(47.0), stopping: false });
        }
    }
    drop(st);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64};

    /// What a fake file does wrong, if anything.
    #[derive(Clone, Copy, PartialEq)]
    enum Fault {
        None,
        /// The drive's counters don't move: everything came from the cache.
        Cached,
        /// This PC has no counters.
        NoCounters,
        /// A 4 KiB write fails (the fill and the sequential tests get through).
        WriteError,
    }

    /// A file that isn't there: every request "works" after a moment, and counts as the drive's own.
    struct Fake {
        fault: Fault,
        size: u64,
        /// The drive's counters, [read, written], and every byte ever written.
        moved: Arc<[AtomicU64; 2]>,
        /// A request reached past the file's end or off a block boundary.
        bad: Arc<AtomicBool>,
        dropped: Arc<AtomicBool>,
    }

    struct FakeHandle {
        fault: Fault,
        size: u64,
        moved: Arc<[AtomicU64; 2]>,
        bad: Arc<AtomicBool>,
    }

    impl FakeHandle {
        fn go(&mut self, len: usize, at: u64, write: bool) -> std::io::Result<usize> {
            if !at.is_multiple_of(len as u64) || at + len as u64 > self.size {
                self.bad.store(true, Relaxed);
            }
            if write && len == 4096 && self.fault == Fault::WriteError {
                return Err(std::io::Error::other("made-up write error"));
            }
            // slow enough that a test takes many looks, fast enough for hundreds of requests
            std::thread::sleep(Duration::from_micros(if len == 4096 { 20 } else { 200 }));
            self.moved[write as usize].fetch_add(len as u64, Relaxed);
            Ok(len)
        }
    }

    impl Handle for FakeHandle {
        fn read_at(&mut self, buf: &mut [u8], at: u64) -> std::io::Result<usize> {
            self.go(buf.len(), at, false)
        }
        fn write_at(&mut self, buf: &[u8], at: u64) -> std::io::Result<usize> {
            self.go(buf.len(), at, true)
        }
        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Target for Fake {
        fn handle(&self) -> Result<Box<dyn Handle>, String> {
            Ok(Box::new(FakeHandle { fault: self.fault, size: self.size, moved: self.moved.clone(), bad: self.bad.clone() }))
        }
        fn counters(&self) -> Option<[u64; 2]> {
            match self.fault {
                Fault::NoCounters => None,
                Fault::Cached => Some([0, 0]),
                _ => Some([self.moved[0].load(Relaxed), self.moved[1].load(Relaxed)]),
            }
        }
        fn notes(&self) -> Vec<Note> {
            Vec::new()
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.dropped.store(true, Relaxed);
        }
    }

    /// What a fake run leaves behind to look at.
    struct Seen {
        moved: Arc<[AtomicU64; 2]>,
        bad: Arc<AtomicBool>,
        dropped: Arc<AtomicBool>,
    }

    fn disk() -> Disk {
        Disk { name: "nvme0n1".into(), model: "Example SSD 1TB".into(), size_gb: 1000.2, warn_c: Some(70.0), kind: "NVMe SSD", key: "example-key".into() }
    }

    fn plan() -> Plan {
        let volume = Volume { label: "/home".into(), fs: "ext4".into(), free: 400 << 30, total: 900 << 30, disks: vec!["nvme0n1".into()], ..Default::default() };
        Plan { disk: disk(), volume, size_mib: 8, secs: 5, qd: 4, tests: [true; 4], cap_mib: 1 << 20 }
    }

    /// One "second" of the plan is 4 ms here: a test warms up for 4 ms and measures for 20.
    const FAST: Timing = Timing { tick: Duration::from_millis(1), unit: Duration::from_millis(4) };

    fn go(b: &Bench, plan: Plan, fault: Fault, temp: Option<f32>) -> Seen {
        let seen = Seen { moved: Arc::default(), bad: Arc::default(), dropped: Arc::default() };
        let (moved, bad, dropped) = (seen.moved.clone(), seen.bad.clone(), seen.dropped.clone());
        let make = move |size: u64| Ok::<Box<dyn Target>, String>(Box::new(Fake { fault, size, moved, bad, dropped }));
        launch(b, plan, || {}, make, move || temp, FAST).unwrap();
        seen
    }

    fn wait_for(what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(30), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let path = crate::settings::home().join(format!("bench-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_whole_run_files_every_test_and_saves_it() {
        let path = scratch("run");
        let b = Bench::with(Vec::new(), Some(path.clone()));
        let seen = go(&b, plan(), Fault::None, Some(44.0));
        // while it runs the sidebar says so, and a second one can't start
        assert!(b.status().is_some_and(|s| s.starts_with("Drive benchmark ")));
        assert_eq!(launch(&b, plan(), || {}, |_| Err("unused".into()), || None, FAST).unwrap_err(), "A drive benchmark is already running.");
        wait_for("the run", || b.view().live.is_none());
        let st = b.view();
        assert!(st.error.is_none() && !st.stopped, "{:?}", st.error);
        let r = &st.records[0];
        assert_eq!(st.last, Some(r.at));
        // every kind at queue depth 1 and at its higher one, in order
        let ran: Vec<(Kind, u32)> = r.tests.iter().map(|t| (t.kind, t.qd)).collect();
        assert_eq!(ran, [(Kind::SeqRead, 1), (Kind::SeqRead, 8), (Kind::SeqWrite, 1), (Kind::SeqWrite, 8), (Kind::RndRead, 1), (Kind::RndRead, 4), (Kind::RndWrite, 1), (Kind::RndWrite, 4)]);
        for t in &r.tests {
            // the fake drive's counters match, so nothing is in doubt; and the figures add up
            assert!(t.notes.is_empty() && t.ops > 0 && t.bytes == t.ops * t.kind.block() && t.secs > 0.0, "{t:?}");
            assert!(t.mbs().unwrap() > 0.0 && t.iops().unwrap() > 0.0 && t.avg_ms.unwrap() > 0.0);
            // a percentile is there exactly when enough requests ran to state it
            for ((_, need), p) in PCTS.iter().zip(t.pcts()) {
                assert_eq!(p.is_some(), t.ops >= *need, "{t:?}");
            }
        }
        // the set-up, the drive and the temperature went into the record; the folder and the label didn't
        assert_eq!((r.drive.as_str(), r.model.as_str(), r.kind.as_str(), r.fs.as_str(), r.size_mib, r.secs, r.qd), ("example-key", "Example SSD 1TB", "NVMe SSD", "ext4", 8, 5, 4));
        assert_eq!((r.temp_start, r.temp_max, r.warn_c, r.version.as_str(), r.error.as_str()), (Some(44.0), Some(44.0), Some(70.0), env!("CARGO_PKG_VERSION"), ""));
        assert!(r.notes.is_empty() && r.free_pct.is_some_and(|p| (44.0..45.0).contains(&p)), "{r:?}");
        // the file was filled first (8 MiB), every request stayed inside it, and it was let go
        assert!(seen.moved[1].load(Relaxed) >= 8 * MIB && !seen.bad.load(Relaxed) && seen.dropped.load(Relaxed));
        // nothing is tagged as running any more, and the result survives a restart
        assert!(b.status().is_none());
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("/home") && saved.contains("\"drive\": \"example-key\""), "{saved}");
        let (again, notice, _) = load_kept(&path);
        assert_eq!((again.as_slice(), notice), (st.records.as_slice(), None));
        let _ = std::fs::remove_file(&path);
    }

    #[cfg(windows)]
    #[test]
    fn windows_stays_awake_for_as_long_as_a_benchmark_runs() {
        use std::sync::atomic::AtomicU32;
        use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
        // the runner's thread asks for it, and only that thread can say what it asked for: setting it anew gives the old
        // SAFETY: only sets flags that belong to the calling thread
        let was = |now: u32| unsafe { SetThreadExecutionState(now) };
        let b = Bench::with(Vec::new(), None);
        let (during, after) = (Arc::new(AtomicU32::new(u32::MAX)), Arc::new(AtomicU32::new(u32::MAX)));
        let (d, a, state) = (during.clone(), after.clone(), b.state.clone());
        let seen = Seen { moved: Arc::default(), bad: Arc::default(), dropped: Arc::default() };
        let (moved, bad, dropped) = (seen.moved.clone(), seen.bad.clone(), seen.dropped.clone());
        let make = move |size: u64| Ok::<Box<dyn Target>, String>(Box::new(Fake { fault: Fault::None, size, moved, bad, dropped }));
        // (the window is told once more when the run is over)
        let repaint = move || if lock(&state).live.is_none() { a.store(was(ES_CONTINUOUS), Relaxed) };
        launch(&b, plan(), repaint, make, move || { d.fetch_and(was(ES_CONTINUOUS | ES_SYSTEM_REQUIRED), Relaxed); None }, FAST).unwrap();
        wait_for("the end", || after.load(Relaxed) != u32::MAX);
        assert_eq!((during.load(Relaxed), after.load(Relaxed)), (ES_CONTINUOUS | ES_SYSTEM_REQUIRED, ES_CONTINUOUS));
    }

    #[test]
    fn stopping_mid_test_keeps_no_result() {
        let b = Bench::with(Vec::new(), None);
        // long tests, so Stop lands inside one
        let seen = go(&b, Plan { secs: 30, ..plan() }, Fault::None, None);
        wait_for("the first test to finish", || b.view().live.is_none_or(|l| !l.done.is_empty()));
        stop(&b);
        assert!(b.view().live.is_none_or(|l| l.stopping));
        wait_for("the stop", || b.view().live.is_none());
        let st = b.view();
        assert!(st.stopped && st.records.is_empty() && st.last.is_none() && st.error.is_none());
        assert!(seen.dropped.load(Relaxed), "the file is gone");
        // the next run starts clean
        go(&b, plan(), Fault::None, None);
        assert!(!b.view().stopped);
        wait_for("the second run", || b.view().live.is_none());
        assert_eq!(b.view().records.len(), 1);
    }

    #[test]
    fn a_result_deleted_just_before_closing_is_gone() {
        let dir = crate::tune::TestDir::new("bench-closing");
        let path = dir.join("results.json");
        let b = Bench::with(vec![Record { at: 1, ..Default::default() }, Record { at: 2, ..Default::default() }], Some(path.clone()));
        b.store.save(&b.state).unwrap();
        assert!(b.closing().is_none());
        // a disk that takes its time over the write before this one
        let store = b.store.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _busy = lock(&store.gate);
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(200));
        });
        rx.recv().unwrap();
        b.delete(1);
        b.closing().expect("a write to wait for").join().unwrap();
        assert_eq!(load_kept(&path).0.iter().map(|r| r.at).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn closing_the_window_ends_a_run_and_its_file() {
        let b = Bench::with(Vec::new(), None);
        let seen = go(&b, Plan { secs: 30, ..plan() }, Fault::None, None);
        let state = b.state.clone();
        // the last handle going is the window closing: it waits for the runner
        drop(b);
        let st = lock(&state);
        assert!(st.live.is_none() && st.records.is_empty() && seen.dropped.load(Relaxed));
    }

    #[test]
    fn a_write_error_is_recorded_with_what_ran_before_it() {
        let b = Bench::with(Vec::new(), None);
        let seen = go(&b, plan(), Fault::WriteError, None);
        wait_for("the run", || b.view().live.is_none());
        let st = b.view();
        let r = &st.records[0];
        // the sequential tests and the random reads got through; the first 4 KiB write failed
        assert_eq!(r.tests.len(), 6);
        assert!(r.error.starts_with("Writing failed ") && r.error.ends_with(" MiB into the file: made-up write error"), "{}", r.error);
        assert!(st.error.is_none() && !st.stopped && st.last == Some(r.at) && seen.dropped.load(Relaxed));
        // no temperature on this PC: none is recorded, and no heat note made up
        assert_eq!((r.temp_start, r.temp_max, r.notes.contains(&Note::Hot)), (None, None, false));
    }

    #[test]
    fn a_failed_cache_check_marks_every_test() {
        for (fault, want) in [(Fault::Cached, Note::Cached), (Fault::NoCounters, Note::Unverified)] {
            let b = Bench::with(Vec::new(), None);
            go(&b, Plan { tests: [true, true, false, false], ..plan() }, fault, Some(71.0));
            wait_for("the run", || b.view().live.is_none());
            let r = b.view().records[0].clone();
            assert_eq!(r.tests.len(), 4);
            assert!(r.tests.iter().all(|t| t.notes == [want] && t.ops > 0), "{:?}", r.tests);
            // the drive passed its warning temperature meanwhile: said once, for the run
            assert_eq!(r.notes, [Note::Hot]);
        }
        // a volume across several drives: no one drive's counters can speak for it
        let b = Bench::with(Vec::new(), None);
        let mut p = Plan { tests: [true, false, false, false], ..plan() };
        (p.volume.disks, p.volume.notes, p.volume.free, p.disk.kind) = (vec!["nvme0n1".into(), "sda".into()], vec![Note::Encrypted], 90 << 30, "USB drive");
        go(&b, p, Fault::None, None);
        wait_for("the run", || b.view().live.is_none());
        let r = b.view().records[0].clone();
        assert!(r.tests.iter().all(|t| t.notes == [Note::Unverified]), "{:?}", r.tests);
        assert_eq!(r.notes, [Note::Encrypted, Note::Usb, Note::Spanned, Note::Full]);
    }

    #[test]
    fn a_write_test_ends_at_its_byte_limit() {
        let b = Bench::with(Vec::new(), None);
        // 30 "seconds" a test, but only 16 MiB may be written by each
        let p = Plan { tests: [false, true, false, false], secs: 30, cap_mib: 16, ..plan() };
        assert_eq!(p.written_max_mib(), 8 + 2 * 16);
        let seen = go(&b, p, Fault::None, None);
        wait_for("the run", || b.view().live.is_none());
        let r = b.view().records[0].clone();
        assert_eq!(r.tests.len(), 2);
        for t in &r.tests {
            // measured, though for less than its time, and said so
            assert!(t.notes == [Note::Capped] && t.ops > 0 && t.bytes <= 16 * MIB && t.secs < 30.0 * FAST.unit.as_secs_f64(), "{t:?}");
        }
        // the fill and two tests of at most 16 MiB: never a byte more
        let written = seen.moved[1].load(Relaxed);
        assert!(written > 8 * MIB && written <= (8 + 2 * 16) * MIB, "{written}");
    }

    #[test]
    fn a_capped_write_test_is_timed_by_its_own_work() {
        let fake = Fake { fault: Fault::None, size: 8 * MIB, moved: Arc::default(), bad: Arc::default(), dropped: Arc::default() };
        // one request at a time, a limit of 10 MiB, and a look only every half second: the limit is reached long
        // before the first look
        let job = engine::Job { spec: Spec { kind: Kind::SeqWrite, qd: 1 }, size: 8 * MIB, secs: Duration::from_secs(60), warm: Duration::from_secs(60), cap: 10 * MIB, tick: Duration::from_millis(500), seed: 1 };
        let (t, moved) = engine::test(&fake, &job, &AtomicU8::new(0), &mut |_, _| {}).unwrap();
        // measuring starts with the second MiB (a fifth of the limit): that request and the eight after it count
        assert_eq!((t.notes.as_slice(), t.ops, t.bytes, moved), (&[Note::Capped][..], 9, 9 * MIB, 10 * MIB));
        // and the time is those requests' own, not the wait for the next look
        let own_ms = t.avg_ms.unwrap() * t.ops as f64;
        assert!(t.secs * 1000.0 < own_ms + 100.0, "{} s for requests that took {own_ms} ms", t.secs);
    }

    #[test]
    fn a_file_that_cant_be_made_is_an_error_not_a_result() {
        let b = Bench::with(Vec::new(), None);
        launch(&b, plan(), || {}, |_| Err("This filesystem is read-only.".into()), || None, FAST).unwrap();
        wait_for("the refusal", || b.view().live.is_none());
        let st = b.view();
        assert_eq!((st.error.as_deref(), st.records.len(), st.stopped), (Some("This filesystem is read-only."), 0, false));
        // and a plan with no test picked never starts
        assert_eq!(launch(&b, Plan { tests: [false; 4], ..plan() }, || {}, |_| Err(String::new()), || None, FAST).unwrap_err(), "Pick at least one test to run.");
    }

    #[test]
    fn another_heavy_job_keeps_a_benchmark_from_starting() {
        let b = Bench::with(Vec::new(), None);
        // (through the benchmark's own tag, which `heavy` reads like a stress test's: clearing the stress tag here
        // could take it from a stress test that another test is running. Retried: such a test may clear this one
        // for a moment. Nothing can really start here: no test is picked)
        wait_for("the refusal", || {
            crate::activity::set_bench(Some(NAME));
            start(&b, Plan { tests: [false; 4], ..plan() }, Arc::new(Mutex::new(Shared::default())), egui::Context::default()).is_err_and(|e| e.ends_with(" is running. Stop it before starting a drive benchmark."))
        });
        crate::activity::set_bench(None);
        assert!(b.view().live.is_none());
    }

    #[test]
    fn the_temperature_follows_the_drive_when_another_is_plugged_in() {
        let mut data = Shared::default();
        (data.info.disks, data.now.disk_temps) = (vec![disk(), Disk { name: "sda".into(), key: "other-key".into(), ..disk() }], vec![44.0, f32::NAN]);
        assert_eq!((drive_temp(&data, "example-key"), drive_temp(&data, "other-key"), drive_temp(&data, "gone-key")), (Some(44.0), None, None));
        // a card reader's card sorts before both: every place shifts by one, and the benchmark's drive is still read
        data.info.disks.insert(0, Disk { name: "mmcblk0".into(), key: "card-key".into(), ..disk() });
        data.now.disk_temps = vec![31.0, 45.0, f32::NAN];
        assert_eq!((drive_temp(&data, "example-key"), drive_temp(&data, "other-key")), (Some(45.0), None));
        // the list is ahead of the readings for a moment: no reading, never another drive's
        data.now.disk_temps = vec![31.0];
        assert_eq!(drive_temp(&data, "example-key"), None);
    }

    #[test]
    fn the_counters_decide_what_a_test_is_called() {
        const NONE: [Note; 0] = [];
        let gib = 1u64 << 30;
        let c = |r: u64, w: u64| Some([r, w]);
        // a read test of 1 GiB: the drive read it all (a little more is the filesystem's own)
        assert_eq!(verdict(false, gib, c(5 * gib, 0), c(6 * gib + 3 * MIB, MIB)), NONE);
        // within a tenth still counts as all of it
        assert_eq!(verdict(false, gib, c(0, 0), c(gib / 10 * 9 + MIB, 0)), NONE);
        // the drive saw half: the rest came from memory
        assert_eq!(verdict(false, gib, c(0, 0), c(gib / 2, 0)), [Note::Cached]);
        assert_eq!(verdict(true, gib, c(0, 0), c(0, 0)), [Note::Cached]);
        // a write test counts the bytes written, not read
        assert_eq!(verdict(true, gib, c(0, 7), c(0, 7 + gib)), NONE);
        // someone else wrote during a read test, or read far more than the test did
        assert_eq!(verdict(false, gib, c(0, 0), c(gib, gib / 2)), [Note::Busy]);
        assert_eq!(verdict(false, gib, c(0, 0), c(2 * gib, 0)), [Note::Busy]);
        // a small test isn't called busy over a few MiB of the system's own writing
        assert_eq!(verdict(false, 16 * MIB, c(0, 0), c(16 * MIB, 6 * MIB)), NONE);
        assert_eq!(verdict(false, 16 * MIB, c(0, 0), c(16 * MIB, 9 * MIB)), [Note::Busy]);
        // no counter before or after: not verified, never "fine"
        assert_eq!(verdict(false, gib, None, c(gib, 0)), [Note::Unverified]);
        assert_eq!(verdict(true, gib, c(0, 0), None), [Note::Unverified]);
        // a counter that went backwards (it wrapped, or the drive was swapped) reads as nothing seen
        assert_eq!(verdict(false, gib, c(9 * gib, 0), c(gib, 0)), [Note::Cached]);
    }

    #[test]
    fn space_and_write_limits_add_up() {
        let gib = 1u64 << 30;
        // a fiftieth of the filesystem is left alone, 1 GiB at least and 20 at most
        assert_eq!([margin(0), margin(8 * gib), margin(500 * gib), margin(4000 * gib)], [gib, gib, 10 * gib, 20 * gib]);
        assert!(fits(1024, 2 * gib, 8 * gib) && !fits(1024, 2 * gib - 1, 8 * gib));
        assert!(fits(16384, 26 * gib, 500 * gib) && !fits(16384, 25 * gib, 500 * gib) && !fits(u64::MAX, u64::MAX - 1, 0));
        // asked again as the file is made: 40 GiB were free when 16 GiB was picked, 20 are now. The file alone
        // would still fit, the room kept clear beside it wouldn't
        assert_eq!(room(16 * gib, Some((40 * gib, 500 * gib))), Ok(()));
        assert!(room(16 * gib, Some((20 * gib, 500 * gib))).unwrap_err().starts_with("There's no longer enough free space here"));
        // space that can't be read is never taken for enough
        assert!(room(MIB, None).unwrap_err().contains("couldn't be read"));
        // one write test: four times the file, 4 GiB at least and 32 at most
        assert_eq!(SIZES.map(cap_mib), [4096, 4096, 16384, 32768]);
        let p = Plan { size_mib: 1024, secs: 5, qd: 32, tests: [true; 4], cap_mib: cap_mib(1024), ..Default::default() };
        // the file once, then four write tests
        assert_eq!((p.specs().len(), p.written_max_mib(), p.tests_secs()), (8, 1024 + 4 * 4096, 48.0));
        let reads = Plan { tests: [true, false, true, false], ..p.clone() };
        assert_eq!((reads.specs().len(), reads.written_max_mib()), (4, 1024));
        assert_eq!(reads.specs()[3], Spec { kind: Kind::RndRead, qd: 32 });
        assert_eq!([5, 10, 30].map(warm_secs), [1.0, 2.0, 2.0]);
        assert_eq!((Kind::SeqWrite.block(), Kind::RndRead.block()), (MIB, 4096));
    }

    #[test]
    fn progress_counts_the_fill_and_each_test() {
        let mut l = Live { specs: plan().specs(), filling: true, frac: 0.5, ..Default::default() };
        assert!((l.progress() - 0.5 / 9.0).abs() < 1e-6);
        (l.filling, l.frac) = (false, 0.0);
        assert!((l.progress() - 1.0 / 9.0).abs() < 1e-6);
        (l.done, l.frac) = (vec![TestResult::default(); 7], 2.0);
        assert!((l.progress() - 1.0).abs() < 1e-6, "an overrun step never passes the end");
        // nothing measured is no figure, not a zero
        assert_eq!((TestResult::default().mbs(), TestResult::default().iops()), (None, None));
        let t = TestResult { bytes: 5_000_000_000, ops: 1000, secs: 5.0, ..Default::default() };
        assert_eq!((t.mbs(), t.iops()), (Some(1000.0), Some(200.0)));
    }

    #[test]
    fn saved_results_survive_a_restart_and_odd_files() {
        let path = scratch("store");
        let recs: Vec<Record> = (0..KEEP as u64 + 5).map(|i| demo_record(&disk(), i, "2026-12-18 21:14:31", 1024, 1.0)).collect();
        save(&path, &recs).unwrap();
        // bounded: the newest are kept
        let (back, notice, _) = load_kept(&path);
        assert_eq!((back.len(), back[0].at, back.last().unwrap().at, notice), (KEEP, 5, KEEP as u64 + 4, None));
        // (what a result is told by and made of; times are saved to the nanosecond, which made-up ones here aren't)
        let made_of = |r: &Record| (r.at, r.model.clone(), r.notes.clone(), r.tests.iter().map(|t| (t.kind, t.qd, t.ops, t.bytes, t.p999.is_some())).collect::<Vec<_>>());
        assert_eq!(made_of(&back[0]), made_of(&recs[5]));
        // entries from a newer Cinder, or mangled ones, are left out and said; the file is copied aside
        let odd = serde_json::json!([recs[0], {"at": 9, "tests": [{"kind": "SeqRead", "notes": ["NotInvented"]}]}, 7, {"at": "soon"}, {"at": 11, "surprise": true}]);
        std::fs::write(&path, serde_json::to_vec(&odd).unwrap()).unwrap();
        let (back, notice, _) = load_kept(&path);
        assert_eq!(back.iter().map(|r| r.at).collect::<Vec<_>>(), [0, 11]);
        let notice = notice.unwrap();
        assert!(notice.starts_with("3 saved results couldn't be read and were left out of the past runs.") && notice.contains(".bad.json beside it"), "{notice}");
        assert!(!notice.contains("cinder-test-home"), "no folder on screen: {notice}");
        // a file that isn't JSON at all is moved aside, and the list starts empty
        std::fs::write(&path, b"{ not json").unwrap();
        let (back, notice, _) = load_kept(&path);
        assert!(back.is_empty() && notice.unwrap().starts_with("The saved benchmark results couldn't be read (") && !path.exists());
        // nothing saved yet is nothing to say
        assert_eq!(load_kept(&path), (Vec::new(), None, true));
        // the copy taken before that one is still there, under a name of its own
        let ours = format!("{}.bad", path.file_stem().unwrap().to_string_lossy());
        let copies: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&ours)).map(|e| e.path()).collect();
        assert_eq!(copies.len(), 2, "{copies:?}");
        copies.iter().for_each(|c| std::fs::remove_file(c).unwrap());
    }

    #[test]
    fn results_that_cant_be_set_aside_are_never_written_over() {
        let path = scratch("stuck");
        // something lies where the copy would go, so neither a rename nor a copy gets there
        let aside = path.with_extension("bad.json");
        std::fs::create_dir_all(aside.join("x")).unwrap();
        let good = serde_json::to_string(&demo_record(&disk(), 1, "2026-12-18 21:14:31", 1024, 1.0)).unwrap();
        for (text, left) in [("{ not json".to_string(), 0), (format!("[{good}, {{\"at\": \"soon\"}}]"), 1)] {
            std::fs::write(&path, &text).unwrap();
            let b = Bench::load(path.clone());
            let st = b.view();
            assert!(st.records.len() == left && st.notice.as_deref().is_some_and(|n| n.ends_with(" The old file couldn't be set aside, so it's left as it is and nothing is saved until Cinder is restarted.")), "{:?}", st.notice);
            // a finished run and a deleted result, which save the list: the file stays as it was
            go(&b, plan(), Fault::None, None);
            wait_for("the run", || b.view().live.is_none());
            b.delete(1);
            b.store.save(&b.state).unwrap();
            assert!(b.view().records.len() == 1 && b.view().error.is_none());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
        let _ = (std::fs::remove_file(&path), std::fs::remove_dir_all(&aside));
    }

    #[test]
    fn deleting_and_clearing_reach_the_file() {
        let path = scratch("delete");
        let recs: Vec<Record> = (1..=3).map(|i| demo_record(&disk(), i, "2026-12-18 21:14:31", 1024, 1.0)).collect();
        let b = Bench::with(recs, Some(path.clone()));
        b.delete(2);
        assert_eq!(b.view().records.iter().map(|r| r.at).collect::<Vec<_>>(), [1, 3]);
        wait_for("the save", || read(&path).0.iter().map(|r| r.at).collect::<Vec<_>>() == [1, 3]);
        b.clear();
        assert!(b.view().records.is_empty());
        wait_for("the save", || std::fs::read_to_string(&path).is_ok_and(|s| s.trim() == "[]"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_leftover_file_is_swept_but_nothing_else_is() {
        let dir = crate::settings::home().join(format!("bench-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let folder = std::path::absolute(dir.join(win::FOLDER)).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let marker = dir.join("benchmark-running");
        // a power cut left the file and its marker: both go, and the folder made for it
        let left = folder.join("cinder-benchmark-4242.tmp");
        std::fs::write(&left, b"x").unwrap();
        std::fs::write(&marker, left.to_str().unwrap()).unwrap();
        sweep(&marker, &|| true);
        assert!(!left.exists() && !marker.exists() && !folder.exists());
        // a marker that names anything else removes nothing but itself
        let other = std::path::absolute(dir.join("notes.txt")).unwrap();
        std::fs::write(&other, b"keep").unwrap();
        for named in [other.to_str().unwrap().to_string(), "cinder-benchmark-1.tmp".to_string(), dir.to_str().unwrap().to_string(), String::new()] {
            std::fs::write(&marker, &named).unwrap();
            sweep(&marker, &|| true);
            assert!(other.exists() && dir.exists() && !marker.exists(), "{named}");
        }
        // no marker: nothing to do
        sweep(&marker, &|| true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_leftover_on_a_drive_that_isnt_there_stays_noted() {
        let dir = crate::settings::home().join(format!("bench-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("benchmark-running");
        // the drive was unplugged mid-run: its folder isn't there to look in, and the file is still on it. (The
        // folder it was mounted at is, empty: a drive mounted by hand, and not mounted since the power cut)
        let away = std::path::absolute(dir.join("unplugged").join(win::FOLDER).join("cinder-benchmark-4242.tmp")).unwrap();
        std::fs::create_dir_all(dir.join("unplugged")).unwrap();
        std::fs::write(&marker, away.to_str().unwrap()).unwrap();
        sweep(&marker, &|| true);
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), away.to_str().unwrap(), "the note waits for the drive");
        // the drive is back: the file goes, then the folder made for it and the note
        std::fs::create_dir_all(away.parent().unwrap()).unwrap();
        std::fs::write(&away, b"x").unwrap();
        sweep(&marker, &|| true);
        assert!(!away.exists() && !away.parent().unwrap().exists() && !marker.exists());
        // two files noted, one of them on a drive that isn't there: the other goes, and only the first stays noted
        let here = std::path::absolute(dir.join("cinder-benchmark-7.tmp")).unwrap();
        std::fs::write(&here, b"x").unwrap();
        mark(&marker, &away, true).unwrap();
        mark(&marker, &here, true).unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), format!("{}\n{}", away.display(), here.display()));
        // (not while a run is going: the file noted there may be its own)
        sweep(&marker, &|| false);
        assert!(here.exists());
        sweep(&marker, &|| true);
        assert!(!here.exists() && dir.exists());
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), away.to_str().unwrap());
        // a file is known to be gone only where its folder can be looked into
        assert!(gone(&here) && !gone(&away));
        // a run that ends takes its own line out, and the note goes with its last line
        mark(&marker, &here, true).unwrap();
        mark(&marker, &away, false).unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), here.to_str().unwrap());
        mark(&marker, &here, false).unwrap();
        assert!(!marker.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A small real benchmark, for a PC with a drive to spare a moment: makes a 64 MiB file in the folder named by
    /// CINDER_BENCH_DIR (an empty throwaway one), writes at most 224 MiB, and checks the file is gone afterwards.
    /// `CINDER_BENCH_DIR=$(mktemp -d ~/cinder-bench.XXXXXX) cinder-<hash> --ignored a_small_real_benchmark --nocapture`
    /// (the note of the file's name goes under the system's temporary folder for an instant: point TMPDIR, or TEMP
    /// on Windows, at a throwaway folder too to keep even that out of the way)
    #[test]
    #[ignore]
    fn a_small_real_benchmark_leaves_no_file() {
        let dir = PathBuf::from(std::env::var_os("CINDER_BENCH_DIR").expect("set CINDER_BENCH_DIR to an empty throwaway folder"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "the folder must be empty");
        let (name, volume) = crate::sys::volumes::volume_at(&dir).expect("no local drive found under that folder");
        println!("filesystem: {}, drives under it: {}, refused: {:?}, restricted: {}, notes: {:?}", volume.fs, volume.disks.len(), volume.refused, volume.restricted, volume.notes);
        assert!(volume.refused.is_none() && fits(64, volume.free, volume.total));
        let p = Plan { disk: Disk { name: name.clone(), ..disk() }, volume: volume.clone(), size_mib: 64, secs: 2, qd: 4, tests: [true; 4], cap_mib: 40 };
        assert!(p.written_max_mib() <= 256);
        let b = Bench::with(Vec::new(), None);
        let make = move |size: u64| crate::sys::volumes::open(&volume, &name, size);
        launch(&b, p, || {}, make, || None, REAL).unwrap();
        // (a slow drive takes a while over 64 MiB and eight tests)
        let began = Instant::now();
        while b.view().live.is_some() {
            assert!(began.elapsed() < Duration::from_secs(300), "the run didn't end");
            std::thread::sleep(Duration::from_millis(200));
        }
        let st = b.view();
        assert!(st.error.is_none(), "{:?}", st.error);
        let r = &st.records[0];
        println!("ran {:.1} s, run notes {:?}, error {:?}", r.ran_s, r.notes, r.error);
        for t in &r.tests {
            let ms = |x: Option<f64>| x.map_or("too few".to_string(), |x| format!("{x:.3}"));
            println!("{:16} QD{:<2} {:>9.1} MB/s {:>9.0} IOPS  avg {} p50 {} p95 {} p99 {} p99.9 {} ms  {:?}", t.kind.name(), t.qd, t.mbs().unwrap_or(f64::NAN), t.iops().unwrap_or(f64::NAN), ms(t.avg_ms), ms(t.p50), ms(t.p95), ms(t.p99), ms(t.p999), t.notes);
        }
        assert!(r.error.is_empty() && r.tests.len() == 8 && r.tests.iter().all(|t| t.ops > 0));
        // nothing is left: not the file, not the marker
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "the temporary file is still there");
        assert!(!crate::settings::bench_marker_path().exists());
    }

    /// The live checks' plan: a 64 MiB file in the empty throwaway folder CINDER_BENCH_DIR on a real drive, as
    /// `a_small_real_benchmark_leaves_no_file` has it, and at most 256 MiB written.
    fn live_plan(tests: [bool; 4], secs: u32, cap_mib: u64) -> (PathBuf, Plan) {
        let dir = PathBuf::from(std::env::var_os("CINDER_BENCH_DIR").expect("set CINDER_BENCH_DIR to an empty throwaway folder"));
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none(), "the folder must be empty");
        let (name, volume) = crate::sys::volumes::volume_at(&dir).expect("no local drive found under that folder");
        assert!(volume.refused.is_none() && fits(64, volume.free, volume.total));
        let p = Plan { disk: Disk { name, ..disk() }, volume, size_mib: 64, secs, qd: 4, tests, cap_mib };
        assert!(p.written_max_mib() <= 256);
        (dir, p)
    }

    fn free_at(dir: &Path) -> u64 {
        crate::sys::volumes::volume_at(dir).unwrap().1.free
    }

    /// On a real drive: a file that wouldn't fit beside the room kept clear is refused by the rule the space is held
    /// to as the file is made (the filesystem's real figures with a made-up amount free: filling a real drive to try
    /// it isn't worth it), and Stop during a write test of a run begun through the page's own `start` leaves no
    /// file, no note and no result.
    #[test]
    #[ignore = "writes up to 256 MiB to a real drive"]
    fn live_too_little_space_and_stop_leave_nothing() {
        let (dir, p) = live_plan([false, true, false, false], 2, 96);
        let (results, marker) = (scratch("live-stop"), crate::settings::bench_marker_path());
        let b = Bench::with(Vec::new(), Some(results.clone()));
        let shared = || Arc::new(Mutex::new(Shared::default()));
        let nothing = |what: &str| assert!(std::fs::read_dir(&dir).unwrap().next().is_none() && !marker.exists() && !results.exists(), "{what}: a file, the note or a result is there");

        // (the space is read again as the file is made, so the made-up figure goes to the rule that reading is held to)
        let (free, total) = (free_at(&dir), p.volume.total);
        let refused = room(64 * MIB, Some((64 * MIB + margin(total) - 1, total))).unwrap_err();
        println!("one byte too few free: refused with \"{refused}\"");
        assert!(refused.starts_with("There's no longer enough free space here") && room(64 * MIB, Some((free, total))).is_ok());

        start(&b, p, shared(), egui::Context::default()).unwrap();
        // the first write test is under way
        wait_for("the first write test", || b.view().live.is_none_or(|l| !l.filling));
        let at = b.view().live.expect("the run ended before it could be stopped");
        stop(&b);
        let asked = Instant::now();
        wait_for("the run to end", || b.view().live.is_none());
        let st = b.view();
        println!("Stop during write test {} of {}: ended {} ms later; stopped {}, error {:?}, results kept {}", at.done.len() + 1, at.specs.len(), asked.elapsed().as_millis(), st.stopped, st.error, st.records.len());
        assert!(st.stopped && st.error.is_none() && st.records.is_empty() && st.last.is_none());
        nothing("stopped");
        // (printed, not held to a figure: everything else on the drive moves it too)
        println!("free space after against before: {} MiB less", free.saturating_sub(free_at(&dir)) >> 20);
    }

    /// On a real drive: a run that is killed outright (SIGKILL; this test starts itself again as the run, and kills
    /// that) while its read tests are under way. On Linux the file has no name by then, so nothing is left to clean
    /// up and its space comes back; on Windows the system deletes it as the run dies (`DELETE_ON_CLOSE`), and the note of
    /// it goes at the next start. Then what does leave a named file, a kill on Linux in the instant between making the
    /// file and taking its name away, or a power cut on Windows, as that leaves things (made by hand: it can't be hit on purpose): the sweep removes that file and the
    /// note, and nothing else in the folder.
    #[test]
    #[ignore = "writes 64 MiB to a real drive"]
    fn live_a_killed_run_leaves_nothing_the_next_start_doesnt_remove() {
        let (dir, p) = live_plan([true, false, true, false], 5, 40);
        let marker = crate::settings::bench_marker_path();
        if std::env::var_os("CINDER_BENCH_CHILD").is_some() {
            let b = Bench::with(Vec::new(), None);
            start(&b, p, Arc::new(Mutex::new(Shared::default())), egui::Context::default()).unwrap();
            wait_for("the tests to start", || b.view().live.is_none_or(|l| !l.filling));
            println!("CHILD TESTING");
            // until it is killed (and not for ever if it isn't)
            std::thread::sleep(Duration::from_secs(20));
            std::process::exit(9);
        }
        let free = free_at(&dir);
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "--nocapture", "bench::tests::live_a_killed_run_leaves_nothing_the_next_start_doesnt_remove"])
            .env("CINDER_BENCH_CHILD", "1")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        assert!(std::io::BufRead::lines(out).map_while(Result::ok).any(|l| l.contains("CHILD TESTING")), "the run never got to its tests");
        std::thread::sleep(Duration::from_millis(1500));
        let during = free_at(&dir);
        child.kill().unwrap();
        let status = child.wait().unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let left: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
        // (free space is printed, not held to a figure: everything else on the drive moves it too)
        println!("killed mid read test ({status}): {} files left, the note is there: {}; free space: {} MiB less while it ran, {} MiB less after", left.len(), marker.exists(), free.saturating_sub(during) >> 20, free.saturating_sub(free_at(&dir)) >> 20);
        assert!(!status.success() && status.code() != Some(9), "it was killed, it didn't end by itself");
        if cfg!(windows) {
            assert!(left.is_empty() && marker.exists(), "Windows deletes the file, and the note of it waits for the next start");
            sweep(&marker, &|| true);
        } else {
            assert!(left.is_empty() && !marker.exists(), "nothing has a name to be left behind");
        }
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none() && !marker.exists());

        // killed between making the file and taking its name away: the file by its name, and the note of it
        let file = dir.join(format!("cinder-benchmark-{}.tmp", child.id()));
        let others = [dir.join("cinder-benchmark-notes.txt"), dir.join("savegame.tmp"), dir.join("kept")];
        std::fs::write(&file, vec![0u8; 1 << 20]).unwrap();
        std::fs::write(&others[0], "not the benchmark's").unwrap();
        std::fs::write(&others[1], "not the benchmark's").unwrap();
        std::fs::create_dir(&others[2]).unwrap();
        crate::settings::save_atomic(&marker, file.to_string_lossy().as_bytes()).unwrap();
        sweep(&marker, &|| true);
        assert!(!file.exists() && !marker.exists() && others.iter().all(|o| o.exists()), "the left-over file and its note go, and only they");
        // a note that names something else removes nothing
        crate::settings::save_atomic(&marker, others[1].to_string_lossy().as_bytes()).unwrap();
        sweep(&marker, &|| true);
        assert!(!marker.exists() && others.iter().all(|o| o.exists()));
        println!("a left-over file with its note: removed by the sweep; {} other files in the folder untouched", others.len());
        let _ = (std::fs::remove_file(&others[0]), std::fs::remove_file(&others[1]), std::fs::remove_dir(&others[2]));
    }
}
