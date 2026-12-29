//! The Health page's Performance part.

use crate::app::App;
use crate::sampler::Shared;
use egui::Ui;

/// The part's own state.
#[derive(Default)]
pub struct PerfUi {}

pub fn show(_app: &mut App, _ui: &mut Ui, _data: &mut Shared) {}
