//! Variable refresh as the kernel sees it: each output's "vrr_capable" property (the driver accepts variable refresh
//! on the monitor plugged in there) and its CRTC's "VRR_ENABLED" (the compositor is asking for it right now), read
//! from the graphics device (/dev/dri/cardN) with DRM's read-only "get" ioctls. sysfs has neither.
//!
//! Opening that device has one hazard: the first program to open it while nobody else is its master becomes the
//! display master, and a program that keeps that role can leave the screen dark. The rule that keeps it safe:
//! `outputs` is only called from the Display page's own background refresh, never the System page's (a window is on
//! screen, so a compositor is normally running and already master); the device is opened read-only and
//! close-on-exec; the very first call on it is DROP_MASTER, which fails for a program that isn't master and succeeds
//! only if Cinder had just been made master, in which case nothing is read at all and that device isn't opened again
//! while Cinder runs; then a handful of properties are read and the device is closed before returning. It is never
//! kept open, no mode is ever set, and none of the ioctls used writes anything (GETCONNECTOR is asked in the form
//! that never makes the kernel probe the monitor). Anything that fails means "unknown".

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// drm.h: DRM_IOWR('d' numbers) for the structs below, and DRM_IO(0x1f).
const GETRESOURCES: u64 = 0xC040_64A0;
const GETENCODER: u64 = 0xC014_64A6;
const GETCONNECTOR: u64 = 0xC050_64A7;
const GETPROPERTY: u64 = 0xC040_64AA;
const OBJ_GETPROPERTIES: u64 = 0xC020_64B9;
const DROP_MASTER: u64 = 0x0000_641F;
// drm_mode.h: DRM_MODE_OBJECT_CRTC and _CONNECTOR.
const CRTC: u32 = 0xcccc_cccc;
const CONNECTOR: u32 = 0xc0c0_c0c0;
/// More connectors or properties than this isn't a graphics device answering sensibly.
const MOST: usize = 256;
/// sizeof(struct drm_mode_modeinfo).
const MODE_BYTES: usize = 68;

/// struct drm_mode_card_res.
#[repr(C)]
#[derive(Default)]
struct CardRes {
    fb_id_ptr: u64,
    crtc_id_ptr: u64,
    connector_id_ptr: u64,
    encoder_id_ptr: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
}

/// struct drm_mode_get_encoder.
#[repr(C)]
#[derive(Default)]
struct GetEncoder {
    encoder_id: u32,
    encoder_type: u32,
    crtc_id: u32,
    possible_crtcs: u32,
    possible_clones: u32,
}

/// struct drm_mode_get_connector.
#[repr(C)]
#[derive(Default)]
struct GetConnector {
    encoders_ptr: u64,
    modes_ptr: u64,
    props_ptr: u64,
    prop_values_ptr: u64,
    count_modes: u32,
    count_props: u32,
    count_encoders: u32,
    encoder_id: u32,
    connector_id: u32,
    connector_type: u32,
    connector_type_id: u32,
    connection: u32,
    mm_width: u32,
    mm_height: u32,
    subpixel: u32,
    pad: u32,
}

/// struct drm_mode_get_property.
#[repr(C)]
#[derive(Default)]
struct GetProperty {
    values_ptr: u64,
    enum_blob_ptr: u64,
    prop_id: u32,
    flags: u32,
    name: [u8; 32],
    count_values: u32,
    count_enum_blobs: u32,
}

/// struct drm_mode_obj_get_properties.
#[repr(C)]
#[derive(Default)]
struct ObjGetProperties {
    props_ptr: u64,
    prop_values_ptr: u64,
    count_props: u32,
    obj_id: u32,
    obj_type: u32,
}

/// One ioctl on the open device, true when the kernel accepted it. Tests pass a made-up kernel.
type Ioctl<'a> = &'a mut dyn FnMut(u64, *mut c_void) -> bool;

fn call<T>(io: Ioctl, request: u64, arg: &mut T) -> Option<()> {
    io(request, arg as *mut T as *mut c_void).then_some(())
}

/// What the kernel says about one output.
#[derive(Debug, PartialEq)]
pub struct Output {
    /// The kernel's name for it, as in sysfs: "HDMI-A-1".
    pub name: String,
    /// The vrr_capable property; None when the driver has none on this output (one whose properties can't be read
    /// isn't listed at all).
    pub capable: Option<bool>,
    /// A CRTC is driving it (it's switched on).
    pub lit: bool,
    /// That CRTC's VRR_ENABLED property; None without a CRTC or without the property.
    pub engaged: Option<bool>,
}

/// Devices nobody else was master of when Cinder opened them (X on NVIDIA's own driver, a card no desktop uses):
/// opening one again would make Cinder its master for a moment every time, so it's left alone for the rest of the run.
static UNHELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
// said in the past tense and with how long it lasts: a desktop may take the device back (a return from a text console)
const UNHELD_WHY: &str = "no other program was holding this graphics device when Cinder looked, so it's left alone until Cinder is restarted";

/// Every output of the graphics device at `dev` (/dev/dri/card0), or why it couldn't be asked, to finish "…: <this>".
/// See the module's header for when this may be called.
pub fn outputs(dev: &Path) -> Result<Vec<Output>, &'static str> {
    use std::os::fd::AsRawFd;
    if UNHELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|p| p == dev) {
        return Err(UNHELD_WHY);
    }
    // File::open is read-only and close-on-exec; dropping `f` on every way out closes it
    let f = std::fs::File::open(dev).map_err(|_| "Cinder isn't allowed to open the graphics device (/dev/dri)")?;
    let fd = f.as_raw_fd();
    let mut io = |request: u64, arg: *mut c_void| loop {
        // SAFETY: `fd` is open for as long as `f` lives, and `read` passes each request the struct drm_mode.h gives it
        if unsafe { libc::ioctl(fd, request as _, arg) } == 0 {
            return true;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    };
    let got = ask(&mut io);
    if got == Err(UNHELD_WHY) {
        UNHELD.lock().unwrap_or_else(|e| e.into_inner()).push(dev.to_path_buf());
    }
    got
}

/// What an open device says. Nothing is read from one Cinder was just made master of.
fn ask(io: Ioctl) -> Result<Vec<Output>, &'static str> {
    // dropping master only works for the master: if it did, no compositor holds the device, and Cinder leaves it alone
    if io(DROP_MASTER, std::ptr::null_mut()) {
        return Err(UNHELD_WHY);
    }
    read(io).ok_or("the graphics device didn't answer")
}

/// An object's properties as (id, value). The kernel fills the lists only when they're big enough, so it's asked
/// for the count first.
fn props(io: Ioctl, obj_id: u32, obj_type: u32) -> Option<Vec<(u32, u64)>> {
    let mut g = ObjGetProperties { obj_id, obj_type, ..Default::default() };
    call(io, OBJ_GETPROPERTIES, &mut g)?;
    let n = g.count_props as usize;
    if n == 0 || n > MOST {
        return None;
    }
    let (mut ids, mut values) = (vec![0u32; n], vec![0u64; n]);
    let mut g = ObjGetProperties { props_ptr: ids.as_mut_ptr() as u64, prop_values_ptr: values.as_mut_ptr() as u64, count_props: n as u32, obj_id, obj_type };
    call(io, OBJ_GETPROPERTIES, &mut g)?;
    // one more appeared in between: nothing was filled in
    (g.count_props as usize <= n).then(|| ids.into_iter().zip(values).take(g.count_props as usize).collect())
}

/// The value of the property called `want`. `names` remembers each property's name for this device.
fn value(io: Ioctl, names: &mut HashMap<u32, String>, props: &[(u32, u64)], want: &str) -> Option<u64> {
    props.iter().find_map(|&(id, v)| {
        if let Entry::Vacant(unnamed) = names.entry(id) {
            // no room given for the property's values or enum names: only its name is wanted
            let mut p = GetProperty { prop_id: id, ..Default::default() };
            call(io, GETPROPERTY, &mut p)?;
            let end = p.name.iter().position(|b| *b == 0).unwrap_or(p.name.len());
            unnamed.insert(String::from_utf8_lossy(&p.name[..end]).into_owned());
        }
        (names[&id] == want).then_some(v)
    })
}

fn read(io: Ioctl) -> Option<Vec<Output>> {
    let mut res = CardRes::default();
    call(io, GETRESOURCES, &mut res)?;
    let n = res.count_connectors as usize;
    if n > MOST {
        return None;
    }
    let mut ids = vec![0u32; n];
    // only the connectors are asked for: the other lists stay at zero entries, which the kernel then doesn't fill
    let mut res = CardRes { connector_id_ptr: ids.as_mut_ptr() as u64, count_connectors: n as u32, ..Default::default() };
    call(io, GETRESOURCES, &mut res)?;
    ids.truncate(res.count_connectors as usize);
    let mut names = HashMap::new();
    let outs = ids.into_iter().filter_map(|id| {
        // room for one mode: asked with none, the kernel would take it as a request to probe the monitor
        let mut mode = [0u8; MODE_BYTES];
        let mut c = GetConnector { connector_id: id, modes_ptr: mode.as_mut_ptr() as u64, count_modes: 1, ..Default::default() };
        call(io, GETCONNECTOR, &mut c)?;
        // properties that can't be read (the connector went away) aren't "no vrr_capable": the output is left out
        let p = props(io, id, CONNECTOR)?;
        let capable = value(io, &mut names, &p, "vrr_capable").map(|v| v != 0);
        let mut e = GetEncoder { encoder_id: c.encoder_id, ..Default::default() };
        let crtc = (c.encoder_id != 0 && call(io, GETENCODER, &mut e).is_some() && e.crtc_id != 0).then_some(e.crtc_id);
        let engaged = crtc.and_then(|crtc| props(io, crtc, CRTC)).and_then(|p| value(io, &mut names, &p, "VRR_ENABLED")).map(|v| v != 0);
        Some(Output { name: format!("{}-{}", kind(c.connector_type), c.connector_type_id), capable, lit: crtc.is_some(), engaged })
    });
    Some(outs.collect())
}

/// The kernel's name for a connector type (drm_connector_enum_list), which with its number makes the sysfs name.
fn kind(connector_type: u32) -> &'static str {
    const KINDS: [&str; 21] = ["Unknown", "VGA", "DVI-I", "DVI-D", "DVI-A", "Composite", "SVIDEO", "LVDS", "Component", "DIN", "DP", "HDMI-A", "HDMI-B", "TV", "eDP", "Virtual", "DSI", "DPI", "Writeback", "SPI", "USB"];
    KINDS.get(connector_type as usize).copied().unwrap_or("Unknown")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// _IOWR('d', nr, size) as the kernel builds it.
    fn iowr(nr: u64, size: usize) -> u64 {
        3 << 30 | (size as u64) << 16 | (b'd' as u64) << 8 | nr
    }

    #[test]
    fn structs_and_ioctl_numbers_match_the_kernels() {
        assert_eq!((size_of::<CardRes>(), size_of::<GetEncoder>(), size_of::<GetConnector>(), size_of::<GetProperty>(), size_of::<ObjGetProperties>()), (64, 20, 80, 64, 32));
        assert_eq!(GETRESOURCES, iowr(0xA0, size_of::<CardRes>()));
        assert_eq!(GETENCODER, iowr(0xA6, size_of::<GetEncoder>()));
        assert_eq!(GETCONNECTOR, iowr(0xA7, size_of::<GetConnector>()));
        assert_eq!(GETPROPERTY, iowr(0xAA, size_of::<GetProperty>()));
        assert_eq!(OBJ_GETPROPERTIES, iowr(0xB9, size_of::<ObjGetProperties>()));
        // DRM_IO: no direction, no size
        assert_eq!(DROP_MASTER, (b'd' as u64) << 8 | 0x1f);
        assert_eq!((std::mem::offset_of!(GetConnector, encoder_id), std::mem::offset_of!(GetProperty, name), std::mem::offset_of!(ObjGetProperties, obj_id)), (44, 24, 20));
    }

    #[test]
    fn connector_names_match_sysfs() {
        let names = [(11, "HDMI-A"), (10, "DP"), (14, "eDP"), (1, "VGA"), (3, "DVI-D"), (7, "LVDS"), (16, "DSI"), (18, "Writeback"), (20, "USB"), (0, "Unknown"), (99, "Unknown")];
        for (n, name) in names {
            assert_eq!(kind(n), name);
        }
        // every kind the page knows a port for keeps mapping to it
        for (n, port) in [(11, Some("HDMI")), (10, Some("DisplayPort")), (14, Some("Built-in")), (18, None)] {
            assert_eq!(super::super::port(&format!("{}-1", kind(n))), port);
        }
    }

    /// A made-up graphics device: connectors (id, type, number, encoder), encoders (id, crtc), each object's
    /// properties, and property names. It answers the way the kernel does, and notes every request made.
    #[derive(Default)]
    struct Fake {
        connectors: Vec<(u32, u32, u32, u32)>,
        encoders: Vec<(u32, u32)>,
        props: HashMap<u32, Vec<(u32, u64)>>,
        names: HashMap<u32, &'static str>,
        asked: Vec<u64>,
        probes: u32,
    }

    impl Fake {
        fn ioctl(&mut self, request: u64, arg: *mut c_void) -> bool {
            self.asked.push(request);
            // SAFETY: `read` passes each request its own struct, and lists as long as the counts it states
            unsafe {
                match request {
                    GETRESOURCES => {
                        let r = &mut *(arg as *mut CardRes);
                        for (i, c) in self.connectors.iter().enumerate().take(r.count_connectors as usize) {
                            *(r.connector_id_ptr as *mut u32).add(i) = c.0;
                        }
                        assert_eq!((r.count_fbs, r.count_crtcs, r.count_encoders), (0, 0, 0), "only connectors are asked for");
                        r.count_connectors = self.connectors.len() as u32;
                    }
                    GETCONNECTOR => {
                        let r = &mut *(arg as *mut GetConnector);
                        let Some(c) = self.connectors.iter().find(|c| c.0 == r.connector_id) else { return false };
                        self.probes += (r.count_modes == 0) as u32;
                        (r.connector_type, r.connector_type_id, r.encoder_id, r.count_modes) = (c.1, c.2, c.3, 3);
                    }
                    GETENCODER => {
                        let r = &mut *(arg as *mut GetEncoder);
                        let Some(e) = self.encoders.iter().find(|e| e.0 == r.encoder_id) else { return false };
                        r.crtc_id = e.1;
                    }
                    OBJ_GETPROPERTIES => {
                        let r = &mut *(arg as *mut ObjGetProperties);
                        let Some(p) = self.props.get(&r.obj_id) else { return false };
                        if r.count_props as usize >= p.len() {
                            for (i, (id, v)) in p.iter().enumerate() {
                                *(r.props_ptr as *mut u32).add(i) = *id;
                                *(r.prop_values_ptr as *mut u64).add(i) = *v;
                            }
                        }
                        r.count_props = p.len() as u32;
                    }
                    GETPROPERTY => {
                        let r = &mut *(arg as *mut GetProperty);
                        let Some(name) = self.names.get(&r.prop_id) else { return false };
                        r.name[..name.len()].copy_from_slice(name.as_bytes());
                    }
                    _ => return false,
                }
            }
            true
        }
    }

    /// DP-1 in use with variable refresh on, HDMI-A-1 capable but idle, DP-2 switched off, and a writeback connector.
    fn fake() -> Fake {
        Fake {
            connectors: vec![(80, 10, 1, 70), (81, 11, 1, 71), (82, 10, 2, 0), (83, 18, 1, 0)],
            encoders: vec![(70, 60), (71, 61)],
            props: HashMap::from([(80, vec![(1, 0), (2, 1)]), (81, vec![(1, 0), (2, 1)]), (82, vec![(1, 0), (2, 0)]), (83, vec![(1, 0)]), (60, vec![(3, 1), (4, 1)]), (61, vec![(3, 1), (4, 0)])]),
            names: HashMap::from([(1, "EDID"), (2, "vrr_capable"), (3, "ACTIVE"), (4, "VRR_ENABLED")]),
            ..Default::default()
        }
    }

    fn out(name: &str, capable: Option<bool>, lit: bool, engaged: Option<bool>) -> Output {
        Output { name: name.into(), capable, lit, engaged }
    }

    #[test]
    fn reads_capability_and_the_compositors_request() {
        let mut k = fake();
        let outs = read(&mut |r, a| k.ioctl(r, a)).unwrap();
        assert_eq!(outs, [out("DP-1", Some(true), true, Some(true)), out("HDMI-A-1", Some(true), true, Some(false)), out("DP-2", Some(false), false, None), out("Writeback-1", None, false, None)]);
        // nothing but the five "get" requests, each name asked once, and never a probe of the monitor
        assert!(k.asked.iter().all(|r| [GETRESOURCES, GETCONNECTOR, GETENCODER, OBJ_GETPROPERTIES, GETPROPERTY].contains(r)), "{:x?}", k.asked);
        assert_eq!((k.asked.iter().filter(|r| **r == GETPROPERTY).count(), k.probes), (4, 0));
    }

    #[test]
    fn a_driver_without_the_properties_and_a_device_that_fails() {
        // no vrr_capable, no VRR_ENABLED (an old or simple driver): unknown, not "no"
        let mut k = fake();
        k.names = HashMap::from([(1, "EDID"), (2, "other"), (3, "ACTIVE"), (4, "other too")]);
        let outs = read(&mut |r, a| k.ioctl(r, a)).unwrap();
        assert_eq!(outs[0], out("DP-1", None, true, None));
        // an encoder or a property the kernel won't describe: that part is unknown, the rest still reads
        let mut k = fake();
        (k.encoders, k.names) = (vec![(71, 61)], HashMap::from([(2, "vrr_capable"), (4, "VRR_ENABLED")]));
        let outs = read(&mut |r, a| k.ioctl(r, a)).unwrap();
        assert_eq!(outs[..2], [out("DP-1", Some(true), false, None), out("HDMI-A-1", Some(true), true, Some(false))]);
        // a connector that went away between the list and the question is left out
        let mut k = fake();
        let mut calls = 0;
        let outs = read(&mut |r, a| {
            calls += (r == GETCONNECTOR) as u32;
            !(r == GETCONNECTOR && calls == 1) && k.ioctl(r, a)
        });
        assert_eq!(outs.unwrap().len(), 3);
        // so is one whose properties can't be read: that's not a driver without vrr_capable
        let mut k = fake();
        k.props.remove(&80);
        let outs = read(&mut |r, a| k.ioctl(r, a)).unwrap();
        assert_eq!(outs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(), ["HDMI-A-1", "DP-2", "Writeback-1"]);
        // no connectors, a device that isn't a graphics device, and one claiming a silly number of connectors
        assert_eq!(read(&mut |r, a| Fake::default().ioctl(r, a)), Some(vec![]));
        assert_eq!(read(&mut |_, _| false), None);
        let mut silly = |r: u64, a: *mut c_void| {
            // SAFETY: GETRESOURCES is the only request made before this gives up
            unsafe { (*(a as *mut CardRes)).count_connectors = 100_000 };
            r == GETRESOURCES
        };
        assert_eq!(read(&mut silly), None);
        // something that isn't a device at all
        assert!(outputs(Path::new("/nonexistent/card9")).is_err());
        let file = std::env::temp_dir().join(format!("cinder-notdrm-{}", std::process::id()));
        std::fs::write(&file, b"").unwrap();
        let got = outputs(&file);
        let _ = std::fs::remove_file(&file);
        assert_eq!(got, Err("the graphics device didn't answer"));
    }

    #[test]
    fn a_device_nobody_holds_is_left_alone_for_good() {
        // DROP_MASTER working means Cinder had been made master: nothing more is asked
        let mut asked = Vec::new();
        let got = ask(&mut |r, _| {
            asked.push(r);
            r == DROP_MASTER
        });
        assert_eq!((got, asked), (Err(UNHELD_WHY), vec![DROP_MASTER]));
        // the usual case: it fails, and the device is read
        let mut k = fake();
        assert_eq!(ask(&mut |r, a| k.ioctl(r, a)).map(|outs| outs.len()), Ok(4));
        assert_eq!(k.asked[0], DROP_MASTER);
        // once noted, the device isn't even opened again: a path that can't be opened gives the same answer
        let dev = Path::new("/nonexistent/cinder-unheld-card");
        assert_eq!(outputs(dev), Err("Cinder isn't allowed to open the graphics device (/dev/dri)"));
        UNHELD.lock().unwrap().push(dev.to_path_buf());
        assert_eq!(outputs(dev), Err(UNHELD_WHY));
        // the note outlives the moment it was made, so the reason mustn't read as the state now
        assert!(UNHELD_WHY.contains("was holding") && UNHELD_WHY.contains("until Cinder is restarted") && !UNHELD_WHY.contains(" is holding"));
    }

    /// On a real PC: `cargo test --release live_drm -- --ignored --nocapture`. Read-only, as the module's header
    /// says. Checks the kernel's outputs carry the names sysfs gives them, and prints what was read.
    #[test]
    #[ignore]
    fn live_drm_outputs_match_sysfs() {
        let mut cards = 0;
        for ent in std::fs::read_dir("/sys/class/drm").unwrap().flatten() {
            let card = ent.file_name().to_string_lossy().into_owned();
            if !card.starts_with("card") || card.contains('-') {
                continue;
            }
            let outs = outputs(&Path::new("/dev/dri").join(&card)).unwrap();
            println!("{card}: {outs:#?}");
            assert!(!outs.is_empty());
            for o in &outs {
                assert!(Path::new("/sys/class/drm").join(format!("{card}-{}", o.name)).exists(), "{card}-{} isn't in sysfs", o.name);
            }
            cards += 1;
        }
        assert!(cards > 0, "no graphics device");
    }
}
