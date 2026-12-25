//! Per-process CPU, memory and GPU use. Sampled only while the Processes page is open. This is the Linux sampler
//! (/proc and DRM fdinfo); Windows has its own in sys/windows.rs.

#[cfg(target_os = "linux")]
use std::{collections::HashMap, fs, os::unix::fs::MetadataExt, path::Path, time::Instant};

#[cfg(windows)]
pub use crate::sys::ProcSampler;

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    /// Share of the whole CPU (all threads), like the CPU usage figure.
    pub cpu: f32,
    pub mem_mb: f32,
    pub gpu: f32,
    pub vram_mb: f32,
    pub mine: bool,
}

#[cfg(target_os = "linux")]
pub struct ProcSampler {
    prev: HashMap<u32, (u64, u64)>,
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
        let rescan = self.pass % 5 == 0;
        self.pass += 1;
        let (mut out, mut next) = (Vec::new(), HashMap::new());
        for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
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
            let (gpu_ns, vram_kib) = if mine { self.gpu(pid, &dir, rescan) } else { (0, 0) };
            let (pt, pg) = self.prev.get(&pid).copied().unwrap_or((ticks, gpu_ns));
            let (cpu, gpu) = if dt > 0.0 {
                (ticks.saturating_sub(pt) as f64 / self.hz / dt * 100.0 / self.ncpu, gpu_ns.saturating_sub(pg) as f64 / (dt * 1e9) * 100.0)
            } else {
                (0.0, 0.0)
            };
            next.insert(pid, (ticks, gpu_ns));
            out.push(Proc {
                pid,
                name: name(&cmd, &stat),
                cpu: cpu as f32,
                mem_mb: rss_mb as f32,
                gpu: gpu.min(100.0) as f32,
                vram_mb: vram_kib as f32 / 1024.0,
                mine,
            });
        }
        self.drm.retain(|pid, _| next.contains_key(pid));
        self.prev = next;
        out
    }

    /// Total GPU engine time (ns) and resident VRAM (KiB) across the process's DRM clients.
    fn gpu(&mut self, pid: u32, dir: &Path, rescan: bool) -> (u64, u64) {
        if rescan || !self.drm.contains_key(&pid) {
            let fds = fs::read_dir(dir.join("fd")).into_iter().flatten().flatten();
            let fds = fds.filter(|e| fs::read_link(e.path()).is_ok_and(|l| l.starts_with("/dev/dri/")));
            self.drm.insert(pid, fds.map(|e| e.file_name().to_string_lossy().into_owned()).collect());
        }
        let (mut seen, mut ns, mut vram) = (Vec::new(), 0, 0);
        for fd in &self.drm[&pid] {
            let Ok(info) = fs::read_to_string(dir.join("fdinfo").join(fd)) else { continue };
            let (mut client, mut engine, mut mem) = (None, 0u64, 0u64);
            for line in info.lines() {
                let Some((k, val)) = line.split_once(':') else { continue };
                let n = val.split_ascii_whitespace().next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                match k {
                    "drm-client-id" => client = Some(n),
                    "drm-engine-gfx" | "drm-engine-compute" | "drm-engine-render" => engine += n,
                    "drm-resident-vram" | "drm-memory-vram" => mem = mem.max(n),
                    _ => {}
                }
            }
            if let Some(c) = client {
                if seen.contains(&c) {
                    continue; // same client open through several fds
                }
                seen.push(c);
            }
            ns += engine;
            vram += mem;
        }
        (ns, vram)
    }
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
    #[test]
    fn names() {
        assert_eq!(super::name(b"Z:\\games\\Cyberpunk 2077\\bin\\Cyberpunk2077.exe\0-x\0", ""), "Cyberpunk2077.exe");
        assert_eq!(super::name(b"/usr/bin/kwin_wayland\0--xwayland\0", ""), "kwin_wayland");
        assert_eq!(super::name(b"/opt/app/steamwebhelper --type=renderer\0", ""), "steamwebhelper");
        assert_eq!(super::name(b"\0", "12 (kworker/0:1) S 2"), "kworker/0:1");
    }
}
