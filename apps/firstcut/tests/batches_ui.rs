//! The screens around the batches, under the headless harness: the question at the first open, the
//! overview, Go to Batch, and the ways into and out of a shoot. `culling_ui.rs` has the screens for
//! one photo.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod shared;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use eframe::egui::{self, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use firstcut_engine::model::{Model, Phase};
use firstcut_engine::registry::dispatch;
use firstcut_types::{BatchingMode, RatingMode};
use firstcut_ui::{CullScreen, FrameImages, MenuAction, MenuEntry, MenuItem};
use serde_json::json;

/// Minutes apart, so each group is a batch of its own in both modes. The first has two bursts
/// four seconds apart: one play.
const GROUPS: [&[&str]; 5] = [
    &["19:54:00", "19:54:00", "19:54:04", "19:54:04"],
    &["19:56:10", "19:56:10", "19:56:10"],
    &["19:59:31"],
    &["20:03:02", "20:03:02"],
    &["20:07:45", "20:07:45", "20:07:45"],
];

struct App {
    sessions: tempfile::TempDir,
    root: tempfile::TempDir,
    model: Rc<RefCell<Model>>,
    screen: Rc<RefCell<CullScreen>>,
}

fn write_shoot(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    let mut number = 0;
    for group in GROUPS {
        for (index, time) in group.iter().enumerate() {
            number += 1;
            let bytes =
                firstcut_meta::meta::cr3::SyntheticCr3::r8().at(&format!("2026:08:27 {time}")).subsec(&format!("{:02}", index * 3 + 1)).build();
            std::fs::write(folder.join(format!("IMG_{number:04}.CR3")), bytes).unwrap();
        }
    }
}

/// A shoot of five plays that was never opened before.
fn new_shoot() -> App {
    let sessions = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    write_shoot(&root.path().join("Game1JENKS"));
    let mut model = Model::new();
    model.attach_sessions_dir(sessions.path());
    model.open_folder_in(&root.path().join("Game1JENKS"), sessions.path()).unwrap();
    App { sessions, root, model: Rc::new(RefCell::new(model)), screen: Rc::new(RefCell::new(CullScreen::new())) }
}

fn open_shoot() -> App {
    let app = new_shoot();
    app.model.borrow_mut().set_up_folder(BatchingMode::Plays, RatingMode::Stars).unwrap();
    app
}

impl App {
    fn window(&self) -> Harness<'static> {
        self.window_of(1200.0, 760.0)
    }

    fn window_of(&self, width: f32, height: f32) -> Harness<'static> {
        let (model, screen) = (Rc::clone(&self.model), Rc::clone(&self.screen));
        let mut bank = HashMap::new();
        for (index, photo) in model.borrow().photos().iter().enumerate() {
            // Quiet greens and grays, and one portrait frame.
            let size = if index == 7 { [48, 72] } else { [72, 48] };
            let shade = 60 + (index * 37 % 90) as u8;
            let pixels = [shade / 2, shade, shade / 2 + 20, 255].repeat(size[0] * size[1]);
            bank.insert(photo.meta.id.0, Arc::new(egui::ColorImage::from_rgba_unmultiplied(size, &pixels)));
        }
        let mut harness = Harness::builder().renderer(shared::renderer()).with_size(egui::vec2(width, height)).build_ui(move |ui| {
            let mut model = model.borrow_mut();
            let current = model.current_photo_id().and_then(|id| bank.get(&id.0).map(|pixels| (id, pixels)));
            ui.ctx().set_os(egui::os::OperatingSystem::Mac);
            let failures = HashMap::new();
            let images = FrameImages { current, thumbs: &bank, display: &bank, failures: &failures, ..FrameImages::empty() };
            screen.borrow_mut().show(ui, &mut model, &images);
        });
        harness.run();
        harness
    }

    fn batch(&self) -> usize {
        self.model.borrow().current_batch_index()
    }

    fn visited(&self) -> Vec<bool> {
        self.model.borrow().batches().iter().map(|batch| batch.visited).collect()
    }

    fn item(&self, title: &str) -> MenuItem {
        fn find(entries: &[MenuEntry], title: &str) -> Option<MenuItem> {
            entries.iter().find_map(|entry| match entry {
                MenuEntry::Item(item) if item.title == title => Some(item.clone()),
                MenuEntry::Submenu(_, inner) => find(inner, title),
                _ => None,
            })
        }
        let menus = self.screen.borrow().menus(&self.model.borrow());
        menus.iter().find_map(|menu| find(&menu.entries, title)).unwrap_or_else(|| panic!("no menu item {title}"))
    }
}

#[test]
fn a_new_folder_asks_how_to_cull_and_keys_wait_for_the_answer() {
    let app = new_shoot();
    let mut window = app.window();
    window.snapshot("first-open");
    // A rating behind the question would be lost work the user did not see.
    window.key_press(Key::Num4);
    window.key_press(Key::Escape);
    window.run();
    assert!(app.model.borrow().setup_pending(), "neither a rating key nor Escape answers the question");
    assert_eq!(app.model.borrow().rated_count(), 0);
    assert!(!app.item("Close Folder").enabled, "the menus wait too");

    window.get_by_label("Bursts").click();
    // The toolbar has the same choice; the dialog is drawn after it.
    window.get_all_by_label("Keep").last().unwrap().click();
    window.run();
    window.snapshot("first-open-changed");
    window.get_by_label("Continue").click();
    window.run();
    {
        let model = app.model.borrow();
        assert!(!model.setup_pending());
        assert_eq!(model.settings().batching_mode, BatchingMode::Bursts);
        assert_eq!(model.settings().rating_mode, RatingMode::KeepNotKeep);
        assert_eq!(model.batches().len(), 6, "the play with two bursts is two batches");
    }

    // The answer is saved with the folder: a reopen does not ask.
    let folder = app.root.path().join("Game1JENKS");
    app.model.borrow_mut().close_folder().unwrap();
    app.model.borrow_mut().open_folder_in(&folder, app.sessions.path()).unwrap();
    window.run();
    assert!(window.query_by_label("Continue").is_none(), "a known folder does not ask");
    assert_eq!(app.model.borrow().batches().len(), 6);
    assert_eq!(app.model.borrow().settings().rating_mode, RatingMode::KeepNotKeep);
}

#[test]
fn return_answers_the_first_open_question_with_the_defaults() {
    let app = new_shoot();
    let mut window = app.window();
    window.key_press(Key::Enter);
    window.run();
    let model = app.model.borrow();
    assert!(!model.setup_pending());
    assert_eq!(model.settings().batching_mode, BatchingMode::Plays);
    assert_eq!(model.batches().len(), GROUPS.len());
}

#[test]
fn the_overview_shows_every_batch_and_return_opens_one() {
    let app = open_shoot();
    {
        let mut model = app.model.borrow_mut();
        dispatch(&mut model, "rate.stars", &json!({ "stars": 4 })).unwrap();
        dispatch(&mut model, "batch.next", &json!({})).unwrap();
    }
    let mut window = app.window();
    window.key_press(Key::B);
    window.run();
    window.snapshot("batches");
    assert!(window.query_by_label("Batch 1, 4 photos, 1 rated, opened").is_some());
    assert!(window.query_by_label("Batch 3, 1 photo, not opened").is_some());
    assert!(window.query_by_label("2 of 5 batches opened").is_some());
    assert_eq!(app.screen.borrow().cover_ids().len(), 5, "the app is told which covers are on screen");

    // The arrows move the selection and open nothing. A rating key has no photo to act on.
    window.key_press(Key::ArrowRight);
    window.run();
    window.key_press(Key::ArrowRight);
    window.key_press(Key::Num5);
    window.run();
    assert_eq!(app.batch(), 1, "looking at the list does not enter a batch");
    assert!(window.query_by_label("Batch 4 of 5").is_some(), "the toolbar tells about the selected batch");
    assert_eq!(app.visited(), [true, true, false, false, false]);
    assert_eq!(app.model.borrow().rated_count(), 1, "5 rated nothing behind the overview");
    assert!(!app.item("5 Stars").enabled);

    window.key_press(Key::Enter);
    window.run();
    assert_eq!(app.batch(), 3);
    assert_eq!(app.visited(), [true, true, false, true, false], "only the chosen batch is opened");
    assert!(app.item("Loupe").checked == Some(true), "the overview gives way to the photo");
    assert!(app.screen.borrow().cover_ids().is_empty());
}

#[test]
fn a_click_in_the_overview_opens_the_batch_in_the_view_it_came_from() {
    let app = open_shoot();
    let mut window = app.window();
    window.key_press(Key::G);
    window.run();
    window.get_by_label("Batches").click();
    window.run();
    window.get_by_label("Batch 5, 3 photos, not opened").click();
    window.run();
    assert_eq!(app.batch(), 4);
    assert_eq!(app.item("Grid").checked, Some(true));

    // B and Escape leave the overview without a change.
    window.key_press(Key::B);
    window.run();
    window.key_press(Key::ArrowUp);
    window.key_press(Key::ArrowLeft);
    window.key_press(Key::B);
    window.run();
    assert_eq!(app.batch(), 4);
    assert_eq!(app.item("Grid").checked, Some(true));
}

#[test]
fn go_to_batch_takes_a_number_and_refuses_one_that_does_not_exist() {
    let app = open_shoot();
    let mut window = app.window();
    window.key_press_modifiers(Modifiers::COMMAND, Key::L);
    window.run();
    window.run();
    window.get_by_label("Batch number").type_text("9");
    window.run();
    window.snapshot("go-to-batch");
    window.key_press(Key::Enter);
    window.run();
    assert_eq!(app.batch(), 0, "there is no batch 9");
    assert!(window.query_by_label("Go").is_some(), "the dialog waits for a number that exists");

    window.key_press(Key::Escape);
    window.run();
    window.key_press_modifiers(Modifiers::COMMAND, Key::L);
    window.run();
    window.run();
    window.get_by_label("Batch number").type_text("4");
    window.run();
    window.key_press(Key::Enter);
    window.run();
    assert_eq!(app.batch(), 3);
    assert!(window.query_by_label("Go").is_none());
    assert_eq!(app.visited(), [true, false, false, true, false], "the batches between are not opened");
}

#[test]
fn close_folder_goes_to_welcome_and_a_recent_shoot_resumes_in_place() {
    let app = open_shoot();
    let mut window = app.window();
    dispatch(&mut app.model.borrow_mut(), "batch.goto", &json!({ "index": 1 })).unwrap();
    dispatch(&mut app.model.borrow_mut(), "photo.next", &json!({})).unwrap();
    dispatch(&mut app.model.borrow_mut(), "rate.stars", &json!({ "stars": 5 })).unwrap();
    let photo = app.model.borrow().current_photo_id();

    window.key_press_modifiers(Modifiers::COMMAND, Key::W);
    window.run();
    assert_eq!(app.model.borrow().phase(), Phase::Welcome);
    window.snapshot("welcome-recent");
    // On Welcome the key has nothing to close, and that is not an error.
    window.key_press_modifiers(Modifiers::COMMAND, Key::W);
    window.run();
    assert_eq!(app.model.borrow().last_error(), None);

    let recent = app.item("Game1JENKS (1 of 13 rated)");
    let folder = app.root.path().join("Game1JENKS").canonicalize().unwrap();
    assert_eq!(recent.action, MenuAction::OpenRecent(folder.clone()));
    window.get_by_label("Game1JENKS, 1 of 13 rated").click();
    window.run();
    let asked = app.screen.borrow_mut().take_open_request().unwrap();
    assert_eq!(asked, folder);
    app.model.borrow_mut().open_folder_in(&asked, app.sessions.path()).unwrap();
    window.run();
    assert_eq!(app.batch(), 1);
    assert_eq!(app.model.borrow().current_photo_id(), photo, "the same photo is current");
    assert!(!app.item("Game1JENKS (1 of 13 rated)").enabled, "the open shoot is not offered again");
}

#[test]
fn a_first_start_has_an_empty_open_recent_menu() {
    let screen = Rc::new(RefCell::new(CullScreen::new()));
    let app = App { sessions: tempfile::tempdir().unwrap(), root: tempfile::tempdir().unwrap(), model: Rc::new(RefCell::new(Model::new())), screen };
    assert!(!app.item("No Recent Shoots").enabled);
    assert!(!app.item("Close Folder").enabled);
}

#[test]
fn the_toolbar_opens_another_folder_while_culling() {
    let app = open_shoot();
    let mut window = app.window();
    window.get_by_label("Open folder").click();
    window.run();
    assert_eq!(app.screen.borrow_mut().take_pick_request(), Some(firstcut_ui::PickRequest::OpenFolder));
}

#[test]
fn a_typed_path_that_is_not_a_folder_says_so_in_the_dialog() {
    let app = open_shoot();
    let mut window = app.window();
    app.screen.borrow_mut().run_menu_action(&window.ctx.clone(), &mut app.model.borrow_mut(), &MenuAction::OpenPath);
    window.run();
    window.run();
    window.get_by_label("Folder path").type_text("/no/such/folder");
    window.run();
    window.key_press(Key::Enter);
    window.run();
    assert!(window.query_by_label("There is no folder at this path.").is_some());
    window.snapshot("open-path-missing");
    assert_eq!(app.screen.borrow_mut().take_open_request(), None);
    assert_eq!(app.model.borrow().last_error(), None, "the dialog says it, not an alert after it");
}

#[test]
fn finish_leaves_the_user_on_a_photo_that_is_still_there() {
    let app = open_shoot();
    let run = |id: &str, args: serde_json::Value| dispatch(&mut app.model.borrow_mut(), id, &args).unwrap();
    run("batch.goto", json!({ "index": 3 }));
    run("rate.stars", json!({ "stars": 5 }));
    // The user stands in a batch that Finish empties.
    run("batch.goto", json!({ "index": 1 }));
    run("photo.next", json!({}));
    let mut window = app.window();
    for label in ["Finish…", "Continue", "Continue", "Continue", "Finish", "Done"] {
        window.get_by_label(label).click();
        window.run();
    }
    let model = app.model.borrow();
    assert_eq!(model.photos().len(), 1);
    assert!(model.current_photo().is_some(), "the cursor goes to a photo that is left");
    assert_eq!(model.batches().len(), 1, "a batch without photos is not listed");
}

#[test]
fn settings_change_how_the_open_shoot_is_batched() {
    let app = open_shoot();
    let mut window = app.window();
    dispatch(&mut app.model.borrow_mut(), "batch.goto", &json!({ "index": 4 })).unwrap();
    window.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    window.run();
    window.get_by_label("Batch by: Plays").click();
    window.run();
    window.get_by_label("Bursts").click();
    window.run();
    assert_eq!(app.model.borrow().settings().batching_mode, BatchingMode::Bursts);
    assert!(app.model.borrow().batches().iter().any(|batch| batch.visited), "opened batches stay");
}

#[test]
fn the_new_screens_fit_the_smallest_window() {
    let app = new_shoot();
    let mut window = app.window_of(700.0, 460.0);
    window.snapshot("first-open-small");
    window.key_press(Key::Enter);
    window.run();
    window.key_press(Key::B);
    window.run();
    window.snapshot("batches-small");
}
