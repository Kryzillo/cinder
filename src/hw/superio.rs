//! The motherboard's sensor chip (Nuvoton NCT679x, ITE IT86xx) over byte ports, read only: fan speeds and board
//! temperatures.

use super::bus::Ports;
use super::status::Status;

/// A sensor chip found at the 0x2E/0x2F configuration ports.
pub struct Chip {}

/// What finding the chip needs from the driver beyond byte ports: PawnIO only lets a client use the chip's own
/// ports after its module has looked the chip's addresses up, which it does while the chip is in configuration mode.
pub trait Unlock: Ports {
    /// Called once, with the chip in configuration mode, before the first read of its monitoring ports.
    fn allow_chip_ports(&mut self) -> super::bus::Res<()>;
}

/// Looks for a chip Cinder knows. `Err` carries the sentence for `Status::board_note` (none found, one Cinder
/// doesn't know with its id, one whose monitoring is switched off).
pub fn detect(ports: &mut impl Unlock) -> Result<Chip, String> {
    let _ = ports;
    Err("not built yet".into())
}

impl Chip {
    /// "Nuvoton NCT6798D".
    pub fn name(&self) -> String {
        String::new()
    }

    /// One pass: fills `out.fans` and `out.board_temps`.
    pub fn read(&self, ports: &mut impl Ports, out: &mut Status) {
        let _ = (ports, out);
    }
}
