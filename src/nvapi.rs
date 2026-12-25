//! NVIDIA's display interface on Windows (NVAPI: nvapi64.dll, which the driver installs in System32), read only: is
//! variable refresh possible, requested and active on a display, and does the monitor have a G-SYNC module. No other
//! public interface on Windows says whether variable refresh is engaged.
//!
//! The structs and function numbers follow NVIDIA's published nvapi.h and nvapi_interface.h. Functions are found
//! by number through the library's one export, nvapi_QueryInterface; one the driver lacks is skipped, and every
//! call checks its status. Not yet run on NVIDIA hardware.

use std::ffi::{CString, c_char, c_void};

/// NvAPI_Status: 0 is NVAPI_OK, everything else an error.
type Status = i32;

// nvapi_interface.h: each function's number.
const INITIALIZE: u32 = 0x0150_e828;
const DISPLAY_ID_BY_NAME: u32 = 0xae45_7190;
const GET_VRR_INFO: u32 = 0xdf8f_da57;
const GET_MONITOR_CAPS: u32 = 0x3b05_c7e1;

/// MAKE_NVAPI_VERSION(type, 1): the struct's size, with its version above bit 16.
const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// NV_GET_VRR_INFO_V1: the version, five flag bits, and room NVIDIA keeps for later.
#[repr(C)]
#[derive(Default)]
struct VrrInfo {
    version: u32,
    bits: u32,
    reserved: [u32; 4],
}

/// NV_MONITOR_CAPABILITIES_V1. `data` is a union as big as its HDMI member; asked for the generic capabilities
/// (NV_MONITOR_CAPS_TYPE_GENERIC), its first byte holds the flags.
#[repr(C)]
struct MonitorCaps {
    version: u32,
    size: u16,
    info_type: u32,
    connector: u32,
    /// bit 0: the driver had this kind of information
    valid: u8,
    data: [u8; 49],
}
const CAPS_GENERIC: u32 = 0x1002;

type ByName = unsafe extern "C" fn(*const c_char, *mut u32) -> Status;
type GetVrr = unsafe extern "C" fn(u32, *mut VrrInfo) -> Status;
type GetCaps = unsafe extern "C" fn(u32, *mut MonitorCaps) -> Status;

/// NvAPI_Disp_GetVRRInfo's flags, in NVIDIA's words: VRR mode is possible on the display, is requested for it,
/// is currently active on it, and the display is in VRR mode. NVIDIA doesn't spell out how the last two differ.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vrr {
    pub possible: bool,
    pub requested: bool,
    pub enabled: bool,
    pub in_vrr_mode: bool,
}

/// NV_MONITOR_CAPS_GENERIC: the monitor supports variable refresh, it's a real G-SYNC monitor (false: an adaptive
/// sync one, "G-SYNC Compatible"), and it's capable with the display settings applied now.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Caps {
    pub vrr: bool,
    pub true_gsync: bool,
    pub now: bool,
}

pub struct Nvapi {
    by_name: ByName,
    vrr: Option<GetVrr>,
    caps: Option<GetCaps>,
    _lib: Option<libloading::Library>,
}

impl Nvapi {
    /// The driver's library, initialised; None without an NVIDIA driver. Kept for as long as Cinder runs.
    pub fn load() -> Option<Nvapi> {
        let lib = crate::nvml::open_system_lib("nvapi64.dll")?;
        // SAFETY: nvapi_QueryInterface takes a function's number and returns that function, or null
        let query = unsafe { *lib.get::<unsafe extern "C" fn(u32) -> *const c_void>(b"nvapi_QueryInterface\0").ok()? };
        // SAFETY: the pointers come from NVIDIA's library for the numbers nvapi_interface.h gives these functions
        let mut nv = unsafe { Nvapi::start(&|id| query(id)) }?;
        nv._lib = Some(lib);
        Some(nv)
    }

    /// SAFETY: `query` must return, for each number above, a function of the type nvapi.h declares for it, or null.
    unsafe fn start(query: &dyn Fn(u32) -> *const c_void) -> Option<Nvapi> {
        let find = |id: u32| Some(query(id)).filter(|p| !p.is_null());
        // SAFETY: as this function's contract says, each pointer is the function of that number
        unsafe {
            let init: unsafe extern "C" fn() -> Status = std::mem::transmute(find(INITIALIZE)?);
            if init() != 0 {
                return None;
            }
            Some(Nvapi {
                by_name: std::mem::transmute::<*const c_void, ByName>(find(DISPLAY_ID_BY_NAME)?),
                vrr: find(GET_VRR_INFO).map(|p| std::mem::transmute::<*const c_void, GetVrr>(p)),
                caps: find(GET_MONITOR_CAPS).map(|p| std::mem::transmute::<*const c_void, GetCaps>(p)),
                _lib: None,
            })
        }
    }

    /// NVIDIA's id for the display Windows calls `gdi_name` ("\\.\DISPLAY1"); None when another card drives it.
    pub fn display_id(&self, gdi_name: &str) -> Option<u32> {
        let name = CString::new(gdi_name).ok()?;
        let mut id = 0;
        // SAFETY: a NUL-terminated name and an integer to fill
        (unsafe { (self.by_name)(name.as_ptr(), &mut id) } == 0).then_some(id)
    }

    /// Err says why there's no answer, to finish "…: <this>": drivers before release 525 lack the call, and on any
    /// driver it can fail.
    pub fn vrr(&self, display: u32) -> Result<Vrr, &'static str> {
        let get = self.vrr.ok_or("this NVIDIA driver is older than release 525, the first to report it")?;
        let mut v = VrrInfo { version: version::<VrrInfo>(), ..Default::default() };
        // SAFETY: the struct is the size its version field states
        if unsafe { get(display, &mut v) } != 0 {
            return Err("NVIDIA's driver returned an error when asked about this display");
        }
        Ok(Vrr { enabled: v.bits & 1 != 0, possible: v.bits & 2 != 0, requested: v.bits & 4 != 0, in_vrr_mode: v.bits & 16 != 0 })
    }

    pub fn caps(&self, display: u32) -> Option<Caps> {
        let mut c = MonitorCaps { version: version::<MonitorCaps>(), size: size_of::<MonitorCaps>() as u16, info_type: CAPS_GENERIC, connector: 0, valid: 0, data: [0; 49] };
        // SAFETY: the struct is the size its version and size fields state
        let ok = unsafe { (self.caps?)(display, &mut c) } == 0 && c.valid & 1 != 0;
        ok.then(|| Caps { vrr: c.data[0] & 1 != 0, true_gsync: c.data[0] & 4 != 0, now: c.data[0] & 16 != 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::mem::offset_of;

    /// The sizes nvapi.h's structs have under its 8-byte packing, and the version numbers built from them.
    #[test]
    fn layout_matches_nvidias_header() {
        assert_eq!((size_of::<VrrInfo>(), version::<VrrInfo>()), (24, 0x0001_0018));
        assert_eq!((size_of::<MonitorCaps>(), version::<MonitorCaps>()), (68, 0x0001_0044));
        assert_eq!((offset_of!(MonitorCaps, info_type), offset_of!(MonitorCaps, valid), offset_of!(MonitorCaps, data)), (8, 16, 17));
    }

    unsafe extern "C" fn init() -> Status {
        0
    }
    unsafe extern "C" fn init_fails() -> Status {
        -6 // NVAPI_NVIDIA_DEVICE_NOT_FOUND
    }
    /// DISPLAY1 is a G-SYNC Compatible monitor in use, DISPLAY2 one without variable refresh.
    unsafe extern "C" fn by_name(name: *const c_char, id: *mut u32) -> Status {
        unsafe {
            match CStr::from_ptr(name).to_bytes() {
                br"\\.\DISPLAY1" => *id = 101,
                br"\\.\DISPLAY2" => *id = 102,
                _ => return -5, // NVAPI_INVALID_ARGUMENT
            }
        }
        0
    }
    unsafe extern "C" fn vrr_info(id: u32, v: *mut VrrInfo) -> Status {
        unsafe {
            if (*v).version != 0x0001_0018 {
                return -9; // NVAPI_INCOMPATIBLE_STRUCT_VERSION
            }
            (*v).bits = if id == 101 { 0b1_0111 } else { 0 };
        }
        if id > 102 { -5 } else { 0 }
    }
    unsafe extern "C" fn caps(id: u32, c: *mut MonitorCaps) -> Status {
        unsafe {
            if ((*c).version, (*c).size, (*c).info_type) != (0x0001_0044, 68, CAPS_GENERIC) {
                return -9;
            }
            ((*c).valid, (*c).data[0]) = match id {
                101 => (1, 0b1_0001),
                102 => (1, 0),
                _ => (0, 0xFF),
            };
        }
        0
    }

    fn all(id: u32) -> *const c_void {
        match id {
            INITIALIZE => init as *const c_void,
            DISPLAY_ID_BY_NAME => by_name as *const c_void,
            GET_VRR_INFO => vrr_info as *const c_void,
            GET_MONITOR_CAPS => caps as *const c_void,
            _ => std::ptr::null(),
        }
    }

    #[test]
    fn reads_what_the_driver_says() {
        // SAFETY: the fakes above have the types the real functions do
        let nv = unsafe { Nvapi::start(&all) }.unwrap();
        let (a, b) = (nv.display_id(r"\\.\DISPLAY1").unwrap(), nv.display_id(r"\\.\DISPLAY2").unwrap());
        assert_eq!(nv.vrr(a), Ok(Vrr { possible: true, requested: true, enabled: true, in_vrr_mode: true }));
        assert_eq!(nv.caps(a), Some(Caps { vrr: true, true_gsync: false, now: true }));
        assert_eq!((nv.vrr(b), nv.caps(b)), (Ok(Vrr::default()), Some(Caps::default())));
        // a display another card drives, a name with a NUL in it, an error status, and information the driver marks invalid
        assert_eq!((nv.display_id(r"\\.\DISPLAY3"), nv.display_id("a\0b")), (None, None));
        assert_eq!((nv.vrr(103).map_err(|why| why.contains("returned an error")), nv.caps(103)), (Err(true), None));
    }

    #[test]
    fn an_old_or_missing_driver_is_not_an_error() {
        // before release 525: no VRR call, the monitor's capabilities still read
        let old = |id: u32| if id == GET_VRR_INFO { std::ptr::null() } else { all(id) };
        // SAFETY: as above
        let nv = unsafe { Nvapi::start(&old) }.unwrap();
        assert_eq!((nv.vrr(101).map_err(|why| why.contains("older than release 525")), nv.caps(101).map(|c| c.vrr)), (Err(true), Some(true)));
        // a call that's there but fails is never put down to the driver's age
        // SAFETY: as above
        let nv = unsafe { Nvapi::start(&all) }.unwrap();
        assert_eq!(nv.vrr(103).map_err(|why| why.contains("525")), Err(false));
        // no display-by-name call, initialising fails, or the library has nothing: no NVAPI
        let unnamed = |id: u32| if id == DISPLAY_ID_BY_NAME { std::ptr::null() } else { all(id) };
        let dead = |id: u32| if id == INITIALIZE { init_fails as *const c_void } else { all(id) };
        // SAFETY: as above
        unsafe {
            assert!(Nvapi::start(&unnamed).is_none() && Nvapi::start(&dead).is_none() && Nvapi::start(&|_| std::ptr::null()).is_none());
        }
    }
}
