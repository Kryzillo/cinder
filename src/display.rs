//! The Display page's data: each connected monitor, from its EDID and from what the OS says about the link. Read by
//! the platform layer on a thread every 5 s while the Display or System page is open; only the Display page's read
//! asks the graphics driver about variable refresh.

use crate::edid::Edid;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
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
    /// The variable refresh setting, never whether it's in use: "On", "Off" or "Automatic".
    pub vrr: Option<&'static str>,
    /// What the OS and the graphics driver said about variable refresh, for the Display page's diagnosis.
    pub vrr_seen: crate::vrr::Seen,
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
    /// A read has finished, so an empty list means "none found", not "still looking".
    pub read: Arc<AtomicBool>,
    /// The list is from the System page's read, which doesn't ask the graphics driver about variable refresh.
    pub plain: Arc<AtomicBool>,
}

impl Displays {
    /// `safe`: safe mode, where no graphics vendor's library is loaded and the graphics device is left alone.
    /// `vrr`: also ask the graphics driver about variable refresh, which on Linux opens /dev/dri: the Display page only.
    pub fn refresh(&mut self, ctx: &egui::Context, safe: bool, vrr: bool) {
        if !self.due(vrr) {
            return;
        }
        self.asked = Some(Instant::now());
        let (list, read, plain, ctx) = (self.list.clone(), self.read.clone(), self.plain.clone(), ctx.clone());
        std::thread::spawn(move || {
            let found = if vrr { crate::sys::displays_with_vrr(safe) } else { crate::sys::displays() };
            // marked before a plain list lands and unmarked only after a full one has, so neither is taken for the other
            if !vrr {
                plain.store(true, Relaxed);
            }
            *list.lock().unwrap() = found;
            if vrr {
                plain.store(false, Relaxed);
            }
            read.store(true, Relaxed);
            ctx.request_repaint();
        });
    }

    /// Whether to read now: every 5 s, and at once when the Display page finds only the System page's plain list.
    fn due(&self, vrr: bool) -> bool {
        let recent = self.asked.is_some_and(|t| t.elapsed().as_secs() < 5) && !(vrr && self.plain.load(Relaxed));
        // a read still running holds the other reference (a stuck compositor): don't pile threads up behind it
        !recent && Arc::strong_count(&self.list) == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The System page's read never opens /dev/dri, so it can't stand in for the Display page's.
    #[test]
    fn the_display_page_does_not_wait_behind_the_system_pages_read() {
        let mut d = Displays::default();
        assert!(d.due(false) && d.due(true), "nothing read yet");
        d.asked = Some(Instant::now());
        assert!(!d.due(false) && !d.due(true), "read less than 5 s ago");
        d.plain.store(true, Relaxed);
        assert!(!d.due(false) && d.due(true), "the last read was the System page's");
        // a list set by hand with a time in the future (tests, screenshots) is never replaced
        (d.asked, d.plain) = (Some(Instant::now() + std::time::Duration::from_secs(3600)), Default::default());
        assert!(!d.due(false) && !d.due(true));
        // one read at a time, however much it's wanted
        d.plain.store(true, Relaxed);
        let _running = d.list.clone();
        assert!(!d.due(true));
    }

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
