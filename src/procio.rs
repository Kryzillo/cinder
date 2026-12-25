//! Each program's disk activity: on Linux /proc/<pid>/io (real disk bytes, of the user's own programs only), on
//! Windows GetProcessIoCounters (all of a program's I/O, which the page must say). Read every 5 s of wall time while
//! `Control::storage_days` and `Control::storage_procs` allow it, also while the window is hidden. Neither system
//! says which drive a program used.

use crate::sampler::Control;
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

/// Seconds between two passes.
const EVERY_S: f64 = 5.0;

/// One program (every process of its name together): bytes read and written.
#[derive(Clone, Debug, PartialEq)]
pub struct Prog {
    pub name: String,
    pub bytes: [u64; 2],
}

/// What one pass found: what each program moved in the `secs` seconds since the pass before, busiest first, programs
/// that moved nothing left out. `unreadable` of the `total` processes gave no figures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programs {
    pub secs: f32,
    pub list: Vec<Prog>,
    pub unreadable: u32,
    pub total: u32,
}

/// What a pass found, handed to `storage::Activity::procs` under the lock. Made every sample, pass or not: it is
/// also how the recording settings reach `Activity`. The default is "recording is off".
#[derive(Default)]
pub struct Pass {
    pub days: u32,
    pub procs_on: bool,
    /// None = no pass ran this time.
    pub programs: Option<Programs>,
}

/// One process as a pass reads it: its counters so far, None where the system won't say.
struct Reading {
    pid: u32,
    /// When it started, in whatever unit the system has: with the pid, which process this is.
    start: u64,
    name: String,
    bytes: Option<[u64; 2]>,
}

/// The pass's state (`Feeder` owns one): the previous readings and when they were taken.
#[derive(Default)]
pub struct ProcIo {
    prev: HashMap<(u32, u64), Option<[u64; 2]>>,
    at: Option<Instant>,
    #[cfg(windows)]
    sys: Option<sysinfo::System>,
}

impl ProcIo {
    /// Called every sample, before the lock is taken: runs a pass when one is due and allowed.
    pub fn tick(&mut self, ctl: &Control) -> Pass {
        // a drive was plugged in or pulled out: the sampler finds the hardware again on its next pass
        if crate::sys::drives_changed() {
            ctl.rediscover.store(true, Relaxed);
        }
        let mut pass = Pass { days: ctl.storage_days.load(Relaxed), procs_on: ctl.storage_procs.load(Relaxed), programs: None };
        if pass.days == 0 || !pass.procs_on {
            *self = Self::default();
            return pass;
        }
        let now = Instant::now();
        if self.at.is_some_and(|t| now.duration_since(t).as_secs_f64() < EVERY_S) {
            return pass;
        }
        let secs = self.at.replace(now).map(|t| now.duration_since(t).as_secs_f32());
        let readings = self.read();
        let found = fold(&mut self.prev, readings, secs);
        // the first pass only says where every program's counters stand
        pass.programs = secs.map(|_| found);
        pass
    }

    #[cfg(target_os = "linux")]
    fn read(&mut self) -> Vec<Reading> {
        read_proc(&crate::sys::sys("/proc"))
    }

    /// Windows: ReadTransferCount and WriteTransferCount of GetProcessIoCounters (through sysinfo), which count
    /// everything a program reads and writes: files, network, pipes and devices.
    #[cfg(windows)]
    fn read(&mut self) -> Vec<Reading> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};
        let sys = self.sys.get_or_insert_with(sysinfo::System::new);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_disk_usage());
        sys.processes().iter().filter(|(pid, _)| pid.as_u32() != 0).map(|(pid, p)| {
            let d = p.disk_usage();
            // a process Windows won't open reads 0 and 0, and so does one that never read or wrote: no telling apart
            let bytes = (d.total_read_bytes != 0 || d.total_written_bytes != 0).then_some([d.total_read_bytes, d.total_written_bytes]);
            Reading { pid: pid.as_u32(), start: p.start_time(), name: p.name().to_string_lossy().trim_end_matches(".exe").to_string(), bytes }
        }).collect()
    }
}

/// What every program moved since the pass before, from this pass's readings; `prev` becomes this pass's.
/// `secs` None is the first pass: nothing is counted, it only sets where counting starts.
fn fold(prev: &mut HashMap<(u32, u64), Option<[u64; 2]>>, readings: Vec<Reading>, secs: Option<f32>) -> Programs {
    let mut next = HashMap::with_capacity(readings.len());
    let mut by_name: HashMap<String, [u64; 2]> = HashMap::new();
    let mut out = Programs { secs: secs.unwrap_or(0.0), total: readings.len() as u32, ..Default::default() };
    for r in readings {
        let id = (r.pid, r.start);
        next.insert(id, r.bytes);
        let Some(now) = r.bytes else {
            out.unreadable += 1;
            continue;
        };
        let moved = match prev.get(&id) {
            // a counter that went down (Linux takes cancelled writes off) moved nothing
            Some(Some(was)) => [now[0].saturating_sub(was[0]), now[1].saturating_sub(was[1])],
            // it couldn't be read last time: what it did before then isn't this interval's
            Some(None) => continue,
            // a program started since the last pass did all of it since then
            None if secs.is_some() => now,
            None => continue,
        };
        if moved != [0, 0] {
            let e = by_name.entry(r.name).or_default();
            *e = [e[0] + moved[0], e[1] + moved[1]];
        }
    }
    // shortcut: what a program did between its last pass and its exit is never seen; read exits (taskstats, ETW) if
    // short-lived programs turn out to matter
    *prev = next;
    out.list = by_name.into_iter().map(|(name, bytes)| Prog { name, bytes }).collect();
    out.list.sort_by(|a, b| (b.bytes[0] + b.bytes[1]).cmp(&(a.bytes[0] + a.bytes[1])).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Linux: every process under `proc` (/proc) with its read_bytes and write_bytes from its `io` file: bytes that
/// really went to or came from a drive. Writes a program took back before they reached the drive (a deleted file's)
/// are taken off. The kernel only shows the file to the process's own user: the others have no figures. Kernel
/// threads aren't programs and are left out.
#[cfg(target_os = "linux")]
fn read_proc(proc: &std::path::Path) -> Vec<Reading> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(proc).into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let dir = e.path();
        let Ok(cmd) = std::fs::read(dir.join("cmdline")) else { continue };
        if cmd.is_empty() {
            continue; // a kernel thread
        }
        let Ok(stat) = std::fs::read_to_string(dir.join("stat")) else { continue };
        // field 22, the start time, is the 20th after the name's closing bracket
        let Some(start) = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_ascii_whitespace().nth(19)?.parse().ok()) else { continue };
        let bytes = std::fs::read_to_string(dir.join("io")).ok().and_then(|io| {
            let field = |name: &str| io.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')?.trim().parse::<u64>().ok());
            Some([field("read_bytes")?, field("write_bytes")?.saturating_sub(field("cancelled_write_bytes").unwrap_or(0))])
        });
        out.push(Reading { pid, start, name: crate::procs::name(&cmd, &stat), bytes });
    }
    out
}

/// What the figures are and aren't, for the page: each system counts something different, and neither by drive.
pub fn honesty(windows: bool, p: Option<&Programs>) -> String {
    let (unreadable, total) = p.map_or((0, 0), |p| (p.unreadable, p.total));
    if windows {
        let missing = if unreadable > 0 { format!(" {unreadable} of {total} running programs gave no figures: Windows didn't let Cinder read them, or they did nothing yet.") } else { String::new() };
        format!("On Windows this is everything a program reads and writes: files, network and devices together. Windows gives no figure for drives alone without administrator rights, and none per drive.{missing}")
    } else {
        let missing = if unreadable > 0 { format!(" {unreadable} of {total} running programs aren't included: Linux only lets Cinder read your own programs, not the system's or other users'.") } else { String::new() };
        format!("Bytes each program read from and wrote to drives, as Linux counts them. Linux doesn't say which drive, so this is all drives together.{missing}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(pid: u32, start: u64, name: &str, bytes: Option<[u64; 2]>) -> Reading {
        Reading { pid, start, name: name.into(), bytes }
    }

    fn prog(name: &str, r: u64, w: u64) -> Prog {
        Prog { name: name.into(), bytes: [r, w] }
    }

    #[test]
    fn programs_are_counted_between_passes() {
        let mut prev = HashMap::new();
        // the first pass counts nothing: what programs did before Cinder looked isn't "the last 5 seconds"
        let first = fold(&mut prev, vec![reading(10, 1, "example-game", Some([1000, 50])), reading(11, 1, "example-game", Some([10, 0])), reading(20, 2, "example-sync", Some([0, 500])), reading(30, 3, "systemd", None)], None);
        assert_eq!(first, Programs { secs: 0.0, list: Vec::new(), unreadable: 1, total: 4 });
        // a program's processes are added up under its name, busiest program first, idle ones left out
        let second = fold(&mut prev, vec![reading(10, 1, "example-game", Some([5000, 50])), reading(11, 1, "example-game", Some([10, 300])), reading(20, 2, "example-sync", Some([0, 9000])), reading(21, 2, "example-idle", Some([7, 7])), reading(30, 3, "systemd", None)], Some(5.0));
        assert_eq!(second, Programs { secs: 5.0, list: vec![prog("example-sync", 0, 8500), prog("example-game", 4000, 300), prog("example-idle", 7, 7)], unreadable: 1, total: 5 }, "a program started since the last pass did all of its work since then");
        // a pid used again by another process (another start time) is a new program, not the old one's counters;
        // a counter that went down moves nothing; one that became readable only counts from now on
        let third = fold(&mut prev, vec![reading(10, 99, "example-other", Some([40, 0])), reading(20, 2, "example-sync", Some([0, 8000])), reading(21, 2, "example-idle", Some([7, 7])), reading(30, 3, "systemd", Some([1 << 30, 1 << 30]))], Some(5.5));
        assert_eq!(third, Programs { secs: 5.5, list: vec![prog("example-other", 40, 0)], unreadable: 0, total: 4 });
        let fourth = fold(&mut prev, vec![reading(30, 3, "systemd", Some([(1 << 30) + 5, 1 << 30]))], Some(5.0));
        assert_eq!(fourth.list, [prog("systemd", 5, 0)]);
        assert_eq!(prev.len(), 1, "programs that are gone are forgotten");
    }

    #[test]
    fn recording_off_reads_nothing() {
        let ctl = Control::new(1000, None, false);
        let mut p = ProcIo { at: Some(Instant::now()), ..Default::default() };
        p.prev.insert((1, 1), None);
        // a fresh `Control` records nothing (tests, the screenshots): no pass, and nothing kept from before
        let pass = p.tick(&ctl);
        assert_eq!((pass.days, pass.procs_on, pass.programs.is_none(), p.at.is_none(), p.prev.is_empty()), (0, false, true, true, true));
        ctl.storage_days.store(90, Relaxed);
        let pass = p.tick(&ctl);
        assert!(pass.days == 90 && !pass.procs_on && pass.programs.is_none() && p.at.is_none(), "the switch for programs alone is off");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_reads_each_process_io_file() {
        let root = std::env::temp_dir().join(format!("cinder-test-{}-procio", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let add = |pid: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(root.join(pid)).unwrap();
            for (name, text) in files {
                std::fs::write(root.join(pid).join(name), text).unwrap();
            }
        };
        let stat = |name: &str, start: u64| format!("1 ({name}) S 1 1 1 0 -1 4194560 100 0 0 0 5 6 0 0 20 0 1 0 {start} 1000000 200 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0");
        let io = "rchar: 999999\nwchar: 888888\nsyscr: 10\nsyscw: 20\nread_bytes: 4096000\nwrite_bytes: 1048576\ncancelled_write_bytes: 48576\n";
        add("100", &[("cmdline", "/usr/bin/example-game\0--fullscreen\0"), ("stat", &stat("example-game", 5000)), ("io", io)]);
        // a name with a bracket and spaces in it, as the kernel writes it
        add("101", &[("cmdline", "Z:\\games\\Example Game\\Example (x64).exe\0"), ("stat", &stat("Example (x64)", 6000)), ("io", "read_bytes: 7\nwrite_bytes: 3\ncancelled_write_bytes: 9\n")]);
        // another user's process: the kernel refuses its io file (here it simply isn't there)
        add("1", &[("cmdline", "/sbin/init\0"), ("stat", &stat("systemd", 1))]);
        // a kernel thread has no command line; an io file that isn't one; a folder that isn't a process
        add("2", &[("cmdline", ""), ("stat", &stat("kthreadd", 2)), ("io", io)]);
        add("102", &[("cmdline", "/usr/bin/example-odd\0"), ("stat", &stat("example-odd", 7000)), ("io", "nothing useful\n")]);
        add("self", &[("cmdline", "x\0"), ("stat", &stat("x", 1)), ("io", io)]);
        // a process that ended between the listing and the reading
        add("103", &[("cmdline", "/usr/bin/gone\0")]);
        let mut got: Vec<(u32, u64, String, Option<[u64; 2]>)> = read_proc(&root).into_iter().map(|r| (r.pid, r.start, r.name, r.bytes)).collect();
        got.sort();
        assert_eq!(got, [(1, 1, "init".into(), None), (100, 5000, "example-game".into(), Some([4096000, 1000000])), (101, 6000, "Example (x64).exe".into(), Some([7, 0])), (102, 7000, "example-odd".into(), None)]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What this PC's programs say over five seconds: run by hand on real hardware. Reads only, and prints counts,
    /// never a program's name.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "reads the real /proc of the PC it runs on"]
    fn this_pcs_programs_are_read() {
        let mut prev = HashMap::new();
        let first = fold(&mut prev, read_proc(std::path::Path::new("/proc")), None);
        std::thread::sleep(std::time::Duration::from_secs(5));
        let second = fold(&mut prev, read_proc(std::path::Path::new("/proc")), Some(5.0));
        let moved = second.list.iter().fold([0, 0], |a, p| [a[0] + p.bytes[0], a[1] + p.bytes[1]]);
        println!("{} programs' processes, {} unreadable; after 5 s: {} of {} unreadable, {} programs moved data: {} bytes read, {} written", first.total, first.unreadable, second.unreadable, second.total, second.list.len(), moved[0], moved[1]);
        assert!(first.list.is_empty() && second.total > 0 && second.unreadable < second.total, "this test's own process can be read");
    }

    #[test]
    fn each_system_says_what_its_figures_are() {
        let p = Programs { secs: 5.0, list: Vec::new(), unreadable: 37, total: 212 };
        let (linux, windows) = (honesty(false, Some(&p)), honesty(true, Some(&p)));
        assert!(linux.contains("read from and wrote to drives") && linux.contains("all drives together") && linux.contains("37 of 212 running programs aren't included"), "{linux}");
        // Windows' figure is not disk activity, and must never be called that
        assert!(windows.contains("files, network and devices together") && windows.contains("none per drive") && windows.contains("37 of 212 running programs gave no figures"), "{windows}");
        assert!(!windows.contains("disk activity") && !windows.to_lowercase().contains("drive activity"));
        // nothing unreadable, or no pass yet: no count is made up
        assert!(!honesty(false, None).contains("running programs") && !honesty(true, Some(&Programs::default())).contains("running programs"));
    }
}
