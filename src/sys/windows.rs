//! Windows: CPU use, memory, drives, network and processes from sysinfo and performance counters (PDH); graphics
//! cards from the Direct3D kernel interface (D3DKMT), with NVIDIA's NVML and AMD's ADL for the full picture.
//! CPU temperature and power need a kernel driver, which Cinder doesn't install: they're listed as missing.

use crate::nvml::{self, Nvml};
use crate::procs::Proc;
use crate::sampler::{Core, Disk, Info, NVIDIA_CAN, Sample, Sensor, Throttle, adl_throttle, amd_limit, m, nvidia_limit, why_chip, zone_throttle};
use std::collections::HashMap;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::Instant;
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Performance::*;
use windows_sys::Win32::System::Registry::*;

mod display;
pub use display::{displays, displays_with_vrr};
pub mod gameprocs;
pub mod health;
pub mod volumes;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]).trim().to_string()
}

fn reg_str(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut buf = vec![0u16; 512];
    let mut size = (buf.len() * 2) as u32;
    // SAFETY: the buffer and its size in bytes match
    let r = unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    (r == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

fn reg_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let (mut out, mut size) = (0u32, 4u32);
    // SAFETY: a u32 for a DWORD
    let r = unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut out).cast(), &mut size) };
    (r == 0).then_some(out)
}

/// Settings → Personalization → Colors → "Choose your app mode", read where Settings writes it. winit's own
/// answer lags one change behind (it asks uxtheme's cached value without refreshing it first).
pub fn desktop_light() -> Option<bool> {
    reg_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme").map(|v| v != 0)
}

// ---- performance counters ----

const PDH_FMT_NOCAP100: u32 = 0x8000;

/// A PDH query. Counters that don't exist on this Windows simply read NaN.
struct Pdh(PDH_HQUERY);

#[derive(Clone, Copy)]
struct Counter(PDH_HCOUNTER);

impl Pdh {
    fn new() -> Option<Pdh> {
        let mut q = null_mut();
        // SAFETY: out-pointer to a query handle
        (unsafe { PdhOpenQueryW(null(), 0, &mut q) } == 0).then_some(Pdh(q))
    }

    fn add(&self, path: &str) -> Option<Counter> {
        let (w, mut c) = (wide(path), null_mut());
        // SAFETY: English counter names work in every display language
        (unsafe { PdhAddEnglishCounterW(self.0, w.as_ptr(), 0, &mut c) } == 0).then_some(Counter(c))
    }

    fn collect(&self) {
        // SAFETY: a valid query
        unsafe { PdhCollectQueryData(self.0) };
    }

    fn value(&self, c: Option<Counter>) -> f32 {
        let Some(c) = c else { return f32::NAN };
        // SAFETY: plain struct out-param; the union holds a double for PDH_FMT_DOUBLE
        unsafe {
            let mut v: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
            if PdhGetFormattedCounterValue(c.0, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, null_mut(), &mut v) == 0 && v.CStatus <= 1 { v.Anonymous.doubleValue as f32 } else { f32::NAN }
        }
    }

    /// Every instance of a wildcard counter: (instance name, value).
    fn array(&self, c: Option<Counter>) -> Vec<(String, f64)> {
        let Some(c) = c else { return Vec::new() };
        let fmt = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;
        let (mut size, mut count) = (0u32, 0u32);
        // SAFETY: the first call sizes the buffer, the second fills it; names point into the same buffer
        unsafe {
            if PdhGetFormattedCounterArrayW(c.0, fmt, &mut size, &mut count, null_mut()) != PDH_MORE_DATA {
                return Vec::new();
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
            let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
            if PdhGetFormattedCounterArrayW(c.0, fmt, &mut size, &mut count, items) != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(items, count as usize)
                .iter()
                .filter(|i| i.FmtValue.CStatus <= 1 && !i.szName.is_null())
                .map(|i| {
                    let len = (0..).take_while(|&k| *i.szName.add(k) != 0).count();
                    (String::from_utf16_lossy(std::slice::from_raw_parts(i.szName, len)), i.FmtValue.Anonymous.doubleValue)
                })
                .collect()
        }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        // SAFETY: closing our own query
        unsafe { PdhCloseQuery(self.0) };
    }
}

/// "luid_0x00000000_0x0000D1E2" from a GPU counter instance name, upper-cased.
fn luid_of(instance: &str) -> Option<String> {
    let i = instance.find("luid_")?;
    instance.get(i..i + 26).map(str::to_uppercase)
}

/// Busy % per GPU (by LUID), the busiest engine type like Task Manager: every process's use of an engine is summed
/// first. `by_pid` keys by process instead.
fn engine_busy(rows: &[(String, f64)], by_pid: bool) -> HashMap<String, f64> {
    let mut per: HashMap<(String, String), f64> = HashMap::new();
    for (name, v) in rows {
        let key = if by_pid { name.strip_prefix("pid_").and_then(|r| r.split('_').next()).map(str::to_string) } else { luid_of(name) };
        let (Some(key), Some(ty)) = (key, name.rsplit("engtype_").next()) else { continue };
        *per.entry((key, ty.to_string())).or_default() += v;
    }
    let mut out: HashMap<String, f64> = HashMap::new();
    for ((key, _), v) in per {
        let e = out.entry(key).or_default();
        *e = e.max(v.min(100.0));
    }
    out
}

// ---- graphics adapters ----

#[derive(Clone)]
struct Adapter {
    handle: u32,
    /// As the GPU counters name it: "LUID_0X00000000_0X0000D1E2".
    luid: String,
    key: String,
    name: String,
    ids: (u32, u32, u32, u32, u32),
    bus: u32,
    integrated: bool,
    vram_total: u64,
    driver: String,
}

fn kmt_query<T>(handle: u32, ty: KMTQUERYADAPTERINFOTYPE, data: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO { hAdapter: handle, Type: ty, pPrivateDriverData: (data as *mut T).cast(), PrivateDriverDataSize: size_of::<T>() as u32 };
    // SAFETY: `data` is the struct this query type fills, with its size
    unsafe { D3DKMTQueryAdapterInfo(&mut q) >= 0 }
}

/// Every real graphics adapter (not Microsoft's software and remote ones), biggest VRAM first.
fn adapters() -> Vec<Adapter> {
    // SAFETY: the first call counts, the second fills a buffer of that many
    let list = unsafe {
        let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: 0, pAdapters: null_mut() };
        if D3DKMTEnumAdapters2(&mut e) < 0 {
            return Vec::new();
        }
        let mut list = vec![std::mem::zeroed::<D3DKMT_ADAPTERINFO>(); e.NumAdapters as usize];
        e.pAdapters = list.as_mut_ptr();
        if D3DKMTEnumAdapters2(&mut e) < 0 {
            return Vec::new();
        }
        list.truncate(e.NumAdapters as usize);
        list
    };
    let mut out = Vec::new();
    for a in list {
        let h = a.hAdapter;
        // SAFETY: plain C structs; all-zero is valid
        let (mut ty, mut ids, mut addr, mut seg, mut reg, mut umd): (D3DKMT_ADAPTERTYPE, D3DKMT_QUERY_DEVICE_IDS, D3DKMT_ADAPTERADDRESS, D3DKMT_SEGMENTSIZEINFO, D3DKMT_ADAPTERREGISTRYINFO, D3DKMT_UMD_DRIVER_VERSION) = unsafe { std::mem::zeroed() };
        let bits = if kmt_query(h, KMTQAITYPE_ADAPTERTYPE, &mut ty) { unsafe { ty.Anonymous.Value } } else { 0 };
        // compute-only (0x800): an NPU such as Intel AI Boost, not a graphics card
        let (render, software, hybrid_integrated) = (bits & 1 != 0 && bits & 0x800 == 0, bits & 4 != 0, bits & 0x20 != 0);
        kmt_query(h, KMTQAITYPE_PHYSICALADAPTERDEVICEIDS, &mut ids);
        let d = ids.DeviceIds;
        if !render || software || d.VendorID == 0x1414 || d.VendorID == 0 {
            close_adapter(h);
            continue;
        }
        kmt_query(h, KMTQAITYPE_ADAPTERADDRESS, &mut addr);
        kmt_query(h, KMTQAITYPE_GETSEGMENTSIZE, &mut seg);
        kmt_query(h, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut reg);
        let driver = if kmt_query(h, KMTQAITYPE_UMD_DRIVER_VERSION, &mut umd) {
            let v = umd.DriverVersion as u64;
            format!("{}.{}.{}.{}", v >> 48, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff)
        } else {
            String::new()
        };
        let luid = format!("LUID_0X{:08X}_0X{:08X}", a.AdapterLuid.HighPart as u32, a.AdapterLuid.LowPart);
        out.push(Adapter {
            handle: h,
            luid,
            key: format!("0000:{:02x}:{:02x}.{}", addr.BusNumber, addr.DeviceNumber, addr.FunctionNumber),
            name: from_wide(&reg.AdapterString),
            ids: (d.VendorID, d.DeviceID, d.SubVendorID, d.SubSystemID, d.RevisionID),
            bus: addr.BusNumber,
            integrated: hybrid_integrated || (d.VendorID == 0x8086 && addr.BusNumber == 0),
            vram_total: seg.DedicatedVideoMemorySize,
            driver,
        });
    }
    out.sort_by_key(|a| (a.integrated, std::cmp::Reverse(a.vram_total)));
    out
}

fn close_adapter(h: u32) {
    let c = D3DKMT_CLOSEADAPTER { hAdapter: h };
    // SAFETY: closing a handle EnumAdapters2 opened
    unsafe { D3DKMTCloseAdapter(&c) };
}

/// Common graphics card makers by PCI subsystem vendor.
fn board_vendor(id: u32) -> &'static str {
    match id {
        0x1002 => "AMD",
        0x10de => "NVIDIA",
        0x8086 => "Intel",
        0x1043 => "ASUS",
        0x1462 => "MSI",
        0x1458 => "Gigabyte",
        0x1849 => "ASRock",
        0x1682 => "XFX",
        0x148c => "PowerColor",
        0x174b | 0x1da2 => "Sapphire",
        0x3842 => "EVGA",
        0x19da => "Zotac",
        0x196e => "PNY",
        0x1569 => "Palit",
        0x10b0 => "Gainward",
        0x1b4c => "Galax",
        0x7377 => "Colorful",
        0x1028 => "Dell",
        0x103c => "HP",
        0x17aa => "Lenovo",
        0x1025 => "Acer",
        0x144d => "Samsung",
        _ => "",
    }
}

/// AMD Display Library: the Radeon driver's sensor log (temperatures, clocks, power, fan), loaded from System32.
mod adl {
    use std::ffi::{c_char, c_int, c_void};

    type Ctx = *mut c_void;
    type Alloc = extern "C" fn(c_int) -> *mut c_void;

    /// ADL's AdapterInfo (Windows layout).
    #[repr(C)]
    struct AdapterInfo {
        size: c_int,
        index: c_int,
        udid: [c_char; 256],
        bus: c_int,
        device: c_int,
        function: c_int,
        vendor: c_int,
        name: [c_char; 256],
        display: [c_char; 256],
        present: c_int,
        exist: c_int,
        driver_path: [c_char; 256],
        driver_path_ext: [c_char; 256],
        pnp: [c_char; 256],
        os_display_index: c_int,
    }

    impl AdapterInfo {
        /// Windows' ADL gives AMD's PCI vendor 0x1002 as the decimal number 1002 (and -1002 for a card it can't drive).
        fn amd_on(&self, bus: u32) -> bool {
            matches!(self.vendor, 1002 | 0x1002) && self.bus as u32 == bus
        }
    }

    // ADL_PMLOG_* sensor numbers
    pub const GFXCLK: usize = 1;
    pub const MEMCLK: usize = 2;
    pub const EDGE: usize = 8;
    pub const MEM_TEMP: usize = 9;
    pub const FAN_RPM: usize = 14;
    pub const FAN_PCT: usize = 15;
    pub const ACTIVITY_MEM: usize = 20;
    pub const GFX_VOLTAGE: usize = 21;
    pub const ASIC_POWER: usize = 23;
    pub const HOTSPOT: usize = 27;
    pub const BOARD_POWER: usize = 73;
    /// The first of six: how hard chip, memory and regulator temperature, power, current and voltage are throttling, %.
    pub const THROTTLE_PCT: usize = 52;

    /// ADL asks the caller for memory in calls that return lists; the ones used here don't.
    /// shortcut: never freed; fine while only the sensor and adapter-info calls are used
    extern "C" fn alloc(size: c_int) -> *mut c_void {
        Box::leak(vec![0u8; size.max(1) as usize].into_boxed_slice()).as_mut_ptr().cast()
    }

    /// Logs why ADL gave no readings. Numbers and ADL's own names only: never the UDID, PnP string, paths or card names.
    fn fail<T>(why: &str) -> Option<T> {
        crate::diag::log(&format!("ADL: {why}"));
        None
    }

    /// One ADL export, or None (logged) when this driver lacks it. `T` must be the export's adl_sdk.h prototype, and
    /// `lib` must stay loaded while the result is called.
    unsafe fn sym<T: Copy>(lib: &libloading::Library, name: &str) -> Option<T> {
        // SAFETY: the caller names the prototype
        match unsafe { lib.get::<T>(name.as_bytes()) } {
            Ok(s) => Some(*s),
            Err(_) => fail(&format!("{name} missing")),
        }
    }

    pub struct Adl {
        ctx: Ctx,
        destroy: unsafe extern "C" fn(Ctx) -> c_int,
        count: unsafe extern "C" fn(Ctx, *mut c_int) -> c_int,
        info: unsafe extern "C" fn(Ctx, *mut AdapterInfo, c_int) -> c_int,
        pmlog: unsafe extern "C" fn(Ctx, c_int, *mut c_void) -> c_int,
        _lib: libloading::Library,
    }

    impl Adl {
        pub fn load() -> Option<Adl> {
            let Some(lib) = crate::nvml::open_system_lib("atiadlxx.dll") else { return fail("atiadlxx.dll didn't load from System32") };
            // SAFETY: symbols cast to their adl_sdk.h prototypes
            unsafe {
                let create = sym::<unsafe extern "C" fn(Alloc, c_int, *mut Ctx) -> c_int>(&lib, "ADL2_Main_Control_Create")?;
                let count = sym(&lib, "ADL2_Adapter_NumberOfAdapters_Get")?;
                let info = sym(&lib, "ADL2_Adapter_AdapterInfo_Get")?;
                let pmlog = sym(&lib, "ADL2_New_QueryPMLogData_Get")?;
                let destroy = sym(&lib, "ADL2_Main_Control_Destroy")?;
                let mut ctx = std::ptr::null_mut();
                let rc = create(alloc, 1, &mut ctx);
                if rc != 0 {
                    return fail(&format!("ADL2_Main_Control_Create returned {rc}"));
                }
                Some(Adl { ctx, destroy, count, info, pmlog, _lib: lib })
            }
        }

        pub fn close(&mut self) {
            // SAFETY: our own context, destroyed once
            if !self.ctx.is_null() {
                unsafe { (self.destroy)(self.ctx) };
                self.ctx = std::ptr::null_mut();
            }
        }

        /// The ADL adapter index of the AMD GPU on PCI bus `bus`: the first of its logical adapters (one per output)
        /// whose sensor log answers.
        pub fn index_on_bus(&self, bus: u32) -> Option<c_int> {
            let mut n: c_int = 0;
            // SAFETY: the buffer holds n AdapterInfo structs and is passed with its size in bytes
            let list = unsafe {
                let rc = (self.count)(self.ctx, &mut n);
                if rc != 0 || !(1..=64).contains(&n) {
                    return fail(&format!("ADL2_Adapter_NumberOfAdapters_Get returned {rc}, {n} adapters"));
                }
                let mut list: Vec<AdapterInfo> = (0..n).map(|_| std::mem::zeroed()).collect();
                let rc = (self.info)(self.ctx, list.as_mut_ptr(), n * size_of::<AdapterInfo>() as c_int);
                if rc != 0 {
                    return fail(&format!("ADL2_Adapter_AdapterInfo_Get returned {rc}"));
                }
                list
            };
            let on_bus: Vec<c_int> = list.iter().filter(|a| a.amd_on(bus)).map(|a| a.index).collect();
            for &i in &on_bus {
                // ADL_PMLOG numbers the card reports, so a missing reading can be traced from a test report
                let ids: Vec<String> = self.sensors(i).unwrap_or_default().iter().enumerate().filter(|(_, s)| s.is_some()).map(|(n, _)| n.to_string()).collect();
                if !ids.is_empty() {
                    crate::diag::log(&format!("ADL: adapter {i} on bus {bus}, sensors {}", ids.join(" ")));
                    return Some(i);
                }
            }
            let seen: Vec<String> = list.iter().take(16).map(|a| format!("{}/{}/{}", a.vendor, a.bus, a.present)).collect();
            let why = if on_bus.is_empty() { "no AMD adapter" } else { "no sensor log from the adapters" };
            fail(&format!("{why} on bus {bus}; vendor/bus/present of the {n} listed: {}", seen.join(" ")))
        }

        /// Sensor log values by ADL_PMLOG number; None where the card doesn't report one.
        pub fn sensors(&self, index: c_int) -> Option<Vec<Option<i32>>> {
            // { int size; { int supported; int value; } sensors[256]; }, over-allocated: newer drivers write more
            let mut buf = vec![0i32; 2048];
            // SAFETY: the buffer is larger than the struct the driver fills
            if unsafe { (self.pmlog)(self.ctx, index, buf.as_mut_ptr().cast()) } != 0 {
                return None;
            }
            Some((0..256).map(|i| (buf[1 + 2 * i] != 0).then_some(buf[2 + 2 * i])).collect())
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn amd_adapters_match_decimal_1002() {
            // SAFETY: plain C struct; all-zero is valid
            let mut a: super::AdapterInfo = unsafe { std::mem::zeroed() };
            for (vendor, bus, want) in [(1002, 5, true), (0x1002, 5, true), (-1002, 5, false), (0x10de, 5, false), (1002, -1, false)] {
                (a.vendor, a.bus) = (vendor, bus);
                assert_eq!(a.amd_on(5), want, "vendor {vendor} on bus {bus}");
            }
        }
    }
}

enum Vendor {
    Nvidia(Box<Nvml>, nvml::Device),
    Amd(adl::Adl, i32),
    Intel(crate::igcl::Igcl),
    /// Whatever the Direct3D kernel interface reports: the card's own library didn't load.
    Basic,
}

struct Gpu {
    a: Adapter,
    vendor: Vendor,
}

impl Gpu {
    fn open(a: Adapter, safe: bool) -> Gpu {
        let vendor = Self::vendor(&a, safe);
        Gpu { a, vendor }
    }

    /// The maker's own library for this card, if it answers.
    fn vendor(a: &Adapter, safe: bool) -> Vendor {
        let vendor = match a.ids.0 {
            0x10de if !safe => Nvml::load().and_then(|n| n.devices().into_iter().find(|d| d.2 == a.bus).map(|d| d.0).map(|d| Vendor::Nvidia(Box::new(n), d))),
            0x8086 if !safe => crate::igcl::Igcl::open(a.bus).map(Vendor::Intel),
            0x1002 if !safe => adl::Adl::load().and_then(|l| l.index_on_bus(a.bus).map(|i| Vendor::Amd(l, i))),
            _ => None,
        };
        vendor.unwrap_or(Vendor::Basic)
    }

    /// Fills the card's readings. An AMD card's throttle sensors come back as the reasons it can give and its
    /// throttle bits, for the caller to weigh once the card's load is known (that comes from Windows' counters).
    fn sample(&self, s: &mut Sample) -> Option<(u8, u64)> {
        let v = &mut s.v;
        match &self.vendor {
            Vendor::Nvidia(nv, d) => {
                v[m::GPU_EDGE] = nv.temp(*d);
                (v[m::GPU_USE], v[m::GPU_MEM_BUSY]) = nv.util(*d);
                v[m::GPU_SCLK] = nv.clock_mhz(*d, nvml::GRAPHICS);
                v[m::GPU_MCLK] = nv.clock_mhz(*d, nvml::MEM);
                v[m::GPU_W] = nv.power_w(*d);
                v[m::GPU_FAN_PCT] = nv.fan_pct(*d);
                v[m::VRAM] = nv.memory_gb(*d).0;
                s.gpu_cap_w = nv.power_cap_w(*d);
                if let Some(bits) = nv.limit_reasons(*d) {
                    let (now, chip) = nvidia_limit(bits, v[m::GPU_USE]);
                    (s.gpu_thr, s.gpu_limit) = (Throttle { can: NVIDIA_CAN, now }, chip);
                }
            }
            Vendor::Amd(l, i) => {
                // Windows' own readings first: ADL replaces what it reports, and they stay if it stops answering
                self.d3d(v);
                let x = l.sensors(*i)?;
                for (idx, k) in [(m::GPU_SCLK, adl::GFXCLK), (m::GPU_MCLK, adl::MEMCLK), (m::GPU_EDGE, adl::EDGE), (m::GPU_HOT, adl::HOTSPOT), (m::GPU_MEMT, adl::MEM_TEMP)] {
                    if let Some(n) = x[k] {
                        v[idx] = n as f32;
                    }
                }
                // usage stays with Windows' counters (averaged between samples, like Task Manager): ADL's is a snapshot, reported to jump
                // on RX 7000 (LibreHardwareMonitor issue 1285)
                for (idx, k) in [(m::GPU_FAN, adl::FAN_RPM), (m::GPU_FAN_PCT, adl::FAN_PCT), (m::GPU_MEM_BUSY, adl::ACTIVITY_MEM), (m::GPU_MV, adl::GFX_VOLTAGE)] {
                    if let Some(n) = x[k] {
                        v[idx] = n as f32;
                    }
                }
                // RDNA3 and newer report the whole board; older cards the chip
                v[m::GPU_W] = x[adl::BOARD_POWER].or(x[adl::ASIC_POWER]).map_or(f32::NAN, |n| n as f32);
                return Some(adl_throttle(std::array::from_fn(|k| x[adl::THROTTLE_PCT + k]))).filter(|t| t.0 != 0);
            }
            Vendor::Intel(g) => {
                // Windows' own readings first: Intel's replace what they cover, and usage and VRAM stay with Windows' counters
                self.d3d(v);
                let r = g.read()?;
                for (idx, x) in [(m::GPU_EDGE, r.temp), (m::GPU_MEMT, r.vram_temp), (m::GPU_W, r.power_w), (m::GPU_MV, r.voltage_mv), (m::GPU_SCLK, r.clock_mhz), (m::GPU_MCLK, r.vram_mhz), (m::GPU_FAN, r.fan_rpm)] {
                    if x.is_finite() {
                        v[idx] = x;
                    }
                }
                (s.gpu_thr, s.gpu_limit) = (Throttle { can: crate::igcl::LIMITS, now: r.limits }, why_chip(r.limits));
            }
            Vendor::Basic => self.d3d(v),
        }
        None
    }

    /// What Windows' Direct3D kernel interface reports for any card: temperature, fan speed and clocks.
    fn d3d(&self, v: &mut [f32; m::N]) {
        // SAFETY: plain C structs; all-zero is valid
        let (mut perf, mut node): (D3DKMT_ADAPTER_PERFDATA, D3DKMT_NODE_PERFDATA) = unsafe { std::mem::zeroed() };
        if kmt_query(self.a.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) {
            // tenths of a degree; 0 = not reported
            v[m::GPU_EDGE] = if perf.Temperature > 0 { perf.Temperature as f32 / 10.0 } else { f32::NAN };
            v[m::GPU_FAN] = if perf.FanRPM > 0 { perf.FanRPM as f32 } else { f32::NAN };
            v[m::GPU_MCLK] = if perf.MemoryFrequency > 0 { perf.MemoryFrequency as f32 / 1e6 } else { f32::NAN };
        }
        if kmt_query(self.a.handle, KMTQAITYPE_NODEPERFDATA, &mut node) && node.Frequency > 0 {
            v[m::GPU_SCLK] = node.Frequency as f32 / 1e6;
        }
    }
}

impl Drop for adl::Adl {
    fn drop(&mut self) {
        self.close();
    }
}

// ---- the sampler ----

pub struct Sampler {
    sys: sysinfo::System,
    nets: sysinfo::Networks,
    pdh: Option<Pdh>,
    perf: Option<Counter>,
    freq: Option<Counter>,
    core_perf: Option<Counter>,
    /// Every physical drive's read and write rate (PDH instances "0 C:", "1 D: E:"… and "_Total").
    disk_r: Option<Counter>,
    disk_w: Option<Counter>,
    /// The same instances' operations a second, seconds per operation, idle time and queue: `DISK_COUNTERS`.
    disk_more: [Option<Counter>; 6],
    /// The drive numbers the counters listed when this sampler first looked, and for how many looks in a row they
    /// have been others since: a drive was plugged in or pulled out.
    disk_seen: Option<Vec<u32>>,
    disk_moved: u8,
    /// The same for the drives' keys: another drive under an old number.
    key_seen: Option<Vec<String>>,
    key_moved: u8,
    /// The drive number behind each `Info::disks` entry (\\.\PhysicalDriveN), and whether it's a spinning hard drive.
    drives: Vec<(u32, bool)>,
    disk_temps: Vec<f32>,
    /// Each NVMe drive's PCI device node, whose link `disk_links` reads.
    links: Vec<Option<u32>>,
    disk_links: Vec<String>,
    tick: u64,
    gpu_busy: Option<Counter>,
    gpu_mem: Option<Counter>,
    /// Windows' thermal zones (the PC's firmware): why each is throttling and how far, where the PC has any.
    zone_reasons: Option<Counter>,
    zone_limit: Option<Counter>,
    gpu: Option<Gpu>,
    others: Vec<Adapter>,
    /// Metric index behind each entry of `sensors()`.
    sensor_idx: Vec<usize>,
    last: [f32; m::N],
    prev_net: Option<Instant>,
    /// P-core (1), E-core (2) or neither (0) for each logical processor, from Windows' efficiency classes.
    kinds: Vec<u8>,
}

impl Sampler {
    pub fn new(pref: Option<&str>, safe: bool) -> (Sampler, Info) {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_cpu_usage()).with_memory(MemoryRefreshKind::everything()));
        let pdh = Pdh::new();
        let add = |p: &str| pdh.as_ref().and_then(|q| q.add(p));
        let (perf, freq, core_perf) = (add(r"\Processor Information(_Total)\% Processor Performance"), add(r"\Processor Information(_Total)\Processor Frequency"), add(r"\Processor Information(*)\% Processor Performance"));
        let (disk_r, disk_w) = (add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"), add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"));
        let disk_more = DISK_COUNTERS.map(|name| add(&format!(r"\PhysicalDisk(*)\{name}")));
        let (gpu_busy, gpu_mem) = (add(r"\GPU Engine(*)\Utilization Percentage"), add(r"\GPU Adapter Memory(*)\Dedicated Usage"));
        let (zone_reasons, zone_limit) = (add(r"\Thermal Zone Information(*)\Throttle Reasons"), add(r"\Thermal Zone Information(*)\% Passive Limit"));
        if let Some(q) = &pdh {
            q.collect();
        }

        let mut found = adapters();
        let pick = pref.and_then(|k| found.iter().position(|a| a.key == k)).unwrap_or(0);
        let gpu = (pick < found.len()).then(|| Gpu::open(found.remove(pick), safe));
        let mut missing = vec!["CPU temperature and power: Windows only shares them with a kernel driver, which this version doesn't install".to_string()];
        if let Some(g) = &gpu {
            match (g.a.ids.0, &g.vendor) {
                (0x10de, Vendor::Basic) => missing.push(if safe { "NVIDIA readings are off in safe mode".into() } else { "NVIDIA readings need the NVIDIA driver's nvml.dll".into() }),
                (0x8086, Vendor::Basic) => missing.push(if safe { "Intel graphics' own readings are off in safe mode".into() } else { "Temperature, power and fan speed of Intel graphics need a recent Intel graphics driver (Arc, or 11th-generation Core and newer)".into() }),
                (0x1002, Vendor::Basic) => missing.push(if safe { "AMD readings are off in safe mode".into() } else { "AMD readings need AMD Software (the Radeon driver); if it's installed, a test report shows why they're missing".into() }),
                _ => {}
            }
        }
        // Windows tunes the processor through its power plan and has experimental graphics tuning; case fans are Linux-only
        missing.push("Case fans: Linux only for now".into());
        missing.push("Processor power limits and core voltage: Windows only shares them with a kernel driver, which this version doesn't install".into());

        let cpus = sys.cpus();
        let threads = cpus.len();
        let cores = System::physical_core_count().unwrap_or(threads);
        let hklm = HKEY_LOCAL_MACHINE;
        let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        let build: u32 = reg_str(hklm, nt, "CurrentBuild").and_then(|b| b.parse().ok()).unwrap_or(0);
        let product = reg_str(hklm, nt, "ProductName").unwrap_or_else(|| "Windows".into());
        // Windows 11 still calls itself Windows 10 here
        let product = if build >= 22000 { product.replace("Windows 10", "Windows 11") } else { product };
        let bios = r"HARDWARE\DESCRIPTION\System\BIOS";
        let breg = |v: &str| reg_str(hklm, bios, v).unwrap_or_default();
        let drives = physical_drives();
        let nodes = disk_nodes();
        // only NVMe drives (bus 17): a USB or SATA drive's nearest PCI device is its controller, not the drive
        let buses: Vec<(u32, bool)> = drives.iter().map(|(_, d, _)| drive_bus(&d.name).unwrap_or((0, false))).collect();
        let links = drives.iter().zip(&buses).map(|((n, ..), b)| if b.0 == 17 { nodes.get(n).and_then(|&node| pci_node(node)) } else { None }).collect();
        let (dimms, dimm_slots) = memory_modules();
        let nets = sysinfo::Networks::new_with_refreshed_list();
        let g = gpu.as_ref();
        let (gpu_name, gpu_driver) = match g {
            Some(Gpu { vendor: Vendor::Nvidia(nv, d), a }) => (nv.name(*d).unwrap_or_else(|| a.name.clone()), format!("NVIDIA {}", nv.driver_version())),
            Some(g) => (g.a.name.clone(), g.a.driver.clone()),
            None => ("No graphics card found".into(), String::new()),
        };
        let all: Vec<&Adapter> = g.map(|g| &g.a).into_iter().chain(&found).collect();
        let mut info = Info {
            cpu_name: cpus.first().map(|c| crate::sampler::cpu_name(c.brand())).unwrap_or_else(|| "CPU".into()),
            cpu_cores: format!("{cores} cores · {threads} threads"),
            cpu_limit_c: f32::NAN,
            cpu_limit_est: false,
            cpu_max_mhz: f32::NAN,
            gpu_name,
            gpu_vendor: g.map_or("", |g| board_vendor(g.a.ids.2)).to_string(),
            gpu_ids: g.map(|g| format!("{:04x}:{:04x} rev {:02x} · board {:04x}:{:04x}", g.a.ids.0, g.a.ids.1, g.a.ids.4, g.a.ids.2, g.a.ids.3)).unwrap_or_default(),
            gpu_driver,
            gpu_dev: None,
            gpu_link: None,
            vbios: String::new(),
            vram_total_gb: g.map_or(f32::NAN, |g| g.a.vram_total as f32 / 1073741824.0),
            vram_vendor: String::new(),
            gpus: all.iter().map(|a| (a.key.clone(), format!("{}{}", a.name, if a.integrated { " (integrated)" } else { "" }))).collect(),
            gpu_key: g.map(|g| g.a.key.clone()).unwrap_or_default(),
            board: format!("{} {}", breg("BaseBoardManufacturer"), breg("BaseBoardProduct")).trim().to_string(),
            bios: format!("{} ({})", breg("BIOSVersion"), breg("BIOSReleaseDate")),
            os: format!("{product} {}", reg_str(hklm, nt, "DisplayVersion").unwrap_or_default()).trim().to_string(),
            kernel: format!("build {build}.{}", reg_dword(hklm, nt, "UBR").unwrap_or(0)),
            disks: {
                let mut list: Vec<Disk> = drives.iter().zip(&buses).map(|(d, &b)| Disk { kind: crate::format::bus_kind(b), ..d.1.clone() }).collect();
                crate::drivekey::dedup(list.iter_mut().map(|d| &mut d.key));
                list
            },
            dimms,
            dimm_slots,
            nics: nets.iter().filter(|(_, n)| n.mac_address().0 != [0; 6]).map(|(name, _)| name.clone()).collect(),
            fan_headers: Vec::new(),
            missing,
            throttle_notes: Default::default(),
        };
        let mut s = Sampler {
            sys,
            nets,
            pdh,
            perf,
            freq,
            core_perf,
            disk_r,
            disk_w,
            disk_more,
            disk_seen: None,
            disk_moved: 0,
            key_seen: None,
            key_moved: 0,
            drives: drives.iter().map(|d| (d.0, d.2)).collect(),
            disk_temps: Vec::new(),
            links,
            disk_links: Vec::new(),
            tick: 0,
            gpu_busy,
            gpu_mem,
            zone_reasons,
            zone_limit,
            gpu,
            others: found,
            sensor_idx: Vec::new(),
            last: [f32::NAN; m::N],
            prev_net: None,
            kinds: crate::powerplan::kinds(),
        };
        // the Sensors page lists what this PC actually reports
        let probe = s.sample(false, None);
        // Intel's power is the difference of two energy readings: none yet, but it has its row
        let intel_w = matches!(&s.gpu, Some(Gpu { vendor: Vendor::Intel(g), .. }) if g.has_power());
        s.sensor_idx = SENSORS.iter().map(|x| x.2).filter(|i| probe.v[*i].is_finite() || (intel_w && *i == m::GPU_W)).collect();
        // where throttle reasons come from on this PC, or why there are none, going by what the first reading gave.
        // Zones are the PC's, not the processor's: having them is no word on the processor either way
        let zones = s.pdh.as_ref().is_some_and(|q| !q.array(s.zone_reasons).is_empty() || !q.array(s.zone_limit).is_empty());
        let cpu_note = if zones {
            "Windows doesn't pass on the processor's own throttling, only when a thermal zone of this PC (heat control by its firmware) is limiting the devices it controls. When a zone does limit, that is shown and recorded here as the zone's, not as the processor's own throttling."
        } else {
            "Windows only passes on throttling that the PC's firmware reports as a thermal zone, and this PC has none. Anything more needs a kernel driver, which Cinder doesn't install."
        };
        let gpu_note = match (s.gpu.as_ref().map(|g| &g.vendor), probe.gpu_thr.can != 0) {
            (None, _) => "No graphics card found.",
            (Some(Vendor::Nvidia(..)), true) => "Read from NVIDIA's driver (its clock event reasons).",
            (Some(Vendor::Nvidia(..)), false) => "NVIDIA's driver doesn't say what limits this card.",
            (Some(Vendor::Amd(..)), true) => "Read from AMD's driver (its throttling sensors).",
            (Some(Vendor::Amd(..)), false) => "AMD's driver has no throttling sensors for this card.",
            (Some(Vendor::Intel(_)), true) => "Read from Intel's graphics driver (its limit flags).",
            (Some(Vendor::Intel(_)), false) => "Intel's graphics driver didn't say what limits this card.",
            (Some(Vendor::Basic), _) => "The card's own driver library isn't loaded, and Windows itself doesn't say what limits a graphics card.",
        };
        info.throttle_notes = [cpu_note.into(), gpu_note.into()];
        (s, info)
    }

    /// Opens the shown card's driver library again: after a driver update without a restart the old session answers
    /// nothing. Only the library: the card shown, the history and the sensor list stay.
    pub fn reopen_gpu(&mut self, safe: bool) {
        if let Some(g) = &mut self.gpu {
            g.vendor = Vendor::Basic; // closed first: NVML counts its sessions, and a second one would reuse the dead one
            g.vendor = Gpu::vendor(&g.a, safe);
        }
    }

    /// shortcut: nothing is carried from `_old` when the hardware is found again in the middle of a run. The new
    /// sampler's counter query starts on its own (`new`), so its first sample's drive rates, operations and response
    /// times are of the short time since the query was made (or not reported), not of the whole second; the bytes
    /// are exact wherever the drive has byte counters. Hand the old query and its counters over if that second ever
    /// shows.
    pub fn carry(&mut self, _old: &Sampler) {}

    /// The NVIDIA card's tuning controls (reading them needs no administrator; NVIDIA tuning's task applies them).
    pub fn nv_tune(&self) -> Option<crate::tune::NvState> {
        let Some(Gpu { a, vendor: Vendor::Nvidia(nv, d) }) = &self.gpu else { return None };
        let pci = nv.devices().into_iter().find(|x| x.2 == a.bus)?.1;
        Some(crate::tune::nv_state(nv, *d, &pci))
    }

    pub fn sample(&mut self, _read_fans: bool, _helper_cpu_w: Option<f32>) -> Sample {
        let now = Instant::now();
        let mut s = Sample { t: crate::sampler::clock(now), ..Sample::default() };
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        if let Some(q) = &self.pdh {
            q.collect();
        }
        let pdh = self.pdh.as_ref();
        let val = |c: Option<Counter>| pdh.map_or(f32::NAN, |q| q.value(c));
        let base = val(self.freq);
        // per-core "% of base clock", e.g. 130 = boosting to 1.3× the rated frequency
        let mut core_perf: Vec<((u32, u32), f64)> = pdh.map_or_else(Vec::new, |q| q.array(self.core_perf)).into_iter().filter_map(|(n, x)| {
            let (a, b) = n.split_once(',')?;
            Some(((a.parse().ok()?, b.parse().ok()?), x))
        }).collect();
        core_perf.sort_by_key(|c| c.0);
        s.cores = self.sys.cpus().iter().enumerate().map(|(i, c)| Core {
            mv: f32::NAN,
            usage: c.cpu_usage(),
            mhz: core_perf.get(i).map_or(f32::NAN, |p| p.1 as f32 * base / 100.0),
            temp: f32::NAN,
            kind: self.kinds.get(i).copied().unwrap_or(0),
        }).collect();
        let v = &mut s.v;
        v[m::CPU_USE] = self.sys.global_cpu_usage();
        v[m::CPU_MHZ] = val(self.perf) * base / 100.0;
        v[m::CPU_MHZ_MAX] = s.cores.iter().map(|c| c.mhz).fold(f32::NAN, f32::max);
        let gib = 1073741824.0;
        s.ram_total_gb = self.sys.total_memory() as f32 / gib;
        v[m::RAM] = (self.sys.total_memory() - self.sys.available_memory()) as f32 / gib;
        s.swap_total_gb = self.sys.total_swap() as f32 / gib;
        s.swap_used_gb = self.sys.used_swap() as f32 / gib;
        let rows = |c: Option<Counter>| pdh.map_or_else(Vec::new, |q| q.array(c));
        let (dr, dw) = (rows(self.disk_r), rows(self.disk_w));
        let mbs = |rows: &[(String, f64)], pick: &dyn Fn(&str) -> bool| rows.iter().find(|r| pick(&r.0)).map_or(f32::NAN, |r| r.1 as f32 / 1e6);
        v[m::DISK_R] = mbs(&dr, &|n| n == "_Total");
        v[m::DISK_W] = mbs(&dw, &|n| n == "_Total");
        s.disk_io = self.drives.iter().map(|&(d, _)| [&dr, &dw].map(|rows| mbs(rows, &|n| drive_number(n) == Some(d)))).collect();
        let more = self.disk_more.map(rows);
        s.disk_stat = self.drives.iter().map(|&(d, spins)| {
            let [reads, writes, read_s, write_s, idle, queue] = [0, 1, 2, 3, 4, 5].map(|k: usize| more[k].iter().find(|r| drive_number(&r.0) == Some(d)).map_or(f64::NAN, |r| r.1));
            // shortcut: no byte counters for a spinning hard drive. Nothing says that opening one to ask leaves a
            // sleeping drive asleep, and Cinder has never been run against one to see; ask them too once it has.
            let bytes = if spins { None } else { with_drive(d, disk_bytes).flatten() };
            crate::storage::pdh_stat(reads, writes, read_s, write_s, idle, queue, bytes)
        }).collect();
        // a temperature is a SMART query: every 10 s is plenty, as on Linux, and never a hard drive's (see spins)
        if self.tick % 10 == 0 {
            self.disk_temps = self.drives.iter().map(|&(d, spins)| if spins { f32::NAN } else { with_drive(d, |h| drive_temp(h).0).unwrap_or(f32::NAN) }).collect();
            self.disk_links = self.links.iter().map(|l| l.map_or_else(String::new, pci_link)).collect();
            // a drive plugged in or pulled out changes the counters' instances: the hardware is found again
            // (procio.rs passes this on). Two looks in a row, so one failed read of the counters isn't a new drive.
            let mut listed: Vec<u32> = dr.iter().filter_map(|r| drive_number(&r.0)).collect();
            listed.sort_unstable();
            (self.disk_seen, self.disk_moved) = drives_moved(self.disk_seen.take(), self.disk_moved, listed);
            // Windows hands an unplugged drive's number to the next one plugged in, and between two looks the
            // counters never list other numbers: the key says whether it is still the same drive.
            // shortcut: a spinning hard drive isn't asked (see `spins`), so one swapped for another under its number
            // goes unnoticed until Cinder restarts; ask them too once opening one is known to leave it asleep
            let keys: Vec<String> = self.drives.iter().filter(|d| !d.1).map(|&(d, _)| physical_drive(d).map_or_else(String::new, |(disk, _)| disk.key)).collect();
            (self.key_seen, self.key_moved) = drives_moved(self.key_seen.take(), self.key_moved, keys);
            if self.disk_moved >= 2 || self.key_moved >= 2 {
                DRIVES_CHANGED.store(true, Relaxed);
            }
        }
        self.tick += 1;
        s.disk_temps = self.disk_temps.clone();
        s.disk_links = self.disk_links.clone();
        self.nets.refresh(true);
        if let Some(t) = self.prev_net {
            let dt = now.duration_since(t).as_secs_f32().max(0.05);
            v[m::NET_RX] = self.nets.iter().map(|(_, n)| n.received() as f32).sum::<f32>() / 1e6 / dt;
            v[m::NET_TX] = self.nets.iter().map(|(_, n)| n.transmitted() as f32).sum::<f32>() / 1e6 / dt;
        }
        self.prev_net = Some(now);

        let values = |c: Option<Counter>| -> Vec<f64> { pdh.map_or_else(Vec::new, |q| q.array(c)).into_iter().map(|z| z.1).collect() };
        (s.cpu_thr, s.cpu_limit) = zone_throttle(&values(self.zone_reasons), &values(self.zone_limit));
        if let Some(g) = &self.gpu {
            let amd = g.sample(&mut s);
            let luid = g.a.luid.as_str();
            let v = &mut s.v;
            if v[m::GPU_USE].is_nan() {
                v[m::GPU_USE] = engine_busy(&pdh.map_or_else(Vec::new, |q| q.array(self.gpu_busy)), false).get(luid).map_or(f32::NAN, |x| *x as f32);
                // NVIDIA's reasons were weighed before this load was known: an idle card's hold nothing back
                if matches!(g.vendor, Vendor::Nvidia(..)) && v[m::GPU_USE] < 15.0 {
                    (s.gpu_thr.now, s.gpu_limit) = (0, None);
                }
            }
            if v[m::VRAM].is_nan() {
                let mem = pdh.map_or_else(Vec::new, |q| q.array(self.gpu_mem));
                v[m::VRAM] = mem.iter().filter(|(n, _)| luid_of(n).as_deref() == Some(luid)).map(|(_, b)| *b as f32).sum::<f32>() / gib;
            }
            if let Some((can, bits)) = amd {
                let (now, chip) = amd_limit(bits, &s.v);
                (s.gpu_thr, s.gpu_limit) = (Throttle { can, now }, chip);
            }
        }
        let v = &mut s.v;
        let mut parts = vec![("GPU".to_string(), v[m::GPU_W])];
        parts.retain(|p| p.1.is_finite());
        if !parts.is_empty() {
            v[m::TOTAL_W] = parts.iter().map(|p| p.1).sum();
        }
        s.power_parts = parts;
        self.last = s.v;
        s
    }

    pub fn sensors(&self) -> Vec<Sensor> {
        let gpu = self.gpu.as_ref().map_or("Graphics".to_string(), |g| format!("Graphics ({})", g.a.name));
        self.sensor_idx.iter().filter_map(|i| SENSORS.iter().find(|x| x.2 == *i)).map(|(label, unit, idx)| {
            let chip = if *idx == m::CPU_USE || *idx == m::CPU_MHZ { "Processor" } else if *idx == m::RAM { "Memory" } else { gpu.as_str() };
            Sensor::new(chip, label, unit)
        }).collect()
    }

    pub fn refresh_sensors(&mut self, list: &mut [Sensor]) {
        for (s, idx) in list.iter_mut().zip(&self.sensor_idx) {
            s.update(self.last[*idx]);
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        for a in self.gpu.iter().map(|g| &g.a).chain(&self.others) {
            close_adapter(a.handle);
        }
    }
}

/// What the Sensors page can show on Windows: label, unit, metric.
const SENSORS: [(&str, &str, usize); 15] = [
    ("Usage", "%", m::CPU_USE),
    ("Effective clock", "MHz", m::CPU_MHZ),
    ("Used", "GB", m::RAM),
    ("Temperature", "°C", m::GPU_EDGE),
    ("Hotspot", "°C", m::GPU_HOT),
    ("Memory temperature", "°C", m::GPU_MEMT),
    ("Usage", "%", m::GPU_USE),
    ("Memory controller", "%", m::GPU_MEM_BUSY),
    ("Core clock", "MHz", m::GPU_SCLK),
    ("Memory clock", "MHz", m::GPU_MCLK),
    ("Power", "W", m::GPU_W),
    ("Core voltage", "mV", m::GPU_MV),
    ("Fan", "RPM", m::GPU_FAN),
    ("Fan", "%", m::GPU_FAN_PCT),
    ("VRAM used", "GB", m::VRAM),
];

// ---- drives ----

/// Runs `f` on \\.\PhysicalDriveN opened for queries only: no read or write access, so no administrator rights.
fn with_drive<T>(n: u32, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    open_device(&format!(r"\\.\PhysicalDrive{n}"), f)
}

/// Runs `f` on a device (\\.\PhysicalDrive1, \\.\D:) opened for queries only.
fn open_device<T>(path: &str, f: impl FnOnce(HANDLE) -> T) -> Option<T> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    let path = wide(path);
    // SAFETY: a NUL-terminated path; the handle is closed below
    let h = unsafe { CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
    if h == INVALID_HANDLE_VALUE || h.is_null() {
        return None;
    }
    let out = f(h);
    // SAFETY: our own handle, closed once
    unsafe { CloseHandle(h) };
    Some(out)
}

/// DeviceIoControl with `input` in and the answer in `out`; false on any failure.
fn ioctl(h: HANDLE, code: u32, input: &[u8], out: &mut [u8]) -> bool {
    let mut got = 0u32;
    // SAFETY: both buffers outlive the call and their lengths match
    unsafe { windows_sys::Win32::System::IO::DeviceIoControl(h, code, input.as_ptr().cast(), input.len() as u32, out.as_mut_ptr().cast(), out.len() as u32, &mut got, null_mut()) != 0 }
}

/// The PhysicalDisk counters read beside the two byte rates, in the order `storage::pdh_stat` takes them. The names
/// are the English ones, which `PdhAddEnglishCounterW` takes on every display language.
const DISK_COUNTERS: [&str; 6] = ["Disk Reads/sec", "Disk Writes/sec", "Avg. Disk sec/Read", "Avg. Disk sec/Write", "% Idle Time", "Avg. Disk Queue Length"];

/// Bytes read and written on an open drive so far (IOCTL_DISK_PERFORMANCE, which needs no access rights and asks
/// Windows, not the drive). Never IOCTL_DISK_PERFORMANCE_OFF: other programs' counters depend on them staying on.
fn disk_bytes(h: HANDLE) -> Option<[u64; 2]> {
    let mut b = [0u8; 96];
    ioctl(h, windows_sys::Win32::System::Ioctl::IOCTL_DISK_PERFORMANCE, &[], &mut b).then(|| crate::storage::disk_performance(&b)).flatten()
}

/// Set when the drives the counters list are no longer the ones this sampler started with.
static DRIVES_CHANGED: AtomicBool = AtomicBool::new(false);

/// Whether a drive was plugged in or pulled out since this was last asked: the caller has the hardware found again.
pub fn drives_changed() -> bool {
    DRIVES_CHANGED.swap(false, Relaxed)
}

/// The drives first listed (their numbers, or their keys) and how many looks in a row have listed others, after one
/// more look. An empty list is a failed read, not a PC without drives.
fn drives_moved<T: PartialEq>(first: Option<Vec<T>>, looks: u8, listed: Vec<T>) -> (Option<Vec<T>>, u8) {
    match first {
        _ if listed.is_empty() => (first, looks),
        None => (Some(listed), 0),
        Some(f) if f == listed => (Some(f), 0),
        Some(f) => (Some(f), looks.saturating_add(1)),
    }
}

/// IOCTL_STORAGE_QUERY_PROPERTY for one standard property: STORAGE_PROPERTY_QUERY's 12 bytes.
fn storage_query(h: HANDLE, property: i32, out: &mut [u8]) -> bool {
    let mut q = [0u8; 12]; // QueryType 0 = PropertyStandardQuery
    q[..4].copy_from_slice(&property.to_le_bytes());
    ioctl(h, windows_sys::Win32::System::Ioctl::IOCTL_STORAGE_QUERY_PROPERTY, &q, out)
}

/// Every physical drive: its number, what the System page and Overview show, and whether it spins.
/// shortcut: drive numbers 0-31; look further if a tester has more drives than that.
fn physical_drives() -> Vec<(u32, Disk, bool)> {
    (0..32).filter_map(|n| physical_drive(n).map(|(d, spins)| (n, d, spins))).collect()
}

/// \\.\PhysicalDriveN as it is now, and whether it's left alone as a spinning hard drive is: it says it spins, or
/// won't say (`health::may_spin`). An empty card reader reports no size: None.
pub fn physical_drive(n: u32) -> Option<(Disk, bool)> {
    use windows_sys::Win32::System::Ioctl::{IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty};
    with_drive(n, |h| {
        // DISK_GEOMETRY_EX: the size follows the 24-byte DISK_GEOMETRY
        let mut geo = [0u8; 256];
        let size = if ioctl(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geo) { i64::from_le_bytes(geo[24..32].try_into().unwrap_or_default()) } else { 0 };
        let mut desc = [0u8; 1024];
        let model = if storage_query(h, StorageDeviceProperty, &mut desc) { drive_model(&desc) } else { String::new() };
        // STORAGE_DEVICE_DESCRIPTOR's BusType, and the question `spins` asks, again, to tell "no" from no answer
        let bus = u32::from_le_bytes(desc[28..32].try_into().unwrap_or_default());
        let spins = spins(h) || crate::health::may_spin(false, storage_query(h, StorageDeviceSeekPenaltyProperty, &mut [0u8; 12]), bus);
        let warn_c = if spins { None } else { drive_temp(h).1 };
        let key = crate::drivekey::windows_key(crate::drivekey::salt(), &desc, &model, size.max(0) as u64);
        (size > 0).then(|| (Disk { name: format!("Drive {n}"), model, size_gb: size as f32 / 1e9, warn_c, kind: "", key }, spins))
    })
    .flatten()
}

/// A spinning hard drive: it says moving its heads costs time (DEVICE_SEEK_PENALTY_DESCRIPTOR's IncursSeekPenalty).
/// Cinder never asks one for its temperature: some restart their spin-down timer on each query, so they'd never
/// spin down while Cinder runs.
fn spins(h: HANDLE) -> bool {
    use windows_sys::Win32::System::Ioctl::StorageDeviceSeekPenaltyProperty;
    let mut b = [0u8; 12];
    storage_query(h, StorageDeviceSeekPenaltyProperty, &mut b) && b[8] != 0
}

/// "Drive N"'s bus (STORAGE_DEVICE_DESCRIPTOR's BusType: 17 NVMe, 11 SATA, 7 USB…) and whether it spins: property
/// queries only, no SMART.
pub fn drive_bus(drive: &str) -> Option<(u32, bool)> {
    use windows_sys::Win32::System::Ioctl::StorageDeviceProperty;
    with_drive(drive.strip_prefix("Drive ")?.parse().ok()?, |h| {
        let mut desc = [0u8; 1024];
        let bus = if storage_query(h, StorageDeviceProperty, &mut desc) { u32::from_le_bytes(desc[28..32].try_into().unwrap_or_default()) } else { 0 };
        (bus, spins(h))
    })
}

/// Used and total GB of a lettered volume ("D:\").
pub fn space(root: &str) -> Option<(f32, f32)> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: a NUL-terminated path and two numbers to fill
    let ok = unsafe { GetDiskFreeSpaceExW(wide(root).as_ptr(), null_mut(), &mut total, &mut free) } != 0;
    ok.then(|| (total.saturating_sub(free) as f32 / 1e9, total as f32 / 1e9))
}

/// A volume's GUID path ("\\?\Volume{…}\") from its root ("D:\"): unlike a letter, it stays with its volume.
pub fn volume_guid(root: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    let mut b = [0u16; 64]; // 50 characters is the most it writes
    // SAFETY: a NUL-terminated path, and the buffer's own length
    (unsafe { GetVolumeNameForVolumeMountPointW(wide(root).as_ptr(), b.as_mut_ptr(), b.len() as u32) } != 0).then(|| from_wide(&b))
}

/// The lettered local volumes ("D:\") on "Drive N" (Info.disks' name), from each volume's disk extents.
pub fn drive_letters(drive: &str) -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS};
    let Some(n) = drive.strip_prefix("Drive ").and_then(|n| n.parse().ok()) else { return Vec::new() };
    // SAFETY: plain query
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .map(|c| format!("{}:\\", c as char))
        .enumerate()
        .filter(|(i, root)| {
            // DRIVE_REMOVABLE or DRIVE_FIXED: network and optical drives are skipped before they're opened
            // SAFETY: a NUL-terminated path
            mask & (1 << i) != 0 && matches!(unsafe { GetDriveTypeW(wide(root).as_ptr()) }, 2 | 3) && {
                let mut b = [0u8; 8 + 24 * 8];
                open_device(&format!(r"\\.\{}", root.trim_end_matches('\\')), |h| ioctl(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut b)) == Some(true) && on_drive(&b, n)
            }
        })
        .map(|(_, root)| root)
        .collect()
}

/// Whether a VOLUME_DISK_EXTENTS answer has a piece on drive `n`: a count, then 24-byte DISK_EXTENTs from byte 8,
/// each starting with its drive number.
fn on_drive(b: &[u8], n: u32) -> bool {
    let at = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes(x.try_into().unwrap_or_default()));
    (0..at(0).unwrap_or(0) as usize).take_while(|i| 8 + 24 * i < b.len()).any(|i| at(8 + 24 * i) == Some(n))
}

/// "Samsung SSD 980 PRO 2TB" from a STORAGE_DEVICE_DESCRIPTOR. NVMe and SATA drives put the whole name in the
/// product; USB enclosures split it. The serial number beside them is read only by `drivekey::windows_key`, which
/// hashes it into the drive's key and drops it.
fn drive_model(b: &[u8]) -> String {
    let at = |o: usize| b.get(o..o + 4).map_or(0, |x| u32::from_le_bytes(x.try_into().unwrap_or_default())) as usize;
    let text = |off: usize| {
        let r = if off == 0 { &[][..] } else { b.get(off..).unwrap_or_default() };
        String::from_utf8_lossy(&r[..r.iter().position(|c| *c == 0).unwrap_or(r.len())]).trim().to_string()
    };
    // VendorIdOffset and ProductIdOffset
    let (vendor, product) = (text(at(12)), text(at(16)));
    if vendor.is_empty() || ["ATA", "NVMe"].contains(&vendor.as_str()) || product.starts_with(&vendor) { product } else { format!("{vendor} {product}") }
}

/// A drive's temperature and its own warning temperature (°C), from StorageDeviceTemperatureProperty: NaN and None
/// when the drive or its driver (RAID, some USB bridges) doesn't say.
fn drive_temp(h: HANDLE) -> (f32, Option<f32>) {
    use windows_sys::Win32::System::Ioctl::StorageDeviceTemperatureProperty;
    let mut b = [0u8; 512];
    if !storage_query(h, StorageDeviceTemperatureProperty, &mut b) {
        return (f32::NAN, None);
    }
    // STORAGE_TEMPERATURE_DATA_DESCRIPTOR's WarningTemperature, InfoCount and first reading's Temperature, read as
    // bytes: its BOOLEAN fields could hold values a Rust bool can't
    let at = |o: usize| i16::from_le_bytes([b[o], b[o + 1]]) as f32;
    let (warn, t) = (at(10), at(26));
    (if at(12) > 0.0 && (1.0..=150.0).contains(&t) { t } else { f32::NAN }, (40.0..=110.0).contains(&warn).then_some(warn))
}

/// Each disk's device node by its drive number (\\.\PhysicalDriveN), from the disk interfaces SetupAPI lists.
fn disk_nodes() -> HashMap<u32, u32> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows_sys::Win32::System::Ioctl::{GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER};
    let mut out = HashMap::new();
    // SAFETY: a plain query; the list is destroyed below
    let set = unsafe { SetupDiGetClassDevsW(&GUID_DEVINTERFACE_DISK, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
    if set == -1 {
        return out;
    }
    for i in 0..64 {
        // SAFETY: plain C structs, zeroed with their sizes set as SetupAPI wants
        let mut itf: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
        itf.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        // SAFETY: the list and interface struct above
        if unsafe { SetupDiEnumDeviceInterfaces(set, null(), &GUID_DEVINTERFACE_DISK, i, &mut itf) } == 0 {
            break;
        }
        // SP_DEVICE_INTERFACE_DETAIL_DATA_W: its size, then the interface's path from byte 4
        let mut buf = [0u32; 512];
        buf[0] = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        // SAFETY: as above
        let mut dev: SP_DEVINFO_DATA = unsafe { std::mem::zeroed() };
        dev.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
        // SAFETY: the buffer is 4-byte aligned and its length is passed
        if unsafe { SetupDiGetDeviceInterfaceDetailW(set, &itf, buf.as_mut_ptr().cast(), (buf.len() * 4) as u32, null_mut(), &mut dev) } == 0 {
            continue;
        }
        // SAFETY: the same buffer read as UTF-16, from the path on
        let path = from_wide(unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>().add(2), buf.len() * 2 - 2) });
        // STORAGE_DEVICE_NUMBER: DeviceType, then DeviceNumber
        let number = open_device(&path, |h| {
            let mut b = [0u8; 12];
            ioctl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut b).then(|| u32::from_le_bytes([b[4], b[5], b[6], b[7]]))
        });
        if let Some(Some(n)) = number {
            out.insert(n, dev.DevInst);
        }
    }
    // SAFETY: our own list, destroyed once
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    out
}

/// One of a PCI device's link properties (DEVPKEY_PciDevice_*: 9 speed now, 10 width now, 11 max speed, 12 max width;
/// windows-sys has the keys only under its WiFi feature).
fn pci_prop(node: u32, pid: u32) -> Option<u32> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_DevNode_PropertyW, CR_SUCCESS};
    let key = windows_sys::Win32::Foundation::DEVPROPKEY { fmtid: windows_sys::core::GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid };
    let (mut ty, mut v, mut size) = (0u32, 0u32, 4u32);
    // SAFETY: a 4-byte buffer and its size
    let ok = unsafe { CM_Get_DevNode_PropertyW(node, &key, &mut ty, (&raw mut v).cast(), &mut size, 0) } == CR_SUCCESS;
    (ok && size == 4).then_some(v)
}

/// The PCI device holding an NVMe disk's link: the first node up from the disk that has link properties (the disk's
/// parent is the NVMe controller, or a storage node under it).
fn pci_node(mut node: u32) -> Option<u32> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_Get_Parent, CR_SUCCESS};
    for _ in 0..4 {
        let mut parent = 0;
        // SAFETY: plain query
        if unsafe { CM_Get_Parent(&mut parent, node, 0) } != CR_SUCCESS {
            return None;
        }
        node = parent;
        if pci_prop(node, 11).is_some() {
            return Some(node);
        }
    }
    None
}

/// A PCI device's link, as `pcie_link` words it.
fn pci_link(node: u32) -> String {
    crate::sampler::pci_link_codes(|pid| pci_prop(node, pid))
}

/// Installed memory modules and slots, from the SMBIOS tables the firmware hands Windows (no administrator rights).
fn memory_modules() -> (Vec<crate::sampler::Dimm>, u32) {
    use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
    // SAFETY: a size query, then a buffer of that size
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, null_mut(), 0) };
    let mut b = vec![0u8; n as usize];
    if n < 8 || unsafe { GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr(), n) } != n {
        return (Vec::new(), 0);
    }
    // RawSMBIOSData: version bytes and the table's length, then the table
    let len = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    crate::smbios::memory(b.get(8..8 + len).unwrap_or(&b[8..]))
}

/// The drive number a PhysicalDisk counter instance starts with ("1 D: E:" → 1); "_Total" has none.
fn drive_number(instance: &str) -> Option<u32> {
    instance.split_whitespace().next()?.parse().ok()
}

// ---- processes ----

pub struct ProcSampler {
    sys: sysinfo::System,
    me: Option<sysinfo::Uid>,
    pdh: Option<Pdh>,
    busy: Option<Counter>,
    vram: Option<Counter>,
    ncpu: f32,
}

impl ProcSampler {
    pub fn new() -> Self {
        let pdh = Pdh::new();
        let busy = pdh.as_ref().and_then(|q| q.add(r"\GPU Engine(*)\Utilization Percentage"));
        let vram = pdh.as_ref().and_then(|q| q.add(r"\GPU Process Memory(*)\Dedicated Usage"));
        ProcSampler { sys: sysinfo::System::new(), me: None, pdh, busy, vram, ncpu: std::thread::available_parallelism().map_or(1, |n| n.get()) as f32 }
    }

    pub fn sample(&mut self) -> Vec<Proc> {
        use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_cpu().with_memory().with_user(UpdateKind::OnlyIfNotSet));
        if self.me.is_none() {
            self.me = sysinfo::get_current_pid().ok().and_then(|p| self.sys.process(p)).and_then(|p| p.user_id().cloned());
        }
        let (mut busy, mut vram) = (HashMap::new(), HashMap::<String, f64>::new());
        if let Some(q) = &self.pdh {
            q.collect();
            busy = engine_busy(&q.array(self.busy), true);
            for (name, bytes) in q.array(self.vram) {
                if let Some(pid) = name.strip_prefix("pid_").and_then(|r| r.split('_').next()) {
                    *vram.entry(pid.to_string()).or_default() += bytes;
                }
            }
        }
        self.sys.processes().iter().map(|(pid, p)| {
            let key = pid.as_u32().to_string();
            Proc {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().trim_end_matches(".exe").to_string(),
                cpu: p.cpu_usage() / self.ncpu,
                mem_mb: p.memory() as f32 / 1048576.0,
                gpu: busy.get(&key).map_or(0.0, |x| *x as f32),
                vram_mb: vram.get(&key).map_or(0.0, |x| *x as f32 / 1048576.0),
                mine: self.me.is_some() && p.user_id() == self.me.as_ref(),
            }
        }).filter(|p| p.pid != 0).collect()
    }
}

// ---- desktop integration ----

/// Libraries loaded by name (Direct3D, Vulkan, vendor drivers) come from System32 only, never from the folder
/// Cinder runs from: a portable copy may sit in Downloads next to a planted DLL. If a graphics driver can't cope,
/// the failed start puts the next one in safe mode.
pub fn system_dlls_only() {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    // SAFETY: plain call, before any other thread exists
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// Lets `--self-test` and `--help` print to the terminal that started Cinder (it's a windowed program).
pub fn attach_console() {
    use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, System::Console::*};
    // SAFETY: plain calls; AttachConsole fails harmlessly when there's no parent console
    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        // `cinder --self-test > out.txt` or a pipe already gave us somewhere to write: keep it
        if out.is_null() || out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Local time as [year, month, day, hour, minute, second].
pub fn local_time() -> [u32; 6] {
    // SAFETY: fills the struct
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond].map(u32::from)
}

pub fn uptime_s() -> u64 {
    // SAFETY: plain call
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() / 1000 }
}

const NO_WINDOW: u32 = 0x0800_0000;

/// A Windows program by full path: a bare name would be searched for in Cinder's own folder first.
pub fn quiet(exe: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut buf = [0u16; 260];
    // SAFETY: the buffer and its length match
    let n = unsafe { windows_sys::Win32::System::SystemInformation::GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    // never a bare name, which Windows would also look for in the current folder
    let windir = if n == 0 || n > buf.len() { r"C:\Windows".into() } else { std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n])) };
    let mut c = std::process::Command::new(windir.join(exe));
    c.creation_flags(NO_WINDOW);
    c
}

/// Windows' own curl (in System32 since Windows 10 1803), for the speed test.
pub fn curl() -> std::process::Command {
    quiet(r"System32\curl.exe")
}

/// Network adapters with an address. shortcut: no Wi-Fi signal on Windows; read it from WlanQueryInterface if
/// testers miss it.
pub fn net_adapters() -> Vec<crate::net::Adapter> {
    let nets = sysinfo::Networks::new_with_refreshed_list();
    let details = adapter_details();
    let mut out: Vec<crate::net::Adapter> = nets
        .iter()
        .filter(|(name, n)| !name.starts_with("Loopback") && n.mac_address() != sysinfo::MacAddr::UNSPECIFIED)
        .map(|(name, n)| {
            let ips: Vec<std::net::IpAddr> = n.ip_networks().iter().map(|ip| ip.addr).collect();
            let lower = name.to_lowercase();
            let d = details.get(name).cloned().unwrap_or_default();
            crate::net::Adapter {
                name: name.clone(),
                // by its name only if Windows didn't say
                wifi: if details.contains_key(name) { d.wifi } else { ["wi-fi", "wifi", "wireless", "wlan"].iter().any(|w| lower.contains(w)) },
                link_mbps: d.link_mbps,
                model: d.model,
                gateway: d.gateway,
                up: ips.iter().any(|a| a.is_ipv4() && !a.is_unspecified() && !a.to_string().starts_with("169.254.")),
                ipv4: ips.iter().filter(|a| a.is_ipv4()).map(|a| a.to_string()).collect(),
                ipv6: ips.iter().filter(|a| a.is_ipv6()).map(|a| a.to_string()).collect(),
                rx: n.total_received(),
                tx: n.total_transmitted(),
                ..Default::default()
            }
        })
        .collect();
    out.sort_by(|a, b| b.up.cmp(&a.up).then_with(|| a.name.cmp(&b.name)));
    out
}

/// What GetAdaptersAddresses knows about each adapter (Wi-Fi or not, link speed, the hardware's name, the IPv4
/// router), by its friendly name: the name sysinfo lists it under.
fn adapter_details() -> HashMap<String, crate::net::Adapter> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN};
    let mut out = HashMap::new();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    let mut buf: Vec<u64> = Vec::new();
    // the list can grow between the sizing call and the next: try a few times
    for _ in 0..3 {
        buf = vec![0u64; size as usize / 8 + 1];
        // SAFETY: the buffer holds `size` bytes, 8-byte aligned
        match unsafe { GetAdaptersAddresses(AF_UNSPEC as u32, flags, null(), buf.as_mut_ptr().cast(), &mut size) } {
            0 => break,
            111 => buf.clear(), // ERROR_BUFFER_OVERFLOW: `size` now says how much it needs
            _ => return out,
        }
    }
    let text = |w: *mut u16| {
        if w.is_null() {
            return String::new();
        }
        // SAFETY: a NUL-terminated string inside `buf`
        unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(w, (0..).take_while(|&k| *w.add(k) != 0).count())) }
    };
    let mut p = if buf.is_empty() { null() } else { buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>() };
    while !p.is_null() {
        // SAFETY: nodes of the list GetAdaptersAddresses wrote into `buf`, which outlives this loop; a gateway's
        // address is a SOCKADDR_IN when its family says AF_INET
        let (a, gateway) = unsafe {
            let a = &*p;
            let (mut g, mut gateway) = (a.FirstGatewayAddress, None);
            while !g.is_null() && gateway.is_none() {
                let sa = (*g).Address.lpSockaddr;
                if !sa.is_null() && (*sa).sa_family == AF_INET {
                    gateway = Some(std::net::Ipv4Addr::from((*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string());
                }
                g = (*g).Next;
            }
            (a, gateway)
        };
        let speed = a.TransmitLinkSpeed;
        out.insert(text(a.FriendlyName), crate::net::Adapter {
            wifi: a.IfType == IF_TYPE_IEEE80211,
            link_mbps: (speed > 0 && speed != u64::MAX).then(|| (speed / 1_000_000) as u32),
            model: text(a.Description).replace("(R)", "").replace("(TM)", ""),
            gateway,
            ..Default::default()
        });
        p = a.Next;
    }
    out
}

/// A toast notification. Windows shows it under Cinder's name once the installer has made its Start menu
/// shortcut; a copy that was never installed borrows PowerShell's.
pub fn notify(title: &str, body: &str, _urgent: bool) {
    let (title, body) = (title.to_string(), body.to_string());
    std::thread::spawn(move || {
        use tauri_winrt_notification::Toast;
        let shortcut = dirs::data_dir().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs\Cinder.lnk"));
        let id = if shortcut.is_some_and(|p| p.exists()) { crate::settings::APP_ID } else { Toast::POWERSHELL_APP_ID };
        let _ = Toast::new(id).title(&title).text1(&body).show();
    });
}

/// Open a folder or file in File Explorer.
pub fn open(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || quiet("explorer.exe").arg(p).status());
}

/// Ask a program to close, like clicking its close button (taskkill without /F).
pub fn end_process(pid: u32) -> std::io::Result<()> {
    let out = quiet(r"System32\taskkill.exe").args(["/PID", &pid.to_string()]).output()?;
    if out.status.success() { Ok(()) } else { Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string())) }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn autostart_enabled() -> bool {
    reg_str(HKEY_CURRENT_USER, RUN_KEY, "Cinder").is_some()
}

/// The same login item the installer's "Open at login" option writes.
pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let (key, name) = (wide(RUN_KEY), wide("Cinder"));
    // SAFETY: wide strings with their byte length including the terminator
    let r = unsafe {
        if on {
            let cmd = wide(&format!("\"{}\"", std::env::current_exe()?.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, cmd.as_ptr().cast(), (cmd.len() * 2) as u32)
        } else {
            match RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) {
                2 => 0, // ERROR_FILE_NOT_FOUND: already off
                r => r,
            }
        }
    };
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32)) }
}

/// Where the setup program put Cinder for this account (its own note in the registry; the id is cinder.iss's AppId).
pub fn installed_dir() -> Option<std::path::PathBuf> {
    reg_str(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E2D7C3A-58B1-4B7E-9C0F-3A1D2B4C5E6F}_is1", "InstallLocation").map(Into::into)
}

/// Waits for a program to end; false if it's still running after `ms`.
pub fn wait_exit(pid: u32, ms: u32) -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
    // SAFETY: the handle is ours and closed once
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if h.is_null() {
            return true; // it has already ended
        }
        let r = WaitForSingleObject(h, ms);
        CloseHandle(h);
        r == WAIT_OBJECT_0
    }
}

// ---- single instance ----

/// The running copy's "show yourself" event, kept for `listen`.
static EVENT: AtomicUsize = AtomicUsize::new(0);

/// If Cinder is already running, ask it to show its window and return true. Otherwise this copy becomes the one
/// that later launches hand over to.
pub fn forward_to_running() -> bool {
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
    let name = wide(r"Local\io.github.cinder_app.Cinder.Show");
    // SAFETY: plain Win32 calls on a handle we own
    unsafe {
        let h = CreateEventW(null(), 0, 0, name.as_ptr());
        if h.is_null() {
            return false;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // we were just started by the user, so we may hand the foreground to the running copy
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(windows_sys::Win32::UI::WindowsAndMessaging::ASFW_ANY);
            SetEvent(h);
            CloseHandle(h);
            return true;
        }
        EVENT.store(h as usize, Relaxed);
        // taskbar grouping and notifications match the Start menu shortcut's id; must be set before the window exists
        let id = wide(crate::settings::APP_ID);
        windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(id.as_ptr());
    }
    false
}

/// Wait for later launches; each one sets `flag` and wakes the UI.
pub fn listen(ctx: egui::Context, flag: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let h = EVENT.load(Relaxed);
    if h == 0 {
        return;
    }
    std::thread::spawn(move || {
        use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
        // SAFETY: the event stays open for the life of the process
        while unsafe { WaitForSingleObject(h as HANDLE, INFINITE) } == WAIT_OBJECT_0 {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            ctx.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_names_and_numbers() {
        let mut b = [0u8; 128];
        b[12..16].copy_from_slice(&64u32.to_le_bytes());
        b[16..20].copy_from_slice(&80u32.to_le_bytes());
        b[64..71].copy_from_slice(b"Samsung");
        b[80..93].copy_from_slice(b"Portable SSD ");
        assert_eq!(drive_model(&b), "Samsung Portable SSD");
        b[64..68].copy_from_slice(b"NVMe");
        b[68..71].fill(0);
        assert_eq!(drive_model(&b), "Portable SSD");
        b[12..16].fill(0);
        assert_eq!(drive_model(&b), "Portable SSD");
        assert_eq!(drive_model(&[0u8; 8]), "");
        assert_eq!([drive_number("0 C:"), drive_number("1 D: E:"), drive_number("_Total")], [Some(0), Some(1), None]);
        // the byte offsets the drive code reads at
        use std::mem::offset_of;
        use windows_sys::Win32::System::Ioctl::*;
        assert_eq!([offset_of!(STORAGE_DEVICE_DESCRIPTOR, VendorIdOffset), offset_of!(STORAGE_DEVICE_DESCRIPTOR, ProductIdOffset)], [12, 16]);
        assert_eq!([offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, WarningTemperature), offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, InfoCount)], [10, 12]);
        assert_eq!(offset_of!(STORAGE_TEMPERATURE_DATA_DESCRIPTOR, TemperatureInfo) + offset_of!(STORAGE_TEMPERATURE_INFO, Temperature), 26);
        assert_eq!(offset_of!(DISK_GEOMETRY_EX, DiskSize), 24);
        assert_eq!([offset_of!(DISK_PERFORMANCE, BytesRead), offset_of!(DISK_PERFORMANCE, BytesWritten), size_of::<DISK_PERFORMANCE>()], [0, 8, 88]);
        // a drive plugged in or pulled out: the counters list other numbers twice in a row
        let first = drives_moved(None, 0, vec![0, 1]);
        assert_eq!(first, (Some(vec![0, 1]), 0));
        assert_eq!(drives_moved(first.0.clone(), 0, vec![0, 1]), first);
        assert_eq!(drives_moved(first.0.clone(), 0, Vec::new()), first, "a failed read isn't a change");
        let moved = drives_moved(first.0.clone(), 0, vec![0, 1, 2]);
        assert_eq!((moved.1, drives_moved(moved.0.clone(), moved.1, vec![0, 1, 2]).1, drives_moved(moved.0, moved.1, vec![0, 1]).1), (1, 2, 0));
        // another drive under an old number: the same numbers, another key, twice in a row
        let keys = drives_moved(None, 0, vec!["key-a".to_string(), "key-b".to_string()]);
        let swapped = drives_moved(keys.0.clone(), 0, vec!["key-a".to_string(), "key-c".to_string()]);
        assert_eq!((drives_moved(keys.0.clone(), 0, vec!["key-a".to_string(), "key-b".to_string()]).1, swapped.1, drives_moved(swapped.0, swapped.1, vec!["key-a".to_string(), "key-c".to_string()]).1), (0, 1, 2));
        assert_eq!([offset_of!(VOLUME_DISK_EXTENTS, Extents), size_of::<DISK_EXTENT>()], [8, 24]);
        assert_eq!(offset_of!(DEVICE_SEEK_PENALTY_DESCRIPTOR, IncursSeekPenalty), 8);
        assert_eq!([offset_of!(STORAGE_DEVICE_NUMBER, DeviceNumber), size_of::<STORAGE_DEVICE_NUMBER>()], [4, 12]);
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        assert_eq!(offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath), 4);
    }

    #[test]
    fn volumes_on_a_drive() {
        let mut b = [0u8; 8 + 24 * 2];
        b[0] = 2; // a volume across drives 1 and 3
        b[8] = 1;
        b[32] = 3;
        assert!(on_drive(&b, 1) && on_drive(&b, 3) && !on_drive(&b, 0));
        b[0] = 200; // more pieces than the answer holds
        assert!(on_drive(&b, 3) && !on_drive(&b, 2));
        assert!(!on_drive(&[], 0));
        assert!(drive_letters("Drive x").is_empty());
    }

    #[test]
    fn gpu_counter_names() {
        let rows = [
            ("pid_100_luid_0x00000000_0x0000d1e2_phys_0_eng_0_engtype_3D".to_string(), 30.0),
            ("pid_200_luid_0x00000000_0x0000D1E2_phys_0_eng_0_engtype_3D".to_string(), 25.0),
            ("pid_200_luid_0x00000000_0x0000D1E2_phys_0_eng_5_engtype_Video Decode".to_string(), 40.0),
            ("pid_300_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D".to_string(), 5.0),
        ];
        let gpu = engine_busy(&rows, false);
        assert_eq!(gpu["LUID_0X00000000_0X0000D1E2"], 55.0); // 3D summed over processes beats video decode
        assert_eq!(gpu["LUID_0X00000000_0X0000AAAA"], 5.0);
        let procs = engine_busy(&rows, true);
        assert_eq!((procs["100"], procs["200"]), (30.0, 40.0));
    }
}
