//! Variable refresh rate diagnostics: what the graphics card, the monitor and the connection can do, what's switched
//! on, and what can be seen to be in use, kept apart so that support alone is never reported as "active".
//!
//! The platform layer fills a `Seen` per monitor with what the OS and the driver said (each `None` when nothing
//! reported it); `diagnose` turns that, the monitor's EDID and a frame rate into the Display page's three steps
//! and an ordered list of reasons. Nothing here reads hardware, so every case is tested with made-up monitors.

use crate::display::{Monitor, hz};
use crate::edid::Edid;

/// The graphics card's maker: whose driver answers, and what it calls the feature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gpu {
    Amd,
    Nvidia,
    Intel,
}

impl Gpu {
    pub fn from_pci(vendor: u32) -> Option<Gpu> {
        match vendor {
            0x1002 => Some(Gpu::Amd),
            0x10DE => Some(Gpu::Nvidia),
            0x8086 => Some(Gpu::Intel),
            _ => None,
        }
    }
}

/// Who answered for the driver, which decides how its answers are worded.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Source {
    #[default]
    None,
    /// Linux: the kernel's own properties on the graphics device (vrr_capable, VRR_ENABLED).
    Drm,
    /// Windows: NVIDIA's driver (NVAPI).
    Nvidia,
    /// Windows: AMD's driver (ADLX's FreeSync interface).
    Amd,
}

/// Where the variable refresh setting lives, for saying where to look when it can't be read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Desktop {
    #[default]
    Unknown,
    Kde,
    Gnome,
    Gamescope,
    X11,
    Windows,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Off,
    On,
    /// KDE's "Automatic": on for full-screen apps only.
    Auto,
}

/// What the OS and the graphics driver said about one monitor's variable refresh. `None` always means "nothing
/// reported it", never "no".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub gpu: Option<Gpu>,
    pub source: Source,
    pub desktop: Desktop,
    /// Linux: the driver offers variable refresh on this output at all (the connector has a vrr_capable property).
    pub offered: Option<bool>,
    /// The driver accepts variable refresh on this monitor as it's connected (Linux: vrr_capable's value; NVIDIA:
    /// "VRR possible"; AMD: "FreeSync supported").
    pub capable: Option<bool>,
    /// NVIDIA on Windows: the driver says the monitor itself supports it, whether it has a G-SYNC module (false:
    /// G-SYNC Compatible), and whether the display settings applied now allow it.
    pub monitor: Option<bool>,
    pub module: Option<bool>,
    pub mode_ok: Option<bool>,
    /// KDE: KWin lists the output as capable.
    pub kwin: Option<bool>,
    /// The switch in the compositor's or the driver's settings.
    pub setting: Option<Setting>,
    /// Windows' own "Variable refresh rate" graphics setting, when its registry value exists.
    pub windows_setting: Option<bool>,
    /// Engaged now: the compositor's request on the output's CRTC (Linux VRR_ENABLED), or NVIDIA's driver state.
    pub engaged: Option<bool>,
    /// NVIDIA's second state bit: the display is in VRR mode.
    pub in_vrr_mode: Option<bool>,
    /// Why the driver's answers or the engaged state are missing, to finish "…: <this>."
    pub blind: Option<&'static str>,
}

impl Seen {
    /// What NVIDIA's driver said (see nvapi.rs). `vrr`'s Err says why its state is missing: an old driver, or a
    /// call that failed.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn nvidia(&mut self, vrr: Result<crate::nvapi::Vrr, &'static str>, caps: Option<crate::nvapi::Caps>) {
        self.blind = vrr.err();
        let vrr = vrr.ok();
        if vrr.is_none() && caps.is_none() {
            return;
        }
        self.source = Source::Nvidia;
        self.monitor = caps.map(|c| c.vrr);
        (self.module, self.mode_ok) = (caps.filter(|c| c.vrr).map(|c| c.true_gsync), caps.filter(|c| c.vrr).map(|c| c.now));
        self.capable = vrr.map(|v| v.possible).or(self.monitor);
        // "requested" only means something where it's possible
        self.setting = vrr.filter(|v| v.possible).map(|v| if v.requested { Setting::On } else { Setting::Off });
        (self.engaged, self.in_vrr_mode) = (vrr.map(|v| v.enabled), vrr.map(|v| v.in_vrr_mode));
    }

    /// What AMD's driver said about FreeSync on this monitor. It has no "engaged now" to give.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn amd(&mut self, supported: Option<bool>, enabled: Option<bool>) {
        if supported.is_none() {
            self.blind = Some("AMD's driver didn't answer for this monitor");
            return;
        }
        (self.source, self.capable) = (Source::Amd, supported);
        self.setting = enabled.filter(|_| supported == Some(true)).map(|on| if on { Setting::On } else { Setting::Off });
        self.blind = Some("AMD's driver reports its FreeSync setting, not whether it's engaged right now");
    }

    fn who(&self) -> &'static str {
        match self.source {
            Source::Drm => "The graphics driver",
            Source::Nvidia => "NVIDIA's driver",
            Source::Amd => "AMD's driver",
            Source::None => "KWin",
        }
    }

    fn blind(&self) -> &'static str {
        self.blind.unwrap_or("nothing on this system reports it")
    }
}

/// The graphics card's maker from a Windows adapter's device path ("\\?\PCI#VEN_10DE&DEV_…").
#[cfg_attr(not(windows), allow(dead_code))]
pub fn gpu_from_path(path: &str) -> Option<Gpu> {
    let at = path.to_ascii_uppercase().find("VEN_")? + 4;
    Gpu::from_pci(u32::from_str_radix(path.get(at..at + 4)?, 16).ok()?)
}

/// Windows' "Variable refresh rate" graphics setting out of the registry's DirectXUserGlobalSettings string
/// ("VRROptimizeEnable=0;SwapEffectUpgradeEnable=1;"). None when the value isn't there or isn't 0 or 1: the
/// string's layout is only known from community write-ups, so nothing is guessed from it.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn windows_setting(s: &str) -> Option<bool> {
    let v = s.split(';').find_map(|part| part.trim().strip_prefix("VRROptimizeEnable=")).map(str::trim)?;
    match v {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    }
}

/// The Linux desktop, from XDG_SESSION_TYPE and XDG_CURRENT_DESKTOP. X11 comes first: there the setting is the
/// X server's, whichever desktop runs on it.
pub fn desktop(session: &str, current: &str) -> Desktop {
    let has = |name: &str| current.split(':').any(|d| d.eq_ignore_ascii_case(name));
    if session.eq_ignore_ascii_case("x11") {
        Desktop::X11
    } else if has("KDE") {
        Desktop::Kde
    } else if has("GNOME") {
        Desktop::Gnome
    } else if has("gamescope") {
        Desktop::Gamescope
    } else {
        Desktop::Unknown
    }
}

/// A monitor as AMD's driver lists it: its name, whether FreeSync is supported on it, and whether it's switched on.
pub type AmdDisplay = (String, Option<bool>, Option<bool>);

/// AMD's driver lists monitors by name only: the FreeSync answers (supported, on) for the monitor called `name`,
/// when it's clear which entry that is: the entries of that name agree, or there's one AMD monitor and one entry.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn amd_entry(name: &str, alone: bool, list: &[AmdDisplay]) -> Option<(Option<bool>, Option<bool>)> {
    let mut named = list.iter().filter(|e| e.0.trim().eq_ignore_ascii_case(name.trim())).map(|e| (e.1, e.2));
    match named.next() {
        Some(first) => named.all(|e| e == first).then_some(first),
        None if alone && list.len() == 1 => Some((list[0].1, list[0].2)),
        None => None,
    }
}

/// The frame rate to compare with the range, or why there's none.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub enum Fps {
    /// Linux: counting frames isn't set up.
    NoSource,
    /// Windows: the frame counter isn't running, or this account may not run it yet.
    Off,
    Denied,
    /// Windows refused to count, with this error code.
    Failed(u32),
    /// The counter runs, but no program other than Cinder is drawing.
    Quiet,
    /// Frames a second of the program drawing the most, and its name.
    Rate(f32, String),
}

impl Fps {
    /// Why there's none, from `fps::STATE` while the counter isn't running.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn stopped(code: u32) -> Fps {
        match code {
            0 => Fps::Off,
            crate::fps::DENIED => Fps::Denied,
            code => Fps::Failed(code),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Yes,
    No,
    Unknown,
}

/// One line of the diagnosis: its state (drawn as an icon), a word or two for it, and the sentence behind it.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub state: State,
    pub label: String,
    pub why: String,
}

impl Step {
    fn new(state: State, why: impl Into<String>) -> Step {
        let label = match state {
            State::Yes => "Yes",
            State::No => "No",
            State::Unknown => "Unknown",
        };
        Step { state, label: label.into(), why: why.into() }
    }

    fn labeled(state: State, label: &str, why: impl Into<String>) -> Step {
        Step { state, label: label.into(), why: why.into() }
    }
}

/// The headline. `Active` only ever comes from an observed state, never from support or a setting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// Seen engaged right now, with nothing known that rules it out.
    Active,
    /// Supported and not switched off, but seen not engaged right now.
    Idle,
    Off,
    Unsupported,
    /// Nothing on this system reports whether it's engaged.
    Unverified,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Active => "In use now",
            Verdict::Idle => "Not in use right now",
            Verdict::Off => "Switched off",
            Verdict::Unsupported => "Not supported",
            Verdict::Unverified => "Can't be verified here",
        }
    }
}

/// The kinds of reason variable refresh isn't (or can't be seen to be) in use, in the order they're listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// The monitor doesn't support it.
    Display,
    /// It's switched off in the driver or the compositor.
    Off,
    /// The graphics driver doesn't offer it on this output.
    Driver,
    /// The connection doesn't carry it, or the driver rejects the monitor's range.
    Link,
    /// The selected mode rules it out.
    Mode,
    /// Nothing on this system reports whether it's engaged.
    Blind,
    /// The frame rate is outside the range.
    Outside,
    /// KDE's Automatic setting waits for a full-screen app.
    KdeAutomatic,
    /// On, but nothing is asking for it right now.
    Waiting,
}

/// The variable refresh range in Hz and where it was read.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub lo: f64,
    pub hi: f64,
    pub source: &'static str,
}

/// Where the frame rate sits against the range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Below,
    Inside,
    Above,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnosis {
    pub verdict: Verdict,
    /// What the feature is called on this card and connection ("AMD FreeSync", "G-SYNC Compatible", "HDMI VRR"…).
    pub tech: Option<&'static str>,
    pub range: Option<Range>,
    /// Supported by: the graphics card and its driver, the monitor, and the connection as it's set up.
    pub gpu: Step,
    pub display: Step,
    pub link: Step,
    /// Switched on.
    pub setting: Step,
    /// Windows' own setting, only when Windows states it.
    pub windows: Option<String>,
    /// In use now.
    pub now: Step,
    /// The mode's refresh rate in Hz.
    pub refresh: Option<f64>,
    /// The frame rate when there is one, where it sits against the range, and the line that says both (or why
    /// there's none).
    pub fps: Option<f32>,
    pub place: Option<Place>,
    pub fps_line: String,
    /// Low framerate compensation: whether the range allows it, and whether it's likely at work now.
    pub lfc: Step,
    /// Why it isn't in use, or can't be seen to be, most basic reason first.
    pub why: Vec<(Why, String)>,
}

/// AMD's driver repeats frames below the range (low framerate compensation) only when the top of the range is at
/// least twice the bottom: freesync.c in Linux's amdgpu turns it off when max < 2 × min.
const LFC_RATIO: f64 = 2.0;
/// amdgpu and i915 both want a range wider than this many Hz before calling a connector capable.
const MIN_WIDTH: u16 = 10;
const OSD_HINT: &str = "Many monitors have a FreeSync, Adaptive-Sync or VRR switch in their own menu that has to be on before they report it.";

fn span(lo: f64, hi: f64) -> String {
    format!("{}–{} Hz", hz(lo), hz(hi))
}

/// What the monitor's EDID lists, for the Monitor line.
fn listed(e: &Edid) -> Vec<String> {
    let r = |name: &str, (lo, hi): (u16, u16)| format!("{name} {lo}–{hi} Hz");
    let hdmi = e.hdmi_vrr.map(|(lo, hi)| if hi > 0 { r("HDMI VRR", (lo, hi)) } else { format!("HDMI VRR from {lo} Hz") });
    let continuous = e.v_range.filter(|_| e.continuous).map(|x| r("a continuous refresh range of", x));
    [e.freesync.map(|x| r("FreeSync", x)), hdmi, e.adaptive_sync.map(|x| r("Adaptive-Sync", x)), continuous].into_iter().flatten().collect()
}

/// The range that applies on this port. Over HDMI that's FreeSync's own block or HDMI VRR (whose top, when not
/// stated, is the mode's rate); over DisplayPort the continuous range Linux's drivers use, then the DisplayID
/// and FreeSync blocks.
fn range(e: &Edid, port: Option<&str>, refresh: Option<f64>) -> Option<Range> {
    let r = |source: &'static str| move |(lo, hi): (u16, u16)| Range { lo: lo as f64, hi: hi as f64, source };
    let freesync = e.freesync.map(r("the monitor's FreeSync block (EDID)"));
    let hdmi = e.hdmi_vrr.and_then(|(lo, hi)| {
        let hi = if hi > 0 { hi as f64 } else { refresh? };
        (hi > lo as f64).then_some(Range { lo: lo as f64, hi, source: "the monitor's HDMI VRR range (EDID)" })
    });
    let limits = e.v_range.filter(|_| e.continuous && e.range_only).map(r("the monitor's continuous refresh range (EDID)"));
    let sync = e.adaptive_sync.map(r("the monitor's Adaptive-Sync block (DisplayID)"));
    match port {
        Some("HDMI") => freesync.or(hdmi),
        Some(_) => limits.or(sync).or(freesync),
        None => freesync.or(hdmi).or(limits).or(sync),
    }
}

/// HDMI Forum's rule for a usable HDMI VRR range, as Linux applies it (drm_parse_hdmi_gaming_info): the bottom
/// is 1 to 48 Hz and the top is unstated or at least 100 Hz.
fn hdmi_vrr_ok(e: &Edid) -> bool {
    e.hdmi_vrr.is_some_and(|(lo, hi)| (1..=48).contains(&lo) && (hi == 0 || hi >= 100))
}

/// Whether the EDID alone lets this kind of port carry variable refresh; Err says what's missing.
fn edid_link(e: &Edid, port: Option<&str>) -> Result<(), String> {
    match port {
        Some("HDMI") if e.freesync.is_some() || hdmi_vrr_ok(e) => Ok(()),
        Some("HDMI") => Err("Over HDMI it takes HDMI VRR (HDMI 2.1) or FreeSync over HDMI, and the monitor lists neither for this input.".into()),
        Some(p @ ("VGA" | "DVI")) => Err(format!("{p} can't carry variable refresh.")),
        _ => Ok(()),
    }
}

/// Why a driver that offers variable refresh turned this monitor down, as far as the EDID shows.
fn rejected(e: Option<&Edid>, port: Option<&str>, s: &Seen) -> String {
    let who = s.who();
    let Some(e) = e else { return format!("{who} turned it down: the monitor sent no EDID to read a range from.") };
    if s.source != Source::Drm {
        return format!("{who} reports that variable refresh isn't possible on this monitor as it's connected and set up now.");
    }
    let narrow = |(lo, hi): (u16, u16)| hi.saturating_sub(lo) <= MIN_WIDTH;
    match port {
        Some("HDMI") if e.freesync.is_some_and(narrow) => format!("The monitor's FreeSync range is {MIN_WIDTH} Hz wide or less, which the driver doesn't accept."),
        Some("HDMI") if e.freesync.is_none() && e.hdmi_vrr.is_some() => "Over HDMI this driver turned down the monitor's HDMI VRR: AMD's Linux driver has long accepted only FreeSync over HDMI, which this input doesn't list.".into(),
        Some("HDMI") if e.freesync.is_none() => format!("The monitor lists no HDMI VRR or FreeSync for this input. {OSD_HINT}"),
        Some("HDMI") => format!("The driver turned it down although the monitor lists FreeSync for this input. {OSD_HINT}"),
        _ if e.v_range.is_none() && e.adaptive_sync.is_none() => format!("The monitor's EDID has no refresh range for the driver to use. {OSD_HINT}"),
        _ if !(e.continuous && e.range_only) => format!("The driver turned down the monitor's refresh range: on DisplayPort it wants the range marked as continuous (\"continuous frequency\" with a plain \"range limits\" descriptor), and this EDID doesn't mark it so. {OSD_HINT}"),
        _ if e.v_range.is_some_and(narrow) => format!("The monitor's range is {MIN_WIDTH} Hz wide or less, which the driver doesn't accept."),
        _ => "The driver turned it down although the EDID's range looks usable. On DisplayPort the monitor must also say it ignores fixed timing (a flag apps can't read), and adapters, docks and hubs often drop that.".into(),
    }
}

/// What the feature is called here. None when nothing says the monitor has it.
fn tech(e: Option<&Edid>, port: Option<&str>, s: &Seen) -> Option<&'static str> {
    let has = |f: fn(&Edid) -> bool| e.is_some_and(f);
    let hdmi_only = port == Some("HDMI") && !has(|e| e.freesync.is_some()) && has(|e| e.hdmi_vrr.is_some());
    let driver = s.capable == Some(true) || s.monitor == Some(true) || s.kwin == Some(true);
    if !driver && e.is_none_or(|e| listed(e).is_empty()) {
        return None;
    }
    Some(match (s.gpu, s.module) {
        (Some(Gpu::Nvidia), Some(true)) => "NVIDIA G-SYNC",
        (Some(Gpu::Nvidia), Some(false)) => "G-SYNC Compatible",
        // only NVIDIA's Windows driver says whether there's a module
        (Some(Gpu::Nvidia), None) => "G-SYNC or G-SYNC Compatible",
        _ if hdmi_only => "HDMI VRR",
        (Some(Gpu::Amd), _) => "AMD FreeSync",
        _ if port == Some("HDMI") => "AMD FreeSync over HDMI",
        _ if has(|e| e.adaptive_sync.is_some() || e.continuous) || !has(|e| e.freesync.is_some()) => "DisplayPort Adaptive-Sync",
        _ => "AMD FreeSync",
    })
}

/// Where the setting lives when it can't be read.
fn setting_unknown(s: &Seen) -> String {
    match (s.desktop, s.kwin, s.gpu) {
        (Desktop::Kde, Some(true), _) => "KWin lists this output as capable but didn't send its setting.".into(),
        (Desktop::Kde, _, _) => "KWin offers no adaptive sync setting for this output.".into(),
        (Desktop::Gnome, _, _) => "GNOME doesn't tell apps its Variable Refresh Rate setting (Settings → Displays).".into(),
        (Desktop::Gamescope, _, _) => "gamescope doesn't tell apps whether its adaptive sync option is on.".into(),
        (Desktop::X11, _, _) => "On X11 it's the VariableRefresh option in the X server's configuration, which apps can't read.".into(),
        (Desktop::Windows, _, Some(Gpu::Intel)) => "Cinder doesn't read Intel's graphics driver setting.".into(),
        (Desktop::Windows, _, _) if s.source == Source::Nvidia => "NVIDIA's driver only says whether it's requested where it's possible. The switch is Set up G-SYNC in NVIDIA Control Panel.".into(),
        (Desktop::Windows, _, _) if s.source == Source::Amd => "AMD's driver gives no FreeSync setting for this monitor.".into(),
        (Desktop::Windows, _, _) => format!("Not readable: {}.", s.blind()),
        _ => "This desktop doesn't tell apps its setting.".into(),
    }
}

/// Facts in, verdict and reasons out. `Verdict::Active` needs `engaged == Some(true)`: nothing else gives it. On
/// Linux that's only the desktop's request, so there it also needs a driver and a mode that don't rule it out.
pub fn diagnose(m: &Monitor, fps: &Fps) -> Diagnosis {
    let (s, e) = (&m.vrr_seen, m.edid.as_ref());
    let refresh = m.mode.map(|x| x.2).filter(|r| *r > 1.0);
    // up to Linux 6.12, amdgpu also takes a DisplayPort range that isn't marked continuous: "capable" says it did
    let taken = s.source == Source::Drm && s.gpu == Some(Gpu::Amd) && s.capable == Some(true) && m.port == Some("DisplayPort");
    let plain = e.and_then(|e| e.v_range.filter(|_| taken && e.range_only)).map(|(lo, hi)| Range { lo: lo as f64, hi: hi as f64, source: "the monitor's refresh range limits (EDID)" });
    let range = e.and_then(|e| range(e, m.port, refresh)).or(plain);
    // the monitor never refreshes faster than its mode, so that caps the range, at the mode's exact rate. As in
    // freesync.c in Linux's amdgpu, only a range of exactly 2:1 takes a mode that rounds to its top (to 0.1 Hz) for the
    // whole range: 60 to 120 Hz at 119.98 Hz
    let whole = |g: &Range, r: f64| g.hi == LFC_RATIO * g.lo && (r * 10.0).round() / 10.0 == g.hi;
    let top = range.as_ref().map_or(f64::NAN, |g| refresh.filter(|r| !whole(g, *r)).map_or(g.hi, |r| g.hi.min(r)));
    // a mode the monitor could clearly go beyond, unlike 143.86 Hz with a range up to 144
    let capped = refresh.filter(|_| range.as_ref().is_some_and(|g| top + 1.0 < g.hi));
    let listed = e.map(listed).unwrap_or_default();
    let (who, blind) = (s.who(), s.blind());
    let mut why: Vec<(Why, String)> = Vec::new();

    let driver_yes = s.capable == Some(true) || s.monitor == Some(true) || s.kwin == Some(true);
    let display = if !listed.is_empty() {
        Step::new(State::Yes, format!("Its EDID lists {}.", listed.join(", ")))
    } else if driver_yes {
        let module = if s.gpu == Some(Gpu::Nvidia) { " (a G-SYNC module isn't listed there)" } else { "" };
        Step::new(State::Yes, format!("{who} reports it; the monitor's EDID doesn't list it{module}."))
    } else if e.is_none() {
        Step::new(State::Unknown, "The monitor sent no EDID, so what it supports isn't known.")
    } else if s.gpu == Some(Gpu::Nvidia) && s.source == Source::None {
        Step::new(State::Unknown, format!("Its EDID lists none, but a G-SYNC module isn't listed there, and the driver's answer is missing: {blind}."))
    } else if s.source == Source::Nvidia && s.monitor.is_none() {
        Step::new(State::Unknown, "Its EDID lists none, but a G-SYNC module isn't listed there, and NVIDIA's driver didn't say whether the monitor supports it.")
    } else if let Some((lo, hi)) = e.and_then(|e| e.v_range.filter(|(lo, hi)| e.range_only && hi.saturating_sub(*lo) > MIN_WIDTH)).filter(|_| s.source == Source::None && s.kwin.is_none() && !matches!(m.port, Some("HDMI" | "DVI" | "VGA"))) {
        // Linux's amdgpu takes such a range on DisplayPort when the monitor's own flag, which apps can't read, allows it
        Step::new(State::Unknown, format!("Its EDID has a {lo}–{hi} Hz refresh range that isn't marked as continuous. Some graphics drivers accept that on DisplayPort, and the driver's answer is missing: {blind}."))
    } else {
        why.push((Why::Display, format!("The monitor doesn't report variable refresh support: its EDID lists no FreeSync, HDMI VRR, Adaptive-Sync or continuous refresh range. {OSD_HINT}")));
        Step::labeled(State::No, "Not listed", "Its EDID lists no FreeSync, HDMI VRR, Adaptive-Sync or continuous refresh range.")
    };

    let gpu = match (s.source, s.offered) {
        (Source::Drm, Some(true)) => Step::new(State::Yes, "Its driver offers variable refresh on this output (the kernel's vrr_capable property is there)."),
        (Source::Drm, _) => {
            let text = if m.port == Some("HDMI") && s.gpu == Some(Gpu::Intel) {
                "Intel's Linux driver does variable refresh over DisplayPort only, not HDMI."
            } else {
                "The graphics driver doesn't offer variable refresh on this output (it has no vrr_capable property in the kernel)."
            };
            why.push((Why::Driver, text.into()));
            Step::new(State::No, text)
        }
        _ if s.capable == Some(true) || s.kwin == Some(true) => Step::new(State::Yes, format!("{who} reports variable refresh as possible on this display.")),
        (Source::Nvidia | Source::Amd, _) => Step::new(State::Unknown, format!("{who} says no for this display as a whole, without saying whether the card is the limit.")),
        _ => Step::new(State::Unknown, format!("Not reported: {blind}.")),
    };

    // Linux's amdgpu and i915 only vary a mode whose own rate is inside the range, whatever the desktop asks for;
    // Windows' drivers aren't known to follow that rule
    let mode_out = s.desktop != Desktop::Windows && refresh.zip(range.as_ref()).is_some_and(|(r, g)| r > g.hi + 0.5 || r < g.lo - 0.5);
    let mut no = |kind: Why, text: String| {
        why.push((kind, text.clone()));
        Step::new(State::No, text)
    };
    let link = if display.state == State::No {
        Step::new(State::No, "Nothing to carry: the monitor doesn't list variable refresh.")
    } else if gpu.state == State::No {
        Step::new(State::No, "The graphics driver doesn't offer it on this output.")
    } else if s.source == Source::Nvidia && s.capable == Some(false) && s.monitor != Some(false) {
        // the driver says "not possible" without a reason, and not that the monitor can't: that's an unknown, not a "no"
        let text = if s.monitor == Some(true) {
            "NVIDIA's driver says the monitor supports it but that it isn't possible on this display right now. The driver doesn't say why: it can be the connection or the mode, or G-SYNC being switched off in NVIDIA Control Panel (Set up G-SYNC)."
        } else {
            "NVIDIA's driver says it isn't possible on this display right now, without saying why or whether the monitor supports it. It can be the monitor, the connection or the mode, or G-SYNC being switched off in NVIDIA Control Panel (Set up G-SYNC)."
        };
        why.push((Why::Link, text.into()));
        Step::new(State::Unknown, text)
    } else if s.capable == Some(false) || (s.capable.is_none() && s.kwin == Some(false)) {
        no(Why::Link, rejected(e, m.port, s))
    } else if s.mode_ok == Some(false) {
        no(Why::Mode, "NVIDIA's driver reports that the display settings applied now (resolution, refresh rate or color format) rule it out.".into())
    } else if let (true, Some(r), Some(g)) = (mode_out, refresh, range.as_ref()) {
        no(Why::Mode, format!("The selected mode's {} Hz is outside the monitor's {} variable refresh range, and Linux's graphics drivers only vary a mode whose own rate is inside it. Pick a refresh rate inside the range.", hz(r), span(g.lo, g.hi)))
    } else if s.capable == Some(true) || s.kwin == Some(true) {
        let how = if s.source == Source::Drm { " (the kernel's vrr_capable property reads 1)" } else { "" };
        Step::new(State::Yes, format!("{who} accepts variable refresh on this connection{how}."))
    } else {
        match e.map(|e| edid_link(e, m.port)) {
            Some(Err(text)) => no(Why::Link, text),
            Some(Ok(())) => Step::new(State::Unknown, format!("By the EDID this connection could carry it, but the driver's own answer is missing: {blind}.")),
            None => Step::new(State::Unknown, format!("Not reported: {blind}.")),
        }
    };

    // on Linux "engaged" is the desktop's request, which the driver doesn't act on for an output or mode it can't vary
    let active = s.engaged == Some(true) && (s.source != Source::Drm || link.state != State::No);

    let whose = match (s.desktop, s.source) {
        (Desktop::Kde, _) => "KDE's display settings (Adaptive sync)",
        (_, Source::Nvidia) => "NVIDIA's driver (its \"VRR requested\" flag for this display; the switch is Set up G-SYNC in NVIDIA Control Panel)",
        (_, Source::Amd) => "AMD Software (this display's FreeSync switch)",
        _ => "the display settings",
    };
    let setting = match s.setting {
        Some(Setting::Off) => {
            why.push((Why::Off, format!("It's switched off in {whose}.")));
            Step::labeled(State::No, "Off", format!("Off in {whose}."))
        }
        Some(Setting::On) => Step::labeled(State::Yes, "On", format!("On in {whose}.")),
        Some(Setting::Auto) => Step::labeled(State::Yes, "Automatic", format!("Automatic in {whose}: KWin turns it on for full-screen apps only.")),
        None if s.engaged == Some(true) => Step::labeled(State::Yes, "On", format!("Its setting isn't readable here, but {} right now, so it must be on.", if active { "it's engaged" } else { "the desktop is asking for it" })),
        None => Step::new(State::Unknown, setting_unknown(s)),
    };
    let windows = s.windows_setting.map(|on| format!("Windows' own \"Variable refresh rate\" graphics setting is {}. It adds variable refresh to full-screen DirectX 11 games that lack it; the driver's switch above is the main one.", if on { "on" } else { "off" }));

    let now = match (s.engaged, s.source) {
        (Some(true), Source::Nvidia) => {
            let mode = s.in_vrr_mode.map_or("", |on| if on { ", and the display in VRR mode" } else { ", though not the display in VRR mode" });
            Step::new(State::Yes, format!("NVIDIA's driver reports VRR active on this display{mode}. That's the driver's state, not a measurement of the panel."))
        }
        (Some(false), Source::Nvidia) => Step::new(State::No, "NVIDIA's driver reports VRR as not active on this display right now."),
        (Some(true), _) if !active => Step::new(State::No, "The desktop is asking for variable refresh on this output (the kernel's VRR_ENABLED reads 1), but the graphics driver can't vary the rate on this output or mode: Connection above says why."),
        (Some(true), _) => Step::new(State::Yes, "The compositor is requesting variable refresh on this output right now (the kernel's VRR_ENABLED reads 1). That's a request to the driver: nothing reports whether the panel's rate is really varying."),
        (Some(false), _) => Step::new(State::No, "The compositor isn't requesting variable refresh on this output right now (the kernel's VRR_ENABLED reads 0)."),
        (None, _) => Step::labeled(State::Unknown, "Can't be verified", format!("Can't be verified on this system: {blind}.")),
    };

    let verdict = if active {
        Verdict::Active
    } else if [&display, &gpu, &link].iter().any(|x| x.state == State::No) {
        Verdict::Unsupported
    } else if s.setting == Some(Setting::Off) {
        Verdict::Off
    } else if s.engaged == Some(false) {
        Verdict::Idle
    } else {
        Verdict::Unverified
    };

    let open = matches!(verdict, Verdict::Idle | Verdict::Unverified);
    if verdict == Verdict::Unverified {
        why.push((Why::Blind, format!("Cinder can't see whether it's in use on this system: {blind}. The monitor's own on-screen refresh rate display, if it has one, is the way to check.")));
    }
    if open && s.setting == Some(Setting::Auto) {
        why.push((Why::KdeAutomatic, "KDE's Automatic setting only engages variable refresh for a full-screen app, so it reads as not in use while Cinder's own window is in front. To check a game, run it full screen and keep Cinder on a second monitor, or set Adaptive sync to Always.".into()));
    } else if verdict == Verdict::Idle && link.state == State::Yes {
        why.push((Why::Waiting, "It's supported and not switched off, but nothing is asking for it right now: desktops and drivers engage it while a game or video is drawing, most of them only full screen.".into()));
    }

    let (rate, place) = match (fps, &range) {
        (Fps::Rate(f, _), Some(g)) => (Some(*f), Some(if (*f as f64) < g.lo { Place::Below } else if *f as f64 > top + 1.0 { Place::Above } else { Place::Inside })),
        (Fps::Rate(f, _), None) => (Some(*f), None),
        _ => (None, None),
    };
    let fps_line = match fps {
        Fps::NoSource => "Not counted: counting frames isn't set up. The Games page's Sessions tab offers it.".into(),
        Fps::Off => "Not counted: Cinder's frame counter is off. It runs while the game overlay shows FPS or frame times (Game overlay page), and during a game session that records frame rates.".into(),
        Fps::Denied => "Not counted: Windows hasn't let this account count frames yet. That takes Allow FPS… on the Game overlay page once, then signing out of Windows and back in.".into(),
        Fps::Failed(code) => format!("Not counted: Windows refused to count frames (code {code})."),
        Fps::Quiet if !cfg!(windows) => "No game whose frames Cinder counts is drawing right now. It counts during a game session.".into(),
        Fps::Quiet => "No program other than Cinder is drawing frames right now.".into(),
        Fps::Rate(f, name) => {
            let against = match (place, &range) {
                (Some(Place::Inside), Some(g)) => format!("inside the {} range", span(g.lo, g.hi)),
                (Some(Place::Below), Some(g)) => format!("below the range's {} Hz", hz(g.lo)),
                (Some(Place::Above), Some(g)) => capped.map_or_else(|| format!("above the range's {} Hz", hz(g.hi)), |r| format!("above the {} Hz the monitor is set to", hz(r))),
                _ => "no range to compare it with".into(),
            };
            format!("{f:.0} FPS, {against}. Measured {} for {name}{}; Cinder can't tell which monitor it's on.", if cfg!(windows) { "by Cinder's frame counter" } else { "in its game session" }, if cfg!(windows) { ", the program drawing the most frames" } else { "" })
        }
    };
    let at = if range.as_ref().is_some_and(|g| top < g.hi) { " at this refresh rate" } else { "" };
    if let (true, Some(f), Some(g)) = (verdict != Verdict::Unsupported && verdict != Verdict::Off, rate, range.as_ref()) {
        match (place, capped) {
            (Some(Place::Above), Some(r)) => why.push((Why::Outside, format!("The frame rate ({f:.0} FPS) is above the {} Hz the monitor is set to: up there variable refresh has nothing to follow, so the picture tears or waits for V-Sync. The monitor's range goes up to {} Hz, so a higher refresh rate in the display settings leaves more room; a frame limit a few FPS under {} keeps it inside too.", hz(r), hz(g.hi), hz(r)))),
            (Some(Place::Above), None) => why.push((Why::Outside, format!("The frame rate ({f:.0} FPS) is above the range's {} Hz: up there variable refresh has nothing to follow, so the picture tears or waits for V-Sync. A frame limit a few FPS under {} keeps it inside.", hz(g.hi), hz(g.hi)))),
            (Some(Place::Below), _) if top < LFC_RATIO * g.lo => why.push((Why::Outside, format!("The frame rate ({f:.0} FPS) is below the range's {} Hz, and this range{at} is too narrow for low framerate compensation, so variable refresh stops working down there.", hz(g.lo)))),
            _ => {}
        }
    }

    let lfc_inferred = place == Some(Place::Below) && active && range.as_ref().is_some_and(|g| top >= LFC_RATIO * g.lo);
    let lfc_now = if lfc_inferred {
        format!("Likely at work now: {:.0} FPS is below the range while variable refresh is engaged. That's an inference; no driver reports it.", rate.unwrap_or(f32::NAN))
    } else {
        "Whether it's at work right now can't be detected: no driver reports it.".to_string()
    };
    let lfc = match &range {
        None => Step::new(State::Unknown, "No variable refresh range is reported, so it can't be worked out."),
        Some(g) if top >= LFC_RATIO * g.lo => Step::labeled(State::Yes, "Supported by the range", format!("The top of the range{at} ({} Hz) is at least twice the bottom ({} Hz), which is what AMD's driver needs to repeat frames below the range; other drivers may differ. {lfc_now}", hz(top), hz(g.lo))),
        Some(g) => {
            // the range would do, in a faster mode
            let faster = g.hi >= LFC_RATIO * g.lo;
            let more = if faster { format!(" A refresh rate of {} Hz or more allows it.", hz(LFC_RATIO * g.lo)) } else { String::new() };
            let top = (top * 1000.0).round() / 1000.0; // all the decimals there are: 119.998 Hz isn't 120 here
            Step::labeled(State::No, if faster { "Not at this refresh rate" } else { "Not with this range" }, format!("The top of the range{at} ({} Hz) is less than twice the bottom ({} Hz), so AMD's driver leaves it off, and below {} FPS variable refresh stops working.{more}", top, hz(g.lo), hz(g.lo)))
        }
    };

    why.sort_by_key(|w| w.0);
    Diagnosis { verdict, tech: tech(e, m.port, s), range, gpu, display, link, setting, windows, now, refresh, fps: rate, place, fps_line, lfc, why }
}

/// A few believable monitors for tests and screenshots: FreeSync in use over DisplayPort, HDMI VRR switched off
/// in the driver, a monitor without variable refresh, and one where nothing can be read.
#[cfg(test)]
pub fn demo() -> Vec<Monitor> {
    let edid = |name: &str, f: &dyn Fn(&mut Edid)| {
        let mut e = Edid { maker: "XYZ".into(), name: Some(name.into()), year: Some(2023), size_cm: Some((60, 34)), version: (1, 4), ..Default::default() };
        f(&mut e);
        Some(e)
    };
    let drm = |capable: bool, engaged: Option<bool>| Seen { gpu: Some(Gpu::Amd), source: Source::Drm, offered: Some(true), capable: Some(capable), engaged, ..Default::default() };
    vec![
        Monitor {
            connector: "DP-1".into(),
            port: Some("DisplayPort"),
            edid: edid("Example 27Q", &|e| (e.native, e.v_range, e.continuous, e.range_only, e.freesync, e.interface, e.bpc) = (Some((2560, 1440, 165.0)), Some((48, 165)), true, true, Some((48, 165)), Some("DisplayPort"), Some(10))),
            mode: Some((2560, 1440, 165.0)),
            scale: Some(1.0),
            hdr_on: Some(false),
            vrr_seen: Seen { desktop: Desktop::Kde, kwin: Some(true), setting: Some(Setting::On), ..drm(true, Some(true)) },
            ..Default::default()
        },
        Monitor {
            connector: "HDMI-A-1".into(),
            port: Some("HDMI"),
            edid: edid("Example TV", &|e| (e.native, e.hdmi_vrr, e.freesync, e.max_tmds_mhz, e.frl, e.allm) = (Some((3840, 2160, 120.0)), Some((40, 120)), Some((40, 120)), Some(600), Some((4, 12)), true)),
            mode: Some((3840, 2160, 119.88)),
            scale: Some(1.5),
            hdr_on: Some(true),
            vrr_seen: Seen { desktop: Desktop::Kde, kwin: Some(true), setting: Some(Setting::Off), ..drm(true, Some(false)) },
            ..Default::default()
        },
        Monitor {
            connector: "DP-2".into(),
            port: Some("DisplayPort"),
            edid: edid("Example 24B", &|e| (e.native, e.v_range, e.range_only) = (Some((1920, 1200, 59.95)), Some((50, 76)), true)),
            mode: Some((1920, 1200, 59.95)),
            scale: Some(1.0),
            vrr_seen: Seen { desktop: Desktop::Kde, kwin: Some(false), ..drm(false, Some(false)) },
            ..Default::default()
        },
        Monitor {
            connector: "DP-3".into(),
            port: Some("DisplayPort"),
            edid: edid("Example 32U", &|e| (e.native, e.v_range, e.continuous, e.range_only) = (Some((3840, 2160, 144.0)), Some((48, 144)), true, true)),
            mode: Some((3840, 2160, 144.0)),
            vrr_seen: Seen { gpu: Some(Gpu::Amd), desktop: Desktop::Gnome, blind: Some("Cinder couldn't open the graphics device (/dev/dri) to ask the kernel"), ..Default::default() },
            ..Default::default()
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(d: &Diagnosis) -> Vec<Why> {
        d.why.iter().map(|w| w.0).collect()
    }

    /// The demo monitors with one thing changed.
    fn with(i: usize, f: impl FnOnce(&mut Monitor)) -> Monitor {
        let mut m = demo().remove(i);
        f(&mut m);
        m
    }

    #[test]
    fn every_reason_it_is_not_in_use() {
        use Why::*;
        fn edid(m: &mut Monitor) -> &mut Edid {
            m.edid.as_mut().unwrap()
        }
        let cases: Vec<(&str, Monitor, Fps, Verdict, Vec<Why>)> = vec![
            ("engaged on DisplayPort", with(0, |_| ()), Fps::NoSource, Verdict::Active, vec![]),
            ("switched off in the compositor", with(1, |_| ()), Fps::NoSource, Verdict::Off, vec![Off]),
            ("the monitor lists nothing and the driver says no", with(2, |_| ()), Fps::NoSource, Verdict::Unsupported, vec![Display]),
            ("nothing readable", with(3, |_| ()), Fps::NoSource, Verdict::Unverified, vec![Blind]),
            ("KDE automatic with Cinder in front", with(0, |m| (m.vrr_seen.setting, m.vrr_seen.engaged) = (Some(Setting::Auto), Some(false))), Fps::NoSource, Verdict::Idle, vec![KdeAutomatic]),
            ("on, nothing asking for it", with(0, |m| m.vrr_seen.engaged = Some(false)), Fps::NoSource, Verdict::Idle, vec![Waiting]),
            ("the driver offers none on this output", with(0, |m| (m.vrr_seen.offered, m.vrr_seen.capable, m.vrr_seen.kwin, m.vrr_seen.engaged) = (Some(false), None, None, None)), Fps::NoSource, Verdict::Unsupported, vec![Driver]),
            ("Intel on Linux, over HDMI", with(1, |m| m.vrr_seen = Seen { gpu: Some(Gpu::Intel), desktop: Desktop::Kde, source: Source::Drm, offered: Some(false), ..Default::default() }), Fps::NoSource, Verdict::Unsupported, vec![Driver]),
            ("HDMI VRR only, which the driver turned down", with(1, |m| (edid(m).freesync, m.vrr_seen.capable, m.vrr_seen.kwin) = (None, Some(false), Some(false))), Fps::NoSource, Verdict::Unsupported, vec![Off, Link]),
            ("HDMI with neither kind, no driver answer", with(3, |m| (m.port, edid(m).continuous) = (Some("HDMI"), true)), Fps::NoSource, Verdict::Unsupported, vec![Link]),
            ("a DisplayPort range not marked continuous", with(0, |m| (edid(m).continuous, edid(m).freesync, m.vrr_seen.capable, m.vrr_seen.kwin, m.vrr_seen.engaged, m.vrr_seen.setting) = (false, Some((48, 165)), Some(false), Some(false), Some(false), None)), Fps::NoSource, Verdict::Unsupported, vec![Link]),
            ("a mode above the range", with(0, |m| (edid(m).v_range, edid(m).freesync, m.vrr_seen.engaged) = (Some((48, 144)), Some((48, 144)), Some(false))), Fps::NoSource, Verdict::Unsupported, vec![Mode]),
            ("a mode above the range while the desktop asks for it", with(0, |m| (edid(m).v_range, edid(m).freesync) = (Some((48, 144)), Some((48, 144)))), Fps::NoSource, Verdict::Unsupported, vec![Mode]),
            ("a mode below the range", with(0, |m| (m.mode, m.vrr_seen.engaged) = (Some((2560, 1440, 30.0)), Some(false))), Fps::NoSource, Verdict::Unsupported, vec![Mode]),
            ("a mode below the range while the desktop asks for it", with(0, |m| m.mode = Some((2560, 1440, 30.0))), Fps::NoSource, Verdict::Unsupported, vec![Mode]),
            ("the desktop asks for it but the driver's vrr_capable reads 0", with(0, |m| m.vrr_seen.capable = Some(false)), Fps::NoSource, Verdict::Unsupported, vec![Link]),
            ("the desktop asks for it on an output without vrr_capable", with(0, |m| (m.vrr_seen.offered, m.vrr_seen.capable) = (Some(false), None)), Fps::NoSource, Verdict::Unsupported, vec![Driver]),
            ("the desktop asks for it and the mode in use isn't known", with(0, |m| m.mode = None), Fps::NoSource, Verdict::Active, vec![]),
            ("NVIDIA: not with these display settings", with(0, |m| m.vrr_seen = Seen { gpu: Some(Gpu::Nvidia), source: Source::Nvidia, desktop: Desktop::Windows, capable: Some(true), monitor: Some(true), module: Some(false), mode_ok: Some(false), setting: Some(Setting::On), engaged: Some(false), ..Default::default() }), Fps::Off, Verdict::Unsupported, vec![Mode]),
            ("NVIDIA: the monitor can, but it isn't possible now and the driver doesn't say why", with(0, |m| { m.vrr_seen = Seen { gpu: Some(Gpu::Nvidia), desktop: Desktop::Windows, ..Default::default() }; m.vrr_seen.nvidia(Ok(crate::nvapi::Vrr::default()), Some(crate::nvapi::Caps { vrr: true, true_gsync: false, now: true })) }), Fps::Off, Verdict::Idle, vec![Link]),
            ("NVIDIA: not possible now, and the driver didn't say whether the monitor can", with(2, |m| { m.vrr_seen = Seen { gpu: Some(Gpu::Nvidia), desktop: Desktop::Windows, ..Default::default() }; m.vrr_seen.nvidia(Ok(crate::nvapi::Vrr::default()), None) }), Fps::Off, Verdict::Idle, vec![Link]),
            ("NVIDIA: the driver says the monitor can't", with(2, |m| { m.vrr_seen = Seen { gpu: Some(Gpu::Nvidia), desktop: Desktop::Windows, ..Default::default() }; m.vrr_seen.nvidia(Ok(crate::nvapi::Vrr::default()), Some(crate::nvapi::Caps::default())) }), Fps::Off, Verdict::Unsupported, vec![Display]),
            ("AMD on Windows: on, but no engaged state exists", with(0, |m| { m.vrr_seen = Seen { gpu: Some(Gpu::Amd), desktop: Desktop::Windows, ..Default::default() }; m.vrr_seen.amd(Some(true), Some(true)) }), Fps::Off, Verdict::Unverified, vec![Blind]),
            ("Intel on Windows: EDID only", with(0, |m| m.vrr_seen = Seen { gpu: Some(Gpu::Intel), desktop: Desktop::Windows, blind: Some("Cinder reads only the monitor's EDID for Intel graphics"), ..Default::default() }), Fps::Off, Verdict::Unverified, vec![Blind]),
            ("X11: engaged state readable, setting not", with(0, |m| (m.vrr_seen.desktop, m.vrr_seen.kwin, m.vrr_seen.setting, m.vrr_seen.engaged) = (Desktop::X11, None, None, Some(false))), Fps::NoSource, Verdict::Idle, vec![Waiting]),
            ("frame rate above the range, not engaged", with(0, |m| m.vrr_seen.engaged = Some(false)), Fps::Rate(240.0, "game.exe".into()), Verdict::Idle, vec![Outside, Waiting]),
            ("frame rate above the range while engaged", with(0, |_| ()), Fps::Rate(240.0, "game.exe".into()), Verdict::Active, vec![Outside]),
            ("frame rate inside the range but above the mode's rate", with(0, |m| m.mode = Some((2560, 1440, 60.0))), Fps::Rate(100.0, "game.exe".into()), Verdict::Active, vec![Outside]),
            ("frame rate below a range the mode makes too narrow for LFC", with(0, |m| m.mode = Some((2560, 1440, 60.0))), Fps::Rate(40.0, "game.exe".into()), Verdict::Active, vec![Outside]),
            ("frame rate below a range too narrow for LFC", with(0, |m| (edid(m).v_range, edid(m).freesync) = (Some((100, 165)), Some((100, 165)))), Fps::Rate(60.0, "game.exe".into()), Verdict::Active, vec![Outside]),
            ("frame rate below a wide range: LFC's job, not a reason", with(0, |_| ()), Fps::Rate(40.0, "game.exe".into()), Verdict::Active, vec![]),
            ("no EDID and no driver answer", with(3, |m| m.edid = None), Fps::NoSource, Verdict::Unverified, vec![Blind]),
            ("a DisplayPort range not marked continuous, no driver answer", with(3, |m| edid(m).continuous = false), Fps::NoSource, Verdict::Unverified, vec![Blind]),
            ("the same range over HDMI, where the EDID is the whole answer", with(3, |m| (m.port, edid(m).continuous) = (Some("HDMI"), false)), Fps::NoSource, Verdict::Unsupported, vec![Display]),
            ("a range too narrow for any driver, no driver answer", with(3, |m| (edid(m).continuous, edid(m).v_range) = (false, Some((56, 61)))), Fps::NoSource, Verdict::Unsupported, vec![Display]),
        ];
        for (what, m, fps, verdict, reasons) in cases {
            let d = diagnose(&m, &fps);
            assert_eq!((d.verdict, kinds(&d)), (verdict, reasons), "{what}: {:#?}", d.why);
            // every line has its words, and a reason is a full sentence
            for s in [&d.gpu, &d.display, &d.link, &d.setting, &d.now, &d.lfc] {
                assert!(!s.label.is_empty() && s.why.ends_with('.'), "{what}: {s:?}");
            }
            assert!(d.why.iter().all(|w| w.1.ends_with('.')) && d.fps_line.ends_with('.'), "{what}");
        }
    }

    /// Low framerate compensation is said to be likely at work now.
    fn inferred(d: &Diagnosis) -> bool {
        d.lfc.why.contains("Likely at work now")
    }

    /// Support, a setting, an EDID range and a frame rate are never enough: only an observed state says "active".
    #[test]
    fn capability_alone_never_reads_as_active() {
        let mut seen = Vec::new();
        for i in 0..4 {
            for engaged in [None, Some(false)] {
                for setting in [None, Some(Setting::On), Some(Setting::Auto)] {
                    for (capable, monitor, kwin) in [(Some(true), Some(true), Some(true)), (None, None, Some(true)), (Some(true), None, None)] {
                        let m = with(i, |m| (m.vrr_seen.engaged, m.vrr_seen.setting, m.vrr_seen.capable, m.vrr_seen.monitor, m.vrr_seen.kwin) = (engaged, setting, capable, monitor, kwin));
                        let d = diagnose(&m, &Fps::Rate(90.0, "game.exe".into()));
                        assert_ne!(d.verdict, Verdict::Active, "{m:?}");
                        assert_ne!(d.now.state, State::Yes, "{m:?}");
                        assert!(!inferred(&d));
                        seen.push(d.verdict);
                    }
                }
            }
        }
        assert!(seen.contains(&Verdict::Idle) && seen.contains(&Verdict::Unverified));
        // and the one thing that does
        let d = diagnose(&with(3, |m| m.vrr_seen.engaged = Some(true)), &Fps::NoSource);
        assert_eq!((d.verdict, d.now.state, d.setting.label.as_str()), (Verdict::Active, State::Yes, "On"));
    }

    #[test]
    fn the_three_steps_stay_apart() {
        // capable and on in KDE, but the compositor isn't requesting it
        let d = diagnose(&with(0, |m| m.vrr_seen.engaged = Some(false)), &Fps::NoSource);
        assert_eq!((d.gpu.state, d.display.state, d.link.state, d.setting.state, d.now.state), (State::Yes, State::Yes, State::Yes, State::Yes, State::No));
        assert!(d.now.why.contains("VRR_ENABLED reads 0"), "{}", d.now.why);
        // capable in KWin's eyes but no policy sent: support stays yes, the setting stays unknown
        let d = diagnose(&with(0, |m| (m.vrr_seen.setting, m.vrr_seen.engaged, m.vrr_seen.source, m.vrr_seen.offered, m.vrr_seen.capable) = (None, None, Source::None, None, None)), &Fps::NoSource);
        assert_eq!((d.gpu.state, d.link.state, d.setting.state, d.now.state, d.verdict), (State::Yes, State::Yes, State::Unknown, State::Unknown, Verdict::Unverified));
        assert!(d.setting.why.contains("didn't send its setting"), "{}", d.setting.why);
        assert_eq!(d.now.label, "Can't be verified");
        // an engaged state is worded as what it is
        let d = diagnose(&with(0, |_| ()), &Fps::NoSource);
        assert!(d.now.why.contains("request to the driver"), "{}", d.now.why);
        // the desktop's request on a mode the driver can't vary: said as a request, never as in use
        for fps in [Fps::NoSource, Fps::Rate(20.0, "game.exe".into())] {
            let d = diagnose(&with(0, |m| (m.mode, m.vrr_seen.setting) = (Some((2560, 1440, 30.0)), None)), &fps);
            assert_eq!((d.verdict, d.now.state, d.link.state, d.setting.label.as_str(), inferred(&d)), (Verdict::Unsupported, State::No, State::No, "On", false));
            assert!(d.now.why.contains("desktop is asking") && d.setting.why.contains("desktop is asking") && !d.setting.why.contains("engaged"), "{d:#?}");
        }
        let mut nv = Seen { gpu: Some(Gpu::Nvidia), desktop: Desktop::Windows, windows_setting: Some(false), ..Default::default() };
        nv.nvidia(Ok(crate::nvapi::Vrr { possible: true, requested: true, enabled: true, in_vrr_mode: true }), Some(crate::nvapi::Caps { vrr: true, true_gsync: true, now: true }));
        let d = diagnose(&with(0, |m| m.vrr_seen = nv), &Fps::Off);
        assert_eq!((d.verdict, d.tech, d.setting.label.as_str()), (Verdict::Active, Some("NVIDIA G-SYNC"), "On"));
        assert!(d.now.why.contains("driver's state") && d.windows.as_deref().is_some_and(|w| w.contains("is off")), "{d:#?}");
    }

    #[test]
    fn ranges_and_their_sources() {
        let e = |f: &dyn Fn(&mut Edid)| {
            let mut e = Edid::default();
            f(&mut e);
            e
        };
        let got = |e: &Edid, port, refresh| range(e, port, refresh).map(|r| (r.lo, r.hi, r.source.contains("FreeSync"), r.source.contains("HDMI VRR")));
        let both = e(&|e| (e.freesync, e.hdmi_vrr, e.v_range, e.continuous, e.range_only, e.adaptive_sync) = (Some((48, 120)), Some((40, 0)), Some((50, 144)), true, true, Some((45, 240))));
        assert_eq!(got(&both, Some("HDMI"), Some(120.0)), Some((48.0, 120.0, true, false)));
        assert_eq!(got(&both, Some("DisplayPort"), None), Some((50.0, 144.0, false, false)));
        assert_eq!(got(&both, None, None), Some((48.0, 120.0, true, false)));
        // HDMI VRR with no stated top goes up to the mode's rate, and needs one
        let hdmi = e(&|e| e.hdmi_vrr = Some((40, 0)));
        assert_eq!(got(&hdmi, Some("HDMI"), Some(119.88)), Some((40.0, 119.88, false, true)));
        assert_eq!(got(&hdmi, Some("HDMI"), None), None);
        assert_eq!(got(&hdmi, Some("DisplayPort"), Some(120.0)), None, "an HDMI range says nothing about DisplayPort");
        // a range not marked continuous isn't a variable refresh range; the DisplayID block is
        let plain = e(&|e| (e.v_range, e.range_only) = (Some((48, 75)), true));
        assert_eq!(got(&plain, Some("DisplayPort"), None), None);
        let sync = e(&|e| e.adaptive_sync = Some((48, 240)));
        assert_eq!(got(&sync, Some("Built-in"), None), Some((48.0, 240.0, false, false)));
        assert_eq!((hdmi_vrr_ok(&hdmi), hdmi_vrr_ok(&e(&|e| e.hdmi_vrr = Some((50, 120)))), hdmi_vrr_ok(&e(&|e| e.hdmi_vrr = Some((40, 60))))), (true, false, false));
    }

    /// amdgpu up to Linux 6.12 takes a DisplayPort range that isn't marked continuous, so it's the one in use there.
    #[test]
    fn a_plain_range_counts_once_the_driver_took_it() {
        let plain = |m: &mut Monitor| {
            let e = m.edid.as_mut().unwrap();
            (e.continuous, e.freesync) = (false, None);
        };
        let d = diagnose(&with(0, plain), &Fps::NoSource);
        let r = d.range.expect("the range the driver took");
        assert_eq!((r.lo, r.hi, r.source.contains("continuous"), d.lfc.state), (48.0, 165.0, false, State::Yes));
        // not when the driver turned it down or is another maker's, and a FreeSync block still comes first
        let changes: [fn(&mut Monitor); 3] = [|m| m.vrr_seen.capable = Some(false), |m| m.vrr_seen.gpu = Some(Gpu::Intel), |m| m.edid.as_mut().unwrap().range_only = false];
        for change in changes {
            assert_eq!(diagnose(&with(0, |m| { plain(m); change(m) }), &Fps::NoSource).range, None);
        }
        let d = diagnose(&with(0, |m| m.edid.as_mut().unwrap().continuous = false), &Fps::NoSource);
        assert!(d.range.is_some_and(|r| r.source.contains("FreeSync")));
    }

    /// A monitor never refreshes faster than its mode: a 165 Hz one left at 60 Hz has a range of 48 to 60.
    #[test]
    fn the_mode_caps_the_range() {
        let at = |hz: f64, fps: f32| diagnose(&with(0, |m| m.mode = Some((2560, 1440, hz))), &Fps::Rate(fps, "game.exe".into()));
        let d = at(60.0, 100.0);
        assert_eq!((d.place, d.lfc.state, d.lfc.label.as_str()), (Some(Place::Above), State::No, "Not at this refresh rate"));
        assert!(d.fps_line.starts_with("100 FPS, above the 60 Hz the monitor is set to") && d.why[0].1.contains("higher refresh rate"), "{d:#?}");
        assert!(d.lfc.why.contains("at this refresh rate (60 Hz)") && d.lfc.why.contains("96 Hz or more"), "{}", d.lfc.why);
        assert_eq!((at(60.0, 55.0).place, at(60.0, 40.0).place, inferred(&at(60.0, 40.0))), (Some(Place::Inside), Some(Place::Below), false));
        // fast enough for low framerate compensation, though not the range's top
        let d = at(120.0, 40.0);
        assert_eq!((d.lfc.state, inferred(&d), at(120.0, 130.0).place), (State::Yes, true, Some(Place::Above)));
        // a mode just short of the range's top is no reason to pick a faster one
        let d = at(164.5, 240.0);
        assert!(d.fps_line.starts_with("240 FPS, above the range's 165 Hz") && !d.why[0].1.contains("higher refresh rate"), "{d:#?}");
        let d = at(120.0, 40.0);
        // the range itself is what it was
        assert_eq!(d.range.map(|r| (r.lo, r.hi)), Some((48.0, 165.0)));
    }

    #[test]
    fn low_framerate_compensation() {
        // 48–165: allowed; active only as an inference, and only when engaged with a frame rate under the range
        let d = diagnose(&with(0, |_| ()), &Fps::Rate(40.0, "game.exe".into()));
        assert_eq!((d.lfc.state, inferred(&d), d.place), (State::Yes, true, Some(Place::Below)));
        assert!(d.lfc.why.contains("inference") && d.lfc.why.contains("AMD's driver"), "{}", d.lfc.why);
        let d = diagnose(&with(0, |m| m.vrr_seen.engaged = Some(false)), &Fps::Rate(40.0, "game.exe".into()));
        assert!(!inferred(&d) && d.lfc.why.contains("can't be detected"), "{}", d.lfc.why);
        let d = diagnose(&with(0, |_| ()), &Fps::NoSource);
        assert!(!inferred(&d) && d.lfc.why.contains("can't be detected"));
        // exactly twice is enough; one Hz short isn't; no range, no answer
        let ranged = |lo: u16, hi: u16, rate: f64| with(0, move |m| (m.edid.as_mut().unwrap().v_range, m.edid.as_mut().unwrap().freesync, m.mode) = (Some((lo, hi)), None, Some((2560, 1440, rate))));
        assert_eq!(diagnose(&ranged(60, 120, 119.98), &Fps::NoSource).lfc.state, State::Yes, "a hair under twice, as the driver rounds it");
        let d = diagnose(&ranged(60, 119, 119.98), &Fps::Rate(50.0, "game.exe".into()));
        assert_eq!((d.lfc.state, inferred(&d)), (State::No, false));
        // the driver rounds for a range of exactly 2:1 only: in a wider one the same hair turns it off
        for (lo, hi, rate) in [(30, 144, 59.951), (60, 144, 119.98), (60, 165, 119.998)] {
            let d = diagnose(&ranged(lo, hi, rate), &Fps::Rate(lo as f32 - 5.0, "game.exe".into()));
            assert_eq!((d.lfc.state, d.lfc.label.as_str(), inferred(&d)), (State::No, "Not at this refresh rate", false), "{lo}-{hi} at {rate}");
            assert!(d.lfc.why.contains(&format!("({rate} Hz) is less than twice the bottom ({lo} Hz)")) && d.why.iter().any(|w| w.1.contains("too narrow")), "{d:#?}");
        }
        assert_eq!(diagnose(&ranged(30, 144, 60.0), &Fps::NoSource).lfc.state, State::Yes);
        assert_eq!(diagnose(&with(2, |_| ()), &Fps::NoSource).lfc.state, State::Unknown);
    }

    #[test]
    fn frame_rate_lines() {
        let m = with(0, |_| ());
        let place = |f: f32| diagnose(&m, &Fps::Rate(f, "game.exe".into())).place;
        assert_eq!([47.0, 48.0, 120.0, 165.9, 167.5].map(place), [Some(Place::Below), Some(Place::Inside), Some(Place::Inside), Some(Place::Inside), Some(Place::Above)]);
        let d = diagnose(&m, &Fps::Rate(87.4, "game.exe".into()));
        assert!(d.fps_line.starts_with("87 FPS, inside the 48–165 Hz range") && d.fps_line.contains("game.exe"), "{}", d.fps_line);
        assert_eq!((d.fps, d.refresh), (Some(87.4), Some(165.0)));
        // no rate: the line says why, and how to get one
        for (fps, word) in [(Fps::NoSource, "Sessions tab"), (Fps::stopped(0), "Game overlay page"), (Fps::Off, "during a game session"), (Fps::stopped(5), "Allow FPS… on the Game overlay page once, then signing out of Windows and back in"), (Fps::stopped(1450), "refused to count frames (code 1450)"), (Fps::Quiet, "drawing")] {
            let d = diagnose(&m, &fps);
            assert!(d.fps.is_none() && d.place.is_none() && d.fps_line.contains(word), "{}", d.fps_line);
        }
        // a rate without a range has nothing to be compared with
        let d = diagnose(&with(2, |_| ()), &Fps::Rate(60.0, "game.exe".into()));
        assert!(d.place.is_none() && d.fps_line.contains("no range"), "{}", d.fps_line);
        // Intel's driver has no variable refresh over HDMI: said as that, with what does work
        let d = diagnose(&with(1, |m| m.vrr_seen = Seen { gpu: Some(Gpu::Intel), source: Source::Drm, offered: Some(false), ..Default::default() }), &Fps::NoSource);
        assert!(d.why.iter().any(|w| w.0 == Why::Driver && w.1.contains("DisplayPort only")), "{:#?}", d.why);
    }

    #[test]
    fn what_it_is_called() {
        let name = |i: usize, f: &dyn Fn(&mut Monitor)| diagnose(&with(i, f), &Fps::NoSource).tech;
        assert_eq!(name(0, &|_| ()), Some("AMD FreeSync"));
        assert_eq!(name(1, &|m| m.edid.as_mut().unwrap().freesync = None), Some("HDMI VRR"));
        assert_eq!(name(2, &|_| ()), None);
        assert_eq!(name(3, &|m| m.vrr_seen.gpu = Some(Gpu::Intel)), Some("DisplayPort Adaptive-Sync"));
        assert_eq!(name(0, &|m| (m.vrr_seen.gpu, m.vrr_seen.module) = (Some(Gpu::Nvidia), Some(false))), Some("G-SYNC Compatible"));
        assert_eq!(name(0, &|m| m.vrr_seen.gpu = Some(Gpu::Nvidia)), Some("G-SYNC or G-SYNC Compatible"));
        assert_eq!(name(1, &|m| m.vrr_seen.gpu = None), Some("AMD FreeSync over HDMI"));
        // a G-SYNC module the EDID doesn't list still counts as the monitor supporting it
        let d = diagnose(&with(2, |m| (m.vrr_seen.gpu, m.vrr_seen.capable, m.vrr_seen.kwin) = (Some(Gpu::Nvidia), Some(true), None)), &Fps::NoSource);
        assert_eq!((d.display.state, d.tech), (State::Yes, Some("G-SYNC or G-SYNC Compatible")));
        assert!(d.display.why.contains("G-SYNC module"), "{}", d.display.why);
    }

    #[test]
    fn what_the_drivers_say_becomes_facts() {
        use crate::nvapi::{Caps, Vrr};
        let nv = |vrr, caps| {
            let mut s = Seen::default();
            s.nvidia(vrr, caps);
            s
        };
        // a G-SYNC Compatible monitor, requested and idle
        let s = nv(Ok(Vrr { possible: true, requested: true, enabled: false, in_vrr_mode: false }), Some(Caps { vrr: true, true_gsync: false, now: true }));
        assert_eq!((s.source, s.capable, s.monitor, s.module, s.mode_ok, s.setting, s.engaged), (Source::Nvidia, Some(true), Some(true), Some(false), Some(true), Some(Setting::On), Some(false)));
        // not possible: "requested" says nothing, and a module flag without support is ignored
        let s = nv(Ok(Vrr::default()), Some(Caps { vrr: false, true_gsync: true, now: false }));
        assert_eq!((s.capable, s.module, s.setting, s.engaged), (Some(false), None, None, Some(false)));
        // without the state (an old driver, or a call that failed) there's the monitor's capabilities only: no
        // setting, no state, and the reason is the one the call gave
        let s = nv(Err("an old driver"), Some(Caps { vrr: true, true_gsync: true, now: true }));
        assert_eq!((s.capable, s.setting, s.engaged, s.blind), (Some(true), None, None, Some("an old driver")));
        let s = nv(Err("the call failed"), None);
        assert_eq!((s.source, s.capable, s.blind), (Source::None, None, Some("the call failed")));
        // the state without the capabilities: "not possible" stays an unknown for the monitor and the connection
        let d = diagnose(&with(2, |m| { m.vrr_seen = Seen { gpu: Some(Gpu::Nvidia), desktop: Desktop::Windows, ..Default::default() }; m.vrr_seen.nvidia(Ok(Vrr::default()), None) }), &Fps::Off);
        assert_eq!((d.display.state, d.link.state), (State::Unknown, State::Unknown));
        assert!(d.display.why.contains("didn't say whether the monitor") && d.link.why.contains("or whether the monitor supports it"), "{d:#?}");

        let amd = |supported, enabled| {
            let mut s = Seen::default();
            s.amd(supported, enabled);
            s
        };
        assert_eq!((amd(Some(true), Some(false)).setting, amd(Some(true), Some(true)).setting, amd(Some(true), None).setting), (Some(Setting::Off), Some(Setting::On), None));
        let s = amd(Some(false), Some(true));
        assert_eq!((s.source, s.capable, s.setting, s.engaged), (Source::Amd, Some(false), None, None));
        assert_eq!(amd(None, Some(true)).source, Source::None);
        // a monitor AMD's driver gives no setting for: said as that, not with the reason the engaged state is missing
        for s in [amd(Some(false), Some(true)), amd(Some(true), None)] {
            let d = diagnose(&with(0, |m| m.vrr_seen = Seen { gpu: Some(Gpu::Amd), desktop: Desktop::Windows, ..s }), &Fps::Off);
            assert_eq!((d.setting.state, d.setting.why.as_str()), (State::Unknown, "AMD's driver gives no FreeSync setting for this monitor."));
        }
    }

    #[test]
    fn small_parsers() {
        let paths = [(r"\\?\PCI#VEN_10DE&DEV_2684&SUBSYS_00000000&REV_A1#4&0&0019#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}", Some(Gpu::Nvidia)), (r"\\?\pci#ven_1002&dev_744c#x#{guid}", Some(Gpu::Amd)), (r"\\?\PCI#VEN_8086&DEV_A780", Some(Gpu::Intel)), (r"\\?\PCI#VEN_1414&DEV_008C", None), (r"\\?\ROOT#BasicDisplay#0000", None), ("VEN_", None), ("VEN_10D", None), ("", None)];
        for (path, gpu) in paths {
            assert_eq!(gpu_from_path(path), gpu, "{path}");
        }
        let settings = [("VRROptimizeEnable=0;SwapEffectUpgradeEnable=1;", Some(false)), ("SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;", Some(true)), (" VRROptimizeEnable = 1 ", None), ("VRROptimizeEnable=1", Some(true)), ("SwapEffectUpgradeEnable=1;", None), ("VRROptimizeEnable=2;", None), ("VRROptimizeEnable=;", None), ("XVRROptimizeEnable=1;", None), ("", None)];
        for (s, on) in settings {
            assert_eq!(windows_setting(s), on, "{s:?}");
        }
        let desktops = [(("wayland", "KDE"), Desktop::Kde), (("x11", "KDE"), Desktop::X11), (("wayland", "ubuntu:GNOME"), Desktop::Gnome), (("wayland", "gamescope"), Desktop::Gamescope), (("wayland", "sway"), Desktop::Unknown), (("", ""), Desktop::Unknown)];
        for ((session, current), d) in desktops {
            assert_eq!(desktop(session, current), d, "{session} {current}");
        }
        assert_eq!((Gpu::from_pci(0x1002), Gpu::from_pci(0x1af4)), (Some(Gpu::Amd), None));
    }

    #[test]
    fn amd_entries_are_matched_by_name() {
        let e = |name: &str, on: bool| (name.to_string(), Some(true), Some(on));
        let list = [e("Example 27Q", true), e("Example TV", false)];
        assert_eq!(amd_entry("example 27q ", false, &list), Some((Some(true), Some(true))));
        assert_eq!(amd_entry("Other", false, &list), None);
        // two of one model: fine while they agree, unknown when they don't
        assert_eq!(amd_entry("Example TV", false, &[e("Example TV", false), e("Example TV", false)]), Some((Some(true), Some(false))));
        assert_eq!(amd_entry("Example TV", false, &[e("Example TV", false), e("Example TV", true)]), None);
        // one monitor and one entry belong together whatever the driver calls it
        assert_eq!(amd_entry("Other", true, &list[..1]), Some((Some(true), Some(true))));
        assert_eq!((amd_entry("Other", true, &list), amd_entry("Other", true, &[])), (None, None));
    }
}
