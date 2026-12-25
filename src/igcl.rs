//! Intel's graphics driver library (IGCL, ControlLib.dll), loaded at runtime from System32: temperatures, power,
//! voltage, clocks and fan speed for Intel graphics on Windows. Read only. Layouts follow igcl_api.h (checked with
//! tools/check_igcl_layout.c); every call checks its return code.

use crate::sampler::why;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::ptr::null_mut;

type Handle = *mut c_void;
type Ret = c_int;
const OK: Ret = 0;

#[repr(C)]
struct InitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    app_id: [u32; 4],
}

/// ctl_device_adapter_properties_t, version 2 (the first with the PCI address).
#[repr(C)]
struct Properties {
    size: u32,
    version: u8,
    device_id: *mut c_void,
    device_id_size: u32,
    device_type: u32,
    functions: u32,
    driver_version: u64,
    firmware: [u64; 3],
    pci_ids: [u32; 3],
    units: [u32; 3],
    name: [u8; 100],
    flags: u32,
    frequency: u32,
    subsystem: [u16; 2],
    bdf: [u8; 3],
    xe_cores: u32,
    reserved: [u8; 108],
}

/// One reading: whether the card has it, its unit and number type, and the number's bits.
#[repr(C)]
#[derive(Clone, Copy)]
struct Item {
    supported: u8,
    units: c_int,
    kind: c_int,
    bits: u64,
}

const VOLTS: c_int = 3; // CTL_UNITS_VOLTAGE_VOLTS; the other voltage unit is millivolts
const RPM: c_int = 9; // CTL_UNITS_ANGULAR_SPEED_RPM

impl Item {
    fn get(self) -> Option<f64> {
        let b = self.bits;
        // ctl_data_type_t
        let x = match self.kind {
            0 => b as i8 as f64,
            1 => b as u8 as f64,
            2 => b as i16 as f64,
            3 => b as u16 as f64,
            4 => b as i32 as f64,
            5 => b as u32 as f64,
            6 => b as i64 as f64,
            7 => b as f64,
            8 => f32::from_bits(b as u32) as f64,
            9 => f64::from_bits(b),
            _ => return None,
        };
        (self.supported != 0 && x.is_finite()).then_some(x)
    }

    fn f32(self) -> f32 {
        self.get().map_or(f32::NAN, |x| x as f32)
    }
}

#[repr(C)]
struct Psu {
    supported: u8,
    kind: c_int,
    items: [Item; 2],
}

/// ctl_power_telemetry_t, version 1.
#[repr(C)]
struct Telemetry {
    size: u32,
    version: u8,
    time: Item,
    gpu_energy: Item,
    gpu_voltage: Item,
    gpu_clock: Item,
    gpu_temp: Item,
    activity: [Item; 3],
    power_limited: u8,
    temp_limited: u8,
    current_limited: u8,
    voltage_limited: u8,
    idle_limited: u8,
    vram_energy: Item,
    vram_voltage: Item,
    vram_clock: Item,
    vram_rate: Item,
    vram_traffic: [Item; 2],
    vram_temp: Item,
    vram_limited: [u8; 5],
    card_energy: Item,
    psu: [Psu; 5],
    fans: [Item; 5],
    more: [Item; 9],
}

type Init = unsafe extern "C" fn(*mut InitArgs, *mut Handle) -> Ret;
type Close = unsafe extern "C" fn(Handle) -> Ret;
type Enumerate = unsafe extern "C" fn(Handle, *mut u32, *mut Handle) -> Ret;
type GetProperties = unsafe extern "C" fn(Handle, *mut Properties) -> Ret;
type GetTelemetry = unsafe extern "C" fn(Handle, *mut Telemetry) -> Ret;

/// What the card reports now; NaN where it doesn't. °C, W, mV, MHz, RPM.
pub struct Reading {
    pub temp: f32,
    pub vram_temp: f32,
    pub power_w: f32,
    pub voltage_mv: f32,
    pub clock_mhz: f32,
    pub vram_mhz: f32,
    pub fan_rpm: f32,
    /// What the card says is holding its clocks back, as `sampler::why` bits.
    pub limits: u8,
}

/// The limits a card can report: igcl_api.h's ctl_power_telemetry_t has a flag for each of temperature, power, current
/// and voltage (and one for an idle card, which is no limit).
pub const LIMITS: u8 = why::THERMAL | why::POWER | why::CURRENT | why::VOLTAGE;

pub struct Igcl {
    api: Handle,
    card: Handle,
    close: Close,
    telemetry: GetTelemetry,
    /// The last energy count (J) and its time (s): power is the difference.
    energy: Cell<Option<(f64, f64)>>,
    _lib: Option<libloading::Library>,
}

/// Logs why there are no readings: numbers only, never names or ids.
fn fail<T>(why: &str) -> Option<T> {
    crate::diag::log(&format!("IGCL: {why}"));
    None
}

impl Igcl {
    /// The Intel card on PCI bus `bus`; None (logged) when the driver lacks the library or a function.
    pub fn open(bus: u32) -> Option<Igcl> {
        let Some(lib) = crate::nvml::open_system_lib("ControlLib.dll") else { return fail("ControlLib.dll didn't load from System32") };
        // SAFETY: symbols cast to their igcl_api.h prototypes; the library stays loaded in the returned struct
        let f = unsafe {
            (|| {
                Some((
                    *lib.get::<Init>(b"ctlInit\0").ok()?,
                    *lib.get::<Close>(b"ctlClose\0").ok()?,
                    *lib.get::<Enumerate>(b"ctlEnumerateDevices\0").ok()?,
                    *lib.get::<GetProperties>(b"ctlGetDeviceProperties\0").ok()?,
                    *lib.get::<GetTelemetry>(b"ctlPowerTelemetryGet\0").ok()?,
                ))
            })()
        };
        let Some((init, close, list, properties, telemetry)) = f else { return fail("a function is missing") };
        let mut g = Igcl::start(init, close, list, properties, telemetry, bus)?;
        g._lib = Some(lib);
        Some(g)
    }

    fn start(init: Init, close: Close, list: Enumerate, properties: GetProperties, telemetry: GetTelemetry, bus: u32) -> Option<Igcl> {
        // version 1.1 of the API; the flag asks for Level Zero, which telemetry needs
        let mut args = InitArgs { size: size_of::<InitArgs>() as u32, version: 0, app_version: 1 << 16 | 1, flags: 1, supported_version: 0, app_id: [0; 4] };
        let mut api = null_mut();
        // SAFETY: `args` and `api` are valid for the call
        let rc = unsafe { init(&mut args, &mut api) };
        if rc != OK || api.is_null() {
            return fail(&format!("ctlInit returned {rc:#x}"));
        }
        // from here on dropping it closes the API
        let mut g = Igcl { api, card: null_mut(), close, telemetry, energy: Cell::new(None), _lib: None };
        let mut n = 0;
        // SAFETY: the first call counts, the second fills a buffer of that many
        let cards = unsafe {
            let rc = list(api, &mut n, null_mut());
            if rc != OK || !(1..=64).contains(&n) {
                return fail(&format!("ctlEnumerateDevices returned {rc:#x}, {n} devices"));
            }
            let mut cards = vec![null_mut(); n as usize];
            let rc = list(api, &mut n, cards.as_mut_ptr());
            if rc != OK {
                return fail(&format!("ctlEnumerateDevices returned {rc:#x}"));
            }
            cards.truncate(n as usize);
            cards
        };
        let card = cards.into_iter().filter(|c| !c.is_null()).find(|&c| {
            let mut luid = 0u64;
            // SAFETY: a plain C struct where all-zero is valid; `luid` has room for the 8 bytes promised
            unsafe {
                let mut p: Properties = std::mem::zeroed();
                (p.size, p.version) = (size_of::<Properties>() as u32, 2);
                (p.device_id, p.device_id_size) = ((&mut luid as *mut u64).cast(), 8);
                properties(c, &mut p) == OK && p.pci_ids[0] == 0x8086 && p.bdf[0] as u32 == bus
            }
        });
        let Some(card) = card else { return fail(&format!("none of the {n} devices is an Intel card on bus {bus}")) };
        g.card = card;
        match g.telemetry() {
            Ok(_) => Some(g),
            Err(rc) => fail(&format!("ctlPowerTelemetryGet returned {rc:#x}")),
        }
    }

    fn telemetry(&self) -> Result<Telemetry, Ret> {
        // SAFETY: a plain C struct where all-zero is valid, passed with its size
        unsafe {
            let mut t: Telemetry = std::mem::zeroed();
            (t.size, t.version) = (size_of::<Telemetry>() as u32, 1);
            match (self.telemetry)(self.card, &mut t) {
                OK => Ok(t),
                rc => Err(rc),
            }
        }
    }

    /// The card counts energy, so power follows from the second reading on.
    pub fn has_power(&self) -> bool {
        self.energy.get().is_some()
    }

    pub fn read(&self) -> Option<Reading> {
        let t = self.telemetry().ok()?;
        // the whole card where it's measured, else the chip
        let now = t.card_energy.get().or(t.gpu_energy.get()).zip(t.time.get());
        let power = self.energy.replace(now).zip(now).map(|((e0, t0), (e1, t1))| (e1 - e0) / (t1 - t0)).filter(|w| (0.0..1000.0).contains(w));
        Some(Reading {
            temp: t.gpu_temp.f32(),
            vram_temp: t.vram_temp.f32(),
            power_w: power.map_or(f32::NAN, |w| w as f32),
            voltage_mv: t.gpu_voltage.f32() * if t.gpu_voltage.units == VOLTS { 1000.0 } else { 1.0 },
            clock_mhz: t.gpu_clock.f32(),
            vram_mhz: t.vram_clock.f32(),
            fan_rpm: t.fans.iter().filter(|f| f.units == RPM).map(|f| f.f32()).fold(f32::NAN, f32::max),
            // an idle card's low clock isn't a limit
            limits: if t.idle_limited != 0 { 0 } else { [(t.temp_limited, why::THERMAL), (t.power_limited, why::POWER), (t.current_limited, why::CURRENT), (t.voltage_limited, why::VOLTAGE)].iter().filter(|f| f.0 != 0).fold(0, |all, f| all | f.1) },
        })
    }
}

impl Drop for Igcl {
    fn drop(&mut self) {
        // SAFETY: our own handle, closed once, before the library unloads
        unsafe { (self.close)(self.api) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// The numbers tools/check_igcl_layout.c checks against Intel's header.
    #[test]
    fn layout_matches_intels_header() {
        assert_eq!((size_of::<InitArgs>(), size_of::<Item>(), size_of::<Psu>()), (36, 24, 56));
        assert_eq!((size_of::<Properties>(), offset_of!(Properties, pci_ids), offset_of!(Properties, bdf)), (320, 64, 200));
        assert_eq!(size_of::<Telemetry>(), 1024);
        let t = (offset_of!(Telemetry, gpu_temp), offset_of!(Telemetry, power_limited), offset_of!(Telemetry, vram_clock), offset_of!(Telemetry, vram_temp), offset_of!(Telemetry, card_energy), offset_of!(Telemetry, fans));
        assert_eq!(t, (104, 200, 256, 352, 384, 688));
    }

    static READS: AtomicU32 = AtomicU32::new(0);
    static CLOSED: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn init(a: *mut InitArgs, h: *mut Handle) -> Ret {
        unsafe {
            assert_eq!(((*a).size as usize, (*a).app_version), (size_of::<InitArgs>(), 0x10001));
            *h = 1 as Handle;
        }
        OK
    }
    unsafe extern "C" fn close(_: Handle) -> Ret {
        CLOSED.fetch_add(1, Relaxed);
        OK
    }
    unsafe extern "C" fn list(_: Handle, n: *mut u32, out: *mut Handle) -> Ret {
        unsafe {
            *n = 2;
            if !out.is_null() {
                (*out, *out.add(1)) = (10 as Handle, 11 as Handle);
            }
        }
        OK
    }
    /// Device 10 is integrated graphics on bus 0, device 11 a card on bus 3.
    unsafe extern "C" fn properties(d: Handle, p: *mut Properties) -> Ret {
        unsafe {
            (*p).pci_ids[0] = 0x8086;
            (*p).bdf = if d as usize == 11 { [3, 0, 0] } else { [0, 2, 0] };
        }
        OK
    }
    fn item(units: c_int, x: f64) -> Item {
        Item { supported: 1, units, kind: 9, bits: x.to_bits() }
    }
    unsafe extern "C" fn telemetry(d: Handle, t: *mut Telemetry) -> Ret {
        assert_eq!(d as usize, 11);
        let n = READS.fetch_add(1, Relaxed) as f64;
        unsafe {
            (*t).time = item(7, 100.0 + n);
            (*t).card_energy = item(6, 5000.0 + 150.0 * n);
            (*t).gpu_energy = item(6, 90.0 * n);
            (*t).gpu_temp = item(5, 61.0);
            (*t).gpu_voltage = Item { kind: 8, bits: 0.95f32.to_bits() as u64, ..item(VOLTS, 0.0) };
            (*t).gpu_clock = Item { kind: 5, bits: 2400, ..item(0, 0.0) };
            (*t).fans[0] = item(RPM, 1400.0);
            (*t).fans[1] = item(RPM, 1500.0);
            (*t).power_limited = 1;
            // the fifth call (the fourth reading) flags every limit, and the one after it an idle card as well
            ((*t).temp_limited, (*t).current_limited, (*t).voltage_limited, (*t).idle_limited) = ((n >= 4.0) as u8, (n >= 4.0) as u8, (n >= 4.0) as u8, (n >= 5.0) as u8);
        }
        OK
    }

    #[test]
    fn reads_the_card_on_its_bus() {
        assert!(Igcl::start(init, close, list, properties, telemetry, 7).is_none());
        assert_eq!(CLOSED.load(Relaxed), 1, "closed when the card isn't found");
        let g = Igcl::start(init, close, list, properties, telemetry, 3).unwrap();
        assert!(g.read().unwrap().power_w.is_nan()); // power needs two readings
        let r = g.read().unwrap();
        assert_eq!((r.temp, r.power_w, r.voltage_mv, r.clock_mhz, r.fan_rpm), (61.0, 150.0, 950.0, 2400.0, 1500.0));
        assert!(r.vram_temp.is_nan() && r.vram_mhz.is_nan(), "not reported");
        assert_eq!(r.limits, why::POWER);
        assert_eq!(g.read().unwrap().limits, why::POWER);
        assert_eq!(g.read().unwrap().limits, LIMITS, "every flag has its reason");
        assert_eq!(g.read().unwrap().limits, 0, "an idle card's flags are no limit");
        drop(g);
        assert_eq!(CLOSED.load(Relaxed), 2);
    }
}
