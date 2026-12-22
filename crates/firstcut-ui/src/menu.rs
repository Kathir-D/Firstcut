//! The menus, described once. macOS shows them in the system menu bar (the app does that with
//! this description); Windows, Linux and the tests show them in the window.

use std::path::{Path, PathBuf};

use egui::{Align2, Sense, Ui, vec2};
use firstcut_engine::keymap::KeyChord;
use firstcut_engine::model::{Model, Phase, RecentShoot};
use firstcut_types::RatingMode;
use serde_json::{Value as Json, json};

use crate::cull::{CullScreen, ScreenView};
use crate::theme::{self, icon};

/// What a menu item does when it is chosen.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuAction {
    /// The same path a key takes, with the argument the key would carry.
    Key(&'static str, Option<i64>),
    /// A command with parameters no key carries.
    Dispatch(&'static str, Json),
    Compare(usize),
    OpenPath,
    /// A shoot from File → Open Recent.
    OpenRecent(PathBuf),
    Shortcuts,
    Quit,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub title: String,
    pub chord: Option<KeyChord>,
    pub enabled: bool,
    /// `Some` for an item that shows a state: a check mark, or the room for one.
    pub checked: Option<bool>,
    pub action: MenuAction,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Submenu(String, Vec<MenuEntry>),
    Separator,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub title: &'static str,
    pub entries: Vec<MenuEntry>,
}

/// Builds items with the chord the keymap has now, so a new key in Settings shows here too.
struct Builder<'a> {
    model: &'a Model,
    /// False while a dialog is up: the menus stay readable and do nothing behind it.
    open: bool,
}

impl Builder<'_> {
    fn key(&self, title: &str, command: &'static str, argument: Option<i64>, enabled: bool) -> MenuEntry {
        self.item(title, command, argument, enabled, None)
    }

    fn item(&self, title: &str, command: &'static str, argument: Option<i64>, enabled: bool, checked: Option<bool>) -> MenuEntry {
        MenuEntry::Item(MenuItem {
            title: title.to_string(),
            chord: self.model.keymap().primary_chord(command, argument, self.model.settings().rating_mode),
            enabled: enabled && self.open,
            checked,
            action: MenuAction::Key(command, argument),
        })
    }

    fn other(&self, title: &str, action: MenuAction, enabled: bool, checked: Option<bool>) -> MenuEntry {
        MenuEntry::Item(MenuItem { title: title.to_string(), chord: None, enabled: enabled && self.open, checked, action })
    }
}

impl CullScreen {
    /// The menus as they are now.
    pub fn menus(&self, model: &Model) -> Vec<Menu> {
        let build = Builder { model, open: !self.dialog_open(model) };
        let culling = model.phase() == Phase::Culling && !model.batches().is_empty();
        let ready = culling && model.can_act();
        // The photo commands need the photo on screen; the overview shows batches.
        let judging = ready && self.view != ScreenView::Batches;
        let mode = model.settings().rating_mode;
        let compare = |count: usize, title: &str| {
            let MenuEntry::Item(mut item) =
                build.item(title, "view.compare", i64::try_from(count).ok(), culling, Some(self.view == ScreenView::Compare(count)))
            else {
                return MenuEntry::Separator;
            };
            item.action = MenuAction::Compare(count);
            MenuEntry::Item(item)
        };
        let mode_item = |title: &str, value: RatingMode| {
            build.other(title, MenuAction::Dispatch("settings.ratingMode", json!({ "mode": value.as_str() })), true, Some(mode == value))
        };
        let label = |title: &str, color: &str, argument: Option<i64>| match argument {
            Some(argument) => build.key(title, "label.set", Some(argument), judging),
            None => build.other(title, MenuAction::Dispatch("label.set", json!({ "color": color })), judging, None),
        };
        let mut recents: Vec<MenuEntry> = model
            .recents()
            .iter()
            .map(|shoot| {
                let name = match twin_place(&shoot.folder, &shoot.name, model) {
                    Some(place) => format!("{} in {place}", shoot.name),
                    None => shoot.name.clone(),
                };
                let title = format!("{name} ({})", recent_detail(shoot));
                build.other(&title, MenuAction::OpenRecent(shoot.folder.clone()), model.folder() != Some(&shoot.folder), None)
            })
            .collect();
        if recents.is_empty() {
            recents.push(build.other("No Recent Shoots", MenuAction::OpenRecent(PathBuf::new()), false, None));
        }
        let mut quit = build.other("Quit Firstcut", MenuAction::Quit, true, None);
        if let MenuEntry::Item(item) = &mut quit {
            item.enabled = true;
        }
        vec![
            Menu {
                title: "File",
                entries: vec![
                    build.key("Open Folder…", "file.open", None, true),
                    build.other("Open Path…", MenuAction::OpenPath, true, None),
                    MenuEntry::Submenu("Open Recent".to_string(), recents),
                    build.key("Close Folder", "file.close", None, model.phase() != Phase::Welcome),
                    MenuEntry::Separator,
                    build.key("Finish…", "cull.finish", None, ready),
                    MenuEntry::Separator,
                    build.key("Settings…", "settings.open", None, true),
                    MenuEntry::Separator,
                    quit,
                ],
            },
            Menu { title: "Edit", entries: vec![build.key("Undo", "edit.undo", None, culling), build.key("Redo", "edit.redo", None, culling)] },
            Menu {
                title: "View",
                entries: vec![
                    build.item("Loupe", "view.loupe", None, culling, Some(self.view == ScreenView::Loupe)),
                    build.item("Grid", "view.grid", None, culling, Some(self.view == ScreenView::Grid)),
                    compare(2, "Compare 2"),
                    compare(3, "Compare 3"),
                    compare(4, "Compare 4"),
                    build.item("Batches", "view.batches", None, culling, Some(self.view == ScreenView::Batches)),
                    MenuEntry::Separator,
                    build.item(
                        "Zoom to 100%",
                        "zoom.toggle",
                        None,
                        culling && !matches!(self.view, ScreenView::Grid | ScreenView::Batches),
                        Some(self.is_zoomed()),
                    ),
                    build.item("Keep Zoom on Next Photo", "zoom.lock.toggle", None, true, Some(model.zoom_lock())),
                    MenuEntry::Separator,
                    build.item("Info", "panel.info", None, culling, Some(self.info_visible)),
                    build.item("Shoot Counts", "hud.toggle", None, culling, Some(self.hud_visible)),
                    build.item("Focus Points", "overlay.af", None, culling, Some(self.af_visible(model))),
                    build.item("Clipping", "overlay.clipping", None, culling, Some(self.clipping_overlay)),
                    MenuEntry::Separator,
                    build.key("Full Screen", "app.fullScreen", None, true),
                ],
            },
            Menu {
                title: "Photo",
                entries: vec![
                    build.key("Next Photo", "photo.next", None, judging),
                    build.key("Previous Photo", "photo.previous", None, judging),
                    build.key("Next Batch", "batch.next", None, ready),
                    build.key("Previous Batch", "batch.previous", None, ready),
                    build.key("Go to Batch…", "batch.goto", None, ready && model.batches().len() > 1),
                    MenuEntry::Separator,
                    MenuEntry::Submenu(
                        "Stars".to_string(),
                        (0..=5)
                            .map(|stars| {
                                let title = match stars {
                                    0 => "None".to_string(),
                                    1 => "1 Star".to_string(),
                                    stars => format!("{stars} Stars"),
                                };
                                build.key(&title, "rate.stars", Some(stars), judging)
                            })
                            .collect(),
                    ),
                    MenuEntry::Submenu(
                        "Label".to_string(),
                        vec![
                            label("None", "none", None),
                            label("Red", "red", Some(6)),
                            label("Yellow", "yellow", Some(7)),
                            label("Green", "green", Some(8)),
                            label("Blue", "blue", Some(9)),
                            label("Purple", "purple", None),
                        ],
                    ),
                    build.key("Pick", "flag.pick", None, judging),
                    build.key("Keep or Not Keep", "keep.toggle", None, judging),
                    build.key("Reject", "flag.reject", None, judging),
                    build.key("Remove Pick or Reject", "flag.clear", None, judging),
                    build.key("Pick On or Off", "flag.toggle", None, judging),
                    build.key("Reject Whole Batch…", "batch.reject", None, judging && model.settings().reject_whole_batch),
                    MenuEntry::Separator,
                    mode_item("Rate with Stars", RatingMode::Stars),
                    mode_item("Rate Keep or Not Keep", RatingMode::KeepNotKeep),
                    build.item("Auto-Advance", "settings.autoAdvance.toggle", None, true, Some(model.auto_advance())),
                ],
            },
            Menu { title: "Help", entries: vec![build.other("Keyboard Shortcuts", MenuAction::Shortcuts, true, None)] },
        ]
    }

    /// The menu row for a platform without a system menu bar.
    pub(crate) fn menu_row(&mut self, ui: &mut Ui, model: &mut Model) {
        let menus = self.menus(model);
        let mut chosen = None;
        let frame = egui::Frame::new().fill(theme::FIELD).inner_margin(egui::Margin::symmetric(8, 2));
        egui::Panel::top("menu-bar").exact_size(28.0).show_separator_line(false).frame(frame).show(ui, |bar| {
            egui::MenuBar::new().ui(bar, |bar| {
                bar.spacing_mut().button_padding.x = 8.0;
                for menu in &menus {
                    bar.menu_button(menu.title, |list| {
                        if let Some(action) = entries(list, &menu.entries) {
                            chosen = Some(action);
                        }
                    });
                }
            });
        });
        if let Some(action) = chosen {
            let ctx = ui.ctx().clone();
            self.run_menu_action(&ctx, model, &action);
        }
    }
}

/// How far a recent shoot is: "412 of 708 rated", "marked" when it was culled in Keep mode, or the number of photos when none is.
pub(crate) fn recent_detail(shoot: &RecentShoot) -> String {
    let photos = shoot.photo_count as usize;
    match shoot.rated_count as usize {
        0 => theme::plural(photos, "photo"),
        rated => {
            let word = if shoot.rating_mode == firstcut_types::RatingMode::Stars { "rated" } else { "marked" };
            format!("{} of {} {word}", theme::number(rated), theme::number(photos))
        }
    }
}

/// Two shoots with one name are told apart by the folder around them.
pub(crate) fn twin_place(folder: &Path, name: &str, model: &Model) -> Option<String> {
    let twin = model.recents().iter().filter(|other| other.name == name).count() > 1;
    folder.parent().and_then(Path::file_name).filter(|_| twin).map(|place| place.to_string_lossy().into_owned())
}

/// The check column on the left of every menu.
const CHECK_COLUMN: f32 = 24.0;

fn entries(ui: &mut Ui, list: &[MenuEntry]) -> Option<MenuAction> {
    let font = theme::regular(theme::BODY);
    let measure = |text: &str| ui.painter().layout_no_wrap(text.to_string(), font.clone(), theme::TEXT).size().x;
    let keys = |item: &MenuItem| item.chord.as_ref().map(|chord| theme::chord_text(ui.ctx(), chord)).unwrap_or_default();
    let width = list
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item(item) => measure(&item.title) + measure(&keys(item)) + CHECK_COLUMN + 44.0,
            MenuEntry::Submenu(title, _) => measure(title) + CHECK_COLUMN + 44.0,
            MenuEntry::Separator => 0.0,
        })
        .fold(150.0, f32::max);
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut chosen = None;
    for entry in list {
        match entry {
            MenuEntry::Separator => {
                ui.add_space(4.0);
                theme::divider(ui);
                ui.add_space(4.0);
            }
            MenuEntry::Submenu(title, inner) => {
                ui.scope(|ui| {
                    ui.spacing_mut().button_padding.x = CHECK_COLUMN;
                    ui.menu_button(title, |ui| {
                        if let Some(action) = entries(ui, inner) {
                            chosen = Some(action);
                        }
                    });
                });
            }
            MenuEntry::Item(item) => {
                let sense = if item.enabled { Sense::click() } else { Sense::hover() };
                let (rect, response) = ui.allocate_exact_size(vec2(width, 26.0), sense);
                if item.enabled && response.hovered() {
                    ui.painter().rect_filled(rect, 4.0, theme::PLATE);
                }
                let color = if item.enabled { theme::TEXT } else { theme::FAINT };
                if item.checked == Some(true) {
                    let at = rect.left_center() + vec2(12.0, 0.0);
                    theme::paint_icon(ui.painter(), at, icon::CHECK, 13.0, color);
                }
                ui.painter().text(rect.left_center() + vec2(CHECK_COLUMN, 0.0), Align2::LEFT_CENTER, &item.title, font.clone(), color);
                let hint = if item.enabled && !response.hovered() { theme::SECONDARY } else { color };
                let chord = item.chord.as_ref().map(|chord| theme::chord_text(ui.ctx(), chord)).unwrap_or_default();
                ui.painter().text(rect.right_center() - vec2(10.0, 0.0), Align2::RIGHT_CENTER, chord, font.clone(), hint);
                response.widget_info(|| match item.checked {
                    Some(on) => egui::WidgetInfo::selected(egui::Role::Button, item.enabled, on, &item.title),
                    None => egui::WidgetInfo::labeled(egui::Role::Button, item.enabled, &item.title),
                });
                if response.clicked() {
                    chosen = Some(item.action.clone());
                    ui.close();
                }
            }
        }
    }
    chosen
}
