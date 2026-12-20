//! The Display page's data: each connected monitor, from its EDID and from what the OS says about the link. Read by
//! the platform layer on a thread every 5 s while the Display or System page is open.

use crate::edid::Edid;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Clone, Debug, Default)]
pub struct Monitor {
    /// Linux: the port's kernel name ("HDMI-A-1"); empty on Windows.
    pub connector: String,
    /// "HDMI", "DisplayPort", "Built-in"…
    pub port: Option<&'static str>,
    /// The OS's name for it (Windows' friendly name, the compositor's model), for when the EDID has none.
    pub os_name: String,
    /// The maker's full name (Linux: from the system's PNP ID list).
    pub maker: Option<String>,
    pub edid: Option<Edid>,
    /// Plugged in but turned off in the display settings.
    pub off: bool,
    /// Width, height and refresh rate in use now.
    pub mode: Option<(u32, u32, f64)>,
    pub scale: Option<f64>,
    pub hdr_on: Option<bool>,
    /// Variable refresh: "On", "Off" or "Automatic".
    pub vrr: Option<&'static str>,
    /// Bits per colour and colour format sent now ("RGB", "YCbCr 4:2:0").
    pub bpc: Option<u32>,
    pub encoding: Option<&'static str>,
}

impl Monitor {
    pub fn name(&self) -> String {
        let edid = self.edid.as_ref().and_then(|e| e.name.clone());
        edid.or_else(|| Some(self.os_name.clone()).filter(|n| !n.is_empty())).unwrap_or_else(|| "Monitor".into())
    }

    /// "Name · 3840×2160 @ 144 Hz · HDMI", for the System page and copied system info.
    pub fn line(&self) -> String {
        let native = || self.edid.as_ref()?.native.map(|(w, h, r)| format!("{} native", mode(w, h, r)));
        let now = self.mode.map(|(w, h, r)| mode(w, h, r)).or_else(native);
        [Some(self.name()), now, self.port.map(String::from)].into_iter().flatten().collect::<Vec<_>>().join(" · ")
    }
}

/// "3840×2160 @ 144 Hz", or the size alone when the rate is unknown: Windows says 0 or 1 Hz for "the hardware's
/// default" (Microsoft's basic display driver reports 1).
pub fn mode(w: u32, h: u32, refresh: f64) -> String {
    if refresh > 1.0 { format!("{w}×{h} @ {} Hz", hz(refresh)) } else { format!("{w}×{h}") }
}

/// "60", "59.94", "143.86": two decimals at most, none for a whole number.
pub fn hz(v: f64) -> String {
    format!("{v:.2}").trim_end_matches('0').trim_end_matches('.').to_string()
}

#[derive(Default)]
pub struct Displays {
    pub list: Arc<Mutex<Vec<Monitor>>>,
    /// When the monitors were last asked for (tests set it to keep their own list).
    pub asked: Option<Instant>,
}

impl Displays {
    pub fn refresh(&mut self, ctx: &egui::Context) {
        // a read still running holds the other reference (a stuck compositor): don't pile threads up behind it
        if self.asked.is_some_and(|t| t.elapsed().as_secs() < 5) || Arc::strong_count(&self.list) > 1 {
            return;
        }
        self.asked = Some(Instant::now());
        let (list, ctx) = (self.list.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = crate::sys::displays();
            *list.lock().unwrap() = found;
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_lines() {
        assert_eq!((hz(60.0), hz(59.94), hz(143.856), hz(119.999)), ("60".into(), "59.94".into(), "143.86".into(), "120".into()));
        let edid = crate::edid::parse(&crate::edid::tests::sample("Example 27Q", &[])).unwrap();
        let mut m = Monitor { port: Some("DisplayPort"), edid: Some(edid), ..Default::default() };
        assert_eq!(m.line(), "Example 27Q · 2560×1440 @ 59.95 Hz native · DisplayPort");
        m.mode = Some((2560, 1440, 165.0));
        assert_eq!(m.line(), "Example 27Q · 2560×1440 @ 165 Hz · DisplayPort");
        assert_eq!(Monitor { os_name: "Generic PnP".into(), ..Default::default() }.line(), "Generic PnP");
        assert_eq!(Monitor::default().name(), "Monitor");
        assert_eq!((mode(1280, 800, 1.0), mode(1280, 800, 0.0), mode(1280, 800, 60.0)), ("1280×800".into(), "1280×800".into(), "1280×800 @ 60 Hz".into()));
    }
}
