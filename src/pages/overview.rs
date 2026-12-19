//! Overview: total power, CPU, GPU, every temperature with its session max, cooling, memory and I/O at a glance.

use super::cols;
use crate::app::{App, TuneStatus, tune_status};
use crate::sampler::{Level, Shared, m};
use crate::theme::*;
use crate::widgets::*;
use egui::{Align2, Color32, Rect, RichText, Stroke, Ui, pos2, vec2};
use egui_phosphor::regular as icon;

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    app.setup_banner(ui);
    tune_banner(app, ui, data);
    let f = app.settings.fahrenheit;

    let hero = row(ui, 172.0, &[1.0])[0];
    card_at(ui, hero, |ui| power_hero(ui, data));
    ui.add_space(GAP);
    let r = cols(ui, 232.0, 2, 470.0);
    card_at(ui, r[0], |ui| cpu_card(ui, data, f));
    card_at(ui, r[1], |ui| gpu_card(ui, data, f));
    ui.add_space(GAP);
    let r = cols(ui, 268.0, 3, 300.0);
    card_at(ui, r[0], |ui| temps_card(ui, data, f));
    card_at(ui, r[1], |ui| cooling_card(ui, data, &app.settings));
    card_at(ui, r[2], |ui| memory_card(ui, data));
}

/// Warn when the GPU isn't running the saved tune (e.g. the fans fell back to the BIOS curve),
/// or when the helper held back clocks and voltage after an unclean shutdown.
fn tune_banner(app: &mut App, ui: &mut Ui, data: &Shared) {
    let now = ui.input(|i| i.time);
    let status = if app.busy.is_some() { TuneStatus::Unknown } else { tune_status(data) };
    if !matches!(status, TuneStatus::Drifted(_)) {
        app.tuning.drift_since = None;
    }
    let (title, body, action) = match status {
        TuneStatus::SafeStart => (
            "Started without your clock and voltage changes",
            "Your PC didn't shut down cleanly, so they're at stock for now. Fans and power limit are applied.".to_string(),
            "Apply full tune",
        ),
        TuneStatus::Drifted(d) => {
            // the root helper's guard fixes most reverts within seconds; only nag if it persists
            if now - *app.tuning.drift_since.get_or_insert(now) < 12.0 {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
                return;
            }
            let body = if cfg!(windows) {
                // no guard on Windows: Cinder doesn't fight the driver, it says what happened
                format!("AMD's driver changed the GPU's {}. That happens after a driver crash, or when AMD Software's Tuning page is used.", d.join(", "))
            } else {
                format!("The GPU's {} no longer match what you saved.", d.join(", "))
            };
            ("Your GPU tune isn't active", body, "Re-apply now")
        }
        _ => return,
    };
    let ctx = ui.ctx().clone();
    egui::Frame::new()
        .fill(mix(CARD, WARN, 0.10))
        .stroke(Stroke::new(1.0, WARN.gamma_multiply(0.45)))
        .corner_radius(RADIUS)
        .inner_margin(egui::Margin::symmetric(20, 14))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon::WARNING).font(regular(22.0)).color(WARN));
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.set_max_width(ui.available_width() - button_w(ui, Some(icon::ARROW_CLOCKWISE), action) - 24.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new(title).font(semibold(14.0)).color(TEXT));
                    ui.label(RichText::new(body).font(regular(13.0)).color(TEXT2));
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

fn power_hero(ui: &mut Ui, data: &Shared) {
    let names: Vec<&str> = data.now.power_parts.iter().map(|(n, _)| n.as_str()).collect();
    let mut detail = names.join(" + ");
    if !names.is_empty() && !names.contains(&"CPU") {
        detail += " · CPU power not available";
    } else if names.is_empty() && data.hist.len() > 3 {
        detail = "No power readings on this PC".into();
    }
    let head = card_title_beside(ui, icon::LIGHTNING, "Total power", &detail, 150.0);
    if names.is_empty() && data.hist.len() > 3 {
        return; // the title says why; an empty bar and chart add nothing
    }
    let rect = ui.max_rect();
    let p = ui.painter();
    let left_w = (rect.width() * 0.4).clamp(280.0, 420.0);
    let fr = figure(p, pos2(rect.left() - 2.0, rect.top() + 24.0), &num(data.now.v[m::TOTAL_W], 0), "W", 56.0, TEXT);

    // what the total is made of: a split bar 12 px under the figure's baseline, its legend right beneath
    let color = |n: &str| match n {
        "CPU" => CPU,
        "GPU" => GPU,
        _ => AQUA,
    };
    let parts: Vec<(f32, Color32)> = data.now.power_parts.iter().map(|(n, w)| (*w, color(n))).collect();
    let bar = Rect::from_min_size(pos2(rect.left(), fr.bottom() - 1.0), vec2(left_w - 8.0, 6.0));
    segbar(p, bar, &parts);
    let (mut x, y) = (rect.left(), bar.bottom() + 16.0);
    for (name, w) in &data.now.power_parts {
        dot(p, pos2(x + 4.0, y), color(name));
        let nr = p.text(pos2(x + 13.0, y), Align2::LEFT_CENTER, name, regular(12.5), TEXT2);
        let vr = p.text(pos2(nr.right() + 5.0, y), Align2::LEFT_CENTER, format!("{} W", num(*w, 0)), medium(12.5), TEXT);
        x = vr.right() + 16.0;
    }

    // the last three minutes, scaled to the next 100 W
    let spark = Rect::from_min_max(pos2(rect.left() + left_w + 28.0, rect.top() + 34.0), rect.right_bottom());
    let st = &data.stats[m::TOTAL_W];
    let sr = p.text(pos2(spark.right(), head), Align2::RIGHT_CENTER, bare(&format!("Session average {} W · max {} W", num(st.avg(), 0), num(st.max, 0))), regular(12.5), TEXT3);
    // a narrow window only has room for the numbers
    if spark.left() + 110.0 < sr.left() {
        p.text(pos2(spark.left(), head), Align2::LEFT_CENTER, "Last 3 minutes", regular(12.5), TEXT3);
    }
    let vals = recent(data, m::TOTAL_W, 180.0);
    let peak = vals.iter().copied().filter(|x| x.is_finite()).fold(0.0, f32::max);
    p.hline(spark.x_range(), spark.bottom() - 0.5, Stroke::new(1.0, GRID));
    sparkline(p, spark.shrink2(vec2(0.0, 1.0)), &vals, AQUA, 0.0, ((peak / 100.0).ceil() * 100.0).max(100.0));
}

fn grid4(p: &egui::Painter, rect: Rect, y: f32, cells: [(&str, String, &str, String); 4]) {
    let w = rect.width() / 4.0;
    for (i, (label, value, unit, sub)) in cells.into_iter().enumerate() {
        metric(p, pos2(rect.left() + i as f32 * w, y), label, &value, unit, &sub, 28.0);
    }
}

fn cpu_card(ui: &mut Ui, data: &Shared, f: bool) {
    let s = &data.now;
    let v = &s.v;
    card_title(ui, icon::CPU, "Processor", &data.info.cpu_name);
    let rect = ui.max_rect();
    let p = ui.painter();
    let busiest = s.cores.iter().map(|c| c.usage).fold(f32::NAN, f32::max);
    let (ck, cu) = clock(v[m::CPU_MHZ]);
    let max = |i: usize| data.stats[i].max;
    let power_sub = if s.cpu_locked { "Needs setup".to_string() } else { format!("Max {} W", num(max(m::CPU_W), 0)) };
    grid4(p, rect, rect.top() + 40.0, [
        ("Temperature", num(temp_val(v[m::CPU_TEMP], f), 0), temp_unit(f), format!("Max {}", temp(max(m::CPU_TEMP), f))),
        ("Usage", num(v[m::CPU_USE], 0), "%", format!("Top thread {}%", num(busiest, 0))),
        ("Power", num(v[m::CPU_W], 0), "W", power_sub),
        ("Clock", ck, cu, format!("Fastest {}", { let (a, b) = clock(v[m::CPU_MHZ_MAX]); format!("{a} {b}") })),
    ]);

    // per-thread load, grouped P-cores then E-cores
    let strip = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 62.0), pos2(rect.right(), rect.bottom() - 20.0));
    let n = s.cores.len();
    if n == 0 {
        return;
    }
    let hybrid = s.cores.iter().any(|c| c.kind == 2);
    let gap = 3.0;
    let group_gap = if hybrid { 14.0 } else { 0.0 };
    let bw = (strip.width() - gap * (n as f32 - 1.0) - group_gap) / n as f32;
    let mut x = strip.left();
    let mut e_start = None;
    for (i, c) in s.cores.iter().enumerate() {
        if hybrid && c.kind == 2 && e_start.is_none() {
            x += group_gap;
            e_start = Some(x);
        }
        let bar = Rect::from_min_size(pos2(x, strip.top()), vec2(bw, strip.height()));
        p.rect_filled(bar, 3, CPU.gamma_multiply(0.16));
        let u = if c.usage.is_finite() { c.usage.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        if u > 0.005 {
            let h = (bar.height() * u).max(3.0);
            p.rect_filled(Rect::from_min_max(pos2(bar.left(), bar.bottom() - h), bar.max), 3, CPU);
        }
        x += bw + if i + 1 < n { gap } else { 0.0 };
    }
    let ly = rect.bottom() - 6.0;
    if hybrid {
        p.text(pos2(strip.left(), ly), Align2::LEFT_CENTER, "P-cores", regular(11.5), TEXT3);
        if let Some(ex) = e_start {
            p.text(pos2(ex, ly), Align2::LEFT_CENTER, "E-cores", regular(11.5), TEXT3);
        }
    } else {
        p.text(pos2(strip.left(), ly), Align2::LEFT_CENTER, format!("{n} threads"), regular(11.5), TEXT3);
    }
}

/// What the GPU's power management is holding it back with right now (gpu_metrics throttle bits),
/// or None while it's idle or running free.
/// The colour of a GPU limit chip.
fn level_color(l: Level) -> Color32 {
    match l {
        Level::Info => ACCENT_FG,
        Level::Warn => WARN,
        Level::Crit => CRIT,
    }
}

fn gpu_card(ui: &mut Ui, data: &Shared, f: bool) {
    let s = &data.now;
    let v = &s.v;
    let ty = card_title_beside(ui, icon::GRAPHICS_CARD, "Graphics", &data.info.gpu_name, 150.0);
    let rect = ui.max_rect();
    let p = ui.painter();
    if data.info.gpu_key.is_empty() {
        p.text(pos2(rect.left(), rect.top() + 48.0), Align2::LEFT_TOP, "Cinder couldn't find a graphics card it can read on this PC.", regular(13.0), TEXT2);
        return;
    }
    if let Some((level, text)) = s.gpu_limit {
        chip_at(p, pos2(rect.right(), ty), text, level_color(level));
    } else if s.gpu_asleep {
        chip_at(p, pos2(rect.right(), ty), "Asleep", TEXT3);
    }
    let (ck, cu) = clock(v[m::GPU_SCLK]);
    let max = |i: usize| data.stats[i].max;
    grid4(p, rect, rect.top() + 40.0, [
        // NVIDIA and Intel report one temperature, no hotspot
        if v[m::GPU_HOT].is_finite() || !v[m::GPU_EDGE].is_finite() {
            ("Hotspot", num(temp_val(v[m::GPU_HOT], f), 0), temp_unit(f), format!("Max {}", temp(max(m::GPU_HOT), f)))
        } else {
            ("Temperature", num(temp_val(v[m::GPU_EDGE], f), 0), temp_unit(f), format!("Max {}", temp(max(m::GPU_EDGE), f)))
        },
        // NVIDIA and Intel don't report the memory bus
        ("Usage", num(v[m::GPU_USE], 0), "%", if v[m::GPU_MEM_BUSY].is_finite() { format!("Memory bus {}%", num(v[m::GPU_MEM_BUSY], 0)) } else { String::new() }),
        ("Power", num(v[m::GPU_W], 0), "W", format!("Max {} of {} W", num(max(m::GPU_W), 0), num(s.gpu_cap_w, 0))),
        ("Core clock", ck, cu, format!("VRAM {} MHz", num(v[m::GPU_MCLK], 0))),
    ]);
    // secondary row on the same columns; VRAM spans two for a longer meter (the fan lives under Cooling)
    let y = rect.bottom() - 50.0;
    let w = rect.width() / 4.0;
    let mv = v[m::GPU_MV];
    let cells: [(f32, f32, &str, String, f32); 3] = [
        (0.0, 2.0, "VRAM", format!("{} of {} GB", num(v[m::VRAM], 1), num(data.info.vram_total_gb, 0)), v[m::VRAM] / data.info.vram_total_gb),
        (2.0, 1.0, "Memory temp", temp(v[m::GPU_MEMT], f), f32::NAN),
        (3.0, 1.0, "Core voltage", if mv.is_finite() { format!("{} V", num(mv / 1000.0, 3)) } else { "—".into() }, f32::NAN),
    ];
    // NVIDIA and Intel report neither
    for (col, span, label, value, frac) in cells.into_iter().filter(|c| !c.3.starts_with('—')) {
        let x = rect.left() + col * w;
        p.text(pos2(x, y), Align2::LEFT_TOP, label, regular(12.0), TEXT3);
        p.text(pos2(x, y + 18.0), Align2::LEFT_TOP, value, medium(14.0), TEXT);
        if frac.is_finite() {
            meter(p, Rect::from_min_size(pos2(x, y + 44.0), vec2(w * span - GAP, 6.0)), frac, GPU);
        }
    }
}

fn memory_card(ui: &mut Ui, data: &Shared) {
    let s = &data.now;
    card_title(ui, icon::MEMORY, "Memory & I/O", &format!("{} GB installed", num(installed_gb(s.ram_total_gb), 0)));
    let rect = ui.max_rect();
    let p = ui.painter();
    let used = s.v[m::RAM];
    let fr = figure(p, pos2(rect.left(), rect.top() + 36.0), &num(used, 1), "GB used", 28.0, TEXT);
    p.text(pos2(rect.right(), fr.bottom() - 4.0), Align2::RIGHT_BOTTOM, format!("{}%", num(used / s.ram_total_gb * 100.0, 0)), medium(14.0), TEXT2);
    meter(p, Rect::from_min_size(pos2(rect.left(), fr.bottom() + 8.0), vec2(rect.width(), 6.0)), used / s.ram_total_gb, VIOLET);
    let swap = if s.swap_total_gb > 0.01 { format!("{} of {} GB", num(s.swap_used_gb, 1), num(s.swap_total_gb, 0)) } else { "Off".into() };
    list_rows(p, rect, rect.bottom() - 128.0, &[
        ("Available".into(), format!("{} GB", num(s.ram_total_gb - used, 1))),
        ("Swap".into(), swap),
        ("Disk".into(), format!("Read {} · Write {}", rate(s.v[m::DISK_R]), rate(s.v[m::DISK_W]))),
        ("Network".into(), format!("Down {} · Up {}", rate(s.v[m::NET_RX]), rate(s.v[m::NET_TX]))),
    ]);
}

/// Every temperature that matters, now and its hottest this session ("Reset peaks" starts over).
fn temps_card(ui: &mut Ui, data: &Shared, f: bool) {
    let ty = card_title(ui, icon::THERMOMETER, "Temperatures", "");
    let rect = ui.max_rect();
    let p = ui.painter();
    let (now_x, max_x) = (rect.right() - 68.0, rect.right());
    let (v, st) = (&data.now.v, &data.stats);
    let mut rows: Vec<(String, f32, f32)> = [
        ("CPU", m::CPU_TEMP),
        ("CPU hottest core", m::CPU_HOT),
        ("GPU hotspot", m::GPU_HOT),
        // NVIDIA and Intel report one GPU temperature; "edge" only means something next to a hotspot
        (if v[m::GPU_HOT].is_finite() || st[m::GPU_HOT].max.is_finite() { "GPU edge" } else { "GPU" }, m::GPU_EDGE),
        ("GPU memory", m::GPU_MEMT),
    ]
    .into_iter()
    .map(|(n, i)| (n.to_string(), v[i], st[i].max))
    .collect();
    for (i, (d, t)) in data.info.disks.iter().zip(&data.now.disk_temps).enumerate() {
        let name = if d.model.is_empty() { d.name.clone() } else { d.model.clone() };
        rows.push((name, *t, data.disk_max.get(i).copied().unwrap_or(f32::NAN)));
    }
    rows.retain(|r| r.1.is_finite());
    if rows.is_empty() {
        p.text(pos2(rect.left(), rect.top() + 48.0), Align2::LEFT_TOP, "No temperature sensors found", regular(13.0), TEXT3);
        return;
    }
    p.text(pos2(now_x, ty), Align2::RIGHT_CENTER, "Now", regular(12.0), TEXT3);
    p.text(pos2(max_x, ty), Align2::RIGHT_CENTER, "Max", regular(12.0), TEXT3);
    let row_h = ((rect.height() - 34.0) / rows.len().max(1) as f32).min(30.0);
    for (i, (name, now, max)) in rows.iter().enumerate() {
        let y = rect.top() + 34.0 + row_h * (i as f32 + 0.5);
        if i > 0 {
            p.hline(rect.x_range(), y - row_h / 2.0, Stroke::new(1.0, GRID));
        }
        let clip = Rect::from_min_max(pos2(rect.left(), y - row_h / 2.0), pos2(now_x - 56.0, y + row_h / 2.0));
        p.with_clip_rect(clip).text(pos2(rect.left(), y), Align2::LEFT_CENTER, name, regular(13.0), TEXT2);
        p.text(pos2(now_x, y), Align2::RIGHT_CENTER, temp(*now, f), medium(13.0), TEXT);
        p.text(pos2(max_x, y), Align2::RIGHT_CENTER, temp(*max, f), medium(13.0), TEXT2);
    }
}

fn cooling_card(ui: &mut Ui, data: &Shared, names: &crate::settings::Settings) {
    let v = &data.now.v;
    let ty = card_title(ui, icon::FAN, "Cooling", "");
    let rect = ui.max_rect();
    let p = ui.painter();
    let custom = data.helper.as_ref().and_then(|h| h["fans"].as_object());
    if data.helper.as_ref().is_some_and(|h| h["fan_panic"].as_bool() == Some(true)) && custom.is_some_and(|c| !c.is_empty()) {
        chip_at(p, pos2(rect.right(), ty), "Fans at 100%", WARN);
    }
    let mut rows = Vec::new();
    if v[m::GPU_FAN].is_finite() || v[m::GPU_FAN_PCT].is_finite() {
        let pct = if v[m::GPU_FAN_PCT].is_finite() { format!(" · {}%", num(v[m::GPU_FAN_PCT], 0)) } else { String::new() };
        rows.push(("GPU fan".to_string(), format!("{} RPM{pct}", num(v[m::GPU_FAN], 0))));
    }
    for &n in &data.info.fan_headers {
        let rpm = v[m::FAN1 + n as usize - 1];
        if rpm.is_finite() && rpm > 0.0 {
            let pct = custom.and_then(|c| c.get(&n.to_string())).and_then(|p| p.as_i64());
            rows.push((names.fan_name(n), pct.map_or(format!("{} RPM", num(rpm, 0)), |p| format!("{} RPM · {p}%", num(rpm, 0)))));
        }
    }
    if rows.is_empty() {
        p.text(pos2(rect.left(), rect.top() + 48.0), Align2::LEFT_TOP, "No fan speeds reported", regular(13.0), TEXT3);
    }
    // five rows fit; past that, four and a pointer to the rest
    let shown = if rows.len() > 5 { 4 } else { rows.len() };
    let top = rect.top() + 30.0;
    list_rows(p, rect, top, &rows[..shown]);
    if rows.len() > shown {
        p.text(pos2(rect.left(), top + 32.0 * shown as f32 + 16.0), Align2::LEFT_CENTER, format!("{} more on the Sensors page", rows.len() - shown), regular(12.5), TEXT3);
    }
}

/// The size printed on the box: MemTotal is a little under it (firmware and kernel reservations).
pub fn installed_gb(total: f32) -> f32 {
    let step = if total < 16.0 { 2.0 } else { 8.0 };
    (total / step).ceil() * step
}

#[test]
fn installed_sizes() {
    assert_eq!([62.6, 31.2, 15.5, 7.6, 23.4, 11.6].map(installed_gb), [64.0, 32.0, 16.0, 8.0, 24.0, 12.0]);
}
