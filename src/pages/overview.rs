//! Overview: CPU and GPU first, then every temperature with its session max, memory and power, then cooling, the
//! drives and the network.

use super::cols;
use crate::app::{App, TuneStatus, tune_status};
use crate::net::{self, Adapter};
use crate::health::Gap;
use crate::sampler::{Level, Reading, Shared, m, why};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, Color32, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    app.setup_banner(ui, data.helper.is_some());
    tune_banner(app, ui, data);
    let f = app.settings.fahrenheit;

    let r = cols(ui, CHIPS, 2, 470.0);
    let locked = locked_power(data, app.setup_needed);
    card_at(ui, r[0], |ui| cpu_card(ui, data, locked, f));
    card_at(ui, r[1], |ui| gpu_card(ui, data, f));
    ui.add_space(GAP);
    let r = cols(ui, 262.0, 3, THIRD);
    card_at(ui, r[0], |ui| temps_card(ui, data, f));
    card_at(ui, r[1], |ui| memory_card(ui, data));
    card_at(ui, r[2], |ui| power_card(ui, data, locked));
    ui.add_space(GAP);
    app.net.refresh();
    let adapters = app.net.adapters.lock().unwrap().clone();
    if io_row(ui, data, &app.settings, net::main_adapter(&adapters), f).1 {
        // the drives themselves, whichever of the page's tabs was open last
        (app.page, app.drives_tab) = (crate::app::Page::Drives, 0);
    }
}

/// How tall the Processor and Graphics cards are: the graphics card's two clocks, each with its max, one above the other.
const CHIPS: f32 = 246.0;
/// The narrowest a card in a row of three gets before the row stacks.
const THIRD: f32 = 300.0;

// what the (i) beside a red temperature says
/// How the words begin for a processor at its limit on a PC that doesn't say whether it throttles: `why_title` goes by it.
const AT_LIMIT: &str = "The processor is at its temperature limit";
/// The same for a drive: that temperature is a warning, not the one it slows down at, which Cinder doesn't read.
const AT_WARNING: &str = "This drive reached its warning temperature";
const WHY_CPU: &str = "The processor reached its temperature limit and is lowering its clock speed to cool down. Common causes: a cooler that isn't seated well, a slow pump or fans, dried-out thermal paste, or a high power limit with little airflow. Some processors, like recent Ryzens, sit at their limit under heavy load by design.";
const WHY_GPU_HOTSPOT: &str = "The hottest spot on the graphics chip reached its limit, so the card is lowering its clocks. Usually that means dust in the heatsink, a fan curve that's too gentle, or worn thermal paste. A steeper fan curve in Tuning can help.";
const WHY_GPU_CHIP: &str = "The graphics chip reached its temperature limit, so the card is lowering its clocks. Check that its fans spin up, that the case gets fresh air, and that the heatsink isn't clogged with dust.";
const WHY_GPU_MEMORY: &str = "The graphics memory reached its temperature limit, so the card is slowing it down. More case airflow or a faster fan curve usually helps; on older cards the memory's thermal pads may need replacing.";
const WHY_GPU_VRM: &str = "The card's power circuitry (VRM) is too hot, so the card is lowering its clocks. That usually comes from poor airflow around the card or a raised power limit.";
const WHY_GPU_EMERGENCY: &str = "The graphics card hit its emergency temperature and is slowing down hard to protect itself. Close the game and check that the card's fans are spinning.";

/// Which GPU temperature its firmware is throttling on, from the limit the sampler decoded, and why.
fn gpu_hot_for(limit: &str, has_hotspot: bool) -> Option<(usize, &'static str)> {
    // NVIDIA and Intel report one temperature (kept as "edge")
    let main = if has_hotspot { m::GPU_HOT } else { m::GPU_EDGE };
    Some(match limit {
        "Thermal emergency" => (main, WHY_GPU_EMERGENCY),
        "Limited by hotspot temp" => (m::GPU_HOT, WHY_GPU_HOTSPOT),
        "Limited by edge temp" => (m::GPU_EDGE, WHY_GPU_CHIP),
        "Limited by temperature" | "Thermal slowdown" => (main, WHY_GPU_CHIP),
        "Limited by memory temp" => (m::GPU_MEMT, WHY_GPU_MEMORY),
        "Limited by VRM temp" => (main, WHY_GPU_VRM),
        _ => return None,
    })
}

/// What the (i) says for a processor reading at its limit where nothing reports whether it throttles: only that, and
/// that the limit is typical for its kind where it wasn't read from the processor.
fn at_limit(limit: f32, assumed: bool, f: bool) -> String {
    let limit = if assumed { format!(", about {} (typical for this kind of processor)", temp(limit, f)) } else { format!(" ({})", temp(limit, f)) };
    format!("{AT_LIMIT}{limit}. This PC doesn't report whether the processor is slowing down because of it, so Cinder can't tell. Some processors, like recent Ryzens, sit at their limit under heavy load by design.")
}

/// Why this temperature is red: its part says it's thermal throttling right now, or (the processor, where it can't
/// say) reads at its limit, which is worded as only that. None keeps the normal color.
fn hot(data: &Shared, idx: usize, f: bool) -> Option<String> {
    // the package reading; "hottest core" stays as it is so one cause doesn't paint two rows
    if idx == m::CPU_TEMP {
        let (info, thr) = (&data.info, data.now.cpu_thr);
        if data.now.cpu_hot {
            return Some(WHY_CPU.into());
        }
        return (thr.can & why::THERMAL == 0 && data.now.v[m::CPU_TEMP] >= info.cpu_limit_c - 0.5).then(|| at_limit(info.cpu_limit_c, info.cpu_limit_est, f));
    }
    if idx == m::CPU_HOT {
        return None;
    }
    let (_, limit) = data.now.gpu_limit?;
    gpu_hot_for(limit, data.now.v[m::GPU_HOT].is_finite()).filter(|(i, _)| *i == idx).map(|(_, why)| why.into())
}

pub fn disk_hot(d: &crate::sampler::Disk, t: f32, f: bool) -> Option<String> {
    d.warn_c.filter(|w| t >= *w).map(|w| {
        format!("{AT_WARNING} ({}) and may be slowing down to protect itself. NVMe drives often need a heatsink or some airflow, especially when they sit under the graphics card.", temp(w, f))
    })
}

/// The heading over what the (i) says: a reading at its limit that nothing reports as throttling isn't called that.
fn why_title(why: &str) -> &'static str {
    if why.starts_with(AT_LIMIT) {
        "At its temperature limit"
    } else if why.starts_with(AT_WARNING) {
        "At its warning temperature"
    } else {
        "Thermal throttling"
    }
}

/// The red (i) beside a temperature that has something to say, centered on `at`; hovering it explains.
pub fn why_icon(ui: &Ui, at: Pos2, align: Align2, id: impl std::hash::Hash + std::fmt::Debug, why: &str) {
    let r = ui.painter().text(at, align, icon::INFO, regular(15.0), pal().crit);
    let resp = ui.interact(r.expand(4.0), ui.scope_id().with(("why", id)), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, format!("{}. {why}", why_title(why))));
    resp.on_hover_ui(|ui| {
        ui.set_max_width(300.0);
        ui.label(RichText::new(why_title(why)).font(semibold(BODY)).color(pal().crit));
        ui.label(RichText::new(why).font(regular(BODY)).color(pal().text2));
    });
}

/// Windows: what the banner says about AMD settings that aren't in force. A value that was refused when the tune was
/// applied is never in force, and no sign of a crash. (Not that it is why: the driver may have crashed since.)
fn amd_drift(drift: &[&str], errors: &[&str]) -> String {
    let drift = drift.join(", ");
    if errors.is_empty() {
        return format!("AMD's driver changed the GPU's {drift}. That happens after a driver crash, or when AMD Software's Tuning page is used.");
    }
    // two are plenty for a banner; the log has them all
    let more = if errors.len() > 2 { format!("; and {} more", errors.len() - 2) } else { String::new() };
    format!("Not as you saved it: {drift}. When the tune was applied: {}{more}.", errors[..errors.len().min(2)].join("; ").trim_end_matches('.'))
}

/// Warn when the GPU isn't running the saved tune (e.g. the fans fell back to the BIOS curve),
/// or when clocks and voltage are held back after a crash.
fn tune_banner(app: &mut App, ui: &mut Ui, data: &Shared) {
    let now = ui.input(|i| i.time);
    let status = if app.busy.is_some() { TuneStatus::Unknown } else { tune_status(data) };
    if !matches!(status, TuneStatus::Drifted(_)) {
        app.tuning.drift_since = None;
    }
    let (title, body, action) = match status {
        TuneStatus::SafeStart => (
            "Clock and voltage changes held back",
            "After a crash they stay at stock, in case they caused it, until you apply them again. Fans and power limit are applied.".to_string(),
            "Apply full tune",
        ),
        TuneStatus::Drifted(d) => {
            // the root helper's guard fixes most reverts within seconds; only nag if it persists
            if now - *app.tuning.drift_since.get_or_insert(now) < 12.0 {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                return;
            }
            let body = if cfg!(windows) && data.nv.is_none() {
                // no guard on Windows: Cinder doesn't fight the driver, it says what happened. NVIDIA's own are on its tab
                let errors = data.helper.iter().flat_map(|h| h["errors"].as_array().into_iter().flatten()).filter_map(|e| e.as_str());
                amd_drift(&d, &errors.filter(|e| !e.starts_with("NVIDIA: ")).collect::<Vec<_>>())
            } else {
                format!("The GPU's {} no longer match what you saved.", d.join(", "))
            };
            ("Your GPU tune isn't active", body, "Re-apply now")
        }
        _ => return,
    };
    let ctx = ui.ctx().clone();
    egui::Frame::new()
        .fill(mix(pal().card, pal().warn, 0.10))
        .stroke(Stroke::new(1.0, pal().warn.gamma_multiply(0.45)))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).font(regular(22.0)).color(pal().warn));
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - button_w(ui, Some(icon::ARROW_CLOCKWISE), action) - 24.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).font(semibold(BODY)).color(pal().text));
                    ui.label(RichText::new(body).font(regular(BODY)).color(pal().text2));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, Some(icon::ARROW_CLOCKWISE), action, Kind::Primary).clicked() {
                        app.apply_tune(&ctx);
                    }
                });
            });
        });
    ui.add_space(GAP);
}

fn recent(data: &Shared, idx: usize, secs: f64) -> Vec<f32> {
    let now = data.now.t;
    let start = data.hist.partition_point(|f| f.t < now - secs);
    data.hist.range(start..).map(|f| f.v[idx]).collect()
}

/// Why the processor's power is missing where only the background service may read it: under the figure, and beside the
/// Power card's title. (One that just started has no figure yet: that's no reason.)
pub(super) fn locked_power(data: &Shared, setup_needed: bool) -> Option<[&'static str; 2]> {
    match (data.now.cpu_locked, setup_needed, data.helper.is_none()) {
        (true, true, _) => Some(["Needs setup", "CPU power needs setup"]),
        (true, false, true) => Some(["Service stopped", "CPU power: service not running"]),
        _ => in_settings(data, Reading::CpuPower, m::CPU_W).then_some([SEE_SETTINGS, "CPU power: see Settings"]),
    }
}

/// Under a figure this PC could have and doesn't: where the way to it is.
const SEE_SETTINGS: &str = "See Settings";

/// A reading that is missing for want of a part that Settings sets up, or because that part failed (Windows'
/// hardware service: its card there says which, and what to do). Not one this PC simply doesn't have, and not one
/// that has a figure (`metric`) now: the service's readings arrive a moment before the hardware is found again.
fn in_settings(data: &Shared, reading: Reading, metric: usize) -> bool {
    !data.now.v[metric].is_finite() && matches!(data.info.gap(reading), Gap::Restricted(_) | Gap::Failed(_))
}

/// Beside the Power card's title: what's missing from it, and why if that's known (`locked`). An APU's one figure
/// ("Processor") covers its processor too.
fn power_note(parts: &[&str], locked: Option<[&'static str; 2]>) -> &'static str {
    match (parts.iter().any(|n| matches!(*n, "CPU" | "Processor")), locked) {
        (true, _) => "",
        (false, Some([_, why])) => why,
        (false, None) if parts.is_empty() => "No power readings on this PC",
        (false, None) => "CPU power not available",
    }
}

fn power_card(ui: &mut Ui, data: &Shared, locked: Option<[&'static str; 2]>) {
    let names: Vec<&str> = data.now.power_parts.iter().map(|(n, _)| n.as_str()).collect();
    // (the first readings have no power yet)
    let detail = if names.is_empty() && data.hist.len() <= 3 { "" } else { power_note(&names, locked) };
    card_title(ui, icon::LIGHTNING, "Power", detail);
    if names.is_empty() && data.hist.len() > 3 {
        return; // the title says why; an empty bar and chart add nothing
    }
    let rect = ui.max_rect();
    let p = ui.painter();
    let fr = figure(p, pos2(rect.left(), rect.top() + 34.0), &num(data.now.v[m::TOTAL_W], 0), "W", HERO, pal().text);
    let st = &data.stats[m::TOTAL_W];
    p.text(pos2(rect.right(), fr.bottom() - 6.0), Align2::RIGHT_BOTTOM, bare(&format!("Avg {} W · max {} W", num(st.avg(), 0), num(st.max, 0))), regular(SMALL), pal().text3);

    // what the total is made of; anything past CPU and GPU is gray, it's "the rest"
    let color = |n: &str| match n {
        "CPU" => pal().cpu,
        "GPU" => gpu_color(),
        _ => pal().text3,
    };
    let parts: Vec<(f32, Color32)> = data.now.power_parts.iter().map(|(n, w)| (*w, color(n))).collect();
    let bar = Rect::from_min_size(pos2(rect.left(), fr.bottom() + 8.0), vec2(rect.width(), 6.0));
    segbar(p, bar, &parts);
    let (mut x, y) = (rect.left(), bar.bottom() + 16.0);
    for (name, w) in &data.now.power_parts {
        dot(p, pos2(x + 4.0, y), color(name));
        let nr = p.text(pos2(x + 13.0, y), Align2::LEFT_CENTER, name, regular(SMALL), pal().text2);
        let vr = p.text(pos2(nr.right() + 5.0, y), Align2::LEFT_CENTER, format!("{} W", num(*w, 0)), medium(SMALL), pal().text);
        x = vr.right() + 14.0;
    }

    // the last three minutes, scaled to the next 100 W
    let spark = Rect::from_min_max(pos2(rect.left(), y + 22.0), pos2(rect.right(), rect.bottom() - 18.0));
    let vals = recent(data, m::TOTAL_W, 180.0);
    let peak = vals.iter().copied().filter(|x| x.is_finite()).fold(0.0, f32::max);
    p.hline(spark.x_range(), spark.bottom() - 0.5, Stroke::new(1.0, pal().grid));
    // Total power's color on the Performance page
    sparkline(p, spark.shrink2(vec2(0.0, 1.0)), &vals, gpu_partner(), 0.0, ((peak / 100.0).ceil() * 100.0).max(100.0));
    p.text(pos2(rect.left(), rect.bottom()), Align2::LEFT_BOTTOM, "Last 3 minutes", regular(SMALL), pal().text3);
}

/// Four labeled figures in a row; a temperature with something to say (its `why` set) turns red with an (i).
fn grid4(ui: &Ui, rect: Rect, y: f32, cells: [(&str, String, &str, String, Option<&str>); 4]) {
    let w = rect.width() / 4.0;
    for (i, (label, value, unit, sub, why)) in cells.into_iter().enumerate() {
        let color = if why.is_some() { pal().crit } else { pal().text };
        let fr = metric(ui.painter(), pos2(rect.left() + i as f32 * w, y), label, &value, unit, &sub, FIGURE, color);
        if let Some(why) = why {
            why_icon(ui, pos2(fr.right() + 6.0, fr.center().y), Align2::LEFT_CENTER, label, why);
        }
    }
}

/// How wide each of `n` load bars and the gap after it are, for bars that fill `width`: with many threads the gaps
/// shrink too, or they would leave the bars no room.
fn load_bars(width: f32, n: usize) -> (f32, f32) {
    let gap = (width / n as f32 * 0.25).min(3.0);
    ((width - gap * (n as f32 - 1.0)) / n as f32, gap)
}

fn cpu_card(ui: &mut Ui, data: &Shared, locked: Option<[&'static str; 2]>, f: bool) {
    let s = &data.now;
    let v = &s.v;
    card_title(ui, icon::CPU, "Processor", &data.info.cpu_name);
    let rect = ui.max_rect();
    let busiest = s.cores.iter().map(|c| c.usage).fold(f32::NAN, f32::max);
    let (ck, cu) = clock(v[m::CPU_MHZ]);
    let max = |i: usize| data.stats[i].max;
    let power_sub = locked.map_or_else(|| format!("Max {} W", num(max(m::CPU_W), 0)), |[why, _]| why.into());
    let temp_sub = if in_settings(data, Reading::CpuTemp, m::CPU_TEMP) { SEE_SETTINGS.into() } else { format!("Max {}", temp(max(m::CPU_TEMP), f)) };
    grid4(ui, rect, rect.top() + 40.0, [
        ("Temperature", num(temp_val(v[m::CPU_TEMP], f), 0), temp_unit(f), temp_sub, hot(data, m::CPU_TEMP, f).as_deref()),
        ("Usage", num(v[m::CPU_USE], 0), "%", format!("Top thread {}%", num(busiest, 0)), None),
        ("Power", num(v[m::CPU_W], 0), "W", power_sub, None),
        ("Clock", ck, cu, format!("Fastest {}", clock_text(v[m::CPU_MHZ_MAX])), None),
    ]);
    let p = ui.painter();

    // per-thread load, grouped P-cores then E-cores
    let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 82.0), pos2(rect.right(), rect.bottom() - 20.0));
    let n = s.cores.len();
    if n == 0 {
        return;
    }
    let hybrid = s.cores.iter().any(|c| c.kind == 2);
    let group_gap = if hybrid { 14.0 } else { 0.0 };
    let (bw, gap) = load_bars(strip.width() - group_gap, n);
    let mut x = strip.left();
    let mut e_start = None;
    for (i, c) in s.cores.iter().enumerate() {
        if hybrid && c.kind == 2 && e_start.is_none() {
            x += group_gap;
            e_start = Some(x);
        }
        let bar = Rect::from_min_size(pos2(x, strip.top()), vec2(bw, strip.height()));
        p.rect_filled(bar, 3, pal().cpu.gamma_multiply(0.16));
        let u = if c.usage.is_finite() { c.usage.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        if u > 0.005 {
            let h = (bar.height() * u).max(3.0);
            p.rect_filled(Rect::from_min_max(pos2(bar.left(), bar.bottom() - h), bar.max), 3, pal().cpu);
        }
        x += bw + if i + 1 < n { gap } else { 0.0 };
    }
    let ly = rect.bottom() - 6.0;
    if hybrid {
        p.text(pos2(strip.left(), ly), Align2::LEFT_CENTER, "P-cores", regular(SMALL), pal().text3);
        if let Some(ex) = e_start {
            p.text(pos2(ex, ly), Align2::LEFT_CENTER, "E-cores", regular(SMALL), pal().text3);
        }
    } else {
        p.text(pos2(strip.left(), ly), Align2::LEFT_CENTER, format!("{} threads", s.threads()), regular(SMALL), pal().text3);
    }
}

/// The color of a GPU limit chip: power and current limits are routine and stay neutral; temperature limits
/// are thermal throttling, red like the reading that causes them.
fn level_color(l: Level) -> Color32 {
    match l {
        Level::Info => pal().text3,
        Level::Warn | Level::Crit => pal().crit,
    }
}

fn gpu_card(ui: &mut Ui, data: &Shared, f: bool) {
    let s = &data.now;
    let v = &s.v;
    let chip = s.gpu_limit.map(|(level, text)| (text, level_color(level))).or(s.gpu_asleep.then(|| ("Asleep", pal().text3)));
    let reserve = chip.map_or(0.0, |(text, _)| chip_width(ui.painter(), text) + 12.0);
    let ty = card_title_beside(ui, icon::GRAPHICS_CARD, "Graphics", &data.info.gpu_name, reserve);
    let rect = ui.max_rect();
    if data.info.gpu_key.is_empty() {
        ui.painter().text(pos2(rect.left(), rect.top() + 48.0), Align2::LEFT_TOP, "Cinder couldn't find a graphics card it can read on this PC.", regular(BODY), pal().text2);
        return;
    }
    if let Some((text, color)) = chip {
        chip_at(ui.painter(), pos2(rect.right(), ty), text, color);
    }
    let max = |i: usize| data.stats[i].max;
    // NVIDIA and Intel report one temperature, no hotspot
    let ti = if v[m::GPU_HOT].is_finite() || !v[m::GPU_EDGE].is_finite() { m::GPU_HOT } else { m::GPU_EDGE };
    grid4(ui, rect, rect.top() + 40.0, [
        (if ti == m::GPU_HOT { "Hotspot" } else { "Temperature" }, num(temp_val(v[ti], f), 0), temp_unit(f), format!("Max {}", temp(max(ti), f)), hot(data, ti, f).as_deref()),
        // NVIDIA and Intel don't report the memory bus
        ("Usage", num(v[m::GPU_USE], 0), "%", if v[m::GPU_MEM_BUSY].is_finite() { format!("Memory bus {}%", num(v[m::GPU_MEM_BUSY], 0)) } else { String::new() }, None),
        // Windows gives no limit in watts for AMD and Intel cards
        ("Power", num(v[m::GPU_W], 0), "W", if !data.stats[m::GPU_W].max.is_finite() && v[ti].is_finite() { "Not reported".into() } else if s.gpu_cap_w.is_finite() { format!("Max {} of {} W", num(max(m::GPU_W), 0), num(s.gpu_cap_w, 0)) } else { format!("Max {} W", num(max(m::GPU_W), 0)) }, None),
        // always in whole MHz, never GHz: small steps matter when tuning
        ("Core clock", num(v[m::GPU_SCLK], 0), "MHz", format!("Max {} MHz", num(max(m::GPU_SCLK), 0)), None),
    ]);
    // the VRAM clock is as big as the core clock right above it; a card that doesn't report it (some integrated ones) has none
    let p = ui.painter();
    let y = rect.bottom() - 74.0;
    let w = rect.width() / 4.0;
    if v[m::GPU_MCLK].is_finite() {
        // five digits (NVIDIA counts 10,000 MHz and more) are a little smaller where the column is too narrow for them
        let size = if v[m::GPU_MCLK] >= 9999.5 && w < 125.0 { 22.0 } else { FIGURE };
        metric(p, pos2(rect.left() + 3.0 * w, y), "VRAM clock", &num(v[m::GPU_MCLK], 0), "MHz", &format!("Max {} MHz", num(max(m::GPU_MCLK), 0)), size, pal().text);
    }
    // VRAM spans two columns for a longer meter; memory temperature lives under Temperatures, the fan under Cooling
    let mv = v[m::GPU_MV];
    let cells: [(f32, f32, &str, String, f32); 2] = [
        (0.0, 2.0, "VRAM", format!("{} of {}", num(v[m::VRAM], 1), vram_gb(data.info.vram_total_gb)), v[m::VRAM] / data.info.vram_total_gb),
        (2.0, 1.0, "Core voltage", if mv.is_finite() { format!("{} V", num(mv / 1000.0, 3)) } else { "—".into() }, f32::NAN),
    ];
    // NVIDIA and Intel report no voltage
    for (col, span, label, value, frac) in cells.into_iter().filter(|c| !c.3.starts_with('—')) {
        let x = rect.left() + col * w;
        p.text(pos2(x, y), Align2::LEFT_TOP, label, regular(SMALL), pal().text3);
        p.text(pos2(x, y + 18.0), Align2::LEFT_TOP, value, medium(BODY), pal().text);
        if frac.is_finite() {
            meter(p, Rect::from_min_size(pos2(x, y + 44.0), vec2(w * span - GAP, 6.0)), frac, gpu_color());
        }
    }
}

/// System memory and swap now, with the last three minutes of memory use (laid out like the power card).
fn memory_card(ui: &mut Ui, data: &Shared) {
    let s = &data.now;
    card_title(ui, icon::MEMORY, "Memory", "");
    let rect = ui.max_rect();
    let p = ui.painter();
    let used = s.v[m::RAM];
    let fr = figure(p, pos2(rect.left(), rect.top() + 34.0), &num(used, 1), "GB", HERO, pal().text);
    let of = format!("{}% of {} GB", num(used / s.ram_total_gb * 100.0, 0), num(installed_gb(s.ram_total_gb), 0));
    p.text(pos2(rect.right(), fr.bottom() - 6.0), Align2::RIGHT_BOTTOM, of, regular(SMALL), pal().text3);
    // System RAM's color on the Performance page, where it shares a chart with VRAM
    let color = gpu_partner();
    let bar = Rect::from_min_size(pos2(rect.left(), fr.bottom() + 8.0), vec2(rect.width(), 6.0));
    meter(p, bar, used / s.ram_total_gb, color);
    let y = bar.bottom() + 16.0;
    let swap = if s.swap_total_gb > 0.01 { format!("{} of {} GB", num(s.swap_used_gb, 1), num(s.swap_total_gb, 0)) } else { "Off".into() };
    let nr = p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, "Swap", regular(SMALL), pal().text2);
    p.text(pos2(nr.right() + 5.0, y), Align2::LEFT_CENTER, swap, medium(SMALL), pal().text);
    let spark = Rect::from_min_max(pos2(rect.left(), y + 22.0), pos2(rect.right(), rect.bottom() - 18.0));
    p.hline(spark.x_range(), spark.bottom() - 0.5, Stroke::new(1.0, pal().grid));
    sparkline(p, spark.shrink2(vec2(0.0, 1.0)), &recent(data, m::RAM, 180.0), color, 0.0, s.ram_total_gb);
    p.text(pos2(rect.left(), rect.bottom()), Align2::LEFT_BOTTOM, "Last 3 minutes", regular(SMALL), pal().text3);
}

/// A name and the reading drawn after it ("Fan 1" + ": 858 RPM"); only the name is cut short when space runs out.
type Part = (String, String);
const COL_GAP: f32 = 16.0;
/// Where a card's rows start below its title, and their pitch.
const TOP: f32 = 34.0;
const ROW: f32 = 22.0;
/// A drive takes two lines: its name and temperature, then its read and write rates.
const DRIVE_ROW: f32 = 46.0;

/// Cooling, Disk and Network: three cards on the grid of the row above, all as tall as the tallest needs. True when
/// the Disk card's "All drives" was clicked.
fn io_row(ui: &mut Ui, data: &Shared, names: &crate::settings::Settings, adapter: Option<&Adapter>, f: bool) -> (Vec<Rect>, bool) {
    let (fans, widest) = fan_parts(data, names);
    // the width cols() gives each card
    let avail = ui.available_width();
    let inner = (if avail >= 3.0 * THIRD { (avail - 2.0 * GAP) / 3.0 } else { avail }) - 2.0 * PAD;
    let (col, n) = fan_grid(ui.painter(), &fans, &widest, inner);
    let need = (fans.len().div_ceil(n) as f32 * ROW).max(data.info.disks.len() as f32 * DRIVE_ROW).max(3.0 * ROW);
    let r = cols(ui, 2.0 * PAD + TOP + need, 3, THIRD);
    card_at(ui, r[0], |ui| cooling_card(ui, data, &fans, col, n));
    let all = card_at(ui, r[1], |ui| disk_card(ui, data, f));
    card_at(ui, r[2], |ui| network_card(ui, data, adapter));
    (r, all)
}

/// The fans' parts, and the widest each gets in normal use: parts sit in columns sized to those, so nothing shifts
/// or rewraps as fans speed up.
fn fan_parts(data: &Shared, names: &crate::settings::Settings) -> (Vec<Part>, Vec<String>) {
    let v = &data.now.v;
    // (name, RPM, the custom curve's duty when Cinder drives that fan)
    let custom = data.fans().and_then(|h| h["fans"].as_object());
    let mut fans: Vec<(String, f32, Option<i64>)> = Vec::new();
    if v[m::GPU_FAN].is_finite() || v[m::GPU_FAN_PCT].is_finite() {
        fans.push(("GPU fan".into(), v[m::GPU_FAN], v[m::GPU_FAN_PCT].is_finite().then(|| v[m::GPU_FAN_PCT].round() as i64)));
    }
    for &n in &data.info.fan_headers {
        if super::has_fan(data, n) {
            fans.push((names.fan_name(n), v[m::FAN1 + n as usize - 1], custom.and_then(|c| c.get(&n.to_string())).and_then(|p| p.as_i64())));
        }
    }
    // NVIDIA's driver gives its fan's percentage only
    let fan = |name: &str, rpm: Option<String>, pct: Option<String>| {
        (name.to_string(), match (rpm, pct) {
            (Some(r), Some(p)) => format!(": {r} RPM ({p}%)"),
            (Some(r), None) => format!(": {r} RPM"),
            (None, p) => format!(": {}%", p.unwrap_or_default()),
        })
    };
    // six fit; past that, five and a pointer to the rest
    let more = (fans.len() > 6).then(|| (format!("{} more on the Sensors page", fans.len() - 5), String::new()));
    fans.truncate(if more.is_some() { 5 } else { 6 });
    let mut now: Vec<Part> = fans.iter().map(|(n, r, p)| fan(n, r.is_finite().then(|| num(*r, 0)), p.map(|p| p.to_string()))).chain(more.clone()).collect();
    // '0' is Geist's widest digit, and a duty can reach 100
    let widest: Vec<String> = fans.iter().map(|(n, r, p)| fan(n, r.is_finite().then(|| "0,000".into()), p.map(|_| "100".into()))).chain(more).map(|(a, b)| a + &b).collect();
    if now.is_empty() {
        now.push((super::no_fans(data).into(), String::new()));
    }
    (now, widest)
}

/// The fans' column width, and how many columns fit in `width`.
fn fan_grid(p: &egui::Painter, parts: &[Part], widest: &[String], width: f32) -> (f32, usize) {
    let w = |s: String| galley(p, s, medium(BODY), pal().text).size().x;
    let col = parts.iter().map(|(a, b)| format!("{a}{b}")).chain(widest.iter().cloned()).map(w).fold(0.0, f32::max) + COL_GAP;
    // the last column needs no gap after it
    (col, (((width + COL_GAP) / col) as usize).clamp(1, parts.len().max(1)))
}

fn cooling_card(ui: &mut Ui, data: &Shared, fans: &[Part], col: f32, n: usize) {
    let panic = data.fans().is_some_and(|h| h["fan_panic"].as_bool() == Some(true) && h["fans"].as_object().is_some_and(|c| !c.is_empty()));
    let chip = "Fans at 100%";
    let reserve = if panic { chip_width(ui.painter(), chip) + 12.0 } else { 0.0 };
    let ty = card_title_beside(ui, icon::FAN, "Cooling", "", reserve);
    let rect = ui.max_rect();
    let p = ui.painter();
    if panic {
        chip_at(p, pos2(rect.right(), ty), chip, pal().warn);
    }
    for (k, part) in fans.iter().enumerate() {
        let at = pos2(rect.left() + (k % n) as f32 * col, rect.top() + TOP + ((k / n) as f32 + 0.5) * ROW);
        let (name, reading) = part_galleys(p, part, rect.right() - at.x);
        p.galley(pos2(at.x, at.y - name.size().y / 2.0), name.clone(), pal().text);
        p.galley(pos2(at.x + name.size().x, at.y - reading.size().y / 2.0), reading, pal().text);
    }
}

/// "Read" and its value at (x, y); returns where the value ends.
fn pair(p: &egui::Painter, x: f32, y: f32, label: &str, value: &str) -> f32 {
    let lr = p.text(pos2(x, y), Align2::LEFT_CENTER, label, regular(BODY), pal().text2);
    p.text(pos2(lr.right() + 5.0, y), Align2::LEFT_CENTER, value, medium(BODY), pal().text).right()
}

/// `text` on one line from `x`, ending in "…" if it would pass `right`.
fn clipped(p: &egui::Painter, x: f32, y: f32, right: f32, text: &str, font: egui::FontId, color: Color32) {
    cell(p, x, right - x, y, text, font, color);
}

/// Every drive: its temperature (red past the drive's own warning point) and what it's reading and writing now, with
/// a link to the Drives page; true when that was clicked.
fn disk_card(ui: &mut Ui, data: &Shared, f: bool) -> bool {
    let (disks, v) = (&data.info.disks, &data.now.v);
    let total = if disks.len() > 1 { format!("Total {} read · {} write", rate(v[m::DISK_R]), rate(v[m::DISK_W])) } else { String::new() };
    let link = galley(ui.painter(), "All drives", medium(SMALL), pal().text).size();
    let ty = card_title_beside(ui, icon::HARD_DRIVES, "Disk", &total, link.x + 12.0);
    let rect = ui.max_rect();
    let all = ui.put(egui::Rect::from_min_size(pos2(rect.right() - link.x, ty - link.y / 2.0), link), egui::Link::new(RichText::new("All drives").font(medium(SMALL))));
    let all = all.on_hover_text("Every drive's partitions and details, and formatting").clicked();
    let p = ui.painter();
    if disks.is_empty() {
        p.text(pos2(rect.left(), rect.top() + TOP + ROW / 2.0), Align2::LEFT_CENTER, "No drives found", regular(BODY), pal().text3);
        return all;
    }
    for (i, d) in disks.iter().enumerate() {
        let top = rect.top() + TOP + i as f32 * DRIVE_ROW;
        if i > 0 {
            p.hline(rect.x_range(), top - 0.5, Stroke::new(1.0, pal().grid));
        }
        let (y, t) = (top + 11.0, data.now.disk_temps.get(i).copied().unwrap_or(f32::NAN));
        let why = disk_hot(d, t, f);
        let tr = p.text(pos2(rect.right(), y), Align2::RIGHT_CENTER, temp(t, f), medium(BODY), if why.is_some() { pal().crit } else { pal().text });
        let mut right = tr.left() - 12.0;
        if let Some(why) = &why {
            why_icon(ui, pos2(tr.left() - 6.0, y), Align2::RIGHT_CENTER, ("drive", i), why);
            right -= 21.0;
        }
        clipped(p, rect.left(), y, right, if d.model.is_empty() { &d.name } else { &d.model }, regular(BODY), pal().text);
        let [r, w] = data.now.disk_io.get(i).copied().unwrap_or([f32::NAN; 2]);
        let x = pair(p, rect.left(), top + 32.0, "Read", &rate(r));
        pair(p, x + 16.0, top + 32.0, "Write", &rate(w));
    }
    all
}

/// The main adapter (Wi-Fi or Ethernet, its link speed and hardware) and the traffic of all of them.
fn network_card(ui: &mut Ui, data: &Shared, a: Option<&Adapter>) {
    card_title(ui, icon::GLOBE, "Network", "");
    let rect = ui.max_rect();
    let p = ui.painter();
    let y = rect.top() + TOP + ROW / 2.0;
    match a {
        Some(a) => {
            let (ic, kind) = if a.wifi { (icon::WIFI_HIGH, "Wi-Fi") } else { (icon::PLUGS_CONNECTED, "Ethernet") };
            let link = match a.link_mbps {
                _ if !a.up => " · Not connected".to_string(),
                Some(s) => format!(" · {}", net::link_speed(s)),
                None => String::new(),
            };
            let ir = p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, ic, regular(16.0), pal().text2);
            clipped(p, ir.right() + 8.0, y, rect.right(), &format!("{kind}{link}"), medium(BODY), pal().text);
            clipped(p, rect.left(), y + ROW, rect.right(), &a.model, regular(BODY), pal().text2);
        }
        None => _ = p.text(pos2(rect.left(), y), Align2::LEFT_CENTER, "No network adapter found", regular(BODY), pal().text3),
    }
    let x = pair(p, rect.left(), y + 2.0 * ROW, "Down", &rate(data.now.v[m::NET_RX]));
    pair(p, x + 16.0, y + 2.0 * ROW, "Up", &rate(data.now.v[m::NET_TX]));
}

/// A part's name, cut short with "…" when it and the reading after it would overflow `room`, and the reading.
fn part_galleys(p: &egui::Painter, (name, reading): &Part, room: f32) -> (std::sync::Arc<egui::Galley>, std::sync::Arc<egui::Galley>) {
    let rg = galley(p, reading.as_str(), medium(BODY), pal().text);
    let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), medium(BODY), pal().text);
    job.wrap = egui::text::TextWrapping::truncate_at_width((room - rg.size().x).max(0.0));
    (p.layout_job(job), rg)
}

/// The processor's and graphics card's temperatures, now and their hottest this session ("Reset peaks" starts
/// over). The drives' are on the Disk card.
fn temps_card(ui: &mut Ui, data: &Shared, f: bool) {
    let ty = card_title(ui, icon::THERMOMETER, "Temperatures", "");
    let rect = ui.max_rect();
    let p = ui.painter();
    let (now_x, max_x) = (rect.right() - 68.0, rect.right());
    let (v, st) = (&data.now.v, &data.stats);
    let mut rows: Vec<(String, f32, f32, Option<String>)> = [
        ("CPU", m::CPU_TEMP),
        (if data.info.cpu_dies { "CPU hottest die" } else { "CPU hottest core" }, m::CPU_HOT),
        ("GPU hotspot", m::GPU_HOT),
        // NVIDIA and Intel report one GPU temperature; "edge" only means something next to a hotspot
        (if v[m::GPU_HOT].is_finite() || st[m::GPU_HOT].max.is_finite() { "GPU edge" } else { "GPU" }, m::GPU_EDGE),
        ("GPU memory", m::GPU_MEMT),
    ]
    .into_iter()
    .map(|(n, i)| (n.to_string(), v[i], st[i].max, hot(data, i, f)))
    .collect();
    rows.retain(|r| r.1.is_finite());
    // as many rows as stay readable
    rows.truncate((((rect.height() - 34.0) / 20.0) as usize).max(1));
    if rows.is_empty() {
        p.text(pos2(rect.left(), rect.top() + 48.0), Align2::LEFT_TOP, "No temperature sensors found", regular(BODY), pal().text3);
        return;
    }
    p.text(pos2(now_x, ty), Align2::RIGHT_CENTER, "Now", regular(SMALL), pal().text3);
    p.text(pos2(max_x, ty), Align2::RIGHT_CENTER, "Max", regular(SMALL), pal().text3);
    let row_h = ((rect.height() - 34.0) / rows.len().max(1) as f32).min(30.0);
    for (i, (name, now, max, why)) in rows.iter().enumerate() {
        let y = rect.top() + 34.0 + row_h * (i as f32 + 0.5);
        if i > 0 {
            p.hline(rect.x_range(), y - row_h / 2.0, Stroke::new(1.0, pal().grid));
        }
        let clip = Rect::from_min_max(pos2(rect.left(), y - row_h / 2.0), pos2(now_x - 76.0, y + row_h / 2.0));
        p.with_clip_rect(clip).text(pos2(rect.left(), y), Align2::LEFT_CENTER, name, regular(BODY), pal().text2);
        let vr = p.text(pos2(now_x, y), Align2::RIGHT_CENTER, temp(*now, f), medium(BODY), if why.is_some() { pal().crit } else { pal().text });
        p.text(pos2(max_x, y), Align2::RIGHT_CENTER, temp(*max, f), medium(BODY), pal().text2);
        if let Some(why) = why {
            why_icon(ui, pos2(vr.left() - 6.0, y), Align2::RIGHT_CENTER, i, why);
        }
    }
}

/// An estimate of the size printed on the box: the total is a little under it (firmware and kernel reservations). Too
/// low where much is set aside for integrated graphics, which the total leaves out.
pub fn installed_gb(total: f32) -> f32 {
    let step = if total < 16.0 { 2.0 } else { 8.0 };
    (total / step).ceil() * step
}

/// A graphics card's memory: integrated graphics can have as little as 128 MB, which mustn't read as 0 GB.
pub fn vram_gb(total: f32) -> String {
    format!("{} GB", num(total, if total < 2.0 { 1 } else { 0 }))
}

#[test]
fn fan_columns_fit_the_card() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut out = ctx.run_pass(Default::default(), |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background());
        let fans: Vec<Part> = (1..=5).map(|i| (format!("Fan {i}"), ": 1,234 RPM".to_string())).collect();
        let widest: Vec<String> = fans.iter().map(|(a, b)| format!("{a}{b}")).collect();
        assert_eq!(fan_grid(&p, &fans, &widest, 2400.0).1, 5);
        assert_eq!(fan_grid(&p, &fans, &widest, 50.0).1, 1);
        // as many columns as fit, and no more
        for w in [290.0, 584.0] {
            let (col, n) = fan_grid(&p, &fans, &widest, w);
            assert!(n as f32 * col - COL_GAP <= w && (n == fans.len() || (n + 1) as f32 * col - COL_GAP > w), "{n} columns of {col} in {w}");
        }
    });
    out.textures_delta.clear(); // nothing draws them here
}

#[test]
fn io_cards_fit_their_content() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut data = Shared::default();
    let disk = |model: &str| crate::sampler::Disk { name: "nvme0n1".into(), model: model.into(), size_gb: 2000.0, warn_c: Some(80.0), kind: "", key: String::new() };
    data.info.disks = vec![disk("Samsung SSD 980 PRO 2TB"), disk("CT2000P5PSSD8"), disk("WDC WD40EFRX-68N32N0 4 TB with a long model name")];
    // the third drive has no rates yet, the second is past its warning temperature
    (data.now.disk_io, data.now.disk_temps) = (vec![[1450.0, 35.0], [0.1, 1234.5]], vec![54.9, 85.0, f32::NAN]);
    data.info.fan_headers = (1..=7).collect();
    for k in 0..7 {
        data.now.v[m::FAN1 + k] = 1234.0;
    }
    (data.now.v[m::GPU_FAN], data.now.v[m::GPU_FAN_PCT]) = (1500.0, 45.0);
    data.helper = Some(serde_json::json!({"fans": {"2": 100}, "fan_panic": true}));
    let mut names = crate::settings::Settings::default();
    names.fan_names.insert("3".into(), "Front intake bottom (Noctua NF-A14 PWM)".into());
    let wifi = Adapter { model: "Intel 600 Series Chipset Family CNVi Wi-Fi, a long name".into(), wifi: true, up: true, link_mbps: Some(2402), ..Default::default() };
    // the page's width in the default window, just before the row stacks, and in the smallest window
    for width in [1024.0, 910.0, 624.0] {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1400.0))), ..Default::default() };
        let mut cards = Vec::new();
        ctx.run_ui(input(), |ui| {
            io_row(ui, &data, &names, Some(&wifi), false);
        })
        .textures_delta
        .clear();
        let mut out = ctx.run_ui(input(), |ui| cards = io_row(ui, &data, &names, Some(&wifi), false).0);
        out.textures_delta.clear();
        // side by side on the row above's grid, stacked when narrow
        assert_eq!(cards.len(), 3);
        assert_eq!(cards[0].top() == cards[2].top(), width >= 3.0 * THIRD);
        // every word lies within its card's padding (give or take a glyph's rounding): none runs into the edge or
        // past the bottom
        // (an empty reading, like the one after "3 more on the Sensors page", draws nothing)
        let texts: Vec<_> = out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t) } else { None }).filter(|t| !t.galley.text().trim().is_empty()).collect();
        assert!(texts.len() > 20, "{} texts", texts.len());
        for t in texts {
            let r = t.visual_bounding_rect();
            assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(r)), "at {width}: {:?} at {r:?}", t.galley.text());
        }
    }
}

#[test]
fn long_fan_names_are_cut_to_fit() {
    let ctx = egui::Context::default();
    let mut out = ctx.run_pass(Default::default(), |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background());
        let long: Part = ("Front intake bottom (Noctua NF-A14 PWM)".into(), ": 1,234 RPM (45%)".into());
        let (name, reading) = part_galleys(&p, &long, 200.0);
        assert!(name.elided && name.size().x + reading.size().x <= 200.5, "{} + {}", name.size().x, reading.size().x);
        assert_eq!(reading.text(), ": 1,234 RPM (45%)");
        let (name, _) = part_galleys(&p, &("Fan 1".into(), ": 858 RPM".into()), 200.0);
        assert!(!name.elided);
    });
    out.textures_delta.clear(); // nothing draws them here
}

#[test]
fn installed_sizes() {
    assert_eq!([62.6, 31.2, 15.5, 7.6, 23.4, 11.6].map(installed_gb), [64.0, 32.0, 16.0, 8.0, 24.0, 12.0]);
}

#[test]
fn small_graphics_memory_isnt_called_0_gb() {
    // (a card's 8 GB reads a little under it)
    assert_eq!([0.125, 0.5, 1.5, 7.98, 24.0].map(vram_gb), ["0.1 GB", "0.5 GB", "1.5 GB", "8 GB", "24 GB"]);
    assert!(vram_gb(f32::NAN).starts_with('—'), "the System page leaves the row out");
}

#[test]
fn throttle_reasons_pick_their_reading() {
    use crate::sampler::{AMD_LIMIT_C, amd_limit, nvidia_limit};
    let mut v = [f32::NAN; m::N];
    (v[m::GPU_USE], v[m::GPU_HOT], v[m::GPU_EDGE], v[m::GPU_MEMT]) = (99.0, 108.0, 99.0, 106.0);
    // every thermal string the sampler can produce lands on a reading; power limits don't
    let amd = |bits: u64| amd_limit(bits, &v, AMD_LIMIT_C).1.unwrap().1;
    assert_eq!(gpu_hot_for(amd(1 << 36), true).unwrap().0, m::GPU_HOT);
    assert_eq!(gpu_hot_for(amd(1 << 35), true).unwrap().0, m::GPU_EDGE);
    assert_eq!(gpu_hot_for(amd(1 << 34), true).unwrap().0, m::GPU_MEMT);
    assert_eq!(gpu_hot_for(amd(1 << 38), true).unwrap().0, m::GPU_HOT); // VRM: shown on the main reading
    assert_eq!(gpu_hot_for(amd(1 << 47), false).unwrap().0, m::GPU_EDGE);
    assert_eq!(gpu_hot_for(amd(1 << 37), true).unwrap().0, m::GPU_HOT); // the chip's own or the liquid's temperature
    assert_eq!(gpu_hot_for(amd(1), true), None);
    assert_eq!(gpu_hot_for(nvidia_limit(0x40, 99.0).1.unwrap().1, false).unwrap().0, m::GPU_EDGE);
    assert_eq!(gpu_hot_for(nvidia_limit(0x20, 99.0).1.unwrap().1, false).unwrap().0, m::GPU_EDGE);
    assert_eq!(gpu_hot_for(nvidia_limit(0x4, 99.0).1.unwrap().1, false), None);
}

#[test]
fn a_case_fan_that_stopped_reads_0_rpm() {
    let mut data = Shared::default();
    (data.info.fan_headers, data.now.v[m::FAN1], data.now.v[m::FAN1 + 1]) = (vec![1, 2], 0.0, 0.0);
    assert_eq!(fan_parts(&data, &Default::default()).0, [("No fan reports a speed right now".into(), String::new())]);
    data.fan_turned[1] = true;
    assert_eq!(fan_parts(&data, &Default::default()).0, [("Fan 2".into(), ": 0 RPM".into())]);
}

#[test]
fn a_graphics_card_that_leaves_figures_out_reads_without_them() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut data = Shared::default();
    data.info.gpu_key = "example".into();
    data.stats[m::GPU_W].max = 180.0;
    (data.now.v[m::GPU_FAN], data.now.v[m::GPU_FAN_PCT]) = (f32::NAN, 45.0);
    assert_eq!(fan_parts(&data, &Default::default()), (vec![("GPU fan".into(), ": 45%".into())], vec!["GPU fan: 100%".into()]));
    data.now.v[m::GPU_FAN] = 1500.0;
    assert_eq!(fan_parts(&data, &Default::default()).0, [("GPU fan".into(), ": 1,500 RPM (45%)".into())]);
    let mut card = |cap: f32| {
        data.now.gpu_cap_w = cap;
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(500.0, 226.0))), ..Default::default() }, |ui| gpu_card(ui, &data, false));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>()
    };
    let (known, unknown) = (card(300.0), card(f32::NAN));
    assert!(known.iter().any(|t| t == "Max 180 of 300 W") && unknown.iter().any(|t| t == "Max 180 W"), "{known:?} {unknown:?}");
}

#[test]
fn the_graphics_card_shows_both_clocks_in_whole_mhz() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut data = Shared::default();
    data.info.gpu_key = "example".into();
    // the card's content at its narrowest: two cards side by side, before they stack
    let size = vec2(470.0 - 40.0, CHIPS - 36.0);
    let mut card = |core: f32, vram: f32| {
        (data.now.v[m::GPU_SCLK], data.now.v[m::GPU_MCLK], data.stats[m::GPU_SCLK].max, data.stats[m::GPU_MCLK].max) = (core, vram, 3105.0, 20004.0);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() }, |ui| gpu_card(ui, &data, false));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).collect::<Vec<_>>()
    };
    let has = |texts: &[(String, Rect)], want: &str| texts.iter().any(|t| t.0 == want);
    let busy = card(2647.4, 20002.0);
    for want in ["Core clock", "2,647", "Max 3,105 MHz", "VRAM clock", "20,002", "Max 20,004 MHz"] {
        assert!(has(&busy, want), "{want}: {busy:?}");
    }
    // (the unit left out beside a dash is an empty text, which has no size)
    assert!(busy.iter().filter(|t| !t.0.is_empty()).all(|t| !t.0.contains("GHz") && t.1.right() <= size.x && t.1.bottom() <= size.y), "{busy:?}");
    assert!(has(&card(210.0, 96.0), "210"));
    assert!(!has(&card(1300.0, f32::NAN), "VRAM clock"), "a card that doesn't report it");
}

#[test]
fn every_thread_has_a_bar_to_see() {
    for n in [1, 16, 32, 128, 192] {
        let (bar, gap) = load_bars(464.0, n);
        assert!(bar > 1.5 && gap > 0.5 && (bar * n as f32 + gap * (n - 1) as f32 - 464.0).abs() < 0.1, "{n}: {bar} {gap}");
    }
    assert_eq!(load_bars(464.0, 32).1, 3.0);
}

#[test]
fn processor_power_that_needs_setup_isnt_called_unavailable() {
    let mut data = Shared::default();
    let notes = |data: &Shared, setup_needed| [&["GPU"][..], &[], &["CPU", "GPU"], &["Processor"], &["Rest of system"]].map(|parts| power_note(parts, locked_power(data, setup_needed)));
    let none = ["CPU power not available", "No power readings on this PC", "", "", "CPU power not available"];
    assert_eq!((notes(&data, false), notes(&data, true)), (none, none));
    data.now.cpu_locked = true;
    assert_eq!(notes(&data, true), ["CPU power needs setup", "CPU power needs setup", "", "", "CPU power needs setup"]);
    // set up, but the service is stopped; or it runs and has measured nothing yet
    assert_eq!((notes(&data, false)[0], locked_power(&data, false).unwrap()[0]), ("CPU power: service not running", "Service stopped"));
    data.helper = Some(serde_json::json!({}));
    assert_eq!(notes(&data, false), none);
}

#[test]
fn a_reading_that_settings_can_set_up_says_see_settings_under_its_blank() {
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let see = |drawn: &[String]| drawn.iter().filter(|t| *t == "See Settings").count();
    let mut data = Shared::default();
    assert!(!in_settings(&data, Reading::CpuTemp, m::CPU_TEMP) && locked_power(&data, false).is_none());
    // Windows without its hardware service, or with one that failed: under the temperature and the power
    for gap in [Gap::Restricted("Needs Cinder's hardware service, which isn't set up: Settings → Hardware sensors → Set up…".into()), Gap::Failed("PawnIO didn't take its module on this PC.".into())] {
        data.info.gaps = vec![(Reading::CpuTemp, gap.clone()), (Reading::CpuPower, gap)];
        assert!(in_settings(&data, Reading::CpuTemp, m::CPU_TEMP));
        assert_eq!(locked_power(&data, false), Some(["See Settings", "CPU power: see Settings"]));
    }
    fn without(app: &mut App, ui: &mut Ui, data: &mut Shared) {
        let gap = Gap::Restricted("Needs Cinder's hardware service, which isn't set up: Settings → Hardware sensors → Set up…".into());
        data.info.gaps = vec![(Reading::CpuTemp, gap.clone()), (Reading::CpuPower, gap)];
        show(app, ui, data);
    }
    assert_eq!(see(&crate::pages::tests::texts(&ctx, &mut app, without)), 2);
    // the service's readings come a moment before the hardware is found again: a figure doesn't send anyone to Settings
    (data.now.v[m::CPU_TEMP], data.now.v[m::CPU_W]) = (61.0, 48.0);
    assert!(!in_settings(&data, Reading::CpuTemp, m::CPU_TEMP) && locked_power(&data, false).is_none());
    // nor does a reading this PC simply doesn't have
    let none = Gap::Unsupported("This processor's sensor driver doesn't give one.".into());
    data.info.gaps = vec![(Reading::CpuTemp, none.clone()), (Reading::CpuPower, none)];
    data.now.v = [f32::NAN; m::N];
    assert!(!in_settings(&data, Reading::CpuTemp, m::CPU_TEMP) && locked_power(&data, false).is_none());
    assert_eq!(see(&crate::pages::tests::texts(&ctx, &mut app, show)), 0);
}

#[test]
fn a_refused_setting_isnt_blamed_on_a_driver_crash() {
    assert!(amd_drift(&["core clock"], &[]).contains("after a driver crash"));
    let refused = ["power_w=50 rejected (allowed -10..15)", "min core clock: AMD's driver refused it (invalid argument)", "zero RPM: AMD's driver refused it (failed)", "fan curve: x"];
    let text = amd_drift(&["power limit", "core clock"], &refused);
    assert_eq!(text, "Not as you saved it: power limit, core clock. When the tune was applied: power_w=50 rejected (allowed -10..15); min core clock: AMD's driver refused it (invalid argument); and 2 more.");
    assert_eq!(amd_drift(&["power limit"], &refused[..1]), "Not as you saved it: power limit. When the tune was applied: power_w=50 rejected (allowed -10..15).");

    // the banner itself, once the difference has lasted
    let ctx = egui::Context::default();
    let mut app = App::build(&ctx, false, None);
    let mut data = Shared::default();
    data.tune = Some(crate::tune::State { power_w: Some(0), ..Default::default() });
    data.tune_saved = Ok(serde_json::from_value(serde_json::json!({"power_w": 50})).unwrap());
    data.helper = Some(serde_json::json!({"errors": [refused[0], "NVIDIA: x"]}));
    let mut banner = |time: f64| {
        let mut out = ctx.run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| tune_banner(&mut app, ui, &data));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect::<Vec<_>>().join("\n")
    };
    assert_eq!(banner(1.0), "");
    let text = banner(14.0);
    // (Linux has a guard, which says what it does elsewhere)
    let want = if cfg!(windows) { "When the tune was applied: power_w=50 rejected (allowed -10..15)." } else { "no longer match what you saved" };
    assert!(text.contains(want) && !text.contains("crash") && !text.contains("NVIDIA"), "{text}");
}

#[test]
fn a_drive_at_its_warning_temperature_isnt_said_to_be_slowing_down() {
    let drive = crate::sampler::Disk { warn_c: Some(80.0), ..Default::default() };
    assert_eq!(disk_hot(&drive, 79.9, false), None);
    let text = disk_hot(&drive, 80.0, false).unwrap();
    assert!(text.contains("(80 °C)") && disk_hot(&drive, 80.0, true).unwrap().contains("(176 °F)"), "{text}");
    assert_eq!(why_title(&text), "At its warning temperature");
    // nor by a benchmark's result or the Health page
    for text in [text.as_str(), crate::bench::Note::Hot.text(), crate::health::NVME_FLAGS[1].2] {
        assert!(text.contains(" may ") && !text.contains("is slowing") && !text.contains("slows"), "{text}");
    }
}

#[test]
fn a_processor_at_its_limit_is_only_called_throttling_when_it_says_so() {
    use crate::sampler::Throttle;
    let cpu = |data: &Shared| hot(data, m::CPU_TEMP, false);
    // a desktop Ryzen on Linux: nothing reports its throttling, and its limit is what's typical, not read from it
    let mut data = Shared::default();
    (data.info.cpu_limit_c, data.info.cpu_limit_est, data.now.v[m::CPU_TEMP]) = (95.0, true, 95.0);
    let text = cpu(&data).unwrap();
    assert!(text.starts_with("The processor is at its temperature limit, about 95 °C (typical for this kind of processor). This PC doesn't report whether the processor is slowing down"), "{text}");
    assert!(!text.contains("lowering") && !text.to_lowercase().contains("throttl"), "{text}");
    assert_eq!((why_title(&text), why_title(WHY_CPU), why_title(WHY_GPU_CHIP)), ("At its temperature limit", "Thermal throttling", "Thermal throttling"));
    // a limit read from the processor is given as its own, in the unit chosen
    data.info.cpu_limit_est = false;
    assert!(cpu(&data).unwrap().starts_with("The processor is at its temperature limit (95 °C). "));
    assert!(hot(&data, m::CPU_TEMP, true).unwrap().contains("(203 °F)"));
    data.now.v[m::CPU_TEMP] = 94.0;
    assert_eq!(cpu(&data), None, "below its limit");
    (data.info.cpu_limit_c, data.now.v[m::CPU_TEMP]) = (f32::NAN, 100.0);
    assert_eq!(cpu(&data), None, "no limit known");
    // a processor that reports its thermal throttling (Intel's counters): at its limit with nothing reported it isn't
    // throttling, and nothing is said; when it reports it, that is
    (data.info.cpu_limit_c, data.now.cpu_thr) = (100.0, Throttle { can: why::THERMAL, now: 0 });
    assert_eq!(cpu(&data), None);
    (data.now.cpu_thr.now, data.now.cpu_hot) = (why::THERMAL, true);
    assert_eq!(cpu(&data).as_deref(), Some(WHY_CPU));
    // one that only reports its power limits says nothing about heat: at its limit is still only that
    (data.now.cpu_thr, data.now.cpu_hot) = (Throttle { can: why::POWER, now: why::POWER }, false);
    assert_eq!(why_title(&cpu(&data).unwrap()), "At its temperature limit");
    // Windows: no processor temperature, and a thermal zone limiting isn't the processor's own word
    (data.now.v[m::CPU_TEMP], data.now.cpu_thr) = (f32::NAN, Throttle { can: why::THERMAL, now: why::THERMAL });
    assert_eq!(cpu(&data), None);
}
