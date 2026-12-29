//! The processor load: worker threads doing arithmetic whose answers are known, so a wrong one shows an unstable CPU.

use super::{Beat, Load};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

/// What `Beat::work` counts.
pub const UNIT: &str = "blocks";

/// What this test can't do, shown on the page.
pub const LIMITS: &[&str] = &[
    "It's a steady full load, not a torture test: plain integer and floating-point math without AVX2 or AVX-512, so tools like Prime95 or Linpack draw more power and run hotter.",
    "It barely touches memory, so it won't find faulty RAM.",
    "A wrong answer proves the processor isn't stable at its current settings. Passing doesn't prove that an overclock or undervolt is stable.",
    "Some processors run at their own temperature limit under full load by design: that alone is no fault.",
    "The score only compares runs of this test in this version of Cinder. The test runs at low priority to keep the PC usable, so other busy programs lower it.",
    #[cfg(not(windows))]
    "The PC must stay awake for the whole test: Cinder doesn't keep it from going to sleep, and ends the test if it does. Turn automatic sleep off before you leave a long test alone.",
    #[cfg(windows)]
    "On Windows the single-core test isn't tied to one core: the system may move it between cores.",
];

/// How many different blocks there are; each worker goes round them.
const SEEDS: usize = 8;
const INT_STEPS: usize = 60_000;
const FLOAT_STEPS: usize = 20_000;

/// What `block(0)`..`block(7)` must return. Worked out once, away from the PC under test (the same arithmetic written
/// in Python, exact integers and IEEE doubles), and checked against this code by the unit tests on every build: never
/// computed at start on a processor that may be the faulty one.
const ANSWERS: [u64; SEEDS] =
    [0x94027C8BA4D4B4EE, 0xA921485BDEF72272, 0xC962A8445DC3B028, 0x83CAF9CA30BCDCB9, 0xA9F6B10A8A1B9CE0, 0x1C7F7DBA79E94BD9, 0x520982C8DD625B9D, 0x6FF282016359AF96];

/// One block of work, about a millisecond on a fast core: a digest of every step of the integer and the
/// floating-point half, so one wrong bit anywhere changes it. Only operations that every correct processor rounds the
/// same way (add, multiply, divide, square root), so the answer is the same on every PC.
pub fn block(i: usize) -> u64 {
    let seed = (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    ints(seed) ^ floats(seed).rotate_left(32)
}

fn ints(seed: u64) -> u64 {
    let (mut x, mut acc, mut table) = (seed | 1, seed, [0u64; 512]);
    for _ in 0..INT_STEPS {
        // shifts and a multiply (xorshift64*)
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        // a 64×64 → 128-bit multiply, folded back to 64 bits
        let wide = r as u128 * (acc | 1) as u128;
        let fold = wide as u64 ^ (wide >> 64) as u64;
        // a division and a remainder, by a divisor that changes every step
        let d = (r >> 40) | 1;
        let q = (fold / d).wrapping_add(fold % d);
        // loads and stores in a table that fits the first-level cache
        let slot = r as usize & 511;
        table[slot] = table[slot].rotate_left(7) ^ q;
        acc = (acc.wrapping_add(table[(slot + 257) & 511]) ^ q).rotate_left(11);
    }
    table.iter().fold(acc, |a, t| (a ^ t).wrapping_mul(0x0000_0100_0000_01B3))
}

fn floats(seed: u64) -> u64 {
    let (mut s, mut v) = (seed, [0f64; 8]);
    for x in &mut v {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        *x = 1.0 + (s >> 11) as f64 / 9007199254740992.0; // 53 bits over 2^53: exact, in [1, 2)
    }
    let mut acc = seed;
    for n in 0..FLOAT_STEPS {
        // every element from the last round's values, so the eight don't wait for each other
        let old = v;
        for k in 0..8 {
            let (a, b, c) = (old[k], old[(k + 1) & 7], old[(k + 3) & 7]);
            let t = ((a * b + c).sqrt() + b / (a + c)) * 4093.0;
            // only the fraction is kept: the values stay in [1, 2] and, stretched by the factor above, never settle
            v[k] = 1.0 + (t - (t as i64) as f64);
        }
        acc = (acc ^ v[n & 7].to_bits()).rotate_left(5);
    }
    v.iter().fold(acc, |a, x| a.wrapping_add(x.to_bits()).rotate_left(9))
}

/// What the workers share with the runner.
#[derive(Default)]
struct Tally {
    stop: AtomicBool,
    blocks: AtomicU64,
    wrong: AtomicU64,
    errors: Mutex<Vec<String>>,
}

/// The running load. Dropping it ends the workers too.
pub struct Cpu {
    /// The logical processor the single-core test is tied to, when the system allowed that.
    pub core: Option<usize>,
    /// How many worker threads run.
    pub threads: usize,
    tally: Arc<Tally>,
    workers: Vec<JoinHandle<()>>,
}

/// `single`: one thread on the fastest core; otherwise one per logical processor.
pub fn start(single: bool) -> Result<Cpu, String> {
    start_with(single, block)
}

/// `start` with the arithmetic to run, so a test can hand in one that gets it wrong.
fn start_with(single: bool, kernel: fn(usize) -> u64) -> Result<Cpu, String> {
    let threads = if single { 1 } else { processors() };
    let target = if single { fastest_core() } else { None };
    let mut cpu = Cpu { core: None, threads, tally: Arc::default(), workers: Vec::new() };
    let (tx, rx) = std::sync::mpsc::channel();
    for id in 0..threads {
        let (tally, tx) = (cpu.tally.clone(), tx.clone());
        let worker = std::thread::Builder::new().name(format!("stress-cpu-{id}")).spawn(move || {
            lower_priority();
            #[cfg(windows)]
            if !single {
                crate::sys::join_group(id);
            }
            let _ = tx.send(target.is_some_and(pin));
            work(id, kernel, &tally);
        });
        match worker {
            Ok(w) => cpu.workers.push(w),
            // dropping `cpu` ends the ones that did start
            Err(e) => return Err(format!("Couldn't start the processor load: {e}.")),
        }
    }
    cpu.core = target.filter(|_| rx.recv().unwrap_or(false));
    Ok(cpu)
}

fn work(id: usize, kernel: fn(usize) -> u64, tally: &Tally) {
    // each thread starts on another block, so they don't all do the same sums at the same moment
    let mut n = id;
    while !tally.stop.load(Relaxed) {
        let seed = std::hint::black_box(n % SEEDS);
        let got = kernel(seed);
        if got != ANSWERS[seed] && tally.wrong.fetch_add(1, Relaxed) < 5 {
            let text = format!("Thread {} got a wrong answer in block {}: {got:#018X} instead of {:#018X}.", id + 1, seed + 1, ANSWERS[seed]);
            tally.errors.lock().unwrap_or_else(PoisonError::into_inner).push(text);
        }
        tally.blocks.fetch_add(1, Relaxed);
        n += 1;
    }
}

impl Load for Cpu {
    fn beat(&mut self) -> Beat {
        let died = !self.tally.stop.load(Relaxed) && self.workers.iter().any(|w| w.is_finished());
        Beat {
            work: self.tally.blocks.load(Relaxed) as f64,
            errors: std::mem::take(&mut *self.tally.errors.lock().unwrap_or_else(PoisonError::into_inner)),
            dead: died.then(|| "One of the processor load's threads ended unexpectedly.".to_string()),
            closed: false,
        }
    }

    fn stop(&mut self) {
        self.tally.stop.store(true, Relaxed);
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

impl Drop for Cpu {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How many threads load every logical processor.
fn processors() -> usize {
    // the standard library counts one processor group on Windows, 64 at most
    #[cfg(windows)]
    return crate::sys::logical_processors();
    #[cfg(not(windows))]
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// The calling thread gives way to everything else, so the window (and the rest of the PC) stays responsive.
fn lower_priority() {
    // SAFETY: plain system calls on the calling thread; on Linux a nice value belongs to the thread, and 0 means "me"
    #[cfg(target_os = "linux")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 19);
    }
    // SAFETY: the pseudo-handle from GetCurrentThread is always valid for the calling thread
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_LOWEST};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
    }
}

/// The logical processor with the highest top clock among those this program may run on (Linux). AMD's driver gives
/// every core of a Ryzen the same one and says which boost highest in a ranking of its own.
#[cfg(target_os = "linux")]
fn fastest_core() -> Option<usize> {
    // SAFETY: the set is a plain bit mask the kernel fills in, of the size passed
    let allowed: Vec<usize> = unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) != 0 {
            return None;
        }
        (0..libc::CPU_SETSIZE as usize).filter(|c| libc::CPU_ISSET(*c, &set)).collect()
    };
    let read = |c: usize, file: &str| std::fs::read_to_string(crate::sys::sys(&format!("/sys/devices/system/cpu/cpu{c}/cpufreq/{file}"))).ok().and_then(|s| s.trim().parse().ok());
    fastest(&allowed.into_iter().filter_map(|c| Some((c, read(c, "cpuinfo_max_freq")?, read(c, "amd_pstate_prefcore_ranking").unwrap_or(0)))).collect::<Vec<_>>())
}

// shortcut: the single-core test isn't tied to a core on Windows (its scheduler usually keeps a lone busy thread on
// a preferred core by itself); use SetThreadIdealProcessorEx with the highest EfficiencyClass if scores vary
#[cfg(not(target_os = "linux"))]
fn fastest_core() -> Option<usize> {
    None
}

/// Of (logical processor, top clock, ranking), the processor with the highest clock, then the highest ranking; the
/// lowest-numbered of equals.
fn fastest(clocks: &[(usize, u64, u64)]) -> Option<usize> {
    clocks.iter().copied().max_by_key(|&(c, khz, rank)| (khz, rank, std::cmp::Reverse(c))).map(|(c, ..)| c)
}

/// Ties the calling thread to one logical processor; false when the system refuses.
#[cfg(target_os = "linux")]
fn pin(core: usize) -> bool {
    // SAFETY: the set is a zeroed bit mask with one bit set, of the size passed; 0 means the calling thread
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(core, &mut set);
        libc::sched_setaffinity(0, size_of::<libc::cpu_set_t>(), &set) == 0
    }
}

#[cfg(not(target_os = "linux"))]
fn pin(_core: usize) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Asks the load for beats until `done` says so, for at most ten seconds.
    fn beats_until(cpu: &mut Cpu, done: impl Fn(&Beat) -> bool) -> Beat {
        let began = Instant::now();
        loop {
            let b = cpu.beat();
            if done(&b) || began.elapsed() > Duration::from_secs(10) {
                return b;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn every_block_gives_its_known_answer() {
        // the constants came from a separate Python version of the same arithmetic; this is the proof they match
        let got: Vec<u64> = (0..SEEDS).map(block).collect();
        assert_eq!(got, ANSWERS, "{got:#018X?}");
        // every block differs, and the same block always gives the same answer
        let mut unique = got.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), SEEDS);
        assert_eq!(block(3), block(3));
        // each half is checked by itself too: a fault in one can't hide behind the other
        assert_eq!((ints(0x9E37_79B9_7F4A_7C15), floats(0x9E37_79B9_7F4A_7C15)), (0xDB4C110CDD8D94AD, 0x795920434F4E6D87));
    }

    #[test]
    fn a_wrong_answer_becomes_an_error() {
        // right for most blocks, one bit off in block 3: what an unstable core does
        fn flaky(i: usize) -> u64 {
            ANSWERS[i] ^ if i == 2 { 1 << 40 } else { 0 }
        }
        let mut cpu = start_with(true, flaky).unwrap();
        let b = beats_until(&mut cpu, |b| !b.errors.is_empty());
        assert_eq!(b.errors[0], format!("Thread 1 got a wrong answer in block 3: {:#018X} instead of {:#018X}.", ANSWERS[2] ^ 1 << 40, ANSWERS[2]));
        assert!(b.dead.is_none());
        cpu.stop();
        // a faulty core doesn't flood the result: the first few are kept, the rest only counted
        assert!(cpu.tally.wrong.load(Relaxed) >= 1 && cpu.beat().errors.len() <= 5);
    }

    #[test]
    fn the_load_counts_blocks_and_stops_when_told() {
        fn right(i: usize) -> u64 {
            ANSWERS[i]
        }
        let mut cpu = start_with(true, right).unwrap();
        assert_eq!(cpu.threads, 1);
        let b = beats_until(&mut cpu, |b| b.work >= 100.0);
        assert!(b.work >= 100.0 && b.errors.is_empty() && b.dead.is_none());
        cpu.stop();
        assert!(cpu.workers.is_empty(), "stop waits until the threads are gone");
        let after = cpu.beat();
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(cpu.beat().work, after.work, "nothing runs after stop");
        assert!(after.dead.is_none(), "a load that was stopped didn't die");
        // dropping without stop ends it too
        let cpu = start_with(false, right).unwrap();
        let (tally, n) = (cpu.tally.clone(), cpu.threads);
        assert_eq!(n, processors());
        drop(cpu);
        assert!(tally.stop.load(Relaxed) && Arc::strong_count(&tally) == 1, "every worker let go of the tally");
    }

    #[test]
    fn the_fastest_core_is_picked() {
        for (clocks, want) in [
            (vec![], None),
            (vec![(0, 3_900_000, 0)], Some(0)),
            // two favoured cores above the rest; hyperthreads share a clock, the first is taken
            (vec![(0, 4_900_000, 0), (1, 4_900_000, 0), (8, 5_000_000, 0), (9, 5_000_000, 0), (16, 3_800_000, 0)], Some(8)),
            (vec![(4, 5_100_000, 0), (2, 5_100_000, 0), (16, 3_900_000, 0)], Some(2)),
            // a Ryzen: one clock for all, and the ranking tells them apart (a core's two threads share theirs)
            (vec![(0, 5_759_000, 166), (1, 5_759_000, 201), (2, 5_759_000, 236), (18, 5_759_000, 236)], Some(2)),
            // the ranking is only for equals
            (vec![(0, 5_000_000, 100), (1, 4_800_000, 236)], Some(0)),
            // only the processors this program may use are offered
            (vec![(16, 3_900_000, 0), (17, 3_900_000, 0)], Some(16)),
        ] {
            assert_eq!(fastest(&clocks), want, "{clocks:?}");
        }
    }

    /// The real load for five seconds each way, to see this PC's scores:
    /// cargo test --release live_scores -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_scores() {
        for single in [true, false] {
            let mut cpu = start(single).unwrap();
            std::thread::sleep(Duration::from_secs(5));
            let b = cpu.beat();
            cpu.stop();
            println!("{}: {} threads, core {:?}, {:.0} blocks/s, errors {:?}", if single { "single" } else { "all" }, cpu.threads, cpu.core, b.work / 5.0, b.errors);
            assert!(b.errors.is_empty() && b.dead.is_none() && b.work > 0.0);
        }
    }
}
