//! The Tuning page's Processor tab: what the processor is doing now (each core's clock, use, temperature and
//! voltage; boost; what's holding it back), its power and clock controls with every limit shown as now, saved, stock
//! and settable, saved profiles, and two comparisons: the minute before a change against the minute after, and
//! stress-test results per profile. A reading or control this PC doesn't have says so, with the reason.

use super::tuning::{Tune, chip, epp_label, fit_cols, setting_row, slider_row};
use crate::app::{App, Confirm};
use crate::hw::status::Status;
use crate::sampler::{Frame, Reading, Shared, Throttle, m, why};
use crate::settings::Preset;
use crate::stress;
use crate::theme::*;
use crate::tune::{self, Cfg, CpuState, CpuStock};
use crate::widgets::*;
use egui::emath::GuiRounding;
use egui::{Align2, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;
use std::collections::VecDeque;

/// Seconds after an apply before the "after" minute starts: the service restarts and the processor settles.
const SETTLE: f64 = 3.0;
/// How long each side of the before/after comparison is, and how far back "held under load" looks.
const WINDOW: f64 = 60.0;
/// Share of the whole processor in use (%) from which a reading counts as "under heavy load".
const BUSY: f32 = 50.0;
const NEEDS_SETUP: &str = "Cinder's background service reads it. Click Set up… above to see it.";
const NOT_RUNNING: &str = "Cinder's background service reads it, and it isn't running now. If that lasts, click Reinstall… in Settings.";
/// What a reading this PC has says in a pass without it: nothing is wrong with the PC, so nothing more is explained.
const NO_READING: &str = "No reading right now.";
/// Why an Intel processor that reports some of its limit reasons doesn't report the rest.
const NOT_ASKED: &str = "The processor didn't answer for it: Cinder asks only the models Intel documents it for.";

/// The Processor tab's own state: the before/after comparison of the last applied change.
#[derive(Default)]
pub struct CpuUi {
    cmp: Option<Compare>,
    /// A processor change that's saved and being applied, as the names to compare (from, to) once it's in force.
    pending: Option<(String, String)>,
}

/// Readings averaged over a stretch of history. NaN = this PC doesn't have the reading.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Minute {
    /// Seconds from the first reading in the stretch to the last, at any update rate, without those the PC slept.
    pub secs: f64,
    pub temp: f32,
    pub temp_max: f32,
    /// The fastest core's clock, averaged.
    pub mhz: f32,
    pub watts: f32,
    pub usage: f32,
}

struct Compare {
    /// `Sample::t` when the change was applied.
    at: f64,
    from: String,
    to: String,
    before: Minute,
    /// Kept once its minute is complete; worked out live until then.
    after: Option<Minute>,
}

impl CpuUi {
    /// A tune was saved and is about to be applied: when it changes anything on the processor, note what to compare.
    pub fn applying(&mut self, old: &Cfg, new: &Cfg, presets: &[Preset]) {
        self.pending = (tune::cpu_only(old) != tune::cpu_only(new)).then(|| (cpu_label(old, presets), cpu_label(new, presets)));
    }

    /// Whether a comparison is being shown.
    #[cfg(test)]
    pub fn comparing(&self) -> bool {
        self.cmp.is_some()
    }

    /// The apply finished. Only one that worked starts the comparison, from now and with the minute before it: until
    /// then (a password prompt can take a while) and after a failure the old settings were still the ones in force.
    pub fn applied(&mut self, data: &Shared, ok: bool) {
        if let Some((from, to)) = self.pending.take().filter(|_| ok) {
            let at = data.now.t;
            self.cmp = Some(Compare { at, from, to, before: minute(&data.hist, at - WINDOW, at + 0.5), after: None });
        }
    }
}

/// The processor's readings between two times of the session's history.
pub fn minute(hist: &VecDeque<Frame>, from: f64, to: f64) -> Minute {
    let (a, b) = (hist.partition_point(|f| f.t < from), hist.partition_point(|f| f.t < to));
    let vals = |idx: usize| hist.range(a..b.max(a)).map(move |f| f.v[idx]).filter(|x| x.is_finite());
    let avg = |idx: usize| if vals(idx).count() == 0 { f32::NAN } else { vals(idx).sum::<f32>() / vals(idx).count() as f32 };
    // from reading to reading, at any update rate; a longer step is the PC asleep
    let all = || hist.range(a..b.max(a));
    let secs: f64 = all().zip(all().skip(1)).map(|(last, f)| f.t - last.t).filter(|step| *step <= 10.0).fold(0.0, |all, step| all + step);
    Minute { secs, temp: avg(m::CPU_TEMP), temp_max: vals(m::CPU_TEMP).fold(f32::NAN, f32::max), mhz: avg(m::CPU_MHZ_MAX), watts: avg(m::CPU_W), usage: avg(m::CPU_USE) }
}

/// The clock the fastest core held while the processor was under heavy load in the last minute: measured clocks,
/// averaged. None when it wasn't loaded for at least a few seconds of that minute.
pub fn held_mhz(hist: &VecDeque<Frame>, now: f64) -> Option<f32> {
    let start = hist.partition_point(|f| f.t < now - WINDOW);
    let busy: Vec<f32> = hist.range(start..).filter(|f| f.v[m::CPU_USE] >= BUSY).map(|f| f.v[m::CPU_MHZ_MAX]).filter(|x| x.is_finite()).collect();
    (busy.len() >= 5).then(|| busy.iter().sum::<f32>() / busy.len() as f32)
}

/// A power-limit starting point: its name, what it does, and the sustained and boost limits in watts (None = the
/// firmware's own).
pub type PowerPreset = (&'static str, &'static str, Option<(i64, i64)>);

/// Power-limit starting points worked out from the processor's own rating, never fixed numbers. Without a rating
/// only Stock.
pub fn power_presets(tdp_w: Option<i64>) -> Vec<PowerPreset> {
    let mut out = vec![("Stock", "The motherboard's own limits", None)];
    if let Some(tdp) = tdp_w.filter(|t| *t > 0) {
        // rounded to 5 W and kept inside what the helper accepts, whatever the processor claims to be rated at
        let fit = |w: f64| ((w.min(1000.0) / 5.0).round() as i64 * 5).clamp(tune::CPU_POWER.0, tune::CPU_POWER.1);
        let (rated, eco) = (fit(tdp as f64), fit(tdp as f64 * 0.65));
        // Intel's own pairing for a rating: bursts get about half as much again
        out.push(("Balanced", "The processor's rated power, with the usual extra for short bursts", Some((rated, fit(tdp as f64 * 1.52).max(rated)))));
        out.push(("Eco", "About two thirds of the rated power: cooler and quieter, a little slower in long heavy work", Some((eco, rated.max(eco)))));
    }
    out
}

/// The watts the power sliders span: around the processor's rating where it's known, widened to hold what's already
/// saved, and never beyond what the helper accepts.
pub fn power_range(tdp_w: Option<i64>, saved: [Option<i64>; 2]) -> (i64, i64) {
    let (min, max) = tune::CPU_POWER;
    let (mut lo, mut hi) = match tdp_w.filter(|t| *t > 0).map(|t| t.min(1000)) {
        Some(tdp) => (((tdp as f64 * 0.2 / 5.0).round() as i64 * 5).clamp(min, 25), (tdp * 3).clamp(min, max)),
        None => (min, max),
    };
    for w in saved.into_iter().flatten() {
        (lo, hi) = (lo.min(w.clamp(min, max)), hi.max(w.clamp(min, max)));
    }
    (lo, hi)
}

/// A short name for the processor part of a tune, for labeling stress-test results: "Stock", the saved profile it
/// matches, or its settings in a few words.
pub fn cpu_label(saved: &Cfg, presets: &[Preset]) -> String {
    let cpu = tune::cpu_only(saved);
    if cpu.is_empty() {
        return "Stock".into();
    }
    if let Some(p) = presets.iter().find(|p| p.cfg == cpu) {
        return p.name.clone();
    }
    let t = Tune::from_cfg(&cpu);
    let mut parts = Vec::new();
    match (t.cpu_pl1_w, t.cpu_pl2_w) {
        (Some(a), Some(b)) => parts.push(format!("{a}/{b} W")),
        (Some(w), None) | (None, Some(w)) => parts.push(format!("{w} W")),
        (None, None) => {}
    }
    parts.extend(t.cpu_p_max.map(|c| format!("{c} MHz")));
    parts.extend(t.cpu_e_max.map(|c| format!("E-cores {c} MHz")));
    parts.extend(t.cpu_turbo.map(|on| format!("boost {}", if on { "on" } else { "off" })));
    parts.extend(t.cpu_epp.as_deref().map(|e| epp_label(Some(e)).to_string()));
    if parts.is_empty() { "Custom".into() } else { parts.join(" · ") }
}

/// What the firmware left this boot: the background service's record where there is one (Linux), else what's live. A
/// service from an older Cinder reports no record, and what's live may be from a tune it applied before the saved one
/// changed: then stock isn't known.
fn stock_of(data: &Shared, cs: &CpuState) -> CpuStock {
    let (rec, live) = (data.helper.as_ref().map(|h| CpuStock::from_json(&h["cpu_stock"])).unwrap_or_default(), cs.stock());
    let own = |key: &str| cs.open_top || data.helper.is_none() && data.tune_saved.as_ref().is_ok_and(|saved| !saved.contains_key(key));
    CpuStock {
        pl1_uw: rec.pl1_uw.or(live.pl1_uw.filter(|_| own("cpu_pl1_w"))),
        pl2_uw: rec.pl2_uw.or(live.pl2_uw.filter(|_| own("cpu_pl2_w"))),
        turbo: rec.turbo.or(live.turbo.filter(|_| own("cpu_turbo"))),
        epp: rec.epp.or(live.epp),
        tops: if rec.tops.len() == cs.groups.len() { rec.tops } else { live.tops },
    }
}

/// Why one of the processor's own registers (`CoreVoltage`, `LimitReasons`) isn't read on this PC: the reason found
/// with the hardware where there is one (Windows' hardware service), else what Linux's background service says.
/// `windows`: this is Windows, where a processor without the reading is always listed with its reason, so one that
/// isn't listed has it, and only this pass is without (the service missed a read, or has just stopped).
fn no_registers(data: &Shared, setup_needed: bool, reading: Reading, windows: bool) -> &str {
    if let Some((_, why)) = data.info.gap(reading).words() {
        why
    } else if !data.info.cpu_name.contains("Intel") {
        "Cinder reads it from Intel Core processors only: AMD documents no register for it that Cinder could rely on."
    } else if windows {
        // (the two below are Linux's root helper; Windows' service not being there is a reason above)
        NO_READING
    } else if setup_needed {
        NEEDS_SETUP
    } else if data.helper.is_none() {
        NOT_RUNNING
    } else {
        "The processor didn't answer for it: Cinder asks only the models Intel documents it for, and the kernel's msr driver may be missing."
    }
}

/// Why there's no temperature or power, for the ones that are missing: the reason this PC is without the reading
/// where finding the hardware gave one, else whether it has ever had one.
fn missing(ui: &mut Ui, data: &Shared, setup_needed: bool, no_temp: bool, no_watts: bool) {
    let why = |reading: Reading, idx: usize| match data.info.gap(reading).words() {
        Some((_, why)) => why,
        None if data.seen[idx] => NO_READING,
        None => "This PC has no reading Cinder can use.",
    };
    let (temp, none) = (why(Reading::CpuTemp, m::CPU_TEMP), why(Reading::CpuPower, m::CPU_W));
    if no_temp && no_watts && !data.now.cpu_locked && temp == none {
        return note(ui, &format!("Temperature and power: {none}"));
    }
    if no_temp {
        note(ui, &format!("Temperature: {temp}"));
    }
    if no_watts {
        let why = match (data.now.cpu_locked, setup_needed, data.helper.is_none()) {
            (false, ..) => none,
            (true, true, _) => NEEDS_SETUP,
            (true, false, true) => NOT_RUNNING,
            (true, false, false) => "Cinder's background service reads it, and has no figure for it yet.",
        };
        note(ui, &format!("Power: {why}"));
    }
}

/// "+3 W", "−5 W" or "no change" between two readings; "—" when either is missing.
fn delta(before: f32, after: f32, unit: &str) -> String {
    match after - before {
        d if !d.is_finite() => "—".into(),
        d if d.abs() < 0.5 => "no change".into(),
        d => format!("{}{} {unit}", if d > 0.0 { "+" } else { "" }, num(d, 0)),
    }
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(regular(SMALL)).color(pal().text3));
}

fn warn(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(format!("{} {text}", icon::WARNING)).font(regular(SMALL)).color(pal().warn));
}

/// A control the firmware keeps to itself: a lock, the words, and why.
fn firmware_only(ui: &mut Ui, why: &str) {
    ui.label(RichText::new(format!("{} Set by the firmware", icon::LOCK)).font(medium(BODY)).color(pal().text2));
    note(ui, why);
}

/// A small table: the first column on the left taking `first` of the width, the rest right-aligned in equal
/// columns, hairlines between the rows. Text that doesn't fit its column ends in "…" and the row shows whole on hover.
fn table(ui: &mut Ui, head: &[&str], rows: &[Vec<String>], first: f32) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let line = |ui: &mut Ui, cells: &[&str], h: f32, font: egui::FontId, color: egui::Color32, rule: bool| {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, cells.join(", "))); // painted text: give screen readers the row
        let col = rect.width() * (1.0 - first) / (cells.len().max(2) - 1) as f32;
        let p = ui.painter();
        let mut elided = false;
        for (i, cell) in cells.iter().enumerate() {
            let ink = if i == 0 && color == pal().text { pal().text2 } else { color };
            let mut job = egui::text::LayoutJob::simple_singleline(cell.to_string(), font.clone(), ink);
            job.wrap = egui::text::TextWrapping::truncate_at_width((if i == 0 { rect.width() * first } else { col } - 10.0).max(0.0));
            let g = p.layout_job(job);
            elided |= g.elided;
            let x = if i == 0 { rect.left() } else { rect.left() + rect.width() * first + col * i as f32 - g.size().x };
            p.galley(pos2(x, rect.center().y - g.size().y / 2.0), g, ink);
        }
        if rule {
            p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
        }
        if elided {
            resp.on_hover_text(cells.join(" · "));
        }
    };
    line(ui, head, 26.0, regular(SMALL), pal().text3, true);
    for (n, row) in rows.iter().enumerate() {
        let cells: Vec<&str> = row.iter().map(String::as_str).collect();
        line(ui, &cells, 30.0, regular(BODY), pal().text, n + 1 < rows.len());
    }
}

pub fn tab(app: &mut App, ui: &mut Ui, data: &Shared, t: &mut Tune) {
    let (f, setup_needed) = (app.settings.fahrenheit, app.setup_needed);
    // Windows: what the hardware service says the processor's power limits are set to
    let hw = app.hw_state().1;
    // what the background service couldn't set when it last applied the tune
    let mut refused = false;
    for e in data.helper.iter().flat_map(|h| h["errors"].as_array().into_iter().flatten()).filter_map(|e| e.as_str()?.strip_prefix("CPU: ")) {
        warn(ui, &format!("Not applied: {e}."));
        ui.add_space(4.0);
        refused = true;
    }
    if refused && setup_needed {
        super::tuning::set_up_again(ui);
    }
    let cs = data.cpu.clone();
    let n = fit_cols(ui.available_width());
    let compared = app.tuning.cpu.cmp.is_some();
    // three columns with a comparison: the profiles go above the clocks, which are the shortest column by as much
    let beside = cs.is_some() && n == 3 && compared;
    let mut gone = None;
    if !beside {
        gone = profiles_card(ui, &mut app.settings.cpu_presets, t, 0.0);
        ui.add_space(GAP);
    }
    const LIVE: usize = 0;
    const COMPARE: usize = 1;
    const POWER: usize = 2;
    const CLOCK: usize = 3;
    const LIMITS: usize = 4;
    const PROFILES: usize = 5;
    let (stock, mut again) = (cs.as_ref().map(|cs| stock_of(data, cs)).unwrap_or_default(), false);
    let can_again = super::tuning::can_apply_again(app);
    // (`round_ui`: a card starting between two of egui's steps has its widgets marked "Unaligned" in a debug build)
    let mut draw = |ui: &mut Ui, card: usize, extra: f32| match (card, &cs, extra.round_ui()) {
        (POWER, Some(cs), extra) => power_card(ui, t, cs, &stock, data, hw.as_ref(), extra),
        (CLOCK, Some(cs), extra) => clock_card(ui, t, cs, &stock, data, extra),
        (LIMITS, Some(cs), extra) => again = limits_card(ui, data, cs, &stock, setup_needed, can_again, extra),
        (PROFILES, _, extra) => gone = profiles_card(ui, &mut app.settings.cpu_presets, t, extra),
        (COMPARE, _, extra) => before_after_card(ui, &mut app.tuning.cpu, data, setup_needed, f, extra),
        (_, _, extra) => live_card(ui, data, cs.as_ref(), setup_needed, f, extra),
    };
    // about as tall as each other in every state (a comparison made or not, limits set or stock); `balance` does the rest.
    // By the saved limits, not the ones being edited: no card moves from under the pointer
    let limited = data.tune_saved.as_ref().is_ok_and(|saved| saved.contains_key("cpu_pl1_w") || saved.contains_key("cpu_pl2_w"));
    // without limits set the sliders' cards are short, and on Windows too: the table gets a row of its own
    let limits_below = n == 2 && !limited && cs.as_ref().is_some_and(|cs| compared || cs.open_top);
    let cols: &[(f32, &[usize])] = match (cs.is_some(), n) {
        (false, _) => &[(1.0, &[LIVE])],
        // the sliders come first and on the left, as on the Graphics tab
        (_, 1) => &[(1.0, &[POWER, CLOCK, LIVE, COMPARE, LIMITS])],
        (_, 2) if limits_below => &[(1.0, &[POWER, CLOCK]), (1.0, &[LIVE, COMPARE])],
        (_, 2) => &[(1.0, &[POWER, CLOCK]), (1.0, &[LIVE, COMPARE, LIMITS])],
        _ if beside && !limited => &[(1.0, &[POWER, COMPARE]), (1.0, &[PROFILES, CLOCK]), (1.0, &[LIVE, LIMITS])],
        _ if beside => &[(1.0, &[POWER, LIMITS]), (1.0, &[PROFILES, CLOCK]), (1.0, &[LIVE, COMPARE])],
        _ if limited => &[(1.0, &[POWER, COMPARE]), (1.0, &[CLOCK]), (1.0, &[LIVE, LIMITS])],
        _ => &[(1.0, &[POWER, LIMITS]), (1.0, &[CLOCK]), (1.0, &[LIVE, COMPARE])],
    };
    // spare height goes below the clocks: above them, a clock limit switched on would move its own switch
    balance(ui, "cpu-cards", cols, &[CLOCK], &mut draw);
    if limits_below {
        ui.add_space(GAP);
        balance(ui, "cpu-limits", &[(1.0, &[LIMITS])], &[], &mut draw);
    }
    if cs.is_none() {
        ui.add_space(GAP);
        let why = if cfg!(windows) { "Windows didn't answer for its power plan, so there's nothing to set here. The readings above still work." } else { "Linux doesn't offer adjustable power or clock limits for it. The readings above still work." };
        empty(ui, "Nothing to tune on this processor", why);
    }
    if let Some(gone) = gone {
        app.sync_settings();
        app.toast(format!("Deleted profile “{gone}”"), true);
    }
    if again {
        app.apply_tune(ui.ctx());
    }
    ui.add_space(GAP);
    cores_card(ui, data, setup_needed, f);
    ui.add_space(GAP);
    // the test measures what's applied, so it's named after the saved tune and waits for unapplied edits
    let label = cpu_label(data.tune_saved.as_ref().unwrap_or(&Cfg::new()), &app.settings.cpu_presets);
    let blocked = if app.busy.is_some() {
        Some("Cinder is busy.")
    } else if app.tuning.draft != app.tuning.base {
        Some("Apply or discard your changes first: the test measures the settings that are applied.")
    } else {
        None
    };
    let records = app.stress.state.lock().unwrap().records.clone();
    if compare_card(ui, &records, &label, blocked, f) {
        // with the limits a processor test from the Stress test page would stop at, the user's own included
        app.confirm = Some(Confirm::Stress(stress::Plan { kind: stress::Kind::Cpu, secs: 60, single: false, label, stop: app.stress_ui.cpu_stop(data), ..Default::default() }));
    }
}

/// Saved processor profiles as chips; picking one fills the editor. Returns the name of a profile just deleted.
fn profiles_card(ui: &mut Ui, presets: &mut Vec<Preset>, t: &mut Tune, extra: f32) -> Option<String> {
    card_taller(ui, extra, |ui| {
        card_title(ui, icon::BOOKMARKS_SIMPLE, "Profiles", "Processor settings · load one, then apply");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            let current = t.cpu_only();
            if chip(ui, "Stock", current.is_empty(), false).0.clicked() {
                *t = t.stock_cpu();
            }
            let mut remove = None;
            for (i, p) in presets.iter().enumerate() {
                let (r, x) = chip(ui, &p.name, current == p.cfg, true);
                if x {
                    remove = Some(i);
                } else if r.clicked() {
                    *t = t.with_cpu(&Tune::from_cfg(&p.cfg));
                }
            }
            if presets.is_empty() {
                note(ui, "Save the processor settings in the editor as a profile to switch between them quickly.");
            }
            remove.map(|i| presets.remove(i).name)
        })
        .inner
    })
}

fn live_card(ui: &mut Ui, data: &Shared, cs: Option<&CpuState>, setup_needed: bool, f: bool, extra: f32) {
    card_taller(ui, extra, |ui| {
        card_title(ui, icon::PULSE, "Right now", "");
        ui.add_space(4.0);
        let v = &data.now.v;
        let group = cs.and_then(|c| c.groups.first());
        let boost = match (cs.and_then(|c| c.turbo), group.and_then(|g| Some((g.base?, g.range.1)))) {
            (Some(true), Some((base, top))) if top > base => format!("On · base {} · up to {}", clock_text(base as f32), clock_text(top as f32)),
            (Some(true), _) => "On".into(),
            (Some(false), Some((base, _))) => format!("Off · cores stop at {}", clock_text(base as f32)),
            (Some(false), None) => "Off".into(),
            (None, _) => "— (this PC doesn't say)".into(),
        };
        let (tc, limit) = (v[m::CPU_TEMP], data.info.cpu_limit_c);
        let heat = match (tc.is_finite(), limit.is_finite()) {
            // an assumed limit is said to be one, and no margin is worked out from it
            (true, true) if data.info.cpu_limit_est => format!("{} · limit about {} (typical for this kind of processor)", temp(tc, f), temp(limit, f)),
            (true, true) => format!("{} · limit {} · {} {} to spare", temp(tc, f), temp(limit, f), num((limit - tc) * if f { 1.8 } else { 1.0 }, 0), temp_unit(f)),
            (true, false) => format!("{} · limit not reported", temp(tc, f)),
            (false, _) => "—".into(),
        };
        // limits past a kilowatt are a board's way of saying "none"
        let cap = |uw: Option<i64>, name: &str| uw.filter(|u| *u < 1_000_000_000).map(|u| format!(" · {name} limit {} W", u / 1_000_000));
        let draw = if v[m::CPU_W].is_finite() {
            let caps = cs.map(|c| [cap(c.pl1_uw, "sustained"), cap(c.pl2_uw, "boost")].into_iter().flatten().collect::<String>()).unwrap_or_default();
            format!("{} W{}", num(v[m::CPU_W], 0), if caps.is_empty() && cs.is_some_and(|c| c.pl1_uw.is_some()) { " · no limit in force" } else { caps.as_str() })
        } else {
            "—".into()
        };
        // the processor's own word. Windows' firmware thermal zones are the PC's, about whatever the firmware put in
        // them: where one stands in the processor's place (`cpu_limit` says so) it's taken out, and gets its own line
        let zoned = data.now.cpu_limit.is_some();
        let (thr, zone) = if zoned { (Throttle::default(), data.now.cpu_thr) } else { (data.now.cpu_thr, data.now.zone_thr) };
        let why_not = no_registers(data, setup_needed, Reading::LimitReasons, cfg!(windows));
        let (held, held_color) = match (thr.can, thr.now) {
            // this PC has the reading and this pass is without it: said as that, never as a PC that can't tell
            (0, _) if why_not == NO_READING => ("No reading right now".to_string(), pal().text2),
            (0, _) => ("Can't tell on this PC".to_string(), pal().text2),
            (_, 0) => (format!("{} Nothing right now", icon::CHECK_CIRCLE), pal().text),
            (_, now) => (format!("{} {}", icon::WARNING, why::text(now)), pal().warn),
        };
        let mut rows = vec![
            ("Boost", boost, pal().text),
            ("Fastest core", clock_text(v[m::CPU_MHZ_MAX]), pal().text),
            ("Held under heavy load, last minute", held_mhz(&data.hist, data.now.t).map_or("— (no heavy load)".into(), clock_text), pal().text),
            ("Temperature", heat, pal().text),
            ("Power", draw, pal().text),
            ("Held back by", held, held_color),
        ];
        if zone.now != 0 {
            rows.push(("Firmware thermal zone", format!("{} Limiting this PC: {}", icon::WARNING, why::text(zone.now).to_lowercase()), pal().warn));
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (n, (k, val, color)) in rows.iter().enumerate() {
                kv_colored(ui, k, val, *color, n + 1 == rows.len());
            }
        });
        ui.add_space(6.0);
        // what "nothing" covers: a reason Cinder can't see is not a reason ruled out
        let all = why::THERMAL | why::POWER | why::CURRENT;
        match thr.can & all {
            0 if why_not == NO_READING => {}
            0 => note(ui, &format!("What's holding the processor back: {why_not}")),
            // (some reasons are read, so the rest aren't a pass without a reading: this model isn't asked for them)
            can if can != all => note(ui, &format!("Cinder can tell here: {}. Other limits: {}", why::text(can), if why_not == NO_READING { NOT_ASKED } else { why_not })),
            _ => {}
        }
        missing(ui, data, setup_needed, !tc.is_finite(), !v[m::CPU_W].is_finite());
    });
}

fn cores_card(ui: &mut Ui, data: &Shared, setup_needed: bool, f: bool) {
    card(ui, |ui| {
        let cores = &data.now.cores;
        card_title(ui, icon::CPU, "Cores", &format!("{} threads", data.now.threads()));
        ui.add_space(4.0);
        if cores.is_empty() {
            return note(ui, "Waiting for the first reading.");
        }
        let volts = |mv: f32| if mv.is_finite() && mv > 0.0 { format!("{} V", num(mv / 1000.0, 3)) } else { "—".into() };
        let rows: Vec<Vec<String>> = cores
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let kind = ["", " · P-core", " · E-core"][c.kind.min(2) as usize];
                vec![format!("{i}{kind}"), format!("{}%", num(c.usage, 0)), clock_text(c.mhz), temp(c.temp, f), volts(c.mv)]
            })
            .collect();
        // (a request, not a measurement: the heading says so, and the note below says whose)
        // as many tables side by side as fit, rather than one long list
        let each = rows.len().div_ceil((((ui.available_width() + 32.0) / 470.0) as usize).clamp(1, 4));
        let parts: Vec<&[Vec<String>]> = rows.chunks(each).collect();
        ui.spacing_mut().item_spacing.y = 0.0;
        side_by_side(ui, &vec![1.0; rows.len().div_ceil(each)], 32.0, |ui, i| table(ui, &["Thread", "In use", "Clock", "Temperature", "Requested V"], parts[i], 0.2));
        ui.spacing_mut().item_spacing.y = ITEM_GAP;
        ui.add_space(6.0);
        if cores.iter().any(|c| c.mv.is_finite() && c.mv > 0.0) {
            note(ui, "Voltage: the voltage each core requests from its regulator, not a measured one.");
        } else {
            note(ui, &format!("Voltage: {}", no_registers(data, setup_needed, Reading::CoreVoltage, cfg!(windows))));
        }
        if !cores.iter().any(|c| c.temp.is_finite()) {
            note(ui, &format!("Temperature for each core: {}", data.info.gap(Reading::CoreTemp).words().map_or("No core has a reading right now.", |w| w.1)));
        }
    });
}

/// The limits the processor itself holds, as Windows' hardware service read them: shown, never set from here.
fn limits_read(ui: &mut Ui, st: &Status) {
    ui.label(RichText::new(format!("{} The processor's own power limits", icon::LOCK)).font(medium(BODY)).color(pal().text2));
    // limits past a kilowatt are a board's way of saying "none"
    let watts = |w: f32| if w < 1000.0 { format!("{} W", num(w, 0)) } else { format!("No limit ({} W)", num(w, 0)) };
    let mut rows = Vec::new();
    // a limit that is configured and switched off holds the processor to nothing: said beside its figure
    let limit = |w: f32, on: Option<bool>| if on == Some(false) { format!("{}, switched off", watts(w)) } else { watts(w) };
    rows.extend(st.pl1_w.map(|w| ("Sustained power (PL1)", limit(w, st.pl1_on))));
    rows.extend(st.pl2_w.map(|w| ("Boost power (PL2)", limit(w, st.pl2_on))));
    rows.extend(st.pl_tau_s.map(|s| ("Time window of the sustained limit", format!("{} s", num(s, if s < 10.0 { 1 } else { 0 })))));
    rows.extend(st.pl_locked.map(|locked| ("Locked", if locked { "Yes, until the PC restarts" } else { "No" }.to_string())));
    ui.scope(|ui| super::kv_rows(ui, &rows));
    ui.add_space(6.0);
    note(ui, "What the processor's power-limit register holds now, as Cinder's hardware service reads it. Other software may have changed it, and on some laptops a second copy of the limits may be the one in force. Cinder doesn't change it on Windows: set the limits in the BIOS.");
}

/// How much wider each of a card's `n` gaps gets with `extra` px to spare, and what is left for its foot: controls that
/// drift apart read as a hole.
fn spread(extra: f32, n: usize) -> (f32, f32) {
    let more = (extra / n as f32).min(10.0).round_ui();
    (more, extra - more * n as f32)
}

fn power_card(ui: &mut Ui, t: &mut Tune, cs: &CpuState, stock: &CpuStock, data: &Shared, hw: Option<&Status>, extra: f32) {
    let set = t.cpu_pl1_w.is_some() || t.cpu_pl2_w.is_some();
    let (more, foot) = if set { spread(extra, 2) } else { (0.0, extra) };
    card_taller(ui, foot, |ui| {
        let ty = card_title(ui, icon::LIGHTNING, "Power limits", "");
        if data.now.v[m::CPU_W].is_finite() {
            ui.painter().text(pos2(ui.max_rect().right(), ty), Align2::RIGHT_CENTER, format!("Drawing {} W", num(data.now.v[m::CPU_W], 0)), medium(BODY), pal().text2);
        }
        ui.add_space(10.0);
        // no control to offer: say whose it is and why. A saved limit still shows its sliders, to take it off.
        if cs.pl1_uw.is_none() && !set {
            if let Some(st) = hw.filter(|st| st.pl1_w.is_some() || st.pl2_w.is_some()) {
                return limits_read(ui, st);
            }
            firmware_only(ui, if cs.open_top {
                "Windows has no documented way for an app to change a processor's power limits. Set them in the BIOS."
            } else if data.info.cpu_name.contains("Intel") {
                "Linux shows no power-limit control (RAPL) for this processor. Set its limits in the BIOS."
            } else {
                "Linux can't change this processor's power limits. Set them in the BIOS (AMD calls them PPT)."
            });
            // where they could at least be shown, why they aren't
            if let Some((_, why)) = data.info.gap(Reading::PowerLimits).words() {
                note(ui, &format!("What they are set to: {why}"));
            }
            return;
        }
        let presets = power_presets(cs.tdp_w);
        let now = (t.cpu_pl1_w, t.cpu_pl2_w);
        let pair_of = |p: &Option<(i64, i64)>| (p.map(|x| x.0), p.map(|x| x.1));
        let custom = set && !presets.iter().any(|p| pair_of(&p.2) == now);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (name, hint, pair) in &presets {
                if chip(ui, name, pair_of(pair) == now, false).0.on_hover_text(*hint).clicked() {
                    (t.cpu_pl1_w, t.cpu_pl2_w) = pair_of(pair);
                }
            }
            // a processor that doesn't give its rating has no worked-out presets: start from what's in force
            if (custom || presets.len() == 1) && chip(ui, "Custom", custom, false).0.on_hover_text("Your own numbers").clicked() && !set {
                let live = |uw: Option<i64>| uw.map(|u| u / 1_000_000).filter(|w| (tune::CPU_POWER.0..=tune::CPU_POWER.1).contains(w));
                let pl1 = live(cs.pl1_uw).unwrap_or(tune::CPU_POWER.0);
                (t.cpu_pl1_w, t.cpu_pl2_w) = (Some(pl1), Some(live(cs.pl2_uw).unwrap_or(pl1).max(pl1)));
            }
        });
        let watts = |uw: Option<i64>| match uw {
            Some(u) if u < 1_000_000_000 => format!("{} W", u / 1_000_000),
            Some(_) => "no limit".into(),
            None => "not known".into(),
        };
        if t.cpu_pl1_w.is_none() && t.cpu_pl2_w.is_none() {
            ui.add_space(8.0);
            return note(ui, &format!("Stock: the motherboard's own limits apply (sustained {}, boost {}). Many boards ship with them effectively unlimited.", watts(stock.pl1_uw), watts(stock.pl2_uw)));
        }
        let (lo, hi) = power_range(cs.tdp_w, [t.cpu_pl1_w, t.cpu_pl2_w]);
        let rated = cs.tdp_w.filter(|w| (lo..=hi).contains(w));
        ui.add_space(14.0 + more);
        let mut pl1 = t.cpu_pl1_w.or(t.cpu_pl2_w).unwrap_or(lo).clamp(lo, hi);
        let hint = cs.tdp_w.map_or("What the CPU may draw indefinitely. This processor doesn't give its rated power: check the number before applying.".to_string(), |w| format!("What the CPU may draw indefinitely. Rated {w} W."));
        if slider_row(ui, "Sustained power (PL1)", &mut pl1, (lo, hi), 5, rated, "W", &hint) {
            t.cpu_pl1_w = Some(pl1);
            t.cpu_pl2_w = Some(t.cpu_pl2_w.unwrap_or(pl1).max(pl1));
        }
        ui.add_space(14.0 + more);
        let mut pl2 = t.cpu_pl2_w.unwrap_or(pl1).clamp(lo, hi);
        if slider_row(ui, "Boost power (PL2)", &mut pl2, (lo, hi), 5, None, "W", "Allowed in bursts of up to about a minute, then the CPU settles to PL1.") {
            t.cpu_pl2_w = Some(pl2);
            t.cpu_pl1_w = Some(t.cpu_pl1_w.unwrap_or(pl2).min(pl2));
        }
        if cs.pl1_uw.is_none() {
            ui.add_space(8.0);
            warn(ui, "This processor has no power-limit control here, so a saved limit does nothing. Pick Stock to remove it.");
        }
    });
}

fn clock_card(ui: &mut Ui, t: &mut Tune, cs: &CpuState, stock: &CpuStock, data: &Shared, extra: f32) {
    let (more, foot) = spread(extra, 1 + cs.groups.len().min(2));
    let gap = 14.0 + more;
    card_taller(ui, foot, |ui| {
        let ty = card_title(ui, icon::CPU, "Clocks", "");
        let fastest = data.now.v[m::CPU_MHZ_MAX];
        ui.painter().text(pos2(ui.max_rect().right(), ty), Align2::RIGHT_CENTER, format!("Fastest core {}", clock_text(fastest)), medium(BODY), pal().text2);
        ui.add_space(10.0);
        let name = if data.info.cpu_name.contains("Intel") { "Turbo Boost" } else { "Core boost" };
        match stock.turbo.or(cs.turbo) {
            Some(own) => {
                let mut on = t.cpu_turbo.unwrap_or(own);
                // Windows: what the plan has now may be Cinder's own doing, so there's no stock to name, and only
                // "Stock settings" hands the choice back to the plan
                let hint = match stock.turbo {
                    _ if cs.open_top => "Stock settings puts the power plan's own choice back.",
                    Some(true) => "Stock: on.",
                    Some(false) => "Stock: off.",
                    None => "The stock setting isn't known until Cinder's background service is set up and running.",
                };
                setting_row(ui, name, &format!("Lets cores run above their base clock when there's power and thermal headroom. {hint}"), |ui| {
                    if toggle(ui, &mut on, name).changed() {
                        // back at stock: the setting leaves the tune
                        t.cpu_turbo = (cs.open_top || stock.turbo.is_none() || on != own).then_some(on);
                    }
                });
            }
            None => note(ui, &format!("{name}: {}", if cs.open_top { "this PC's Windows doesn't have the setting." } else { "this processor has no boost switch Linux can use." })),
        }
        ui.add_space(gap);
        let kinds: &[&str] = if cs.groups.len() > 1 { &["P-core max clock", "E-core max clock"] } else { &["Max clock"] };
        for (i, g) in cs.groups.iter().enumerate().take(2) {
            let field = if i == 0 { &mut t.cpu_p_max } else { &mut t.cpu_e_max };
            let (lo, live_top) = g.range;
            if lo >= live_top {
                let why = if cs.open_top { "this processor has more than two kinds of core, which Cinder can't set clock limits for yet." } else { "the system gives no usable clock range for these cores." };
                note(ui, &format!("{}: {why}", kinds[i]));
            } else if cs.open_top {
                // Windows: no known top clock, so a ceiling is a switch and the user's own number
                let mut on = field.is_some();
                setting_row(ui, &format!("Limit: {}", kinds[i].to_lowercase()), if on { "" } else { "Off: no ceiling." }, |ui| {
                    if toggle(ui, &mut on, kinds[i]).changed() {
                        let seed = if fastest.is_finite() { (fastest / 100.0).floor() as i64 * 100 } else { 3000 };
                        *field = on.then(|| seed.clamp(lo, live_top));
                    }
                });
                if let Some(v) = field {
                    *v = (*v).clamp(lo, live_top);
                    slider_row(ui, kinds[i], v, (lo, live_top), 100, None, "MHz", "Windows doesn't say how fast these cores can go, so the ceiling is your own number.");
                }
            } else {
                // stock is the processor's own top, which the live range only shows while boost is on
                let hi = stock.tops.get(i).copied().unwrap_or(0).max(live_top);
                let mut v = field.unwrap_or(hi).clamp(lo, hi); // (what's in force is in "Limits side by side")
                let base = g.base.map_or(String::new(), |b| format!(" · base {b} MHz"));
                let off = if live_top < hi { format!(" · boost is off, so these cores stop at {live_top} MHz for now") } else { String::new() };
                let top = if stock.tops.get(i).is_some() { format!("Stock {hi} MHz") } else { format!("Up to {hi} MHz while boost is off") };
                if slider_row(ui, kinds[i], &mut v, (lo, hi), 100, Some(hi), "MHz", &format!("{top}{base}{off}")) {
                    *field = (v != hi).then_some(v); // the top clock is stock
                }
            }
            ui.add_space(gap);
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
        note(ui, if cs.open_top { "These go on the Windows power plan in use now, plugged in and on battery. After switching plans in Windows, apply again. Voltage (undervolting) is set in the BIOS." } else { "Voltage (undervolting) is set in the BIOS." });
    });
}

/// Every limit as it is now, as saved, as the firmware left it, and the span Cinder can set. True when "Apply again" was
/// clicked (`again`: see `tuning::apply_again`).
fn limits_card(ui: &mut Ui, data: &Shared, cs: &CpuState, stock: &CpuStock, setup_needed: bool, again: Option<bool>, extra: f32) -> bool {
    card_taller(ui, extra, |ui| {
        card_title(ui, icon::SCALES, "Limits side by side", "");
        ui.add_space(4.0);
        let empty = Cfg::new();
        let cfg = data.tune_saved.as_ref().unwrap_or(&empty);
        let saved = Tune::from_cfg(cfg);
        let watts = |uw: Option<i64>| match uw {
            Some(u) if u < 1_000_000_000 => format!("{} W", u / 1_000_000),
            Some(_) => "No limit".into(),
            None => "—".into(),
        };
        let or_stock = |v: Option<String>| v.unwrap_or_else(|| "Stock".into());
        let on_off = |b: Option<bool>| b.map_or("—", |on| if on { "On" } else { "Off" }).to_string();
        let mut rows = Vec::new();
        if cs.pl1_uw.is_some() || saved.cpu_pl1_w.is_some() || saved.cpu_pl2_w.is_some() {
            let (lo, hi) = power_range(cs.tdp_w, [saved.cpu_pl1_w, saved.cpu_pl2_w]);
            for (name, now, set, own) in [("Sustained power", cs.pl1_uw, saved.cpu_pl1_w, stock.pl1_uw), ("Boost power", cs.pl2_uw, saved.cpu_pl2_w, stock.pl2_uw)] {
                rows.push(vec![name.to_string(), watts(now), or_stock(set.map(|w| format!("{w} W"))), watts(own), format!("{lo}–{hi} W")]);
            }
        } else {
            rows.push(vec!["Power limits".into(), "—".into(), "—".into(), "—".into(), "BIOS only".into()]);
        }
        let kinds: &[&str] = if cs.groups.len() > 1 { &["P-core max clock", "E-core max clock"] } else { &["Max clock"] };
        for (i, g) in cs.groups.iter().enumerate().take(2) {
            let mhz = |v: Option<i64>| v.map_or(if cs.open_top { "No ceiling".to_string() } else { "—".into() }, |m| format!("{m} MHz"));
            let top = stock.tops.get(i).copied().filter(|_| !cs.open_top);
            let can = if g.range.0 < g.range.1 { format!("{}–{} GHz", num(g.range.0 as f32 / 1000.0, 1), num(top.unwrap_or(0).max(g.range.1) as f32 / 1000.0, 1)) } else { "—".into() };
            rows.push(vec![kinds[i].to_string(), mhz(g.max), or_stock([saved.cpu_p_max, saved.cpu_e_max][i].map(|m| format!("{m} MHz"))), top.map_or("—".into(), |m| format!("{m} MHz")), can]);
        }
        rows.push(vec!["Boost".into(), on_off(cs.turbo), or_stock(saved.cpu_turbo.map(|on| on_off(Some(on)))), on_off(stock.turbo.filter(|_| !cs.open_top)), if cs.turbo.is_some() { "On or off".into() } else { "—".into() }]);
        // a narrow column has no room for five figures across: what can be set goes under the table
        if ui.available_width() >= 475.0 {
            table(ui, &["", "Now", "Saved", "Stock", "Can set"], &rows, 0.27);
        } else {
            let can: Vec<String> = rows.iter_mut().filter_map(|r| r.pop().filter(|c| c != "—" && c != "BIOS only").map(|c| format!("{} {}", r[0], c.replace("On or", "on or")))).collect();
            table(ui, &["", "Now", "Saved", "Stock"], &rows, 0.34);
            if !can.is_empty() {
                ui.add_space(6.0);
                note(ui, &format!("Can set: {}.", can.join(" · ")));
            }
        }
        ui.add_space(6.0);
        let drift = tune::cpu_drift(cs, cfg);
        let mut clicked = false;
        if !drift.is_empty() {
            let next = if cs.open_top {
                "Windows may be on another power plan: apply again."
            } else if setup_needed {
                "Click Set up… above, then apply again."
            } else {
                "Apply again. If that changes nothing, the processor keeps its own value."
            };
            warn(ui, &format!("Not in force right now: {}. {next}", drift.join(", ")));
            clicked = super::tuning::apply_again(ui, data, again);
        }
        if let Some(w) = cs.tdp_w {
            note(ui, &format!("Rated power: {w} W."));
        }
        if cs.open_top {
            note(ui, "Windows doesn't record what a plan had before another tool changed it, so Stock shows only what Cinder itself can tell.");
        }
        clicked
    })
}

fn before_after_card(ui: &mut Ui, st: &mut CpuUi, data: &Shared, setup_needed: bool, f: bool, extra: f32) {
    card_taller(ui, extra, |ui| {
        card_title(ui, icon::ARROWS_LEFT_RIGHT, "Before and after", "");
        ui.add_space(4.0);
        let Some(c) = &mut st.cmp else {
            return note(ui, "Apply a change to the processor's settings and Cinder compares the minute before it with the minute after: temperature, top clock and power.");
        };
        let got = (data.now.t - c.at - SETTLE).clamp(0.0, WINDOW);
        let after = c.after.unwrap_or_else(|| minute(&data.hist, c.at + SETTLE, c.at + SETTLE + WINDOW));
        if c.after.is_none() && got >= WINDOW {
            c.after = Some(after);
        }
        ui.label(RichText::new(format!("{} {} {}", c.from, icon::ARROW_RIGHT, c.to)).font(medium(BODY)).color(pal().text));
        if got < WINDOW {
            note(ui, &format!("{} Measuring the minute after: {} of {} seconds", icon::TIMER, got as u32, WINDOW as u32));
        }
        let b = c.before;
        let scale = if f { 1.8 } else { 1.0 };
        let pct = |x: f32| if x.is_finite() { format!("{}%", num(x, 0)) } else { "—".into() };
        let w = |x: f32| if x.is_finite() { format!("{} W", num(x, 0)) } else { "—".into() };
        let rows = vec![
            vec!["Average temperature".to_string(), temp(b.temp, f), temp(after.temp, f), delta(b.temp * scale, after.temp * scale, temp_unit(f))],
            vec!["Peak temperature".into(), temp(b.temp_max, f), temp(after.temp_max, f), delta(b.temp_max * scale, after.temp_max * scale, temp_unit(f))],
            vec!["Top clock, average".into(), clock_text(b.mhz), clock_text(after.mhz), delta(b.mhz, after.mhz, "MHz")],
            vec!["Power, average".into(), w(b.watts), w(after.watts), delta(b.watts, after.watts, "W")],
            vec!["Processor in use".into(), pct(b.usage), pct(after.usage), delta(b.usage, after.usage, "points")],
        ];
        table(ui, &["", "Before", "After", "Change"], &rows, 0.38);
        ui.add_space(6.0);
        // the workload decides these numbers as much as the tune does: say so, and flag the plain case
        if (after.usage - b.usage).abs() > 15.0 {
            warn(ui, &format!("The processor was {} afterwards, so most of the difference is the workload, not the change.", if after.usage > b.usage { "busier" } else { "less busy" }));
        } else {
            note(ui, "A fair comparison only when the PC was doing the same work in both minutes.");
        }
        if b.secs < 29.0 {
            note(ui, &format!("Only {} seconds of readings from before the change.", b.secs.round()));
        }
        if got >= WINDOW && after.secs < 29.0 {
            note(ui, &format!("Only {} seconds of readings from after the change.", after.secs.round()));
        }
        if !b.temp.is_finite() && !after.temp.is_finite() && !b.watts.is_finite() && !after.watts.is_finite() {
            missing(ui, data, setup_needed, true, true);
        }
    });
}

/// The newest full-length all-core processor test for each profile, "Stock" first, as table rows: profile, score,
/// average clock, peak temperature, average power, score per watt, and the score against Stock's. Then the profiles
/// left out of that last column because their test ran for another length than Stock's: a short test sits mostly in
/// the boost-power window, a long one mostly at the sustained limit, so their scores don't compare.
pub fn compare_rows(records: &[stress::Record], f: bool) -> (Vec<Vec<String>>, Vec<String>) {
    let mut newest: Vec<&stress::Record> = Vec::new();
    for r in records.iter().filter(|r| r.kind == stress::Kind::Cpu && !r.single && !r.label.is_empty() && r.ended.is_empty() && r.score.is_some_and(|s| s.is_finite() && s > 0.0)) {
        match newest.iter_mut().find(|n| n.label == r.label) {
            Some(n) => *n = r, // kept in the order the tests ran; `at` goes back when the PC's clock is corrected
            None => newest.push(r),
        }
    }
    newest.sort_by_key(|r| (r.label != "Stock", std::cmp::Reverse(r.at)));
    let stock = newest.first().filter(|r| r.label == "Stock").map(|r| (r.score.unwrap_or(0.0), r.unit.clone(), r.secs));
    let score = |s: f64| num(s as f32, if s >= 100.0 { 0 } else { 2 });
    let other_length: Vec<String> = newest.iter().filter(|r| stock.as_ref().is_some_and(|(_, unit, secs)| r.label != "Stock" && *unit == r.unit && *secs != r.secs)).map(|r| r.label.chars().take(40).collect()).collect();
    let rows = newest
        .iter()
        .map(|r| {
            let s = r.score.unwrap_or(0.0);
            // a watt reading under one isn't a processor under full load: no ratio from it
            let per_watt = r.power_avg.filter(|w| *w >= 1.0).map(|w| score(s / w as f64));
            let vs = match &stock {
                _ if r.label == "Stock" => "baseline".to_string(),
                Some((base, unit, secs)) if *unit == r.unit && *secs == r.secs => match (s / base - 1.0) * 100.0 {
                    d if d.abs() < 0.05 => "same".into(),
                    d => format!("{}{}%", if d > 0.0 { "+" } else { "" }, num(d as f32, 1)),
                },
                _ => "—".into(),
            };
            vec![
                r.label.chars().take(40).collect(),
                score(s),
                r.clock_avg.map_or("—".into(), clock_text),
                r.temp_max.map_or("—".into(), |t| temp(t, f)),
                r.power_avg.map_or("—".into(), |w| format!("{} W", num(w, 0))),
                per_watt.unwrap_or_else(|| "—".into()),
                vs,
            ]
        })
        .collect();
    (rows, other_length)
}

/// Stress-test results per profile, and the button that runs one for the settings applied now. True when clicked.
fn compare_card(ui: &mut Ui, records: &[stress::Record], label: &str, blocked: Option<&str>, f: bool) -> bool {
    card(ui, |ui| {
        card_title(ui, icon::CHART_BAR, "Profiles compared", "the newest full-load test of each");
        ui.add_space(8.0);
        let clicked = ui
            .horizontal(|ui| {
                let clicked = ui.add_enabled_ui(blocked.is_none(), |ui| button(ui, Some(icon::PLAY), "Benchmark this profile", Kind::Secondary)).inner.clicked();
                ui.add(egui::Label::new(RichText::new(blocked.map_or(format!("A 60-second full load on every core, saved as “{label}”. It asks before it starts."), String::from)).font(regular(SMALL)).color(pal().text3)).wrap());
                clicked
            })
            .inner;
        ui.add_space(8.0);
        let (rows, other_length) = compare_rows(records, f);
        if rows.is_empty() {
            note(ui, "No results yet. Benchmark the stock settings first, then each profile, and they line up here: score, clock, temperature, power and score per watt.");
            return clicked;
        }
        table(ui, &["Profile", "Score", "Avg. clock", "Peak temp.", "Avg. power", "Per watt", "Vs. Stock"], &rows, 0.22);
        ui.add_space(6.0);
        if rows[0][0] != "Stock" {
            note(ui, "Benchmark the stock settings too, to see how each profile differs from them.");
        }
        if rows.iter().any(|r| r[4] == "—" || r[3] == "—") {
            note(ui, "Where power or temperature is missing: this PC had no reading Cinder can use during that test.");
        }
        if !other_length.is_empty() {
            note(ui, &format!("Not compared against Stock: {}. {} test ran for a different length than Stock's, and only tests of the same length compare. The button above always runs 60 seconds.", other_length.join(", "), if other_length.len() == 1 { "Its" } else { "Their" }));
        }
        note(ui, "Tests that stopped early aren't listed. Scores only compare between tests of the same length on the same PC.");
        clicked
    })
}

/// Realistic made-up readings for a hybrid Intel processor five minutes into a session: a heavy load throughout, and
/// a power limit and P-core clock limit applied a minute ago.
#[cfg(test)]
pub fn demo_data(data: &mut Shared) {
    use crate::sampler::{Core, Sample};
    use serde_json::json;
    data.info.cpu_name = "Intel Core i5-13600K".into();
    data.info.cpu_limit_c = 100.0;
    data.hist.clear();
    for i in 0..300 {
        let after = i >= 240;
        let wobble = ((i * 37) % 11) as f32 / 10.0 - 0.5;
        let mut v = [f32::NAN; m::N];
        v[m::CPU_USE] = 97.0 + wobble;
        v[m::CPU_TEMP] = if after { 71.0 } else { 88.0 } + wobble * 2.0;
        v[m::CPU_W] = if after { 124.0 } else { 181.0 } + wobble * 3.0;
        v[m::CPU_MHZ_MAX] = if after { 4700.0 } else { 5080.0 + wobble * 20.0 };
        v[m::CPU_MHZ] = v[m::CPU_MHZ_MAX] - 600.0;
        data.hist.push_back(Frame { t: i as f64 + 1.0, v });
    }
    let last = data.hist.back().map(|f| (f.t, f.v)).unwrap();
    let cores = (0..20).map(|i| {
        let p = i < 12;
        Core { usage: 96.0 + (i % 4) as f32, mhz: if p { 4700.0 - (i % 3) as f32 * 12.0 } else { 3890.0 }, temp: if p { 70.0 + (i / 2) as f32 } else { 62.0 + (i % 3) as f32 }, kind: if p { 1 } else { 2 }, mv: if p { 1182.0 + (i / 2) as f32 * 4.0 } else { 1076.0 } }
    });
    data.now = Sample { t: last.0, v: last.1, cores: cores.collect(), cpu_thr: Throttle { can: why::THERMAL | why::POWER | why::CURRENT, now: why::POWER }, ..Default::default() };
    let group = |cpus: std::ops::Range<usize>, base, top, max| tune::CpuGroup { cpus: cpus.collect(), range: (800, top), base: Some(base), max: Some(max) };
    data.cpu = Some(CpuState {
        pl1_uw: Some(125_000_000),
        pl2_uw: Some(190_000_000),
        tdp_w: Some(125),
        turbo: Some(true),
        epp: Some("balance_performance".into()),
        epps: tune::EPPS.iter().map(|e| e.to_string()).collect(),
        groups: vec![group(0..12, 3500, 5100, 4700), group(12..20, 2600, 3900, 3900)],
        open_top: false,
    });
    data.helper = Some(json!({"at": tune::unix_now(), "errors": [], "guard": true, "restores": 0, "cpu_stock": {"pl1_uw": 4_095_000_000u64, "pl2_uw": 4_095_000_000u64, "turbo": true, "epp": "balance_performance", "tops": [5100, 3900]}}));
    data.tune_saved = Ok(serde_json::from_value(json!({"cpu_pl1_w": 125, "cpu_pl2_w": 190, "cpu_p_max_mhz": 4700})).unwrap());
}

/// Past all-core tests of three profiles, as the Stress test page would have saved them.
#[cfg(test)]
pub fn demo_records() -> Vec<stress::Record> {
    let rec = |label: &str, at: u64, score: f64, clock: f32, temp: f32, watts: f32| stress::Record {
        label: label.into(),
        at,
        secs: 60,
        ran_s: 60.0,
        score: Some(score),
        unit: "blocks".into(),
        clock_avg: Some(clock),
        temp_max: Some(temp),
        power_avg: Some(watts),
        throttle_s: Some(0.0),
        ..Default::default()
    };
    vec![rec("Stock", 1_700_000_000, 18240.0, 5010.0, 96.0, 181.0), rec("Daily", 1_700_000_600, 17310.0, 4700.0, 78.0, 124.0), rec("Quiet", 1_700_001_200, 14980.0, 4200.0, 66.0, 81.0)]
}

/// Fills the app and its data for screenshots of the Processor tab: `demo_data`, two saved profiles with "Daily"
/// applied, a finished before/after comparison and three benchmarked profiles. Call with the shared data locked,
/// then show `Page::Tuning`.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared) {
    demo_data(data);
    let cfg = |v: serde_json::Value| -> Cfg { serde_json::from_value(v).unwrap() };
    app.settings.cpu_presets = vec![
        Preset { name: "Daily".into(), cfg: cfg(serde_json::json!({"cpu_pl1_w": 125, "cpu_pl2_w": 190, "cpu_p_max_mhz": 4700})) },
        Preset { name: "Quiet".into(), cfg: cfg(serde_json::json!({"cpu_pl1_w": 80, "cpu_pl2_w": 125, "cpu_p_max_mhz": 4200, "cpu_epp": "balance_power"})) },
    ];
    app.tuning.tab = 1;
    app.tuning.draft = None; // loaded again from the saved tune
    app.tuning.cpu.cmp = Some(Compare { at: 237.0, from: "Stock".into(), to: "Daily".into(), before: minute(&data.hist, 177.0, 237.5), after: Some(minute(&data.hist, 240.0, 300.5)) });
    app.stress.state.lock().unwrap().records = demo_records();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn obj(v: serde_json::Value) -> Cfg {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn the_helpers_reason_bits_are_the_apps() {
        assert_eq!((tune::WHY_THERMAL, tune::WHY_POWER, tune::WHY_CURRENT), (why::THERMAL, why::POWER, why::CURRENT));
    }

    #[test]
    fn power_presets_come_from_the_processors_own_rating() {
        // (rated watts) -> Balanced and Eco pairs: sustained, boost
        for (tdp, balanced, eco) in [(125, (125, 190), (80, 125)), (65, (65, 100), (40, 65)), (35, (35, 55), (25, 35)), (15, (15, 25), (10, 15)), (253, (255, 300), (165, 255))] {
            let p = power_presets(Some(tdp));
            assert_eq!(p.iter().map(|x| x.0).collect::<Vec<_>>(), ["Stock", "Balanced", "Eco"]);
            assert_eq!((p[0].2, p[1].2, p[2].2), (None, Some(balanced), Some(eco)), "{tdp} W");
        }
        // every pair is one the helper accepts, sustained never above boost, whatever the rating claims
        for tdp in [1, 4, 7, 299, 300, 5000, i64::MAX / 4] {
            for (_, _, pair) in power_presets(Some(tdp)).into_iter().skip(1) {
                let (pl1, pl2) = pair.unwrap();
                assert!(tune::CPU_POWER.0 <= pl1 && pl1 <= pl2 && pl2 <= tune::CPU_POWER.1, "{tdp} W gave {pl1}/{pl2}");
            }
        }
        // no rating, or a nonsense one: nothing is made up
        for none in [None, Some(0), Some(-125)] {
            assert_eq!(power_presets(none).len(), 1, "{none:?}");
        }
    }

    #[test]
    fn power_sliders_span_the_rating_and_whatever_is_saved() {
        assert_eq!(power_range(Some(125), [None, None]), (25, 300));
        assert_eq!(power_range(Some(65), [None, None]), (15, 195));
        assert_eq!(power_range(Some(15), [None, None]), (5, 45));
        assert_eq!(power_range(Some(15), [Some(60), None]), (5, 60), "a saved limit above the usual span stays reachable");
        assert_eq!(power_range(Some(125), [Some(10), Some(9999)]), (10, 300));
        assert_eq!(power_range(None, [None, None]), tune::CPU_POWER);
        assert_eq!(power_range(Some(i64::MAX), [None, None]), (25, 300));
    }

    #[test]
    fn a_tune_is_named_for_its_processor_settings() {
        let presets = vec![Preset { name: "Daily".into(), cfg: obj(json!({"cpu_pl1_w": 125, "cpu_pl2_w": 190})) }];
        for (cfg, want) in [
            (json!({}), "Stock"),
            // graphics and fan settings don't make it a different processor profile
            (json!({"power_w": 300, "guard": true, "case_fans": {"1": 40}}), "Stock"),
            (json!({"cpu_pl1_w": 125, "cpu_pl2_w": 190, "power_w": 300}), "Daily"),
            (json!({"cpu_pl1_w": 95, "cpu_pl2_w": 140}), "95/140 W"),
            (json!({"cpu_pl1_w": 95}), "95 W"),
            (json!({"cpu_p_max_mhz": 4700, "cpu_e_max_mhz": 3000, "cpu_turbo": false}), "4700 MHz · E-cores 3000 MHz · boost off"),
            (json!({"cpu_epp": "power", "cpu_turbo": true}), "boost on · Power saver"),
            // keys with values nobody can read still aren't "Stock"
            (json!({"cpu_pl1_w": "lots"}), "Custom"),
        ] {
            assert_eq!(cpu_label(&obj(cfg.clone()), &presets), want, "{cfg}");
        }
    }

    fn frames(n: usize, f: impl Fn(usize) -> (f32, f32, f32, f32)) -> VecDeque<Frame> {
        (0..n)
            .map(|i| {
                let mut v = [f32::NAN; m::N];
                (v[m::CPU_USE], v[m::CPU_MHZ_MAX], v[m::CPU_TEMP], v[m::CPU_W]) = f(i);
                Frame { t: i as f64, v }
            })
            .collect()
    }

    #[test]
    fn a_minute_averages_only_the_readings_it_has() {
        // 100 s: idle for 40, then loaded; power missing throughout, one temperature reading lost
        let hist = frames(100, |i| if i < 40 { (5.0, 1200.0, 40.0, f32::NAN) } else { (100.0, 4800.0, if i == 50 { f32::NAN } else { 80.0 }, f32::NAN) });
        let idle = minute(&hist, 0.0, 40.0);
        assert_eq!((idle.secs, idle.temp, idle.temp_max, idle.mhz, idle.usage), (39.0, 40.0, 40.0, 1200.0, 5.0));
        assert!(idle.watts.is_nan(), "a missing reading stays missing, not zero");
        let busy = minute(&hist, 40.0, 100.0);
        assert_eq!((busy.secs, busy.temp, busy.mhz), (59.0, 80.0, 4800.0));
        // outside the history, backwards, or empty: no readings and no panic
        for (a, b) in [(500.0, 560.0), (60.0, 20.0), (-10.0, 0.0), (5.0, f64::NAN)] {
            let m = minute(&hist, a, b);
            assert!(m.secs == 0.0 && m.temp.is_nan() && m.temp_max.is_nan(), "{a}..{b}");
        }
        assert_eq!(minute(&VecDeque::new(), 0.0, 60.0).secs, 0.0);
        // the clock held under load ignores the idle stretch; an idle minute has none to show
        assert_eq!(held_mhz(&hist, 99.0), Some(4800.0));
        assert_eq!(held_mhz(&frames(40, |_| (5.0, 1200.0, 40.0, 60.0)), 39.0), None);
        assert_eq!(held_mhz(&frames(100, |i| (if i > 96 { 100.0 } else { 3.0 }, 5000.0, 50.0, 60.0)), 99.0), None, "three busy seconds aren't a held clock");
    }

    #[test]
    fn profiles_line_up_against_stock() {
        let mut recs = demo_records();
        // an older Daily run, a single-thread run, a graphics run, one stopped early, one unlabeled, one with no score
        recs.insert(0, stress::Record { at: 1, score: Some(1.0), ..recs[1].clone() });
        recs.push(stress::Record { single: true, at: 1_800_000_000, ..recs[1].clone() });
        recs.push(stress::Record { kind: stress::Kind::Gpu, label: "Daily".into(), at: 1_800_000_001, score: Some(9.0), ..Default::default() });
        recs.push(stress::Record { ended: "Stopped: too hot".into(), at: 1_800_000_002, ..recs[1].clone() });
        recs.push(stress::Record { label: String::new(), at: 1_800_000_003, ..recs[1].clone() });
        recs.push(stress::Record { label: "Broken".into(), score: Some(f64::NAN), ..recs[1].clone() });
        // a PC with no power or temperature reading (Windows)
        recs.push(stress::Record { label: "Bare".into(), at: 5, secs: 60, score: Some(18240.0), unit: "blocks".into(), ..Default::default() });
        let (rows, other_length) = compare_rows(&recs, false);
        assert!(other_length.is_empty());
        assert_eq!(rows.iter().map(|r| r[0].as_str()).collect::<Vec<_>>(), ["Stock", "Quiet", "Daily", "Bare"]);
        assert_eq!(rows[0], ["Stock", "18,240", "5.01 GHz", "96 °C", "181 W", "101", "baseline"]);
        assert_eq!(rows[2], ["Daily", "17,310", "4.70 GHz", "78 °C", "124 W", "140", "−5.1%"]);
        assert_eq!(rows[1][5..], ["185", "−17.9%"]);
        assert_eq!(rows[3][2..], ["—", "—", "—", "—", "same"]);
        // without a Stock result there's nothing to measure against; with other units neither
        let (rows, other_length) = compare_rows(&recs[2..3], false);
        assert_eq!((rows.len(), rows[0][6].as_str(), other_length.len()), (1, "—", 0));
        let mut other = demo_records();
        other[1].unit = "frames".into();
        assert_eq!(compare_rows(&other, false).0[2][6], "—");
        assert!(compare_rows(&[], false).0.is_empty());
        // a Stock test of another length (five minutes from the Stress test page, against the button's 60 seconds)
        // isn't a baseline: those profiles get no percentage, and are named so the note can say why
        let mut mixed = demo_records();
        (mixed[0].secs, mixed[0].ran_s) = (300, 300.0);
        mixed.push(stress::Record { label: "Long".into(), at: 1_700_002_000, secs: 300, ran_s: 300.0, ..demo_records().remove(1) });
        let (rows, other_length) = compare_rows(&mixed, false);
        assert_eq!(rows.iter().map(|r| (r[0].as_str(), r[6].as_str())).collect::<Vec<_>>(), [("Stock", "baseline"), ("Long", "−5.1%"), ("Quiet", "—"), ("Daily", "—")]);
        assert_eq!(other_length, ["Quiet", "Daily"]);
        // a test run while the PC's clock was ahead doesn't outlast the later ones
        let again = [stress::Record { at: 1_900_000_000, ..demo_records().remove(0) }, stress::Record { score: Some(19_000.0), ..demo_records().remove(0) }];
        assert_eq!(compare_rows(&again, false).0.iter().map(|r| r[1].as_str()).collect::<Vec<_>>(), ["19,000"]);
        // a hostile label can't flood the table
        let long = stress::Record { label: "x".repeat(5000), ..demo_records().remove(0) };
        assert_eq!(compare_rows(&[long], true).0[0][0].len(), 40);
    }

    #[test]
    fn a_change_to_the_processor_starts_a_before_and_after() {
        let mut data = Shared::default();
        demo_data(&mut data);
        let (mut ui, stock, daily) = (CpuUi::default(), Cfg::new(), data.tune_saved.clone().unwrap());
        // only graphics settings changed: nothing to compare
        ui.applying(&stock, &obj(json!({"power_w": 300})), &[]);
        ui.applied(&data, true);
        assert!(ui.cmp.is_none());
        // saved, but not in force yet (the password prompt may still be open): nothing is measured as "after"
        let presets = [Preset { name: "Daily".into(), cfg: daily.clone() }];
        ui.applying(&stock, &daily, &presets);
        assert!(ui.cmp.is_none());
        // the apply failed or was canceled: the old settings stayed, so there's nothing to compare, now or later
        ui.applied(&data, false);
        ui.applied(&data, true);
        assert!(ui.cmp.is_none());
        // applied: the comparison starts at that moment
        ui.applying(&stock, &daily, &presets);
        ui.applied(&data, true);
        let c = ui.cmp.as_ref().unwrap();
        assert_eq!((c.from.as_str(), c.to.as_str(), c.at, c.before.secs, c.after), ("Stock", "Daily", 300.0, 60.0, None));
        assert_eq!(delta(181.0, 124.0, "W"), "−57 W");
        assert_eq!((delta(70.0, 73.2, "°C"), delta(4700.0, 4700.3, "MHz"), delta(f32::NAN, 5.0, "W")), ("+3 °C".into(), "no change".into(), "—".into()));
    }

    /// The PC slept through most of the minute after a change: the card says how little it measured, at any update rate.
    #[test]
    fn a_minute_after_cut_short_by_sleep_says_so() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let texts = |step: f64, sleep_at: f64, sleep: f64| -> Vec<String> {
            let (mut data, mut st) = (Shared::default(), CpuUi::default());
            let mut now = 0.0;
            let feed = |data: &mut Shared, until: f64, now: &mut f64| {
                while *now < until {
                    *now += step;
                    let mut s = crate::sampler::Sample { t: *now, ..Default::default() };
                    s.v[m::CPU_USE] = 50.0;
                    data.push(s);
                }
            };
            feed(&mut data, 100.0, &mut now);
            st.applying(&Cfg::new(), &obj(json!({"cpu_turbo": false})), &[]);
            st.applied(&data, true);
            feed(&mut data, 100.0 + sleep_at, &mut now);
            now += sleep;
            let end = now + 70.0;
            feed(&mut data, end, &mut now);
            ctx.run_ui(Default::default(), |ui| before_after_card(ui, &mut st, &data, false, false, 0.0)).textures_delta.clear();
            // the second time from the minute it kept
            let mut out = ctx.run_ui(Default::default(), |ui| before_after_card(ui, &mut st, &data, false, false, 0.0));
            out.textures_delta.clear();
            out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).filter(|t| t.starts_with("Only ")).collect()
        };
        for step in [0.5, 1.0, 2.0] {
            assert!(texts(step, 20.0, 0.0).is_empty(), "a whole minute of readings, one every {step} s");
            // 20 s in, less the 3 it takes to settle; after more than an hour none of them is kept
            for (sleep, want) in [(600.0, 16..=17), (7200.0, 0..=0)] {
                let said = texts(step, 20.0, sleep);
                assert!(want.clone().any(|n| said == [format!("Only {n} seconds of readings from after the change.")]), "every {step} s, asleep for {sleep}: {said:?}");
            }
        }
    }

    /// The whole page on its Processor tab, from the screenshot fixture: it loads the saved tune into the editor, draws
    /// with the profile dialog open too, and starts nothing by being drawn.
    #[test]
    fn the_page_draws_from_the_demo_fixture() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let mut data = Shared::default();
        demo(&mut app, &mut data);
        for frame in 0..4 {
            app.tuning.naming = frame == 3;
            ctx.run_ui(Default::default(), |ui| {
                super::super::tuning::header_actions(&mut app, ui, &mut data);
                super::super::tuning::show(&mut app, ui, &mut data);
                super::super::tuning::footer(&mut app, ui, &mut data);
            })
            .textures_delta
            .clear();
        }
        let draft = app.tuning.draft.as_ref().expect("the saved tune is loaded into the editor");
        assert_eq!((app.tuning.tab, draft.cpu_pl1_w, draft.cpu_p_max, app.tuning.draft == app.tuning.base), (1, Some(125), Some(4700), true));
        assert!(app.confirm.is_none() && app.busy.is_none(), "drawing never starts a test or an apply");
        assert_eq!(cpu_label(data.tune_saved.as_ref().unwrap(), &app.settings.cpu_presets), "Daily");
        assert_eq!(app.tuning.cpu.cmp.as_ref().map(|c| (c.before.secs, c.after.map(|a| a.secs))), Some((60.0, Some(60.0))));
    }

    /// The Processor tab's texts and where they are, as drawn `width` wide.
    fn placed(app: &mut App, data: &mut Shared, width: f32) -> Vec<(std::sync::Arc<egui::Galley>, egui::Rect)> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 4000.0))), ..Default::default() };
        for _ in 0..2 {
            ctx.run_ui(input(), |ui| super::super::tuning::show(app, ui, data)).textures_delta.clear();
        }
        let mut out = ctx.run_ui(input(), |ui| super::super::tuning::show(app, ui, data));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.clone(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.text().trim().is_empty()).collect()
    }

    /// A clock limit switched on or off on Windows, where that shows or hides its slider: the card with the switch stays.
    #[test]
    fn a_clock_limit_switched_on_doesnt_move_its_own_card() {
        let ctx = egui::Context::default();
        for width in [700.0, 1024.0, 1624.0] {
            let (mut app, mut data) = (App::build(&ctx, false, None), Shared::default());
            demo(&mut app, &mut data);
            data.tune_saved = Ok(Cfg::new());
            let cs = data.cpu.as_mut().unwrap();
            (cs.pl1_uw, cs.pl2_uw, cs.tdp_w, cs.open_top) = (None, None, None, true);
            cs.epps.clear();
            let mut drawn = |limit| {
                if let Some(d) = app.tuning.draft.as_mut() {
                    (d.cpu_p_max, d.cpu_e_max) = (limit, limit);
                }
                let texts = placed(&mut app, &mut data, width);
                let top = |title: &str| texts.iter().find(|t| t.0.text() == title).unwrap().1.top();
                (top("Clocks"), texts.len())
            };
            drawn(None);
            let (off, on) = (drawn(None), drawn(Some(3000)));
            assert!(on.1 > off.1, "the sliders show");
            assert_eq!(off.0, on.0, "{width}");
        }
    }

    /// No hole in a card: between its controls or at its foot, at every number of columns and in every state.
    #[test]
    fn the_cards_have_no_large_gaps_at_any_width() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // with a power-limit control, on Linux without one, and on Windows, which has none and no known top clocks
        for (state, compared, limited, control, windows) in [("compared", true, true, true, false), ("limited", false, true, true, false), ("stock", false, false, true, false), ("compared, stock power", true, false, true, false), ("no control", false, false, false, false), ("no control, compared", true, false, false, false), ("Windows", false, false, false, true), ("Windows, compared", true, false, false, true)] {
            for width in [700.0, 804.0, 834.0, 1024.0, 1204.0, 1404.0, 1624.0, 2264.0] {
                let (mut app, mut data) = (App::build(&ctx, false, None), Shared::default());
                demo(&mut app, &mut data);
                if !compared {
                    app.tuning.cpu = CpuUi::default();
                }
                if !limited {
                    data.tune_saved = Ok(Cfg::new());
                }
                let cs = data.cpu.as_mut().unwrap();
                if !control {
                    (cs.pl1_uw, cs.pl2_uw, cs.tdp_w) = (None, None, None);
                }
                if windows {
                    cs.open_top = true;
                    cs.epps.clear();
                }
                let texts = placed(&mut app, &mut data, width);
                let cards = crate::pages::tests::held(&ctx, &mut app, &mut data, super::super::tuning::show, width);
                for card in &cards {
                    let mut inside: Vec<egui::Rect> = texts.iter().map(|t| t.1).filter(|r| card.contains_rect(*r)).collect();
                    inside.sort_by(|a, b| a.top().total_cmp(&b.top()));
                    let mut y = card.top();
                    for r in inside {
                        assert!(r.top() - y < 60.0, "{state} at {width}: {} px of nothing above {r:?} in {card:?}", r.top() - y);
                        y = y.max(r.bottom());
                    }
                    assert!(card.bottom() - y < 125.0, "{state} at {width}: {} px of nothing at the foot of {card:?}", card.bottom() - y);
                }
                let at = |title: &str| cards.iter().find(|c| texts.iter().any(|t| t.0.text() == title && c.contains_rect(t.1))).unwrap().min;
                let (power, clocks, now) = (at("Power limits"), at("Clocks"), at("Right now"));
                assert!(power.x < 1.0 && (clocks.x < now.x || (clocks.x == now.x && clocks.y < now.y)), "{state} at {width}: the sliders aren't on the left");
                let table = cards.iter().find(|c| texts.iter().any(|t| t.0.text() == "Limits side by side" && c.contains_rect(t.1))).unwrap();
                let cut: Vec<&str> = texts.iter().filter(|t| t.0.elided && table.contains_rect(t.1)).map(|t| t.0.text()).collect();
                assert!(cut.is_empty(), "{state} at {width}: {cut:?}");
                assert!(texts.iter().any(|t| t.0.text().contains(if control { "25–300 W" } else { "0.8–5.1 GHz" })), "{state}: what can be set is said at {width}");
            }
        }
        assert_eq!((spread(12.0, 2), spread(100.0, 3)), ((6.0, 0.0), (10.0, 70.0)));
    }

    #[test]
    fn the_benchmarks_sentence_stays_beside_its_button() {
        let (mut app, mut data) = (App::build(&egui::Context::default(), false, None), Shared::default());
        demo(&mut app, &mut data);
        let texts = placed(&mut app, &mut data, 624.0);
        let of = |what: &str| texts.iter().find(|t| t.0.text().starts_with(what)).unwrap().1;
        assert!(of("A 60-second full load").left() > of("Benchmark this profile").right());
    }

    /// Another power plan, or a reinstall: the saved settings are in the editor unchanged, so the bar with Apply isn't
    /// there, and the text that says to apply again has a button of its own.
    #[test]
    fn a_saved_tune_thats_not_in_force_can_be_applied_again() {
        use egui_kittest::kittest::Queryable;
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        app.tuning.tab = 1;
        fn page(app: &mut App, ui: &mut Ui, data: &mut Shared, boost_now: bool, held: bool) {
            demo_data(data);
            data.helper = held.then(|| json!({"safe_start": true}));
            data.tune_saved = Ok(obj(json!({"cpu_turbo": false})));
            let cs = data.cpu.as_mut().unwrap();
            (cs.turbo, cs.open_top) = (Some(boost_now), true);
            super::super::tuning::show(app, ui, data);
            super::super::tuning::footer(app, ui, data);
        }
        let drawn = |app: &mut App, page: fn(&mut App, &mut Ui, &mut Shared)| {
            let texts = crate::pages::tests::texts(&ctx, app, page);
            ["Apply again", "Apply", &format!("{} {}", icon::WARNING, super::super::tuning::HOLD_ENDS)].map(|b| texts.iter().filter(|t| *t == b).count())
        };
        assert_eq!(drawn(&mut app, |app, ui, data| page(app, ui, data, true, false)), [1, 0, 0]);
        assert_eq!(drawn(&mut app, |app, ui, data| page(app, ui, data, true, true)), [1, 0, 1], "it's the whole tune, which ends a hold after a crash");
        assert!(app.tuning.draft == app.tuning.base && app.busy.is_none());
        assert_eq!(drawn(&mut app, |app, ui, data| page(app, ui, data, false, true)), [0, 0, 0], "it's in force");
        // with a change in the editor the bar has Apply, for all of it
        app.tuning.draft.as_mut().unwrap().cpu_epp = Some("power".into());
        assert_eq!(drawn(&mut app, |app, ui, data| page(app, ui, data, true, false)), [0, 1, 0]);
        // it's a click away, and not while Cinder is busy
        for (again, clicks) in [(Some(true), true), (Some(false), false)] {
            let mut h = egui_kittest::Harness::builder().with_size(vec2(900.0, 700.0)).with_accessibility_check(false).build_ui_state(
                move |ui, clicked: &mut bool| {
                    crate::theme::install(ui.ctx());
                    let mut data = Shared::default();
                    demo_data(&mut data);
                    data.tune_saved = Ok(obj(json!({"cpu_turbo": false})));
                    let cs = data.cpu.as_ref().unwrap();
                    *clicked |= limits_card(ui, &data, cs, &stock_of(&data, cs), false, again, 0.0);
                },
                false,
            );
            h.get_by_label("Apply again").click();
            h.run_steps(3);
            assert_eq!(*h.state(), clicks);
        }
    }

    /// A background service from 0.19 doesn't say what the processor's own settings are, and the tune is in force.
    #[test]
    fn the_tunes_own_values_arent_called_stock() {
        use egui_kittest::kittest::Queryable;
        fn fill(data: &mut Shared) {
            demo_data(data);
            data.helper = Some(json!({"errors": []}));
            data.tune_saved = Ok(obj(json!({"cpu_turbo": false, "cpu_pl1_w": 95})));
            let cs = data.cpu.as_mut().unwrap();
            (cs.turbo, cs.pl1_uw, cs.groups[0].range.1) = (Some(false), Some(95_000_000), 3500);
        }
        let mut data = Shared::default();
        fill(&mut data);
        let cs = data.cpu.clone().unwrap();
        let stock = stock_of(&data, &cs);
        assert_eq!((stock.turbo, stock.pl1_uw, stock.pl2_uw), (None, None, None));
        // Stock settings saved but not applied (the password prompt was canceled): the old tune is still in force
        let saved = std::mem::replace(&mut data.tune_saved, Ok(Cfg::new()));
        assert_eq!(stock_of(&data, &cs).pl1_uw, None);
        // no service, so nothing applied a tune: what's live is the firmware's
        let helper = data.helper.take();
        assert_eq!(stock_of(&data, &cs).pl1_uw, Some(95_000_000));
        (data.helper, data.tune_saved) = (helper, saved);
        // Windows shows what the power plan has
        assert_eq!(stock_of(&data, &CpuState { open_top: true, ..cs }).turbo, Some(false));
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            fill(data);
            tab(app, ui, data, &mut Tune::default());
        });
        let has = |what: &str| drawn.iter().any(|t| t.contains(what));
        assert!(has("The stock setting isn't known") && has("Up to 3500 MHz while boost is off") && !has("Stock: off") && !has("Stock 3500 MHz") && has("sustained not known, boost not known"), "{drawn:?}");
        // boost switched on and off again stays off: without the setting, the service would turn it on
        let mut h = egui_kittest::Harness::builder().with_size(vec2(600.0, 700.0)).with_accessibility_check(false).build_ui_state(
            move |ui, t: &mut Tune| {
                crate::theme::install(ui.ctx());
                let cs = data.cpu.as_ref().unwrap();
                clock_card(ui, t, cs, &stock_of(&data, cs), &data, 0.0);
            },
            Tune { cpu_turbo: Some(false), ..Default::default() },
        );
        for want in [true, false] {
            h.get_by_role_and_label(egui::accesskit::Role::Switch, "Turbo Boost").click();
            h.run_steps(3);
            assert_eq!(h.state().cpu_turbo, Some(want));
        }
    }

    /// A background service from 0.19 takes no limit under 25 W: applying again won't help, setting up will.
    #[test]
    fn a_limit_the_service_refused_leads_to_set_up_when_thats_needed() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        for setup_needed in [false, true] {
            app.setup_needed = setup_needed;
            let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
                demo_data(data);
                data.helper = Some(json!({"errors": ["CPU: cpu_pl1_w=10 rejected (allowed 25..300)"], "guard": false}));
                data.tune_saved = Ok(obj(json!({"cpu_pl1_w": 10, "cpu_pl2_w": 15})));
                tab(app, ui, data, &mut Tune::default());
            });
            let count = |what: &str| drawn.iter().filter(|t| t.contains(what)).count();
            assert_eq!((count("Not applied: cpu_pl1_w=10 rejected"), count("Not in force right now: sustained power limit (PL1), boost power limit (PL2)")), (1, 1), "{drawn:?}");
            assert_eq!(count("Click Set up… above, then apply again."), if setup_needed { 2 } else { 0 }, "{drawn:?}");
            // the tune guard is off here: nothing puts it back by itself, and nothing says so
            assert_eq!(count("guard"), 0, "{drawn:?}");
        }
    }

    #[test]
    fn power_that_only_needs_setup_isnt_called_missing() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        fn drawn(app: &mut App, page: fn(&mut App, &mut Ui, &mut Shared)) -> Vec<String> {
            crate::pages::tests::texts(&egui::Context::default(), app, page).into_iter().filter(|t| ["Temperature: ", "Power: ", "Temperature and power: "].iter().any(|s| t.starts_with(s))).collect()
        }
        let setup = format!("Power: {NEEDS_SETUP}");
        let one = drawn(&mut app, |_, ui, data| {
            (data.now.cpu_locked, data.now.v[m::CPU_TEMP]) = (true, 60.0);
            live_card(ui, data, None, true, false, 0.0);
        });
        assert_eq!(one, [setup.as_str()]);
        let both = drawn(&mut app, |_, ui, data| {
            data.now.cpu_locked = true;
            live_card(ui, data, None, true, false, 0.0);
        });
        assert!(both.len() == 2 && both[0].starts_with("Temperature: ") && both[1] == setup, "{both:?}");
        let none = drawn(&mut app, |_, ui, data| live_card(ui, data, None, false, false, 0.0));
        assert!(none.len() == 1 && none[0].starts_with("Temperature and power: "), "{none:?}");
        // set up, but stopped, or so new that it has measured nothing yet: setting it up isn't what's missing
        let stopped = drawn(&mut app, |_, ui, data| {
            data.now.cpu_locked = true;
            live_card(ui, data, None, false, false, 0.0);
        });
        assert_eq!(stopped[1], format!("Power: {NOT_RUNNING}"));
        let started = drawn(&mut app, |_, ui, data| {
            (data.now.cpu_locked, data.helper) = (true, Some(json!({"errors": []})));
            live_card(ui, data, None, false, false, 0.0);
        });
        assert!(started[1].ends_with("no figure for it yet."), "{started:?}");
        let mut data = Shared::default();
        data.info.cpu_name = "Intel Core i7".into();
        if !cfg!(windows) {
            assert_eq!([true, false].map(|setup_needed| no_registers(&data, setup_needed, Reading::CoreVoltage, false)), [NEEDS_SETUP, NOT_RUNNING]);
        }
        // Windows lists a processor without the reading with its reason: one that isn't listed has it, so a pass
        // without it (the hardware service missed a read) is no reading, and isn't explained as a PC that can't
        for reading in [Reading::LimitReasons, Reading::CoreVoltage] {
            assert_eq!(no_registers(&data, false, reading, true), NO_READING);
        }
        data.info.gaps = vec![(Reading::CoreVoltage, crate::health::Gap::Unsupported("The hardware service reads no core voltage from this processor.".into()))];
        assert_eq!(no_registers(&data, false, Reading::CoreVoltage, true), "The hardware service reads no core voltage from this processor.");
    }

    #[test]
    fn a_short_minute_before_is_told_in_seconds_whatever_the_update_rate() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        // `n` readings, `every` so many seconds
        fn card_after(data: &mut Shared, ui: &mut Ui, n: usize, every: f64) {
            data.hist = (0..n).map(|i| Frame { t: i as f64 * every, v: [50.0; m::N] }).collect();
            data.now.t = (n - 1) as f64 * every;
            let mut st = CpuUi::default();
            st.applying(&Cfg::new(), &obj(json!({"cpu_turbo": false})), &[]);
            st.applied(data, true);
            before_after_card(ui, &mut st, data, false, false, 0.0);
        }
        let mut said = |page: fn(&mut App, &mut Ui, &mut Shared)| crate::pages::tests::texts(&ctx, &mut app, page).into_iter().find(|t| t.starts_with("Only "));
        assert_eq!(said(|_, ui, data| card_after(data, ui, 29, 0.5)).as_deref(), Some("Only 14 seconds of readings from before the change."));
        assert_eq!(said(|_, ui, data| card_after(data, ui, 50, 0.5)).as_deref(), Some("Only 25 seconds of readings from before the change."));
        assert_eq!((said(|_, ui, data| card_after(data, ui, 30, 1.0)), said(|_, ui, data| card_after(data, ui, 30, 2.0))), (None, None));
    }

    /// Stock settings, while the limit is still in force: the slider shows what Apply sets, and stays where it's put.
    #[test]
    fn a_clock_limit_back_at_stock_shows_the_top_clock() {
        use egui_kittest::kittest::{NodeT, Queryable};
        let mut data = Shared::default();
        demo_data(&mut data); // P-cores limited to 4700 of 5100 MHz
        let mut h = egui_kittest::Harness::builder().with_size(vec2(600.0, 700.0)).with_accessibility_check(false).build_ui_state(
            move |ui, t: &mut Tune| {
                crate::theme::install(ui.ctx());
                let cs = data.cpu.as_ref().unwrap();
                clock_card(ui, t, cs, &stock_of(&data, cs), &data, 0.0);
            },
            Tune { cpu_p_max: Some(4700), ..Default::default() },
        );
        let shown = |h: &egui_kittest::Harness<Tune>| h.get_by(|n| n.role() == egui::accesskit::Role::Slider && n.label().as_deref() == Some("P-core max clock")).accesskit_node().numeric_value();
        assert_eq!(shown(&h), Some(4700.0));
        *h.state_mut() = h.state().stock_cpu();
        h.run_steps(2);
        assert_eq!((shown(&h), h.state()), (Some(5100.0), &Tune::default()));
    }

    /// Windows: what the tab is missing says why in the words found with the hardware, which name Settings' card;
    /// with the hardware service reading, the processor's limits are shown as the processor's own.
    #[test]
    fn the_tab_follows_windows_hardware_service() {
        use crate::sampler::{Core, Level, ZONE_LIMIT, file_zone};
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        // boost and clock ceilings from the power plan, no power limits to set; the service in made-up state `STATE`
        fn data_of<const STATE: usize>(app: &mut App, data: &mut Shared) {
            data.info.cpu_name = "Intel Core i5-13600K".into();
            data.cpu = Some(crate::powerplan::state_from([Some([2, 2]), Some([0, 0]), Some([4200, 4200])], &[1, 1, 1, 1, 0, 0]));
            data.now.cores = vec![Core { usage: 20.0, mhz: 4100.0, temp: f32::NAN, kind: 1, mv: f32::NAN }; 6];
            crate::pages::prefs::hw_demo(app, data, STATE);
        }
        fn page<const STATE: usize>(app: &mut App, ui: &mut Ui, data: &mut Shared) {
            data_of::<STATE>(app, data);
            tab(app, ui, data, &mut Tune::default());
        }
        let has = |drawn: &[String], what: &str| drawn.iter().any(|t| t.contains(what));
        // no PawnIO, then PawnIO without the service: each missing reading says so, and where to go
        for (drawn, want) in [(crate::pages::tests::texts(&ctx, &mut app, page::<0>), "Needs PawnIO, a signed driver you install yourself"), (crate::pages::tests::texts(&ctx, &mut app, page::<1>), "Needs Cinder's hardware service, which isn't set up")] {
            for note in ["Temperature and power: ", "What's holding the processor back: ", "Voltage: ", "Temperature for each core: ", "What they are set to: "] {
                assert!(drawn.iter().any(|t| t.starts_with(&format!("{note}{want}")) && t.contains("Settings → Hardware sensors")), "{note}{want}: {drawn:?}");
            }
            assert!(has(&drawn, "Set by the firmware") && !has(&drawn, "kernel driver") && !has(&drawn, "Sustained power (PL1)"), "{drawn:?}");
        }
        // the service reads: the limits as the processor holds them, the reasons as its own, the voltage as requested
        let drawn = crate::pages::tests::texts(&ctx, &mut app, page::<2>);
        for want in ["Sustained power (PL1)", "125 W", "Boost power (PL2)", "253 W", "Time window of the sustained limit", "56 s", "Locked", "Yes, until the PC restarts", "Cinder doesn't change it on Windows", "Power limit", "Voltage: the voltage each core requests from its regulator, not a measured one.", "1.215 V"] {
            assert!(has(&drawn, want), "{want}: {drawn:?}");
        }
        assert!(!has(&drawn, "Hardware sensors") && !has(&drawn, "Firmware thermal zone") && !has(&drawn, "What they are set to") && !has(&drawn, "switched off"), "{drawn:?}");
        // a limit the firmware configured and left switched off isn't shown as if it applied
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |_, ui, _| limits_read(ui, &Status { pl1_w: Some(125.0), pl2_w: Some(253.0), pl1_on: Some(true), pl2_on: Some(false), ..Default::default() }));
        assert!(has(&drawn, "253 W, switched off") && has(&drawn, "125 W") && !has(&drawn, "125 W, switched off"), "{drawn:?}");
        // a firmware thermal zone that limits is the PC's word, on a line of its own beside the processor's reasons
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data_of::<2>(app, data);
            file_zone(&mut data.now, (Throttle { can: why::THERMAL | why::CURRENT, now: why::THERMAL }, Some((Level::Info, ZONE_LIMIT))), true);
            tab(app, ui, data, &mut Tune::default());
        });
        assert!(has(&drawn, "Firmware thermal zone") && has(&drawn, "Limiting this PC: temperature") && has(&drawn, "Power limit") && !has(&drawn, ZONE_LIMIT), "{drawn:?}");
        // and where nothing reads the processor's own reasons, the zone isn't passed off as them
        let drawn = crate::pages::tests::texts(&ctx, &mut app, |app, ui, data| {
            data_of::<1>(app, data);
            file_zone(&mut data.now, (Throttle { can: why::THERMAL | why::CURRENT, now: why::THERMAL }, Some((Level::Info, ZONE_LIMIT))), false);
            tab(app, ui, data, &mut Tune::default());
        });
        assert!(has(&drawn, "Can't tell on this PC") && has(&drawn, "Limiting this PC: temperature") && has(&drawn, "What's holding the processor back: Needs Cinder's hardware service") && !has(&drawn, ZONE_LIMIT), "{drawn:?}");
    }

    /// Every card draws, in every state it has reasons for, without changing a tune it was only asked to show.
    #[test]
    fn processor_cards_draw_in_every_state() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut full = Shared::default();
        demo_data(&mut full);
        // Windows: boost and clock ceilings from the power plan, no power limits, no temperature, power or voltage
        let mut windows = Shared::default();
        windows.cpu = Some(crate::powerplan::state_from([Some([2, 2]), Some([0, 0]), Some([4200, 4200])], &[1, 1, 1, 1, 0, 0]));
        windows.now.cores = vec![crate::sampler::Core { usage: 20.0, mhz: 4100.0, temp: f32::NAN, kind: 1, mv: f32::NAN }; 6];
        windows.tune_saved = Ok(obj(json!({"cpu_p_max_mhz": 4200})));
        // AMD on Linux: boost only, no helper yet; and a processor with nothing at all, hostile numbers included
        let mut amd = Shared::default();
        amd.info.cpu_name = "AMD Ryzen 7".into();
        amd.cpu = Some(CpuState { turbo: Some(true), groups: vec![tune::CpuGroup { cpus: vec![0, 1], range: (400, 5000), base: None, max: Some(5000) }], ..Default::default() });
        amd.tune_saved = Err("tune settings are not valid JSON".into());
        let mut odd = Shared::default();
        odd.cpu = Some(CpuState { pl1_uw: Some(i64::MAX), pl2_uw: Some(-5), tdp_w: Some(i64::MAX), turbo: None, groups: vec![tune::CpuGroup { cpus: vec![], range: (0, 0), base: Some(i64::MIN), max: None }], ..Default::default() });
        odd.helper = Some(json!({"errors": ["CPU: boost is locked by the firmware (BIOS), so it wasn't changed", 7], "cpu_stock": "x"}));
        let bare = Shared::default();
        let saved = Tune::from_cfg(full.tune_saved.as_ref().unwrap());
        for (data, draft) in [(&full, saved.clone()), (&windows, Tune::default()), (&amd, Tune::default()), (&odd, Tune { cpu_pl1_w: Some(90), ..Default::default() }), (&bare, Tune::default())] {
            let mut t = draft.clone();
            let mut st = CpuUi::default();
            st.applying(&Cfg::new(), &obj(json!({"cpu_turbo": false})), &[]);
            st.applied(data, true);
            let mut presets = vec![Preset { name: "Daily".into(), cfg: saved.cpu_only() }];
            for setup_needed in [false, true] {
                ctx.run_ui(Default::default(), |ui| {
                    assert_eq!(profiles_card(ui, &mut presets, &mut t, 0.0), None);
                    live_card(ui, data, data.cpu.as_ref(), setup_needed, false, 0.0);
                    cores_card(ui, data, setup_needed, true);
                    if let Some(cs) = &data.cpu {
                        let stock = stock_of(data, cs);
                        power_card(ui, &mut t, cs, &stock, data, None, 0.0);
                        clock_card(ui, &mut t, cs, &stock, data, 0.0);
                        assert!(!limits_card(ui, data, cs, &stock, setup_needed, Some(true), 0.0));
                    }
                    before_after_card(ui, &mut st, data, setup_needed, false, 0.0);
                    before_after_card(ui, &mut CpuUi::default(), data, setup_needed, true, 0.0);
                    assert!(!compare_card(ui, &demo_records(), "Daily", None, false));
                    assert!(!compare_card(ui, &[], "Stock", Some("Cinder is busy."), true));
                })
                .textures_delta
                .clear();
            }
            assert_eq!(t, draft, "drawing changed the tune");
        }
        // the helper's record gives the stock top clock while boost is off and the live range has dropped to base
        let mut off = full.cpu.clone().unwrap();
        (off.turbo, off.groups[0].range.1) = (Some(false), 3500);
        assert_eq!((stock_of(&full, &off).tops, stock_of(&full, &off).turbo, stock_of(&Shared::default(), &off).tops), (vec![5100, 3900], Some(true), vec![]));
    }
}
