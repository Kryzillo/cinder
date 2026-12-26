//! What the processor and the graphics card themselves say is holding them back, from the kernel's documented files:
//! Intel's thermal_throttle counters, amdgpu's gpu_metrics table, and i915's and xe's throttle reasons. The parsers
//! take a file's contents, so the tests feed them tables built in code. Nothing here guesses from a temperature.

use super::rd;
use crate::sampler::why;
use std::fs;
use std::path::{Path, PathBuf};

/// What one gpu_metrics table says about throttling (the layouts are in the kernel's kgd_pp_interface.h).
#[derive(Debug, PartialEq)]
pub enum AmdTable {
    /// The firmware's throttle bits (SMU_THROTTLER_*): tables v1.3 (graphics cards) and v2.2 to v2.4 (APUs).
    Bits(u64),
    /// Time spent in each throttler so far (v3.0, Ryzen AI 300): processor hot, the three power limits, then core,
    /// graphics and chip temperature.
    Residency([u32; 7]),
    /// Older tables only have a status word whose bits differ from chip to chip, and the data-centre ones (v1.4 on)
    /// are laid out differently again: nothing a program can rely on.
    Unknown,
}

/// Reads a gpu_metrics table: byte 2 is its format, byte 3 its revision.
pub fn amd_table(b: &[u8]) -> AmdTable {
    let bits = |at: usize| b.get(at..at + 8).map_or(AmdTable::Unknown, |x| AmdTable::Bits(u64::from_le_bytes(x.try_into().unwrap_or_default())));
    match (b.get(2), b.get(3)) {
        (Some(1), Some(3)) => bits(112),
        (Some(2), Some(2..=4)) => bits(120),
        (Some(3), Some(0)) if b.len() >= 256 => AmdTable::Residency(std::array::from_fn(|i| u32::from_le_bytes(b[228 + 4 * i..232 + 4 * i].try_into().unwrap_or_default()))),
        _ => AmdTable::Unknown,
    }
}

/// The throttle bit each v3.0 residency counter stands for: PROCHOT_CPU, SPL, FPPT, SPPT, TEMP_CORE, TEMP_GPU, TEMP_SOC.
const RESIDENCY_BITS: [u64; 7] = [1 << 46, 1 << 4, 1 << 5, 1 << 6, 1 << 33, 1 << 32, 1 << 37];

/// Turns successive gpu_metrics tables into throttle bits, whichever kind the table is.
#[derive(Default)]
pub struct Amd {
    prev: Option<[u32; 7]>,
}

impl Amd {
    /// The throttle bits in force and the bits this table can report; `None` when it reports none.
    pub fn bits(&mut self, table: &[u8]) -> Option<(u64, u64)> {
        match amd_table(table) {
            AmdTable::Bits(b) => Some((b, u64::MAX)),
            AmdTable::Residency(now) => {
                // a counter that grew since the last read means its throttler was at work in between. The counters
                // run from boot, so the first read is only the baseline, and so is one after they went backwards
                // (a resume from sleep resets them)
                let prev = self.prev.replace(now).filter(|p| p.iter().zip(&now).all(|(p, n)| n >= p));
                let grew = |i: usize| prev.is_some_and(|p| now[i] > p[i]);
                Some(((0..7).filter(|&i| grew(i)).fold(0, |all, i| all | RESIDENCY_BITS[i]), RESIDENCY_BITS.iter().fold(0, |all, b| all | b)))
            }
            AmdTable::Unknown => None,
        }
    }
}

/// Why a gpu_metrics table gives no throttle reasons, for the Thermal history page.
pub fn amd_gap(table: Option<&[u8]>, what: &str) -> String {
    match table {
        Some(b) if b.len() >= 4 => format!("This {what}'s firmware table (gpu_metrics version {}.{}) has no throttle reasons that mean the same on every chip.", b[2], b[3]),
        _ => format!("This {what}'s driver has no firmware table (gpu_metrics) to read throttle reasons from."),
    }
}

/// Intel processors count their own thermal throttling (the thermal_throttle files): the count rises when throttling
/// starts, and the time is added when it ends. This follows the two from one read to the next.
#[derive(Clone, Copy, Default)]
pub struct CpuHeat {
    seen: Option<(u64, u64)>,
    /// An episode started and hasn't been seen to end.
    open: bool,
}

impl CpuHeat {
    /// Whether the processor was thermal throttling since the last read. `at_limit`: it reads within a few degrees
    /// of the temperature it throttles at, which only ever keeps an episode the counters started open.
    pub fn step(&mut self, count: u64, ms: u64, at_limit: bool) -> bool {
        // the counters run from boot, so the first read is only the baseline; so is one after they went backwards
        let Some((count0, ms0)) = self.seen.replace((count, ms)).filter(|p| count >= p.0 && ms >= p.1) else {
            self.open = false;
            return false;
        };
        let (started, ended) = (count > count0, ms > ms0);
        // short spikes are counted but never timed, so an episode with no end in sight also closes once the
        // processor has cooled off its limit. Time is added at an end without saying how many ended, so after one
        // nothing shows another still on: holding it open then would rest on the temperature alone
        self.open = at_limit && !ended && (started || self.open);
        started || ended || self.open
    }
}

/// The reason an i915 or xe throttle file stands for, by the file's name without its prefix.
pub fn intel_reason(name: &str) -> u8 {
    match name {
        "pl1" | "pl2" | "pl4" | "psys_pl1" | "psys_pl2" | "psys_crit" | "pwrbrk" => why::POWER,
        "thermal" | "prochot" | "ratl" | "vr_thermalert" | "vr_thermal" | "soc_thermal" | "mem_thermal" | "soc_avg_thermal" => why::THERMAL,
        "vr_tdc" | "iccmax" => why::CURRENT,
        "fastvmode" => why::VOLTAGE,
        _ => why::OTHER, // p0_freq, and whatever a newer driver adds
    }
}

/// An Intel card's throttle files: `status` (0 or 1) and one file per reason.
pub struct IntelGt {
    status: PathBuf,
    reasons: Vec<(PathBuf, u8)>,
}

impl IntelGt {
    /// i915 keeps them in cardN/gt/gt0 as throttle_reason_*, xe in the device's tile0/gt0/freq0/throttle as status
    /// and reason_*. Neither makes them for hardware that can't tell.
    /// shortcut: the first GT only; read gt1 too if a card's media engine ever needs its own line
    pub fn open(card: &Path, dev: &Path) -> Option<IntelGt> {
        let places = [(card.join("gt/gt0"), "throttle_reason_status", "throttle_reason_"), (dev.join("tile0/gt0/freq0/throttle"), "status", "reason_")];
        let (dir, status, prefix) = places.into_iter().find(|(dir, status, _)| dir.join(status).exists())?;
        let reason = |e: fs::DirEntry| e.file_name().to_string_lossy().strip_prefix(prefix).filter(|r| *r != "status").map(|r| (e.path(), intel_reason(r)));
        Some(IntelGt { status: dir.join(status), reasons: fs::read_dir(&dir).ok()?.flatten().filter_map(reason).collect() })
    }

    /// The reasons this card can give. A set status with no reason beside it counts as "another limit".
    pub fn can(&self) -> u8 {
        self.reasons.iter().fold(why::OTHER, |all, r| all | r.1)
    }

    /// The reasons in force now; `None` when the status can't be read. The reason files are read only while the
    /// status is set.
    pub fn now(&self) -> Option<u8> {
        match rd(&self.status)?.as_str() {
            "0" => Some(0),
            "1" => Some(match self.reasons.iter().filter(|r| rd(&r.0).as_deref() == Some("1")).fold(0, |all, r| all | r.1) {
                0 => why::OTHER,
                now => now,
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A gpu_metrics table of `len` bytes with its header and the given bytes at the given places.
    fn table(format: u8, revision: u8, len: usize, at: &[(usize, &[u8])]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        b[..2].copy_from_slice(&(len as u16).to_le_bytes());
        (b[2], b[3]) = (format, revision);
        for (i, bytes) in at {
            b[*i..*i + bytes.len()].copy_from_slice(bytes);
        }
        b
    }

    #[test]
    fn gpu_metrics_throttle_bits_by_version() {
        let hotspot = (1u64 << 36 | 1).to_le_bytes();
        // v1.3 (graphics cards since RX 6000): the bits sit at byte 112 of 120
        assert_eq!(amd_table(&table(1, 3, 120, &[(112, &hotspot)])), AmdTable::Bits(1 << 36 | 1));
        // v2.2 to v2.4 (APUs): at byte 120, whatever follows them
        for (revision, len) in [(2, 128), (3, 136), (4, 156)] {
            assert_eq!(amd_table(&table(2, revision, len, &[(120, &hotspot)])), AmdTable::Bits(1 << 36 | 1), "v2.{revision}");
        }
        // older tables have only the chip-specific status word (set here, and never read); v1.4 on are data-centre
        // layouts; v3.1 doesn't exist yet
        for (format, revision, len) in [(1, 0, 96), (1, 1, 96), (1, 2, 104), (1, 4, 352), (1, 5, 120), (2, 0, 104), (2, 1, 116), (3, 1, 264), (0, 0, 120)] {
            let old = table(format, revision, len, &[(68, &[0xFF; 4])]);
            assert_eq!(amd_table(&old), AmdTable::Unknown, "v{format}.{revision}");
            assert_eq!(Amd::default().bits(&old), None, "v{format}.{revision}: not reported, which is not the same as not throttling");
        }
        // a table cut short (a driver bug, a torn read) is nothing, not a panic
        for cut in [0, 3, 4, 119] {
            assert_eq!(amd_table(&table(1, 3, 120, &[])[..cut]), AmdTable::Unknown);
        }
        assert_eq!(amd_table(&table(2, 2, 128, &[])[..127]), AmdTable::Unknown);
        assert_eq!(amd_table(&table(3, 0, 264, &[])[..255]), AmdTable::Unknown);
        assert!(amd_gap(Some(&table(1, 2, 104, &[])), "graphics card").contains("version 1.2"));
        assert!(amd_gap(None, "processor").contains("no firmware table"));
    }

    #[test]
    fn residency_counters_count_only_what_grew() {
        let v3 = |c: [u32; 7]| {
            let bytes: Vec<u8> = c.iter().flat_map(|x| x.to_le_bytes()).collect();
            table(3, 0, 264, &[(228, &bytes)])
        };
        assert_eq!(amd_table(&v3([1, 2, 3, 4, 5, 6, 7])), AmdTable::Residency([1, 2, 3, 4, 5, 6, 7]));
        let mut a = Amd::default();
        let can = 1 << 46 | 0x70 | 1 << 33 | 1 << 32 | 1 << 37;
        // since boot the chip has throttled plenty: the first read says nothing about now
        assert_eq!(a.bits(&v3([900, 50, 0, 0, 7, 0, 0])), Some((0, can)));
        assert_eq!(a.bits(&v3([900, 50, 0, 0, 7, 0, 0])), Some((0, can)));
        // the sustained power limit and the core temperature throttler worked since
        assert_eq!(a.bits(&v3([900, 50, 0, 3, 9, 0, 0])), Some((1 << 6 | 1 << 33, can)));
        assert_eq!(a.bits(&v3([901, 51, 1, 3, 9, 1, 1])), Some((1 << 46 | 1 << 4 | 1 << 5 | 1 << 32 | 1 << 37, can)));
        assert_eq!(a.bits(&v3([901, 51, 1, 3, 9, 1, 1])), Some((0, can)));
        // counters back at zero after a resume: a new baseline, not a burst of throttling
        assert_eq!(a.bits(&v3([0, 4, 0, 0, 0, 0, 0])), Some((0, can)));
        assert_eq!(a.bits(&v3([0, 5, 0, 0, 0, 0, 0])), Some((1 << 4, can)));
        // bits tables report every bit
        assert_eq!(a.bits(&table(1, 3, 120, &[(112, &[1])])), Some((1, u64::MAX)));
    }

    #[test]
    fn intel_throttle_counters_follow_an_episode() {
        let mut c = CpuHeat::default();
        // (count, total ms, at its limit) -> throttling
        for (i, (count, ms, at_limit, want)) in [
            (5000, 120_000, true, false), // since boot: only the baseline, however hot it is now
            (5000, 120_000, true, false), // at its limit with still counters: a temperature alone is not throttling
            (5001, 120_000, true, true),  // it started
            (5001, 120_000, true, true),  // no end counted, still at the limit: still on
            (5001, 120_000, true, true),
            (5001, 123_000, true, true),  // it ended in this second, 3 s counted
            (5001, 123_000, true, false), // and stays ended
            (5003, 123_400, true, true),  // two more, with time counted: one is over, and so may the other be
            (5003, 123_400, true, false), // so staying at the limit doesn't keep it going
            (5004, 123_400, true, true),  // one starts
            (5004, 123_400, false, false), // cooled off without an end being counted (a spike too short to time)
            (5005, 123_400, false, true), // a spike counts for the second it happened in
            (5005, 123_400, false, false),
            (3, 0, true, false),          // counters reset: a new baseline
            (4, 0, false, true),
            (5, 400, true, true),         // one that started and ended between two reads
            (5, 400, true, false),        // is over: staying at the limit doesn't keep it going
            (5, 400, true, false),
            (6, 400, true, true),         // one starts
            (7, 900, true, true),         // it ends and another starts, which may be over too
            (7, 900, true, false),        // the counters don't say it's still on, so the temperature doesn't either
            (7, 1300, true, true),        // its end still counts for the second it's seen in
            (7, 1300, true, false),
            (9, 1900, true, true),        // sustained heat: several start and end between two reads, every read
            (12, 2700, true, true),
            (12, 2700, true, false),      // and once the counters stand still it's over, however hot it stays
            (12, 2700, true, false),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(c.step(count, ms, at_limit), want, "step {i}");
        }
    }

    #[test]
    fn intel_graphics_throttle_reasons() {
        for (name, want) in [
            ("pl1", why::POWER),
            ("pl2", why::POWER),
            ("pl4", why::POWER),
            ("thermal", why::THERMAL),
            ("prochot", why::THERMAL),
            ("ratl", why::THERMAL),
            ("vr_thermalert", why::THERMAL),
            ("vr_tdc", why::CURRENT),
            // xe on newer cards
            ("vr_thermal", why::THERMAL),
            ("soc_thermal", why::THERMAL),
            ("mem_thermal", why::THERMAL),
            ("soc_avg_thermal", why::THERMAL),
            ("iccmax", why::CURRENT),
            ("pwrbrk", why::POWER),
            ("fastvmode", why::VOLTAGE),
            ("psys_pl1", why::POWER),
            ("psys_pl2", why::POWER),
            ("psys_crit", why::POWER),
            ("p0_freq", why::OTHER),
            ("something_new", why::OTHER),
        ] {
            assert_eq!(intel_reason(name), want, "{name}");
        }
        let d = std::env::temp_dir().join(format!("cinder-test-{}-gt", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let (i915, xe) = (d.join("card1/gt/gt0"), d.join("dev/tile0/gt0/freq0/throttle"));
        fs::create_dir_all(&i915).unwrap();
        fs::create_dir_all(&xe).unwrap();
        // a card whose driver made no throttle files reports nothing
        assert!(IntelGt::open(&d.join("card1"), &d.join("dev")).is_none());
        let set = |dir: &Path, files: &[(&str, &str)]| files.iter().for_each(|(f, text)| fs::write(dir.join(f), format!("{text}\n")).unwrap());
        set(&i915, &[("throttle_reason_status", "0"), ("throttle_reason_pl1", "1"), ("throttle_reason_thermal", "0"), ("throttle_reason_vr_tdc", "0"), ("rps_cur_freq_mhz", "1")]);
        let gt = IntelGt::open(&d.join("card1"), &d.join("nowhere")).unwrap();
        assert_eq!(gt.can(), why::POWER | why::THERMAL | why::CURRENT | why::OTHER);
        assert_eq!(gt.now(), Some(0), "a reason file left set means nothing while the status is clear");
        set(&i915, &[("throttle_reason_status", "1"), ("throttle_reason_thermal", "1")]);
        assert_eq!(gt.now(), Some(why::POWER | why::THERMAL));
        set(&i915, &[("throttle_reason_pl1", "0"), ("throttle_reason_thermal", "0")]);
        assert_eq!(gt.now(), Some(why::OTHER), "throttled, with no reason given");
        set(&i915, &[("throttle_reason_status", "")]);
        assert_eq!(gt.now(), None);
        // xe: status, the reasons as text (not read) and one file each
        set(&xe, &[("status", "1"), ("reasons", "prochot iccmax"), ("reason_prochot", "1"), ("reason_iccmax", "1"), ("reason_pl1", "0"), ("reason_fastvmode", "0")]);
        let gt = IntelGt::open(&d.join("nowhere"), &d.join("dev")).unwrap();
        assert_eq!(gt.reasons.len(), 4);
        assert_eq!((gt.can(), gt.now()), (why::THERMAL | why::CURRENT | why::POWER | why::VOLTAGE | why::OTHER, Some(why::THERMAL | why::CURRENT)));
        let _ = fs::remove_dir_all(&d);
    }

    /// Reads this PC's real files through the parsers, changing nothing: `cargo test -- --ignored this_pcs`.
    #[test]
    #[ignore = "reads the real /sys of the PC it runs on"]
    fn this_pcs_throttle_files_parse() {
        let dir = Path::new("/sys/devices/system/cpu/cpu0/thermal_throttle");
        let read = |f: &str| rd(dir.join(f)).map(|s| s.parse::<u64>());
        for f in ["package_throttle_count", "package_throttle_total_time_ms", "core_throttle_count", "core_throttle_total_time_ms"] {
            println!("{f}: {:?}", read(f));
            assert!(read(f).is_none_or(|n| n.is_ok()), "{f} isn't a number");
        }
        for card in fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("device/gpu_metrics").exists()) {
            let Ok(b) = fs::read(card.join("device/gpu_metrics")) else { continue };
            let size = u16::from_le_bytes([b[0], b[1]]) as usize;
            println!("{}: gpu_metrics v{}.{}, {size} bytes: {:?}", card.display(), b[2], b[3], amd_table(&b));
            assert_eq!(size, b.len(), "the table's own size matches what was read");
            if (b[2], b[3]) == (1, 3) {
                let AmdTable::Bits(bits) = amd_table(&b) else { panic!("v1.3 has throttle bits") };
                assert_eq!(bits & !(0xFF | 0xFF << 16 | 0xFFFF << 32 | 0x3 << 56), 0, "only bits the kernel documents: {bits:#x}");
            }
        }
        if let Some(gt) = fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().find_map(|e| IntelGt::open(&e.path(), &e.path().join("device"))) {
            println!("intel: can {:#x}, now {:?}", gt.can(), gt.now());
        }
    }
}
