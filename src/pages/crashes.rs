//! The Health page's Crashes and errors part.

use crate::app::App;
use crate::sampler::Shared;
use egui::Ui;

/// The part's own state.
#[derive(Default)]
pub struct CrashUi {}

pub fn show(_app: &mut App, _ui: &mut Ui, _data: &mut Shared) {}
