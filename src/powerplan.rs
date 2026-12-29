//! Windows processor tuning through the power plan: boost on or off and a clock ceiling for each kind of core, using
//! only the documented power-setting calls (no driver, no administrator rights). A plan's own values are recorded
//! before Cinder first changes them and put back when a setting leaves the tune. Everything but `win` is plain data,
//! so the rules are tested on any system.
#![cfg_attr(not(windows), allow(dead_code))] // only Windows calls them

use crate::tune::{self, Cfg, CpuGroup, CpuState};
use serde_json::{Map, Value, json};

/// The settings Cinder writes, by position, under the names its record file uses. Microsoft's names for them are
/// PERFBOOSTMODE, PROCFREQMAX (efficiency class 0) and PROCFREQMAX1 (efficiency class 1).
const NAMES: [&str; 3] = ["boost", "fmax", "fmax1"];
const BOOST: usize = 0;
const FMAX: usize = 1;
const FMAX1: usize = 2;
/// Clock ceilings Cinder offers, in MHz. Windows itself takes 100 to 64000, and 0 for "no ceiling".
pub const CLOCK: (i64, i64) = (800, 6500);
/// The largest value each setting can hold in a record worth putting back.
const MAX: [u32; 3] = [6, 64000, 64000];
/// PERFBOOSTMODE "aggressive", Windows' own default: what switches boost on where the plan itself had it off.
const BOOST_ON: u32 = 2;

/// One setting's value on mains power and on battery.
pub type Pair = [u32; 2];
/// The plans' own values from before Cinder changed them: plan id -> setting name -> [mains, battery].
pub type Record = Map<String, Value>;

/// The power plans as the rules below need them: Windows' own in `win`, a fake in the tests.
pub trait Plans {
    /// The id of the plan Windows is using.
    fn active(&self) -> Result<String, String>;
    /// None when this PC's Windows doesn't have the setting.
    fn read(&self, plan: &str, setting: usize) -> Option<Pair>;
    fn write(&mut self, plan: &str, setting: usize, v: Pair) -> Result<(), String>;
    /// Make the plan's new values take effect now.
    fn commit(&mut self, plan: &str) -> Result<(), String>;
}

/// 1 (P-core), 2 (E-core) or 0 (not a hybrid processor) for each logical processor, from Windows' efficiency classes:
/// a higher class is the faster kind. With more than two classes only the fastest counts as P.
pub fn core_kinds(classes: &[u8]) -> Vec<u8> {
    let (lo, hi) = (classes.iter().min().copied().unwrap_or(0), classes.iter().max().copied().unwrap_or(0));
    classes.iter().map(|&c| if lo == hi { 0 } else if c == hi { 1 } else { 2 }).collect()
}

/// How many kinds of core the classes tell apart.
fn kinds_of(classes: &[u8]) -> usize {
    let mut seen = classes.to_vec();
    seen.sort_unstable();
    seen.dedup();
    seen.len().max(1)
}

/// Each logical processor's efficiency class, in (group, number) order, from the records
/// GetLogicalProcessorInformationEx returns for RelationProcessorCore. 64-bit layout: a record's size at byte 4, the
/// class at 9, the count of group masks at 30, then 16-byte masks from 32 (8 bytes of bits, 2 of group number).
pub fn efficiency_classes(buf: &[u8]) -> Vec<u8> {
    let le = |at: usize, n: usize| buf.get(at..at + n).map_or(0, |b| b.iter().rev().fold(0u64, |v, x| v << 8 | *x as u64));
    let (mut out, mut at) = (Vec::new(), 0);
    while at + 32 <= buf.len() {
        let size = le(at + 4, 4) as usize;
        if size < 32 || size > buf.len() - at {
            break; // not a record: stop rather than walk off into nonsense
        }
        if le(at, 4) == 0 {
            for g in 0..(le(at + 30, 2) as usize).min((size - 32) / 16) {
                let mask = at + 32 + g * 16;
                out.extend((0..64).filter(|bit| le(mask, 8) >> bit & 1 == 1).map(|bit| ((le(mask + 8, 2), bit), buf[at + 9])));
            }
        }
        at += size;
    }
    out.sort_unstable();
    out.into_iter().map(|(_, class)| class).collect()
}

fn label(setting: usize, kinds: usize) -> &'static str {
    match (setting, kinds) {
        (BOOST, _) => "boost",
        (FMAX, 2) => "E-core max clock",
        (FMAX1, _) => "P-core max clock",
        _ => "max clock",
    }
}

/// What each setting should be for `cfg`; None leaves it at (or puts it back to) the plan's own value. `kinds` is
/// how many kinds of core the processor has, `own_boost` the plan's own boost mode when known.
pub fn wanted(cfg: &Cfg, kinds: usize, own_boost: Option<u32>, errs: &mut Vec<String>) -> [Option<u32>; 3] {
    let mut out = [None; 3];
    let on = match cfg.get("cpu_turbo") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(v) => tune::check(errs, "cpu_turbo", v, Some((0, 1))).map(|n| n != 0),
    };
    // on: the plan's own mode when that was one of the "on" modes, else Windows' default
    out[BOOST] = on.map(|on| if on { own_boost.filter(|m| (1..=MAX[BOOST]).contains(m)).unwrap_or(BOOST_ON) } else { 0 });
    let mut mhz = |key: &str| cfg.get(key).and_then(|v| tune::check(errs, key, v, Some(CLOCK))).map(|m| m as u32);
    match kinds {
        // class 1 is the faster kind, the P-cores; class 0 the E-cores
        2 => (out[FMAX1], out[FMAX]) = (mhz("cpu_p_max_mhz"), mhz("cpu_e_max_mhz")),
        0 | 1 => out[FMAX] = mhz("cpu_p_max_mhz"),
        _ if cfg.contains_key("cpu_p_max_mhz") || cfg.contains_key("cpu_e_max_mhz") => errs.push("this processor has more than two kinds of core, which Cinder can't set clock limits for yet".into()),
        _ => {}
    }
    if ["cpu_pl1_w", "cpu_pl2_w", "cpu_epp"].iter().any(|k| cfg.contains_key(*k)) {
        errs.push("power limits and the energy preference can't be set from Windows; they stay as the firmware has them".into());
    }
    out
}

/// A plan's own value for one setting, if the record has a sane one.
fn own(rec: &Record, plan: &str, setting: usize) -> Option<Pair> {
    let a = rec.get(plan)?.get(NAMES[setting])?.as_array()?;
    let v = |n: usize| a.get(n)?.as_u64().filter(|v| *v <= MAX[setting] as u64).map(|v| v as u32);
    Some([v(0)?, v(1)?])
}

/// The note of the plans' own values as read from its file. No file: nothing was changed. One that can't be opened may
/// be fine the next time, so it's an error; one that's damaged (a crash or power cut while it was written) is lost.
fn record(file: std::io::Result<Vec<u8>>, plans: &dyn Plans) -> Result<Record, String> {
    match file {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Record::new()),
        Err(e) => Err(format!("the note of the power plan's own values couldn't be read ({e}), so nothing was changed")),
        Ok(b) => Ok(serde_json::from_slice(&b).unwrap_or_else(|_| lost(plans))),
    }
}

/// What to put back when the note is lost: Windows' own defaults, for the settings of the active plan that look like
/// Cinder's (boost off, one clock ceiling for plugged in and battery). Others are left out, as they're the plan's own.
/// shortcut: a plan that isn't in use now keeps what Cinder set (nothing tells it was changed), until its defaults are
/// restored in Windows' power options; go through every plan if someone gets stuck there
fn lost(plans: &dyn Plans) -> Record {
    crate::diag::log("power plan: the note of its own values is damaged, so limits that look like Cinder's go back to Windows' defaults");
    let Ok(plan) = plans.active() else { return Record::new() };
    let own: Record = (0..NAMES.len())
        .filter_map(|i| {
            let back = match plans.read(&plan, i)? {
                [0, 0] if i == BOOST => [BOOST_ON; 2],
                [a, b] if i != BOOST && a == b && a != 0 => [0, 0],
                _ => return None,
            };
            Some((NAMES[i].to_string(), json!(back)))
        })
        .collect();
    if own.is_empty() { own } else { Record::from_iter([(plan, Value::Object(own))]) }
}

/// Put the processor part of `cfg` on the active plan. A setting gets its plan's own value recorded (and `save`d)
/// before its first change; one that's no longer in `cfg` goes back to that value on every plan Cinder changed.
/// Returns the problems, in plain words.
pub fn apply(plans: &mut dyn Plans, cfg: &Cfg, kinds: usize, rec: &mut Record, save: &mut dyn FnMut(&Record) -> Result<(), String>) -> Vec<String> {
    let mut errs = Vec::new();
    let active = match plans.active() {
        Ok(a) => a,
        Err(e) => return vec![e],
    };
    let own_boost = own(rec, &active, BOOST).or_else(|| plans.read(&active, BOOST)).map(|p| p[0]);
    let want = wanted(cfg, kinds, own_boost, &mut errs);
    // first the record, on disk, so a crash halfway can't lose what the plan had
    let mut now = [None; 3];
    let mut added = false;
    for (i, w) in want.iter().enumerate() {
        now[i] = w.and_then(|_| plans.read(&active, i));
        if let (Some(cur), None) = (now[i], own(rec, &active, i)) {
            let plan = rec.entry(active.clone()).or_insert_with(|| json!({}));
            if !plan.is_object() {
                *plan = json!({}); // a damaged record: start it again from what the plan has now
            }
            plan[NAMES[i]] = json!(cur);
            added = true;
        }
    }
    if added && let Err(e) = save(rec) {
        return vec![format!("couldn't keep a note of the power plan's own values ({e}), so nothing was changed")];
    }
    let mut wrote = false;
    for (i, w) in want.into_iter().enumerate() {
        let what = label(i, kinds);
        match (w, now[i]) {
            (Some(_), None) => errs.push(format!("{what}: this PC's Windows doesn't have the setting")),
            (Some(v), Some(cur)) if cur != [v, v] => match plans.write(&active, i, [v, v]) {
                // read back: a policy or the PC maker's software can keep its own value
                Ok(()) if plans.read(&active, i) != Some([v, v]) => errs.push(format!("{what}: Windows kept its own value")),
                Ok(()) => wrote = true,
                Err(e) => errs.push(format!("{what}: {e}")),
            },
            (Some(_), Some(_)) => {}
            (None, _) => {
                for plan in rec.keys().cloned().collect::<Vec<_>>() {
                    let Some(orig) = own(rec, &plan, i) else { continue };
                    match plans.write(&plan, i, orig) {
                        // a plan that's been deleted since has nothing to put back
                        Err(e) if plan == active => {
                            errs.push(format!("{what} couldn't be put back: {e}"));
                            continue;
                        }
                        r => wrote |= r.is_ok(),
                    }
                    if let Some(o) = rec.get_mut(&plan).and_then(Value::as_object_mut) {
                        o.remove(NAMES[i]);
                    }
                }
            }
        }
    }
    rec.retain(|_, v| v.as_object().is_some_and(|o| !o.is_empty()));
    if let Err(e) = save(rec) {
        errs.push(format!("couldn't update the note of the power plan's own values ({e})"));
    }
    if wrote && let Err(e) = plans.commit(&active) {
        errs.push(e);
    }
    errs
}

/// What the Processor tab shows on Windows: the active plan's boost mode and clock ceilings, and the kinds of core.
/// shortcut: shows the mains-power values (Cinder writes both the same); read the battery ones too if laptops ask
pub fn state_from(values: [Option<Pair>; 3], classes: &[u8]) -> CpuState {
    let kinds = core_kinds(classes);
    let cpus = |kind: u8| kinds.iter().enumerate().filter(|(_, k)| **k == kind).map(|(i, _)| i).collect::<Vec<_>>();
    // more than two kinds of core: no ceiling Cinder can map, so the group is there with no range to set
    let range = if kinds_of(classes) > 2 { (0, 0) } else { CLOCK };
    let group = |cpus: Vec<usize>, setting: usize| CpuGroup { cpus, range, base: None, max: values[setting].map(|p| p[0] as i64).filter(|m| *m > 0) };
    let groups = match kinds_of(classes) {
        2 => vec![group(cpus(1), FMAX1), group(cpus(2), FMAX)],
        _ => vec![group((0..classes.len()).collect(), FMAX)],
    };
    CpuState { turbo: values[BOOST].map(|p| p[0] != 0), groups, open_top: true, ..Default::default() }
}

/// The processor's controls on Windows; nothing elsewhere (Linux reads its own in `tune::read_cpu`).
pub fn state() -> CpuState {
    #[cfg(windows)]
    return win::state();
    #[cfg(not(windows))]
    CpuState::default()
}

/// Whether the last `apply_saved` put the processor's settings on the power plan. Only Windows sets it: there they
/// are applied apart from the graphics card's tune, and an apply reports that one's failure first.
pub static APPLIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
pub use win::{apply_saved, kinds, restore};

#[cfg(windows)]
mod win {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::System::Power::{PowerGetActiveScheme, PowerReadACValueIndex, PowerReadDCValueIndex, PowerSetActiveScheme, PowerWriteACValueIndex, PowerWriteDCValueIndex};
    use windows_sys::Win32::System::SystemInformation::{GROUP_AFFINITY, GetLogicalProcessorInformationEx, PROCESSOR_RELATIONSHIP, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX};
    use windows_sys::core::GUID;

    // the byte offsets `efficiency_classes` reads at
    const _: () = assert!(
        std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Size) == 4
            && std::mem::offset_of!(SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX, Anonymous) == 8
            && std::mem::offset_of!(PROCESSOR_RELATIONSHIP, EfficiencyClass) == 1
            && std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupCount) == 22
            && std::mem::offset_of!(PROCESSOR_RELATIONSHIP, GroupMask) == 24
            && std::mem::offset_of!(GROUP_AFFINITY, Group) == 8
            && std::mem::size_of::<GROUP_AFFINITY>() == 16
    );

    /// GUID_PROCESSOR_SETTINGS_SUBGROUP, and GUID_PROCESSOR_PERF_BOOST_MODE, GUID_PROCESSOR_FREQUENCY_LIMIT and
    /// GUID_PROCESSOR_FREQUENCY_LIMIT_1 in `NAMES` order, as Windows' own headers (winnt.h) give them.
    const SUBGROUP: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
    const SETTINGS: [GUID; 3] = [GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7), GUID::from_u128(0x75b0ae3f_bce0_45a7_8c89_c9611c25e100), GUID::from_u128(0x75b0ae3f_bce0_45a7_8c89_c9611c25e101)];

    /// A plan's id as Cinder's record keeps it: the GUID as 32 hex digits.
    fn plan_guid(plan: &str) -> Result<GUID, String> {
        u128::from_str_radix(plan, 16).map(GUID::from_u128).map_err(|_| "not a power plan Cinder knows".to_string())
    }

    fn refused(rc: u32) -> String {
        match rc {
            5 => "Windows refused the change: a policy on this PC locks its power settings".into(),
            _ => format!("Windows refused the change (error {rc})"),
        }
    }

    pub struct Win;

    impl Plans for Win {
        fn active(&self) -> Result<String, String> {
            let mut p: *mut GUID = null_mut();
            // SAFETY: on success `p` points at a GUID Windows allocated, which is copied and then freed as documented
            unsafe {
                let rc = PowerGetActiveScheme(null_mut(), &mut p);
                if rc != 0 || p.is_null() {
                    return Err(format!("Windows didn't say which power plan is in use (error {rc})"));
                }
                let g = *p;
                LocalFree(p.cast());
                Ok(format!("{:08x}{:04x}{:04x}{}", g.data1, g.data2, g.data3, g.data4.iter().map(|b| format!("{b:02x}")).collect::<String>()))
            }
        }

        fn read(&self, plan: &str, setting: usize) -> Option<Pair> {
            let g = plan_guid(plan).ok()?;
            let (mut ac, mut dc) = (0u32, 0u32);
            // SAFETY: every pointer is to a live local; the calls only fill the two integers
            let ok = unsafe { PowerReadACValueIndex(null_mut(), &g, &SUBGROUP, &SETTINGS[setting], &mut ac) == 0 && PowerReadDCValueIndex(null_mut(), &g, &SUBGROUP, &SETTINGS[setting], &mut dc) == 0 };
            ok.then_some([ac, dc])
        }

        fn write(&mut self, plan: &str, setting: usize, v: Pair) -> Result<(), String> {
            let g = plan_guid(plan)?;
            // SAFETY: every pointer is to a live local
            let rc = unsafe {
                match PowerWriteACValueIndex(null_mut(), &g, &SUBGROUP, &SETTINGS[setting], v[0]) {
                    0 => PowerWriteDCValueIndex(null_mut(), &g, &SUBGROUP, &SETTINGS[setting], v[1]),
                    rc => rc,
                }
            };
            if rc == 0 { Ok(()) } else { Err(refused(rc)) }
        }

        fn commit(&mut self, plan: &str) -> Result<(), String> {
            let g = plan_guid(plan)?;
            // SAFETY: the pointer is to a live local. Setting the plan that's already active is how Windows is told
            // to take up its changed values.
            match unsafe { PowerSetActiveScheme(null_mut(), &g) } {
                0 => Ok(()),
                rc => Err(format!("the settings are saved in the power plan, but Windows didn't take them up (error {rc})")),
            }
        }
    }

    /// Each logical processor's efficiency class; asked once, as the processor doesn't change while Cinder runs.
    fn classes() -> &'static [u8] {
        static CLASSES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        CLASSES.get_or_init(|| {
            let mut len = 0u32;
            // SAFETY: the first call only reports the size needed; the second fills a buffer of that size, aligned
            // for the records (u64) and read afterwards as plain bytes within `len`
            unsafe {
                GetLogicalProcessorInformationEx(RelationProcessorCore, null_mut(), &mut len);
                let mut buf = vec![0u64; (len as usize).div_ceil(8)];
                if len == 0 || GetLogicalProcessorInformationEx(RelationProcessorCore, buf.as_mut_ptr().cast(), &mut len) == 0 {
                    return Vec::new();
                }
                efficiency_classes(std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), (len as usize).min(buf.len() * 8)))
            }
        })
    }

    /// P-core, E-core or neither for each logical processor, in the order the sampler lists them.
    pub fn kinds() -> Vec<u8> {
        core_kinds(classes())
    }

    pub fn state() -> CpuState {
        let Ok(plan) = Win.active() else { return CpuState::default() };
        state_from([Win.read(&plan, 0), Win.read(&plan, 1), Win.read(&plan, 2)], classes())
    }

    /// Put the saved tune's processor settings on the active power plan; the first problem if there was one.
    pub fn apply_saved() -> Result<(), String> {
        let done = tune::load_config(&crate::settings::tune_path(), None).and_then(|cfg| put(&cfg));
        APPLIED.store(done.is_ok(), std::sync::atomic::Ordering::Relaxed);
        done
    }

    /// Put every plan Cinder changed back to its own values (the uninstaller's `--cpu-restore`): an empty tune.
    pub fn restore() -> Result<(), String> {
        put(&Cfg::new())
    }

    fn put(cfg: &Cfg) -> Result<(), String> {
        let path = crate::settings::tune_path().with_file_name("power-plan-own.json");
        let mut rec = record(std::fs::read(&path), &Win)?;
        let mut save = |r: &Record| crate::settings::save_atomic(&path, Value::Object(r.clone()).to_string().as_bytes()).map_err(|e| e.to_string());
        match apply(&mut Win, cfg, kinds_of(classes()), &mut rec, &mut save).into_iter().next() {
            None => Ok(()),
            Some(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn obj(v: Value) -> Cfg {
        serde_json::from_value(v).unwrap()
    }

    /// Two power plans in memory. "balanced" has boost on and no ceilings; "saver" has boost off.
    struct Fake {
        active: &'static str,
        values: HashMap<(String, usize), Pair>,
        /// Settings whose writes are refused, and ones that take a write but keep their value.
        refuse: Vec<usize>,
        stuck: Vec<usize>,
        commits: u32,
    }

    impl Fake {
        fn new() -> Fake {
            let values = [("balanced", [[2, 2], [0, 0], [0, 0]]), ("saver", [[0, 0], [0, 2400], [0, 0]])];
            let values = values.iter().flat_map(|(p, v)| v.iter().enumerate().map(|(i, x)| ((p.to_string(), i), *x))).collect();
            Fake { active: "balanced", values, refuse: Vec::new(), stuck: Vec::new(), commits: 0 }
        }
        fn get(&self, plan: &str) -> [Pair; 3] {
            [0, 1, 2].map(|i| self.values[&(plan.to_string(), i)])
        }
    }

    impl Plans for Fake {
        fn active(&self) -> Result<String, String> {
            if self.active.is_empty() { Err("no plan".into()) } else { Ok(self.active.into()) }
        }
        fn read(&self, plan: &str, setting: usize) -> Option<Pair> {
            self.values.get(&(plan.to_string(), setting)).copied()
        }
        fn write(&mut self, plan: &str, setting: usize, v: Pair) -> Result<(), String> {
            if self.refuse.contains(&setting) || !self.values.contains_key(&(plan.to_string(), setting)) {
                return Err("Windows refused the change".into());
            }
            if !self.stuck.contains(&setting) {
                self.values.insert((plan.to_string(), setting), v);
            }
            Ok(())
        }
        fn commit(&mut self, _: &str) -> Result<(), String> {
            self.commits += 1;
            Ok(())
        }
    }

    fn run(f: &mut Fake, cfg: Value, kinds: usize, rec: &mut Record) -> Vec<String> {
        apply(f, &obj(cfg), kinds, rec, &mut |_| Ok(()))
    }

    #[test]
    fn tune_keys_map_to_the_right_power_settings() {
        let none: [Option<u32>; 3] = [None; 3];
        // (tune, kinds of core, the plan's own boost mode) -> [boost, class 0 ceiling, class 1 ceiling]
        for (cfg, kinds, own, want) in [
            (json!({}), 2, Some(2), none),
            // hybrid: P-cores are efficiency class 1, E-cores class 0
            (json!({"cpu_p_max_mhz": 4500}), 2, None, [None, None, Some(4500)]),
            (json!({"cpu_e_max_mhz": 3000}), 2, None, [None, Some(3000), None]),
            (json!({"cpu_p_max_mhz": 4500, "cpu_e_max_mhz": 3000}), 2, None, [None, Some(3000), Some(4500)]),
            // one kind of core: every core is class 0, and an E-core limit has nothing to apply to
            (json!({"cpu_p_max_mhz": 4500, "cpu_e_max_mhz": 3000}), 1, None, [None, Some(4500), None]),
            // boost off is mode 0; on keeps the plan's own "on" mode, or Windows' default where the plan had it off
            (json!({"cpu_turbo": false}), 1, Some(2), [Some(0), None, None]),
            (json!({"cpu_turbo": true}), 1, Some(4), [Some(4), None, None]),
            (json!({"cpu_turbo": true}), 1, Some(0), [Some(2), None, None]),
            (json!({"cpu_turbo": true}), 1, Some(99), [Some(2), None, None]),
            (json!({"cpu_turbo": 1}), 1, None, [Some(2), None, None]),
        ] {
            let mut errs = Vec::new();
            assert_eq!(wanted(&obj(cfg.clone()), kinds, own, &mut errs), want, "{cfg} with {kinds} kinds");
            assert_eq!(errs, Vec::<String>::new(), "{cfg}");
        }
        // hostile values: refused with a reason, nothing to write
        for cfg in [json!({"cpu_p_max_mhz": 99999}), json!({"cpu_p_max_mhz": -1}), json!({"cpu_e_max_mhz": "3000; reboot"}), json!({"cpu_turbo": "yes"}), json!({"cpu_p_max_mhz": 4000.5}), json!({"cpu_pl1_w": 95})] {
            let mut errs = Vec::new();
            assert_eq!(wanted(&obj(cfg.clone()), 2, None, &mut errs), none, "{cfg}");
            assert_eq!(errs.len(), 1, "{cfg}: {errs:?}");
        }
        let mut errs = Vec::new();
        assert_eq!(wanted(&obj(json!({"cpu_p_max_mhz": 4500, "cpu_turbo": false})), 3, None, &mut errs), [Some(0), None, None]);
        assert!(errs[0].contains("more than two kinds"), "{errs:?}");
    }

    #[test]
    fn a_plans_own_values_are_recorded_once_and_put_back() {
        let (mut f, mut rec) = (Fake::new(), Record::new());
        assert_eq!(run(&mut f, json!({"cpu_turbo": false, "cpu_p_max_mhz": 4500, "cpu_e_max_mhz": 3000}), 2, &mut rec), Vec::<String>::new());
        assert_eq!(f.get("balanced"), [[0, 0], [3000, 3000], [4500, 4500]]);
        assert_eq!(Value::Object(rec.clone()), json!({"balanced": {"boost": [2, 2], "fmax": [0, 0], "fmax1": [0, 0]}}));
        // a second apply with other numbers keeps the first record, not Cinder's own earlier values
        assert!(run(&mut f, json!({"cpu_turbo": false, "cpu_p_max_mhz": 4200, "cpu_e_max_mhz": 3000}), 2, &mut rec).is_empty());
        assert_eq!((f.get("balanced")[2], rec["balanced"]["fmax1"].clone()), ([4200, 4200], json!([0, 0])));
        // the user switches plan: that plan's own values are recorded separately
        f.active = "saver";
        assert!(run(&mut f, json!({"cpu_turbo": true, "cpu_p_max_mhz": 4200}), 2, &mut rec).is_empty());
        assert_eq!(f.get("saver"), [[2, 2], [0, 2400], [4200, 4200]], "boost on where the plan had it off is Windows' default mode");
        assert_eq!(rec["saver"], json!({"boost": [0, 0], "fmax1": [0, 0]}));
        // the E-core limit left the tune: it goes back on the plan that isn't in use too
        assert_eq!(f.get("balanced")[1], [0, 0]);
        assert_eq!(rec["balanced"], json!({"boost": [2, 2], "fmax1": [0, 0]}));
        // stock: every plan Cinder touched is as it was, and the record is gone
        assert!(run(&mut f, json!({}), 2, &mut rec).is_empty());
        assert_eq!((f.get("balanced"), f.get("saver")), (Fake::new().get("balanced"), Fake::new().get("saver")));
        assert!(rec.is_empty());
        assert_eq!(f.commits, 4);
        assert!(run(&mut f, json!({}), 2, &mut rec).is_empty());
        assert_eq!(f.commits, 4, "nothing to change: Windows isn't asked to re-read the plan");
        // stock on a PC Cinder never changed writes nothing
        let mut clean = Fake::new();
        clean.refuse = vec![0, 1, 2];
        assert!(run(&mut clean, json!({}), 2, &mut Record::new()).is_empty());
    }

    #[test]
    fn refused_missing_and_ignored_settings_are_reported() {
        let (mut f, mut rec) = (Fake::new(), Record::new());
        f.refuse = vec![BOOST];
        f.stuck = vec![FMAX1];
        f.values.remove(&("balanced".to_string(), FMAX));
        let errs = run(&mut f, json!({"cpu_turbo": false, "cpu_p_max_mhz": 4500, "cpu_e_max_mhz": 3000}), 2, &mut rec);
        assert_eq!(errs, vec!["boost: Windows refused the change", "E-core max clock: this PC's Windows doesn't have the setting", "P-core max clock: Windows kept its own value"]);
        assert_eq!(f.read("balanced", BOOST), Some([2, 2]));
        // the note of the plan's own values can't be written: nothing is changed
        let (mut f, mut rec) = (Fake::new(), Record::new());
        let errs = apply(&mut f, &obj(json!({"cpu_turbo": false})), 1, &mut rec, &mut |_| Err("disk full".into()));
        assert!(errs.len() == 1 && errs[0].contains("nothing was changed"), "{errs:?}");
        assert_eq!((f.get("balanced"), f.commits), (Fake::new().get("balanced"), 0));
        // no active plan to be had
        f.active = "";
        assert_eq!(run(&mut f, json!({"cpu_turbo": false}), 1, &mut rec), vec!["no plan"]);
        // a damaged or hostile record never panics and never writes a value Windows can't hold
        let mut f = Fake::new();
        let mut rec: Record = obj(json!({"balanced": {"boost": [9000, 2], "fmax": "x", "fmax1": [4000]}, "gone": {"boost": [1, 1]}, "saver": 7}));
        assert!(run(&mut f, json!({}), 2, &mut rec).is_empty());
        assert_eq!(f.get("balanced"), Fake::new().get("balanced"));
        // ...and applying over it starts the record again from what the plan has
        let mut rec: Record = obj(json!({"balanced": 7}));
        assert!(run(&mut f, json!({"cpu_turbo": false}), 1, &mut rec).is_empty());
        assert_eq!(rec["balanced"], json!({"boost": [2, 2]}));
    }

    #[test]
    fn a_damaged_note_still_puts_boost_and_clocks_back() {
        // Cinder's own limits on the plan, and the note of what was there before empty, zero-filled or not a record
        for bad in ["", "\0\0\0\0", "[1]", "{\"balanced\": {\"boo"] {
            let mut f = Fake::new();
            run(&mut f, json!({"cpu_turbo": false, "cpu_p_max_mhz": 4500, "cpu_e_max_mhz": 3000}), 2, &mut Record::new());
            let mut rec = record(Ok(bad.into()), &f).unwrap();
            assert!(run(&mut f, json!({}), 2, &mut rec).is_empty() && rec.is_empty());
            assert_eq!(f.get("balanced"), Fake::new().get("balanced"), "{bad:?}");
        }
        // Applied again instead: Cinder's own values don't become the plan's
        let mut f = Fake::new();
        run(&mut f, json!({"cpu_turbo": false}), 2, &mut Record::new());
        let mut rec = record(Ok(Vec::new()), &f).unwrap();
        run(&mut f, json!({"cpu_turbo": false}), 2, &mut rec);
        assert_eq!(rec["balanced"], json!({"boost": [2, 2]}));
        // what Cinder never writes is the plan's own and stays: another boost mode, a ceiling on battery only
        let mut f = Fake::new();
        f.values.insert(("balanced".into(), BOOST), [3, 4]);
        f.values.insert(("balanced".into(), FMAX), [0, 2400]);
        assert!(record(Ok(Vec::new()), &f).unwrap().is_empty());
        // no note, and a good one, are as before; one that can't be opened changes nothing
        assert!(record(Err(std::io::ErrorKind::NotFound.into()), &f).unwrap().is_empty());
        assert_eq!(record(Ok(br#"{"saver": {"boost": [0, 0]}}"#.to_vec()), &f).unwrap()["saver"], json!({"boost": [0, 0]}));
        assert!(record(Err(std::io::ErrorKind::PermissionDenied.into()), &f).unwrap_err().contains("nothing was changed"));
    }

    /// One RelationProcessorCore record: a core of `class` whose logical processors are `mask` in `group`.
    fn core(class: u8, group: u16, mask: u64) -> Vec<u8> {
        let mut r = vec![0u8; 48];
        r[4] = 48;
        r[9] = class;
        r[30] = 1;
        r[32..40].copy_from_slice(&mask.to_le_bytes());
        r[40..42].copy_from_slice(&group.to_le_bytes());
        r
    }

    #[test]
    fn efficiency_classes_tell_p_cores_from_e_cores() {
        // two P-cores with two threads each, then two E-cores, listed out of order
        let mut buf = [core(0, 0, 0b10_0000), core(1, 0, 0b0011), core(0, 0, 0b01_0000), core(1, 0, 0b1100)].concat();
        let mut other = core(1, 0, 0xff); // another kind of record (a package) is skipped
        other[0] = 3;
        buf.extend(other);
        assert_eq!(efficiency_classes(&buf), vec![1, 1, 1, 1, 0, 0]);
        assert_eq!(core_kinds(&efficiency_classes(&buf)), vec![1, 1, 1, 1, 2, 2]);
        // a second processor group sorts after the first
        assert_eq!(efficiency_classes(&[core(0, 1, 1), core(1, 0, 1)].concat()), vec![1, 0]);
        // every core alike: not a hybrid; three kinds: only the fastest is P
        assert_eq!(core_kinds(&[0, 0, 0, 0]), vec![0, 0, 0, 0]);
        assert_eq!(core_kinds(&[0, 1, 2, 2]), vec![2, 2, 1, 1]);
        assert_eq!((kinds_of(&[]), kinds_of(&[0, 0]), kinds_of(&[1, 0, 1]), kinds_of(&[0, 1, 2])), (1, 1, 2, 3));
        // cut short, zero-sized, oversized or claiming more masks than it holds: no panic, no invented cores
        let good = core(1, 0, 0b11);
        for cut in 0..good.len() {
            assert_eq!(efficiency_classes(&good[..cut]), Vec::<u8>::new(), "{cut} bytes");
        }
        let (mut zero, mut huge, mut masks) = (good.clone(), good.clone(), good.clone());
        zero[4] = 0;
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        masks[30..32].copy_from_slice(&u16::MAX.to_le_bytes());
        assert_eq!((efficiency_classes(&zero), efficiency_classes(&huge), efficiency_classes(&masks)), (vec![], vec![], vec![1, 1]));
    }

    #[test]
    fn the_plans_values_become_what_the_processor_tab_shows() {
        let hybrid = state_from([Some([2, 0]), Some([3000, 3000]), Some([0, 0])], &[1, 1, 1, 1, 0, 0]);
        assert_eq!((hybrid.turbo, hybrid.open_top, hybrid.groups.len()), (Some(true), true, 2));
        assert_eq!((hybrid.groups[0].cpus.clone(), hybrid.groups[0].max, hybrid.groups[0].range), (vec![0, 1, 2, 3], None, CLOCK));
        assert_eq!((hybrid.groups[1].cpus.clone(), hybrid.groups[1].max), (vec![4, 5], Some(3000)));
        assert_eq!((hybrid.pl1_uw, hybrid.tdp_w, hybrid.epps.len()), (None, None, 0), "nothing Windows doesn't offer");
        let plain = state_from([Some([0, 0]), Some([4200, 4200]), None], &[0; 8]);
        assert_eq!((plain.turbo, plain.groups.len(), plain.groups[0].max, plain.groups[0].cpus.len()), (Some(false), 1, Some(4200), 8));
        // settings this Windows doesn't have stay unknown rather than "off"; three kinds of core get no clock range
        let bare = state_from([None; 3], &[0, 1, 2]);
        assert_eq!((bare.turbo, bare.groups.len(), bare.groups[0].range), (None, 1, (0, 0)));
    }
}
