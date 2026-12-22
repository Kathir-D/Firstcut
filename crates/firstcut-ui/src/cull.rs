//! The culling window: its state, its keys, the toolbar, the status line, Welcome and the small
//! dialogs. The surfaces that show photos are in `photos.rs`.
//!
//! Every action here goes through [`dispatch`]: the keyboard, the menus and the filmstrip are
//! just command origins, indistinguishable from the CLI and the control channel as far as the
//! model is concerned (app-model.md). The screen reads the model freely — ids, cursor, ratings —
//! and never writes a field itself.
//!
//! Pixels are not this crate's business: [`FrameImages`] delivers decoded photos to paint, and
//! the app decides what decodes and when. What the screen owns is the texture cache (a pass
//! through `ctx.load_texture`, so an unchanged photo costs nothing) and the zoom/pan the user is
//! in the middle of.

use std::path::{Path, PathBuf};
use std::time::Instant;

use egui::{Align, Align2, Color32, Key, Layout, Rect, Role, Sense, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use firstcut_engine::model::{Model, Phase};
use firstcut_engine::registry::dispatch;
use firstcut_types::{PhotoId, RatingMode};
use serde_json::{Value as Json, json};

use crate::FrameImages;
use crate::batches::{GoToBatch, Overview};
use crate::finish_sheet::FinishSheet;
use crate::first_open::FirstOpen;
use crate::input::{chord_from_event, repeatable};
use crate::marks::{self, Picks, marks, rating_summary, tier_line};
use crate::menu::{MenuAction, recent_detail, twin_place};
use crate::open_path::OpenPath;
use crate::photos::{Textures, file_name_of};
use crate::settings_screen::SettingsScreen;
use crate::theme::{self, Emphasis, icon};
use crate::{inspector, shortcuts};

/// What the area above the filmstrip shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScreenView {
    Loupe,
    Grid,
    /// Two, three or four frames of the current batch.
    Compare(usize),
    /// Every batch of the shoot, one frame for each.
    Batches,
}

/// A question only the operating system's own panel can answer. The app shows the panel and
/// hands the answer to [`CullScreen::offer_pick`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickRequest {
    /// The shoot to open.
    OpenFolder,
    /// Where the kept photos of this Finish go: a folder, or the list file.
    FinishFolder,
    FinishList,
    /// Where the photos that are not kept go.
    UnkeptFolder,
    /// The same three for the defaults in Settings.
    DefaultFinishFolder,
    DefaultFinishList,
    DefaultUnkeptFolder,
    KeymapImport,
    KeymapExport,
}

/// What the app tells the screen about the window around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WindowChrome {
    /// The system menu bar shows the menus, so the window has no menu row.
    pub native_menus: bool,
    /// The toolbar is also the title bar: this much room on its left belongs to the window
    /// buttons, and its empty parts move the window. `None` under an ordinary title bar.
    pub title_inset: Option<f32>,
}

pub(crate) const TOOLBAR_HEIGHT: f32 = 52.0;
const STATUS_HEIGHT: f32 = 28.0;

pub struct CullScreen {
    pub(crate) textures: Textures,
    /// The zoom relative to the fit-to-pane size (1.0 = the whole photo shown).
    pub(crate) zoom: f32,
    /// The pan while zoomed in; the pane centres the photo at rest.
    pub(crate) pan: Vec2,
    /// Z asked for 100% at the focus point (or the centre, when the file names none); the loupe knows the fit, so it applies it.
    pub(crate) zoom_to_native: bool,
    /// The zoom that is 100% for the photo in the loupe, once its size is known.
    pub(crate) native: Option<f32>,
    /// The viewer's backing size from the last frame, in physical pixels — the display tier's
    /// decode target. Zero until the pane has been laid out.
    pub(crate) viewport_pixels: Vec2,
    /// Where the photos were drawn last frame, in points.
    pub(crate) photo_area: Option<Rect>,
    /// The shoot counts in the status line (H).
    pub(crate) hud_visible: bool,
    /// The inspector (I).
    pub(crate) info_visible: bool,
    pub(crate) histogram_rgb: bool,
    /// The photo the loupe framed last, so a move can reset zoom unless zoom lock is on.
    pub(crate) last_photo: Option<u64>,
    pub(crate) view: ScreenView,
    /// The wanted width of a grid frame, from the slider in the status line.
    pub(crate) grid_size: f32,
    /// The AF overlay's session toggle; `None` means "use the Viewer setting".
    pub(crate) af_overlay: Option<bool>,
    /// The clipping overlay's session toggle (J), off by default like v1.
    pub(crate) clipping_overlay: bool,
    pub(crate) overview: Overview,
    go_to_batch: GoToBatch,
    first_open: FirstOpen,
    open_path: OpenPath,
    /// The app owns opening, so the screen only leaves a request behind.
    open_request: Option<PathBuf>,
    pick_request: Option<PickRequest>,
    shortcut_sheet: bool,
    pub(crate) settings: SettingsScreen,
    /// The photo field's gray, from Settings → Viewer. Defaults to v1's 0.12.
    pub(crate) background: Color32,
    /// `hud_visible` is view state that starts from Settings → Viewer; this makes the setting
    /// apply once, on the first culling frame, without fighting H for the rest of the session.
    hud_initialized: bool,
    /// Shift+X's confirmation. The engine owns the command; this only asks first.
    reject_dialog: bool,
    /// The Finish sheet. The engine owns the stage; this holds the typed word between frames.
    finish_sheet: FinishSheet,
    /// The shoot folders inside a camera-card root, when there is more than one. The app finds
    /// them and asks the screen to choose; culling has to name one shoot, not a whole card.
    bundle_choices: Vec<PathBuf>,
    /// The context draws with the app's fonts; see [`theme::is_installed`].
    fonts_ready: bool,
    /// The photo the filmstrip last scrolled to. When the cursor moves away from it, the strip
    /// scrolls the new one into the middle. The grid keeps its own.
    pub(crate) strip_followed: Option<(u64, u32, u32)>,
    pub(crate) strip_settles: bool,
    pub(crate) grid_followed: Option<u64>,
    pub(crate) loading_since: Option<(PhotoId, Instant)>,
    chrome: WindowChrome,
}

impl Default for CullScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl CullScreen {
    pub fn new() -> Self {
        Self {
            textures: Textures::default(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            zoom_to_native: false,
            native: None,
            viewport_pixels: Vec2::ZERO,
            photo_area: None,
            hud_visible: true,
            info_visible: false,
            histogram_rgb: false,
            last_photo: None,
            view: ScreenView::Loupe,
            grid_size: 240.0,
            af_overlay: None,
            clipping_overlay: false,
            overview: Overview::default(),
            go_to_batch: GoToBatch::default(),
            first_open: FirstOpen::default(),
            open_path: OpenPath::default(),
            open_request: None,
            pick_request: None,
            shortcut_sheet: false,
            settings: SettingsScreen::default(),
            background: theme::FIELD,
            hud_initialized: false,
            reject_dialog: false,
            finish_sheet: FinishSheet::default(),
            bundle_choices: Vec::new(),
            fonts_ready: false,
            strip_followed: None,
            strip_settles: false,
            grid_followed: None,
            loading_since: None,
            chrome: WindowChrome::default(),
        }
    }

    pub fn set_chrome(&mut self, chrome: WindowChrome) {
        self.chrome = chrome;
    }

    /// The viewer's backing size in physical pixels, or `(0, 0)` before the first layout. The app
    /// fits each photo's own aspect into this rectangle, so a 3:2 frame on a 16:9 monitor does
    /// not ask for the monitor's unused width.
    pub fn viewport_size(&self) -> (u32, u32) {
        let physical = |points: f32| if points.is_finite() && points > 0.0 { points.round().min(u32::MAX as f32) as u32 } else { 0 };
        (physical(self.viewport_pixels.x), physical(self.viewport_pixels.y))
    }

    /// Where the photos are, so the app can put its Debug HUD inside that area.
    pub fn photo_area(&self) -> Option<Rect> {
        self.photo_area
    }

    /// Whether the photo is larger than fit-to-pane (the 100% tier).
    pub fn is_zoomed(&self) -> bool {
        self.zoom > 1.01
    }

    /// The zoom relative to fit. The app uses it to size the display decode: 2× a 1350 px fit is
    /// 2700 px, not the 6000 px sensor.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The folder the user chose to open, if any. The app takes it and runs its own asynchronous
    /// open; the screen never opens a session itself.
    pub fn take_open_request(&mut self) -> Option<PathBuf> {
        self.open_request.take()
    }

    /// A question for the system's file panel, once.
    pub fn take_pick_request(&mut self) -> Option<PickRequest> {
        self.pick_request.take()
    }

    /// The panel's answer. A cancelled panel needs no call: the screen is where the user left it.
    pub fn offer_pick(&mut self, model: &mut Model, request: PickRequest, path: PathBuf) {
        let text = path.to_string_lossy().into_owned();
        match request {
            PickRequest::OpenFolder => {
                self.open_path.visible = false;
                self.open_request = Some(path);
            }
            PickRequest::UnkeptFolder => FinishSheet::set_unkept_folder(model, &text),
            PickRequest::DefaultUnkeptFolder => SettingsScreen::set_unkept_folder(model, &text),
            PickRequest::FinishFolder | PickRequest::FinishList => FinishSheet::set_destination(model, &text),
            PickRequest::DefaultFinishFolder | PickRequest::DefaultFinishList => SettingsScreen::set_destination(model, &text),
            PickRequest::KeymapImport => self.settings.import_keymap(model, &path),
            PickRequest::KeymapExport => self.settings.export_keymap(model, &path),
        }
    }

    /// A card root held several shoots. The screen asks which one; choosing one goes through
    /// the same request as the typed path and the system panel.
    pub fn ask_bundle(&mut self, choices: Vec<PathBuf>) {
        if choices.len() > 1 {
            self.bundle_choices = choices;
        }
    }

    /// A chord is being recorded in Settings → Keyboard. The app takes its menu shortcuts away
    /// meanwhile, so the system does not answer the key first.
    pub fn is_recording_key(&self) -> bool {
        self.settings.is_capturing()
    }

    /// Something modal is up. Keys and menus do nothing behind it.
    pub fn dialog_open(&self, model: &Model) -> bool {
        self.settings.visible
            || self.open_path.visible
            || self.go_to_batch.visible
            || model.setup_pending()
            || self.reject_dialog
            || self.shortcut_sheet
            || !self.bundle_choices.is_empty()
            || model.finish_stage().is_visible()
            || model.last_error().is_some()
    }

    pub(crate) fn af_visible(&self, model: &Model) -> bool {
        self.af_overlay.unwrap_or_else(|| model.viewer_settings().af_overlay)
    }

    /// Changes the view. Compare and the loupe each start at fit.
    pub(crate) fn set_view(&mut self, view: ScreenView) {
        if self.view != view {
            self.view = view;
            self.fit();
        }
    }

    pub(crate) fn fit(&mut self) {
        self.zoom = 1.0;
        self.pan = Vec2::ZERO;
    }

    /// Paints one frame. Takes the model mutable because dispatching is this surface's only way
    /// to act, and the keyboard is dispatching.
    pub fn show(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        if !self.fonts_ready {
            if !theme::is_installed(ui.ctx()) {
                theme::install_theme(ui.ctx());
                ui.ctx().request_repaint();
                return;
            }
            self.fonts_ready = true;
        }
        self.textures.forget_missing(model);
        let gray = (model.viewer_settings().background_gray.clamp(0.0, 1.0) * 255.0).round();
        self.background = Color32::from_gray(u8::try_from(gray as i64).unwrap_or(31));

        let ctx = ui.ctx().clone();
        self.escape(&ctx, model);
        if ctx.input(|input| input.key_pressed(Key::Questionmark)) && (self.shortcut_sheet || !self.dialog_open(model)) {
            self.shortcut_sheet = !self.shortcut_sheet;
        }
        // The keymap is the only door for a keystroke. While a dialog or a menu is open the keys
        // are inert: typing a path must not rate the photo behind it.
        if !self.dialog_open(model) && !egui::Popup::is_any_open(&ctx) {
            self.route_keys(&ctx, model);
        }

        if !self.chrome.native_menus {
            self.menu_row(ui, model);
        }
        match model.phase() {
            Phase::Welcome => self.welcome(ui, model),
            // The first photo paints through the same screen while the folder is still being
            // read; dispatch refuses actions until then (`can_act` is false).
            Phase::Loading | Phase::Culling => self.culling(ui, model, images),
        }

        if let Some(folder) = self.open_path.show(&ctx) {
            self.open_request = Some(folder);
        }
        if let Some(index) = self.go_to_batch.show(&ctx, model) {
            self.enter_batch(model, index);
        }
        self.first_open.show(&ctx, model);
        self.bundle_window(&ctx);
        self.reject_window(&ctx, model);
        if self.shortcut_sheet && shortcuts::sheet(&ctx, model) {
            self.shortcut_sheet = false;
        }
        if let Some(request) = self.settings.show(&ctx, model) {
            self.pick_request = Some(request);
        }
        if let Some(request) = self.finish_sheet.show(&ctx, model) {
            self.pick_request = Some(request);
        }
        error_window(&ctx, model);
        self.textures.trim();
    }

    /// Escape closes the topmost thing, and only that one.
    fn escape(&mut self, ctx: &egui::Context, model: &mut Model) {
        // An open menu closes itself, and the recorder reads Escape as "cancel".
        if !ctx.input(|input| input.key_pressed(Key::Escape)) || egui::Popup::is_any_open(ctx) || self.settings.is_capturing() {
            return;
        }
        if model.last_error().is_some() {
            let _ = dispatch(model, "error.dismiss", &Json::Null);
        } else if model.finish_stage().is_visible() {
            let _ = dispatch(model, "finish.cancel", &Json::Null);
        } else if self.settings.visible {
            self.settings.visible = false;
        } else if self.shortcut_sheet {
            self.shortcut_sheet = false;
        } else if self.reject_dialog {
            self.reject_dialog = false;
        } else if !self.bundle_choices.is_empty() {
            self.bundle_choices.clear();
        } else if self.go_to_batch.visible {
            self.go_to_batch.visible = false;
        } else if self.open_path.visible {
            self.open_path.visible = false;
        } else if !model.setup_pending() {
            self.set_view(ScreenView::Loupe);
        }
    }

    // ---- commands ---------------------------------------------------------------------------

    /// Feeds this frame's key presses through the keymap: one event, at most one command. The
    /// keymap decides mode (Stars' P vs Keep's P) and whether a held key repeats.
    fn route_keys(&mut self, ctx: &egui::Context, model: &mut Model) {
        let events = ctx.input(|input| input.events.clone());
        for event in events {
            let egui::Event::Key { key, pressed: true, repeat, modifiers, .. } = event else {
                continue;
            };
            let Some(chord) = chord_from_event(key, modifiers) else {
                continue;
            };
            let Some(binding) = model.keymap().binding(&chord, model.settings().rating_mode).cloned() else {
                continue;
            };
            if repeat && !repeatable(&binding.command) {
                continue;
            }
            self.perform(ctx, model, &binding.command, binding.argument);
        }
    }

    /// Runs a chosen menu item, from the window's own menus or the system menu bar.
    pub fn run_menu_action(&mut self, ctx: &egui::Context, model: &mut Model, action: &MenuAction) {
        if *action == MenuAction::Quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.dialog_open(model) {
            return;
        }
        match action {
            MenuAction::Key(command, argument) => self.perform(ctx, model, command, *argument),
            MenuAction::Dispatch(command, params) => {
                let _ = dispatch(model, command, params);
            }
            MenuAction::Compare(count) => self.set_view(ScreenView::Compare(*count)),
            MenuAction::OpenPath => self.open_path.visible = true,
            MenuAction::OpenRecent(folder) => self.open_request = Some(folder.clone()),
            MenuAction::Shortcuts => self.shortcut_sheet = true,
            MenuAction::Quit => {}
        }
    }

    /// Runs one command with the argument its key carries. Engine commands go through the
    /// registry; the view commands are the screen's own state.
    fn perform(&mut self, ctx: &egui::Context, model: &mut Model, command: &str, argument: Option<i64>) {
        let culling = model.phase() != Phase::Welcome;
        if self.view == ScreenView::Batches && self.overview_command(model, command) {
            return;
        }
        match command {
            "view.loupe" => self.set_view(ScreenView::Loupe),
            "view.grid" if culling => {
                self.set_view(if self.view == ScreenView::Grid { ScreenView::Loupe } else { ScreenView::Grid });
            }
            "view.compare" if culling => self.cycle_compare(model, argument),
            "view.batches" if model.phase() == Phase::Culling && !model.batches().is_empty() => self.toggle_overview(model),
            "batch.goto" if model.can_act() && model.batches().len() > 1 => self.go_to_batch.open(),
            "panel.info" if culling => self.info_visible = !self.info_visible,
            "overlay.clipping" => self.clipping_overlay = !self.clipping_overlay,
            "overlay.af" => self.af_overlay = Some(!self.af_visible(model)),
            "hud.toggle" => self.hud_visible = !self.hud_visible,
            "zoom.toggle" => {
                if self.is_zoomed() {
                    self.fit();
                } else if !matches!(self.view, ScreenView::Grid | ScreenView::Batches) {
                    self.zoom_to_native = true;
                }
            }
            "zoom.lock.toggle" => {
                let mut viewer = model.viewer_settings();
                viewer.zoom_lock = !viewer.zoom_lock;
                model.set_viewer_settings(viewer);
            }
            "file.open" => self.pick_request = Some(PickRequest::OpenFolder),
            "settings.open" => self.settings.visible = true,
            "app.fullScreen" => {
                let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
            }
            "batch.reject" => self.reject_dialog = culling && model.settings().reject_whole_batch,
            "label.set" => {
                let color = match argument {
                    Some(6) => "red",
                    Some(7) => "yellow",
                    Some(8) => "green",
                    Some(9) => "blue",
                    _ => return,
                };
                let _ = dispatch(model, "label.set", &json!({ "color": color }));
            }
            "rate.stars" | "rate.starsAndAdvance" => {
                if let Some(stars) = argument {
                    let _ = dispatch(model, command, &json!({ "stars": stars }));
                }
            }
            "file.close" if culling => {
                let _ = dispatch(model, command, &Json::Null);
            }
            "view.grid" | "view.compare" | "view.batches" | "batch.goto" | "panel.info" | "file.close" => {}
            command => {
                let _ = dispatch(model, command, &Json::Null);
            }
        }
    }

    /// C goes from two frames to three, then off; three needs a batch of three. The chords for
    /// three and four turn that one view on and off.
    fn cycle_compare(&mut self, model: &Model, argument: Option<i64>) {
        let photos = model.current_batch().map_or(0, |batch| batch.photo_ids.len());
        let wanted = usize::try_from(argument.unwrap_or(2)).unwrap_or(2).clamp(2, 4);
        let next = match (self.view, wanted) {
            (ScreenView::Compare(2), 2) if photos > 2 => ScreenView::Compare(3),
            (ScreenView::Compare(_), 2) => ScreenView::Loupe,
            (ScreenView::Compare(count), wanted) if count == wanted => ScreenView::Loupe,
            (_, wanted) => ScreenView::Compare(wanted),
        };
        self.set_view(next);
    }

    // ---- the culling window -------------------------------------------------------------------

    fn culling(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        if !self.hud_initialized {
            self.hud_visible = model.viewer_settings().hud_visible;
            self.hud_initialized = true;
        }
        // A folder that is still loading has no batches to show.
        if self.view == ScreenView::Batches && model.phase() == Phase::Loading {
            self.set_view(ScreenView::Loupe);
        }
        let overview = self.view == ScreenView::Batches;
        if !overview {
            self.overview.covers.clear();
        }
        self.toolbar(ui, model);
        // The strip and the inspector are about one photo; the overview is about the shoot.
        if !overview {
            self.filmstrip(ui, model, images);
        }
        if self.info_visible && !overview {
            self.info_panel(ui, model, images.histogram);
        }
        self.status_line(ui, model, images);
        match self.view {
            ScreenView::Loupe => self.loupe(ui, model, images),
            ScreenView::Grid => self.grid(ui, model, images),
            ScreenView::Compare(count) => self.compare(ui, model, images, count),
            ScreenView::Batches => self.batches(ui, model, images),
        }
    }

    /// Lets an empty part of the toolbar act as the title bar it replaces. Called before the
    /// controls, which then lie on top.
    fn title_band(&self, ui: &Ui, rect: Rect) {
        if self.chrome.title_inset.is_none() {
            return;
        }
        let band = ui.interact(rect, ui.scope_id().with("title-band"), Sense::click_and_drag());
        if band.double_clicked() {
            let zoomed = ui.input(|input| input.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!zoomed));
        } else if band.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, model: &mut Model) {
        let mode = model.settings().rating_mode;
        let ctx = ui.ctx().clone();
        let key = |model: &Model, command: &str, argument: Option<i64>| {
            model.keymap().primary_chord(command, argument, mode).map(|chord| theme::chord_text(&ctx, &chord))
        };
        let ready = model.can_act() && !model.batches().is_empty();
        let overview = self.view == ScreenView::Batches;
        let mut run: Option<(&'static str, Option<i64>)> = None;
        let mut new_mode = None;
        let mut new_view = None;

        let height = if self.chrome.title_inset.is_some() { TOOLBAR_HEIGHT } else { 48.0 };
        let frame = egui::Frame::new().fill(theme::FIELD);
        egui::Panel::top("toolbar").exact_size(height).resizable(false).show_separator_line(false).frame(frame).show(ui, |bar| {
            let area = bar.max_rect();
            self.title_band(bar, area);
            let inner = area.shrink2(vec2(12.0, 0.0));
            // The right side first: what is left is the title's.
            let right = bar.scope_builder(UiBuilder::new().max_rect(inner).layout(Layout::right_to_left(Align::Center)), |row| {
                row.spacing_mut().item_spacing.x = 12.0;
                let finish = theme::button(row, "Finish…", Emphasis::Plain, ready);
                let hint = key(model, "cull.finish", None)
                    .map_or_else(|| "Move, copy or list the photos".to_string(), |key| format!("Move, copy or list the photos  {key}"));
                if finish.on_hover_text(hint).clicked() {
                    run = Some(("cull.finish", None));
                }
                if theme::icon_button(
                    row,
                    icon::INSPECTOR,
                    "Info",
                    key(model, "panel.info", None).as_deref(),
                    Some(self.info_visible && !overview),
                    !overview,
                )
                .clicked()
                {
                    run = Some(("panel.info", None));
                }
                let choices = [
                    ("Loupe", Some(icon::LOUPE), key(model, "view.loupe", None)),
                    ("Grid", Some(icon::GRID), key(model, "view.grid", None)),
                    ("Compare", Some(icon::COMPARE), key(model, "view.compare", Some(2))),
                    ("Batches", Some(icon::BATCHES), key(model, "view.batches", None)),
                ];
                let selected = match self.view {
                    ScreenView::Loupe => 0,
                    ScreenView::Grid => 1,
                    ScreenView::Compare(_) => 2,
                    ScreenView::Batches => 3,
                };
                if let Some(index) = theme::segments(row, &choices, Some(selected))
                    && index != selected
                {
                    if index == 3 {
                        run = Some(("view.batches", None));
                    } else {
                        new_view = [ScreenView::Loupe, ScreenView::Grid, ScreenView::Compare(2)].get(index).copied();
                    }
                }
                // A narrow window drops the mode switch first; the Photo menu has it too.
                if inner.width() > 720.0
                    && let Some(index) =
                        theme::segments(row, &[("Stars", None, None), ("Keep", None, None)], Some(usize::from(mode == RatingMode::KeepNotKeep)))
                {
                    new_mode = Some(if index == 1 { "keep" } else { "stars" });
                }
            });
            let left_edge = inner.left() + self.chrome.title_inset.unwrap_or(0.0);
            let left = Rect::from_min_max(pos2(left_edge, inner.top()), pos2(right.response.rect.left() - 16.0, inner.bottom()));
            bar.scope_builder(UiBuilder::new().max_rect(left).layout(Layout::left_to_right(Align::Center)), |row| {
                row.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(row, icon::FOLDER, "Open folder", key(model, "file.open", None).as_deref(), None, true).clicked() {
                    run = Some(("file.open", None));
                }
                row.add_space(6.0);
                let (mut number, count) = place_in_shoot(model);
                // In the overview the arrows move the selection, so the toolbar tells about that batch.
                if self.view == ScreenView::Batches {
                    number = self.overview.selected + 1;
                }
                if theme::icon_button(row, icon::PREVIOUS, "Previous batch", key(model, "batch.previous", None).as_deref(), None, ready && number > 1)
                    .clicked()
                {
                    run = Some(("batch.previous", None));
                }
                if theme::icon_button(row, icon::NEXT, "Next batch", key(model, "batch.next", None).as_deref(), None, ready && number < count)
                    .clicked()
                {
                    run = Some(("batch.next", None));
                }
                row.add_space(10.0);
                let room =
                    Rect::from_center_size(pos2(row.available_rect_before_wrap().center().x, inner.center().y), vec2(row.available_width(), 34.0));
                if room.width() < 40.0 {
                    return;
                }
                row.scope_builder(UiBuilder::new().max_rect(room).layout(Layout::top_down(Align::Min)), |title| {
                    title.spacing_mut().item_spacing.y = 1.0;
                    let line = |text| egui::Label::new(text).truncate().selectable(false).sense(Sense::hover());
                    title.add(line(theme::strong(model.folder_name())));
                    let batch = if model.phase() == Phase::Loading {
                        "Reading folder…".to_string()
                    } else {
                        format!("Batch {} of {}", theme::number(number), theme::number(count))
                    };
                    title.add(line(theme::secondary(batch)));
                });
            });
        });
        if let Some((command, argument)) = run {
            self.perform(&ctx, model, command, argument);
        }
        if let Some(view) = new_view {
            self.set_view(view);
        }
        if let Some(mode) = new_mode {
            let _ = dispatch(model, "settings.ratingMode", &json!({ "mode": mode }));
        }
    }

    /// One line about the current photo, always in the same place: the file and its exposure on
    /// the left, the rating in the middle, zoom, position and the shoot's counts on the right.
    /// A narrow window drops the counts first, then the exposure from its least needed part.
    fn status_line(&mut self, ui: &mut Ui, model: &Model, images: &FrameImages<'_>) {
        let frame = egui::Frame::new().fill(theme::FIELD);
        egui::Panel::bottom("status").exact_size(STATUS_HEIGHT).resizable(false).show_separator_line(false).frame(frame).show(ui, |bar| {
            let area = bar.max_rect().shrink2(vec2(16.0, 0.0));
            let y = area.center().y;
            if self.view == ScreenView::Batches {
                self.overview_status(bar, area, model);
                return;
            }
            let Some(photo) = model.current_photo() else { return };
            let settings = model.settings();

            // The middle.
            let shown = marks(&photo.rating, settings);
            let words = rating_summary(&photo.rating, settings);
            let middle = if shown.is_empty() {
                let rect = bar.painter().text(pos2(area.center().x, y), Align2::CENTER_CENTER, &words, theme::regular(theme::BODY), theme::SECONDARY);
                rect.width()
            } else {
                marks::paint(bar.painter(), pos2(area.center().x, y), Align2::CENTER_CENTER, &shown, 15.0)
            };
            let middle = Rect::from_center_size(pos2(area.center().x, y), vec2(middle + 32.0, STATUS_HEIGHT));
            name_text(bar, middle.shrink2(vec2(16.0, 4.0)), "rating", &words);

            // The right, from the edge inward.
            let mut right = area.right();
            if self.view == ScreenView::Grid {
                let slot = Rect::from_min_max(pos2(right - 120.0, area.top()), pos2(right, area.bottom()));
                bar.scope_builder(UiBuilder::new().max_rect(slot).layout(Layout::right_to_left(Align::Center)), |slot| {
                    slot.spacing_mut().slider_width = 112.0;
                    // Gray: nothing in the cull view is blue.
                    slot.visuals_mut().selection.bg_fill = theme::FAINT;
                    slot.visuals_mut().widgets.inactive.fg_stroke = egui::Stroke::NONE;
                    let slider = slot.add(egui::Slider::new(&mut self.grid_size, 140.0..=480.0).show_value(false));
                    theme::paint_knob(slot, &slider, (self.grid_size - 140.0) / (480.0 - 140.0));
                    slider.widget_info(|| WidgetInfo::labeled(Role::Slider, true, "Size of the grid photos"));
                });
                right -= 140.0;
            }
            let mut place = |bar: &Ui, text: &str, color: Color32, id: &str| {
                let galley = bar.painter().layout_no_wrap(text.to_string(), theme::regular(theme::BODY), color);
                let rect = Rect::from_min_size(pos2(right - galley.size().x, y - galley.size().y / 2.0), galley.size());
                if rect.left() < middle.right() {
                    return;
                }
                bar.painter().galley(rect.min, galley, color);
                name_text(bar, rect, id, text);
                right = rect.left() - 24.0;
            };
            let (position, in_batch) = place_in_batch(model);
            if in_batch > 0 && model.phase() == Phase::Culling {
                place(bar, &format!("{position} of {in_batch}"), theme::TEXT, "position");
            }
            if self.view != ScreenView::Grid {
                if self.is_zoomed() {
                    let text = match self.native {
                        Some(native) if native > 0.0 => format!("{:.0}%", self.zoom / native * 100.0),
                        _ => format!("{:.1}×", self.zoom),
                    };
                    place(bar, &text, theme::TEXT, "zoom");
                }
                // Developing the RAW data replaces the preview, so the note would be wrong.
                if inspector::low_res_preview(photo).is_some() && !model.viewer_settings().exact_raw {
                    place(bar, "Low-res preview", theme::SECONDARY, "low-res");
                }
                if self.still_loading(bar.ctx(), images, Some(photo.meta.id)) {
                    place(bar, "Loading full detail…", theme::SECONDARY, "loading");
                }
            }
            if self.hud_visible && model.phase() == Phase::Culling {
                place(bar, &shoot_counts(model), theme::SECONDARY, "counts");
            }

            // The left, in what the middle leaves.
            let mut left = area.left();
            let exposure = inspector::exposure_lines(photo).into_iter().map(|line| (line, theme::SECONDARY, "exposure"));
            let mut drawn = "";
            for (text, color, id) in std::iter::once((file_name_of(&photo.meta.rel_path), theme::TEXT, "file")).chain(exposure) {
                let galley = bar.painter().layout_no_wrap(text.clone(), theme::regular(theme::BODY), color);
                let rect = Rect::from_min_size(pos2(left, y - galley.size().y / 2.0), galley.size());
                if text.is_empty() || drawn == id || rect.right() > middle.left() {
                    continue;
                }
                bar.painter().galley(rect.min, galley, color);
                name_text(bar, rect, id, &text);
                left = rect.right() + 20.0;
                drawn = id;
            }
        });
    }

    /// The status line of the overview: how far the shoot is.
    fn overview_status(&self, bar: &Ui, area: Rect, model: &Model) {
        let shown = crate::batches::shown_batches(model);
        let opened = shown.iter().filter_map(|index| model.batches().get(*index)).filter(|batch| batch.visited).count();
        let left = format!("{} of {} opened", theme::number(opened), theme::plural(shown.len(), "batch"));
        let font = theme::regular(theme::BODY);
        let rect = bar.painter().text(area.left_center(), Align2::LEFT_CENTER, &left, font.clone(), theme::TEXT);
        name_text(bar, rect, "opened", &left);
        if self.hud_visible {
            let counts = shoot_counts(model);
            let rect = bar.painter().text(area.right_center(), Align2::RIGHT_CENTER, &counts, font, theme::SECONDARY);
            name_text(bar, rect, "counts", &counts);
        }
    }

    // ---- welcome ------------------------------------------------------------------------------

    /// Recent shoots come from the session databases; choosing one leaves an open request for the
    /// app, exactly like the system panel, and the database restores the cursor.
    fn welcome(&mut self, ui: &mut Ui, model: &Model) {
        // The next folder starts in the loupe, whatever the last one was left in.
        self.set_view(ScreenView::Loupe);
        self.overview.covers.clear();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::FIELD)).show(ui, |panel| {
            let area = panel.max_rect();
            self.title_band(panel, Rect::from_min_size(area.min, vec2(area.width(), TOOLBAR_HEIGHT)));
            let recents = model.recents();
            let width = 420.0f32.min(area.width() - 48.0);
            let list = recents.len() as f32 * RECENT_ROW;
            let content = if recents.is_empty() { 130.0 } else { 150.0 + list };
            // A little above the middle, where the eye lands first.
            let top = area.top() + ((area.height() - content) * 0.42).max(48.0);
            let column = Rect::from_min_max(pos2(area.center().x - width / 2.0, top), pos2(area.center().x + width / 2.0, area.bottom() - 16.0));
            panel.scope_builder(UiBuilder::new().max_rect(column).layout(Layout::top_down(Align::Min)), |column| {
                column.label(egui::RichText::new("Firstcut").font(theme::semibold(22.0)).color(theme::TEXT));
                column.add_space(4.0);
                column.label(theme::body("Open a folder of photos to start.").color(theme::SECONDARY));
                column.add_space(8.0);
                column.horizontal(|row| {
                    if theme::button(row, "Open Folder…", Emphasis::Plain, true).clicked() {
                        self.pick_request = Some(PickRequest::OpenFolder);
                    }
                    if let Some(chord) = model.keymap().primary_chord("file.open", None, model.settings().rating_mode) {
                        row.label(theme::secondary(theme::chord_text(row.ctx(), &chord)));
                    }
                    row.add_space(8.0);
                    if theme::button(row, "Open Path…", Emphasis::Plain, true).clicked() {
                        self.open_path.visible = true;
                    }
                });
                if recents.is_empty() {
                    return;
                }
                column.add_space(24.0);
                column.label(theme::strong("Recent shoots"));
                egui::ScrollArea::vertical().auto_shrink([false, true]).show(column, |list| {
                    list.spacing_mut().item_spacing.y = 0.0;
                    for shoot in recents {
                        let place = twin_place(&shoot.folder, &shoot.name, model);
                        if list_row(list, RECENT_ROW, &shoot.name, place.as_deref(), &recent_detail(shoot))
                            .on_hover_text(shoot.folder.display().to_string())
                            .clicked()
                        {
                            self.open_request = Some(shoot.folder.clone());
                        }
                    }
                });
            });
        });
    }

    // ---- dialogs ------------------------------------------------------------------------------

    /// A camera card can hold several rolls. Culling one shoot is the unit the session and
    /// Finish understand, so the card root asks which roll instead of opening an album of
    /// hundreds of frames with two different games in it.
    fn bundle_window(&mut self, ctx: &egui::Context) {
        if self.bundle_choices.is_empty() {
            return;
        }
        let (chosen, cancel) = theme::dialog(ctx, "bundle", 420.0, "Choose a shoot", |ui| {
            ui.label(theme::body("This card has photos in more than one folder.").color(theme::SECONDARY));
            ui.add_space(4.0);
            let mut chosen = None;
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |list| {
                list.spacing_mut().item_spacing.y = 0.0;
                for path in &self.bundle_choices {
                    let name = path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
                    let parent = path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                    if list_row(list, RECENT_ROW, &name, None, &parent).clicked() {
                        chosen = Some(path.clone());
                    }
                }
            });
            (chosen, theme::dialog_buttons(ui, |row| theme::button(row, "Cancel", Emphasis::Plain, true).clicked()))
        });
        if let Some(path) = chosen {
            self.open_request = Some(path);
            self.bundle_choices.clear();
        } else if cancel {
            self.bundle_choices.clear();
        }
    }

    /// The ⇧X confirmation. One press dispatches `batch.reject`, which the engine records as one
    /// undo step (`Model::reject_current_batch`); Cancel leaves every rating alone.
    fn reject_window(&mut self, ctx: &egui::Context, model: &mut Model) {
        if !self.reject_dialog {
            return;
        }
        let Some((unrated, number)) = model.current_batch().map(|batch| {
            let unrated = batch.photo_ids.iter().filter(|id| model.photo(**id).is_some_and(|photo| photo.rating.is_neutral())).count();
            (unrated, place_in_shoot(model).0)
        }) else {
            self.reject_dialog = false;
            return;
        };
        let title = if unrated == 0 {
            format!("Batch {number} has no unrated photos")
        } else {
            format!("Reject {unrated} unrated {} in batch {number}?", if unrated == 1 { "photo" } else { "photos" })
        };
        let (reject, close) = theme::dialog(ctx, "reject-batch", 420.0, &title, |ui| {
            let text = if unrated == 0 {
                "Only photos without a rating are rejected. The ratings you made stay."
            } else {
                "The ratings you made stay. No file moves until Finish, and one Undo brings the batch back."
            };
            ui.add(egui::Label::new(theme::body(text).color(theme::SECONDARY)).wrap());
            theme::dialog_buttons(ui, |row| {
                if unrated == 0 {
                    return (false, theme::button(row, "OK", Emphasis::Default, true).clicked() || theme::return_pressed(ctx));
                }
                let reject = theme::button(row, "Reject", Emphasis::Default, true).clicked() || theme::return_pressed(ctx);
                (reject, theme::button(row, "Cancel", Emphasis::Plain, true).clicked())
            })
        });
        if reject {
            let _ = dispatch(model, "batch.reject", &Json::Null);
        }
        if reject || close {
            self.reject_dialog = false;
        }
    }
}

const RECENT_ROW: f32 = 36.0;

/// One line of a list the user picks from: the name, an optional place after it, and a detail on
/// the right.
pub(crate) fn list_row(ui: &mut Ui, height: f32, name: &str, place: Option<&str>, detail: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    // The row's text lines up with the column; its hover plate reaches a little outside.
    let plate = rect.expand2(vec2(8.0, 0.0));
    if response.hovered() || response.has_focus() {
        ui.painter().with_clip_rect(plate).rect_filled(plate, 6.0, theme::CONTROL);
    }
    let y = rect.center().y;
    let detail_rect = ui.painter().text(pos2(rect.right(), y), Align2::RIGHT_CENTER, detail, theme::regular(theme::BODY), theme::SECONDARY);
    let text = ui.painter().with_clip_rect(Rect::from_min_max(rect.min, pos2(detail_rect.left() - 12.0, rect.max.y)));
    let used = text.text(pos2(rect.left(), y), Align2::LEFT_CENTER, name, theme::regular(theme::BODY), theme::TEXT);
    if let Some(place) = place {
        text.text(pos2(used.right() + 8.0, y), Align2::LEFT_CENTER, format!("in {place}"), theme::regular(theme::BODY), theme::SECONDARY);
    }
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, if detail.is_empty() { name.to_string() } else { format!("{name}, {detail}") }));
    response
}

/// Names painted text for a screen reader.
fn name_text(ui: &Ui, rect: Rect, id: &str, text: &str) {
    ui.interact(rect, ui.scope_id().with(id), Sense::hover()).widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// The current photo's number in its batch, and how many there are. A photo that left the folder
/// does not count, although the batch keeps its id for an undo.
pub(crate) fn place_in_batch(model: &Model) -> (usize, usize) {
    let Some(batch) = model.current_batch() else { return (0, 0) };
    let present = |ids: &[PhotoId]| ids.iter().filter(|id| model.photo(**id).is_some()).count();
    let before = batch.photo_ids.get(..=model.current_photo_index()).unwrap_or(&batch.photo_ids);
    (present(before), present(&batch.photo_ids))
}

/// How many photos are kept, under a keep, rejected and unrated.
fn shoot_counts(model: &Model) -> String {
    let settings = model.settings();
    tier_line(&model.counts_by_tier(), Picks::of(model.photos().iter().map(|photo| &photo.rating), settings), settings)
}

/// The current batch's number in the shoot, and how many there are. A batch that Finish emptied
/// does not count.
pub(crate) fn place_in_shoot(model: &Model) -> (usize, usize) {
    let shown = crate::batches::shown_batches(model);
    let number = shown.iter().position(|index| *index == model.current_batch_index()).map_or(0, |position| position + 1);
    (number, shown.len())
}

/// The message stays until the user closes it. Success clears it in the engine on the next
/// command.
fn error_window(ctx: &egui::Context, model: &mut Model) {
    let Some(message) = model.last_error().map(str::to_string) else { return };
    let dismiss = theme::dialog(ctx, "error", 440.0, "That did not work", |ui| {
        ui.add(egui::Label::new(theme::body(theme::sentence(&message))).wrap());
        theme::dialog_buttons(ui, |row| theme::button(row, "OK", Emphasis::Default, true).clicked() || theme::return_pressed(ctx))
    });
    if dismiss {
        let _ = dispatch(model, "error.dismiss", &Json::Null);
    }
}
