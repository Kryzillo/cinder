//! Windows: CPU use, memory, drives, network and processes from sysinfo and performance counters (PDH); graphics
//! cards from the Direct3D kernel interface (D3DKMT), with NVIDIA's NVML and AMD's ADL for the full picture.
//! The processor's temperature, power and limits and the motherboard's sensors need a kernel driver: they come from
//! Cinder's hardware service (`hw`) where the user has set it up, and are listed as missing, with why, where not.

use crate::nvml::{self, Nvml};
use crate::procs::Proc;
use crate::hw::status::Status;
use crate::sampler::{ADL_LIMIT_C, BoardRow, Core, Disk, HwFacts, Info, Reading, Sample, Sensor, Throttle, adl_throttle, amd_limit, apu_graphics, board_heading, board_rows, file_zone, hw_cpu_limit, hw_found, hw_live, hw_look_due, hw_readings, hw_settled, keep_rows, m, mean_clock, missing_lines, nvidia_sample, power_parts, why_chip, zone_note, zone_throttle};
use crate::tune::unix_now;
use std::collections::{BTreeMap, HashMap};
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
pub mod battery;
pub mod crashes;
pub mod gameprocs;
pub mod health;
pub mod net;
pub mod volumes;

/// Text as Windows' calls take it: UTF-16, ended by a 0.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]).trim().to_string()
}

/// A text value of `key` under `root`; none when the key or the value isn't there, isn't text, or is empty.
pub fn reg_str(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    // a path can be long: ask how long first
    let mut size = 0u32;
    // SAFETY: no buffer is given, so only the size (in bytes) is written
    if unsafe { RegGetValueW(root, k.as_ptr(), v.as_ptr(), RRF_RT_REG_SZ, null_mut(), null_mut(), &mut size) } != 0 {
        return None;
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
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

/// Logical processors in every processor group. sysinfo and the standard library count one group only: 64 at most.
pub fn logical_processors() -> usize {
    use windows_sys::Win32::System::Threading::{ALL_PROCESSOR_GROUPS, GetActiveProcessorCount};
    // SAFETY: plain query; 0 when it fails
    (unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } as usize).max(1)
}

/// On a PC with several processor groups, moves the calling thread, number `n` of one per logical processor, to the
/// group its number falls in. Left alone, threads can crowd into the group Cinder started in.
pub fn join_group(n: usize) {
    use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
    use windows_sys::Win32::System::Threading::{GetActiveProcessorCount, GetActiveProcessorGroupCount, GetCurrentThread, SetThreadGroupAffinity};
    // SAFETY: plain queries
    let sizes: Vec<u32> = (0..unsafe { GetActiveProcessorGroupCount() }).map(|g| unsafe { GetActiveProcessorCount(g) }).collect();
    if let Some((group, mask)) = group_of(n, &sizes) {
        let to = GROUP_AFFINITY { Mask: mask as usize, Group: group, Reserved: [0; 3] };
        // SAFETY: the calling thread's own pseudo-handle and a struct that outlives the call
        if unsafe { SetThreadGroupAffinity(GetCurrentThread(), &to, null_mut()) } == 0 {
            crate::diag::log(&format!("thread {n} couldn't move to processor group {group}: {}", std::io::Error::last_os_error()));
        }
    }
}

/// The processor group that thread `n` belongs in and the mask of all its processors; None with a single group,
/// where there's nothing to choose. `sizes`: each group's processors, which can differ.
fn group_of(n: usize, sizes: &[u32]) -> Option<(u16, u64)> {
    let mut left = u32::try_from(n).ok()?;
    let g = sizes.iter().position(|size| {
        let here = left < *size;
        left -= if here { 0 } else { *size };
        here
    })?;
    (sizes.len() > 1).then(|| (g as u16, u64::MAX >> (64 - sizes[g].clamp(1, 64))))
}

/// A per-processor counter's rows by their pair of numbers ("1,5": NUMA node or group, then the processor in it),
/// which sorts them as Windows numbers the processors. The totals ("_Total", "0,_Total") are left out.
fn per_core(rows: &[(String, f64)]) -> BTreeMap<(u32, u32), f64> {
    rows.iter().filter_map(|(n, x)| n.split_once(',').and_then(|(a, b)| Some(((a.parse().ok()?, b.parse().ok()?), *x)))).collect()
}

/// Busy % from an "% Idle Time" counter, which can read a little outside 0 to 100.
fn busy(idle: f64) -> f32 {
    (100.0 - idle).clamp(0.0, 100.0) as f32
}

/// Each logical processor's usage (%) and clock (MHz), from the "% Idle Time", "% Processor Performance" and
/// "Processor Frequency" counters. Performance is a percentage of that processor's own rated clock (130 = boosting
/// to 1.3 times it), and a hybrid processor's kinds of core are rated differently; `base`, the average over all, is
/// only for one Windows gives none for. `usage` is sysinfo's, for when the idle counter has nothing.
fn core_loads(idle: &[(String, f64)], perf: &[(String, f64)], freq: &[(String, f64)], base: f32, usage: &[f32]) -> Vec<(f32, f32)> {
    let (idle, perf, freq) = (per_core(idle), per_core(perf), per_core(freq));
    let mut keys: Vec<(u32, u32)> = idle.keys().chain(perf.keys()).chain(freq.keys()).copied().collect();
    keys.sort_unstable();
    keys.dedup();
    let mhz = |k: &(u32, u32)| perf.get(k).map_or(f32::NAN, |p| *p as f32 * freq.get(k).map_or(base, |f| *f as f32) / 100.0);
    if idle.is_empty() {
        return (0..usage.len().max(keys.len())).map(|i| (usage.get(i).copied().unwrap_or(f32::NAN), keys.get(i).map_or(f32::NAN, mhz))).collect();
    }
    keys.iter().map(|k| (idle.get(k).map_or(f32::NAN, |x| busy(*x)), mhz(k))).collect()
}

/// "luid_0x00000000_0x0000D1E2" from a GPU counter instance name, upper-cased.
fn luid_of(instance: &str) -> Option<String> {
    let i = instance.find("luid_")?;
    instance.get(i..i + 26).map(str::to_uppercase)
}

/// Busy % per GPU (by LUID), that of its busiest engine like Task Manager: every process's use of an engine is summed
/// first. `by_pid` keys by process instead: its busiest engine on any card.
fn engine_busy(rows: &[(String, f64)], by_pid: bool) -> HashMap<String, f64> {
    let mut per: HashMap<(String, String), f64> = HashMap::new();
    for (name, v) in rows {
        let key = if by_pid { name.strip_prefix("pid_").and_then(|r| r.split('_').next()).map(str::to_string) } else { luid_of(name) };
        // the rest of the name is one engine of one card (LUID, engine number and type): a card can have two of a type
        let (Some(key), Some((_, engine))) = (key, name.split_once("_luid_")) else { continue };
        *per.entry((key, engine.to_uppercase())).or_default() += v;
    }
    let mut out: HashMap<String, f64> = HashMap::new();
    for ((key, _), v) in per {
        let e = out.entry(key).or_default();
        *e = e.max(v.min(100.0));
    }
    out
}

/// GB of a card's own memory in use, from the "GPU Adapter Memory" rows; NaN when none is this card's.
fn vram_used(rows: &[(String, f64)], luid: &str) -> f32 {
    rows.iter().filter(|(n, _)| luid_of(n).as_deref() == Some(luid)).map(|(_, b)| *b as f32).reduce(|a, b| a + b).map_or(f32::NAN, |b| b / 1073741824.0)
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

/// `Info::gpu_makers` from each adapter's PCI vendor and whether it's integrated.
fn gpu_makers(cards: impl Iterator<Item = (u32, bool)> + Clone) -> [bool; 2] {
    [0x1002, 0x10de].map(|maker| cards.clone().any(|card| card == (maker, false)))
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
    /// NVIDIA: asked for the power the usual call doesn't give.
    nv_power: crate::nvpower::Power,
}

impl Gpu {
    fn open(a: Adapter, safe: bool) -> Gpu {
        let vendor = Self::vendor(&a, safe);
        let nv_power = Self::nv_power(&a);
        Gpu { a, vendor, nv_power }
    }

    /// (`nvidia` goes by the bus alone too: a card is the first device on its own)
    fn nv_power(a: &Adapter) -> crate::nvpower::Power {
        crate::nvpower::Power::new(format!("0000:{:02x}:00.0", a.bus))
    }

    /// The installed driver's version: NVIDIA's own number where its library answers, else Windows'.
    fn driver(&self) -> String {
        match &self.vendor {
            Vendor::Nvidia(nv, _) => format!("NVIDIA {}", nv.driver_version()),
            _ => self.a.driver.clone(),
        }
    }

    /// Takes this card's entry from `found` and opens its library again. Gives its driver's version; None for a card
    /// that isn't listed (its driver is still installing), which stays as it was until the next try.
    fn reopen(&mut self, mut found: Vec<Adapter>, safe: bool) -> Option<String> {
        // closed first: NVML counts its sessions, and a second one would reuse the dead one
        self.vendor = Vendor::Basic;
        self.nv_power = Self::nv_power(&self.a);
        let listed = found.iter().position(|a| a.key == self.a.key);
        if let Some(i) = listed {
            close_adapter(std::mem::replace(&mut self.a, found.swap_remove(i)).handle);
        }
        found.iter().for_each(|a| close_adapter(a.handle));
        self.vendor = Gpu::vendor(&self.a, safe);
        listed.map(|_| self.driver())
    }

    /// The maker's own library for this card, if it answers.
    fn vendor(a: &Adapter, safe: bool) -> Vendor {
        let vendor = match a.ids.0 {
            0x10de if !safe => Self::nvidia(a.bus),
            0x8086 if !safe => crate::igcl::Igcl::open(a.bus).map(Vendor::Intel),
            0x1002 if !safe => adl::Adl::load().and_then(|l| l.index_on_bus(a.bus).map(|i| Vendor::Amd(l, i))),
            _ => None,
        };
        vendor.unwrap_or(Vendor::Basic)
    }

    /// NVIDIA's library and its card on PCI bus `bus`; the log says which step failed.
    fn nvidia(bus: u32) -> Option<Vendor> {
        let Some(nv) = Nvml::load() else {
            crate::diag::log(if nvml_there() { "NVML: nvml.dll loaded but didn't start" } else { "NVML: nvml.dll wasn't found" });
            return None;
        };
        let list = nv.devices();
        let Some(d) = list.iter().find(|d| d.2 == bus).map(|d| d.0) else {
            crate::diag::log(&format!("NVML: no card on bus {bus}; it lists {} on buses {:?}", list.len(), list.iter().map(|d| d.2).collect::<Vec<_>>()));
            return None;
        };
        Some(Vendor::Nvidia(Box::new(nv), d))
    }

    /// Fills the card's readings. An AMD card's throttle sensors come back as the reasons it can give and its
    /// throttle bits, for the caller to weigh once the card's load is known (that comes from Windows' counters).
    fn sample(&self, s: &mut Sample) -> Option<(u8, u64)> {
        let v = &mut s.v;
        match &self.vendor {
            Vendor::Nvidia(nv, d) => {
                nvidia_sample(nv, *d, s);
                // (with no temperature either, the driver isn't answering at all)
                if s.v[m::GPU_W].is_nan() && s.v[m::GPU_EDGE].is_finite() {
                    s.v[m::GPU_W] = self.nv_power.watts();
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

/// Whether NVIDIA's library is on this PC, in either of the places `Nvml::load` looks.
fn nvml_there() -> bool {
    nvml::driver_lib().is_some()
}

/// Why an NVIDIA card has only Windows' own readings, for the System page. `there`: whether its library is on this
/// PC. Looking loads it, so safe mode doesn't.
fn nvidia_missing(safe: bool, there: impl FnOnce() -> bool) -> &'static str {
    if safe {
        "NVIDIA readings are off in safe mode"
    } else if there() {
        "NVIDIA readings: the driver's library didn't start, or doesn't list this card. If the driver was just updated, restart the PC"
    } else {
        "NVIDIA readings need the NVIDIA driver's nvml.dll"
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
    pdh: Option<Pdh>,
    freq: Option<Counter>,
    core_perf: Option<Counter>,
    core_freq: Option<Counter>,
    core_idle: Option<Counter>,
    paging: Option<Counter>,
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
    /// The graphics counters' own query: a row for every program and engine, collected only while the card's own
    /// library leaves usage or VRAM out. `gpu_tick`: the pass it was last collected in.
    gpu_pdh: Option<Pdh>,
    gpu_tick: u64,
    gpu_busy: Option<Counter>,
    gpu_mem: Option<Counter>,
    /// Windows' thermal zones (the PC's firmware): why each is throttling and how far, where the PC has any.
    zone_reasons: Option<Counter>,
    zone_said: bool,
    zone_limit: Option<Counter>,
    gpu: Option<Gpu>,
    others: Vec<Adapter>,
    /// Metric index behind each entry of `sensors()`.
    sensor_idx: Vec<usize>,
    last: [f32; m::N],
    /// Whether the PC ran from its battery when that was last looked at (on `Sample::t`'s clock).
    power: (f64, Option<bool>),
    /// When the network cards' counters were last read, and what they were.
    prev_net: Option<(Instant, HashMap<u64, [u64; 2]>)>,
    /// P-core (1), E-core (2) or neither (0) for each logical processor, from Windows' efficiency classes.
    kinds: Vec<u8>,
    /// What the hardware service gave when this sampler was made (`Info` says the same), when that was last looked
    /// at again, and what that look gave.
    hw: HwFacts,
    hw_looked: Instant,
    hw_before: Option<HwFacts>,
    /// Safe mode: Cinder doesn't start the service, which words why its readings are missing.
    safe: bool,
    /// The card shown is the graphics inside the processor, whose power the processor's covers.
    gpu_in_cpu: bool,
    /// The service's document of the last pass, when it was of that moment.
    hw_status: Option<Status>,
    /// The motherboard chip's rows of `sensors()`, after the metrics'.
    board: Vec<BoardRow>,
    board_found: crate::hw::boards::Found,
}

impl Sampler {
    pub fn new(pref: Option<&str>, safe: bool) -> (Sampler, Info) {
        use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};
        let sys = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_cpu_usage()).with_memory(MemoryRefreshKind::everything()));
        let pdh = Pdh::new();
        let add = |p: &str| pdh.as_ref().and_then(|q| q.add(p));
        let (freq, core_perf) = (add(r"\Processor Information(_Total)\Processor Frequency"), add(r"\Processor Information(*)\% Processor Performance"));
        // sysinfo's own usage counters stop at 64 processors
        let (core_freq, core_idle) = (add(r"\Processor Information(*)\Processor Frequency"), add(r"\Processor Information(*)\% Idle Time"));
        let paging = add(r"\Paging File(_Total)\% Usage");
        let (disk_r, disk_w) = (add(r"\PhysicalDisk(*)\Disk Read Bytes/sec"), add(r"\PhysicalDisk(*)\Disk Write Bytes/sec"));
        let disk_more = DISK_COUNTERS.map(|name| add(&format!(r"\PhysicalDisk(*)\{name}")));
        let gpu_pdh = Pdh::new();
        let gpu_add = |p: &str| gpu_pdh.as_ref().and_then(|q| q.add(p));
        let (gpu_busy, gpu_mem) = (gpu_add(r"\GPU Engine(*)\Utilization Percentage"), gpu_add(r"\GPU Adapter Memory(*)\Dedicated Usage"));
        let (zone_reasons, zone_limit) = (add(r"\Thermal Zone Information(*)\Throttle Reasons"), add(r"\Thermal Zone Information(*)\% Passive Limit"));
        for q in [&pdh, &gpu_pdh].into_iter().flatten() {
            q.collect();
        }

        let mut found = adapters();
        let pick = pref.and_then(|k| found.iter().position(|a| a.key == k)).unwrap_or(0);
        let gpu = (pick < found.len()).then(|| Gpu::open(found.remove(pick), safe));
        // the processor's and the motherboard's own readings: what the hardware service gives on this PC, and why not the rest
        let hw = hw_found(&crate::hw::setup::found(), unix_now(), safe);
        let mut missing = Vec::new();
        if let Some(g) = &gpu {
            match (g.a.ids.0, &g.vendor) {
                (0x10de, Vendor::Basic) => missing.push(nvidia_missing(safe, nvml_there).into()),
                (0x8086, Vendor::Basic) => missing.push(if safe { "Intel graphics' own readings are off in safe mode".into() } else { "Temperature, power and fan speed of Intel graphics need a recent Intel graphics driver (Arc, or 11th-generation Core and newer)".into() }),
                (0x1002, Vendor::Basic) => missing.push(if safe { "AMD readings are off in safe mode".into() } else { "AMD readings need AMD Software (the Radeon driver); if it's installed, a test report shows why they're missing".into() }),
                _ => {}
            }
        }
        missing.extend(missing_lines(&hw.gaps));

        let cpus = sys.cpus();
        let threads = logical_processors();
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
        let g = gpu.as_ref();
        let gpu_name = match g {
            Some(Gpu { vendor: Vendor::Nvidia(nv, d), a, .. }) => nv.name(*d).unwrap_or_else(|| a.name.clone()),
            Some(g) => g.a.name.clone(),
            None => "No graphics card found".into(),
        };
        let all: Vec<&Adapter> = g.map(|g| &g.a).into_iter().chain(&found).collect();
        let brand = cpus.first().map_or("", |c| c.brand());
        let (cpu_limit_c, cpu_limit_est) = hw_cpu_limit(&hw, brand);
        let gpu_in_cpu = g.is_some_and(|g| g.a.integrated || (g.a.ids.0 == 0x1002 && apu_graphics(brand, &g.a.name)));
        let mut info = Info {
            cpu_name: cpus.first().map(|c| crate::sampler::cpu_name(c.brand())).unwrap_or_else(|| "CPU".into()),
            cpu_cores: format!("{cores} cores · {threads} threads"),
            cpu_limit_c,
            cpu_limit_est,
            // (the hardware service reads a temperature for each core from Intel's, for each core complex die from AMD's)
            cpu_dies: brand.contains("AMD"),
            cpu_max_mhz: f32::NAN,
            gpu_name,
            gpu_vendor: g.map_or("", |g| board_vendor(g.a.ids.2)).to_string(),
            gpu_ids: g.map(|g| format!("{:04x}:{:04x} rev {:02x} · board {:04x}:{:04x}", g.a.ids.0, g.a.ids.1, g.a.ids.4, g.a.ids.2, g.a.ids.3)).unwrap_or_default(),
            gpu_driver: g.map(Gpu::driver).unwrap_or_default(),
            gpu_dev: None,
            gpu_integrated: g.is_some_and(|g| g.a.integrated),
            vbios: String::new(),
            vram_total_gb: g.map_or(f32::NAN, |g| g.a.vram_total as f32 / 1073741824.0),
            vram_vendor: String::new(),
            gpus: all.iter().map(|a| (a.key.clone(), format!("{}{}", a.name, if a.integrated { " (integrated)" } else { "" }))).collect(),
            gpu_key: g.map(|g| g.a.key.clone()).unwrap_or_default(),
            gpu_models: all.iter().map(|a| format!("{:04x}:{:04x}", a.ids.0, a.ids.1)).collect(),
            gpu_makers: gpu_makers(all.iter().map(|a| (a.ids.0, a.integrated))),
            board: format!("{} {}", breg("BaseBoardManufacturer"), breg("BaseBoardProduct")).trim().to_string(),
            board_found: crate::hw::boards::Found::new(&breg("BaseBoardManufacturer"), &breg("BaseBoardProduct"), [hw.board_chip.as_str()], ""),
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
            fan_headers: hw.fans.clone(),
            fan_ctl: hw.fan_ctl.clone(),
            missing,
            gaps: hw.gaps.clone(),
            throttle_notes: Default::default(),
        };
        let mut s = Sampler {
            sys,
            board_found: info.board_found.clone(),
            pdh,
            freq,
            core_perf,
            core_freq,
            core_idle,
            paging,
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
            gpu_pdh,
            gpu_tick: 0,
            gpu_busy,
            gpu_mem,
            zone_reasons,
            zone_limit,
            gpu,
            others: found,
            sensor_idx: Vec::new(),
            last: [f32::NAN; m::N],
            power: (f64::NEG_INFINITY, None),
            prev_net: None,
            kinds: crate::powerplan::kinds(),
            hw,
            hw_looked: Instant::now(),
            hw_before: None,
            safe,
            gpu_in_cpu,
            hw_status: None,
            zone_said: false,
            board: Vec::new(),
        };
        // the Sensors page lists what this PC actually reports
        let probe = s.sample(false, None);
        // Intel's power is the difference of two energy readings: none yet, but it has its row
        let intel_w = matches!(&s.gpu, Some(Gpu { vendor: Vendor::Intel(g), .. }) if g.has_power());
        if matches!(&s.gpu, Some(Gpu { vendor: Vendor::Nvidia(..), .. })) && probe.v[m::GPU_W].is_nan() {
            info.missing.push("Graphics card power: NVIDIA's driver doesn't report it for this card".into());
        }
        s.sensor_idx = SENSORS.iter().map(|x| x.2).filter(|i| probe.v[*i].is_finite() || (intel_w && *i == m::GPU_W)).collect();
        // where throttle reasons come from on this PC, or why there are none, going by what the first reading gave.
        // Zones are the PC's, not the processor's: having them is no word on the processor either way
        let zones = s.pdh.as_ref().is_some_and(|q| !q.array(s.zone_reasons).is_empty() || !q.array(s.zone_limit).is_empty());
        let cpu_note = zone_note(info.gap(Reading::LimitReasons).words().map(|w| w.1), zones);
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
        info.throttle_notes = [cpu_note, gpu_note.into()];
        (s, info)
    }

    /// Finds the shown card again and opens its driver library: after a driver update without a restart the old
    /// session answers nothing, and Windows has given the card another number (LUID), which its usage and VRAM go by.
    /// The card shown, the history and the sensor list stay. Gives the version of the driver it has now.
    pub fn reopen_gpu(&mut self, safe: bool) -> Option<String> {
        self.gpu.as_mut()?.reopen(adapters(), safe)
    }

    /// Whether the hardware service gives something else than when this sampler was made: it was set up, started,
    /// stopped or removed. `Info` says what it gives and is only made with a sampler, so the hardware is then found
    /// again. A look reads the registry: one every 10 s, not every pass, but at once when the service starts or
    /// stops writing (`hw_look_due`); and two looks have to agree (`hw_settled`).
    pub fn hw_changed(&mut self) -> bool {
        if !hw_look_due(self.hw_looked.elapsed().as_secs(), self.hw_status.is_some(), &self.hw) {
            return false;
        }
        self.hw_looked = Instant::now();
        hw_settled(&self.hw, &mut self.hw_before, hw_found(&crate::hw::setup::found(), unix_now(), self.safe))
    }

    /// The hardware service's document as the last sample took it: None unless it was written within seconds of it.
    pub fn hw_status(&self) -> Option<&Status> {
        self.hw_status.as_ref()
    }

    /// shortcut: nothing is carried from `_old` when the hardware is found again in the middle of a run. The new
    /// sampler's counter query starts on its own (`new`), so its first sample's drive rates, operations and response
    /// times are of the short time since the query was made (or not reported), not of the whole second; the bytes
    /// are exact wherever the drive has byte counters. Hand the old query and its counters over if that second ever
    /// shows.
    pub fn carry(&mut self, _old: &Sampler) {}

    /// The NVIDIA card's tuning controls (reading them needs no administrator; NVIDIA tuning's task applies them).
    pub fn nv_tune(&self) -> Option<crate::tune::NvState> {
        let Some(Gpu { a, vendor: Vendor::Nvidia(nv, d), .. }) = &self.gpu else { return None };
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
        // what the hardware service read, while it writes: a document from before it stopped is no reading of now
        self.hw_status = hw_live(crate::hw::setup::status(), unix_now());
        let pdh = self.pdh.as_ref();
        let val = |c: Option<Counter>| pdh.map_or(f32::NAN, |q| q.value(c));
        let rows = |c: Option<Counter>| pdh.map_or_else(Vec::new, |q| q.array(c));
        let base = val(self.freq);
        let (idle, usage) = (rows(self.core_idle), self.sys.cpus().iter().map(|c| c.cpu_usage()).collect::<Vec<_>>());
        s.cores = core_loads(&idle, &rows(self.core_perf), &rows(self.core_freq), base, &usage).into_iter().enumerate().map(|(i, (usage, mhz))| Core {
            mv: f32::NAN,
            usage,
            mhz,
            temp: f32::NAN,
            kind: self.kinds.get(i).copied().unwrap_or(0),
        }).collect();
        let v = &mut s.v;
        v[m::CPU_USE] = idle.iter().find(|r| r.0 == "_Total").map_or_else(|| self.sys.global_cpu_usage(), |r| busy(r.1));
        v[m::CPU_MHZ] = mean_clock(&s.cores);
        v[m::CPU_MHZ_MAX] = s.cores.iter().map(|c| c.mhz).fold(f32::NAN, f32::max);
        let gib = 1073741824.0;
        s.ram_total_gb = self.sys.total_memory() as f32 / gib;
        v[m::RAM] = (self.sys.total_memory() - self.sys.available_memory()) as f32 / gib;
        s.swap_total_gb = self.sys.total_swap() as f32 / gib;
        // not sysinfo's used_swap: that is memory promised to programs beyond what the RAM holds, not what is in the page file
        s.swap_used_gb = s.swap_total_gb * val(self.paging) / 100.0;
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
        // a temperature is a SMART query: every 10th pass is plenty, as on Linux, and never a hard drive's (see spins)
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
            let keys: Vec<String> = self.drives.iter().filter(|d| !d.1).map(|&(d, _)| with_drive(d, drive_ident).flatten().map_or_else(String::new, |x| x.key)).collect();
            (self.key_seen, self.key_moved) = drives_moved(self.key_seen.take(), self.key_moved, keys);
            if self.disk_moved >= 2 || self.key_moved >= 2 {
                DRIVES_CHANGED.store(true, Relaxed);
            }
        }
        self.tick += 1;
        s.disk_temps = self.disk_temps.clone();
        s.disk_links = self.disk_links.clone();
        if let Some(net) = net_bytes() {
            if let Some((t, was)) = &self.prev_net {
                let dt = now.duration_since(*t).as_secs_f32().max(0.05);
                [v[m::NET_RX], v[m::NET_TX]] = net_moved(was, &net).map(|b| b as f32 / 1e6 / dt);
            }
            self.prev_net = Some((now, net));
        }

        let values = |c: Option<Counter>| -> Vec<f64> { pdh.map_or_else(Vec::new, |q| q.array(c)).into_iter().map(|z| z.1).collect() };
        // a zone is the firmware's heat control, not the processor's word: it only stands in the processor's place
        // while the service doesn't read the processor's own reasons (which `merge_helper` then adds)
        let (reasons, passive) = (values(self.zone_reasons), values(self.zone_limit));
        if !self.zone_said && reasons.iter().any(|r| *r != 0.0) {
            self.zone_said = true; // once, for the test report: some firmware gives a reason all the time
            crate::diag::log(&format!("a thermal zone gives a reason to limit: reasons {reasons:?}, limits in percent {passive:?}"));
        }
        file_zone(&mut s, zone_throttle(&reasons, &passive), self.hw_status.as_ref().is_some_and(|st| st.cpu_why_can != 0 || st.cpu_missed));
        if let Some(g) = &self.gpu {
            let amd = g.sample(&mut s);
            let luid = g.a.luid.as_str();
            let v = &mut s.v;
            if (v[m::GPU_USE].is_nan() || v[m::VRAM].is_nan()) && let Some(q) = &self.gpu_pdh {
                q.collect();
                // usage is the average since the last collection: after a pause that's no reading of this moment
                let follows = self.gpu_tick + 1 == self.tick;
                self.gpu_tick = self.tick;
                if v[m::GPU_USE].is_nan() && follows {
                    v[m::GPU_USE] = engine_busy(&q.array(self.gpu_busy), false).get(luid).map_or(f32::NAN, |x| *x as f32);
                    // NVIDIA's reasons were weighed before this load was known: an idle card's hold nothing back
                    if matches!(g.vendor, Vendor::Nvidia(..)) && v[m::GPU_USE] < 15.0 {
                        (s.gpu_thr.now, s.gpu_limit) = (0, None);
                    }
                }
                if v[m::VRAM].is_nan() {
                    v[m::VRAM] = vram_used(&q.array(self.gpu_mem), luid);
                }
            }
            if let Some((can, bits)) = amd {
                let (now, chip) = amd_limit(bits, &s.v, ADL_LIMIT_C);
                (s.gpu_thr, s.gpu_limit) = (Throttle { can, now }, chip);
            }
        }
        // the service's readings go in here, not later with its limit reasons: the total power, and the Sensors
        // page's copy of this pass (`last`), are made below
        if let Some(st) = &self.hw_status {
            hw_readings(&mut s, st);
        }
        // the motherboard chip's rows, once `Info` (made with this sampler) knows the chip they go under
        if !self.hw.board_chip.is_empty() {
            keep_rows(&mut self.board, self.hw_status.as_ref().map(board_rows).unwrap_or_default());
        }
        let v = &mut s.v;
        let parts = power_parts(v[m::CPU_W], v[m::GPU_W], self.gpu_in_cpu);
        if !parts.is_empty() {
            v[m::TOTAL_W] = parts.iter().map(|p| p.1).sum();
        }
        s.power_parts = parts;
        if s.t - self.power.0 >= 5.0 {
            self.power = (s.t, battery::on_battery());
        }
        s.on_battery = self.power.1;
        self.last = s.v;
        add_seen(&mut self.sensor_idx, &s.v);
        s
    }

    /// How many entries `sensors()` has: one more once a reading that was missing at the start turns up.
    pub fn sensor_count(&self) -> usize {
        self.sensor_idx.len() + self.board.len()
    }

    pub fn sensors(&self) -> Vec<Sensor> {
        let gpu = self.gpu.as_ref().map_or("Graphics".to_string(), |g| format!("Graphics ({})", g.a.name));
        // the motherboard chip's temperatures have no metric: its rows follow the metrics', under the chip's name as on Linux
        let board = board_heading(&self.hw.board_chip);
        let metrics = self.sensor_idx.iter().filter_map(|i| SENSORS.iter().find(|x| x.2 == *i)).map(|(label, unit, idx)| {
            let chip = if matches!(*idx, m::CPU_USE | m::CPU_MHZ | m::CPU_TEMP | m::CPU_W) { "Processor" } else if *idx == m::RAM { "Memory" } else { gpu.as_str() };
            Sensor::new(chip, label, unit)
        });
        metrics.chain(self.board.iter().map(|row| {
            let tag = self.board_found.row(&row.0, row.1);
            Sensor { div: 1.0 / tag.as_ref().map_or(1.0, |t| t.scale), board: tag, ..Sensor::new(&board, &row.0, row.1) }
        })).collect()
    }

    pub fn refresh_sensors(&mut self, list: &mut [Sensor]) {
        let values = self.sensor_idx.iter().map(|i| self.last[*i]).chain(self.board.iter().map(|row| row.2));
        for (s, value) in list.iter_mut().zip(values) {
            s.update(value / s.div); // (only a voltage behind the board's divider has one)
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

// ---- network ----

/// Bytes received and sent by each network card since Windows started, by the adapter's LUID; None when Windows
/// doesn't answer.
fn net_bytes() -> Option<HashMap<u64, [u64; 2]>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2};
    let mut table = null_mut();
    // SAFETY: Windows allocates the table, whose rows follow its count; it's read here and freed once
    unsafe {
        if GetIfTable2(&mut table) != 0 || table.is_null() {
            return None;
        }
        let list = std::slice::from_raw_parts((&raw const (*table).Table).cast::<MIB_IF_ROW2>(), (*table).NumEntries as usize);
        let rows: Vec<_> = list.iter().map(|r| (r.InterfaceAndOperStatusFlags._bitfield, r.PhysicalAddressLength > 0, r.InterfaceLuid.Value, [r.InOctets, r.OutOctets])).collect();
        FreeMibTable(table.cast());
        Some(net_cards(&rows))
    }
}

/// Of the interface table's rows (flags, whether it has a hardware address, LUID, bytes), those of the network cards:
/// a virtual switch's or a VPN's adapter carries the same bytes a second time, and so does a filter on a card.
fn net_cards(rows: &[(u8, bool, u64, [u64; 2])]) -> HashMap<u64, [u64; 2]> {
    // MIB_IF_ROW2's flags: bit 0 HardwareInterface, bit 1 FilterInterface
    let card = |flags: u8| flags & 0b11 == 0b01;
    // a PC whose drivers mark none as hardware: every adapter with a hardware address
    let marked = rows.iter().any(|r| card(r.0));
    rows.iter().filter(|r| if marked { card(r.0) } else { r.0 & 0b10 == 0 && r.1 }).map(|r| (r.2, r.3)).collect()
}

/// Bytes received and sent between two looks. An adapter that wasn't there before counts from now on: its counters
/// are of the time since it last connected or Windows started, not of this second.
fn net_moved(was: &HashMap<u64, [u64; 2]>, now: &HashMap<u64, [u64; 2]>) -> [u64; 2] {
    now.iter().filter_map(|(id, n)| Some((n, was.get(id)?))).fold([0, 0], |sum, (n, w)| [0, 1].map(|k| sum[k] + n[k].saturating_sub(w[k])))
}

/// Adds the metrics that have a reading now to the Sensors page's list, at its end: the ones before keep their place.
fn add_seen(idx: &mut Vec<usize>, v: &[f32; m::N]) {
    for (.., i) in SENSORS {
        if v[i].is_finite() && !idx.contains(&i) {
            idx.push(i);
        }
    }
}

/// What the Sensors page can show on Windows: label, unit, metric.
const SENSORS: [(&str, &str, usize); 17] = [
    ("Usage", "%", m::CPU_USE),
    ("Effective clock", "MHz", m::CPU_MHZ),
    ("Temperature", "°C", m::CPU_TEMP),
    ("Power", "W", m::CPU_W),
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

/// What tells one drive from another: its size in bytes, model, bus (STORAGE_DEVICE_DESCRIPTOR's BusType) and key.
struct Ident {
    size: i64,
    model: String,
    bus: u32,
    key: String,
}

/// An open drive's identity: two questions, neither of them SMART. None when it reports no size (an empty card reader).
fn drive_ident(h: HANDLE) -> Option<Ident> {
    use windows_sys::Win32::System::Ioctl::{IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, StorageDeviceProperty};
    // DISK_GEOMETRY_EX: the size follows the 24-byte DISK_GEOMETRY
    let mut geo = [0u8; 256];
    let size = if ioctl(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut geo) { i64::from_le_bytes(geo[24..32].try_into().unwrap_or_default()) } else { 0 };
    if size <= 0 {
        return None;
    }
    let mut desc = [0u8; 1024];
    let model = if storage_query(h, StorageDeviceProperty, &mut desc) { drive_model(&desc) } else { String::new() };
    let bus = u32::from_le_bytes(desc[28..32].try_into().unwrap_or_default());
    let key = crate::drivekey::windows_key(crate::drivekey::salt(), &desc, &model, size as u64);
    Some(Ident { size, model, bus, key })
}

/// \\.\PhysicalDriveN as it is now, and whether it's left alone as a spinning hard drive is: it says it spins, or
/// won't say (`health::may_spin`). An empty card reader reports no size: None.
pub fn physical_drive(n: u32) -> Option<(Disk, bool)> {
    use windows_sys::Win32::System::Ioctl::StorageDeviceSeekPenaltyProperty;
    with_drive(n, |h| {
        let Ident { size, model, bus, key } = drive_ident(h)?;
        // the question `spins` asks, again, to tell "no" from no answer
        let spins = spins(h) || crate::health::may_spin(false, storage_query(h, StorageDeviceSeekPenaltyProperty, &mut [0u8; 12]), bus);
        let warn_c = if spins { None } else { drive_temp(h).1 };
        Some((Disk { name: format!("Drive {n}"), model, size_gb: size as f32 / 1e9, warn_c, kind: "", key }, spins))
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

/// The numbers of the drives a lettered volume ("D:\") lies on: more than one for a spanned or striped volume, none
/// for a network or optical drive, which is never opened.
fn volume_disks(root: &str) -> Vec<u32> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS};
    // DRIVE_REMOVABLE or DRIVE_FIXED
    // SAFETY: a NUL-terminated path
    if !matches!(unsafe { GetDriveTypeW(wide(root).as_ptr()) }, 2 | 3) {
        return Vec::new();
    }
    let mut b = [0u8; 8 + 24 * 8];
    let answered = open_device(&format!(r"\\.\{}", root.trim_end_matches('\\')), |h| ioctl(h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], &mut b)) == Some(true);
    if answered { crate::bench::win::extent_disks(&b) } else { Vec::new() }
}

/// The lettered local volumes ("D:\") on "Drive N" (Info.disks' name), from each volume's disk extents.
pub fn drive_letters(drive: &str) -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let Some(n) = drive.strip_prefix("Drive ").and_then(|n| n.parse().ok()) else { return Vec::new() };
    // SAFETY: plain query
    let mask = unsafe { GetLogicalDrives() };
    (b'A'..=b'Z')
        .map(|c| format!("{}:\\", c as char))
        .enumerate()
        .filter(|(i, root)| mask & (1 << i) != 0 && volume_disks(root).contains(&n))
        .map(|(_, root)| root)
        .collect()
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
    let [now, warn, _] = crate::health::win_temps(&b);
    (now.unwrap_or(f32::NAN), warn)
}

/// Every device interface of a kind that is there now, as SetupAPI lists them: its path and its device node.
fn interfaces(kind: &windows_sys::core::GUID) -> Vec<(String, u32)> {
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
    let mut out = Vec::new();
    // SAFETY: a plain query; the list is destroyed below
    let set = unsafe { SetupDiGetClassDevsW(kind, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE) };
    if set == -1 {
        return out;
    }
    for i in 0..64 {
        // SAFETY: plain C structs, zeroed with their sizes set as SetupAPI wants
        let mut itf: SP_DEVICE_INTERFACE_DATA = unsafe { std::mem::zeroed() };
        itf.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        // SAFETY: the list and interface struct above
        if unsafe { SetupDiEnumDeviceInterfaces(set, null(), kind, i, &mut itf) } == 0 {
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
        out.push((from_wide(unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>().add(2), buf.len() * 2 - 2) }), dev.DevInst));
    }
    // SAFETY: our own list, destroyed once
    unsafe { SetupDiDestroyDeviceInfoList(set) };
    out
}

/// Each disk's device node by its drive number (\\.\PhysicalDriveN).
fn disk_nodes() -> HashMap<u32, u32> {
    use windows_sys::Win32::System::Ioctl::{GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER};
    // STORAGE_DEVICE_NUMBER: DeviceType, then DeviceNumber
    let number = |h: HANDLE| {
        let mut b = [0u8; 12];
        ioctl(h, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[], &mut b).then(|| u32::from_le_bytes([b[4], b[5], b[6], b[7]]))
    };
    interfaces(&GUID_DEVINTERFACE_DISK).into_iter().filter_map(|(path, node)| Some((open_device(&path, number)??, node))).collect()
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

/// The SMBIOS tables the firmware hands Windows (no administrator rights).
fn smbios_table() -> Option<Vec<u8>> {
    use windows_sys::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
    // SAFETY: a size query, then a buffer of that size
    let n = unsafe { GetSystemFirmwareTable(RSMB, 0, null_mut(), 0) };
    let mut b = vec![0u8; n as usize];
    if n < 8 || unsafe { GetSystemFirmwareTable(RSMB, 0, b.as_mut_ptr(), n) } != n {
        return None;
    }
    // RawSMBIOSData: version bytes and the table's length, then the table
    let len = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
    Some(b.get(8..8 + len).unwrap_or(&b[8..]).to_vec())
}

/// Installed memory modules and slots.
fn memory_modules() -> (Vec<crate::sampler::Dimm>, u32) {
    smbios_table().map_or((Vec::new(), 0), |b| crate::smbios::memory(&b))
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
                start: p.start_time(),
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

/// How many seconds local time is ahead of Unix time at `t`: where clocks change it isn't the same all year. The
/// present one if Windows can't say.
pub fn local_offset(t: i64) -> i64 {
    use crate::history::{date_of, day_number};
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::Time::SystemTimeToTzSpecificLocalTimeEx};
    let ((y, mo, d), s) = (date_of(t.div_euclid(86400)), t.rem_euclid(86400));
    let utc = SYSTEMTIME { wYear: y as u16, wMonth: mo as u16, wDay: d as u16, wHour: (s / 3600) as u16, wMinute: (s % 3600 / 60) as u16, wSecond: (s % 60) as u16, ..Default::default() };
    let mut l = SYSTEMTIME::default();
    // SAFETY: both structs outlive the call; no time zone given means the PC's own, by its rules for that year
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(null(), &utc, &mut l) } == 0 {
        return crate::history::clock().1;
    }
    day_number(l.wYear.into(), l.wMonth.into(), l.wDay.into()) * 86400 + l.wHour as i64 * 3600 + l.wMinute as i64 * 60 + l.wSecond as i64 - t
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

/// What `c` prints, or None when it doesn't start or isn't done in `secs` seconds. It's asked from a thread of its own:
/// a Windows service that doesn't answer mustn't hang the caller.
pub fn output_within(mut c: std::process::Command, secs: u64) -> Option<std::process::Output> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(c.output()));
    rx.recv_timeout(std::time::Duration::from_secs(secs)).ok()?.ok()
}

/// Windows' own curl (in System32 since Windows 10 1803), for the speed test.
pub fn curl() -> std::process::Command {
    quiet(r"System32\curl.exe")
}

/// Network adapters with an address.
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
            let up = ips.iter().any(|a| a.is_ipv4() && !a.is_unspecified() && !a.to_string().starts_with("169.254."));
            crate::net::Adapter {
                name: name.clone(),
                // by its name only if Windows didn't say
                wifi: if details.contains_key(name) { d.wifi } else { ["wi-fi", "wifi", "wireless", "wlan"].iter().any(|w| lower.contains(w)) },
                link_mbps: d.link_mbps,
                model: d.model.clone(),
                gateway: d.gateway.clone(),
                up,
                ipv4: ips.iter().filter(|a| a.is_ipv4()).map(|a| a.to_string()).collect(),
                ipv6: ips.iter().filter(|a| a.is_ipv6()).map(|a| a.to_string()).collect(),
                rx: n.total_received(),
                tx: n.total_transmitted(),
                ..d
            }
        })
        .collect();
    // sysinfo leaves out cards without a connection: a pulled cable must read "Not connected", not vanish
    for l in net::links() {
        if !out.iter().any(|a| a.name == l.name) {
            let [rx, tx] = l.counts.bytes.map(|b| b.unwrap_or(0));
            let d = details.get(&l.name).cloned().unwrap_or_default();
            out.push(crate::net::Adapter { name: l.name, wifi: l.wifi, up: false, link_mbps: None, rx, tx, ..d });
        }
    }
    out.sort_by(|a, b| b.up.cmp(&a.up).then_with(|| a.name.cmp(&b.name)));
    out
}

/// What GetAdaptersAddresses knows about each adapter (Wi-Fi or not, link speed, the hardware's name, the IPv4
/// router), by its friendly name: the name sysinfo lists it under.
fn adapter_details() -> HashMap<String, crate::net::Adapter> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
    let mut out = HashMap::new();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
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
    // (asked once, for all of them)
    let wifi = net::wifi();
    let mut p = if buf.is_empty() { null() } else { buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>() };
    while !p.is_null() {
        // SAFETY: nodes of the list GetAdaptersAddresses wrote into `buf`, which outlives this loop; a gateway's
        // address is a SOCKADDR_IN when its family says AF_INET
        let (a, gateway, dns, guid) = unsafe {
            let a = &*p;
            let (mut g, mut gateway) = (a.FirstGatewayAddress, None);
            while !g.is_null() && gateway.is_none() {
                let sa = (*g).Address.lpSockaddr;
                if !sa.is_null() && (*sa).sa_family == AF_INET {
                    gateway = Some(std::net::Ipv4Addr::from((*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string());
                }
                g = (*g).Next;
            }
            let (mut d, mut dns) = (a.FirstDnsServerAddress, Vec::new());
            while !d.is_null() && dns.len() < 8 {
                let sa = (*d).Address.lpSockaddr;
                if !sa.is_null() && (*sa).sa_family == AF_INET {
                    dns.push(std::net::Ipv4Addr::from((*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string());
                } else if !sa.is_null() && (*sa).sa_family == AF_INET6 {
                    dns.push(std::net::Ipv6Addr::from((*sa.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte).to_string());
                }
                d = (*d).Next;
            }
            // Windows' made-up servers for an adapter that has none
            dns.retain(|d| !d.starts_with("fec0:0:0:ffff::"));
            // "{4D36E972-…}": the adapter's GUID, which the Wi-Fi service goes by
            let name: Vec<u8> = if a.AdapterName.is_null() { Vec::new() } else { (0..64).map(|k| *a.AdapterName.add(k)).take_while(|c| *c != 0).collect() };
            (a, gateway, dns, String::from_utf8_lossy(&name).trim_matches(['{', '}']).to_lowercase())
        };
        let mine = |g: &windows_sys::core::GUID| format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{}", g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2..].iter().map(|b| format!("{b:02x}")).collect::<String>()) == guid;
        let is_wifi = a.IfType == IF_TYPE_IEEE80211;
        let air = wifi.as_ref().ok().and_then(|w| w.iter().find(|w| mine(&w.0))).map(|w| &w.1);
        let mac = &a.PhysicalAddress[..(a.PhysicalAddressLength as usize).min(8)];
        out.insert(text(a.FriendlyName), crate::net::Adapter {
            wifi: is_wifi,
            link_mbps: net::speed(a.TransmitLinkSpeed),
            mac: (mac.len() == 6 && mac.iter().any(|b| *b != 0)).then(|| mac.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")),
            dns,
            ssid: air.map(|w| w.ssid.clone()).filter(|s| !s.is_empty()),
            band: air.and_then(|w| w.band.clone()),
            quality_pct: air.map(|w| w.quality),
            wifi_denied: is_wifi && matches!(wifi, Err(5)),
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

/// Open a folder or file in File Explorer, or a web page in the browser.
pub fn open(path: &Path) {
    let p = path.to_path_buf();
    std::thread::spawn(move || {
        if is_link(&p) { open_link(&p.to_string_lossy()) } else { drop(quiet("explorer.exe").arg(p).status()) }
    });
}

/// A web page, never a file: Windows' shell would run a program it is given.
fn is_link(p: &Path) -> bool {
    p.to_str().is_some_and(|s| s.starts_with("https://"))
}

/// A web page. Call it on a thread of its own.
fn open_link(url: &str) {
    if let Err(e) = shell_open(url, "", None) {
        crate::diag::log(&format!("the browser didn't open: {e}"));
    }
}

/// Starts a game, or asks its launcher to, on a thread of its own; `done` hears whether that worked. (Safe mode sets
/// nothing here that a game would inherit.)
pub fn start(what: crate::games::start::Start, _safe: bool, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    use crate::games::start::{Start, folder};
    std::thread::spawn(move || {
        let r = match what {
            Start::Link(link) => shell_open(&link, "", None),
            Start::App(app) => shell_open(&format!("shell:AppsFolder\\{app}"), "", None),
            Start::Program(program, args) => shell_open(&program.to_string_lossy(), &args, folder(&program)),
            Start::In(dir, program, args) => shell_open(&program.to_string_lossy(), &args, Some(&dir)),
        };
        done(match r {
            // the user said no to Windows' own question
            Err(e) if e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_CANCELLED as i32) => Ok(()),
            r => r.map_err(|e| e.to_string()),
        });
    });
}

/// Through the shell: explorer.exe opens the Documents folder instead when a link has a "=" in it. Call it on a
/// thread of its own.
fn shell_open(file: &str, args: &str, dir: Option<&Path>) -> std::io::Result<()> {
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    let (verb, file, args, dir) = (wide("open"), wide(file), wide(args), dir.map(|d| wide(&d.to_string_lossy())));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI, // done before the thread ends
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: args.as_ptr(),
        lpDirectory: dir.as_ref().map_or(null(), |d| d.as_ptr()),
        nShow: windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call, which wants COM on this thread
    let opened = unsafe {
        CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as _);
        ShellExecuteExW(&mut info) != 0
    };
    if opened { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// When the process that has this pid now started (`Proc::start`; 0 for one Windows won't open, there too).
fn started(pid: u32) -> Option<u64> {
    let (pid, mut sys) = (sysinfo::Pid::from_u32(pid), sysinfo::System::new());
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::Some(&[pid]), true, sysinfo::ProcessRefreshKind::nothing());
    sys.process(pid).map(|p| p.start_time())
}

/// Ask a program to close, like clicking its close button. One without a window can't be asked, so it's ended (/F).
/// taskkill's own words aren't shown: they're in the display language and the console's character set.
/// `start`: when it started, as the list had it. Its pid may be another program's by now, and that one is left alone.
pub fn end_process(pid: u32, start: u64) -> std::io::Result<()> {
    if started(pid) != Some(start) {
        return Err(std::io::Error::other("it has already closed"));
    }
    let pid = pid.to_string();
    for force in [&[][..], &["/F"]] {
        if quiet(r"System32\taskkill.exe").args(["/PID", &pid]).args(force).output()?.status.success() {
            return Ok(());
        }
    }
    Err(std::io::Error::other("Windows didn't let Cinder end it. It may have ended already, be protected, or be running as administrator."))
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Windows keeps what the user switched off under Startup apps (Task Manager, Settings), beside the entries.
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

pub fn autostart_enabled() -> bool {
    let (k, v) = (wide(APPROVED_KEY), wide("Cinder"));
    let (mut flag, mut size) = ([0u8; 64], 64u32);
    // SAFETY: the buffer and its size in bytes match
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, k.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, null_mut(), flag.as_mut_ptr().cast(), &mut size) };
    reg_str(HKEY_CURRENT_USER, RUN_KEY, "Cinder").is_some() && startup_allowed((r == 0).then(|| &flag[..(size as usize).min(64)]))
}

/// Whether Windows starts a login item with this flag: its first byte is odd once the user has switched it off, and
/// there's no flag for one nobody has touched.
fn startup_allowed(flag: Option<&[u8]>) -> bool {
    flag.and_then(|f| f.first()).is_none_or(|b| b & 1 == 0)
}

/// The same login item the installer's "Open at login" option writes. Switched on, it also takes back a "disabled"
/// from Startup apps, which would keep Windows from starting it.
pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let (key, name) = (wide(RUN_KEY), wide("Cinder"));
    let delete = |key: &str| {
        // SAFETY: NUL-terminated strings
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), name.as_ptr()) } {
            2 => 0, // ERROR_FILE_NOT_FOUND: already off
            r => r,
        }
    };
    let r = if on {
        let cmd = wide(&format!("\"{}\"", std::env::current_exe()?.display()));
        // SAFETY: wide strings with their byte length including the terminator
        match unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, cmd.as_ptr().cast(), (cmd.len() * 2) as u32) } {
            0 => delete(APPROVED_KEY),
            r => r,
        }
    } else {
        delete(RUN_KEY)
    };
    if r == 0 { Ok(()) } else { Err(std::io::Error::from_raw_os_error(r as i32)) }
}

/// Where the setup program put Cinder for this account (its own note in the registry; the id is cinder.iss's AppId).
pub fn installed_dir() -> Option<std::path::PathBuf> {
    reg_str(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6E2D7C3A-58B1-4B7E-9C0F-3A1D2B4C5E6F}_is1", "InstallLocation").map(Into::into)
}

/// Whether this is the copy the setup program put in place, rather than a portable one or a build.
pub fn installed_copy() -> bool {
    let here = std::env::current_exe().ok().and_then(|e| e.parent().and_then(|d| d.canonicalize().ok()));
    here.is_some() && installed_dir().and_then(|d| d.canonicalize().ok()) == here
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
    fn a_program_that_never_ends_is_not_waited_for() {
        let mut slow = quiet(r"System32\ping.exe");
        slow.args(["-n", "6", "127.0.0.1"]);
        let asked = std::time::Instant::now();
        assert!(output_within(slow, 1).is_none() && asked.elapsed().as_secs() < 4, "{:?}", asked.elapsed());
        let mut quick = quiet(r"System32\cmd.exe");
        quick.args(["/c", "echo", "here"]);
        assert_eq!(String::from_utf8_lossy(&output_within(quick, 30).unwrap().stdout).trim(), "here");
        assert!(output_within(quiet(r"System32\cinder-has-no-such-program.exe"), 30).is_none());
    }

    #[test]
    fn a_driver_update_shows_its_version_once_the_card_is_back() {
        let card = |key: &str, luid: &str, driver: &str| Adapter { handle: 0, luid: luid.into(), key: key.into(), name: "Example".into(), ids: (0x8086, 0x56a0, 0, 0, 0), bus: 3, integrated: false, vram_total: 0, driver: driver.into() };
        let mut g = Gpu::open(card("0000:03:00.0", "LUID_A", "31.0.101.1"), true);
        assert_eq!(g.driver(), "31.0.101.1");
        let other = || card("0000:00:02.0", "LUID_B", "30.0.1.1");
        // the new driver is still being installed: only the other card is listed
        assert_eq!((g.reopen(vec![other()], true), g.driver()), (None, "31.0.101.1".into()));
        assert_eq!(g.reopen(vec![other(), card("0000:03:00.0", "LUID_C", "32.0.101.2")], true).as_deref(), Some("32.0.101.2"));
        assert_eq!((g.a.luid.as_str(), g.driver()), ("LUID_C", "32.0.101.2".into()));
    }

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
        assert!(drive_letters("Drive x").is_empty());
        // the volume these tests run from: its drive lists its letter, and a program on it is on that drive
        let exe = std::env::current_exe().unwrap();
        let root = crate::sessions::drive_letter(&exe.to_string_lossy()).unwrap();
        let disks = volume_disks(&root);
        assert!(!disks.is_empty() && disks.iter().all(|n| drive_letters(&format!("Drive {n}")).contains(&root)), "{root} {disks:?}");
        assert_eq!(gameprocs::drive_of(&exe).is_some(), disks.len() == 1);
        // the same drive, asked whole and asked only who it is
        let n = disks[0];
        let (disk, key) = (physical_drive(n).unwrap().0, with_drive(n, drive_ident).flatten().unwrap().key);
        assert!(!key.is_empty() && disk.key == key);
        assert!(volume_disks("0:\\").is_empty());
    }

    fn rows(list: &[(&str, f64)]) -> Vec<(String, f64)> {
        list.iter().map(|(n, x)| (n.to_string(), *x)).collect()
    }

    #[test]
    fn each_core_has_its_own_rated_clock() {
        // a P-core and an E-core, both at 1.5 times their rated clock; the total's is the average of the two
        let (perf, freq) = (rows(&[("0,1", 150.0), ("_Total", 150.0), ("0,0", 150.0), ("0,_Total", 150.0)]), rows(&[("0,0", 3500.0), ("0,1", 2600.0), ("0,_Total", 3050.0), ("_Total", 3050.0)]));
        let idle = rows(&[("0,0", 90.0), ("0,1", 25.0), ("0,_Total", 57.5), ("_Total", 57.5)]);
        assert_eq!(core_loads(&idle, &perf, &freq, 3050.0, &[1.0, 2.0]), [(10.0, 5250.0), (75.0, 3900.0)]);
        // no rated clock for one of them: the average stands in; no performance figure: no clock
        assert_eq!(core_loads(&idle, &perf, &freq[..1], 3050.0, &[])[1], (75.0, 4575.0));
        let one = core_loads(&idle, &perf[..1], &freq, 3050.0, &[]);
        assert!(one[0].1.is_nan() && one[1].1 == 3900.0, "matched by name, not by place in the list");
        // no idle counter: sysinfo's usage, in the same order
        assert_eq!(core_loads(&[], &perf, &freq, 3050.0, &[1.0, 2.0]), [(1.0, 5250.0), (2.0, 3900.0)]);
        let bare = core_loads(&[], &[], &[], f32::NAN, &[7.0]);
        assert!(bare.len() == 1 && bare[0].0 == 7.0 && bare[0].1.is_nan());
        assert_eq!((busy(100.4), busy(-0.2)), (0.0, 100.0));
    }

    #[test]
    fn every_processor_group_is_counted() {
        // 128 threads in two groups, listed as Windows does: in no useful order ("0,10" before "0,2")
        let mut names: Vec<(String, f64)> = (0..2).flat_map(|g| (0..64).map(move |n| (format!("{g},{n}"), if g == 1 { 100.0 } else { n as f64 }))).collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        let all = core_loads(&names, &[], &[], f32::NAN, &[0.0; 64]);
        assert_eq!((all.len(), all[0].0, all[2].0, all[63].0, all[64].0, all[127].0), (128, 100.0, 98.0, 37.0, 0.0, 0.0));
        // the first sample, before the idle counter has a value: sysinfo's 64, and nothing for the rest
        let first = core_loads(&[], &[], &names, f32::NAN, &[5.0; 64]);
        assert!(first.len() == 128 && first[63].0 == 5.0 && first[64].0.is_nan());

        // the stress test's threads: one group's worth each, and nothing to choose with one group
        assert_eq!((group_of(0, &[64, 64]), group_of(63, &[64, 64]), group_of(64, &[64, 64])), (Some((0, u64::MAX)), Some((0, u64::MAX)), Some((1, u64::MAX))));
        assert_eq!((group_of(47, &[48, 16]), group_of(48, &[48, 16])), (Some((0, (1 << 48) - 1)), Some((1, 0xFFFF))));
        assert_eq!((group_of(3, &[16]), group_of(64, &[48, 16]), group_of(0, &[])), (None, None, None));
        // this PC: never fewer than the standard library's one group
        assert!(logical_processors() >= std::thread::available_parallelism().unwrap().get());
    }

    #[test]
    fn a_program_without_a_window_is_ended() {
        let mut child = quiet(r"System32\ping.exe").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let start = ProcSampler::new().sample().iter().find(|p| p.pid == child.id()).map(|p| p.start).unwrap();
        // the same number, but listed for a process from another time
        let refused = end_process(child.id(), start + 1);
        let runs_on = child.try_wait().unwrap().is_none();
        let ended = end_process(child.id(), start);
        let gone = wait_exit(child.id(), 5000);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!((refused.unwrap_err().to_string().as_str(), runs_on), ("it has already closed", true));
        assert!(ended.is_ok() && gone, "{ended:?}");
        // and the dialog says so first
        assert!(crate::app::END_BODY.contains("no window") && crate::app::END_BODY.contains("ended at once"));
        // a process that isn't there any more
        assert_eq!(end_process(child.id(), start).unwrap_err().to_string(), "it has already closed");
    }

    #[test]
    fn only_web_links_go_to_the_shell() {
        assert!(is_link(Path::new("https://github.com/x/y/issues/new?title=a&body=b")));
        for file in [r"C:\Users\alex\logs", r"C:\Windows\notepad.exe", "http://example.com", "file:///C:/x.exe", r"\\server\https://x", ""] {
            assert!(!is_link(Path::new(file)), "{file}");
        }
    }

    #[test]
    fn a_login_item_can_be_switched_off_in_windows() {
        assert!(startup_allowed(None) && startup_allowed(Some(&[])) && startup_allowed(Some(&[2, 0, 0, 0])) && startup_allowed(Some(&[6, 0])));
        assert!(!startup_allowed(Some(&[3, 0, 0, 0, 0xDE, 0xAD])) && !startup_allowed(Some(&[7])));
    }

    /// The real login item, as Task Manager leaves it when it's disabled there. Changes this account's "Open at
    /// login" and leaves it off: cargo test live_login_item -- --ignored
    #[test]
    #[ignore = "changes this account's login item"]
    fn live_login_item() {
        set_autostart(true).unwrap();
        assert!(autostart_enabled());
        let (key, name, off) = (wide(APPROVED_KEY), wide("Cinder"), [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]);
        // SAFETY: NUL-terminated strings, and the value with its length
        assert_eq!(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_BINARY, off.as_ptr().cast(), off.len() as u32) }, 0);
        assert!(!autostart_enabled(), "disabled in Task Manager");
        set_autostart(true).unwrap();
        assert!(autostart_enabled(), "switched on again in Cinder");
        set_autostart(false).unwrap();
        assert!(!autostart_enabled());
    }

    /// Opens a page with a query in this account's browser: cargo test live_open_link -- --ignored
    #[test]
    #[ignore = "opens the browser"]
    fn live_open_link() {
        open(Path::new("https://example.com/?title=a&body=b"));
        std::thread::sleep(std::time::Duration::from_secs(8));
    }

    #[test]
    fn network_traffic_counts_once() {
        // a card, the virtual switch on it, a filter on the card (which reads as hardware too), and a loopback
        let was = net_cards(&[(0b1, true, 1, [1000, 100]), (0b0, true, 2, [1000, 100]), (0b11, true, 3, [1000, 100]), (0b0, false, 4, [9, 9])]);
        assert_eq!(was, HashMap::from([(1, [1000, 100])]));
        let now = net_cards(&[(0b1, true, 1, [51_000, 300]), (0b0, true, 2, [51_000, 300]), (0b1, true, 5, [7_000_000, 7_000_000])]);
        assert_eq!(net_moved(&was, &now), [50_000, 200], "a card plugged in just now is no spike");
        // counters that started over are not a huge number, and a card that's gone is no traffic
        assert_eq!((net_moved(&now, &was), net_moved(&was, &HashMap::new())), ([0, 0], [0, 0]));
        // no adapter says it's hardware: those with a hardware address, still without the filters
        assert_eq!(net_cards(&[(0b0, true, 2, [5, 6]), (0b10, true, 3, [5, 6]), (0b0, false, 4, [5, 6])]), HashMap::from([(2, [5, 6])]));
    }

    /// What this PC's own counters give, where there are no made-up rows to check: run on Windows only.
    #[test]
    fn a_sample_of_this_pc() {
        let (mut sampler, info) = Sampler::new(None, true);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let s = sampler.sample(true, None);
        assert_eq!(s.cores.len(), logical_processors());
        assert!(info.cpu_cores.ends_with(&format!(" {} threads", s.cores.len())), "{}", info.cpu_cores);
        let all = s.v[m::CPU_USE];
        assert!((0.0..=100.0).contains(&all) && s.cores.iter().all(|c| (0.0..=100.0).contains(&c.usage)), "{all} {:?}", s.cores.iter().map(|c| c.usage).collect::<Vec<_>>());
        // the page file's own counter, where Windows has it; never more than the file
        let pct = sampler.pdh.as_ref().map_or(f32::NAN, |q| q.value(sampler.paging));
        assert!(if pct.is_nan() { s.swap_used_gb.is_nan() } else { (s.swap_used_gb - s.swap_total_gb * pct / 100.0).abs() < 0.01 }, "{pct}% of {} is {}", s.swap_total_gb, s.swap_used_gb);
        assert!(s.v[m::NET_RX] >= 0.0 && s.v[m::NET_TX] >= 0.0);
        println!("cpu {all:.1} %, clocks {:?}, swap {} of {}, net {} {}", s.cores.iter().map(|c| c.mhz).collect::<Vec<_>>(), s.swap_used_gb, s.swap_total_gb, s.v[m::NET_RX], s.v[m::NET_TX]);
    }

    #[test]
    fn vram_is_the_cards_own_or_unknown() {
        let mem = rows(&[("luid_0x00000000_0x0000d1e2_phys_0", 1073741824.0), ("luid_0x00000000_0x0000D1E2_phys_1", 536870912.0), ("luid_0x00000000_0x0000AAAA_phys_0", 7e9)]);
        assert_eq!(vram_used(&mem, "LUID_0X00000000_0X0000D1E2"), 1.5);
        // no counter, or none for this card (its number changed with a driver update): unknown, never 0
        assert!(vram_used(&[], "LUID_0X00000000_0X0000D1E2").is_nan() && vram_used(&mem[2..], "LUID_0X00000000_0X0000D1E2").is_nan());
    }

    #[test]
    fn a_late_reading_gets_its_row() {
        // a fan that stood still when Cinder started
        let (mut idx, mut v) = (vec![m::CPU_USE, m::GPU_EDGE], [f32::NAN; m::N]);
        (v[m::CPU_USE], v[m::GPU_EDGE]) = (5.0, 40.0);
        add_seen(&mut idx, &v);
        assert_eq!(idx, [m::CPU_USE, m::GPU_EDGE]);
        v[m::GPU_FAN] = 900.0;
        add_seen(&mut idx, &v);
        // stopped again: the row stays, and there's one
        v[m::GPU_FAN] = f32::NAN;
        add_seen(&mut idx, &v);
        v[m::GPU_FAN] = 950.0;
        add_seen(&mut idx, &v);
        assert_eq!(idx, [m::CPU_USE, m::GPU_EDGE, m::GPU_FAN]);
    }

    #[test]
    fn integrated_graphics_arent_a_makers_card() {
        for (cards, want) in [
            // a GeForce beside a Ryzen's integrated graphics, and beside a Radeon
            (&[(0x10de, false), (0x1002, true)][..], [false, true]),
            (&[(0x10de, false), (0x1002, false)], [true, true]),
            (&[(0x1002, false), (0x8086, true)], [true, false]),
            (&[], [false, false]),
        ] {
            assert_eq!(gpu_makers(cards.iter().copied()), want, "{cards:x?}");
        }
    }

    #[test]
    fn nvidias_reason_fits_what_failed() {
        assert!(nvidia_missing(false, || false).contains("need the NVIDIA driver's nvml.dll"));
        assert!(nvidia_missing(false, || true).contains("didn't start") && !nvidia_missing(false, || true).contains("nvml.dll"));
        assert!(nvidia_missing(true, || panic!("safe mode loaded nvml.dll")).contains("safe mode"));
    }

    #[test]
    fn gpu_counter_names() {
        let rows = [
            ("pid_100_luid_0x00000000_0x0000d1e2_phys_0_eng_0_engtype_3D".to_string(), 30.0),
            ("pid_200_luid_0x00000000_0x0000D1E2_phys_0_eng_0_engtype_3D".to_string(), 25.0),
            ("pid_200_luid_0x00000000_0x0000D1E2_phys_0_eng_5_engtype_Video Decode".to_string(), 40.0),
            // a second engine of a type isn't added to the first
            ("pid_100_luid_0x00000000_0x0000D1E2_phys_0_eng_6_engtype_Video Decode".to_string(), 40.0),
            ("pid_300_luid_0x00000000_0x0000AAAA_phys_0_eng_0_engtype_3D".to_string(), 5.0),
            // nor is a program's use of a second card
            ("pid_400_luid_0x00000000_0x0000D1E2_phys_0_eng_7_engtype_Copy".to_string(), 30.0),
            ("pid_400_luid_0x00000000_0x0000BBBB_phys_0_eng_7_engtype_Copy".to_string(), 20.0),
        ];
        let gpu = engine_busy(&rows, false);
        assert_eq!(gpu["LUID_0X00000000_0X0000D1E2"], 55.0); // 3D summed over processes beats video decode
        assert_eq!(gpu["LUID_0X00000000_0X0000AAAA"], 5.0);
        let procs = engine_busy(&rows, true);
        assert_eq!((procs["100"], procs["200"], procs["400"]), (40.0, 40.0, 30.0));
    }

    #[test]
    fn a_game_is_started_and_one_that_cant_be_says_so() {
        use crate::games::start::Start;
        let run = |what| {
            let (tx, rx) = std::sync::mpsc::channel();
            super::start(what, false, move |r| drop(tx.send(r)));
            rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap()
        };
        let mark = std::env::temp_dir().join(format!("cinder-start-{}", std::process::id()));
        let _ = std::fs::remove_file(&mark);
        assert_eq!(run(Start::In(std::env::temp_dir(), r"C:\Windows\System32\cmd.exe".into(), format!("/c type nul > cinder-start-{}", std::process::id()))), Ok(()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !mark.is_file() {
            assert!(std::time::Instant::now() < until, "the program didn't run");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&mark);
        assert!(run(Start::Program(std::env::temp_dir().join("cinder-no-such-game.exe"), String::new())).is_err());
        assert!(run(Start::App("Example.NoSuchGame_8wekyb3d8bbwe!Game".into())).is_err());
    }
}
