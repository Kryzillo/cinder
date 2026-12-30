//! How the readers reach hardware: three narrow traits. Every call can fail, and a failure is never a zero.

/// Why a read or write didn't happen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    /// The driver refused the register or port: it isn't on the driver's list.
    Denied,
    /// The processor or chip has no such register (the read faulted).
    Absent,
    /// The driver, or the lock shared with other monitoring tools, didn't answer in time. The next pass may work.
    Busy,
    /// Anything else, with the system's code.
    Other(u32),
}

pub type Res<T> = Result<T, Fail>;

/// The processor's model-specific registers, read only.
pub trait Msr {
    /// Register `reg` as logical processor `cpu` sees it (`cpu` counts in the system's own order, across groups).
    fn msr(&mut self, cpu: usize, reg: u32) -> Res<u64>;
}

/// AMD's system management network (where Ryzen keeps its temperature), read only.
pub trait Smn {
    fn smn(&mut self, addr: u32) -> Res<u32>;
}

/// Byte ports, for the motherboard's sensor chip. Reading a chip register takes a write of its index first, so this
/// trait can write; the readers in `superio` only ever write index, bank and configuration-key bytes, and
/// `superio::Chip::set_reg` alone a fan's mode and speed.
pub trait Ports {
    fn inb(&mut self, port: u16) -> Res<u8>;
    fn outb(&mut self, port: u16, value: u8) -> Res<()>;
}

/// Made-up registers for tests: whatever isn't listed is `Absent`.
#[cfg(test)]
pub mod fake {
    use super::{Fail, Msr, Res, Smn};
    use std::collections::HashMap;

    #[derive(Default)]
    pub struct Regs {
        /// (logical processor, register) → value; a register listed for processor `usize::MAX` answers on every one.
        pub msr: HashMap<(usize, u32), u64>,
        pub smn: HashMap<u32, u32>,
        /// Every read made, in order, so a test can check that nothing else was asked for.
        pub asked: Vec<(usize, u32)>,
    }

    impl Msr for Regs {
        fn msr(&mut self, cpu: usize, reg: u32) -> Res<u64> {
            self.asked.push((cpu, reg));
            self.msr.get(&(cpu, reg)).or_else(|| self.msr.get(&(usize::MAX, reg))).copied().ok_or(Fail::Absent)
        }
    }

    impl Smn for Regs {
        fn smn(&mut self, addr: u32) -> Res<u32> {
            self.asked.push((usize::MAX, addr));
            self.smn.get(&addr).copied().ok_or(Fail::Absent)
        }
    }
}
