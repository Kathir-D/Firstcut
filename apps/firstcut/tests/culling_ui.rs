//! The culling screen under the headless harness — the plan's "one headless-UI snapshot"
//! (docs/v2-plan.md §6, M1): a real session opened on synthetic CR3s, pixels the test mints
//! itself (the synthetic CR3 carries no embedded JPEG by design, so the app's decode bank is
//! stood in for by this bank), keyboard events through the same input path a real window has,
//! and the same `dispatch` the other surfaces use.
//!
//! The PNGs live in `tests/snapshots/`; a stale image is regenerated with
//! `UPDATE_SNAPSHOTS=true cargo test -p firstcut`.
//!
//! §4.5's never-crash lints are a product-code rule; this is a tests-only crate, so the
//! panic paths tests are allowed to take (clippy.toml's `allow-*-in-tests`) are granted here
//! at file scope.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod shared;

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui;
use egui_kittest::kittest::Queryable;
use firstcut_engine::model::Model;
use firstcut_types::{BatchingMode, Histogram, RatingMode};
use firstcut_ui::{CullScreen, FrameImages, PickRequest};

/// Three synthetic CR3s 10 ms apart (one burst, so one batch) in a scratch shoot, opened.
fn shoot() -> (tempfile::TempDir, tempfile::TempDir, Model) {
    let sessions = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    // A fixed shoot name: the toolbar shows it, and the snapshots must not carry a random
    // temp-directory suffix.
    let folder = root.path().join("Game1JENKS");
    std::fs::create_dir(&folder).unwrap();
    for index in 1..=3u32 {
        let bytes = firstcut_meta::meta::cr3::SyntheticCr3::r8().at("2026:08:27 19:54:00").subsec(&format!("{index:02}")).build();
        std::fs::write(folder.join(format!("IMG_000{index}.CR3")), bytes).unwrap();
    }
    let mut model = Model::new();
    model.open_folder_in(&folder, sessions.path()).unwrap_or_else(|err| panic!("the test shoot opens: {err}"));
    model.set_up_folder(BatchingMode::Plays, RatingMode::Stars).unwrap();
    (sessions, root, model)
}

/// Solid-colour 64×48 "photos" keyed by the model's real photo ids — no decoder involved;
/// the screen paints what the app supplies.
fn bank(model: &Model, colors: &[(u8, u8, u8)]) -> HashMap<u64, Arc<egui::ColorImage>> {
    let mut bank = HashMap::new();
    for (index, photo) in model.photos().iter().enumerate() {
        let (red, green, blue) = colors[index % colors.len()];
        let rgba: Vec<u8> = [red, green, blue, 255].repeat(64 * 48);
        bank.insert(photo.meta.id.0, Arc::new(egui::ColorImage::from_rgba_unmultiplied([64, 48], &rgba)));
    }
    bank
}

#[test]
fn the_culling_screen_shows_the_strip_and_rates_through_keys() {
    let (_sessions, _folder, model) = shoot();
    let bank = bank(&model, &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);
    // A deterministic hump for all four channels, so the Info panel's histogram is painted
    // from real data in the snapshot instead of an empty plate.
    let mut histogram = Histogram::empty();
    for index in 0..64 {
        let hump = |centre: f32| (1.0 - (index as f32 - centre).abs() / 64.0).max(0.02);
        histogram.luma[index] = hump(30.0);
        histogram.red[index] = hump(20.0);
        histogram.green[index] = hump(30.0);
        histogram.blue[index] = hump(40.0);
    }
    // The harness keeps the paint closure for its whole life, so the state it paints lives
    // behind cells: borrowed exclusively for the length of one frame, read in slices after.
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images =
            FrameImages { current, thumbs: &bank, histogram: Some(&histogram), display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    {
        let model = state.borrow();
        assert_eq!(model.phase(), firstcut_engine::model::Phase::Culling);
    }
    let first = state.borrow().current_photo_id().map(|id| id.0);
    harness.snapshot("culling");

    // The keyboard is the dispatch path: rates the photo under the cursor, then moves.
    harness.key_press(egui::Key::Num4);
    harness.key_press(egui::Key::ArrowRight);
    harness.run();

    {
        let model = state.borrow();
        assert_eq!(model.current_photo_index(), 1, "the arrow moved the cursor");
        let photo = model.photos().iter().find(|photo| Some(photo.meta.id.0) == first).unwrap();
        assert_eq!(photo.rating.stars, 4, "the 4 key rated the first photo");
    }
    harness.snapshot("culling-after-rating");

    // The Info panel is view state toggled from the keyboard (v1's I); the histogram rides in
    // from the app's decode frame, already orientation-safe.
    harness.key_press(egui::Key::I);
    harness.run();
    harness.snapshot("culling-info-panel");

    // The toolbar switches the mode through the registry; in Keep mode P means keep/not-keep,
    // not the pick flag.
    harness.get_by_label("Keep").click();
    harness.run();
    {
        let model = state.borrow();
        assert_eq!(model.settings().rating_mode, firstcut_types::RatingMode::KeepNotKeep);
        assert!(!model.current_photo().unwrap().rating.keep, "the current photo starts not kept");
    }
    harness.key_press(egui::Key::P);
    harness.run();
    {
        let model = state.borrow();
        assert!(model.current_photo().unwrap().rating.keep, "P kept the current photo in Keep mode");
    }
    harness.snapshot("culling-keep-mode");

    // G is the grid; a click in the contact sheet moves the cursor through the same registry
    // walk the filmstrip uses.
    harness.key_press(egui::Key::G);
    harness.run();
    harness.snapshot("culling-grid");
    harness.get_by_label("grid: IMG_0001.CR3").click();
    harness.run();
    {
        let model = state.borrow();
        assert_eq!(model.current_photo_index(), 0, "the grid click moved the cursor");
    }

    // Compare 2-up from the grid: the batch's frames side by side with shared zoom/pan.
    harness.key_press(egui::Key::C);
    harness.run();
    harness.snapshot("culling-compare");

    // The cheat sheet is generated from the registry; the File menu's Open dialog leaves a
    // request for the app rather than opening a session in the screen.
    harness.key_press(egui::Key::Questionmark);
    harness.run();
    harness.snapshot("culling-shortcuts");
    harness.key_press(egui::Key::Questionmark);
    harness.run();
}

/// The clipping overlay (J) is painted from the display pixels the loupe already has: a white
/// frame is entirely at the highlight threshold, so every sampled cell is marked. The thresholds
/// themselves come from the Viewer settings (250/255 and 5/255 by default).
#[test]
fn the_clipping_overlay_marks_highlight_clipped_pixels() {
    let (_sessions, _folder, model) = shoot();
    let bank = bank(&model, &[(255, 255, 255)]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.key_press(egui::Key::J);
    harness.run();
    harness.snapshot("culling-clipping");
}

/// ⌘O asks the app for the system's folder panel. File → Open Path… is the typed way, for a folder
/// the panel is slow to reach.
#[test]
fn the_open_folder_dialog_takes_a_path() {
    let (_sessions, _folder, model) = shoot();
    let bank = bank(&model, &[(160, 32, 32)]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::O);
    harness.run();
    assert_eq!(screen.borrow_mut().take_pick_request(), Some(PickRequest::OpenFolder), "⌘O asks for the system panel");

    harness.get_by_label("File").click();
    harness.run();
    harness.snapshot("menu-file");
    harness.get_by_label("Open Path…").click();
    harness.run();
    harness.snapshot("open-folder-dialog");
    let card = tempfile::tempdir().unwrap();
    // The field has focus: type, Return opens, with no click in between.
    harness.event(egui::Event::Text(card.path().display().to_string()));
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(screen.borrow_mut().take_open_request(), Some(card.path().to_path_buf()), "typing reached the field");
}

/// The Welcome screen lists the shoots the sessions directory already knows and leaves an open
/// request when one is chosen; the engine owns the open, so the screen never touches a Session.
#[test]
fn the_welcome_screen_lists_recent_shoots_and_asks_to_resume() {
    let (sessions, _root, _opened) = shoot();
    let mut model = Model::new();
    model.attach_sessions_dir(sessions.path());
    assert_eq!(model.phase(), firstcut_engine::model::Phase::Welcome);
    assert_eq!(model.recents().len(), 1);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let empty = HashMap::new();

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images =
            FrameImages { current: None, thumbs: &empty, histogram: None, display: &empty, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.snapshot("welcome-recents");
    harness.get_by_label("Game1JENKS, 3 photos").click();
    harness.run();
    let requested = screen.borrow_mut().take_open_request().expect("choosing a recent asks the app to open it");
    assert!(requested.ends_with("Game1JENKS"), "the request is the shoot folder, got {}", requested.display());
}

/// ⇧X asks before it flags a whole batch, and the confirmation dispatches the engine's single
/// command; the setting gates the key (off by default), so the dialog cannot appear unexpectedly.
#[test]
fn the_whole_batch_reject_asks_first_and_flags_every_frame() {
    let (_sessions, _root, mut model) = shoot();
    model.set_reject_whole_batch(true);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::X);
    harness.run();
    harness.snapshot("reject-batch-dialog");
    assert!(state.borrow().photos().iter().all(|photo| photo.rating.flag != firstcut_types::Flag::Reject), "opening the dialog changes nothing");

    harness.get_by_label("Reject").click();
    harness.run();
    assert!(state.borrow().photos().iter().all(|photo| photo.rating.flag == firstcut_types::Flag::Reject), "confirming flags the batch");
}

/// The Finish flow end to end through the sheet's own buttons: confirm → summary → options →
/// dry run → execute → report → undo. The shoot is real, so the files move and come back.
#[test]
fn the_finish_sheet_moves_the_shoot_and_undoes_it() {
    let (_sessions, root, mut model) = shoot();
    model.rate_stars(5);
    let folder = root.path().join("Game1JENKS");
    // The default destination exists up front, so the snapshot carries no temp-directory path in
    // the "will be created" warning (the move itself is identical either way).
    std::fs::create_dir(folder.join("_Not kept")).unwrap();
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.get_by_label("Finish…").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "confirm");

    harness.get_by_label("Continue").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "summary");

    harness.get_by_label("Continue").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "options");
    // The line under the field shows the whole path, which is a new temporary one in each run. The
    // picture has a fixed one.
    let resolved = folder.join("_Not kept");
    assert!(harness.query_by_label(&resolved.display().to_string()).is_some(), "the resolved path is shown");
    #[cfg(not(windows))]
    {
        let aim = |folder: &str| {
            let args = serde_json::json!({ "action": "subfolder", "folder": folder });
            firstcut_engine::registry::dispatch(&mut state.borrow_mut(), "finish.unkept", &args).unwrap();
        };
        aim("/Volumes/Photos/Not kept");
        harness.run();
        harness.snapshot("finish-options");
        aim("_Not kept");
        harness.run();
    }

    harness.get_by_label("Continue").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "dryRun");
    let ops = match state.borrow().finish_stage() {
        firstcut_engine::finish::FinishStage::DryRun { plan, .. } => plan.ops.len(),
        other => panic!("expected a dry run, got {}", other.name()),
    };
    assert!(ops >= 2, "the two unkept photos have work planned: {ops}");
    // The picture shows the pointer where it clicked Preview, and a long temporary path moves that
    // button down one line.
    harness.remove_cursor();
    harness.run();
    harness.snapshot("finish-dry-run");

    harness.get_by_label("Finish").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "report");
    assert_eq!(state.borrow().photos().len(), 1, "only the 5-star photo is still in the shoot");
    let raws = |path: &std::path::Path| {
        std::fs::read_dir(path)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext.eq_ignore_ascii_case("CR3")))
            .count()
    };
    assert_eq!(raws(&folder), 1, "the kept RAW stays in the shoot folder (its XMP sidecar rides beside it)");
    assert_eq!(raws(&folder.join("_Not kept")), 2);

    harness.get_by_label("Undo Finish").click();
    harness.run();
    assert_eq!(state.borrow().photos().len(), 3, "undo brings every file back");
    assert_eq!(raws(&folder), 3, "the moved RAWs are back in the shoot folder");
    assert_eq!(raws(&folder.join("_Not kept")), 0);
    assert!(folder.join("_Not kept").is_dir(), "a folder that was there before the run stays");
    assert!(!folder.join("_Not kept").join(".firstcut-finished").exists(), "without the run's marker");

    harness.get_by_label("Done").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "hidden");
}

/// The window's own mode: the files move on another thread, the sheet says so until the report is
/// in, and the run can still be undone after the sheet was closed.
#[test]
fn a_background_finish_reaches_its_report_and_the_summary_offers_the_undo() {
    let (_sessions, root, mut model) = shoot();
    model.rate_stars(5);
    model.set_background_finish(true);
    let folder = root.path().join("Game1JENKS");
    // While the model does not listen to the run, its sheet stands still for the snapshot.
    let listening = std::cell::Cell::new(true);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);
    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        if listening.get() {
            model.drain_session_messages();
        }
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current: None, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.borrow_mut().show(ui, &mut model, &images);
    });
    // `step`, not `run`: the running screen asks for the next frame for as long as it is up.
    let settle = |harness: &mut egui_kittest::Harness<'_>| {
        let began = std::time::Instant::now();
        harness.step();
        while state.borrow().is_finish_running() {
            assert!(began.elapsed() < std::time::Duration::from_secs(30), "the run never reported");
            std::thread::sleep(std::time::Duration::from_millis(5));
            harness.step();
        }
        harness.run();
    };

    harness.run();
    for label in ["Finish…", "Continue", "Continue", "Continue"] {
        harness.get_by_label(label).click();
        harness.run();
    }
    // On macOS the temporary folder is opened through a symlink, and the plan has it resolved.
    let creates = "The folder “_Not kept” will be created.";
    assert!(harness.query_by_label(creates).is_some(), "the folder is named from the shoot, however the shoot was opened");
    listening.set(false);
    harness.get_by_label("Finish").click();
    harness.step();
    harness.step();
    assert_eq!(state.borrow().finish_stage().name(), "running");
    assert!(harness.query_by_label("Stop").is_some(), "a run can be stopped");
    harness.snapshot("finish-running");
    listening.set(true);
    settle(&mut harness);
    assert_eq!(state.borrow().finish_stage().name(), "report");
    assert_eq!(state.borrow().photos().len(), 1);
    harness.snapshot("finish-report");
    harness.get_by_label("Done").click();
    harness.run();

    harness.get_by_label("Finish…").click();
    harness.run();
    harness.get_by_label("Continue").click();
    harness.run();
    harness.snapshot("finish-undo-last");
    harness.get_by_label("Undo Last Finish").click();
    settle(&mut harness);
    assert_eq!(state.borrow().photos().len(), 3, "every photo is back");
    assert_eq!(state.borrow().batches().len(), 1, "and back in the batch it left");
    assert!(!folder.join("_Not kept").exists());
}

/// A permanent delete arms the typed gate: the sheet's Finish button stays disabled until the
/// word is typed, and the model refuses the run as well (tested in the engine).
#[test]
fn the_finish_sheet_shows_the_typed_gate_for_a_permanent_delete() {
    let (_sessions, _root, mut model) = shoot();
    let mut general = model.settings().clone();
    general.finish_unkept = firstcut_engine::finish::UnkeptAction::DeletePermanently;
    model.set_general_settings(general);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.get_by_label("Finish…").click();
    harness.run();
    harness.get_by_label("Continue").click();
    harness.run();
    harness.get_by_label("Continue").click();
    harness.run();
    harness.get_by_label("Continue").click();
    harness.run();
    match state.borrow().finish_stage() {
        firstcut_engine::finish::FinishStage::DryRun { requires_typed_confirmation, .. } => {
            assert!(requires_typed_confirmation, "a permanent delete arms the typed gate")
        }
        other => panic!("expected a dry run, got {}", other.name()),
    }

    harness.snapshot("finish-delete");
    harness.get_by_role(egui::accesskit::Role::TextInput).type_text("DELETE");
    harness.run();
    harness.get_by_label("Delete 3 photos").click();
    harness.run();
    assert_eq!(state.borrow().finish_stage().name(), "report");
    assert!(state.borrow().photos().is_empty(), "every photo was unkept and deleted");
}

/// Errors become an alert window that stays until OK, and OK is the registry's
/// `error.dismiss` (the UI never clears engine state directly).
#[test]
fn an_error_shows_a_dismissible_alert() {
    let (_sessions, _root, model) = shoot();
    let state = std::cell::RefCell::new(model);
    state.borrow_mut().fail_open("the folder could not be read".to_string());
    let screen = std::cell::RefCell::new(CullScreen::new());
    let empty: HashMap<u64, Arc<egui::ColorImage>> = HashMap::new();

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images =
            FrameImages { current: None, thumbs: &empty, histogram: None, display: &empty, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.snapshot("error-alert");
    assert_eq!(state.borrow().last_error(), Some("the folder could not be read"));
    harness.get_by_label("OK").click();
    harness.run();
    assert_eq!(state.borrow().last_error(), None, "OK goes through error.dismiss");
}

/// Settings opens with ⌘, over whatever is showing, applies immediately through the model, and
/// writes the file: the General tab's checkbox and the Viewer tab's zoom lock both come back
/// after a fresh read.
#[test]
fn the_settings_window_edits_general_and_viewer_through_the_model() {
    let (_sessions, _root, mut model) = shoot();
    let settings_dir = tempfile::tempdir().unwrap();
    let settings_file = settings_dir.path().join("settings.json");
    model.attach_settings_store(firstcut_engine::settings::SettingsStore::at(&settings_file));
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    harness.run();
    harness.snapshot("settings-general");
    harness.get_by_label("Go to the next photo").click();
    harness.run();
    assert!(state.borrow().settings().auto_advance, "the General tab writes through the model");

    harness.get_by_label("Viewer").click();
    harness.run();
    harness.run();
    harness.snapshot("settings-viewer");
    harness.get_by_label("Keep the zoom on the next photo").click();
    harness.run();
    assert!(state.borrow().zoom_lock(), "the Viewer tab writes through the model");

    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    harness.run();
    let reread = firstcut_engine::settings::SettingsStore::at(&settings_file);
    assert!(reread.current().general.auto_advance);
    assert!(reread.current().viewer.zoom_lock);
}

/// Settings → Keyboard records a chord into the user's `keymap.json`; the effective map then
/// routes the new key and the old one is gone.
#[test]
fn the_keyboard_tab_records_a_chord_into_the_user_keymap() {
    let (_sessions, _root, mut model) = shoot();
    let keymap_dir = tempfile::tempdir().unwrap();
    let keymap_file = keymap_dir.path().join("keymap.json");
    model.attach_keymap_store(firstcut_engine::keymap::KeymapStore::at(&keymap_file));
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let bank = bank(&state.borrow(), &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Comma);
    harness.run();
    harness.get_by_label("Keyboard").click();
    harness.run();
    harness.run();
    harness.snapshot("settings-keyboard");

    // Record Next photo again as Shift+Cmd+A. It is on screen without scrolling, unlike the
    // commands further down the list.
    harness.get_by_label("Next photo: →").click();
    harness.run();
    harness.snapshot("settings-keyboard-recording");
    let modifiers = egui::Modifiers { command: true, shift: true, ..Default::default() };
    harness.key_press_modifiers(modifiers, egui::Key::A);
    harness.run();

    let chord = firstcut_engine::keymap::KeyChord::new(
        firstcut_engine::keymap::KeyName::A,
        vec![firstcut_engine::keymap::Modifier::Shift, firstcut_engine::keymap::Modifier::Command],
    );
    let bound = state.borrow().keymap().binding(&chord, firstcut_types::RatingMode::Stars).map(|binding| binding.command.clone());
    assert_eq!(bound.as_deref(), Some("photo.next"));

    let reread = firstcut_engine::keymap::KeymapStore::at(&keymap_file);
    assert!(
        reread.overrides().bindings.iter().any(|binding| binding.command == "photo.next" && binding.key == firstcut_engine::keymap::KeyName::A),
        "the recorder writes the override file"
    );
    assert_eq!(
        reread.effective().primary_chord("photo.next", None, firstcut_types::RatingMode::Stars).map(|chord| chord.display()),
        Some("Shift+Cmd+A".to_string())
    );

    // Close Settings and prove the new chord routes: Shift+Cmd+A steps forward, the old Right
    // arrow no longer does.
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness.run();
    harness.key_press_modifiers(modifiers, egui::Key::A);
    harness.run();
    assert_eq!(state.borrow().current_photo_index(), 1, "the recorded chord runs photo.next");
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    assert_eq!(state.borrow().current_photo_index(), 1, "the replaced chord no longer runs it");
}

#[test]
fn a_card_with_two_rolls_asks_which_shoot_to_open() {
    use std::path::PathBuf;
    let (_sessions, _folder, model) = shoot();
    let bank = bank(&model, &[(160, 32, 32), (32, 96, 160), (32, 160, 96)]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let first = PathBuf::from("/card/DCIM/100CANON");
    let second = PathBuf::from("/card/DCIM/101CANON");
    screen.borrow_mut().ask_bundle(vec![first.clone(), second]);

    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let mut screen = screen.borrow_mut();
        let current_id = model.current_photo_id();
        let current = current_id.and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.show(ui, &mut model, &images);
    });

    harness.run();
    harness.snapshot("bundle-chooser");
    harness.get_by_label("100CANON, DCIM").click();
    harness.run();
    assert_eq!(screen.borrow_mut().take_open_request(), Some(first), "the chosen roll is the open request");
}

/// The filmstrip follows the cursor and draws only the cells it can show: after fifty steps
/// through a sixty-frame burst the current frame's cell is on screen, and the first frame's
/// cell (far off the left edge) is not drawn at all.
#[test]
fn the_filmstrip_follows_the_cursor_and_draws_only_visible_cells() {
    let sessions = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("LongBurst");
    std::fs::create_dir(&folder).unwrap();
    for index in 1..=60u32 {
        let bytes = firstcut_meta::meta::cr3::SyntheticCr3::r8().at("2026:08:27 19:54:00").subsec(&format!("{index:02}")).build();
        std::fs::write(folder.join(format!("IMG_{index:04}.CR3")), bytes).unwrap();
    }
    let mut model = Model::new();
    model.open_folder_in(&folder, sessions.path()).unwrap();
    model.set_up_folder(BatchingMode::Plays, RatingMode::Stars).unwrap();
    let bank = bank(&model, &[(160, 32, 32), (32, 96, 160)]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current: None, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.borrow_mut().show(ui, &mut model, &images);
    });
    harness.run();
    assert!(harness.query_by_label("filmstrip: IMG_0001.CR3").is_some(), "the first cell shows at the start");
    for _ in 0..50 {
        harness.key_press(egui::Key::ArrowRight);
    }
    harness.run();
    let index = state.borrow().current_photo_index();
    assert_eq!(index, 50, "fifty steps moved the cursor fifty frames");
    let name = format!("filmstrip: IMG_{:04}.CR3", index + 1);
    assert!(harness.query_by_label(&name).is_some(), "the current cell is on screen");
    assert!(harness.query_by_label("filmstrip: IMG_0001.CR3").is_none(), "an off-screen cell is not drawn");
    // A narrower window keeps the current cell in the middle.
    harness.set_size(egui::vec2(640.0, 420.0));
    harness.run();
    let cell = harness.get_by_label(&name).rect();
    assert!((cell.center().x - 320.0).abs() < 4.0, "the strip follows after a resize: {cell:?}");
    // The last photo ends at the edge of the strip, at every width.
    harness.set_size(egui::vec2(1200.0, 760.0));
    for _ in 0..12 {
        harness.key_press(egui::Key::ArrowRight);
    }
    harness.run();
    harness.set_size(egui::vec2(640.0, 420.0));
    harness.run();
    let last = harness.get_by_label("filmstrip: IMG_0060.CR3").rect();
    assert!(last.right() <= 640.0 && last.right() > 600.0, "the last photo is all on screen: {last:?}");
}

/// A photo the decoder gave up on shows why, in the loupe, instead of "Loading…" for ever.
#[test]
fn a_photo_that_failed_to_decode_shows_the_reason() {
    let (_sessions, _folder, model) = shoot();
    let empty = HashMap::new();
    let current = model.current_photo_id().unwrap();
    let failures = HashMap::from([(current.0, "/shoot/IMG_0001.CR3 (Display): /shoot/IMG_0001.CR3: has no embedded JPEG to display".to_string())]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current: None, thumbs: &empty, histogram: None, display: &empty, failures: &failures, ..FrameImages::empty() };
        screen.borrow_mut().show(ui, &mut model, &images);
    });
    harness.run();
    harness.snapshot("failed-photo");
    assert!(harness.query_by_label("Could not open this photo").is_some(), "the loupe names the failure");
    assert!(
        harness.query_by_label("The file has no preview that Firstcut can show. It may be damaged or incomplete.").is_some(),
        "and gives the reason, with no path"
    );
    assert!(harness.query_by_label("Loading…").is_none(), "it does not wait for pixels that never come");
    // The next photo has not failed: it still waits honestly.
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    assert!(harness.query_by_label("Loading…").is_some());
}

/// Settings → Viewer → Info Panel Fields decides what the Info panel shows.
#[test]
fn the_info_panel_shows_only_the_fields_the_user_chose() {
    let (sessions, _folder, mut model) = shoot();
    let bank = bank(&model, &[(160, 32, 32)]);
    model.attach_settings_store(firstcut_engine::settings::SettingsStore::at(&sessions.path().join("settings.json")));
    let mut viewer = model.viewer_settings();
    viewer
        .info_fields
        .retain(|field| !matches!(field, firstcut_engine::settings::InfoFieldJson::Histogram | firstcut_engine::settings::InfoFieldJson::Dimensions));
    model.set_viewer_settings(viewer);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current: None, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.borrow_mut().show(ui, &mut model, &images);
    });
    harness.run();
    harness.key_press(egui::Key::I);
    harness.run();
    assert!(harness.query_by_label("File size").is_some(), "a chosen field shows");
    assert!(harness.query_by_label("Batch").is_some(), "a chosen field shows");
    assert!(harness.query_by_label("Dimensions").is_none(), "a field turned off is not shown");
    assert!(harness.query_by_label("Histogram").is_none(), "the histogram turned off is not drawn");
}

/// Z is the keyboard's click-zoom: fit to 1:1 at the pane's centre, and back.
#[test]
fn z_zooms_the_loupe_to_one_to_one_and_back() {
    let (_sessions, _folder, model) = shoot();
    let bank = bank(&model, &[(160, 32, 32)]);
    let state = std::cell::RefCell::new(model);
    let screen = std::cell::RefCell::new(CullScreen::new());
    let mut harness = egui_kittest::Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(1200.0, 760.0)).build_ui(|ui| {
        let mut model = state.borrow_mut();
        let current = model.current_photo_id().and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
        ui.ctx().set_os(egui::os::OperatingSystem::Mac);
        let images = FrameImages { current, thumbs: &bank, histogram: None, display: &bank, failures: &HashMap::new(), ..FrameImages::empty() };
        screen.borrow_mut().show(ui, &mut model, &images);
    });
    harness.run();
    assert!(!screen.borrow().is_zoomed());
    harness.key_press(egui::Key::Z);
    harness.run();
    // A 6000-pixel sensor in a pane about 1150 points wide: 1:1 is several times the fit.
    assert!(screen.borrow().zoom() > 2.0, "Z zoomed to 1:1, got {}", screen.borrow().zoom());
    harness.key_press(egui::Key::Z);
    harness.run();
    assert!(!screen.borrow().is_zoomed(), "Z again returns to fit");
}
