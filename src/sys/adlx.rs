//! AMD graphics tuning on Windows through ADLX, the library AMD's driver installs (amdadlx64.dll). Experimental:
//! only used once the user turns it on in Settings, and by the self-test (read-only). The Display page also asks
//! it, read-only, whether FreeSync is supported and switched on for each monitor (`freesync`; not in safe mode).
//!
//! ADLX is a C interface of objects with function tables. The tables below follow ADLX SDK v2.0's C headers
//! (SDK/Include/ISystem.h, IGPUTuning.h, IGPUManual*.h, IDisplays.h, IDisplaySettings.h) and AMD's own Rust declarations (Samples/rust/amd-adlx,
//! MIT); tools/check_adlx_vtables.py compares their slot order with the headers. A slot Cinder doesn't call is a
//! `usize`, which keeps every later slot at its offset. A wrong slot would call the wrong driver function, so
//! re-run that check after touching a table.

// table fields keep ADLX's own names so tools/check_adlx_vtables.py can compare them; unused slots are placeholders
#![allow(non_snake_case, dead_code)]

use crate::tune::{self, Cfg, State};
use serde_json::{Value, json};
use std::ffi::{CStr, c_char, c_void};
use std::ptr::null_mut;
use std::sync::{Mutex, OnceLock};

type Res = i32;
/// ADLX_OK, ADLX_ALREADY_ENABLED and ADLX_ALREADY_INITIALIZED.
fn ok(r: Res) -> bool {
    (0..=2).contains(&r)
}

fn res_name(r: Res) -> String {
    let what = match r {
        3 => "failed",
        4 => "value refused",
        5 => "driver too old",
        12 => "not supported",
        13 => "busy",
        14 | 15 => "GPU busy",
        16 => "timed out",
        18 => "needs AMD's defaults first",
        _ => "error",
    };
    format!("{what}, code {r}")
}

/// ADLX_MAKE_FULL_VER(2, 0, 0, 125): the SDK these tables were checked against.
const ADLX_VERSION: u64 = (2 << 48) | 125;

#[repr(C)]
struct Obj<V> {
    v: *const V,
}

/// The first three slots of every interface except the system one (IADLXInterface).
#[repr(C)]
struct Base {
    Acquire: usize,
    Release: unsafe extern "system" fn(*mut c_void) -> i32,
    QueryInterface: unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> Res,
}

/// An interface pointer that's released when dropped.
struct Com<V>(*mut Obj<V>);

impl<V> Drop for Com<V> {
    fn drop(&mut self) {
        // SAFETY: every table that's wrapped starts with Base, and the pointer came from ADLX non-null
        unsafe { ((*((*self.0).v as *const Base)).Release)(self.0.cast()) };
    }
}

impl<V> Com<V> {
    fn new(p: *mut Obj<V>) -> Option<Self> {
        (!p.is_null()).then_some(Com(p))
    }
    /// The function table.
    fn t(&self) -> &V {
        // SAFETY: a live ADLX object's table
        unsafe { &*(*self.0).v }
    }
}

type Ifc = Obj<Base>;

/// IADLXInterface::QueryInterface for the named interface.
unsafe fn query<V>(i: &Com<Base>, iid: &str) -> Option<Com<V>> {
    let id: Vec<u16> = iid.encode_utf16().chain(Some(0)).collect();
    let mut out = null_mut();
    let r = unsafe { (i.t().QueryInterface)(i.0.cast(), id.as_ptr(), &mut out) };
    if ok(r) { Com::new(out.cast()) } else { None }
}

#[repr(C)]
struct SystemVtbl {
    GetHybridGraphicsType: usize,
    GetGPUs: unsafe extern "system" fn(*mut System, *mut *mut GpuList) -> Res,
    QueryInterface: usize,
    GetDisplaysServices: unsafe extern "system" fn(*mut System, *mut *mut DisplayServices) -> Res,
    GetDesktopsServices: usize,
    GetGPUsChangedHandling: usize,
    EnableLog: usize,
    Get3DSettingsServices: usize,
    GetGPUTuningServices: unsafe extern "system" fn(*mut System, *mut *mut Services) -> Res,
}
type System = Obj<SystemVtbl>;

#[repr(C)]
struct GpuListVtbl {
    b: Base,
    Size: usize,
    Empty: usize,
    Begin: unsafe extern "system" fn(*mut GpuList) -> u32,
    End: unsafe extern "system" fn(*mut GpuList) -> u32,
    At: usize,
    Clear: usize,
    Remove_Back: usize,
    Add_Back: usize,
    At_GPUList: unsafe extern "system" fn(*mut GpuList, u32, *mut *mut Gpu) -> Res,
}
type GpuList = Obj<GpuListVtbl>;

#[repr(C)]
struct GpuVtbl {
    b: Base,
    VendorId: usize,
    ASICFamilyType: usize,
    Type: unsafe extern "system" fn(*mut Gpu, *mut i32) -> Res,
    IsExternal: usize,
    Name: unsafe extern "system" fn(*mut Gpu, *mut *const c_char) -> Res,
}
type Gpu = Obj<GpuVtbl>;
const GPUTYPE_DISCRETE: i32 = 2;

type Supported = unsafe extern "system" fn(*mut Services, *mut Gpu, *mut u8) -> Res;
type GetIfc = unsafe extern "system" fn(*mut Services, *mut Gpu, *mut *mut Ifc) -> Res;

#[repr(C)]
struct ServicesVtbl {
    b: Base,
    GetGPUTuningChangedHandling: usize,
    IsAtFactory: usize,
    ResetToFactory: unsafe extern "system" fn(*mut Services, *mut Gpu) -> Res,
    IsSupportedAutoTuning: usize,
    IsSupportedPresetTuning: usize,
    IsSupportedManualGFXTuning: Supported,
    IsSupportedManualVRAMTuning: Supported,
    IsSupportedManualFanTuning: Supported,
    IsSupportedManualPowerTuning: Supported,
    GetAutoTuning: usize,
    GetPresetTuning: usize,
    GetManualGFXTuning: GetIfc,
    GetManualVRAMTuning: GetIfc,
    GetManualFanTuning: GetIfc,
    GetManualPowerTuning: GetIfc,
}
type Services = Obj<ServicesVtbl>;

/// ADLX_IntRange
#[repr(C)]
#[derive(Default)]
struct IntRange {
    min: i32,
    max: i32,
    step: i32,
}
type GetRange<T> = unsafe extern "system" fn(*mut T, *mut IntRange) -> Res;
type GetInt<T> = unsafe extern "system" fn(*mut T, *mut i32) -> Res;
type SetInt<T> = unsafe extern "system" fn(*mut T, i32) -> Res;

/// RX 5000 and later. From RX 9000 on, the max clock and voltage are offsets from the card's base values.
#[repr(C)]
struct Gfx2Vtbl {
    b: Base,
    GetGPUMinFrequencyRange: GetRange<Gfx2>,
    GetGPUMinFrequency: GetInt<Gfx2>,
    SetGPUMinFrequency: SetInt<Gfx2>,
    GetGPUMaxFrequencyRange: GetRange<Gfx2>,
    GetGPUMaxFrequency: GetInt<Gfx2>,
    SetGPUMaxFrequency: SetInt<Gfx2>,
    GetGPUVoltageRange: GetRange<Gfx2>,
    GetGPUVoltage: GetInt<Gfx2>,
    SetGPUVoltage: SetInt<Gfx2>,
}
type Gfx2 = Obj<Gfx2Vtbl>;

#[repr(C)]
struct Vram2Vtbl {
    b: Base,
    IsSupportedMemoryTiming: usize,
    GetSupportedMemoryTimingDescriptionList: usize,
    GetMemoryTimingDescription: usize,
    SetMemoryTimingDescription: usize,
    GetMaxVRAMFrequencyRange: GetRange<Vram2>,
    GetMaxVRAMFrequency: GetInt<Vram2>,
    SetMaxVRAMFrequency: SetInt<Vram2>,
}
type Vram2 = Obj<Vram2Vtbl>;

/// Power limit in percent of the card's stock limit.
#[repr(C)]
struct PowerVtbl {
    b: Base,
    GetPowerLimitRange: GetRange<Power>,
    GetPowerLimit: GetInt<Power>,
    SetPowerLimit: SetInt<Power>,
}
type Power = Obj<PowerVtbl>;

#[repr(C)]
struct FanVtbl {
    b: Base,
    GetFanTuningRanges: unsafe extern "system" fn(*mut Fan, *mut IntRange, *mut IntRange) -> Res,
    GetFanTuningStates: unsafe extern "system" fn(*mut Fan, *mut *mut FanStates) -> Res,
    GetEmptyFanTuningStates: unsafe extern "system" fn(*mut Fan, *mut *mut FanStates) -> Res,
    IsValidFanTuningStates: unsafe extern "system" fn(*mut Fan, *mut FanStates, *mut i32) -> Res,
    SetFanTuningStates: unsafe extern "system" fn(*mut Fan, *mut FanStates) -> Res,
    IsSupportedZeroRPM: unsafe extern "system" fn(*mut Fan, *mut u8) -> Res,
    GetZeroRPMState: unsafe extern "system" fn(*mut Fan, *mut u8) -> Res,
    SetZeroRPMState: unsafe extern "system" fn(*mut Fan, u8) -> Res,
}
type Fan = Obj<FanVtbl>;

#[repr(C)]
struct FanStatesVtbl {
    b: Base,
    Size: usize,
    Empty: usize,
    Begin: unsafe extern "system" fn(*mut FanStates) -> u32,
    End: unsafe extern "system" fn(*mut FanStates) -> u32,
    At: usize,
    Clear: usize,
    Remove_Back: usize,
    Add_Back: usize,
    At_ManualFanTuningStateList: unsafe extern "system" fn(*mut FanStates, u32, *mut *mut FanState) -> Res,
}
type FanStates = Obj<FanStatesVtbl>;

#[repr(C)]
struct FanStateVtbl {
    b: Base,
    GetFanSpeed: GetInt<FanState>,
    SetFanSpeed: SetInt<FanState>,
    GetTemperature: GetInt<FanState>,
    SetTemperature: SetInt<FanState>,
}
type FanState = Obj<FanStateVtbl>;

// The Display page's read of FreeSync: the display services, their list of monitors, and each monitor's FreeSync
// interface. Only its two "is it" questions are declared; SetEnabled, the slot after them, is never called.

#[repr(C)]
struct DisplayServicesVtbl {
    b: Base,
    GetNumberOfDisplays: usize,
    GetDisplays: unsafe extern "system" fn(*mut DisplayServices, *mut *mut DisplayList) -> Res,
    Get3DLUT: usize,
    GetGamut: usize,
    GetGamma: usize,
    GetDisplayChangedHandling: usize,
    GetFreeSync: unsafe extern "system" fn(*mut DisplayServices, *mut Display, *mut *mut FreeSync) -> Res,
}
type DisplayServices = Obj<DisplayServicesVtbl>;

#[repr(C)]
struct DisplayListVtbl {
    b: Base,
    Size: usize,
    Empty: usize,
    Begin: unsafe extern "system" fn(*mut DisplayList) -> u32,
    End: unsafe extern "system" fn(*mut DisplayList) -> u32,
    At: usize,
    Clear: usize,
    Remove_Back: usize,
    Add_Back: usize,
    At_DisplayList: unsafe extern "system" fn(*mut DisplayList, u32, *mut *mut Display) -> Res,
}
type DisplayList = Obj<DisplayListVtbl>;

#[repr(C)]
struct DisplayVtbl {
    b: Base,
    ManufacturerID: usize,
    DisplayType: usize,
    ConnectorType: usize,
    Name: unsafe extern "system" fn(*mut Display, *mut *const c_char) -> Res,
}
type Display = Obj<DisplayVtbl>;

#[repr(C)]
struct FreeSyncVtbl {
    b: Base,
    IsSupported: unsafe extern "system" fn(*mut FreeSync, *mut u8) -> Res,
    IsEnabled: unsafe extern "system" fn(*mut FreeSync, *mut u8) -> Res,
}
type FreeSync = Obj<FreeSyncVtbl>;

/// ADLX with the graphics card it tunes. Lives until Cinder exits (ADLX is never terminated).
struct Lib {
    svc: Com<ServicesVtbl>,
    gpu: Com<GpuVtbl>,
    name: String,
}

// SAFETY: only used under LIB's lock, one call at a time
unsafe impl Send for Lib {}

static LIB: Mutex<Option<Result<Lib, String>>> = Mutex::new(None);

/// Runs `f` with ADLX, starting it on first use. A failure to start is remembered for the session.
fn with<T>(f: impl FnOnce(&Lib) -> T) -> Result<T, String> {
    let mut g = LIB.lock().unwrap_or_else(|e| e.into_inner());
    match g.get_or_insert_with(|| unsafe { start() }) {
        Ok(lib) => Ok(f(lib)),
        Err(e) => Err(e.clone()),
    }
}

/// ADLX's system object (its address), loaded and started on first use and never terminated, or why not.
static SYSTEM: OnceLock<Result<usize, String>> = OnceLock::new();

fn system() -> Result<*mut System, String> {
    // SAFETY: `load` only calls ADLX's documented start-up
    SYSTEM.get_or_init(|| unsafe { load() }.map(|sys| sys as usize)).clone().map(|sys| sys as *mut System)
}

/// Each monitor AMD's driver lists: its name, whether the driver supports FreeSync on it, and whether FreeSync is
/// switched on for it (None for an answer the driver didn't give). Read-only. None without AMD's driver.
pub fn freesync() -> Option<Vec<crate::vrr::AmdDisplay>> {
    // one ADLX call at a time: tuning runs under the same lock
    let _one = LIB.lock().unwrap_or_else(|e| e.into_inner());
    let sys = system().ok()?;
    // SAFETY: every pointer comes from ADLX and is checked for null before use; each table's slots were compared
    // with AMD's headers by tools/check_adlx_vtables.py; out-pointers are to live locals
    unsafe {
        let mut svc = null_mut();
        let svc = ok(((*(*sys).v).GetDisplaysServices)(sys, &mut svc)).then(|| Com::new(svc)).flatten()?;
        let mut list = null_mut();
        let list = ok((svc.t().GetDisplays)(svc.0, &mut list)).then(|| Com::new(list)).flatten()?;
        let (lt, mut found) = (list.t(), Vec::new());
        // 64: more than any driver lists, in case the list's ends come back as nonsense
        for i in ((lt.Begin)(list.0)..(lt.End)(list.0)).take(64) {
            let mut d = null_mut();
            let Some(display) = ok((lt.At_DisplayList)(list.0, i, &mut d)).then(|| Com::new(d)).flatten() else { continue };
            let mut n: *const c_char = std::ptr::null();
            // a NUL-terminated string owned by the display object
            let name = if ok((display.t().Name)(display.0, &mut n)) && !n.is_null() { CStr::from_ptr(n).to_string_lossy().trim().to_string() } else { String::new() };
            let mut fs = null_mut();
            let fs = ok((svc.t().GetFreeSync)(svc.0, display.0, &mut fs)).then(|| Com::new(fs)).flatten();
            let ask = |f: fn(&FreeSyncVtbl) -> unsafe extern "system" fn(*mut FreeSync, *mut u8) -> Res| {
                let (fs, mut yes) = (fs.as_ref()?, 0u8);
                ok(f(fs.t())(fs.0, &mut yes)).then_some(yes != 0)
            };
            found.push((name, ask(|t| t.IsSupported), ask(|t| t.IsEnabled)));
        }
        Some(found)
    }
}

unsafe fn load() -> Result<*mut System, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    let name: Vec<u16> = "amdadlx64.dll".encode_utf16().chain(Some(0)).collect();
    // System32 only (system_dlls_only); the AMD driver installs it there
    let dll = unsafe { LoadLibraryW(name.as_ptr()) };
    if dll.is_null() {
        return Err("AMD's tuning library isn't installed. It comes with the AMD Software: Adrenalin Edition driver.".into());
    }
    let (Some(init), Some(_)) = (unsafe { GetProcAddress(dll, c"ADLXInitialize".as_ptr().cast()) }, unsafe { GetProcAddress(dll, c"ADLXTerminate".as_ptr().cast()) }) else {
        return Err("AMD's tuning library is too old. Updating the AMD driver should fix it.".into());
    };
    // SAFETY: ADLXInitialize_Fn from ADLX.h
    let init: unsafe extern "C" fn(u64, *mut *mut System) -> Res = unsafe { std::mem::transmute(init) };
    let mut sys: *mut System = null_mut();
    let r = unsafe { init(ADLX_VERSION, &mut sys) };
    if !ok(r) || sys.is_null() {
        return Err(format!("AMD's tuning library didn't start ({}). Updating the AMD driver may help.", res_name(r)));
    }
    Ok(sys)
}

unsafe fn start() -> Result<Lib, String> {
    let sys = system()?;
    let st = unsafe { &*(*sys).v };
    let mut svc = null_mut();
    let svc = (ok(unsafe { (st.GetGPUTuningServices)(sys, &mut svc) })).then(|| Com::new(svc)).flatten().ok_or("This AMD driver doesn't offer GPU tuning to apps.")?;
    let mut list = null_mut();
    let list = (ok(unsafe { (st.GetGPUs)(sys, &mut list) })).then(|| Com::new(list)).flatten().ok_or("AMD's driver didn't list any graphics cards.")?;
    // a discrete card over integrated graphics, among those that offer any manual control
    let mut best: Option<(Com<GpuVtbl>, bool)> = None;
    let lt = list.t();
    for i in unsafe { (lt.Begin)(list.0)..(lt.End)(list.0) } {
        let mut g = null_mut();
        let Some(gpu) = (ok(unsafe { (lt.At_GPUList)(list.0, i, &mut g) })).then(|| Com::new(g)).flatten() else { continue };
        let s = svc.t();
        let any = [s.IsSupportedManualGFXTuning, s.IsSupportedManualVRAMTuning, s.IsSupportedManualFanTuning, s.IsSupportedManualPowerTuning].iter().any(|f| {
            let mut yes = 0u8;
            ok(unsafe { f(svc.0, gpu.0, &mut yes) }) && yes != 0
        });
        let mut ty = 0;
        let discrete = ok(unsafe { (gpu.t().Type)(gpu.0, &mut ty) }) && ty == GPUTYPE_DISCRETE;
        if any && best.as_ref().is_none_or(|b| discrete && !b.1) {
            best = Some((gpu, discrete));
        }
    }
    let (gpu, _) = best.ok_or("Your AMD graphics don't offer manual tuning to apps on Windows.")?;
    let mut n: *const c_char = std::ptr::null();
    let name = if ok(unsafe { (gpu.t().Name)(gpu.0, &mut n) }) && !n.is_null() {
        // SAFETY: a NUL-terminated string owned by the GPU object
        unsafe { CStr::from_ptr(n) }.to_string_lossy().trim().to_string()
    } else {
        "AMD graphics card".into()
    };
    Ok(Lib { svc, gpu, name })
}

fn range<V>(o: &Com<V>, f: GetRange<Obj<V>>) -> tune::Range {
    let mut r = IntRange::default();
    // SAFETY: an out-pointer to a live ADLX_IntRange
    (ok(unsafe { f(o.0, &mut r) }) && r.min <= r.max).then_some((r.min.into(), r.max.into()))
}

fn int<V>(o: &Com<V>, f: GetInt<Obj<V>>) -> Option<i64> {
    let mut v = 0;
    // SAFETY: an out-pointer to a live i32
    ok(unsafe { f(o.0, &mut v) }).then_some(v.into())
}

fn set<V>(errs: &mut Vec<String>, what: &str, o: &Com<V>, f: SetInt<Obj<V>>, v: i64) {
    // SAFETY: plain value; the range was checked before
    let r = unsafe { f(o.0, v as i32) };
    if !ok(r) {
        errs.push(format!("{what}: AMD's driver refused {v} ({})", res_name(r)));
    }
}

impl Lib {
    /// One manual-tuning interface, if the card offers it.
    fn ifc<V>(&self, supported: Supported, get: GetIfc, iid: &str) -> Option<Com<V>> {
        let mut yes = 0u8;
        // SAFETY: ADLX calls with this card; the plain interface is released after the query
        unsafe {
            if !ok(supported(self.svc.0, self.gpu.0, &mut yes)) || yes == 0 {
                return None;
            }
            let mut i = null_mut();
            let i = (ok(get(self.svc.0, self.gpu.0, &mut i))).then(|| Com::new(i)).flatten()?;
            query(&i, iid)
        }
    }
    // shortcut: cards that only offer AMD's older per-step interfaces (RX 500, Vega; VRAM on some) skip those
    // controls, until someone with such a card wants them
    fn gfx(&self) -> Option<Com<Gfx2Vtbl>> {
        let s = self.svc.t();
        self.ifc(s.IsSupportedManualGFXTuning, s.GetManualGFXTuning, "IADLXManualGraphicsTuning2")
    }
    fn vram(&self) -> Option<Com<Vram2Vtbl>> {
        let s = self.svc.t();
        self.ifc(s.IsSupportedManualVRAMTuning, s.GetManualVRAMTuning, "IADLXManualVRAMTuning2")
    }
    fn power(&self) -> Option<Com<PowerVtbl>> {
        let s = self.svc.t();
        self.ifc(s.IsSupportedManualPowerTuning, s.GetManualPowerTuning, "IADLXManualPowerTuning")
    }
    fn fan(&self) -> Option<Com<FanVtbl>> {
        let s = self.svc.t();
        self.ifc(s.IsSupportedManualFanTuning, s.GetManualFanTuning, "IADLXManualFanTuning")
    }

    fn read(&self) -> State {
        let mut st = State::default();
        if let Some(p) = self.power() {
            st.power_range = range(&p, p.t().GetPowerLimitRange);
            st.power_w = int(&p, p.t().GetPowerLimit);
            st.power_default = st.power_range.filter(|r| r.0 <= 0 && 0 <= r.1).map(|_| 0);
        }
        if let Some(g) = self.gfx() {
            let t = g.t();
            (st.sclk_min_range, st.sclk_min) = (range(&g, t.GetGPUMinFrequencyRange), int(&g, t.GetGPUMinFrequency));
            (st.sclk_range, st.sclk_max) = (range(&g, t.GetGPUMaxFrequencyRange), int(&g, t.GetGPUMaxFrequency));
            (st.vo_range, st.voltage_offset_mv) = (range(&g, t.GetGPUVoltageRange), int(&g, t.GetGPUVoltage));
        }
        if let Some(v) = self.vram() {
            (st.mclk_range, st.mclk_max) = (range(&v, v.t().GetMaxVRAMFrequencyRange), int(&v, v.t().GetMaxVRAMFrequency));
        }
        if let Some(f) = self.fan() {
            let t = f.t();
            let (mut speed, mut temp) = (IntRange::default(), IntRange::default());
            // SAFETY: out-pointers to live ranges and flags; the state list and its items are released
            unsafe {
                if ok((t.GetFanTuningRanges)(f.0, &mut speed, &mut temp)) {
                    st.fan_pct_range = Some((speed.min.into(), speed.max.into()));
                    st.fan_temp_range = Some((temp.min.into(), temp.max.into()));
                }
                let (mut yes, mut on) = (0u8, 0u8);
                if ok((t.IsSupportedZeroRPM)(f.0, &mut yes)) && yes != 0 && ok((t.GetZeroRPMState)(f.0, &mut on)) {
                    st.zero_rpm = Some(on != 0);
                }
                let mut l = null_mut();
                if let Some(list) = (ok((t.GetFanTuningStates)(f.0, &mut l))).then(|| Com::new(l)).flatten() {
                    let lt = list.t();
                    for i in (lt.Begin)(list.0)..(lt.End)(list.0) {
                        let mut s = null_mut();
                        let Some(s) = (ok((lt.At_ManualFanTuningStateList)(list.0, i, &mut s))).then(|| Com::new(s)).flatten() else { continue };
                        if let (Some(c), Some(pct)) = (int(&s, s.t().GetTemperature), int(&s, s.t().GetFanSpeed)) {
                            st.fan_curve.push([c, pct]);
                        }
                    }
                }
            }
        }
        st
    }

    /// `cfg`'s GPU settings over AMD's defaults: a key that's missing or refused means the default.
    fn apply(&self, cfg: &Cfg) -> Vec<String> {
        let st = self.read();
        let mut errs = Vec::new();
        let mut want = |k: &str, rng: tune::Range| cfg.get(k).and_then(|v| tune::check(&mut errs, k, v, rng));
        // power_w holds a percentage on Windows: ADLX has no watts
        let (power, sclk_max, sclk_min) = (want("power_w", st.power_range), want("sclk_max", st.sclk_range), want("sclk_min", st.sclk_min_range));
        let (volt, mclk) = (want("voltage_offset_mv", st.vo_range), want("mclk_max", st.mclk_range));
        let zero = cfg.get("zero_rpm").and_then(Value::as_bool).filter(|_| st.zero_rpm.is_some());
        let curve = cfg.get("fan_curve").and_then(|v| tune::valid_curve(&mut errs, v, &st));

        // SAFETY: ADLX calls with this card
        let r = unsafe { (self.svc.t().ResetToFactory)(self.svc.0, self.gpu.0) };
        if !ok(r) {
            errs.push(format!("AMD's defaults couldn't be restored first ({})", res_name(r)));
        }
        if let Some(g) = self.gfx() {
            let t = g.t();
            // max before min, so a higher minimum never sits above the old maximum
            for (what, f, v) in [("max core clock", t.SetGPUMaxFrequency, sclk_max), ("min core clock", t.SetGPUMinFrequency, sclk_min), ("voltage", t.SetGPUVoltage, volt)] {
                if let Some(v) = v {
                    set(&mut errs, what, &g, f, v);
                }
            }
        }
        if let (Some(m), Some(v)) = (self.vram(), mclk) {
            set(&mut errs, "max memory clock", &m, m.t().SetMaxVRAMFrequency, v);
        }
        if let (Some(p), Some(v)) = (self.power(), power) {
            set(&mut errs, "power limit", &p, p.t().SetPowerLimit, v);
        }
        if let Some(f) = self.fan() {
            let t = f.t();
            // SAFETY: as in AMD's ManualFanTuning sample: fill an empty state list, validate it, then set it
            unsafe {
                if let Some(z) = zero {
                    let r = (t.SetZeroRPMState)(f.0, z.into());
                    if !ok(r) {
                        errs.push(format!("zero RPM: AMD's driver refused it ({})", res_name(r)));
                    }
                }
                let mut l = null_mut();
                if let Some(pts) = curve
                    && let Some(list) = (ok((t.GetEmptyFanTuningStates)(f.0, &mut l))).then(|| Com::new(l)).flatten()
                {
                    let lt = list.t();
                    // valid_curve made the point count match the card's
                    for (i, p) in ((lt.Begin)(list.0)..(lt.End)(list.0)).zip(&pts) {
                        let mut s = null_mut();
                        if let Some(s) = (ok((lt.At_ManualFanTuningStateList)(list.0, i, &mut s))).then(|| Com::new(s)).flatten() {
                            (s.t().SetTemperature)(s.0, p[0] as i32);
                            (s.t().SetFanSpeed)(s.0, p[1] as i32);
                        }
                    }
                    let mut bad = -1;
                    let r = (t.IsValidFanTuningStates)(f.0, list.0, &mut bad);
                    let r = if ok(r) { (t.SetFanTuningStates)(f.0, list.0) } else { r };
                    if !ok(r) {
                        let at = if bad >= 0 { format!(" at point {}", bad + 1) } else { String::new() };
                        errs.push(format!("fan curve: AMD's driver refused it{at} ({})", res_name(r)));
                    }
                }
            }
        }
        errs
    }
}

/// The card's live settings and ranges, or why there's nothing to tune.
pub fn state() -> Result<State, String> {
    with(Lib::read)
}

/// Why the Tuning page has nothing to show. Called every frame, so it never starts ADLX or waits for it.
pub fn unavailable() -> String {
    match LIB.try_lock().as_deref() {
        Ok(Some(Err(e))) => e.clone(),
        Ok(Some(Ok(l))) => format!("Your {} doesn't offer clock, power or fan controls to apps on Windows.", l.name),
        _ => "Reading the graphics card…".into(),
    }
}

/// The card and the controls it offers, for the self-test and test reports. Changes nothing.
pub fn describe() -> String {
    match with(|l| (l.name.clone(), l.read())) {
        Err(e) => format!("not available: {e}"),
        Ok((name, st)) => {
            let have = [
                (st.power_range.is_some(), "power limit"),
                (st.sclk_range.is_some(), "core clock"),
                (st.vo_range.is_some(), "voltage"),
                (st.mclk_range.is_some(), "memory clock"),
                (!st.fan_curve.is_empty(), "fan curve"),
                (st.zero_rpm.is_some(), "zero RPM"),
            ];
            let list: Vec<&str> = have.iter().filter(|h| h.0).map(|h| h.1).collect();
            if list.is_empty() { format!("{name}: no manual controls") } else { format!("{name}: {}", list.join(", ")) }
        }
    }
}

/// What the Tuning page and the overview banner show: errors from the last apply, and whether clocks and voltage
/// were held back after an unclean shutdown (same keys as the Linux helper's status file).
static STATUS: Mutex<Option<Value>> = Mutex::new(None);

pub fn status() -> Value {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| json!({}))
}

fn set_status(errors: &[String], safe_start: bool) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(json!({ "errors": errors, "safe_start": safe_start }));
}

/// When the full tune was last applied (unix seconds); the next start compares it with Windows' shutdown time.
fn marker() -> std::path::PathBuf {
    crate::settings::config_dir().join("tune-applied")
}

/// Present while clocks and voltage are held back after an unclean shutdown, until the full tune is applied again.
fn held() -> std::path::PathBuf {
    crate::settings::config_dir().join("tune-held")
}

/// Applies the whole saved tune.
fn apply_full(cfg: &Cfg, from: &str) -> Vec<String> {
    let r = with(|l| l.apply(cfg));
    log_apply(from, cfg, &r);
    let errs = match r {
        Ok(e) => e,
        Err(e) => return vec![e],
    };
    let _ = if tune::GPU_KEYS.iter().any(|k| cfg.contains_key(*k)) {
        tune::write_synced(&marker(), &tune::unix_now().to_string())
    } else {
        std::fs::remove_file(marker())
    };
    let _ = std::fs::remove_file(held());
    set_status(&errs, false);
    errs
}

/// One cinder.log line per apply: what was asked for, and what Cinder's range checks or AMD's driver refused (quoting a
/// hand-typed bad value, as the Tuning page does; test reports include tune.json anyway) or why nothing was applied.
fn log_apply(from: &str, cfg: &Cfg, r: &Result<Vec<String>, String>) {
    let line = match r {
        Err(e) => format!("not applied, {e}"),
        Ok(errs) if errs.is_empty() => format!("applied {}", summary(cfg)),
        Ok(errs) => format!("applied {}; refused: {}", summary(cfg), errs.join("; ")),
    };
    crate::diag::log(&format!("tune {from}: {line}"));
}

/// A tune for the log: key names and numbers only, since tune.json isn't type-checked.
fn summary(cfg: &Cfg) -> String {
    let vals: Vec<String> = tune::GPU_KEYS.iter().filter_map(|k| match cfg.get(*k)? {
        Value::Number(n) => Some(format!("{k} {n}")),
        Value::Bool(b) => Some(format!("{k} {b}")),
        Value::Array(a) => Some(format!("{k} {} points", a.len())),
        _ => None,
    }).collect();
    if vals.is_empty() { "stock settings".into() } else { vals.join(", ") }
}

/// The Apply button: the saved tune, now. `Failed` only when there's no tuning at all.
pub fn apply_saved() -> crate::setup::Restart {
    let cfg = match tune::load_config(&crate::settings::tune_path(), None) {
        Ok(c) => c,
        Err(e) => return crate::setup::Restart::Failed(e),
    };
    if let Err(e) = with(|_| ()) {
        return crate::setup::Restart::Failed(e);
    }
    apply_full(&cfg, "from Apply");
    crate::setup::Restart::Ok
}

/// Windows' last clean shutdown or restart (unix seconds). Not written after a crash or power loss.
pub fn shutdown_time() -> Option<u64> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};
    let key: Vec<u16> = "SYSTEM\\CurrentControlSet\\Control\\Windows".encode_utf16().chain(Some(0)).collect();
    let val: Vec<u16> = "ShutdownTime".encode_utf16().chain(Some(0)).collect();
    let (mut ft, mut size) = ([0u8; 8], 8u32);
    // SAFETY: an 8-byte buffer for a FILETIME, with its size
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), val.as_ptr(), RRF_RT_REG_BINARY, null_mut(), ft.as_mut_ptr().cast(), &mut size) };
    // FILETIME: 100 ns steps since 1601
    (r == 0 && size == 8).then(|| (u64::from_le_bytes(ft) / 10_000_000).checked_sub(11_644_473_600)).flatten()
}

/// The event log filter for an unexpected shutdown (Kernel-Power 41, EventLog 6008) in the last `age_s` seconds.
fn crash_query(age_s: u64) -> String {
    format!(
        "*[System[((Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='EventLog'] and EventID=6008)) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        age_s.saturating_mul(1000)
    )
}

/// Windows logged an unexpected shutdown (crash, hang and reset, power cut) since `applied` (unix seconds). The
/// registry's shutdown time can't tell: one clean restart after the crash overwrites it. False when the log can't
/// be read.
pub fn crashed_since(applied: Option<u64>) -> bool {
    let Some(age) = applied.map(|a| tune::unix_now().saturating_sub(a)) else { return false };
    super::quiet(r"System32\wevtutil.exe")
        .args(["qe", "System", "/c:1", "/rd:true", "/f:xml"])
        .arg(format!("/q:{}", crash_query(age)))
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("<Event"))
}

/// At Cinder's start (it opens at sign-in): put the saved tune back, minus clocks and voltage after a crash.
pub fn startup(cfg: &Cfg) {
    if !tune::GPU_KEYS.iter().any(|k| cfg.contains_key(*k)) {
        return;
    }
    let applied = std::fs::read_to_string(marker()).ok().and_then(|s| s.trim().parse().ok());
    let boot = tune::unix_now().saturating_sub(super::uptime_s());
    // there but unreadable: a crash cut its write short
    let cut_short = applied.is_none() && marker().exists();
    match tune::start_mode(applied, boot, shutdown_time(), held().exists() || cut_short || crashed_since(applied)) {
        tune::Start::Full => {
            apply_full(cfg, "at sign-in");
        }
        tune::Start::Safe => {
            // held until the user applies the tune again, not just for this sign-in
            let risky = tune::RISKY.iter().any(|k| cfg.contains_key(*k));
            if risky {
                let _ = std::fs::write(held(), tune::unix_now().to_string());
            }
            let mut c = cfg.clone();
            c.retain(|k, _| !tune::RISKY.contains(&k.as_str()));
            let r = with(|l| l.apply(&c));
            log_apply("at sign-in, clocks and voltage held at stock since an unclean shutdown", &c, &r);
            // like a full start, no status (and no banner) when ADLX isn't there to apply anything
            if let Ok(errs) = r {
                set_status(&errs, risky);
            }
        }
        tune::Start::Leave => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_filter() {
        assert!(crash_query(90).ends_with("TimeCreated[timediff(@SystemTime) <= 90000]]]"));
        assert!(!crashed_since(None), "no tune applied: nothing to hold");
    }

    #[test]
    fn log_summary_keeps_numbers_only() {
        let cfg: Cfg = serde_json::from_str(r#"{"power_w": 15, "sclk_max": 2700, "profile": "Alex Rivera", "zero_rpm": true, "fan_curve": [[40, 30], ["x", 80]], "fan_names": 1}"#).unwrap();
        assert_eq!(summary(&cfg), "power_w 15, sclk_max 2700, zero_rpm true, fan_curve 2 points");
        assert_eq!(summary(&Cfg::new()), "stock settings");
    }
}
