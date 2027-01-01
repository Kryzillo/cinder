//! One module per sidebar page.

pub mod battery;
pub mod bench;
pub mod cputune;
pub mod crashes;
pub mod display;
pub mod drives;
pub mod games;
pub mod health;
pub mod history;
pub mod network;
pub mod overlay;
pub mod overview;
pub mod perfhealth;
pub mod performance;
pub mod prefs;
pub mod processes;
pub mod sensors;
pub mod sessions;
pub mod storage;
pub mod stress;
pub mod system;
pub mod tuning;
pub mod update;

use crate::app::App;
use crate::health::Gap;
use crate::sampler::{Reading, Shared, m};
use crate::theme::GAP;
use crate::widgets::{Kind, button, kv, row, tabs};
use egui::{Rect, Ui};
use egui_phosphor::regular as icon;

/// The Games page's own state: its tab, and the game whose history is open in place of the tabs (its library id;
/// the Library tab sets it when a game is clicked).
#[derive(Default)]
pub struct GamesUi {
    pub tab: usize,
    pub open: Option<String>,
}

/// The Games page: Library | Sessions (games.rs, sessions.rs), or one game's history with the way back above it.
pub fn games_page(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    if let Some(id) = app.games.open.clone() {
        if button(ui, Some(icon::ARROW_LEFT), "Back to Games", Kind::Ghost).clicked() {
            app.games.open = None;
            if app.games.tab == 1 {
                app.sessions_ui.back(data);
            }
        }
        ui.add_space(GAP);
        sessions::game(app, ui, data, &id);
        return;
    }
    tabs(ui, "games-tab", &mut app.games.tab, &[(icon::BOOKS, "Library"), (icon::CLOCK_COUNTER_CLOCKWISE, "Sessions")]);
    ui.add_space(GAP);
    match app.games.tab {
        0 => games::show(app, ui, data),
        _ => sessions::show(app, ui, data),
    }
}

/// The Games page's header buttons: those of what's shown.
pub fn games_header(app: &mut App, ui: &mut Ui, data: &mut Shared) {
    if app.games.open.is_none() && app.games.tab == 0 { games::header_actions(app, ui, data) } else { sessions::header_actions(app, ui, data) }
}

/// `n` equal cards side by side when there's room, otherwise stacked.
pub fn cols(ui: &mut Ui, h: f32, n: usize, min_w: f32) -> Vec<Rect> {
    if ui.available_width() >= min_w * n as f32 {
        return row(ui, h, &vec![1.0; n]);
    }
    (0..n)
        .map(|i| {
            if i > 0 {
                ui.add_space(GAP);
            }
            row(ui, h, &[1.0])[0]
        })
        .collect()
}

/// Whether the board's fan header `n` has a fan: a header with none reads 0 RPM too, so only one that turns, has turned
/// since Cinder started or that the background service drives counts.
pub fn has_fan(data: &Shared, n: u8) -> bool {
    let k = m::FAN1 + n as usize - 1;
    let driven = || data.fans().is_some_and(|h| h["fans"].get(n.to_string()).is_some());
    data.now.v[k].is_finite() && (data.now.v[k] > 0.0 || data.fan_turned[n as usize - 1] || driven())
}

/// What a fan card says when it has no fan to list: Cinder charts the graphics card's and those of one of
/// the board's chips, and any other chip's are only among the sensors. Where the case fans are missing for want of a part that Settings sets up
/// (Windows' hardware service), or because that part failed, it points there, as the temperature and power beside
/// it do.
pub fn no_fans(data: &Shared) -> &'static str {
    let reads = |n: &u8| data.now.v[m::FAN1 + *n as usize - 1].is_finite();
    if data.info.fan_headers.iter().any(reads) && !data.sensors.iter().any(|s| s.unit == "RPM" && s.value > 0.0) {
        return "No fan reports a speed right now"; // 0 RPM on each header: none turns, or none has a speed wire
    }
    if data.sensors.iter().any(|s| s.unit == "RPM" && s.value.is_finite()) {
        "Fans are on the Sensors page"
    } else if matches!(data.info.gap(Reading::CaseFans), Gap::Restricted(_) | Gap::Failed(_)) {
        "No fan speeds: see Settings"
    } else {
        "No fan speeds reported"
    }
}

/// Label/value lines with hairlines between them (the System, Display and Network pages).
pub fn kv_rows(ui: &mut Ui, rows: &[(&str, String)]) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for (n, (k, v)) in rows.iter().enumerate() {
        kv(ui, k, v, n + 1 == rows.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Shape, vec2};

    /// What a page draws through the real `App`, as text.
    pub fn texts(ctx: &egui::Context, app: &mut App, page: fn(&mut App, &mut Ui, &mut Shared)) -> Vec<String> {
        let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 4000.0))), ..Default::default() };
        let mut data = Shared::default();
        // dropping an output with its font upload unapplied asserts in debug builds
        ctx.run_ui(input(), |ui| page(app, ui, &mut data)).textures_delta.clear();
        let mut out = ctx.run_ui(input(), |ui| page(app, ui, &mut data));
        out.textures_delta.clear();
        out.shapes.iter().filter_map(|s| if let Shape::Text(t) = &s.shape { Some(t.galley.text().to_string()) } else { None }).collect()
    }

    /// Draws a page `width` wide and checks that every text over a card lies within its padding (give or take an axis
    /// label's half) and that no card overlaps another or leaves the page. Returns the cards.
    pub fn held(ctx: &egui::Context, app: &mut App, data: &mut Shared, page: fn(&mut App, &mut Ui, &mut Shared), width: f32) -> Vec<Rect> {
        use crate::theme::{PAD, pal};
        let mut out = None;
        for _ in 0..2 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 6000.0))), ..Default::default() };
            let mut o = ctx.run_ui(input, |ui| page(app, ui, data));
            o.textures_delta.clear();
            out = Some(o);
        }
        let shapes = out.unwrap().shapes;
        let cards: Vec<Rect> = shapes.iter().filter_map(|s| if let Shape::Rect(r) = &s.shape { (r.fill == pal().card && r.rect.width() > 200.0).then_some(r.rect) } else { None }).collect();
        assert!(!cards.is_empty());
        for (i, c) in cards.iter().enumerate() {
            assert!(c.left() >= -0.5 && c.right() <= width + 0.5, "{width}: {c:?} leaves the page");
            assert!(cards[..i].iter().all(|o| !o.shrink(1.0).intersects(*c)), "{width}: {c:?} overlaps another of {cards:?}");
        }
        for s in &shapes {
            if let Shape::Text(t) = &s.shape
                && !t.galley.text().trim().is_empty()
            {
                let r = t.visual_bounding_rect().intersect(s.clip_rect);
                assert!(cards.iter().filter(|c| c.contains(r.center())).all(|c| c.shrink(PAD - 6.0).contains_rect(r)), "{width}: {:?} at {r:?} is outside its card", t.galley.text());
            }
        }
        cards
    }

    #[test]
    fn fans_only_the_sensors_page_has_arent_called_unreported() {
        use crate::sampler::Sensor;
        let mut data = Shared::default();
        data.sensors = vec![Sensor::new("thinkpad", "Fan 1", "RPM"), Sensor { value: 55.0, ..Sensor::new("thinkpad", "Temperature 1", "°C") }];
        assert_eq!(no_fans(&data), "No fan speeds reported", "the fan's file has no reading");
        // case fans that only need Windows' hardware service set up, or whose service failed: where to look
        for gap in [Gap::Restricted("Needs Cinder's hardware service.".into()), Gap::Failed("PawnIO didn't take its module on this PC.".into())] {
            data.info.gaps = vec![(Reading::CaseFans, gap)];
            assert_eq!(no_fans(&data), "No fan speeds: see Settings");
        }
        // a PC that simply has none to read (another fan chip, no chip) is told nothing Settings can't give
        data.info.gaps = vec![(Reading::CaseFans, Gap::Unsupported("This PC shows no fan chip.".into()))];
        assert_eq!(no_fans(&data), "No fan speeds reported");
        data.sensors[0].value = 2400.0;
        assert_eq!(no_fans(&data), "Fans are on the Sensors page");
        // the board's headers all read 0 RPM: another chip may still have a fan that turns
        (data.info.fan_headers, data.now.v[m::FAN1]) = (vec![1], 0.0);
        assert_eq!(no_fans(&data), "Fans are on the Sensors page");
        data.sensors[0].value = 0.0;
        assert_eq!(no_fans(&data), "No fan reports a speed right now", "a fan without a speed wire may still turn");
    }

    #[test]
    fn a_fan_that_stopped_is_still_there_and_an_empty_header_isnt() {
        let mut data = Shared::default();
        let rpm = |fans: [f32; 4]| {
            let mut s = crate::sampler::Sample::default();
            s.v[m::FAN1..m::FAN1 + 4].copy_from_slice(&fans);
            s
        };
        data.helper = Some(serde_json::json!({"fans": {"3": 40, "5": 40}}));
        data.push(rpm([900.0, 900.0, 0.0, 0.0]));
        data.push(rpm([900.0, 0.0, 0.0, 0.0])); // fan 2 has stopped, and nothing is plugged into header 4
        let listed = [true, true, true, false, false];
        assert_eq!([1, 2, 3, 4, 5].map(|n| has_fan(&data, n)), listed, "header 5 can't be read");
        data.reset_stats();
        data.push(rpm([900.0, 0.0, 0.0, 0.0]));
        assert_eq!([1, 2, 3, 4, 5].map(|n| has_fan(&data, n)), listed, "Reset peaks doesn't hide the stopped fan");
    }

    #[test]
    fn the_games_page_has_its_tabs_and_a_way_back_from_a_game() {
        let ctx = egui::Context::default();
        let mut app = App::build(&ctx, false, None);
        let has = |drawn: &[String], what: &str| drawn.iter().any(|t| t == what);
        for tab in 0..2 {
            app.games.tab = tab;
            let drawn = texts(&ctx, &mut app, games_page);
            assert!(has(&drawn, "Library") && has(&drawn, "Sessions") && !has(&drawn, "Back to Games"), "{drawn:?}");
            texts(&ctx, &mut app, games_header);
        }
        // a game's history takes the tabs' place, with the way back above it. (A game the library has: what the view
        // does for one it doesn't know, or whether it ever closes itself, is sessions.rs's to decide.)
        app.lib.lock().unwrap().games.push(crate::games::Game { id: "example-racing-4".into(), name: "Example Racing 4".into(), ..Default::default() });
        app.games.open = Some("example-racing-4".into());
        let drawn = texts(&ctx, &mut app, games_page);
        assert!(has(&drawn, "Back to Games"), "{drawn:?}");
        texts(&ctx, &mut app, games_header);
        assert_eq!(app.games.tab, 1, "drawing doesn't switch tabs");
    }
}
