//! Monitors on Windows: the active display paths (QueryDisplayConfig) for the mode, port, HDR and bit depth, and each
//! one's EDID from that monitor's own registry key, never by walking every monitor Windows has seen. For the
//! Display page, `displays_with_vrr` also asks the graphics driver about variable refresh: NVIDIA's through NVAPI
//! (possible, requested, active), AMD's through ADLX (FreeSync supported and switched on); Intel's has no interface
//! Cinder can check, so there the monitor's EDID is all there is. Windows itself reports none of it.

use super::{from_wide, reg_str, wide};
use crate::display::Monitor;
use crate::nvapi::Nvapi;
use crate::vrr::{self, Desktop, Gpu, Setting};
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};

pub fn displays() -> Vec<Monitor> {
    paths(monitor)
}

/// NVIDIA's library, loaded once and kept: the driver's own, from System32.
static NVAPI: OnceLock<Option<Nvapi>> = OnceLock::new();

/// The monitors, with what the graphics driver says about variable refresh on each. Called from the Display page's
/// background refresh. Safe mode loads no graphics vendor's library, which leaves the EDID.
pub fn displays_with_vrr(safe: bool) -> Vec<Monitor> {
    let found = paths(|p, modes| (monitor(p, modes), gdi_name(p), adapter_path(p)));
    // Windows' own switch, only when Windows has written it (Settings > Display > Graphics)
    let windows = reg_str(HKEY_CURRENT_USER, r"Software\Microsoft\DirectX\UserGpuPreferences", "DirectXUserGlobalSettings").and_then(|s| vrr::windows_setting(&s));
    let amd_monitors = found.iter().filter(|f| vrr::gpu_from_path(&f.2) == Some(Gpu::Amd)).count();
    // asked once for all of AMD's monitors
    let mut amd: Option<Option<Vec<vrr::AmdDisplay>>> = None;
    let mut list = Vec::with_capacity(found.len());
    for (mut m, gdi, adapter) in found {
        let name = m.name();
        let s = &mut m.vrr_seen;
        (s.desktop, s.gpu, s.windows_setting) = (Desktop::Windows, vrr::gpu_from_path(&adapter), windows);
        match s.gpu {
            _ if safe => s.blind = Some("Cinder is in safe mode, which doesn't load the graphics driver's library"),
            Some(Gpu::Nvidia) => match NVAPI.get_or_init(Nvapi::load) {
                None => s.blind = Some("NVIDIA's driver library (nvapi64.dll) didn't load"),
                Some(nv) => match nv.display_id(&gdi) {
                    Some(id) => s.nvidia(nv.vrr(id), nv.caps(id)),
                    None => s.blind = Some("NVIDIA's driver didn't recognise this display"),
                },
            },
            Some(Gpu::Amd) => match amd.get_or_insert_with(crate::sys::adlx::freesync) {
                None => s.blind = Some("AMD's driver library (ADLX) didn't start"),
                Some(entries) => match vrr::amd_entry(&name, amd_monitors == 1, entries).or_else(|| vrr::amd_entry(&m.os_name, false, entries)) {
                    Some((supported, on)) => s.amd(supported, on),
                    None => s.blind = Some("AMD's driver lists monitors by name, and it isn't clear which of them this one is"),
                },
            },
            Some(Gpu::Intel) => s.blind = Some("Intel's driver has no interface for it that Cinder can check, so only the monitor's EDID is read"),
            None => s.blind = Some("this graphics driver has no interface for it"),
        }
        m.vrr = m.vrr_seen.setting.map(|s| match s {
            Setting::Off => "Off",
            Setting::On => "On",
            Setting::Auto => "Automatic",
        });
        list.push(m);
    }
    list
}

/// `read` for each active display path.
fn paths<T>(read: impl Fn(&DISPLAYCONFIG_PATH_INFO, &[DISPLAYCONFIG_MODE_INFO]) -> T) -> Vec<T> {
    // a monitor plugged in between the two calls makes the buffers too small: ask again
    for _ in 0..3 {
        let (mut np, mut nm) = (0u32, 0u32);
        // SAFETY: two counts to fill
        if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) } != 0 {
            break;
        }
        // SAFETY: plain C structs, for which all zeroes is valid
        let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![unsafe { std::mem::zeroed() }; np as usize];
        let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![unsafe { std::mem::zeroed() }; nm as usize];
        // SAFETY: each array holds the count passed with it; no topology is asked for
        match unsafe { QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), null_mut()) } {
            0 => {
                paths.truncate(np as usize);
                modes.truncate(nm as usize);
                return paths.iter().map(|p| read(p, &modes)).collect();
            }
            ERROR_INSUFFICIENT_BUFFER => continue,
            _ => break,
        }
    }
    Vec::new()
}

fn monitor(p: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Monitor {
    let t = &p.targetInfo;
    let header = |kind, size: usize| DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: t.adapterId, id: t.id };
    // SAFETY: plain C structs; each request names the struct it heads and its size
    let (mut name, mut color): (DISPLAYCONFIG_TARGET_DEVICE_NAME, DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    name.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size_of_val(&name));
    color.header = header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of_val(&color));
    // the pointer covers the whole struct, which Windows fills in past the header
    let named = unsafe { DisplayConfigGetDeviceInfo((&raw mut name).cast()) } == 0;
    let colored = unsafe { DisplayConfigGetDeviceInfo((&raw mut color).cast()) } == 0;
    // SAFETY: without QDC_VIRTUAL_MODE_AWARE the union is the mode's index; infoType says which mode it is
    let signal = modes.get(unsafe { t.Anonymous.modeInfoIdx } as usize)
        .filter(|m| m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET)
        .map(|m| unsafe { m.Anonymous.targetMode.targetVideoSignalInfo });
    let mode = signal.filter(|s| s.activeSize.cx > 0 && s.vSyncFreq.Denominator > 0)
        .map(|s| (s.activeSize.cx, s.activeSize.cy, s.vSyncFreq.Numerator as f64 / s.vSyncFreq.Denominator as f64));
    // SAFETY: the bit-field's whole value
    let flags = unsafe { color.Anonymous.value };
    let path = if named { from_wide(&name.monitorDevicePath) } else { String::new() };
    Monitor {
        port: port(if named { name.outputTechnology } else { t.outputTechnology }),
        os_name: if named { from_wide(&name.monitorFriendlyDeviceName) } else { String::new() },
        edid: edid_key(&path).and_then(|k| edid(&k)).and_then(|b| crate::edid::parse(&b)),
        mode,
        // advancedColorEnabled, but not when it only means colour management on an SDR screen (wideColorEnforced, 24H2)
        hdr_on: colored.then_some(flags & 2 != 0 && flags & 4 == 0),
        bpc: Some(color.bitsPerColorChannel).filter(|b| colored && *b > 0),
        encoding: if colored { encoding(color.colorEncoding) } else { None },
        ..Default::default()
    }
}

fn info_header(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, size: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: adapter, id }
}

/// Windows' name for the screen a path shows ("\\.\DISPLAY1"), which is how NVIDIA's driver finds the display.
fn gdi_name(p: &DISPLAYCONFIG_PATH_INFO) -> String {
    // SAFETY: a plain C struct; the request names it and its size, and Windows fills it past the header
    let mut name: DISPLAYCONFIG_SOURCE_DEVICE_NAME = unsafe { std::mem::zeroed() };
    name.header = info_header(DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size_of_val(&name), p.sourceInfo.adapterId, p.sourceInfo.id);
    if unsafe { DisplayConfigGetDeviceInfo((&raw mut name).cast()) } == 0 { from_wide(&name.viewGdiDeviceName) } else { String::new() }
}

/// The device path of the graphics card driving a path ("\\?\PCI#VEN_10DE&DEV_…"), which names the card's maker.
fn adapter_path(p: &DISPLAYCONFIG_PATH_INFO) -> String {
    // SAFETY: as in gdi_name
    let mut name: DISPLAYCONFIG_ADAPTER_NAME = unsafe { std::mem::zeroed() };
    name.header = info_header(DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME, size_of_val(&name), p.targetInfo.adapterId, p.targetInfo.id);
    if unsafe { DisplayConfigGetDeviceInfo((&raw mut name).cast()) } == 0 { from_wide(&name.adapterDevicePath) } else { String::new() }
}

fn port(t: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> Option<&'static str> {
    Some(match t {
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => "HDMI",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_USB_TUNNEL => "DisplayPort",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED => "Built-in",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => "DVI",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => "VGA",
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST => "Wireless (Miracast)",
        _ => return None,
    })
}

fn encoding(e: i32) -> Option<&'static str> {
    ["RGB", "YCbCr 4:4:4", "YCbCr 4:2:2", "YCbCr 4:2:0"].get(usize::try_from(e).ok()?).copied()
}

/// "\\?\DISPLAY#<model>#<instance>#{guid}" → that monitor's key under HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY.
fn edid_key(path: &str) -> Option<String> {
    let mut part = path.strip_prefix(r"\\?\")?.split('#');
    let (class, model, instance) = (part.next()?, part.next()?, part.next()?);
    let plain = |s: &str| !s.is_empty() && !s.contains(['\\', '/']);
    (class.eq_ignore_ascii_case("DISPLAY") && plain(model) && plain(instance)).then(|| format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{model}\{instance}\Device Parameters"))
}

fn edid(key: &str) -> Option<Vec<u8>> {
    let (k, v) = (wide(key), wide("EDID"));
    let mut buf = vec![0u8; 256 * 128]; // the most an EDID can be
    let mut size = buf.len() as u32;
    // SAFETY: the buffer and its size in bytes match
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, k.as_ptr(), v.as_ptr(), RRF_RT_REG_BINARY, null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    (r == 0).then(|| {
        buf.truncate(size as usize);
        buf
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edid_key_from_the_monitor_path() {
        let p = r"\\?\DISPLAY#XYZ1234#5&1a2b3c4d&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(edid_key(p).as_deref(), Some(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\XYZ1234\5&1a2b3c4d&0&UID4352\Device Parameters"));
        assert_eq!(edid_key(r"\\?\DISPLAY#XYZ1234#..\..\Control#{guid}"), None);
        assert_eq!(edid_key(r"\\?\USB#VID_1234#x#{guid}"), None);
        assert_eq!(edid_key(""), None);
    }

    #[test]
    fn port_kinds() {
        assert_eq!(port(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI), Some("HDMI"));
        assert_eq!(port(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL), Some("Built-in"));
        assert_eq!(port(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_OTHER), None);
        assert_eq!((encoding(0), encoding(3), encoding(4), encoding(-1)), (Some("RGB"), Some("YCbCr 4:2:0"), None, None));
    }
}
