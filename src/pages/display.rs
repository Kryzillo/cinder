//! Display: each connected monitor, what it can do (from its EDID), what the link to it is doing now, and a
//! variable refresh diagnosis that keeps "supported", "switched on" and "in use now" apart (vrr.rs works it out).

use super::kv_rows;
use crate::app::App;
use crate::display::{Monitor, hz, mode};
use crate::edid::Edid;
use crate::theme::*;
use crate::vrr::{Diagnosis, Fps, Place, Setting, State, Step, Verdict};
use crate::widgets::*;
use egui::{Align2, Color32, Rect, RichText, Role, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use egui_phosphor::regular as icon;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

pub fn show(app: &mut App, ui: &mut Ui) {
    app.displays.refresh(ui.ctx(), app.safe.is_some(), true);
    let mut list = app.displays.list.lock().unwrap().clone();
    // the System page's list has no driver answers to diagnose from: this page's own read is already on its way
    let plain = app.displays.plain.load(Relaxed);
    if plain {
        list.clear();
    }
    // the first read is still running on its thread, which holds the list's other reference
    let loading = plain || (list.is_empty() && !app.displays.read.load(Relaxed) && Arc::strong_count(&app.displays.list) > 1);
    page(ui, &list, loading, &frame_rate(ui));
}

/// The frame rate to hold against a monitor's range: on Windows, from Cinder's frame counter while the game overlay or
/// a game session has it running (this never starts it); on Linux, the game session's own.
fn frame_rate(ui: &Ui) -> Fps {
    #[cfg(windows)]
    {
        match crate::fps::STATE.load(Relaxed) {
            crate::fps::RUNNING => {
                // looked up once a second, not on every frame drawn
                let (id, now) = (egui::Id::unique("display page frame rate"), ui.input(|i| i.time));
                if let Some((_, fps)) = ui.data(|d| d.get_temp::<(f64, Fps)>(id)).filter(|(at, _)| now - at < 1.0) {
                    return fps;
                }
                let fps = crate::fps::busiest_program().map_or(Fps::Quiet, |(fps, name)| Fps::Rate(fps, name));
                ui.data_mut(|d| d.insert_temp(id, (now, fps.clone())));
                fps
            }
            code => Fps::stopped(code),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let _ = ui;
        if crate::fps::STATE.load(Relaxed) == crate::fps::NOT_SET_UP { Fps::NoSource } else { crate::fps::latest().map_or(Fps::Quiet, |(fps, name)| Fps::Rate(fps, name)) }
    }
}

fn page(ui: &mut Ui, list: &[Monitor], loading: bool, fps: &Fps) {
    if list.is_empty() {
        card(ui, |ui| {
            let (title, why) = match loading {
                true => ("Looking for monitors…", "Asking the system which monitors are connected."),
                false => ("No monitor found", "The graphics driver isn't reporting a connected monitor, as in a virtual machine or a remote desktop session."),
            };
            card_title(ui, icon::MONITOR, title, "");
            ui.add(egui::Label::new(RichText::new(why).font(regular(BODY)).color(pal().text2)).wrap());
        });
        return;
    }
    for m in list {
        let groups = [("Monitor", monitor_rows(m)), ("Connection", connection_rows(m, std::env::var_os("WAYLAND_DISPLAY").is_some()))];
        let side = ui.available_width() >= 900.0;
        let group_h = |n: usize| 24.0 + n as f32 * 34.0;
        let (a, b) = (group_h(groups[0].1.len()), group_h(groups[1].1.len()));
        let body = if side { a.max(b) } else { a + GAP + b };
        let r = row(ui, body + 2.0 * PAD + 40.0, &[1.0])[0];
        card_at(ui, r, |ui| {
            card_title(ui, icon::MONITOR, &m.name(), if m.connector.is_empty() { m.port.unwrap_or("") } else { m.connector.as_str() });
            ui.add_space(8.0);
            let area = ui.available_rect_before_wrap();
            let w = (area.width() - 2.0 * GAP) / 2.0;
            for (i, (heading, rows)) in groups.iter().enumerate() {
                let rect = if side { Rect::from_min_size(area.min + vec2(i as f32 * (w + 2.0 * GAP), 0.0), vec2(w, area.height())) } else { ui.available_rect_before_wrap() };
                ui.scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                    ui.label(RichText::new(*heading).font(medium(SMALL)).color(pal().text3));
                    kv_rows(ui, rows);
                });
                ui.add_space(GAP);
            }
        });
        ui.add_space(GAP);
        vrr_card(ui, &crate::vrr::diagnose(m, fps));
        ui.add_space(GAP);
    }
}

/// A state's icon and color. The label beside it says the same in words: never the color alone.
fn mark(s: State) -> (&'static str, Color32) {
    match s {
        State::Yes => (icon::CHECK_CIRCLE, pal().good),
        State::No => (icon::X_CIRCLE, pal().warn),
        State::Unknown => (icon::QUESTION, pal().text3),
    }
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(medium(SMALL)).color(pal().text3));
}

/// One line of the diagnosis: an icon, what it's about, the answer in a word or two, and the sentence behind it.
fn fact(ui: &mut Ui, (ic, color): (&str, Color32), name: &str, label: &str, why: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        // down onto the first line of text
        ui.vertical(|ui| {
            ui.add_space(3.0);
            ui.label(RichText::new(ic).font(regular(16.0)).color(color));
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if !name.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(RichText::new(name).font(regular(BODY)).color(pal().text2));
                    ui.label(RichText::new(label).font(semibold(BODY)).color(pal().text));
                });
            }
            if !why.is_empty() {
                ui.add(egui::Label::new(RichText::new(why).font(regular(SMALL)).color(pal().text2)).wrap());
            }
        });
    });
}

fn step(ui: &mut Ui, name: &str, s: &Step) {
    fact(ui, mark(s.state), name, &s.label, &s.why);
}

/// One monitor's variable refresh diagnosis: who supports it, whether it's switched on, whether it's in use right
/// now, the range with the refresh and frame rates on it, and why it isn't in use when it isn't.
fn vrr_card(ui: &mut Ui, d: &Diagnosis) {
    card(ui, |ui| {
        let (chip, color) = (d.verdict.label(), match d.verdict {
            Verdict::Active => pal().good,
            Verdict::Off | Verdict::Unverified => pal().warn,
            Verdict::Idle | Verdict::Unsupported => pal().text3,
        });
        let ty = card_title_beside(ui, icon::WAVE_SINE, "Variable refresh rate", d.tech.unwrap_or(""), chip_width(ui.painter(), chip) + 12.0);
        chip_at(ui.painter(), pos2(ui.max_rect().right(), ty), chip, color);

        heading(ui, "Supported by");
        step(ui, "Graphics card", &d.gpu);
        step(ui, "Monitor", &d.display);
        step(ui, "Connection", &d.link);
        heading(ui, "Switched on");
        step(ui, "Setting", &d.setting);
        if let Some(windows) = &d.windows {
            fact(ui, (icon::INFO, pal().text3), "Windows", "", windows);
        }
        heading(ui, "In use now");
        step(ui, "Right now", &d.now);

        heading(ui, "Range and rates");
        let plain = pal().text2;
        match &d.range {
            Some(g) => {
                fact(ui, (icon::ARROWS_HORIZONTAL, plain), "Range", &format!("{}–{} Hz", hz(g.lo), hz(g.hi)), &format!("From {}.", g.source));
                range_bar(ui, d, g.lo, g.hi);
            }
            None => fact(ui, (icon::ARROWS_HORIZONTAL, pal().text3), "Range", "Not reported", "Neither the monitor's EDID nor the driver gives a variable refresh range for this connection."),
        }
        match d.refresh {
            Some(r) => fact(ui, (icon::GAUGE, plain), "Refresh rate now", &format!("{} Hz", hz(r)), "The rate of the mode in use; with variable refresh engaged the monitor follows the frame rate below it."),
            None => fact(ui, (icon::GAUGE, pal().text3), "Refresh rate now", "Not reported", "The system didn't say which mode this monitor is in."),
        }
        let rate = match (d.fps, d.place) {
            (Some(f), Some(Place::Inside)) => format!("{f:.0} FPS, inside the range"),
            (Some(f), Some(Place::Below)) => format!("{f:.0} FPS, below the range"),
            // above the mode's own rate, which can be well inside the monitor's range
            (Some(f), Some(Place::Above)) if d.range.as_ref().is_some_and(|g| f as f64 <= g.hi) => format!("{f:.0} FPS, above the refresh rate"),
            (Some(f), Some(Place::Above)) => format!("{f:.0} FPS, above the range"),
            (Some(f), None) => format!("{f:.0} FPS"),
            (None, _) => "Not available".into(),
        };
        fact(ui, (icon::GAUGE, if d.fps.is_some() { plain } else { pal().text3 }), "Frame rate", &rate, &d.fps_line);
        step(ui, "Low framerate compensation", &d.lfc);

        if !d.why.is_empty() {
            heading(ui, match d.verdict {
                Verdict::Active => "Worth knowing",
                Verdict::Unverified => "Why it can't be verified",
                _ => "Why it isn't in use",
            });
            for (_, text) in &d.why {
                fact(ui, (icon::INFO, pal().text2), "", "", text);
            }
        }
    });
}

/// The range drawn to scale from 0 Hz, with the mode's refresh rate (a tick, named above the bar) and the frame
/// rate (a dot, named below) on it.
fn range_bar(ui: &mut Ui, d: &Diagnosis, lo: f64, hi: f64) {
    let top = [hi, d.refresh.unwrap_or(0.0), d.fps.map_or(0.0, f64::from)].into_iter().fold(1.0, f64::max) * 1.08;
    // under the facts' text, not their icons
    let h = if d.fps.is_some() { 74.0 } else { 56.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2((ui.available_width() - 26.0).clamp(120.0, 560.0) + 26.0, h), Sense::hover());
    let rect = rect.with_min_x(rect.left() + 26.0);
    let said = [Some(format!("Variable refresh range {}–{} Hz", hz(lo), hz(hi))), d.refresh.map(|r| format!("refresh rate {} Hz", hz(r))), d.fps.map(|f| format!("frame rate {f:.0} FPS"))];
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, said.iter().flatten().cloned().collect::<Vec<_>>().join(", "))); // painted: give screen readers the line
    let p = ui.painter();
    let x = |v: f64| rect.left() + rect.width() * (v / top) as f32;
    // a label centered on its mark, kept inside the bar's ends; returns where it starts
    let label = |v: f64, y: f32, text: String| {
        let g = galley(p, text, regular(SMALL), pal().text);
        let at = pos2((x(v) - g.size().x / 2.0).clamp(rect.left() + 12.0, (rect.right() - g.size().x).max(rect.left() + 12.0)), y);
        let mid = at.y + g.size().y / 2.0;
        p.galley(at, g, pal().text);
        pos2(at.x - 8.0, mid)
    };
    let bar = Rect::from_min_max(pos2(rect.left(), rect.top() + 24.0), pos2(rect.right(), rect.top() + 32.0));
    p.rect_filled(bar, 4, pal().raised);
    p.rect_filled(Rect::from_min_max(pos2(x(lo), bar.top()), pos2(x(hi), bar.bottom())), 4, pal().accent_fg);
    p.text(pos2(x(lo), bar.bottom() + 5.0), Align2::CENTER_TOP, hz(lo), regular(SMALL), pal().text2);
    p.text(pos2(x(hi), bar.bottom() + 5.0), Align2::CENTER_TOP, format!("{} Hz", hz(hi)), regular(SMALL), pal().text2);
    if let Some(r) = d.refresh {
        p.line_segment([pos2(x(r), bar.top() - 5.0), pos2(x(r), bar.bottom() + 3.0)], Stroke::new(2.0, pal().text));
        label(r, rect.top(), format!("Refresh rate {} Hz", hz(r)));
    }
    if let Some(f) = d.fps.map(f64::from) {
        p.circle(pos2(x(f), bar.center().y), 5.5, pal().aqua, Stroke::new(2.0, pal().card));
        // the same dot beside its name
        let key = label(f, bar.bottom() + 23.0, format!("Frame rate {f:.0} FPS"));
        dot(p, key, pal().aqua);
    }
}

fn monitor_rows(m: &Monitor) -> Vec<(&'static str, String)> {
    let Some(e) = &m.edid else {
        return vec![("Details", "Not reported: the monitor sent no EDID".into())];
    };
    let mut v = vec![("Maker", m.maker.clone().unwrap_or_else(|| e.maker.clone()))];
    if let Some(n) = &e.name {
        v.push(("Model", n.clone()));
    }
    if let Some((w, h)) = e.size_cm {
        let inches = ((w as f32).powi(2) + (h as f32).powi(2)).sqrt() / 2.54;
        v.push(("Size", format!("{} in · {w} × {h} cm", num(inches, 0))));
    }
    if let Some((w, h, r)) = e.native {
        v.push(("Native resolution", mode(w, h, r)));
    }
    if let Some((lo, hi)) = e.v_range {
        v.push(("Refresh range", format!("{lo}–{hi} Hz")));
    }
    let hdmi_vrr = |(lo, hi): (u16, u16)| if hi > 0 { format!("HDMI VRR {lo}–{hi} Hz") } else { format!("HDMI VRR from {lo} Hz") };
    let vrr = join([e.freesync.map(|(lo, hi)| format!("FreeSync {lo}–{hi} Hz")), e.hdmi_vrr.map(hdmi_vrr)]);
    if !vrr.is_empty() {
        v.push(("Variable refresh", vrr));
    }
    if let Some(h) = e.hdr.as_ref().filter(|h| h.pq || h.hlg) {
        v.push(("HDR", join([h.pq.then(|| "HDR10".to_string()), h.hlg.then(|| "HLG".to_string())])));
        if let Some(peak) = h.max_nits {
            let avg = h.avg_nits.map(|a| format!("{} nits full screen", num(a, 0)));
            let low = h.min_nits.filter(|x| *x > 0.0).map(|x| format!("{} nits minimum", num(x, if x < 0.1 { 4 } else { 2 })));
            v.push(("HDR brightness", join([Some(format!("{} nits peak", num(peak, 0))), avg, low])));
        }
    }
    let color = join([e.bpc.map(|b| format!("{b} bits per color")), e.bt2020.then(|| "BT.2020 wide color".to_string())]);
    if !color.is_empty() {
        v.push(("Color", color));
    }
    if let Some(y) = e.year {
        v.push(("Year", y.to_string()));
    }
    v.push(("EDID version", format!("{}.{}", e.version.0, e.version.1)));
    v
}

/// `wayland`: Cinder runs in a Wayland session.
fn connection_rows(m: &Monitor, wayland: bool) -> Vec<(&'static str, String)> {
    let mut v = Vec::new();
    if let Some(p) = m.port.or(m.edid.as_ref().and_then(|e| e.interface)) {
        v.push(("Port", p.to_string()));
    }
    v.push(("Status", if m.off { "Connected, turned off in display settings" } else { "Connected" }.to_string()));
    if let Some((w, h, r)) = m.mode {
        v.push(("Current mode", mode(w, h, r)));
    } else if cfg!(target_os = "linux") && !m.off && !wayland {
        // only a Wayland compositor tells Cinder the mode
        v.push(("Current mode", "Not available: needs a Wayland session".into()));
    }
    if let Some(s) = m.scale {
        v.push(("Scale", format!("{}%", num((s * 100.0) as f32, 0))));
    }
    if let Some(on) = m.hdr_on {
        v.push(("HDR", if on { "On" } else { "Off" }.to_string()));
    }
    if let Some(setting) = m.vrr_seen.setting {
        // a setting, named as one: the rows around it are live state
        v.push(("Variable refresh setting", match setting {
            Setting::Off => "Off",
            Setting::On => "On",
            Setting::Auto => "Automatic (full-screen apps)",
        }.to_string()));
    }
    if let Some(b) = m.bpc {
        v.push(("Bits per color", b.to_string()));
    }
    if let Some(enc) = m.encoding {
        v.push(("Color format", enc.to_string()));
    }
    let Some(e) = &m.edid else { return v };
    if let Some(c) = e.max_pclk_mhz {
        v.push(("Max pixel clock", format!("{c} MHz")));
    }
    // a monitor with HDMI and DisplayPort inputs can describe its HDMI side over DisplayPort too
    if m.port.is_some_and(|p| p != "HDMI") {
        return v;
    }
    if let Some(l) = link(e) {
        v.push(("Fastest link", l));
    }
    let extras = join([e.allm.then(|| "Auto low latency".to_string()), e.dsc.then(|| "Display Stream Compression".to_string())]);
    if !extras.is_empty() {
        v.push(("HDMI features", extras));
    }
    v
}

/// The fastest HDMI link the monitor takes, from its EDID (DisplayPort doesn't state one there).
fn link(e: &Edid) -> Option<String> {
    match (e.frl, e.max_tmds_mhz) {
        (Some((lanes, gbps)), _) => Some(format!("HDMI 2.1 FRL · {} Gbit/s ({lanes} lanes × {gbps})", lanes as u32 * gbps as u32)),
        (None, Some(t)) if t > 340 => Some(format!("HDMI 2.0 TMDS · {t} MHz")),
        (None, Some(t)) => Some(format!("HDMI TMDS · {t} MHz")),
        _ => None,
    }
}

fn join<const N: usize>(parts: [Option<String>; N]) -> String {
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_say_only_what_is_known() {
        let forum: &[u8] = &[0x6B, 0xD8, 0x5D, 0xC4, 0x01, 120, 0x80, 0x60, 0x02, 40, 120, 0x80];
        let hdr: &[u8] = &[0xE6, 0x06, 0x0D, 0x01, 138, 115, 0];
        let edid = crate::edid::parse(&crate::edid::tests::sample("Example TV", &[forum, hdr])).unwrap();
        let m = Monitor { connector: "HDMI-A-1".into(), port: Some("HDMI"), edid: Some(edid), mode: Some((3840, 2160, 119.88)), hdr_on: Some(true), ..Default::default() };
        let mon = monitor_rows(&m);
        let get = |rows: &[(&str, String)], k: &str| rows.iter().find(|r| r.0 == k).map(|r| r.1.clone());
        assert_eq!(get(&mon, "Maker").as_deref(), Some("XYZ"));
        assert_eq!(get(&mon, "Size").as_deref(), Some("27 in · 60 × 34 cm"));
        assert_eq!(get(&mon, "Variable refresh").as_deref(), Some("HDMI VRR 40–120 Hz"));
        assert_eq!(get(&mon, "HDR").as_deref(), Some("HDR10 · HLG"));
        assert_eq!(get(&mon, "HDR brightness").as_deref(), Some("993 nits peak · 604 nits full screen"));
        let conn = connection_rows(&m, false);
        assert_eq!(get(&conn, "Current mode").as_deref(), Some("3840×2160 @ 119.88 Hz"));
        assert_eq!(get(&conn, "Fastest link").as_deref(), Some("HDMI 2.1 FRL · 48 Gbit/s (4 lanes × 12)"));
        assert_eq!(get(&conn, "HDMI features").as_deref(), Some("Auto low latency · Display Stream Compression"));
        // nothing the OS didn't say: no scale, VRR setting or bit depth here
        for k in ["Scale", "Variable refresh setting", "Bits per color", "Color format"] {
            assert_eq!(get(&conn, k), None, "{k}");
        }
        // the compositor's or driver's switch is a setting, never a row that reads as "variable refresh is on"
        let conn = connection_rows(&Monitor { vrr_seen: crate::vrr::Seen { setting: Some(Setting::On), ..Default::default() }, ..m.clone() }, true);
        assert_eq!((get(&conn, "Variable refresh setting").as_deref(), get(&conn, "Variable refresh")), (Some("On"), None));
        assert_eq!(monitor_rows(&Monitor::default()).len(), 1);
        // Linux knows the mode from a Wayland compositor only: without one the row says so, unless there's no mode to know
        let mode = |off: bool, wayland: bool| get(&connection_rows(&Monitor { off, mode: None, ..m.clone() }, wayland), "Current mode");
        assert_eq!(mode(false, false).is_some_and(|t| t.contains("needs a Wayland session")), cfg!(target_os = "linux"));
        assert_eq!((mode(true, false), mode(false, true)), (None, None));
    }

    /// Everything the page draws as text for these monitors, in a window `width` wide.
    fn drawn(width: f32, list: &[Monitor], loading: bool, fps: &Fps) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // tall enough that nothing is left undrawn for being off screen
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 9000.0))), ..Default::default() };
        ctx.run_ui(input(), |ui| page(ui, list, loading, fps)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| page(ui, list, loading, fps));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    #[test]
    fn the_page_draws_every_state() {
        let has = |texts: &[String], what: &str| texts.iter().any(|t| t.contains(what));
        // the page's width in the default window and in the smallest one
        for width in [1024.0, 624.0] {
            let texts = drawn(width, &crate::vrr::demo(), false, &Fps::NoSource);
            // one diagnosis per monitor, each with its three steps and one of the four verdicts
            assert_eq!(texts.iter().filter(|t| *t == "Variable refresh rate").count(), 4, "{width}");
            for what in ["Supported by", "Switched on", "In use now", "Graphics card", "Connection", "Right now", "Low framerate compensation", "AMD FreeSync"] {
                assert!(has(&texts, what), "{what} at {width}");
            }
            for verdict in [Verdict::Active, Verdict::Off, Verdict::Unsupported, Verdict::Unverified] {
                assert!(has(&texts, verdict.label()), "{verdict:?} at {width}");
            }
            // the range with the refresh rate on it, the reasons, and why there's no frame rate
            for what in ["48–165 Hz", "Refresh rate 165 Hz", "Why it isn't in use", "Why it can't be verified", "Can't be verified", "counting frames isn't set up"] {
                assert!(has(&texts, what), "{what} at {width}");
            }
            assert!(!has(&texts, "FPS,"), "no frame rate was given");
        }
        // the desktop's request on a mode outside the range: said as a request, and "In use now" stays a heading only
        let chips = |m: Monitor| drawn(1024.0, &[m], false, &Fps::NoSource).iter().filter(|t| *t == Verdict::Active.label()).count();
        let asked = Monitor { mode: Some((2560, 1440, 30.0)), ..crate::vrr::demo().remove(0) };
        assert_eq!((chips(crate::vrr::demo().remove(0)), chips(asked.clone())), (2, 1));
        assert!(has(&drawn(1024.0, &[asked], false, &Fps::NoSource), "desktop is asking"));
        // with a frame rate: on the bar and in words, and low framerate compensation only as an inference
        let texts = drawn(1024.0, &crate::vrr::demo()[..1], false, &Fps::Rate(40.0, "game.exe".into()));
        for what in ["40 FPS, below the range", "Frame rate 40 FPS", "game.exe", "That's an inference"] {
            assert!(has(&texts, what), "{what}: {texts:#?}");
        }
        // a rate the monitor's range has but its mode doesn't
        let slow = Monitor { mode: Some((2560, 1440, 60.0)), ..crate::vrr::demo().remove(0) };
        let texts = drawn(1024.0, &[slow], false, &Fps::Rate(100.0, "game.exe".into()));
        assert!(has(&texts, "100 FPS, above the refresh rate") && has(&texts, "Not at this refresh rate"), "{texts:#?}");
        for (fps, what) in [(Fps::Off, "frame counter is off"), (Fps::Denied, "Turn on Frame rates"), (Fps::Failed(1450), "code 1450"), (Fps::Quiet, if cfg!(windows) { "No program other than Cinder" } else { "during a game session" })] {
            assert!(has(&drawn(1024.0, &crate::vrr::demo()[..1], false, &fps), what), "{what}");
        }
        // a monitor that says nothing at all still gets its card, with unknowns
        let texts = drawn(624.0, &[Monitor::default()], false, &Fps::NoSource);
        assert!(has(&texts, "Not reported") && has(&texts, "Unknown") && has(&texts, Verdict::Unverified.label()), "{texts:#?}");
        // no monitors: still looking, then none found
        assert!(has(&drawn(1024.0, &[], true, &Fps::NoSource), "Looking for monitors"));
        let none = drawn(1024.0, &[], false, &Fps::NoSource);
        assert!(has(&none, "No monitor found") && !has(&none, "Variable refresh rate"));
    }
}
