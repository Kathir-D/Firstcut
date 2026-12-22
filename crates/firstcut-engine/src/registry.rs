//! The command registry (docs/v2-plan.md §4.3): every user-visible action is a stable string id
//! with one dispatch entry, so the UI, the CLI, the control channel, and the MCP server are all
//! the same verbs in the same shapes, and the keymap references ids, not code.
//!
//! Generated consumers (the menu, the ⌘? cheatsheet, MCP tool definitions) list [`REGISTRY`];
//! the semantic half of each id is stable across them. Nothing here may mutate a [`Model`]
//! except through its methods — the §4.3 one-way rule, stated in code.

use std::path::Path;

use serde_json::{Map, Value, json};

use firstcut_types::{BatchingMode, ColorLabel, RatingMode, Tier};

use crate::model::Model;

/// One user-visible action: its stable id, one-line description, and its parameters (name, type).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CommandDef {
    pub id: &'static str,
    pub description: &'static str,
    /// `(name, type)` pairs in order; empty for the parameter-less commands.
    pub params: &'static [(&'static str, &'static str)],
}

/// The M1 vertical-slice registry: every leg of §6 speaks these ids.
pub const REGISTRY: &[CommandDef] = &[
    // Open
    CommandDef {
        id: "file.open",
        description: "Open a shoot folder",
        params: &[("path", "folder path"), ("sessionDir", "optional: sessions directory override (tests, bench)")],
    },
    CommandDef { id: "file.close", description: "Save everything and return to Welcome", params: &[] },
    CommandDef { id: "file.recents", description: "The shoots Welcome and File > Open Recent offer, newest first, as JSON", params: &[] },
    CommandDef {
        id: "folder.setUp",
        description: "Answer the first-open prompt for the open folder",
        params: &[("batchBy", r#""plays" | "bursts""#), ("rateWith", r#""stars" | "keep""#)],
    },
    // Navigation
    CommandDef { id: "photo.previous", description: "Cursor one photo back (arrows rule at batch edges)", params: &[] },
    CommandDef { id: "photo.next", description: "Cursor one photo forward (arrows rule at batch edges)", params: &[] },
    CommandDef { id: "photo.goto", description: "Cursor to a photo inside the current batch", params: &[("index", "uint (0 .. batch size)")] },
    CommandDef {
        id: "photo.select",
        description: "Cursor to any photo in the shoot in one step (the batches between stay unvisited)",
        params: &[("batch", "uint (0 .. batch count)"), ("index", "uint (0 .. batch size)")],
    },
    CommandDef { id: "batch.previous", description: "Enter the batch before the current one", params: &[] },
    CommandDef { id: "batch.next", description: "Enter the batch after the current one", params: &[] },
    CommandDef {
        id: "batch.jump",
        description: "Jump a whole batch: forward to the next batch's first photo, back to the previous batch's last",
        params: &[("direction", r#""forward" | "back""#)],
    },
    CommandDef { id: "batch.goto", description: "Go to a batch by its position", params: &[("index", "uint (0 .. batch count)")] },
    // Rating
    CommandDef { id: "rate.stars", description: "Set the current photo's stars (0..=5)", params: &[("stars", "uint 0..=5")] },
    CommandDef {
        id: "rate.starsAndAdvance",
        description: "Set the current photo's stars (1..=5) and advance whatever auto-advance says",
        params: &[("stars", "uint 1..=5")],
    },
    CommandDef { id: "flag.pick", description: "Toggle the current photo's pick flag", params: &[] },
    CommandDef { id: "flag.reject", description: "Reject the current photo", params: &[] },
    CommandDef { id: "flag.clear", description: "Clear the current photo's flag", params: &[] },
    CommandDef { id: "flag.toggle", description: "Toggle no-flag/pick on the current photo", params: &[] },
    CommandDef { id: "keep.set", description: "Keep the current photo (idempotent)", params: &[] },
    CommandDef { id: "keep.unset", description: "Un-keep the current photo (idempotent)", params: &[] },
    CommandDef { id: "keep.toggle", description: "Toggle keep on the current photo", params: &[] },
    CommandDef {
        id: "label.set",
        description: "Set or clear the current photo's colour label",
        params: &[("color", r#""red"|"yellow"|"green"|"blue"|"purple"|"none""#)],
    },
    CommandDef { id: "batch.reject", description: "Reject every photo in the current batch (Reject-Whole-Batch setting only)", params: &[] },
    // Edits
    CommandDef { id: "edit.undo", description: "Undo one rating step (navigates back to it)", params: &[] },
    CommandDef { id: "edit.redo", description: "Redo one rating step (navigates back to it)", params: &[] },
    CommandDef { id: "error.dismiss", description: "Dismiss the error alert", params: &[] },
    // Settings the slice moves
    CommandDef { id: "settings.ratingMode", description: "Stars or Keep/Not-keep", params: &[("mode", r#""stars" | "keep""#)] },
    CommandDef {
        id: "settings.batchingMode",
        description: "Batch by plays or by bursts; the open folder's batches that were not seen are cut again",
        params: &[("mode", r#""plays" | "bursts""#)],
    },
    CommandDef { id: "settings.autoAdvance", description: "Auto-advance after every rating change", params: &[("on", "bool")] },
    CommandDef { id: "settings.autoAdvance.toggle", description: "Flip auto-advance for this session", params: &[] },
    CommandDef {
        id: "settings.arrowsAtBatchEnd",
        description: "What a plain arrow does at a batch edge: stop, or continue into the next batch",
        params: &[("behavior", r#""stop" | "continue""#)],
    },
    CommandDef { id: "settings.keepStars", description: "Stars that make a keep in stars mode", params: &[("stars", "4 | 5")] },
    // Finish Cull (todo.md §9.7, docs/contracts/app-model.md)
    CommandDef { id: "cull.finish", description: "Open the Finish Cull sheet: summary, options, dry run, execute", params: &[] },
    CommandDef { id: "finish.confirm", description: "Answer the \"Confirm before Finish\" question", params: &[] },
    CommandDef { id: "finish.options", description: "Move from the summary to the options screen", params: &[] },
    CommandDef {
        id: "finish.unkept",
        description: "Choose what happens to the photos that were not kept",
        params: &[("action", r#""markRejected" | "subfolder" | "trash" | "delete" | "nothing""#), ("folder", "subfolder name (subfolder only)")],
    },
    CommandDef {
        id: "finish.kept",
        description: "Choose what happens to the kept photos",
        params: &[("action", r#""none" | "copy" | "move" | "splitTier" | "splitStars" | "list""#), ("path", "destination (everything but none)")],
    },
    CommandDef { id: "finish.preview", description: "Build and show the dry run without touching the disk", params: &[] },
    CommandDef { id: "finish.execute", description: "Run the dry run", params: &[("confirm", r#"the typed word, when the dry run requires one"#)] },
    CommandDef { id: "finish.back", description: "One screen back in the Finish sheet", params: &[] },
    CommandDef { id: "finish.undo", description: "Reverse the last Finish run (from its report, or from the summary screen)", params: &[] },
    CommandDef { id: "finish.cancel", description: "Close the Finish sheet, or stop a run that is moving files", params: &[] },
    CommandDef { id: "finish.state", description: "The Finish sheet's stage and its data, as JSON", params: &[] },
    // Queries
    CommandDef { id: "engine.state", description: "The cursor, phase, counts and last error, as JSON", params: &[] },
    CommandDef { id: "engine.batches", description: "Every batch: first file, photo and rated counts, visited, as JSON", params: &[] },
    CommandDef { id: "engine.commands", description: "This list, as JSON", params: &[] },
];

/// The one dispatch entry. A software surface calls `dispatch` with an id and a JSON object; it
/// never touches a `Model` field itself. Unknown ids and bad parameters are `Err`, not silent
/// no-ops, so a remote caller can tell a mistyped verb from an effect that did not apply.
pub fn dispatch(model: &mut Model, id: &str, params: &Value) -> Result<Value, String> {
    // Messages the session queued before this call (an XMP failure on an earlier rating, a
    // re-batch) answer right here, so a driver sees its own world before the next command runs.
    model.drain_session_messages();
    let result = dispatch_inner(model, id, params);
    // And a session message from THIS command (a failed sidecar write on a rating, say) is
    // reported against the result the caller just got.
    model.drain_session_messages();
    result
}

/// Whether the driver may act: only in the culling phase, and only outside transitions.
fn may_act(model: &Model) -> bool {
    model.can_act()
}

fn dispatch_inner(model: &mut Model, id: &str, params: &Value) -> Result<Value, String> {
    match id {
        "file.open" => {
            let path = string_param(params, "path")?;
            match params.get("sessionDir") {
                Some(Value::String(dir)) => model.open_folder_in(Path::new(&path), Path::new(dir))?,
                None => model.open_folder(Path::new(&path))?,
                Some(_) => return Err("sessionDir: expected a folder path (string)".to_string()),
            }
            Ok(state(model))
        }

        "file.close" => {
            model.close_folder()?;
            Ok(state(model))
        }
        "file.recents" => {
            let shoots: Vec<Value> = model
                .recents()
                .iter()
                .map(|shoot| {
                    json!({
                        "path": shoot.folder.display().to_string(),
                        "name": shoot.name,
                        "photoCount": shoot.photo_count,
                        "ratedCount": shoot.rated_count,
                    })
                })
                .collect();
            Ok(json!({ "recents": shoots }))
        }
        "folder.setUp" => {
            let batching = batching_mode_param(params, "batchBy")?;
            let rating = rating_mode_param(params, "rateWith")?;
            model.set_up_folder(batching, rating)?;
            Ok(state(model))
        }

        "photo.previous" => navigate(model, |m| m.move_photo(-1)),
        "photo.next" => navigate(model, |m| m.move_photo(1)),
        "photo.goto" => {
            let index = uint_param(params, "index")?;
            navigate(model, |m| m.go_to_photo(index as usize))
        }
        "photo.select" => {
            let batch = uint_param(params, "batch")?;
            let index = uint_param(params, "index")?;
            navigate(model, |m| m.select_photo(batch as usize, index as usize))
        }
        "batch.previous" => navigate(model, |m| m.move_batch(-1)),
        "batch.next" => navigate(model, |m| m.move_batch(1)),
        "batch.goto" => {
            let index = uint_param(params, "index")?;
            let count = model.batches().len();
            match usize::try_from(index) {
                Ok(index) if index < count => navigate(model, |m| m.go_to_batch(index)),
                _ => Err(format!("batch.goto: the shoot has {count} batches")),
            }
        }
        "batch.jump" => match string_param(params, "direction")?.as_str() {
            "forward" => navigate(model, |m| m.jump_batch(true)),
            "back" => navigate(model, |m| m.jump_batch(false)),
            other => Err(format!("batch.jump: direction is forward or back, not {other:?}")),
        },

        "rate.stars" => {
            let stars = uint_param(params, "stars")?;
            if stars > 5 {
                return Err("rate.stars: stars is 0..=5".to_string());
            }
            let applied = model.rate_stars(stars as u8);
            rate_result(model, applied)
        }
        "rate.starsAndAdvance" => {
            let stars = uint_param(params, "stars")?;
            if !(1..=5).contains(&stars) {
                return Err("rate.starsAndAdvance: stars is 1..=5".to_string());
            }
            let applied = model.rate_stars_and_advance(stars as u8);
            rate_result(model, applied)
        }
        "flag.pick" => let_applied(model, |m| m.toggle_pick_flag()),
        "flag.reject" => let_applied(model, |m| m.reject_flag()),
        "flag.clear" => let_applied(model, |m| m.unflag()),
        "flag.toggle" => let_applied(model, |m| m.toggle_flag()),
        "keep.set" => let_applied(model, |m| m.set_keep()),
        "keep.unset" => let_applied(model, |m| m.set_not_keep()),
        "keep.toggle" => let_applied(model, |m| m.toggle_keep()),
        "label.set" => {
            let color = string_param(params, "color")?;
            let label = color_label(&color).ok_or_else(|| format!("label.set: color is one of red yellow green blue purple none, not {color:?}"))?;
            let_applied(model, |m| m.set_label(label))
        }
        "batch.reject" => {
            let applied = model.reject_current_batch();
            let mut view = state(model);
            if let Some(object) = view.as_object_mut() {
                object.insert("reverted".to_string(), Value::Bool(applied));
            }
            Ok(view)
        }

        "edit.undo" | "edit.redo" => {
            let moved = if id == "edit.undo" { model.undo() } else { model.redo() };
            let mut view = json_move(moved, cursor_of(model));
            if let Some(object) = view.as_object_mut() {
                object.insert("edited".to_string(), Value::Bool(moved));
            }
            Ok(view)
        }

        "settings.ratingMode" => {
            let mode = rating_mode_param(params, "mode")?;
            model.set_rating_mode(mode);
            Ok(json!({ "ratingMode": mode.to_db() }))
        }
        "settings.batchingMode" => {
            let mode = batching_mode_param(params, "mode")?;
            model.set_batching_mode(mode);
            Ok(json!({ "batchingMode": mode.as_str(), "batchCount": model.batches().len() }))
        }
        "settings.autoAdvance" => {
            model.set_auto_advance(bool_param(params, "on")?);
            Ok(json!({ "autoAdvance": model.auto_advance() }))
        }
        "settings.autoAdvance.toggle" => {
            model.toggle_auto_advance();
            Ok(json!({ "autoAdvance": model.auto_advance() }))
        }
        "settings.arrowsAtBatchEnd" => {
            model.set_arrow_behavior(match string_param(params, "behavior")?.as_str() {
                "stop" => crate::model::ArrowBehavior::Stop,
                "continue" => crate::model::ArrowBehavior::ContinueIntoNextBatch,
                other => return Err(format!("settings.arrowsAtBatchEnd: behavior is stop or continue, not {other:?}")),
            });
            Ok(json!({ "arrowBehavior": "set", "behavior": string_param(params, "behavior")? }))
        }
        "settings.keepStars" => {
            let stars = uint_param(params, "stars")?;
            model.set_keep_stars(stars as u8);
            Ok(json!({ "keepStars": model.settings().keep_stars }))
        }

        "error.dismiss" => {
            model.dismiss_error();
            Ok(json!({ "dismissed": true }))
        }

        "cull.finish" => {
            model.start_finish()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.confirm" => {
            model.confirm_finish()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.options" => {
            model.show_finish_options()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.unkept" => {
            let folder = match string_param(params, "action")?.as_str() {
                "markRejected" => firstcut_fileops::UnkeptAction::MarkRejectedInXmp,
                "subfolder" => firstcut_fileops::UnkeptAction::MoveToSubfolder(optional_string_param(params, "folder").unwrap_or_default()),
                "trash" => firstcut_fileops::UnkeptAction::MoveToTrash,
                "delete" => firstcut_fileops::UnkeptAction::DeletePermanently,
                "nothing" => firstcut_fileops::UnkeptAction::Nothing,
                other => return Err(format!("finish.unkept: action is one of markRejected subfolder trash delete nothing, not {other:?}")),
            };
            model.set_finish_options(Some(folder), None)?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.kept" => {
            let path = || optional_string_param(params, "path").unwrap_or_default();
            let kept = match string_param(params, "action")?.as_str() {
                "none" => firstcut_fileops::KeptAction::None,
                "copy" => firstcut_fileops::KeptAction::CopyTo(path()),
                "move" => firstcut_fileops::KeptAction::MoveTo(path()),
                "splitTier" => firstcut_fileops::KeptAction::SplitByTier(path()),
                "splitStars" => firstcut_fileops::KeptAction::SplitByStars(path()),
                "list" => firstcut_fileops::KeptAction::WriteList(path()),
                other => return Err(format!("finish.kept: action is one of none copy move splitTier splitStars list, not {other:?}")),
            };
            model.set_finish_options(None, Some(kept))?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.preview" => {
            model.run_finish_dry_run()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.execute" => {
            let confirmation = optional_string_param(params, "confirm");
            model.execute_finish(confirmation.as_deref())?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.back" => {
            model.back_finish()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.undo" => {
            model.undo_finish()?;
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.cancel" => {
            model.cancel_finish();
            Ok(json!({ "finish": model.finish_stage().to_json() }))
        }
        "finish.state" => Ok(json!({ "finish": model.finish_stage().to_json() })),

        "engine.state" => Ok(state(model)),
        "engine.batches" => {
            let batches: Vec<Value> = model
                .batches()
                .iter()
                .enumerate()
                .map(|(index, batch)| {
                    let first = batch.photo_ids.first().and_then(|id| model.photo(*id));
                    json!({
                        "index": index,
                        "photoCount": batch.count(),
                        "ratedCount": model.rated_in_batch(index),
                        "visited": batch.visited,
                        "file": first.map_or("", |photo| photo.meta.rel_path.as_str()),
                    })
                })
                .collect();
            Ok(json!({ "batches": batches }))
        }
        "engine.commands" => Ok(json!({ "commands": REGISTRY })),
        unknown => Err(format!("no such command: {unknown:?} (engine.commands lists them)")),
    }
}

// --- result shapes --------------------------------------------------------------------------

/// What a navigation command replies: whether anything moved, and where the cursor is now.
fn navigate(model: &mut Model, move_cursor: impl FnOnce(&mut Model)) -> Result<Value, String> {
    let (batch, photo) = (model.current_batch_index(), model.current_photo_index());
    let may_act_before = may_act(model);
    move_cursor(model);
    let moved = if may_act_before { (model.current_batch_index(), model.current_photo_index()) != (batch, photo) } else { false };
    Ok(json_move(moved, cursor_of(model)))
}

/// Rate-and-report, structured so the model is borrowed once (`rate_photo` may flush the XMP
/// writer, which the result builder also needs the model for).
fn let_applied(model: &mut Model, apply: impl FnOnce(&mut Model) -> Option<firstcut_types::Rating>) -> Result<Value, String> {
    let applied = apply(model);
    rate_result(model, applied)
}

/// What a rating command replies: whether it applied, and the rating now.
fn rate_result(model: &mut Model, applied: Option<firstcut_types::Rating>) -> Result<Value, String> {
    let mut view = json_move(applied.is_some(), cursor_of(model));
    if let Some(object) = view.as_object_mut() {
        // `applied` says the rating changed; a no-op (the same value again) stays false, and
        // `moved` is the cursor's key, not a rating's.
        object.insert("applied".to_string(), Value::Bool(applied.is_some()));
    }
    if let Some(rating) = applied
        && let Some(object) = view.as_object_mut()
    {
        object.insert("rating".to_string(), rating_json(rating));
    }
    Ok(view)
}

fn json_move(moved: bool, mut cursor: Value) -> Value {
    let mut view = Map::new();
    view.insert("moved".to_string(), Value::Bool(moved));
    if let Some(cursor_object) = cursor.as_object_mut() {
        view.append(cursor_object);
    }
    Value::Object(view)
}

/// The cursor, in JSON: the batch and photo it points at, and that photo's rating.
fn cursor_of(model: &Model) -> Value {
    let photo = model.current_photo();
    json!({
        "batchIndex": model.current_batch_index(),
        "photoIndex": model.current_photo_index(),
        "photoId": model.current_photo_id().map(|id| id.0),
        "file": photo.map_or(String::new(), |p| p.meta.rel_path.clone()),
        "rating": photo.map_or(Value::Null, |p| rating_json(p.rating)),
    })
}

/// The state query: what the surfaces bind to, as JSON.
fn state(model: &Model) -> Value {
    let mut counts = Map::new();
    for (tier, count) in &model.counts_by_tier() {
        counts.insert(tier_name(*tier).to_string(), (*count).into());
    }
    json!({
        "phase": phase_name(model),
        "folderName": model.folder_name(),
        "folder": model.folder().map(|folder| folder.display().to_string()),
        "ratingMode": model.settings().rating_mode.to_db(),
        "batchingMode": model.settings().batching_mode.as_str(),
        "setupPending": model.setup_pending(),
        "photoCount": model.photos().len(),
        "batchCount": model.batches().len(),
        "currentBatchIndex": model.current_batch_index(),
        "currentPhotoIndex": model.current_photo_index(),
        "canAct": model.can_act(),
        "autoAdvance": model.auto_advance(),
        "ratedCount": model.rated_count(),
        "countsByTier": Value::Object(counts),
        "lastError": model.last_error().unwrap_or(""),
    })
}

fn phase_name(model: &Model) -> &'static str {
    match model.phase() {
        crate::model::Phase::Welcome => "welcome",
        crate::model::Phase::Loading => "loading",
        crate::model::Phase::Culling => "culling",
    }
}

fn tier_name(tier: Tier) -> &'static str {
    match tier {
        Tier::Keep => "keep",
        Tier::Good => "good",
        Tier::Maybe => "maybe",
        Tier::Unrated => "unrated",
        Tier::Rejected => "rejected",
    }
}

/// A `Rating` as JSON, the read shape for every result that carries one.
fn rating_json(rating: firstcut_types::Rating) -> Value {
    json!({
        "stars": rating.stars,
        "flag": flag_name(rating.flag),
        "label": rating.label.map(ColorLabel::as_str),
        "keep": rating.keep,
    })
}

fn flag_name(flag: firstcut_types::Flag) -> &'static str {
    match flag {
        firstcut_types::Flag::None => "none",
        firstcut_types::Flag::Pick => "pick",
        firstcut_types::Flag::Reject => "reject",
    }
}

fn color_label(name: &str) -> Option<Option<ColorLabel>> {
    match name {
        "none" => Some(None),
        "red" => Some(Some(ColorLabel::Red)),
        "yellow" => Some(Some(ColorLabel::Yellow)),
        "green" => Some(Some(ColorLabel::Green)),
        "blue" => Some(Some(ColorLabel::Blue)),
        "purple" => Some(Some(ColorLabel::Purple)),
        _ => None,
    }
}

// --- parameter plumbing ----------------------------------------------------------------------

fn string_param(params: &Value, name: &str) -> Result<String, String> {
    match params.get(name) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("{name}: expected a string")),
        None => Err(format!("{name}: missing")),
    }
}

/// A parameter that may be absent; `None` for a missing key and for JSON `null`.
fn optional_string_param(params: &Value, name: &str) -> Option<String> {
    match params.get(name) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    }
}

fn rating_mode_param(params: &Value, name: &str) -> Result<RatingMode, String> {
    let value = string_param(params, name)?;
    value.parse().map_err(|()| format!("{name}: stars or keep, not {value:?}"))
}

fn batching_mode_param(params: &Value, name: &str) -> Result<BatchingMode, String> {
    let value = string_param(params, name)?;
    value.parse().map_err(|()| format!("{name}: plays or bursts, not {value:?}"))
}

fn uint_param(params: &Value, name: &str) -> Result<u64, String> {
    match params.get(name) {
        Some(Value::Number(number)) => number.as_u64().ok_or_else(|| format!("{name}: expected an unsigned integer")),
        Some(_) => Err(format!("{name}: expected a number")),
        None => Err(format!("{name}: missing")),
    }
}

fn bool_param(params: &Value, name: &str) -> Result<bool, String> {
    match params.get(name) {
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("{name}: expected a boolean")),
        None => Err(format!("{name}: missing")),
    }
}
