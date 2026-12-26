//! Per-process CPU, memory and GPU use. Sampled only while the Processes page is open. This is the Linux sampler
//! (/proc and DRM fdinfo); Windows has its own in sys/windows.rs.

#[cfg(target_os = "linux")]
use std::{collections::HashMap, fs, os::unix::fs::MetadataExt, path::Path, time::Instant};

#[cfg(windows)]
pub use crate::sys::ProcSampler;

#[derive(Clone, Default)]
pub struct Proc {
    pub pid: u32,
    /// When it started, in whatever unit the system has: with the pid, which process this is.
    pub start: u64,
    pub name: String,
    /// Share of the whole CPU (all threads), like the CPU usage figure.
    pub cpu: f32,
    pub mem_mb: f32,
    pub gpu: f32,
    pub vram_mb: f32,
    pub mine: bool,
}

/// What DRM fdinfo has counted for a program so far. xe counts GPU cycles against the card's own clock, the other
/// drivers nanoseconds of engine time.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Gpu {
    ns: u64,
    cycles: u64,
    clock: u64,
    vram_kib: u64,
}

#[cfg(target_os = "linux")]
impl Gpu {
    /// One open file's client id and counters.
    fn client(info: &str) -> (Option<u64>, Gpu) {
        let (mut client, mut g) = (None, Gpu::default());
        for line in info.lines() {
            let Some((k, val)) = line.split_once(':') else { continue };
            let mut val = val.split_ascii_whitespace();
            let n = val.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
            match k {
                "drm-client-id" => client = Some(n),
                "drm-engine-gfx" | "drm-engine-compute" | "drm-engine-render" => g.ns += n,
                "drm-cycles-rcs" => g.cycles = n,
                "drm-total-cycles-rcs" => g.clock = n,
                // xe numbers its memory (vram0), i915 calls it local0
                _ if k == "drm-memory-vram" || k.starts_with("drm-resident-vram") || k.starts_with("drm-resident-local") => {
                    // the kernel picks the unit by how round the size is; none is bytes
                    let kib = match val.next() {
                        Some("MiB") => n.saturating_mul(1024),
                        Some("KiB") => n,
                        _ => n / 1024,
                    };
                    g.vram_kib = g.vram_kib.max(kib);
                }
                _ => {}
            }
        }
        (client, g)
    }

    /// Share of the card used since `was`, `dt` seconds ago.
    fn percent(self, was: Gpu, dt: f64) -> f32 {
        let timed = self.ns.saturating_sub(was.ns) as f64 / (dt * 1e9);
        let clock = self.clock.saturating_sub(was.clock);
        let counted = if clock > 0 { self.cycles.saturating_sub(was.cycles) as f64 / clock as f64 } else { 0.0 };
        ((timed + counted) * 100.0).min(100.0) as f32
    }
}

/// A program's DRM clients (its contexts on a card), each with its own counters, by id.
#[cfg(target_os = "linux")]
type Clients = HashMap<String, Gpu>;

#[cfg(target_os = "linux")]
pub struct ProcSampler {
    /// Processor ticks and graphics counters at the last pass.
    prev: HashMap<u32, (u64, Clients)>,
    /// fd numbers that point at /dev/dri, rescanned every few passes.
    drm: HashMap<u32, Vec<String>>,
    prev_t: Option<Instant>,
    pass: u64,
    hz: f64,
    page: f64,
    uid: u32,
    ncpu: f64,
}

#[cfg(target_os = "linux")]
impl ProcSampler {
    pub fn new() -> Self {
        let (hz, page) = unsafe { (libc::sysconf(libc::_SC_CLK_TCK), libc::sysconf(libc::_SC_PAGESIZE)) };
        ProcSampler {
            prev: HashMap::new(),
            drm: HashMap::new(),
            prev_t: None,
            pass: 0,
            hz: hz.max(1) as f64,
            page: page.max(1) as f64,
            uid: unsafe { libc::getuid() },
            ncpu: std::thread::available_parallelism().map_or(1, |n| n.get()) as f64,
        }
    }

    pub fn sample(&mut self) -> Vec<Proc> {
        let now = Instant::now();
        let dt = self.prev_t.map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.prev_t = Some(now);
        self.read(&crate::sys::sys("/proc"), dt)
    }

    /// The programs under `proc`, with what they used in the `dt` seconds since the last pass (0: there was none).
    fn read(&mut self, proc: &Path, dt: f64) -> Vec<Proc> {
        let rescan = self.pass % 5 == 0;
        self.pass += 1;
        let (mut out, mut next) = (Vec::new(), HashMap::new());
        for e in fs::read_dir(proc).into_iter().flatten().flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
            let dir = e.path();
            let Ok(cmd) = fs::read(dir.join("cmdline")) else { continue };
            if cmd.is_empty() {
                continue; // kernel thread
            }
            let Ok(stat) = fs::read_to_string(dir.join("stat")) else { continue };
            let Some((_, rest)) = stat.rsplit_once(')') else { continue };
            let f: Vec<&str> = rest.split_ascii_whitespace().collect();
            if f.len() < 22 {
                continue;
            }
            let ticks = f[11].parse::<u64>().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
            let rss_mb = f[21].parse::<f64>().unwrap_or(0.0) * self.page / 1048576.0;
            let mine = fs::metadata(&dir).is_ok_and(|m| m.uid() == self.uid);
            let gpu = if mine { self.gpu(pid, &dir, rescan) } else { Clients::new() };
            let (cpu, used) = match self.prev.get(&pid) {
                // a client only found now may have counted for minutes: its part starts with the next pass
                Some((pt, pg)) if dt > 0.0 => (ticks.saturating_sub(*pt) as f64 / self.hz / dt * 100.0 / self.ncpu, gpu.iter().filter_map(|(c, g)| Some(g.percent(*pg.get(c)?, dt))).sum::<f32>().min(100.0)),
                _ => (0.0, 0.0),
            };
            let vram_kib: u64 = gpu.values().map(|g| g.vram_kib).sum();
            next.insert(pid, (ticks, gpu));
            out.push(Proc {
                pid,
                start: f[19].parse().unwrap_or(0),
                name: name(&cmd, &stat),
                cpu: cpu as f32,
                mem_mb: rss_mb as f32,
                gpu: used,
                vram_mb: vram_kib as f32 / 1024.0,
                mine,
            });
        }
        self.drm.retain(|pid, _| next.contains_key(pid));
        self.prev = next;
        out
    }

    fn gpu(&mut self, pid: u32, dir: &Path, rescan: bool) -> Clients {
        if rescan || !self.drm.contains_key(&pid) {
            let fds = fs::read_dir(dir.join("fd")).into_iter().flatten().flatten();
            let fds = fds.filter(|e| fs::read_link(e.path()).is_ok_and(|l| l.starts_with("/dev/dri/")));
            self.drm.insert(pid, fds.map(|e| e.file_name().to_string_lossy().into_owned()).collect());
        }
        self.drm[&pid].iter().filter_map(|fd| {
            let (client, g) = Gpu::client(&fs::read_to_string(dir.join("fdinfo").join(fd)).ok()?);
            // (a client open through several files counts once)
            Some((client.map_or_else(|| format!("fd {fd}"), |c| c.to_string()), g))
        }).collect()
    }
}

/// When the process that has this pid now started (`Proc::start`); None when there is none.
#[cfg(target_os = "linux")]
pub fn started(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(crate::sys::sys(&format!("/proc/{pid}/stat"))).ok()?;
    stat.rsplit_once(')')?.1.split_ascii_whitespace().nth(19)?.parse().ok()
}

#[cfg(target_os = "linux")]
/// Executable name: argv[0]'s basename (Windows paths too, for Proton games), else the kernel's comm.
pub(crate) fn name(cmd: &[u8], stat: &str) -> String {
    let arg0 = String::from_utf8_lossy(cmd.split(|b| *b == 0).next().unwrap_or_default()).into_owned();
    let arg0 = arg0.split(" --").next().unwrap_or_default(); // Chromium-style rewritten argv
    let base = arg0.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    if !base.is_empty() {
        return base.to_string();
    }
    stat.split_once('(').and_then(|(_, r)| r.rsplit_once(')')).map_or(String::new(), |(c, _)| c.to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_programs_figures_come_from_what_it_did_since_the_last_pass() {
        let d = std::env::temp_dir().join(format!("cinder-test-{}-procs", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let put = |p: &str, text: &str| {
            let p = d.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        // (after the name: state, then the fields up to utime 14, stime 15, starttime 22 and rss 24)
        let stat = |pid: u32, comm: &str, user: u64, system: u64, pages: u64| put(&format!("{pid}/stat"), &format!("{pid} ({comm}) S 1 1 1 0 -1 4194304 0 0 0 0 {user} {system} 0 0 20 0 1 0 9100 0 {pages} 0 0\n"));
        let gpu = |fd: u32, info: &str| {
            put(&format!("100/fdinfo/{fd}"), info);
            fs::create_dir_all(d.join("100/fd")).unwrap();
            let _ = std::os::unix::fs::symlink("/dev/dri/renderD128", d.join(format!("100/fd/{fd}")));
        };
        let amd = |ns: u64| format!("drm-driver:\tamdgpu\ndrm-client-id:\t7\ndrm-engine-gfx:\t{ns} ns\ndrm-engine-compute:\t0 ns\ndrm-resident-vram:\t2048 KiB\ndrm-memory-vram:\t2048 KiB\n");
        put("100/cmdline", "/opt/example/game\0--fast\0");
        stat(100, "a) (b", 5000, 700, 512);
        // one client open through two files, and a file that isn't the card's
        [5, 6].iter().for_each(|fd| gpu(*fd, &amd(9_000_000_000)));
        put("100/fdinfo/7", &amd(1).replace("id:\t7", "id:\t8"));
        // a kernel thread, a program that ended while it was read, and what isn't a program
        put("200/cmdline", "");
        stat(200, "kworker/0:1", 1, 1, 0);
        put("300/cmdline", "/usr/bin/ended\0");
        put("meminfo", "MemTotal: 1 kB\n");

        let mut s = ProcSampler { hz: 100.0, page: 4096.0, ncpu: 4.0, ..ProcSampler::new() };
        let first = s.read(&d, 0.0);
        assert_eq!(first.iter().map(|p| (p.pid, p.start, p.name.as_str(), p.cpu, p.gpu, p.mem_mb, p.vram_mb, p.mine)).collect::<Vec<_>>(), [(100, 9_100, "game", 0.0, 0.0, 2.0, 2.0, true)]);

        // a second later: one of the four processors kept busy, a quarter of the card's time; and a program new since
        stat(100, "a) (b", 5060, 740, 512);
        [5, 6].iter().for_each(|fd| gpu(*fd, &amd(9_250_000_000)));
        put("400/cmdline", "/usr/bin/new\0");
        stat(400, "new", 90_000, 0, 1);
        let mut now = s.read(&d, 1.0);
        now.sort_by_key(|p| p.pid);
        assert_eq!(now.iter().map(|p| (p.pid, p.cpu, p.gpu)).collect::<Vec<_>>(), [(100, 25.0, 25.0), (400, 0.0, 0.0)], "a new program's past isn't this second's");

        // a context it opened a while ago is found only now (the files are looked through every fifth pass): what that
        // counted before isn't this second's either, and from the next second on both count
        gpu(8, &amd(80_000_000_000).replace("id:\t7", "id:\t9"));
        s.pass = 5;
        let game = |s: &mut ProcSampler| s.read(&d, 1.0).iter().find(|p| p.pid == 100).map(|p| (p.gpu, p.vram_mb)).unwrap();
        [5, 6].iter().for_each(|fd| gpu(*fd, &amd(9_500_000_000)));
        assert_eq!(game(&mut s), (25.0, 4.0));
        [5, 6].iter().for_each(|fd| gpu(*fd, &amd(9_750_000_000)));
        gpu(8, &amd(80_500_000_000).replace("id:\t7", "id:\t9"));
        assert_eq!(game(&mut s), (75.0, 4.0));

        // somebody else's program: its graphics use isn't read
        s.uid = s.uid.wrapping_add(1);
        assert!(s.read(&d, 1.0).iter().all(|p| !p.mine && p.gpu == 0.0 && p.vram_mb == 0.0));
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn each_drivers_graphics_counters_are_read() {
        // xe: cycles against the card's clock, its memory numbered, sizes in whichever unit is round
        let xe = |cycles: u64, clock: u64| Gpu::client(&format!("drm-driver:\txe\ndrm-client-id:\t3\ndrm-pdev:\t0000:03:00.0\ndrm-total-system:\t0\ndrm-resident-vram0:\t1536 MiB\ndrm-cycles-rcs:\t{cycles}\ndrm-total-cycles-rcs:\t{clock}\ndrm-cycles-bcs:\t99\ndrm-total-cycles-bcs:\t{clock}\n"));
        let (client, was) = xe(1_000, 10_000);
        assert_eq!((client, was), (Some(3), Gpu { ns: 0, cycles: 1_000, clock: 10_000, vram_kib: 1536 * 1024 }));
        assert_eq!(xe(1_250, 11_000).1.percent(was, 1.0), 25.0);
        assert_eq!(was.percent(was, 1.0), 0.0, "the card's clock stands still while it sleeps");
        assert_eq!(xe(1_000_000, 11_000).1.percent(was, 1.0), 100.0);
        // i915: nanoseconds, its memory called local0; what isn't the card's own memory doesn't count
        let i915 = |ns: u64, size: &str| Gpu::client(&format!("drm-driver:\ti915\ndrm-client-id:\t4\ndrm-resident-system0:\t9 MiB\ndrm-resident-local0:\t{size}\ndrm-engine-render:\t{ns} ns\ndrm-engine-copy:\t77 ns\n")).1;
        let was = i915(5_000_000_000, "12 KiB");
        assert_eq!((was.ns, was.vram_kib, i915(0, "8192").vram_kib, i915(0, "0").vram_kib), (5_000_000_000, 12, 8, 0));
        assert_eq!(i915(5_500_000_000, "12 KiB").percent(was, 1.0), 50.0);
        // a driver that counts nothing
        assert_eq!(Gpu::client("pos:\t0\nflags:\t02\n"), (None, Gpu::default()));
    }

    #[test]
    fn names() {
        assert_eq!(super::name(b"Z:\\games\\Cyberpunk 2077\\bin\\Cyberpunk2077.exe\0-x\0", ""), "Cyberpunk2077.exe");
        assert_eq!(super::name(b"/usr/bin/kwin_wayland\0--xwayland\0", ""), "kwin_wayland");
        assert_eq!(super::name(b"/opt/app/steamwebhelper --type=renderer\0", ""), "steamwebhelper");
        assert_eq!(super::name(b"\0", "12 (kworker/0:1) S 2"), "kworker/0:1");
    }
}
