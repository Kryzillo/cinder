//! Intel Core: temperatures, package power, configured power limits, limit reasons and requested core voltage from
//! the processor's registers.

use super::bus::{Fail, Msr, Res, Smn};
use super::cpuid::CpuId;
use super::status::Status;
use crate::tune;
use std::time::Instant;

/// IA32_THERM_STATUS: one core's temperature, as a distance below TjMax.
const MSR_THERM: u32 = 0x19c;
/// IA32_TEMPERATURE_TARGET: TjMax in bits 23:16.
const MSR_TJMAX: u32 = 0x1a2;
/// The temperature limits a processor can truthfully give, in °C. One outside (0 in a virtual machine, a byte of
/// noise) is no limit, and without a limit there are no temperatures: every one is counted down from it.
// shortcut: the range is wide on purpose (known parts say about 80 to 125) and comes from no reference, narrow it with one
const TJMAX_C: std::ops::RangeInclusive<u64> = 50..=130;
/// The units the limit register and the energy counter count in.
const MSR_RAPL_UNIT: u32 = 0x606;
/// The package's power limits as configured.
const MSR_PKG_LIMIT: u32 = 0x610;
/// The package's energy counter.
const MSR_PKG_ENERGY: u32 = 0x611;

/// Every register this reader may ever ask for, for the support document. All are only read.
pub const INTEL_MSRS: [u32; 8] =
    [tune::MSR_PERF_STATUS as u32, MSR_THERM, MSR_TJMAX, tune::MSR_PKG_THERM as u32, MSR_RAPL_UNIT, MSR_PKG_LIMIT, MSR_PKG_ENERGY, tune::MSR_PERF_LIMIT as u32];

/// Family-6 models whose temperature readout is 7 bits wide (bits 22:16) for the cores and the package, from the
/// Linux kernel's per-model table (intel_tcc.c): bit 23 isn't part of their temperature.
const READOUT_7BIT: [u32; 57] = [
    0x0e, 0x0f, 0x16, 0x17, 0x1d, 0x1e, 0x1f, 0x1a, 0x2e, 0x25, 0x2c, 0x2f, 0x2a, 0x2d, 0x3a, 0x3c, 0x45, 0x46, 0x1c, 0x26, 0x36, 0x27,
    0x3e, 0x3f, 0x4f, 0x56, 0x55,
    0x3d, 0x47, 0x4e, 0x5e, 0x8e, 0x9e, 0xa5, 0xa6, 0x66, 0x6a, 0x6c, 0x7d, 0x7e, 0x9d, 0xa7, 0x8a, 0x37, 0x4d, 0x4a, 0x4c, 0x5a, 0x75, 0x86, 0x96, 0x9c, 0x57, 0x85,
    0x5c, 0x5f, 0x7a,
];
/// Sapphire Rapids and Emerald Rapids: 7 bits for a core, 8 for the package.
const READOUT_7BIT_CORES: [u32; 2] = [0x8f, 0xcf];

/// The readout masks of a family-6 `model`: (core, package). A model in neither list, and so every newer one, has
/// 8 bits, as in the kernel.
fn readout_masks(model: u32) -> (u64, u64) {
    match (READOUT_7BIT.contains(&model), READOUT_7BIT_CORES.contains(&model)) {
        (true, _) => (0x7f, 0x7f),
        (_, true) => (0x7f, 0xff),
        _ => (0xff, 0xff),
    }
}

/// Family-6 Atoms (Silvermont, Airmont) whose unit register counts another way, or on which the kernel and turbostat
/// disagree about it: no power and no power limits there, rather than figures off by orders of magnitude.
const NO_RAPL: [u32; 6] = [0x37, 0x4a, 0x4c, 0x4d, 0x5a, 0x75];

/// °C from a thermal status register: `tjmax` less the readout at bit 16 (`mask` wide). None unless the processor
/// marks the reading valid (bit 31): out of the sensor's range it leaves a number there that isn't a temperature.
/// No other bound, as in the kernel: the register is read in one step and vouches for itself with that bit, so there
/// is no torn read to guard against (AMD's, read through a shared pair of registers, has one).
fn temp(tjmax: u64, reg: u64, mask: u64) -> Option<f32> {
    (reg >> 31 & 1 == 1).then_some(tjmax as f32 - (reg >> 16 & mask) as f32)
}

/// What one count of a field is, from a 4- or 5-bit exponent in the unit register: 1 / 2^n.
fn unit(units: u64, shift: u32, mask: u64) -> f64 {
    0.5f64.powi((units >> shift & mask) as i32)
}

/// The package limit register decoded with the unit register: PL1 and PL2 in W, PL1's time window in seconds, and
/// whether the firmware locked the register. A limit field of 0 is no limit, not 0 W, and has no window.
fn limits(units: u64, reg: u64) -> (Option<f32>, Option<f32>, Option<f32>, bool) {
    let watt = unit(units, 0, 0xf);
    let pl = |field: u64| (field > 0).then_some((field as f64 * watt) as f32);
    let pl1 = pl(reg & 0x7fff);
    // the window is 2^Y × (1 + F/4) time units: Y in bits 21:17, F in bits 23:22
    let window = (1u64 << (reg >> 17 & 0x1f)) as f64 * (1.0 + (reg >> 22 & 3) as f64 / 4.0) * unit(units, 16, 0xf);
    (pl1, pl(reg >> 32 & 0x7fff), pl1.map(|_| window as f32), reg >> 63 == 1)
}

/// Asks for registers on a reader's behalf and keeps the design's rule against pointless register access: one that
/// isn't there, or that the driver refuses, is asked for once and never again.
#[derive(Default)]
pub(super) struct Asker {
    /// Registers that aren't there, by logical processor (`usize::MAX`: refused by the driver, so on every one).
    gone: Vec<(usize, u32)>,
    /// The bus was busy earlier in this pass (a lock shared with other tools timed out): nothing more is asked
    /// until the next.
    busy: bool,
    /// A read this pass failed in a way that says nothing about the hardware: the bus was busy, or an error that may
    /// not come again.
    missed: bool,
}

impl Asker {
    /// Call at the start of every pass.
    pub(super) fn new_pass(&mut self) {
        (self.busy, self.missed) = (false, false);
    }

    /// The pass didn't read everything it asked for, so what it left empty says nothing about the hardware.
    pub(super) fn missed(&self) -> bool {
        self.missed
    }

    pub(super) fn never_again(&mut self, cpu: usize, reg: u32) {
        self.gone.push((cpu, reg));
    }

    /// Whether `reg` was written off for `cpu`: it isn't there, or the driver refuses it. Settled, unlike a read
    /// that missed.
    pub(super) fn is_gone(&self, cpu: usize, reg: u32) -> bool {
        self.gone.contains(&(cpu, reg)) || self.gone.contains(&(usize::MAX, reg))
    }

    fn ask<T>(&mut self, cpu: usize, reg: u32, read: impl FnOnce() -> Res<T>) -> Option<T> {
        if self.busy || self.is_gone(cpu, reg) {
            return None;
        }
        match read() {
            Ok(v) => return Some(v),
            Err(Fail::Absent) => self.never_again(cpu, reg),
            Err(Fail::Denied) => self.never_again(usize::MAX, reg),
            Err(Fail::Busy) => (self.busy, self.missed) = (true, true),
            Err(Fail::Other(_)) => self.missed = true,
        }
        None
    }

    /// Register `reg` of logical processor `cpu`; None for any failure, which is never a zero.
    pub(super) fn msr(&mut self, bus: &mut impl Msr, cpu: usize, reg: u32) -> Option<u64> {
        self.ask(cpu, reg, || bus.msr(cpu, reg))
    }

    pub(super) fn smn(&mut self, bus: &mut impl Smn, addr: u32) -> Option<u32> {
        self.ask(usize::MAX, addr, || bus.smn(addr))
    }
}

/// A 32-bit energy counter turned into average power.
#[derive(Default)]
pub(super) struct Energy {
    last: Option<u32>,
    /// Seconds since `last` was read: a pass whose read failed adds to the next one's stretch.
    since: f64,
    /// When this pass began, where the caller's `elapsed` is counted from (the service sets it; None: at the read).
    pub(super) began: Option<Instant>,
    /// How long after its pass began the last pass's read of the counter ended.
    lag: f64,
}

/// A counter read that took longer than this (seconds) can't be placed in time: no figure is worked out from it.
const SLOW_READ: f64 = 0.02;

impl Energy {
    /// A counter that reads 0 and has never read anything else doesn't count: the processor has no such counter
    /// (the kernel's test). The caller stops asking for it.
    pub(super) fn absent(&self, counter: Option<u32>) -> bool {
        counter == Some(0) && self.last.is_none()
    }

    /// `watts` for a counter whose read was begun at `asked` and has just ended; `elapsed`: seconds between this
    /// pass's start and the last one's.
    pub(super) fn timed(&mut self, counter: Option<u32>, joules: f64, elapsed: f64, asked: Instant) -> Option<f32> {
        let done = Instant::now();
        let lag = done.duration_since(self.began.take().unwrap_or(asked)).as_secs_f64();
        self.placed(counter, joules, elapsed, lag, done.duration_since(asked).as_secs_f64())
    }

    /// The counter is read some way into a pass, and how far varies: each read before it waits for its own core, which
    /// takes seconds when other programs keep the service off the processor. So the stretch is counted between the two
    /// reads of the counter (`lag`: how far into its pass this one ended), not between the passes' starts: seen on a
    /// laptop under full load, 10 s of energy over 1 s read as 819 W. A read that itself took long (`took`) is left out.
    fn placed(&mut self, counter: Option<u32>, joules: f64, elapsed: f64, lag: f64, took: f64) -> Option<f32> {
        let span = elapsed + lag - std::mem::replace(&mut self.lag, lag);
        self.watts(counter.filter(|_| took <= SLOW_READ), joules, span)
    }

    /// W since the counter was last read, from its value now (None: no reading this pass), what one count is in
    /// joules and the seconds since the last pass. None for the first reading, and for a stretch under 0.2 s (too
    /// few counts to average) or over 5 s (the PC slept: what it used asleep isn't what it draws now).
    pub(super) fn watts(&mut self, counter: Option<u32>, joules: f64, elapsed: f64) -> Option<f32> {
        self.since += elapsed;
        let now = counter.filter(|c| *c != 0)?;
        let secs = std::mem::take(&mut self.since);
        let last = self.last.replace(now)?;
        // the counter starts over at 2^32, which the wrapping difference takes in its stride
        let w = now.wrapping_sub(last) as f64 * joules / secs;
        // a counter that was reset reads as an absurd wrap: no desktop CPU draws 1 kW (the Linux helper's line too).
        // Tenths of a watt, as the helper publishes: the energy counter is a known side channel when read finely
        ((0.2..=5.0).contains(&secs) && w < 1000.0).then(|| (w * 10.0).round() as f32 / 10.0)
    }
}

/// What is known about this Intel processor and what the last pass read (the energy counter's last value).
pub struct Intel {
    model: u32,
    /// CPUID says each core has a temperature sensor.
    core_sensors: bool,
    /// Which of the limit-reason and voltage registers this model has (`tune.rs`, shared with the Linux helper).
    plan: tune::MsrPlan,
    ask: Asker,
    /// TjMax in °C, once it has been read; 0 when the processor doesn't say.
    tjmax: Option<u64>,
    /// The unit register, once it has been read.
    units: Option<u64>,
    pub(super) energy: Energy,
}

impl Intel {
    /// `Err` for a processor these readers don't know (a family or model whose registers differ), with the sentence
    /// for `Status::cpu_note`.
    pub fn new(id: &CpuId) -> Result<Intel, String> {
        // families 18 and 19 (Nova Lake, Diamond Rapids) reuse family 6's model numbers for other processors
        if id.family != 6 {
            return Err(format!("Cinder doesn't know this Intel processor family yet (family {}).", id.family));
        }
        Ok(Intel {
            model: id.model,
            core_sensors: id.thermal & 1 == 1,
            plan: tune::msr_plan_for(Some(id.model as i64), id.thermal >> 6 & 1 == 1),
            ask: Asker::default(),
            tjmax: None,
            units: None,
            energy: Energy::default(),
        })
    }

    /// One pass. `cores`: each physical core's logical processors, in the system's order; `elapsed`: seconds since
    /// the last pass (0 on the first). Fills the processor fields of `out` and leaves the rest alone.
    pub fn read(&mut self, bus: &mut impl Msr, cores: &[Vec<usize>], elapsed: f64, out: &mut Status) {
        self.ask.new_pass();
        out.cpu_source = "Intel thermal and energy registers".into();
        // tune.rs draws the same line: a processor number no PC has can't size the per-processor lists
        let cores: Vec<&Vec<usize>> = cores.iter().filter(|c| !c.is_empty() && c.iter().all(|i| *i < 4096)).collect();
        // a core's registers are read once, on its first logical processor, and the reading given to all of them
        let firsts: Vec<usize> = cores.iter().map(|c| c[0]).collect();
        let processors = cores.iter().flat_map(|c| c.iter()).max().map_or(0, |m| m + 1);
        // shortcut: the package's registers are asked on the first core only (as tune.rs does), so a second socket's
        // temperature, power and limits are missed; read one core per package for multi-socket boards
        let first = firsts.first().copied().unwrap_or(0);

        // shortcut: one TjMax for the whole package, read on the first core; read it per core if a processor with
        // two kinds of core ever gives them different ones
        if self.tjmax.is_none() {
            self.tjmax = self.ask.msr(bus, first, MSR_TJMAX).map(|v| v >> 16 & 0xff);
        }
        // without it there are no temperatures at all: one worked out from an assumed TjMax would be an invented reading
        let tjmax = self.tjmax.filter(|t| TJMAX_C.contains(t));
        // TjMax is there and didn't answer yet (nothing else was asked so far this pass): the cores' sensors have no
        // reading, which is a list of Nones. An empty list says the processor has none
        let tjmax_late = self.tjmax.is_none() && self.ask.missed();
        out.cpu_limit_c = tjmax.map(|t| t as f32);
        let (core_mask, pkg_mask) = readout_masks(self.model);
        // read whether or not there is a TjMax: its status bits are limit reasons too
        let pkg_therm = if self.plan.pkg_therm { self.ask.msr(bus, first, tune::MSR_PKG_THERM as u32) } else { None };
        out.cpu_temp_c = tjmax.zip(pkg_therm).and_then(|(t, reg)| temp(t, reg, pkg_mask));
        out.core_temp_c.clear();
        if self.core_sensors && (tjmax.is_some() || tjmax_late) {
            out.core_temp_c.resize(processors, None);
        }
        if let Some(t) = tjmax.filter(|_| self.core_sensors) {
            for core in &cores {
                let c = self.ask.msr(bus, core[0], MSR_THERM).and_then(|reg| temp(t, reg, core_mask));
                core.iter().for_each(|i| out.core_temp_c[*i] = c);
            }
        }

        // power and its limits; the units come from the processor, never from a table
        if self.units.is_none() && !NO_RAPL.contains(&self.model) {
            self.units = self.ask.msr(bus, first, MSR_RAPL_UNIT);
        }
        let asked = Instant::now();
        let counter = self.units.and_then(|_| self.ask.msr(bus, first, MSR_PKG_ENERGY)).map(|v| v as u32);
        if self.energy.absent(counter) {
            self.ask.never_again(first, MSR_PKG_ENERGY);
        }
        out.cpu_w = self.energy.timed(counter, self.units.map_or(0.0, |u| unit(u, 8, 0x1f)), elapsed, asked);
        let limit_reg = self.units.and_then(|_| self.ask.msr(bus, first, MSR_PKG_LIMIT));
        let limit = self.units.zip(limit_reg).map(|(u, reg)| limits(u, reg));
        (out.pl1_w, out.pl2_w, out.pl_tau_s) = limit.map_or((None, None, None), |l| (l.0, l.1, l.2));
        out.pl_locked = limit.map(|l| l.3);
        // bits 15 and 47 switch PL1 and PL2 on: a limit that is configured and switched off doesn't apply
        (out.pl1_on, out.pl2_on) = (limit_reg.map(|reg| reg >> 15 & 1 == 1), limit_reg.map(|reg| reg >> 47 & 1 == 1));

        // what holds the processor back and the voltage each core requests: the Linux helper's decoding
        let ask = &mut self.ask;
        let regs = tune::read_regs_with(self.plan, &firsts, |cpu, reg| if reg == tune::MSR_PKG_THERM { pkg_therm } else { ask.msr(bus, cpu, reg as u32) });
        (out.cpu_why_can, out.cpu_why) = (regs.why_can, regs.why);
        out.core_mv.clear();
        // tune.rs empties a list in which no core answered: right for a processor with no voltage to report, but on a
        // pass that missed reads it only means they didn't answer, which the document writes as 0
        if !regs.core_mv.is_empty() || (self.plan.voltage && self.ask.missed()) {
            out.core_mv.resize(processors, 0);
            for core in &cores {
                let mv = regs.core_mv.get(core[0]).copied().unwrap_or(0);
                core.iter().for_each(|i| out.core_mv[*i] = mv);
            }
        }
        // the lists above say for themselves that a read didn't answer (None, 0); `cpu_why_can` and the power limits
        // can't, so the document says it of the pass: their being empty then doesn't mean this processor has none
        out.cpu_missed = self.ask.missed();
        // and what is settled is said as that: no TjMax (or no sensor to take from it) is no temperature, and no
        // units or no counter is no power, on this pass and every later one (a virtual machine has neither)
        let no_sensor = !self.core_sensors && (!self.plan.pkg_therm || self.ask.is_gone(first, tune::MSR_PKG_THERM as u32));
        out.cpu_no_temp = self.tjmax.is_some_and(|t| !TJMAX_C.contains(&t)) || self.ask.is_gone(first, MSR_TJMAX) || no_sensor;
        out.cpu_no_power = NO_RAPL.contains(&self.model) || self.ask.is_gone(first, MSR_RAPL_UNIT) || self.ask.is_gone(first, MSR_PKG_ENERGY);
    }
}

#[cfg(test)]
mod tests {
    use super::super::bus::fake::Regs;
    use super::*;
    use crate::tune::{WHY_CURRENT, WHY_POWER, WHY_THERMAL};

    /// The registers PawnIO's IntelMSR module (0.2.12) lets a client read: its whole list.
        const PAWNIO_READS: [u32; 37] = [
        0x2a, 0x8b, 0xce, 0xe7, 0xe8, 0x150, 0x198, 0x19c, 0x1a2, 0x1a4, 0x1ad, 0x1b1, 0x601, 0x606, 0x607, 0x608, 0x610, 0x611, 0x613, 0x614,
        0x618, 0x619, 0x61b, 0x61c, 0x620, 0x621, 0x638, 0x639, 0x63a, 0x63b, 0x640, 0x641, 0x642, 0x64d, 0x64f, 0x650, 0x6b1,
    ];

    /// A bus that fails every read the same way and counts them.
    struct Failing(Fail, usize);
    impl Msr for Failing {
        fn msr(&mut self, _: usize, _: u32) -> Res<u64> {
            self.1 += 1;
            Err(self.0)
        }
    }

    /// A bus on which one logical processor's register finds the bus busy or fails; the rest answer from `Regs`.
    struct FailAt<'a>(&'a mut Regs, (usize, u32), Fail);
    impl Msr for FailAt<'_> {
        fn msr(&mut self, cpu: usize, reg: u32) -> Res<u64> {
            if (cpu, reg) == self.1 { Err(self.2) } else { self.0.msr(cpu, reg) }
        }
    }

    /// A Core with both kinds of sensor (CPUID leaf 6 EAX bits 0 and 6).
    fn core(model: u32) -> Intel {
        Intel::new(&CpuId { family: 6, model, thermal: 0x41, ..CpuId::default() }).unwrap()
    }

    /// Registers that answer the same on every logical processor.
    fn regs(list: &[(u32, u64)]) -> Regs {
        Regs { msr: list.iter().map(|(reg, v)| ((usize::MAX, *reg), *v)).collect(), ..Regs::default() }
    }

    const VALID: u64 = 1 << 31;
    /// TjMax 100 °C: 0x64 in bits 23:16.
    const TJ100: (u32, u64) = (MSR_TJMAX, 100 << 16);
    /// The usual desktop units: power 1/2^3 W, energy 1/2^14 J, time 1/2^10 s.
    const UNITS: (u32, u64) = (MSR_RAPL_UNIT, 0xa0e03);

    fn pass(cpu: &mut Intel, bus: &mut impl Msr, cores: &[Vec<usize>], elapsed: f64) -> Status {
        let mut out = Status::default();
        cpu.read(bus, cores, elapsed, &mut out);
        out
    }

    #[test]
    fn only_family_6_is_known() {
        assert!(Intel::new(&CpuId { family: 6, model: 0x97, ..CpuId::default() }).is_ok());
        // Nova Lake is family 18 model 1: not Core 2's neighbour family 6 model 1
        for family in [18, 19, 15, 5] {
            let note = Intel::new(&CpuId { family, model: 1, ..CpuId::default() }).err().unwrap();
            assert_eq!(note, format!("Cinder doesn't know this Intel processor family yet (family {family})."));
        }
    }

    #[test]
    fn the_readout_is_7_bits_wide_on_the_models_the_kernel_lists_and_8_elsewhere() {
        // the kernel's table has 67 rows: 57 with 7 bits for both, 2 with 7 for cores only, 8 with 8 bits
        let mut all: Vec<u32> = READOUT_7BIT.iter().chain(&READOUT_7BIT_CORES).copied().collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 59, "a model is listed twice");
        for eight in [0x8c, 0x8d, 0x97, 0x9a, 0xb7, 0xba, 0xbf, 0xbe] {
            assert_eq!(readout_masks(eight), (0xff, 0xff), "{eight:#x}");
        }
        // the 57, written out a second time from the kernel's table in its own order (rows 1-38, 43, 49-64, 66, 67),
        // and every family-6 model number checked against them; Sapphire and Emerald Rapids: 7 and 8
        let seven = [
            0x0e, 0x0f, 0x16, 0x17, 0x1d, 0x1e, 0x1f, 0x1a, 0x2e, 0x25, 0x2c, 0x2f, 0x2a, 0x2d, 0x3a, 0x3e, 0x3c, 0x3f, 0x45, 0x46,
            0x3d, 0x47, 0x4f, 0x56, 0x4e, 0x5e, 0x55, 0x8e, 0x9e, 0xa5, 0xa6, 0x66, 0x6a, 0x6c, 0x7d, 0x7e, 0x9d, 0xa7,
            0x8a,
            0x1c, 0x26, 0x36, 0x27, 0x37, 0x4d, 0x4a, 0x4c, 0x5a, 0x75, 0x5c, 0x5f, 0x7a, 0x86, 0x96, 0x9c,
            0x57, 0x85,
        ];
        assert_eq!(seven.len(), 57);
        for model in 0..=0xffu32 {
            let want = if seven.contains(&model) { (0x7f, 0x7f) } else if model == 0x8f || model == 0xcf { (0x7f, 0xff) } else { (0xff, 0xff) };
            assert_eq!(readout_masks(model), want, "{model:#x}");
        }
        // not in the table (Meteor Lake, Arrow Lake, Lunar Lake, something newer): the kernel's default, 8 bits
        for unlisted in [0xac, 0xc6, 0xbd, 0xff] {
            assert_eq!(readout_masks(unlisted), (0xff, 0xff), "{unlisted:#x}");
        }
    }

    #[test]
    fn a_temperature_is_tjmax_less_the_readout_under_the_models_mask() {
        // readout 40 (0x28): 100 - 40 = 60 °C under either mask
        assert_eq!((temp(100, VALID | 0x28 << 16, 0x7f), temp(100, VALID | 0x28 << 16, 0xff)), (Some(60.0), Some(60.0)));
        // readout bits 23:16 = 0x85: 8 bits wide it is 133, 100 - 133 = -33 °C; 7 bits wide it is 5, 100 - 5 = 95 °C
        assert_eq!((temp(100, VALID | 0x85 << 16, 0xff), temp(100, VALID | 0x85 << 16, 0x7f)), (Some(-33.0), Some(95.0)));
        // the bits around the readout (the status bits below, the resolution above) aren't part of it: 105 - 127 = -22
        assert_eq!(temp(105, VALID | 0x7800_0000 | 0x7f << 16 | 0xffff, 0x7f), Some(-22.0));
        // not marked valid: no reading, whatever the readout says
        assert_eq!((temp(100, 0x28 << 16, 0xff), temp(100, 0, 0xff), temp(100, !VALID, 0xff)), (None, None, None));
    }

    #[test]
    fn package_and_core_temperatures_come_from_their_registers_once_per_core() {
        // Alder Lake (8 bits). Package readout 0x23 = 35: 100 - 35 = 65 °C. Cores: 30 → 70, 0x85 = 133 → -33,
        // not valid → none, and the last core doesn't answer
        let mut bus = regs(&[TJ100, (tune::MSR_PKG_THERM as u32, VALID | 0x23 << 16)]);
        bus.msr.extend([((0, MSR_THERM), VALID | 30 << 16), ((2, MSR_THERM), VALID | 0x85 << 16), ((4, MSR_THERM), 30 << 16)]);
        let cores = [vec![0, 1], vec![2, 3], vec![4], vec![5]];
        let out = pass(&mut core(0x97), &mut bus, &cores, 0.0);
        assert_eq!((out.cpu_temp_c, out.cpu_limit_c), (Some(65.0), Some(100.0)));
        assert_eq!(out.core_temp_c, [Some(70.0), Some(70.0), Some(-33.0), Some(-33.0), None, None]);
        assert_eq!(out.cpu_source, "Intel thermal and energy registers");
        // each core was asked on its first logical processor only
        let asked: Vec<usize> = bus.asked.iter().filter(|a| a.1 == MSR_THERM).map(|a| a.0).collect();
        assert_eq!(asked, [0, 2, 4, 5]);

        // Kaby Lake (7 bits) reads the same 0x85 as 5: 100 - 5 = 95 °C; Sapphire Rapids 7 bits per core, 8 for the package
        let mut bus = regs(&[TJ100, (tune::MSR_PKG_THERM as u32, VALID | 0x85 << 16), (MSR_THERM, VALID | 0x85 << 16)]);
        let out = pass(&mut core(0x9e), &mut bus, &[vec![0]], 0.0);
        assert_eq!((out.cpu_temp_c, out.core_temp_c), (Some(95.0), vec![Some(95.0)]));
        let out = pass(&mut core(0x8f), &mut bus, &[vec![0]], 0.0);
        assert_eq!((out.cpu_temp_c, out.core_temp_c), (Some(-33.0), vec![Some(95.0)]));
    }

    #[test]
    fn only_the_sensors_cpuid_reports_are_asked() {
        let all = [TJ100, (tune::MSR_PKG_THERM as u32, VALID | 30 << 16), (MSR_THERM, VALID | 30 << 16)];
        // no package sensor (bit 6 clear): the cores still read; no core sensors (bit 0 clear): the package still does
        for (thermal, package, cores, never) in [(0x01, None, vec![Some(70.0)], tune::MSR_PKG_THERM as u32), (0x40, Some(70.0), vec![], MSR_THERM)] {
            let mut bus = regs(&all);
            let mut cpu = Intel::new(&CpuId { family: 6, model: 0x97, thermal, ..CpuId::default() }).unwrap();
            let out = pass(&mut cpu, &mut bus, &[vec![0]], 0.0);
            assert_eq!((out.cpu_temp_c, out.core_temp_c), (package, cores), "{thermal:#x}");
            assert!(bus.asked.iter().all(|a| a.1 != never), "{thermal:#x}");
        }
    }

    #[test]
    fn without_a_tjmax_there_are_no_temperatures_and_no_limit() {
        let therm = [(tune::MSR_PKG_THERM as u32, VALID | 30 << 16 | 1 << 10), (MSR_THERM, VALID | 30 << 16)];
        // the register isn't there, or is there with the field empty, or with a limit no processor has (20 and 200 °C)
        for tjmax in [None, Some((MSR_TJMAX, 0xff00_ffff)), Some((MSR_TJMAX, 20 << 16)), Some((MSR_TJMAX, 200 << 16))] {
            let mut bus = regs(&therm);
            bus.msr.extend(tjmax.map(|(reg, v)| ((usize::MAX, reg), v)));
            let mut cpu = core(0x97);
            for _ in 0..2 {
                let out = pass(&mut cpu, &mut bus, &[vec![0], vec![1]], 1.0);
                assert_eq!((out.cpu_temp_c, out.cpu_limit_c, out.core_temp_c.len()), (None, None, 0), "{tjmax:?}");
                // which the document says is how this processor is, not how this pass went
                assert!(out.cpu_no_temp && !out.cpu_missed, "{tjmax:?}");
                // the package register's status bits are still read: held back by a power limit
                assert_eq!(out.cpu_why, WHY_POWER);
            }
            // TjMax was asked for once, and the cores, whose readings would mean nothing, never
            assert_eq!(bus.asked.iter().filter(|a| a.1 == MSR_TJMAX).count(), 1, "{tjmax:?}");
            assert!(bus.asked.iter().all(|a| a.1 != MSR_THERM));
        }
    }

    #[test]
    fn the_unit_register_gives_the_units() {
        // 0xa0e03: power 3 → 1/8 W, energy 14 → 1/16384 J, time 10 → 1/1024 s
        assert_eq!((unit(0xa0e03, 0, 0xf), unit(0xa0e03, 8, 0x1f), unit(0xa0e03, 16, 0xf)), (0.125, 1.0 / 16384.0, 1.0 / 1024.0));
        // all exponents 0: one whole unit each; the widest energy exponent, 31
        assert_eq!((unit(0, 0, 0xf), unit(0, 16, 0xf), unit(0x1f00, 8, 0x1f)), (1.0, 1.0, 1.0 / 2147483648.0));
    }

    #[test]
    fn power_is_the_counters_wrapping_difference_over_the_time_between_two_passes() {
        let j = 1.0 / 16384.0;
        let mut e = Energy::default();
        // the first reading has nothing to compare with
        assert_eq!(e.watts(Some(1_000_000), j, 0.0), None);
        // 65 × 16384 counts later = 65 J in 1 s = 65 W; then 10 J in half a second = 20 W
        assert_eq!(e.watts(Some(1_000_000 + 65 * 16384), j, 1.0), Some(65.0));
        assert_eq!(e.watts(Some(1_000_000 + 75 * 16384), j, 0.5), Some(20.0));
        // across the counter starting over: 0xfffff000 → 0x3000 is 0x4000 counts = 1 J in 1 s = 1 W
        let mut e = Energy { last: Some(0xffff_f000), ..Energy::default() };
        assert_eq!(e.watts(Some(0x3000), j, 1.0), Some(1.0));
        // a 60 s gap (the PC slept) gives no power, and the pass after it is right again: 2 J in 1 s
        assert_eq!(e.watts(Some(0x3000 + 500 * 16384), j, 60.0), None);
        assert_eq!(e.watts(Some(0x3000 + 502 * 16384), j, 1.0), Some(2.0));
        // too short a stretch to average
        assert_eq!(e.watts(Some(0x3000 + 503 * 16384), j, 0.1), None);
        // a pass whose read failed adds its time to the next: 30 J over 1 + 1 s = 15 W, not 30 W
        assert_eq!(e.watts(None, j, 1.0), None);
        assert_eq!(e.watts(Some(0x3000 + 533 * 16384), j, 1.0), Some(15.0));
        // rounded to a tenth: 1000 counts = 0.061 J in 1 s = 0.1 W
        assert_eq!(e.watts(Some(0x3000 + 533 * 16384 + 1000), j, 1.0), Some(0.1));
        // a counter that went backwards (reset) reads as an absurd wrap: 262143 J in 1 s is no reading
        assert_eq!(e.watts(Some(0x3000 + 533 * 16384 + 1000 - 16384), j, 1.0), None);
    }

    #[test]
    fn power_is_counted_between_the_counters_two_reads_however_late_in_its_pass_each_came() {
        let (mut e, j) = (Energy::default(), 1.0 / 16384.0);
        assert_eq!(e.placed(Some(1_000_000), j, 0.0, 0.0, 0.0005), None);
        // the service was kept off the processor: this pass began 1 s after the last and its read ended 9.5 s in.
        // 78 W for those 10.5 s is too long a stretch to average (the PC may have slept), and never 819 W
        let after = 1_000_000 + 78 * 105 * 16384 / 10;
        assert_eq!(e.placed(Some(after), j, 1.0, 9.5, 0.0005), None);
        // 3.5 s late: 240 J in the 4 s between the reads; then on time: 30 J in the half second that was left
        assert_eq!(e.placed(Some(after + 240 * 16384), j, 10.0, 3.5, 0.0005), Some(60.0));
        assert_eq!(e.placed(Some(after + 270 * 16384), j, 4.0, 0.0, 0.0005), Some(60.0));
        // a read that took a quarter of a second itself gives nothing, and the next one averages over both passes
        assert_eq!(e.placed(Some(after + 345 * 16384), j, 1.0, 0.25, 0.25), None);
        assert_eq!(e.placed(Some(after + 390 * 16384), j, 1.0, 0.0, 0.0005), Some(60.0));
    }

    #[test]
    fn power_is_averaged_over_a_fifth_of_a_second_to_five_seconds_and_no_other_stretch() {
        let j = 1.0 / 16384.0;
        let mut e = Energy { last: Some(16384), ..Energy::default() };
        // at the edges: 1 J in 0.2 s = 5 W and 10 J in 5 s = 2 W are readings
        assert_eq!(e.watts(Some(2 * 16384), j, 0.2), Some(5.0));
        assert_eq!(e.watts(Some(12 * 16384), j, 5.0), Some(2.0));
        // just past them: 1 J in 0.19 s and 10 J in 5.01 s aren't
        assert_eq!(e.watts(Some(13 * 16384), j, 0.19), None);
        assert_eq!(e.watts(Some(23 * 16384), j, 5.01), None);
    }

    #[test]
    fn package_power_takes_two_passes_and_never_spans_a_sleep() {
        let mut bus = regs(&[UNITS, (MSR_PKG_ENERGY, 0xffff_ffff_0000_0000 | 5_000_000)]);
        let mut cpu = core(0x97);
        let cores = [vec![0]];
        assert_eq!(pass(&mut cpu, &mut bus, &cores, 0.0).cpu_w, None);
        // 45.5 × 16384 = 745472 counts in 1 s = 45.5 W; the register's upper half isn't the counter
        bus.msr.insert((usize::MAX, MSR_PKG_ENERGY), 5_745_472);
        assert_eq!(pass(&mut cpu, &mut bus, &cores, 1.0).cpu_w, Some(45.5));
        bus.msr.insert((usize::MAX, MSR_PKG_ENERGY), 9_000_000);
        assert_eq!(pass(&mut cpu, &mut bus, &cores, 60.0).cpu_w, None);
        // 2 × 16384 counts in 1 s = 2 W
        bus.msr.insert((usize::MAX, MSR_PKG_ENERGY), 9_032_768);
        assert_eq!(pass(&mut cpu, &mut bus, &cores, 1.0).cpu_w, Some(2.0));
        // the units were read once
        assert_eq!(bus.asked.iter().filter(|a| a.1 == MSR_RAPL_UNIT).count(), 1);
    }

    #[test]
    fn a_counter_that_reads_zero_is_no_counter_and_is_not_asked_again() {
        let mut bus = regs(&[UNITS, (MSR_PKG_ENERGY, 0)]);
        let mut cpu = core(0x97);
        for _ in 0..3 {
            let out = pass(&mut cpu, &mut bus, &[vec![0]], 1.0);
            assert_eq!((out.cpu_w, out.cpu_no_power), (None, true));
        }
        assert_eq!(bus.asked.iter().filter(|a| a.1 == MSR_PKG_ENERGY).count(), 1);
    }

    #[test]
    fn only_a_processor_that_is_settled_to_give_none_is_said_to_have_no_temperature_or_power() {
        let all = [TJ100, UNITS, (MSR_PKG_ENERGY, 5_000_000), (tune::MSR_PKG_THERM as u32, VALID | 30 << 16), (MSR_THERM, VALID | 30 << 16)];
        let said = |out: &Status| (out.cpu_no_temp, out.cpu_no_power);
        // everything answers: neither, also on the first pass, which has no power yet
        let (mut cpu, mut bus) = (core(0x97), regs(&all));
        let first = pass(&mut cpu, &mut bus, &[vec![0]], 0.0);
        assert_eq!((first.cpu_w, said(&first)), (None, (false, false)));
        assert_eq!(said(&pass(&mut cpu, &mut bus, &[vec![0]], 1.0)), (false, false));
        // a pass that found the bus busy, or failed some other way, settles nothing
        for fail in [Fail::Busy, Fail::Other(31)] {
            let out = pass(&mut core(0x97), &mut Failing(fail, 0), &[vec![0]], 1.0);
            assert_eq!((said(&out), out.cpu_missed), ((false, false), true), "{fail:?}");
        }
        // no unit register (so no counter is asked): no power, with the temperatures there; an Atom whose units
        // aren't trusted: the same without asking
        let (mut cpu, mut bus) = (core(0x97), regs(&[TJ100, all[3], all[4]]));
        let out = pass(&mut cpu, &mut bus, &[vec![0]], 0.0);
        assert_eq!((out.cpu_temp_c, said(&out)), (Some(70.0), (false, true)));
        assert_eq!(said(&pass(&mut core(0x37), &mut regs(&all), &[vec![0]], 0.0)), (false, true));
        // no TjMax: no temperature, with the power there
        let (mut cpu, mut bus) = (core(0x97), regs(&all[1..]));
        pass(&mut cpu, &mut bus, &[vec![0]], 0.0);
        bus.msr.insert((usize::MAX, MSR_PKG_ENERGY), 5_000_000 + 16384);
        let out = pass(&mut cpu, &mut bus, &[vec![0]], 1.0);
        assert_eq!((out.cpu_w, said(&out)), (Some(1.0), (true, false)));
        // a TjMax and no sensor to take from it (CPUID reports neither kind): no temperature
        let mut cpu = Intel::new(&CpuId { family: 6, model: 0x97, thermal: 0, ..CpuId::default() }).unwrap();
        assert_eq!(said(&pass(&mut cpu, &mut regs(&all), &[vec![0]], 0.0)), (true, false));
    }

    #[test]
    fn the_atoms_with_other_units_get_no_power_and_no_limits() {
        for model in NO_RAPL {
            let mut bus = regs(&[UNITS, (MSR_PKG_ENERGY, 5_000_000), (MSR_PKG_LIMIT, 0x3e8)]);
            let mut cpu = core(model);
            pass(&mut cpu, &mut bus, &[vec![0]], 0.0);
            bus.msr.insert((usize::MAX, MSR_PKG_ENERGY), 6_000_000);
            let out = pass(&mut cpu, &mut bus, &[vec![0]], 1.0);
            assert_eq!((out.cpu_w, out.pl1_w, out.pl_locked), (None, None, None), "{model:#x}");
            assert!(bus.asked.iter().all(|a| ![MSR_RAPL_UNIT, MSR_PKG_ENERGY, MSR_PKG_LIMIT].contains(&a.1)), "{model:#x}");
        }
    }

    #[test]
    fn the_limit_register_decodes_to_pl1_pl2_the_window_and_the_lock() {
        // units 0xa0e03: 1/8 W and 1/1024 s.
        // PL1 field 1000 → 125 W, on (bit 15), clamped (bit 16); window field Y = 14, F = 3 (0x6e at bit 17):
        // 2^14 × (1 + 3/4) = 28672 units = 28 s. PL2 field 2024 (at bit 32) → 253 W, on (bit 47). Locked (bit 63).
        let reg = 1 << 63 | 1 << 47 | 2024 << 32 | 0x6e << 17 | 1 << 16 | 1 << 15 | 1000;
        assert_eq!(limits(0xa0e03, reg), (Some(125.0), Some(253.0), Some(28.0), true));
        // Y = 10, F = 0: 1024 units = 1 s; Y = 15, F = 3: 57344 units = 56 s; Y = 13, F = 1: 10240 units = 10 s
        for (y, f, secs) in [(10u64, 0u64, 1.0), (15, 3, 56.0), (13, 1, 10.0)] {
            assert_eq!(limits(0xa0e03, (f << 5 | y) << 17 | 8).2, Some(secs), "Y {y} F {f}");
        }
        // the highest field, 0x7fff: 4095.875 W, which is how a board says "no limit"; shown as the processor holds it
        assert_eq!(limits(0xa0e03, 0x7fff_0000_7fff), (Some(4095.875), Some(4095.875), Some(1.0 / 1024.0), false));
        // a field of 0 is no limit, not 0 W: no PL1 and so no window for it; PL2 of 1 count = 0.125 W; not locked
        assert_eq!(limits(0xa0e03, 1 << 32 | 0x6e << 17), (None, Some(0.125), None, false));
        // other units: power exponent 0 → whole watts, time exponent 0 → whole seconds: 95 W for 2^3 × 1.25 = 10 s
        assert_eq!(limits(0, (1 << 5 | 3) << 17 | 95), (Some(95.0), None, Some(10.0), false));
    }

    #[test]
    fn the_limits_are_published_only_when_both_registers_were_read() {
        let limit = (MSR_PKG_LIMIT, 1u64 << 63 | 2024 << 32 | 0x6e << 17 | 1000);
        let out = pass(&mut core(0x97), &mut regs(&[UNITS, limit]), &[vec![0]], 0.0);
        assert_eq!((out.pl1_w, out.pl2_w, out.pl_tau_s, out.pl_locked), (Some(125.0), Some(253.0), Some(28.0), Some(true)));
        // neither is switched on (bits 15 and 47 clear): configured, and not in force
        assert_eq!((out.pl1_on, out.pl2_on), (Some(false), Some(false)));
        // no units: watts can't be told, and nothing is guessed (the limit register isn't even asked)
        let mut bus = regs(&[limit]);
        let out = pass(&mut core(0x97), &mut bus, &[vec![0]], 0.0);
        assert_eq!((out.pl1_w, out.pl2_w, out.pl_tau_s, out.pl_locked), (None, None, None, None));
        assert!(bus.asked.iter().all(|a| a.1 != MSR_PKG_LIMIT));
        // no limit register: not "unlocked", and not "switched off"
        let out = pass(&mut core(0x97), &mut regs(&[UNITS]), &[vec![0]], 0.0);
        assert_eq!((out.pl1_w, out.pl_locked, out.pl1_on, out.pl2_on), (None, None, None, None));
    }

    #[test]
    fn each_limit_says_whether_it_is_switched_on() {
        // PL1 field 1000 → 125 W, PL2 field 2024 → 253 W; bit 15 switches PL1 on, bit 47 PL2
        let limit = 2024u64 << 32 | 1000;
        for (bits, on) in [(0, (false, false)), (1u64 << 15, (true, false)), (1 << 47, (false, true)), (1 << 15 | 1 << 47, (true, true))] {
            let out = pass(&mut core(0x97), &mut regs(&[UNITS, (MSR_PKG_LIMIT, limit | bits)]), &[vec![0]], 0.0);
            assert_eq!((out.pl1_w, out.pl2_w, out.pl1_on, out.pl2_on), (Some(125.0), Some(253.0), Some(on.0), Some(on.1)), "{bits:#x}");
        }
        // the bits beside them (PL1's clamp at 16, PL2's at 48, the lock at 63) switch nothing on
        let out = pass(&mut core(0x97), &mut regs(&[UNITS, (MSR_PKG_LIMIT, limit | 1 << 16 | 1 << 48 | 1 << 63)]), &[vec![0]], 0.0);
        assert_eq!((out.pl1_on, out.pl2_on, out.pl_locked), (Some(false), Some(false), Some(true)));
    }

    #[test]
    fn limit_reasons_and_requested_voltage_are_the_linux_helpers_decoding() {
        // package status bit 10: a power limit; limit reasons bit 7: current; voltage field 10240 / 8192 V = 1250 mV,
        // 9011 → 1099 mV, and core 4 leaves the field empty
        let mut bus = regs(&[(tune::MSR_PKG_THERM as u32, 1 << 10), (tune::MSR_PERF_LIMIT as u32, 1 << 7 | 1 << 12)]);
        bus.msr.extend([((0, 0x198), 10240 << 32 | 0x2f00), ((2, 0x198), 9011 << 32), ((4, 0x198), 0x2f00)]);
        let cores = [vec![0, 1], vec![2, 3], vec![4], vec![5]];
        let out = pass(&mut core(0x97), &mut bus, &cores, 0.0);
        assert_eq!((out.cpu_why_can, out.cpu_why), (WHY_THERMAL | WHY_POWER | WHY_CURRENT, WHY_POWER | WHY_CURRENT));
        assert_eq!(out.core_mv, [1250, 1250, 1099, 1099, 0, 0]);
        // the package register was read once for both its temperature and its reasons
        assert_eq!(bus.asked.iter().filter(|a| a.1 == tune::MSR_PKG_THERM as u32).count(), 1);
        // Sandy Bridge: a voltage, the package register's two reasons, no limit-reasons register
        let out = pass(&mut core(0x2a), &mut bus, &cores, 0.0);
        assert_eq!((out.cpu_why_can, out.cpu_why, out.core_mv.len()), (WHY_THERMAL | WHY_POWER, WHY_POWER, 6));
        // a model tune.rs doesn't list (Lunar Lake): no voltage and no limit-reasons register, and neither is asked
        let before = bus.asked.len();
        let out = pass(&mut core(0xbd), &mut bus, &cores, 0.0);
        assert_eq!((out.cpu_why_can, out.core_mv.len()), (WHY_THERMAL | WHY_POWER, 0));
        assert!(bus.asked[before..].iter().all(|a| a.1 != 0x198 && a.1 != 0x64f));
    }

    #[test]
    fn a_failed_read_is_no_reading_and_clears_what_an_earlier_pass_left() {
        let stale = Status {
            cpu_w: Some(50.0),
            cpu_temp_c: Some(60.0),
            cpu_limit_c: Some(100.0),
            core_temp_c: vec![Some(60.0)],
            core_mv: vec![1200],
            cpu_why_can: 7,
            cpu_why: 1,
            pl1_w: Some(125.0),
            pl2_w: Some(253.0),
            pl_tau_s: Some(28.0),
            pl_locked: Some(true),
            pl1_on: Some(true),
            pl2_on: Some(true),
            board_chip: "kept".into(),
            ..Status::default()
        };
        // nothing answers, in each of the four ways a read can fail
        for fail in [Fail::Absent, Fail::Denied, Fail::Busy, Fail::Other(31)] {
            let mut cpu = core(0x97);
            let mut out = stale.clone();
            cpu.read(&mut Failing(fail, 0), &[vec![0, 1], vec![2]], 1.0, &mut out);
            cpu.read(&mut Failing(fail, 0), &[vec![0, 1], vec![2]], 1.0, &mut out);
            // no reading anywhere: not 0 W, not 0 °C, not TjMax, not "not held back"
            let mut nothing = Status { cpu_source: "Intel thermal and energy registers".into(), board_chip: "kept".into(), ..Status::default() };
            // registers that aren't there leave empty lists (this processor has none), and the document says, for
            // good, that it gives no temperature and no power; ones that didn't answer leave the lists at their size
            // with no reading in them, and the document says the pass missed reads, which settles nothing
            if matches!(fail, Fail::Busy | Fail::Other(_)) {
                (nothing.core_temp_c, nothing.core_mv, nothing.cpu_missed) = (vec![None; 3], vec![0; 3], true);
            } else {
                (nothing.cpu_no_temp, nothing.cpu_no_power) = (true, true);
            }
            assert_eq!(out, nothing, "{fail:?}");
        }
    }

    #[test]
    fn a_register_that_is_absent_or_refused_is_asked_once() {
        // everything but the limit-reasons register and core 2's thermal status
        let mut bus = regs(&[TJ100, UNITS, (MSR_PKG_ENERGY, 5_000_000), (MSR_PKG_LIMIT, 1000), (tune::MSR_PKG_THERM as u32, VALID), (0x198, 10240 << 32)]);
        bus.msr.insert((0, MSR_THERM), VALID | 30 << 16);
        let mut cpu = core(0x97);
        for _ in 0..3 {
            let out = pass(&mut cpu, &mut bus, &[vec![0, 1], vec![2, 3]], 1.0);
            assert_eq!(out.core_temp_c, [Some(70.0), Some(70.0), None, None]);
        }
        let count = |bus: &Regs, cpu: usize, reg: u32| bus.asked.iter().filter(|a| **a == (cpu, reg)).count();
        assert_eq!((count(&bus, 0, 0x64f), count(&bus, 2, MSR_THERM)), (1, 1));
        // what answers is asked every pass, and what is read once (TjMax, the units) once
        assert_eq!((count(&bus, 0, MSR_THERM), count(&bus, 0, MSR_PKG_ENERGY), count(&bus, 0, MSR_TJMAX), count(&bus, 0, MSR_RAPL_UNIT)), (3, 3, 1, 1));

        // refused by the driver: each register once, whatever the core, and nothing on the second pass.
        // TjMax, package status, units, voltage, limit reasons = 5 (no TjMax: no core asks; no units: no energy or limits)
        let (mut cpu, mut bus) = (core(0x97), Failing(Fail::Denied, 0));
        pass(&mut cpu, &mut bus, &[vec![0, 1], vec![2, 3]], 0.0);
        assert_eq!(bus.1, 5);
        pass(&mut cpu, &mut bus, &[vec![0, 1], vec![2, 3]], 1.0);
        assert_eq!(bus.1, 5);
    }

    #[test]
    fn a_busy_bus_ends_the_pass_and_the_next_one_reads_again() {
        let mut cpu = core(0x97);
        let mut busy = Failing(Fail::Busy, 0);
        let out = pass(&mut cpu, &mut busy, &[vec![0], vec![1]], 0.0);
        // one ask, then nothing more this pass
        assert_eq!((busy.1, out.cpu_temp_c, out.cpu_limit_c), (1, None, None));
        // nothing was written off: the next pass reads everything
        let mut bus = regs(&[TJ100, (tune::MSR_PKG_THERM as u32, VALID | 30 << 16), (MSR_THERM, VALID | 25 << 16)]);
        let out = pass(&mut cpu, &mut bus, &[vec![0], vec![1]], 1.0);
        assert_eq!((out.cpu_temp_c, out.core_temp_c), (Some(70.0), vec![Some(75.0), Some(75.0)]));
    }

    #[test]
    fn a_pass_that_missed_reads_keeps_its_lists_at_their_size_and_says_so() {
        // TjMax 100; every core's readout 30 → 70 °C and voltage field 10240 → 1250 mV; PL1 field 1000 → 125 W
        let all = [TJ100, UNITS, (MSR_PKG_LIMIT, 1000), (tune::MSR_PKG_THERM as u32, VALID | 30 << 16), (MSR_THERM, VALID | 30 << 16), (0x198, 10240 << 32), (0x64f, 0)];
        let cores = [vec![0, 1], vec![2, 3]];
        // the second core's temperature finds the bus busy (nothing after it is asked), or fails some other way
        for (fail, later) in [(Fail::Busy, false), (Fail::Other(31), true)] {
            let (mut cpu, mut bus) = (core(0x97), regs(&all));
            let out = pass(&mut cpu, &mut FailAt(&mut bus, (2, MSR_THERM), fail), &cores, 1.0);
            assert_eq!(out.core_temp_c, [Some(70.0), Some(70.0), None, None], "{fail:?}");
            assert!(out.cpu_missed, "{fail:?}");
            // what came after it: read when the bus wasn't busy; when it was, the cores "didn't answer" (0), which
            // isn't "this processor reports no voltage" (an empty list)
            assert_eq!(out.core_mv, if later { [1250; 4] } else { [0; 4] }, "{fail:?}");
            assert_eq!(out.pl1_w, later.then_some(125.0), "{fail:?}");
            // the next pass reads everything and isn't cut short
            let out = pass(&mut cpu, &mut bus, &cores, 1.0);
            assert_eq!((out.core_temp_c, out.core_mv, out.pl1_w), (vec![Some(70.0); 4], vec![1250; 4], Some(125.0)), "{fail:?}");
            assert!(!out.cpu_missed, "{fail:?}");
        }
        // the only core's voltage read fails: two processors that didn't answer, not an empty list
        let (mut cpu, mut bus) = (core(0x97), regs(&all));
        assert_eq!(pass(&mut cpu, &mut FailAt(&mut bus, (0, 0x198), Fail::Other(31)), &cores[..1], 1.0).core_mv, [0, 0]);
        // TjMax itself doesn't answer on the first pass: the cores have sensors with no reading yet, and get them next
        let (mut cpu, mut bus) = (core(0x97), regs(&all));
        let out = pass(&mut cpu, &mut FailAt(&mut bus, (0, MSR_TJMAX), Fail::Busy), &cores, 0.0);
        assert_eq!((out.core_temp_c, out.cpu_limit_c, out.cpu_missed), (vec![None; 4], None, true));
        assert_eq!(pass(&mut cpu, &mut bus, &cores, 1.0).core_temp_c, [Some(70.0); 4]);
    }

    #[test]
    fn a_core_list_no_pc_has_reads_the_package_and_sizes_nothing() {
        let mut bus = regs(&[TJ100, (tune::MSR_PKG_THERM as u32, VALID | 30 << 16), (MSR_THERM, VALID | 30 << 16), (0x198, 10240 << 32)]);
        let out = pass(&mut core(0x97), &mut bus, &[vec![], vec![usize::MAX], vec![1, 4096]], 0.0);
        assert_eq!((out.cpu_temp_c, out.core_temp_c.len(), out.core_mv.len()), (Some(70.0), 0, 0));
    }

    #[test]
    fn a_full_pass_asks_only_for_listed_registers_and_pawnio_lets_them_all_be_read() {
        for reg in INTEL_MSRS {
            assert!(PAWNIO_READS.contains(&reg), "{reg:#x} isn't on the IntelMSR module's read list");
        }
        // (every bit set, but for TjMax, which has to be a limit a processor can have before the cores are asked)
        let everything: Vec<(u32, u64)> = INTEL_MSRS.iter().map(|reg| (*reg, if *reg == MSR_TJMAX { 100 << 16 } else { u64::MAX })).collect();
        let cores = [vec![0, 1], vec![2, 3], vec![4], vec![5]];
        // Alder Lake, Kaby Lake, Sandy Bridge, a Silvermont Atom, Arrow Lake, Lunar Lake, a model nobody has listed;
        // with every register answering, and with none
        for model in [0x97, 0x9e, 0x2a, 0x37, 0xc6, 0xbd, 0xff] {
            for mut bus in [regs(&everything), Regs::default()] {
                let mut cpu = core(model);
                pass(&mut cpu, &mut bus, &cores, 0.0);
                pass(&mut cpu, &mut bus, &cores, 1.0);
                for (_, reg) in &bus.asked {
                    assert!(INTEL_MSRS.contains(reg), "model {model:#x} asked for {reg:#x}");
                }
            }
        }
        // and the list holds nothing that is never asked: Alder Lake has them all
        let mut bus = regs(&everything);
        pass(&mut core(0x97), &mut bus, &cores, 0.0);
        for reg in INTEL_MSRS {
            assert!(bus.asked.iter().any(|a| a.1 == reg), "{reg:#x} is listed and never asked");
        }
    }
}
