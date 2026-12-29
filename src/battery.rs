//! The PC's batteries: what they report, how worn they are and how that went over time (the Health page's Battery part).

use crate::sampler::Shared;
use std::sync::Mutex;

/// One battery (`Shared::batteries`).
#[derive(Clone, Default)]
pub struct Battery {}

/// The health thread's side: when the batteries were last read, and what is saved.
pub struct Watch {}

impl Watch {
    pub fn load() -> Self {
        Watch {}
    }

    /// Reads the batteries when it is time to, or when `asked`.
    pub fn pass(&mut self, _shared: &Mutex<Shared>, _asked: bool) {}
}

/// The batteries in lines for the test report; none on a PC without one. Never a serial number.
pub fn report(_batteries: &[Battery]) -> Vec<String> {
    Vec::new()
}
