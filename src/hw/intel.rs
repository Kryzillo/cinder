//! Intel Core: temperatures, package power, configured power limits, limit reasons and requested core voltage from
//! the processor's registers.

use super::bus::Msr;
use super::cpuid::CpuId;
use super::status::Status;

/// What is known about this Intel processor and what the last pass read (the energy counter's last value).
pub struct Intel {}

impl Intel {
    /// `Err` for a processor these readers don't know (a family or model whose registers differ), with the sentence
    /// for `Status::cpu_note`.
    pub fn new(id: &CpuId) -> Result<Intel, String> {
        let _ = id;
        Err("not built yet".into())
    }

    /// One pass. `cores`: each physical core's logical processors, in the system's order; `elapsed`: seconds since
    /// the last pass (0 on the first). Fills the processor fields of `out` and leaves the rest alone.
    pub fn read(&mut self, bus: &mut impl Msr, cores: &[Vec<usize>], elapsed: f64, out: &mut Status) {
        let _ = (bus, cores, elapsed, out);
    }
}
