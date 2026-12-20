//! Monitors on Windows: the active display paths (QueryDisplayConfig) for the mode, port, HDR and bit depth, and each
//! one's EDID from that monitor's own registry key, never by walking every monitor Windows has seen.

use super::{from_wide, wide};
use crate::display::Monitor;
use std::ptr::null_mut;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};

pub fn displays() -> Vec<Monitor> {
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
                return paths.iter().map(|p| monitor(p, &modes)).collect();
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
