//! What each key does, in a photographer's words. One table feeds the shortcut sheet and
//! Settings → Keyboard, and a test holds it against the engine's registry, so a new command
//! cannot appear without a line here.

use egui::{Rect, RichText, UiBuilder, Vec2, pos2, vec2};
use firstcut_engine::model::Model;
use firstcut_types::RatingMode;

use crate::theme::{self, Emphasis};

/// A command and the argument its key carries.
pub(crate) type Bound = (&'static str, Option<i64>);

pub(crate) struct Row {
    pub(crate) text: &'static str,
    pub(crate) keys: &'static [Bound],
}

pub(crate) struct Group {
    pub(crate) title: &'static str,
    pub(crate) rows: &'static [Row],
}

const fn row(text: &'static str, keys: &'static [Bound]) -> Row {
    Row { text, keys }
}

pub(crate) const GROUPS: &[Group] = &[
    Group {
        title: "Move",
        rows: &[
            row("Next photo", &[("photo.next", None)]),
            row("Previous photo", &[("photo.previous", None)]),
            row("Next batch", &[("batch.next", None)]),
            row("Previous batch", &[("batch.previous", None)]),
            row("Go to batch", &[("batch.goto", None)]),
        ],
    },
    Group {
        title: "Rate",
        rows: &[
            row(
                "1 to 5 stars",
                &[("rate.stars", Some(1)), ("rate.stars", Some(2)), ("rate.stars", Some(3)), ("rate.stars", Some(4)), ("rate.stars", Some(5))],
            ),
            row(
                "Stars, then next photo",
                &[
                    ("rate.starsAndAdvance", Some(1)),
                    ("rate.starsAndAdvance", Some(2)),
                    ("rate.starsAndAdvance", Some(3)),
                    ("rate.starsAndAdvance", Some(4)),
                    ("rate.starsAndAdvance", Some(5)),
                ],
            ),
            row("Clear the stars", &[("rate.stars", Some(0))]),
            row("Pick, or remove the pick", &[("flag.pick", None), ("flag.toggle", None)]),
            row("Keep, or remove the keep", &[("keep.toggle", None)]),
            row("Keep", &[("keep.set", None)]),
            row("Not keep", &[("keep.unset", None)]),
            row("Reject", &[("flag.reject", None)]),
            row("Remove the pick or reject", &[("flag.clear", None)]),
            row("Reject whole batch", &[("batch.reject", None)]),
            row(
                "Red, yellow, green or blue label",
                &[("label.set", Some(6)), ("label.set", Some(7)), ("label.set", Some(8)), ("label.set", Some(9))],
            ),
        ],
    },
    Group {
        title: "View",
        rows: &[
            row("Loupe", &[("view.loupe", None)]),
            row("Grid of the batch", &[("view.grid", None)]),
            row("Compare 2, then 3, then off", &[("view.compare", Some(2))]),
            row("Compare 3 or 4", &[("view.compare", Some(3)), ("view.compare", Some(4))]),
            row("All batches", &[("view.batches", None)]),
            row("Zoom to 100% or fit", &[("zoom.toggle", None)]),
            row("Keep the zoom on the next photo", &[("zoom.lock.toggle", None)]),
            row("Info", &[("panel.info", None)]),
            row("Clipping", &[("overlay.clipping", None)]),
            row("Focus points", &[("overlay.af", None)]),
            row("Shoot counts", &[("hud.toggle", None)]),
            row("Full screen", &[("app.fullScreen", None)]),
        ],
    },
    Group {
        title: "Shoot",
        rows: &[
            row("Open folder", &[("file.open", None)]),
            row("Close folder", &[("file.close", None)]),
            row("Finish", &[("cull.finish", None)]),
            row("Undo", &[("edit.undo", None)]),
            row("Redo", &[("edit.redo", None)]),
            row("Auto-advance on or off", &[("settings.autoAdvance.toggle", None)]),
            row("Settings", &[("settings.open", None)]),
        ],
    },
];

/// One command by name, for a place that shows a single key (Settings → Keyboard).
pub(crate) fn command_title(command: &str, argument: Option<i64>) -> String {
    match (command, argument) {
        ("rate.stars", Some(0)) => return "Clear the stars".to_string(),
        ("rate.stars", Some(1)) => return "1 star".to_string(),
        ("rate.stars", Some(stars)) => return format!("{stars} stars"),
        ("rate.starsAndAdvance", Some(1)) => return "1 star, then next photo".to_string(),
        ("rate.starsAndAdvance", Some(stars)) => return format!("{stars} stars, then next photo"),
        ("label.set", Some(6)) => return "Red label".to_string(),
        ("label.set", Some(7)) => return "Yellow label".to_string(),
        ("label.set", Some(8)) => return "Green label".to_string(),
        ("label.set", Some(9)) => return "Blue label".to_string(),
        ("flag.toggle", _) => return "Pick, or remove the pick or reject".to_string(),
        ("view.compare", Some(3)) => return "Compare 3".to_string(),
        ("view.compare", Some(4)) => return "Compare 4".to_string(),
        _ => {}
    }
    GROUPS
        .iter()
        .flat_map(|group| group.rows)
        .find(|row| row.keys.iter().any(|(id, _)| *id == command))
        .map_or_else(|| format!("{command} (not in this version)"), |row| row.text.to_string())
}

/// The shortcut sheet. Returns true when the user closed it.
pub(crate) fn sheet(ctx: &egui::Context, model: &Model) -> bool {
    theme::dialog(ctx, "shortcuts", 800.0, "Keyboard shortcuts", |ui| {
        let gap = 32.0;
        // Room on the right for the scroll bar of a small window.
        let column = (ui.available_width() - gap - 16.0) / 2.0;
        let height = (ctx.content_rect().height() - 218.0).max(160.0);
        egui::ScrollArea::vertical().auto_shrink([false, true]).max_height(height).show(ui, |ui| {
            let top = ui.cursor().min;
            let mut bottom = top.y;
            // Rate is as long as the other three together with a little left over, so the two
            // columns come out even.
            for (side, titles) in [["Move", "Rate"].as_slice(), ["View", "Shoot"].as_slice()].into_iter().enumerate() {
                let origin = pos2(top.x + side as f32 * (column + gap), top.y);
                let area = Rect::from_min_size(origin, vec2(column, f32::INFINITY));
                let used = ui
                    .scope_builder(UiBuilder::new().max_rect(area), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for group in GROUPS.iter().filter(|group| titles.contains(&group.title)) {
                            group_rows(ui, model, group, column);
                        }
                    })
                    .response
                    .rect;
                bottom = bottom.max(used.bottom());
            }
            ui.allocate_rect(Rect::from_min_max(top, pos2(top.x + column * 2.0 + gap, bottom)), egui::Sense::hover());
        });
        let closed = theme::dialog_buttons(ui, |row| theme::button(row, "Done", Emphasis::Default, true).clicked());
        closed || theme::return_pressed(ctx)
    })
}

fn group_rows(ui: &mut egui::Ui, model: &Model, group: &Group, width: f32) {
    ui.add_space(8.0);
    ui.label(theme::strong(group.title));
    ui.add_space(4.0);
    // Only the keys that work now: P picks in Stars mode and keeps in Keep mode.
    let mode = model.settings().rating_mode;
    // Keep mode is about P and X, so its stars and picks come last.
    let is_late = |row: &&Row| mode == RatingMode::KeepNotKeep && row.keys.iter().any(|(id, _)| id.starts_with("rate.") || *id == "flag.toggle");
    for row in group.rows.iter().filter(|row| !is_late(row)).chain(group.rows.iter().filter(is_late)) {
        let mut chords = Vec::new();
        for (command, argument) in row.keys {
            for binding in model.keymap().bindings.iter().filter(|binding| binding.is_command(command, *argument) && binding.applies(mode)) {
                let text = theme::chord_text(ui.ctx(), &binding.chord());
                if !chords.contains(&text) {
                    chords.push(text);
                }
            }
        }
        // A second chord that differs only by the keypad's Return reads as the same key.
        chords.truncate(5);
        if chords.is_empty() {
            continue;
        }
        key_line(ui, width, row.text, &chords);
    }
    if group.title == "Shoot" {
        // Not a command of the keymap: the window itself listens for this key.
        key_line(ui, width, "Keyboard shortcuts", &["?".to_string()]);
    }
    ui.label(RichText::new("").size(4.0));
}

fn key_line(ui: &mut egui::Ui, width: f32, text: &str, chords: &[String]) {
    ui.allocate_ui_with_layout(vec2(width, 26.0), egui::Layout::left_to_right(egui::Align::Center), |line| {
        line.set_min_width(width);
        line.label(theme::body(text));
        line.with_layout(egui::Layout::right_to_left(egui::Align::Center), |line| {
            line.spacing_mut().item_spacing = Vec2::splat(4.0);
            for chord in chords.iter().rev() {
                theme::keycap(line, chord);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use firstcut_engine::keymap::Keymap;
    use firstcut_engine::registry::REGISTRY;

    fn is_listed(command: &str) -> bool {
        GROUPS.iter().flat_map(|group| group.rows).flat_map(|row| row.keys).any(|(id, _)| *id == command)
    }

    #[test]
    fn every_command_a_key_can_run_has_a_line() {
        for command in REGISTRY.iter().filter(|command| command.params.is_empty()) {
            // The sheet's own buttons and the queries a script asks: no key makes sense for them.
            let exempt =
                command.id.starts_with("finish.") || command.id.starts_with("engine.") || ["error.dismiss", "file.recents"].contains(&command.id);
            assert!(exempt || is_listed(command.id), "{} has no line in the shortcut sheet", command.id);
        }
    }

    #[test]
    fn every_default_key_has_a_line() {
        for binding in &Keymap::defaults().bindings {
            let listed = GROUPS.iter().flat_map(|group| group.rows).any(|row| row.keys.contains(&(binding.command.as_str(), binding.argument)));
            assert!(listed, "{} {:?} is bound but not in the shortcut sheet", binding.command, binding.argument);
        }
    }
}
