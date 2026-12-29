//! AMD Ryzen (families 17h, 19h, 1Ah): temperature from the system management network, package power from the
//! energy counter.
//!
//! Nothing else is read: AMD has no temperature per core, documents no limit-reason register and no power limits a
//! reader could rely on, and how a core's voltage request is encoded on AM5 isn't confirmed.

use super::bus::{Msr, Smn};
use super::cpuid::CpuId;
use super::intel::{Asker, Energy};
use super::status::Status;

/// The reported temperature (Tctl), at the same address in all three families.
const SMN_TCTL: u32 = 0x0005_9800;
/// The unit the energy counter counts in.
const MSR_PWR_UNIT: u32 = 0xc001_0299;
/// The package's energy counter.
const MSR_PKG_ENERGY: u32 = 0xc001_029b;

/// Every register this reader may ever ask for, for the support document. All are only read.
pub const AMD_MSRS: [u32; 2] = [MSR_PWR_UNIT, MSR_PKG_ENERGY];
/// Every management-network address this reader may ever ask for: Tctl, then each place a model keeps its dies'
/// temperatures (`CCDS`).
pub const AMD_SMN: [u32; 37] = [
    SMN_TCTL,
    0x59954, 0x59958, 0x5995c, 0x59960, 0x59964, 0x59968, 0x5996c, 0x59970,
    0x599f0, 0x599f4, 0x599f8, 0x599fc, 0x59a00, 0x59a04, 0x59a08, 0x59a0c, 0x59a10, 0x59a14, 0x59a18, 0x59a1c, 0x59a20, 0x59a24, 0x59a28, 0x59a2c,
    0x59b00, 0x59b04, 0x59b08, 0x59b0c, 0x59b10, 0x59b14, 0x59b18, 0x59b1c, 0x59b20, 0x59b24, 0x59b28, 0x59b2c,
];

/// Family-17h processors whose Tctl runs ahead of the die, and by how many °C: the Linux kernel's table (k10temp),
/// matched as it matches, by the name the processor gives itself containing the text.
const TCTL_OFFSETS: [(&str, f32); 6] = [
    ("AMD Ryzen 5 1600X", 20.0),
    ("AMD Ryzen 7 1700X", 20.0),
    ("AMD Ryzen 7 1800X", 20.0),
    ("AMD Ryzen 7 2700X", 10.0),
    ("AMD Ryzen Threadripper 19", 27.0),
    ("AMD Ryzen Threadripper 29", 27.0),
];

/// A Tctl or a die at or above this many °C is dropped rather than shown. The network is read through a pair of
/// registers shared with other tools, and one that doesn't take the lock can leave another register's bits in the
/// answer, which decode to any temperature up to 255 °C. 125 is the line LibreHardwareMonitor draws for a die, the
/// only one in the sources; the kernel, which nothing can race, draws none.
const TOO_HOT_C: f32 = 125.0;

/// Where each model keeps its core complex dies' temperatures: family, first and last model, the first die's
/// register counted from Tctl's, and how many dies to look for. The kernel's table (k10temp), by family and model
/// both: the same model number in another family is another processor. A model not listed has Tctl only.
const CCDS: [(u32, u32, u32, u32, u32); 21] = [
    (0x17, 0x01, 0x01, 0x154, 4),
    (0x17, 0x08, 0x08, 0x154, 4),
    (0x17, 0x11, 0x11, 0x154, 4),
    (0x17, 0x18, 0x18, 0x154, 4),
    (0x17, 0x31, 0x31, 0x154, 8),
    (0x17, 0x47, 0x47, 0x154, 8),
    (0x17, 0x60, 0x60, 0x154, 8),
    (0x17, 0x68, 0x68, 0x154, 8),
    (0x17, 0x71, 0x71, 0x154, 8),
    (0x17, 0xa0, 0xaf, 0x300, 8),
    (0x19, 0x00, 0x01, 0x154, 8),
    (0x19, 0x08, 0x08, 0x154, 8),
    (0x19, 0x21, 0x21, 0x154, 8),
    (0x19, 0x50, 0x5f, 0x154, 8),
    (0x19, 0x40, 0x4f, 0x300, 8),
    (0x19, 0x60, 0x6f, 0x308, 8),
    (0x19, 0x70, 0x7f, 0x308, 8),
    (0x19, 0x10, 0x1f, 0x300, 12),
    (0x19, 0xa0, 0xaf, 0x300, 12),
    (0x1a, 0x00, 0x1f, 0x1f0, 16),
    (0x1a, 0x40, 0x4f, 0x308, 8),
];

/// The addresses of the dies' temperature registers on this family and model; none for one the table doesn't have.
fn ccd_addrs(family: u32, model: u32) -> Vec<u32> {
    let row = CCDS.iter().find(|(f, first, last, ..)| *f == family && (*first..=*last).contains(&model));
    row.map(|&(.., at, dies)| (0..dies).map(|i| SMN_TCTL + at + 4 * i).collect()).unwrap_or_default()
}

/// Tctl in °C from the reported-temperature register: bits 31:21 count eighths of a degree, from 49 °C lower when
/// the range bit (19) is set or both bits of the field at 17:16 are.
fn tctl(reg: u32) -> f32 {
    let t = (reg >> 21) as f32 * 0.125;
    if reg & 0x8_0000 != 0 || reg & 0x3_0000 == 0x3_0000 { t - 49.0 } else { t }
}

/// One die's temperature in °C: bits 10:0 count eighths of a degree from -49 °C. None unless bit 11 marks it valid
/// (a die this processor doesn't have reads without it).
fn ccd(reg: u32) -> Option<f32> {
    (reg & 0x800 != 0).then_some((reg & 0x7ff) as f32 * 0.125 - 49.0)
}

/// What is known about this AMD processor and what the last pass read (the energy counter's last value).
pub struct Amd {
    /// °C to take off Tctl for the die's temperature on this model.
    offset: f32,
    /// The lowest temperature shown: 0 as in the kernel, which shows anything colder as 0, except on the one
    /// embedded part rated below freezing.
    floor: f32,
    /// The dies' registers to ask: every one the model may have, until a whole pass has shown which exist.
    ccds: Vec<u32>,
    ccds_settled: bool,
    /// CPUID says the processor has energy counters.
    has_energy: bool,
    ask: Asker,
    /// The unit register, once it has been read.
    units: Option<u64>,
    pub(super) energy: Energy,
}

impl Amd {
    /// `Err` carries the sentence for `Status::cpu_note` (a family Cinder doesn't know).
    pub fn new(id: &CpuId) -> Result<Amd, String> {
        if ![0x17, 0x19, 0x1a].contains(&id.family) {
            return Err(format!("Cinder doesn't know this AMD processor family yet (family {:X}h).", id.family));
        }
        let zen1 = id.family == 0x17;
        Ok(Amd {
            offset: TCTL_OFFSETS.iter().find(|(name, _)| zen1 && id.brand.contains(name)).map_or(0.0, |o| o.1),
            floor: if zen1 && id.brand.contains("3255") { f32::MIN } else { 0.0 },
            ccds: ccd_addrs(id.family, id.model),
            ccds_settled: false,
            has_energy: id.amd_energy,
            ask: Asker::default(),
            units: None,
            energy: Energy::default(),
        })
    }

    /// One pass; `elapsed`: seconds since the last pass (0 on the first). Fills the processor fields of `out`.
    pub fn read(&mut self, msr: &mut impl Msr, smn: &mut impl Smn, elapsed: f64, out: &mut Status) {
        self.ask.new_pass();
        out.cpu_source = "AMD temperature (SMN) and energy registers".into();

        // power first: its registers need no lock, so a busy management network costs only the temperatures.
        // shortcut: the package counter is read on logical processor 0, so a second socket's power is missed; read one
        // processor per package for multi-socket boards
        if self.has_energy && self.units.is_none() {
            self.units = self.ask.msr(msr, 0, MSR_PWR_UNIT);
        }
        let asked = std::time::Instant::now();
        let counter = self.units.and_then(|_| self.ask.msr(msr, 0, MSR_PKG_ENERGY)).map(|v| v as u32);
        if self.energy.absent(counter) {
            self.ask.never_again(0, MSR_PKG_ENERGY);
        }
        // one count is 1 / 2^n J, n in bits 12:8 of the unit register
        out.cpu_w = self.energy.timed(counter, self.units.map_or(0.0, |u| 0.5f64.powi((u >> 8 & 0x1f) as i32)), elapsed, asked);

        // shortcut: one node only (PawnIO's module reads through the first host bridge), so a Threadripper or EPYC
        // with more shows the first node's temperatures; nothing to upgrade to until the module takes a node
        // 0 is what a read that didn't happen leaves, and all ones what a missing device answers: neither is a reading
        let reg = self.ask.smn(smn, SMN_TCTL).filter(|reg| *reg != 0 && *reg != u32::MAX);
        // (the bound is on what the register says, before the model's offset)
        out.cpu_temp_c = reg.map(tctl).filter(|t| *t < TOO_HOT_C).map(|t| (t - self.offset).max(self.floor));
        // a die that answered with a temperature no die has (all ones is one: 206.875 °C): a read gone wrong
        let mut wrong = false;
        let (ask, ccds) = (&mut self.ask, &self.ccds);
        let dies: Vec<(u32, f32)> = ccds.iter().filter_map(|addr| {
            let t = ccd(ask.smn(smn, *addr)?)?;
            wrong |= t >= TOO_HOT_C;
            (t < TOO_HOT_C).then_some((*addr, t))
        }).collect();
        out.ccd_temp_c = dies.iter().map(|die| die.1).collect();
        // like the kernel at start-up: the dies that answered as valid are the ones this processor has, and the rest
        // are never asked again. Only a pass in which every read came back and made sense can tell: the kernel owns
        // these registers, here a read can fail or be raced, and a die written off for that would be missing (and
        // the hottest temperature too low) until the service starts again
        if !self.ccds_settled && out.cpu_temp_c.is_some() && !self.ask.missed() && !wrong {
            self.ccds = dies.iter().map(|die| die.0).collect();
            self.ccds_settled = true;
        }
        // (as the Intel reader says it: the temperatures this pass left empty have no reading, the processor has them)
        out.cpu_missed = self.ask.missed();
        // and what is settled is said as that: a management network that isn't there (a virtual machine) is no
        // temperature, and no counters, or a unit or a counter that isn't there, is no power
        out.cpu_no_temp = self.ask.is_gone(usize::MAX, SMN_TCTL);
        out.cpu_no_power = !self.has_energy || self.ask.is_gone(0, MSR_PWR_UNIT) || self.ask.is_gone(0, MSR_PKG_ENERGY);
    }
}

#[cfg(test)]
mod tests {
    use super::super::bus::fake::Regs;
    use super::super::bus::{Fail, Res};
    use super::*;

    /// The registers PawnIO's AMDFamily17 module (0.2.12) lets a client read: its whole fixed list.
    const PAWNIO_READS: [u32; 35] = [
        0x8b, 0x179, 0x17a, 0x17b, 0xc000_00e7, 0xc000_00e8, 0xc001_0000, 0xc001_0004, 0xc001_0015, 0xc001_0061, 0xc001_0063,
        0xc001_0064, 0xc001_0065, 0xc001_0066, 0xc001_0067, 0xc001_0068, 0xc001_0069, 0xc001_006a, 0xc001_006b, 0xc001_0071,
        0xc001_0292, 0xc001_0293, 0xc001_0296, 0xc001_0299, 0xc001_029a, 0xc001_029b, 0xc001_02b0, 0xc001_02b1, 0xc001_02b2, 0xc001_02b3, 0xc001_02b4,
        0xc001_1020, 0xc001_1021, 0xc001_1022, 0xc001_102b,
    ];

    /// A management network whose lock another tool is holding; counts the asks.
    struct Busy(usize);
    impl Smn for Busy {
        fn smn(&mut self, _: u32) -> Res<u32> {
            self.0 += 1;
            Err(Fail::Busy)
        }
    }

    /// A network on which one address answers this instead; the rest answer from `Regs`.
    struct Hiccup<'a>(&'a mut Regs, u32, Res<u32>);
    impl Smn for Hiccup<'_> {
        fn smn(&mut self, addr: u32) -> Res<u32> {
            if addr == self.1 { self.2 } else { self.0.smn(addr) }
        }
    }

    fn ryzen(family: u32, model: u32, brand: &str) -> Amd {
        Amd::new(&CpuId { family, model, brand: brand.into(), amd_energy: true, ..CpuId::default() }).unwrap()
    }

    fn smn(list: &[(u32, u32)]) -> Regs {
        Regs { smn: list.iter().copied().collect(), ..Regs::default() }
    }

    fn pass(cpu: &mut Amd, msr: &mut impl Msr, smn: &mut impl Smn, elapsed: f64) -> Status {
        let mut out = Status::default();
        cpu.read(msr, smn, elapsed, &mut out);
        out
    }

    /// Tctl's register for a temperature field of 720: 720 / 8 = 90 °C.
    const T90: u32 = 720 << 21;

    #[test]
    fn only_the_three_zen_families_are_known() {
        for family in [0x17, 0x19, 0x1a] {
            assert!(Amd::new(&CpuId { family, ..CpuId::default() }).is_ok());
        }
        // Bulldozer, Hygon's family (which PawnIO's module would take), whatever comes next
        for (family, name) in [(0x15, "15h"), (0x18, "18h"), (0x1b, "1Bh")] {
            let note = Amd::new(&CpuId { family, ..CpuId::default() }).err().unwrap();
            assert_eq!(note, format!("Cinder doesn't know this AMD processor family yet (family {name})."));
        }
    }

    #[test]
    fn tctl_counts_eighths_of_a_degree_and_starts_49_lower_in_the_other_range() {
        // field 720 → 90 °C; 721 → 90.125 °C; the highest, 0x7ff → 255.875 °C
        assert_eq!((tctl(T90), tctl(721 << 21), tctl(0x7ff << 21)), (90.0, 90.125, 255.875));
        // the range bit (19), or both bits at 17:16: 90 - 49 = 41 °C; one of the two alone changes nothing
        assert_eq!((tctl(T90 | 1 << 19), tctl(T90 | 3 << 16), tctl(T90 | 1 << 19 | 3 << 16)), (41.0, 41.0, 41.0));
        // (0x14_ffff: every bit below the temperature but those three)
        assert_eq!((tctl(T90 | 1 << 16), tctl(T90 | 2 << 16), tctl(T90 | 0x14_ffff)), (90.0, 90.0, 90.0));
    }

    #[test]
    fn the_processors_temperature_is_tctl_less_its_models_offset() {
        let read = |family, brand: &str, reg| pass(&mut ryzen(family, 0x08, brand), &mut Regs::default(), &mut smn(&[(SMN_TCTL, reg)]), 0.0).cpu_temp_c;
        // no offset: 90 °C; a 2700X: 90 - 10 = 80; an 1800X: 90 - 20 = 70; a Threadripper 2950X: 90 - 27 = 63
        assert_eq!(read(0x17, "AMD Ryzen 7 2700 Eight-Core Processor", T90), Some(90.0));
        assert_eq!(read(0x17, "AMD Ryzen 7 2700X Eight-Core Processor", T90), Some(80.0));
        assert_eq!(read(0x17, "AMD Ryzen 7 1800X Eight-Core Processor", T90), Some(70.0));
        assert_eq!(read(0x17, "AMD Ryzen Threadripper 2950X 16-Core Processor", T90), Some(63.0));
        // the other three names: a 1600X and a 1700X, 90 - 20 = 70; a Threadripper 1950X, 90 - 27 = 63
        assert_eq!(read(0x17, "AMD Ryzen 5 1600X Six-Core Processor", T90), Some(70.0));
        assert_eq!(read(0x17, "AMD Ryzen 7 1700X Eight-Core Processor", T90), Some(70.0));
        assert_eq!(read(0x17, "AMD Ryzen Threadripper 1950X 16-Core Processor", T90), Some(63.0));
        // with the range bit as well: 90 - 49 - 10 = 31 °C
        assert_eq!(read(0x17, "AMD Ryzen 7 2700X Eight-Core Processor", T90 | 1 << 19), Some(31.0));
        // the kernel's names in full, and only in family 17h: a "PRO 2700X" and a later family get no offset
        assert_eq!(read(0x17, "AMD Ryzen 7 PRO 2700X Eight-Core Processor", T90), Some(90.0));
        assert_eq!(read(0x19, "AMD Ryzen 7 2700X Eight-Core Processor", T90), Some(90.0));
        // below zero shows as 0, as the kernel shows it: field 100 = 12.5 °C in the lower range is -36.5 °C,
        // and 8 °C less a 10 °C offset is -2 °C
        assert_eq!(read(0x19, "AMD Ryzen 5 5600X 6-Core Processor", 100 << 21 | 1 << 19), Some(0.0));
        assert_eq!(read(0x17, "AMD Ryzen 7 2700X Eight-Core Processor", 64 << 21), Some(0.0));
        // except on the embedded part rated for it
        assert_eq!(read(0x17, "AMD EPYC 3255 8-Core Processor", 100 << 21 | 1 << 19), Some(-36.5));
    }

    #[test]
    fn a_read_of_nothing_or_of_all_ones_is_no_reading() {
        // decoded they would be 0 °C, and 255.875 - 49 = 206.875 °C with every die "valid" at 206.875 °C
        for failed in [0, u32::MAX] {
            let all: Vec<(u32, u32)> = AMD_SMN.iter().map(|addr| (*addr, failed)).collect();
            let mut stale = Status { cpu_temp_c: Some(50.0), ccd_temp_c: vec![50.0], cpu_w: Some(40.0), board_chip: "kept".into(), ..Status::default() };
            ryzen(0x19, 0x21, "").read(&mut Regs::default(), &mut smn(&all), 1.0, &mut stale);
            // (no unit register answered here, which is a processor without power: settled. A temperature register that
            // answers nothing or all ones may answer yet: not settled)
            let nothing = Status { cpu_source: "AMD temperature (SMN) and energy registers".into(), board_chip: "kept".into(), cpu_no_power: true, ..Status::default() };
            assert_eq!(stale, nothing, "{failed:#x}");
        }
        // nothing answers at all: no reading either, none of it is asked for twice, and the document says for good
        // that this processor gives no temperature and no power
        let (mut cpu, mut msr, mut net) = (ryzen(0x19, 0x21, ""), Regs::default(), Regs::default());
        for _ in 0..3 {
            let out = pass(&mut cpu, &mut msr, &mut net, 1.0);
            assert_eq!(out, Status { cpu_source: "AMD temperature (SMN) and energy registers".into(), cpu_no_temp: true, cpu_no_power: true, ..Status::default() });
        }
        // the unit register once (no units: the counter isn't asked); Tctl and the 8 dies a 5600X may have once each
        assert_eq!((msr.asked.as_slice(), net.asked.len()), ([(0usize, MSR_PWR_UNIT)].as_slice(), 9));
    }

    #[test]
    fn a_die_reads_from_49_below_and_only_when_marked_valid() {
        // 0xaf0: valid, field 0x2f0 = 752 → 752 / 8 - 49 = 45 °C; field 0 → -49 °C; field 0x7ff → 206.875 °C
        assert_eq!((ccd(0xaf0), ccd(0x800), ccd(0xfff)), (Some(45.0), Some(-49.0), Some(206.875)));
        // the same field without the valid bit, and with every other bit set
        assert_eq!((ccd(0x2f0), ccd(0), ccd(!0x800)), (None, None, None));
    }

    #[test]
    fn a_temperature_of_125_or_more_is_a_read_gone_wrong_and_dropped() {
        let read = |brand: &str, tctl, die| {
            let out = pass(&mut ryzen(0x17, 0x71, brand), &mut Regs::default(), &mut smn(&[(SMN_TCTL, tctl), (0x59954, die)]), 0.0);
            (out.cpu_temp_c, out.ccd_temp_c)
        };
        // Tctl field 999 → 124.875 °C, shown; 1000 → 125 °C, dropped. Die field 1391 (0x56f) → 1391 / 8 - 49 =
        // 124.875 °C, shown; 1392 (0x570) → 125 °C, dropped. Each is judged alone
        assert_eq!(read("", 999 << 21, 0x800 | 0x56f), (Some(124.875), vec![124.875]));
        assert_eq!(read("", 1000 << 21, 0x800 | 0x56f), (None, vec![124.875]));
        assert_eq!(read("", 999 << 21, 0x800 | 0x570), (Some(124.875), vec![]));
        // by what the register says, not what is shown: a Threadripper's 130 °C isn't shown as 103 °C, and its
        // 124.875 °C is shown as 97.875 °C; in the lower range field 1391 is 173.875 - 49 = 124.875 °C
        assert_eq!(read("AMD Ryzen Threadripper 2950X 16-Core Processor", 1040 << 21, 0xaf0), (None, vec![45.0]));
        assert_eq!(read("AMD Ryzen Threadripper 2950X 16-Core Processor", 999 << 21, 0xaf0), (Some(97.875), vec![45.0]));
        assert_eq!(read("", 1391 << 21 | 1 << 19, 0xaf0), (Some(124.875), vec![45.0]));
    }

    #[test]
    fn a_die_whose_read_went_wrong_is_not_written_off() {
        // a 5950X's two dies (45 and 49 °C). On the first pass the second one's read fails (a PCI error), finds the
        // lock busy, answers all ones, or comes back as a die at 150 °C (field (150 + 49) × 8 = 1592 = 0x638)
        for hiccup in [Err(Fail::Other(31)), Err(Fail::Busy), Ok(u32::MAX), Ok(0x800 | 0x638)] {
            let mut net = smn(&[(SMN_TCTL, T90), (0x59954, 0xaf0), (0x59958, 0xb10)]);
            let mut cpu = ryzen(0x19, 0x21, "AMD Ryzen 9 5950X 16-Core Processor");
            let out = pass(&mut cpu, &mut Regs::default(), &mut Hiccup(&mut net, 0x59958, hiccup), 1.0);
            assert_eq!((out.cpu_temp_c, out.ccd_temp_c), (Some(90.0), vec![45.0]), "{hiccup:?}");
            // it is still read on the second pass and on the third
            for _ in 0..2 {
                assert_eq!(pass(&mut cpu, &mut Regs::default(), &mut net, 1.0).ccd_temp_c, [45.0, 49.0], "{hiccup:?}");
            }
        }
        // a Tctl that went wrong settles nothing either: the dies read that pass are all still asked on the next
        let mut net = smn(&[(SMN_TCTL, 1000 << 21), (0x59954, 0xaf0), (0x59958, 0x2f0)]);
        let mut cpu = ryzen(0x19, 0x21, "");
        assert_eq!(pass(&mut cpu, &mut Regs::default(), &mut net, 1.0).ccd_temp_c, [45.0]);
        net.smn.extend([(SMN_TCTL, T90), (0x59958, 0xb10)]);
        assert_eq!(pass(&mut cpu, &mut Regs::default(), &mut net, 1.0).ccd_temp_c, [45.0, 49.0]);
    }

    #[test]
    fn the_dies_that_exist_are_found_once_and_then_only_they_are_asked() {
        // a Ryzen 9 5950X (19h model 21h): dies at 0x59954 and 0x59958 of the eight looked for.
        // 0xaf0 → 45 °C; 0xb10: field 0x310 = 784 → 784 / 8 - 49 = 49 °C; the third answers without its valid bit
        let mut net = smn(&[(SMN_TCTL, T90), (0x59954, 0xaf0), (0x59958, 0xb10), (0x5995c, 0x2f0)]);
        let mut cpu = ryzen(0x19, 0x21, "AMD Ryzen 9 5950X 16-Core Processor");
        for _ in 0..3 {
            let out = pass(&mut cpu, &mut Regs::default(), &mut net, 1.0);
            assert_eq!((out.cpu_temp_c, out.ccd_temp_c), (Some(90.0), vec![45.0, 49.0]));
            assert!(out.core_temp_c.is_empty() && out.core_mv.is_empty() && out.cpu_limit_c.is_none() && out.pl1_w.is_none() && out.cpu_why_can == 0);
        }
        // first pass: Tctl and all eight; after it: Tctl and the two
        let asked: Vec<u32> = net.asked.iter().map(|a| a.1).collect();
        assert_eq!(asked[..9], [SMN_TCTL, 0x59954, 0x59958, 0x5995c, 0x59960, 0x59964, 0x59968, 0x5996c, 0x59970]);
        assert_eq!(asked[9..], [SMN_TCTL, 0x59954, 0x59958, SMN_TCTL, 0x59954, 0x59958]);
        // a die that later stops being valid has no reading, and isn't shown at -49 °C
        net.smn.insert(0x59958, 0x310);
        assert_eq!(pass(&mut cpu, &mut Regs::default(), &mut net, 1.0).ccd_temp_c, [45.0]);
    }

    #[test]
    fn the_dies_are_where_the_kernel_looks_for_each_family_and_model() {
        let at = |family, model| ccd_addrs(family, model).first().map(|first| (*first, ccd_addrs(family, model).len()));
        // Zen and Zen+: four from 0x59954; Zen 2 and Zen 3 desktop: eight
        assert_eq!((at(0x17, 0x01), at(0x17, 0x08), at(0x17, 0x71), at(0x19, 0x21)), (Some((0x59954, 4)), Some((0x59954, 4)), Some((0x59954, 8)), Some((0x59954, 8))));
        // Zen 4 desktop (19h 61h) and Zen 5 desktop (1Ah 44h): eight from 0x59b08; Zen 4 servers: twelve from 0x59b00
        assert_eq!((at(0x19, 0x61), at(0x1a, 0x44), at(0x19, 0x11), at(0x19, 0xa0)), (Some((0x59b08, 8)), Some((0x59b08, 8)), Some((0x59b00, 12)), Some((0x59b00, 12))));
        // Zen 5 servers: sixteen from 0x599f0; the last one is at 0x59a2c
        assert_eq!((at(0x1a, 0x02), ccd_addrs(0x1a, 0x1f).last().copied()), (Some((0x599f0, 16)), Some(0x59a2c)));
        // where the kernel and LibreHardwareMonitor differ, the kernel's: model 44h in family 19h is at 0x59b00,
        // 19h 71h at 0x59b08, and 1Ah 20h-2Fh, 19h 31h, 17h 21h/44h/61h and 1Ah 31h/61h/71h have none
        assert_eq!((at(0x19, 0x44), at(0x19, 0x71), at(0x17, 0xa5)), (Some((0x59b00, 8)), Some((0x59b08, 8)), Some((0x59b00, 8))));
        for (family, model) in [(0x1a, 0x20), (0x1a, 0x2f), (0x19, 0x31), (0x17, 0x21), (0x17, 0x44), (0x17, 0x61), (0x1a, 0x31), (0x1a, 0x61), (0x1a, 0x71), (0x19, 0x20), (0x17, 0x00), (0x1a, 0x50)] {
            assert_eq!(at(family, model), None, "{family:#x} {model:#x}");
        }
        // a model with none has Tctl alone, and only Tctl is asked
        let mut net = smn(&[(SMN_TCTL, T90)]);
        let out = pass(&mut ryzen(0x1a, 0x24, ""), &mut Regs::default(), &mut net, 0.0);
        assert_eq!((out.cpu_temp_c, out.ccd_temp_c.len(), net.asked.as_slice()), (Some(90.0), 0, [(usize::MAX, SMN_TCTL)].as_slice()));
    }

    #[test]
    fn a_busy_network_ends_the_pass_and_settles_nothing() {
        let mut cpu = ryzen(0x19, 0x21, "");
        let mut busy = Busy(0);
        let out = pass(&mut cpu, &mut Regs::default(), &mut busy, 0.0);
        // one ask, then no more this pass; no reading, and the document says the pass missed reads
        assert_eq!((busy.0, out.cpu_temp_c, out.ccd_temp_c.len(), out.cpu_missed, out.cpu_no_temp), (1, None, 0, true, false));
        // the dies weren't written off: the next pass still looks for all eight
        let mut net = smn(&[(SMN_TCTL, T90), (0x59954, 0xaf0)]);
        let out = pass(&mut cpu, &mut Regs::default(), &mut net, 1.0);
        assert_eq!((out.cpu_temp_c, out.ccd_temp_c, net.asked.len(), out.cpu_missed), (Some(90.0), vec![45.0], 9, false));
    }

    #[test]
    fn package_power_uses_the_processors_own_unit_on_processor_0() {
        // unit register 0xa1003: energy exponent 16 → one count is 1 / 65536 J
        let mut msr = Regs::default();
        msr.msr.extend([((0, MSR_PWR_UNIT), 0xa1003), ((0, MSR_PKG_ENERGY), 0xffff_ffff_0000_0000 | 0xffff_0000)]);
        let (mut cpu, mut net) = (ryzen(0x19, 0x21, ""), Regs::default());
        // the first pass has nothing to compare with
        assert_eq!(pass(&mut cpu, &mut msr, &mut net, 0.0).cpu_w, None);
        // across the counter starting over: 0xffff0000 → 42 × 65536 - 0x10000 is 42 × 65536 counts = 42 J in 1 s = 42 W
        msr.msr.insert((0, MSR_PKG_ENERGY), 41 * 65536);
        assert_eq!(pass(&mut cpu, &mut msr, &mut net, 1.0).cpu_w, Some(42.0));
        // 60 s later (the PC slept): none; then 131072 counts = 2 J in 0.5 s = 4 W
        msr.msr.insert((0, MSR_PKG_ENERGY), 100 * 65536);
        assert_eq!(pass(&mut cpu, &mut msr, &mut net, 60.0).cpu_w, None);
        msr.msr.insert((0, MSR_PKG_ENERGY), 102 * 65536);
        assert_eq!(pass(&mut cpu, &mut msr, &mut net, 0.5).cpu_w, Some(4.0));
        // another unit: exponent 14 (0xe at bit 8) → 16384 counts = 1 J in 1 s = 1 W
        let mut msr = Regs::default();
        msr.msr.extend([((0, MSR_PWR_UNIT), 0xe00), ((0, MSR_PKG_ENERGY), 1000)]);
        let mut cpu = ryzen(0x17, 0x71, "");
        pass(&mut cpu, &mut msr, &mut net, 0.0);
        msr.msr.insert((0, MSR_PKG_ENERGY), 1000 + 16384);
        assert_eq!(pass(&mut cpu, &mut msr, &mut net, 1.0).cpu_w, Some(1.0));
        // the unit was read once and nothing but processor 0 was asked
        assert_eq!(msr.asked.iter().filter(|a| a.1 == MSR_PWR_UNIT).count(), 1);
        assert!(msr.asked.iter().all(|a| a.0 == 0));
    }

    #[test]
    fn a_processor_without_energy_counters_is_not_asked_for_them() {
        let mut msr = Regs::default();
        msr.msr.extend([((0, MSR_PWR_UNIT), 0xa1003), ((0, MSR_PKG_ENERGY), 5000)]);
        let mut cpu = Amd::new(&CpuId { family: 0x19, model: 0x21, ..CpuId::default() }).unwrap();
        for _ in 0..2 {
            let out = pass(&mut cpu, &mut msr, &mut smn(&[(SMN_TCTL, T90)]), 1.0);
            // and the document says so of the processor, beside a temperature that is there
            assert_eq!((out.cpu_w, out.cpu_no_power, out.cpu_temp_c, out.cpu_no_temp), (None, true, Some(90.0), false));
        }
        assert!(msr.asked.is_empty());
        // one whose counter reads 0 has none either (a virtual machine): asked once
        msr.msr.insert((0, MSR_PKG_ENERGY), 0);
        let mut cpu = ryzen(0x19, 0x21, "");
        for _ in 0..3 {
            assert_eq!(pass(&mut cpu, &mut msr, &mut Regs::default(), 1.0).cpu_w, None);
        }
        assert_eq!(msr.asked, [(0usize, MSR_PWR_UNIT), (0, MSR_PKG_ENERGY)]);
    }

    #[test]
    fn a_full_pass_asks_only_for_listed_registers_and_pawnio_lets_them_all_be_read() {
        for reg in AMD_MSRS {
            assert!(PAWNIO_READS.contains(&reg), "{reg:#x} isn't on the AMDFamily17 module's read list");
        }
        // every address answers as a valid die, on every row of the table and on models outside it
        let everything: Vec<(u32, u32)> = AMD_SMN.iter().map(|addr| (*addr, 0xaf0 | T90)).collect();
        let (mut msrs, mut addrs) = (Vec::new(), vec![SMN_TCTL]);
        let models = CCDS.iter().flat_map(|row| [(row.0, row.1), (row.0, row.2)]).chain([(0x17, 0x00), (0x19, 0x30), (0x1a, 0x70)]);
        for (family, model) in models {
            let (mut cpu, mut net, mut msr) = (ryzen(family, model, ""), smn(&everything), Regs::default());
            msr.msr.extend([((0, MSR_PWR_UNIT), 0xa1003), ((0, MSR_PKG_ENERGY), 5000)]);
            pass(&mut cpu, &mut msr, &mut net, 0.0);
            pass(&mut cpu, &mut msr, &mut net, 1.0);
            for (_, addr) in &net.asked {
                assert!(AMD_SMN.contains(addr), "family {family:#x} model {model:#x} asked for {addr:#x}");
            }
            for (_, reg) in &msr.asked {
                assert!(AMD_MSRS.contains(reg), "family {family:#x} model {model:#x} asked for {reg:#x}");
            }
            msrs.extend(msr.asked.iter().map(|a| a.1));
            addrs.extend(net.asked.iter().map(|a| a.1));
        }
        // and the lists hold nothing that is never asked
        for (list, asked) in [(AMD_MSRS.as_slice(), &msrs), (AMD_SMN.as_slice(), &addrs)] {
            assert!(list.iter().all(|reg| asked.contains(reg)), "a listed register is never asked");
        }
        let mut sorted = AMD_SMN.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), AMD_SMN.len(), "an address is listed twice");
    }
}
