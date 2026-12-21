//! Tuning: the GPU (power, clocks, voltage, profile, fan curve, presets; NVIDIA's power, clock offsets and fan curve
//! in alpha), the CPU (power limits, clocks, turbo, energy preference) and the case fans (motherboard, fixed, or a
//! curve on CPU or GPU temperature), plus the tune guard. Everything lands in one settings file that the root helper applies.

use crate::app::App;
use crate::sampler::{Shared, m};
use crate::settings::{self, Preset};
use crate::theme::*;
use crate::tune::{self, Cfg, CpuState, FanRule, NvState, Src, State};
use crate::widgets::*;
use egui::epaint::{Mesh, PathStroke};
use egui::{Align, Align2, CursorIcon, Layout, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use serde_json::{Value, json};

/// The editable tune. `None` = stock (the key is left out of gpu-tune.json).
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
    /// NVIDIA (alpha): watts, MHz, and a curve on its temperature (None = the card's own fan control).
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

    fn gpu_only(&self) -> Cfg {
        let mut c = self.to_cfg(&Cfg::new());
        c.retain(|k, _| tune::GPU_KEYS.contains(&k.as_str()) || tune::NV_KEYS.contains(&k.as_str()));
        c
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

    fn stock_gpu(&self) -> Tune {
        self.with_gpu(&Tune::default())
    }

    fn stock_cpu(&self) -> Tune {
        Tune { cpu_pl1_w: None, cpu_pl2_w: None, cpu_p_max: None, cpu_e_max: None, cpu_turbo: None, cpu_epp: None, ..self.clone() }
    }

    /// This tune with `g`'s GPU settings (a preset only holds those).
    fn with_gpu(&self, g: &Tune) -> Tune {
        Tune {
            power_w: g.power_w,
            sclk_max: g.sclk_max,
            sclk_min: g.sclk_min,
            mclk_max: g.mclk_max,
            voltage_offset_mv: g.voltage_offset_mv,
            profile: g.profile,
            zero_rpm: g.zero_rpm,
            fan_min_pwm: g.fan_min_pwm,
            fan_curve: g.fan_curve.clone(),
            nv_power_w: g.nv_power_w,
            nv_core_offset: g.nv_core_offset,
            nv_mem_offset: g.nv_mem_offset,
            nv_fan_curve: g.nv_fan_curve.clone(),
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
    /// The fan whose name is being edited, and the text so far.
    pub renaming: Option<(u8, String)>,
    /// (curve editor, point) being dragged: editor 0 is the GPU fan, n is case-fan header n.
    drag: Option<(u8, usize)>,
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

fn epp_label(key: Option<&str>) -> &'static str {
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

pub fn header_actions(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    let Some(draft) = app.tuning.draft.clone() else { return };
    match app.tuning.tab {
        0 if data.tune.is_none() && !nv_shown(app, data) => {}
        1 if data.cpu.is_none() => {}
        0 => {
            if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Stock settings", Kind::Secondary).on_hover_text("Load the GPU's stock settings into the editor").clicked() {
                app.tuning.draft = Some(draft.stock_gpu());
            }
            if button(ui, Some(icon::BOOKMARK_SIMPLE), "Save as preset", Kind::Ghost).clicked() {
                app.tuning.naming = true;
                app.tuning.preset_name = format!("Preset {}", app.settings.presets.len() + 1);
            }
        }
        1 => {
            if button(ui, Some(icon::ARROW_COUNTER_CLOCKWISE), "Stock settings", Kind::Secondary).on_hover_text("Load the CPU's stock settings into the editor").clicked() {
                app.tuning.draft = Some(draft.stock_cpu());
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
    // an unreadable file still gets an editor; applying replaces it
    let saved = data.tune_saved.as_ref().map(Tune::from_cfg).unwrap_or_default();
    let clean = app.tuning.draft.is_none() || app.tuning.draft == app.tuning.base;
    if clean && app.tuning.base.as_ref() != Some(&saved) {
        app.tuning.base = Some(saved.clone());
        app.tuning.draft = Some(saved);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    app.setup_banner(ui);
    load(app, data);
    let Some(mut t) = app.tuning.draft.clone() else { return };
    if cfg!(windows) {
        app.tuning.tab = 0; // Windows tunes the graphics card only
        if data.nv.is_none() && app.settings.amd_tuning {
            let note = "Experimental on Windows: tried on one card so far. If games crash or the screen flickers, click Stock settings, then Apply.";
            ui.label(RichText::new(format!("{} {note}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
        }
    } else {
        segmented(ui, "tune-tab", &mut app.tuning.tab, &["Graphics", "Processor", "Case fans"]);
    }
    ui.add_space(GAP);
    if let Err(e) = &data.tune_saved {
        ui.label(RichText::new(format!("{} {e}. Applying will replace the file.", icon::WARNING)).font(regular(BODY)).color(pal().warn));
        ui.add_space(8.0);
    }
    match app.tuning.tab {
        0 => gpu_tab(app, ui, data, &mut t),
        1 => cpu_tab(ui, data, &mut t),
        _ => fans_tab(app, ui, data, &mut t),
    }
    // None: "Tune this card instead" dropped the draft, to be loaded again from the new file
    if app.tuning.draft.is_some() {
        app.tuning.draft = Some(t);
    }
    preset_dialog(app, ui);
    rename_dialog(app, ui);
}

/// Two columns when there's room, otherwise one after the other.
fn split(ui: &mut Ui, left: impl FnOnce(&mut Ui), right: impl FnOnce(&mut Ui)) {
    if ui.available_width() >= 900.0 {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |c| {
            left(&mut c[0]);
            right(&mut c[1]);
        });
    } else {
        left(ui);
        ui.add_space(GAP);
        right(ui);
    }
}

fn empty(ui: &mut Ui, title: &str, body: &str) {
    card(ui, |ui| {
        ui.label(RichText::new(title).font(semibold(TITLE)).color(pal().text));
        ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
    });
}

const NO_NV: &str = "NVIDIA tuning is on, but the graphics card Cinder is showing isn't an NVIDIA card it can read. If you picked another card under Settings > Troubleshooting > Graphics card, pick the NVIDIA card there to tune it; its saved tune stays applied meanwhile. Otherwise check that NVIDIA's driver is installed, then restart Cinder.";

/// The card shown is an NVIDIA one and NVIDIA tuning (alpha) is on.
fn nv_shown(app: &App, data: &Shared) -> bool {
    app.settings.nvidia_tuning && data.nv.is_some()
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
        return if app.settings.amd_tuning {
            empty(ui, "Nothing to tune on this graphics card", &crate::sys::adlx::unavailable())
        } else {
            empty(ui, "No NVIDIA card to tune", NO_NV)
        };
        #[cfg(not(windows))]
        return if app.settings.nvidia_tuning && data.tune_saved.as_ref().is_ok_and(|c| c.contains_key("nv_pci")) { empty(ui, "No NVIDIA card to tune", NO_NV) } else { nothing_on_linux(ui, data) };
    };
    presets(app, ui, t);
    ui.add_space(GAP);
    let (f, setup_needed, drag) = (app.settings.fahrenheit, app.setup_needed, &mut app.tuning.drag);
    let t = std::cell::RefCell::new(t);
    split(
        ui,
        |ui| {
            power_card(ui, &mut t.borrow_mut(), &st, data);
            // Windows has no background service to guard the tune
            if cfg!(target_os = "linux") {
                ui.add_space(GAP);
                guard_card(ui, &mut t.borrow_mut(), data, setup_needed);
            }
        },
        |ui| fan_card(ui, &mut t.borrow_mut(), &st, data, f, drag),
    );
}

#[cfg(not(windows))]
fn nothing_on_linux(ui: &mut Ui, data: &Shared) {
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
        format!("Your {} doesn't offer clock or power controls to Linux. It can still be monitored on the other pages.", data.info.gpu_name)
    } else {
        format!("GPU tuning works with AMD Radeon graphics cards. Your {} can still be monitored on the other pages.", data.info.gpu_name)
    };
    empty(ui, "Nothing to tune on this graphics card", &body)
}

fn nvidia_tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune, nv: &NvState) {
    if !app.settings.nvidia_tuning {
        return empty(ui, "NVIDIA tuning is off", "It's new and still being tested. To try it, turn on NVIDIA tuning (alpha) in Settings, under Graphics tuning.");
    }
    ui.label(RichText::new(format!("{} NVIDIA tuning is in alpha. {NV_WARNING}", icon::WARNING)).font(regular(BODY)).color(pal().warn));
    // what the background service couldn't do last time it applied the tune
    let errors = data.helper.as_ref().and_then(|h| h["errors"].as_array()).into_iter().flatten().filter_map(Value::as_str).filter(|e| e.starts_with("NVIDIA: "));
    for e in errors.take(3) {
        ui.label(RichText::new(format!("{} {e}", icon::WARNING)).font(regular(SMALL)).color(pal().warn));
    }
    ui.add_space(GAP);
    #[cfg(windows)]
    if nv_task_card(app, ui, data) {
        return;
    }
    presets(app, ui, t);
    ui.add_space(GAP);
    let (f, drag) = (app.settings.fahrenheit, &mut app.tuning.drag);
    let t = std::cell::RefCell::new(t);
    split(ui, |ui| nv_power_card(ui, &mut t.borrow_mut(), nv, data), |ui| nv_fan_card(ui, &mut t.borrow_mut(), nv, data, f, drag));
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
            match settings::save_atomic(&settings::tune_path(), serde_json::to_string_pretty(&Value::Object(cfg)).unwrap_or_default().as_bytes()) {
                Ok(()) => {
                    (app.tuning.base, app.tuning.draft) = (None, None); // loaded again from the new file
                    app.ctl.refresh_tune.store(true, std::sync::atomic::Ordering::Release);
                    app.apply_tune(&ctx);
                }
                Err(e) => app.toast(format!("Couldn't save the tune: {e}"), false),
            }
        }
    });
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

/// A control this card's driver doesn't offer (older NVIDIA drivers lack clock offsets and fan control).
fn unavailable(ui: &mut Ui, label: &str) {
    setting_row(ui, label, "", |ui| {
        ui.label(RichText::new("Not offered by this driver").font(regular(SMALL)).color(pal().text3));
    });
}

fn nv_power_card(ui: &mut Ui, t: &mut Tune, nv: &NvState, data: &Shared) {
    card(ui, |ui| {
        card_title(ui, icon::LIGHTNING, "Power & clocks", "");
        ui.add_space(10.0);
        match nv.power_range {
            Some((lo, hi)) => {
                let mut v = t.nv_power_w.or(nv.power_w).unwrap_or(hi).clamp(lo, hi);
                let stock = nv.power_default.map_or("—".into(), |s| s.to_string());
                let hint = format!("Stock {stock} W · drawing {} W now", num(data.now.v[m::GPU_W], 0));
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
            ui.add_space(14.0);
            let Some((lo, hi)) = range else {
                unavailable(ui, label);
                continue;
            };
            let mut v = field.or(now).unwrap_or(0).clamp(lo, hi);
            if slider_row(ui, label, &mut v, (lo, hi), step, Some(0), "MHz", hint) {
                *field = Some(v);
            }
        }
    });
}

fn nv_fan_card(ui: &mut Ui, t: &mut Tune, nv: &NvState, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>) {
    card(ui, |ui| {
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
            let c = Curve { key: 0, temps: tune::FAN_TEMP, pcts, markers: vec![("GPU", gpu)], op: (gpu.is_finite() && pct.is_finite()).then_some((gpu, pct)), height: 250.0 };
            curve_editor(ui, pts, &c, f, drag);
            ui.add_space(4.0);
            let panic = format!("The fans go to full speed if the GPU reaches {} or its temperature can't be read.", temp(tune::FAN_PANIC_C.1, f));
            ui.label(RichText::new(panic).font(regular(SMALL)).color(pal().text3));
        }
    });
}

fn presets(app: &mut App, ui: &mut Ui, t: &mut Tune) {
    card(ui, |ui| {
        card_title(ui, icon::BOOKMARKS_SIMPLE, "Presets", "GPU settings · load one, then apply");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let current = t.gpu_only();
            if chip(ui, "Stock", current.is_empty(), false).0.clicked() {
                *t = t.stock_gpu();
            }
            let mut remove = None;
            for (i, p) in app.settings.presets.iter().enumerate() {
                let (r, x) = chip(ui, &p.name, current == p.cfg, true);
                if x {
                    remove = Some(i);
                } else if r.clicked() {
                    *t = t.with_gpu(&Tune::from_cfg(&p.cfg));
                }
            }
            if let Some(i) = remove {
                let p = app.settings.presets.remove(i);
                app.sync_settings();
                app.toast(format!("Deleted preset “{}”", p.name), true);
            }
            if app.settings.presets.is_empty() {
                ui.label(RichText::new("Save your current settings as a preset to switch between tunes quickly.").font(regular(SMALL)).color(pal().text3));
            }
        });
    });
}

/// Preset chip; returns the response and whether its delete button was clicked.
fn chip(ui: &mut Ui, label: &str, selected: bool, deletable: bool) -> (egui::Response, bool) {
    let g = galley(ui.painter(), label, medium(BODY), pal().text);
    let extra = if deletable { 22.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 28.0 + extra, 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, label));
    let hovered = resp.hovered();
    let p = ui.painter();
    let (fill, stroke) = if selected { (mix(pal().card, pal().accent, 0.22), pal().accent_fg) } else if hovered { (pal().raised_hi, pal().border_hi) } else { (pal().raised, pal().border) };
    p.rect(rect, 16, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    p.galley(pos2(rect.left() + 14.0, rect.center().y - g.size().y / 2.0), g, pal().text);
    let mut deleted = false;
    if deletable {
        let xr = Rect::from_center_size(pos2(rect.right() - 17.0, rect.center().y), vec2(20.0, 20.0));
        let x = ui.interact(xr, resp.id.with("x"), Sense::click()).on_hover_text("Delete preset");
        let p = ui.painter();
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

fn power_card(ui: &mut Ui, t: &mut Tune, st: &State, data: &Shared) {
    card(ui, |ui| {
        card_title(ui, icon::LIGHTNING, "Power & clocks", "");
        ui.add_space(10.0);
        if let Some((lo, hi)) = st.power_range {
            let mut v = t.power_w.or(st.power_w).unwrap_or(lo).clamp(lo, hi);
            let stock = st.power_default;
            let now = num(data.now.v[m::GPU_W], 0);
            // AMD's Windows driver only takes a percentage of the card's stock limit
            let (unit, step, hint) = if cfg!(windows) {
                ("%", 1, format!("Relative to the card's stock limit · drawing {now} W now"))
            } else {
                ("W", 5, format!("Stock {} W · drawing {now} W now", stock.map_or("—".into(), |s| s.to_string())))
            };
            if slider_row(ui, "Power limit", &mut v, (lo, hi), step, stock, unit, &hint) {
                t.power_w = Some(v);
            }
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.sclk_range {
            let mut v = t.sclk_max.or(st.sclk_max).unwrap_or(hi).clamp(lo, hi);
            let hint = format!("Running at {} MHz now", num(data.now.v[m::GPU_SCLK], 0));
            // RX 9000 on Windows: an offset from the card's own maximum
            let label = if lo < 0 { "Core clock offset" } else { "Max core clock" };
            if slider_row(ui, label, &mut v, (lo, hi), 10, None, "MHz", &hint) {
                t.sclk_max = Some(v);
            }
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.sclk_min_range {
            let mut v = t.sclk_min.or(st.sclk_min).unwrap_or(lo).clamp(lo, hi);
            if slider_row(ui, "Min core clock", &mut v, (lo, hi), 10, None, "MHz", "Raising it can smooth out stutter, at the cost of power at idle.") {
                t.sclk_min = Some(v);
            }
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.mclk_range {
            let mut v = t.mclk_max.or(st.mclk_max).unwrap_or(hi).clamp(lo, hi);
            // Linux reports GDDR6 at 1/16 of its data rate; Windows' MHz don't map to Gbps the same way
            let hint = if cfg!(windows) { String::new() } else { format!("{} Gbps effective", num(v as f32 * 16.0 / 1000.0, 1)) };
            if slider_row(ui, "Max memory clock", &mut v, (lo, hi), 5, None, "MHz", &hint) {
                t.mclk_max = Some(v);
            }
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.vo_range {
            // RX 6000 and 7000 on Windows: the highest voltage itself rather than an offset
            let absolute = lo > 0;
            let mut v = t.voltage_offset_mv.or(st.voltage_offset_mv).unwrap_or(if absolute { hi } else { 0 }).clamp(lo, hi);
            let (label, stock, hint) = if absolute {
                ("Max voltage", None, "Lower values undervolt. Too low can crash games; step down 10 mV at a time.")
            } else {
                ("Voltage offset", Some(0), "Negative values undervolt. Too far can crash games; step down 10 mV at a time.")
            };
            if slider_row(ui, label, &mut v, (lo, hi), 5, stock, "mV", hint) {
                t.voltage_offset_mv = Some(v);
            }
            ui.add_space(14.0);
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

fn fan_card(ui: &mut Ui, t: &mut Tune, st: &State, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>) {
    card(ui, |ui| {
        let ty = card_title(ui, icon::FAN, "GPU fan", "");
        let p = ui.painter();
        let r = ui.max_rect();
        p.text(pos2(r.right(), ty), Align2::RIGHT_CENTER, format!("{} RPM · {}%", num(data.now.v[m::GPU_FAN], 0), num(data.now.v[m::GPU_FAN_PCT], 0)), medium(BODY), pal().text2);
        ui.add_space(10.0);
        if !st.fan_curve.is_empty() {
            let (temps, pcts) = (st.fan_temp_range.unwrap_or((25, 100)), st.fan_pct_range.unwrap_or((15, 100)));
            // a curve with another point count (old file, preset from another GPU) can't be applied: start from the GPU's
            let mut pts = t.fan_curve.clone().filter(|p| p.len() == st.fan_curve.len()).unwrap_or_else(|| curve_seed(&st.fan_curve, temps, pcts));
            let (hot, pct) = (data.now.v[m::GPU_HOT], data.now.v[m::GPU_FAN_PCT]);
            let c = Curve {
                key: 0,
                temps,
                pcts,
                markers: vec![("Hotspot", hot)],
                op: (hot.is_finite() && pct.is_finite()).then_some((hot, pct)),
                height: 250.0,
            };
            if curve_editor(ui, &mut pts, &c, f, drag) {
                t.fan_curve = Some(pts);
            }
            ui.add_space(14.0);
        }
        if st.zero_rpm.is_some() || cfg!(target_os = "linux") {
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
            ui.add_space(14.0);
        }
        if let Some((lo, hi)) = st.fan_min_range {
            let mut v = t.fan_min_pwm.or(st.fan_min_pwm).unwrap_or(lo).clamp(lo, hi);
            if slider_row(ui, "Minimum fan speed", &mut v, (lo, hi), 1, None, "%", "The fans never spin slower than this while running.") {
                t.fan_min_pwm = Some(v);
            }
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

fn cpu_tab(ui: &mut Ui, data: &Shared, t: &mut Tune) {
    let Some(cs) = data.cpu.clone() else {
        return empty(ui, "Nothing to tune on this processor", "Linux doesn't offer adjustable power or clock limits for it. It can still be monitored on the other pages.");
    };
    let t = std::cell::RefCell::new(t);
    split(ui, |ui| cpu_power_card(ui, &mut t.borrow_mut(), &cs, data), |ui| cpu_clock_card(ui, &mut t.borrow_mut(), &cs, data));
}

fn cpu_power_card(ui: &mut Ui, t: &mut Tune, cs: &CpuState, data: &Shared) {
    card(ui, |ui| {
        let ty = card_title(ui, icon::LIGHTNING, "Power limits", "");
        let r = ui.max_rect();
        ui.painter().text(pos2(r.right(), ty), Align2::RIGHT_CENTER, format!("Drawing {} W", num(data.now.v[m::CPU_W], 0)), medium(BODY), pal().text2);
        ui.add_space(10.0);
        // AMD's limits (PPT) aren't open to Linux; a saved limit still shows its switch, to turn it off
        if cs.pl1_uw.is_none() && t.cpu_pl1_w.is_none() && t.cpu_pl2_w.is_none() {
            ui.label(RichText::new("Linux can't change this processor's power limits. Set them in the BIOS (AMD calls them PPT).").font(regular(SMALL)).color(pal().text3));
            return;
        }
        let tdp = cs.tdp_w.unwrap_or(125);
        let mut on = t.cpu_pl1_w.is_some() || t.cpu_pl2_w.is_some();
        let hint = if on { "" } else { "Off: the motherboard's own limits apply. Many boards ship with them effectively unlimited." };
        setting_row(ui, "Limit CPU power", hint, |ui| {
            if toggle(ui, &mut on, "Limit CPU power").changed() {
                // Intel's own pair for this CPU's rating: PL2 about 1.5× PL1
                (t.cpu_pl1_w, t.cpu_pl2_w) = if on { (Some(tdp), Some(((tdp as f32 * 1.52 / 5.0).round() * 5.0) as i64)) } else { (None, None) };
            }
        });
        if on {
            let (lo, hi) = tune::CPU_POWER;
            ui.add_space(14.0);
            let mut pl1 = t.cpu_pl1_w.unwrap_or(tdp).clamp(lo, hi);
            if slider_row(ui, "Sustained power (PL1)", &mut pl1, (lo, hi), 5, Some(tdp), "W", &format!("What the CPU may draw indefinitely. Rated {tdp} W.")) {
                t.cpu_pl1_w = Some(pl1);
                t.cpu_pl2_w = Some(t.cpu_pl2_w.unwrap_or(pl1).max(pl1));
            }
            ui.add_space(14.0);
            let mut pl2 = t.cpu_pl2_w.unwrap_or(pl1).clamp(lo, hi);
            if slider_row(ui, "Boost power (PL2)", &mut pl2, (lo, hi), 5, None, "W", "Allowed in bursts of up to about a minute, then the CPU settles to PL1.") {
                t.cpu_pl2_w = Some(pl2);
                t.cpu_pl1_w = Some(t.cpu_pl1_w.unwrap_or(pl2).min(pl2));
            }
        }
    });
}

fn cpu_clock_card(ui: &mut Ui, t: &mut Tune, cs: &CpuState, data: &Shared) {
    card(ui, |ui| {
        let ty = card_title(ui, icon::CPU, "Clocks", "");
        let r = ui.max_rect();
        let (v, u) = clock(data.now.v[m::CPU_MHZ_MAX]);
        ui.painter().text(pos2(r.right(), ty), Align2::RIGHT_CENTER, format!("Fastest core {v} {u}"), medium(BODY), pal().text2);
        ui.add_space(10.0);
        if let Some(stock) = cs.turbo {
            let mut on = t.cpu_turbo.unwrap_or(stock);
            let name = if data.info.cpu_name.contains("Intel") { "Turbo Boost" } else { "Core boost" };
            setting_row(ui, name, "Lets cores run above their base clock when there's power and thermal headroom.", |ui| {
                if toggle(ui, &mut on, name).changed() {
                    t.cpu_turbo = (on != stock || t.cpu_turbo.is_some()).then_some(on);
                }
            });
            ui.add_space(14.0);
        }
        let names: &[&str] = if cs.groups.len() > 1 { &["P-core max clock", "E-core max clock"] } else { &["Max clock"] };
        for (i, g) in cs.groups.iter().enumerate().take(2) {
            let field = if i == 0 { &mut t.cpu_p_max } else { &mut t.cpu_e_max };
            let (lo, hi) = g.range;
            let mut v = field.or(g.max).unwrap_or(hi).clamp(lo, hi);
            let base = g.base.map_or(String::new(), |b| format!(" · base {b} MHz"));
            if slider_row(ui, names[i], &mut v, (lo, hi), 100, Some(hi), "MHz", &format!("Stock {hi} MHz{base}")) {
                *field = (v != hi).then_some(v); // the top clock is stock
            }
            ui.add_space(14.0);
        }
        if !cs.epps.is_empty() {
            setting_row(ui, "Energy preference", "How eagerly cores clock up. Performance is the snappiest; Power saver runs cooler and quieter.", |ui| {
                egui::ComboBox::from_id_salt("epp").width(210.0).icon(caret).selected_text(epp_label(t.cpu_epp.as_deref())).show_ui(ui, |ui| {
                    if ui.selectable_label(t.cpu_epp.is_none(), "Default").clicked() {
                        t.cpu_epp = None;
                    }
                    for e in &cs.epps {
                        if ui.selectable_label(t.cpu_epp.as_ref() == Some(e), epp_label(Some(e.as_str()))).clicked() {
                            t.cpu_epp = Some(e.clone());
                        }
                    }
                });
            });
            ui.add_space(10.0);
        }
        ui.label(RichText::new("Voltage (undervolting) is set in the BIOS.").font(regular(SMALL)).color(pal().text3));
    });
}

fn fans_tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune) {
    // headers with a fan on them, plus any already set up (a stopped fan still needs its rule shown)
    let spinning = |n: &u8| data.now.v.get(m::FAN1 + *n as usize - 1).is_some_and(|r| *r > 0.0);
    let mut headers: Vec<u8> = data.info.fan_headers.iter().copied().filter(|n| spinning(n) || t.fans.contains_key(n)).collect();
    headers.extend(t.fans.keys().filter(|n| !headers.contains(n)).collect::<Vec<_>>());
    headers.sort_unstable();
    if headers.is_empty() {
        return empty(ui, "No case fans found", "Case-fan control needs the motherboard's fan controller (nct6775 driver).");
    }
    let (lo_c, lo_g) = tune::FAN_PANIC_C;
    let f = app.settings.fahrenheit;
    ui.label(
        RichText::new(format!(
            "Custom fans go to 100% if the CPU reaches {} or the GPU {}, or if a temperature can't be read. Whenever Cinder's service stops, they go back to the motherboard.",
            temp(lo_c, f),
            temp(lo_g, f)
        ))
        .font(regular(SMALL))
        .color(pal().text2),
    );
    ui.add_space(12.0);
    let names: Vec<String> = headers.iter().map(|&n| app.settings.fan_name(n)).collect();
    let (drag, renaming) = (&mut app.tuning.drag, &mut app.tuning.renaming);
    let mut each = |ui: &mut Ui, i: usize| {
        fan_header_card(ui, t, headers[i], &names[i], data, f, drag, renaming);
        ui.add_space(GAP);
    };
    if ui.available_width() >= 900.0 {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |c| {
            for i in 0..headers.len() {
                each(&mut c[i % 2], i);
            }
        });
    } else {
        for i in 0..headers.len() {
            each(ui, i);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fan_header_card(ui: &mut Ui, t: &mut Tune, n: u8, name: &str, data: &Shared, f: bool, drag: &mut Option<(u8, usize)>, renaming: &mut Option<(u8, String)>) {
    let v = &data.now.v;
    let rpm = v.get(m::FAN1 + n as usize - 1).copied().unwrap_or(f32::NAN);
    let live = data.helper.as_ref().and_then(|h| h["fans"][n.to_string()].as_i64());
    card(ui, |ui| {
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
            if segmented(ui, &format!("fan-mode-{n}"), &mut mode, &["Motherboard", "Fixed", "Curve"]) {
                match mode {
                    0 => {
                        t.fans.remove(&n);
                    }
                    1 => {
                        t.fans.insert(n, FanRule::Fixed(live.unwrap_or(50)));
                    }
                    _ => {
                        // a GPU without a temperature of its own (Intel's integrated graphics) can't drive a fan
                        let src = if v[m::GPU_EDGE].is_finite() || data.now.gpu_asleep { Src::Both } else { Src::Cpu };
                        t.fans.insert(n, FanRule::Curve(src, FAN_CURVE_DEFAULT.to_vec()));
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Some(icon::PENCIL_SIMPLE), "Rename", Kind::Ghost).clicked() {
                    *renaming = Some((n, name.to_string()));
                }
            });
        });
        ui.add_space(12.0);
        match t.fans.get_mut(&n) {
            None => {
                ui.label(RichText::new("The motherboard's own fan curve (set in the BIOS) controls this fan.").font(regular(SMALL)).color(pal().text3));
            }
            Some(FanRule::Fixed(p)) => {
                slider_row(ui, "Speed", p, (0, 100), 1, None, "%", "Runs at this speed all the time.");
            }
            Some(FanRule::Curve(src, pts)) => {
                setting_row(ui, "Follows", "", |ui| {
                    egui::ComboBox::from_id_salt(("fan-src", n)).width(190.0).icon(caret).selected_text(src_label(*src)).show_ui(ui, |ui| {
                        for s in Src::ALL {
                            ui.selectable_value(src, s, src_label(s));
                        }
                    });
                });
                ui.add_space(10.0);
                let (cpu, gpu) = (v[m::CPU_TEMP], v[m::GPU_EDGE]);
                let markers = match src {
                    Src::Cpu => vec![("CPU", cpu)],
                    Src::Gpu => vec![("GPU", gpu)],
                    Src::Both => vec![("CPU", cpu), ("GPU", gpu)],
                };
                // the operating point sits at whichever temperature is driving the fan
                let driver = markers.iter().map(|m| m.1).filter(|t| t.is_finite()).max_by(|a, b| tune::curve_at(pts, *a).total_cmp(&tune::curve_at(pts, *b)));
                let c = Curve { key: n, temps: tune::FAN_TEMP, pcts: (0, 100), markers, op: driver.zip(live.map(|p| p as f32)), height: 200.0 };
                curve_editor(ui, pts, &c, f, drag);
            }
        }
    });
}

fn rename_dialog(app: &mut App, ui: &mut Ui) {
    let Some((n, mut text)) = app.tuning.renaming.take() else { return };
    let resp = modal("fan-name").show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(format!("Rename fan header {n}")).font(semibold(TITLE)).color(pal().text));
        ui.add_space(4.0);
        ui.label(RichText::new("For example “AIO radiator” or “Rear exhaust”. Leave it empty for the default name.").font(regular(BODY)).color(pal().text2));
        ui.add_space(14.0);
        let edit = ui.add(egui::TextEdit::singleline(&mut text).char_limit(40).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)));
        edit.request_focus();
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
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
            app.settings.fan_names.remove(&n.to_string());
        } else {
            app.settings.fan_names.insert(n.to_string(), name);
        }
        app.sync_settings();
    } else if resp.inner.is_none() && !resp.should_close() {
        app.tuning.renaming = Some((n, text));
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
                if ui.add_sized([cell - 6.0, 26.0], dv).on_hover_text(format!("Point {}", i + 1)).changed() {
                    pts[i][row] = pts[i][row].clamp(lo, hi.max(lo)); // egui clamps typing and dragging, not arrow keys or screen readers
                }
                ui.add_space(6.0);
            }
        });
        ui.add_space(4.0);
    }
    pts != before.as_slice()
}

fn guard_card(ui: &mut Ui, t: &mut Tune, data: &Shared, setup_needed: bool) {
    card(ui, |ui| {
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
        let status = match &data.helper {
            _ if setup_needed => "Starts working after setup.".to_string(),
            None => "Background service not running.".to_string(),
            Some(h) if h["guard_paused"].as_bool() == Some(true) => "Paused: the tune kept reverting. Apply again to retry.".to_string(),
            Some(h) if h["guard"].as_bool() == Some(true) => match h["restores"].as_u64().unwrap_or(0) {
                0 => "Watching. Nothing has needed fixing since boot.".to_string(),
                n => format!("Restored your tune {n} time{} since boot (last: {}).", if n == 1 { "" } else { "s" }, h["last_drift"].as_str().unwrap_or("settings")),
            },
            Some(_) => "Off.".to_string(),
        };
        ui.label(RichText::new(status).font(regular(SMALL)).color(pal().text3));
    });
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
    let mut cfg = draft.to_cfg(&base);
    nv_gate(&mut cfg, data.nv.as_ref(), app.settings.nvidia_tuning);
    match settings::save_atomic(&settings::tune_path(), serde_json::to_string_pretty(&Value::Object(cfg.clone())).unwrap_or_default().as_bytes()) {
        Ok(()) => {
            app.tuning.base = Some(draft);
            data.tune_saved = Ok(cfg); // the sampler re-reads the file later; don't let the editor snap back meanwhile
            app.apply_tune(ctx);
        }
        Err(e) => app.toast(format!("Couldn't save the tune: {e}"), false),
    }
}

/// The root helper (and the Windows task) ignores NVIDIA settings unless the alpha switch was on when the tune was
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
    // the task may serve another Windows account's tune: that one stays
    #[cfg(windows)]
    if !on && crate::nvtask::status()["nv_other"] != true {
        app.nvidia_task(ctx, false);
    }
}

fn preset_dialog(app: &mut App, ui: &mut Ui) {
    if !app.tuning.naming {
        return;
    }
    let resp = modal("preset-name").show(ui.ctx(), |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new("Save as preset").font(semibold(TITLE)).color(pal().text));
        ui.add_space(4.0);
        ui.label(RichText::new("Saves the power, clock, voltage and fan settings in the editor.").font(regular(BODY)).color(pal().text2));
        ui.add_space(14.0);
        let edit = ui.add(egui::TextEdit::singleline(&mut app.tuning.preset_name).desired_width(f32::INFINITY).margin(egui::Margin::symmetric(10, 8)).font(regular(BODY)));
        edit.request_focus();
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.add_space(18.0);
        let mut done = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let name_ok = !app.tuning.preset_name.trim().is_empty();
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
        let name = app.tuning.preset_name.trim().to_string();
        let cfg = d.gpu_only();
        app.settings.presets.retain(|p| p.name != name);
        app.settings.presets.push(Preset { name: name.clone(), cfg });
        app.sync_settings();
        app.toast(format!("Saved preset “{name}”"), true);
    }
    if resp.inner.is_some() || resp.should_close() {
        app.tuning.naming = false;
    }
}


#[cfg(test)]
mod tests {
    use super::*;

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
            ctx.run_ui(Default::default(), |ui| fan_card(ui, &mut t, &st, &data, false, &mut None)).textures_delta.clear();
        }
        assert_eq!(t.fan_curve, None);
        // nor is a saved curve that doesn't fit this GPU's ranges rewritten behind the user's back
        let mut t = Tune { fan_curve: Some(vec![[0, 0]; 5]), ..Default::default() };
        ctx.run_ui(Default::default(), |ui| fan_card(ui, &mut t, &st, &data, false, &mut None)).textures_delta.clear();
        assert_eq!(t.fan_curve, Some(vec![[0, 0]; 5]));
        // the editor starts from the default curve instead, inside the GPU's ranges
        assert_eq!(curve_seed(&st.fan_curve, (25, 100), (15, 100)), FAN_CURVE_DEFAULT.to_vec());
        assert_eq!(curve_seed(&st.fan_curve, (35, 100), (15, 90)), vec![[35, 30], [45, 40], [60, 60], [70, 85], [80, 90]]);
        let gpus = vec![[40, 20], [60, 35], [75, 55], [85, 100], [95, 100]];
        assert_eq!(curve_seed(&gpus, (25, 100), (15, 100)), gpus);
        assert_eq!(curve_seed(&st.fan_curve, (100, 25), (15, 100)).len(), 5); // a reversed range from a driver can't panic
    }

    #[test]
    fn nvidia_settings_round_trip() {
        let saved: Cfg = serde_json::from_value(json!({"nvidia_alpha": true, "nv_pci": "0000:01:00.0", "nv_power_w": 300, "nv_core_offset_mhz": 120,
                                                       "nv_mem_offset_mhz": -50, "nv_fan_curve": [[30, 35], [60, 55], [80, 100]], "power_w": 400})).unwrap();
        let t = Tune::from_cfg(&saved);
        assert_eq!((t.nv_power_w, t.nv_core_offset, t.nv_mem_offset), (Some(300), Some(120), Some(-50)));
        assert_eq!(t.to_cfg(&saved), saved); // unknown keys (the switch, the card) kept
        // presets carry NVIDIA settings; stock drops them
        assert_eq!(t.gpu_only().len(), 5);
        assert_eq!(t.stock_gpu().to_cfg(&Cfg::new()), Cfg::new());
        // a curve the helper would refuse isn't loaded into the editor
        let bad: Cfg = serde_json::from_value(json!({"nv_fan_curve": [[60, 35], [30, 55]]})).unwrap();
        assert_eq!(Tune::from_cfg(&bad).nv_fan_curve, None);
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
                nv_power_card(ui, &mut t, nv, &data);
                nv_fan_card(ui, &mut t, nv, &data, false, &mut None);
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
