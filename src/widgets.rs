//! The Cinder widget kit: cards, figures, meters, charts and controls, all drawn from theme tokens.

use crate::sampler::Frame;
use crate::theme::*;
use egui::epaint::{Mesh, PathStroke};
use egui::{Align, Align2, Color32, CursorIcon, FontId, Galley, Id, Layout, Painter, Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::collections::VecDeque;
use std::sync::Arc;

// ---------------------------------------------------------------- formatting

/// "1,234" style grouping; "—" for missing values.
pub fn num(v: f32, dec: usize) -> String {
    if !v.is_finite() {
        return "—".into();
    }
    let s = format!("{:.*}", dec, v.abs());
    let (int, frac) = s.split_once('.').map_or((s.as_str(), None), |(i, f)| (i, Some(f)));
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    if v < 0.0 && out.chars().any(|c| c.is_ascii_digit() && c != '0') { format!("−{out}") } else { out }
}

pub fn temp_val(c: f32, fahrenheit: bool) -> f32 {
    if fahrenheit { c * 1.8 + 32.0 } else { c }
}

pub fn temp_unit(fahrenheit: bool) -> &'static str {
    if fahrenheit { "°F" } else { "°C" }
}

pub fn temp(c: f32, fahrenheit: bool) -> String {
    if c.is_finite() { format!("{} {}", num(temp_val(c, fahrenheit), 0), temp_unit(fahrenheit)) } else { "—".into() }
}

/// "3.9 GHz" above 1000 MHz, "772 MHz" below.
pub fn clock(mhz: f32) -> (String, &'static str) {
    if mhz.is_finite() && mhz >= 1000.0 { (num(mhz / 1000.0, 2), "GHz") } else { (num(mhz, 0), "MHz") }
}

/// `clock` as one text: "3.90 GHz", "772 MHz".
pub fn clock_text(mhz: f32) -> String {
    let (n, unit) = clock(mhz);
    format!("{n} {unit}")
}

pub fn rate(mbs: f32) -> String {
    match mbs {
        x if !x.is_finite() => "—".into(),
        x if x >= 100.0 => format!("{} MB/s", num(x, 0)),
        x if x >= 1.0 => format!("{} MB/s", num(x, 1)),
        x => format!("{} KB/s", num(x * 1000.0, 0)),
    }
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t.clamp(0.0, 1.0)).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

// ---------------------------------------------------------------- layout

/// A card that grows with its content.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_taller(ui, 0.0, add)
}

/// `card`, `extra` px taller than its content: to end level with a taller one beside it (`balance`).
pub fn card_taller<R>(ui: &mut Ui, extra: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal().card)
        .stroke(Stroke::new(1.0, pal().border))
        .corner_radius(RADIUS)
        .inner_margin(PAD as i8)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = ITEM_GAP;
            // ui.columns() hands out justified layouts, which would justify every paragraph
            let r = ui.with_layout(Layout::top_down(Align::Min), add).inner;
            let own = ui.min_rect();
            ui.expand_to_include_rect(own.with_max_y(own.bottom() + extra));
            r
        })
        .inner
}

/// Draws columns side by side in the width there is, `gap` apart and sharing it by `weights`; `add` draws the column of
/// the number it's given. Returns each one's height. (Unlike `ui.columns`: widths of choice, and no justified text.)
pub fn side_by_side(ui: &mut Ui, weights: &[f32], gap: f32, mut add: impl FnMut(&mut Ui, usize)) -> Vec<f32> {
    let area = ui.available_rect_before_wrap();
    let share = (area.width() - gap * (weights.len() as f32 - 1.0)) / weights.iter().sum::<f32>();
    let mut x = area.left();
    let mut heights = Vec::new();
    for (i, w) in weights.iter().enumerate() {
        let col = Rect::from_min_size(pos2(x, area.top()), vec2(share * w, area.height()));
        let mut child = ui.new_child(UiBuilder::new().max_rect(col).layout(Layout::top_down(Align::Min)));
        child.set_width(col.width());
        add(&mut child, i);
        heights.push(child.min_rect().height());
        x += share * w + gap;
    }
    ui.allocate_exact_size(vec2(area.width(), heights.iter().copied().fold(0.0, f32::max)), Sense::hover());
    heights
}

/// Cards in columns that all end level: each column is its share of the width and the numbers of its cards, from the
/// top. `add` draws a card that much taller than its content (`card_taller`, or a curve as much higher), so a short
/// column leaves no hole: `stretch` says which cards take it, otherwise all of a column's share it.
/// How tall the columns are by themselves is known from the last pass; when that changes, this one is drawn again
/// before it's shown.
pub fn balance(ui: &mut Ui, id: &str, cols: &[(f32, &[usize])], stretch: &[usize], mut add: impl FnMut(&mut Ui, usize, f32)) {
    let id = Id::unique(id).with(format!("{cols:?}{stretch:?}"));
    let old: Vec<f32> = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| vec![0.0; cols.len()]);
    let tallest = old.iter().copied().fold(0.0, f32::max);
    let weights: Vec<f32> = cols.iter().map(|c| c.0).collect();
    ui.spacing_mut().item_spacing.y = 0.0;
    let drawn = side_by_side(ui, &weights, GAP, |ui, i| {
        let (cards, spare) = (cols[i].1, tallest - old[i]);
        let takes = |c: &usize| stretch.contains(c) || !cards.iter().any(|c| stretch.contains(c));
        let each = spare / cards.iter().filter(|c| takes(c)).count().max(1) as f32;
        for (n, c) in cards.iter().enumerate() {
            if n > 0 {
                ui.add_space(GAP);
            }
            add(ui, *c, if takes(c) { each } else { 0.0 });
        }
    });
    let own: Vec<f32> = drawn.iter().zip(&old).map(|(h, o)| h - (tallest - o)).collect();
    if own.iter().zip(&old).any(|(a, b)| (a - b).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, own));
        ui.ctx().request_discard("cards beside each other changed height");
    }
}

/// A card filling `rect` exactly (used for rows of equal-height cards).
pub fn card_at<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.painter().rect(rect, RADIUS, pal().card, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    let inner = rect.shrink(PAD);
    let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.y = ITEM_GAP;
    add(&mut child)
}

/// Allocates a full-width row of the given height and splits it by `weights` with GAP between.
pub fn row(ui: &mut Ui, h: f32, weights: &[f32]) -> Vec<Rect> {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    let total: f32 = weights.iter().sum();
    let usable = w - GAP * (weights.len() as f32 - 1.0);
    let mut x = rect.left();
    weights
        .iter()
        .map(|wt| {
            let cw = usable * wt / total;
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(cw, h));
            x += cw + GAP;
            r
        })
        .collect()
}

/// A card with only a title and a sentence: why there's nothing else to show.
pub fn empty(ui: &mut Ui, title: &str, body: &str) {
    card(ui, |ui| {
        ui.label(egui::RichText::new(title).font(semibold(TITLE)).color(pal().text));
        ui.add(egui::Label::new(egui::RichText::new(body).font(regular(BODY)).color(pal().text2)).wrap());
    });
}

/// One line of text starting at `left`, cut with "…" at `width`.
pub fn cell(p: &Painter, left: f32, width: f32, y: f32, text: &str, font: FontId, color: Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let g = p.layout_job(job);
    p.galley(pos2(left, y - g.size().y / 2.0), g, color);
}

/// Icon + title at the top of a card, with optional muted detail.
/// Returns the title's centre line, for lining up anything painted at the card's top right.
pub fn card_title(ui: &mut Ui, icon: &str, title: &str, detail: &str) -> f32 {
    card_title_beside(ui, icon, title, detail, 0.0)
}

/// `card_title`, keeping `reserve` px at the right of the title line free for a chip.
pub fn card_title_beside(ui: &mut Ui, icon: &str, title: &str, detail: &str, reserve: f32) -> f32 {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        ui.label(egui::RichText::new(icon).font(regular(16.0)).color(pal().text2));
        let y = ui.label(egui::RichText::new(title).font(semibold(TITLE)).color(pal().text)).rect.center().y;
        if !detail.is_empty() {
            // the full text shows on hover
            ui.scope(|ui| {
                ui.set_max_width((ui.available_width() - reserve).max(60.0));
                ui.add(egui::Label::new(egui::RichText::new(detail).font(regular(SMALL)).color(pal().text3)).truncate());
            });
        }
        y
    })
    .inner
}

// ---------------------------------------------------------------- text and figures

pub fn galley(p: &Painter, s: impl Into<String>, font: FontId, color: Color32) -> Arc<Galley> {
    p.layout_no_wrap(s.into(), font, color)
}

fn baseline(g: &Galley) -> f32 {
    g.rows.first().map_or(g.size().y, |r| r.pos.y + r.row.glyphs.first().map_or(g.size().y * 0.78, |gl| gl.pos.y))
}

/// A number with its unit on a shared baseline, e.g. "54" + "°C". `pos` is the top-left corner.
pub fn figure(p: &Painter, pos: Pos2, value: &str, unit: &str, size: f32, color: Color32) -> Rect {
    let unit = if value == "—" { "" } else { unit }; // "— °C" reads like a reading
    let vg = galley(p, value, semibold(size), color);
    let ug = galley(p, unit, medium((size * 0.42).max(11.5)), pal().text2);
    let up = pos2(pos.x + vg.size().x + if unit.is_empty() { 0.0 } else { (size * 0.14).max(3.0) }, pos.y + baseline(&vg) - baseline(&ug));
    let r = Rect::from_min_max(pos, pos2(up.x + ug.size().x, pos.y + vg.size().y));
    p.galley(pos, vg, color);
    p.galley(up, ug, pal().text2);
    r
}

/// A labelled figure: small label, the number, and an optional muted line beneath. Returns the figure's rect.
pub fn metric(p: &Painter, pos: Pos2, label: &str, value: &str, unit: &str, sub: &str, size: f32, color: Color32) -> Rect {
    let lr = p.text(pos, Align2::LEFT_TOP, label, medium(SMALL), pal().text2);
    let fr = figure(p, pos2(pos.x, lr.bottom() + 4.0), value, unit, size, color);
    if !sub.is_empty() {
        p.text(pos2(pos.x, fr.bottom() + 3.0), Align2::LEFT_TOP, bare(sub), regular(SMALL), pal().text3);
    }
    fr
}

// ---------------------------------------------------------------- data marks

/// "Max — W" → "Max —": a unit after a missing value is only noise.
pub fn bare(s: &str) -> String {
    let mut out = s.to_string();
    for u in [" MB/s", " GB/s", "%", " W", " MHz", " GHz", " GB", " MB", " RPM"] {
        out = out.replace(&format!("—{u}"), "—");
    }
    out
}

/// Thin rounded bar; the track is a faint step of the same hue.
pub fn meter(p: &Painter, rect: Rect, frac: f32, color: Color32) {
    let r = rect.height() / 2.0;
    p.rect_filled(rect, r, color.gamma_multiply(0.2));
    if frac.is_finite() && frac > 0.0 {
        let w = (rect.width() * frac.clamp(0.0, 1.0)).max(rect.height());
        p.rect_filled(Rect::from_min_size(rect.min, vec2(w, rect.height())), r, color);
    }
}

/// One whole split into parts, with a 2px surface gap between them.
pub fn segbar(p: &Painter, rect: Rect, parts: &[(f32, Color32)]) {
    let parts: Vec<_> = parts.iter().filter(|(v, _)| v.is_finite() && *v > 0.0).collect();
    let total: f32 = parts.iter().map(|(v, _)| v).sum();
    if total <= 0.0 {
        p.rect_filled(rect, rect.height() / 2.0, pal().raised);
        return;
    }
    let usable = rect.width() - 2.0 * (parts.len() as f32 - 1.0);
    let mut x = rect.left();
    for (v, c) in parts {
        let w = (usable * v / total).max(rect.height());
        p.rect_filled(Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height())), rect.height() / 2.0, *c);
        x += w + 2.0;
    }
}

pub fn dot(p: &Painter, center: Pos2, color: Color32) {
    p.circle_filled(center, 4.0, color);
}

/// Values over the last few minutes with a soft gradient wash beneath.
pub fn sparkline(p: &Painter, rect: Rect, vals: &[f32], color: Color32, lo: f32, hi: f32) {
    if vals.len() < 2 || hi <= lo {
        return;
    }
    // at most two points per pixel: each bucket keeps its peak
    let cols = (rect.width() * 2.0).max(2.0) as usize;
    let dec: Vec<f32>;
    let vals = if vals.len() > cols {
        let per = vals.len() as f32 / cols as f32;
        dec = (0..cols)
            .map(|i| {
                let a = (i as f32 * per) as usize;
                let b = (((i + 1) as f32 * per) as usize).clamp(a + 1, vals.len());
                vals[a..b].iter().copied().fold(f32::NAN, f32::max)
            })
            .collect();
        &dec[..]
    } else {
        vals
    };
    let step = rect.width() / (vals.len() - 1) as f32;
    let y = |v: f32| rect.bottom() - ((v - lo) / (hi - lo)).clamp(0.0, 1.0) * rect.height();
    let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
    for (i, v) in vals.iter().enumerate() {
        if v.is_finite() {
            runs.last_mut().unwrap().push(pos2(rect.left() + i as f32 * step, y(*v)));
        } else if !runs.last().unwrap().is_empty() {
            runs.push(Vec::new());
        }
    }
    for pts in runs.iter().filter(|r| r.len() >= 2) {
        let mut mesh = Mesh::default();
        let (top, bottom) = (color.gamma_multiply(0.22), Color32::TRANSPARENT);
        for (i, pt) in pts.iter().enumerate() {
            mesh.colored_vertex(*pt, top);
            mesh.colored_vertex(pos2(pt.x, rect.bottom()), bottom);
            if i > 0 {
                let b = 2 * i as u32;
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b - 1, b, b + 1);
            }
        }
        p.add(Shape::mesh(mesh));
        p.add(Shape::line(pts.clone(), PathStroke::new(2.0, color)));
    }
    if let Some(last) = runs.last().and_then(|r| r.last()) {
        p.circle_filled(*last, 6.0, pal().card);
        p.circle_filled(*last, 4.0, color);
    }
}

// ---------------------------------------------------------------- charts

pub struct Series {
    pub name: String,
    pub color: Color32,
    pub idx: usize,
}

pub struct Chart<'a> {
    pub id: &'a str,
    pub series: Vec<Series>,
    pub height: f32,
    /// Always include this value on the y-axis (usually 0).
    pub floor: Option<f32>,
    /// Always include this value too (e.g. 100 for percentages).
    pub ceil: Option<f32>,
    /// Display conversion applied to every value (°C to °F).
    pub conv: fn(f32) -> f32,
    pub axis: &'a dyn Fn(f32) -> String,
    pub value: &'a dyn Fn(f32) -> String,
}

fn nice(lo: f32, hi: f32) -> (f32, f32, f32) {
    let span = (hi - lo).max(1e-3);
    let rough = span / 5.0;
    let mag = 10f32.powf(rough.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * mag).find(|s| *s >= rough).unwrap_or(10.0 * mag);
    let (a, b) = ((lo / step).floor() * step, (hi / step).ceil() * step);
    (a, if b <= a { a + step } else { b }, step)
}

pub fn ago(dt: f64) -> String {
    match dt {
        d if d < 1.5 => "Now".into(),
        d if d < 60.0 => format!("{d:.0} s ago"),
        d => format!("{} min {:02} s ago", (d / 60.0) as u64, (d % 60.0) as u64),
    }
}

/// Time-series line chart with gridlines, y labels on the right, and a hover crosshair + tooltip.
pub fn chart(ui: &mut Ui, c: &Chart, hist: &VecDeque<Frame>, now: f64, range: f64) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), c.height), Sense::hover());
    let p = ui.painter_at(rect.expand(6.0));
    let t0 = now - range;
    let start = hist.partition_point(|f| f.t < t0 - 2.0);
    let val = |f: &Frame, s: &Series| (c.conv)(f.v[s.idx]);

    let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
    for f in hist.range(start..) {
        for s in &c.series {
            let v = val(f, s);
            if v.is_finite() {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
    }
    if !lo.is_finite() {
        let waiting = hist.front().is_none_or(|f| now - f.t < 5.0);
        p.text(rect.center(), Align2::CENTER_CENTER, if waiting { "Waiting for data…" } else { "No readings" }, regular(SMALL), pal().text3);
        return;
    }
    // a flat line still gets a readable scale: at least 5 units (or the chart's own top, if lower), or 10% of the value
    let min_span = (lo.abs().max(hi.abs()) * 0.1).max(c.ceil.map_or(5.0, |cl| cl.min(5.0)));
    if hi - lo < min_span {
        let mid = (lo + hi) / 2.0;
        (lo, hi) = (mid - min_span / 2.0, mid + min_span / 2.0);
    }
    // the axis starts at the floor; a widened window that dipped below it moves up instead (no "-25%" when idle)
    if let Some(f) = c.floor {
        hi += (f - lo).max(0.0);
        lo = f;
    }
    // headroom above the data, unless a fixed top (100%) already covers it
    let hi = match c.ceil {
        Some(cl) if hi <= cl => cl,
        _ => hi + (hi - lo) * 0.06,
    };
    let (lo, hi, step) = nice(lo, hi);
    // y labels on the right; the plot ends where the widest label begins
    let ticks: Vec<(f32, Arc<Galley>)> = (0..)
        .map(|i| lo + step * i as f32)
        .take_while(|v| *v <= hi + step * 0.01)
        .map(|v| (v, galley(&p, (c.axis)(v), regular(SMALL), pal().text3)))
        .collect();
    // a shared minimum, so charts stacked in a column end at the same x
    let gutter = ticks.iter().map(|t| t.1.size().x).fold(52.0, f32::max) + 10.0;
    let plot = Rect::from_min_max(rect.min, pos2(rect.right() - gutter, rect.bottom() - 20.0));
    let x = |t: f64| plot.left() + ((t - t0) / range) as f32 * plot.width();
    let y = |v: f32| plot.bottom() - (v - lo) / (hi - lo) * plot.height();

    for (v, g) in ticks {
        let yy = y(v).round() + 0.5;
        p.hline(plot.x_range(), yy, Stroke::new(1.0, pal().grid));
        p.galley(pos2(rect.right() - g.size().x, yy - g.size().y / 2.0), g, pal().text3);
    }
    let mins = range / 60.0;
    let span = if mins >= 1.0 { format!("{mins:.0} min ago") } else { format!("{range:.0} s ago") };
    p.text(pos2(plot.left(), rect.bottom()), Align2::LEFT_BOTTOM, span, regular(SMALL), pal().text3);
    p.text(pos2(plot.right(), rect.bottom()), Align2::RIGHT_BOTTOM, "Now", regular(SMALL), pal().text3);

    // decimate to about two points per pixel column, keeping each column's min and max
    let cols = plot.width().max(1.0) as usize;
    let n = hist.len() - start;
    for s in &c.series {
        let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
        let push = |pt: Option<Pos2>, runs: &mut Vec<Vec<Pos2>>| match pt {
            Some(pt) => runs.last_mut().unwrap().push(pt),
            None if !runs.last().unwrap().is_empty() => runs.push(Vec::new()),
            None => {}
        };
        if n <= cols * 2 {
            for f in hist.range(start..) {
                let v = val(f, s);
                push(v.is_finite().then(|| pos2(x(f.t), y(v))), &mut runs);
            }
        } else {
            let mut bucket: Option<(usize, f32, f32, f64)> = None;
            for f in hist.range(start..) {
                let col = (((f.t - t0) / range).clamp(0.0, 1.0) * cols as f64) as usize;
                let v = val(f, s);
                match &mut bucket {
                    Some((bc, mn, mx, _)) if *bc == col => {
                        if v.is_finite() {
                            *mn = mn.min(v);
                            *mx = mx.max(v);
                        }
                    }
                    _ => {
                        if let Some((_, mn, mx, t)) = bucket {
                            push(mn.is_finite().then(|| pos2(x(t), y(mn))), &mut runs);
                            push(mx.is_finite().then(|| pos2(x(t), y(mx))), &mut runs);
                        }
                        bucket = Some((col, if v.is_finite() { v } else { f32::INFINITY }, if v.is_finite() { v } else { f32::NEG_INFINITY }, f.t));
                    }
                }
            }
            if let Some((_, mn, mx, t)) = bucket {
                push(mn.is_finite().then(|| pos2(x(t), y(mn))), &mut runs);
                push(mx.is_finite().then(|| pos2(x(t), y(mx))), &mut runs);
            }
        }
        let lp = p.with_clip_rect(plot.expand2(vec2(0.0, 2.0)).intersect(p.clip_rect()));
        for pts in runs.into_iter().filter(|r| r.len() >= 2) {
            lp.add(Shape::line(pts, PathStroke::new(2.0, s.color)));
        }
    }

    // hover: crosshair, dots with a surface ring, tooltip with every series' value
    let Some(ptr) = resp.hover_pos().filter(|p| plot.contains(*p)) else { return };
    if hist.len() <= start {
        return;
    }
    let t = t0 + ((ptr.x - plot.left()) / plot.width()) as f64 * range;
    let i = hist.partition_point(|f| f.t < t).clamp(start, hist.len() - 1);
    let i = if i > start && (hist[i].t - t).abs() > (hist[i - 1].t - t).abs() { i - 1 } else { i };
    let f = &hist[i];
    let fx = x(f.t);
    p.vline(fx, plot.y_range(), Stroke::new(1.0, pal().border_hi));
    for s in &c.series {
        let v = val(f, s);
        if v.is_finite() {
            p.circle_filled(pos2(fx, y(v)), 6.0, pal().card);
            p.circle_filled(pos2(fx, y(v)), 4.0, s.color);
        }
    }
    let tp = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, Id::unique(c.id).with("tip")));
    let head = galley(&tp, ago(now - f.t), medium(SMALL), pal().text2);
    let rows: Vec<(Color32, Arc<Galley>, Arc<Galley>)> = c
        .series
        .iter()
        .map(|s| (s.color, galley(&tp, s.name.clone(), regular(SMALL), pal().text2), galley(&tp, (c.value)(val(f, s)), medium(SMALL), pal().text)))
        .collect();
    let name_w = rows.iter().map(|r| r.1.size().x).fold(0.0, f32::max);
    let val_w = rows.iter().map(|r| r.2.size().x).fold(0.0, f32::max);
    let w = (16.0 + name_w + 16.0 + val_w).max(head.size().x) + 24.0;
    let h = 12.0 + head.size().y + 6.0 + rows.len() as f32 * 20.0 + 8.0;
    let mut bx = Rect::from_min_size(pos2(ptr.x + 16.0, ptr.y - h / 2.0), vec2(w, h));
    if bx.right() > rect.right() {
        bx = bx.translate(vec2(-(w + 32.0), 0.0));
    }
    let bx = bx.translate(vec2(0.0, (rect.top() - bx.top()).max(0.0) + (rect.bottom() - bx.bottom()).min(0.0)));
    tp.add(egui::epaint::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha((pal().shadow as u16 * 3 / 4) as u8) }.as_shape(bx, 10));
    tp.rect(bx, 10, pal().popup, Stroke::new(1.0, pal().border_hi), StrokeKind::Inside);
    tp.galley(bx.min + vec2(12.0, 10.0), head, pal().text2);
    let mut yy = bx.top() + 12.0 + 16.0 + 8.0;
    for (color, name, value) in rows {
        dot(&tp, pos2(bx.left() + 16.0, yy + 8.0), color);
        tp.galley(pos2(bx.left() + 28.0, yy), name, pal().text2);
        tp.galley(pos2(bx.right() - 12.0 - value.size().x, yy), value, pal().text);
        yy += 20.0;
    }
}

/// "● CPU  54 °C" legend entry: colour mark beside text, never coloured text.
pub fn legend(ui: &mut Ui, color: Color32, name: &str, value: &str) {
    let p = ui.painter();
    let ng = galley(p, name, regular(SMALL), pal().text2);
    let vg = galley(p, value, medium(SMALL), pal().text);
    let w = 14.0 + ng.size().x + 6.0 + vg.size().x;
    let (rect, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
    let p = ui.painter();
    dot(p, pos2(rect.left() + 4.0, rect.center().y), color);
    p.galley(pos2(rect.left() + 14.0, rect.center().y - ng.size().y / 2.0), ng.clone(), pal().text2);
    p.galley(pos2(rect.left() + 20.0 + ng.size().x, rect.center().y - vg.size().y / 2.0), vg, pal().text);
}

// ---------------------------------------------------------------- controls

/// Keyboard focus only: a click focuses a widget too, and that shouldn't leave a ring around it.
pub fn focus_visible(r: &Response) -> bool {
    r.focused_via().is_some_and(|d| d != egui::FocusDirection::None)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Primary,
    Secondary,
    Ghost,
    Danger,
    /// Starts something big: green.
    Go,
}

/// The width `button` takes for this icon and label, for laying text out beside one.
pub fn button_w(ui: &Ui, icon: Option<&str>, label: &str) -> f32 {
    let tw = galley(ui.painter(), label, medium(BODY), pal().text).size().x;
    let iw = icon.map_or(0.0, |i| galley(ui.painter(), i, regular(15.0), pal().text).size().x + if label.is_empty() { 0.0 } else { 7.0 });
    (if label.is_empty() { 16.0 } else { 28.0 }) + iw + tw
}

/// A page's one main action: `button`, half as tall again and with more room around its label.
pub fn big_button(ui: &mut Ui, icon: &str, label: &str, kind: Kind) -> Response {
    button_of(ui, Some((icon, 22.0)), label, semibold(TITLE), kind, 28.0, 52.0)
}

/// A button's fill, outline and label colours. A disabled one goes grey with plain text whatever its kind: egui already
/// fades the whole button to half, and a faded accent or red behind a faded label left it unreadable.
pub fn button_colors(p: &Palette, kind: Kind, enabled: bool, hov: bool, down: bool) -> (Color32, Color32, Color32) {
    if !enabled {
        return if kind == Kind::Ghost { (Color32::TRANSPARENT, Color32::TRANSPARENT, p.text) } else { (p.raised, p.border, p.text) };
    }
    match kind {
        // the accent is the text colour, so hovering eases it toward the card rather than toward white or black
        Kind::Primary => (if down { mix(p.accent, p.card, 0.25) } else if hov { mix(p.accent, p.card, 0.12) } else { p.accent }, Color32::TRANSPARENT, p.on_accent),
        Kind::Secondary => (if down { p.raised } else if hov { p.raised_hi } else { p.raised }, if hov { p.border_hi } else { p.border }, p.text),
        Kind::Ghost => (if hov { p.hover } else { Color32::TRANSPARENT }, Color32::TRANSPARENT, if hov { p.text } else { p.text2 }),
        Kind::Danger => (if hov { mix(p.danger, Color32::BLACK, 0.1) } else { p.danger }, Color32::TRANSPARENT, Color32::WHITE),
        // away from the label's color, so hovering never makes it harder to read
        Kind::Go => (if down { mix(p.go, p.text, 0.2) } else if hov { mix(p.go, p.text, 0.1) } else { p.go }, Color32::TRANSPARENT, p.on_go),
    }
}

pub fn button(ui: &mut Ui, icon: Option<&str>, label: &str, kind: Kind) -> Response {
    button_of(ui, icon.map(|i| (i, 15.0)), label, medium(BODY), kind, if label.is_empty() { 8.0 } else { 14.0 }, 32.0)
}

/// `button` of any size: the icon with its own, the label's font, the room at each end, and the height.
fn button_of(ui: &mut Ui, icon: Option<(&str, f32)>, label: &str, font: FontId, kind: Kind, pad: f32, h: f32) -> Response {
    let tg = galley(ui.painter(), label, font, pal().text);
    let ig = icon.map(|(i, size)| galley(ui.painter(), i, regular(size), pal().text));
    let iw = ig.as_ref().map_or(0.0, |g| g.size().x + if label.is_empty() { 0.0 } else { pad / 2.0 });
    let (rect, resp) = ui.allocate_exact_size(vec2(pad * 2.0 + iw + tg.size().x, h), Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    let (hov, down) = (resp.hovered() && enabled, resp.is_pointer_button_down_on());
    let (fill, stroke, fg) = button_colors(pal(), kind, enabled, hov, down);
    let alpha = if enabled { 1.0 } else { 0.4 };
    let p = ui.painter();
    p.rect(rect, 8, fill.gamma_multiply(alpha), Stroke::new(1.0, stroke.gamma_multiply(alpha)), StrokeKind::Inside);
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand(2.0), 10, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
    }
    let mut x = rect.left() + pad;
    if let Some(g) = ig {
        p.galley_with_override_text_color(pos2(x, rect.center().y - g.size().y / 2.0), g.clone(), fg);
        x += iw;
    }
    // the label was laid out in the text colour for measuring; each kind paints it in its own (egui fades a disabled one)
    p.galley_with_override_text_color(pos2(x, rect.center().y - tg.size().y / 2.0), tg, fg);
    if enabled { resp.on_hover_cursor(CursorIcon::PointingHand) } else { resp }
}

/// Minimize, Maximize or Restore, and Close, for the title bar Cinder draws on Linux (src/chrome.rs). Compact, so the
/// minimum window still fits the longest page title and two page buttons beside them.
pub fn window_controls(ui: &mut Ui) {
    use egui::ViewportCommand as Cmd;
    use egui_phosphor::regular as icon;
    let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let buttons = [
        (icon::MINUS, "Minimize", Cmd::Minimized(true)),
        if max { (icon::COPY, "Restore", Cmd::Maximized(false)) } else { (icon::SQUARE, "Maximize", Cmd::Maximized(true)) },
        (icon::X, "Close", Cmd::Close),
    ];
    let (rect, _) = ui.allocate_exact_size(vec2(28.0 * 3.0, 28.0), Sense::hover());
    for (i, (ic, name, cmd)) in buttons.into_iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.left() + 28.0 * i as f32, rect.top()), vec2(28.0, 28.0));
        let r = ui.interact(cell, Id::unique("window_controls").with(i), Sense::click());
        r.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        let (fill, fg) = match (r.hovered(), name == "Close") {
            (true, true) => (pal().crit, Color32::WHITE),
            (true, false) => (pal().hover, pal().text),
            _ => (Color32::TRANSPARENT, pal().text2),
        };
        let p = ui.painter();
        p.rect_filled(cell, 7, fill);
        if focus_visible(&r) {
            p.rect_stroke(cell, 7, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
        }
        p.text(cell.center(), Align2::CENTER_CENTER, ic, regular(15.0), fg);
        if r.on_hover_text(name).clicked() {
            ui.ctx().send_viewport_cmd(cmd);
        }
    }
}

/// iOS/Windows-style switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 22.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let (enabled, state) = (ui.is_enabled(), *on);
    resp.widget_info(|| WidgetInfo::selected(Role::Switch, enabled, state, label));
    let t = ui.ctx().animate_bool_responsive(resp.id, *on);
    let p = ui.painter();
    let track = mix(if resp.hovered() { pal().track_hover } else { pal().border_hi }, pal().accent, t);
    p.rect_filled(rect, 11.0, track.gamma_multiply(if enabled { 1.0 } else { 0.4 }));
    let cx = egui::lerp(rect.left() + 11.0..=rect.right() - 11.0, t);
    // a dim knob when off and one in the track's opposite when on, so the state doesn't rest on the track alone
    let knob = mix(pal().text3, pal().on_accent, t);
    p.circle_filled(pos2(cx, rect.center().y + 1.0), 8.5, Color32::from_black_alpha(60));
    p.circle_filled(pos2(cx, rect.center().y), 8.0, if enabled { knob } else { knob.gamma_multiply(0.6) });
    if focus_visible(&resp) {
        p.rect_stroke(rect.expand(2.0), 13.0, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Segmented control; returns true when the selection changed.
pub fn segmented(ui: &mut Ui, id: &str, selected: &mut usize, options: &[&str]) -> bool {
    let font = medium(SMALL);
    let gs: Vec<_> = options.iter().map(|o| galley(ui.painter(), *o, font.clone(), pal().text)).collect();
    let widths: Vec<f32> = gs.iter().map(|g| g.size().x + 26.0).collect();
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 6.0, 32.0), Sense::hover());
    ui.painter().rect(rect, 9, pal().well, Stroke::new(1.0, pal().border), StrokeKind::Inside);
    let (mut x, mut changed) = (rect.left() + 3.0, false);
    for (i, (g, w)) in gs.into_iter().zip(widths).enumerate() {
        let seg = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(w, rect.height() - 6.0));
        let r = ui.interact(seg, Id::unique(id).with(i), Sense::click());
        if r.clicked() && *selected != i {
            *selected = i;
            changed = true;
        }
        let sel = *selected == i;
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, sel, options[i]));
        let p = ui.painter();
        if sel {
            p.rect(seg, 7, pal().raised_hi, Stroke::new(1.0, pal().border_hi), StrokeKind::Inside);
        } else if r.hovered() {
            p.rect_filled(seg, 7, pal().hover);
        }
        if focus_visible(&r) {
            p.rect_stroke(seg, 7, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
        }
        let color = if sel || r.hovered() { pal().text } else { pal().text2 };
        p.galley_with_override_text_color(seg.center() - g.size() / 2.0, g, color);
        r.on_hover_cursor(CursorIcon::PointingHand);
        x += w;
    }
    changed
}

/// How wide each of a page's part buttons is, from its label's width, and whether they carry their icons: all of one
/// width (170 or what the longest needs) where the page has the room; otherwise each as wide as it needs, with what's
/// left shared out; and in the narrowest window without icons, on all of them alike.
fn tab_widths(labels: &[f32], icon_w: f32, room: f32) -> (Vec<f32>, bool) {
    let n = labels.len().max(1) as f32;
    let equal = (labels.iter().copied().fold(0.0, f32::max) + icon_w + 36.0).max(170.0);
    if equal * n <= room {
        return (vec![equal; labels.len()], true);
    }
    let own = |extra: f32| labels.iter().map(|l| l + extra).collect::<Vec<f32>>();
    let (with, bare) = (own(icon_w + 20.0), own(20.0));
    let icons = with.iter().sum::<f32>() <= room;
    let need = if icons { with } else { bare };
    let left = room - need.iter().sum::<f32>();
    // (a page too narrow even for the names cuts them all by the same share)
    (need.iter().map(|w| if left >= 0.0 { w + left / n } else { w * room.max(0.0) / need.iter().sum::<f32>() }).collect(), icons)
}

/// The switch between a page's parts (graphics card, processor, case fans…): buttons big enough not to be missed, each
/// an icon and a name. For choosing among options inside a card there is `segmented`. True when the
/// selection changed.
pub fn tabs(ui: &mut Ui, id: &str, selected: &mut usize, options: &[(&str, &str)]) -> bool {
    const SPACE: f32 = 8.0;
    let n = options.len().max(1) as f32;
    let labels: Vec<_> = options.iter().map(|o| galley(ui.painter(), o.1, semibold(BODY), pal().text)).collect();
    let glyphs: Vec<_> = options.iter().map(|o| galley(ui.painter(), o.0, regular(19.0), pal().text)).collect();
    let icon_w = glyphs.iter().map(|g| g.size().x).fold(0.0, f32::max) + 9.0;
    let (widths, icons) = tab_widths(&labels.iter().map(|l| l.size().x).collect::<Vec<_>>(), icon_w, ui.available_width() - SPACE * (n - 1.0));
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + SPACE * (n - 1.0), 48.0), Sense::hover());
    let (enabled, mut changed) = (ui.is_enabled(), false);
    let mut left = rect.left();
    for (i, (label, glyph)) in labels.into_iter().zip(glyphs).enumerate() {
        let tab = Rect::from_min_size(pos2(left, rect.top()), vec2(widths[i], rect.height()));
        left += widths[i] + SPACE;
        let r = ui.interact(tab, Id::unique(id).with(i), Sense::click());
        if r.clicked() && *selected != i {
            *selected = i;
            changed = true;
        }
        let sel = *selected == i;
        r.widget_info(|| WidgetInfo::selected(Role::RadioButton, enabled, sel, options[i].1));
        let hov = r.hovered() && enabled;
        let (fill, line, ink) = match (sel, hov) {
            // egui fades what's disabled: the accent faded would swallow its label, so an outline marks the part shown
            _ if !enabled => (if sel { pal().raised_hi } else { Color32::TRANSPARENT }, if sel { pal().text } else { pal().border }, pal().text),
            (true, _) => (pal().accent, Color32::TRANSPARENT, pal().on_accent),
            (_, true) => (pal().raised_hi, pal().border_hi, pal().text),
            _ => (pal().raised, pal().border_hi, pal().text),
        };
        let p = ui.painter();
        p.rect(tab, 10, fill, Stroke::new(1.0, line), StrokeKind::Inside);
        if focus_visible(&r) {
            p.rect_stroke(tab.expand(2.0), 12, Stroke::new(2.0, pal().accent_fg), StrokeKind::Outside);
        }
        let x = tab.center().x - (label.size().x + if icons { icon_w } else { 0.0 }) / 2.0;
        let p = p.with_clip_rect(tab.shrink2(vec2(6.0, 0.0)).intersect(p.clip_rect()));
        if icons {
            p.galley_with_override_text_color(pos2(x, tab.center().y - glyph.size().y / 2.0), glyph, ink);
        }
        p.galley_with_override_text_color(pos2(if icons { x + icon_w } else { x.max(tab.left() + 6.0) }, tab.center().y - label.size().y / 2.0), label, ink);
        if enabled {
            r.on_hover_cursor(CursorIcon::PointingHand);
        }
    }
    changed
}

/// A title that opens and closes what's under it, for what isn't needed at every visit.
pub fn fold(ui: &mut Ui, open: &mut bool, title: &str, add: impl FnOnce(&mut Ui)) {
    let g = galley(ui.painter(), title, medium(BODY), pal().text);
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    if resp.clicked() {
        *open = !*open;
        resp.mark_changed();
    }
    let (enabled, state) = (ui.is_enabled(), *open);
    resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, state, title));
    let p = ui.painter();
    let ink = if resp.hovered() { pal().text } else { pal().text2 };
    p.text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, if state { egui_phosphor::regular::CARET_DOWN } else { egui_phosphor::regular::CARET_RIGHT }, regular(14.0), ink);
    p.galley_with_override_text_color(pos2(rect.left() + 22.0, rect.center().y - g.size().y / 2.0), g, ink);
    if focus_visible(&resp) {
        p.rect_stroke(rect, 7, Stroke::new(2.0, pal().accent_fg), StrokeKind::Inside);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand);
    if state {
        add(ui);
    }
}

/// Horizontal slider with an optional tick at the stock value. Arrow keys step, Shift steps ×10.
pub fn slider(ui: &mut Ui, value: &mut i64, range: (i64, i64), step: i64, stock: Option<i64>, label: &str) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
    let (lo, hi) = range;
    let rail = Rect::from_center_size(rect.center(), vec2(rect.width() - 20.0, 4.0));
    let frac = |v: i64| if hi > lo { (v - lo) as f32 / (hi - lo) as f32 } else { 0.0 };
    let snap = |v: i64| (lo + ((v - lo) as f64 / step as f64).round() as i64 * step).clamp(lo, hi);
    let before = *value;
    if let Some(ptr) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.clicked()) {
        let t = ((ptr.x - rail.left()) / rail.width()).clamp(0.0, 1.0);
        *value = snap(lo + ((hi - lo) as f32 * t).round() as i64);
    }
    if resp.has_focus() {
        // the arrows are the slider's: egui would also move the focus to the next control in that direction
        ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
        let mult = if ui.input(|i| i.modifiers.shift) { 10 } else { 1 };
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp) {
                *value = (*value + step * mult).min(hi);
            }
            if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown) {
                *value = (*value - step * mult).max(lo);
            }
        });
    }
    if *value != before {
        resp.mark_changed();
    }
    let (enabled, v) = (ui.is_enabled(), *value);
    resp.widget_info(|| WidgetInfo::slider(enabled, v as f64, label));
    let p = ui.painter();
    p.rect_filled(rail, 2.0, pal().border_hi);
    let kx = rail.left() + rail.width() * frac(*value);
    p.rect_filled(Rect::from_min_max(rail.min, pos2(kx, rail.bottom())), 2.0, pal().accent);
    if let Some(s) = stock.filter(|s| (lo..=hi).contains(s)) {
        let sx = rail.left() + rail.width() * frac(s);
        p.rect_filled(Rect::from_center_size(pos2(sx, rail.center().y), vec2(2.0, 12.0)), 1.0, pal().text3);
    }
    let hovered = resp.hovered() || resp.dragged();
    p.circle_filled(pos2(kx, rail.center().y + 1.0), 9.5, Color32::from_black_alpha(70));
    p.circle_filled(pos2(kx, rail.center().y), if hovered { 9.0 } else { 8.0 }, Color32::from_gray(if enabled { 245 } else { 150 }));
    if focus_visible(&resp) {
        p.circle_stroke(pos2(kx, rail.center().y), 11.0, Stroke::new(2.0, pal().accent_fg));
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// A centred dialog over a dimmed page.
pub fn modal(id: &str) -> egui::Modal {
    let frame = egui::Frame::new().fill(pal().popup).stroke(Stroke::new(1.0, pal().border_hi)).corner_radius(16).inner_margin(24);
    egui::Modal::new(egui::Id::unique(id)).frame(frame).backdrop_color(Color32::from_black_alpha(pal().scrim))
}

/// How wide `chip_at` draws `text`.
pub fn chip_width(p: &Painter, text: &str) -> f32 {
    25.0 + galley(p, text, medium(SMALL), pal().text).size().x + 12.0
}

/// A status chip with its right edge at `right_center`: the dot carries the state's colour, the text says it.
pub fn chip_at(p: &Painter, right_center: Pos2, text: &str, color: Color32) -> Rect {
    let tg = galley(p, text, medium(SMALL), pal().text);
    let w = chip_width(p, text);
    let rect = Rect::from_min_size(pos2(right_center.x - w, right_center.y - 12.0), vec2(w, 24.0));
    p.rect(rect, 12, pal().raised, Stroke::new(1.0, pal().border_hi), StrokeKind::Inside);
    p.circle_filled(pos2(rect.left() + 14.0, rect.center().y), 4.0, color);
    p.galley(pos2(rect.left() + 25.0, rect.center().y - tg.size().y / 2.0), tg, pal().text);
    rect
}

/// Muted label on the left, value on the right, on one line of a compact list.
pub fn line(p: &Painter, left: f32, right: f32, y: f32, label: &str, value: &str) {
    let vr = p.text(pos2(right, y), Align2::RIGHT_CENTER, value, medium(BODY), pal().text);
    // a long label ends in "…" before the value
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), regular(BODY), pal().text2);
    job.wrap = egui::text::TextWrapping::truncate_at_width((vr.left() - 12.0 - left).max(0.0));
    let g = p.layout_job(job);
    p.galley(pos2(left, y - g.size().y / 2.0), g, pal().text2);
}

/// Combo box caret in the icon set (egui's default is a filled triangle).
pub fn caret(ui: &Ui, rect: Rect, v: &egui::style::WidgetVisuals, _open: bool) {
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, egui_phosphor::regular::CARET_DOWN, regular(BODY), v.fg_stroke.color);
}

/// Sidebar navigation row.
pub fn nav_item(ui: &mut Ui, icon: &str, label: &str, selected: bool, hint: &str, compact: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, label));
    let p = ui.painter();
    let hov = resp.hovered();
    // the bubble grows a little as the pointer arrives and stays grown on the page you're on, so both stand out
    let grow = ui.ctx().animate_bool_with_time(resp.id.with("grow"), selected || hov, 0.12);
    let (bubble, radius) = (rect.expand2(vec2(3.0, 1.5) * grow), 9.0 + 1.5 * grow);
    if selected || hov {
        p.rect_filled(bubble, radius, if selected { pal().selected } else { pal().hover });
    }
    if focus_visible(&resp) {
        p.rect_stroke(bubble, radius, Stroke::new(2.0, pal().text2), StrokeKind::Inside);
    }
    let (ic, tc) = if selected || hov { (pal().text, pal().text) } else { (pal().text2, pal().text2) };
    if compact {
        p.text(rect.center(), Align2::CENTER_CENTER, icon, regular(19.0), ic);
        let tip = if hint.is_empty() { label.to_string() } else { format!("{label}  ·  {hint}") };
        return resp.on_hover_text(tip).on_hover_cursor(CursorIcon::PointingHand);
    }
    p.text(pos2(rect.left() + 14.0, rect.center().y), Align2::LEFT_CENTER, icon, regular(18.0), ic);
    p.text(pos2(rect.left() + 44.0, rect.center().y), Align2::LEFT_CENTER, label, medium(BODY), tc);
    if hov && !hint.is_empty() {
        p.text(pos2(rect.right() - 10.0, rect.center().y), Align2::RIGHT_CENTER, hint, regular(SMALL), pal().text3);
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Text field with a leading magnifying glass.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(egui::RichText::new(hint).color(pal().text3))
            .desired_width(width)
            .margin(egui::Margin { left: 30, right: 8, top: 7, bottom: 7 })
            .font(regular(BODY)),
    );
    ui.painter().text(pos2(resp.rect.left() + 11.0, resp.rect.center().y), Align2::LEFT_CENTER, egui_phosphor::regular::MAGNIFYING_GLASS, regular(BODY), pal().text3);
    resp
}

/// Label/value line used in information lists, with a hairline beneath.
pub fn kv(ui: &mut Ui, key: &str, value: &str, last: bool) {
    kv_colored(ui, key, value, pal().text, last);
}

/// `kv` with the value in `color`. Returns the line, for hover text, and where its value was drawn.
pub fn kv_colored(ui: &mut Ui, key: &str, value: &str, color: Color32, last: bool) -> (Response, Rect) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{key}: {value}"))); // painted text: give screen readers the line
    let p = ui.painter();
    let kr = p.text(pos2(rect.left(), rect.center().y), Align2::LEFT_CENTER, key, regular(BODY), pal().text2);
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_string(), regular(BODY), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - kr.right() - 24.0);
    let vg = p.layout_job(job);
    let (elided, vr) = (vg.elided, Rect::from_min_size(pos2(rect.right() - vg.size().x, rect.center().y - vg.size().y / 2.0), vg.size()));
    p.galley(vr.min, vg, color);
    if !last {
        p.hline(rect.x_range(), rect.bottom().round() - 0.5, Stroke::new(1.0, pal().border));
    }
    (if elided { resp.on_hover_text(value) } else { resp }, vr)
}


/// The bar along the bottom while a page has unapplied changes. Returns Some(true) for Apply, Some(false) for Discard.
pub fn save_bar(ui: &mut Ui, id: &str, text: &str, enabled: bool, discard: bool) -> Option<bool> {
    let mut out = None;
    let resp = egui::Panel::bottom(id)
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new().fill(pal().sidebar).inner_margin(egui::Margin { left: 32, right: 32, top: 12, bottom: 12 }))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(egui_phosphor::regular::PENCIL_SIMPLE).font(regular(16.0)).color(pal().accent_fg));
                ui.label(egui::RichText::new(text).font(medium(BODY)).color(pal().text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        if button(ui, Some(egui_phosphor::regular::CHECK), "Apply", Kind::Primary).clicked() {
                            out = Some(true);
                        }
                        if discard && button(ui, None, "Discard", Kind::Ghost).clicked() {
                            out = Some(false);
                        }
                    });
                });
            });
        });
    let r = resp.response.rect;
    ui.painter().hline(r.x_range(), r.top() + 0.5, Stroke::new(1.0, pal().border_hi));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `src` (premultiplied, as egui paints it) over an opaque `dst`, blended in gamma space like egui's renderer.
    fn over(src: Color32, dst: Color32) -> Color32 {
        let k = 1.0 - src.a() as f32 / 255.0;
        let c = |s: u8, d: u8| (s as f32 + d as f32 * k).round().min(255.0) as u8;
        Color32::from_rgb(c(src.r(), dst.r()), c(src.g(), dst.g()), c(src.b(), dst.b()))
    }

    /// WCAG 2 contrast ratio of two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn button_labels_stay_readable() {
        for (mode, p) in [("dark", &DARK), ("light", &LIGHT)] {
            for kind in [Kind::Primary, Kind::Secondary, Kind::Ghost, Kind::Danger, Kind::Go] {
                for (enabled, hov, down) in [(true, false, false), (true, true, false), (true, true, true), (false, false, false)] {
                    let (fill, _, fg) = button_colors(p, kind, enabled, hov, down);
                    // disabled: button() fades the fill to 0.4 and egui fades the whole button to half
                    let (fill, fg) = if enabled { (fill, fg) } else { (fill.gamma_multiply(0.2), fg.gamma_multiply(0.5)) };
                    for base in [p.card, p.bg] {
                        let behind = over(fill, base);
                        let (ratio, need) = (contrast(over(fg, behind), behind), if enabled { 4.5 } else { 3.0 });
                        assert!(ratio >= need, "{mode} {kind:?} enabled={enabled} hov={hov} down={down}: {ratio:.2}:1 < {need}:1");
                    }
                }
            }
        }
    }

    #[test]
    fn part_buttons_fit_the_page_and_carry_icons_all_or_none() {
        // the Health page's four, about as wide as they are drawn, in the narrowest window; two and three on a wide page
        let four = [124.0, 122.0, 83.0, 48.0];
        for (labels, room, icons) in [(&four[..], 600.0, true), (&four[..], 500.0, false), (&four[..], 200.0, false), (&four[..], 2240.0, true), (&four[2..], 616.0, true), (&four[..3], 608.0, true)] {
            let (w, got) = tab_widths(labels, 28.0, room);
            assert!(got == icons && w.len() == labels.len() && w.iter().sum::<f32>() <= room + 0.1, "{room}: {w:?} {got}");
            assert!(room < 400.0 || w.iter().zip(labels).all(|(w, l)| *w >= l + if icons { 48.0 } else { 20.0 }), "{room}: {w:?}");
        }
        assert_eq!(tab_widths(&four[2..], 28.0, 2240.0).0, [170.0, 170.0]);
    }

    #[test]
    fn balanced_columns_end_level_and_stay_so() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        // (the heights three cards ask for, the stretchy ones) -> the bottoms of the two columns
        let frame = |own: [f32; 3], stretch: &[usize]| {
            let mut bottoms = [0.0f32; 3];
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 900.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                balance(ui, "test", &[(1.0, &[0, 1]), (2.0, &[2])], stretch, |ui, i, extra| {
                    card_taller(ui, extra, |ui| ui.allocate_exact_size(vec2(10.0, own[i]), Sense::hover()));
                    bottoms[i] = ui.min_rect().bottom();
                });
            });
            out.textures_delta.clear();
            bottoms
        };
        for own in [[100.0, 50.0, 400.0], [100.0, 300.0, 120.0], [10.0, 10.0, 10.0]] {
            for stretch in [&[][..], &[0][..]] {
                let first = frame(own, stretch);
                assert!((first[1] - first[2]).abs() < 1.0, "{own:?}: {first:?}");
                // the taller one is only as tall as it asks for, and nothing creeps from frame to frame
                let want = (own[0] + own[1] + 4.0 * PAD + GAP).max(own[2] + 2.0 * PAD);
                assert!((first[2] - want).abs() < 6.0, "{own:?}: {first:?}, not {want}");
                assert_eq!((frame(own, stretch), frame(own, stretch)), (first, first));
            }
        }
    }

    #[test]
    fn arrow_keys_stay_with_the_slider_that_has_the_focus() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut values = [50i64, 50];
        let mut pass = |keys: &[egui::Key], focus: bool| {
            let events = keys.iter().map(|&key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }).collect();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))), events, ..Default::default() };
            let mut focused = [false; 2];
            let mut out = ctx.run_ui(input, |ui| {
                for (i, v) in values.iter_mut().enumerate() {
                    let r = slider(ui, v, (0, 100), 1, None, "Example");
                    if focus && i == 0 {
                        r.request_focus();
                    }
                    focused[i] = r.has_focus();
                }
            });
            out.textures_delta.clear();
            (values, focused)
        };
        pass(&[], false);
        pass(&[], true);
        pass(&[], false); // egui takes the filter from a control that had the focus a pass ago
        pass(&[egui::Key::ArrowDown], false);
        assert_eq!(pass(&[egui::Key::ArrowDown], false), ([48, 50], [true, false]));
        assert_eq!(pass(&[egui::Key::ArrowRight], false), ([49, 50], [true, false]));
        // Tab still leaves it
        pass(&[egui::Key::Tab], false);
        assert_eq!(pass(&[], false).1, [false, true]);
    }

    #[test]
    fn a_charts_tooltip_shadow_is_three_quarters_of_the_themes() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let hist: VecDeque<Frame> = (0..60).map(|i| Frame { t: i as f64, v: [1.0; crate::sampler::m::N] }).collect();
        let label = |v: f32| format!("{v}");
        let frame = |events| {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 300.0))), events, ..Default::default() };
            let c = Chart { id: "test", series: vec![Series { name: "A".into(), color: Color32::RED, idx: 0 }], height: 200.0, floor: Some(0.0), ceil: None, conv: |v| v, axis: &label, value: &label };
            let mut out = ctx.run_ui(input, |ui| chart(ui, &c, &hist, 59.0, 60.0));
            out.textures_delta.clear(); // dropping an output with its font upload unapplied asserts in debug builds
            out.shapes
        };
        // the pointer over the plot: the tooltip comes up with its shadow
        frame(vec![egui::Event::PointerMoved(pos2(200.0, 100.0))]);
        let alpha = frame(Vec::new()).iter().find_map(|s| if let Shape::Rect(r) = &s.shape { (r.blur_width > 0.0).then_some(r.fill.a()) } else { None });
        // the dark theme's 120 or, when another test has the light theme on, its 40
        assert!(matches!(alpha, Some(90 | 30)), "{alpha:?}");
    }
}
