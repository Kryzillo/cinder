//! The sensor log: one line a minute with the main readings, kept for a week (`settings::trail_dir`), so that a crash or
//! a hardware error can be shown with what the PC was doing before it.

use crate::sampler::{Control, Sample};

/// The minute being put together, and the lines due.
#[derive(Default)]
pub struct Trail {}

/// Lines on their way to the file.
pub struct Due {}

impl Trail {
    /// Takes in a sample. Runs under the lock the window draws under: arithmetic only.
    pub fn feed(&mut self, _s: &Sample) {}

    /// What is to be written now, once a minute; None while the log is switched off (`Control::trail`).
    pub fn due(&mut self, _ctl: &Control) -> Option<Due> {
        None
    }
}

/// Writes what is `due`, on a thread of its own.
pub fn write(_due: Due) {}
