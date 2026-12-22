//! The batches of the shoot: the overview, one frame for each batch, and Go to Batch.

use egui::{Align2, Key, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use firstcut_engine::model::Model;
use firstcut_engine::registry::dispatch;
use firstcut_types::{BatchingMode, PhotoId, RatingMode};
use serde_json::json;

use crate::FrameImages;
use crate::cull::{CullScreen, ScreenView, place_in_shoot};
use crate::inspector::clock_time;
use crate::theme::{self, Emphasis};

const GAP: f32 = 16.0;
/// The wanted width of a cover. The thumbnail is 256 pixels, so it stays sharp enough here.
const COVER: f32 = 168.0;
/// Two lines below the cover: the batch and its time, then its photos.
const CAPTION: f32 = 38.0;

/// The positions in the shoot of the batches the user can see, in order. Finish can move every
/// photo of a batch away; such a batch has no number, except while it is the current one.
pub(crate) fn shown_batches(model: &Model) -> Vec<usize> {
    let current = model.current_batch_index();
    let has_photo = |index: usize, ids: &[PhotoId]| index == current || ids.iter().any(|id| model.photo(*id).is_some());
    model.batches().iter().enumerate().filter(|(index, batch)| has_photo(*index, &batch.photo_ids)).map(|(index, _)| index).collect()
}

/// The overview's own state. Its selection moves without entering a batch: entering marks the
/// batch as seen, and a look at the list must not do that.
pub(crate) struct Overview {
    /// A place in [`shown_batches`], not a position in the shoot.
    pub(crate) selected: usize,
    followed: Option<usize>,
    /// The view to go back to when a batch is chosen.
    back: ScreenView,
    /// The covers on screen, so the app can decode them first.
    pub(crate) covers: Vec<PhotoId>,
}

impl Default for Overview {
    fn default() -> Self {
        Self { selected: 0, followed: None, back: ScreenView::Loupe, covers: Vec::new() }
    }
}

/// Go to Batch…: the number as typed.
#[derive(Default)]
pub(crate) struct GoToBatch {
    pub(crate) visible: bool,
    focused: bool,
    text: String,
}

impl GoToBatch {
    pub(crate) fn open(&mut self) {
        *self = Self { visible: true, ..Self::default() };
    }

    /// Shows the dialog. Returns the place in [`shown_batches`] the user asked for.
    pub(crate) fn show(&mut self, ctx: &egui::Context, model: &Model) -> Option<usize> {
        if !self.visible {
            return None;
        }
        let (current, count) = place_in_shoot(model);
        let typed = self.text.trim();
        let wanted = typed.parse::<usize>().ok().filter(|number| (1..=count).contains(number));
        let wrong = !typed.is_empty() && wanted.is_none();
        let (go, cancel) = theme::dialog(ctx, "go-to-batch", 320.0, "Go to batch", |ui| {
            let edit = theme::text_field(ui, "Batch number", &mut self.text, &current.to_string(), 96.0);
            if !self.focused {
                edit.request_focus();
                self.focused = true;
            }
            let entered = edit.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            let range = format!("Type a number from 1 to {}.", theme::number(count));
            ui.label(if wrong { theme::note(range, theme::RED) } else { theme::secondary(range) });
            theme::dialog_buttons(ui, |row| {
                let go = theme::button(row, "Go", Emphasis::Default, wanted.is_some()).clicked();
                let cancel = theme::button(row, "Cancel", Emphasis::Plain, true).clicked();
                if entered && wanted.is_none() {
                    edit.request_focus();
                }
                (go || entered || theme::return_pressed(ctx), cancel)
            })
        });
        if cancel {
            self.visible = false;
        }
        let number = wanted.filter(|_| go)?;
        self.visible = false;
        number.checked_sub(1)
    }
}

impl CullScreen {
    /// The covers on screen in the overview. The app asks for their thumbnails.
    pub fn cover_ids(&self) -> &[PhotoId] {
        &self.overview.covers
    }

    pub(crate) fn toggle_overview(&mut self, model: &Model) {
        if self.view == ScreenView::Batches {
            self.set_view(self.overview.back);
            return;
        }
        let back = if self.view == ScreenView::Grid { ScreenView::Grid } else { ScreenView::Loupe };
        self.overview = Overview { selected: place_in_shoot(model).0.saturating_sub(1), back, ..Overview::default() };
        self.set_view(ScreenView::Batches);
    }

    /// The overview's meaning of a command, or false when the command keeps its own. The photo
    /// keys must not change a photo that is not on screen.
    pub(crate) fn overview_command(&mut self, model: &Model, command: &str) -> bool {
        let last = shown_batches(model).len().saturating_sub(1);
        match command {
            "photo.next" | "batch.next" => self.overview.selected = (self.overview.selected + 1).min(last),
            "photo.previous" | "batch.previous" => self.overview.selected = self.overview.selected.saturating_sub(1),
            _ => return is_about_one_photo(command),
        }
        true
    }

    /// Opens the batch at a place in [`shown_batches`].
    pub(crate) fn enter_batch(&mut self, model: &mut Model, place: usize) {
        let Some(index) = shown_batches(model).get(place).copied() else { return };
        let _ = dispatch(model, "batch.goto", &json!({ "index": index }));
        if self.view == ScreenView::Batches {
            self.set_view(self.overview.back);
        }
    }

    pub(crate) fn batches(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        let shown = shown_batches(model);
        let count = shown.len();
        let plays = model.settings().batching_mode == BatchingMode::Plays;
        let open = !self.dialog_open(model) && !egui::Popup::is_any_open(ui.ctx());
        let mut chosen = None;
        let mut covers = Vec::new();
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
            let area = panel.max_rect();
            self.photo_area = Some(area);
            // The captions of a cut row must not run into the status line.
            let edge = Rect::from_min_max(pos2(area.left(), area.bottom() - 1.0), area.max);
            panel.painter().rect_filled(edge, 0.0, theme::LINE);
            let area = area.with_max_y(edge.top());
            panel.set_clip_rect(area.intersect(panel.clip_rect()));
            let inner = area.width() - GAP * 2.0;
            let columns = (((inner + GAP) / (COVER + GAP)).floor() as usize).max(1);
            let width = ((inner - GAP * (columns - 1) as f32) / columns as f32).max(40.0);
            let height = (width / 1.5).round();
            let pitch = height + CAPTION + GAP;

            if open {
                let step = |key| panel.input(|input| input.key_pressed(key) && input.modifiers.is_none());
                if step(Key::ArrowDown) {
                    self.overview.selected += columns;
                }
                if step(Key::ArrowUp) {
                    self.overview.selected = self.overview.selected.checked_sub(columns).unwrap_or(self.overview.selected);
                }
                if theme::return_pressed(panel.ctx()) {
                    chosen = Some(self.overview.selected.min(count.saturating_sub(1)));
                }
            }
            self.overview.selected = self.overview.selected.min(count.saturating_sub(1));
            let selected = self.overview.selected;

            let total = GAP * 2.0 + pitch * count.div_ceil(columns) as f32 - GAP;
            let mut scroll = egui::ScrollArea::vertical().id_salt("batches").auto_shrink([false, false]);
            if self.overview.followed != Some(selected) {
                self.overview.followed = Some(selected);
                let middle = GAP + pitch * ((selected / columns) as f32 + 0.5);
                scroll = scroll.vertical_scroll_offset((middle - area.height() / 2.0).clamp(0.0, (total - area.height()).max(0.0)));
            }
            scroll.show_viewport(panel, |sheet, viewport| {
                sheet.set_min_size(vec2(sheet.available_width(), total));
                let origin = sheet.min_rect().min;
                let first = ((viewport.min.y - GAP) / pitch).floor().max(0.0) as usize;
                let last = ((viewport.max.y - GAP) / pitch).ceil().max(0.0) as usize;
                for index in (first * columns)..(last * columns).min(count) {
                    let at = vec2((index % columns) as f32 * (width + GAP) + GAP, (index / columns) as f32 * pitch + GAP);
                    let place = Rect::from_min_size(origin + at, vec2(width, height));
                    let Some(cell) = shown.get(index).and_then(|batch| BatchCell::of(model, *batch, index + 1, plays)) else { continue };
                    covers.extend(cell.cover);
                    if self.batch_cell(sheet, &cell, place, images, index == selected).clicked() {
                        chosen = Some(index);
                    }
                }
            });
        });
        self.overview.covers = covers;
        if let Some(index) = chosen {
            self.enter_batch(model, index);
        }
    }

    fn batch_cell(&mut self, sheet: &mut Ui, cell: &BatchCell, place: Rect, images: &FrameImages<'_>, selected: bool) -> egui::Response {
        let hit = Rect::from_min_max(place.min, place.max + vec2(0.0, CAPTION));
        let response = sheet.interact(hit, sheet.scope_id().with(("batch", cell.number)), Sense::click());
        if selected {
            sheet.painter().rect_filled(hit.expand(6.0), 6.0, theme::PLATE);
        } else if response.hovered() {
            sheet.painter().rect_filled(hit.expand(6.0), 6.0, theme::CONTROL);
        }
        match cell.cover {
            Some(id) => self.cover(sheet, id, place, images),
            None => {
                sheet.painter().rect_filled(place, 0.0, theme::SLOT);
            }
        }
        let quiet = theme::ink_on(self.background, false);
        let (strong, quiet) = if selected || response.hovered() { (theme::TEXT, theme::TEXT) } else { (theme::ink_on(self.background, true), quiet) };
        let small = theme::regular(theme::SMALL);
        let line = |row: f32| place.bottom() + 14.0 + row * 17.0;
        let painter = sheet.painter().with_clip_rect(hit.expand(2.0));
        painter.text(pos2(place.left(), line(0.0)), Align2::LEFT_CENTER, format!("Batch {}", cell.number), theme::semibold(theme::SMALL), strong);
        if let Some(time) = &cell.time {
            painter.text(pos2(place.right(), line(0.0)), Align2::RIGHT_CENTER, time, small.clone(), quiet);
        }
        painter.text(pos2(place.left(), line(1.0)), Align2::LEFT_CENTER, &cell.photos, small.clone(), quiet);
        if cell.seen {
            painter.text(pos2(place.right(), line(1.0)), Align2::RIGHT_CENTER, "Opened", small.clone(), quiet);
        }
        let state = if cell.seen { "opened" } else { "not opened" };
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, format!("Batch {}, {}, {state}", cell.number, cell.photos)));
        response
    }
}

/// The commands that act on, or show more of, the photo under the cursor.
fn is_about_one_photo(command: &str) -> bool {
    ["rate.", "flag.", "keep.", "label.", "zoom.toggle", "overlay.", "panel.info", "batch.reject", "edit."]
        .iter()
        .any(|start| command.starts_with(start))
}

/// One batch as the overview shows it.
struct BatchCell {
    number: usize,
    /// Its first photo that is still in the folder.
    cover: Option<PhotoId>,
    /// When the play started, by the camera's clock. Bursts have too many to be of use.
    time: Option<String>,
    photos: String,
    seen: bool,
}

impl BatchCell {
    fn of(model: &Model, index: usize, number: usize, plays: bool) -> Option<Self> {
        let batch = model.batches().get(index)?;
        let mut present = batch.photo_ids.iter().filter_map(|id| model.photo(*id));
        let first = present.next();
        let count = first.map_or(0, |_| 1 + present.count());
        let rated = model.rated_in_batch(index);
        let photos = theme::plural(count, "photo");
        // The same words as the shoot counts.
        let word = if model.settings().rating_mode == RatingMode::Stars { "rated" } else { "marked" };
        Some(Self {
            number,
            cover: first.map(|photo| photo.meta.id),
            time: first
                .and_then(|photo| photo.meta.capture_time.as_ref())
                .filter(|_| plays)
                .map(|time| clock_time(time.unix_ms, time.offset_minutes.unwrap_or(0))),
            photos: if rated == 0 { photos } else { format!("{photos}, {} {word}", theme::number(rated)) },
            seen: batch.visited,
        })
    }
}
