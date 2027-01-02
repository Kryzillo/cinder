//! Tuning: the GPU (power, clocks, voltage, profile, fan curve, presets; NVIDIA's power, clock offsets and fan curve
//! in beta), the CPU (its tab is in `cputune`) and the case fans (motherboard, fixed, or a curve on CPU or GPU
//! temperature), plus the tune guard. Everything lands in one settings file that the root helper applies; on Windows
//! the app applies it itself.

use crate::app::App;
use crate::sampler::{Reading, Shared, m};
use crate::settings::{self, Preset};
use crate::theme::*;
use crate::tune::{self, Cfg, FanRule, NvState, Src, State};
use crate::widgets::*;
use egui::epaint::{Mesh, PathStroke};
use egui::{Align, Align2, CursorIcon, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use serde_json::{Value, json};

/// The editable tune. `None` = stock (the key is left out of tune.json).
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Tune {
    pub power_w: Option<i64>,
    pub sclk_max: Option<i64>,
    /// Windows (ADLX) only.
    pub sclk_min: Option<i64>,
    pub mclk_max: Option<i64>,
    pub voltage_offset_mv: Option<i64>,
    pub profile: Option<i64>,
    pub zero_rpm: Option<bool>,
    pub fan_min_pwm: Option<i64>,
    pub fan_curve: Option<Vec<[i64; 2]>>,
    /// NVIDIA (beta): watts, MHz, and a curve on its temperature (None = the card's own fan control).
    pub nv_power_w: Option<i64>,
    pub nv_core_offset: Option<i64>,
    pub nv_mem_offset: Option<i64>,
    pub nv_fan_curve: Option<Vec<[i64; 2]>>,
    pub cpu_pl1_w: Option<i64>,
    pub cpu_pl2_w: Option<i64>,
    /// Max clock of the P-cores (or of every core on a non-hybrid CPU), MHz.
    pub cpu_p_max: Option<i64>,
    pub cpu_e_max: Option<i64>,
    pub cpu_turbo: Option<bool>,
    pub cpu_epp: Option<String>,
    /// Case-fan headers not listed stay on the motherboard's curve.
    pub fans: tune::FanRules,
    pub guard: Option<bool>,
}

const FAN_CURVE_DEFAULT: [[i64; 2]; 5] = [[30, 30], [45, 40], [60, 60], [70, 85], [80, 100]];

/// Shown with NVIDIA tuning, in Settings and on this page.
pub const NV_WARNING: &str = "New and barely tested. It may have bugs, and a bad setting can crash or freeze your PC. Start with small changes.";

impl Tune {
    pub fn from_cfg(c: &Cfg) -> Self {
        let i = |k: &str| c.get(k).and_then(tune::int_of);
        let curve = c.get("fan_curve").and_then(Value::as_array).and_then(|a| {
            a.iter().map(|p| {
                let p = p.as_array()?;
                Some([tune::int_of(p.first()?)?, tune::int_of(p.get(1)?)?])
            }).collect::<Option<Vec<_>>>()
        });
        Tune {
            power_w: i("power_w"),
            sclk_max: i("sclk_max"),
            sclk_min: i("sclk_min"),
            mclk_max: i("mclk_max"),
            voltage_offset_mv: i("voltage_offset_mv"),
            profile: i("profile"),
            zero_rpm: c.get("zero_rpm").and_then(|v| v.as_bool().or(tune::int_of(v).map(|n| n != 0))),
            fan_min_pwm: i("fan_min_pwm"),
            fan_curve: curve,
            nv_power_w: i("nv_power_w"),
            nv_core_offset: i("nv_core_offset_mhz"),
            nv_mem_offset: i("nv_mem_offset_mhz"),
            nv_fan_curve: c.get("nv_fan_curve").and_then(tune::curve_points),
            cpu_pl1_w: i("cpu_pl1_w"),
            cpu_pl2_w: i("cpu_pl2_w"),
            cpu_p_max: i("cpu_p_max_mhz"),
            cpu_e_max: i("cpu_e_max_mhz"),
            cpu_turbo: c.get("cpu_turbo").and_then(Value::as_bool),
            cpu_epp: c.get("cpu_epp").and_then(Value::as_str).map(String::from),
            fans: tune::fan_rules(c, &mut Vec::new()),
            guard: c.get("guard").and_then(Value::as_bool),
        }
    }

    /// Write into `base`, keeping keys this version doesn't know about.
    pub fn to_cfg(&self, base: &Cfg) -> Cfg {
        let mut c = base.clone();
        let mut set = |k: &str, v: Option<Value>| match v {
            Some(v) => {
                c.insert(k.to_string(), v);
            }
            None => {
                c.remove(k);
            }
        };
        set("power_w", self.power_w.map(Value::from));
        set("sclk_max", self.sclk_max.map(Value::from));
        set("sclk_min", self.sclk_min.map(Value::from));
        set("mclk_max", self.mclk_max.map(Value::from));
        set("voltage_offset_mv", self.voltage_offset_mv.map(Value::from));
        set("profile", self.profile.map(Value::from));
        set("zero_rpm", self.zero_rpm.map(Value::from));
        set("fan_min_pwm", self.fan_min_pwm.map(Value::from));
        set("fan_curve", self.fan_curve.as_ref().map(|c| json!(c)));
        set("nv_power_w", self.nv_power_w.map(Value::from));
        set("nv_core_offset_mhz", self.nv_core_offset.map(Value::from));
        set("nv_mem_offset_mhz", self.nv_mem_offset.map(Value::from));
        set("nv_fan_curve", self.nv_fan_curve.as_ref().map(|c| json!(c)));
        set("cpu_pl1_w", self.cpu_pl1_w.map(Value::from));
        set("cpu_pl2_w", self.cpu_pl2_w.map(Value::from));
        set("cpu_p_max_mhz", self.cpu_p_max.map(Value::from));
        set("cpu_e_max_mhz", self.cpu_e_max.map(Value::from));
        set("cpu_turbo", self.cpu_turbo.map(Value::from));
        set("cpu_epp", self.cpu_epp.clone().map(Value::from));
        let fans: serde_json::Map<String, Value> = self.fans.iter().map(|(n, r)| (n.to_string(), r.to_value())).collect();
        set("case_fans", (!fans.is_empty()).then_some(Value::Object(fans)));
        set("case_fan_header", None); // the old single-fan boost, now part of case_fans
        set("case_fan_above_c", None);
        set("guard", self.guard.map(Value::from));
        c
    }

    fn gpu_only(&self, makers: [bool; 2]) -> Cfg {
        gpu_part(self.to_cfg(&Cfg::new()), makers)
    }

    /// Names of the settings that differ from `other`, for the unsaved-changes bar.
    fn changes(&self, other: &Tune) -> Vec<&'static str> {
        let mut out = Vec::new();
        let mut diff = |changed: bool, name| {
            if changed {
                out.push(name);
            }
        };
        diff(self.power_w != other.power_w || self.nv_power_w != other.nv_power_w, "GPU power limit");
        diff(self.sclk_max != other.sclk_max || self.sclk_min != other.sclk_min || self.nv_core_offset != other.nv_core_offset, "core clock");
        diff(self.mclk_max != other.mclk_max || self.nv_mem_offset != other.nv_mem_offset, "memory clock");
        diff(self.voltage_offset_mv != other.voltage_offset_mv, "voltage");
        diff(self.profile != other.profile, "power profile");
        diff(self.zero_rpm != other.zero_rpm, "zero RPM");
        diff(self.fan_min_pwm != other.fan_min_pwm, "minimum fan speed");
        diff(self.fan_curve != other.fan_curve || self.nv_fan_curve != other.nv_fan_curve, "GPU fan curve");
        diff(self.cpu_pl1_w != other.cpu_pl1_w || self.cpu_pl2_w != other.cpu_pl2_w, "CPU power limits");
        diff(self.cpu_p_max != other.cpu_p_max || self.cpu_e_max != other.cpu_e_max, "CPU clocks");
        diff(self.cpu_turbo != other.cpu_turbo, "turbo");
        diff(self.cpu_epp != other.cpu_epp, "energy preference");
        diff(self.fans != other.fans, "case fans");
        diff(self.guard != other.guard, "tune guard");
        out
    }

    fn stock_gpu(&self, makers: [bool; 2]) -> Tune {
        self.with_gpu(&Tune::default(), makers)
    }

    pub(super) fn stock_cpu(&self) -> Tune {
        self.with_cpu(&Tune::default())
    }

    /// The processor's settings alone: what a saved profile holds.
    pub(super) fn cpu_only(&self) -> Cfg {
        tune::cpu_only(&self.to_cfg(&Cfg::new()))
    }

    /// This tune with `c`'s processor settings (a profile only holds those).
    pub(super) fn with_cpu(&self, c: &Tune) -> Tune {
        Tune { cpu_pl1_w: c.cpu_pl1_w, cpu_pl2_w: c.cpu_pl2_w, cpu_p_max: c.cpu_p_max, cpu_e_max: c.cpu_e_max, cpu_turbo: c.cpu_turbo, cpu_epp: c.cpu_epp.clone(), ..self.clone() }
    }

    /// This tune with `g`'s GPU settings (a preset only holds those) for the cards of `makers`.
    fn with_gpu(&self, g: &Tune, [amd, nv]: [bool; 2]) -> Tune {
        let (a, n) = (if amd { g } else { self }, if nv { g } else { self });
        Tune {
            power_w: a.power_w,
            sclk_max: a.sclk_max,
            sclk_min: a.sclk_min,
            mclk_max: a.mclk_max,
            voltage_offset_mv: a.voltage_offset_mv,
            profile: a.profile,
            zero_rpm: a.zero_rpm,
            fan_min_pwm: a.fan_min_pwm,
            fan_curve: a.fan_curve.clone(),
            nv_power_w: n.nv_power_w,
            nv_core_offset: n.nv_core_offset,
            nv_mem_offset: n.nv_mem_offset,
            nv_fan_curve: n.nv_fan_curve.clone(),
            ..self.clone()
        }
    }
}

#[derive(Default)]
pub struct TuneUi {
    pub draft: Option<Tune>,
    pub base: Option<Tune>,
    /// 0 Graphics, 1 Processor, 2 Case fans.
    pub tab: usize,
    pub preset_name: String,
    pub naming: bool,
    pub drift_since: Option<f64>,
    /// The fan whose name is being edited (its key in `Settings::fan_names`), and the text so far.
    pub renaming: Option<(String, String)>,
    /// (curve editor, point) being dragged: editor 0 is the GPU fan, n is case-fan header n.
    drag: Option<(u8, usize)>,
    /// The Processor tab's before/after comparison.
    pub cpu: super::cputune::CpuUi,
}

impl TuneUi {
    /// Another graphics card is to be shown: what was set for this one and not applied mustn't be offered for that one.
    pub fn drop_gpu_edits(&mut self) {
        if let (Some(draft), Some(base)) = (&mut self.draft, &self.base) {
            *draft = draft.with_gpu(base, [true; 2]);
        }
    }
}

pub use super::cputune::cpu_label;

/// The settings in `c` for the graphics cards of `makers`.
fn gpu_part(mut c: Cfg, [amd, nv]: [bool; 2]) -> Cfg {
    c.retain(|k, _| (amd && tune::GPU_KEYS.contains(&k.as_str())) || (nv && tune::NV_KEYS.contains(&k.as_str())));
    c
}

/// The makers ([AMD, NVIDIA]) whose graphics settings Stock and the presets are about: the shown card's. The other
/// maker's card keeps its tune, unless it's no longer in the PC: nothing else would clear what was saved for it. (Not
/// looked for at the address in the tune: a card can move to another, and a preset never applied has none.)
pub fn makers(data: &Shared) -> [bool; 2] {
    makers_of((data.nv.is_some(), data.tune.is_some()), data.info.gpu_makers.into())
}

/// `nv`, `amd`: whose card can be read. The page is the NVIDIA card's when there is one; with neither, no card is ruled out.
/// (AMD's Windows driver can tune integrated graphics too: they aren't in `amd_here`, but have a tune to keep.)
fn makers_of((nv, amd): (bool, bool), (amd_here, nv_here): (bool, bool)) -> [bool; 2] {
    [!(nv && (amd || amd_here)), nv || !(amd && nv_here)]
}

/// A short name for the graphics part of a tune (of `makers`' cards), for what's filed with it: "Stock", the saved
/// preset it matches (the one the Presets card marks), or "Tuned" for settings that were never saved under a name.
pub fn gpu_label(saved: &Cfg, presets: &[Preset], [amd, nv]: [bool; 2]) -> String {
    let makers = [amd, nv && tune::nv_on(saved)]; // NVIDIA's count only while NVIDIA tuning is on
    let gpu = Tune::from_cfg(saved).gpu_only(makers);
    if gpu.is_empty() {
        return "Stock".into();
    }
    presets.iter().find(|p| gpu_part(p.cfg.clone(), makers) == gpu).map_or_else(|| "Tuned".into(), |p| p.name.clone())
}

/// A fingerprint of a tune's processor settings and one of its graphics settings, to tell two tunes apart that go by
/// one name (unsaved graphics settings are all "Tuned", and a preset can be saved over). Never 0, which stands for
/// "not known". Taken from the settings as Cinder reads them, so a file written another way is the same tune.
pub fn tune_ids(saved: &Cfg) -> [u64; 2] {
    let tune = Tune::from_cfg(saved);
    let mut gpu = tune.gpu_only([true; 2]);
    // NVIDIA's count only while NVIDIA tuning is on
    gpu.retain(|k, _| tune::nv_on(saved) || !tune::NV_KEYS.contains(&k.as_str()));
    [tune.cpu_only(), gpu].map(|part| crate::drivekey::fnv1a(Value::Object(part).to_string().as_bytes()).max(1))
}

fn profile_label(name: &str) -> &str {
    match name {
        "BOOTUP_DEFAULT" => "Default",
        "3D_FULL_SCREEN" => "Games (3D full screen)",
        "POWER_SAVING" => "Power saving",
        "VIDEO" => "Video playback",
        "VR" => "Virtual reality",
        "COMPUTE" => "Compute",
        "WINDOW_3D" => "Windowed 3D",
        other => other,
    }
}

pub(super) fn epp_label(key: Option<&str>) -> &'static str {
    match key {
        None => "Default",
        Some("performance") => "Performance",
        Some("balance_performance") => "Balanced performance",
        Some("balance_power") => "Balanced power saving",
        Some("power") => "Power saver",
        Some(_) => "Other",
    }
}

fn src_label(s: Src) -> &'static str {
    match s {
        Src::Cpu => "CPU temperature",
        Src::Gpu => "GPU temperature",
        Src::Both => "Whichever is hotter",
    }
}

/// "Preset 3": the first number nothing in `list` has, as saving under a name in use replaces what's there.
pub(super) fn free_name<'a>(prefix: &str, taken: impl ExactSizeIterator<Item = &'a String> + Clone) -> String {
    (1..=taken.len() + 1).map(|n| format!("{prefix} {n}")).find(|name| taken.clone().all(|t| t != name)).unwrap_or_default()
}

pub fn header_actions(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let Some(draft) = app.tuning.draft.clone() else { return };
    match app.tuning.tab {
        0 if !gpu_editor(app, data) => {}
        1 if data.cpu.is_none() => {}
        0 => {
            if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Stock settings", Kind::Secondary).on_hover_text("Load the GPU's stock settings into the editor").clicked() {
                app.tuning.draft = Some(draft.stock_gpu(makers(data)));
            }
            if button(ui, Some(icon::BOOKMARK_SIMPLE), "Save as preset", Kind::Ghost).clicked() {
                app.tuning.naming = true;
                app.tuning.preset_name = free_name("Preset", app.settings.presets.iter().map(|p| &p.name));
            }
        }
        1 => {
            if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Stock settings", Kind::Secondary).on_hover_text("Load the CPU's stock settings into the editor").clicked() {
                app.tuning.draft = Some(draft.stock_cpu());
            }
            if button(ui, Some(icon::BOOKMARK_SIMPLE), "Save as profile", Kind::Ghost).clicked() {
                app.tuning.naming = true;
                app.tuning.preset_name = free_name("Profile", app.settings.cpu_presets.iter().map(|p| &p.name));
            }
        }
        _ => {
            if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "All on motherboard", Kind::Secondary).on_hover_text("Give every case fan back to the motherboard's own curve").clicked() {
                app.tuning.draft = Some(Tune { fans: Default::default(), ..draft });
            }
        }
    }
}

fn load(app: &mut App, data: &Shared) {
    // an unreadable file still gets an editor; applying sets it aside
    let saved = data.tune_saved.as_ref().map(Tune::from_cfg).unwrap_or_default();
    let clean = app.tuning.draft.is_none() || app.tuning.draft == app.tuning.base;
    if clean && app.tuning.base.as_ref() != Some(&saved) {
        app.tuning.base = Some(saved.clone());
        app.tuning.draft = Some(saved);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    app.setup_banner(ui, data.helper.is_some());
    load(app, data);
    let Some(mut t) = app.tuning.draft.clone() else { return };
    if cfg!(windows) {
        // Windows: the processor's power-plan settings always, graphics and case fans only with a card, or a sensor chip,
        // or their experimental switches (off, their tab says where to turn that on)
        let gpu = crate::app::gpu_tuning() || data.info.gpu_makers != [false; 2];
        let fans = !data.info.fan_headers.is_empty() || crate::hw::setup::fans_mine(app.hw.lock().unwrap().0.fans.as_deref());
        windows_tabs(ui, &mut app.tuning.tab, gpu, fans);
        if app.tuning.tab == 0 && data.nv.is_none() && app.settings.amd_tuning && gpu_editor(app, data) {
            let note = "In beta on Windows: tried on one card so far. If games crash or the screen flickers, click Stock settings, then Apply. Each time Cinder applies a tune, also when it starts, everything set on AMD Software's Tuning page is reset first.";
            ui.label(RichText::new(format!("{} {note}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
            ui.add_space(GAP);
        }
    } else {
        tabs(ui, "tune-tab", &mut app.tuning.tab, &[(icon::GRAPHICS_CARD, "Graphics"), (icon::CPU, "Processor"), (icon::FAN, "Case fans")]);
        ui.add_space(GAP);
    }
    if let Err(e) = &data.tune_saved {
        ui.label(RichText::new(format!("{} {e}. Applying starts a new file with only what is set here; the old one is kept beside it as tune.bad.json.", icon::WARNING)).font(regular(BODY)).color(pal().warn));
        ui.add_space(8.0);
    }
    match app.tuning.tab {
        0 => gpu_tab(app, ui, data, &mut t),
        1 => super::cputune::tab(app, ui, data, &mut t),
        _ => fans_tab(app, ui, data, &mut t),
    }
    // None: "Tune this card instead" dropped the draft, to be loaded again from the new file
    if app.tuning.draft.is_some() {
        app.tuning.draft = Some(t);
    }
    preset_dialog(app, ui, data);
    rename_dialog(app, ui);
}

/// The tabs this PC has something for, `tab` being the number each has everywhere (0 Graphics, 1 Processor, 2 Case fans).
/// None are drawn for the processor alone.
fn windows_tabs(ui: &mut Ui, tab: &mut usize, gpu: bool, fans: bool) {
    let all = [(gpu, 0, (icon::GRAPHICS_CARD, "Graphics")), (true, 1, (icon::CPU, "Processor")), (fans, 2, (icon::FAN, "Case fans"))];
    let (numbers, shown): (Vec<usize>, Vec<_>) = all.into_iter().filter(|t| t.0).map(|t| (t.1, t.2)).unzip();
    if !numbers.contains(tab) {
        *tab = 1;
    }
    if shown.len() > 1 {
        let mut at = numbers.iter().position(|n| n == tab).unwrap_or(0);
        tabs(ui, "tune-tab", &mut at, &shown);
        *tab = numbers[at];
        ui.add_space(GAP);
    }
}

/// How many columns of cards fit this width. Below 360 px a card's rows and curve get cramped; above about 700 a label
/// and its value lose each other.
pub(super) fn fit_cols(w: f32) -> usize {
    match w {
        w if w >= 1400.0 => 3,
        w if w >= 800.0 => 2,
        _ => 1,
    }
}

/// A fan curve's height for the width it has: the wider, the higher, or it gets too flat to read and drag.
fn curve_h(ui: &Ui, least: f32) -> f32 {
    (ui.available_width() * 0.32).clamp(least, 320.0)
}

const NO_NV: &str = "NVIDIA tuning is on, but the graphics card Cinder is showing isn't an NVIDIA card it can read. If you picked another card under Settings > Troubleshooting > Graphics card, pick the NVIDIA card there to tune it; its saved tune stays applied meanwhile. Otherwise check that NVIDIA's driver is installed, then restart Cinder.";

/// The Graphics tab shows the tune to edit, not a notice in its place (NVIDIA tuning is off, its background task on
/// Windows needs setting up, or the saved tune is another card's): the header's buttons mustn't work on settings
/// nobody sees.
fn gpu_editor(app: &App, data: &Shared) -> bool {
    match &data.nv {
        Some(nv) => {
            let set_up = !cfg!(windows) || crate::nvtask::setup_state(data.helper.as_ref().unwrap_or(&Value::Null), tune::unix_now()) == crate::nvtask::Setup::Running;
            set_up && app.settings.nvidia_tuning && !data.tune_saved.as_ref().is_ok_and(|saved| tune::nv_other_card(saved, nv))
        }
        None => data.tune.is_some() && amd_other(data).is_none(),
    }
}

/// What the background service couldn't do with the `part` of the tune its words start with.
fn problems<'a>(data: &'a Shared, part: &'a str) -> impl Iterator<Item = &'a str> {
    data.helper.iter().chain(&data.fan_helper).flat_map(|h| h["errors"].as_array().into_iter().flatten()).filter_map(Value::as_str).filter(move |e| e.starts_with(part))
}

fn show_problems(ui: &mut Ui, data: &Shared, part: &str, setup_needed: bool) {
    for e in problems(data, part) {
        ui.label(RichText::new(format!("{} {e}", icon::WARNING)).font(regular(SMALL)).color(pal().warn));
        ui.add_space(4.0);
    }
    if setup_needed && problems(data, part).next().is_some() {
        set_up_again(ui);
    }
}

/// Said at "Apply again" while clocks and voltage are held back after a crash.
pub(super) const HOLD_ENDS: &str = "This also puts back the graphics card's clock and voltage settings, which are held at stock after a crash.";

/// "Apply again", beside a text that says so: with nothing changed in the editor there's no bar with Apply under the page.
/// `again` is `can_apply_again`'s answer. True when clicked.
pub(super) fn apply_again(ui: &mut Ui, data: &Shared, again: Option<bool>) -> bool {
    // it's always the whole tune that is applied, whatever the text beside the button is about
    if again.is_some() && data.helper.as_ref().is_some_and(|h| h["safe_start"] == true) {
        ui.label(RichText::new(format!("{} {HOLD_ENDS}", icon::WARNING)).font(regular(SMALL)).color(pal().warn));
    }
    again.is_some_and(|free| ui.add_enabled_ui(free, |ui| button(ui, Some(icon::ARROW_CLOCKWISE), "Apply again", Kind::Secondary)).inner.clicked())
}

/// None while the editor has unsaved changes (the bar under the page applies them), else whether Cinder is free to.
pub(super) fn can_apply_again(app: &App) -> Option<bool> {
    (app.tuning.draft == app.tuning.base).then_some(app.busy.is_none())
}

/// Under settings the background service refused: one from before an update may not know what this version offers.
pub(super) fn set_up_again(ui: &mut Ui) {
    let text = "Cinder's background service has to be set up again before it can do everything this version offers. Click Set up… above, then apply again.";
    ui.label(RichText::new(text).font(regular(SMALL)).color(pal().text3));
    ui.add_space(4.0);
}

/// The AMD card on the Graphics tab when the saved tune was made for another one, with that tune.
fn amd_other(data: &Shared) -> Option<(&Cfg, &State)> {
    let (saved, st) = (data.tune_saved.as_ref().ok()?, data.tune.as_ref()?);
    (data.nv.is_none() && tune::amd_other_card(saved, &st.id)).then_some((saved, st))
}

fn gpu_tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune) {
    if let Some(nv) = data.nv.clone() {
        if app.settings.nvidia_tuning
            && let Ok(saved) = &data.tune_saved
            && tune::nv_other_card(saved, &nv)
        {
            return nv_other_card(app, ui, saved, &nv);
        }
        return nvidia_tab(app, ui, data, t, &nv);
    }
    let Some(st) = data.tune.clone() else {
        #[cfg(windows)]
        return if !crate::app::gpu_tuning() || (!app.settings.amd_tuning && data.info.gpu_makers[0]) {
            tuning_off(app, ui)
        } else if app.settings.amd_tuning {
            empty(ui, "Nothing to tune on this graphics card", &crate::sys::adlx::unavailable())
        } else {
            empty(ui, "No NVIDIA card to tune", NO_NV)
        };
        // the card shown is an NVIDIA one whose driver answers, but it sleeps, and asking for its controls would wake it
        #[cfg(not(windows))]
        if data.info.gpu_driver.starts_with("NVIDIA") && data.now.gpu_asleep {
            return if app.settings.nvidia_tuning { asleep(ui) } else { tuning_off(app, ui) };
        }
        // or one whose driver doesn't
        #[cfg(not(windows))]
        if let Some(why) = data.info.missing.iter().find(|m| m.starts_with("NVIDIA")) {
            return empty(ui, "Can't read the NVIDIA card", &format!("{why}."));
        }
        #[cfg(not(windows))]
        return if app.settings.nvidia_tuning && data.tune_saved.as_ref().is_ok_and(|c| c.contains_key("nv_pci")) { empty(ui, "No NVIDIA card to tune", NO_NV) } else { nothing_on_linux(ui, data) };
    };
    if let Some((saved, st)) = amd_other(data) {
        return amd_other_card(app, ui, saved, st);
    }
    if another_card_shown(data) {
        let note = format!("These controls are for {}, but Cinder is showing another card. To see this one's readings here, pick it under Settings > Troubleshooting > Graphics card.", data.tune_card);
        ui.label(RichText::new(format!("{} {note}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
        ui.add_space(GAP);
    }
    show_problems(ui, data, "GPU: ", app.setup_needed);
    let (again, mut clicked) = (can_apply_again(app), false);
    let (f, setup_needed, n) = (app.settings.fahrenheit, app.setup_needed, fit_cols(ui.available_width()));
    const PRESETS: usize = 0;
    const POWER: usize = 1;
    const FAN: usize = 2;
    const GUARD: usize = 3;
    let mut draw = |ui: &mut Ui, card: usize, extra: f32| match card {
        PRESETS => presets(app, ui, data, t, extra),
        POWER => power_card(ui, t, &st, data, extra),
        FAN => fan_card(ui, t, &st, data, f, &mut app.tuning.drag, extra),
        _ => clicked = guard_card(ui, t, data, setup_needed, again, extra),
    };
    // Windows has no background service to guard the tune
    let guard = cfg!(target_os = "linux");
    if n == 1 {
        balance(ui, "gpu-cards", &[(1.0, if guard { &[PRESETS, POWER, FAN, GUARD] } else { &[PRESETS, POWER, FAN] })], &[], draw);
    } else {
        // the two short cards share a row, and the curve takes the height that the sliders beside it have
        balance(ui, "gpu-top", if guard { &[(1.0, &[PRESETS]), (1.0, &[GUARD])] } else { &[(1.0, &[PRESETS])] }, &[], &mut draw);
        ui.add_space(GAP);
        balance(ui, "gpu-cards", &[(1.0, &[POWER]), (if n == 3 { 1.5 } else { 1.0 }, &[FAN])], &[], draw);
    }
    if clicked {
        app.apply_tune(ui.ctx());
    }
}

#[cfg(not(windows))]
fn asleep(ui: &mut Ui) {
    empty(ui, "The graphics card is asleep", "It's powered down to save energy, and reading its controls would wake it. They show up here as soon as something uses the card, such as a game.");
}

/// In place of a graphics card's controls while its switch in Settings is off, with the way there.
fn tuning_off(app: &mut App, ui: &mut Ui) {
    if app.safe.is_some() && (app.settings.amd_tuning || app.settings.nvidia_tuning) {
        return empty(ui, "GPU tuning is off in safe mode", "Your tune is kept. Click Try normal mode at the top to use it again.");
    }
    card(ui, |ui| {
        ui.label(RichText::new("GPU tuning is off").font(semibold(TITLE)).color(pal().text));
        ui.add(egui::Label::new(RichText::new("To tune your GPU, turn on GPU tuning in Settings, under Experimental Features.").font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(12.0);
        if button(ui, Some(icon::GEAR_SIX), "Turn on in Settings…", Kind::Primary).clicked() {
            app.page = crate::app::Page::Settings;
            app.show_experimental = 4;
        }
    });
}

#[cfg(not(windows))]
fn nothing_on_linux(ui: &mut Ui, data: &Shared) {
    if data.info.gpu_key.is_empty() {
        return empty(ui, "No graphics card found", "Cinder couldn't find a graphics card on this PC. The processor and case fans have their own tabs.");
    }
    if data.tune_asleep {
        return asleep(ui);
    }
    if crate::tune::overdrive_off() && crate::sys::amd_graphics_card() {
        let how = std::fs::read_to_string(crate::setup::BOOT_OPTION).unwrap_or_default();
        let arg = how.split_whitespace().nth(1).unwrap_or("amdgpu.ppfeaturemask=0xfff7ffff");
        let body = match how.split_whitespace().next() {
            Some("manual") => format!("Add {arg} to your kernel boot options (your distribution's boot loader settings), then restart."),
            Some(_) => format!("Restart the PC to finish turning it on. If it's still off after that, add {arg} to your kernel boot options."),
            None => "GPU tuning needs a boot option that's missing (a system update may have reset it). Click Set up… above to turn it on, then restart.".into(),
        };
        return empty(ui, "GPU tuning is off", &body);
    }
    let body = if data.info.gpu_vendor.contains("AMD") || data.info.gpu_name.contains("AMD") {
        format!("Cinder has no clock or power controls for your {}: it tunes graphics cards, not graphics built into a processor, and some older cards don't offer any. It can still be monitored on the other pages.", data.info.gpu_name)
    } else {
        format!("GPU tuning works with AMD Radeon graphics cards and, in beta, with NVIDIA cards on NVIDIA's own driver. Your {} can still be monitored on the other pages.", data.info.gpu_name)
    };
    empty(ui, "Nothing to tune on this graphics card", &body)
}

fn nvidia_tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune, nv: &NvState) {
    if !app.settings.nvidia_tuning {
        return tuning_off(app, ui);
    }
    ui.label(RichText::new(format!("{} NVIDIA tuning is in beta. {NV_WARNING}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
    show_problems(ui, data, "NVIDIA: ", app.setup_needed);
    ui.add_space(GAP);
    #[cfg(windows)]
    if nv_task_card(app, ui, data) {
        return;
    }
    let f = app.settings.fahrenheit;
    const PRESETS: usize = 0;
    const POWER: usize = 1;
    const FAN: usize = 2;
    // the presets go under the shorter card: without a curve the fan's is a switch and a line
    let cols: &[(f32, &[usize])] = match (fit_cols(ui.available_width()), t.nv_fan_curve.is_some()) {
        (1, _) => &[(1.0, &[PRESETS, POWER, FAN])],
        (_, true) => &[(1.0, &[POWER, PRESETS]), (1.0, &[FAN])],
        (_, false) => &[(1.0, &[POWER]), (1.0, &[FAN, PRESETS])],
    };
    balance(ui, "nv-cards", cols, &[], |ui, card, extra| match card {
        PRESETS => presets(app, ui, data, t, extra),
        POWER => nv_power_card(ui, t, nv, data, extra),
        _ => nv_fan_card(ui, t, nv, data, f, &mut app.tuning.drag, extra),
    });
}

/// The saved NVIDIA tune is for another card (a second NVIDIA card, or the card was swapped): its values aren't
/// shown as this card's, and only this button points the tune at the card shown, starting from stock.
fn nv_other_card(app: &mut App, ui: &mut Ui, saved: &Cfg, nv: &NvState) {
    let ctx = ui.ctx().clone();
    // the same model at another address: most likely this very card, renumbered by a BIOS change or a new slot
    let moved = saved.get("nv_id").and_then(Value::as_str).is_some_and(|id| !id.is_empty() && id == nv.id);
    let (title, body, label) = if moved {
        ("The saved NVIDIA tune names another slot", "The tune was saved for a card of this model at another address, so it isn't applied here. That happens when the card moves to another slot or a BIOS change renumbers it. If this is the card you tuned, you can use the saved tune for it.", "Use the saved tune for this card")
    } else {
        ("The saved NVIDIA tune is for another card", "Cinder keeps one NVIDIA tune, and it was saved for a different card or slot than the one shown here, so it isn't applied to this one. You can start a new tune for this card from stock settings. The other card keeps what it has now until the PC restarts.", "Tune this card instead")
    };
    card(ui, |ui| {
        ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
        ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
        ui.add_space(12.0);
        if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, None, label, Kind::Secondary)).inner.clicked() {
            // shortcut: the other card isn't set back to stock (it keeps its settings until restart), reset it from the helper and the task if two-card PCs turn up among testers
            let mut cfg = saved.clone();
            if moved {
                cfg.insert("nv_pci".into(), Value::from(nv.pci.as_str())); // before the gate, which then sees this card
            } else {
                cfg.retain(|k, _| !tune::NV_KEYS.contains(&k.as_str()));
            }
            nv_gate(&mut cfg, Some(nv), app.settings.nvidia_tuning);
            save_and_apply(app, &ctx, cfg);
        }
    });
}

/// The saved AMD tune was made for another card, and what was stable there can crash this one: nothing of it is applied
/// or shown as this card's until the user picks.
fn amd_other_card(app: &mut App, ui: &mut Ui, saved: &Cfg, st: &State) {
    let ctx = ui.ctx().clone();
    card(ui, |ui| {
        ui.label(RichText::new("The saved tune is for another graphics card").font(semibold(TITLE)).color(pal().text));
        let body = "Its clocks, voltage, power and fan settings were made for a different card than the one in this PC now, so they aren't applied. What was stable on that card can crash this one: starting from stock is the safe choice. If this is the card you tuned after all, use the saved tune.";
        ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
        ui.add_space(12.0);
        ui.add_enabled_ui(app.busy.is_none(), |ui| {
            ui.horizontal(|ui| {
                let stock = button(ui, None, "Start from stock settings", Kind::Primary).clicked();
                if !button(ui, None, "Use the saved tune for this card", Kind::Secondary).clicked() && !stock {
                    return;
                }
                save_and_apply(app, &ctx, for_this_card(saved, st, !stock));
            });
        });
    });
}

/// Saves `cfg` as the tune in place of the one for another card, and applies it.
fn save_and_apply(app: &mut App, ctx: &egui::Context, cfg: Cfg) {
    match settings::save_atomic(&settings::tune_path(), serde_json::to_string_pretty(&Value::Object(cfg)).unwrap_or_default().as_bytes()) {
        Ok(()) => {
            (app.tuning.base, app.tuning.draft) = (None, None); // loaded again from the new file
            app.ctl.refresh_tune.store(true, std::sync::atomic::Ordering::Release);
            app.apply_tune(ctx);
        }
        Err(e) => app.toast(format!("Couldn't save the tune: {e}"), false),
    }
}

/// `saved` for the card `st` is of: with its AMD settings (`keep`) or without them.
fn for_this_card(saved: &Cfg, st: &State, keep: bool) -> Cfg {
    let mut cfg = saved.clone();
    cfg.retain(|k, _| k != "amd_id" && (keep || !tune::GPU_KEYS.contains(&k.as_str())));
    amd_gate(&mut cfg, Some(st));
    cfg
}

/// Windows: NVIDIA's settings need an administrator, so a background task applies them. Shows how to set it up, and
/// returns true, until it's running and from this version.
#[cfg(windows)]
fn nv_task_card(app: &mut App, ui: &mut Ui, data: &Shared) -> bool {
    use crate::nvtask::Setup;
    let ask = "Windows asks for permission once.";
    let (title, body, label) = match crate::nvtask::setup_state(data.helper.as_ref().unwrap_or(&Value::Null), tune::unix_now()) {
        Setup::Running => return false,
        Setup::Missing => (
            "Set up NVIDIA tuning",
            format!("Windows only lets programs with administrator rights change NVIDIA settings, so Cinder adds a small background task that applies your tune when you sign in. {ask}"),
            "Set up NVIDIA tuning…",
        ),
        Setup::Outdated(v) => ("Update NVIDIA tuning", format!("Its background task is from Cinder {v}. Update it to match this version. {ask}"), "Update NVIDIA tuning…"),
        Setup::OtherAccount => ("NVIDIA tuning is set up for another account", format!("Its background task applies another Windows account's tune. Setting it up here moves it to this account. {ask}"), "Set up NVIDIA tuning…"),
        Setup::Stopped => ("NVIDIA tuning isn't running", format!("Its background task starts when you sign in. You can start it now. {ask}"), "Start NVIDIA tuning…"),
    };
    let ctx = ui.ctx().clone();
    card(ui, |ui| {
        ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
        ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
        ui.add_space(12.0);
        if ui.add_enabled_ui(app.busy.is_none(), |ui| button(ui, Some(icon::SHIELD_CHECK), label, Kind::Primary)).inner.clicked() {
            app.nvidia_task(&ctx, true);
        }
    });
    true
}

/// A control this card's driver doesn't offer (older NVIDIA drivers lack clock offsets and fan control, AMD's Linux
/// driver has no fan control for older cards).
fn unavailable(ui: &mut Ui, label: &str) {
    setting_row(ui, label, "", |ui| {
        ui.label(RichText::new("Not offered by this driver").font(regular(SMALL)).color(pal().text3));
    });
}

fn nv_power_card(ui: &mut Ui, t: &mut Tune, nv: &NvState, data: &Shared, extra: f32) {
    card(ui, |ui| {
        card_title(ui, icon::LIGHTNING, "Power & clocks", "");
        ui.add_space(10.0);
        match nv.power_range {
            Some((lo, hi)) => {
                let mut v = t.nv_power_w.or(nv.power_default).or(nv.power_w).unwrap_or(hi).clamp(lo, hi);
                let stock = nv.power_default.map_or("—".into(), |s| s.to_string());
                // (some cards don't report it)
                let w = data.now.v[m::GPU_W];
                let drawing = if w.is_finite() { format!(" · drawing {} W now", num(w, 0)) } else { String::new() };
                let hint = format!("{}Stock {stock} W{drawing}", in_force(t.nv_power_w, nv.power_w, v, " W"));
                if slider_row(ui, "Power limit", &mut v, (lo, hi), 5, nv.power_default, "W", &hint) {
                    t.nv_power_w = Some(v);
                }
            }
            None => unavailable(ui, "Power limit"),
        }
        let core = format!("Running at {} MHz now. Too high can crash games: go up 15 MHz at a time.", num(data.now.v[m::GPU_SCLK], 0));
        let mem = "Too high can crash games or show glitches: go up 50 MHz at a time.";
        for (label, field, now, range, step, hint) in [
            ("Core clock offset", &mut t.nv_core_offset, nv.core_offset, nv.core_range, 5, core.as_str()),
            ("Memory clock offset", &mut t.nv_mem_offset, nv.mem_offset, nv.mem_range, 10, mem),
        ] {
            ui.add_space(14.0 + extra / 2.0); // (before each offset)
            let Some((lo, hi)) = range else {
                unavailable(ui, label);
                continue;
            };
            let mut v = field.unwrap_or(0).clamp(lo, hi);
            let hint = format!("{}{hint}", in_force(*field, now, v, " MHz"));
            if slider_row(ui, label, &mut v, (lo, hi), step, Some(0), "MHz", &hint) {
                *field = Some(v);
            }
        }
    });
}

fn nv_fan_card(ui: &mut Ui, t: &mut Tune, nv: &NvState, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>, extra: f32) {
    let curve = nv.fan_range.is_some() && t.nv_fan_curve.is_some();
    card_taller(ui, if curve { 0.0 } else { extra }, |ui| {
        let ty = card_title(ui, icon::FAN, "GPU fan", "");
        let r = ui.max_rect();
        ui.painter().text(pos2(r.right(), ty), Align2::RIGHT_CENTER, format!("{}%", num(data.now.v[m::GPU_FAN_PCT], 0)), medium(BODY), pal().text2);
        ui.add_space(10.0);
        let Some(pcts) = nv.fan_range else { return unavailable(ui, "Fan curve") };
        let mut on = t.nv_fan_curve.is_some();
        let hint = if on { "" } else { "Off: the card runs its fans itself." };
        setting_row(ui, "Custom fan curve", hint, |ui| {
            if toggle(ui, &mut on, "Custom fan curve").changed() {
                t.nv_fan_curve = on.then(|| curve_seed(&FAN_CURVE_DEFAULT, tune::FAN_TEMP, pcts));
            }
        });
        if let Some(pts) = &mut t.nv_fan_curve {
            ui.add_space(10.0);
            let (gpu, pct) = (data.now.v[m::GPU_EDGE], data.now.v[m::GPU_FAN_PCT]);
            let c = Curve { key: 0, temps: tune::FAN_TEMP, pcts, markers: vec![("GPU", gpu)], op: (gpu.is_finite() && pct.is_finite()).then_some((gpu, pct)), height: curve_h(ui, 250.0) + if curve { extra } else { 0.0 } };
            curve_editor(ui, pts, &c, f, drag);
            ui.add_space(4.0);
            let panic = format!("The fans go to full speed if the GPU reaches {} or its temperature can't be read.", temp(tune::FAN_PANIC_C.1, f));
            ui.label(RichText::new(panic).font(regular(SMALL)).color(pal().text3));
        }
    });
}

fn presets(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune, extra: f32) {
    let makers = makers(data);
    card_taller(ui, extra, |ui| {
        card_title(ui, icon::BOOKMARKS_SIMPLE, "Presets", "GPU settings · load one, then apply");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let current = t.gpu_only(makers);
            if chip(ui, "Stock", current.is_empty(), false).0.clicked() {
                *t = t.stock_gpu(makers);
            }
            let (mut remove, mut other) = (None, None);
            for (i, p) in app.settings.presets.iter().enumerate() {
                let part = gpu_part(p.cfg.clone(), makers);
                let others = part.is_empty() && !p.cfg.is_empty(); // only settings for the other maker's card
                let (r, x) = chip(ui, &p.name, current == part && !others, true);
                if x {
                    remove = Some(i);
                } else if r.clicked() && others {
                    other = Some(format!("“{}” was saved for your other graphics card, so nothing was loaded", p.name));
                } else if r.clicked() {
                    *t = t.with_gpu(&Tune::from_cfg(&p.cfg), makers);
                }
            }
            if let Some(i) = remove {
                let p = app.settings.presets.remove(i);
                app.sync_settings();
                app.toast(format!("Deleted preset “{}”", p.name), true);
            }
            if let Some(why) = other {
                app.toast_unlogged(why);
            }
            if app.settings.presets.is_empty() {
                ui.label(RichText::new("Save your current settings as a preset to switch between tunes quickly.").font(regular(SMALL)).color(pal().text3));
            }
        });
    });
}

/// Preset chip; returns the response and whether its delete button was clicked.
pub(super) fn chip(ui: &mut Ui, label: &str, selected: bool, deletable: bool) -> (egui::Response, bool) {
    chip_of(ui, label, selected, deletable, 32.0)
}

/// `chip` in another height; its padding goes with it.
pub(super) fn chip_of(ui: &mut Ui, label: &str, selected: bool, deletable: bool, h: f32) -> (egui::Response, bool) {
    let g = galley(ui.painter(), label, medium(BODY), pal().text);
    let extra = if deletable { 22.0 } else { 0.0 };
    let pad = h * 0.4375;
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + pad * 2.0 + extra, h), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));
    let hovered = resp.hovered();
    let p = ui.painter();
    let (fill, stroke) = if selected { (mix(pal().card, pal().accent, 0.22), pal().accent_fg) } else if hovered { (pal().raised_hi, pal().border_hi) } else { (pal().raised, pal().border) };
    p.rect(rect, h / 2.0, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand(2.0), h / 2.0 + 2.0, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Outside);
    }
    p.galley(pos2(rect.left() + pad, rect.center().y - g.size().y / 2.0), g, pal().text);
    let mut deleted = false;
    if deletable {
        let xr = Rect::from_center_size(pos2(rect.right() - pad - 3.0, rect.center().y), vec2(20.0, 20.0));
        let x = ui.interact(xr, resp.id.with("x"), Sense::click()).on_hover_text(format!("Delete {label}"));
        x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("Delete {label}")));
        let p = ui.painter();
        if focus_visible(&x) {
            p.circle_stroke(xr.center(), 11.0, Stroke::new(2.0, pal().accent_fg));
        }
        if x.hovered() {
            p.circle_filled(xr.center(), 10.0, pal().hover);
        }
        p.text(xr.center(), Align2::CENTER_CENTER, icon::X, regular(SMALL), if x.hovered() { pal().text } else { pal().text3 });
        deleted = x.clicked();
    }
    (resp.on_hover_cursor(CursorIcon::PointingHand), deleted)
}

/// Label + number box on one line, slider beneath, hint under that.
pub fn slider_row(ui: &mut Ui, label: &str, value: &mut i64, range: (i64, i64), step: i64, stock: Option<i64>, unit: &str, hint: &str) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).font(medium(BODY)).color(pal().text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // the unit inside the box keeps every box's right edge in line
            let suffix = if unit == "%" { unit.to_string() } else { format!(" {unit}") };
            ui.add_sized([104.0, 28.0], egui::DragValue::new(value).range(range.0..=range.1).speed(step as f64 * 0.5).suffix(suffix));
        });
    });
    slider(ui, value, range, step, stock, label);
    if !hint.is_empty() {
        ui.label(RichText::new(hint).font(regular(SMALL)).color(pal().text3));
    }
    *value != before
}

/// For the hint of a slider that's at stock while the card still has another value, which Apply changes.
fn in_force(set: Option<i64>, now: Option<i64>, shown: i64, unit: &str) -> String {
    now.filter(|now| set.is_none() && *now != shown).map_or(String::new(), |now| format!("In force: {now}{unit} · "))
}

/// Under a control that's back at stock (not `set`) before that's applied, where Cinder doesn't know what stock is.
fn stock_after_apply(ui: &mut Ui, data: &Shared, set: bool, key: &str) {
    if !set && data.tune_saved.as_ref().is_ok_and(|saved| saved.contains_key(key)) {
        ui.label(RichText::new("Shown as it is now. Apply puts it back to stock.").font(regular(SMALL)).color(pal().text3));
    }
}

/// The controls are for another graphics card than the one Cinder is showing.
pub(super) fn another_card_shown(data: &Shared) -> bool {
    let (tuned, shown) = (&data.tune_key, &data.info.gpu_key);
    !tuned.is_empty() && !shown.is_empty() && tuned != shown
}

/// The readings to show with the card's controls: none when they're another card's.
fn card_readings(data: &Shared) -> [f32; m::N] {
    let mut v = data.now.v;
    if another_card_shown(data) {
        for i in [m::GPU_W, m::GPU_SCLK, m::GPU_FAN, m::GPU_FAN_PCT, m::GPU_HOT] {
            v[i] = f32::NAN;
        }
    }
    v
}

/// The core clock's maximum is a clock, not an offset from the card's own (RX 9000 on Windows).
fn max_is_clock(st: &State) -> bool {
    st.sclk_range.is_some_and(|r| r.0 >= 0)
}

/// How high the minimum core clock may go: within its own range (`lo`, `hi`) and not above the maximum that's set.
fn min_clock_top(st: &State, t: &Tune, (lo, hi): (i64, i64)) -> i64 {
    t.sclk_max.or(st.sclk_max).filter(|_| max_is_clock(st)).map_or(hi, |max| hi.min(max).max(lo))
}

fn power_card(ui: &mut Ui, t: &mut Tune, st: &State, data: &Shared, extra: f32) {
    let now = card_readings(data);
    // the room left over goes between the sliders, not under them
    let sliders = [st.power_range, st.sclk_range, st.sclk_min_range, st.mclk_range, st.vo_range].iter().flatten().count();
    let gap = 14.0 + extra / sliders.max(1) as f32;
    card_taller(ui, if sliders == 0 { extra } else { 0.0 }, |ui| {
        card_title(ui, icon::LIGHTNING, "Power & clocks", &data.tune_card);
        ui.add_space(10.0);
        if let Some((lo, hi)) = st.power_range {
            let mut v = t.power_w.or(st.power_default).or(st.power_w).unwrap_or(lo).clamp(lo, hi);
            let stock = st.power_default;
            let watts = num(now[m::GPU_W], 0);
            // AMD's Windows driver only takes a percentage of the card's stock limit
            let (unit, step, hint) = if cfg!(windows) {
                ("%", 1, format!("{}Relative to the card's stock limit · drawing {watts} W now", in_force(t.power_w, st.power_w, v, "%")))
            } else {
                ("W", 5, format!("{}Stock {} W · drawing {watts} W now", in_force(t.power_w, st.power_w, v, " W"), stock.map_or("—".into(), |s| s.to_string())))
            };
            if slider_row(ui, "Power limit", &mut v, (lo, hi), step, stock, unit, &hint) {
                t.power_w = Some(v);
            }
            ui.add_space(gap);
        }
        if let Some((lo, hi)) = st.sclk_range {
            // RX 9000 on Windows: an offset from the card's own maximum
            let offset = lo < 0;
            let mut v = t.sclk_max.or(if offset { Some(0) } else { st.sclk_max }).unwrap_or(hi).clamp(lo, hi);
            let hint = format!("{}Running at {} MHz now", in_force(t.sclk_max, st.sclk_max, v, " MHz"), num(now[m::GPU_SCLK], 0));
            let label = if offset { "Core clock offset" } else { "Max core clock" };
            if slider_row(ui, label, &mut v, (lo, hi), 10, None, "MHz", &hint) {
                t.sclk_max = Some(v);
                if max_is_clock(st) {
                    t.sclk_min = t.sclk_min.map(|min| min.min(v)); // the driver takes no minimum above it
                }
            }
            stock_after_apply(ui, data, t.sclk_max.is_some() || offset, "sclk_max");
            ui.add_space(gap);
        }
        if let Some((lo, hi)) = st.sclk_min_range {
            let hi = min_clock_top(st, t, (lo, hi));
            let mut v = t.sclk_min.or(st.sclk_min).unwrap_or(lo).clamp(lo, hi);
            if slider_row(ui, "Min core clock", &mut v, (lo, hi), 10, None, "MHz", "Raising it can smooth out stutter, at the cost of power at idle.") {
                t.sclk_min = Some(v);
            }
            stock_after_apply(ui, data, t.sclk_min.is_some(), "sclk_min");
            ui.add_space(gap);
        }
        if let Some((lo, hi)) = st.mclk_range {
            let mut v = t.mclk_max.or(st.mclk_max).unwrap_or(hi).clamp(lo, hi);
            // Linux reports GDDR6 at 1/16 of its data rate; Windows' MHz don't map to Gbps the same way, nor do those of
            // the cards with HBM (Radeon VII, Radeon Pro 5600M)
            let hbm = ["100266a", "10027360"].iter().any(|id| st.id.starts_with(id));
            let hint = if cfg!(windows) || hbm { String::new() } else { format!("{} Gbps effective", num(v as f32 * 16.0 / 1000.0, 1)) };
            if slider_row(ui, "Max memory clock", &mut v, (lo, hi), 5, None, "MHz", &hint) {
                t.mclk_max = Some(v);
            }
            stock_after_apply(ui, data, t.mclk_max.is_some(), "mclk_max");
            ui.add_space(gap);
        }
        if let Some((lo, hi)) = st.vo_range {
            // RX 6000 and 7000 on Windows: the highest voltage itself rather than an offset
            let absolute = lo > 0;
            let mut v = t.voltage_offset_mv.or(if absolute { st.voltage_offset_mv } else { Some(0) }).unwrap_or(hi).clamp(lo, hi);
            let (label, stock, hint) = if absolute {
                ("Max voltage", None, "Lower values undervolt. Too low can crash games; step down 10 mV at a time.")
            } else {
                ("Voltage offset", Some(0), "Negative values undervolt. Too far can crash games; step down 10 mV at a time.")
            };
            let hint = format!("{}{hint}", in_force(t.voltage_offset_mv, st.voltage_offset_mv, v, " mV"));
            if slider_row(ui, label, &mut v, (lo, hi), 5, stock, "mV", &hint) {
                t.voltage_offset_mv = Some(v);
            }
            stock_after_apply(ui, data, t.voltage_offset_mv.is_some() || !absolute, "voltage_offset_mv");
            ui.add_space(gap);
        }
        if st.profiles.is_empty() {
            return; // Windows: AMD's driver picks its own
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Power profile").font(medium(BODY)).color(pal().text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let current = t.profile.and_then(|p| st.profiles.iter().find(|q| q.0 == p)).map_or("Automatic", |q| profile_label(&q.1));
                egui::ComboBox::from_id_salt("profile").width(210.0).icon(caret).selected_text(current).show_ui(ui, |ui| {
                    if ui.selectable_label(t.profile.is_none(), "Automatic").clicked() {
                        t.profile = None;
                    }
                    for (i, name) in &st.profiles {
                        if ui.selectable_label(t.profile == Some(*i), profile_label(name)).clicked() {
                            t.profile = Some(*i);
                        }
                    }
                });
            });
        });
        ui.label(RichText::new("How eagerly the GPU clocks up. Games keeps clocks high; Automatic lets the driver decide.").font(regular(SMALL)).color(pal().text3));
    });
}

fn fan_card(ui: &mut Ui, t: &mut Tune, st: &State, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>, extra: f32) {
    let now = card_readings(data);
    let curve = !st.fan_curve.is_empty();
    card_taller(ui, if curve { 0.0 } else { extra }, |ui| {
        let ty = card_title_beside(ui, icon::FAN, "GPU fan", &data.tune_card, 130.0);
        let p = ui.painter();
        let r = ui.max_rect();
        p.text(pos2(r.right(), ty), Align2::RIGHT_CENTER, format!("{} RPM · {}%", num(now[m::GPU_FAN], 0), num(now[m::GPU_FAN_PCT], 0)), medium(BODY), pal().text2);
        ui.add_space(10.0);
        if st.fan_curve.is_empty() && st.zero_rpm.is_none() && st.fan_min_range.is_none() {
            return unavailable(ui, "Fan control"); // RX 6000 and older on Linux
        }
        if curve {
            let (temps, pcts) = (st.fan_temp_range.unwrap_or((25, 100)), st.fan_pct_range.unwrap_or((15, 100)));
            // a curve with another point count (old file, preset from another GPU) can't be applied: start from the GPU's
            let mut pts = t.fan_curve.clone().filter(|p| p.len() == st.fan_curve.len()).unwrap_or_else(|| curve_seed(&st.fan_curve, temps, pcts));
            let (hot, pct) = (now[m::GPU_HOT], now[m::GPU_FAN_PCT]);
            let c = Curve {
                key: 0,
                temps,
                pcts,
                markers: vec![("Hotspot", hot)],
                op: (hot.is_finite() && pct.is_finite()).then_some((hot, pct)),
                height: curve_h(ui, 250.0) + extra,
            };
            if curve_editor(ui, &mut pts, &c, f, drag) {
                t.fan_curve = Some(pts);
            }
            stock_after_apply(ui, data, t.fan_curve.is_some(), "fan_curve");
            ui.add_space(14.0);
        }
        if st.zero_rpm.is_some() {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new("Zero RPM").font(medium(BODY)).color(pal().text));
                    ui.label(RichText::new("Let the fans stop when the GPU is cool").font(regular(SMALL)).color(pal().text3));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut on = t.zero_rpm.or(st.zero_rpm).unwrap_or(true);
                    if toggle(ui, &mut on, "Zero RPM").changed() {
                        t.zero_rpm = Some(on);
                    }
                });
            });
            stock_after_apply(ui, data, t.zero_rpm.is_some(), "zero_rpm");
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.fan_min_range {
            let mut v = t.fan_min_pwm.or(st.fan_min_pwm).unwrap_or(lo).clamp(lo, hi);
            if slider_row(ui, "Minimum fan speed", &mut v, (lo, hi), 1, None, "%", "The fans never spin slower than this while running.") {
                t.fan_min_pwm = Some(v);
            }
            stock_after_apply(ui, data, t.fan_min_pwm.is_some(), "fan_min_pwm");
        }
    });
}

/// The GPU's own fan curve, or the default clamped into its ranges when the GPU's isn't a usable curve: some RDNA3
/// cards report every point as 0 °C 0 % until a custom curve is set.
fn curve_seed(gpu: &[[i64; 2]], (tlo, thi): (i64, i64), (plo, phi): (i64, i64)) -> Vec<[i64; 2]> {
    let usable = gpu.iter().all(|&[t, p]| (tlo..=thi).contains(&t) && (plo..=phi).contains(&p)) && gpu.windows(2).all(|w| w[0][0] < w[1][0] && w[0][1] <= w[1][1]);
    if usable || gpu.len() != FAN_CURVE_DEFAULT.len() {
        return gpu.to_vec();
    }
    FAN_CURVE_DEFAULT.iter().map(|&[t, p]| [t.clamp(tlo, thi.max(tlo)), p.clamp(plo, phi.max(plo))]).collect()
}

/// A label, then a control on the right, then an optional hint underneath.
pub fn setting_row(ui: &mut Ui, label: &str, hint: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.set_min_height(28.0);
        ui.label(RichText::new(label).font(medium(BODY)).color(pal().text));
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    if !hint.is_empty() {
        ui.label(RichText::new(hint).font(regular(SMALL)).color(pal().text3));
    }
}

/// The slowest a custom case fan runs, in %: on Windows, where the control is new, never as slow as to stop.
const FAN_MIN: i64 = if cfg!(windows) { crate::hw::fans::MIN_PCT } else { 0 };

/// Windows: the Case fans tab while there's nothing to set yet, with why and what to do. True when that is all it shows.
fn fans_off(app: &mut App, ui: &mut Ui, data: &Shared) -> bool {
    let found = app.hw.lock().unwrap().0.clone();
    if crate::hw::setup::fans_mine(found.fans.as_deref()) {
        if data.fans().is_some_and(|h| h["held"] == true) {
            let text = "The PC or Cinder's service stopped unexpectedly while Cinder was running your case fans, so they're left to the motherboard. Click Apply again to use your settings.";
            ui.label(RichText::new(format!("{} {text}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
            ui.add_space(8.0);
            let again = can_apply_again(app);
            if apply_again(ui, data, again) {
                app.apply_tune(ui.ctx());
            }
            ui.add_space(GAP);
        }
        return false;
    }
    if data.info.fan_ctl.is_empty() {
        empty(ui, "Case fans can't be set on this PC", data.info.gap(Reading::FanControl).words().map_or("The motherboard has no fan header Cinder can set.", |w| w.1));
        return true;
    }
    card(ui, |ui| {
        ui.label(RichText::new("Case fan control is off").font(semibold(TITLE)).color(pal().text));
        let text = if found.fans.is_some() {
            "It's set up for another Windows account on this PC. Turning it on in Settings, under Experimental Features, takes it over for this one."
        } else {
            "To set your case fans, turn on case fan control in Settings, under Experimental Features."
        };
        ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().text2)).wrap());
        ui.add_space(12.0);
        if button(ui, Some(icon::GEAR_SIX), "Turn on in Settings…", Kind::Primary).clicked() {
            app.page = crate::app::Page::Settings;
            app.show_experimental = 4;
        }
    });
    true
}

/// What the Case fans tab says above the fans. `cpu`, `gpu`: the temperatures at which they go to full speed.
fn fans_intro(windows: bool, cpu: &str, gpu: &str) -> String {
    if windows {
        format!("Custom fans run at {}% or more while Cinder is open (minimized counts), and go to 100% if the CPU reaches {cpu} or an NVIDIA GPU {gpu}, or if one of those temperatures can't be read any more. When you pick Motherboard again, close Cinder or put the PC to sleep, they go back to the motherboard. Don't use this on a pump.", crate::hw::fans::MIN_PCT)
    } else {
        format!("Custom fans go to 100% if the CPU reaches {cpu} or the GPU {gpu}, or if a temperature their curve follows can't be read. When you pick Motherboard again, or Cinder's service stops, a fan goes back to the motherboard. One that had a fixed speed before Cinder runs at full speed instead, until the PC restarts.")
    }
}

fn fans_tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune) {
    if cfg!(windows) && fans_off(app, ui, data) {
        return;
    }
    // headers with a fan on them, plus any already set up (a stopped fan still needs its rule shown)
    let mut headers: Vec<u8> = data.info.fan_headers.iter().copied().filter(|n| super::has_fan(data, *n) || t.fans.contains_key(n)).collect();
    headers.extend(t.fans.keys().filter(|n| !headers.contains(n)).collect::<Vec<_>>());
    headers.sort_unstable();
    if headers.is_empty() && !data.info.fan_headers.is_empty() {
        return empty(ui, "No case fan reports a speed right now", "A fan is listed here once its header on the motherboard reads a speed.");
    }
    if headers.is_empty() {
        // why, in the words found with the hardware where there are some
        return empty(ui, "No case fans found", data.info.gap(Reading::FanControl).words().map_or("Case-fan control needs the motherboard's fan controller (nct6775 driver).", |w| w.1));
    }
    let (lo_c, lo_g) = tune::FAN_PANIC_C;
    let f = app.settings.fahrenheit;
    ui.label(
        RichText::new(fans_intro(cfg!(windows), &temp(lo_c, f), &temp(lo_g, f)))
        .font(regular(SMALL))
        .color(pal().text2),
    );
    ui.add_space(12.0);
    show_problems(ui, data, "case fan", app.setup_needed);
    let names: Vec<String> = headers.iter().map(|&n| app.settings.fan_name(n)).collect();
    let kinds: Vec<Option<bool>> = headers.iter().map(|n| t.fans.get(n).map(|r| matches!(r, FanRule::Curve(..)))).collect();
    let cols = fan_cols(&kinds, fit_cols(ui.available_width()));
    let curves: Vec<usize> = (0..kinds.len()).filter(|&i| kinds[i] == Some(true)).collect();
    let cols: Vec<(f32, &[usize])> = cols.iter().map(|c| (1.0, c.as_slice())).collect();
    balance(ui, "fan-cards", &cols, &curves, |ui, i, extra| fan_header_card(ui, t, headers[i], &names[i], data, f, &mut app.tuning.drag, &mut app.tuning.renaming, extra));
}

/// Which column each case fan's card goes to: in order, always to the column that is shortest so far. `kinds`: None is
/// left to the motherboard, Some(true) has a curve, Some(false) a fixed speed. By how tall such a card is about, never
/// by a measurement, so a card doesn't change places while its curve is dragged.
fn fan_cols(kinds: &[Option<bool>], n: usize) -> Vec<Vec<usize>> {
    let mut cols = vec![(0, Vec::new()); n.min(kinds.len()).max(1)];
    for (i, kind) in kinds.iter().enumerate() {
        // (the first of equally short ones)
        if let Some(col) = cols.iter_mut().min_by_key(|c| c.0) {
            col.0 += match kind {
                None => 170,
                Some(false) => 250,
                Some(true) => 510,
            };
            col.1.push(i);
        }
    }
    cols.into_iter().map(|c| c.1).collect()
}

#[allow(clippy::too_many_arguments)]
fn fan_header_card(ui: &mut Ui, t: &mut Tune, n: u8, name: &str, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>, renaming: &mut Option<(String, String)>, extra: f32) {
    let curve = matches!(t.fans.get(&n), Some(FanRule::Curve(..)));
    let v = &data.now.v;
    let rpm = v.get(m::FAN1 + n as usize - 1).copied().unwrap_or(f32::NAN);
    let live = data.fans().and_then(|h| h["fans"][n.to_string()].as_i64());
    // (one with a rule from another board keeps the choice, to take the rule off again)
    let speed_only = !data.info.fan_ctl.contains(&n) && !t.fans.contains_key(&n);
    card_taller(ui, if curve { 0.0 } else { extra }, |ui| {
        let ty = card_title_beside(ui, icon::FAN, name, &format!("Header {n}"), 150.0);
        let r = ui.max_rect();
        let speed = match (rpm.is_finite(), live) {
            (true, Some(p)) => format!("{} RPM · {p}%", num(rpm, 0)),
            (true, None) => format!("{} RPM", num(rpm, 0)),
            _ => "—".into(),
        };
        ui.painter().text(pos2(r.right(), ty), Align2::RIGHT_CENTER, speed, medium(BODY), pal().text2);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let mut mode = match t.fans.get(&n) {
                None => 0,
                Some(FanRule::Fixed(_)) => 1,
                Some(FanRule::Curve(..)) => 2,
            };
            if speed_only {
                let why = data.info.gap(Reading::FanControl).words().map_or("The motherboard has no speed control for this header.", |w| w.1);
                ui.label(RichText::new(why).font(regular(SMALL)).color(pal().text3));
            } else if segmented(ui, &format!("fan-mode-{n}"), &mut mode, &["Motherboard", "Fixed", "Curve"]) {
                match mode {
                    0 => {
                        t.fans.remove(&n);
                    }
                    1 => {
                        t.fans.insert(n, FanRule::Fixed(live.unwrap_or(50).max(FAN_MIN)));
                    }
                    _ => {
                        // a GPU without a temperature of its own (Intel's integrated graphics) can't drive a fan
                        let src = if gpu_drives(data) { Src::Both } else { Src::Cpu };
                        t.fans.insert(n, FanRule::Curve(src, FAN_CURVE_DEFAULT.to_vec()));
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Some(icon::PENCIL_SIMPLE), "Rename", Kind::Ghost).clicked() {
                    *renaming = Some((n.to_string(), name.to_string()));
                }
            });
        });
        if speed_only {
            return;
        }
        ui.add_space(12.0);
        match t.fans.get_mut(&n) {
            None => {
                // (the page's warning says what the fan does until then)
                let stuck = problems(data, &format!("case fan {n}: {}", tune::FAN_NOT_BACK)).next().is_some();
                let text = if stuck { "The motherboard doesn't control this fan yet. Restart the PC to hand it back." } else { "The motherboard's own fan curve (set in the BIOS) controls this fan." };
                ui.label(RichText::new(text).font(regular(SMALL)).color(pal().text3));
            }
            Some(FanRule::Fixed(p)) => {
                slider_row(ui, "Speed", p, (FAN_MIN, 100), 1, None, "%", "Runs at this speed all the time.");
            }
            Some(FanRule::Curve(src, pts)) => {
                setting_row(ui, "Follows", "", |ui| {
                    egui::ComboBox::from_id_salt(("fan-src", n)).width(190.0).icon(caret).selected_text(src_label(*src)).show_ui(ui, |ui| {
                        let has = *src;
                        for s in Src::ALL.into_iter().filter(|s| *s == Src::Cpu || *s == has || !cfg!(windows) || gpu_drives(data)) {
                            ui.selectable_value(src, s, src_label(s));
                        }
                    });
                });
                ui.add_space(10.0);
                let (cpu, gpu) = (v[m::CPU_TEMP], fan_gpu_c(data.fans(), live.is_some(), v[m::GPU_EDGE]));
                let markers = match src {
                    Src::Cpu => vec![("CPU", cpu)],
                    Src::Gpu => vec![("GPU", gpu)],
                    Src::Both => vec![("CPU", cpu), ("GPU", gpu)],
                };
                // the operating point sits at whichever temperature is driving the fan
                let driver = markers.iter().map(|m| m.1).filter(|t| t.is_finite()).max_by(|a, b| tune::curve_at(pts, *a).total_cmp(&tune::curve_at(pts, *b)));
                let c = Curve { key: n, temps: tune::FAN_TEMP, pcts: (FAN_MIN, 100), markers, op: driver.zip(live.map(|p| p as f32)), height: curve_h(ui, 200.0) + if curve { extra } else { 0.0 } };
                curve_editor(ui, pts, &c, f, drag);
            }
        }
    });
}

/// Whether a case fan can follow a graphics card here: on Windows the service that sets them can only read NVIDIA's.
fn gpu_drives(data: &Shared) -> bool {
    if cfg!(windows) { data.info.gpu_makers[1] } else { data.now.v[m::GPU_EDGE].is_finite() || data.now.gpu_asleep }
}

/// The graphics card temperature for a case fan's curve: what the background service, when it runs the fan (`live`), last
/// followed. That's the hottest card's, not always the one shown. None while all of them sleep or can't be read.
fn fan_gpu_c(helper: Option<&Value>, live: bool, shown: f32) -> f32 {
    let fresh = helper.filter(|h| live && h["at"].as_u64().is_some_and(|at| tune::unix_now().abs_diff(at) <= 3));
    match fresh.and_then(|h| h.get("gpu_c")) {
        Some(c) => c.as_f64().filter(|c| *c > 0.0).map_or(f32::NAN, |c| c as f32),
        None => shown,
    }
}

/// A name dialog's text box; true when Enter was pressed in it. It takes the focus when nothing has it (a widget
/// behind the dialog loses it). Taking it every frame would undo Enter before it's noticed here, and keep Tab from the
/// dialog's buttons.
pub(super) fn name_box(ui: &mut Ui, edit: egui::TextEdit) -> bool {
    let edit = ui.add(edit.desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)));
    let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if ui.memory(|m| m.focused().is_none()) {
        edit.request_focus();
    }
    enter
}

/// The box that names a fan input, on this page and on Sensors. `TuneUi::renaming` opens it.
pub fn rename_dialog(app: &mut App, ui: &mut Ui) {
    let Some((key, mut text)) = app.tuning.renaming.take() else { return };
    let resp = modal("fan-name").show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(format!("Rename fan header {}", key.rsplit('/').next().unwrap_or(&key))).font(semibold(TITLE)).color(pal().text));
        ui.add_space(4.0);
        ui.label(RichText::new("For example “AIO pump” or “Rear exhaust”. Leave it empty for the default name.").font(regular(BODY)).color(pal().text2));
        ui.add_space(14.0);
        let enter = name_box(ui, egui::TextEdit::singleline(&mut text).char_limit(40));
        ui.add_space(18.0);
        let mut done = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if button(ui, None, "Save", Kind::Primary).clicked() || enter {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    if resp.inner == Some(true) {
        let name = text.trim().to_string();
        if name.is_empty() {
            app.settings.fan_names.remove(&key);
        } else {
            app.settings.fan_names.insert(key, name);
        }
        app.sync_settings();
    } else if resp.inner.is_none() && !resp.should_close() {
        app.tuning.renaming = Some((key, text));
    }
}

/// What a curve editor draws besides the curve.
struct Curve {
    /// Which editor this is, for dragging: 0 = GPU fan, n = case-fan header n.
    key: u8,
    temps: (i64, i64),
    /// Fan speeds allowed; anything under the minimum is shaded.
    pcts: (i64, i64),
    /// Live temperatures (label, °C) drawn as dashed lines.
    markers: Vec<(&'static str, f32)>,
    /// The fan's live operating point (°C, %).
    op: Option<(f32, f32)>,
    height: f32,
}

/// Draggable fan curve with the live temperatures marked, plus exact number boxes. Returns true if `pts` changed.
fn curve_editor(ui: &mut Ui, pts: &mut [[i64; 2]], cv: &Curve, f: bool, drag: &mut Option<(u8, usize)>) -> bool {
    let (tlo, thi) = cv.temps;
    let (plo, phi) = cv.pcts;
    let before = pts.to_vec();
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), cv.height), Sense::click_and_drag());
    let plot = Rect::from_min_max(rect.min + vec2(40.0, 10.0), rect.max - vec2(10.0, 24.0));
    let x = |c: f32| plot.left() + (c - tlo as f32) / (thi - tlo) as f32 * plot.width();
    let y = |pct: f32| plot.bottom() - pct / 100.0 * plot.height();
    let p = ui.painter();

    // grid, the disallowed band under the minimum, labels
    if plo > 0 {
        p.rect_filled(Rect::from_min_max(pos2(plot.left(), y(plo as f32)), plot.max), 0, pal().well);
    }
    for pct in [0, 25, 50, 75, 100] {
        let yy = y(pct as f32).round() + 0.5;
        p.hline(plot.x_range(), yy, Stroke::new(1.0, pal().grid));
        p.text(pos2(plot.left() - 8.0, yy), Align2::RIGHT_CENTER, format!("{pct}%"), regular(SMALL), pal().text3);
    }
    let mut c = ((tlo + 9) / 10) * 10;
    while c <= thi {
        let xx = x(c as f32).round() + 0.5;
        p.vline(xx, plot.y_range(), Stroke::new(1.0, pal().grid.gamma_multiply(0.6)));
        p.text(pos2(xx, plot.bottom() + 6.0), Align2::CENTER_TOP, format!("{}°", num(temp_val(c as f32, f), 0)), regular(SMALL), pal().text3);
        c += 10;
    }

    // curve with a wash beneath, flat beyond the first and last points
    let mut line: Vec<egui::Pos2> = vec![pos2(plot.left(), y(pts[0][1] as f32))];
    line.extend(pts.iter().map(|q| pos2(x(q[0] as f32), y(q[1] as f32))));
    line.push(pos2(plot.right(), y(pts.last().map_or(100, |q| q[1]) as f32)));
    let mut mesh = Mesh::default();
    for (i, q) in line.iter().enumerate() {
        mesh.colored_vertex(*q, pal().accent.gamma_multiply(0.28));
        mesh.colored_vertex(pos2(q.x, plot.bottom()), pal().accent.gamma_multiply(0.02));
        if i > 0 {
            let b = 2 * i as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b, b + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(line, PathStroke::new(2.0, pal().accent_fg)));

    // live temperatures; labels go wherever the curve isn't. With two, the cooler one's label sits left of its
    // line and the hotter one's right, so they can't overlap.
    let mut marks: Vec<_> = cv.markers.iter().filter(|m| m.1.is_finite()).collect();
    marks.sort_by(|a, b| a.1.total_cmp(&b.1));
    let pair = marks.len() == 2;
    for (i, (label, t)) in marks.into_iter().enumerate() {
        let hx = x(t.clamp(tlo as f32, thi as f32));
        p.extend(Shape::dashed_line(&[pos2(hx, plot.top()), pos2(hx, plot.bottom())], Stroke::new(1.5, pal().text2), 6.0, 4.0));
        let right = if pair { i == 0 } else { hx > plot.center().x };
        let dx = if right { -6.0 } else { 6.0 };
        let low = tune::curve_at(pts, *t) > 55.0;
        let (ly, valign) = if low { (y(plo.max(0) as f32) - 6.0, egui::Align::Max) } else { (plot.top() + 4.0, egui::Align::Min) };
        let anchor = Align2([if right { egui::Align::Max } else { egui::Align::Min }, valign]);
        p.text(pos2(hx + dx, ly), anchor, format!("{label} {}", temp(*t, f)), medium(SMALL), pal().text);
    }

    // dragging
    let to_point = |pos: egui::Pos2| -> (i64, i64) {
        let c = tlo as f32 + (pos.x - plot.left()) / plot.width() * (thi - tlo) as f32;
        let pct = (plot.bottom() - pos.y) / plot.height() * 100.0;
        (c.round() as i64, pct.round() as i64)
    };
    let screen = |q: [i64; 2]| pos2(x(q[0] as f32), y(q[1] as f32));
    if resp.drag_started()
        && let Some(ptr) = resp.interact_pointer_pos()
    {
        let near = pts.iter().enumerate().map(|(i, q)| (i, screen(*q).distance(ptr))).filter(|(_, d)| *d < 18.0).min_by(|a, b| a.1.total_cmp(&b.1));
        *drag = near.map(|(i, _)| (cv.key, i));
    }
    let mine = drag.filter(|d| d.0 == cv.key).map(|d| d.1);
    if mine.is_some() && (!resp.dragged() || mine.is_some_and(|i| i >= pts.len())) {
        *drag = None; // also clears a drag that ended while the editor wasn't drawn
    }
    let held = drag.filter(|d| d.0 == cv.key).map(|d| d.1);
    let hover_pt = resp.hover_pos().and_then(|ptr| pts.iter().position(|q| screen(*q).distance(ptr) < 18.0));
    if let (Some(i), Some(ptr)) = (held, resp.interact_pointer_pos()) {
        let (c, pct) = to_point(ptr);
        let tmin = if i == 0 { tlo } else { pts[i - 1][0] + 1 };
        let tmax = if i + 1 == pts.len() { thi } else { pts[i + 1][0] - 1 };
        let pmin = if i == 0 { plo } else { pts[i - 1][1].max(plo) };
        let pmax = if i + 1 == pts.len() { phi } else { pts[i + 1][1].min(phi) };
        pts[i] = [c.clamp(tmin, tmax.max(tmin)), pct.clamp(pmin, pmax.max(pmin))];
    }
    if hover_pt.is_some() || held.is_some() {
        ui.ctx().set_cursor_icon(if held.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
    }
    let p = ui.painter();
    for (i, q) in pts.iter().enumerate() {
        let c = screen(*q);
        let active = held == Some(i) || hover_pt == Some(i);
        p.circle_filled(c, if active { 9.0 } else { 7.5 }, pal().card);
        p.circle(c, if active { 7.5 } else { 6.0 }, if active { pal().accent_fg } else { pal().card }, Stroke::new(2.5, pal().accent_fg));
        if active {
            let label = format!("{} → {}%", temp(q[0] as f32, f), q[1]);
            let g = galley(p, label, medium(SMALL), pal().text);
            let bx = Rect::from_center_size(c - vec2(0.0, 26.0), g.size() + vec2(16.0, 10.0));
            let bx = bx.translate(vec2((plot.left() - bx.left()).max(0.0) + (plot.right() - bx.right()).min(0.0), (plot.top() - bx.top()).max(0.0)));
            p.rect(bx, 7, pal().raised, Stroke::new(1.0, pal().border_hi), egui::StrokeKind::Inside);
            p.galley(bx.center() - g.size() / 2.0, g, pal().text);
        }
    }
    // the fan's live operating point, over the handles so it never hides under one
    if let Some((t, pct)) = cv.op {
        let op = pos2(x(t.clamp(tlo as f32, thi as f32)), y(pct.clamp(0.0, 100.0)));
        p.circle_filled(op, 6.0, pal().card);
        p.circle_filled(op, 4.0, gpu_color());
    }

    // exact values: also the keyboard-accessible way to edit the curve
    ui.add_space(8.0);
    let n = pts.len();
    let label_w = 96.0;
    let cell = ((ui.available_width() - label_w) / n as f32).floor();
    for row in 0..2 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().button_padding.x = 4.0; // "100%" in a fifth of the narrowest column
            let (lr, _) = ui.allocate_exact_size(vec2(label_w, 30.0), Sense::hover());
            ui.painter().text(lr.left_center(), Align2::LEFT_CENTER, if row == 0 { "Temperature" } else { "Fan speed" }, regular(SMALL), pal().text2);
            for i in 0..n {
                let (lo, hi) = if row == 0 {
                    (if i == 0 { tlo } else { pts[i - 1][0] + 1 }, if i + 1 == n { thi } else { pts[i + 1][0] - 1 })
                } else {
                    (if i == 0 { plo } else { pts[i - 1][1].max(plo) }, if i + 1 == n { phi } else { pts[i + 1][1].min(phi) })
                };
                // clamping on draw would turn an all-zero GPU curve into a flat 15% one, so only edits are clamped (below)
                let mut dv = egui::DragValue::new(&mut pts[i][row]).range(lo..=hi.max(lo)).clamp_existing_to_range(false).speed(0.25);
                dv = match (row, f) {
                    (0, true) => dv.custom_formatter(|c, _| format!("{:.0}°", c * 1.8 + 32.0)).custom_parser(|s| s.trim().trim_end_matches(['°', 'F']).parse::<f64>().ok().map(|x| ((x - 32.0) / 1.8).round())),
                    (0, false) => dv.suffix("°"),
                    _ => dv.suffix("%"),
                };
                if ui.add_sized([cell - 6.0, 30.0], dv).on_hover_text(format!("Point {}", i + 1)).changed() {
                    pts[i][row] = pts[i][row].clamp(lo, hi.max(lo)); // egui clamps typing and dragging, not arrow keys or screen readers
                }
                ui.add_space(6.0);
            }
        });
        ui.add_space(4.0);
    }
    pts != before.as_slice()
}

/// True when its "Apply again" was clicked (`again`: see `apply_again`).
fn guard_card(ui: &mut Ui, t: &mut Tune, data: &Shared, setup_needed: bool, again: Option<bool>, extra: f32) -> bool {
    card_taller(ui, extra, |ui| {
        ui.horizontal(|ui| {
            card_title(ui, icon::SHIELD_CHECK, "Tune guard", "");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut on = t.guard.unwrap_or(true);
                if toggle(ui, &mut on, "Tune guard").changed() {
                    t.guard = Some(on);
                }
            });
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Checks every 10 seconds that the GPU and CPU still have your settings and puts them back if they were dropped, for example by a resume from sleep. After a GPU reset it leaves clocks and voltage at stock, as they most likely caused it.").font(regular(SMALL)).color(pal().text2));
        ui.add_space(8.0);
        let wanted = data.tune_saved.as_ref().ok().and_then(|saved| saved.get("guard")?.as_bool()).unwrap_or(true);
        let status = guard_status(data.helper.as_ref(), setup_needed, wanted);
        ui.label(RichText::new(status).font(regular(SMALL)).color(pal().text3));
        let paused = data.helper.as_ref().is_some_and(|h| h["guard_paused"].as_bool() == Some(true));
        paused && apply_again(ui, data, again)
    })
}

/// What the tune guard is doing. `wanted`: the saved tune has it on.
fn guard_status(helper: Option<&Value>, setup_needed: bool, wanted: bool) -> String {
    match helper {
        None if setup_needed => "Starts working after setup.".to_string(),
        None => "Background service not running.".to_string(),
        Some(h) if h["guard_paused"].as_bool() == Some(true) => "Paused: the tune kept reverting. Apply again to retry.".to_string(),
        // (the service starts counting anew whenever the tune is applied)
        Some(h) if h["guard"].as_bool() == Some(true) => match h["restores"].as_u64().unwrap_or(0) {
            0 => "Watching. Nothing has needed fixing since the tune was last applied.".to_string(),
            n => format!("Restored your tune {n} time{} since it was last applied (last: {}).", if n == 1 { "" } else { "s" }, h["last_drift"].as_str().unwrap_or("settings")),
        },
        Some(_) if wanted => "Nothing to watch: Cinder hasn't changed this card or the processor.".to_string(),
        Some(_) => "Off.".to_string(),
    }
}

/// Apply/Discard bar docked under the page (outside the scroll area, so it never covers a control) while the
/// editor has unapplied changes.
pub fn footer(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let dirty = app.tuning.draft != app.tuning.base;
    if !dirty && app.busy.is_none() {
        return;
    }
    let ctx = ui.ctx().clone();
    let changed = match (&app.tuning.draft, &app.tuning.base) {
        (Some(d), Some(b)) => d.changes(b),
        _ => Vec::new(),
    };
    let text = match (app.busy, changed.len()) {
        (Some(busy), _) => busy.to_string(),
        (None, 1..=3) => format!("Unsaved: {}", changed.join(", ")),
        (None, n) => format!("{n} unsaved changes"),
    };
    match save_bar(ui, "tune-footer", &text, app.busy.is_none(), true) {
        Some(true) => apply(app, &ctx, data),
        Some(false) => app.tuning.draft = app.tuning.base.clone(),
        None => {}
    }
}

fn apply(app: &mut App, ctx: &egui::Context, data: &mut Shared) {
    let Some(draft) = app.tuning.draft.clone() else { return };
    let base = data.tune_saved.clone().unwrap_or_default();
    let cfg = cfg_to_save(&draft, &base, data, app.settings.nvidia_tuning);
    if !keep_unreadable(&settings::tune_path(), data.tune_saved.is_ok()) {
        return app.toast("The tune wasn't saved or applied: the old tune file can't be read, and Cinder couldn't keep a copy of it. Check that Cinder's settings folder isn't read-only.", false);
    }
    // Windows with graphics tuning off: the editor holds no graphics settings, so the file's are kept
    let file = if cfg!(windows) && !crate::app::gpu_tuning() { without_gpu_of(tune::load_config(&settings::tune_path(), None).unwrap_or_default(), &cfg) } else { cfg.clone() };
    match settings::save_atomic(&settings::tune_path(), serde_json::to_string_pretty(&Value::Object(file)).unwrap_or_default().as_bytes()) {
        Ok(()) => {
            app.tuning.cpu.applying(&base, &cfg, &app.settings.cpu_presets);
            app.tuning.base = Some(draft);
            data.tune_saved = Ok(cfg); // the sampler re-reads the file later; don't let the editor snap back meanwhile
            app.apply_tune(ctx);
        }
        Err(e) => app.toast(format!("Couldn't save the tune: {e}"), false),
    }
}

/// Before Apply writes the tune at `path`: one that can't be read (`readable`: what the editor was loaded from could) is
/// kept beside it, like Cinder's other files. False when that didn't work: then it must not be replaced.
fn keep_unreadable(path: &std::path::Path, readable: bool) -> bool {
    let fine = readable && tune::load_config(path, Some(tune::my_uid())).is_ok(); // it may have changed since
    fine || !path.exists() || settings::set_aside(path, &path.with_extension("bad.json"), std::fs::rename)
}

/// The saved tune `base` with the editor's settings, each maker's named after its card.
fn cfg_to_save(draft: &Tune, base: &Cfg, data: &Shared, nvidia: bool) -> Cfg {
    let mut cfg = draft.to_cfg(base);
    // with no NVIDIA settings saved, the card named is just the one shown at an earlier Apply: new ones are for this one
    if nvidia && data.nv.is_some() && !tune::NV_KEYS.iter().any(|k| base.contains_key(*k)) {
        cfg.remove("nv_pci");
        cfg.remove("nv_id");
    }
    nv_gate(&mut cfg, data.nv.as_ref(), nvidia);
    amd_gate(&mut cfg, data.tune.as_ref());
    cfg
}

/// `file` with its processor and case-fan settings replaced by `cfg`'s and the graphics card's left alone.
fn without_gpu_of(mut file: Cfg, cfg: &Cfg) -> Cfg {
    file.retain(|k, _| !crate::sampler::not_gpu(k));
    file.extend(crate::sampler::without_gpu(cfg));
    file
}

/// Names the card the AMD settings in `cfg` are for (`st`, the one here), so they aren't applied to one that's put in
/// later. Settings made for another card stay that card's; without any there's no card to name.
fn amd_gate(cfg: &mut Cfg, st: Option<&State>) {
    if !tune::has_amd(cfg) {
        cfg.remove("amd_id");
    } else if let Some(st) = st.filter(|st| !st.id.is_empty() && !tune::amd_other_card(cfg, &st.id)) {
        cfg.insert("amd_id".into(), Value::from(st.id.as_str()));
    }
}

/// The root helper (and the Windows task) ignores NVIDIA settings unless its switch was on when the tune was
/// saved, and tunes the card named here (`nv`, the one shown), by address and model. Settings saved for another card
/// stay that card's. Switching off keeps the values for switching on again. True if `cfg` changed.
fn nv_gate(cfg: &mut Cfg, nv: Option<&NvState>, on: bool) -> bool {
    let gate = |c: &Cfg| (c.get("nvidia_alpha").cloned(), c.get("nv_pci").cloned(), c.get("nv_id").cloned());
    let before = gate(cfg);
    match (nv, on) {
        (Some(nv), true) if !tune::nv_other_card(cfg, nv) => {
            cfg.insert("nvidia_alpha".into(), Value::Bool(true));
            cfg.insert("nv_pci".into(), Value::from(nv.pci.as_str()));
            if nv.id.is_empty() { cfg.remove("nv_id") } else { cfg.insert("nv_id".into(), Value::from(nv.id.as_str())) };
        }
        // another card is shown (or none can be read): the saved NVIDIA tune goes on as it is
        (_, true) if cfg.contains_key("nv_pci") => {
            cfg.insert("nvidia_alpha".into(), Value::Bool(true));
        }
        (_, true) => {}
        (_, false) => {
            cfg.remove("nvidia_alpha");
        }
    }
    gate(cfg) != before
}

/// NVIDIA tuning was switched on or off in Settings. Off: the background service stops applying it and hands the fans
/// back; what it already set stays until the PC restarts (on Windows its task is removed, which sets the card back to
/// stock). On: a saved NVIDIA
/// tune goes back on. While Cinder is busy the switch flips back, so it never says off while the card is still tuned.
pub fn nvidia_switched(app: &mut App, ctx: &egui::Context, data: &mut Shared) {
    let on = app.settings.nvidia_tuning;
    if app.busy.is_some() {
        app.settings.nvidia_tuning = !on;
        app.toast("Cinder is busy. Try again in a moment.", false);
        return;
    }
    let was = crate::app::gpu_tuning();
    crate::app::WIN_NVIDIA.store(cfg!(windows) && on && app.safe.is_none(), std::sync::atomic::Ordering::Relaxed);
    let nv = data.nv.clone();
    app.ctl.refresh_tune.store(true, std::sync::atomic::Ordering::Release);
    // from the file: on Windows `data` doesn't have it while tuning is off or in safe mode
    data.tune_saved = tune::load_config(&settings::tune_path(), Some(tune::my_uid()));
    if let Ok(mut cfg) = data.tune_saved.clone()
        && (!on || tune::NV_KEYS.iter().any(|k| cfg.contains_key(*k)))
        && nv_gate(&mut cfg, nv.as_ref(), on)
    {
        match settings::save_atomic(&settings::tune_path(), serde_json::to_string_pretty(&Value::Object(cfg.clone())).unwrap_or_default().as_bytes()) {
            Ok(()) => {
                data.tune_saved = Ok(cfg);
                // on Windows a running task notices the file; without one the Tuning page offers setup
                if !cfg!(windows) {
                    app.apply_tune(ctx);
                }
            }
            Err(e) => app.toast(format!("Couldn't save the tune: {e}"), false),
        }
    }
    gpu_switched_on(app, data, was);
    // the task may serve another Windows account's tune: that one stays
    #[cfg(windows)]
    if !on && crate::nvtask::status()["nv_other"] != true {
        app.nvidia_task(ctx, false);
    }
}

/// Graphics tuning may just have been switched on (`was`: it was on before). While it was off the editor held no graphics
/// settings: unsaved changes in it get the file's, or the next Apply would delete those.
pub fn gpu_switched_on(app: &mut App, data: &mut Shared, was: bool) {
    if was || !crate::app::gpu_tuning() {
        return;
    }
    data.tune_saved = tune::load_config(&settings::tune_path(), Some(tune::my_uid()));
    if let Ok(saved) = &data.tune_saved {
        fill_gpu(app, &Tune::from_cfg(saved));
    }
}

fn fill_gpu(app: &mut App, saved: &Tune) {
    for t in [&mut app.tuning.draft, &mut app.tuning.base].into_iter().flatten() {
        *t = t.with_gpu(saved, [true; 2]);
    }
}

/// Whether a profile or a preset may be saved under `name`. "Stock" is what test results and game sessions call the
/// processor or the graphics card with no tune.
fn name_ok(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty() && !name.eq_ignore_ascii_case("stock")
}

fn preset_dialog(app: &mut App, ui: &mut Ui, data: &Shared) {
    if !app.tuning.naming {
        return;
    }
    // the Processor tab saves a profile of the processor's settings, the Graphics tab a preset of the card's
    let cpu = app.tuning.tab == 1;
    let resp = modal("preset-name").show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(if cpu { "Save as profile" } else { "Save as preset" }).font(semibold(TITLE)).color(pal().text));
        ui.add_space(4.0);
        let what = if cpu { "Saves the processor's power limits, clock limits, boost and energy preference in the editor." } else { "Saves the power, clock, voltage and fan settings in the editor." };
        ui.label(RichText::new(what).font(regular(BODY)).color(pal().text2));
        ui.add_space(14.0);
        let enter = name_box(ui, egui::TextEdit::singleline(&mut app.tuning.preset_name));
        ui.add_space(18.0);
        let mut done = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let name_ok = name_ok(&app.tuning.preset_name);
            if ui.add_enabled_ui(name_ok, |ui| button(ui, None, "Save", Kind::Primary)).inner.clicked() || (enter && name_ok) {
                done = Some(true);
            }
            if button(ui, None, "Cancel", Kind::Secondary).clicked() {
                done = Some(false);
            }
        });
        done
    });
    let save = resp.inner == Some(true);
    if save && let Some(d) = &app.tuning.draft {
        let name: String = app.tuning.preset_name.trim().chars().take(if cpu { 40 } else { usize::MAX }).collect();
        let (list, mut cfg, what) = if cpu { (&mut app.settings.cpu_presets, d.cpu_only(), "profile") } else { (&mut app.settings.presets, d.gpu_only(makers(data)), "preset") };
        // saving over a preset leaves what it holds for the other maker's card
        if !cpu && let Some(old) = list.iter().find(|p| p.name == name) {
            cfg.extend(gpu_part(old.cfg.clone(), makers(data).map(|shown| !shown)));
        }
        list.retain(|p| p.name != name);
        list.push(Preset { name: name.clone(), cfg });
        app.sync_settings();
        app.toast(format!("Saved {what} “{name}”"), true);
    }
    if resp.inner.is_some() || resp.should_close() {
        app.tuning.naming = false;
    }
}


/// Made-up graphics cards and case fans for the screenshots and the layout tests, on top of `cputune::demo`, which
/// brings the readings: an AMD card with every control (`nvidia`: an NVIDIA card instead), and five fan headers with
/// every kind of rule. Call with the shared data locked, then show `Page::Tuning`.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, nvidia: bool) {
    super::cputune::demo(app, data);
    let full = State {
        id: "demo".into(), power_w: Some(330), sclk_max: Some(2650), mclk_max: Some(1300), voltage_offset_mv: Some(-60), profile: Some(1), zero_rpm: Some(true), fan_min_pwm: Some(20),
        fan_curve: vec![[40, 22], [55, 34], [68, 48], [80, 70], [92, 100]], power_range: Some((200, 400)), power_default: Some(355), sclk_range: Some((500, 3000)), mclk_range: Some((97, 1500)), vo_range: Some((-200, 0)),
        fan_min_range: Some((15, 100)), fan_temp_range: Some((25, 110)), fan_pct_range: Some((15, 100)), profiles: vec![(1, "3D_FULL_SCREEN".into())], ..Default::default()
    };
    data.info.gpu_name = "Example Graphics 9000".into();
    data.tune_card = data.info.gpu_name.clone();
    data.info.fan_headers = vec![1, 2, 3, 4, 5];
    data.info.fan_ctl = data.info.fan_headers.clone();
    for (i, x) in [(m::GPU_EDGE, 58.0), (m::GPU_HOT, 71.0), (m::GPU_W, 247.0), (m::GPU_SCLK, 2415.0), (m::GPU_FAN, 1380.0), (m::GPU_FAN_PCT, 52.0), (m::FAN1, 890.0), (m::FAN1 + 1, 1120.0), (m::FAN1 + 2, 1340.0), (m::FAN1 + 3, 760.0), (m::FAN1 + 4, 2480.0)] {
        data.now.v[i] = x;
    }
    let curve = |src| FanRule::Curve(src, FAN_CURVE_DEFAULT.to_vec());
    let mut t = Tune { power_w: Some(330), sclk_max: Some(2650), voltage_offset_mv: Some(-60), fans: [(1, curve(Src::Both)), (2, curve(Src::Cpu)), (4, FanRule::Fixed(45))].into_iter().collect(), ..Tune::from_cfg(data.tune_saved.as_ref().unwrap_or(&Cfg::new())) };
    (data.tune, data.nv) = (Some(full), None);
    if nvidia {
        t = Tune { nv_power_w: Some(280), nv_core_offset: Some(90), ..t.stock_gpu([true, true]) };
        (data.tune, data.nv) = (None, Some(NvState { pci: "0000:01:00.0".into(), id: "demo".into(), power_w: Some(280), power_range: Some((100, 400)), power_default: Some(320), core_range: Some((-200, 1000)), core_offset: Some(90), mem_range: Some((-500, 1500)), mem_offset: Some(0), fan_range: Some((30, 100)), fans: 2 }));
    }
    app.settings.nvidia_tuning = nvidia;
    app.settings.fan_names = [("1", "Front intake"), ("2", "Radiator"), ("4", "Rear exhaust")].map(|(n, name)| (n.to_string(), name.to_string())).into_iter().collect();
    app.settings.presets = vec![Preset { name: "Quiet".into(), cfg: Tune { power_w: Some(280), ..Default::default() }.to_cfg(&Cfg::new()) }];
    data.tune_saved = Ok(t.to_cfg(&Cfg::new()));
    if let Some(h) = &mut data.helper {
        h["fans"] = json!({"1": 61, "2": 48, "4": 45});
        h["gpu_c"] = json!(58);
    }
    (app.tuning.draft, app.tuning.base, app.tuning.tab) = (None, None, 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_fans_go_to_the_shortest_column() {
        let (board, fixed, curve) = (None, Some(false), Some(true));
        let demo = [curve, curve, board, fixed, board];
        assert_eq!(fan_cols(&demo, 1), [vec![0, 1, 2, 3, 4]]);
        assert_eq!(fan_cols(&demo, 2), [vec![0, 2, 4], vec![1, 3]]);
        assert_eq!(fan_cols(&demo, 3), [vec![0], vec![1], vec![2, 3, 4]]);
        // never more columns than fans, and every fan in one of them
        assert_eq!(fan_cols(&[curve], 3), [vec![0]]);
        assert_eq!(fan_cols(&[board; 8], 3), [vec![0, 3, 6], vec![1, 4, 7], vec![2, 5]]);
        assert_eq!([624.0, 799.0, 800.0, 1024.0, 1204.0, 1400.0, 2264.0].map(fit_cols), [1, 1, 2, 2, 2, 3, 3]);
    }

    #[test]
    fn the_cards_hold_their_text_at_every_width_and_end_level() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut app = App::build(&ctx, false, None);
        app.setup_needed = false;
        let mut data = Shared::default();
        for (nvidia, tab, curve) in [(false, 0, false), (true, 0, false), (true, 0, true), (false, 1, false), (false, 2, false)] {
            if tab == 2 && cfg!(windows) {
                continue; // case fans are Linux only: Windows has no such part, and shows the processor's
            }
            // (the made-up settings of the demo; nothing is saved)
            demo(&mut app, &mut data, nvidia);
            app.tuning.tab = tab;
            if curve {
                data.tune_saved.as_mut().unwrap().insert("nv_fan_curve".into(), json!(FAN_CURVE_DEFAULT));
            }
            if tab == 2 {
                for w in [624.0, 824.0, 964.0, 1024.0, 1204.0, 1624.0, 2264.0] {
                    let cards = crate::pages::tests::held(&ctx, &mut app, &mut data, show, w);
                    let bottom = cards.iter().map(|c| c.bottom()).fold(0.0, f32::max);
                    let level = cards.iter().filter(|c| (c.bottom() - bottom).abs() < 1.5).count();
                    assert_eq!(level, fit_cols(w), "{w}: {cards:?}");
                }
                continue;
            }
            for w in [624.0, 800.0, 824.0, 964.0, 1024.0, 1204.0, 1400.0, 1624.0, 2264.0] {
                crate::pages::tests::held(&ctx, &mut app, &mut data, show, w);
            }
        }
    }

    /// Some RDNA3 cards report every OD_FAN_CURVE point as 0 °C 0 % until a custom curve is set. Just drawing the
    /// GPU fan card must not turn that into a curve the next Apply saves.
    #[test]
    fn zeroed_gpu_fan_curve_stays_unsaved() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let st = State { fan_curve: vec![[0, 0]; 5], fan_temp_range: Some((25, 100)), fan_pct_range: Some((15, 100)), ..Default::default() };
        let (mut t, data) = (Tune::default(), Shared::default());
        for _ in 0..3 {
            // dropping the output with its font upload unapplied asserts in debug builds
            ctx.run_ui(Default::default(), |ui| fan_card(ui, &mut t, &st, &data, false, &mut None, 0.0)).textures_delta.clear();
        }
        assert_eq!(t.fan_curve, None);
        // nor is a saved curve that doesn't fit this GPU's ranges rewritten behind the user's back
        let mut t = Tune { fan_curve: Some(vec![[0, 0]; 5]), ..Default::default() };
        ctx.run_ui(Default::default(), |ui| fan_card(ui, &mut t, &st, &data, false, &mut None, 0.0)).textures_delta.clear();
        assert_eq!(t.fan_curve, Some(vec![[0, 0]; 5]));
        // the editor starts from the default curve instead, inside the GPU's ranges
        assert_eq!(curve_seed(&st.fan_curve, (25, 100), (15, 100)), FAN_CURVE_DEFAULT.to_vec());
        assert_eq!(curve_seed(&st.fan_curve, (35, 100), (15, 90)), vec![[35, 30], [45, 40], [60, 60], [70, 85], [80, 90]]);
        let gpus = vec![[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]];
        assert_eq!(curve_seed(&gpus, (25, 100), (15, 100)), gpus);
        assert_eq!(curve_seed(&st.fan_curve, (100, 25), (15, 100)).len(), 5); // a reversed range from a driver can't panic
    }

    /// The bar with Apply is only there while something is changed in the editor.
    #[test]
    fn a_paused_guard_has_the_button_its_text_names() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // (the button, and that it ends a hold after a crash)
        let drawn = |paused: bool, held: bool, again: Option<bool>| {
            let (mut t, mut data) = (Tune::default(), Shared::default());
            data.helper = Some(json!({"guard": true, "guard_paused": paused, "safe_start": held}));
            let mut out = ctx.run_ui(Default::default(), |ui| assert!(!guard_card(ui, &mut t, &data, false, again, 0.0)));
            out.textures_delta.clear();
            ["Apply again", HOLD_ENDS].map(|what| out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text().ends_with(what))))
        };
        assert_eq!([drawn(true, false, Some(true)), drawn(true, false, Some(false)), drawn(true, false, None), drawn(false, false, Some(true))], [[true, false], [true, false], [false; 2], [false; 2]]);
        assert_eq!([drawn(true, true, Some(true)), drawn(true, true, None), drawn(false, true, Some(true))], [[true; 2], [false; 2], [false; 2]]);
    }

    /// An NVIDIA card can be tuned on Linux too, also when its controls can't be read right now.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_nvidia_card_without_controls_isnt_told_tuning_is_for_amd() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut said = |on: bool, page: fn(&mut App, &mut Ui, &mut Shared), wants: &str| {
            app.settings.nvidia_tuning = on;
            let texts = crate::pages::tests::texts(&ctx, &mut app, page);
            assert!(texts.iter().any(|t| t.contains(wants)) && !texts.iter().any(|t| t.contains("AMD Radeon") || t.contains("restart Cinder")), "{wants}: {texts:?}");
        };
        fn sleeping(data: &mut Shared) {
            (data.info.gpu_driver, data.now.gpu_asleep) = ("NVIDIA 570.86".into(), true);
        }
        let asleep: fn(&mut App, &mut Ui, &mut Shared) = |app, ui, data| {
            sleeping(data);
            gpu_tab(app, ui, data, &mut Tune::default());
        };
        said(true, asleep, "The graphics card is asleep");
        said(false, asleep, "GPU tuning is off");
        said(true, |app, ui, data| {
            sleeping(data);
            data.tune_saved = Ok(serde_json::from_value(json!({"nvidia_alpha": true, "nv_pci": "0000:01:00.0"})).unwrap());
            gpu_tab(app, ui, data, &mut Tune::default());
        }, "The graphics card is asleep");
        said(true, |app, ui, data| {
            data.info.missing = vec!["No CPU temperature driver".into(), "NVIDIA readings are off in safe mode".into()];
            gpu_tab(app, ui, data, &mut Tune::default());
        }, "NVIDIA readings are off in safe mode.");
    }

    /// On a PC with two cards the one that's tuned can be another than the one Cinder shows.
    #[test]
    fn the_tuned_card_is_named_beside_its_settings() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let (mut t, mut data) = (Tune::default(), Shared::default());
        data.info.gpu_name = "Example Radeon RX 7900 XTX".into();
        data.tune_card = "Example Radeon RX 7600".into();
        let mut out = ctx.run_ui(Default::default(), |ui| {
            power_card(ui, &mut t, &State::default(), &data, 0.0);
            fan_card(ui, &mut t, &State::default(), &data, false, &mut None, 0.0);
        });
        out.textures_delta.clear();
        let named = out.shapes.iter().filter(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == data.tune_card)).count();
        assert_eq!(named, 2);
    }

    #[test]
    fn an_amd_tune_names_its_card() {
        let old = State { id: "1002744c:1da2e471".into(), ..Default::default() };
        let new = State { id: "10027550:1da2e489".into(), ..Default::default() };
        let mut cfg: Cfg = serde_json::from_value(json!({"voltage_offset_mv": -75, "cpu_pl1_w": 125})).unwrap();
        amd_gate(&mut cfg, None); // the card sleeps: named by a later Apply
        assert!(!cfg.contains_key("amd_id"));
        amd_gate(&mut cfg, Some(&old));
        assert_eq!(cfg["amd_id"], "1002744c:1da2e471");
        assert_eq!(gpu_label(&cfg, &[Preset { name: "Quiet".into(), cfg: serde_json::from_value(json!({"voltage_offset_mv": -75})).unwrap() }], [true; 2]), "Quiet");
        // an Apply with another card in the PC (a processor setting, say) doesn't hand it the tune
        amd_gate(&mut cfg, Some(&new));
        assert!(tune::amd_other_card(&cfg, &new.id) && !tune::amd_other_card(&cfg, &old.id));
        // the user's choice does, or starts over; the processor's settings stay
        let kept = for_this_card(&cfg, &new, true);
        assert!(!tune::amd_other_card(&kept, &new.id) && kept.len() == 3 && kept["voltage_offset_mv"] == -75);
        assert_eq!(Value::Object(for_this_card(&cfg, &new, false)), json!({"cpu_pl1_w": 125}));
        // back at stock there's no card to name
        cfg.remove("voltage_offset_mv");
        amd_gate(&mut cfg, Some(&old));
        assert_eq!(Value::Object(cfg), json!({"cpu_pl1_w": 125}));
    }

    #[test]
    fn the_graphics_tab_shows_what_the_card_has() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        // a card without fan files, whose saved tune is its own
        let page: fn(&mut App, &mut Ui, &mut Shared) = |app, ui, data| {
            data.tune = Some(State { id: "100273bf:1da2e471".into(), mclk_range: Some((97, 1500)), mclk_max: Some(1000), ..Default::default() });
            data.tune_saved = Ok(serde_json::from_value(json!({"mclk_max": 1000, "amd_id": "100273bf:1da2e471"})).unwrap());
            app.tuning.draft = Some(Tune::default());
            header_actions(app, ui, data);
            gpu_tab(app, ui, data, &mut Tune::default());
        };
        let drawn = crate::pages::tests::texts(&ctx, &mut app, page);
        let has = |drawn: &[String], what: &str| drawn.iter().any(|t| t.contains(what));
        assert!(has(&drawn, "Fan control") && !has(&drawn, "Zero RPM") && has(&drawn, "Stock settings"), "{drawn:?}");
        assert_eq!(has(&drawn, "16.0 Gbps"), !cfg!(windows), "{drawn:?}");
        // a Radeon VII's HBM isn't GDDR6
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |_, ui, data| power_card(ui, &mut Tune::default(), &State { id: "100266af:1002081e".into(), mclk_range: Some((351, 1200)), mclk_max: Some(1000), ..Default::default() }, data, 0.0));
        assert!(has(&drawn, "Max memory clock") && !has(&drawn, "Gbps"), "{drawn:?}");
        // another card's tune: only the question, no editor
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data.tune = Some(State { id: "10027550:1da2e489".into(), mclk_range: Some((97, 1500)), ..Default::default() });
            data.tune_saved = Ok(serde_json::from_value(json!({"mclk_max": 1000, "amd_id": "100273bf:1da2e471"})).unwrap());
            app.tuning.draft = Some(Tune::default());
            header_actions(app, ui, data);
            gpu_tab(app, ui, data, &mut Tune::default());
        });
        assert!(has(&drawn, "Use the saved tune for this card") && !has(&drawn, "Max memory clock") && !drawn.iter().any(|t| t == "Stock settings"), "{drawn:?}");
    }

    /// Under a setting an older background service refused, as on the Processor tab.
    #[test]
    fn a_graphics_setting_the_service_refused_leads_to_set_up_when_thats_needed() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.settings.nvidia_tuning = true;
        for setup_needed in [false, true] {
            app.setup_needed = setup_needed;
            let amd = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
                data.tune = Some(State { power_range: Some((100, 300)), ..Default::default() });
                data.helper = Some(json!({"errors": ["GPU: power_w=320 rejected (allowed 100..300)"]}));
                gpu_tab(app, ui, data, &mut Tune::default());
            });
            let nvidia = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
                data.nv = Some(NvState::default());
                data.helper = Some(json!({"errors": ["NVIDIA: power_w=320 rejected (allowed 100..300)", "GPU: x"]}));
                gpu_tab(app, ui, data, &mut Tune::default());
            });
            for drawn in [amd, nvidia] {
                let count = |what: &str| drawn.iter().filter(|t| t.contains(what)).count();
                assert_eq!((count("power_w=320 rejected"), count("Click Set up… above, then apply again.")), (1, setup_needed as usize), "{drawn:?}");
            }
        }
    }

    #[test]
    fn on_windows_the_case_fans_tab_says_what_is_in_the_way() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        fn drawn<const CASE: usize>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
            crate::pages::prefs::hw_demo(app, data, 2);
            let mine = settings::tune_path().to_string_lossy().into_owned();
            match CASE {
                0 => {}
                1 => app.hw.lock().unwrap().0.fans = Some(r"C:\Users\other\tune.json".into()),
                2 => {
                    data.info.fan_ctl.clear();
                    data.info.gaps = vec![(Reading::FanControl, crate::health::Gap::Unsupported("only read here".into()))];
                }
                n => {
                    app.hw.lock().unwrap().0.fans = Some(mine);
                    data.fan_helper = Some(json!({ "held": n == 3 }));
                }
            }
            assert_eq!(fans_off(app, ui, data), CASE < 3);
        }
        let mut says = |page: fn(&mut App, &mut Ui, &mut Shared), what: &str| {
            let texts = crate::pages::tests::texts(&ctx, &mut app, page);
            assert!(if what.is_empty() { texts.is_empty() } else { texts.iter().any(|t| t.contains(what)) }, "{what}: {texts:?}");
        };
        says(drawn::<0>, "Turn on in Settings…");
        says(drawn::<1>, "another Windows account");
        says(drawn::<2>, "only read here");
        says(drawn::<3>, "Click Apply again to use your settings.");
        says(drawn::<4>, "");
        assert!(fans_intro(true, "90 °C", "91 °C").contains("20% or more while Cinder is open") && fans_intro(false, "90 °C", "91 °C").contains("the GPU 91 °C"));
    }

    #[test]
    fn unsaved_fan_changes_dont_cost_the_saved_graphics_tune_when_graphics_tuning_goes_on() {
        let mut app = App::build(&egui::Context::default(), false, None);
        let file: Cfg = serde_json::from_value(json!({"power_w": 300, "nv_power_w": 250, "case_fans": {"1": {"mode": "fixed", "pct": 50}}})).unwrap();
        // as the editor was loaded while graphics tuning was off, with one fan changed since
        let base = Tune::from_cfg(&crate::sampler::without_gpu(&file));
        let draft = Tune { fans: [(1, FanRule::Fixed(70))].into(), ..base.clone() };
        (app.tuning.base, app.tuning.draft) = (Some(base), Some(draft));
        fill_gpu(&mut app, &Tune::from_cfg(&file));
        let (draft, base) = (app.tuning.draft.unwrap(), app.tuning.base.unwrap());
        assert_eq!(draft.changes(&base).len(), 1, "only the fan is unsaved");
        let saved = draft.to_cfg(&file);
        assert_eq!((&saved["power_w"], &saved["nv_power_w"], &saved["case_fans"]["1"]["pct"]), (&json!(300), &json!(250), &json!(70)));
    }

    #[test]
    fn windows_shows_the_tabs_the_pc_has_something_for() {
        let ctx = egui::Context::default();
        let after = |mut tab: usize, gpu: bool, fans: bool| {
            ctx.run_ui(Default::default(), |ui| windows_tabs(ui, &mut tab, gpu, fans)).textures_delta.clear();
            tab
        };
        // a tab keeps its number whichever others are there, and one that isn't there gives way to the processor's
        assert_eq!([after(0, true, true), after(2, true, true), after(2, false, true)], [0, 2, 2]);
        assert_eq!([after(0, false, true), after(2, true, false), after(0, false, false)], [1, 1, 1]);
    }

    /// Cinder with Windows' case fan control on, where the tab needs that.
    fn with_fans(ctx: &egui::Context) -> App {
        let app = App::build(ctx, false, None);
        app.hw.lock().unwrap().0.fans = Some(settings::tune_path().to_string_lossy().into_owned());
        app
    }

    #[test]
    fn a_case_fan_the_service_cant_set_is_named() {
        let ctx = egui::Context::default();
        let mut app = with_fans(&ctx);
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data.helper = Some(json!({"errors": ["CPU: x", "case fan 2: Cinder couldn't set its speed and keeps trying: No space left on device", 7], "fans": {}}));
            fans_tab(app, ui, data, &mut Tune { fans: [(2, FanRule::Fixed(40))].into(), ..Default::default() });
        });
        assert!(drawn.iter().any(|t| t.contains("case fan 2: Cinder couldn't set its speed")) && !drawn.iter().any(|t| t.contains("CPU: x")), "{drawn:?}");
    }

    #[test]
    fn the_guards_status_is_the_running_services() {
        let on = |restores: u64| json!({"guard": true, "guard_paused": false, "restores": restores, "last_drift": "fan curve"});
        // (the service's status, setup needed, the saved tune has the guard on)
        for (helper, setup, wanted, want) in [
            (None, true, true, "Starts working after setup."),
            (None, false, true, "Background service not running."),
            // after an update the service from before runs on until Set up
            (Some(on(0)), true, true, "Watching. Nothing has needed fixing since the tune was last applied."),
            (Some(on(1)), false, true, "Restored your tune 1 time since it was last applied (last: fan curve)."),
            (Some(json!({"guard": true, "guard_paused": true})), true, true, "Paused: the tune kept reverting. Apply again to retry."),
            // stock settings: the switch is on, but there's nothing to put back
            (Some(json!({"guard": false})), false, true, "Nothing to watch: Cinder hasn't changed this card or the processor."),
            (Some(json!({"guard": false})), false, false, "Off."),
        ] {
            assert_eq!(guard_status(helper.as_ref(), setup, wanted), want);
        }
    }

    #[test]
    fn set_up_again_isnt_called_a_first_setup() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.setup_needed = true;
        for (running, title) in [(false, "Finish setting up Cinder"), (true, "Set up Cinder again")] {
            let mut out = ctx.run_ui(Default::default(), |ui| app.setup_banner(ui, running));
            out.textures_delta.clear();
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == title)), "{title}");
        }
    }

    #[test]
    fn a_case_fan_that_isnt_back_on_the_motherboard_isnt_said_to_be() {
        let ctx = egui::Context::default();
        let mut app = with_fans(&ctx);
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            (data.info.fan_headers, data.info.fan_ctl) = (vec![1, 2], vec![1, 2]);
            (data.now.v[m::FAN1], data.now.v[m::FAN1 + 1]) = (900.0, 2100.0);
            data.helper = Some(json!({"errors": [format!("case fan 2: {}, so it stays at full speed until the PC restarts", tune::FAN_NOT_BACK)], "fans": {}}));
            fans_tab(app, ui, data, &mut Tune::default());
        });
        let count = |what: &str| drawn.iter().filter(|t| t.contains(what)).count();
        assert_eq!(["stays at full speed", "doesn't control this fan yet", "own fan curve (set in the BIOS) controls this fan"].map(count), [1; 3], "{drawn:?}");
        // a header the BIOS ran at a fixed speed is given back at full speed: nothing else says why that fan is loud
        // (Windows leaves such a header alone)
        assert_eq!(count("One that had a fixed speed before Cinder runs at full speed"), usize::from(!cfg!(windows)), "{drawn:?}");
    }

    #[test]
    fn a_case_fans_curve_marks_the_temperature_the_service_follows() {
        let now = tune::unix_now();
        let c = |helper: Value, live: bool| fan_gpu_c(Some(&helper), live, 45.0);
        assert_eq!(c(json!({"at": now, "gpu_c": 80.5}), true), 80.5);
        // it had no temperature, or every card sleeps
        assert!(c(json!({"at": now, "gpu_c": null}), true).is_nan() && c(json!({"at": now, "gpu_c": 0.0}), true).is_nan());
        // an earlier version of the service, one that stopped, or one that doesn't run this fan: the shown card's
        assert_eq!([c(json!({"at": now}), true), c(json!({"at": now - 60, "gpu_c": 80.5}), true), c(json!({"at": now, "gpu_c": 80.5}), false), fan_gpu_c(None, false, 45.0)], [45.0; 4]);
    }

    #[test]
    fn what_the_service_couldnt_set_on_the_card_is_on_the_graphics_tab() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data.helper = Some(json!({"errors": ["CPU: x", "GPU: power_w=600 rejected (allowed 200..400)", "case fan 2: y"]}));
            data.tune = Some(State { power_range: Some((200, 400)), ..Default::default() });
            gpu_tab(app, ui, data, &mut Tune::default());
        });
        let has = |what: &str| drawn.iter().any(|t| t.contains(what));
        assert!(has("GPU: power_w=600 rejected") && !has("CPU: x") && !has("case fan 2"), "{drawn:?}");
    }

    #[test]
    fn a_header_without_a_speed_control_only_shows_its_speed() {
        let ctx = egui::Context::default();
        let mut app = with_fans(&ctx);
        fn page(app: &mut App, ui: &mut Ui, data: &mut Shared, rule: Option<FanRule>) {
            (data.info.fan_headers, data.info.fan_ctl) = (vec![2, 4], vec![2]);
            (data.now.v[m::FAN1 + 1], data.now.v[m::FAN1 + 3]) = (900.0, 640.0);
            fans_tab(app, ui, data, &mut Tune { fans: rule.map(|r| (4, r)).into_iter().collect(), ..Default::default() });
        }
        let count = |drawn: &[String], what: &str| drawn.iter().filter(|t| t.contains(what)).count();
        let what = ["640 RPM", "Rename", "Curve", "no speed control for this header", "can't be read"];
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| page(app, ui, data, None));
        assert_eq!(what.map(|w| count(&drawn, w)), [1, 2, 1, 1, 1], "{drawn:?}");
        // a rule saved for it, on another board perhaps, can still be taken off
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| page(app, ui, data, Some(FanRule::Fixed(40))));
        assert_eq!(what.map(|w| count(&drawn, w)), [1, 2, 2, 0, 1], "{drawn:?}");
    }

    #[test]
    fn case_fans_without_a_speed_arent_blamed_on_the_driver() {
        let ctx = egui::Context::default();
        let mut app = with_fans(&ctx);
        let still = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            (data.info.fan_headers, data.now.v[m::FAN1]) = (vec![1], 0.0);
            fans_tab(app, ui, data, &mut Tune::default());
        });
        assert_eq!(still, ["No case fan reports a speed right now", "A fan is listed here once its header on the motherboard reads a speed."]);
        let none = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| fans_tab(app, ui, data, &mut Tune::default()));
        assert!(none.iter().any(|t| t.contains("nct6775")), "{none:?}");
    }

    #[test]
    fn nvidia_settings_round_trip() {
        let saved: Cfg = serde_json::from_value(json!({"nvidia_alpha": true, "nv_pci": "0000:01:00.0", "nv_power_w": 300, "nv_core_offset_mhz": 120,
                                                       "nv_mem_offset_mhz": -50, "nv_fan_curve": [[30, 35], [60, 55], [80, 100]], "power_w": 400})).unwrap();
        let t = Tune::from_cfg(&saved);
        assert_eq!((t.nv_power_w, t.nv_core_offset, t.nv_mem_offset), (Some(300), Some(120), Some(-50)));
        assert_eq!(t.to_cfg(&saved), saved); // unknown keys (the switch, the card) kept
        // presets carry NVIDIA settings; stock drops them
        assert_eq!(t.gpu_only([true; 2]).len(), 5);
        assert_eq!(t.stock_gpu([true; 2]).to_cfg(&Cfg::new()), Cfg::new());
        // a curve the helper would refuse isn't loaded into the editor
        let bad: Cfg = serde_json::from_value(json!({"nv_fan_curve": [[60, 35], [30, 55]]})).unwrap();
        assert_eq!(Tune::from_cfg(&bad).nv_fan_curve, None);
    }

    #[test]
    fn stock_and_presets_leave_the_other_makers_card_alone() {
        // ((NVIDIA, AMD card read), (AMD, NVIDIA card in the PC)) -> whose settings the page is about
        for (read, here, want) in [
            ((true, true), (true, true), [false, true]),
            ((false, true), (true, true), [true, false]),
            // one card, and one that took the place of the other maker's: what was saved for that one goes too
            ((true, false), (false, true), [true, true]),
            ((false, true), (true, false), [true, true]),
            // the Radeon can't be read (asleep, or its tuning is switched off), but it's there
            ((true, false), (true, true), [false, true]),
            // integrated graphics that can be tuned
            ((true, true), (false, true), [false, true]),
            // no card that can be tuned is shown: the tune is still in force on whichever has it
            ((false, false), (true, true), [true, true]),
        ] {
            assert_eq!(makers_of(read, here), want, "{read:?} {here:?}");
        }
        let obj = |v: Value| -> Cfg { serde_json::from_value(v).unwrap() };
        let t = Tune { power_w: Some(250), voltage_offset_mv: Some(-50), nv_power_w: Some(300), cpu_pl1_w: Some(125), ..Default::default() };
        let (amd, nv) = ([true, false], [false, true]);
        assert_eq!(t.stock_gpu(nv), Tune { nv_power_w: None, ..t.clone() });
        assert_eq!(t.stock_gpu(amd), Tune { power_w: None, voltage_offset_mv: None, ..t.clone() });
        // presets from before 1.0 can hold both makers' settings
        let both = Tune::from_cfg(&obj(json!({"power_w": 200, "nv_power_w": 280})));
        assert_eq!(t.with_gpu(&both, nv), Tune { nv_power_w: Some(280), ..t.clone() });
        assert_eq!(t.with_gpu(&both, amd), Tune { power_w: Some(200), voltage_offset_mv: None, ..t.clone() });
        // the names go by the same part
        let presets = [Preset { name: "Both".into(), cfg: obj(json!({"power_w": 250, "voltage_offset_mv": -50, "nv_power_w": 280})) }, Preset { name: "Cool".into(), cfg: obj(json!({"nv_power_w": 300})) }];
        let saved = obj(json!({"power_w": 250, "voltage_offset_mv": -50, "nv_power_w": 300, "nvidia_alpha": true}));
        assert_eq!([amd, nv, [true; 2]].map(|m| gpu_label(&saved, &presets, m)), ["Both", "Cool", "Tuned"]);
        assert_eq!(gpu_label(&obj(json!({"power_w": 250})), &presets, nv), "Stock");
    }

    #[test]
    fn the_headers_buttons_only_work_on_settings_that_are_shown() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.tuning.draft = Some(Tune::default());
        let nv = |pci: &str| Some(NvState { pci: pci.into(), ..Default::default() });
        let amd = |id: &str| Some(State { id: id.into(), ..Default::default() });
        let (me, now) = (env!("CARGO_PKG_VERSION"), tune::unix_now());
        let running = json!({"nv_setup": me, "at": now});
        // (NVIDIA tuning on, the NVIDIA card shown, the Radeon, the saved tune) -> there's a tune to edit on the page
        let cards = [
            (true, nv("0000:01:00.0"), None, json!({"nv_pci": "0000:01:00.0", "nv_power_w": 300}), true),
            // the saved tune is for the other NVIDIA card: a click would have erased it
            (true, nv("0000:02:00.0"), None, json!({"nv_pci": "0000:01:00.0", "nv_power_w": 300}), false),
            (true, nv("0000:02:00.0"), amd("a"), json!({"nv_pci": "0000:01:00.0", "nv_power_w": 300, "power_w": 250}), false),
            (false, nv("0000:01:00.0"), amd("a"), json!({"power_w": 250}), false),
            (false, None, amd("a"), json!({"power_w": 250, "amd_id": "a"}), true),
            (false, None, amd("a"), json!({"power_w": 250, "amd_id": "b"}), false),
            (false, None, None, json!({"power_w": 250}), false),
        ];
        // Windows: NVIDIA's background task isn't set up, isn't running, is an older Cinder's or another account's, so
        // the page only offers to set it up (Linux has no such task)
        let task = [json!({}), json!({"nv_setup": me, "at": now - 600}), json!({"nv_setup": "0.1.0", "at": now}), json!({"nv_setup": me, "at": now, "nv_other": true})];
        let task = task.map(|status| (status, (true, nv("0000:01:00.0"), None, json!({"nv_pci": "0000:01:00.0", "nv_power_w": 300}), !cfg!(windows))));
        for (status, (on, nv, amd, saved, shown)) in cards.map(|case| (running.clone(), case)).into_iter().chain(task) {
            let case = format!("{on} {nv:?} {amd:?} {saved} {status}");
            app.settings.nvidia_tuning = on;
            let mut data = Shared::default();
            (data.nv, data.tune, data.tune_saved, data.helper) = (nv, amd, Ok(serde_json::from_value(saved).unwrap()), Some(status));
            let mut out = ctx.run_ui(Default::default(), |ui| header_actions(&mut app, ui, &mut data));
            out.textures_delta.clear();
            let has = |what: &str| out.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.text() == what));
            assert_eq!((has("Stock settings"), has("Save as preset")), (shown, shown), "{case}");
        }
    }

    #[test]
    fn a_suggested_name_is_never_one_in_use() {
        let named = |names: &[&str]| -> Vec<Preset> { names.iter().map(|n| Preset { name: n.to_string(), cfg: Cfg::new() }).collect() };
        for (have, want) in [(&[][..], "Preset 1"), (&["Preset 2"], "Preset 1"), (&["Preset 1", "Preset 2"], "Preset 3"), (&["Quiet", "Preset 1", "Preset 3"], "Preset 2")] {
            assert_eq!(free_name("Preset", named(have).iter().map(|p| &p.name)), want, "{have:?}");
        }
    }

    #[test]
    fn a_new_nvidia_tune_is_saved_for_the_card_shown() {
        let obj = |v: Value| -> Cfg { serde_json::from_value(v).unwrap() };
        let (a, b, swapped) = (("0000:01:00.0", "10de2684:16f31043"), ("0000:02:00.0", "10de2206:38971462"), ("0000:01:00.0", "10de2206:38971462"));
        let draft = Tune { nv_core_offset: Some(100), ..Default::default() };
        let saved_for = |base: Value, nvidia: bool, shown: (&str, &str)| {
            let mut data = Shared::default();
            data.nv = Some(NvState { pci: shown.0.into(), id: shown.1.into(), ..Default::default() });
            let cfg = cfg_to_save(&draft, &obj(base), &data, nvidia);
            assert_eq!((cfg["nv_core_offset_mhz"].as_i64(), tune::nv_on(&cfg)), (Some(100), nvidia));
            (cfg["nv_pci"].as_str().unwrap().to_string(), cfg["nv_id"].as_str().unwrap().to_string())
        };
        let own = |c: (&str, &str)| (c.0.to_string(), c.1.to_string());
        // an Apply with card A shown named it, without any NVIDIA setting
        let named = json!({"nvidia_alpha": true, "nv_pci": a.0, "nv_id": a.1, "cpu_pl1_w": 125});
        assert_eq!(saved_for(named.clone(), true, b), own(b), "the second card is shown and tuned");
        assert_eq!(saved_for(named.clone(), true, swapped), own(swapped), "another model in the same slot");
        // settings saved for card A stay card A's, and with the switch off its name is left alone
        assert_eq!(saved_for(json!({"nvidia_alpha": true, "nv_pci": a.0, "nv_id": a.1, "nv_power_w": 300}), true, b), own(a));
        assert_eq!(saved_for(named, false, b), own(a));
    }

    #[test]
    fn another_cards_readings_arent_shown_as_the_tuned_cards() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        fn page(app: &mut App, ui: &mut Ui, data: &mut Shared, shown: &str) {
            data.info.gpus = vec![("0000:03:00.0".into(), "Example Radeon A".into()), ("0000:0a:00.0".into(), "Example Radeon B".into())];
            (data.info.gpu_key, data.tune_key, data.tune_card) = (shown.into(), "0000:0a:00.0".into(), "Example Radeon B".into());
            (data.now.v[m::GPU_W], data.now.v[m::GPU_SCLK], data.now.v[m::GPU_FAN], data.now.v[m::GPU_FAN_PCT], data.now.v[m::GPU_HOT]) = (87.0, 2345.0, 1234.0, 43.0, 71.0);
            data.tune = Some(State { power_range: Some((100, 300)), sclk_range: Some((500, 3000)), fan_curve: FAN_CURVE_DEFAULT.to_vec(), ..Default::default() });
            gpu_tab(app, ui, &*data, &mut Tune::default());
        }
        let readings = |drawn: &[String]| ["drawing 87 W", "2,345 MHz now", "1,234 RPM · 43%", "Hotspot 71 °C"].map(|r| drawn.iter().any(|t| t.contains(r)));
        let note = |drawn: &[String]| drawn.iter().any(|t| t.contains("These controls are for Example Radeon B, but Cinder is showing another card"));
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| page(app, ui, data, "0000:0a:00.0"));
        assert_eq!((readings(&drawn), note(&drawn)), ([true; 4], false), "{drawn:?}");
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| page(app, ui, data, "0000:03:00.0"));
        assert_eq!((readings(&drawn), note(&drawn)), ([false; 4], true), "{drawn:?}");
        // no card is known to be shown: nothing says it's another
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| page(app, ui, data, ""));
        assert_eq!((readings(&drawn), note(&drawn)), ([true; 4], false), "{drawn:?}");
    }

    #[test]
    fn the_minimum_core_clock_stays_under_the_maximum() {
        use egui_kittest::kittest::Queryable;
        let st = State { sclk_range: Some((500, 3000)), sclk_max: Some(2600), sclk_min_range: Some((500, 2900)), sclk_min: Some(500), ..Default::default() };
        let set = |max: i64| Tune { sclk_max: Some(max), ..Default::default() };
        let range = (500, 2900);
        assert_eq!([set(2000), Tune::default(), set(3000), set(300)].map(|t| min_clock_top(&st, &t, range)), [2000, 2600, 2900, 500]);
        // RX 9000: the maximum is an offset from a clock that isn't known here
        let offset = State { sclk_range: Some((-500, 1000)), sclk_max: Some(0), ..st.clone() };
        assert_eq!(min_clock_top(&offset, &set(-200), range), 2900);
        // a maximum moved below a minimum that was set takes it along
        for (st, min) in [(st, 1990), (offset, 2600)] {
            let max = if max_is_clock(&st) { 2000 } else { 200 };
            let mut h = egui_kittest::Harness::builder().with_size(vec2(600.0, 700.0)).build_ui_state(
                move |ui, t: &mut Tune| {
                    crate::theme::install(ui.ctx());
                    power_card(ui, t, &st, &Shared::default(), 0.0);
                },
                Tune { sclk_max: Some(max), sclk_min: Some(2600), ..Default::default() },
            );
            h.get_by(|n| n.role() == egui::accesskit::Role::Slider && n.label().is_some_and(|l| l.ends_with("core clock") && l.starts_with("Max") || l == "Core clock offset")).focus();
            h.run_steps(2);
            h.key_press(egui::Key::ArrowLeft);
            h.run_steps(2);
            assert_eq!(*h.state(), Tune { sclk_max: Some(max - 10), sclk_min: Some(min), ..Default::default() });
        }
    }

    /// Stock is in the editor while the tune is still in force: the sliders show what Apply sets, or say that it's not known.
    #[test]
    fn after_stock_the_sliders_show_what_apply_sets() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let amd = State {
            power_range: Some((200, 450)), power_default: Some(400), power_w: Some(430),
            sclk_range: Some((500, 3000)), sclk_max: Some(2400),
            vo_range: Some((-200, 0)), voltage_offset_mv: Some(-75), ..Default::default()
        };
        // Windows: the clock is an offset (RX 9000), the voltage isn't one (RX 6000 and 7000)
        let offset = State { sclk_range: Some((-500, 1000)), sclk_max: Some(-200), vo_range: Some((700, 1150)), voltage_offset_mv: Some(1050), ..amd.clone() };
        let nv = NvState { power_range: Some((100, 400)), power_default: Some(320), power_w: Some(250), core_range: Some((-200, 1000)), core_offset: Some(120), mem_range: Some((-500, 1500)), mem_offset: Some(500), ..Default::default() };
        let set = Tune { power_w: Some(430), sclk_max: Some(2400), voltage_offset_mv: Some(-75), nv_power_w: Some(250), nv_core_offset: Some(120), nv_mem_offset: Some(500), ..Default::default() };
        let shown = |st: Option<&State>, t: &Tune| -> Vec<i64> {
            let (st, nv) = (st.cloned(), nv.clone());
            let h = egui_kittest::Harness::builder().with_size(vec2(600.0, 700.0)).build_ui_state(
                move |ui, t: &mut Tune| {
                    crate::theme::install(ui.ctx());
                    match &st {
                        Some(st) => power_card(ui, t, st, &Shared::default(), 0.0),
                        None => nv_power_card(ui, t, &nv, &Shared::default(), 0.0),
                    }
                },
                t.clone(),
            );
            h.get_all_by(|n| n.role() == egui::accesskit::Role::Slider).map(|n| n.accesskit_node().numeric_value().unwrap() as i64).collect()
        };
        assert_eq!((shown(Some(&amd), &set), shown(None, &set)), (vec![430, 2400, -75], vec![250, 120, 500]));
        // (the core clock's stock isn't known: it stays at what's in force)
        assert_eq!((shown(Some(&amd), &Tune::default()), shown(None, &Tune::default())), (vec![400, 2400, 0], vec![320, 0, 0]));
        assert_eq!(shown(Some(&offset), &Tune::default()), [400, 0, 1050]);
        // and the page says so, for those only, and what's still in force
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        fn fill(data: &mut Shared) -> State {
            data.tune_saved = Ok(serde_json::from_value(json!({"power_w": 430, "sclk_max": 2400, "voltage_offset_mv": -75, "zero_rpm": true})).unwrap());
            State { power_range: Some((200, 450)), power_default: Some(400), power_w: Some(430), sclk_range: Some((500, 3000)), sclk_max: Some(2400), mclk_range: Some((97, 1500)), mclk_max: Some(1250), vo_range: Some((-200, 0)), voltage_offset_mv: Some(-75), zero_rpm: Some(true), ..Default::default() }
        }
        let count = |drawn: &[String], what: &str| drawn.iter().filter(|t| t.contains(what)).count();
        let what = ["Apply puts it back to stock", if cfg!(windows) { "In force: 430% · " } else { "In force: 430 W · Stock 400 W" }, "In force: -75 mV · "];
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |_, ui, data| {
            let st = fill(data);
            power_card(ui, &mut Tune::default(), &st, data, 0.0);
            fan_card(ui, &mut Tune::default(), &st, data, false, &mut None, 0.0);
        });
        assert_eq!(what.map(|w| count(&drawn, w)), [2, 1, 1], "{drawn:?}");
        // nothing of it while the tune is in the editor
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |_, ui, data| {
            let (st, mut t) = (fill(data), Tune::from_cfg(data.tune_saved.as_ref().unwrap()));
            power_card(ui, &mut t, &st, data, 0.0);
            fan_card(ui, &mut t, &st, data, false, &mut None, 0.0);
        });
        assert_eq!(what.map(|w| count(&drawn, w)), [0; 3], "{drawn:?}");
    }

    #[test]
    fn a_tune_file_that_cant_be_read_is_kept_when_apply_replaces_it() {
        use std::fs;
        let d = tune::TestDir::new("unreadable-tune");
        let (path, aside) = (d.join("tune.json"), d.join("tune.bad.json"));
        assert!(keep_unreadable(&path, true) && keep_unreadable(&path, false) && !aside.exists(), "no file yet: nothing to keep");
        // one comma short after an edit by hand
        let damaged = r#"{"power_w": 300 "case_fans": {"2": 60}}"#;
        fs::write(&path, damaged).unwrap();
        assert!(tune::load_config(&path, Some(tune::my_uid())).is_err() && keep_unreadable(&path, false));
        assert!(!path.exists() && fs::read_to_string(&aside).unwrap() == damaged);
        // a good one is replaced as always, also by an editor that was loaded before the file was mended
        fs::write(&path, "{}").unwrap();
        assert!(keep_unreadable(&path, true) && path.exists());
        assert!(keep_unreadable(&path, false) && !path.exists() && fs::read_to_string(&aside).unwrap() == "{}");
        assert_eq!(fs::read_dir(&*d).unwrap().count(), 2, "the first copy is still there");
        // good settings that others could have written: refused, and not lost
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::write(&path, r#"{"power_w": 300}"#).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
            assert!(keep_unreadable(&path, true) && fs::read_to_string(&aside).unwrap() == r#"{"power_w": 300}"#);
        }
        // no copy, no Apply
        let _ = fs::remove_file(&aside);
        fs::create_dir_all(aside.join("in the way")).unwrap();
        fs::write(&path, damaged).unwrap();
        assert!(!keep_unreadable(&path, false) && fs::read_to_string(&path).unwrap() == damaged);
    }

    #[test]
    fn another_card_doesnt_get_edits_made_for_the_one_shown() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;
        let mut h = window(0, |data| {
            data.info.gpus = vec![("0000:01:00.0".into(), "Card A".into()), ("0000:02:00.0".into(), "Card B".into())];
            data.info.gpu_key = "0000:01:00.0".into();
        });
        let saved = h.state().settings.gpu.clone();
        h.state_mut().page = crate::app::Page::Settings;
        h.set_size(vec2(1320.0, 4000.0));
        h.run_steps(3);
        let edited = Tune { nv_core_offset: Some(150), power_w: Some(250), cpu_pl1_w: Some(65), ..Default::default() };
        let base = Tune { power_w: Some(300), ..Default::default() };
        for (pick, left) in [("Card A", edited.clone()), ("Card B", Tune { cpu_pl1_w: Some(65), ..base.clone() })] {
            (h.state_mut().tuning.base, h.state_mut().tuning.draft) = (Some(base.clone()), Some(edited.clone()));
            h.get_by(|n| n.role() == Role::ComboBox && n.value().as_deref() == Some("Card A")).click();
            h.run_steps(3);
            h.get_by(|n| n.role() != Role::ComboBox && n.label().as_deref() == Some(pick)).click();
            h.run_steps(3);
            assert_eq!(h.state().tuning.draft, Some(left), "{pick}");
        }
        assert_eq!(h.state().settings.gpu.as_deref(), Some("0000:02:00.0"));
        h.state_mut().settings.gpu = saved; // the tests share a home
        h.state_mut().sync_settings();
    }

    /// The window itself on this page, with its buttons really clicked. It never gets as far as Apply.
    fn window(tab: usize, fill: fn(&mut Shared)) -> egui_kittest::Harness<'static, App> {
        // (the Processor tab's drop-down list has no name for screen readers, which the check stops at)
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1500.0)).with_accessibility_check(false).build_eframe(move |cc| {
            let mut app = App::build(&cc.egui_ctx, false, None);
            (app.page, app.tuning.tab) = (crate::app::Page::Tuning, tab);
            fill(&mut app.shared.lock().unwrap());
            app
        });
        h.run_steps(3);
        h
    }

    #[test]
    fn a_name_dialog_takes_typing_enter_and_tab() {
        use egui::{Event, Key};
        use egui_kittest::kittest::Queryable;
        let mut h = window(1, super::super::cputune::demo_data);
        h.state_mut().settings.cpu_presets.clear();
        let press = |h: &mut egui_kittest::Harness<App>, key: Key| {
            h.key_press(key);
            h.run_steps(3);
        };
        let saved = |h: &egui_kittest::Harness<App>| -> Vec<String> { h.state().settings.cpu_presets.iter().map(|p| p.name.clone()).collect() };
        // opened with the mouse: the box has the focus, and Enter saves
        h.get_by_label("Save as profile").click();
        h.run_steps(3);
        h.event(Event::Text(" quiet".into()));
        h.run_steps(1);
        press(&mut h, Key::Enter);
        assert_eq!((saved(&h), h.state().tuning.naming), (vec!["Profile 1 quiet".to_string()], false));
        // opened with the keyboard: the button behind the dialog gives the focus up. An empty name isn't saved, and typing goes on
        h.get_by_label("Save as profile").focus();
        h.run_steps(2);
        press(&mut h, Key::Enter);
        assert!(h.state().tuning.naming);
        h.state_mut().tuning.preset_name.clear();
        press(&mut h, Key::Enter);
        assert!(h.state().tuning.naming && saved(&h).len() == 1);
        h.event(Event::Text("Daily".into()));
        h.run_steps(1);
        // Tab goes on to the Save button
        press(&mut h, Key::Tab);
        h.event(Event::Text("no longer typed".into()));
        press(&mut h, Key::Enter);
        assert_eq!((saved(&h), h.state().tuning.naming), (vec!["Profile 1 quiet".into(), "Daily".to_string()], false));
        // a fan's name
        h.state_mut().tuning.renaming = Some(("2".into(), "AIO".into()));
        h.run_steps(3);
        h.event(Event::Text(" radiator".into()));
        h.run_steps(1);
        press(&mut h, Key::Enter);
        assert_eq!((h.state().settings.fan_name(2).as_str(), h.state().tuning.renaming.is_none()), ("AIO radiator", true));
        // the tests share a home: leave no settings behind in it
        (h.state_mut().settings.cpu_presets, h.state_mut().settings.fan_names) = Default::default();
        h.state_mut().sync_settings();
    }

    /// A Radeon on the page and an NVIDIA card beside it, each with a saved tune. (On Windows the tab needs the
    /// experimental switches.)
    #[cfg(target_os = "linux")]
    #[test]
    fn the_headers_buttons_change_the_editor_for_the_card_shown() {
        use egui_kittest::kittest::Queryable;
        let mut h = window(0, |data| {
            data.tune = Some(State { id: "a".into(), power_w: Some(250), power_range: Some((200, 400)), ..Default::default() });
            data.info.gpu_makers = [true; 2];
        });
        // (a name of this run's own: the log, which the tests share, outlives it)
        let cool = format!("Cool {}", std::process::id());
        h.state_mut().settings.presets = vec![Preset { name: cool.clone(), cfg: serde_json::from_value(json!({"nv_power_w": 280})).unwrap() }];
        // a preset with nothing for this card doesn't put it at stock, whether no NVIDIA tune was ever applied or one
        // was, for the address the card had then
        for saved in [json!({"power_w": 250}), json!({"power_w": 250, "nvidia_alpha": true, "nv_pci": "0000:01:00.0", "nv_power_w": 300})] {
            h.state().shared.lock().unwrap().tune_saved = Ok(serde_json::from_value(saved).unwrap());
            h.run_steps(2);
            h.get_by_label(&cool).click();
            h.run_steps(3);
            assert!(h.state().tuning.draft == h.state().tuning.base && h.state().tuning.draft.as_ref().unwrap().power_w == Some(250));
        }
        // the refusal names the preset, which can be anything: it's shown, and kept out of the log and the test report
        let log = ["cinder.log.1", "cinder.log"].map(|f| std::fs::read_to_string(settings::log_dir().join(f)).unwrap_or_default()).concat();
        assert!(h.query_all_by_label_contains("so nothing was loaded").next().is_some() && !log.contains(&cool));
        for (name, want) in [("Preset 1", json!({"power_w": 250})), (cool.as_str(), json!({"power_w": 250, "nv_power_w": 280}))] {
            h.get_by_label("Save as preset").click();
            h.run_steps(3);
            if name == cool {
                h.state_mut().tuning.preset_name = name.into(); // saved over: its NVIDIA part stays
            }
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            let presets = &h.state().settings.presets;
            assert_eq!((presets.len(), presets[1].name.as_str(), &Value::Object(presets[1].cfg.clone())), (2, name, &want));
        }
        h.get_by_label("Stock settings").click();
        h.run_steps(3);
        assert_eq!(h.state().tuning.draft, Some(Tune { nv_power_w: Some(300), ..Default::default() }));
        h.state_mut().settings.presets.clear();
        h.state_mut().sync_settings();
    }

    #[test]
    fn no_profile_or_preset_is_named_like_no_tune() {
        assert_eq!(["", "  ", "Stock", " stock ", "Stock 2", "Quiet"].map(name_ok), [false, false, false, false, true, true]);
    }

    #[cfg(not(windows))]
    #[test]
    fn a_missing_and_a_sleeping_card_are_said_as_that() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let t = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data.info.gpu_name = "No graphics card found".into();
            gpu_tab(app, ui, data, &mut Tune::default());
        })
        .join("\n");
        assert!(t.contains("Cinder couldn't find a graphics card on this PC.") && !t.contains("Your No graphics card"), "{t}");
        // as the sampler found the card, which the page doesn't look up again at every frame
        fn card<const ASLEEP: bool>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
            (data.info.gpu_key, data.tune_asleep) = ("0000:03:00.0".into(), ASLEEP);
            gpu_tab(app, ui, data, &mut Tune::default());
        }
        let mut asleep = |page| crate::pages::tests::texts(&ctx, &mut app, page).iter().any(|t| t == "The graphics card is asleep");
        assert!(asleep(card::<true>) && !asleep(card::<false>));
    }

    #[test]
    fn a_tunes_fingerprint_is_its_settings() {
        let ids = |v: Value| tune_ids(&serde_json::from_value(v).unwrap());
        let stock = ids(json!({}));
        assert!(stock[0] != 0 && stock[0] == stock[1]);
        // two unsaved undervolts are two tunes, and the processor's part doesn't change with them
        let (mild, deep) = (ids(json!({"voltage_offset_mv": -50, "zero_rpm": true, "cpu_turbo": false})), ids(json!({"voltage_offset_mv": -75, "zero_rpm": true, "cpu_turbo": false})));
        assert!(mild[0] == deep[0] && mild[0] != stock[0] && mild[1] != deep[1] && deep[1] != stock[1]);
        // what isn't either part's (case fans, the guard) and how the file writes a switch make no other tune
        assert_eq!(ids(json!({"zero_rpm": 1, "cpu_turbo": false, "voltage_offset_mv": -50, "guard": false, "case_fans": {"1": 60}})), mild);
        // NVIDIA's settings are the card's only while NVIDIA tuning is on
        assert_eq!(ids(json!({"nv_power_w": 250})), stock);
        assert_ne!(ids(json!({"nv_power_w": 250, "nvidia_alpha": true}))[1], stock[1]);
    }

    #[test]
    fn processor_profiles_hold_only_the_processors_settings() {
        let saved: Cfg = serde_json::from_value(json!({"power_w": 300, "cpu_pl1_w": 125, "cpu_pl2_w": 190, "cpu_p_max_mhz": 4700, "cpu_e_max_mhz": 3600, "cpu_turbo": false, "cpu_epp": "power", "guard": false})).unwrap();
        let t = Tune::from_cfg(&saved);
        let profile = t.cpu_only();
        assert_eq!(profile.len(), 6);
        assert!(profile.keys().all(|k| tune::CPU_KEYS.contains(&k.as_str())));
        // loading a profile over another tune changes the processor's settings and nothing else
        let other = Tune { power_w: Some(250), cpu_pl1_w: Some(65), cpu_epp: Some("performance".into()), ..Default::default() };
        let loaded = other.with_cpu(&Tune::from_cfg(&profile));
        assert_eq!((loaded.power_w, loaded.cpu_only()), (Some(250), profile));
        assert_eq!(loaded.stock_cpu(), Tune { power_w: Some(250), ..Default::default() });
        assert_eq!(t.stock_cpu().cpu_only(), Cfg::new());
        // Windows with graphics tuning off saves the processor's settings into the file without touching the rest
        let file: Cfg = serde_json::from_value(json!({"power_w": 300, "nvidia_alpha": true, "nv_pci": "0000:01:00.0", "cpu_turbo": true, "cpu_p_max_mhz": 5000})).unwrap();
        let edited: Cfg = serde_json::from_value(json!({"cpu_p_max_mhz": 4200, "power_w": 1})).unwrap();
        assert_eq!(Value::Object(without_gpu_of(file.clone(), &edited)), json!({"power_w": 300, "nvidia_alpha": true, "nv_pci": "0000:01:00.0", "cpu_p_max_mhz": 4200}));
        assert_eq!(without_gpu_of(file.clone(), &Cfg::new()).len(), 3, "stock removes the processor's settings only");
        assert_eq!(without_gpu_of(Cfg::new(), &edited).len(), 1);
        // the case fans aren't the graphics card's either
        let fans: Cfg = serde_json::from_value(json!({"case_fans": {"1": {"mode": "fixed", "pct": 50}}, "power_w": 1})).unwrap();
        let old: Cfg = serde_json::from_value(json!({"case_fan_header": 2, "case_fan_above_c": 70, "power_w": 300})).unwrap();
        assert_eq!(Value::Object(without_gpu_of(old, &fans)), json!({"case_fans": {"1": {"mode": "fixed", "pct": 50}}, "power_w": 300}));
    }

    #[test]
    fn nvidia_cards_draw_without_changing_the_tune() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let full = NvState { power_w: Some(300), power_range: Some((100, 400)), power_default: Some(320), core_range: Some((-200, 1000)), mem_range: Some((-500, 1500)), fan_range: Some((30, 100)), fans: 2, ..Default::default() };
        let old = NvState { core_range: None, mem_range: None, fan_range: None, fans: 0, ..full.clone() }; // an older driver
        let (mut t, data) = (Tune::default(), Shared::default());
        for nv in [&full, &old] {
            ctx.run_ui(Default::default(), |ui| {
                nv_power_card(ui, &mut t, nv, &data, 0.0);
                nv_fan_card(ui, &mut t, nv, &data, false, &mut None, 0.0);
            })
            .textures_delta
            .clear();
        }
        assert_eq!(t, Tune::default());
    }

    #[test]
    fn nvidia_switch_gates_the_tune() {
        let mut cfg: Cfg = serde_json::from_value(json!({"nv_power_w": 300, "power_w": 200})).unwrap();
        let card = NvState { pci: "0000:01:00.0".into(), id: "10de2684:16f31043".into(), ..Default::default() };
        assert!(!nv_gate(&mut cfg, None, true), "no NVIDIA card read: nothing to name");
        assert!(nv_gate(&mut cfg, Some(&card), true));
        assert_eq!((cfg["nvidia_alpha"].clone(), cfg["nv_pci"].clone(), cfg["nv_id"].clone()), (json!(true), json!("0000:01:00.0"), json!("10de2684:16f31043")));
        assert!(!nv_gate(&mut cfg, Some(&card), true), "already on");
        // a second NVIDIA card shown, or another model swapped into the slot: the tune stays the first card's
        let second = NvState { pci: "0000:02:00.0".into(), ..card.clone() };
        let swapped = NvState { id: "10de2206:38971462".into(), ..card.clone() };
        assert!(!nv_gate(&mut cfg, Some(&second), true) && !nv_gate(&mut cfg, Some(&swapped), true));
        assert_eq!(cfg["nv_pci"], json!("0000:01:00.0"));
        assert!(nv_gate(&mut cfg, Some(&card), false));
        assert!(!tune::nv_on(&cfg));
        // off and on again while another card is shown: the saved tune is on again, still for its own card
        assert!(nv_gate(&mut cfg, None, true) && tune::nv_on(&cfg));
        assert!(nv_gate(&mut cfg, Some(&second), false) && nv_gate(&mut cfg, Some(&second), true));
        assert_eq!((tune::nv_on(&cfg), cfg["nv_pci"].clone()), (true, json!("0000:01:00.0")));
        assert!(nv_gate(&mut cfg, Some(&card), false));
        assert_eq!((cfg["nv_power_w"].clone(), cfg["power_w"].clone()), (json!(300), json!(200)), "values stay for switching on again");
        assert!(!nv_gate(&mut cfg, None, false), "already off");
    }
}
