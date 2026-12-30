//! Case fan control on Windows: what the service does with each fan header, once a second. Pure logic over `Ports`;
//! the service (`service`) keeps the note on disk, the lock and the clock.
//!
//! The order that keeps a fan safe: what the firmware had set is noted on disk before the first write (`note`), so
//! whatever ends the service, the next start gives the fan back from it; after such an end nothing is set again until
//! the user changes the tune or applies it again (`hold`). A header is taken only from the firmware's own control,
//! with its fan turning and the processor's temperature known, and goes back at the first sign that something is wrong.

use super::bus::Ports;
use super::status::Status;
use super::superio::{Chip, GaveBack, automatic, manual};
use crate::tune::{self, FanRule, FanRules, Src};
use std::collections::BTreeMap;
use std::path::Path;

/// The slowest a fan is run, in %. Lower ones may stop it, and nothing tells a pump from a fan.
pub const MIN_PCT: i64 = 20;
/// Passes (seconds) in a row at 0 RPM before the header goes back.
const STALL: u32 = 10;
/// Passes in a row in which a header Cinder runs can't be read before it goes back.
const UNREAD: u32 = 10;
/// Times something else may change a header Cinder runs before Cinder leaves it alone.
const LOSSES: u32 = 3;
/// Good passes in a row that clear those.
const CALM: u32 = 60;
/// Passes a temperature may be missing before the fans go to full speed.
const GRACE: u32 = 3;
/// Passes between tries to give back a header that runs at full speed meanwhile.
const RETRY: u32 = 10;
/// Passes in a row without the chip before the page says so.
const NO_CHIP: u32 = 5;

/// What the tune file says about the case fans. `stamp`: when it was last changed, in ms since 1970; 0 when that isn't
/// known or the file isn't there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tune {
    pub stamp: u64,
    pub rules: FanRules,
    pub errs: Vec<String>,
}

/// The tune file's `Tune::stamp`. (Not through a link at the final path, like `tune::load_config`.)
pub fn stamp(path: &Path) -> u64 {
    let changed = std::fs::symlink_metadata(path).and_then(|m| m.modified()).ok();
    changed.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64)
}

/// The tune file's fan rules. Err: it can't be read.
pub fn read_tune(path: &Path) -> Result<Tune, String> {
    // asked before the read: a change in between is seen at the next look
    let stamp = stamp(path);
    let cfg = tune::load_config(path, None)?;
    let mut errs = Vec::new();
    let rules = tune::fan_rules(&cfg, &mut errs);
    Ok(Tune { stamp, rules, errs })
}

/// This second's readings. `rpm`: fan input n at n-1.
pub struct Now<'a> {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub rpm: &'a [Option<f32>],
}

/// A temperature the fans go by, which may miss a few passes.
#[derive(Default)]
struct Temp {
    /// The last one read; None before the first.
    last: Option<f32>,
    missed: u32,
}

impl Temp {
    fn take(&mut self, now: Option<f32>) {
        match now.map(tune::chip_temp).filter(|c| c.is_finite()) {
            Some(c) => *self = Temp { last: Some(c), missed: 0 },
            None => self.missed = self.missed.saturating_add(1),
        }
    }

    /// Read before, and missing for longer than a hiccup.
    fn gone(&self) -> bool {
        self.last.is_some() && self.missed > GRACE
    }

    fn c(&self) -> f32 {
        self.last.filter(|_| !self.gone()).unwrap_or(f32::NAN)
    }
}

#[derive(Default)]
struct Head {
    /// Cinder runs it, at `pct`.
    ours: bool,
    pct: Option<i64>,
    /// Its entry in the record is on disk.
    noted: bool,
    /// Something was written to it (or may have been, by a service that broke off) since the firmware last had it.
    wrote: bool,
    stall: u32,
    unread: u32,
    losses: u32,
    calm: u32,
    /// Passes until the next try to give it back.
    wait: u32,
    /// Why it's left alone until the tune changes.
    stop: Option<String>,
    /// Why it isn't run now; empty when there's nothing to say.
    why: String,
    /// What a hand-back that didn't work left it at.
    stuck: Option<GaveBack>,
}

/// The case fans' state for as long as the service runs.
#[derive(Default)]
pub struct Fans {
    chip: String,
    /// What the firmware had set, mode and speed, of each header that is or may be under Cinder's control.
    record: BTreeMap<u8, (u8, u8)>,
    heads: BTreeMap<u8, Head>,
    tune: Tune,
    /// The tune in force when the service or the PC broke off: nothing is set until it changes. 0: not known.
    hold: Option<u64>,
    asleep: bool,
    cpu: Temp,
    gpu: Temp,
    missed: u32,
}

/// A speed in % as the chip takes it. (This and `speed` are the Linux helper's `duty`, `fan_panic` and `fan_want`,
/// which stay private there: the helper's source is its version.)
fn duty(pct: i64) -> u8 {
    ((pct.clamp(0, 100) * 255 + 50) / 100) as u8
}

const LEFT: &str = "so Cinder gave it back to the motherboard. Apply the tune again to retry";

impl Fans {
    /// `note`: what the last service left on disk (`note()`), `hold`: the same of `hold()`. A header still on note
    /// means that service broke off.
    pub fn new(note: Option<&str>, hold: Option<u64>) -> Fans {
        let mut lines = note.unwrap_or_default().lines();
        let (chip, stamp) = (lines.next().unwrap_or_default().to_string(), lines.next().and_then(|s| s.parse().ok()).unwrap_or(0));
        let entry = |line: &str| {
            let mut parts = line.split(' ');
            let n = parts.next()?.parse::<u8>().ok().filter(|n| (1..=7).contains(n))?;
            let mode = u8::from_str_radix(parts.next()?, 16).ok().filter(|m| automatic(*m))?;
            Some((n, (mode, u8::from_str_radix(parts.next()?, 16).ok()?)))
        };
        let record: BTreeMap<u8, (u8, u8)> = lines.filter_map(entry).collect();
        let heads = record.keys().map(|n| (*n, Head { noted: true, wrote: true, ..Head::default() })).collect();
        let hold = if record.is_empty() { hold } else { Some(stamp) };
        Fans { chip, record, heads, hold, ..Fans::default() }
    }

    /// The note that has to be on disk; None: none.
    pub fn note(&self) -> Option<String> {
        let entries: String = self.record.iter().map(|(n, (mode, duty))| format!("\n{n} {mode:02x} {duty:02x}")).collect();
        (!entries.is_empty()).then(|| format!("{}\n{}{entries}", self.chip, self.hold.unwrap_or(self.tune.stamp)))
    }

    /// Whether `note()` got onto the disk. Without it a header isn't taken.
    pub fn noted(&mut self, ok: bool) {
        for (n, head) in self.heads.iter_mut().filter(|(_, h)| !h.noted) {
            if ok {
                head.noted = true;
            } else if self.record.remove(n).is_some() {
                head.why = "Windows wouldn't save what the motherboard had set, so Cinder left it alone".into();
            }
        }
    }

    pub fn hold(&self) -> Option<u64> {
        self.hold
    }

    /// A header is, or may be, under Cinder's control.
    pub fn holding(&self) -> bool {
        !self.record.is_empty()
    }

    /// The graphics card's temperature is worth asking for.
    pub fn wants_gpu(&self) -> bool {
        self.hold.is_none() && !self.tune.rules.is_empty()
    }

    /// The tune file, as it is now.
    pub fn tune(&mut self, t: Tune) {
        if t == self.tune {
            return;
        }
        match self.hold {
            // the first look at the file isn't the user's click
            Some(0) if t.stamp != 0 => self.hold = Some(t.stamp),
            Some(held) if t.stamp != 0 && t.stamp != held => self.hold = None,
            _ => {}
        }
        for head in self.heads.values_mut() {
            (head.stop, head.losses, head.stall, head.unread) = (None, 0, 0, 0);
        }
        self.tune = t;
    }

    /// Whether the PC is going to sleep. What the firmware does to the chip as it wakes is no loss.
    pub fn sleep(&mut self, on: bool) {
        if self.asleep != on {
            self.asleep = on;
            self.heads.values_mut().for_each(|h| h.losses = 0);
        }
    }

    /// The speed for header `n` now. Err: why it isn't to be run; empty when that says itself.
    fn wanted(&self, chip: &Chip, n: u8, now: &Now) -> Result<i64, String> {
        let (Some(rule), None, false) = (self.tune.rules.get(&n), self.hold, self.asleep) else { return Err(String::new()) };
        let head = self.heads.get(&n);
        if let Some(why) = head.and_then(|h| h.stop.clone()) {
            return Err(why);
        }
        if !chip.pwm().contains(&n) {
            return Err("the motherboard has no speed control Cinder can use on this header".into());
        }
        let taken = self.record.contains_key(&n);
        if self.cpu.last.is_none() || (!taken && self.cpu.missed > 0) {
            return Err("Cinder's service has no processor temperature, so it leaves the fan to the motherboard".into());
        }
        if self.gpu.last.is_none() && matches!(rule, FanRule::Curve(Src::Gpu | Src::Both, _)) {
            return Err("its curve follows the graphics card, and Cinder's service can only read NVIDIA's on Windows. Pick CPU instead".into());
        }
        if !taken && !now.rpm.get(n as usize - 1).copied().flatten().is_some_and(|rpm| rpm > 0.0) {
            return Err("it isn't turning, so Cinder leaves it to the motherboard until it does".into());
        }
        let (cpu, gpu) = (self.cpu.c(), self.gpu.c());
        let want = if self.full() { 100 } else { rule.pct(cpu, gpu).clamp(MIN_PCT, 100) };
        // up at once, down slowly
        Ok(head.and_then(|h| h.pct).map_or(want, |before| want.max(before - tune::EASE_DOWN)))
    }

    /// Everything Cinder runs is at full speed: a part is very hot, or a temperature that was there is gone.
    fn full(&self) -> bool {
        self.cpu.gone() || self.gpu.gone() || self.cpu.c() >= tune::FAN_PANIC_C.0 || self.gpu.c() >= tune::FAN_PANIC_C.1
    }

    /// One pass. The chip has just answered, and the lock on its ports is held.
    pub fn step(&mut self, chip: &Chip, ports: &mut impl Ports, now: &Now) {
        self.missed = 0;
        self.know(chip);
        self.cpu.take(now.cpu);
        self.gpu.take(now.gpu);
        let headers: Vec<u8> = (1..=9).filter(|n| self.record.contains_key(n) || self.tune.rules.contains_key(n)).collect();
        self.heads.retain(|n, _| headers.contains(n));
        for n in headers {
            let want = self.wanted(chip, n, now);
            self.head(chip, ports, n, want, now);
        }
    }

    /// A record of another chip than this one (the disk is in another PC now) is nothing to give back.
    fn know(&mut self, chip: &Chip) {
        if self.chip != chip.name() {
            self.record.clear();
            self.heads.clear();
            self.chip = chip.name();
        }
    }

    fn head(&mut self, chip: &Chip, ports: &mut impl Ports, n: u8, want: Result<i64, String>, now: &Now) {
        let was = self.record.get(&n).copied();
        let head = self.heads.entry(n).or_default();
        head.why = want.as_ref().err().cloned().unwrap_or_default();
        let (was, pct) = match (was, want) {
            (None, Err(_)) => return,
            (Some(_), Err(_)) => return self.give_back(chip, ports, n),
            (None, Ok(_)) => {
                match chip.fan_regs(ports, n) {
                    Ok(now) if automatic(now.0) => {
                        self.record.insert(n, now);
                        (head.noted, head.wrote) = (false, false);
                    }
                    Ok(now) if manual(now.0) => head.why = "it runs at a fixed speed set in the BIOS or by another program, so Cinder leaves it alone".into(),
                    Ok(_) => head.why = "the motherboard runs it in a way Cinder doesn't know, so Cinder leaves it alone".into(),
                    Err(_) => head.why = "the sensor chip didn't answer; Cinder keeps trying".into(),
                }
                return;
            }
            (Some(was), Ok(pct)) => (was, pct),
        };
        if !head.noted {
            return; // the note comes first
        }
        if !head.ours {
            match chip.fan_regs(ports, n) {
                Ok(now) if automatic(now.0) && now.0 == was.0 => {
                    (head.ours, head.wrote, head.pct, head.stuck) = (true, true, Some(pct), None);
                    (head.stall, head.unread, head.calm, head.wait) = (0, 0, 0, 0);
                    if chip.take(ports, n, was.0, duty(pct)).is_err() {
                        self.lost(chip, ports, n);
                    }
                }
                // the firmware changed its mind since: that's what it gets back
                Ok(now) if automatic(now.0) => {
                    self.record.insert(n, now);
                    (head.noted, head.wrote) = (false, false);
                }
                Ok(_) => self.give_back(chip, ports, n),
                Err(_) => {}
            }
            return;
        }
        match chip.fan_regs(ports, n) {
            Err(_) => {
                head.unread += 1;
                if head.unread >= UNREAD {
                    head.stop = Some(format!("the sensor chip stopped answering for it, {LEFT}"));
                    self.give_back(chip, ports, n);
                }
                return;
            }
            Ok((mode, at)) if !manual(mode) || at.abs_diff(duty(head.pct.unwrap_or(pct))) > 3 => return self.lost(chip, ports, n),
            Ok(_) => head.unread = 0,
        }
        if now.rpm.get(n as usize - 1).copied().flatten().is_some_and(|rpm| rpm > 0.0) {
            head.stall = 0;
        } else {
            head.stall += 1;
            if head.stall >= STALL {
                head.stop = Some(format!("it stopped turning at {}%, {LEFT} with a higher speed", head.pct.unwrap_or(pct)));
                return self.give_back(chip, ports, n);
            }
        }
        head.calm += 1;
        if head.calm >= CALM {
            head.losses = 0;
        }
        if head.pct != Some(pct) {
            head.pct = Some(pct);
            if chip.set(ports, n, duty(pct)).is_err() {
                self.lost(chip, ports, n);
            }
        }
    }

    /// A header isn't as Cinder set it, or didn't take what it was set to.
    fn lost(&mut self, chip: &Chip, ports: &mut impl Ports, n: u8) {
        let head = self.heads.entry(n).or_default();
        head.losses += 1;
        head.calm = 0;
        if head.losses >= LOSSES {
            head.stop = Some(format!("the motherboard or another program keeps changing it, {LEFT}"));
        }
        head.why = head.stop.clone().unwrap_or_else(|| "it didn't keep the speed Cinder set; Cinder is trying again".into());
        self.give_back(chip, ports, n);
    }

    fn give_back(&mut self, chip: &Chip, ports: &mut impl Ports, n: u8) {
        let Some(was) = self.record.get(&n).copied() else { return };
        let head = self.heads.entry(n).or_default();
        (head.ours, head.pct) = (false, None);
        if head.wait > 0 {
            head.wait -= 1;
            return;
        }
        // one that was only noted is as it was, whoever has it now
        let got = if head.wrote { chip.give_back(ports, n, was) } else { GaveBack::Firmware };
        (head.wait, head.stuck) = match got {
            GaveBack::Firmware => (0, None),
            GaveBack::FullSpeed => (RETRY, Some(got)),
            GaveBack::Unknown => (0, Some(got)),
        };
        if got == GaveBack::Firmware {
            self.record.remove(&n);
        }
    }

    /// A pass in which the chip's ports were another program's, or the chip didn't answer.
    pub fn missed(&mut self) {
        self.missed = self.missed.saturating_add(1);
    }

    /// Gives everything back now. True when nothing is left under Cinder's control.
    pub fn release(&mut self, chip: &Chip, ports: &mut impl Ports) -> bool {
        self.know(chip);
        for n in self.record.keys().copied().collect::<Vec<_>>() {
            self.heads.entry(n).or_default().wait = 0;
            self.give_back(chip, ports, n);
        }
        !self.holding()
    }

    /// What the app shows, in the Linux helper's words where it has them.
    pub fn report(&self, out: &mut Status) {
        out.fans_on = true;
        out.fan_stamp = self.tune.stamp;
        out.fan_set = self.heads.iter().filter(|(_, h)| h.ours).filter_map(|(n, h)| Some((*n, h.pct?))).collect();
        out.fan_full = !out.fan_set.is_empty() && self.full();
        out.fan_errors = self.tune.errs.clone();
        if self.holding() && self.missed >= NO_CHIP {
            out.fan_errors.push("case fans: Cinder can't reach the motherboard's sensor chip, so they keep their last speed. Close other monitoring or fan programs".into());
        }
        if !self.holding() && self.missed >= NO_CHIP && !self.tune.rules.is_empty() {
            out.fan_errors.push("case fans: Cinder can't reach the motherboard's sensor chip, so the motherboard runs them".into());
        }
        for (n, head) in &self.heads {
            let stuck = head.stuck.filter(|_| self.record.contains_key(n)).map(|s| if s == GaveBack::FullSpeed { "it runs at full speed" } else { "it keeps its last speed" });
            if let Some(at) = stuck {
                out.fan_errors.push(format!("case fan {n}: {}. Until then {at}; Cinder keeps trying, and a restart of the PC does it too", tune::FAN_NOT_BACK));
            } else if let Some(why) = head.stop.as_ref().or(Some(&head.why)).filter(|why| !why.is_empty()) {
                out.fan_errors.push(format!("case fan {n}: {why}"));
            }
        }
        out.fan_held = self.hold.is_some() && !self.tune.rules.is_empty();
        if self.gpu.last.is_some() {
            out.gpu_c = Some(self.gpu.c()).filter(|c| c.is_finite());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::superio::{detect, tests::{Sim, fan_board}};
    use super::*;

    /// The service around `Fans`: a pass a second, the note on disk after each.
    struct Rig {
        sim: Sim,
        chip: Chip,
        fans: Fans,
        disk: (Option<String>, Option<u64>),
        cpu: Option<f32>,
        gpu: Option<f32>,
        rpm: Vec<Option<f32>>,
        /// Whether the disk takes a note.
        saves: bool,
    }

    fn rules(json: &str) -> Tune {
        let cfg = serde_json::from_str(&format!(r#"{{"case_fans": {json}}}"#)).unwrap();
        let mut errs = Vec::new();
        Tune { stamp: 1000, rules: tune::fan_rules(&cfg, &mut errs), errs }
    }

    fn rig(json: &str) -> Rig {
        let mut sim = fan_board();
        let chip = detect(&mut sim).unwrap();
        let mut fans = Fans::default();
        fans.tune(rules(json));
        Rig { sim, chip, fans, disk: (None, None), cpu: Some(50.0), gpu: None, rpm: vec![Some(900.0); 7], saves: true }
    }

    impl Rig {
        fn pass(&mut self) -> Status {
            let written = self.sim.set.len();
            self.fans.step(&self.chip, &mut self.sim, &Now { cpu: self.cpu, gpu: self.gpu, rpm: &self.rpm });
            // whatever was written, the disk had what the motherboard had set before it
            for (key, _) in &self.sim.set[written..] {
                let n = [1, 2, 3, 8, 9, 0xA, 0xB].iter().position(|bank| bank == &(key >> 8)).unwrap() + 1;
                assert!(self.disk.0.as_ref().is_some_and(|note| note.lines().skip(2).any(|line| line.starts_with(&format!("{n} ")))), "header {n} written without a note");
            }
            if self.saves {
                self.disk = (self.fans.note(), self.fans.hold());
            }
            self.fans.noted(self.saves);
            let mut out = Status::default();
            self.fans.report(&mut out);
            out
        }

        fn passes(&mut self, n: usize) -> Status {
            (0..n).map(|_| self.pass()).last().unwrap()
        }

        /// The service broke off and Windows started it again.
        fn restart(&mut self) {
            self.fans = Fans::new(self.disk.0.as_deref(), self.disk.1);
        }

        fn mode(&self, bank: u16) -> (u8, u8) {
            (self.sim.hw[&(bank << 8 | 2)], self.sim.hw[&(bank << 8 | 9)])
        }

        fn asks(&mut self, json: &str, stamp: u64) {
            self.fans.tune(Tune { stamp, ..rules(json) });
        }
    }

    const HALF: &str = r#"{"1": {"mode": "fixed", "pct": 50}}"#;
    const CURVE: &str = r#"{"1": {"mode": "curve", "source": "cpu", "points": [[30, 30], [50, 40], [60, 50], [70, 70], [80, 100]]}}"#;

    #[test]
    fn a_fan_is_noted_taken_run_and_given_back_as_it_was() {
        let mut r = rig(HALF);
        let first = r.pass();
        assert!(first.fan_set.is_empty() && r.sim.set.is_empty(), "noted first");
        assert_eq!(r.disk.0.as_deref(), Some("Nuvoton NCT6798D\n1000\n1 41 60"));
        let on = r.pass();
        assert_eq!((on.fan_set, on.fan_errors, r.mode(1)), (BTreeMap::from([(1, 50)]), Vec::<String>::new(), (0x01, duty(50))));
        // nothing is written while nothing changes
        let written = r.sim.set.len();
        r.passes(100);
        assert_eq!(r.sim.set.len(), written);
        r.asks("{}", 1001);
        let off = r.pass();
        assert_eq!((off.fan_set.len(), r.mode(1), r.disk.0.as_deref(), r.fans.holding()), (0, (0x41, 0x60), None, false));
    }

    #[test]
    fn a_curve_goes_up_at_once_down_slowly_and_never_under_20() {
        let mut r = rig(CURVE);
        assert_eq!(r.passes(2).fan_set[&1], 40);
        r.cpu = Some(70.0);
        assert_eq!(r.pass().fan_set[&1], 70);
        r.cpu = Some(50.0);
        assert_eq!([r.pass().fan_set[&1], r.pass().fan_set[&1]], [70 - tune::EASE_DOWN, 70 - 2 * tune::EASE_DOWN]);
        let mut low = rig(r#"{"1": {"mode": "fixed", "pct": 0}}"#);
        assert_eq!((low.passes(3).fan_set[&1], low.mode(1).1), (MIN_PCT, duty(MIN_PCT)));
    }

    #[test]
    fn a_hot_part_or_a_lost_temperature_runs_everything_at_full_speed() {
        for (cpu, gpu) in [(Some(90.0), Some(40.0)), (Some(50.0), Some(90.0))] {
            let mut r = rig(HALF);
            r.gpu = Some(40.0);
            r.passes(2);
            (r.cpu, r.gpu) = (cpu, gpu);
            let hot = r.pass();
            assert_eq!((hot.fan_set[&1], hot.fan_full), (100, true));
        }
        for part in 0..2 {
            let mut r = rig(HALF);
            r.gpu = Some(40.0);
            r.passes(2);
            // 0 °C is a sensor that doesn't answer
            if part == 0 { r.cpu = Some(0.0) } else { r.gpu = None }
            assert_eq!(r.passes(GRACE as usize).fan_set[&1], 50, "a hiccup");
            assert_eq!(r.pass().fan_set[&1], 100);
            (r.cpu, r.gpu) = (Some(50.0), Some(40.0));
            assert_eq!(r.pass().fan_set[&1], 100 - tune::EASE_DOWN, "and down again once it's back");
        }
    }

    #[test]
    fn a_fan_cinder_shouldnt_take_is_left_alone_with_the_reason() {
        let why = |json: &str, change: fn(&mut Rig)| {
            let mut r = rig(json);
            change(&mut r);
            let out = r.passes(5);
            assert!(out.fan_set.is_empty() && r.sim.set.is_empty() && r.disk.0.is_none(), "{json}");
            assert_eq!(out.fan_errors.len(), 1, "{:?}", out.fan_errors);
            out.fan_errors[0].clone()
        };
        assert!(why(r#"{"3": {"mode": "fixed", "pct": 50}}"#, |_| ()).starts_with("case fan 3: it runs at a fixed speed"));
        assert!(why(r#"{"4": {"mode": "fixed", "pct": 50}}"#, |_| ()).contains("in a way Cinder doesn't know"));
        assert!(why(r#"{"6": {"mode": "fixed", "pct": 50}}"#, |_| ()).contains("no speed control"));
        assert!(why(HALF, |r| r.rpm[0] = Some(0.0)).contains("isn't turning"));
        assert!(why(HALF, |r| r.rpm[0] = None).contains("isn't turning"));
        assert!(why(HALF, |r| r.cpu = None).contains("no processor temperature"));
        assert!(why(r#"{"1": {"mode": "curve", "source": "gpu", "points": [[30, 30], [50, 40], [60, 50], [70, 70], [80, 100]]}}"#, |_| ()).contains("NVIDIA"));
        assert!(why(HALF, |r| r.saves = false).contains("wouldn't save"));
    }

    #[test]
    fn a_fan_that_stops_goes_back_and_stays_back_until_the_tune_is_applied_again() {
        let mut r = rig(HALF);
        r.passes(2);
        r.rpm[0] = Some(0.0);
        assert_eq!(r.passes(STALL as usize - 1).fan_set.len(), 1);
        let out = r.pass();
        assert!(out.fan_set.is_empty() && out.fan_errors[0].contains("stopped turning at 50%"), "{:?}", out.fan_errors);
        assert_eq!(r.mode(1), (0x41, 0x60));
        r.rpm[0] = Some(900.0);
        assert!(r.passes(30).fan_set.is_empty());
        r.asks(HALF, 1001);
        assert_eq!(r.passes(2).fan_set.len(), 1);
    }

    #[test]
    fn a_header_something_else_keeps_changing_is_left_to_it_after_three_times() {
        let mut r = rig(HALF);
        r.passes(2);
        let mut takes = 1;
        for _ in 0..40 {
            if r.fans.heads[&1].ours {
                r.sim.hw.insert(0x109, 200);
            }
            let before = r.sim.set.iter().filter(|w| **w == (0x102, 0x01)).count();
            r.pass();
            takes += r.sim.set.iter().filter(|w| **w == (0x102, 0x01)).count() - before;
        }
        let out = r.pass();
        assert_eq!((takes, r.mode(1).0, out.fan_set.len()), (LOSSES as usize, 0x41, 0));
        assert!(out.fan_errors[0].contains("keeps changing it"), "{:?}", out.fan_errors);
        // twice, with a calm minute after each, isn't "keeps"
        let mut r = rig(HALF);
        for _ in 0..5 {
            assert_eq!(r.passes(CALM as usize + 5).fan_set.len(), 1);
            r.sim.hw.insert(0x102, 0x41);
        }
    }

    #[test]
    fn after_the_service_broke_off_the_fans_go_back_and_wait_for_the_user() {
        let mut r = rig(HALF);
        r.passes(5);
        r.restart();
        assert_eq!((r.fans.hold(), r.fans.holding()), (Some(1000), true));
        // before the tune file was read
        r.pass();
        assert_eq!((r.mode(1), r.disk.clone()), ((0x41, 0x60), (None, Some(1000))));
        r.asks(HALF, 1000);
        let out = r.passes(10);
        assert!(out.fan_held && out.fan_set.is_empty());
        // the hold outlasts another start
        r.restart();
        r.asks(HALF, 1000);
        assert!(r.passes(10).fan_held);
        r.asks(HALF, 1001);
        assert_eq!((r.passes(2).fan_set.len(), r.disk.1), (1, None));
        // a tune whose time wasn't known: the first look at the file isn't the user's click, the next change is
        r.fans = Fans::new(None, Some(0));
        r.asks(HALF, 1002);
        assert_eq!(r.fans.hold(), Some(1002));
        r.asks(HALF, 1003);
        assert_eq!(r.fans.hold(), None);
    }

    #[test]
    fn a_service_that_breaks_off_again_before_it_gave_back_keeps_the_hold() {
        let mut r = rig(HALF);
        r.passes(5);
        for _ in 0..3 {
            r.restart();
            r.sim.refuses = vec![(0x102, 0x41)];
            r.pass();
            assert_eq!((r.fans.hold(), r.mode(1)), (Some(1000), (0x01, 0xFF)));
        }
        r.sim.refuses.clear();
        r.restart();
        r.pass();
        assert_eq!((r.mode(1), r.disk.clone()), ((0x41, 0x60), (None, Some(1000))));
    }

    #[test]
    fn a_header_that_wont_go_back_runs_at_full_speed_and_is_tried_again() {
        let mut r = rig(HALF);
        r.passes(2);
        r.sim.refuses = vec![(0x102, 0x41)];
        r.asks("{}", 1001);
        let out = r.pass();
        assert_eq!((r.mode(1), r.fans.holding()), ((0x01, 0xFF), true));
        assert!(out.fan_errors[0].starts_with(&format!("case fan 1: {}", tune::FAN_NOT_BACK)), "{:?}", out.fan_errors);
        r.sim.refuses.clear();
        r.passes(RETRY as usize + 1);
        assert_eq!((r.mode(1), r.fans.holding()), ((0x41, 0x60), false));
    }

    #[test]
    fn the_fans_go_back_for_sleep_and_are_taken_again_after_it() {
        let mut r = rig(HALF);
        r.passes(2);
        r.fans.sleep(true);
        assert_eq!((r.pass().fan_set.len(), r.mode(1)), (0, (0x41, 0x60)));
        r.passes(5);
        r.fans.sleep(false);
        assert_eq!(r.passes(2).fan_set.len(), 1);
        assert!(r.fans.release(&r.chip, &mut r.sim) && r.mode(1) == (0x41, 0x60), "and when the service stops");
    }

    #[test]
    fn a_note_that_isnt_right_gives_back_nothing_wrong() {
        let notes = |text: &str| Fans::new(Some(text), None).record;
        assert_eq!(notes("Nuvoton NCT6798D\n5\n1 41 60\n7 23 0a"), BTreeMap::from([(1, (0x41, 0x60)), (7, (0x23, 0x0A))]));
        // a mode that isn't the firmware's own is never written back
        assert!(notes("Nuvoton NCT6798D\n5\n1 01 60\n0 41 60\n8 41 60\n2 41\n3 zz 60\n\n4").is_empty());
        assert!(notes("").is_empty() && !Fans::new(None, None).holding());
        assert_eq!(Fans::new(Some("Nuvoton NCT6798D\nx\n1 41 60"), None).hold(), Some(0));
        // another PC's chip
        let mut r = rig("{}");
        r.fans = Fans::new(Some("Nuvoton NCT6799D\n5\n1 41 60"), None);
        r.pass();
        assert!(r.sim.set.is_empty() && !r.fans.holding());
    }

    #[test]
    fn whatever_fails_and_whenever_the_service_ends_the_fan_ends_up_as_the_motherboard_had_it() {
        let both = r#"{"1": {"mode": "fixed", "pct": 50}, "7": {"mode": "curve", "source": "cpu", "points": [[30, 30], [50, 40], [60, 50], [70, 70], [80, 100]]}}"#;
        let run = |fail: std::ops::Range<usize>, dies: bool| {
            let mut r = rig(both);
            let start = r.sim.ops;
            r.sim.fail = fail.start.saturating_add(start)..fail.end.saturating_add(start);
            for i in 0..8 {
                r.cpu = Some(50.0 + 4.0 * i as f32);
                r.pass();
                // while a fan is under manual control it runs at 20% or more, or is still at what the firmware had
                for (bank, was) in [(1, 0x60), (0xB, 0x50)] {
                    let (mode, at) = r.mode(bank);
                    assert!(!manual(mode) || at >= duty(MIN_PCT) || at == was, "{fail:?}: {at}");
                }
                if dies && r.sim.ops > r.sim.fail.start {
                    break; // the service ended in the middle of it
                }
            }
            let ops = r.sim.ops - start;
            r.sim.fail = 0..0;
            if dies {
                r.restart();
                r.passes(2);
                assert!(!r.fans.holding(), "{fail:?}");
            } else {
                r.asks("{}", 1001);
                r.passes(RETRY as usize + 2);
            }
            // (only the mode counts for a speed the firmware moves by itself; written, it is the old one)
            assert_eq!((r.mode(1), r.mode(0xB)), ((0x41, 0x60), (0x42, 0x50)), "{fail:?}, ended {dies}");
            assert!(r.disk.0.is_none());
            // nothing but the two headers' mode and speed was written, and no mode but manual or their own
            assert!(r.sim.set.iter().all(|w| matches!(w, (0x109 | 0xB09, _) | (0x102, 0x01 | 0x41) | (0xB02, 0x02 | 0x42))), "{:x?}", r.sim.set);
            ops
        };
        let clean = run(0..0, false);
        assert!(clean > 200);
        for n in 0..clean {
            for dies in [false, true] {
                run(n..n + 1, dies);
                run(n..usize::MAX - 100_000, dies);
            }
        }
    }

    #[test]
    fn the_tune_file_is_read_with_its_time() {
        let dir = tune::TestDir::new("hw-fans");
        let file = dir.join("tune.json");
        assert_eq!(read_tune(&file).unwrap(), Tune::default(), "not there");
        std::fs::write(&file, r#"{"case_fans": {"2": {"mode": "fixed", "pct": 40}, "x": 1}, "power_w": 200}"#).unwrap();
        let t = read_tune(&file).unwrap();
        assert_eq!((t.stamp, t.rules.keys().copied().collect::<Vec<_>>(), t.errs.len()), (stamp(&file), vec![2], 1));
        assert!(t.stamp > 0);
        std::fs::write(&file, "{").unwrap();
        assert!(read_tune(&file).is_err());
    }
}
