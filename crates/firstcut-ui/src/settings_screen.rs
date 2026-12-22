//! Settings: General, Keyboard, Viewer, Metadata and Performance (todo.md §9.7).
//!
//! Every control applies immediately and persists through the model's setters, which write
//! `settings.json` in one temp-file-and-rename; there is no OK or Cancel, only Done. The engine
//! owns every value and every save — this module only draws the shapes and calls the setter for
//! the half it changed.
//!
//! Keyboard is the keymap editor: click a key to record a new one, or import and export the
//! file. The map itself lives in `firstcut-engine::keymap`; this screen only asks it for what is
//! bound and hands the recorded chord back through the model.

use std::path::Path;

use egui::{Align, Align2, Color32, Label, Layout, Role, ScrollArea, Sense, Ui, WidgetInfo, vec2};
use firstcut_engine::keymap::ModeName;
use firstcut_engine::model::{ArrowBehavior, EnteringBatchBehavior, Model};
use firstcut_engine::settings::{InfoFieldJson, KeepMappingJson, MetadataJson, PerformanceJson};
use firstcut_types::{BatchingMode, RatingMode};

use crate::cull::PickRequest;
use crate::finish_sheet::{UnkeptKind, kept_kind_of, kept_path, kept_row, unkept_folder, unkept_kind_of, unkept_row};
use crate::first_open::batching_hint;
use crate::input::chord_from_event;
use crate::shortcuts::{GROUPS, command_title};
use crate::theme::{self, Emphasis, button, check, choice, form_row, icon, slider};

const WIDTH: f32 = 660.0;
const TAB_WIDTH: f32 = 92.0;

/// The declaration order of `InfoFieldJson` (v1's Set is written back in this order, not a hash
/// order). The checkboxes follow it too, so the screen and the file agree.
pub(crate) const INFO_FIELDS: [InfoFieldJson; 20] = [
    InfoFieldJson::FileName,
    InfoFieldJson::CaptureTime,
    InfoFieldJson::Camera,
    InfoFieldJson::Lens,
    InfoFieldJson::FocalLength,
    InfoFieldJson::Shutter,
    InfoFieldJson::Aperture,
    InfoFieldJson::Iso,
    InfoFieldJson::ExposureCompensation,
    InfoFieldJson::Metering,
    InfoFieldJson::AfMode,
    InfoFieldJson::DriveMode,
    InfoFieldJson::ShutterMode,
    InfoFieldJson::ShutterCount,
    InfoFieldJson::Dimensions,
    InfoFieldJson::FileSize,
    InfoFieldJson::FolderPath,
    InfoFieldJson::Rating,
    InfoFieldJson::Batch,
    InfoFieldJson::Histogram,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SettingsTab {
    #[default]
    General,
    Keyboard,
    Viewer,
    Metadata,
    Performance,
}

const TABS: [(SettingsTab, &str, char); 5] = [
    (SettingsTab::General, "General", icon::GENERAL),
    (SettingsTab::Keyboard, "Keyboard", icon::KEYBOARD),
    (SettingsTab::Viewer, "Viewer", icon::VIEWER),
    (SettingsTab::Metadata, "Metadata", icon::METADATA),
    (SettingsTab::Performance, "Performance", icon::PERFORMANCE),
];

/// One command waiting for the next chord.
#[derive(Clone, PartialEq, Eq)]
struct Recording {
    command: String,
    argument: Option<i64>,
}

/// The window's own state: visible, which tab, and the recorder in flight. Every value it shows
/// comes from the model each frame, so an external change (the CLI, a menu action) cannot leave
/// it stale.
#[derive(Default)]
pub(crate) struct SettingsScreen {
    pub(crate) visible: bool,
    tab: SettingsTab,
    recording: Option<Recording>,
    status: Option<String>,
    /// The user holds the slider for the gray behind the photo, so the window is not dimmed.
    shows_gray: bool,
}

impl SettingsScreen {
    /// True while a chord is being recorded: the window must not close on the Escape that
    /// cancels it, and the culling screen must not route the key that is being recorded.
    pub(crate) fn is_capturing(&self) -> bool {
        self.recording.is_some()
    }

    /// The default destination the system panel answered with.
    pub(crate) fn set_destination(model: &mut Model, path: &str) {
        let mut general = model.settings().clone();
        general.finish_kept = kept_kind_of(&general.finish_kept).apply(path);
        model.set_general_settings(general);
    }

    /// The same for the photos that are not kept.
    pub(crate) fn set_unkept_folder(model: &mut Model, path: &str) {
        let mut general = model.settings().clone();
        general.finish_unkept = UnkeptKind::Subfolder.apply(path);
        model.set_general_settings(general);
    }

    pub(crate) fn import_keymap(&mut self, model: &mut Model, path: &Path) {
        self.status = Some(match model.import_keymap(path) {
            Ok(()) => format!("Imported {}", path.display()),
            Err(err) => err,
        });
    }

    pub(crate) fn export_keymap(&mut self, model: &mut Model, path: &Path) {
        self.status = Some(match model.export_keymap(path) {
            Ok(()) => format!("Exported {}", path.display()),
            Err(err) => err,
        });
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, model: &mut Model) -> Option<PickRequest> {
        if !self.visible {
            self.recording = None;
            self.status = None;
            self.shows_gray = false;
            return None;
        }
        let recorded = self.record(ctx, model);
        let mut pick = None;
        let backdrop = if std::mem::take(&mut self.shows_gray) { Color32::TRANSPARENT } else { Color32::from_black_alpha(120) };
        let done = theme::dialog_over(ctx, "settings", WIDTH, "", backdrop, |ui| {
            self.tab_row(ui);
            theme::divider(ui);
            // One height for every tab, so the window does not jump when the tab changes.
            // The window ends above the marks of the filmstrip, so it does not cut them in half.
            let height = (ctx.content_rect().height() - 256.0).clamp(160.0, 420.0);
            ScrollArea::vertical().id_salt(("settings", self.tab as u8)).max_height(height).min_scrolled_height(height).auto_shrink(false).show(
                ui,
                |body| {
                    body.set_min_height(height);
                    body.add_space(8.0);
                    body.spacing_mut().item_spacing.y = 10.0;
                    pick = match self.tab {
                        SettingsTab::General => general_tab(body, model),
                        SettingsTab::Keyboard => self.keyboard_tab(body, model),
                        SettingsTab::Viewer => {
                            self.shows_gray = viewer_tab(body, model);
                            None
                        }
                        SettingsTab::Metadata => metadata_tab(body, model),
                        SettingsTab::Performance => performance_tab(body, model),
                    };
                    body.add_space(8.0);
                },
            );
            theme::dialog_buttons(ui, |row| button(row, "Done", Emphasis::Default, true).clicked())
        });
        if done || (!recorded && self.recording.is_none() && theme::return_pressed(ctx)) {
            self.visible = false;
        }
        pick
    }

    /// The recorder reads the frame's key events before anything else. True when it used one.
    fn record(&mut self, ctx: &egui::Context, model: &mut Model) -> bool {
        if self.recording.is_none() {
            return false;
        }
        let pressed = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } => Some((*key, *modifiers)),
                _ => None,
            })
        });
        let Some((key, modifiers)) = pressed else { return false };
        if key == egui::Key::Escape {
            self.recording = None;
        } else if let Some(chord) = chord_from_event(key, modifiers)
            && let Some(recording) = self.recording.take()
        {
            self.status = Some(match model.rebind_keymap(&recording.command, recording.argument, &chord) {
                Ok(()) => format!("{} is now {}", command_title(&recording.command, recording.argument), theme::chord_text(ctx, &chord)),
                Err(err) => err,
            });
        }
        true
    }

    fn tab_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|row| {
            row.spacing_mut().item_spacing.x = 4.0;
            let tabs = TABS.len() as f32;
            row.add_space(((row.available_width() - tabs * TAB_WIDTH - (tabs - 1.0) * 4.0) / 2.0).max(0.0));
            for (tab, title, glyph) in TABS {
                let (rect, response) = row.allocate_exact_size(vec2(TAB_WIDTH, 48.0), Sense::click());
                let on = self.tab == tab;
                if on || response.hovered() {
                    row.painter().rect_filled(rect, 6.0, if on { theme::PLATE } else { theme::CONTROL });
                }
                let color = if on { Color32::WHITE } else { theme::TEXT };
                theme::paint_icon(row.painter(), rect.center_top() + vec2(0.0, 16.0), glyph, 18.0, color);
                row.painter().text(rect.center_bottom() - vec2(0.0, 12.0), Align2::CENTER_CENTER, title, theme::regular(theme::SMALL), color);
                if response.has_focus() {
                    row.painter().rect_stroke(rect, 6.0, egui::Stroke::new(1.5, theme::TEXT), egui::StrokeKind::Inside);
                }
                response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, title));
                if response.clicked() {
                    self.tab = tab;
                    self.recording = None;
                    self.status = None;
                }
            }
        });
    }

    /// The Keyboard tab: every command with its keys. A click on a key records a new one; the
    /// next key pressed becomes it. Escape cancels without a change.
    fn keyboard_tab(&mut self, body: &mut Ui, model: &mut Model) -> Option<PickRequest> {
        let mut pick = None;
        body.horizontal(|row| {
            row.label(match (&self.recording, &self.status) {
                (Some(recording), _) => {
                    theme::body(format!("Press the new key for “{}”. Escape cancels.", command_title(&recording.command, recording.argument)))
                }
                (None, Some(status)) => theme::body(status),
                (None, None) => theme::body("Click a key to change it. The new key replaces every key on that line.").color(theme::SECONDARY),
            });
        });
        let mut record = None;
        body.spacing_mut().item_spacing.y = 0.0;
        for group in GROUPS {
            body.add_space(12.0);
            body.label(theme::strong(group.title));
            body.add_space(4.0);
            for (command, argument) in group.rows.iter().flat_map(|line| line.keys) {
                // A new key replaces every key of the command, so they are one button.
                let bindings = model.keymap().bindings.iter().filter(|binding| binding.command == *command && binding.argument == *argument);
                let mut mode = None;
                let mut chords: Vec<String> = Vec::new();
                for binding in bindings {
                    mode = match binding.modes.as_deref() {
                        Some([ModeName::Stars]) => Some("Stars"),
                        Some([ModeName::Keep]) => Some("Keep"),
                        _ => None,
                    };
                    let chord = theme::chord_text(body.ctx(), &binding.chord());
                    if !chords.contains(&chord) {
                        chords.push(chord);
                    }
                }
                let this = Recording { command: (*command).to_string(), argument: *argument };
                let title = command_title(command, *argument);
                let recording = self.recording.as_ref() == Some(&this);
                body.allocate_ui_with_layout(vec2(body.available_width() - 12.0, 28.0), Layout::left_to_right(Align::Center), |line| {
                    line.label(theme::body(title.as_str()));
                    if let Some(mode) = mode {
                        line.label(theme::secondary(format!("in {mode} mode")));
                    }
                    line.with_layout(Layout::right_to_left(Align::Center), |line| {
                        let keys = if chords.is_empty() { "no key".to_string() } else { chords.join(" or ") };
                        let shown = match (recording, chords.is_empty()) {
                            (true, _) => "Press a key",
                            (false, true) => "Add key",
                            (false, false) => keys.as_str(),
                        };
                        if key_button(line, shown, &format!("{title}: {keys}"), !chords.is_empty(), recording) {
                            record = Some(this);
                        }
                    });
                });
            }
        }
        body.add_space(16.0);
        body.horizontal(|row| {
            if button(row, "Import…", Emphasis::Plain, true).clicked() {
                pick = Some(PickRequest::KeymapImport);
            }
            if button(row, "Export…", Emphasis::Plain, true).clicked() {
                pick = Some(PickRequest::KeymapExport);
            }
            if button(row, "Restore Defaults", Emphasis::Plain, true).clicked() {
                self.status = Some(match model.reset_keymap() {
                    Ok(()) => "Every key is back to its default.".to_string(),
                    Err(err) => err,
                });
            }
        });
        if record.is_some() {
            self.recording = record;
            self.status = None;
        }
        pick
    }
}

/// A key that can be changed. A command with no key shows quiet text in the same place.
fn key_button(ui: &mut Ui, shown: &str, name: &str, bound: bool, recording: bool) -> bool {
    let color = if bound || recording { theme::TEXT } else { theme::SECONDARY };
    let galley = ui.painter().layout_no_wrap(shown.to_string(), theme::regular(theme::SMALL), color);
    let (rect, response) = ui.allocate_exact_size(vec2((galley.size().x + 16.0).max(32.0), 22.0), Sense::click());
    if recording {
        ui.painter().rect_filled(rect, 4.0, theme::BLUE);
    } else if bound || response.hovered() {
        ui.painter().rect_filled(rect, 4.0, if response.hovered() { theme::CONTROL_HOVER } else { theme::CONTROL });
    }
    ui.painter().galley_with_override_text_color(rect.center() - galley.size() / 2.0, galley, if recording { Color32::WHITE } else { color });
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 4.0, egui::Stroke::new(1.5, theme::TEXT), egui::StrokeKind::Outside);
    }
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    response.clicked()
}

/// A sentence under a control, in the control's column.
fn hint(ui: &mut Ui, text: &str) {
    ui.add(Label::new(theme::secondary(text)).wrap());
}

const MENU: f32 = 230.0;

fn general_tab(body: &mut Ui, model: &mut Model) -> Option<PickRequest> {
    let mut general = model.settings().clone();
    let mut changed = false;

    changed |= form_row(body, "Batch by", |ui| {
        let changed = choice(ui, "Batch by", MENU, &mut general.batching_mode, &[(BatchingMode::Plays, "Plays"), (BatchingMode::Bursts, "Bursts")]);
        hint(ui, batching_hint(general.batching_mode));
        if model.folder().is_some() {
            hint(ui, "In this shoot, the batches you opened stay as they are.");
        }
        changed
    });
    changed |= form_row(body, "Rate with", |ui| {
        choice(ui, "Rate with", MENU, &mut general.rating_mode, &[(RatingMode::Stars, "Stars"), (RatingMode::KeepNotKeep, "Keep")])
    });
    theme::divider(body);
    changed |= form_row(body, "After a rating", |ui| check(ui, &mut general.auto_advance, "Go to the next photo"));
    changed |= form_row(body, "At the end of a batch", |ui| {
        let options = [(ArrowBehavior::ContinueIntoNextBatch, "Go into the next batch"), (ArrowBehavior::Stop, "Stop")];
        choice(ui, "At the end of a batch", MENU, &mut general.arrow_behavior, &options)
    });
    changed |= form_row(body, "Start each batch at", |ui| {
        let options = [(EnteringBatchBehavior::FirstPhoto, "The first photo"), (EnteringBatchBehavior::LastViewed, "The last photo viewed")];
        choice(ui, "Start each batch at", MENU, &mut general.entering_behavior, &options)
    });
    changed |= form_row(body, "Whole batches", |ui| {
        let changed = check(ui, &mut general.reject_whole_batch, "Allow Reject Whole Batch");
        hint(ui, "It rejects only the photos without a rating.");
        changed
    });
    theme::divider(body);

    changed |= form_row(body, "Finish keeps", |ui| {
        let changed = choice(ui, "Finish keeps", MENU, &mut general.keep_stars, &[(4u8, "4 and 5 stars"), (5u8, "Only 5 stars")]);
        hint(ui, "For photos rated with stars.");
        changed
    });
    // Defaults for the sheet's own choices. Changing one here never changes an open sheet; the
    // sheet seeds from these when it opens, exactly like v1's `showFinishOptions`.
    let mut kept_kind = kept_kind_of(&general.finish_kept);
    let mut path = kept_path(&general.finish_kept);
    let (kept_changed, pick) = kept_row(body, "Kept photos", &mut kept_kind, &mut path, None);
    if kept_changed {
        general.finish_kept = kept_kind.apply(&path);
        changed = true;
    }
    let mut unkept_kind = unkept_kind_of(&general.finish_unkept);
    let mut folder = unkept_folder(&general.finish_unkept);
    let (unkept_changed, unkept_pick) = unkept_row(body, "Photos not kept", &mut unkept_kind, &mut folder, None);
    if unkept_changed {
        general.finish_unkept = unkept_kind.apply(&folder);
        changed = true;
    }
    changed |= form_row(body, "Ask first", |ui| {
        let first = check(ui, &mut general.confirm_before_finish, "Before Finish starts");
        let second = check(ui, &mut general.confirm_permanent_delete, "For the word DELETE before files are deleted for good");
        first || second
    });

    if changed {
        model.set_general_settings(general);
    }
    pick.or(unkept_pick)
}

fn percent(value: f64) -> String {
    format!("{:.0}%", value * 100.0)
}

/// Returns true while the user moves the gray behind the photo.
fn viewer_tab(body: &mut Ui, model: &mut Model) -> bool {
    let mut viewer = model.viewer_settings();
    let mut changed = false;

    let gray = form_row(body, "Gray behind the photo", |ui| {
        let shown = percent(viewer.background_gray);
        slider(ui, "Gray behind the photo", &mut viewer.background_gray, 0.0..=0.6, &shown)
    });
    changed |= gray.changed();
    changed |= form_row(body, "Zoom", |ui| check(ui, &mut viewer.zoom_lock, "Keep the zoom on the next photo"));
    changed |= form_row(body, "Status line", |ui| check(ui, &mut viewer.hud_visible, "Show the shoot counts"));
    changed |= form_row(body, "RAW files", |ui| {
        let changed = check(ui, &mut viewer.exact_raw, "Develop the RAW data");
        hint(ui, "When this is off, you see the camera's own JPEG. That is faster.");
        changed
    });
    theme::divider(body);
    changed |= form_row(body, "Focus points", |ui| check(ui, &mut viewer.af_overlay, "Show on every photo"));
    changed |= form_row(body, "Clipped shadows", |ui| {
        let shown = format!("below {}", percent(viewer.clipping_shadow_threshold));
        slider(ui, "Clipped shadows", &mut viewer.clipping_shadow_threshold, 0.0..=0.2, &shown).changed()
    });
    changed |= form_row(body, "Clipped highlights", |ui| {
        let shown = format!("above {}", percent(viewer.clipping_highlight_threshold));
        let changed = slider(ui, "Clipped highlights", &mut viewer.clipping_highlight_threshold, 0.8..=1.0, &shown).changed();
        hint(ui, "Red: a highlight in any channel. Blue: a shadow in all three.");
        changed
    });
    theme::divider(body);
    changed |= form_row(body, "Info shows", |ui| {
        let mut changed = false;
        egui::Grid::new("info-fields").num_columns(2).spacing([24.0, 6.0]).min_col_width(180.0).show(ui, |grid| {
            for (index, field) in INFO_FIELDS.into_iter().enumerate() {
                let mut on = viewer.info_fields.contains(&field);
                if check(grid, &mut on, field_label(field)) {
                    if on {
                        viewer.info_fields.push(field);
                    } else {
                        viewer.info_fields.retain(|existing| *existing != field);
                    }
                    // Keep the file in declaration order; a v1 Set comes back that way.
                    viewer.info_fields.sort_by_key(|existing| INFO_FIELDS.iter().position(|candidate| candidate == existing).unwrap_or(usize::MAX));
                    changed = true;
                }
                if index % 2 == 1 {
                    grid.end_row();
                }
            }
        });
        changed
    });

    if changed {
        model.set_viewer_settings(viewer);
    }
    gray.is_pointer_button_down_on() || gray.has_focus()
}

fn metadata_tab(body: &mut Ui, model: &mut Model) -> Option<PickRequest> {
    let mut metadata: MetadataJson = model.metadata_settings();
    let mut changed = false;

    // v1 offered "Overwrite" and DNG writes. v2 does neither: an existing sidecar is always
    // merged (Lightroom's and other tools' fields stay), and originals are never opened for
    // writing. The saved values stay in settings.json for v1; no control here pretends to set
    // them.
    changed |= form_row(body, "Sidecar files", |ui| {
        let first = check(ui, &mut metadata.write_xmp, "Write ratings and labels to .xmp files");
        let second = check(ui, &mut metadata.write_sidecars_for_jpegs, "Also for JPEG and HEIF photos");
        hint(ui, "Firstcut keeps the edits that other programs made in an .xmp file. It never writes to the photo files.");
        first || second
    });
    changed |= form_row(body, "Write a keep as", |ui| {
        let mut stars = matches!(metadata.keep_mapping, KeepMappingJson::Rating { .. });
        let changed = choice(ui, "Write a keep as", MENU, &mut stars, &[(true, "1 star"), (false, "Red label")]);
        if changed {
            metadata.keep_mapping = if stars {
                KeepMappingJson::Rating { stars: 1 }
            } else {
                KeepMappingJson::ColorLabelVariant { label: firstcut_engine::settings::ColorLabelJson::Red }
            };
        }
        hint(ui, "For photos rated keep or not keep.");
        changed
    });

    if changed {
        model.set_metadata_settings(metadata);
    }
    None
}

fn performance_tab(body: &mut Ui, model: &mut Model) -> Option<PickRequest> {
    let mut performance: PerformanceJson = model.performance_settings();
    let mut changed = false;

    changed |= form_row(body, "Memory for photos", |ui| {
        let shown = format!("{} of this computer's memory", percent(performance.memory_budget_fraction));
        slider(ui, "Memory for photos", &mut performance.memory_budget_fraction, 0.1..=0.9, &shown).changed()
    });
    changed |= form_row(body, "Photos read at once", |ui| {
        let shown = if performance.decode_threads == 0 { "Automatic".to_string() } else { performance.decode_threads.to_string() };
        let changed = slider(ui, "Photos read at once", &mut performance.decode_threads, 0..=16, &shown).changed();
        hint(ui, "Both take effect the next time Firstcut starts.");
        changed
    });
    changed |= form_row(body, "Diagnostics", |ui| check(ui, &mut performance.debug_hud, "Show frame times and memory over the photo"));

    if changed {
        model.set_performance_settings(performance);
    }
    None
}

/// The name of a field, in Settings and in the inspector.
pub(crate) fn field_label(field: InfoFieldJson) -> &'static str {
    match field {
        InfoFieldJson::FileName => "File name",
        InfoFieldJson::CaptureTime => "Capture time",
        InfoFieldJson::Camera => "Camera",
        InfoFieldJson::Lens => "Lens",
        InfoFieldJson::FocalLength => "Focal length",
        InfoFieldJson::Shutter => "Shutter",
        InfoFieldJson::Aperture => "Aperture",
        InfoFieldJson::Iso => "ISO",
        InfoFieldJson::ExposureCompensation => "Exposure compensation",
        InfoFieldJson::Metering => "Metering",
        InfoFieldJson::AfMode => "AF area",
        InfoFieldJson::DriveMode => "Drive mode",
        InfoFieldJson::ShutterMode => "Shutter mode",
        InfoFieldJson::ShutterCount => "Shutter count",
        InfoFieldJson::Dimensions => "Dimensions",
        InfoFieldJson::FileSize => "File size",
        InfoFieldJson::FolderPath => "Folder",
        InfoFieldJson::Rating => "Rating",
        InfoFieldJson::Batch => "Batch",
        InfoFieldJson::Histogram => "Histogram",
    }
}
