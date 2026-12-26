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
#![allow(non_snake_case)]

use crate::tune::{self, Cfg, State};
use serde_json::{Value, json};
use std::ffi::{CStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Mutex;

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
        14 => "GPU inactive",
        15 => "GPU busy",
        16 => "timed out",
        17 => "not active",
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
    let id = super::wide(iid);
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

const NOT_INSTALLED: &str = "AMD's tuning library isn't installed. It comes with the AMD Software: Adrenalin Edition driver.";

/// What `slot` holds, or what `start` says on first use. An answer is kept for the session, except that the library
/// isn't there: its driver can be installed while Cinder runs.
fn kept<T>(slot: &mut Option<Result<T, String>>, start: impl FnOnce() -> Result<T, String>) -> &Result<T, String> {
    if matches!(slot, Some(Err(e)) if e == NOT_INSTALLED) {
        *slot = None;
    }
    slot.get_or_insert_with(start)
}

/// Runs `f` with ADLX, starting it on first use.
fn with<T>(f: impl FnOnce(&Lib) -> T) -> Result<T, String> {
    let mut g = LIB.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `start` only calls ADLX as its headers say
    match kept(&mut g, || unsafe { start() }) {
        Ok(lib) => Ok(f(lib)),
        Err(e) => Err(e.clone()),
    }
}

/// ADLX's system object (its address), loaded and started on first use and never terminated, or why not.
static SYSTEM: Mutex<Option<Result<usize, String>>> = Mutex::new(None);

fn system() -> Result<*mut System, String> {
    let mut g = SYSTEM.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: `load` only calls ADLX's documented start-up
    kept(&mut g, || unsafe { load() }.map(|sys| sys as usize)).clone().map(|sys| sys as *mut System)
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
    let name = super::wide("amdadlx64.dll");
    // System32 only (system_dlls_only); the AMD driver installs it there
    let dll = unsafe { LoadLibraryW(name.as_ptr()) };
    if dll.is_null() {
        return Err(NOT_INSTALLED.into());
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

/// Sets the fan curve as AMD's ManualFanTuning sample does: fill an empty list of points, validate it, then set it. A
/// refused point ends it there: with a point of the driver's own in it, it isn't the user's curve. Err: the driver's
/// answer, and which point it was about.
fn set_curve(f: &Com<FanVtbl>, pts: &[[i64; 2]]) -> Result<(), (Res, Option<usize>)> {
    let t = f.t();
    let done = |r: Res, at: Option<usize>| if ok(r) { Ok(()) } else { Err((r, at)) };
    // SAFETY: ADLX calls on live objects, with out-pointers to live locals; the list and its points are released
    unsafe {
        let mut l = null_mut();
        done((t.GetEmptyFanTuningStates)(f.0, &mut l), None)?;
        let list = Com::new(l).ok_or((3, None))?;
        let lt = list.t();
        // valid_curve made the point count match the card's
        for (n, (i, p)) in ((lt.Begin)(list.0)..(lt.End)(list.0)).zip(pts).enumerate() {
            let mut s = null_mut();
            done((lt.At_ManualFanTuningStateList)(list.0, i, &mut s), Some(n))?;
            let s = Com::new(s).ok_or((3, Some(n)))?;
            done((s.t().SetTemperature)(s.0, p[0] as i32), Some(n))?;
            done((s.t().SetFanSpeed)(s.0, p[1] as i32), Some(n))?;
        }
        let mut bad = -1;
        done((t.IsValidFanTuningStates)(f.0, list.0, &mut bad), usize::try_from(bad).ok())?;
        done((t.SetFanTuningStates)(f.0, list.0), None)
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
        if st != State::default() {
            st.id = self.name.clone(); // not on its own: a card with no controls has nothing to show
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
        // the page keeps the two apart, an older preset may not (RX 9000's maximum is an offset, not a clock)
        let above = st.sclk_range.is_some_and(|r| r.0 >= 0) && sclk_max.is_some_and(|max| sclk_min > Some(max));
        if above {
            errs.push("min core clock left out, as it's above the maximum. Set both again on the Graphics tab".into());
        }
        let sclk_min = sclk_min.filter(|_| !above);

        // SAFETY: ADLX calls with this card
        let r = unsafe { (self.svc.t().ResetToFactory)(self.svc.0, self.gpu.0) };
        if !ok(r) {
            errs.push(format!("AMD's defaults couldn't be restored first ({})", res_name(r)));
        }
        // a control that was there before the reset and isn't after it
        let gone = |errs: &mut Vec<String>, what: &str| errs.push(format!("{what}: AMD's driver stopped offering this, so AMD's default stays"));
        if let Some(g) = self.gfx() {
            let t = g.t();
            // max before min, so a higher minimum never sits above the old maximum
            for (what, f, v) in [("max core clock", t.SetGPUMaxFrequency, sclk_max), ("min core clock", t.SetGPUMinFrequency, sclk_min), ("voltage", t.SetGPUVoltage, volt)] {
                if let Some(v) = v {
                    set(&mut errs, what, &g, f, v);
                }
            }
        } else if sclk_max.or(sclk_min).or(volt).is_some() {
            gone(&mut errs, "core clock and voltage");
        }
        match (self.vram(), mclk) {
            (Some(m), Some(v)) => set(&mut errs, "max memory clock", &m, m.t().SetMaxVRAMFrequency, v),
            (None, Some(_)) => gone(&mut errs, "max memory clock"),
            _ => {}
        }
        match (self.power(), power) {
            (Some(p), Some(v)) => set(&mut errs, "power limit", &p, p.t().SetPowerLimit, v),
            (None, Some(_)) => gone(&mut errs, "power limit"),
            _ => {}
        }
        if let Some(f) = self.fan() {
            if let Some(z) = zero {
                // SAFETY: an ADLX call with a plain value
                let r = unsafe { (f.t().SetZeroRPMState)(f.0, z.into()) };
                if !ok(r) {
                    errs.push(format!("zero RPM: AMD's driver refused it ({})", res_name(r)));
                }
            }
            if let Some(Err((r, bad))) = curve.map(|pts| set_curve(&f, &pts)) {
                let at = bad.map_or(String::new(), |n| format!(" at point {}", n + 1));
                errs.push(format!("fan curve: AMD's driver refused it{at} ({})", res_name(r)));
            }
        } else if zero.is_some() || curve.is_some() {
            gone(&mut errs, "fan");
        }
        errs
    }
}

/// The name of the card that's tuned with its live settings and ranges, or why there's nothing to tune.
pub fn state() -> Result<(String, State), String> {
    with(|l| (l.name.clone(), l.read()))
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
    match state() {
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

/// What the Overview banner shows: errors from the last apply, once the card isn't running the saved tune, and whether
/// clocks and voltage were held back after an unclean shutdown (same keys as the Linux helper's status file).
static STATUS: Mutex<Option<Value>> = Mutex::new(None);

pub fn status() -> Value {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| json!({}))
}

fn set_status(errors: &[String], safe_start: bool) {
    let errors: Vec<String> = errors.iter().map(|e| format!("GPU: {e}")).collect(); // as on Linux
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(json!({ "errors": errors, "safe_start": safe_start }));
}

/// When the full tune was last applied (unix seconds); the next start compares it with Windows' shutdown time.
fn marker(dir: &Path) -> PathBuf {
    dir.join("tune-applied")
}

/// Present while clocks and voltage are held back after an unclean shutdown, until the full tune is applied again.
fn held(dir: &Path) -> PathBuf {
    dir.join("tune-held")
}

fn applied(dir: &Path) -> Option<u64> {
    std::fs::read_to_string(marker(dir)).ok()?.trim().parse().ok()
}

/// Runs `apply`, which puts all of `cfg` on the card, between the notes in `dir` that the next start's crash check reads:
/// the marker first, as these settings may freeze the PC, and the end of a hold once the card has taken them.
fn marked<T>(dir: &Path, cfg: &Cfg, apply: impl FnOnce() -> T) -> T {
    let tuned = tune::GPU_KEYS.iter().any(|k| cfg.contains_key(*k));
    if tuned && let Err(e) = tune::write_synced(&marker(dir), &tune::unix_now().to_string()) {
        crate::diag::log(&format!("tune: a crash from here on may go unnoticed, its marker couldn't be written ({e})"));
    }
    let r = apply();
    if !tuned {
        let _ = std::fs::remove_file(marker(dir));
    }
    let _ = std::fs::remove_file(held(dir));
    r
}

/// Windows corrected its clock while Cinder runs: a tune applied since the PC started gets the new clock's time, or the
/// next start would take the gap for a crash. `boot`: when the PC started, by the old clock.
pub fn clock_moved(dir: &Path, boot: u64) {
    if applied(dir).is_some_and(|a| a >= boot) {
        let _ = tune::write_synced(&marker(dir), &tune::unix_now().to_string());
    }
}

/// Applies the whole saved tune.
fn apply_full(cfg: &Cfg, from: &str) -> Vec<String> {
    let r = with(|l| marked(&crate::settings::config_dir(), cfg, || l.apply(cfg)));
    log_apply(from, cfg, &r);
    let errs = match r {
        Ok(e) => e,
        Err(e) => return vec![e],
    };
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

/// The saved tune is for another card, so none of it goes on this one; the Tuning page asks what to do.
fn other_card(cfg: &Cfg, from: &str) -> bool {
    let other = with(|l| tune::amd_other_card(cfg, &l.name)).unwrap_or(false);
    if other {
        crate::diag::log(&format!("tune {from}: {}", tune::AMD_OTHER_CARD));
        set_status(&[tune::AMD_OTHER_CARD.into()], false);
    }
    other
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
    if !other_card(&cfg, "from Apply") {
        apply_full(&cfg, "from Apply");
    }
    crate::setup::Restart::Ok
}

/// The uninstaller's `--amd-restore`: the card goes back to AMD's defaults, if Cinder's tune is on it (`marker`). Any
/// other card is left alone: it may have a tune from AMD Software.
pub fn restore() -> Result<(), String> {
    let boot = tune::unix_now().saturating_sub(super::uptime_s());
    restore_in(&crate::settings::config_dir(), boot, shutdown_time(), crashed_since, || {
        let saved = tune::load_config(&crate::settings::tune_path(), None).unwrap_or_default(); // (unreadable: it names no card)
        let Some(r) = with(|l| untune(l, &saved)).transpose() else {
            crate::diag::log("tune at uninstall: the saved tune is another card's, so this one is left as it is");
            return Ok(());
        };
        log_apply("at uninstall", &Cfg::new(), &r);
        r?.into_iter().next().map_or(Ok(()), Err)
    })
}

/// Puts the card back to AMD's defaults. None when the `saved` tune is for another card: the marker is from before the
/// cards were swapped, and Cinder never tuned this one.
fn untune(l: &Lib, saved: &Cfg) -> Option<Vec<String>> {
    (!tune::amd_other_card(saved, &l.name)).then(|| l.apply(&Cfg::new()))
}

/// Runs `reset` and clears the marker in `dir`. The saved tune stays for a reinstall, so a crash since it was applied
/// (the same check as `startup`) has to be remembered too: the marker then becomes the hold on clocks and voltage.
fn restore_in(dir: &Path, boot: u64, shutdown: Option<u64>, crashed: impl Fn(Option<u64>) -> bool, reset: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if !marker(dir).exists() {
        return Ok(());
    }
    let start = noted_start(&marker(dir), &held(dir), boot, shutdown, crashed);
    reset()?; // still tuned: the marker stays as it is
    let cleared = if start == tune::Start::Safe { std::fs::rename(marker(dir), held(dir)) } else { std::fs::remove_file(marker(dir)) };
    cleared.map_err(|e| e.to_string())
}

/// Windows' last clean shutdown or restart (unix seconds). Not written after a crash or power loss.
pub fn shutdown_time() -> Option<u64> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};
    let (key, val) = (super::wide("SYSTEM\\CurrentControlSet\\Control\\Windows"), super::wide("ShutdownTime"));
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

/// How far back to look for a crash since `applied`. A clock that's behind that time (another system on this PC set it,
/// or its battery is flat) can't say: then all of this boot counts, whose first minutes log the crash before it.
fn crash_age(applied: u64, now: u64, uptime: u64) -> u64 {
    now.checked_sub(applied).unwrap_or(uptime + 60)
}

/// Windows logged an unexpected shutdown (crash, hang and reset, power cut) since `applied` (unix seconds). The
/// registry's shutdown time can't tell: one clean restart after the crash overwrites it. False when the log can't
/// be read, or doesn't answer in ten seconds: the readings wait for this.
pub fn crashed_since(applied: Option<u64>) -> bool {
    let Some(age) = applied.map(|a| crash_age(a, tune::unix_now(), super::uptime_s())) else { return false };
    let mut ask = super::quiet(r"System32\wevtutil.exe");
    ask.args(["qe", "System", "/c:1", "/rd:true", "/f:xml"]).arg(format!("/q:{}", crash_query(age)));
    super::output_within(ask, 10).is_some_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("<Event"))
}

/// What the notes of the last apply say about a start: the files `applied` (when it was) and `held` (there during a
/// hold). The rest is as in `tune::start_mode`. NVIDIA tuning's task keeps the same two notes.
pub fn noted_start(applied: &Path, held: &Path, boot: u64, shutdown: Option<u64>, crashed: impl Fn(Option<u64>) -> bool) -> tune::Start {
    let at = std::fs::read_to_string(applied).ok().and_then(|s| s.trim().parse().ok());
    // there but unreadable: a crash cut its write short
    let cut_short = at.is_none() && applied.exists();
    tune::start_mode(at, boot, shutdown, held.exists() || cut_short || crashed(at))
}

/// What a start does with the saved tune, and the part of it to apply. `dir` holds the notes of the last apply.
/// Holding clocks and voltage back is noted there too.
fn at_start(dir: &Path, cfg: &Cfg, boot: u64, shutdown: Option<u64>, crashed: impl Fn(Option<u64>) -> bool) -> (tune::Start, Cfg) {
    let start = noted_start(&marker(dir), &held(dir), boot, shutdown, crashed);
    let mut c = cfg.clone();
    if start == tune::Start::Safe {
        c.retain(|k, _| !tune::RISKY.contains(&k.as_str()));
        // held until the user applies the tune again, not just for this sign-in
        if c.len() < cfg.len() {
            let _ = std::fs::write(held(dir), tune::unix_now().to_string());
        }
    }
    (start, c)
}

/// At Cinder's start (it opens at sign-in): put the saved tune back, minus clocks and voltage after a crash.
pub fn startup(cfg: &Cfg) {
    if !tune::GPU_KEYS.iter().any(|k| cfg.contains_key(*k)) || other_card(cfg, "at sign-in") {
        return;
    }
    let boot = tune::unix_now().saturating_sub(super::uptime_s());
    let (start, c) = at_start(&crate::settings::config_dir(), cfg, boot, shutdown_time(), crashed_since);
    match start {
        tune::Start::Full => {
            apply_full(&c, "at sign-in");
        }
        tune::Start::Safe => {
            let r = with(|l| l.apply(&c));
            log_apply("at sign-in, clocks and voltage held at stock since an unclean shutdown", &c, &r);
            // like a full start, no status (and no banner) when ADLX isn't there to apply anything
            if let Ok(errs) = r {
                set_status(&errs, c.len() < cfg.len());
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
        // the crash is looked for since the tune went on; with a clock that's behind that time, in all of this boot
        assert_eq!((crash_age(1_000, 4_600, 40), crash_age(4_600, 1_000, 40)), (3_600, 100));
    }

    #[test]
    fn a_driver_installed_while_cinder_runs_is_found() {
        let mut slot = None;
        assert!(kept(&mut slot, || Err::<u8, _>(NOT_INSTALLED.into())).is_err());
        assert_eq!(*kept(&mut slot, || Ok(1)), Ok(1), "asked again");
        assert_eq!(*kept(&mut slot, || Ok(2)), Ok(1), "started once");
        // any other answer stays for the session
        let mut slot = Some(Err::<u8, _>("too old".to_string()));
        assert!(kept(&mut slot, || Ok(1)).is_err());
    }

    fn cfg(v: Value) -> Cfg {
        serde_json::from_value(v).unwrap()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = crate::settings::home().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_tune_that_froze_the_pc_is_held_back_until_it_is_applied_again() {
        use tune::Start::*;
        let (dir, tune) = (scratch("adlx-start"), cfg(json!({"power_w": 10, "sclk_max": 2700})));
        let (now, safe) = (tune::unix_now(), cfg(json!({"power_w": 10})));
        let start = |boot: u64, shutdown: u64, crash: bool| at_start(&dir, &tune, boot, Some(shutdown), |_| crash);
        // the first tune ever: the marker is on the disk before the card gets any of it
        marked(&dir, &tune, || assert!(applied(&dir).is_some_and(|a| a >= now)));
        // the PC froze in that call and starts again: no clean shutdown since
        assert_eq!(start(now + 60, now - 5_000, false), (Safe, safe.clone()));
        assert!(held(&dir).exists());
        assert_eq!(start(now + 600, now + 500, false), (Safe, safe.clone()), "a clean restart doesn't end the hold");
        // Apply does, once the card has taken the tune
        marked(&dir, &tune, || assert!(held(&dir).exists()));
        assert!(!held(&dir).exists());
        assert_eq!(start(now - 100, now - 5_000, false), (Leave, tune.clone()), "only Cinder restarted");
        assert_eq!(start(now + 60, now + 50, false), (Full, tune.clone()));
        assert!(!held(&dir).exists());
        // a crash Windows logged before that clean restart, and a marker the crash cut short
        assert_eq!(start(now + 60, now + 50, true), (Safe, safe.clone()));
        std::fs::remove_file(held(&dir)).unwrap();
        std::fs::write(marker(&dir), "").unwrap();
        assert_eq!(start(now + 60, now + 50, false), (Safe, safe));
        // stock settings leave nothing to look for
        marked(&dir, &Cfg::new(), || ());
        assert!(!marker(&dir).exists() && !held(&dir).exists());
        assert_eq!(start(now + 60, now - 5_000, false), (Full, tune.clone()));
        // nothing risky to hold back: no hold
        assert_eq!(at_start(&dir, &cfg(json!({"power_w": 10})), now, None, |_| true).0, Safe);
        assert!(!held(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrected_clock_is_not_a_crash() {
        let (dir, tune, now) = (scratch("adlx-clock"), cfg(json!({"sclk_max": 2700})), tune::unix_now());
        let start = || at_start(&dir, &tune, now - 60, Some(now - 20_000), |_| false).0;
        // Windows started two hours behind, the tune went on, and then the clock was set right
        std::fs::write(marker(&dir), (now - 7_200 - 50).to_string()).unwrap();
        clock_moved(&dir, now - 7_200 - 60);
        assert_eq!(start(), tune::Start::Leave);
        // a tune from before this start of the PC keeps its time: it may be what crashed
        std::fs::write(marker(&dir), (now - 9_000).to_string()).unwrap();
        clock_moved(&dir, now - 7_200 - 60);
        assert_eq!((applied(&dir), start()), (Some(now - 9_000), tune::Start::Safe));
        // no tune applied: none is noted
        std::fs::remove_file(marker(&dir)).unwrap();
        clock_moved(&dir, 0);
        assert!(!marker(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A card made of tables like AMD's driver hands out, whose setters write down what they're asked. It has every
    /// control, and a fan curve of two points.
    mod card {
        use super::super::*;
        use std::cell::{Cell, RefCell};

        thread_local! {
            pub static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
            /// The call the driver refuses. "core clock gone": its interface goes with the reset instead.
            pub static REFUSE: Cell<&'static str> = const { Cell::new("") };
        }
        fn call(what: String) -> Res {
            let refused = REFUSE.get() == what;
            CALLS.with_borrow_mut(|c| c.push(what));
            if refused { 4 } else { 0 }
        }
        fn obj<V>(v: &'static V) -> *mut Obj<V> {
            Box::leak(Box::new(Obj { v }))
        }

        unsafe extern "system" fn release(_: *mut c_void) -> i32 {
            0
        }
        unsafe extern "system" fn itself(this: *mut c_void, _: *const u16, out: *mut *mut c_void) -> Res {
            unsafe { *out = this };
            0
        }
        const BASE: Base = Base { Acquire: 0, Release: release, QueryInterface: itself };

        unsafe extern "system" fn range<T, const LO: i32, const HI: i32>(_: *mut T, r: *mut IntRange) -> Res {
            unsafe { *r = IntRange { min: LO, max: HI, step: 1 } };
            0
        }
        unsafe extern "system" fn get<T, const N: i32>(_: *mut T, v: *mut i32) -> Res {
            unsafe { *v = N };
            0
        }
        unsafe extern "system" fn yes<T>(_: *mut T, v: *mut u8) -> Res {
            unsafe { *v = 1 };
            0
        }
        const NAMES: [&str; 5] = ["min core clock", "max core clock", "voltage", "max memory clock", "power limit"];
        unsafe extern "system" fn set<T, const NAME: usize>(_: *mut T, v: i32) -> Res {
            call(format!("{} {v}", NAMES[NAME]))
        }

        static GFX: Gfx2Vtbl = Gfx2Vtbl {
            b: BASE,
            GetGPUMinFrequencyRange: range::<_, 500, 3000>,
            GetGPUMinFrequency: get::<_, 500>,
            SetGPUMinFrequency: set::<_, 0>,
            GetGPUMaxFrequencyRange: range::<_, 500, 3000>,
            GetGPUMaxFrequency: get::<_, 2500>,
            SetGPUMaxFrequency: set::<_, 1>,
            GetGPUVoltageRange: range::<_, 700, 1150>,
            GetGPUVoltage: get::<_, 1150>,
            SetGPUVoltage: set::<_, 2>,
        };
        static VRAM: Vram2Vtbl = Vram2Vtbl { b: BASE, IsSupportedMemoryTiming: 0, GetSupportedMemoryTimingDescriptionList: 0, GetMemoryTimingDescription: 0, SetMemoryTimingDescription: 0, GetMaxVRAMFrequencyRange: range::<_, 2000, 2600>, GetMaxVRAMFrequency: get::<_, 2400>, SetMaxVRAMFrequency: set::<_, 3> };
        static POWER: PowerVtbl = PowerVtbl { b: BASE, GetPowerLimitRange: range::<_, -10, 15>, GetPowerLimit: get::<_, 0>, SetPowerLimit: set::<_, 4> };

        /// One point of the fan curve: a FanState with its number behind the table.
        #[repr(C)]
        struct Point(*const FanStateVtbl, u32);
        unsafe extern "system" fn point<const TEMP: bool>(p: *mut FanState, v: i32) -> Res {
            call(format!("point {} {} {v}", unsafe { (*p.cast::<Point>()).1 }, if TEMP { "°C" } else { "%" }))
        }
        static POINT: FanStateVtbl = FanStateVtbl { b: BASE, GetFanSpeed: get::<_, 30>, SetFanSpeed: point::<false>, GetTemperature: get::<_, 50>, SetTemperature: point::<true> };
        unsafe extern "system" fn first(_: *mut FanStates) -> u32 {
            0
        }
        unsafe extern "system" fn end(_: *mut FanStates) -> u32 {
            2
        }
        unsafe extern "system" fn at(_: *mut FanStates, i: u32, out: *mut *mut FanState) -> Res {
            unsafe { *out = (Box::leak(Box::new(Point(&POINT, i + 1))) as *mut Point).cast() };
            0
        }
        static POINTS: FanStatesVtbl = FanStatesVtbl { b: BASE, Size: 0, Empty: 0, Begin: first, End: end, At: 0, Clear: 0, Remove_Back: 0, Add_Back: 0, At_ManualFanTuningStateList: at };

        unsafe extern "system" fn fan_ranges(_: *mut Fan, speed: *mut IntRange, temp: *mut IntRange) -> Res {
            unsafe { (*speed, *temp) = (IntRange { min: 15, max: 100, step: 1 }, IntRange { min: 25, max: 100, step: 1 }) };
            0
        }
        unsafe extern "system" fn points(_: *mut Fan, out: *mut *mut FanStates) -> Res {
            unsafe { *out = obj(&POINTS) };
            0
        }
        unsafe extern "system" fn valid(_: *mut Fan, _: *mut FanStates, _: *mut i32) -> Res {
            0
        }
        unsafe extern "system" fn set_curve(_: *mut Fan, _: *mut FanStates) -> Res {
            call("fan curve".into())
        }
        unsafe extern "system" fn zero_rpm(_: *mut Fan, on: u8) -> Res {
            call(format!("zero RPM {on}"))
        }
        static FAN: FanVtbl = FanVtbl { b: BASE, GetFanTuningRanges: fan_ranges, GetFanTuningStates: points, GetEmptyFanTuningStates: points, IsValidFanTuningStates: valid, SetFanTuningStates: set_curve, IsSupportedZeroRPM: yes, GetZeroRPMState: yes, SetZeroRPMState: zero_rpm };

        unsafe extern "system" fn supported(_: *mut Services, _: *mut Gpu, v: *mut u8) -> Res {
            unsafe { *v = 1 };
            0
        }
        unsafe extern "system" fn reset(_: *mut Services, _: *mut Gpu) -> Res {
            call("reset".into())
        }
        unsafe extern "system" fn gfx(_: *mut Services, _: *mut Gpu, out: *mut *mut Ifc) -> Res {
            if REFUSE.get() == "core clock gone" && CALLS.with_borrow(|c| !c.is_empty()) {
                return 12;
            }
            unsafe { *out = obj(&GFX).cast() };
            0
        }
        unsafe extern "system" fn vram(_: *mut Services, _: *mut Gpu, out: *mut *mut Ifc) -> Res {
            unsafe { *out = obj(&VRAM).cast() };
            0
        }
        unsafe extern "system" fn fan(_: *mut Services, _: *mut Gpu, out: *mut *mut Ifc) -> Res {
            unsafe { *out = obj(&FAN).cast() };
            0
        }
        unsafe extern "system" fn power(_: *mut Services, _: *mut Gpu, out: *mut *mut Ifc) -> Res {
            unsafe { *out = obj(&POWER).cast() };
            0
        }
        static SERVICES: ServicesVtbl = ServicesVtbl {
            b: BASE,
            GetGPUTuningChangedHandling: 0,
            IsAtFactory: 0,
            ResetToFactory: reset,
            IsSupportedAutoTuning: 0,
            IsSupportedPresetTuning: 0,
            IsSupportedManualGFXTuning: supported,
            IsSupportedManualVRAMTuning: supported,
            IsSupportedManualFanTuning: supported,
            IsSupportedManualPowerTuning: supported,
            GetAutoTuning: 0,
            GetPresetTuning: 0,
            GetManualGFXTuning: gfx,
            GetManualVRAMTuning: vram,
            GetManualFanTuning: fan,
            GetManualPowerTuning: power,
        };
        unsafe extern "system" fn name(_: *mut Gpu, _: *mut *const c_char) -> Res {
            3
        }
        static GPU: GpuVtbl = GpuVtbl { b: BASE, VendorId: 0, ASICFamilyType: 0, Type: get::<_, GPUTYPE_DISCRETE>, IsExternal: 0, Name: name };

        fn lib(name: &str) -> Lib {
            Lib { svc: Com(obj(&SERVICES)), gpu: Com(obj(&GPU)), name: name.into() }
        }

        /// What applying `cfg` asks of the driver when it refuses `refuse`, and the problems it reports.
        pub fn apply(cfg: Value, refuse: &'static str) -> (Vec<String>, Vec<String>) {
            CALLS.take();
            REFUSE.set(refuse);
            let errs = lib("").apply(&super::cfg(cfg));
            (CALLS.take(), errs)
        }

        /// What uninstalling asks of the driver of a card called `name`, with `saved` as the tune.
        pub fn untune(name: &str, saved: Value) -> Vec<String> {
            CALLS.take();
            REFUSE.set("");
            super::super::untune(&lib(name), &super::cfg(saved));
            CALLS.take()
        }
    }

    #[test]
    fn an_apply_starts_from_amds_defaults_and_sets_only_what_was_asked() {
        let all = json!({"power_w": 10, "sclk_max": 2700, "sclk_min": 600, "voltage_offset_mv": 1050, "mclk_max": 2500, "zero_rpm": false, "fan_curve": [[40, 25], [90, 80]]});
        let (calls, errs) = card::apply(all.clone(), "");
        // the maximum clock before the minimum, and the curve point by point before it's handed over
        let want = ["reset", "max core clock 2700", "min core clock 600", "voltage 1050", "max memory clock 2500", "power limit 10", "zero RPM 0", "point 1 °C 40", "point 1 % 25", "point 2 °C 90", "point 2 % 80", "fan curve"];
        assert_eq!((calls, errs), (want.map(String::from).to_vec(), vec![]));
        // stock, one setting, and values outside the card's range
        assert_eq!(card::apply(json!({}), "").0, ["reset"]);
        assert_eq!(card::apply(json!({"mclk_max": 2500}), "").0, ["reset", "max memory clock 2500"]);
        let (calls, errs) = card::apply(json!({"power_w": 50, "sclk_max": 9000, "fan_curve": [[40, 25], [90, 300]], "voltage_offset_mv": 1000}), "");
        assert_eq!((calls, errs.len()), (vec!["reset".to_string(), "voltage 1000".into()], 4), "{errs:?}");
        // a minimum above the maximum isn't sent (without a maximum in the tune, the driver judges)
        let (calls, errs) = card::apply(json!({"sclk_max": 2000, "sclk_min": 2600}), "");
        assert!(calls == ["reset", "max core clock 2000"] && errs.len() == 1 && errs[0].starts_with("min core clock left out"), "{calls:?} {errs:?}");
        assert_eq!(card::apply(json!({"sclk_min": 2600}), ""), (vec!["reset".to_string(), "min core clock 2600".into()], vec![]));
        // the driver refuses one setting: the others still go on
        let (calls, errs) = card::apply(all.clone(), "voltage 1050");
        assert!(calls.len() == want.len() && errs.len() == 1 && errs[0].starts_with("voltage: AMD's driver refused 1050"), "{calls:?} {errs:?}");
        // it refuses a point of the fan curve: the card keeps AMD's curve
        let (calls, errs) = card::apply(all.clone(), "point 2 % 80");
        assert!(!calls.contains(&"fan curve".to_string()) && errs.len() == 1 && errs[0].contains("refused it at point 2"), "{calls:?} {errs:?}");
        // a control that's gone after the reset is reported, not skipped in silence
        let (calls, errs) = card::apply(all, "core clock gone");
        assert!(!calls.iter().any(|c| c.contains("core clock")) && calls.contains(&"power limit 10".to_string()), "{calls:?}");
        assert!(errs.len() == 1 && errs[0].starts_with("core clock and voltage: "), "{errs:?}");
    }

    #[test]
    fn uninstalling_leaves_a_card_cinder_never_tuned() {
        // (AMD's driver isn't even asked: without one, that would be an error)
        assert_eq!(restore(), Ok(()));
        // nor one that was put in the tuned card's place
        assert!(card::untune("Card B", json!({"amd_id": "Card A", "power_w": 10})).is_empty());
        for saved in [json!({"amd_id": "Card B", "power_w": 10}), json!({"power_w": 10}), json!({})] {
            assert_eq!(card::untune("Card B", saved.clone()), ["reset"], "{saved}");
        }
    }

    #[test]
    fn a_reinstall_still_holds_back_a_tune_that_crashed_the_pc() {
        use tune::Start::*;
        let dir = std::env::temp_dir().join(format!("cinder-adlx-uninstall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (marker, held) = (dir.join("tune-applied"), dir.join("tune-held"));
        // (the marker, held since an earlier start?, last clean shutdown, a crash in Windows' log?) → the reinstall's start
        for (applied, hold, shutdown, crash, want) in [
            // Cinder was open until now, or the PC was shut down cleanly since
            ("2100", false, 1_900, false, Full),
            ("1000", false, 1_500, false, Full),
            // the PC crashed and Cinder started since: held already, whatever the shutdowns say
            ("1000", true, 1_500, false, Safe),
            // it crashed and Cinder hasn't started since: only the marker and Windows' log know
            ("1000", false, 900, false, Safe),
            ("1000", false, 1_500, true, Safe),
            ("", false, 1_500, false, Safe),
        ] {
            let case = format!("{applied:?} {hold} {shutdown} {crash}");
            let _ = std::fs::remove_file(&held);
            std::fs::write(&marker, applied).unwrap();
            if hold {
                std::fs::write(&held, "1200").unwrap();
            }
            // the driver refuses: the tune is still on the card, and so is what's known about it
            assert_eq!(restore_in(&dir, 2_000, Some(shutdown), |_| crash, || Err("busy".into())), Err("busy".into()), "{case}");
            assert_eq!((std::fs::read_to_string(&marker).unwrap().as_str(), held.exists()), (applied, hold), "{case}");
            assert_eq!(restore_in(&dir, 2_000, Some(shutdown), |_| crash, || Ok(())), Ok(()), "{case}");
            assert!(!marker.exists(), "{case}");
            assert_eq!(tune::start_mode(None, 2_000, Some(shutdown), held.exists()), want, "{case}");
        }
        // no tune of Cinder's on the card, a hold or not: it isn't touched
        assert_eq!(restore_in(&dir, 2_000, None, |_| true, || panic!("reset")), Ok(()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_summary_keeps_numbers_only() {
        let cfg: Cfg = serde_json::from_str(r#"{"power_w": 15, "sclk_max": 2700, "profile": "Alex Rivera", "zero_rpm": true, "fan_curve": [[40, 30], ["x", 80]], "fan_names": 1}"#).unwrap();
        assert_eq!(summary(&cfg), "power_w 15, sclk_max 2700, zero_rpm true, fan_curve 2 points");
        assert_eq!(summary(&Cfg::new()), "stock settings");
    }
}
