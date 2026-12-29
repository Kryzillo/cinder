//! The Stress test page: set up a processor or graphics test, watch it run, and read the results.

use super::overview::locked_power;
use super::tuning::{fit_cols, setting_row, slider_row};
use super::{cols, kv_rows};
use crate::app::{App, Confirm};
use crate::sampler::{Info, Reading, Shared, Throttle, m, why};
use crate::stress::{self, End, Kind, Live, Plan, Record, Safety, cpu, gpu};
use crate::theme::*;
// `Kind` here is the test's (processor or graphics); the button's kind goes by `Button`
use crate::widgets::{Kind as Button, *};
use egui::{Align, Align2, Color32, Layout, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

/// How long a test can be set to run.
const DURATIONS: [(u32, &str); 5] = [(60, "1 min"), (300, "5 min"), (600, "10 min"), (1800, "30 min"), (3600, "60 min")];

// the test isn't tied to a core on Windows: each says only what's true where it runs. (What this PC reports of the
// processor is the set-up card's to say: a temperature it can't read is named there, with why.)
const CPU_ABOUT: &str = if cfg!(windows) {
    "Runs sums with known answers on every processor thread, or on one thread, and checks each result. While it runs, Cinder shows what this PC reports of the processor: how hot it gets, the clock speed it holds, the power it draws and whether anything holds it back. A wrong answer means the processor isn't stable at its current settings."
} else {
    "Runs sums with known answers on every processor thread, or on one thread on the fastest core, and checks each result. While it runs, Cinder shows what this PC reports of the processor: how hot it gets, the clock speed it holds, the power it draws and whether anything holds it back. A wrong answer means the processor isn't stable at its current settings."
};
const SINGLE_HINT: &str = if cfg!(windows) { "One thread, on whichever core Windows gives it: shows the top boost clock and how one core copes." } else { "One thread on the fastest core: shows the top boost clock and how one core copes." };
const GPU_ABOUT: &str = "Opens a second window that draws a demanding scene on the graphics card Cinder is showing, while this window watches the card's temperatures, clocks, power and fan from outside. A driver reset, a crash or a hang of that window ends the test and is reported.";

/// The page's own state (which tab, the plan being set up).
pub struct StressUi {
    /// 0 Processor, 1 Graphics.
    pub tab: usize,
    /// The test being set up on each tab.
    pub cpu: Plan,
    pub gpu: Plan,
    /// The past result that's open (its start time) in place of the newest.
    pub open: Option<u64>,
    /// What the test does and can't do is unfolded.
    pub about: bool,
    /// The safety limits have been set from this PC's hardware, once it was read.
    fitted: bool,
}

impl StressUi {
    /// The limits a processor test stops at: the user's own from this page, which start out fitted to this PC once
    /// its hardware has been read. For the page, and for a test started from elsewhere (the Processor tab's benchmark).
    pub fn cpu_stop(&mut self, data: &Shared) -> Safety {
        if !self.fitted && !data.hist.is_empty() {
            self.fitted = true;
            (self.cpu.stop, self.gpu.stop) = (Safety::for_pc(&data.info), Safety::for_pc(&data.info));
        }
        self.cpu.stop
    }
}

impl Default for StressUi {
    fn default() -> Self {
        StressUi {
            tab: 0,
            cpu: Plan { kind: Kind::Cpu, secs: 300, ..Default::default() },
            gpu: Plan { kind: Kind::Gpu, secs: 300, level: gpu::LEVELS.len() / 2, ..Default::default() },
            open: None,
            about: false,
            fitted: false,
        }
    }
}

/// Buttons at the right of the page's title: Stop, while a test runs (the page below may be scrolled).
pub fn header_actions(app: &mut App, ui: &mut Ui, _data: &mut Shared) {
    if app.stress.status().is_some() && button(ui, Some(icon::STOP), "Stop test", Button::Danger).clicked() {
        stress::stop(&app.stress);
    }
}

pub fn show(app: &mut App, ui: &mut Ui, data: &Shared) {
    let st = app.stress.view();
    let f = app.settings.fahrenheit;
    let su = &mut app.stress_ui;
    su.cpu_stop(data);
    // while a test runs the page is that test's
    if let Some(l) = &st.live {
        su.tab = (l.rec.kind == Kind::Gpu) as usize;
        // and its result is what shows when it ends, not one opened before it began
        su.open = None;
    }
    ui.add_enabled_ui(st.live.is_none(), |ui| tabs(ui, "stress-tab", &mut su.tab, &[(icon::CPU, "Processor"), (icon::GRAPHICS_CARD, "Graphics")]));
    ui.add_space(GAP);
    let kind = if su.tab == 0 { Kind::Cpu } else { Kind::Gpu };
    for e in st.notice.iter().chain(&st.error) {
        ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING_CIRCLE)).font(regular(BODY)).color(pal().crit)).wrap());
        ui.add_space(GAP);
    }
    match &st.live {
        Some(live) => live_view(app, ui, data, live, f),
        None => {
            // a result that was opened from the list, else the one from the test that just ended
            let open = app.stress_ui.open.and_then(|at| st.records.iter().find(|r| r.at == at && r.kind == kind));
            if let Some(r) = open.or(st.last.as_ref().filter(|r| r.kind == kind)) {
                result_card(ui, r, f);
                ui.add_space(GAP);
            }
            setup(app, ui, data, kind, f);
        }
    }
    ui.add_space(GAP);
    past_card(app, ui, &st.records, kind, f);
}

// ---------------------------------------------------------------- setting a test up

fn setup(app: &mut App, ui: &mut Ui, data: &Shared, kind: Kind, f: bool) {
    if data.hist.is_empty() {
        return empty(ui, "Reading this PC's hardware…", "A test can be set up once Cinder has its first readings.");
    }
    let cant = match kind {
        Kind::Gpu if app.safe.is_some() => Some(("Not available in safe mode", "In safe mode Cinder draws in software and leaves the graphics driver alone, so it doesn't load the graphics card either. Use “Try normal mode” above, then come back.")),
        Kind::Gpu if data.info.gpu_key.is_empty() => Some(("No graphics card to test", "Cinder couldn't find a graphics card it can read on this PC, so it couldn't watch one under load.")),
        _ => None,
    };
    match cant {
        Some((title, body)) => empty(ui, title, body),
        None => setup_cards(app, ui, data, kind, f),
    }
    ui.add_space(GAP);
    about_card(ui, kind, &mut app.stress_ui.about);
}

/// What the test does, and what it can't: folded away, as it's read once.
fn about_card(ui: &mut Ui, kind: Kind, open: &mut bool) {
    let (about, limits) = if kind == Kind::Cpu { (CPU_ABOUT, cpu::LIMITS) } else { (GPU_ABOUT, gpu::LIMITS) };
    card(ui, |ui| {
        fold(ui, open, "What this test does, and what it can't", |ui| {
            // (a line of text wider than this is hard to follow)
            ui.set_max_width(ui.available_width().min(900.0));
            ui.add(egui::Label::new(RichText::new(about).font(regular(BODY)).color(pal().text2)).wrap());
            if !limits.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new("What it can't do").font(medium(BODY)).color(pal().text));
            }
            for l in limits {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").font(regular(BODY)).color(pal().text3));
                    ui.add(egui::Label::new(RichText::new(*l).font(regular(BODY)).color(pal().text2)).wrap());
                });
            }
        });
    });
}

/// One of the watched temperatures has no reading here: what state that is, and why. The processor's are the state
/// and the reason found with the hardware ("Needs more rights" beside "needs the hardware service", never "not
/// available" beside it). With no such reason this PC has the sensor and only this second is without a reading.
fn missing(idx: usize, blind: bool, info: &Info) -> (&'static str, &str) {
    match idx {
        m::CPU_HOT => info.gap(Reading::CpuTemp).words().unwrap_or(("No reading right now", "The processor's temperature has no reading this second.")),
        _ if blind => ("Not available on this PC", "Cinder can't read this graphics card's temperature."),
        _ => ("Not available on this PC", "This graphics card doesn't report it."),
    }
}

/// What's said under a limit's slider: the reading now, and for the processor where its own limit lies.
fn limit_hint(idx: usize, info: &Info, limit: f32, now: f32, f: bool) -> String {
    let now = format!("Now {}.", temp(now, f));
    // a limit Cinder assumed for this kind of processor is said to be that, never passed off as read from it
    let shown = |own: f32| if info.cpu_limit_est { format!("about {} (typical for this kind of processor)", temp(own, f)) } else { temp(own, f) };
    match stress::cpu_own_limit(info).filter(|_| idx == m::CPU_HOT) {
        Some(own) if limit > own => format!("{now} Above the processor's own limit, {}, this {} the test: the processor slows itself down first.", shown(own), if info.cpu_limit_est { "may never stop" } else { "never stops" }),
        Some(own) => format!("{now} The processor slows itself down at {}.", shown(own)),
        None => now,
    }
}

/// An option of the test: its name, the choices under it (beside it they'd be a whole wide card away), what the choice means.
fn option(ui: &mut Ui, label: &str, hint: &str, choices: impl FnOnce(&mut Ui)) {
    ui.label(RichText::new(label).font(medium(BODY)).color(pal().text));
    choices(ui);
    if !hint.is_empty() {
        ui.label(RichText::new(hint).font(regular(SMALL)).color(pal().text3));
    }
    ui.add_space(10.0);
}

/// The options, the temperatures it stops at (beside them where there's room), and Start under both.
fn setup_cards(app: &mut App, ui: &mut Ui, data: &Shared, kind: Kind, f: bool) {
    let cpu = kind == Kind::Cpu;
    let mut plan = if cpu { app.stress_ui.cpu.clone() } else { app.stress_ui.gpu.clone() };
    let cols: &[(f32, &[usize])] = if fit_cols(ui.available_width()) > 1 { &[(1.0, &[0]), (1.0, &[1])] } else { &[(1.0, &[0, 1])] };
    balance(ui, "stress-cards", cols, &[], |ui, i, extra| {
        card_taller(ui, extra, |ui| match i {
            0 => options(ui, &mut plan, cpu, if cpu { &data.info.cpu_name } else { &data.info.gpu_name }),
            _ => stops(ui, &mut plan, data, kind, f),
        })
    });
    ui.add_space(GAP);
    let go = card(ui, |ui| start(ui, &plan, stress::blind(kind, &data.now)));
    let slot = if cpu { &mut app.stress_ui.cpu } else { &mut app.stress_ui.gpu };
    *slot = plan.clone();
    if go {
        if cpu {
            // the result is named after the processor tune in force, so runs can be compared
            plan.label = super::tuning::cpu_label(data.tune_saved.as_ref().unwrap_or(&Default::default()), &app.settings.cpu_presets);
        }
        app.confirm = Some(Confirm::Stress(plan));
    }
}

fn options(ui: &mut Ui, plan: &mut Plan, cpu: bool, part: &str) {
    card_title(ui, icon::SLIDERS_HORIZONTAL, "Set up", part);
    ui.add_space(6.0);
    if cpu {
        option(ui, "Load", if plan.single { SINGLE_HINT } else { "Every thread at once: the most heat and power this test makes." }, |ui| {
            let mut i = plan.single as usize;
            if segmented(ui, "stress-load", &mut i, &["All cores", "Single core"]) {
                plan.single = i == 1;
            }
        });
    } else {
        plan.level = plan.level.min(gpu::LEVELS.len().saturating_sub(1));
        let names: Vec<&str> = gpu::LEVELS.iter().map(|l| l.0).collect();
        option(ui, "Workload", gpu::LEVELS.get(plan.level).map_or("", |l| l.1), |ui| {
            segmented(ui, "stress-level", &mut plan.level, &names);
        });
    }
    option(ui, "Duration", "", |ui| {
        let mut i = DURATIONS.iter().position(|d| d.0 == plan.secs).unwrap_or(1);
        if segmented(ui, "stress-secs", &mut i, &DURATIONS.map(|d| d.1)) {
            plan.secs = DURATIONS[i].0;
        }
    });
}

fn stops(ui: &mut Ui, plan: &mut Plan, data: &Shared, kind: Kind, f: bool) {
    card_title(ui, icon::SHIELD_CHECK, "Stop by itself at", "");
    ui.add_space(6.0);
    let blind = stress::blind(kind, &data.now);
    for (i, (name, idx, limit)) in stress::watched(kind, &plan.stop).into_iter().enumerate() {
        if i > 0 {
            ui.add_space(10.0); // so a hint reads as belonging to the slider above it
        }
        let (label, now) = (format!("{name} temperature"), stress::reading(&data.now, idx));
        let asleep = data.now.asleep_temps.contains(&idx);
        if !now.is_finite() && !asleep {
            // a limit that can't be enforced is said to be so, before the test starts
            let (state, why) = missing(idx, blind, &data.info);
            setting_row(ui, &label, why, |ui| {
                ui.label(RichText::new(state).font(regular(BODY)).color(pal().text3));
            });
            continue;
        }
        let (lo, hi) = stress::limit_range(idx, &data.info);
        let shown = |c: f32| temp_val(c, f).round() as i64;
        let mut v = shown(limit.clamp(lo, hi));
        let hint = if asleep { "The card is asleep. Its temperature shows once the test wakes it.".into() } else { limit_hint(idx, &data.info, limit, now, f) };
        if slider_row(ui, &label, &mut v, (shown(lo), shown(hi)), 1, None, temp_unit(f), &hint) {
            *plan.stop.limit_mut(idx) = (if f { (v as f32 - 32.0) / 1.8 } else { v as f32 }).clamp(lo, hi);
        }
    }
}

/// Start, with what must be known before it. True when clicked.
fn start(ui: &mut Ui, plan: &Plan, blind: bool) -> bool {
    if blind {
        let part = if plan.kind == Kind::Cpu { "processor" } else { "graphics card" };
        let text = format!("{} Cinder can't stop this test for heat on this PC. The {part} still protects itself by slowing down, but keep an eye on it yourself.", icon::WARNING);
        ui.add(egui::Label::new(RichText::new(text).font(regular(BODY)).color(pal().warn)).wrap());
        ui.add_space(4.0);
    }
    // on Windows the test itself keeps the PC awake (`stress::stay_awake`)
    let awake = if cfg!(windows) { "" } else { " Keep the PC awake: if it goes to sleep, the test ends." };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        let go = big_button(ui, icon::PLAY, "Start…", Button::Go).on_hover_text("Shows what to expect first. Nothing runs until you confirm there.").clicked();
        ui.add(egui::Label::new(RichText::new(format!("Runs for {}, then stops by itself.{awake}", stress::duration_text(plan.secs))).font(regular(BODY)).color(pal().text2)).wrap());
        go
    })
    .inner
}

// ---------------------------------------------------------------- while a test runs

/// "All cores · 20 threads", "Single core · tied to thread 4", "Heavy workload".
fn load(r: &Record) -> String {
    match (r.kind, r.single) {
        (Kind::Gpu, _) => gpu::LEVELS.get(r.level).map_or("Graphics".to_string(), |l| format!("{} workload", l.0)),
        (Kind::Cpu, true) => r.core.map_or("Single core".to_string(), |c| format!("Single core · tied to thread {c}")),
        (Kind::Cpu, false) if r.threads > 0 => format!("All cores · {} threads", r.threads),
        (Kind::Cpu, false) => "All cores".into(),
    }
}

/// `load`, with the tune's name when one was noted.
fn what(r: &Record) -> String {
    if r.label.is_empty() { load(r) } else { format!("{} · {} tune", load(r), r.label) }
}

/// The throttling indicator: its color, icon and words. Not being told is its own state, never "not throttling".
fn throttle_now(thr: Throttle, part: &str) -> (Color32, &'static str, String) {
    match thr {
        Throttle { can: 0, .. } => (pal().text3, icon::INFO, format!("Throttling can't be told: this PC doesn't report what holds the {part} back.")),
        Throttle { now: 0, can } => (pal().good, icon::CHECK_CIRCLE, format!("Not held back right now (this PC reports: {}).", why::text(can).to_lowercase())),
        Throttle { now, .. } => (if now & why::THERMAL != 0 { pal().crit } else { pal().warn }, icon::WARNING, format!("Held back right now by: {}.", why::text(now).to_lowercase())),
    }
}

/// "42 s", "3 min 10 s": a stretch of a test or a benchmark.
pub(super) fn span(secs: f32) -> String {
    let s = if secs.is_finite() { secs.max(0.0).round().min(4e9) as u64 } else { 0 };
    match s {
        s if s < 60 => format!("{s} s"),
        s if s % 60 == 0 => format!("{} min", s / 60),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

/// What a live graph plots, for its axis and values.
#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Temp,
    Clock,
    Watts,
}

/// One line of a live graph: its name, color and reading.
type Line = (&'static str, Color32, usize);
/// How a graph writes a value out.
type Text = Box<dyn Fn(f32) -> String>;

/// One live graph of the run so far, from the same history the Performance page draws.
fn graph(ui: &mut Ui, data: &Shared, t0: f64, (ic, title): (&str, &str), series: &[Line], axis: Axis, f: bool) {
    card_title(ui, ic, title, "");
    ui.add_space(2.0);
    // readings this PC doesn't have get no line and no legend entry
    let series: Vec<&Line> = series.iter().filter(|s| data.now.v[s.2].is_finite() || data.stats[s.2].max.is_finite()).collect();
    let unit = temp_unit(f);
    let (label, value): (Text, Text) = match axis {
        Axis::Temp => (Box::new(|x| format!("{}°", num(x, 0))), Box::new(move |x| format!("{} {unit}", num(x, 0)))),
        Axis::Clock => (Box::new(|x| if x <= 0.0 { "0".into() } else { format!("{} GHz", num(x / 1000.0, if (x / 1000.0).fract() == 0.0 { 0 } else { 1 })) }), Box::new(|x| format!("{} GHz", num(x / 1000.0, 2)))),
        Axis::Watts => (Box::new(|x| format!("{} W", num(x, 0))), Box::new(|x| format!("{} W", num(x, 0)))),
    };
    let conv: fn(f32) -> f32 = if axis == Axis::Temp && f { |x| temp_val(x, true) } else { |x| x };
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        for (name, color, idx) in &series {
            let raw = data.now.v[*idx];
            let shown = value(conv(raw));
            legend(ui, *color, name, if raw.is_finite() { &shown } else { "—" });
        }
    });
    ui.add_space(10.0);
    let c = Chart {
        id: title,
        series: series.iter().map(|(n, c, i)| Series { name: n.to_string(), color: *c, idx: *i }).collect(),
        height: ui.available_height().max(120.0),
        floor: (axis != Axis::Temp).then_some(0.0),
        ceil: None,
        conv,
        axis: &*label,
        value: &*value,
    };
    // the run's own window, never less than half a minute so the first seconds aren't one fat line
    chart(ui, &c, &data.hist, data.now.t, (data.now.t - t0).max(30.0));
}

/// Every fan with a reading, by name, and the reading as shown: a speed, or for a graphics card that reports its fan
/// only that way (NVIDIA's), a percentage.
fn fans(data: &Shared, names: &crate::settings::Settings) -> Vec<(String, String)> {
    let v = &data.now.v;
    let rpm = |x: f32| format!("{} RPM", num(x, 0));
    let gpu = if v[m::GPU_FAN].is_finite() { Some(rpm(v[m::GPU_FAN])) } else { v[m::GPU_FAN_PCT].is_finite().then(|| format!("{}%", num(v[m::GPU_FAN_PCT], 0))) };
    let case = data.info.fan_headers.iter().filter(|&&n| (1..=8).contains(&n) && super::has_fan(data, n)).map(|&n| (names.fan_name(n), v[m::FAN1 + n as usize - 1]));
    gpu.map(|speed| ("Graphics card".to_string(), speed)).into_iter().chain(case.map(|(name, x)| (name, rpm(x)))).collect()
}

fn fans_card(ui: &mut Ui, data: &Shared, names: &crate::settings::Settings) {
    card_title(ui, icon::FAN, "Fans", "");
    ui.add_space(4.0);
    let fans = fans(data, names);
    if fans.is_empty() {
        ui.label(RichText::new(super::no_fans(data)).font(regular(BODY)).color(pal().text3));
        return;
    }
    let row_h = (ui.available_height() / fans.len() as f32).clamp(18.0, 30.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, (name, value)) in fans.iter().enumerate() {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), row_h), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{name}: {value}")));
        line(ui.painter(), rect.left(), rect.right(), rect.center().y, name, value);
        if i + 1 < fans.len() {
            ui.painter().hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
        }
    }
}

/// Every logical processor's clock, in a grid: its number (P or E on a hybrid processor), GHz, and a bar against the
/// processor's top speed.
fn cores_card(ui: &mut Ui, data: &Shared, r: &Record) {
    let cores = &data.now.cores;
    let tied = r.core.filter(|_| r.single);
    let detail = match tied {
        Some(c) => format!("GHz · the test runs on thread {c}"),
        None if r.single => "GHz · the system picks the thread the test runs on".into(),
        None => "GHz".into(),
    };
    card_title(ui, icon::CPU, "Clock per thread", &detail);
    if !cores.iter().any(|c| c.mhz.is_finite()) {
        ui.label(RichText::new("This PC doesn't report a clock for each thread.").font(regular(BODY)).color(pal().text3));
        return;
    }
    // (`f32::max` passes over a missing reading)
    let top = cores.iter().map(|c| c.mhz).fold(data.cpu_top_mhz(), f32::max).max(1.0);
    let w = ui.available_width();
    let n_cols = ((w + 12.0) / 92.0).floor().max(1.0) as usize;
    let cell_w = (w + 12.0) / n_cols as f32;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, cores.len().div_ceil(n_cols) as f32 * 38.0), Sense::hover());
    let said: Vec<String> = cores.iter().enumerate().map(|(i, c)| format!("thread {i}: {} GHz", num(c.mhz / 1000.0, 2))).collect();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, said.join(", ")));
    let p = ui.painter();
    for (i, c) in cores.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + (i % n_cols) as f32 * cell_w, rect.top() + (i / n_cols) as f32 * 38.0), vec2(cell_w - 12.0, 38.0));
        let name = format!("{}{i}", ["", "P", "E"].get(c.kind as usize).copied().unwrap_or(""));
        let mine = tied == Some(i as u32);
        // the test's own thread is named in the card's title; here it's also marked, in more than color
        p.text(pos2(cell.left(), cell.top() + 12.0), Align2::LEFT_CENTER, if mine { format!("{name} {}", icon::PLAY) } else { name }, regular(SMALL), if mine { pal().text } else { pal().text3 });
        p.text(pos2(cell.right(), cell.top() + 12.0), Align2::RIGHT_CENTER, num(c.mhz / 1000.0, 2), medium(BODY), pal().text);
        meter(p, Rect::from_min_size(pos2(cell.left(), cell.top() + 25.0), vec2(cell.width(), 4.0)), c.mhz / top, pal().cpu);
    }
}

/// The four big figures: label, value, unit, the line beneath.
fn figures(data: &Shared, r: &Record, f: bool, setup_needed: bool) -> [(&'static str, String, &'static str, String); 4] {
    let (v, cpu) = (&data.now.v, r.kind == Kind::Cpu);
    let watch = stress::watched(r.kind, &r.stop);
    // the first watched temperature this PC has; NVIDIA and Intel cards report one, AMD's hotspot is the hotter
    let (name, idx, limit) = *watch.iter().rev().filter(|w| w.1 != m::GPU_MEMT).find(|w| v[w.1].is_finite()).unwrap_or(&watch[0]);
    let now = stress::reading(&data.now, idx);
    let temp_label = match idx {
        m::GPU_HOT => "Hotspot",
        _ => "Temperature",
    };
    let stops = if now.is_finite() { format!("Stops at {}", temp(limit, f)) } else { format!("{name}: not reported") };
    let mhz = if !cpu {
        v[m::GPU_SCLK]
    } else if !r.single {
        v[m::CPU_MHZ]
    } else {
        r.core.and_then(|c| data.now.cores.get(c as usize)).map_or(v[m::CPU_MHZ_MAX], |c| c.mhz)
    };
    let (ck, cu) = clock(mhz);
    let clock_sub = match cpu {
        true if data.cpu_top_mhz() > 0.0 && mhz.is_finite() => format!("{}% of its top speed", num(mhz / data.cpu_top_mhz() * 100.0, 0)),
        false if v[m::GPU_MCLK].is_finite() => format!("Memory {} MHz", num(v[m::GPU_MCLK], 0)),
        _ => String::new(),
    };
    let w = v[if cpu { m::CPU_W } else { m::GPU_W }];
    let power_sub = if w.is_finite() { format!("Peak {} W", num(r.power_max.unwrap_or(f32::NAN), 0)) } else if cpu && data.now.cpu_locked { locked_power(data, setup_needed).map_or("No reading yet", |why| why[0]).into() } else { "Not reported on this PC".into() };
    let usage = v[if cpu { m::CPU_USE } else { m::GPU_USE }];
    let score = r.score.map_or("—".to_string(), |s| num(s as f32, if s < 100.0 { 1 } else { 0 }));
    [
        (temp_label, num(temp_val(now, f), 0), temp_unit(f), stops),
        (if cpu { "Clock" } else { "Core clock" }, ck, cu, clock_sub),
        ("Power", num(w, 0), "W", power_sub),
        ("Score", score, if cpu { "blocks/s" } else { "passes/s" }, if usage.is_finite() { format!("Usage {}%", num(usage, 0)) } else { String::new() }),
    ]
}

fn live_view(app: &mut App, ui: &mut Ui, data: &Shared, live: &Live, f: bool) {
    let r = &live.rec;
    let cpu = r.kind == Kind::Cpu;
    let (color, part) = if cpu { (pal().cpu, "processor") } else { (gpu_color(), "graphics card") };
    card(ui, |ui| {
        card_title(ui, if cpu { icon::CPU } else { icon::GRAPHICS_CARD }, if cpu { "Processor test running" } else { "Graphics test running" }, &what(r));
        ui.add_space(4.0);
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
        meter(ui.painter(), bar, r.ran_s / r.secs.max(1) as f32, color);
        ui.horizontal(|ui| {
            ui.set_min_height(52.0);
            let progress = match (live.starting, live.stopping) {
                (_, true) => "Stopping…".to_string(),
                (true, _) => "Starting the load…".to_string(),
                _ => format!("{} left of {}", stress::mmss(r.secs as f32 - r.ran_s), stress::duration_text(r.secs)),
            };
            ui.label(RichText::new(progress).font(semibold(TITLE)).color(pal().text));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled_ui(!live.stopping, |ui| big_button(ui, icon::STOP, "Stop test", Button::Danger)).inner.clicked() {
                    stress::stop(&app.stress);
                }
            });
        });
        let (fr, _) = ui.allocate_exact_size(vec2(ui.available_width(), 80.0), Sense::hover());
        let w = fr.width() / 4.0;
        for (i, (label, value, unit, sub)) in figures(data, r, f, app.setup_needed).iter().enumerate() {
            metric(ui.painter(), pos2(fr.left() + i as f32 * w, fr.top() + 6.0), label, value, unit, sub, FIGURE, pal().text);
        }
        // the throttling indicator: an icon and words, with how long it has added up to so far
        let (cpu_thr, cpu_zone) = data.now.cpu_held();
        let (c, ic, mut text) = throttle_now(if cpu { cpu_thr } else { data.now.gpu_thr }, part);
        // Windows only knows a thermal zone is limiting, which may not be the processor's own doing
        if let Some((_, zone)) = cpu_zone.filter(|_| cpu) {
            text = format!("{zone}.");
        }
        if let Some(s) = r.throttle_s.filter(|s| *s > 0.0) {
            text += &format!(" Held back for about {} so far.", span(s));
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(ic).font(regular(16.0)).color(c));
            ui.label(RichText::new(text).font(regular(BODY)).color(pal().text2));
        });
        // the graphics memory has a limit of its own, which can end the test before the chip's does
        if let Some((name, idx, limit)) = stress::watched(r.kind, &r.stop).into_iter().find(|w| w.1 == m::GPU_MEMT && data.now.v[w.1].is_finite()) {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new(icon::THERMOMETER).font(regular(16.0)).color(pal().text3));
                ui.label(RichText::new(format!("{name} {} · stops at {}", temp(data.now.v[idx], f), temp(limit, f))).font(regular(BODY)).color(pal().text2));
            });
        }
    });
    ui.add_space(GAP);
    let (temps, clocks, power): (Vec<Line>, [Line; 2], [Line; 1]) = if cpu {
        (vec![("Processor", pal().cpu, m::CPU_TEMP), (if data.info.cpu_dies { "Hottest die" } else { "Hottest core" }, pal().aqua, m::CPU_HOT)], [("Average", pal().cpu, m::CPU_MHZ), ("Fastest core", pal().aqua, m::CPU_MHZ_MAX)], [("Processor", pal().cpu, m::CPU_W)])
    } else {
        // a third color for the memory's line, whichever two the card's maker already has
        let third = if gpu_partner() == pal().yellow { pal().magenta } else { pal().yellow };
        (vec![("Hotspot", gpu_color(), m::GPU_HOT), ("Chip", gpu_partner(), m::GPU_EDGE), ("Memory", third, m::GPU_MEMT)], [("Core", gpu_color(), m::GPU_SCLK), ("Memory", gpu_partner(), m::GPU_MCLK)], [("Graphics card", gpu_color(), m::GPU_W)])
    };
    let rects = cols(ui, 270.0, 2, 420.0);
    card_at(ui, rects[0], |ui| graph(ui, data, live.t0, (icon::THERMOMETER, "Temperature"), &temps, Axis::Temp, f));
    card_at(ui, rects[1], |ui| graph(ui, data, live.t0, (icon::WAVE_SINE, "Clock"), &clocks, Axis::Clock, f));
    ui.add_space(GAP);
    let rects = cols(ui, 270.0, 2, 420.0);
    card_at(ui, rects[0], |ui| graph(ui, data, live.t0, (icon::LIGHTNING, "Power"), &power, Axis::Watts, f));
    card_at(ui, rects[1], |ui| fans_card(ui, data, &app.settings));
    if cpu {
        ui.add_space(GAP);
        card(ui, |ui| cores_card(ui, data, r));
    }
}

// ---------------------------------------------------------------- results

/// How a test ended, as a mark: color, icon and label (never color alone).
fn end_mark(end: End) -> (Color32, &'static str, &'static str) {
    match end {
        End::Done => (pal().good, icon::CHECK_CIRCLE, "Completed"),
        End::Stopped => (pal().text2, icon::STOP, "Stopped early"),
        End::Safety => (pal().warn, icon::SHIELD_WARNING, "Stopped for safety"),
        End::Failed => (pal().crit, icon::WARNING_CIRCLE, "Failed"),
    }
}

/// For a figure that's missing because the test was over before a reading came: the PC may well report it.
const UNREAD: &str = "No reading came in before the test ended";

/// How long the part was held back, as the result says it. `None` is "can't be told", which is not "none"; and
/// "none" names the reasons this PC could report, because the others weren't ruled out.
fn throttle_text(r: &Record) -> String {
    // (a zero saved without the reasons it covers says too little to be shown as "none")
    match r.throttle_s.filter(|s| *s > 0.0 || r.throttle_can != 0) {
        None => if r.unread { UNREAD } else { "Can't be told on this PC" }.into(),
        Some(s) if s <= 0.0 => format!("None of: {} (the reasons this PC reports)", why::text(r.throttle_can).to_lowercase()),
        Some(s) => {
            let share = if r.ran_s > 0.0 { format!(" ({}% of the test)", num((s / r.ran_s * 100.0).clamp(0.0, 100.0), 0)) } else { String::new() };
            let by = why::text(r.throttle_why).to_lowercase();
            format!("About {}{share}{}", span(s), if by.is_empty() { String::new() } else { format!(": {by}") })
        }
    }
}

/// The result's figures as label/value lines. Readings the PC didn't have say so; none is shown as zero. `windows`:
/// what held the processor back there is a thermal zone of the PC, as the running test and the sessions call it,
/// unless the hardware service read the processor's own reasons: those can tell a power limit, which no zone can.
fn rows(r: &Record, f: bool, windows: bool) -> Vec<(&'static str, String)> {
    let cpu = r.kind == Kind::Cpu;
    let none = if r.unread { UNREAD } else { "Not reported on this PC" };
    let ran = if r.end == End::Done { span(r.ran_s) } else { format!("{} of {}", span(r.ran_s), span(r.secs as f32)) };
    let mut rows = vec![("Test", if r.part.is_empty() { what(r) } else { format!("{} · {}", r.part, what(r)) }), ("Started", if r.when.is_empty() { "—".into() } else { r.when.clone() }), ("Ran for", ran)];
    rows.push(("Score", r.score.map_or("—".into(), |s| format!("{} {}/s", num(s as f32, if s < 100.0 { 1 } else { 0 }), if r.unit.is_empty() { "units" } else { &r.unit }))));
    let limit = |c: f32| format!(" · limit {}", temp(c, f));
    let temps: Vec<(&'static str, Option<f32>, String)> = if cpu {
        // the hotter of the processor's readings, which is what the limit goes by (`stress::reading`)
        vec![("Peak temperature", r.hot_max.or(r.temp_max), limit(r.stop.cpu_c))]
    } else {
        vec![("Peak temperature", r.temp_max, limit(r.stop.gpu_c)), ("Peak hotspot", r.hot_max, limit(r.stop.gpu_hot_c)), ("Peak memory temperature", r.mem_temp_max, limit(r.stop.gpu_mem_c))]
    };
    if temps.iter().all(|t| t.1.is_none()) {
        rows.push(("Peak temperature", if r.unread { none.into() } else { format!("{none}, so no limit could stop the test") }));
    }
    rows.extend(temps.into_iter().filter_map(|(label, t, limit)| Some((label, format!("{}{limit}", temp(t?, f))))));
    rows.push((if cpu { "Clock" } else { "Core clock" }, match (r.clock_avg, r.clock_min, r.clock_max) {
        (Some(avg), Some(lo), Some(hi)) => format!("Average {} · lowest {} · highest {}", clock_text(avg), clock_text(lo), clock_text(hi)),
        _ => none.into(),
    }));
    if let (Some(a), Some(b)) = (r.clock_start, r.clock_end) {
        rows.push(("Boost", format!("{} over the first 10 s, {} over the last 10 s", clock_text(a), clock_text(b))));
    }
    if let Some(mclk) = r.mem_clock_avg {
        rows.push(("Memory clock", format!("Average {} MHz", num(mclk, 0))));
    }
    rows.push(("Power", match (r.power_avg, r.power_max) {
        (Some(avg), Some(max)) => format!("Average {} W · peak {} W", num(avg, 0), num(max, 0)),
        // the service that reads it may only have been missing
        _ if cpu && !r.unread => "No reading was available during that test".into(),
        _ => none.into(),
    }));
    rows.push(("Usage", r.use_avg.map_or(none.into(), |u| format!("Average {}%", num(u, 0)))));
    rows.push(("Fastest fan", match (r.fan_max, r.fan_pct_max) {
        (Some(rpm), _) => format!("{} RPM", num(rpm, 0)),
        (None, Some(pct)) => format!("Graphics card's fan at {}% (it reports no speed)", num(pct, 0)),
        (None, None) => if r.unread { UNREAD } else { "Not recorded" }.into(),
    }));
    // read off once per sample, so "about"; the system's own count below is measured
    rows.push((if cpu && windows && r.throttle_can & why::POWER == 0 { "Limited by a thermal zone of this PC" } else { "Held back" }, throttle_text(r)));
    if let Some(s) = r.thermal_s {
        rows.push(("Thermal throttling", format!("{} s, as the system itself counted", num(s, 1))));
    }
    rows
}

fn result_card(ui: &mut Ui, r: &Record, f: bool) {
    card(ui, |ui| {
        card_title(ui, icon::LIST_CHECKS, if r.kind == Kind::Cpu { "Processor test result" } else { "Graphics test result" }, "");
        let (color, ic, label) = end_mark(r.end);
        let said = match (r.end, r.kind) {
            (End::Done, Kind::Cpu) => "Ran its full time with no wrong answer.",
            (End::Done, Kind::Gpu) => "Ran its full time with no fault reported.",
            _ => r.ended.as_str(),
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.label(RichText::new(ic).font(regular(18.0)).color(color));
            ui.label(RichText::new(label).font(semibold(BODY)).color(pal().text));
            ui.label(RichText::new(said).font(regular(BODY)).color(pal().text2));
        });
        // what the load found, each on its own line; a result file can't flood the card
        for e in r.errors.iter().take(5) {
            ui.add(egui::Label::new(RichText::new(format!("{} {e}", icon::WARNING_CIRCLE)).font(regular(BODY)).color(pal().crit)).wrap());
        }
        kv_rows(ui, &rows(r, f, cfg!(windows)));
    });
}

/// Earlier results of this tab's kind, newest first; a click opens one above.
fn past_card(app: &mut App, ui: &mut Ui, records: &[Record], kind: Kind, f: bool) {
    let list: Vec<&Record> = records.iter().rev().filter(|r| r.kind == kind).collect();
    card(ui, |ui| {
        let detail = if list.is_empty() { String::new() } else { format!("{} saved · newest first · click one to open it", list.len()) };
        card_title(ui, icon::LIST_BULLETS, "Past results", &detail);
        if list.is_empty() {
            let none = if kind == Kind::Cpu { "No processor test has been run yet." } else { "No graphics test has been run yet." };
            ui.label(RichText::new(none).font(regular(BODY)).color(pal().text3));
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        // where each column starts, as a share of the width; the last two are right-aligned at their end
        const COLS: [f32; 6] = [0.0, 0.236, 0.49, 0.76, 0.88, 1.0];
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let x = |i: usize| head.left() + 8.0 + (head.width() - 16.0) * COLS[i];
        let cell = |p: &egui::Painter, i: usize, y: f32, text: &str, font: egui::FontId, color: Color32| {
            let right = i >= 3;
            if right {
                p.text(pos2(x(i + 1), y), Align2::RIGHT_CENTER, text, font, color);
            } else {
                crate::widgets::cell(p, x(i), x(i + 1) - 10.0 - x(i), y, text, font, color);
            }
        };
        for (i, name) in ["Started", "Test", "How it ended", "Score", "Peak"].iter().enumerate() {
            cell(ui.painter(), i, head.center().y, name, regular(SMALL), pal().text3);
        }
        for r in list {
            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            let (color, ic, label) = end_mark(r.end);
            let when: String = r.when.chars().take(16).collect();
            let score = r.score.map_or("—".into(), |s| num(s as f32, if s < 100.0 { 1 } else { 0 }));
            let peak = temp(r.hot_max.or(r.temp_max).unwrap_or(f32::NAN), f);
            let open = app.stress_ui.open == Some(r.at);
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, format!("{when}, {}, {label}, score {score}, peak {peak}", what(r))));
            let p = ui.painter();
            if open || resp.hovered() {
                p.rect_filled(rect, 8, if open { pal().selected } else { pal().hover });
            }
            if focus_visible(&resp) {
                p.rect_stroke(rect, 8, Stroke::new(2.0, pal().accent_fg), egui::StrokeKind::Inside);
            }
            p.hline(rect.x_range(), rect.top().round() + 0.5, Stroke::new(1.0, pal().border));
            let y = rect.center().y;
            cell(p, 0, y, if when.is_empty() { "—" } else { &when }, regular(BODY), pal().text2);
            // (the tune first: it's what tells the rows apart where the cell is cut)
            let test = if r.label.is_empty() { load(r) } else { format!("{} tune · {}", r.label, load(r)) };
            cell(p, 1, y, &test, regular(BODY), pal().text);
            // the mark's icon in its color, the words in plain text beside it
            p.text(pos2(x(2), y), Align2::LEFT_CENTER, ic, regular(15.0), color);
            crate::widgets::cell(p, x(2) + 22.0, x(3) - x(2) - 32.0, y, label, regular(BODY), pal().text);
            cell(p, 3, y, &score, medium(BODY), pal().text);
            cell(p, 4, y, &peak, medium(BODY), pal().text);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                app.stress_ui.open = (!open).then_some(r.at);
            }
        }
    });
}

// ---------------------------------------------------------------- made-up state for tests and screenshots

/// Fills the page with a made-up state for the page's tests and the screenshots: `Idle` (set-up, with past
/// results), `Running` (a processor test a third of the way through) or `Finished` (its result on top). `data` gets
/// made-up hardware and ten minutes of readings only when it has none yet; a throttle reading is added to it for
/// `Running` when it has none. Starts nothing.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, phase: stress::Demo) {
    use crate::sampler::{Core, Frame, Sample};
    if data.hist.is_empty() {
        data.info = Info { cpu_name: "Intel Core i7-12700KF".into(), cpu_max_mhz: 4900.0, cpu_limit_c: 100.0, gpu_name: "AMD Radeon RX 7900 XTX".into(), gpu_key: "demo".into(), fan_headers: vec![1, 2], ..Default::default() };
        for i in 0..600 {
            // idle, then a load that starts 200 s before the end and settles
            let k = ((i as f32 - 400.0) / 40.0).clamp(0.0, 1.0);
            let boost = if (400..430).contains(&i) { 380.0 } else { 0.0 };
            let mut s = Sample { t: i as f64, ..Default::default() };
            for (idx, x) in [
                (m::CPU_TEMP, 38.0 + 46.0 * k),
                (m::CPU_HOT, 41.0 + 48.0 * k),
                (m::CPU_MHZ, 1400.0 + 3100.0 * k.ceil() + boost),
                (m::CPU_MHZ_MAX, 3200.0 + 1500.0 * k.ceil() + boost / 2.0),
                (m::CPU_W, 22.0 + 160.0 * k.ceil() + boost / 7.0),
                (m::CPU_USE, 4.0 + 96.0 * k.ceil()),
                (m::GPU_EDGE, 44.0),
                (m::GPU_HOT, 52.0),
                (m::GPU_MEMT, 50.0),
                (m::GPU_SCLK, 620.0),
                (m::GPU_MCLK, 96.0),
                (m::GPU_W, 38.0),
                (m::GPU_USE, 3.0),
                (m::GPU_FAN, 0.0),
                (m::FAN1, 720.0 + 900.0 * k),
                (m::FAN1 + 1, 680.0 + 760.0 * k),
            ] {
                s.v[idx] = x + (i % 7) as f32 * 0.3;
            }
            s.cores = (0..20).map(|c| Core { usage: s.v[m::CPU_USE], mhz: if c < 16 { s.v[m::CPU_MHZ] + 220.0 - (c % 5) as f32 * 30.0 } else { 3590.0 }, temp: f32::NAN, kind: if c < 16 { 1 } else { 2 }, mv: f32::NAN }).collect();
            for (tr, x) in data.stats.iter_mut().zip(s.v) {
                if x.is_finite() {
                    tr.max = if tr.max.is_nan() { x } else { tr.max.max(x) };
                }
            }
            data.hist.push_back(Frame { t: s.t, v: s.v });
            data.now = s;
        }
    }
    if phase == stress::Demo::Running && data.now.cpu_thr.can == 0 {
        data.now.cpu_thr = Throttle { can: why::THERMAL | why::POWER, now: why::POWER };
    }
    app.stress = stress::demo(phase, data.now.t - 200.0);
    app.stress_ui = StressUi::default();
    app.page = crate::app::Page::Stress;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stress::Demo;

    /// Draws the page twice at `width` (the first pass only sizes things) and returns every word it painted.
    fn draw(ctx: &egui::Context, app: &mut App, data: &Shared, width: f32) -> String {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(width, 4000.0))), ..Default::default() };
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| show(app, ui, data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| show(app, ui, data));
        out.textures_delta.clear();
        let words: Vec<String> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect();
        words.join("\n")
    }

    /// The explanation starts closed, opens and closes by mouse and keyboard, and Start only ever asks first.
    #[test]
    fn the_buttons_can_be_used_by_mouse_and_keyboard() {
        use egui_kittest::kittest::Queryable;
        let mut h = egui_kittest::Harness::builder().with_size(vec2(1320.0, 1300.0)).build_eframe(|cc| App::build(&cc.egui_ctx, false, None));
        let shared = h.state().shared.clone();
        demo(h.state_mut(), &mut shared.lock().unwrap(), Demo::Idle);
        h.run_steps(3);
        const ABOUT: &str = "What this test does, and what it can't";
        assert!(h.query_by_label("What it can't do").is_none());
        h.get_by_label(ABOUT).click();
        h.run_steps(3);
        assert!(h.state().stress_ui.about && h.query_by_label("What it can't do").is_some());
        h.get_by_label(ABOUT).focus();
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert!(!h.state().stress_ui.about);
        h.get_by_label("Graphics").click();
        h.run_steps(3);
        assert_eq!(h.state().stress_ui.tab, 1);
        h.get_by_label("Start…").click();
        h.run_steps(3);
        assert!(matches!(&h.state().confirm, Some(Confirm::Stress(p)) if p.kind == Kind::Gpu) && h.state().stress.view().live.is_none());
    }

    #[test]
    fn the_page_draws_idle_running_and_finished() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.settings.fahrenheit = false;
        for width in [1024.0, 624.0] {
            // before the first reading: nothing to set up yet, and no Start
            let mut data = Shared::default();
            let text = draw(&ctx, &mut app, &data, width);
            assert!(text.contains("Reading this PC's hardware…") && !text.contains("Start…"), "{text}");

            demo(&mut app, &mut data, Demo::Idle);
            // folded: the explanation's title only, and what must be known before starting stays in sight
            let text = draw(&ctx, &mut app, &data, width);
            assert!(!text.contains("What it can't do") && !text.contains("Runs sums"), "{text}");
            assert_eq!(text.contains("Keep the PC awake"), !cfg!(windows), "{text}");
            app.stress_ui.about = true;
            let text = draw(&ctx, &mut app, &data, width);
            for want in ["What this test does", "Runs sums", "What it can't do", "Set up", "All cores", "10 min", "Processor temperature", "The processor slows itself down at 100 °C", "Start…", "Past results", "2 saved", "Stopped for safety", "Completed"] {
                assert!(text.contains(want), "idle at {width}: no {want:?} in\n{text}");
            }
            assert!(!text.contains("test result") && !text.contains("running"), "{text}");
            // the limit came from the hardware: five under the processor's own
            assert_eq!(app.stress_ui.cpu.stop.cpu_c, 95.0);

            // the graphics tab: its own set-up, its own past results, and the hotspot's limit
            app.stress_ui.tab = 1;
            let text = draw(&ctx, &mut app, &data, width);
            for want in ["Workload", "Graphics hotspot temperature", "Graphics memory temperature", "Start…", "1 saved"] {
                assert!(text.contains(want), "graphics at {width}: no {want:?} in\n{text}");
            }
            // safe mode: no graphics test, said plainly; the processor's is still there
            app.safe = Some("Cinder didn't finish starting last time.");
            let text = draw(&ctx, &mut app, &data, width);
            assert!(text.contains("Not available in safe mode") && !text.contains("Start…"), "{text}");
            app.stress_ui.tab = 0;
            assert!(draw(&ctx, &mut app, &data, width).contains("Start…"));
            app.safe = None;
            // no graphics card that Cinder can read
            let key = std::mem::take(&mut data.info.gpu_key);
            app.stress_ui.tab = 1;
            let text = draw(&ctx, &mut app, &data, width);
            assert!(text.contains("No graphics card to test") && !text.contains("Start…"), "{text}");
            data.info.gpu_key = key;

            demo(&mut app, &mut data, Demo::Running);
            app.stress_ui.tab = 1; // the page goes to the running test's tab by itself
            let text = draw(&ctx, &mut app, &data, width);
            for want in ["Processor test running", "All cores · 20 threads · Stock tune", "6:40 left of 10 minutes", "Stop test", "Stops at 95 °C", "blocks/s", "Held back right now by: power limit.", "Held back for about 9 min 31 s so far.", "Temperature", "Clock", "Power", "Fans", "Fan 1", "Clock per thread", "P0", "E19", "Past results"] {
                assert!(text.contains(want), "running at {width}: no {want:?} in\n{text}");
            }
            assert!(!text.contains("Start…") && app.stress_ui.tab == 0, "no second test can be set up meanwhile\n{text}");

            demo(&mut app, &mut data, Demo::Finished);
            let text = draw(&ctx, &mut app, &data, width);
            for want in ["Processor test result", "Completed", "Ran its full time with no wrong answer.", "17,480 blocks/s", "91 °C · limit 95 °C", "Average 4.51 GHz · lowest 4.39 GHz · highest 4.89 GHz", "4.88 GHz over the first 10 s, 4.41 GHz over the last 10 s", "Average 182 W · peak 236 W", "About 9 min 31 s (95% of the test): power limit", "0.0 s, as the system itself counted", "Start…", "Past results"] {
                assert!(text.contains(want), "finished at {width}: no {want:?} in\n{text}");
            }
            // drawing never starts anything, nor opens the warning
            assert!(app.confirm.is_none() && app.stress.status().is_none());
        }
    }

    #[test]
    fn the_cards_hold_their_text_at_every_width() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        for (phase, tab, about) in [(Demo::Idle, 0, false), (Demo::Idle, 0, true), (Demo::Idle, 1, true), (Demo::Running, 0, false)] {
            for width in [624.0, 800.0, 824.0, 964.0, 1024.0, 1204.0, 1624.0, 2264.0] {
                demo(&mut app, &mut data, phase);
                (app.stress_ui.tab, app.stress_ui.about) = (tab, about);
                crate::pages::tests::held(&ctx, &mut app, &mut data, |app, ui, data| show(app, ui, data), width);
            }
        }
    }

    #[test]
    fn past_results_fit_the_narrowest_window() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        // about the widest start time there is, in a window at its minimum width (136 px are the sidebar and the margins)
        let records = [Record { when: "2030-05-05 00:00:00".into(), threads: 20, end: End::Safety, ..Default::default() }];
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(crate::app::WINDOW_MIN.x - 136.0, 400.0))), ..Default::default() };
        ctx.run_ui(input(), |ui| past_card(&mut app, ui, &records, Kind::Cpu, false)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| past_card(&mut app, ui, &records, Kind::Cpu, false));
        out.textures_delta.clear();
        for want in ["2030-05-05 00:00", "All cores · 20 threads", "Stopped for safety"] {
            let whole: Vec<bool> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { (t.galley.text() == want).then_some(!t.galley.elided) } else { None }).collect();
            assert_eq!(whole, [true], "{want}");
        }
        // two tunes' rows differ in what is left of a cut cell
        let records = ["Stock", "Quiet"].map(|label| Record { label: label.into(), ..records[0].clone() });
        let mut out = ctx.run_ui(input(), |ui| past_card(&mut app, ui, &records, Kind::Cpu, false));
        out.textures_delta.clear();
        for want in ["Stock tune", "Quiet tune"] {
            assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.rows.iter().map(|r| r.text()).collect::<String>().starts_with(want))), "{want}");
        }
    }

    #[test]
    fn a_threads_clock_is_read_out_as_a_threads() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Running);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1024.0, 4000.0))), ..Default::default() }, |ui| show(&mut app, ui, &data));
        out.textures_delta.clear();
        let nodes = out.platform_output.accesskit_update.unwrap().nodes;
        assert!(nodes.iter().filter_map(|(_, n)| n.value().or(n.label())).any(|s| s.starts_with("thread 0: ") && s.contains(" GHz, thread 19: ")), "{nodes:?}");
        assert_eq!(what(&Record { kind: Kind::Cpu, single: true, core: Some(4), ..Default::default() }), "Single core · tied to thread 4");
    }

    #[test]
    fn processor_power_only_the_service_may_read_isnt_called_unreported() {
        let mut data = Shared::default();
        let said = |data: &Shared, kind, setup_needed| figures(data, &Record { kind, ..Default::default() }, false, setup_needed)[2].3.clone();
        assert_eq!(said(&data, Kind::Cpu, true), "Not reported on this PC");
        data.now.cpu_locked = true;
        assert_eq!([true, false].map(|setup| said(&data, Kind::Cpu, setup)), ["Needs setup", "Service stopped"]);
        assert_eq!(said(&data, Kind::Gpu, true), "Not reported on this PC");
        data.helper = Some(serde_json::json!({}));
        assert_eq!(said(&data, Kind::Cpu, false), "No reading yet");
    }

    #[test]
    fn a_new_tests_result_shows_instead_of_one_opened_before_it() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Idle);
        let old = app.stress.view().records[0].clone();
        app.stress_ui.open = Some(old.at);
        assert!(draw(&ctx, &mut app, &data, 1024.0).contains("15,930 blocks/s"));
        app.stress.state.lock().unwrap().live = Some(Live { rec: old.clone(), ..Default::default() });
        draw(&ctx, &mut app, &data, 1024.0);
        let mut st = app.stress.state.lock().unwrap();
        (st.live, st.last) = (None, Some(Record { at: old.at + 7, score: Some(12_345.0), ..old }));
        drop(st);
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("12,345 blocks/s") && !text.contains("15,930 blocks/s"), "{text}");
    }

    #[test]
    fn the_unit_setting_reaches_limits_and_results() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        app.settings.fahrenheit = true;
        demo(&mut app, &mut data, Demo::Finished);
        let text = draw(&ctx, &mut app, &data, 1024.0);
        for want in ["196 °F · limit 203 °F", "The processor slows itself down at 212 °F", " °F"] {
            assert!(text.contains(want), "no {want:?} in\n{text}");
        }
        assert!(!text.contains("°C"), "{text}");
        assert_eq!(app.stress_ui.cpu.stop.cpu_c, 95.0, "drawing in °F leaves the limit itself alone");
    }

    #[test]
    fn a_missing_temperature_is_said_before_the_test_starts() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Idle);
        // a PC with no processor temperature at all (no sensor driver): the state and the reason found with the hardware
        (data.now.v[m::CPU_TEMP], data.now.v[m::CPU_HOT]) = (f32::NAN, f32::NAN);
        data.info.gaps = vec![(Reading::CpuTemp, crate::health::Gap::Unsupported("No CPU temperature driver is loaded.".into()))];
        let text = draw(&ctx, &mut app, &data, 1024.0);
        for want in ["Not available", "No CPU temperature driver is loaded.", "Cinder can't stop this test for heat on this PC.", "Start…"] {
            assert!(text.contains(want), "no {want:?} in\n{text}");
        }
        // one that only needs setting up (Windows without the hardware service) isn't called unavailable
        data.info.gaps = vec![(Reading::CpuTemp, crate::health::Gap::Restricted("Needs Cinder's hardware service, which isn't set up.".into()))];
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("Needs more rights") && text.contains("which isn't set up.") && !text.contains("Not available"), "{text}");
        // and a second without a reading on a PC that has the sensor is said to be that
        data.info.gaps.clear();
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("No reading right now") && !text.contains("Not available"), "{text}");
        // a card with one temperature (NVIDIA, Intel): the other two are marked, without the warning
        (data.now.v[m::GPU_HOT], data.now.v[m::GPU_MEMT]) = (f32::NAN, f32::NAN);
        app.stress_ui.tab = 1;
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("This graphics card doesn't report it.") && text.contains("Graphics chip temperature") && !text.contains("can't stop this test for heat"), "{text}");
        // a laptop's card that's asleep: its limits can be set, and only the one it never reports is marked
        data.now.v[m::GPU_EDGE] = f32::NAN;
        (data.now.gpu_asleep, data.now.asleep_temps) = (true, vec![m::GPU_EDGE, m::GPU_HOT]);
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert_eq!((text.matches("The card is asleep. Its temperature shows once the test wakes it.").count(), text.matches("Not available on this PC").count()), (2, 1), "{text}");
        assert!(!text.contains("can't stop this test for heat"), "{text}");
    }

    #[test]
    fn odd_saved_results_draw_without_a_crash() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Idle);
        // what a damaged or edited results file can hold
        let odd = Record { kind: Kind::Gpu, level: usize::MAX, secs: u32::MAX, ran_s: 1e30, score: Some(1e300), temp_max: Some(-1e9), throttle_s: Some(f32::MAX), throttle_why: 255, at: 7, when: "ünï©ødé — ünï©ødé — ünï©ødé".into(), errors: vec!["x".repeat(400); 400], threads: u32::MAX, core: Some(u32::MAX), ..Default::default() };
        let empty = Record { kind: Kind::Gpu, at: 8, ..Default::default() };
        app.stress.state.lock().unwrap().records = vec![odd.clone(), empty, Record { kind: Kind::Cpu, single: true, ..odd }];
        for (tab, at) in [(1, 7), (1, 8), (0, 7)] {
            (app.stress_ui.tab, app.stress_ui.open) = (tab, Some(at));
            let text = draw(&ctx, &mut app, &data, 624.0);
            assert!(text.contains("test result") && text.contains("Past results"), "{text}");
        }
    }

    #[test]
    fn throttling_words_never_turn_unknown_into_none() {
        let (t, p) = (why::THERMAL, why::POWER);
        for (thr, ic, want) in [
            (Throttle { can: 0, now: 0 }, icon::INFO, "Throttling can't be told: this PC doesn't report what holds the processor back."),
            (Throttle { can: t | p, now: 0 }, icon::CHECK_CIRCLE, "Not held back right now (this PC reports: temperature, power limit)."),
            (Throttle { can: t | p, now: p }, icon::WARNING, "Held back right now by: power limit."),
            (Throttle { can: t | p, now: t | p }, icon::WARNING, "Held back right now by: temperature, power limit."),
        ] {
            let (_, got_ic, got) = throttle_now(thr, "processor");
            assert_eq!((got_ic, got.as_str()), (ic, want));
        }
        // a temperature limit is red, a power limit amber; each with its icon and words
        assert_eq!((throttle_now(Throttle { can: t, now: t }, "x").0, throttle_now(Throttle { can: p, now: p }, "x").0), (pal().crit, pal().warn));

        let rec = |throttle_s, throttle_why, throttle_can| Record { ran_s: 300.0, throttle_s, throttle_why, throttle_can, ..Default::default() };
        for (r, want) in [
            (rec(None, 0, 0), "Can't be told on this PC"),
            // "none" covers only what the PC could report: a power limit this PC can't see isn't ruled out
            (rec(Some(0.0), 0, t), "None of: temperature (the reasons this PC reports)"),
            (rec(Some(0.0), 0, t | p), "None of: temperature, power limit (the reasons this PC reports)"),
            // a result saved before the reasons were kept
            (rec(Some(0.0), 0, 0), "Can't be told on this PC"),
            (rec(Some(42.0), t, t), "About 42 s (14% of the test): temperature"),
            (rec(Some(190.0), t | p, t | p), "About 3 min 10 s (63% of the test): temperature, power limit"),
            (rec(Some(900.0), 0, 0), "About 15 min (100% of the test)"),
        ] {
            assert_eq!(throttle_text(&r), want);
        }
        // a PC with nothing to report says so on every line, and shows no zero
        let bare = rows(&Record { kind: Kind::Cpu, ran_s: 60.0, secs: 60, ..Default::default() }, false, false);
        let line = |k: &str| bare.iter().find(|r| r.0 == k).map(|r| r.1.as_str());
        assert_eq!(line("Peak temperature"), Some("Not reported on this PC, so no limit could stop the test"));
        assert_eq!((line("Clock"), line("Power"), line("Usage")), (Some("Not reported on this PC"), Some("No reading was available during that test"), Some("Not reported on this PC")));
        // on both systems a service reads the processor's power; a graphics card's never waits for one
        let power = |kind, windows| rows(&Record { kind, ran_s: 60.0, secs: 60, ..Default::default() }, false, windows).into_iter().find(|r| r.0 == "Power").unwrap().1;
        assert_eq!([power(Kind::Cpu, true), power(Kind::Gpu, false)], ["No reading was available during that test", "Not reported on this PC"]);
        assert_eq!((line("Fastest fan"), line("Held back"), line("Score"), line("Thermal throttling")), (Some("Not recorded"), Some("Can't be told on this PC"), Some("—"), None));
        assert!(!bare.iter().any(|r| r.1.starts_with('0') || r.1.contains(" 0 ")), "{bare:?}");
        // over before the first reading: that isn't the PC not reporting it, and a limit that stopped it is no "no limit"
        let brief = Record { kind: Kind::Cpu, end: End::Failed, ran_s: 0.5, secs: 300, unread: true, ..Default::default() };
        let said = |r: &Record| rows(r, false, false).into_iter().filter(|l| l.1 == "No reading came in before the test ended").map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(said(&brief), ["Peak temperature", "Clock", "Power", "Usage", "Fastest fan", "Held back"]);
        let hot = Record { hot_max: Some(96.0), end: End::Safety, ..brief };
        assert_eq!(said(&hot), ["Clock", "Power", "Usage", "Fastest fan", "Held back"]);
        assert!(rows(&hot, false, false).iter().any(|l| l.0 == "Peak temperature" && l.1.starts_with("96 °C")));
        // Windows passes on only that a thermal zone of the PC limits: the processor isn't blamed for it. The graphics
        // card's own reasons are its own on both systems
        let zone = Record { throttle_s: Some(120.0), throttle_why: t, throttle_can: t, ran_s: 300.0, secs: 300, ..Default::default() };
        let held = |r: &Record, windows| rows(r, false, windows).into_iter().find(|l| l.1 == "About 2 min (40% of the test): temperature").unwrap().0;
        assert_eq!((held(&zone, true), held(&zone, false)), ("Limited by a thermal zone of this PC", "Held back"));
        assert_eq!(held(&Record { kind: Kind::Gpu, ..zone.clone() }, true), "Held back");
        // with Windows' hardware service the reasons are the processor's own (a power limit is one no zone reports)
        assert_eq!(held(&Record { throttle_can: t | why::POWER, ..zone }, true), "Held back");
        // a card that gives its fan only as a percentage: that is shown, not "no fan speeds"
        let pct = rows(&Record { kind: Kind::Gpu, fan_pct_max: Some(61.6), ..Default::default() }, false, false);
        assert_eq!(pct.iter().find(|r| r.0 == "Fastest fan").map(|r| r.1.as_str()), Some("Graphics card's fan at 62% (it reports no speed)"));
        // a test that ended early says how far it got
        let early = rows(&Record { end: End::Safety, ran_s: 212.0, secs: 600, ..Default::default() }, false, false);
        assert_eq!(early.iter().find(|r| r.0 == "Ran for").map(|r| r.1.as_str()), Some("3 min 32 s of 10 min"));
        assert_eq!([0.0, 59.4, 60.0, 190.0, f32::NAN, 1e30].map(span), ["0 s", "59 s", "1 min", "3 min 10 s", "0 s", "66666666 min 40 s"]);
    }

    #[test]
    fn a_test_started_from_elsewhere_runs_with_this_pages_limits() {
        let (mut su, mut data) = (StressUi::default(), Shared::default());
        // before the first reading there's nothing to fit the limits to (and no test can start yet)
        assert_eq!(su.cpu_stop(&data), Safety::default());
        data.hist.push_back(crate::sampler::Frame { t: 0.0, v: [f32::NAN; m::N] });
        data.info.cpu_limit_c = 90.0;
        // the page was never opened: this PC's own limit, not the fixed default
        assert_eq!(su.cpu_stop(&data).cpu_c, 85.0);
        // and from then on whatever the user set there
        su.cpu.stop.cpu_c = 72.0;
        assert_eq!(su.cpu_stop(&data).cpu_c, 72.0);
    }

    #[test]
    fn damaged_saved_results_are_said_beside_the_last_tests_problem() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Idle);
        let mut st = app.stress.state.lock().unwrap();
        (st.notice, st.error) = (Some("The saved results couldn't be read.".into()), Some("Couldn't save the result.".into()));
        drop(st);
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("The saved results couldn't be read.") && text.contains("Couldn't save the result."), "{text}");
    }

    #[test]
    fn an_assumed_processor_limit_is_said_to_be_one() {
        let read = Info { cpu_limit_c: 95.0, ..Default::default() };
        let assumed = Info { cpu_limit_est: true, ..read.clone() };
        assert_eq!(limit_hint(m::CPU_HOT, &read, 90.0, 60.0, false), "Now 60 °C. The processor slows itself down at 95 °C.");
        assert_eq!(limit_hint(m::CPU_HOT, &assumed, 90.0, 60.0, false), "Now 60 °C. The processor slows itself down at about 95 °C (typical for this kind of processor).");
        assert_eq!(limit_hint(m::CPU_HOT, &read, 98.0, 60.0, false), "Now 60 °C. Above the processor's own limit, 95 °C, this never stops the test: the processor slows itself down first.");
        assert_eq!(limit_hint(m::CPU_HOT, &assumed, 98.0, 60.0, false), "Now 60 °C. Above the processor's own limit, about 95 °C (typical for this kind of processor), this may never stop the test: the processor slows itself down first.");
        // the graphics card's limits have no such line
        assert_eq!(limit_hint(m::GPU_EDGE, &assumed, 90.0, 60.0, false), "Now 60 °C.");
    }

    #[test]
    fn the_processor_test_says_only_what_is_true_on_this_system() {
        // the single-core test isn't tied to a core on Windows
        let windows = cfg!(windows);
        for said in [CPU_ABOUT, SINGLE_HINT] {
            assert!(said.contains("fastest core") != windows, "{said}");
        }
        // what it shows is what this PC reports, on either system: no reading is promised, and none is ruled out
        assert!(CPU_ABOUT.contains("what this PC reports of the processor") && !CPU_ABOUT.contains("kernel driver"));
        // a processor temperature that can't be read says why, in the words found with the hardware
        let mut info = Info::default();
        assert_eq!(missing(m::CPU_HOT, true, &info), ("No reading right now", "The processor's temperature has no reading this second."));
        info.gaps = vec![(Reading::CpuTemp, crate::health::Gap::Restricted("Needs Cinder's hardware service, which isn't set up: Settings → Hardware sensors → Set up…".into()))];
        let (state, why) = missing(m::CPU_HOT, true, &info);
        assert!(state == "Needs more rights" && why.ends_with("Settings → Hardware sensors → Set up…"));
        info.gaps = vec![(Reading::CpuTemp, crate::health::Gap::Failed("PawnIO didn't take its IntelMSR module on this PC.".into()))];
        assert_eq!(missing(m::CPU_HOT, true, &info).0, "Couldn't be read");
        assert_eq!(missing(m::GPU_EDGE, true, &info), ("Not available on this PC", "Cinder can't read this graphics card's temperature."));
    }

    #[test]
    fn a_graphics_test_shows_the_memory_temperature_and_a_fan_given_in_percent() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.settings.fahrenheit = false;
        let mut data = Shared::default();
        demo(&mut app, &mut data, Demo::Idle);
        app.stress.state.lock().unwrap().live = Some(Live { rec: Record { ran_s: 200.0, ..stress::demo_record(Kind::Gpu) }, t0: data.now.t - 200.0, starting: false, stopping: false });
        // a card that gives its fan only in percent (NVIDIA's), on a PC with no fan speeds besides
        (data.now.v[m::GPU_FAN], data.now.v[m::GPU_FAN_PCT]) = (f32::NAN, 62.0);
        data.info.fan_headers.clear();
        assert_eq!(fans(&data, &app.settings), [("Graphics card".to_string(), "62%".to_string())]);
        // a case fan that has stopped is listed at 0 RPM
        (data.info.fan_headers, data.now.v[m::FAN1], data.fan_turned[0]) = (vec![1], 0.0, true);
        assert_eq!(fans(&data, &app.settings)[1].1, "0 RPM");
        data.info.fan_headers.clear();
        let text = draw(&ctx, &mut app, &data, 1024.0);
        // the memory's temperature can end the test, so it's there while the test runs: a line of its own in the
        // graph (its reading beside it) and what it stops at
        for want in ["Graphics test running", "Graphics memory 51 °C · stops at 100 °C", "Graphics card"] {
            assert!(text.contains(want), "no {want:?} in\n{text}");
        }
        assert!(text.lines().any(|l| l == "51 °C") && text.lines().any(|l| l == "62%") && !text.contains("No fan speeds reported"), "{text}");
        // a speed, where the card gives one, comes first
        data.now.v[m::GPU_FAN] = 1500.0;
        assert_eq!(fans(&data, &app.settings)[0].1, "1,500 RPM");
        // a card with neither (and no memory temperature): said so, nothing made up
        (data.now.v[m::GPU_FAN], data.now.v[m::GPU_FAN_PCT], data.now.v[m::GPU_MEMT], data.stats[m::GPU_MEMT].max) = (f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        let text = draw(&ctx, &mut app, &data, 1024.0);
        assert!(text.contains("No fan speeds reported") && !text.contains("Graphics memory") && !text.lines().any(|l| l == "51 °C"), "{text}");
    }

    #[test]
    fn every_end_has_its_own_mark() {
        let marks = [End::Done, End::Stopped, End::Safety, End::Failed].map(end_mark);
        for (i, a) in marks.iter().enumerate() {
            for b in &marks[i + 1..] {
                assert!(a.1 != b.1 && a.2 != b.2, "{} and {} must differ in icon and words, not only color", a.2, b.2);
            }
        }
    }
}
