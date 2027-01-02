//! An NVIDIA card's power where the usual call (nvmlDeviceGetPowerUsage) gives none: some cards, RTX 4060 among them,
//! answer "not supported". nvml.h points to two more readings of the same library, the card's power averaged over a
//! second and at this moment, so those are asked before the reading counts as missing. Prototypes follow nvml.h.
//!
//! On its own rather than in src/nvml.rs: a change to that file makes every Linux user set up the background service again.

use std::ffi::{CString, c_char, c_int, c_longlong, c_uint, c_void};
use std::sync::OnceLock;

/// nvmlFieldValue_t. The value is a union: an unsigned int sits in its first four bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Field {
    id: c_uint,
    scope: c_uint,
    time: c_longlong,
    latency: c_longlong,
    kind: c_int,
    ret: c_int,
    value: [u32; 2],
}

/// NVML_FI_DEV_POWER_AVERAGE (what the usual call gives) and NVML_FI_DEV_POWER_INSTANT, in milliwatts.
const FIELDS: [c_uint; 2] = [185, 186];
/// NVML_VALUE_TYPE_UNSIGNED_INT.
const UINT: c_int = 1;

type Values = unsafe extern "C" fn(*mut c_void, c_int, *mut Field) -> c_int;

/// The first of the readings that answered, in watts. A card that is on never draws 0 W.
fn watts(fields: &[Field]) -> Option<f32> {
    fields.iter().find(|f| f.ret == 0 && f.kind == UINT && f.value[0] > 0).map(|f| f.value[0] as f32 / 1000.0)
}

struct Lib {
    card: usize,
    values: Values,
    stop: Option<unsafe extern "C" fn() -> c_int>,
    _lib: libloading::Library,
}

impl Lib {
    fn open(pci: &str) -> Option<Lib> {
        let lib = crate::nvml::driver_lib()?;
        let pci = CString::new(pci).ok()?;
        // SAFETY: each symbol is cast to its nvml.h prototype; the pointers outlive their calls. The library counts its
        // starts, so this one and `nvml::Nvml`'s don't get in each other's way
        unsafe {
            let start = lib.get::<unsafe extern "C" fn() -> c_int>(b"nvmlInit_v2\0").ok().map(|f| *f)?;
            let find = lib.get::<unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> c_int>(b"nvmlDeviceGetHandleByPciBusId_v2\0").ok().map(|f| *f)?;
            let values = lib.get::<Values>(b"nvmlDeviceGetFieldValues\0").ok().map(|f| *f)?;
            let stop = lib.get::<unsafe extern "C" fn() -> c_int>(b"nvmlShutdown\0").ok().map(|f| *f);
            if start() != 0 {
                return None;
            }
            let mut card = std::ptr::null_mut();
            let found = find(pci.as_ptr(), &mut card) == 0;
            let lib = Lib { card: card as usize, values, stop, _lib: lib };
            found.then_some(lib)
        }
    }

    fn ask(&self) -> [Field; 2] {
        // (not asked yet reads as an error: 999 is NVML_ERROR_UNKNOWN)
        let mut f = FIELDS.map(|id| Field { id, ret: 999, ..Default::default() });
        // SAFETY: the card's handle is this library's; the array holds as many fields as it says
        unsafe { (self.values)(self.card as *mut c_void, f.len() as c_int, f.as_mut_ptr()) };
        f
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        if let Some(stop) = self.stop {
            // SAFETY: undoes the start in `open`, once
            unsafe { stop() };
        }
    }
}

/// The other readings of the card at `pci` ("0000:01:00.0"). Nothing is loaded until the first is asked for.
pub struct Power {
    pci: String,
    lib: OnceLock<Option<Lib>>,
}

impl Power {
    pub fn new(pci: String) -> Power {
        Power { pci, lib: OnceLock::new() }
    }

    /// The card's power in watts; NaN when these readings don't have it either.
    pub fn watts(&self) -> f32 {
        let lib = self.lib.get_or_init(|| {
            let lib = Lib::open(&self.pci);
            // once, for the test report: which of them this card's driver has
            let said = lib.as_ref().map(|l| l.ask().map(|f| watts(&[f]).map_or(format!("none (code {})", f.ret), |w| format!("{w:.1} W"))));
            crate::diag::log(&match said {
                Some([avg, now]) => format!("NVIDIA's usual power reading gives nothing for this card; its average: {avg}, at this moment: {now}"),
                None => "NVIDIA's usual power reading gives nothing for this card, and its driver lacks the other ones".into(),
            });
            lib
        });
        lib.as_ref().and_then(|l| watts(&l.ask())).unwrap_or(f32::NAN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_reading_that_answered_is_a_power() {
        // nvml.h's struct on 64-bit systems
        assert_eq!((size_of::<Field>(), std::mem::offset_of!(Field, kind), std::mem::offset_of!(Field, value)), (40, 24, 32));
        let f = |ret, kind, mw| Field { ret, kind, value: [mw, 0], ..Default::default() };
        assert_eq!(watts(&[f(0, UINT, 61_500), f(0, UINT, 70_000)]), Some(61.5));
        assert_eq!(watts(&[f(3, UINT, 61_500), f(0, UINT, 70_000)]), Some(70.0), "the average isn't supported");
        // refused, another type than documented, and a zero: no reading, never 0 W
        assert_eq!(watts(&[f(3, UINT, 5), f(0, 0, 5)]), None);
        assert_eq!((watts(&[f(0, UINT, 0)]), watts(&[])), (None, None));
        // no driver, no card: nothing, and no crash
        assert!(Power::new("ffff:ff:1f.0".into()).watts().is_nan());
    }
}
