//! One module per sidebar page.

pub mod display;
pub mod drives;
pub mod network;
pub mod overlay;
pub mod overview;
pub mod performance;
pub mod prefs;
pub mod processes;
pub mod sensors;
pub mod system;
pub mod tuning;

use crate::theme::GAP;
use crate::widgets::{kv, row};
use egui::{Rect, Ui};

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
