//! The network monitor: latency to the targets the user chose, each adapter's counters and what happened to its
//! connection. It runs on threads of its own and is off until it is switched on (`Settings::net_monitor`).

use crate::settings::Settings;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Something whose answers are timed: a host name or an address, or `GATEWAY` for the router of the moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub host: String,
    /// The TCP port to time a connection to; None: a ping, and where that isn't allowed or answered, TCP.
    pub port: Option<u16>,
}

pub const GATEWAY: &str = "gateway";

impl Target {
    pub fn gateway() -> Self {
        Target { host: GATEWAY.into(), port: None }
    }
}

#[derive(Default)]
pub struct NetMon {}

impl NetMon {
    /// Takes over the settings: called at the start and whenever one changes.
    pub fn set(&self, _s: &Settings) {}
}

/// Starts the monitor's thread.
pub fn spawn(_mon: Arc<NetMon>) {}

/// The network in lines for the test report: adapters by model and driver, link speeds, error counts. Never an
/// address, a network's name or a target.
pub fn report(_mon: &NetMon) -> Vec<String> {
    Vec::new()
}
