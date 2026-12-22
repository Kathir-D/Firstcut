//! The question at the first open of a folder: what one batch is, and how to rate. The answer is
//! saved with the folder, so a folder that was opened before never asks.

use egui::Label;
use firstcut_engine::model::Model;
use firstcut_engine::registry::dispatch;
use firstcut_types::{BatchingMode, RatingMode};
use serde_json::json;

use crate::theme::{self, Emphasis};

/// As wide as "Rate with", so the labels start under the title.
const LABEL: f32 = 57.0;

/// The two choices before Continue. They start from the defaults in Settings.
#[derive(Default)]
pub(crate) struct FirstOpen {
    choice: Option<(BatchingMode, RatingMode)>,
}

/// What a batch holds in each mode, in one sentence. Settings shows it too.
pub(crate) fn batching_hint(mode: BatchingMode) -> &'static str {
    match mode {
        BatchingMode::Plays => "One batch for each play, from snap to celebration.",
        BatchingMode::Bursts => "One batch for each burst of the shutter.",
    }
}

impl FirstOpen {
    pub(crate) fn show(&mut self, ctx: &egui::Context, model: &mut Model) {
        if !model.setup_pending() || model.last_error().is_some() {
            self.choice = None;
            return;
        }
        // The Return that opened the folder must not also answer the question.
        let fresh = self.choice.is_none();
        let (mut batching, mut rating) = self.choice.unwrap_or((model.settings().batching_mode, model.settings().rating_mode));
        let done = theme::dialog(ctx, "first-open", 400.0, "How do you want to cull this shoot?", |ui| {
            ui.add_space(4.0);
            theme::form_row_with(ui, LABEL, "Batch by", |cell| {
                let choices = [("Plays", None, None), ("Bursts", None, None)];
                if let Some(index) = theme::form_segments(cell, &choices, usize::from(batching == BatchingMode::Bursts)) {
                    batching = if index == 1 { BatchingMode::Bursts } else { BatchingMode::Plays };
                }
                cell.add(Label::new(theme::secondary(batching_hint(batching))).wrap());
            });
            ui.add_space(8.0);
            theme::form_row_with(ui, LABEL, "Rate with", |cell| {
                let choices = [("Stars", None, None), ("Keep", None, None)];
                if let Some(index) = theme::form_segments(cell, &choices, usize::from(rating == RatingMode::KeepNotKeep)) {
                    rating = if index == 1 { RatingMode::KeepNotKeep } else { RatingMode::Stars };
                }
                let hint = match rating {
                    RatingMode::Stars => "Give each photo 1 to 5 stars.".to_string(),
                    RatingMode::KeepNotKeep => {
                        let key = |command| model.keymap().primary_chord(command, None, rating).map(|chord| theme::chord_text(cell.ctx(), &chord));
                        match (key("keep.toggle"), key("flag.reject")) {
                            (Some(keep), Some(reject)) => format!("Press {keep} to keep a photo and {reject} to reject it."),
                            _ => "Keep or reject each photo.".to_string(),
                        }
                    }
                };
                cell.add(Label::new(theme::secondary(hint)).wrap());
            });
            theme::dialog_buttons(ui, |row| {
                theme::button(row, "Continue", Emphasis::Default, true).clicked() || (!fresh && theme::return_pressed(ctx))
            })
        });
        self.choice = Some((batching, rating));
        if done {
            let _ = dispatch(model, "folder.setUp", &json!({ "batchBy": batching.as_str(), "rateWith": rating.as_str() }));
            self.choice = None;
        }
    }
}
