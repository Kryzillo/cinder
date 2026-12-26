//! The benchmark's reads and writes: filling the file, and one timed test. Everything here goes through
//! `bench::Target`, so the same loops run on a real file and on the tests' fake one.
//!
//! Reproducible by construction: fixed block sizes, a file filled with the same data every run, and each thread's
//! random offsets from a seed of its own.

use super::{Handle, Kind, Note, PCTS, Spec, Target, TestResult, lock};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Why a step ended without finishing.
#[derive(Debug, PartialEq)]
pub enum Halt {
    /// Stop was asked for, or the window is closing.
    Stopped,
    /// A read or a write failed, and how.
    Failed(String),
    /// The PC slept or stood still during a test: its figures would mean nothing.
    Slept,
}

/// A wait between two looks that overran by this much means the PC slept or stood still meanwhile.
const SLEPT: Duration = Duration::from_secs(5);

/// The time since the PC started, sleep included. Linux's `Instant` stands still while the PC sleeps (Windows'
/// doesn't), so a sleep shows only on this clock; zero where it can't be read, which says nothing either way.
pub(crate) fn since_boot() -> Duration {
    #[cfg(target_os = "linux")]
    {
        let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        // SAFETY: fills the two numbers it's given
        if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut t) } == 0 {
            return Duration::new(t.tv_sec as u64, t.tv_nsec as u32);
        }
    }
    Duration::ZERO
}

/// Whether a wait of `tick` overran so far that the PC slept or stood still meanwhile: by the clock that stops in
/// sleep (`waited`) or by the one that doesn't (`boot`).
pub(crate) fn slept(waited: Duration, boot: Duration, tick: Duration) -> bool {
    waited.max(boot) > tick + SLEPT
}

/// A buffer that starts on a 4096-byte boundary, as reads and writes past the cache need.
pub struct Aligned {
    raw: Vec<u8>,
    off: usize,
    len: usize,
}

impl Aligned {
    pub fn new(len: usize) -> Self {
        let raw = vec![0u8; len + 4096];
        let off = raw.as_ptr().align_offset(4096);
        Aligned { raw, off, len }
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        &mut self.raw[self.off..self.off + self.len]
    }
}

/// xorshift64*: the same numbers from the same seed on every PC, and data no drive can compress.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        // (never zero, which it would stay at)
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn fill(&mut self, buf: &mut [u8]) {
        for c in buf.as_chunks_mut::<8>().0 {
            c.copy_from_slice(&self.next().to_le_bytes());
        }
    }
}

/// How long each request took, counted in steps about 1.6% apart: the same small memory for a hundred requests or
/// a hundred million, and nothing allocated while a test is being timed.
pub struct Hist {
    counts: Vec<u64>,
    n: u64,
    sum_ns: u64,
}

/// 64 steps for every doubling of the time.
const SUB: u32 = 6;

/// Which step a time falls in: exact below 128 ns, then the top seven bits.
fn step(ns: u64) -> usize {
    let top = 63 - (ns | 1).leading_zeros();
    if top < SUB { ns as usize } else { (((top - SUB + 1) as usize) << SUB) | ((ns >> (top - SUB)) & 63) as usize }
}

/// The middle of a step, in ns.
fn middle(step: usize) -> f64 {
    let (group, sub) = (step >> SUB, (step & 63) as u64);
    if group == 0 { sub as f64 } else { ((64 + sub) << (group - 1)) as f64 + (1u64 << (group - 1)) as f64 / 2.0 }
}

impl Hist {
    pub fn new() -> Self {
        Hist { counts: vec![0; 59 << SUB], n: 0, sum_ns: 0 }
    }

    pub fn add(&mut self, ns: u64) {
        self.counts[step(ns)] += 1;
        self.n += 1;
        self.sum_ns = self.sum_ns.saturating_add(ns);
    }

    pub fn merge(&mut self, other: &Hist) {
        self.counts.iter_mut().zip(&other.counts).for_each(|(a, b)| *a += b);
        self.n += other.n;
        self.sum_ns = self.sum_ns.saturating_add(other.sum_ns);
    }

    pub fn avg_ms(&self) -> Option<f64> {
        (self.n > 0).then(|| self.sum_ns as f64 / self.n as f64 / 1e6)
    }

    /// The time, in ms, that the share `p` of the requests finished within; `None` with fewer than `need` requests,
    /// when too few lie past the mark to say.
    pub fn percentile(&self, (p, need): (f64, u64)) -> Option<f64> {
        if self.n < need {
            return None;
        }
        let rank = ((p * self.n as f64).ceil() as u64).clamp(1, self.n);
        let mut seen = 0;
        let at = self.counts.iter().position(|c| {
            seen += c;
            seen >= rank
        })?;
        Some(middle(at) / 1e6)
    }
}

/// Fills the file from start to end, 1 MiB at a time, with data that can't be compressed, and waits until the
/// drive has it. `on` hears how far it is and how fast, about once a `tick`.
pub fn fill(target: &dyn Target, size: u64, tick: Duration, asked: &AtomicU8, on: &mut dyn FnMut(f32, f32)) -> Result<(), Halt> {
    const BLOCK: u64 = 1 << 20;
    let mut h = target.handle().map_err(Halt::Failed)?;
    let (mut buf, mut rng) = (Aligned::new(BLOCK as usize), Rng::new(0));
    let (mut at, mut seen) = (0u64, (Instant::now(), 0u64));
    while at < size {
        if asked.load(Relaxed) != 0 {
            return Err(Halt::Stopped);
        }
        let n = BLOCK.min(size - at) as usize;
        rng.fill(buf.bytes());
        check(h.write_at(&buf.bytes()[..n], at), n as u64, at, true).map_err(Halt::Failed)?;
        at += n as u64;
        if seen.0.elapsed() >= tick {
            on(at as f32 / size as f32, (at - seen.1) as f32 / seen.0.elapsed().as_secs_f32() / 1e6);
            seen = (Instant::now(), at);
        }
    }
    h.sync().map_err(|e| Halt::Failed(format!("Finishing the file failed: {e}")))
}

/// A request that didn't go through whole, as a sentence. (Where in the file, never where the file is.)
fn check(done: std::io::Result<usize>, want: u64, at: u64, write: bool) -> Result<(), String> {
    let why = match done {
        Ok(got) if got as u64 == want => return Ok(()),
        Ok(got) => format!("only {got} of {want} bytes went through"),
        Err(e) => e.to_string(),
    };
    Err(format!("{} failed {} MiB into the file: {why}", if write { "Writing" } else { "Reading" }, at >> 20))
}

/// One test: what to do, on a file of `size` bytes, for how long.
pub struct Job {
    pub spec: Spec,
    pub size: u64,
    /// How long it measures for, after `warm` of the same work unmeasured.
    pub secs: Duration,
    pub warm: Duration,
    /// The most a write test writes in all, in bytes; a fifth of it at most goes to warming up.
    pub cap: u64,
    pub tick: Duration,
    /// Tells this test's random offsets from every other test's.
    pub seed: u64,
}

const WARM: u8 = 0;
const MEASURE: u8 = 1;
const END: u8 = 2;

/// Runs one test: `qd` threads, each with its own handle, each doing one request after another (so `qd` are in
/// flight at once). Sequential threads share one position that wraps at the file's end. Returns the result and
/// every byte moved, warm-up included, which is what the drive's counters are held against. `on` hears how far the
/// test is and how fast it goes, once a `tick`.
pub fn test(target: &dyn Target, job: &Job, asked: &AtomicU8, on: &mut dyn FnMut(f32, f32)) -> Result<(TestResult, u64), Halt> {
    let (kind, block): (Kind, u64) = (job.spec.kind, job.spec.kind.block());
    let (write, blocks) = (kind.write(), (job.size / block).max(1));
    // every handle before any work: a queue depth that can't be had fails the test before it has moved a byte
    let handles: Vec<Box<dyn Handle>> = (0..job.spec.qd.max(1)).map(|_| target.handle()).collect::<Result<_, _>>().map_err(Halt::Failed)?;
    let mut closer = if write { Some(target.handle().map_err(Halt::Failed)?) } else { None };
    // bytes a write test has set out to write (held against the limit before each request), bytes moved, and the
    // sequential tests' shared position
    let (phase, reserved, moved, next) = (AtomicU8::new(WARM), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let (capped, failed, measuring) = (AtomicBool::new(false), Mutex::new(None::<String>), OnceLock::<Instant>::new());
    let measure = || {
        measuring.get_or_init(Instant::now);
        let _ = phase.compare_exchange(WARM, MEASURE, Relaxed, Relaxed);
    };
    let mut halt = None;
    // each thread's count, and when it left off
    let (done, ended): (Vec<(Hist, Instant)>, Instant) = std::thread::scope(|s| {
        let workers: Vec<_> = handles
            .into_iter()
            .enumerate()
            .map(|(i, mut h)| {
                let (phase, reserved, moved, next, capped, failed, measure) = (&phase, &reserved, &moved, &next, &capped, &failed, &measure);
                s.spawn(move || {
                    let mut rng = Rng::new(job.seed.wrapping_mul(1009).wrapping_add(i as u64));
                    let mut buf = Aligned::new(block as usize);
                    rng.fill(buf.bytes());
                    let mut hist = Hist::new();
                    loop {
                        let ph = phase.load(Relaxed);
                        if ph == END {
                            break;
                        }
                        if write {
                            let mine = reserved.fetch_add(block, Relaxed) + block;
                            if mine > job.cap {
                                capped.store(true, Relaxed);
                                break;
                            }
                            // a fast drive would spend the whole limit warming up: a fifth is enough
                            if ph == WARM && mine >= job.cap / 5 {
                                measure();
                            }
                        }
                        let at = (if kind.random() { rng.next() } else { next.fetch_add(1, Relaxed) }) % blocks * block;
                        let began = Instant::now();
                        let done = if write { h.write_at(buf.bytes(), at) } else { h.read_at(buf.bytes(), at) };
                        let took = began.elapsed();
                        if let Err(e) = check(done, block, at, write) {
                            lock(failed).get_or_insert(e);
                            phase.store(END, Relaxed);
                            break;
                        }
                        moved.fetch_add(block, Relaxed);
                        // what finishes while measuring counts: the requests under way when it starts are counted
                        // and the ones under way when it ends aren't, so no time is counted without its work
                        if phase.load(Relaxed) == MEASURE {
                            hist.add(took.as_nanos().min(u64::MAX as u128) as u64);
                        }
                    }
                    (hist, Instant::now())
                })
            })
            .collect();
        let (began, total) = (Instant::now(), job.warm + job.secs);
        let mut seen = (began, 0u64);
        loop {
            let slept_at = (Instant::now(), since_boot());
            std::thread::sleep(job.tick);
            if slept(slept_at.0.elapsed(), since_boot().saturating_sub(slept_at.1), job.tick) {
                halt = Some(Halt::Slept);
                break;
            }
            if asked.load(Relaxed) != 0 {
                halt = Some(Halt::Stopped);
                break;
            }
            // a request failed, or the write limit is reached
            if phase.load(Relaxed) == END || capped.load(Relaxed) {
                break;
            }
            let now = Instant::now();
            match measuring.get() {
                None if now - began >= job.warm => measure(),
                Some(since) if now.saturating_duration_since(*since) >= job.secs => break,
                _ => {}
            }
            let bytes = moved.load(Relaxed);
            on(((now - began).as_secs_f32() / total.as_secs_f32().max(1e-6)).min(1.0), (bytes - seen.1) as f32 / (now - seen.0).as_secs_f32().max(1e-6) / 1e6);
            seen = (now, bytes);
        }
        phase.store(END, Relaxed);
        let ended = Instant::now();
        (workers.into_iter().map(|w| w.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect(), ended)
    });
    if let Some(e) = lock(&failed).take() {
        return Err(Halt::Failed(e));
    }
    if let Some(halt) = halt {
        return Err(halt);
    }
    // the time counts until the drive has everything that was written
    let syncing = Instant::now();
    if let Some(h) = &mut closer {
        h.sync().map_err(|e| Halt::Failed(format!("Finishing the writes failed: {e}")))?;
    }
    // measuring ends when the test was told to end, or before that when the last thread left off by itself (at
    // the write limit): the wait for this thread's next look after that isn't the drive's time
    let end = done.iter().map(|d| d.1).max().map_or(ended, |last| last.min(ended));
    // (to the microsecond, and request times to the nanosecond: short numbers that read back from the results
    // file exactly as they were written)
    let secs = measuring.get().map_or(0.0, |since| (end.saturating_duration_since(*since) + syncing.elapsed()).as_micros() as f64 / 1e6);
    let mut all = Hist::new();
    done.iter().for_each(|d| all.merge(&d.0));
    let ms = |x: Option<f64>| x.map(|ms| (ms * 1e6).round() / 1e6);
    let notes = if capped.load(Relaxed) { vec![Note::Capped] } else { Vec::new() };
    let result = TestResult { kind, qd: job.spec.qd, bytes: all.n * block, ops: all.n, secs, avg_ms: ms(all.avg_ms()), p50: ms(all.percentile(PCTS[0])), p95: ms(all.percentile(PCTS[1])), p99: ms(all.percentile(PCTS[2])), p999: ms(all.percentile(PCTS[3])), notes };
    Ok((result, moved.load(Relaxed)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percentile_is_stated_only_with_enough_requests_past_it() {
        let hist = |n: u64| {
            let mut h = Hist::new();
            // 1 µs, 2 µs, … n µs
            (1..=n).for_each(|i| h.add(i * 1000));
            h
        };
        let stated = |n: u64| PCTS.map(|p| hist(n).percentile(p).is_some());
        assert_eq!(stated(0), [false; 4]);
        assert_eq!(stated(19), [false; 4]);
        assert_eq!(stated(20), [true, false, false, false]);
        assert_eq!(stated(199), [true, false, false, false]);
        assert_eq!(stated(200), [true, true, false, false]);
        assert_eq!(stated(999), [true, true, false, false]);
        assert_eq!(stated(1_000), [true, true, true, false]);
        assert_eq!(stated(9_999), [true, true, true, false]);
        assert_eq!(stated(10_000), [true, true, true, true]);
        // and they are the right requests, to within a step (under 2%): of 10,000 from 1 µs to 10 ms
        let h = hist(10_000);
        for (p, want_ms) in PCTS.iter().zip([5.0, 9.5, 9.9, 9.99]) {
            let got = h.percentile(*p).unwrap();
            assert!((got / want_ms - 1.0).abs() < 0.02, "{p:?}: {got} for {want_ms}");
        }
        // the average is exact; with no request there is none (not zero)
        assert!((h.avg_ms().unwrap() - 5.0005).abs() < 1e-9);
        assert_eq!(Hist::new().avg_ms(), None);
        // merging two threads' counts is the same as counting together
        let (mut a, mut b) = (Hist::new(), Hist::new());
        (1..=10_000u64).for_each(|i| if i % 2 == 0 { a.add(i * 1000) } else { b.add(i * 1000) });
        a.merge(&b);
        assert_eq!(PCTS.map(|p| a.percentile(p)), PCTS.map(|p| h.percentile(p)));
    }

    #[test]
    fn every_time_has_a_step_that_holds_it() {
        // exact while small, then never more than 1.6% off, up to the longest time there is
        for ns in [0, 1, 63, 64, 127, 128, 129, 1_000, 4_096, 999_999, 1_000_000_007, u64::MAX / 3, u64::MAX] {
            let mid = middle(step(ns));
            assert!(step(ns) < 59 << SUB && (mid - ns as f64).abs() <= ns as f64 / 64.0, "{ns}: step {} middle {mid}", step(ns));
        }
        // steps go up with the time
        assert!([1u64, 200, 5_000, 70_000, 9_000_000].windows(2).all(|w| step(w[0]) < step(w[1])));
    }

    #[test]
    fn offsets_and_data_are_the_same_every_run() {
        let take = |seed: u64| {
            let mut r = Rng::new(seed);
            [r.next(), r.next(), r.next()]
        };
        assert_eq!(take(7), take(7));
        assert!(take(7) != take(8) && take(0)[0] != 0);
        // data no drive can squeeze: bytes of every value turn up
        let (mut buf, mut seen) = (Aligned::new(1 << 16), [false; 256]);
        Rng::new(0).fill(buf.bytes());
        buf.bytes().iter().for_each(|b| seen[*b as usize] = true);
        assert!(seen.iter().all(|s| *s));
        // and the buffer starts where direct I/O needs it to
        assert_eq!((buf.bytes().as_ptr() as usize % 4096, buf.bytes().len()), (0, 1 << 16));
    }

    /// A file that takes every request at once and keeps nothing.
    struct Sink;

    impl Handle for Sink {
        fn read_at(&mut self, buf: &mut [u8], _: u64) -> std::io::Result<usize> {
            Ok(buf.len())
        }

        fn write_at(&mut self, buf: &[u8], _: u64) -> std::io::Result<usize> {
            Ok(buf.len())
        }

        fn sync(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Target for Sink {
        fn handle(&self) -> Result<Box<dyn Handle>, String> {
            Ok(Box::new(Sink))
        }

        fn counters(&self) -> Option<[u64; 2]> {
            None
        }

        fn notes(&self) -> Vec<Note> {
            Vec::new()
        }
    }

    #[test]
    fn a_write_test_at_its_limit_ends_there_and_not_at_the_next_look() {
        // 64 MiB is written in a moment and the next look is half a second away: the test's time is the writing's,
        // so a fast drive's capped write test isn't made to look slower by the wait
        for qd in [1, 8] {
            let job = Job { spec: Spec { kind: Kind::SeqWrite, qd }, size: 8 << 20, secs: Duration::from_secs(60), warm: Duration::from_secs(60), cap: 64 << 20, tick: Duration::from_millis(500), seed: 1 };
            let (t, moved) = test(&Sink, &job, &AtomicU8::new(0), &mut |_, _| {}).unwrap();
            assert!(t.secs < 0.25, "QD{qd}: {} s measured for a test that reached its limit at once", t.secs);
            assert!(t.notes == [Note::Capped] && moved == 64 << 20 && t.ops > 0 && t.bytes <= moved, "QD{qd}: {t:?}");
        }
        // Stop is still heard at a look, and reads, which have no limit, run their time
        let job = Job { spec: Spec { kind: Kind::RndRead, qd: 2 }, size: 8 << 20, secs: Duration::from_millis(60), warm: Duration::from_millis(20), cap: 0, tick: Duration::from_millis(5), seed: 2 };
        let (t, _) = test(&Sink, &job, &AtomicU8::new(0), &mut |_, _| {}).unwrap();
        assert!(t.notes.is_empty() && (0.05..1.0).contains(&t.secs), "{t:?}");
        assert_eq!(test(&Sink, &job, &AtomicU8::new(1), &mut |_, _| {}).unwrap_err(), Halt::Stopped);
    }

    #[test]
    fn a_sleep_shows_on_either_clock() {
        let tick = Duration::from_millis(100);
        let s = Duration::from_secs;
        // an ordinary wait, and one a busy PC stretched a little
        assert!(!slept(tick, tick, tick) && !slept(s(4), s(4), tick));
        // Windows: the wait itself overran. Linux: only the clock that counts through sleep saw the minute
        assert!(slept(s(60), Duration::ZERO, tick) && slept(tick, s(60), tick));
        // the clock that counts through sleep can be read here, and goes at least as fast as the other
        if cfg!(target_os = "linux") {
            let (a, b) = (Instant::now(), since_boot());
            std::thread::sleep(Duration::from_millis(20));
            let (boot, waited) = (since_boot() - b, a.elapsed());
            assert!(b > Duration::ZERO && boot >= Duration::from_millis(20) && boot < waited + s(1), "{boot:?} for {waited:?}");
        }
    }

    #[test]
    fn a_short_or_failed_request_says_where_in_the_file() {
        assert_eq!(check(Ok(4096), 4096, 0, false), Ok(()));
        assert_eq!(check(Ok(512), 4096, 5 << 20, false).unwrap_err(), "Reading failed 5 MiB into the file: only 512 of 4096 bytes went through");
        assert_eq!(check(Err(std::io::Error::other("the drive is gone")), 1 << 20, 3 << 30, true).unwrap_err(), "Writing failed 3072 MiB into the file: the drive is gone");
    }
}
