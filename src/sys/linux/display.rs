//! Monitors on Linux: DRM's sysfs files for what's plugged in and its EDID, and the Wayland compositor for the mode
//! in use, scale, HDR and the variable refresh setting. `displays` never opens /dev/dri: with no compositor holding it
//! (a VT switch, a compositor restart) that would make Cinder the display master and could leave the screen dark.
//! Only `displays_with_vrr`, which the Display page's background refresh calls while Cinder's window is on screen,
//! reads the kernel's variable refresh properties from it, under the rule drm.rs states.

use super::{rd, sys};
use crate::display::Monitor;
use crate::vrr::{Desktop, Gpu, Source};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[path = "drm.rs"]
mod drm;

pub fn displays() -> Vec<Monitor> {
    let pnp = String::from_utf8_lossy(&fs::read(sys("/usr/share/hwdata/pnp.ids")).unwrap_or_default()).into_owned();
    let mut list = connectors(&sys("/sys/class/drm"), &pnp);
    merge(&mut list, wayland::outputs());
    list
}

/// The monitors, with what the kernel says about variable refresh on each. For the Display page's background
/// refresh only (drm.rs says why); safe mode leaves the graphics device alone.
pub fn displays_with_vrr(safe: bool) -> Vec<Monitor> {
    let mut list = displays();
    let env = |key: &str| std::env::var(key).unwrap_or_default();
    let desktop = crate::vrr::desktop(&env("XDG_SESSION_TYPE"), &env("XDG_CURRENT_DESKTOP"));
    for m in &mut list {
        // KWin answered for this output, whatever the environment says
        m.vrr_seen.desktop = if m.vrr_seen.kwin.is_some() { Desktop::Kde } else { desktop };
    }
    for (card, connected) in cards(&sys("/sys/class/drm")) {
        let vendor = rd(sys(&format!("/sys/class/drm/{card}/device/vendor"))).and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok());
        let outs = if safe { Err("Cinder is in safe mode, which leaves the graphics device alone") } else { drm::outputs(&sys(&format!("/dev/dri/{card}"))) };
        kernel_facts(&mut list, &connected, vendor.and_then(Gpu::from_pci), outs);
    }
    list
}

/// Each graphics card under `drm` with a monitor plugged in ("card0"), and those monitors' connectors.
fn cards(drm: &Path) -> BTreeMap<String, Vec<String>> {
    let mut cards: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for ent in fs::read_dir(drm).into_iter().flatten().flatten() {
        let file = ent.file_name().to_string_lossy().into_owned();
        if let Some((card, connector)) = file.split_once('-').filter(|(card, _)| card.starts_with("card") && rd(ent.path().join("status")).as_deref() == Some("connected")) {
            cards.entry(card.to_string()).or_default().push(connector.to_string());
        }
    }
    cards
}

/// Adds what one card's kernel driver said (or why it couldn't be asked) to that card's monitors.
fn kernel_facts(list: &mut [Monitor], connected: &[String], gpu: Option<Gpu>, outs: Result<Vec<drm::Output>, &'static str>) {
    for m in list.iter_mut().filter(|m| connected.contains(&m.connector) && m.vrr_seen.source == Source::None && m.vrr_seen.blind.is_none()) {
        let s = &mut m.vrr_seen;
        s.gpu = gpu;
        match outs.as_ref().map(|outs| outs.iter().find(|o| o.name == m.connector)) {
            Err(why) => s.blind = Some(why),
            Ok(None) => s.blind = Some("the kernel's graphics device gave no answer for this output"),
            Ok(Some(o)) => {
                (s.source, s.offered, s.capable, s.engaged) = (Source::Drm, Some(o.capable.is_some()), o.capable, o.engaged);
                if o.engaged.is_none() {
                    s.blind = Some(if o.lit { "the graphics driver has no VRR_ENABLED property for this output" } else { "this output is switched off, so nothing is driving it" });
                }
            }
        }
    }
}

/// Connected monitors under `drm` (/sys/class/drm): "card0-HDMI-A-1" and so on. `pnp` is pnp.ids, for makers' names.
fn connectors(drm: &Path, pnp: &str) -> Vec<Monitor> {
    let mut list: Vec<Monitor> = fs::read_dir(drm).into_iter().flatten().flatten()
        .filter_map(|ent| {
            let file = ent.file_name().to_string_lossy().into_owned();
            let (card, connector) = file.split_once('-')?;
            let dir = ent.path();
            if !card.starts_with("card") || rd(dir.join("status")).as_deref() != Some("connected") {
                return None;
            }
            let edid = fs::read(dir.join("edid")).ok().and_then(|b| crate::edid::parse(&b));
            Some(Monitor {
                port: port(connector),
                maker: edid.as_ref().and_then(|e| pnp.lines().find_map(|l| l.strip_prefix(e.maker.as_str())?.strip_prefix('\t')).map(|n| n.trim().to_string())),
                off: rd(dir.join("enabled")).as_deref() == Some("disabled"),
                connector: connector.to_string(),
                edid,
                ..Default::default()
            })
        })
        .collect();
    list.sort_by(|a, b| a.connector.cmp(&b.connector));
    list
}

/// What kind of port a kernel connector ("HDMI-A-1", "DP-2", "eDP-1") is.
fn port(connector: &str) -> Option<&'static str> {
    Some(match connector.rsplit_once('-').map_or(connector, |(kind, _)| kind) {
        "HDMI-A" | "HDMI-B" | "HDMI" => "HDMI",
        "DP" => "DisplayPort",
        "eDP" | "LVDS" | "DSI" | "DPI" => "Built-in",
        "DVI-D" | "DVI-I" | "DVI-A" => "DVI",
        "VGA" => "VGA",
        "USB" => "USB",
        "Virtual" => "Virtual",
        _ => return None,
    })
}

/// GNOME calls HDMI-A-1 "HDMI-1".
fn same_port(a: &str, b: &str) -> bool {
    a.replacen("HDMI-A-", "HDMI-", 1) == b.replacen("HDMI-A-", "HDMI-", 1)
}

/// Adds what the compositor says to the matching connector. A named output with no connector (no access to sysfs,
/// a nested compositor) is listed on its own; one without a name (wl_output before version 4) can't be matched.
/// shortcut: two graphics cards can both have an HDMI-A-1; the first gets the compositor's details. Fine until a
/// tester with two cards' outputs in use reports it
fn merge(list: &mut Vec<Monitor>, outputs: Vec<Monitor>) {
    for o in outputs {
        if let Some(m) = list.iter_mut().find(|m| same_port(&m.connector, &o.connector)) {
            (m.mode, m.scale, m.hdr_on, m.vrr, m.vrr_seen) = (o.mode, o.scale, o.hdr_on, o.vrr, o.vrr_seen);
            // with an EDID of Cinder's own, its name is the one to show: KWin's model is the serial when it has none
            if m.os_name.is_empty() && m.edid.is_none() {
                m.os_name = o.os_name;
            }
        } else if !o.connector.is_empty() {
            list.push(o);
        }
    }
}

/// The compositor's model for a monitor, unless it is (or holds) the serial number: KWin sends the EDID's serial
/// as the model when the EDID has no name.
fn model_name(model: String, serial: &str) -> String {
    if !serial.is_empty() && model.contains(serial) { String::new() } else { model }
}

/// The compositor's outputs, over a connection of Cinder's own for each read: KDE's output devices (mode, scale, HDR,
/// variable refresh) where KWin offers them, else plain wl_output (mode). Empty outside Wayland.
/// shortcut: no bits per colour on Linux: KDE's protocol (version 11 in this crate) doesn't send it and DRM's
/// property needs /dev/dri; read it when a newer wayland-protocols-plasma has it
mod wayland {
    use crate::display::Monitor;
    use crate::vrr::{Seen, Setting};
    use std::collections::HashMap;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use wayland_backend::client::ObjectId;
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::{wl_output, wl_registry};
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
    use wayland_protocols_plasma::output_device::v2::client::{kde_output_device_mode_v2 as kmode, kde_output_device_v2 as kdev};

    #[derive(Default)]
    struct Out {
        name: String,
        model: String,
        /// KDE's serial number, only to drop a model that is the serial; it never reaches a Monitor
        serial: String,
        /// wl_output's current mode, or KDE's current mode object
        mode: Option<(i32, i32, i32)>,
        current: Option<ObjectId>,
        scale: Option<f64>,
        hdr: Option<bool>,
        vrr_capable: bool,
        vrr_policy: Option<kdev::VrrPolicy>,
    }

    #[derive(Default)]
    struct State {
        outs: Vec<Out>,
        /// KDE's modes: width, height, refresh in mHz
        modes: HashMap<ObjectId, (i32, i32, i32)>,
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    impl Dispatch<wl_output::WlOutput, usize> for State {
        fn event(s: &mut Self, _: &wl_output::WlOutput, ev: wl_output::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
            let o = &mut s.outs[*i];
            match ev {
                wl_output::Event::Name { name } => o.name = name,
                wl_output::Event::Geometry { model, .. } => o.model = model,
                wl_output::Event::Mode { flags: WEnum::Value(f), width, height, refresh } if f.contains(wl_output::Mode::Current) => o.mode = Some((width, height, refresh)),
                _ => {}
            }
        }
    }

    impl Dispatch<kdev::KdeOutputDeviceV2, usize> for State {
        fn event(s: &mut Self, _: &kdev::KdeOutputDeviceV2, ev: kdev::Event, i: &usize, _: &Connection, _: &QueueHandle<Self>) {
            let o = &mut s.outs[*i];
            // eisa_id and uuid land in `_`; the serial lives only until read() has compared the model with it
            match ev {
                kdev::Event::Name { name } => o.name = name,
                kdev::Event::Geometry { model, .. } => o.model = model,
                kdev::Event::SerialNumber { serialNumber } => o.serial = serialNumber,
                kdev::Event::CurrentMode { mode } => o.current = Some(mode.id()),
                kdev::Event::Scale { factor } => o.scale = Some(factor),
                kdev::Event::HighDynamicRange { hdr_enabled } => o.hdr = Some(hdr_enabled != 0),
                kdev::Event::Capabilities { flags } => {
                    // a newer KWin can set bits this crate doesn't know, which makes the whole value Unknown
                    o.vrr_capable = match flags {
                        WEnum::Value(f) => f.contains(kdev::Capability::Vrr),
                        WEnum::Unknown(bits) => bits & kdev::Capability::Vrr.bits() != 0,
                    }
                }
                kdev::Event::VrrPolicy { vrr_policy: WEnum::Value(p) } => o.vrr_policy = Some(p),
                _ => {}
            }
        }

        wayland_client::event_created_child!(State, kdev::KdeOutputDeviceV2, [kdev::EVT_MODE_OPCODE => (kmode::KdeOutputDeviceModeV2, ())]);
    }

    impl Dispatch<kmode::KdeOutputDeviceModeV2, ()> for State {
        fn event(s: &mut Self, m: &kmode::KdeOutputDeviceModeV2, ev: kmode::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            let e = s.modes.entry(m.id()).or_default();
            match ev {
                kmode::Event::Size { width, height } => (e.0, e.1) = (width, height),
                kmode::Event::Refresh { refresh } => e.2 = refresh,
                _ => {}
            }
        }
    }

    pub fn outputs() -> Vec<Monitor> {
        read().unwrap_or_default()
    }

    fn read() -> Option<Vec<Monitor>> {
        // the socket by name: connect_to_env would take WAYLAND_SOCKET, which belongs to the window
        let name = PathBuf::from(std::env::var_os("WAYLAND_DISPLAY")?);
        let path = if name.is_absolute() { name } else { PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name) };
        let conn = Connection::from_socket(UnixStream::connect(path).ok()?).ok()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
        let (qh, mut s) = (queue.handle(), State::default());
        let list = globals.contents().clone_list();
        let (kde, wl) = (kdev::KdeOutputDeviceV2::interface(), wl_output::WlOutput::interface());
        let use_kde = list.iter().any(|g| g.interface == kde.name);
        for g in &list {
            let i = s.outs.len();
            if use_kde && g.interface == kde.name {
                let _: kdev::KdeOutputDeviceV2 = globals.registry().bind(g.name, g.version.min(kde.version), &qh, i);
            } else if !use_kde && g.interface == wl.name {
                let _: wl_output::WlOutput = globals.registry().bind(g.name, g.version.min(4), &qh, i);
            } else {
                continue;
            }
            s.outs.push(Out::default());
        }
        queue.roundtrip(&mut s).ok()?;
        let outs = s.outs.into_iter().map(|o| {
            // capability and setting stay apart: a capable output whose policy KWin didn't send is "setting unknown"
            let setting = match o.vrr_policy.filter(|_| o.vrr_capable) {
                Some(kdev::VrrPolicy::Never) => Some(Setting::Off),
                Some(kdev::VrrPolicy::Always) => Some(Setting::On),
                Some(kdev::VrrPolicy::Automatic) => Some(Setting::Auto),
                _ => None,
            };
            let mode = o.current.and_then(|id| s.modes.get(&id).copied()).or(o.mode).filter(|m| m.0 > 0 && m.1 > 0 && m.2 > 0);
            Monitor {
                port: super::port(&o.name),
                mode: mode.map(|(w, h, mhz)| (w as u32, h as u32, mhz as f64 / 1000.0)),
                scale: o.scale,
                hdr_on: o.hdr,
                vrr: setting.map(|s| match s {
                    Setting::Off => "Off",
                    Setting::On => "On",
                    Setting::Auto => "Automatic (full-screen apps)",
                }),
                vrr_seen: Seen { kwin: use_kde.then_some(o.vrr_capable), setting, ..Default::default() },
                connector: o.name,
                os_name: super::model_name(o.model, &o.serial),
                ..Default::default()
            }
        });
        Some(outs.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connector_kinds() {
        let kinds = [("HDMI-A-1", Some("HDMI")), ("DP-3", Some("DisplayPort")), ("eDP-1", Some("Built-in")), ("DVI-D-1", Some("DVI")), ("Virtual-1", Some("Virtual")), ("Writeback-1", None)];
        for (c, kind) in kinds {
            assert_eq!(port(c), kind, "{c}");
        }
        assert!(same_port("HDMI-A-1", "HDMI-1") && same_port("DP-2", "DP-2") && !same_port("DP-1", "DP-2") && !same_port("HDMI-A-1", "HDMI-A-2"));
    }

    #[test]
    fn compositor_details_join_their_connector() {
        let mut list = vec![Monitor { connector: "HDMI-A-1".into(), ..Default::default() }, Monitor { connector: "DP-1".into(), ..Default::default() }];
        let outs = vec![
            Monitor { connector: "HDMI-1".into(), os_name: "Example TV".into(), mode: Some((3840, 2160, 120.0)), hdr_on: Some(true), ..Default::default() },
            Monitor { connector: "WL-1".into(), mode: Some((1280, 720, 60.0)), ..Default::default() },
            Monitor { mode: Some((800, 600, 60.0)), ..Default::default() },
        ];
        merge(&mut list, outs);
        let found: Vec<_> = list.iter().map(|m| (m.connector.as_str(), m.os_name.as_str(), m.mode.map(|x| x.0), m.hdr_on)).collect();
        assert_eq!(found, [("HDMI-A-1", "Example TV", Some(3840), Some(true)), ("DP-1", "", None, None), ("WL-1", "", Some(1280), None)]);
    }

    #[test]
    fn kernel_facts_join_their_cards_monitors() {
        let m = |c: &str| Monitor { connector: c.into(), ..Default::default() };
        let out = |name: &str, capable, lit, engaged| drm::Output { name: name.into(), capable, lit, engaged };
        let mut list = vec![m("DP-1"), m("HDMI-A-1"), m("DP-2"), m("DP-3"), m("eDP-1"), m("WL-1")];
        let connected: Vec<String> = ["DP-1", "HDMI-A-1", "DP-2", "DP-3"].map(String::from).to_vec();
        let outs = vec![out("DP-1", Some(true), true, Some(true)), out("HDMI-A-1", None, true, None), out("DP-2", Some(false), false, None)];
        kernel_facts(&mut list, &connected, Some(Gpu::Amd), Ok(outs));
        let got: Vec<_> = list.iter().map(|m| (m.vrr_seen.source, m.vrr_seen.offered, m.vrr_seen.capable, m.vrr_seen.engaged, m.vrr_seen.blind.is_some(), m.vrr_seen.gpu)).collect();
        let amd = Some(Gpu::Amd);
        assert_eq!(got[0], (Source::Drm, Some(true), Some(true), Some(true), false, amd));
        // no vrr_capable property, and a pipeline without VRR_ENABLED: both stay unknown, with a reason
        assert_eq!(got[1], (Source::Drm, Some(false), None, None, true, amd));
        assert!(list[1].vrr_seen.blind.unwrap().contains("VRR_ENABLED") && list[2].vrr_seen.blind.unwrap().contains("switched off"));
        // an output the kernel didn't list; another card's monitor and a compositor-only output are left alone
        assert_eq!(got[3], (Source::None, None, None, None, true, amd));
        assert_eq!((&got[4], &got[5]), (&(Source::None, None, None, None, false, None), &(Source::None, None, None, None, false, None)));
        // the second card can't be opened: its monitor says why, the first card's stay as they were
        kernel_facts(&mut list, &["eDP-1".to_string(), "DP-1".to_string()], Some(Gpu::Intel), Err("Cinder isn't allowed to open the graphics device (/dev/dri)"));
        assert_eq!((list[4].vrr_seen.gpu, list[4].vrr_seen.blind.map(|b| b.contains("/dev/dri")), list[0].vrr_seen.gpu, list[0].vrr_seen.blind), (Some(Gpu::Intel), Some(true), amd, None));
    }

    /// KWin's model for an EDID without a name is its serial number, which must never be shown.
    #[test]
    fn serials_are_never_names() {
        assert_eq!(model_name("123456789".into(), "123456789"), "");
        assert_eq!(model_name("DP-1-ARIVERA42".into(), "ARIVERA42"), "");
        assert_eq!((model_name("Example TV".into(), ""), model_name("Example TV".into(), "987")), ("Example TV".into(), "Example TV".into()));
        // with an EDID of its own (no name in it), Cinder never takes the compositor's model
        let mut list = vec![Monitor { connector: "eDP-1".into(), edid: Some(crate::edid::Edid::default()), ..Default::default() }];
        merge(&mut list, vec![Monitor { connector: "eDP-1".into(), os_name: "123456789".into(), ..Default::default() }]);
        assert_eq!(list[0].name(), "Monitor");
    }

    /// A fake /sys/class/drm: one monitor plugged in, an empty port, a writeback connector and the card itself.
    #[test]
    fn monitors_from_sysfs() {
        let dir = std::env::temp_dir().join(format!("cinder-drm-{}", std::process::id()));
        let plug = |name: &str, status: &str, enabled: &str, edid: &[u8]| {
            let d = dir.join(name);
            fs::create_dir_all(&d).unwrap();
            fs::write(d.join("status"), format!("{status}\n")).unwrap();
            fs::write(d.join("enabled"), format!("{enabled}\n")).unwrap();
            fs::write(d.join("edid"), edid).unwrap();
        };
        plug("card0-DP-1", "connected", "disabled", &crate::edid::tests::sample("Example 27Q", &[]));
        plug("card0-HDMI-A-1", "connected", "enabled", &[]);
        plug("card0-DP-2", "disconnected", "disabled", &[]);
        plug("card0-Writeback-1", "unknown", "disabled", &[]);
        fs::create_dir_all(dir.join("card0/device")).unwrap();
        let list = connectors(&dir, "XYY\tSomeone Else\nXYZ\tExample Displays Ltd\n");
        let by_card = cards(&dir);
        let _ = fs::remove_dir_all(&dir);
        let found: Vec<_> = list.iter().map(|m| (m.connector.as_str(), m.port, m.maker.as_deref(), m.off, m.edid.is_some())).collect();
        assert_eq!(found, [("DP-1", Some("DisplayPort"), Some("Example Displays Ltd"), true, true), ("HDMI-A-1", Some("HDMI"), None, false, false)]);
        assert_eq!(list[0].name(), "Example 27Q");
        assert_eq!(by_card.into_iter().map(|(card, mut c)| (card, { c.sort(); c })).collect::<Vec<_>>(), [("card0".to_string(), vec!["DP-1".to_string(), "HDMI-A-1".to_string()])]);
    }
}
