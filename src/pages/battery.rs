//! The Health page's Battery part: what each battery reports and what Cinder works out from it, kept apart; its charge
//! over the last days; and how its full charge, wear and use went for as long as Cinder has watched.

use super::health::{NONE, boxed, graph, notice, para, read_age};
use super::kv_rows;
use crate::app::App;
use crate::battery::{Battery, Figure, KEEP_LEVELS, SLOT_S, Status, usage};
use crate::health::{date, day_of};
use crate::sampler::Shared;
use crate::theme::*;
use crate::widgets::*;
use egui::{Label, Rect, RichText, Ui};
use egui_phosphor::regular as icon;

/// The charge graph's ranges, in slots of ten minutes.
const RANGES: [(&str, usize); 2] = [("24 hours", 144), ("7 days", KEEP_LEVELS)];

/// The part's own state.
#[derive(Default)]
pub struct BatteryUi {
    range: usize,
}

pub fn show(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    crate::battery::wanted();
    let (now, offset) = crate::history::clock();
    page(&mut app.health_ui.battery, ui, &data.batteries, data.now.on_battery, app.settings.fahrenheit, (now, offset));
}

/// "3 h 12 min", "12 min".
fn time(secs: f32) -> String {
    let min = (secs / 60.0).round() as u32;
    if min < 60 { format!("{min} min") } else { format!("{} h {} min", min / 60, min % 60) }
}

/// Draws the part; gives each card's outline.
fn page(state: &mut BatteryUi, ui: &mut Ui, batteries: &[Battery], on_battery: Option<bool>, f: bool, clock: (u64, i64)) -> Vec<Rect> {
    let mut cards = Vec::new();
    for problem in batteries.first().map_or(&[][..], |b| &b.problems) {
        boxed(ui, &mut cards, |ui| notice(ui, icon::WARNING, pal().warn, problem));
        ui.add_space(GAP);
    }
    for (n, b) in batteries.iter().enumerate() {
        if n > 0 {
            ui.add_space(GAP);
        }
        let name = if batteries.len() > 1 { format!("Battery {}", n + 1) } else { "Battery".into() };
        one(state, ui, &mut cards, b, (&name, n), on_battery, f, clock);
    }
    cards
}

#[allow(clippy::too_many_arguments)]
fn one(state: &mut BatteryUi, ui: &mut Ui, cards: &mut Vec<Rect>, b: &Battery, (name, n): (&str, usize), on_battery: Option<bool>, f: bool, (now, offset): (u64, i64)) {
    let r = &b.reading;
    let who = [r.maker.as_str(), r.model.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let small = |ui: &mut Ui, text: &str| ui.add(Label::new(RichText::new(text).font(regular(SMALL)).color(pal().text3)).wrap());
    boxed(ui, cards, |ui| {
        let glyph = match (r.status, r.pct) {
            (Status::Charging, _) => icon::BATTERY_CHARGING,
            (_, Some(p)) if p.v < 20.0 => icon::BATTERY_LOW,
            (_, Some(p)) if p.v < 70.0 => icon::BATTERY_MEDIUM,
            _ => icon::BATTERY_HIGH,
        };
        card_title(ui, glyph, name, &who);
        if let Some((state, why)) = r.gap.words() {
            notice(ui, icon::INFO, pal().text2, &format!("{state}: {why}"));
            return;
        }
        let charge = r.pct.map_or("Charge not reported".into(), |p| format!("{:.0}% charged", p.v));
        let state = if r.status == Status::Unknown { "status not reported".into() } else { r.status.words().to_lowercase() };
        let power = match on_battery {
            Some(true) => ". The PC runs on battery",
            Some(false) => ". The PC is plugged in",
            None => "",
        };
        ui.add(Label::new(RichText::new(format!("{charge}, {state}{power}.")).font(medium(BODY)).color(pal().text)).wrap());
        small(ui, &format!("Read {}.", read_age(r.at, now).0));
    });
    if r.gap.words().is_some() {
        return;
    }
    ui.add_space(GAP);

    // each figure in the card of who it is from: some batteries report what Cinder has to work out for others
    // (a battery that counts current holds a few Ah: a tenth is too coarse there)
    let capacity = |v: f32| format!("{v:.*} {}", if r.unit == "Ah" { 2 } else { 1 }, r.unit);
    let amount = |v: Option<f32>| v.filter(|_| !r.unit.is_empty()).map_or(NONE.into(), capacity);
    let some = |s: &str| if s.is_empty() { NONE.to_string() } else { s.to_string() };
    let mut own: Vec<(&str, String)> = vec![("Maker", some(&r.maker)), ("Model", some(&r.model)), ("Design capacity", amount(r.design)), ("Full-charge capacity", amount(r.full)), ("Energy left", amount(r.now))];
    if r.unit == "Ah" {
        own[4].0 = "Capacity left";
    }
    let mut ours: Vec<(&str, String)> = vec![
        ("Wear", r.wear().map_or("Not known".into(), |w| format!("{w:.1}%"))),
        ("Full charge compared with new", r.kept().map_or("Not known".into(), |k| format!("{k:.1}%"))),
    ];
    let mut either = |label: &'static str, figure: Option<Figure>, missing: &str, text: &dyn Fn(f32) -> String| {
        let row = (label, figure.map_or(missing.to_string(), |x| text(x.v)));
        if figure.is_some_and(|x| x.calculated) { ours.push(row) } else { own.push(row) }
    };
    let watts = |w: f32| format!("{w:.1} W");
    either("Charge", r.pct, NONE, &|p| format!("{p:.0}%"));
    either("Voltage", r.volts.map(crate::battery::reported), NONE, &|v| format!("{v:.2} V"));
    either("Status", None, r.status.words(), &watts);
    match r.status {
        // which way it flows isn't known
        Status::Unknown => either("Power", r.watts, NONE, &watts),
        s => {
            either("Charge rate", r.watts.filter(|_| s == Status::Charging), if s == Status::Charging { NONE } else { "Not charging" }, &watts);
            either("Discharge rate", r.watts.filter(|_| s == Status::Discharging), if s == Status::Discharging { NONE } else { "Not discharging" }, &watts);
        }
    }
    match r.status {
        Status::Charging => either("Time until full", r.left_s, NONE, &time),
        Status::Discharging => either("Time left", r.left_s, NONE, &time),
        _ => either("Time left", None, "Shown while on battery", &time),
    }
    if let Some(c) = r.temp_c {
        own.push(("Temperature", temp(c, f)));
    }
    if let Some(c) = r.cycles {
        own.push(("Charge cycles", c.to_string()));
    }
    let missing: Vec<&str> = [("its temperature", r.temp_c.is_none()), ("its charge cycles", r.cycles.is_none())].into_iter().filter(|m| m.1).map(|m| m.0).collect();
    let theirs = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::BATTERY_FULL, "Reported by the battery", "");
            kv_rows(ui, &own);
            if !missing.is_empty() {
                ui.add_space(8.0);
                para(ui, &format!("This battery doesn't report {}.", missing.join(" or ")));
            }
        });
    };
    let worked_out = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::CALCULATOR, "Calculated by Cinder", "");
            kv_rows(ui, &ours);
            ui.add_space(8.0);
            para(ui, match r.kept() {
                None => "Wear is how much less the battery holds than when it was new. It takes both the design and the full-charge capacity, and this battery doesn't report both.",
                Some(k) if k >= 100.0 => "Wear is how much less the battery holds than when it was new. This one holds its full design capacity or more, as new ones often do.",
                Some(_) => "Wear is how much less the battery holds than when it was new: (design capacity - full-charge capacity) / design capacity. The battery estimates its full charge itself, so the figure can move up and down a little.",
            });
        });
    };
    let today = day_of(now, offset);
    let used = usage(&b.days, today);
    let habits = |ui: &mut Ui, cards: &mut Vec<Rect>| {
        boxed(ui, cards, |ui| {
            card_title(ui, icon::CLOCK_COUNTER_CLOCKWISE, "Use", "while Cinder was open");
            let Some(u) = &used else {
                para(ui, "Nothing is recorded for this battery yet.");
                return;
            };
            let days = |n: u32| format!("{n} day{}", if n == 1 { "" } else { "s" });
            let share = if u.watched_s >= 3600 { format!(" ({:.0}% of the time)", u.battery_s as f64 / u.watched_s as f64 * 100.0) } else { String::new() };
            kv_rows(ui, &[
                ("Charged", u.charges_a_week.map_or(format!("Known after 7 days, {} so far", days(u.span)), |c| format!("{c:.1} times a week"))),
                ("Time on battery", format!("{}{share}", time(u.battery_s as f32))),
                ("Used on battery", format!("{:.1} full charges", u.used / 100.0)),
                ("Watched since", format!("{} ({})", date(u.since), days(u.span))),
                ("Watched for", time(u.watched_s as f32)),
            ]);
            ui.add_space(8.0);
            para(ui, "A charge counts once the level has risen by 3 points. Charges and use while Cinder was closed or the PC was off can be missing.");
        });
    };
    if ui.available_width() >= 900.0 {
        ui.spacing_mut().item_spacing.x = GAP;
        ui.columns(2, |c| {
            theirs(&mut c[0], cards);
            worked_out(&mut c[1], cards);
            c[1].add_space(GAP);
            habits(&mut c[1], cards);
        });
    } else {
        theirs(ui, cards);
        ui.add_space(GAP);
        worked_out(ui, cards);
        ui.add_space(GAP);
        habits(ui, cards);
    }
    ui.add_space(GAP);
    boxed(ui, cards, |ui| {
        card_title(ui, icon::CHART_LINE, "Charge level", "");
        segmented(ui, &format!("battery-range-{n}"), &mut state.range, &RANGES.map(|r| r.0));
        ui.add_space(8.0);
        let (what, slots) = RANGES[state.range.min(RANGES.len() - 1)];
        match levels(&b.levels, now, slots) {
            Some(vals) => {
                graph(ui, &vals, &format!("Charge over the last {what}"), |v| format!("{v:.0}%"), pal().text2);
                small(ui, &format!("The last {what}, a point every ten minutes. Gaps are times Cinder wasn't open or the PC slept."));
            }
            None => {
                small(ui, "No graph yet: Cinder keeps a point every ten minutes while it is open, and needs two in a row.");
            }
        }
    });
    ui.add_space(GAP);
    boxed(ui, cards, |ui| {
        card_title(ui, icon::TREND_DOWN, "Full charge and wear over time", "");
        let mut drawn = false;
        let mut over = |ui: &mut Ui, what: &str, vals: Vec<(u32, f32)>, label: &dyn Fn(f32) -> String| {
            let [first, .., last] = vals[..] else { return };
            graph(ui, &vals.iter().map(|v| v.1).collect::<Vec<_>>(), &format!("{what} over time"), label, pal().text2);
            small(ui, &format!("{what}, {} to {}: from {} to {}", date(first.0), date(last.0), label(first.1), label(last.1)));
            drawn = true;
        };
        over(ui, "Full-charge capacity", b.days.iter().filter_map(|d| Some((d.day, d.full?))).collect(), &capacity);
        over(ui, "Wear", b.days.iter().filter_map(|d| Some((d.day, d.wear?))).collect(), &|v| format!("{v:.1}%"));
        if !drawn {
            small(ui, if r.full.is_some() { "Cinder keeps one reading a day: the graphs start once it has two days." } else { "This battery doesn't report its full-charge capacity, so there is nothing to follow." });
        }
    });
}

/// The kept charge levels of the last `slots` slots of ten minutes up to `now`, evenly spaced, NaN where there is none;
/// None when no two are side by side.
fn levels(kept: &[(u32, u8)], now: u64, slots: usize) -> Option<Vec<f32>> {
    let first = (now / SLOT_S) as i64 + 1 - slots as i64;
    let mut vals = vec![f32::NAN; slots];
    for (slot, pct) in kept {
        if let Some(v) = usize::try_from(*slot as i64 - first).ok().and_then(|i| vals.get_mut(i)) {
            *v = *pct as f32;
        }
    }
    vals.windows(2).any(|w| w[0].is_finite() && w[1].is_finite()).then_some(vals)
}

/// Made-up batteries for the screenshots: a worn one in use, and with `two` a second that reports little and one that
/// couldn't be read.
#[cfg(test)]
pub fn demo(app: &mut App, data: &mut Shared, two: bool) {
    data.batteries = crate::battery::demo(crate::tune::unix_now());
    data.batteries.truncate(if two { 3 } else { 1 });
    data.now.on_battery = Some(true);
    app.health_ui.section = super::health::Section::Battery;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::{Reading, demo as batteries, reported};
    use egui::{Pos2, Shape, vec2};

    const NOW: u64 = 1_800_000_000;

    fn draw(width: f32, state: &mut BatteryUi, b: &[Battery], on: Option<bool>) -> Vec<String> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
        ctx.run_ui(input(), |ui| drop(page(state, ui, b, on, false, (NOW, 0)))).textures_delta.clear();
        let mut cards = Vec::new();
        let mut out = ctx.run_ui(input(), |ui| cards = page(state, ui, b, on, false, (NOW, 0)));
        out.textures_delta.clear();
        let texts: Vec<(String, Rect)> = out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some((t.galley.text().to_string(), t.visual_bounding_rect())) } else { None }).filter(|t| !t.0.trim().is_empty()).collect();
        for (text, r) in &texts {
            assert!(cards.iter().any(|c| c.shrink(PAD - 2.0).contains_rect(*r)), "{width}: {text:?} at {r:?} is outside every card");
        }
        texts.into_iter().map(|t| t.0).collect()
    }

    #[test]
    fn a_battery_shows_what_it_reports_apart_from_what_is_worked_out() {
        let all = batteries(NOW);
        for width in [624.0, 1100.0, 2264.0] {
            let t = draw(width, &mut BatteryUi::default(), &all[..1], Some(true));
            for what in ["Battery", "Example Maker EX-90", "62% charged, discharging. The PC runs on battery.", "Read just now.", "Reported by the battery", "Calculated by Cinder", "90.0 Wh", "74.7 Wh", "46.3 Wh", "15.42 V", "18.6 W", "Not charging", "31 °C", "212", "17.0%", "83.0%", "2 h 29 min", "Charge level", "Full-charge capacity, Sep 18, 2026 to Jan 15, 2027: from 78.0 Wh to 74.7 Wh"] {
                assert!(t.iter().any(|x| x == what), "{width}: {what} in {t:?}");
            }
            assert!(t.iter().any(|x| x == "120 days" || x.contains("(120 days)")) && t.iter().any(|x| x.contains("times a week")) && !t.iter().any(|x| x.contains("example-1") || x.contains("doesn't report")), "{t:?}");
            // two batteries that say little and one that couldn't be read: worded, never 0
            let t = draw(width, &mut BatteryUi { range: 1 }, &all, None);
            for what in ["Battery 1", "Battery 2", "Battery 3", "Needs more rights: Windows doesn't let this account read the battery.", "3.05 Ah", "This battery doesn't report its temperature or its charge cycles.", "0.0%", "100% charged, full.", "Nothing is recorded for this battery yet."] {
                assert!(t.iter().any(|x| x == what), "{width}: {what} in {t:?}");
            }
        }
    }

    #[test]
    fn what_is_missing_is_said() {
        let bare = Battery { reading: Reading { key: "k".into(), at: NOW, status: Status::Discharging, ..Default::default() }, problems: vec!["The saved battery history couldn't be read (expected value at line 1 column 1), so it starts again from today. The old file was kept as /home/alex/.config/cinder/battery-health.bad.json.".into()], ..Default::default() };
        for width in [624.0, 1100.0] {
            let t = draw(width, &mut BatteryUi::default(), std::slice::from_ref(&bare), None);
            assert!(t.iter().filter(|x| *x == NONE).count() >= 8 && t.iter().filter(|x| *x == "Not known").count() == 2 && t.iter().any(|x| x.starts_with("The saved battery history couldn't be read")), "{t:?}");
            assert!(t.iter().any(|x| x == "Charge not reported, discharging.") && !t.iter().any(|x| x.starts_with("0")), "{t:?}");
        }
        // it flows, but which way isn't known: a power, not a rate of either kind
        let odd = Battery { reading: Reading { watts: Some(reported(7.5)), status: Status::Unknown, ..bare.reading.clone() }, ..Default::default() };
        let t = draw(624.0, &mut BatteryUi::default(), &[odd], None);
        assert!(t.iter().any(|x| x == "Power") && t.iter().any(|x| x == "7.5 W") && !t.iter().any(|x| x.contains("harge rate")), "{t:?}");
        assert!(draw(624.0, &mut BatteryUi::default(), &[], None).is_empty(), "no battery, no card");
        // a long name stays in its card
        let long = Battery { reading: Reading { maker: "M".repeat(64), model: "W".repeat(64), ..bare.reading }, ..Default::default() };
        draw(624.0, &mut BatteryUi::default(), &[long], Some(false));
    }

    #[test]
    fn levels_keep_their_place_in_time() {
        let slot = (NOW / SLOT_S) as u32;
        let v = levels(&[(slot - 200, 10), (slot - 143, 20), (slot - 3, 30), (slot - 2, 31), (slot, 33), (slot + 4, 99)], NOW, 144).unwrap();
        assert_eq!((v.len(), v[0], v[140], v[141], v[142].is_nan(), v[143], v.iter().filter(|x| x.is_finite()).count()), (144, 20.0, 30.0, 31.0, true, 33.0, 4));
        assert!(levels(&[(slot, 50)], NOW, 144).is_none() && levels(&[(slot - 2, 50), (slot, 50)], NOW, 144).is_none() && levels(&[], NOW, 1008).is_none());
        assert_eq!([time(20.0), time(3540.0), time(11_520.0)], ["0 min", "59 min", "3 h 12 min"]);
    }
}
