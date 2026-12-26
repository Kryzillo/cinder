//! NVIDIA's management library (NVML), loaded at runtime from the driver: libnvidia-ml.so.1 on Linux, nvml.dll on
//! Windows. Without an NVIDIA driver nothing loads and nothing changes. Prototypes follow nvml.h; every call checks
//! its return code, and a function the driver lacks is simply skipped.

use std::ffi::{c_char, c_int, c_uint, c_ulonglong, c_void};

type Ret = c_int;
const OK: Ret = 0;

/// An NVML device handle. NVML is thread-safe and the handle stays valid until shutdown.
#[derive(Clone, Copy)]
pub struct Device(*mut c_void);
unsafe impl Send for Device {}

#[repr(C)]
#[derive(Default)]
struct Util {
    gpu: c_uint,
    memory: c_uint,
}

#[repr(C)]
#[derive(Default)]
struct Memory {
    total: c_ulonglong,
    free: c_ulonglong,
    used: c_ulonglong,
}

/// nvmlPciInfo_t (v3), padded: a driver that writes a bigger struct still stays inside it.
#[repr(C)]
struct PciInfo {
    bus_id_legacy: [c_char; 16],
    domain: c_uint,
    bus: c_uint,
    device: c_uint,
    pci_device_id: c_uint,
    pci_subsystem_id: c_uint,
    bus_id: [c_char; 32],
    _spare: [u8; 64],
}

macro_rules! fns {
    ($($name:ident: fn($($arg:ty),*);)*) => {
        #[allow(non_snake_case)]
        #[derive(Default)]
        struct Fns { $($name: Option<unsafe extern "C" fn($($arg),*) -> Ret>,)* }
        impl Fns {
            fn load(lib: &libloading::Library) -> Fns {
                // SAFETY: each symbol is cast to its nvml.h prototype
                unsafe { Fns { $($name: lib.get::<unsafe extern "C" fn($($arg),*) -> Ret>(concat!(stringify!($name), "\0").as_bytes()).ok().map(|s| *s),)* } }
            }
        }
    };
}

fns! {
    nvmlInit_v2: fn();
    nvmlShutdown: fn();
    nvmlSystemGetDriverVersion: fn(*mut c_char, c_uint);
    nvmlDeviceGetCount_v2: fn(*mut c_uint);
    nvmlDeviceGetHandleByIndex_v2: fn(c_uint, *mut *mut c_void);
    nvmlDeviceGetPciInfo_v3: fn(*mut c_void, *mut PciInfo);
    nvmlDeviceGetName: fn(*mut c_void, *mut c_char, c_uint);
    nvmlDeviceGetTemperature: fn(*mut c_void, c_int, *mut c_uint);
    nvmlDeviceGetPowerUsage: fn(*mut c_void, *mut c_uint);
    nvmlDeviceGetEnforcedPowerLimit: fn(*mut c_void, *mut c_uint);
    nvmlDeviceGetPowerManagementLimit: fn(*mut c_void, *mut c_uint);
    nvmlDeviceGetPowerManagementLimitConstraints: fn(*mut c_void, *mut c_uint, *mut c_uint);
    nvmlDeviceGetPowerManagementDefaultLimit: fn(*mut c_void, *mut c_uint);
    nvmlDeviceSetPowerManagementLimit: fn(*mut c_void, c_uint);
    nvmlDeviceGetUtilizationRates: fn(*mut c_void, *mut Util);
    nvmlDeviceGetClockInfo: fn(*mut c_void, c_int, *mut c_uint);
    nvmlDeviceGetFanSpeed: fn(*mut c_void, *mut c_uint);
    nvmlDeviceGetNumFans: fn(*mut c_void, *mut c_uint);
    nvmlDeviceGetMinMaxFanSpeed: fn(*mut c_void, *mut c_uint, *mut c_uint);
    nvmlDeviceSetFanSpeed_v2: fn(*mut c_void, c_uint, c_uint);
    nvmlDeviceSetDefaultFanSpeed_v2: fn(*mut c_void, c_uint);
    nvmlDeviceGetMemoryInfo: fn(*mut c_void, *mut Memory);
    nvmlDeviceGetCurrentClocksEventReasons: fn(*mut c_void, *mut c_ulonglong);
    nvmlDeviceGetCurrentClocksThrottleReasons: fn(*mut c_void, *mut c_ulonglong);
    nvmlDeviceGetGpcClkVfOffset: fn(*mut c_void, *mut c_int);
    nvmlDeviceSetGpcClkVfOffset: fn(*mut c_void, c_int);
    nvmlDeviceGetGpcClkMinMaxVfOffset: fn(*mut c_void, *mut c_int, *mut c_int);
    nvmlDeviceGetMemClkVfOffset: fn(*mut c_void, *mut c_int);
    nvmlDeviceSetMemClkVfOffset: fn(*mut c_void, c_int);
    nvmlDeviceGetMemClkMinMaxVfOffset: fn(*mut c_void, *mut c_int, *mut c_int);
}

pub struct Nvml {
    f: Fns,
    /// None in tests, which call their own functions.
    _lib: Option<libloading::Library>,
}

/// What a clock reading is of.
pub const GRAPHICS: c_int = 0;
pub const MEM: c_int = 2;

impl Nvml {
    /// The driver's library, initialised; None without an NVIDIA driver.
    pub fn load() -> Option<Nvml> {
        let lib = driver_lib()?;
        let f = Fns::load(&lib);
        let nv = Nvml { f, _lib: Some(lib) };
        (nv.call(nv.f.nvmlInit_v2, |f| unsafe { f() })).then_some(nv)
    }

    fn call<F: Copy>(&self, f: Option<F>, run: impl FnOnce(F) -> Ret) -> bool {
        f.is_some_and(|f| run(f) == OK)
    }

    fn uint(&self, f: Option<unsafe extern "C" fn(*mut c_void, *mut c_uint) -> Ret>, d: Device) -> Option<u32> {
        let mut v: c_uint = 0;
        self.call(f, |f| unsafe { f(d.0, &mut v) }).then_some(v)
    }

    fn text(&self, run: impl FnOnce(*mut c_char, c_uint) -> Ret) -> Option<String> {
        let mut buf = [0 as c_char; 128];
        if run(buf.as_mut_ptr(), buf.len() as c_uint - 1) != OK {
            return None;
        }
        let bytes: Vec<u8> = buf.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        Some(String::from_utf8_lossy(&bytes).trim().to_string())
    }

    pub fn driver_version(&self) -> String {
        let Some(f) = self.f.nvmlSystemGetDriverVersion else { return String::new() };
        self.text(|b, n| unsafe { f(b, n) }).unwrap_or_default()
    }

    /// Every GPU with its PCI address in Linux's form ("0000:01:00.0") and its bus number.
    pub fn devices(&self) -> Vec<(Device, String, u32)> {
        let mut n: c_uint = 0;
        if !self.call(self.f.nvmlDeviceGetCount_v2, |f| unsafe { f(&mut n) }) {
            return Vec::new();
        }
        (0..n.min(64))
            .filter_map(|i| {
                let mut h = std::ptr::null_mut();
                if !self.call(self.f.nvmlDeviceGetHandleByIndex_v2, |f| unsafe { f(i, &mut h) }) {
                    return None;
                }
                // SAFETY: plain C struct of integers and char arrays; all-zero is valid
                let mut pci: PciInfo = unsafe { std::mem::zeroed() };
                if !self.call(self.f.nvmlDeviceGetPciInfo_v3, |f| unsafe { f(h, &mut pci) }) {
                    return None;
                }
                Some((Device(h), format!("{:04x}:{:02x}:{:02x}.0", pci.domain, pci.bus, pci.device), pci.bus))
            })
            .collect()
    }

    /// Which card model this is: PCI device and subsystem ids, as "10de2684:16f31043". Two cards of one model share it.
    pub fn pci_ids(&self, d: Device) -> Option<String> {
        // SAFETY: plain C struct of integers and char arrays; all-zero is valid
        let mut pci: PciInfo = unsafe { std::mem::zeroed() };
        self.call(self.f.nvmlDeviceGetPciInfo_v3, |f| unsafe { f(d.0, &mut pci) }).then(|| format!("{:08x}:{:08x}", pci.pci_device_id, pci.pci_subsystem_id))
    }

    /// The GPU at a Linux PCI address ("0000:01:00.0").
    pub fn by_pci(&self, addr: &str) -> Option<Device> {
        self.devices().into_iter().find(|(_, a, _)| a.eq_ignore_ascii_case(addr)).map(|d| d.0)
    }

    pub fn name(&self, d: Device) -> Option<String> {
        let f = self.f.nvmlDeviceGetName?;
        self.text(|b, n| unsafe { f(d.0, b, n) })
    }

    /// Core temperature, °C (NVML has no public hotspot or memory sensor).
    pub fn temp(&self, d: Device) -> f32 {
        let mut v: c_uint = 0;
        if self.call(self.f.nvmlDeviceGetTemperature, |f| unsafe { f(d.0, 0, &mut v) }) { v as f32 } else { f32::NAN }
    }

    pub fn power_w(&self, d: Device) -> f32 {
        self.uint(self.f.nvmlDeviceGetPowerUsage, d).map_or(f32::NAN, |mw| mw as f32 / 1000.0)
    }

    pub fn power_cap_w(&self, d: Device) -> f32 {
        self.uint(self.f.nvmlDeviceGetEnforcedPowerLimit, d).map_or(f32::NAN, |mw| mw as f32 / 1000.0)
    }

    /// GPU and memory-controller busy %.
    pub fn util(&self, d: Device) -> (f32, f32) {
        let mut u = Util::default();
        if self.call(self.f.nvmlDeviceGetUtilizationRates, |f| unsafe { f(d.0, &mut u) }) { (u.gpu as f32, u.memory as f32) } else { (f32::NAN, f32::NAN) }
    }

    pub fn clock_mhz(&self, d: Device, which: c_int) -> f32 {
        let mut v: c_uint = 0;
        if self.call(self.f.nvmlDeviceGetClockInfo, |f| unsafe { f(d.0, which, &mut v) }) { v as f32 } else { f32::NAN }
    }

    pub fn fan_pct(&self, d: Device) -> f32 {
        self.uint(self.f.nvmlDeviceGetFanSpeed, d).map_or(f32::NAN, |p| p as f32)
    }

    /// VRAM used and total, GiB.
    pub fn memory_gb(&self, d: Device) -> (f32, f32) {
        let mut m = Memory::default();
        if self.call(self.f.nvmlDeviceGetMemoryInfo, |f| unsafe { f(d.0, &mut m) }) {
            (m.used as f32 / 1073741824.0, m.total as f32 / 1073741824.0)
        } else {
            (f32::NAN, f32::NAN)
        }
    }

    /// Why clocks are held back (nvmlClocksEventReason bits); `None` when the driver doesn't say, which is not the
    /// same as nothing holding them back.
    pub fn limit_reasons(&self, d: Device) -> Option<u64> {
        let mut v: c_ulonglong = 0;
        let f = self.f.nvmlDeviceGetCurrentClocksEventReasons.or(self.f.nvmlDeviceGetCurrentClocksThrottleReasons);
        self.call(f, |f| unsafe { f(d.0, &mut v) }).then_some(v)
    }

    // ---- tuning (setters need root on Linux, an administrator on Windows) ----

    /// Power limit now, the range allowed and the default, watts.
    pub fn power_limits(&self, d: Device) -> Option<(i64, (i64, i64), i64)> {
        let (mut lo, mut hi) = (0, 0);
        if !self.call(self.f.nvmlDeviceGetPowerManagementLimitConstraints, |f| unsafe { f(d.0, &mut lo, &mut hi) }) || lo > hi || hi == 0 {
            return None;
        }
        // the limit Cinder sets, not the enforced one (Dynamic Boost and other caps can hold that lower)
        let now = self.uint(self.f.nvmlDeviceGetPowerManagementLimit, d).or_else(|| self.uint(self.f.nvmlDeviceGetEnforcedPowerLimit, d))?;
        let def = self.uint(self.f.nvmlDeviceGetPowerManagementDefaultLimit, d)?;
        let w = |mw: u32| (mw as i64 + 500) / 1000;
        // whole watts inside the driver's range: it refuses a limit even a fraction outside
        let (lo, hi) = ((lo as i64 + 999) / 1000, hi as i64 / 1000);
        // now and stock round into that range too, so an untouched limit never looks like one to change
        (lo <= hi).then(|| (w(now).clamp(lo, hi), (lo, hi), w(def).clamp(lo, hi)))
    }

    pub fn set_power_limit(&self, d: Device, watts: i64) -> Result<(), String> {
        let mw = c_uint::try_from(watts * 1000).map_err(|_| "power limit out of range".to_string())?;
        self.ok(self.call(self.f.nvmlDeviceSetPowerManagementLimit, |f| unsafe { f(d.0, mw) }), "set the power limit")
    }

    /// Core (graphics) or memory clock offset now and its range, MHz.
    pub fn offset(&self, d: Device, memory: bool) -> Option<(i64, (i64, i64))> {
        let (get, range) = if memory {
            (self.f.nvmlDeviceGetMemClkVfOffset, self.f.nvmlDeviceGetMemClkMinMaxVfOffset)
        } else {
            (self.f.nvmlDeviceGetGpcClkVfOffset, self.f.nvmlDeviceGetGpcClkMinMaxVfOffset)
        };
        let (mut now, mut lo, mut hi) = (0, 0, 0);
        let ok = self.call(get, |f| unsafe { f(d.0, &mut now) }) && self.call(range, |f| unsafe { f(d.0, &mut lo, &mut hi) });
        // some drivers hand the negative minimum back as a huge positive number: offer zero and up
        let lo = if lo > hi && hi >= 0 { 0 } else { lo };
        (ok && lo <= hi).then_some((now as i64, (lo as i64, hi as i64)))
    }

    pub fn set_offset(&self, d: Device, memory: bool, mhz: i64) -> Result<(), String> {
        let set = if memory { self.f.nvmlDeviceSetMemClkVfOffset } else { self.f.nvmlDeviceSetGpcClkVfOffset };
        let v = c_int::try_from(mhz).map_err(|_| "offset out of range".to_string())?;
        self.ok(self.call(set, |f| unsafe { f(d.0, v) }), if memory { "set the memory clock offset" } else { "set the core clock offset" })
    }

    /// The fan speed range the card accepts, %, and how many fans it has.
    pub fn fan_range(&self, d: Device) -> Option<((i64, i64), u32)> {
        let (mut lo, mut hi) = (0, 0);
        let fans = self.uint(self.f.nvmlDeviceGetNumFans, d).filter(|n| *n > 0)?;
        (self.call(self.f.nvmlDeviceGetMinMaxFanSpeed, |f| unsafe { f(d.0, &mut lo, &mut hi) }) && lo <= hi && hi <= 100).then_some(((lo as i64, hi as i64), fans))
    }

    pub fn set_fans(&self, d: Device, fans: u32, pct: i64) -> Result<(), String> {
        let ok = (0..fans).all(|i| self.call(self.f.nvmlDeviceSetFanSpeed_v2, |f| unsafe { f(d.0, i, pct.clamp(0, 100) as c_uint) }));
        self.ok(ok, "set the fan speed")
    }

    /// Hand the fans back to the card's own curve. True when every fan took it.
    #[allow(clippy::unnecessary_fold)] // `all` would stop at the first fan that refuses
    pub fn auto_fans(&self, d: Device, fans: u32) -> bool {
        // no short-circuit: every fan gets the call even after one refuses
        (0..fans).fold(true, |ok, i| self.call(self.f.nvmlDeviceSetDefaultFanSpeed_v2, |f| unsafe { f(d.0, i) }) && ok)
    }

    fn ok(&self, ok: bool, what: &str) -> Result<(), String> {
        if ok { Ok(()) } else { Err(format!("the NVIDIA driver wouldn't {what}")) }
    }
}

/// The driver's library, not started yet.
pub fn driver_lib() -> Option<libloading::Library> {
    #[cfg(windows)]
    return open_system_lib("nvml.dll").or_else(|| open_system_lib(&nvsmi(crate::nvtask::program_files()?)));
    #[cfg(not(windows))]
    ["libnvidia-ml.so.1", "libnvidia-ml.so"].iter().find_map(|n| open_system_lib(n))
}

/// Where older drivers keep nvml.dll. The background task loads it as SYSTEM, so only from the folder Windows names as
/// Program Files: on a PC with Windows on another drive, anyone may be able to write to C:\Program Files.
#[cfg(windows)]
fn nvsmi(program_files: std::path::PathBuf) -> String {
    program_files.join(r"NVIDIA Corporation\NVSMI\nvml.dll").to_string_lossy().into_owned()
}

/// A driver library from the system's own folders (System32 on Windows, never the app's folder).
pub fn open_system_lib(name: &str) -> Option<libloading::Library> {
    // SAFETY: loading a vendor driver library runs its initialisers, which is what using it means
    #[cfg(windows)]
    unsafe {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        // never the folder Cinder runs from (a portable copy may sit in Downloads next to planted DLLs)
        let flags = if name.contains('\\') { LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32 } else { LOAD_LIBRARY_SEARCH_SYSTEM32 };
        Library::load_with_flags(name, flags).ok().map(Into::into)
    }
    #[cfg(not(windows))]
    unsafe {
        libloading::Library::new(name).ok()
    }
}

impl Drop for Nvml {
    fn drop(&mut self) {
        self.call(self.f.nvmlShutdown, |f| unsafe { f() });
    }
}

#[cfg(test)]
mod tests {
    use super::super::tune::{self, NvState};
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
    fn call(what: String) -> Ret {
        CALLS.with_borrow_mut(|c| c.push(what));
        OK
    }

    unsafe extern "C" fn uint<const N: c_uint>(_: *mut c_void, v: *mut c_uint) -> Ret {
        unsafe { *v = N };
        OK
    }
    unsafe extern "C" fn int<const N: c_int>(_: *mut c_void, v: *mut c_int) -> Ret {
        unsafe { *v = N };
        OK
    }
    unsafe extern "C" fn uints<const LO: c_uint, const HI: c_uint>(_: *mut c_void, lo: *mut c_uint, hi: *mut c_uint) -> Ret {
        unsafe { (*lo, *hi) = (LO, HI) };
        OK
    }
    unsafe extern "C" fn ints<const LO: c_int, const HI: c_int>(_: *mut c_void, lo: *mut c_int, hi: *mut c_int) -> Ret {
        unsafe { (*lo, *hi) = (LO, HI) };
        OK
    }
    unsafe extern "C" fn count(n: *mut c_uint) -> Ret {
        unsafe { *n = 2 };
        OK
    }
    unsafe extern "C" fn handle(i: c_uint, d: *mut *mut c_void) -> Ret {
        unsafe { *d = (i as usize + 1) as *mut c_void };
        OK
    }
    /// Fills the struct at nvml.h's offsets: two cards of one model, on buses 1 and 2.
    unsafe extern "C" fn pci(d: *mut c_void, p: *mut PciInfo) -> Ret {
        for (at, v) in [(16, 0), (20, d as usize as u32), (24, 0), (28, 0x10de_2684), (32, 0x16f3_1043)] {
            unsafe { p.cast::<u8>().add(at).cast::<u32>().write(v) };
        }
        OK
    }
    unsafe extern "C" fn no_temp(_: *mut c_void, _: c_int, _: *mut c_uint) -> Ret {
        15 // NVML_ERROR_GPU_IS_LOST
    }
    unsafe extern "C" fn set_power(_: *mut c_void, mw: c_uint) -> Ret {
        call(format!("power {mw} mW"))
    }
    unsafe extern "C" fn set_core(_: *mut c_void, mhz: c_int) -> Ret {
        call(format!("core {mhz}"))
    }
    unsafe extern "C" fn set_mem(_: *mut c_void, mhz: c_int) -> Ret {
        call(format!("memory {mhz}"))
    }
    unsafe extern "C" fn set_fan(_: *mut c_void, fan: c_uint, pct: c_uint) -> Ret {
        call(format!("fan {fan} at {pct}"))
    }
    /// The first fan refuses.
    unsafe extern "C" fn auto_fan(_: *mut c_void, fan: c_uint) -> Ret {
        call(format!("fan {fan} back"));
        if fan == 0 { 3 } else { OK }
    }

    /// A driver with a card that takes 100.5 to 450.499 W and has two fans.
    fn driver() -> Nvml {
        CALLS.take();
        let f = Fns {
            nvmlDeviceGetCount_v2: Some(count),
            nvmlDeviceGetHandleByIndex_v2: Some(handle),
            nvmlDeviceGetPciInfo_v3: Some(pci),
            nvmlDeviceGetTemperature: Some(no_temp),
            nvmlDeviceGetPowerManagementLimit: Some(uint::<320_000>),
            nvmlDeviceGetPowerManagementLimitConstraints: Some(uints::<100_500, 450_499>),
            nvmlDeviceGetPowerManagementDefaultLimit: Some(uint::<320_000>),
            nvmlDeviceSetPowerManagementLimit: Some(set_power),
            nvmlDeviceGetNumFans: Some(uint::<2>),
            nvmlDeviceGetMinMaxFanSpeed: Some(uints::<30, 100>),
            nvmlDeviceSetFanSpeed_v2: Some(set_fan),
            nvmlDeviceSetDefaultFanSpeed_v2: Some(auto_fan),
            nvmlDeviceGetGpcClkVfOffset: Some(int::<0>),
            nvmlDeviceSetGpcClkVfOffset: Some(set_core),
            nvmlDeviceGetGpcClkMinMaxVfOffset: Some(ints::<-1000, 1000>),
            nvmlDeviceGetMemClkVfOffset: Some(int::<0>),
            nvmlDeviceSetMemClkVfOffset: Some(set_mem),
            // a negative minimum some drivers hand back as a huge number
            nvmlDeviceGetMemClkMinMaxVfOffset: Some(ints::<4_294_966, 3000>),
            ..Default::default()
        };
        Nvml { f, _lib: None }
    }

    #[test]
    fn the_card_at_an_address_is_the_one_tuned() {
        let nv = driver();
        assert_eq!(nv.devices().into_iter().map(|d| (d.1, d.2)).collect::<Vec<_>>(), [("0000:01:00.0".to_string(), 1), ("0000:02:00.0".to_string(), 2)]);
        let d = nv.by_pci("0000:02:00.0").unwrap();
        assert_eq!((d.0 as usize, nv.pci_ids(d).unwrap()), (2, "10de2684:16f31043".to_string()));
        assert!(nv.by_pci("0000:03:00.0").is_none());
    }

    #[test]
    fn limits_and_offsets_reach_the_driver_in_its_own_units() {
        let nv = driver();
        let d = nv.by_pci("0000:01:00.0").unwrap();
        // whole watts inside the driver's range, set in milliwatts
        assert_eq!(nv.power_limits(d), Some((320, (101, 450), 320)));
        assert_eq!((nv.set_power_limit(d, 300), nv.set_power_limit(d, -5).is_err()), (Ok(()), true));
        assert_eq!(CALLS.take(), ["power 300000 mW"]);
        assert_eq!((nv.offset(d, false), nv.offset(d, true)), (Some((0, (-1000, 1000))), Some((0, (0, 3000)))));
        // only what differs from the card is set
        let cfg = |v: serde_json::Value| serde_json::from_value::<tune::Cfg>(v).unwrap();
        assert_eq!(tune::nv_apply(&nv, d, &cfg(serde_json::json!({"nv_mem_offset_mhz": 500}))), Vec::<String>::new());
        assert_eq!(CALLS.take(), ["memory 500"]);
        assert_eq!(tune::nv_apply(&nv, d, &cfg(serde_json::json!({"nv_power_w": 900, "nv_core_offset_mhz": -150}))), Vec::<String>::new());
        assert_eq!(CALLS.take(), ["power 450000 mW", "core -150"]);
        // a driver without the call says so
        let old = Nvml { f: Fns::default(), _lib: None };
        assert!(old.set_offset(d, false, 10).is_err() && old.power_limits(d).is_none() && old.temp(d).is_nan());
    }

    #[test]
    fn fans_go_flat_out_without_a_temperature_and_all_go_back() {
        let nv = driver();
        let d = nv.by_pci("0000:01:00.0").unwrap();
        let st: NvState = tune::nv_state(&nv, d, "");
        assert_eq!((st.fan_range, st.fans), (Some((30, 100)), 2));
        assert_eq!(tune::nv_fan_step(&nv, d, &[[40, 30], [80, 70]], &st, Some(40)), Ok(Some(100)));
        assert_eq!(CALLS.take(), ["fan 0 at 100", "fan 1 at 100"]);
        assert!(!nv.auto_fans(d, st.fans), "one refused");
        assert_eq!(CALLS.take(), ["fan 0 back", "fan 1 back"]);
    }

    #[cfg(windows)]
    #[test]
    fn nvml_comes_from_the_folder_windows_names() {
        assert_eq!(nvsmi(r"D:\Program Files".into()), r"D:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll");
        let real = crate::nvtask::program_files().unwrap();
        assert!(real.is_absolute() && real.is_dir(), "{real:?}");
    }
}
