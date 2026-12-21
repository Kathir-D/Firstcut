//! The culling screen — the M1 vertical slice's surface: filmstrip + loupe + the keyboard.
//!
//! Every action here goes through [`dispatch`]: the keyboard and the filmstrip are just another
//! pair of command origins, indistinguishable from the CLI and the control channel as far as the
//! model is concerned (app-model.md). The screen reads the model freely — ids, cursor, ratings —
//! and never writes a field itself.
//!
//! Pixels are not this crate's business: [`FrameImages`] delivers decoded photos to paint, and
//! the app decides what decodes and when. What the screen owns is the texture cache (a pass
//! through `ctx.load_texture`, so an unchanged photo costs nothing) and the zoom/pan the user is
//! in the middle of.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{Color32, FontId, Image, Key, RichText, Sense, Stroke, TextureHandle, Vec2, pos2, vec2};
use firstcut_engine::keymap::{KeyBinding, KeyChord, KeyName, Modifier};
use firstcut_engine::model::{GeneralSettings, Model, Phase};
use firstcut_engine::registry::{REGISTRY, dispatch};
use firstcut_engine::settings::InfoFieldJson;
use firstcut_types::{Flag, Histogram, PhotoId, Rating, RatingMode, Tier, display_rating_at};
use serde_json::{Value as Json, json};

use crate::FrameImages;
use crate::finish_sheet::FinishSheet;
use crate::settings_screen::SettingsScreen;

/// v1's viewer background (Settings → Viewer → backgroundGray): 0.12 on the grey ramp.
const BACKGROUND: Color32 = Color32::from_rgb(31, 31, 31);
/// The strip sits a step darker than the loupe's area, the way v1 layered it.
const STRIP: Color32 = Color32::from_rgb(21, 21, 21);
const FOREGROUND: Color32 = Color32::from_rgb(232, 232, 236);
/// The cursor's outline on the filmstrip (v1's selection accent).
const ACCENT: Color32 = Color32::from_rgb(244, 200, 0);
/// GPU textures are the other half of the display budget: a 4K fit is ~28 MB and a 6K 4-up is
/// ~275 MB. The pipeline evicts its CPU frames, but a texture cache that kept every photo ever
/// shown would still grow without bound on a long hold; this cap keeps the recently painted ones.
const TEXTURE_BUDGET: usize = 768 * 1024 * 1024;
const THUMB_WIDTH: f32 = 128.0;
/// One filmstrip cell's width, the frame and its spacing.
const STRIP_PITCH: f32 = THUMB_WIDTH + 4.0;
/// The space between two batches on the filmstrip.
const STRIP_BATCH_GAP: f32 = 16.0;
/// Each filmstrip frame's image area; the file name and stars go underneath it.
const THUMB_IMAGE_HEIGHT: f32 = 78.0;
/// One grid cell's outer width; the image inside keeps a 3:2 box.
const GRID_WIDTH: f32 = 168.0;

/// What the area above the filmstrip shows. v1's `ViewMode` narrowed to the two screens that
/// exist today; compare joins with its own row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScreenView {
    Loupe,
    Grid,
    /// 2-, 3- or 4-up compare of the current batch.
    Compare(usize),
}

/// A GPU texture is identified by the photo **and its pixel size**. The strip's thumbnail and the
/// loupe's display bitmap of one photo are different images; keying the cache on the photo alone
/// let the second upload free the first, so the strip's cell for the current photo painted a
/// texture that no longer existed (a blank cell). The size in the key also rebuilds the texture
/// when a zoomed re-decode changes the pixels.
type TextureKey = (u64, [usize; 2]);

pub struct CullScreen {
    /// Decoded pixels → GPU textures, keyed by [`TextureKey`], so an unchanged frame reuses one.
    textures: HashMap<TextureKey, TextureHandle>,
    /// Access order for `textures`; the front is the oldest. Kept in step with every paint so
    /// the budget trims photos the user has actually left, never the pane in front of them.
    texture_order: VecDeque<TextureKey>,
    /// The loupe's zoom, relative to the fit-to-pane size (1.0 = the whole photo shown).
    zoom: f32,
    /// The loupe's pan while zoomed in; the pane centres the photo at rest.
    pan: Vec2,
    /// Z asked for 1:1 at the pane's centre; the loupe knows the fit, so it applies it.
    zoom_to_native: bool,
    /// The viewer's backing size from the last frame, in physical pixels — the display tier's
    /// decode target. Zero until the pane has been laid out.
    viewport_pixels: Vec2,
    /// The progress HUD's visibility (v1's `hudVisible`, toggled with H).
    hud_visible: bool,
    /// The Info panel's visibility (v1's `infoPanelVisible`, toggled with I).
    info_visible: bool,
    /// The photo the loupe framed last, so a move can reset zoom unless zoom lock is on.
    last_photo: Option<u64>,
    /// Loupe or grid (G toggles; Escape returns to the loupe).
    view: ScreenView,
    /// The AF overlay's session toggle; `None` means "use the Viewer setting".
    af_overlay: Option<bool>,
    /// The clipping overlay's session toggle (J), off by default like v1.
    clipping_overlay: bool,
    /// The File → Open Folder… dialog and its typed path. The app owns opening, so the dialog
    /// only leaves a request behind (`take_open_request`).
    open_dialog: bool,
    /// The path field has been given focus since the dialog opened: ⌘O then typing must work
    /// without a click, and the focus is asked for once so a click elsewhere is not undone.
    open_dialog_focused: bool,
    open_path: String,
    open_request: Option<PathBuf>,
    /// Set by the dialog's Browse… button: the app owns the native picker (and the macOS
    /// document-folder grant it carries), so the screen only asks for it.
    browse_request: bool,
    /// The ? cheat sheet, generated from the registry.
    cheatsheet: bool,
    /// Settings → General / Keyboard / Viewer / Metadata / Performance, opened with ⌘,.
    settings: SettingsScreen,
    /// The viewer's canvas colour, from Settings → Viewer. Defaults to v1's 0.12 gray.
    background: Color32,
    /// `hud_visible` is view state that starts from Settings → Viewer; this makes the setting
    /// apply once, on the first culling frame, without fighting H for the rest of the session.
    hud_initialized: bool,
    /// Set when Escape closed the Settings window, so the same key does not also leave a grid.
    escape_consumed: bool,
    /// Shift+X's confirmation, and the batch it will flag if confirmed. The engine owns the
    /// command; this only asks first (v1's `rejectBatch` sheet).
    reject_dialog: bool,
    /// The Finish Cull sheet. The engine owns the stage; this holds the typed word between frames.
    finish_sheet: FinishSheet,
    /// The shoot folders inside a camera-card root, when there is more than one. The app finds
    /// them and asks the screen to choose; culling has to name one shoot, not a whole card.
    bundle_choices: Vec<PathBuf>,
    /// `install_fonts` is a `Context`-wide operation, so it runs on this screen's first frame.
    fonts_installed: bool,
    /// The photo the filmstrip last scrolled to. When the cursor moves away from it, the strip
    /// scrolls the new one into the middle.
    strip_followed: Option<u64>,
}

impl Default for CullScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl CullScreen {
    pub fn new() -> Self {
        Self {
            textures: HashMap::new(),
            texture_order: VecDeque::new(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            zoom_to_native: false,
            viewport_pixels: Vec2::ZERO,
            hud_visible: true,
            info_visible: false,
            last_photo: None,
            view: ScreenView::Loupe,
            af_overlay: None,
            clipping_overlay: false,
            open_dialog: false,
            open_dialog_focused: false,
            open_path: String::new(),
            open_request: None,
            browse_request: false,
            cheatsheet: false,
            settings: SettingsScreen::default(),
            background: BACKGROUND,
            hud_initialized: false,
            escape_consumed: false,
            reject_dialog: false,
            finish_sheet: FinishSheet::default(),
            bundle_choices: Vec::new(),
            fonts_installed: false,
            strip_followed: None,
        }
    }

    /// The viewer's backing size in physical pixels, or `(0, 0)` before the first layout. The app
    /// fits each photo's own aspect into this rectangle, so a 3:2 frame on a 16:9 monitor does
    /// not ask for the monitor's unused width.
    pub fn viewport_size(&self) -> (u32, u32) {
        let physical = |points: f32| if points.is_finite() && points > 0.0 { points.round().min(u32::MAX as f32) as u32 } else { 0 };
        (physical(self.viewport_pixels.x), physical(self.viewport_pixels.y))
    }

    /// Whether the Info panel is open on the right, so the app can keep its own overlays
    /// (the Debug HUD) off it.
    pub fn info_visible(&self) -> bool {
        self.info_visible
    }

    /// Whether the loupe is showing pixels beyond fit-to-pane (the 1:1 tier).
    pub fn is_zoomed(&self) -> bool {
        self.zoom > 1.01
    }

    /// The loupe's zoom relative to fit. The app uses it to size the display decode: 2× a 1350 px
    /// fit is 2700 px, not the 6000 px sensor.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// The folder the File → Open dialog asked for, if any. The app takes it and runs its own
    /// asynchronous open; the screen never opens a session itself.
    pub fn take_open_request(&mut self) -> Option<PathBuf> {
        self.open_request.take()
    }

    /// True once, when the Open Folder dialog's Browse… button asked the app for a native
    /// picker. The screen has already closed its own dialog, so a cancelled picker leaves the
    /// user where they were rather than behind two stacked dialogs.
    pub fn take_browse_request(&mut self) -> bool {
        std::mem::take(&mut self.browse_request)
    }

    /// The native picker's answer: opens that folder on the next frame through the same
    /// `take_open_request` seam, so Browse and the typed path share one open path.
    pub fn offer_open_path(&mut self, path: PathBuf) {
        self.open_path = path.to_string_lossy().into_owned();
        self.open_request = Some(path);
        self.browse_request = false;
        self.open_dialog = false;
    }

    /// A card root held several shoots. The screen asks which one; choosing one goes through
    /// the same `open_request` seam as the typed path and the native picker.
    pub fn ask_bundle(&mut self, choices: Vec<PathBuf>) {
        if choices.len() > 1 {
            self.bundle_choices = choices;
        }
    }

    /// Paints one frame. Takes the model mutable because dispatching is this surface's only way
    /// to act, and the keyboard is dispatching.
    pub fn show(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>) {
        if !self.fonts_installed {
            crate::install_fonts(ui.ctx());
            self.fonts_installed = true;
        }
        // Photos that left the shoot no longer need their GPU memory; a rescan can drop hundreds.
        let known: Vec<u64> = model.photos().iter().map(|photo| photo.meta.id.0).collect();
        self.textures.retain(|(id, _), _| known.contains(id));
        let live = &self.textures;
        self.texture_order.retain(|id| live.contains_key(id));

        // The viewer's canvas follows the setting every frame; 0.12 gray is v1's default, and
        // `from_gray(31)` is the value the hardcoded background used before this screen existed.
        let viewer = model.viewer_settings();
        let gray = (viewer.background_gray.clamp(0.0, 1.0) * 255.0).round();
        self.background = Color32::from_gray(u8::try_from(gray as i64).unwrap_or(31));

        // "?" is not a keymap binding (v1 put it in the Help menu): it opens the cheat sheet from
        // every phase. Escape closes Settings before it can leave a grid.
        let (question, escape) = ui.ctx().input(|input| (input.key_pressed(Key::Questionmark), input.key_pressed(Key::Escape)));
        if escape && self.settings.visible && !self.settings.is_capturing() {
            self.settings.visible = false;
            self.escape_consumed = true;
        }
        // The Finish sheet is modal: Escape closes it before anything behind it sees the key.
        if escape && !self.settings.visible && model.finish_stage().is_visible() {
            let _ = dispatch(model, "finish.cancel", &Json::Null);
            self.escape_consumed = true;
        }
        if question && !self.open_dialog && !self.settings.visible && !model.finish_stage().is_visible() {
            self.cheatsheet = !self.cheatsheet;
        }

        self.menu_bar(ui, model);
        if self.cheatsheet {
            self.shortcut_screen(ui, model);
        } else {
            match model.phase() {
                Phase::Welcome => {
                    // Global commands (⌘O, ⌘,, ⌃⌘F) work from Welcome too; there is no culling
                    // screen to route them, so the window does it here.
                    if !self.settings.visible && !self.open_dialog {
                        self.route_keys(ui, model);
                    }
                    self.show_welcome(ui, model);
                }
                // The fast path paints the placeholder through the same culling screen; dispatch
                // refuses actions until the scan finishes (`canAct` is false).
                Phase::Loading | Phase::Culling => self.show_culling(ui, model, images),
            }
        }
        self.settings.show(ui.ctx(), model);
        self.finish_sheet.show(ui.ctx(), model);
        self.error_alert(ui.ctx(), model);
        self.open_folder_window(ui.ctx());
        self.bundle_window(ui.ctx());
        self.trim_textures();
        self.escape_consumed = false;
    }

    /// Drops the least-recently painted textures until the cache is back under its budget. The
    /// current pane and the filmstrip were touched this frame, so they sit at the back of the
    /// order and survive; a screen with more than the whole budget of visible pixels (four 6K
    /// panes) still paints because the cap is far above that case.
    fn trim_textures(&mut self) {
        let bytes = |key: TextureKey| key.1[0].saturating_mul(key.1[1]).saturating_mul(4);
        let mut total: usize = self.textures.keys().copied().map(bytes).sum();
        while total > TEXTURE_BUDGET {
            let Some(key) = self.texture_order.pop_front() else { break };
            if self.textures.remove(&key).is_some() {
                total = total.saturating_sub(bytes(key));
            }
        }
    }

    /// v1's error alert: the message stays on screen, modal to the window's attention, until
    /// Dismiss dispatches `error.dismiss`. Success clears it in the engine on the next command.
    fn error_alert(&mut self, ctx: &egui::Context, model: &mut Model) {
        let Some(message) = model.last_error().map(str::to_string) else { return };
        let mut dismiss = false;
        egui::Window::new("Error").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO).show(ctx, |window| {
            window.set_max_width(560.0);
            window.label(RichText::new(message).color(Color32::from_rgb(240, 128, 128)));
            window.add_space(8.0);
            if window.button("Dismiss").clicked() {
                dismiss = true;
            }
        });
        if dismiss {
            let _ = dispatch(model, "error.dismiss", &Json::Null);
        }
    }

    // ---- menus, dialogs, cheat sheet ------------------------------------------------------

    /// The in-window menu bar. Menus dispatch through the registry exactly like the keyboard;
    /// view toggles are screen state and stay here. The cheat sheet is generated from
    /// [`REGISTRY`], so a new command cannot appear in the app and stay undocumented.
    fn menu_bar(&mut self, ui: &mut egui::Ui, model: &mut Model) {
        let mode = model.settings().rating_mode;
        // One label helper: every menu item shows the chord the keymap actually has, so a
        // rebinding in Settings → Keyboard is reflected here without a second table.
        let label = |command: &str, argument: Option<i64>, text: &str| match model.keymap().primary_label(command, argument, mode) {
            Some(chord) => format!("{text}    {chord}"),
            None => text.to_string(),
        };
        let mut actions: Vec<(&'static str, Json)> = Vec::new();
        let panel = egui::Panel::top("menu-bar").exact_size(26.0).frame(egui::Frame::new().fill(STRIP).inner_margin(4.0));
        panel.show(ui, |bar| {
            egui::MenuBar::new().ui(bar, |bar| {
                bar.menu_button("File", |menu| {
                    if menu.button(label("file.open", None, "Open Folder…")).clicked() {
                        self.open_dialog = true;
                        menu.close();
                    }
                    if menu
                        .add_enabled(model.can_act() && !model.batches().is_empty(), egui::Button::new(label("cull.finish", None, "Finish Cull…")))
                        .clicked()
                    {
                        actions.push(("cull.finish", Json::Null));
                        menu.close();
                    }
                    menu.separator();
                    if menu.button(label("settings.open", None, "Settings…")).clicked() {
                        self.settings.visible = true;
                        menu.close();
                    }
                    if menu.button("Quit").clicked() {
                        menu.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                bar.menu_button("Edit", |menu| {
                    if menu.button(label("edit.undo", None, "Undo")).clicked() {
                        actions.push(("edit.undo", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("edit.redo", None, "Redo")).clicked() {
                        actions.push(("edit.redo", Json::Null));
                        menu.close();
                    }
                });
                bar.menu_button("View", |menu| {
                    if menu.selectable_label(self.view == ScreenView::Loupe, label("view.loupe", None, "Loupe")).clicked() {
                        self.view = ScreenView::Loupe;
                        menu.close();
                    }
                    if menu.selectable_label(self.view == ScreenView::Grid, label("view.grid", None, "Grid")).clicked() {
                        self.view = ScreenView::Grid;
                        menu.close();
                    }
                    if menu.selectable_label(matches!(self.view, ScreenView::Compare(2)), label("view.compare", Some(2), "Compare 2-up")).clicked() {
                        self.view = ScreenView::Compare(2);
                        self.zoom = 1.0;
                        self.pan = Vec2::ZERO;
                        menu.close();
                    }
                    if menu.button(label("view.compare", Some(3), "Compare 3-up")).clicked() {
                        self.view = ScreenView::Compare(3);
                        self.zoom = 1.0;
                        self.pan = Vec2::ZERO;
                        menu.close();
                    }
                    if menu.button(label("view.compare", Some(4), "Compare 4-up")).clicked() {
                        self.view = ScreenView::Compare(4);
                        self.zoom = 1.0;
                        self.pan = Vec2::ZERO;
                        menu.close();
                    }
                    menu.separator();
                    if menu.selectable_label(self.info_visible, label("panel.info", None, "Info panel")).clicked() {
                        self.info_visible = !self.info_visible;
                        menu.close();
                    }
                    if menu.selectable_label(self.hud_visible, label("hud.toggle", None, "Progress HUD")).clicked() {
                        self.hud_visible = !self.hud_visible;
                        menu.close();
                    }
                    if menu
                        .selectable_label(
                            self.af_overlay.unwrap_or_else(|| model.viewer_settings().af_overlay),
                            label("overlay.af", None, "AF points"),
                        )
                        .clicked()
                    {
                        self.af_overlay = Some(!self.af_overlay.unwrap_or_else(|| model.viewer_settings().af_overlay));
                        menu.close();
                    }
                    if menu.selectable_label(self.clipping_overlay, label("overlay.clipping", None, "Clipping")).clicked() {
                        self.clipping_overlay = !self.clipping_overlay;
                        menu.close();
                    }
                    menu.separator();
                    if menu.button("Keyboard Shortcuts    ?").clicked() {
                        self.cheatsheet = true;
                        menu.close();
                    }
                });
                bar.menu_button("Photo", |menu| {
                    if menu.button(label("photo.previous", None, "Previous Photo")).clicked() {
                        actions.push(("photo.previous", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("photo.next", None, "Next Photo")).clicked() {
                        actions.push(("photo.next", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("batch.previous", None, "Previous Batch")).clicked() {
                        actions.push(("batch.previous", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("batch.next", None, "Next Batch")).clicked() {
                        actions.push(("batch.next", Json::Null));
                        menu.close();
                    }
                    menu.separator();
                    if menu.button(label("flag.pick", None, "Pick Flag")).clicked() {
                        actions.push(("flag.pick", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("flag.reject", None, "Reject")).clicked() {
                        actions.push(("flag.reject", Json::Null));
                        menu.close();
                    }
                    if menu
                        .add_enabled(model.settings().reject_whole_batch, egui::Button::new(label("batch.reject", None, "Reject Whole Batch")))
                        .clicked()
                    {
                        self.reject_dialog = true;
                        menu.close();
                    }
                    if menu.button(label("flag.clear", None, "Unflag")).clicked() {
                        actions.push(("flag.clear", Json::Null));
                        menu.close();
                    }
                    if menu.button(label("flag.toggle", None, "Toggle Flag")).clicked() {
                        actions.push(("flag.toggle", Json::Null));
                        menu.close();
                    }
                    if menu
                        .button(if mode == RatingMode::KeepNotKeep {
                            label("keep.toggle", None, "Keep / Not Keep")
                        } else {
                            label("keep.toggle", None, "Keep")
                        })
                        .clicked()
                    {
                        actions.push(("keep.toggle", Json::Null));
                        menu.close();
                    }
                    menu.menu_button("Color Label", |labels| {
                        for (name, color, argument) in [
                            ("Red", "red", Some(6i64)),
                            ("Yellow", "yellow", Some(7)),
                            ("Green", "green", Some(8)),
                            ("Blue", "blue", Some(9)),
                            ("Purple", "purple", None),
                            ("None", "none", None),
                        ] {
                            if labels.button(label("label.set", argument, name)).clicked() {
                                actions.push(("label.set", json!({ "color": color })));
                                labels.close();
                            }
                        }
                    });
                    menu.menu_button("Stars", |stars| {
                        for value in 0..=5u8 {
                            if stars.button(value.to_string()).clicked() {
                                actions.push(("rate.stars", json!({ "stars": value })));
                                stars.close();
                            }
                        }
                    });
                    menu.separator();
                    if menu.selectable_label(mode == RatingMode::Stars, "Stars Mode").clicked() {
                        actions.push(("settings.ratingMode", json!({ "mode": "stars" })));
                        menu.close();
                    }
                    if menu.selectable_label(mode == RatingMode::KeepNotKeep, "Keep / Not Keep Mode").clicked() {
                        actions.push(("settings.ratingMode", json!({ "mode": "keep" })));
                        menu.close();
                    }
                    if menu.selectable_label(model.auto_advance(), label("settings.autoAdvance.toggle", None, "Auto-advance")).clicked() {
                        actions.push(("settings.autoAdvance.toggle", Json::Null));
                        menu.close();
                    }
                });
                bar.menu_button("Help", |menu| {
                    if menu.button("Keyboard Shortcuts    ?").clicked() {
                        self.cheatsheet = true;
                        menu.close();
                    }
                });
            });
        });
        for (id, params) in actions {
            let _ = dispatch(model, id, &params);
        }
    }

    /// File → Open Folder…: a typed path, because the native picker is the app's business. The
    /// request is handed back asynchronously so a big shoot never blocks a paint.
    fn open_folder_window(&mut self, ctx: &egui::Context) {
        if !self.open_dialog {
            self.open_dialog_focused = false;
            return;
        }
        let mut open = true;
        let mut submit = false;
        egui::Window::new("Open Folder").collapsible(false).resizable(false).open(&mut open).show(ctx, |window| {
            if window.input(|input| input.key_pressed(Key::Escape)) {
                self.open_dialog = false;
            }
            window.label(RichText::new("Shoot folder").small().weak());
            let edit = window.add(egui::TextEdit::singleline(&mut self.open_path).hint_text("Folder path"));
            edit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Folder path"));
            if !self.open_dialog_focused {
                edit.request_focus();
                self.open_dialog_focused = true;
            }
            if edit.lost_focus() && window.input(|input| input.key_pressed(Key::Enter)) {
                submit = true;
            }
            window.horizontal(|row| {
                if row.button("Open").clicked() {
                    submit = true;
                }
                if row.button("Browse…").clicked() {
                    self.browse_request = true;
                    self.open_dialog = false;
                }
                if row.button("Cancel").clicked() {
                    self.open_dialog = false;
                }
            });
        });
        if submit {
            let path = self.open_path.trim();
            if !path.is_empty() {
                self.open_request = Some(PathBuf::from(path));
            }
            self.open_dialog = false;
        } else if !self.browse_request {
            self.open_dialog = open;
        }
    }

    /// A camera card can hold several rolls. Culling one shoot is the unit the session and
    /// Finish understand, so the card root asks which roll instead of opening an album of
    /// hundreds of frames with two different games in it.
    fn bundle_window(&mut self, ctx: &egui::Context) {
        if self.bundle_choices.is_empty() {
            return;
        }
        let mut open = true;
        let mut cancel = false;
        let mut chosen: Option<PathBuf> = None;
        egui::Window::new("Choose a Shoot").collapsible(false).resizable(false).open(&mut open).show(ctx, |window| {
            if window.input(|input| input.key_pressed(Key::Escape)) {
                cancel = true;
            }
            window.label(RichText::new("This card holds more than one shoot.").small().weak());
            window.add_space(4.0);
            for path in &self.bundle_choices {
                let label = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                let parent = path.parent().and_then(Path::file_name).map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                if window.button(format!("{parent} / {label}")).clicked() {
                    chosen = Some(path.clone());
                }
            }
            window.add_space(4.0);
            if window.button("Cancel").clicked() {
                cancel = true;
            }
        });
        if cancel || !open {
            self.bundle_choices.clear();
        }
        if let Some(path) = chosen {
            self.open_path = path.to_string_lossy().into_owned();
            self.open_request = Some(path);
            self.bundle_choices.clear();
        }
    }

    /// The ? cheat sheet: one row per command this window knows, with the chords the keymap
    /// actually has (a rebound key shows its new chord). Commands with no key — the control
    /// channel, MCP, internal helpers — simply show none.
    fn shortcut_screen(&mut self, ui: &mut egui::Ui, model: &Model) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background).inner_margin(18.0)).show(ui, |panel| {
            panel.horizontal(|row| {
                row.heading(RichText::new("Keyboard Shortcuts").color(FOREGROUND));
                row.add_space(12.0);
                if row.button("Close  ?").clicked() || row.input(|input| input.key_pressed(Key::Escape)) {
                    self.cheatsheet = false;
                }
            });
            panel.add_space(10.0);
            egui::ScrollArea::vertical().show(panel, |list| {
                for (id, description) in REGISTRY.iter().map(|command| (command.id, command.description)).chain(VIEW_COMMANDS.iter().copied()) {
                    let chords = model.keymap().chords_ignoring_argument(id);
                    let keys = chords.iter().map(KeyChord::display).collect::<Vec<_>>().join(", ");
                    list.horizontal(|row| {
                        row.add_sized(vec2(180.0, 16.0), egui::Label::new(RichText::new(keys).monospace().small().color(ACCENT)));
                        row.add(egui::Label::new(RichText::new(description).small().color(FOREGROUND)).wrap());
                    });
                    list.add_space(2.0);
                }
            });
        });
    }

    /// The Welcome screen (todo.md §9.6): a whole-window phase, never an overlay on the culling
    /// chrome. Recent shoots come from the session databases; choosing one leaves an open request
    /// for the app, exactly like the File → Open dialog, and the database restores the cursor.
    fn show_welcome(&mut self, ui: &mut egui::Ui, model: &Model) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
            panel.vertical_centered(|panel| {
                panel.add_space(56.0);
                panel.heading(RichText::new("Firstcut").color(FOREGROUND));
                panel.add_space(8.0);
                panel.label(RichText::new("Open a shoot folder to start culling").weak());
                panel.add_space(12.0);
                if panel.button(RichText::new("Open Folder…")).clicked() {
                    self.open_dialog = true;
                }

                let recents = model.recents();
                if !recents.is_empty() {
                    panel.add_space(30.0);
                    panel.label(RichText::new("Recent shoots").strong().color(FOREGROUND));
                    panel.add_space(6.0);
                    for shoot in recents {
                        let title = format!("{}   ·   {} photos", shoot.name, shoot.photo_count);
                        let button = egui::Button::new(RichText::new(title).color(FOREGROUND)).min_size(vec2(380.0, 34.0));
                        if panel.add(button).on_hover_text(shoot.folder.display().to_string()).clicked() {
                            self.open_request = Some(shoot.folder.clone());
                        }
                        panel.add_space(4.0);
                    }
                }
            });
        });
    }

    fn show_culling(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>) {
        if !self.hud_initialized {
            self.hud_visible = model.viewer_settings().hud_visible;
            self.hud_initialized = true;
        }
        // The keymap is the only door for a keystroke. While Settings, the open dialog or the
        // reject confirmation is up the keys are inert: typing a path must not rate the photo
        // behind it. Escape is not a binding; it always leaves the current view.
        let keys = !self.settings.visible && !self.open_dialog && !self.reject_dialog && !model.finish_stage().is_visible();
        if !self.escape_consumed && ui.ctx().input(|input| input.key_pressed(Key::Escape)) && self.view != ScreenView::Loupe {
            self.view = ScreenView::Loupe;
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }
        if keys {
            self.route_keys(ui, model);
        }
        self.toolbar(ui, model);
        match self.view {
            ScreenView::Loupe => {
                self.filmstrip(ui, model, images);
                if self.info_visible {
                    self.info_panel(ui, model, images.histogram);
                }
                self.loupe(ui, model, images);
            }
            ScreenView::Grid => self.grid(ui, model, images),
            ScreenView::Compare(count) => self.compare(ui, model, images, count),
        }
        self.batch_reject_window(ui.ctx(), model);
    }

    /// Feeds this frame's key presses through the keymap: one event, at most one command. The
    /// keymap decides mode (Stars' P vs Keep's P) and whether a held key repeats.
    fn route_keys(&mut self, ui: &egui::Ui, model: &mut Model) {
        let events = ui.ctx().input(|input| input.events.clone());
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
            perform(self, ui.ctx(), model, &binding);
        }
    }

    /// The ⇧X confirmation. One Reject press dispatches `batch.reject`, which the engine records
    /// as one undo step (`Model::reject_current_batch`); Cancel leaves every rating alone.
    fn batch_reject_window(&mut self, ctx: &egui::Context, model: &mut Model) {
        if !self.reject_dialog {
            return;
        }
        if ctx.input(|input| input.key_pressed(Key::Escape)) {
            self.reject_dialog = false;
            return;
        }
        let Some((unrated, index)) = model.current_batch().map(|batch| {
            let unrated = batch.photo_ids.iter().filter(|id| model.photo(**id).is_some_and(|photo| photo.rating.is_neutral())).count();
            (unrated, batch.index)
        }) else {
            self.reject_dialog = false;
            return;
        };
        let mut open = true;
        let mut confirmed = false;
        egui::Window::new("Reject Whole Batch").collapsible(false).resizable(false).open(&mut open).show(ctx, |window| {
            if unrated == 0 {
                window.label(RichText::new(format!("Batch {} has no unrated photos.", index + 1)).color(FOREGROUND));
                window.add_space(4.0);
                window.label(RichText::new("Reject Whole Batch only flags photos nobody has rated yet; your ratings are left alone.").small().weak());
            } else {
                let noun = if unrated == 1 { "photo" } else { "photos" };
                window.label(RichText::new(format!("Reject {unrated} unrated {noun} in batch {}?", index + 1)).color(FOREGROUND));
                window.add_space(4.0);
                window.label(
                    RichText::new("This flags them; nothing leaves the disk until Finish. One undo takes the whole batch back.").small().weak(),
                );
            }
            window.add_space(8.0);
            window.horizontal(|row| {
                if row.button("Cancel").clicked() {
                    self.reject_dialog = false;
                }
                if row.add_enabled(unrated > 0, egui::Button::new(RichText::new("Reject Batch").color(Color32::from_rgb(240, 128, 128)))).clicked() {
                    confirmed = true;
                }
            });
        });
        if confirmed {
            let _ = dispatch(model, "batch.reject", &Json::Null);
            self.reject_dialog = false;
        } else {
            self.reject_dialog = open && self.reject_dialog;
        }
    }

    // ---- compare -------------------------------------------------------------------------

    /// v1's Compare (todo.md §9.6): 2–4 frames of the current batch side by side, one shared
    /// zoom and pan. The window starts at the cursor and clamps so it never runs off the batch;
    /// arrows move the cursor and slide it. A click makes a frame current; a double-click
    /// returns to the loupe.
    fn compare(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>, count: usize) {
        let count = count.clamp(2, 4);
        let batch_count = model.current_batch().map_or(0, |batch| batch.photo_ids.len());
        if batch_count == 0 {
            egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
                panel.centered_and_justified(|panel| panel.label(RichText::new("No batch to compare").weak()));
            });
            return;
        }
        let current_index = model.current_photo_index().min(batch_count.saturating_sub(1));
        let start = current_index.min(batch_count.saturating_sub(count));
        let current_id = model.current_photo_id().map(|id| id.0);
        let batch_index = model.current_batch_index();

        // Plain copies: the paint closure only reads, the dispatches come after it.
        let mut panes: Vec<Thumb> = Vec::new();
        if let Some(batch) = model.current_batch() {
            for (photo_index, photo_id) in batch.photo_ids.iter().enumerate().skip(start).take(count) {
                let Some(photo) = model.photo(*photo_id) else { continue };
                panes.push(Thumb {
                    id: photo_id.0,
                    batch_index,
                    photo_index,
                    file_name: file_name_of(&photo.meta.rel_path),
                    mark: mark_label(&photo.rating, model.settings()),
                });
            }
        }
        let pane_count = panes.len().max(1) as f32;
        let mut chosen: Option<usize> = None;
        let mut opened = false;

        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background).inner_margin(8.0)).show(ui, |panel| {
            let area = panel.max_rect();
            let gap = 6.0;
            let width = ((area.width() - gap * (pane_count - 1.0)) / pane_count).max(1.0);
            let scroll = panel.ctx().input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.zoom = (self.zoom * (1.0 - scroll / 1_500.0)).clamp(0.2, 12.0);
            }
            for (position, pane) in panes.iter().enumerate() {
                let rect = egui::Rect::from_min_size(pos2(area.left() + position as f32 * (width + gap), area.top()), vec2(width, area.height()));
                panel.painter().rect_filled(rect, 4.0, Color32::from_rgb(24, 24, 26));
                let pixels = images
                    .display
                    .get(&pane.id)
                    .or_else(|| images.current.filter(|(id, _)| id.0 == pane.id).map(|(_, pixels)| pixels))
                    .or_else(|| images.thumbs.get(&pane.id));
                if let Some(pixels) = pixels {
                    touch_texture(&mut self.texture_order, (pane.id, pixels.size));
                    let texture = load_texture(&mut self.textures, panel.ctx(), pane.id, pixels);
                    let image_size = vec2(pixels.width() as f32, pixels.height() as f32);
                    let fit = fit_into(rect.size() - vec2(0.0, 22.0), image_size);
                    let display = fit * self.zoom;
                    let image_rect = egui::Rect::from_center_size(rect.center() - vec2(0.0, 8.0) + self.pan, display);
                    let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    panel.painter().with_clip_rect(rect).image(texture.id(), image_rect, uv, Color32::WHITE);
                } else {
                    let placeholder = if images.failures.contains_key(&pane.id) { "Could not open this photo" } else { "decoding…" };
                    panel.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        placeholder,
                        FontId::proportional(13.0),
                        Color32::from_gray(120),
                    );
                }
                let name_color = if Some(pane.id) == current_id { ACCENT } else { FOREGROUND };
                panel.painter().text(
                    rect.left_bottom() + vec2(6.0, -5.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{}   {}", pane.file_name, pane.mark),
                    FontId::proportional(12.0),
                    name_color,
                );

                let response = panel.interact(rect, egui::Id::unique(("compare-pane", position)), Sense::click_and_drag());
                if response.dragged() {
                    self.pan += response.drag_delta();
                    let slack = (rect.size() * self.zoom).max(Vec2::ZERO) + rect.size();
                    self.pan = self.pan.clamp(-slack, slack);
                }
                if response.clicked() {
                    chosen = Some(pane.photo_index);
                }
                if response.double_clicked() {
                    chosen = Some(pane.photo_index);
                    opened = true;
                }
            }
        });

        if let Some(index) = chosen {
            select_photo(model, batch_index, index);
        }
        if opened {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
            self.view = ScreenView::Loupe;
        }
    }

    // ---- grid ----------------------------------------------------------------------------

    /// The whole shoot as a contact sheet. A click moves the cursor (through the same batch-walk
    /// rule the filmstrip uses); a double-click lands in the loupe on that photo.
    fn grid(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>) {
        // v1's grid is the CURRENT batch, not the whole shoot (todo.md §9.6): compare candidates
        // sit next to each other, and the strip is the way to travel elsewhere.
        let batch_index = model.current_batch_index();
        let mut cells: Vec<Thumb> = Vec::new();
        if let Some(batch) = model.current_batch() {
            for (photo_index, photo_id) in batch.photo_ids.iter().enumerate() {
                let Some(photo) = model.photo(*photo_id) else { continue };
                cells.push(Thumb {
                    id: photo_id.0,
                    batch_index,
                    photo_index,
                    file_name: file_name_of(&photo.meta.rel_path),
                    mark: mark_label(&photo.rating, model.settings()),
                });
            }
        }
        let current_id = model.current_photo_id().map(|id| id.0);
        for cell in &cells {
            if let Some(pixels) = images.thumbs.get(&cell.id) {
                touch_texture(&mut self.texture_order, (cell.id, pixels.size));
                load_texture(&mut self.textures, ui.ctx(), cell.id, pixels);
            }
        }
        let textures = &self.textures;

        let mut selected: Option<usize> = None;
        let mut opened: Option<usize> = None;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background).inner_margin(12.0)).show(ui, |panel| {
            egui::ScrollArea::vertical().show(panel, |sheet| {
                sheet.horizontal_wrapped(|sheet| {
                    for (position, cell) in cells.iter().enumerate() {
                        let response = paint_grid_cell(sheet, cell, images, textures, current_id);
                        if response.clicked() {
                            selected = Some(position);
                        }
                        if response.double_clicked() {
                            opened = Some(position);
                        }
                    }
                });
            });
        });

        for position in [selected, opened].into_iter().flatten() {
            let Some(cell) = cells.get(position) else { continue };
            select_photo(model, cell.batch_index, cell.photo_index);
        }
        if opened.is_some() {
            self.view = ScreenView::Loupe;
        }
    }

    // ---- toolbar -------------------------------------------------------------------------

    /// v1's toolbar skeleton (todo.md §9.5): batch back/forward, the batch/file title, the
    /// mode switch, and the three view buttons. Finish joins it with its own milestone.
    fn toolbar(&mut self, ui: &mut egui::Ui, model: &mut Model) {
        let mode = model.settings().rating_mode;
        let folder = model.folder_name().to_string();
        let batch_count = model.batches().len();
        let batch_index = model.current_batch_index();
        let title = model.current_photo().map_or_else(
            || format!("Batch {} of {batch_count}", batch_index + 1),
            |photo| format!("Batch {} of {batch_count} — {}", batch_index + 1, file_name_of(&photo.meta.rel_path)),
        );
        let mut navigate: Option<i32> = None;
        let mut chosen_mode = None;
        let mut chosen_view = None;
        let mut toggle_info = false;
        let mut finish = false;
        egui::Panel::top("toolbar").exact_size(38.0).frame(egui::Frame::new().fill(STRIP).inner_margin(8.0)).show(ui, |bar| {
            bar.horizontal(|bar| {
                if bar.button(RichText::new("‹").size(18.0)).on_hover_text("Previous batch").clicked() {
                    navigate = Some(-1);
                }
                if bar.button(RichText::new("›").size(18.0)).on_hover_text("Next batch").clicked() {
                    navigate = Some(1);
                }
                bar.add_space(6.0);
                bar.label(RichText::new(&folder).small().weak());
                bar.label(RichText::new(title).strong().color(FOREGROUND));
                bar.with_layout(egui::Layout::right_to_left(egui::Align::Center), |bar| {
                    let ready = model.can_act() && !model.batches().is_empty();
                    let finish_label = model
                        .keymap()
                        .primary_label("cull.finish", None, mode)
                        .map_or_else(|| "Finish".to_string(), |chord| format!("Finish    {chord}"));
                    if bar.add_enabled(ready, egui::Button::new(RichText::new(finish_label).small().color(FOREGROUND))).clicked() {
                        finish = true;
                    }
                    bar.add_space(10.0);
                    if bar.selectable_label(self.info_visible, RichText::new("Info").small().color(FOREGROUND)).clicked() {
                        toggle_info = true;
                    }
                    if bar.selectable_label(matches!(self.view, ScreenView::Compare(_)), RichText::new("Compare").small().color(FOREGROUND)).clicked()
                    {
                        chosen_view = Some(ScreenView::Compare(2));
                    }
                    if bar.selectable_label(self.view == ScreenView::Grid, RichText::new("Grid").small().color(FOREGROUND)).clicked() {
                        chosen_view = Some(ScreenView::Grid);
                    }
                    if bar.selectable_label(self.view == ScreenView::Loupe, RichText::new("Loupe").small().color(FOREGROUND)).clicked() {
                        chosen_view = Some(ScreenView::Loupe);
                    }
                    bar.add_space(10.0);
                    if bar.selectable_label(mode == RatingMode::KeepNotKeep, RichText::new("Keep").small().color(FOREGROUND)).clicked() {
                        chosen_mode = Some(RatingMode::KeepNotKeep);
                    }
                    if bar.selectable_label(mode == RatingMode::Stars, RichText::new("Stars").small().color(FOREGROUND)).clicked() {
                        chosen_mode = Some(RatingMode::Stars);
                    }
                });
            });
        });
        if let Some(step) = navigate {
            let _ = dispatch(model, if step < 0 { "batch.previous" } else { "batch.next" }, &Json::Null);
        }
        if let Some(mode) = chosen_mode {
            let _ = dispatch(model, "settings.ratingMode", &json!({ "mode": mode.as_str() }));
        }
        if finish {
            let _ = dispatch(model, "cull.finish", &Json::Null);
        }
        if let Some(view) = chosen_view {
            if matches!(view, ScreenView::Compare(_)) || matches!(self.view, ScreenView::Compare(_)) {
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
            }
            self.view = view;
        }
        if toggle_info {
            self.info_visible = !self.info_visible;
        }
    }

    // ---- info panel ----------------------------------------------------------------------

    /// v1's right-hand inspector: the file's capture fields and the current frame's histogram.
    /// The histogram is already computed from the **oriented** display frame
    /// (`firstcut_decode::histogram`), so this panel never rotates or resamples anything.
    fn info_panel(&self, ui: &mut egui::Ui, model: &Model, histogram: Option<&Histogram>) {
        // Settings → Viewer → Info Panel Fields decides what shows, in its order.
        let fields = model.viewer_settings().info_fields;
        egui::Panel::right("info-panel").exact_size(280.0).frame(egui::Frame::new().fill(STRIP).inner_margin(12.0)).show(ui, |panel| {
            let Some(photo) = model.current_photo() else {
                panel.label(RichText::new("Nothing selected").weak());
                return;
            };
            if fields.contains(&InfoFieldJson::FileName) {
                panel.label(RichText::new(file_name_of(&photo.meta.rel_path)).strong().color(FOREGROUND));
                panel.add_space(6.0);
            }
            // The histogram first: it is what a cull checks on every frame, and a short screen
            // must not push it off the bottom. The rows below scroll.
            if fields.contains(&InfoFieldJson::Histogram) {
                panel.label(RichText::new("HISTOGRAM").small().weak());
                draw_histogram(panel, histogram);
                panel.add_space(10.0);
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(panel, |panel| Self::info_rows(panel, model, photo, &fields));
        });
    }

    /// One labelled row per chosen field: a fixed label column and a one-line value. A long
    /// value (a folder path) is cut with "…" and shown whole on hover, so it never pushes the
    /// panel wider.
    fn info_rows(panel: &mut egui::Ui, model: &Model, photo: &firstcut_engine::model::PhotoVm, fields: &[InfoFieldJson]) {
        for field in fields {
            if matches!(field, InfoFieldJson::FileName | InfoFieldJson::Histogram) {
                continue;
            }
            let Some(value) = info_value(*field, photo, model) else { continue };
            panel.horizontal(|row| {
                let label = RichText::new(crate::settings_screen::field_label(*field)).small().weak();
                row.allocate_ui_with_layout(vec2(96.0, 14.0), egui::Layout::left_to_right(egui::Align::Center), |cell| {
                    cell.set_min_width(96.0);
                    cell.add(egui::Label::new(label).truncate());
                });
                let color = if *field == InfoFieldJson::Rating { ACCENT } else { FOREGROUND };
                row.add(egui::Label::new(RichText::new(value).small().color(color)).truncate());
            });
        }
    }

    // ---- filmstrip ------------------------------------------------------------------------

    fn filmstrip(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>) {
        // Every cell's place comes from the batch sizes alone: no names, no lookups. Only the
        // cells inside the scroll viewport are built and drawn, so a 920-photo shoot costs what
        // the dozen visible frames cost, and the strip can follow the cursor.
        let current_id = model.current_photo_id().map(|id| id.0);
        let mut cells: Vec<(usize, usize, PhotoId, f32)> = Vec::with_capacity(model.photos().len());
        let mut x = 0.0f32;
        let mut current_x = None;
        for (batch_index, batch) in model.batches().iter().enumerate() {
            if !cells.is_empty() && !batch.photo_ids.is_empty() {
                x += STRIP_BATCH_GAP;
            }
            for (photo_index, photo_id) in batch.photo_ids.iter().enumerate() {
                if Some(photo_id.0) == current_id {
                    current_x = Some(x);
                }
                cells.push((batch_index, photo_index, *photo_id, x));
                x += STRIP_PITCH;
            }
        }
        let total = x;
        // The strip follows the cursor when it moves, and only then: between moves the user may
        // scroll it by hand to look elsewhere.
        let follow = current_id != self.strip_followed;
        self.strip_followed = current_id;

        let mut clicked: Option<(usize, usize)> = None;
        egui::Panel::bottom("filmstrip").exact_size(THUMB_IMAGE_HEIGHT + 46.0).frame(egui::Frame::new().fill(STRIP).inner_margin(6.0)).show(
            ui,
            |strip| {
                let width = strip.available_width();
                let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]);
                if follow && let Some(at) = current_x {
                    area = area.horizontal_scroll_offset((at + STRIP_PITCH / 2.0 - width / 2.0).clamp(0.0, (total - width).max(0.0)));
                }
                area.show_viewport(strip, |row, viewport| {
                    let height = row.available_height();
                    row.set_min_size(vec2(total, height));
                    let origin = row.min_rect().min;
                    let first = cells.partition_point(|cell| cell.3 + STRIP_PITCH < viewport.min.x);
                    for &(batch_index, photo_index, id, left) in cells.iter().skip(first).take_while(|cell| cell.3 <= viewport.max.x) {
                        let Some(photo) = model.photo(id) else { continue };
                        let thumb = Thumb {
                            id: id.0,
                            batch_index,
                            photo_index,
                            file_name: file_name_of(&photo.meta.rel_path),
                            mark: mark_label(&photo.rating, model.settings()),
                        };
                        if let Some(pixels) = images.thumbs.get(&thumb.id) {
                            touch_texture(&mut self.texture_order, (thumb.id, pixels.size));
                            load_texture(&mut self.textures, row.ctx(), thumb.id, pixels);
                        }
                        let rect = egui::Rect::from_min_size(origin + vec2(left, 0.0), vec2(STRIP_PITCH, height));
                        let textures = &self.textures;
                        let pressed = row
                            .scope_builder(egui::UiBuilder::new().max_rect(rect), |cell| paint_thumb(cell, &thumb, images, textures, current_id))
                            .inner;
                        if pressed {
                            clicked = Some((batch_index, photo_index));
                        }
                    }
                });
            },
        );

        // Clicks answered through the registry only.
        if let Some((batch_index, photo_index)) = clicked {
            select_photo(model, batch_index, photo_index);
        }
    }

    // ---- loupe ----------------------------------------------------------------------------

    fn loupe(&mut self, ui: &mut egui::Ui, model: &mut Model, images: &FrameImages<'_>) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
            // The display tier decodes at exactly the viewer's backing size, so record it even
            // while the first frame is still missing.
            let available = panel.max_rect();
            self.viewport_pixels = available.size() * panel.ctx().pixels_per_point();

            let Some((id, pixels)) = images.current else {
                let failure = model.current_photo_id().and_then(|id| images.failures.get(&id.0));
                panel.vertical_centered(|panel| {
                    panel.add_space(panel.available_height() / 2.0 - 20.0);
                    match failure {
                        Some(reason) => {
                            panel.label(RichText::new("Could not open this photo").color(Color32::from_rgb(240, 128, 128)));
                            panel.label(RichText::new(reason).small().weak());
                        }
                        None => {
                            panel.label(RichText::new("decoding…").weak());
                        }
                    }
                });
                return;
            };

            // Zoom lock keeps the same level and position across a move (todo.md §7.1); with it
            // off, the next photo opens at fit.
            if self.last_photo != Some(id.0) {
                if self.last_photo.is_some() && !model.zoom_lock() {
                    self.zoom = 1.0;
                    self.pan = Vec2::ZERO;
                }
                self.last_photo = Some(id.0);
            }

            touch_texture(&mut self.texture_order, (id.0, pixels.size));
            let texture = load_texture(&mut self.textures, panel.ctx(), id.0, pixels);
            let image_size = vec2(pixels.width() as f32, pixels.height() as f32);
            let fit = fit_into(available.size(), image_size);
            if std::mem::take(&mut self.zoom_to_native) {
                let sensor_edge = model.current_photo().map_or(0, |photo| photo.meta.width.max(photo.meta.height));
                if let Some(target) = native_zoom(sensor_edge, fit.x.max(fit.y), panel.ctx().pixels_per_point()) {
                    self.pan = zoom_anchor(self.pan, Vec2::ZERO, self.zoom, target);
                    self.zoom = target;
                }
            }
            let display = fit * self.zoom;
            let rect = egui::Rect::from_center_size(available.center() + self.pan, display);

            let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            panel.painter().image(texture.id(), rect, uv, Color32::WHITE);

            // Overlays paint over the oriented frame. AF coordinates arrive in SENSOR space and
            // are mapped through the same EXIF transform the decoder applied; clipping samples
            // the display pixels that are already oriented.
            let viewer = model.viewer_settings();
            let af_visible = self.af_overlay.unwrap_or(viewer.af_overlay);
            if af_visible && let Some(photo) = model.current_photo() {
                draw_af_overlay(panel.painter(), rect, photo);
            }
            if self.clipping_overlay {
                draw_clipping_overlay(panel.painter(), rect, pixels, viewer.clipping_shadow_threshold, viewer.clipping_highlight_threshold);
            }

            let response = panel.allocate_rect(rect, Sense::click_and_drag());
            if response.dragged() {
                self.pan += response.drag_delta();
                // Never trap the photo off-screen: the extra slack lets it go a full pane past
                // either edge and no farther.
                let slack = (display - available.size()).max(Vec2::ZERO) + available.size();
                self.pan = self.pan.clamp(-slack, slack);
            }
            if response.double_clicked() {
                // v1: double-click jumps a whole batch, in the direction of the half clicked
                // (todo.md §7.2). It leaves the batch, so `enteringBatchBehavior` does not apply.
                self.zoom = 1.0;
                self.pan = Vec2::ZERO;
                let forward = response.interact_pointer_pos().is_none_or(|at| at.x >= rect.center().x);
                let _ = dispatch(model, "batch.jump", &json!({ "direction": if forward { "forward" } else { "back" } }));
            } else if response.clicked() {
                if self.zoom > 1.01 {
                    self.zoom = 1.0;
                    self.pan = Vec2::ZERO;
                } else {
                    // A click turns the fit view into 1:1: one sensor pixel per physical pixel,
                    // centred where the click landed (v1's one-step click zoom).
                    let at = response.interact_pointer_pos().unwrap_or(available.center());
                    let sensor_edge = model.current_photo().map_or(0, |photo| photo.meta.width.max(photo.meta.height));
                    let points_per_pixel = panel.ctx().pixels_per_point();
                    let fit_edge = fit.x.max(fit.y);
                    if let Some(target) = native_zoom(sensor_edge, fit_edge, points_per_pixel) {
                        let offset = at - available.center();
                        self.pan = zoom_anchor(self.pan, offset, self.zoom, target);
                        self.zoom = target;
                    }
                }
            }
            let scroll = panel.ctx().input(|input| input.smooth_scroll_delta.y);
            if scroll != 0.0 {
                self.zoom *= 1.0 - scroll / 1_500.0;
                self.zoom = self.zoom.clamp(0.2, 12.0);
            }
            // A trackpad pinch (and Ctrl + scroll) zooms about the pointer.
            let pinch = panel.ctx().input(|input| input.zoom_delta());
            if (pinch - 1.0).abs() > f32::EPSILON {
                let target = (self.zoom * pinch).clamp(0.2, 12.0);
                let at = panel.ctx().input(|input| input.pointer.hover_pos()).unwrap_or(available.center());
                self.pan = zoom_anchor(self.pan, at - available.center(), self.zoom, target);
                self.zoom = target;
            }

            if self.hud_visible {
                self.hud(panel, model, available);
            }
        });
    }

    // ---- progress HUD ---------------------------------------------------------------------

    /// v1's floating glass HUD: where the batch sits in the shoot, the shoot's tier counts, and
    /// the rating the user is looking at. Read-only; every number comes from the model.
    fn hud(&self, panel: &egui::Ui, model: &Model, viewer: egui::Rect) {
        let batch_count = model.batches().len();
        let batch_index = model.current_batch_index();
        let photo_count = model.current_batch().map_or(0, |batch| batch.photo_ids.len());
        let photo_index = model.current_photo_index();
        let counts = model.counts_by_tier();
        let review = model.current_photo().map_or_else(|| String::from("no photo"), |photo| rating_summary(&photo.rating, model.settings()));

        egui::Area::new(egui::Id::unique("cull-progress-hud"))
            .order(egui::Order::Foreground)
            .fixed_pos(viewer.left_bottom() + vec2(14.0, -14.0))
            .pivot(egui::Align2::LEFT_BOTTOM)
            .show(panel.ctx(), |hud| {
                egui::Frame::new().fill(Color32::from_black_alpha(190)).corner_radius(10.0).inner_margin(10.0).show(hud, |hud| {
                    hud.set_min_width(220.0);
                    hud.label(RichText::new(progress_line(batch_index, batch_count, photo_index, photo_count)).strong().color(FOREGROUND));
                    hud.label(RichText::new(tier_line(&counts)).small().color(FOREGROUND));
                    hud.label(RichText::new(review).small().color(ACCENT));
                });
            });
    }
}

/// The capture fields the Info panel lists, in v1's order. Missing fields are omitted rather
/// than printed as placeholders.
/// One Info panel value, or `None` when the file does not carry it (the row is then left out
/// rather than shown empty).
fn info_value(field: InfoFieldJson, photo: &firstcut_engine::model::PhotoVm, model: &Model) -> Option<String> {
    let meta = &photo.meta;
    match field {
        InfoFieldJson::FileName => Some(file_name_of(&meta.rel_path)),
        InfoFieldJson::CaptureTime => {
            meta.capture_time.as_ref().map(|time| capture_time_label(time.unix_ms, time.offset_minutes.unwrap_or(0), time.subsec_resolution_ms))
        }
        InfoFieldJson::Camera => match (meta.camera_make.as_deref(), meta.camera_model.as_deref()) {
            // Canon writes "Canon" and "Canon EOS R8": the model alone already says it.
            (Some(make), Some(model)) if model.to_lowercase().starts_with(&make.to_lowercase()) => Some(model.to_string()),
            (Some(make), Some(model)) => Some(format!("{make} {model}")),
            (make, model) => make.or(model).map(str::to_string),
        },
        InfoFieldJson::Lens => meta.lens_model.clone(),
        InfoFieldJson::FocalLength => meta.focal_length_mm.map(|focal| format!("{focal:.0} mm")),
        InfoFieldJson::Shutter => meta.exposure_time_s.map(|seconds| {
            if seconds >= 1.0 {
                format!("{seconds:.1} s")
            } else if seconds > 0.0 {
                format!("1/{} s", (1.0 / seconds).round())
            } else {
                String::from("0 s")
            }
        }),
        InfoFieldJson::Aperture => meta.f_number.map(|f_number| format!("f/{f_number:.1}")),
        InfoFieldJson::Iso => meta.iso.map(|iso| iso.to_string()),
        InfoFieldJson::ExposureCompensation => meta.exposure_comp_ev.map(|ev| format!("{ev:+.1} EV")),
        InfoFieldJson::Metering => meta.metering_mode.clone(),
        InfoFieldJson::AfMode => meta.af.as_ref().and_then(|af| af.area_mode.clone()),
        InfoFieldJson::DriveMode => meta.drive_mode.clone(),
        InfoFieldJson::ShutterMode => meta.shutter_mode.clone(),
        InfoFieldJson::ShutterCount => meta.shutter_count.map(|count| count.to_string()),
        InfoFieldJson::Dimensions => (meta.width > 0 && meta.height > 0).then(|| format!("{} × {}", meta.width, meta.height)),
        InfoFieldJson::FileSize => Some(format!("{:.1} MB", meta.file_size as f64 / 1_000_000.0)),
        InfoFieldJson::FolderPath => {
            // The shoot folder's name and any subfolder inside it: the part that tells two
            // shoots or two card rolls apart. The full path is in File → Reveal.
            let shoot = model.folder()?.file_name()?.to_string_lossy().into_owned();
            let inside = Path::new(&meta.rel_path).parent().filter(|parent| !parent.as_os_str().is_empty());
            Some(match inside {
                Some(inside) => format!("{shoot}/{}", inside.display()),
                None => shoot,
            })
        }
        InfoFieldJson::Rating => Some(rating_summary(&photo.rating, model.settings())),
        InfoFieldJson::Batch => {
            let batches = model.batches().len();
            let size = model.current_batch().map_or(0, |batch| batch.count());
            Some(format!("{} of {batches} · photo {} of {size}", model.current_batch_index() + 1, model.current_photo_index() + 1))
        }
        InfoFieldJson::Histogram => None,
    }
}

/// The capture time as the camera's clock read it: the local wall time, with hundredths when
/// the camera wrote them (a burst at 40 fps differs only there).
fn capture_time_label(unix_ms: i64, offset_minutes: i16, subsec_resolution_ms: u16) -> String {
    let local_ms = unix_ms + i64::from(offset_minutes) * 60_000;
    let (days, ms) = (local_ms.div_euclid(86_400_000), local_ms.rem_euclid(86_400_000));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let seconds = ms / 1000;
    let clock = format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if subsec_resolution_ms < 1000 { format!("{clock}.{:02}", ms % 1000 / 10) } else { clock }
}

/// Draws the 64-bin luma area and the red/green/blue traces. Each channel is normalised on the
/// **luma** maximum so the three traces share a scale and clipped highlights line up.
fn draw_histogram(panel: &mut egui::Ui, histogram: Option<&Histogram>) {
    let (rect, _) = panel.allocate_exact_size(vec2(panel.available_width(), 96.0), Sense::hover());
    let painter = panel.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(16, 16, 18));
    let Some(histogram) = histogram else {
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, "histogram…", FontId::proportional(12.0), Color32::from_gray(120));
        return;
    };
    let peak = histogram.luma.iter().copied().fold(0.0f32, f32::max).max(0.000_1);
    let step = rect.width() / 64.0;
    for (index, value) in histogram.luma().iter().enumerate() {
        let height = (value / peak).clamp(0.0, 1.0) * (rect.height() - 2.0);
        let left = rect.left() + index as f32 * step;
        let bar = egui::Rect::from_min_max(pos2(left, rect.bottom() - height), pos2(left + step, rect.bottom()));
        painter.rect_filled(bar, 0.0, Color32::from_gray(180));
    }
    for (bins, color) in [
        (&histogram.red, Color32::from_rgb(255, 96, 96)),
        (&histogram.green, Color32::from_rgb(96, 220, 96)),
        (&histogram.blue, Color32::from_rgb(110, 150, 255)),
    ] {
        let points: Vec<egui::Pos2> = bins
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let x = rect.left() + (index as f32 + 0.5) * step;
                let y = rect.bottom() - (value / peak).clamp(0.0, 1.0) * (rect.height() - 2.0);
                pos2(x, y)
            })
            .collect();
        painter.add(egui::Shape::line(points, Stroke::new(1.0, color)));
    }
}

/// "Batch 2 / 7 · photo 4 / 12" — 1-based, the way the user counts.
fn progress_line(batch_index: usize, batch_count: usize, photo_index: usize, photo_count: usize) -> String {
    let batch = if batch_count == 0 { String::from("no batch") } else { format!("Batch {} / {}", batch_index + 1, batch_count) };
    if photo_count == 0 {
        return batch;
    }
    format!("{batch} · photo {} / {photo_count}", photo_index + 1)
}

/// The shoot-wide tier counts v1 put under the progress line. Rejected is separate from
/// unrated because Finish treats it separately (todo.md §6.1).
fn tier_line(counts: &HashMap<Tier, usize>) -> String {
    let get = |tier: Tier| counts.get(&tier).copied().unwrap_or(0);
    let mut line = format!("keep {} · good {} · maybe {} · unrated {}", get(Tier::Keep), get(Tier::Good), get(Tier::Maybe), get(Tier::Unrated));
    let rejected = get(Tier::Rejected);
    if rejected > 0 {
        line.push_str(&format!(" · rejected {rejected}"));
    }
    line
}

/// The current photo's rating, worded in the active mode: keep/not keep in Keep mode, stars in
/// Stars mode. Flag and colour label ride along in both (todo.md §6.3).
/// The rating in words, as the current mode shows it: the same rule Finish uses to decide a
/// keep, so a 5-star photo in Keep mode reads "keep" because Finish will keep it.
fn rating_summary(rating: &Rating, settings: &GeneralSettings) -> String {
    let mode = settings.rating_mode;
    let rating = &display_rating_at(rating, mode, settings.keep_stars);
    let mut parts = Vec::new();
    if mode == RatingMode::KeepNotKeep {
        parts.push(String::from(if rating.keep { "keep" } else { "not keep" }));
    } else {
        parts.push(match rating.stars {
            0 => String::from("unrated"),
            1 => String::from("1 star"),
            stars => format!("{stars} stars"),
        });
    }
    match rating.flag {
        Flag::Pick => parts.push(String::from("pick")),
        Flag::Reject => parts.push(String::from("reject")),
        Flag::None => {}
    }
    if let Some(label) = rating.label {
        parts.push(label.as_str().to_string());
    }
    parts.join(" · ")
}

/// One filmstrip frame's data: a plain copy the paint pass reads without touching the model.
struct Thumb {
    id: u64,
    batch_index: usize,
    /// The photo's position inside its own batch, what `photo.select` takes.
    photo_index: usize,
    file_name: String,
    /// What the cell says about the rating, in the current mode (see [`mark_label`]).
    mark: String,
}

/// Moves the cursor to a photo that may live in another batch, in one registry step, so the
/// batches between are not marked visited.
fn select_photo(model: &mut Model, batch_index: usize, photo_index: usize) {
    let _ = dispatch(model, "photo.select", &json!({ "batch": batch_index, "index": photo_index }));
}

/// The screen-state commands the keymap may bind. They live in the UI because the engine has no
/// business knowing a window has a grid; the cheat sheet and the Settings keyboard tab list them
/// beside the registry's, and [`crate::cull::perform`] is where they run.
pub(crate) const VIEW_COMMANDS: &[(&str, &str)] = &[
    ("view.loupe", "Show the loupe"),
    ("view.grid", "Show the grid"),
    ("view.compare", "Compare 2-up (Opt for 3, Opt+Shift for 4)"),
    ("panel.info", "Show or hide the info panel"),
    ("overlay.clipping", "Show or hide the clipping overlay"),
    ("overlay.af", "Show or hide the AF point overlay"),
    ("hud.toggle", "Show or hide the progress HUD"),
    ("zoom.toggle", "Zoom between fit and 1:1"),
    ("zoom.lock.toggle", "Keep the loupe's pixels while stepping"),
    ("settings.open", "Open Settings"),
    ("app.fullScreen", "Toggle full screen"),
];

/// The registry's description for a command, or the UI's for a view command. `None` means an
/// imported keymap names a command this build does not have (kept in the file, never fired).
pub(crate) fn command_description(id: &str) -> Option<&'static str> {
    REGISTRY
        .iter()
        .find(|command| command.id == id)
        .map(|command| command.description)
        .or_else(|| VIEW_COMMANDS.iter().find(|(known, _)| *known == id).map(|(_, description)| *description))
}

/// A physical key, spelled the way the keymap file spells it. Keys with no entry here cannot be
/// recorded or bound (egui has no Caps Lock transition, so that default never fires; v1's file
/// still round-trips it).
fn key_name(key: Key) -> Option<KeyName> {
    Some(match key {
        Key::A => KeyName::A,
        Key::B => KeyName::B,
        Key::C => KeyName::C,
        Key::D => KeyName::D,
        Key::E => KeyName::E,
        Key::F => KeyName::F,
        Key::G => KeyName::G,
        Key::H => KeyName::H,
        Key::I => KeyName::I,
        Key::J => KeyName::J,
        Key::K => KeyName::K,
        Key::L => KeyName::L,
        Key::M => KeyName::M,
        Key::N => KeyName::N,
        Key::O => KeyName::O,
        Key::P => KeyName::P,
        Key::Q => KeyName::Q,
        Key::R => KeyName::R,
        Key::S => KeyName::S,
        Key::T => KeyName::T,
        Key::U => KeyName::U,
        Key::V => KeyName::V,
        Key::W => KeyName::W,
        Key::X => KeyName::X,
        Key::Y => KeyName::Y,
        Key::Z => KeyName::Z,
        Key::Num0 => KeyName::Zero,
        Key::Num1 => KeyName::One,
        Key::Num2 => KeyName::Two,
        Key::Num3 => KeyName::Three,
        Key::Num4 => KeyName::Four,
        Key::Num5 => KeyName::Five,
        Key::Num6 => KeyName::Six,
        Key::Num7 => KeyName::Seven,
        Key::Num8 => KeyName::Eight,
        Key::Num9 => KeyName::Nine,
        Key::ArrowLeft => KeyName::LeftArrow,
        Key::ArrowRight => KeyName::RightArrow,
        Key::ArrowUp => KeyName::UpArrow,
        Key::ArrowDown => KeyName::DownArrow,
        Key::Escape => KeyName::Escape,
        Key::Enter => KeyName::Return,
        Key::Tab => KeyName::Tab,
        Key::Space => KeyName::Space,
        Key::Backspace => KeyName::Delete,
        Key::Delete => KeyName::ForwardDelete,
        Key::Home => KeyName::Home,
        Key::End => KeyName::End,
        Key::PageUp => KeyName::PageUp,
        Key::PageDown => KeyName::PageDown,
        Key::Backtick => KeyName::Backtick,
        Key::Minus => KeyName::Minus,
        Key::Equals => KeyName::Equal,
        Key::OpenBracket => KeyName::LeftBracket,
        Key::CloseBracket => KeyName::RightBracket,
        Key::Backslash => KeyName::Backslash,
        Key::Semicolon => KeyName::Semicolon,
        Key::Quote => KeyName::Quote,
        Key::Comma => KeyName::Comma,
        Key::Period => KeyName::Period,
        Key::Slash => KeyName::Slash,
        _ => return None,
    })
}

/// The chord an egui key event means. `command` is the platform shortcut modifier (⌘ on the mac,
/// Ctrl elsewhere); physical Ctrl is only separate on the mac, where ⌃⌘F must not read as ⌘F.
pub(crate) fn chord_from_event(key: Key, modifiers: egui::Modifiers) -> Option<KeyChord> {
    let key = key_name(key)?;
    if key.is_modifier_key() {
        return None;
    }
    let mut names = Vec::new();
    let mac = cfg!(target_os = "macos");
    if modifiers.ctrl && (mac || !modifiers.command) {
        names.push(Modifier::Control);
    }
    if modifiers.alt {
        names.push(Modifier::Option);
    }
    if modifiers.shift {
        names.push(Modifier::Shift);
    }
    if modifiers.command {
        names.push(Modifier::Command);
    }
    Some(KeyChord::new(key, names))
}

/// Holding these keys repeats (v1's `Command.isRepeatable`): navigation, ratings, flags, labels.
/// A modal or file-affecting command fires exactly once per press.
fn repeatable(command: &str) -> bool {
    matches!(
        command,
        "photo.previous"
            | "photo.next"
            | "batch.previous"
            | "batch.next"
            | "rate.stars"
            | "rate.starsAndAdvance"
            | "flag.pick"
            | "keep.toggle"
            | "flag.reject"
            | "flag.clear"
            | "flag.toggle"
            | "label.set"
    )
}

/// Runs one binding. Engine commands go through the registry; the view commands are the screen's
/// own state, which is why they do not need a command arm.
fn perform(cull: &mut CullScreen, ctx: &egui::Context, model: &mut Model, binding: &KeyBinding) {
    match binding.command.as_str() {
        "view.loupe" => {
            cull.view = ScreenView::Loupe;
        }
        "view.grid" => {
            cull.view = if cull.view == ScreenView::Grid { ScreenView::Loupe } else { ScreenView::Grid };
        }
        "view.compare" => {
            if matches!(cull.view, ScreenView::Compare(_)) {
                cull.view = ScreenView::Loupe;
            } else {
                let count = usize::try_from(binding.argument.unwrap_or(2)).unwrap_or(2).clamp(2, 4);
                cull.zoom = 1.0;
                cull.pan = Vec2::ZERO;
                cull.view = ScreenView::Compare(count);
            }
        }
        "panel.info" => cull.info_visible = !cull.info_visible,
        "overlay.clipping" => cull.clipping_overlay = !cull.clipping_overlay,
        "overlay.af" => {
            let current = cull.af_overlay.unwrap_or_else(|| model.viewer_settings().af_overlay);
            cull.af_overlay = Some(!current);
        }
        "hud.toggle" => cull.hud_visible = !cull.hud_visible,
        "zoom.toggle" => {
            if cull.zoom > 1.01 {
                cull.zoom = 1.0;
                cull.pan = Vec2::ZERO;
            } else {
                cull.zoom_to_native = true;
            }
        }
        "zoom.lock.toggle" => {
            let mut viewer = model.viewer_settings();
            viewer.zoom_lock = !viewer.zoom_lock;
            model.set_viewer_settings(viewer);
        }
        "file.open" => cull.open_dialog = true,
        "settings.open" => cull.settings.visible = true,
        "app.fullScreen" => {
            let fullscreen = ctx.input(|input| input.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fullscreen));
        }
        "batch.reject" => {
            if model.settings().reject_whole_batch {
                cull.reject_dialog = true;
            }
        }
        "label.set" => {
            let color = match binding.argument {
                Some(6) => "red",
                Some(7) => "yellow",
                Some(8) => "green",
                Some(9) => "blue",
                _ => return,
            };
            let _ = dispatch(model, "label.set", &json!({ "color": color }));
        }
        "rate.stars" | "rate.starsAndAdvance" => {
            if let Some(stars) = binding.argument {
                let _ = dispatch(model, &binding.command, &json!({ "stars": stars }));
            }
        }
        "cull.finish" => {
            let _ = dispatch(model, "cull.finish", &Json::Null);
        }
        command => {
            let _ = dispatch(model, command, &Json::Null);
        }
    }
}

/// One grid cell: the decoded thumbnail (or the honest slot), the name and stars. The current
/// photo carries the accent stroke, exactly like its strip frame.
fn paint_grid_cell(
    sheet: &mut egui::Ui,
    cell: &Thumb,
    images: &FrameImages<'_>,
    textures: &HashMap<TextureKey, TextureHandle>,
    current_id: Option<u64>,
) -> egui::Response {
    let selected = current_id == Some(cell.id);
    let texture = images.thumbs.get(&cell.id).and_then(|pixels| textures.get(&(cell.id, pixels.size)));
    let button = match texture {
        Some(texture) => {
            let image = Image::new(texture).fit_to_exact_size(vec2(GRID_WIDTH - 10.0, GRID_WIDTH * 2.0 / 3.0));
            let mut button = egui::Button::image(image);
            if selected {
                button = button.stroke(Stroke::new(2.0, ACCENT));
            }
            button
        }
        None => egui::Button::new(RichText::new("…").weak()).min_size(vec2(GRID_WIDTH - 10.0, GRID_WIDTH * 2.0 / 3.0)),
    };
    sheet
        .vertical(|cell_ui| {
            let response = cell_ui.add(button).on_hover_text(format!("grid: {}", cell.file_name));
            cell_ui.label(RichText::new(&cell.file_name).small().color(if selected { ACCENT } else { FOREGROUND }));
            cell_ui.label(RichText::new(cell.mark.as_str()).small().weak());
            response
        })
        .inner
}

/// One filmstrip frame: the photo's pixels (or the honest placeholder), its name and stars, an
/// outline when it is the cursor's photo. Returns whether it was clicked.
fn paint_thumb(
    row: &mut egui::Ui,
    thumb: &Thumb,
    images: &FrameImages<'_>,
    textures: &HashMap<TextureKey, TextureHandle>,
    current_id: Option<u64>,
) -> bool {
    let selected = current_id == Some(thumb.id);
    row.vertical(|card| {
        let texture = images.thumbs.get(&thumb.id).and_then(|pixels| textures.get(&(thumb.id, pixels.size)));
        let button = match texture {
            Some(texture) => {
                let image = Image::new(texture).fit_to_exact_size(vec2(THUMB_WIDTH - 12.0, THUMB_IMAGE_HEIGHT));
                let mut button = egui::Button::image(image);
                if selected {
                    button = button.stroke(Stroke::new(2.0, ACCENT));
                }
                button
            }
            // Not decoded yet: the strip shows a dark slot rather than lying with a blank white
            // rectangle that reads as a blown highlight.
            None => egui::Button::new(RichText::new("…").weak()).min_size(vec2(THUMB_WIDTH - 12.0, THUMB_IMAGE_HEIGHT)),
        };
        let clicked = card.add(button).on_hover_text(format!("filmstrip: {}", thumb.file_name)).clicked();
        card.label(RichText::new(&thumb.file_name).small().color(if selected { ACCENT } else { FOREGROUND }));
        card.label(RichText::new(thumb.mark.as_str()).small().weak());
        clicked
    })
    .inner
}

/// Moves `key` to the back of the paint order, creating no duplicate. The order is short (one
/// entry per texture) so the linear search is cheaper than a second map.
fn touch_texture(order: &mut VecDeque<TextureKey>, key: TextureKey) {
    if let Some(index) = order.iter().position(|candidate| *candidate == key) {
        order.remove(index);
    }
    order.push_back(key);
}

/// GPU texture for one photo's pixels, decoded once and cached until the photo is gone.
///
/// Oversized frames are downsampled before the upload: egui asserts a texture no wider than
/// the device's `max_texture_side`, and a real 6000×4000 R8 preview crashes the first loupe
/// otherwise (the showcase run on Game1JENKS proved it). The nearest-neighbour stride keeps
/// every sampled pixel's colour and costs nothing next to the decode; M2's decode tiers
/// deliver properly-sized previews and this becomes a safety net rather than the rule.
fn load_texture<'a>(
    textures: &'a mut HashMap<TextureKey, TextureHandle>,
    ctx: &egui::Context,
    id: u64,
    pixels: &Arc<egui::ColorImage>,
) -> &'a TextureHandle {
    let key = (id, pixels.size);
    textures.entry(key).or_insert_with(|| {
        let name = format!("photo-{id}-{}x{}", key.1[0], key.1[1]);
        let max_side = ctx.input(|input| input.max_texture_side);
        ctx.load_texture(name, texture_pixels(pixels, max_side), egui::TextureOptions::LINEAR)
    })
}

/// The pixels egui uploads. A frame that already fits the device limit shares the decoder's
/// `Arc` — no pixel copy at all — while an oversized one is reduced by [`fit_to_max_side`] (the
/// safety net for a file whose embedded JPEG exceeds `max_texture_side`).
fn texture_pixels(pixels: &Arc<egui::ColorImage>, max_side: usize) -> Arc<egui::ColorImage> {
    if pixels.size[0] <= max_side && pixels.size[1] <= max_side { Arc::clone(pixels) } else { Arc::new(fit_to_max_side(pixels, max_side)) }
}

/// The largest copy of `pixels` whose sides respect `max_side`: ONE stride chosen from the
/// two axes applies to both, so the aspect survives; never upscaled; empty images pass
/// through untouched. Sampled pixels keep their own colour (nearest-neighbour by stride).
fn fit_to_max_side(pixels: &egui::ColorImage, max_side: usize) -> egui::ColorImage {
    let [width, height] = pixels.size;
    if (width <= max_side && height <= max_side) || width == 0 || height == 0 {
        return egui::ColorImage { size: [width, height], source_size: pixels.source_size, pixels: pixels.pixels.clone() };
    }
    let step = width.div_ceil(max_side).max(height.div_ceil(max_side));
    let new_width = width.div_ceil(step);
    let new_height = height.div_ceil(step);
    // The stride grid only ever shrinks, so the sampled copy is made of source pixels and
    // carries the original's full extent as its source size.
    let mut sampled = Vec::with_capacity(new_width * new_height);
    for y in (0..new_height).map(|row| row * step) {
        for x in (0..new_width).map(|column| column * step) {
            if let Some(color) = pixels.pixels.get(y * width + x) {
                sampled.push(*color);
            }
        }
    }
    egui::ColorImage { size: [new_width, new_height], source_size: pixels.source_size, pixels: sampled }
}

/// Stars the way v1 drew them under a strip frame; unrated reads as a dot, not an empty line.
/// ASCII on purpose: egui's bundled fonts carry no U+2605, and the missing-glyph panic must
/// never be one frame away. v1's vector stars come back with the theme assets leg.
/// A cell's short rating mark in the current mode: stars (or "keep") as Finish will read them,
/// and the reject flag, which is the other thing a cull must see at a glance.
fn mark_label(rating: &Rating, settings: &GeneralSettings) -> String {
    let rating = display_rating_at(rating, settings.rating_mode, settings.keep_stars);
    let main = match settings.rating_mode {
        RatingMode::KeepNotKeep if rating.keep => String::from("keep"),
        RatingMode::KeepNotKeep => String::from("·"),
        RatingMode::Stars if rating.stars == 0 => String::from("·"),
        RatingMode::Stars => "*".repeat(usize::from(rating.stars)),
    };
    if rating.flag == Flag::Reject { format!("{main}  rejected") } else { main }
}

fn file_name_of(rel_path: &str) -> String {
    rel_path.rsplit('/').next().unwrap_or(rel_path).to_string()
}

/// Maps a normalized point in the stored (sensor) frame into display orientation, using the same
/// transform as `firstcut_decode::apply_orientation` (EXIF 1..=8).
fn map_orientation(u: f32, v: f32, orientation: u8) -> (f32, f32) {
    match orientation {
        2 => (1.0 - u, v),
        3 => (1.0 - u, 1.0 - v),
        4 => (u, 1.0 - v),
        5 => (v, u),
        6 => (1.0 - v, u),
        7 => (1.0 - v, 1.0 - u),
        8 => (v, 1.0 - u),
        _ => (u, v),
    }
}

/// Whether an orientation swaps the sensor's axes, so a point's `w`/`h` swap with them.
fn orientation_swaps(orientation: u8) -> bool {
    matches!(orientation, 5..=8)
}

/// Draws the camera's in-focus AF points, mapped through orientation. Points the camera did not
/// report as in focus stay undrawn: the overlay's claim is "here is what it focused on".
fn draw_af_overlay(painter: &egui::Painter, image: egui::Rect, photo: &firstcut_engine::model::PhotoVm) {
    let Some(af) = photo.meta.af.as_ref() else { return };
    let swaps = orientation_swaps(photo.meta.orientation);
    let clipped = painter.with_clip_rect(image);
    for point in af.points.iter().filter(|point| point.in_focus) {
        let (u, v) = map_orientation(point.x, point.y, photo.meta.orientation);
        let (w, h) = if swaps { (point.h, point.w) } else { (point.w, point.h) };
        let center = pos2(image.left() + u * image.width(), image.top() + v * image.height());
        let box_rect = egui::Rect::from_center_size(center, vec2((w * image.width()).max(6.0), (h * image.height()).max(6.0)));
        clipped.rect_stroke(box_rect, 1.0, Stroke::new(1.5, ACCENT), egui::StrokeKind::Inside);
    }
}

/// v1's clipping overlay: red where a channel is at the highlight threshold, blue where the
/// frame is crushed to shadow. Sampling is capped so a 6000 px frame cannot cost more than a
/// coarse grid of checks per paint.
fn draw_clipping_overlay(painter: &egui::Painter, image: egui::Rect, pixels: &egui::ColorImage, shadow: f64, highlight: f64) {
    let low = (shadow.clamp(0.0, 1.0) * 255.0).round() as u8;
    let high = (highlight.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [width, height] = [pixels.width(), pixels.height()];
    if width == 0 || height == 0 {
        return;
    }
    let stride = (width.max(height) / 400).max(1);
    let clipped = painter.with_clip_rect(image);
    let cell = vec2((image.width() / width as f32 * stride as f32).max(2.0), (image.height() / height as f32 * stride as f32).max(2.0));
    for y in (0..height).step_by(stride) {
        for x in (0..width).step_by(stride) {
            let Some(pixel) = pixels.pixels.get(y * width + x) else { continue };
            let [r, g, b, _] = pixel.to_array();
            let mark = clip_marks(r, g, b, low, high);
            let color = match mark {
                Some(Clip::Highlight) => Color32::from_rgba_unmultiplied(255, 60, 60, 210),
                Some(Clip::Shadow) => Color32::from_rgba_unmultiplied(70, 130, 255, 210),
                None => continue,
            };
            let at = pos2(image.left() + x as f32 / width as f32 * image.width(), image.top() + y as f32 / height as f32 * image.height());
            clipped.rect_filled(egui::Rect::from_min_size(at, cell), 0.0, color);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clip {
    Highlight,
    Shadow,
}

/// Highlight wins when a channel is at the top; shadow needs all three crushed, so a single
/// black channel in a saturated colour is not called a clipped shadow.
fn clip_marks(r: u8, g: u8, b: u8, low: u8, high: u8) -> Option<Clip> {
    if r >= high || g >= high || b >= high {
        Some(Clip::Highlight)
    } else if r <= low && g <= low && b <= low {
        Some(Clip::Shadow)
    } else {
        None
    }
}

/// The zoom that maps one sensor pixel to one physical pixel: the sensor's long edge over the
/// fit view's long edge in physical pixels. `None` before layout or for a zero-sized sensor.
fn native_zoom(sensor_edge: u32, fit_edge_points: f32, points_per_pixel: f32) -> Option<f32> {
    let fit_edge = fit_edge_points * points_per_pixel;
    if sensor_edge == 0 || !fit_edge.is_finite() || fit_edge <= 0.0 {
        return None;
    }
    Some((sensor_edge as f32 / fit_edge).clamp(1.0, 12.0))
}

/// The pan that keeps the image point under `offset` (from the pane's centre) fixed when the
/// zoom changes from `zoom` to `next`. At zoom z the point under `offset` is
/// `(offset - pan) / z`; solving for the new pan is `offset - (offset - pan) * next / z`.
fn zoom_anchor(pan: Vec2, offset: Vec2, zoom: f32, next: f32) -> Vec2 {
    if zoom <= 0.0 {
        return pan;
    }
    offset - (offset - pan) * (next / zoom)
}

/// The largest `[image size]` that fits `[into]`, keeping the aspect.
fn fit_into(into: Vec2, image: Vec2) -> Vec2 {
    if image.x <= 0.0 || image.y <= 0.0 {
        return into;
    }
    let scale = (into.x / image.x).min(into.y / image.y);
    image * scale.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use firstcut_types::ColorLabel;

    #[test]
    fn touching_a_texture_moves_it_to_the_back_without_duplicates() {
        let key = |id: u64| (id, [10, 10]);
        let mut order = VecDeque::from([key(1), key(2), key(3)]);
        touch_texture(&mut order, key(2));
        assert_eq!(order, VecDeque::from([key(1), key(3), key(2)]));
        touch_texture(&mut order, key(4));
        assert_eq!(order, VecDeque::from([key(1), key(3), key(2), key(4)]));
        touch_texture(&mut order, key(1));
        assert_eq!(order, VecDeque::from([key(3), key(2), key(4), key(1)]));
    }

    /// The real-photo crash the M1 showcase run caught: a 6000×4000 preview went to
    /// `load_texture` raw and egui's max-texture-side assert killed the frame.
    #[test]
    fn a_six_thousand_pixel_preview_fits_the_texture_limit() {
        let width = 6000;
        let height = 4000;
        let mut image = egui::ColorImage::new([width, height], vec![egui::Color32::BLACK; width * height]);
        // A sentinel in a sampled position (both coordinates are multiples of the stride 3)
        // and one on the far edge, to prove the stride grid still reaches it.
        image.pixels[0] = egui::Color32::from_rgba_unmultiplied(11, 0, 0, 255);
        image.pixels[3999 * width + 5997] = egui::Color32::from_rgba_unmultiplied(200, 0, 0, 255);

        let fitted = fit_to_max_side(&image, 2048);

        assert!(fitted.size[0] <= 2048 && fitted.size[1] <= 2048, "{:?}", fitted.size);
        // The single uniform stride keeps the 3:2 aspect: 2000×1334.
        assert_eq!(fitted.size, [2000, 1334]);
        assert_eq!(fitted.pixels[0].r(), 11, "the origin pixel is sampled");
        assert_eq!(fitted.pixels[1333 * 2000 + 1999].r(), 200, "the far edge is sampled");
    }

    #[test]
    fn small_images_are_never_upscaled_and_empty_ones_pass_through() {
        let small = egui::ColorImage::new([100, 60], vec![egui::Color32::from_rgba_unmultiplied(7, 0, 0, 255); 100 * 60]);
        let copy = fit_to_max_side(&small, 2048);
        assert_eq!(copy.size, [100, 60]);
        assert_eq!(copy.pixels[1234].r(), 7, "the copy keeps the original pixels");

        let exactly_at_limit = egui::ColorImage::new([2048, 2048], vec![egui::Color32::BLACK; 2048 * 2048]);
        assert_eq!(fit_to_max_side(&exactly_at_limit, 2048).size, [2048, 2048]);

        let empty = egui::ColorImage { size: [0, 0], source_size: Vec2::ZERO, pixels: Vec::new() };
        assert_eq!(fit_to_max_side(&empty, 2048).size, [0, 0]);
    }

    #[test]
    fn the_hud_counts_from_one_and_words_the_active_mode() {
        assert_eq!(progress_line(0, 3, 0, 12), "Batch 1 / 3 · photo 1 / 12");
        assert_eq!(progress_line(0, 0, 0, 0), "no batch", "Welcome has no batch to name");

        let rated = Rating { stars: 4, flag: Flag::Pick, label: Some(ColorLabel::Red), ..Rating::default() };
        let stars = GeneralSettings::default();
        let keep = GeneralSettings { rating_mode: RatingMode::KeepNotKeep, ..GeneralSettings::default() };
        assert_eq!(rating_summary(&rated, &stars), "4 stars · pick · Red");
        assert_eq!(rating_summary(&Rating::default(), &stars), "unrated");
        assert_eq!(rating_summary(&Rating { keep: true, ..Rating::default() }, &keep), "keep");
        assert_eq!(rating_summary(&Rating::default(), &keep), "not keep");
        // Finish keeps a photo at the keep threshold in Keep mode; the panel must say so.
        assert_eq!(rating_summary(&Rating::stars(5), &keep), "keep");
        // A keep made in Keep mode reads as one star in Stars mode, not as unrated.
        assert_eq!(rating_summary(&Rating { keep: true, ..Rating::default() }, &stars), "1 star");
    }

    #[test]
    fn a_cell_mark_shows_what_finish_will_do() {
        let stars = GeneralSettings::default();
        let keep = GeneralSettings { rating_mode: RatingMode::KeepNotKeep, ..GeneralSettings::default() };
        assert_eq!(mark_label(&Rating::stars(3), &stars), "***");
        assert_eq!(mark_label(&Rating::default(), &stars), "·");
        assert_eq!(mark_label(&Rating::stars(5), &keep), "keep");
        assert_eq!(mark_label(&Rating::stars(2), &keep), "·");
        assert_eq!(mark_label(&Rating { flag: Flag::Reject, ..Rating::default() }, &stars), "·  rejected");
    }

    #[test]
    fn the_capture_time_reads_as_the_camera_clock() {
        // 2026-08-27 19:54:00.37 local, written at UTC+02:00.
        let local = 1_787_860_440_370i64;
        assert_eq!(capture_time_label(local - 120 * 60_000, 120, 10), "2026-08-27 19:54:00.37");
        assert_eq!(capture_time_label(local - 370, 0, 1000), "2026-08-27 19:54:00");
    }

    #[test]
    fn the_tier_line_shows_rejected_only_when_something_was_rejected() {
        let mut counts = HashMap::new();
        counts.insert(Tier::Keep, 2);
        counts.insert(Tier::Unrated, 5);
        assert_eq!(tier_line(&counts), "keep 2 · good 0 · maybe 0 · unrated 5");
        counts.insert(Tier::Rejected, 1);
        assert_eq!(tier_line(&counts), "keep 2 · good 0 · maybe 0 · unrated 5 · rejected 1");
    }

    #[test]
    fn af_points_follow_the_exif_orientation() {
        assert_eq!(map_orientation(0.25, 0.1, 1), (0.25, 0.1));
        assert_eq!(map_orientation(0.25, 0.1, 3), (0.75, 0.9));
        assert_eq!(map_orientation(0.25, 0.1, 6), (0.9, 0.25));
        assert_eq!(map_orientation(0.25, 0.1, 8), (0.1, 0.75));
        assert!(orientation_swaps(5) && orientation_swaps(8));
        assert!(!orientation_swaps(1) && !orientation_swaps(4));
    }

    #[test]
    fn clipping_marks_follow_the_thresholds() {
        assert_eq!(clip_marks(255, 0, 0, 5, 250), Some(Clip::Highlight));
        assert_eq!(clip_marks(0, 0, 0, 5, 250), Some(Clip::Shadow));
        assert_eq!(clip_marks(128, 128, 128, 5, 250), None);
        assert_eq!(clip_marks(250, 10, 10, 5, 250), Some(Clip::Highlight), "the highlight threshold is inclusive");
        assert_eq!(clip_marks(5, 6, 5, 5, 250), None, "one channel above the shadow threshold is not crushed");
    }

    #[test]
    fn a_click_zoom_maps_one_sensor_pixel_to_one_physical_pixel() {
        assert_eq!(native_zoom(6000, 800.0, 2.0), Some(3.75));
        assert_eq!(native_zoom(1000, 800.0, 2.0), Some(1.0), "a small frame is never enlarged by the click");
        assert_eq!(native_zoom(6000, 0.0, 2.0), None, "no layout yet");
        assert_eq!(native_zoom(0, 800.0, 2.0), None, "a nameless frame");
    }

    #[test]
    fn zoom_anchoring_keeps_the_point_under_the_cursor() {
        let pan = vec2(12.0, -8.0);
        let offset = vec2(100.0, -50.0);
        let anchored = zoom_anchor(pan, offset, 1.0, 2.0);
        let before = (offset - pan) / 1.0;
        let after = (offset - anchored) / 2.0;
        assert!((before - after).length() < 1e-4, "{before:?} vs {after:?}");
    }

    #[test]
    fn a_frame_that_fits_the_texture_limit_is_shared_not_copied() {
        let pixels = Arc::new(egui::ColorImage::new([100, 60], vec![egui::Color32::BLACK; 100 * 60]));
        let uploaded = texture_pixels(&pixels, 2048);
        assert!(Arc::ptr_eq(&pixels, &uploaded), "the decoder's Arc is the texture's pixels");

        let oversized = Arc::new(egui::ColorImage::new([4096, 64], vec![egui::Color32::BLACK; 4096 * 64]));
        let reduced = texture_pixels(&oversized, 2048);
        assert!(!Arc::ptr_eq(&oversized, &reduced), "an oversized frame is reduced");
        assert!(reduced.size[0] <= 2048 && reduced.size[1] <= 2048, "{:?}", reduced.size);
    }

    #[test]
    fn a_two_pixel_wide_strip_is_bounded_on_its_long_side() {
        let tall = egui::ColorImage::new([2, 4096], vec![egui::Color32::BLACK; 2 * 4096]);
        let fitted = fit_to_max_side(&tall, 2048);
        assert!(fitted.size[0] <= 2048 && fitted.size[1] <= 2048);
        assert_eq!(fitted.size, [1, 2048]);
    }

    /// The regression behind the blank filmstrip cell: the strip uploads a photo's thumbnail and
    /// the loupe uploads the same photo's display bitmap in the same frame. Keyed on the photo
    /// alone, the second upload replaced the first and the cell painted a freed texture.
    #[test]
    fn one_photo_at_two_sizes_keeps_two_textures() {
        let ctx = egui::Context::default();
        let mut textures: HashMap<TextureKey, TextureHandle> = HashMap::new();
        let thumb = Arc::new(egui::ColorImage::new([100, 60], vec![egui::Color32::BLACK; 100 * 60]));
        let display = Arc::new(egui::ColorImage::new([1000, 600], vec![egui::Color32::WHITE; 1000 * 600]));

        let thumb_id = load_texture(&mut textures, &ctx, 7, &thumb).id();
        let display_id = load_texture(&mut textures, &ctx, 7, &display).id();
        assert_eq!(textures.len(), 2, "one photo, two sizes, two textures");
        assert_ne!(thumb_id, display_id, "the loupe's upload must not take the strip's texture away");

        // The same size again is a cache hit, not a third upload.
        assert_eq!(load_texture(&mut textures, &ctx, 7, &thumb).id(), thumb_id);
        assert_eq!(textures.len(), 2);
    }
}
