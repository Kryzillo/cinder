//! Display: each connected monitor, what it can do (from its EDID) and what the link to it is doing now.

use super::kv_rows;
use crate::app::App;
use crate::display::{Monitor, mode};
use crate::edid::Edid;
use crate::theme::*;
use crate::widgets::*;
use egui::{Rect, RichText, Ui, UiBuilder, vec2};
use egui_phosphor::regular as icon;

pub fn show(app: &mut App, ui: &mut Ui) {
    app.displays.refresh(ui.ctx());
    let list = app.displays.list.lock().unwrap().clone();
    if list.is_empty() {
        card(ui, |ui| {
            card_title(ui, icon::MONITOR, "No monitor found", "");
            let why = "The graphics driver isn't reporting a connected monitor, as in a virtual machine or a remote desktop session.";
            ui.add(egui::Label::new(RichText::new(why).font(regular(BODY)).color(pal().text2)).wrap());
        });
        return;
    }
    for m in &list {
        let groups = [("Monitor", monitor_rows(m)), ("Connection", connection_rows(m))];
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
    let colour = join([e.bpc.map(|b| format!("{b} bits per colour")), e.bt2020.then(|| "BT.2020 wide colour".to_string())]);
    if !colour.is_empty() {
        v.push(("Colour", colour));
    }
    if let Some(y) = e.year {
        v.push(("Year", y.to_string()));
    }
    v.push(("EDID version", format!("{}.{}", e.version.0, e.version.1)));
    v
}

fn connection_rows(m: &Monitor) -> Vec<(&'static str, String)> {
    let mut v = Vec::new();
    if let Some(p) = m.port.or(m.edid.as_ref().and_then(|e| e.interface)) {
        v.push(("Port", p.to_string()));
    }
    v.push(("Status", if m.off { "Connected, turned off in display settings" } else { "Connected" }.to_string()));
    if let Some((w, h, r)) = m.mode {
        v.push(("Current mode", mode(w, h, r)));
    }
    if let Some(s) = m.scale {
        v.push(("Scale", format!("{}%", num((s * 100.0) as f32, 0))));
    }
    if let Some(on) = m.hdr_on {
        v.push(("HDR", if on { "On" } else { "Off" }.to_string()));
    }
    if let Some(vrr) = m.vrr {
        v.push(("Variable refresh", vrr.to_string()));
    }
    if let Some(b) = m.bpc {
        v.push(("Bits per colour", b.to_string()));
    }
    if let Some(enc) = m.encoding {
        v.push(("Colour format", enc.to_string()));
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
        let conn = connection_rows(&m);
        assert_eq!(get(&conn, "Current mode").as_deref(), Some("3840×2160 @ 119.88 Hz"));
        assert_eq!(get(&conn, "Fastest link").as_deref(), Some("HDMI 2.1 FRL · 48 Gbit/s (4 lanes × 12)"));
        assert_eq!(get(&conn, "HDMI features").as_deref(), Some("Auto low latency · Display Stream Compression"));
        // nothing the OS didn't say: no scale, VRR state or bit depth here
        for k in ["Scale", "Bits per colour", "Colour format"] {
            assert_eq!(get(&conn, k), None, "{k}");
        }
        assert_eq!(monitor_rows(&Monitor::default()).len(), 1);
    }
}
