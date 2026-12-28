//! AMD Ryzen (families 17h, 19h, 1Ah): temperature from the system management network, package power from the
//! energy counter.

use super::bus::{Msr, Smn};
use super::cpuid::CpuId;
use super::status::Status;

/// What is known about this AMD processor and what the last pass read (the energy counter's last value).
pub struct Amd {}

impl Amd {
    /// `Err` carries the sentence for `Status::cpu_note` (a family Cinder doesn't know).
    pub fn new(id: &CpuId) -> Result<Amd, String> {
        let _ = id;
        Err("not built yet".into())
    }

    /// One pass; `elapsed`: seconds since the last pass (0 on the first). Fills the processor fields of `out`.
    pub fn read(&mut self, msr: &mut impl Msr, smn: &mut impl Smn, elapsed: f64, out: &mut Status) {
        let _ = (msr, smn, elapsed, out);
    }
}
