//! One module per sidebar page.

pub mod bench;
pub mod cputune;
pub mod display;
pub mod drives;
pub mod games;
pub mod health;
pub mod history;
pub mod network;
pub mod overlay;
pub mod overview;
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
use crate::sampler::Shared;
use crate::theme::GAP;
use crate::widgets::{Kind, button, kv, row, segmented};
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
        }
        ui.add_space(GAP);
        sessions::game(app, ui, data, &id);
        return;
    }
    segmented(ui, "games-tab", &mut app.games.tab, &["Library", "Sessions"]);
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
