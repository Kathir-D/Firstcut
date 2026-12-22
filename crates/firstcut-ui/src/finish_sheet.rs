//! The Finish sheet (todo.md §9.7, docs/contracts/app-model.md).
//!
//! The engine owns the stage machine (`firstcut_engine::finish::FinishStage`); this module only
//! draws the stage and dispatches `finish.*`. That split is what makes the sheet replayable from
//! the CLI and the control channel, and it is why the typed `DELETE` gate is enforced in the
//! model rather than here.
//!
//! The window runs `finish.execute` and `finish.undo` on their own thread, so the sheet has a running
//! screen with a Stop button. The CLI and the tests get the report straight back.
//!
//! The steps are Summary, Choose, Check, then the run and its report. Every step has one default
//! button on the right that Return presses, except the one that deletes files for good.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use egui::{Align, Label, Layout, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use firstcut_engine::finish::{
    FileOpKind, FinishOptions, FinishPlan, FinishReport, FinishStage, FinishSummary, KeptAction, TYPED_CONFIRMATION, UnkeptAction, kept_needs_path,
    resolve_destination, resolve_folder_destination, unkept_needs_path,
};
use firstcut_engine::model::{GeneralSettings, Model};
use firstcut_engine::registry::dispatch;
use firstcut_types::{RatingMode, Tier};
use serde_json::{Value as Json, json};

use crate::cull::PickRequest;
use crate::marks::{Picks, undecided};
use crate::theme::{self, Emphasis, button, dialog_buttons, plural};

const WIDTH: f32 = 560.0;
/// The lists inside a step scroll, so the buttons stay on screen in the smallest window.
const LIST_HEIGHT: f32 = 168.0;
const LIST_ROW: f32 = 20.0;
/// Room for three warnings of two lines.
const WARNINGS_HEIGHT: f32 = 120.0;
/// Clear space at the right of the file list, for the scroll bar that floats over it.
const SCROLL_BAR_ROOM: f32 = 12.0;

/// The sheet's transient UI state. Everything durable lives in the engine's `FinishStage`; this
/// is only what a text field needs between frames.
#[derive(Default)]
pub struct FinishSheet {
    /// The typed confirmation. Cleared whenever a new check opens.
    typed: String,
    /// What the run that just started will have done, for the report.
    ran: Vec<String>,
    last_stage: Option<&'static str>,
}

/// What a step asked for in this frame.
#[derive(Default)]
struct Asked {
    commands: Vec<(&'static str, Json)>,
    pick: Option<PickRequest>,
}

impl Asked {
    fn command(&mut self, id: &'static str) {
        self.commands.push((id, Json::Null));
    }
}

impl FinishSheet {
    /// The destination the system panel answered with.
    pub(crate) fn set_destination(model: &mut Model, path: &str) {
        let FinishStage::Options { options, .. } = model.finish_stage() else { return };
        let action = kept_kind_of(&options.kept).id();
        let _ = dispatch(model, "finish.kept", &json!({ "action": action, "path": path }));
    }

    /// The same for the photos that are not kept.
    pub(crate) fn set_unkept_folder(model: &mut Model, path: &str) {
        let _ = dispatch(model, "finish.unkept", &json!({ "action": UnkeptKind::Subfolder.id(), "folder": path }));
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, model: &mut Model) -> Option<PickRequest> {
        if !model.finish_stage().is_visible() {
            self.last_stage = None;
            return None;
        }
        let stage = model.finish_stage().clone();
        // The Return that opened this step must not also press its button.
        let fresh = self.last_stage != Some(stage.name());
        if fresh {
            if stage.name() == "dryRun" {
                self.typed.clear();
            }
            self.last_stage = Some(stage.name());
        }
        let enter = !fresh && theme::return_pressed(ctx);

        let picks = Picks::of(model.photos().iter().map(|photo| &photo.rating), model.settings());
        let picks_warning = picks.warning(model.settings());
        let mut asked = Asked::default();
        let title = title(&stage, model.folder_name());
        theme::dialog(ctx, "finish", WIDTH, &title, |ui| match &stage {
            FinishStage::Hidden => {}
            FinishStage::Confirm => confirm_step(ui, enter, &mut asked),
            FinishStage::Summary(summary) => summary_step(ui, summary, model.settings(), (picks, picks_warning.as_deref()), enter, &mut asked),
            FinishStage::Options { summary, options } => options_step(ui, summary, options, model.folder(), enter, &mut asked),
            FinishStage::DryRun { summary, plan, requires_typed_confirmation, .. } => {
                let typed = requires_typed_confirmation.then_some(&mut self.typed);
                // The plan names files from the session's folder, which has its symlinks resolved. The
                // folder as it was opened can be spelled in another way.
                let folder = model.session_root().map(firstcut_engine::session::Session::folder);
                check_step(ui, summary, plan, (folder, picks_warning.as_deref()), typed, enter, &mut asked);
            }
            FinishStage::Running { done, total, stopping, .. } => running_step(ui, (*done, *total), *stopping, &mut asked),
            FinishStage::Report { report, .. } => report_step(ui, report, &self.ran, enter, &mut asked),
            FinishStage::Failed { message, .. } => failed_step(ui, message, enter, &mut asked),
        });

        for (id, params) in asked.commands {
            if id == "finish.execute"
                && let FinishStage::DryRun { plan, .. } = &stage
            {
                self.ran = plan_lines(plan, model.session_root().map(firstcut_engine::session::Session::folder), true);
            }
            // The sheet is allowed to fail at dispatch (a stale click after the stage moved);
            // the model keeps the reason in `last_error`, which the error alert shows.
            let _ = dispatch(model, id, &params);
        }
        if matches!(stage, FinishStage::Report { .. }) && !model.finish_stage().is_visible() {
            leave_emptied_batch(model);
        }
        asked.pick
    }
}

/// Finish can take every photo of the current batch away. The first photo that is left is a better
/// place to stand than an empty window.
fn leave_emptied_batch(model: &mut Model) {
    if model.current_photo().is_some() {
        return;
    }
    let left = model.batches().iter().enumerate().find_map(|(batch_index, batch)| {
        let photo_index = batch.photo_ids.iter().position(|id| model.photo(*id).is_some())?;
        Some((batch_index, photo_index))
    });
    if let Some((batch_index, photo_index)) = left {
        crate::photos::select_photo(model, batch_index, photo_index);
    }
}

fn title(stage: &FinishStage, folder: &str) -> String {
    match stage {
        FinishStage::Hidden => String::new(),
        FinishStage::Confirm => format!("Finish {folder}?"),
        FinishStage::Summary(_) => format!("Finish {folder}"),
        FinishStage::Options { .. } => "Choose what happens to the photos".to_string(),
        FinishStage::DryRun { .. } => "Check before you finish".to_string(),
        FinishStage::Running { is_undo: true, .. } => "Putting the files back".to_string(),
        FinishStage::Running { .. } => "Finishing".to_string(),
        FinishStage::Report { report, .. } => match (report.skipped > 0, report.was_undo, report.is_clean()) {
            (true, true, _) => "Undo stopped".to_string(),
            (true, false, _) => "Finish stopped".to_string(),
            (false, true, _) => "Finish undone".to_string(),
            (false, false, true) => "Finished".to_string(),
            (false, false, false) => "Finished, with problems".to_string(),
        },
        FinishStage::Failed { .. } => "Finish could not run".to_string(),
    }
}

fn paragraph(ui: &mut Ui, text: &str) {
    ui.add(Label::new(theme::body(text).color(theme::SECONDARY)).wrap());
}

/// The quiet button at the other end of the row, for an action beside the main path.
fn side_button(row: &mut Ui, text: &str) -> bool {
    row.with_layout(Layout::left_to_right(Align::Center), |side| button(side, text, Emphasis::Plain, true).clicked()).inner
}

fn confirm_step(ui: &mut Ui, enter: bool, asked: &mut Asked) {
    paragraph(ui, "You choose what happens to the photos and check the list first. No file changes until you confirm that list.");
    dialog_buttons(ui, |row| {
        if button(row, "Continue", Emphasis::Default, true).clicked() || enter {
            asked.command("finish.confirm");
        }
        if button(row, "Cancel", Emphasis::Plain, true).clicked() {
            asked.command("finish.cancel");
        }
    });
}

fn summary_step(
    ui: &mut Ui,
    summary: &FinishSummary,
    settings: &GeneralSettings,
    (picks, picks_warning): (Picks, Option<&str>),
    enter: bool,
    asked: &mut Asked,
) {
    paragraph(ui, &format!("{} in {}", plural(summary.total_photos, "photo"), plural(summary.batch_count, "batch")));
    ui.add_space(4.0);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        count_row(ui, "Kept", summary.kept_count(), 0.0);
        theme::divider(ui);
        count_row(ui, "Not kept", summary.unkept_count(), 0.0);
        // In stars, because stars are what the user gave. Keep mode has no such photos.
        if settings.rating_mode == RatingMode::Stars {
            let good = if firstcut_types::clamp_keep_stars(settings.keep_stars) > 4 { "3 or 4 stars" } else { "3 stars" };
            count_row(ui, good, summary.count(Tier::Good), 16.0);
            count_row(ui, "1 or 2 stars", summary.count(Tier::Maybe), 16.0);
        }
        if picks.unrated > 0 {
            let stars = settings.rating_mode == RatingMode::Stars;
            count_row(ui, if stars { "Picked, not rated" } else { "Picked, not marked" }, picks.unrated, 16.0);
        }
        count_row(ui, undecided(settings.rating_mode), summary.count(Tier::Unrated).saturating_sub(picks.unrated), 16.0);
        count_row(ui, "Rejected", summary.count(Tier::Rejected), 16.0);
    });
    if let Some(text) = picks_warning {
        ui.add_space(4.0);
        theme::warning(ui, text, theme::AMBER);
    }
    if summary.unvisited_batches > 0 {
        ui.add_space(4.0);
        let verb = if summary.unvisited_batches == 1 { "was" } else { "were" };
        let text = format!("{} {verb} never opened. The photos in them count as not kept.", plural(summary.unvisited_batches, "batch"));
        theme::warning(ui, &text, theme::AMBER);
    }
    dialog_buttons(ui, |row| {
        if button(row, "Continue", Emphasis::Default, true).clicked() || enter {
            asked.command("finish.options");
        }
        if button(row, "Cancel", Emphasis::Plain, true).clicked() {
            asked.command("finish.cancel");
        }
        if summary.can_undo_last && side_button(row, "Undo Last Finish") {
            asked.command("finish.undo");
        }
    });
}

/// One line of the count table. An indented line is a part of the line above it.
fn count_row(ui: &mut Ui, name: &str, count: usize, indent: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if indent > 0.0 { 24.0 } else { 30.0 }), Sense::hover());
    let mut line = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)));
    let style = |text: String| if indent > 0.0 { theme::body(text).color(theme::SECONDARY) } else { theme::strong(text) };
    line.add_space(indent);
    line.label(style(name.to_string()));
    line.with_layout(Layout::right_to_left(Align::Center), |line| line.label(style(theme::number(count))));
}

fn options_step(ui: &mut Ui, summary: &FinishSummary, options: &FinishOptions, shoot: Option<&Path>, enter: bool, asked: &mut Asked) {
    let mut unkept = unkept_kind_of(&options.unkept);
    let mut folder = unkept_folder(&options.unkept);
    let mut kept = kept_kind_of(&options.kept);
    let mut path = kept_path(&options.kept);

    ui.add_space(4.0);
    let (kept_changed, pick) = kept_row(ui, &format!("{} kept", theme::number(summary.kept_count())), &mut kept, &mut path, shoot);
    ui.add_space(4.0);
    let (unkept_changed, unkept_pick) =
        unkept_row(ui, &format!("{} not kept", theme::number(summary.unkept_count())), &mut unkept, &mut folder, shoot);
    asked.pick = pick.or(unkept_pick);
    if unkept_changed {
        asked.commands.push(("finish.unkept", json!({ "action": unkept.id(), "folder": folder })));
    }
    if kept_changed {
        asked.commands.push(("finish.kept", json!({ "action": kept.id(), "path": path })));
    }
    dialog_buttons(ui, |row| {
        let ready = options_ready(&options.unkept, &options.kept, &folder, &path);
        if button(row, "Continue", Emphasis::Default, ready).clicked() || (enter && ready) {
            asked.command("finish.preview");
        }
        if button(row, "Back", Emphasis::Plain, true).clicked() {
            asked.command("finish.back");
        }
        if button(row, "Cancel", Emphasis::Plain, true).clicked() {
            asked.command("finish.cancel");
        }
    });
}

const CHOICE_WIDTH: f32 = 230.0;

/// What happens to the photos that are not kept, with the field the choice needs.
/// `shoot` is the folder a name without a path is taken from; Settings has none yet.
pub(crate) fn unkept_row(ui: &mut Ui, label: &str, kind: &mut UnkeptKind, folder: &mut String, shoot: Option<&Path>) -> (bool, Option<PickRequest>) {
    theme::form_row(ui, label, |cell| {
        let mut pick = None;
        let mut changed = theme::choice(cell, "Not kept", CHOICE_WIDTH, kind, &UnkeptKind::ALL.map(|kind| (kind, kind.title())));
        match kind {
            UnkeptKind::MarkRejected => {
                cell.add(Label::new(theme::secondary("Writes a reject into each sidecar (.xmp) file.")).wrap());
            }
            UnkeptKind::Subfolder => {
                cell.horizontal(|row| {
                    changed |= theme::text_field(row, "Subfolder", folder, "_Not kept", CHOICE_WIDTH - 16.0).changed();
                    if button(row, "Choose…", Emphasis::Plain, true).clicked() {
                        pick = Some(if shoot.is_some() { PickRequest::UnkeptFolder } else { PickRequest::DefaultUnkeptFolder });
                    }
                });
                if folder.trim().is_empty() {
                    cell.label(theme::note("Give the folder a name.", theme::RED));
                } else {
                    resolved_line(cell, shoot, folder, true);
                }
            }
            UnkeptKind::Delete => {
                cell.label(theme::note("This cannot be undone.", theme::RED));
            }
            UnkeptKind::Trash | UnkeptKind::Nothing => {}
        }
        (changed, pick)
    })
}

/// The whole path a folder field stands for, before anything is written to it. `photos_go_here`
/// when the photos go straight into it, so it cannot be the shoot folder.
fn resolved_line(cell: &mut Ui, shoot: Option<&Path>, typed: &str, photos_go_here: bool) {
    let resolve = if photos_go_here { resolve_folder_destination } else { resolve_destination };
    let line = match shoot.map(|shoot| resolve(shoot, typed)) {
        None => theme::secondary("A name without a path goes into the shoot folder."),
        // The field already shows the whole path.
        Some(Ok(path)) if path == Path::new(typed) => return,
        Some(Ok(path)) => theme::secondary(path.display().to_string()),
        Some(Err(_)) if typed.contains("..") => theme::note("A path cannot contain “..”.", theme::RED),
        Some(Err(_)) => theme::note("This is the shoot folder. Choose another folder.", theme::RED),
    };
    cell.add(Label::new(line).wrap());
}

/// What happens to the kept photos, with the destination the choice needs.
pub(crate) fn kept_row(ui: &mut Ui, label: &str, kind: &mut KeptKind, path: &mut String, shoot: Option<&Path>) -> (bool, Option<PickRequest>) {
    theme::form_row(ui, label, |cell| {
        let mut pick = None;
        let mut changed = theme::choice(cell, "Kept", CHOICE_WIDTH, kind, &KeptKind::ALL.map(|kind| (kind, kind.title())));
        if *kind != KeptKind::None {
            let list = *kind == KeptKind::List;
            cell.horizontal(|row| {
                let (name, hint) = if list { ("List file", "kept.txt") } else { ("Destination", "Folder") };
                changed |= theme::text_field(row, name, path, hint, CHOICE_WIDTH - 16.0).changed();
                if button(row, "Choose…", Emphasis::Plain, true).clicked() {
                    pick = Some(match (list, shoot.is_some()) {
                        (false, true) => PickRequest::FinishFolder,
                        (true, true) => PickRequest::FinishList,
                        (false, false) => PickRequest::DefaultFinishFolder,
                        (true, false) => PickRequest::DefaultFinishList,
                    });
                }
            });
            if path.trim().is_empty() && shoot.is_some() {
                let text = if list { "Give the list a file name." } else { "Give the destination folder." };
                cell.label(theme::note(text, theme::RED));
            } else {
                resolved_line(cell, shoot, path, matches!(kind, KeptKind::Copy | KeptKind::Move));
            }
        }
        (changed, pick)
    })
}

/// The check: what will happen, grouped the way a person says it, then every file.
fn check_step(
    ui: &mut Ui,
    summary: &FinishSummary,
    plan: &FinishPlan,
    (folder, picks_warning): (Option<&Path>, Option<&str>),
    typed: Option<&mut String>,
    enter: bool,
    asked: &mut Asked,
) {
    paragraph(
        ui,
        &format!("{} kept, {} not kept. Nothing has changed yet.", theme::number(summary.kept_count()), theme::number(summary.unkept_count())),
    );
    ui.add_space(8.0);
    if plan.is_empty() {
        ui.label(theme::body("There is nothing to do with these choices."));
    }
    let lines = plan_lines(plan, folder, false);
    // One line above already says where every file goes; then the list is only names.
    let one_place = lines.len() == 1;
    for line in lines {
        ui.add(Label::new(theme::strong(line)).wrap());
    }
    if plan.bytes_to_copy > 0 {
        ui.label(theme::secondary(format!("The copies take {}.", bytes_label(plan.bytes_to_copy))));
    }
    // Bounded, so many warnings (one per photo that was left alone) cannot push the buttons off the
    // window.
    // The sheet says the omitted one in its own words, next to the word to type.
    let warnings: Vec<&String> = plan.warnings.iter().filter(|warning| *warning != "Deleting permanently cannot be undone").collect();
    if !warnings.is_empty() || picks_warning.is_some() {
        ui.add_space(4.0);
        ScrollArea::vertical().id_salt("finish-warnings").max_height(WARNINGS_HEIGHT).show(ui, |list| {
            list.spacing_mut().item_spacing.y = 4.0;
            if let Some(text) = picks_warning {
                theme::warning(list, text, theme::AMBER);
            }
            for warning in warnings {
                let (text, matters) = readable(warning, folder);
                if matters {
                    theme::warning(list, &text, theme::AMBER);
                } else {
                    list.add(Label::new(theme::secondary(text)).wrap());
                }
            }
        });
    }
    if !plan.is_empty() {
        ui.add_space(6.0);
        egui::Frame::new().fill(theme::FIELD).corner_radius(6.0).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |list| {
            list.set_width(list.available_width());
            list.spacing_mut().item_spacing.y = 0.0;
            // A short window gets a shorter list, so the buttons stay on screen.
            let room = (list.ctx().content_rect().height() - 296.0 - WARNINGS_HEIGHT).clamp(LIST_ROW * 2.0, LIST_HEIGHT);
            let height = if typed.is_some() { (room - 60.0).max(LIST_ROW * 2.0) } else { room };
            ScrollArea::vertical().id_salt("finish-operations").max_height(height).auto_shrink([false, true]).show_rows(
                list,
                LIST_ROW,
                plan.ops.len(),
                |list, rows| {
                    for op in plan.ops.get(rows).unwrap_or_default() {
                        list.horizontal(|line| {
                            line.set_height(LIST_ROW);
                            line.label(theme::note(file_name(&op.from), theme::TEXT));
                            let after = match (&op.to, &op.kind) {
                                (Some(to), FileOpKind::Move | FileOpKind::Copy) => {
                                    format!("{} {}", verb(&op.kind), parent_name(to))
                                }
                                _ => verb(&op.kind).to_string(),
                            };
                            if !one_place {
                                line.with_layout(Layout::right_to_left(Align::Center), |line| {
                                    // The scroll bar floats over the right edge of the list.
                                    line.add_space(SCROLL_BAR_ROOM);
                                    line.add(Label::new(theme::secondary(after)).truncate());
                                });
                            }
                        });
                    }
                },
            );
        });
    }
    let confirmed = match typed {
        Some(typed) => {
            theme::warning(ui, &format!("The files are deleted for good. This cannot be undone. Type {TYPED_CONFIRMATION} to go on."), theme::RED);
            theme::text_field(ui, "Type DELETE to confirm", typed, TYPED_CONFIRMATION, 160.0).request_focus();
            Some(typed.clone())
        }
        None => {
            if !plan.is_undoable() {
                theme::warning(ui, "The files are deleted for good. This cannot be undone.", theme::RED);
            }
            None
        }
    };
    dialog_buttons(ui, |row| {
        let ready = !plan.is_empty() && confirmed.as_deref().is_none_or(|typed| typed == TYPED_CONFIRMATION);
        let run = if plan.is_undoable() {
            button(row, "Finish", Emphasis::Default, ready).clicked() || (enter && ready)
        } else {
            // The count is on the button, and Return does not press it.
            button(row, &format!("Delete {}", plural(summary.unkept_count(), "photo")), Emphasis::Danger, ready).clicked()
        };
        if run {
            asked.commands.push(("finish.execute", confirmed.map_or(Json::Null, |typed| json!({ "confirm": typed }))));
        }
        if button(row, "Back", Emphasis::Plain, true).clicked() {
            asked.command("finish.back");
        }
        if button(row, "Cancel", Emphasis::Plain, true).clicked() {
            asked.command("finish.cancel");
        }
    });
}

/// "Move 90 photos and 9 .xmp files to “_Not kept”": one line for each kind of work and each
/// folder it goes to. The photos come first, because that is the number the sheet showed before.
/// `folder` is the shoot: a place outside it is written with its whole path.
fn plan_lines(plan: &FinishPlan, folder: Option<&Path>, past: bool) -> Vec<String> {
    let mut groups: Vec<(FileOpKind, String, Files)> = Vec::new();
    for op in &plan.ops {
        let place = match (&op.kind, &op.to) {
            (FileOpKind::Move | FileOpKind::Copy, Some(to)) => place_name(Path::new(to).parent(), folder),
            (FileOpKind::WriteList, to) => place_name(Some(Path::new(to.as_deref().unwrap_or(&op.from))), folder),
            _ => String::new(),
        };
        match groups.iter_mut().find(|(kind, folder, _)| *kind == op.kind && *folder == place) {
            Some((_, _, files)) => files.add(&op.from),
            None => {
                let mut files = Files::default();
                files.add(&op.from);
                groups.push((op.kind.clone(), place, files));
            }
        }
    }
    groups
        .into_iter()
        .map(|(kind, place, moved)| {
            let files = moved.words();
            match kind {
                FileOpKind::Move => format!("{} {files} to “{place}”", if past { "Moved" } else { "Move" }),
                FileOpKind::Copy => format!("{} {files} to “{place}”", if past { "Copied" } else { "Copy" }),
                FileOpKind::Trash => format!("{} {files} to the Trash", if past { "Moved" } else { "Move" }),
                FileOpKind::Delete => format!("{} {files} for good", if past { "Deleted" } else { "Delete" }),
                FileOpKind::MarkRejected => format!("{} {} as rejected", if past { "Marked" } else { "Mark" }, plural(moved.photos.len(), "photo")),
                FileOpKind::WriteList => format!("{} the list “{place}”", if past { "Wrote" } else { "Write" }),
            }
        })
        .collect()
}

/// The files of one line of the plan, told apart the way a photographer counts them.
#[derive(Default)]
struct Files {
    /// The path of each photo without its ending: a RAW file and its JPEG are one photo.
    photos: HashSet<PathBuf>,
    paired: usize,
    sidecars: usize,
}

impl Files {
    fn add(&mut self, path: &str) {
        let path = Path::new(path);
        if path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("xmp")) {
            self.sidecars += 1;
        } else if !self.photos.insert(path.with_extension("")) {
            self.paired += 1;
        }
    }

    /// "90 photos, 90 paired files and 9 .xmp files". What is zero is left out.
    fn words(&self) -> String {
        let parts: Vec<String> = [(self.photos.len(), "photo"), (self.paired, "paired file"), (self.sidecars, ".xmp file")]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, noun)| plural(count, noun))
            .collect();
        match parts.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, before)) => format!("{} and {last}", before.join(", ")),
            None => plural(0, "file"),
        }
    }
}

/// A line from the plan as the sheet shows it: paths inside the shoot without the long way to it,
/// and whether it is a warning or only a fact.
fn readable(warning: &str, folder: Option<&Path>) -> (String, bool) {
    let mut text = warning.to_string();
    if let Some(folder) = folder {
        text = without_folder(&text, &format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR));
    }
    let creates = text.strip_suffix(" does not exist yet, it will be created").map(|name| {
        // The line above has the whole path of a folder outside the shoot.
        let name = if Path::new(name).has_root() { file_name(name) } else { name.to_string() };
        format!("The folder “{name}” will be created.")
    });
    let matters = creates.is_none() && !text.starts_with("Kept list: ");
    (theme::sentence(&creates.unwrap_or(text)), matters)
}

/// `text` without `folder` in front of its paths. A longer path that only has the folder in its
/// middle stays whole: `/private/var/x/` is not in `/var/x/`.
fn without_folder(text: &str, folder: &str) -> String {
    let mut short = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(folder) {
        short.push_str(before);
        let starts_a_path = short.chars().next_back().is_none_or(|last| last.is_whitespace() || "\"'“‘(".contains(last));
        if !starts_a_path {
            short.push_str(folder);
        }
        rest = after;
    }
    short.push_str(rest);
    short
}

fn verb(kind: &FileOpKind) -> &'static str {
    match kind {
        FileOpKind::Move => "move to",
        FileOpKind::Copy => "copy to",
        FileOpKind::Trash => "move to the Trash",
        FileOpKind::Delete => "delete",
        FileOpKind::MarkRejected => "mark as rejected",
        FileOpKind::WriteList => "write the list",
    }
}

fn running_step(ui: &mut Ui, (done, total): (usize, usize), stopping: bool, asked: &mut Asked) {
    ui.add_space(4.0);
    let (track, response) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    let fraction = if total == 0 { 0.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) };
    ui.painter().rect_filled(track, 3.0, theme::CONTROL);
    if fraction > 0.0 {
        ui.painter().rect_filled(Rect::from_min_max(track.min, pos2(track.left() + track.width() * fraction, track.max.y)), 3.0, theme::BLUE);
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, "Progress"));
    let status = if stopping { "Stopping after this file…".to_string() } else { format!("{} of {}", theme::number(done), plural(total, "file")) };
    ui.label(theme::body(status).color(theme::SECONDARY));
    dialog_buttons(ui, |row| {
        if button(row, "Stop", Emphasis::Plain, !stopping).clicked() {
            asked.command("finish.cancel");
        }
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}

fn report_step(ui: &mut Ui, report: &FinishReport, ran: &[String], enter: bool, asked: &mut Asked) {
    let done = report.done as usize;
    if !report.was_undo && report.is_clean() && report.skipped == 0 && !ran.is_empty() {
        for line in ran {
            ui.add(Label::new(theme::body(line.as_str())).wrap());
        }
    } else {
        // Undo moves files back and deletes the copies, so one word must be true for both.
        let (noun, verb) = if report.was_undo { ("change", "undone") } else { ("file", "done") };
        let all = done + report.failed.len() + report.skipped;
        let files = if done == all { plural(done, noun) } else { format!("{} of {}", theme::number(done), plural(all, noun)) };
        ui.label(theme::body(format!("{files} {verb}.")));
    }
    if report.skipped > 0 {
        let skipped = report.skipped;
        let verb = if skipped == 1 { "was" } else { "were" };
        paragraph(ui, &format!("{} {verb} not started and did not change.", plural(skipped, "file")));
    }
    if !report.is_clean() {
        let verb = if report.failed.len() == 1 { "was" } else { "were" };
        theme::warning(ui, &format!("{} could not be changed and {verb} left alone:", plural(report.failed.len(), "file")), theme::RED);
        ScrollArea::vertical().max_height(LIST_HEIGHT).show(ui, |list| {
            for (path, reason) in &report.failed {
                list.vertical(|item| {
                    item.spacing_mut().item_spacing.y = 1.0;
                    item.label(theme::body(file_name(path)));
                    item.add(Label::new(theme::secondary(reason.as_str())).wrap());
                });
            }
        });
    }
    if !report.was_undo && !report.undoable {
        paragraph(ui, "This run deleted files for good, so it cannot be undone.");
    }
    dialog_buttons(ui, |row| {
        if button(row, "Done", Emphasis::Default, true).clicked() || enter {
            asked.command("finish.cancel");
        }
        if report.undoable && !report.was_undo && side_button(row, "Undo Finish") {
            asked.command("finish.undo");
        }
    });
}

fn failed_step(ui: &mut Ui, message: &str, enter: bool, asked: &mut Asked) {
    ui.add(Label::new(RichText::new(theme::sentence(message)).font(theme::regular(theme::BODY)).color(theme::TEXT)).wrap());
    dialog_buttons(ui, |row| {
        if button(row, "Back", Emphasis::Default, true).clicked() || enter {
            asked.command("finish.back");
        }
        if button(row, "Close", Emphasis::Plain, true).clicked() {
            asked.command("finish.cancel");
        }
    });
}

// ---- the choices, shared with Settings ------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnkeptKind {
    MarkRejected,
    Subfolder,
    Trash,
    Delete,
    Nothing,
}

impl UnkeptKind {
    pub(crate) const ALL: [UnkeptKind; 5] =
        [UnkeptKind::Nothing, UnkeptKind::MarkRejected, UnkeptKind::Subfolder, UnkeptKind::Trash, UnkeptKind::Delete];

    pub(crate) fn id(self) -> &'static str {
        match self {
            UnkeptKind::MarkRejected => "markRejected",
            UnkeptKind::Subfolder => "subfolder",
            UnkeptKind::Trash => "trash",
            UnkeptKind::Delete => "delete",
            UnkeptKind::Nothing => "nothing",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            UnkeptKind::MarkRejected => "Mark as rejected",
            UnkeptKind::Subfolder => "Move to a folder",
            UnkeptKind::Trash => "Move to Trash",
            UnkeptKind::Delete => "Delete permanently",
            UnkeptKind::Nothing => "Leave in place",
        }
    }

    pub(crate) fn apply(self, folder: &str) -> UnkeptAction {
        match self {
            UnkeptKind::MarkRejected => UnkeptAction::MarkRejectedInXmp,
            UnkeptKind::Subfolder => UnkeptAction::MoveToSubfolder(folder.to_string()),
            UnkeptKind::Trash => UnkeptAction::MoveToTrash,
            UnkeptKind::Delete => UnkeptAction::DeletePermanently,
            UnkeptKind::Nothing => UnkeptAction::Nothing,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KeptKind {
    None,
    Copy,
    Move,
    SplitTier,
    SplitStars,
    List,
}

impl KeptKind {
    pub(crate) const ALL: [KeptKind; 6] = [KeptKind::None, KeptKind::Copy, KeptKind::Move, KeptKind::SplitTier, KeptKind::SplitStars, KeptKind::List];

    pub(crate) fn id(self) -> &'static str {
        match self {
            KeptKind::None => "none",
            KeptKind::Copy => "copy",
            KeptKind::Move => "move",
            KeptKind::SplitTier => "splitTier",
            KeptKind::SplitStars => "splitStars",
            KeptKind::List => "list",
        }
    }

    pub(crate) fn title(self) -> &'static str {
        match self {
            KeptKind::None => "Leave in place",
            KeptKind::Copy => "Copy to a folder",
            KeptKind::Move => "Move to a folder",
            KeptKind::SplitTier => "Move to a “Keep” folder",
            KeptKind::SplitStars => "Move to a folder per star rating",
            KeptKind::List => "Write a list of the files",
        }
    }

    pub(crate) fn apply(self, path: &str) -> KeptAction {
        match self {
            KeptKind::None => KeptAction::None,
            KeptKind::Copy => KeptAction::CopyTo(path.to_string()),
            KeptKind::Move => KeptAction::MoveTo(path.to_string()),
            KeptKind::SplitTier => KeptAction::SplitByTier(path.to_string()),
            KeptKind::SplitStars => KeptAction::SplitByStars(path.to_string()),
            KeptKind::List => KeptAction::WriteList(path.to_string()),
        }
    }
}

pub(crate) fn unkept_kind_of(action: &UnkeptAction) -> UnkeptKind {
    match action {
        UnkeptAction::MarkRejectedInXmp => UnkeptKind::MarkRejected,
        UnkeptAction::MoveToSubfolder(_) => UnkeptKind::Subfolder,
        UnkeptAction::MoveToTrash => UnkeptKind::Trash,
        UnkeptAction::DeletePermanently => UnkeptKind::Delete,
        UnkeptAction::Nothing => UnkeptKind::Nothing,
    }
}

pub(crate) fn kept_kind_of(action: &KeptAction) -> KeptKind {
    match action {
        KeptAction::None => KeptKind::None,
        KeptAction::CopyTo(_) => KeptKind::Copy,
        KeptAction::MoveTo(_) => KeptKind::Move,
        KeptAction::SplitByTier(_) => KeptKind::SplitTier,
        KeptAction::SplitByStars(_) => KeptKind::SplitStars,
        KeptAction::WriteList(_) => KeptKind::List,
    }
}

/// The folder text for an unkept action, or v1's default when it is not a subfolder.
pub(crate) fn unkept_folder(action: &UnkeptAction) -> String {
    match action {
        UnkeptAction::MoveToSubfolder(folder) => folder.clone(),
        _ => "_Not kept".to_string(),
    }
}

/// The path text for a kept action, or empty for `None`.
pub(crate) fn kept_path(action: &KeptAction) -> String {
    match action {
        KeptAction::None => String::new(),
        KeptAction::CopyTo(path)
        | KeptAction::MoveTo(path)
        | KeptAction::SplitByTier(path)
        | KeptAction::SplitByStars(path)
        | KeptAction::WriteList(path) => path.clone(),
    }
}

fn options_ready(unkept: &UnkeptAction, kept: &KeptAction, folder: &str, path: &str) -> bool {
    (!unkept_needs_path(unkept) || !folder.trim().is_empty()) && (!kept_needs_path(kept) || !path.trim().is_empty())
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |name| name.to_string_lossy().into_owned())
}

/// The name of the folder a file goes into. A row of the list has no room for the whole path.
fn parent_name(path: &str) -> String {
    Path::new(path).parent().map(|folder| file_name(&folder.to_string_lossy())).unwrap_or_default()
}

/// A place Finish writes to: short inside the shoot, the whole path outside it. Two disks can each
/// have a folder with the same name.
fn place_name(place: Option<&Path>, folder: Option<&Path>) -> String {
    let Some(place) = place else { return String::new() };
    match folder.and_then(|folder| place.strip_prefix(folder).ok()) {
        Some(inside) if !inside.as_os_str().is_empty() => inside.display().to_string(),
        _ => place.display().to_string(),
    }
}

fn bytes_label(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let suffix = UNITS.get(unit).copied().unwrap_or("B");
    if unit == 0 { format!("{bytes} B") } else { format!("{value:.1} {suffix}") }
}

#[cfg(test)]
mod tests {
    use super::{Files, place_name, readable, without_folder};
    use std::path::Path;

    #[test]
    fn only_a_path_that_starts_with_the_shoot_is_cut_short() {
        assert_eq!(without_folder("/var/x/_Not kept is new", "/var/x/"), "_Not kept is new");
        assert_eq!(without_folder("Kept list: /var/x/kept.txt", "/var/x/"), "Kept list: kept.txt");
        assert_eq!(without_folder("/private/var/x/_Not kept is new", "/var/x/"), "/private/var/x/_Not kept is new");
        let line = |root: &str| {
            let sep = std::path::MAIN_SEPARATOR;
            readable(&format!("{root}{sep}_Not kept does not exist yet, it will be created"), Some(Path::new("/var/x")))
        };
        assert_eq!(line("/var/x"), ("The folder “_Not kept” will be created.".to_string(), false));
        assert_eq!(line("/private/var/y").0, "The folder “_Not kept” will be created.", "the line above it has the path");
    }

    #[test]
    fn a_place_outside_the_shoot_shows_its_whole_path() {
        let shoot = Path::new("/photos/Game");
        let name = |place: &str| place_name(Some(Path::new(place)), Some(shoot));
        assert_eq!(name("/photos/Game/_Not kept"), "_Not kept");
        assert_eq!(name("/Volumes/One/Selects"), "/Volumes/One/Selects");
        assert_eq!(name("/Volumes/Two/Selects"), "/Volumes/Two/Selects");
        assert_eq!(name("/photos/Game"), "/photos/Game");
    }

    #[test]
    fn the_check_counts_photos_before_files() {
        let words = |paths: &[&str]| {
            let mut files = Files::default();
            paths.iter().for_each(|path| files.add(path));
            files.words()
        };
        assert_eq!(words(&["/a/1.CR3", "/a/2.CR3", "/a/2.xmp"]), "2 photos and 1 .xmp file");
        assert_eq!(words(&["/a/1.CR3", "/a/1.JPG", "/a/1.xmp"]), "1 photo, 1 paired file and 1 .xmp file");
        assert_eq!(words(&["/a/1.CR3", "/b/1.CR3"]), "2 photos", "the same name in two folders is two photos");
    }
}
