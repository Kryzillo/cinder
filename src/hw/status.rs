//! The document the Windows hardware service writes once a second and the app reads: the service's whole output.
//! `at`, `cpu_w`, `core_mv`, `cpu_why_can` and `cpu_why` mean what they mean in the Linux helper's status file, so
//! the app's `merge_helper` takes both.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The layout's number: the app ignores a document with another one (an older or newer service still running).
pub const LAYOUT: u32 = 2;
/// A document older than this many seconds isn't a reading of now.
pub const FRESH_S: u64 = 3;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    /// `LAYOUT` of the service that wrote it.
    pub hw: u32,
    /// The Cinder version of that service.
    pub version: String,
    /// When it was written, in Unix seconds.
    pub at: u64,
    /// PawnIO's version; empty when the driver couldn't be opened.
    pub driver: String,
    /// What keeps the service from reading (no driver, a driver too old, a module the driver refused), in sentences
    /// for the user. Empty when it reads.
    pub errors: Vec<String>,

    /// Where the processor's readings come from, for the Sensors page and test reports
    /// ("Intel thermal and energy registers"); empty for a processor the service doesn't know.
    pub cpu_source: String,
    /// Why there are no processor readings, when there are none and it isn't an error ("an AMD family Cinder doesn't
    /// know").
    pub cpu_note: String,
    /// This pass didn't get an answer to everything it asked the processor: another monitoring program held a lock,
    /// or a read failed in a way that may not come again. What the pass left empty has no reading this second, and
    /// says nothing about what the processor has.
    pub cpu_missed: bool,
    /// Settled, not of one pass: this processor's registers give no temperature (the register Intel's are worked out
    /// from isn't there or is empty, AMD's isn't there: a virtual machine, for one) or no power (no energy counter).
    /// The app then says so of the reading instead of leaving it blank beside a source that reads.
    pub cpu_no_temp: bool,
    pub cpu_no_power: bool,
    /// Package power in W, averaged over the last pass. Measured by the processor's energy counter, never estimated.
    pub cpu_w: Option<f32>,
    /// Package temperature in °C (Intel: the package sensor; AMD: Tctl less the model's offset).
    pub cpu_temp_c: Option<f32>,
    /// The temperature the processor throttles at, in °C, when the processor itself says (Intel's TjMax).
    pub cpu_limit_c: Option<f32>,
    /// °C for each logical processor, in the system's own order across groups (the order of the app's core list);
    /// None where a core has no sensor of its own or didn't answer. Empty on AMD, which has none per core.
    pub core_temp_c: Vec<Option<f32>>,
    /// AMD: °C for each core complex die that reports one.
    pub ccd_temp_c: Vec<f32>,
    /// mV each logical processor asks its regulator for (0 where a core didn't answer); empty when none reports it.
    /// A requested voltage (VID), not a measured one.
    pub core_mv: Vec<i64>,
    /// The reasons for being held back this processor can report, and those in force now (`sampler::why` bits).
    pub cpu_why_can: u8,
    pub cpu_why: u8,
    /// Intel's configured package power limits as the processor holds them: long-term (PL1) and short-term (PL2) in
    /// W, PL1's time window in seconds, and whether the firmware locked them until the next restart.
    pub pl1_w: Option<f32>,
    pub pl2_w: Option<f32>,
    pub pl_tau_s: Option<f32>,
    pub pl_locked: Option<bool>,
    /// Whether each limit is switched on: one that is configured and switched off holds the processor to nothing.
    pub pl1_on: Option<bool>,
    pub pl2_on: Option<bool>,

    /// The motherboard's sensor chip ("Nuvoton NCT6798D"); empty when it isn't read.
    pub board_chip: String,
    /// Why it isn't read: switched off (the default), none found, or one Cinder doesn't know.
    pub board_note: String,
    /// RPM of fan input n at index n-1. 0: no signal (nothing plugged in, or a stopped fan: the chip can't tell the
    /// two apart, so the app shows an input once it has been seen turning). None: no reading this pass (the read
    /// failed, another monitoring program held the chip's ports, or the chip didn't answer). Only a chip that isn't
    /// read has an empty list.
    pub fans: Vec<Option<f32>>,
    /// The chip's temperature inputs under the chip's own names ("SYSTIN"), in °C. They are board sensors: none of
    /// them is the processor's own temperature.
    pub board_temps: Vec<(String, f32)>,
    /// The chip's voltage inputs by number, as Linux counts them, in V. What the chip halves inside itself is doubled
    /// again; a divider on the board isn't undone (`boards::BOARDS` has those). Empty from a service before 0.21.0.
    pub board_volts: Vec<(u8, f32)>,

    /// The headers whose fan Cinder could set, also while case fan control is off. Empty from a service before 0.21.2.
    pub fan_ctl: Vec<u8>,
    /// Case fan control is on.
    pub fans_on: bool,
    /// The headers Cinder runs now, with their speed in %.
    pub fan_set: BTreeMap<u8, i64>,
    /// What keeps a header with a rule from being run, as the Linux helper words it ("case fan 2: …").
    pub fan_errors: Vec<String>,
    /// Nothing is set until the user applies the tune again: the PC or the service broke off while Cinder ran the fans.
    pub fan_held: bool,
    /// The change time of the tune file these go by (`fans::Tune::stamp`).
    pub fan_stamp: u64,
    /// Everything Cinder runs is at full speed: a part is very hot, or a temperature is gone.
    pub fan_full: bool,
    /// The NVIDIA card's temperature the fans go by, in °C.
    pub gpu_c: Option<f32>,
}

impl Status {
    /// Written lately by a service with this app's layout.
    pub fn live(&self, now: u64) -> bool {
        self.hw == LAYOUT && now.abs_diff(self.at) <= FRESH_S
    }

    /// The case fans as the Linux helper's status file has them, for the pages that show both; None while control is off.
    pub fn fan_value(&self) -> Option<serde_json::Value> {
        self.fans_on.then(|| serde_json::json!({ "at": self.at, "fans": self.fan_set, "errors": self.fan_errors, "fan_panic": self.fan_full, "gpu_c": self.gpu_c, "held": self.fan_held }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_or_foreign_document_is_not_live() {
        let s = Status { hw: LAYOUT, at: 100, ..Status::default() };
        assert!(s.live(100) && s.live(103) && s.live(98));
        assert!(!s.live(104));
        assert!(!Status { hw: LAYOUT + 1, at: 100, ..Status::default() }.live(100));
    }

    #[test]
    fn missing_readings_are_null_and_unknown_keys_are_ignored() {
        let s = Status { hw: LAYOUT, fans: vec![Some(900.0), None], ..Status::default() };
        let text = serde_json::to_string(&s).unwrap();
        assert!(text.contains(r#""fans":[900.0,null]"#) && text.contains(r#""cpu_w":null"#), "{text}");
        let back: Status = serde_json::from_str(&text.replacen('{', r#"{"from_a_newer_service":1,"#, 1)).unwrap();
        assert_eq!(back, s);
        // a service from before voltages were read is still this layout
        assert!(text.contains(r#","board_volts":[]"#) && serde_json::from_str::<Status>(&text.replace(r#","board_volts":[]"#, "")).unwrap() == s);
    }
}
