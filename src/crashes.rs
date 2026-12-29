//! Crashes and hardware errors found in the system's own logs (the Health page's Crashes and errors part).

use crate::sampler::Shared;
use std::sync::Mutex;

/// What was found (`Shared::crashes`).
#[derive(Clone, Default)]
pub struct Crashes {}

/// The health thread's side: when the logs were last read, and what is saved.
pub struct Watch {}

impl Watch {
    pub fn load() -> Self {
        Watch {}
    }

    /// Looks at the logs when it is time to, or when `asked`.
    pub fn pass(&mut self, _shared: &Mutex<Shared>, _asked: bool) {}
}
