//! The surfaces that show photographs: the loupe, the filmstrip, the grid and Compare, the
//! overlays on top of a photo, and the texture cache under all of them.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Rect, Response, Role, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, WidgetInfo, pos2, vec2};
use firstcut_engine::model::{Model, Phase, PhotoVm};
use firstcut_engine::registry::dispatch;
use firstcut_types::{Flag, PhotoId, display_rating_at};
use serde_json::json;

use crate::FrameImages;
use crate::cull::{CullScreen, ScreenView};
use crate::marks::{self, Mark, marks, ring};
use crate::theme;

/// A GPU texture is identified by the photo **and its pixel size**. The strip's thumbnail and the
/// loupe's display bitmap of one photo are different images; keying the cache on the photo alone
/// let the second upload free the first, so the strip's cell for the current photo painted a
/// texture that no longer existed (a blank cell). The size in the key also rebuilds the texture
/// when a zoomed re-decode changes the pixels.
pub(crate) type TextureKey = (u64, [usize; 2]);

/// GPU textures are the other half of the display budget: a 4K fit is ~28 MB and a 6K 4-up is
/// ~275 MB. The pipeline evicts its CPU frames, but a texture cache that kept every photo ever
/// shown would still grow without bound on a long hold; this cap keeps the recently painted ones.
const TEXTURE_BUDGET: usize = 768 * 1024 * 1024;

pub(crate) const STRIP_HEIGHT: f32 = 108.0;
const STRIP_IMAGE: f32 = 72.0;
const STRIP_GAP: f32 = 8.0;
/// Two batches are this far apart, with a thin line in the middle.
const STRIP_BATCH_GAP: f32 = 24.0;
const PLATE_MARGIN: f32 = 4.0;
/// About the longest edge of the clipping mask, in marks.
const CLIP_MASK_EDGE: f32 = 2048.0;

const GRID_GAP: f32 = 16.0;
/// The row under a grid frame: the name on the left, the marks on the right.
const GRID_CAPTION: f32 = 30.0;
/// The grid asks for the sharper preview in cells wider than this; the thumbnail is 256 pixels.
const GRID_THUMB_POINTS: f32 = 150.0;

/// A rejected frame in the strip and the grid: dark enough to skip, light enough to read.
const REJECTED_TINT: Color32 = Color32::from_gray(96);

const WHOLE: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(1.0, 1.0) };

/// How long the loupe waits before it says that sharper pixels are on their way. A held arrow
/// key passes a photo every 33 ms, and a note that flickers is worse than none.
const LOADING_NOTE: Duration = Duration::from_millis(250);

/// The textures on the GPU and the order they were last painted in; the front is the oldest.
#[derive(Default)]
pub(crate) struct Textures {
    map: HashMap<TextureKey, TextureHandle>,
    order: VecDeque<TextureKey>,
    /// The [`Model::shoot_revision`] these belong to.
    shoot: u64,
    /// The clipping mask of the photo in the loupe, made again only when what it shows changes.
    clipping: Option<(ClipKey, TextureHandle)>,
}

/// The photo, its decoded pixels (address and size), the two thresholds and the stride.
type ClipKey = (u64, usize, [usize; 2], [u8; 2], usize);

impl Textures {
    /// The texture for these pixels, uploaded once and marked as painted now.
    fn paint(&mut self, ctx: &egui::Context, id: u64, pixels: &Arc<egui::ColorImage>) -> egui::TextureId {
        touch_texture(&mut self.order, (id, pixels.size));
        load_texture(&mut self.map, ctx, id, pixels).id()
    }

    /// A photo id is a hash of the file name, so another shoot can use the same ids for other
    /// pictures: nothing survives a change of shoot.
    fn enter_shoot(&mut self, revision: u64) {
        if self.shoot != revision {
            self.shoot = revision;
            self.map.clear();
            self.order.clear();
            self.clipping = None;
        }
    }

    /// Draws the clipping marks of `pixels` over the frame at `image`.
    fn paint_clipping(&mut self, painter: &egui::Painter, image: Rect, (id, pixels): (u64, &Arc<egui::ColorImage>), shadow: f64, highlight: f64) {
        let byte = |threshold: f64| (threshold.clamp(0.0, 1.0) * 255.0).round() as u8;
        let (low, high) = (byte(shadow), byte(highlight));
        let [width, height] = pixels.size;
        if width == 0 || height == 0 {
            return;
        }
        let stride = clip_stride(width.max(height), image.width().max(image.height()) * painter.ctx().pixels_per_point());
        let key: ClipKey = (id, Arc::as_ptr(pixels) as usize, pixels.size, [low, high], stride);
        if self.clipping.as_ref().is_none_or(|(made, _)| *made != key) {
            let mask = clip_mask(pixels, low, high, stride);
            self.clipping = Some((key, painter.ctx().load_texture("clipping", mask, egui::TextureOptions::NEAREST)));
        }
        let Some((_, texture)) = &self.clipping else { return };
        // The last mark of a row can reach past the photo's edge by part of a stride.
        let [columns, rows] = texture.size();
        let end = pos2(width as f32 / (columns * stride) as f32, height as f32 / (rows * stride) as f32);
        painter.image(texture.id(), image, Rect::from_min_max(pos2(0.0, 0.0), end), Color32::WHITE);
    }

    /// Photos that left the shoot no longer need their GPU memory; a rescan can drop hundreds.
    pub(crate) fn forget_missing(&mut self, model: &Model) {
        self.enter_shoot(model.shoot_revision());
        let map = &mut self.map;
        map.retain(|(id, _), _| model.photo(PhotoId(*id)).is_some());
        self.order.retain(|key| map.contains_key(key));
    }

    /// Drops the least-recently painted textures until the cache is back under its budget. What
    /// this frame painted sits at the back of the order and survives.
    pub(crate) fn trim(&mut self) {
        let bytes = |key: TextureKey| key.1[0].saturating_mul(key.1[1]).saturating_mul(4);
        let mut total: usize = self.map.keys().copied().map(bytes).sum();
        while total > TEXTURE_BUDGET {
            let Some(key) = self.order.pop_front() else { break };
            if self.map.remove(&key).is_some() {
                total = total.saturating_sub(bytes(key));
            }
        }
    }
}

/// One frame of the strip, the grid or Compare: a plain copy the paint pass reads without
/// touching the model.
struct Cell {
    id: PhotoId,
    /// The photo's position inside its own batch, what `photo.select` takes.
    photo_index: usize,
    file_name: String,
    marks: Vec<Mark>,
    ring: Option<Color32>,
    rejected: bool,
}

impl Cell {
    fn of(model: &Model, photo: &PhotoVm, photo_index: usize) -> Self {
        let settings = model.settings();
        let shown = display_rating_at(&photo.rating, settings.rating_mode, settings.keep_stars);
        Self {
            id: photo.meta.id,
            photo_index,
            file_name: file_name_of(&photo.meta.rel_path),
            marks: marks(&photo.rating, settings),
            ring: ring(&photo.rating, settings),
            rejected: shown.flag == Flag::Reject,
        }
    }

    fn tint(&self) -> Color32 {
        if self.rejected { REJECTED_TINT } else { Color32::WHITE }
    }
}

/// Moves the cursor to a photo that may live in another batch, in one registry step, so the
/// batches between are not marked visited.
pub(crate) fn select_photo(model: &mut Model, batch_index: usize, photo_index: usize) {
    let _ = dispatch(model, "photo.select", &json!({ "batch": batch_index, "index": photo_index }));
}

/// Width over height as the photo is shown. A file without a size is taken as 3:2.
fn aspect_of(photo: &PhotoVm) -> f32 {
    let (width, height) = (photo.meta.width as f32, photo.meta.height as f32);
    if width <= 0.0 || height <= 0.0 {
        return 1.5;
    }
    if orientation_swaps(photo.meta.orientation) { height / width } else { width / height }
}

/// An empty frame that stays empty says so.
fn failed_mark(painter: &egui::Painter, id: PhotoId, place: Rect, images: &FrameImages<'_>) {
    if images.failures.contains_key(&id.0) {
        theme::paint_icon(painter, place.center(), theme::icon::WARNING, 16.0, theme::SECONDARY);
    }
}

/// The decoder's reason without the path in front of it: the line below the photo names the file.
fn failure_reason(message: &str, file_name: &str) -> String {
    let reason = message.rsplit_once(&format!("{file_name}: ")).map_or(message, |(_, reason)| reason);
    if reason == "has no embedded JPEG to display" {
        return "The file has no preview that Firstcut can show. It can be damaged or incomplete.".to_string();
    }
    match reason.strip_prefix("has ") {
        Some(rest) => theme::sentence(&format!("the file has {rest}")),
        None => theme::sentence(reason),
    }
}

impl CullScreen {
    // ---- filmstrip ------------------------------------------------------------------------

    pub(crate) fn filmstrip(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        // Every frame's place comes from the file headers alone. Only the frames inside the
        // scroll viewport are built and drawn, so a 920-photo shoot costs what the dozen visible
        // frames cost, and the strip can follow the cursor.
        struct Slot {
            batch_index: usize,
            photo_index: usize,
            id: PhotoId,
            left: f32,
            width: f32,
        }
        let current_id = model.current_photo_id();
        let mut slots: Vec<Slot> = Vec::with_capacity(model.photos().len());
        let mut lines: Vec<f32> = Vec::new();
        let mut x = 16.0f32;
        let mut current_at = None;
        for (batch_index, batch) in model.batches().iter().enumerate() {
            // A batch keeps the ids of photos that left the folder; only the ones here get a place.
            let present = || batch.photo_ids.iter().enumerate().filter_map(|(index, id)| model.photo(*id).map(|photo| (index, id, photo)));
            if !slots.is_empty() && present().next().is_some() {
                x += STRIP_BATCH_GAP - STRIP_GAP;
                lines.push(x - STRIP_BATCH_GAP / 2.0);
            }
            for (photo_index, id, photo) in present() {
                let width = (STRIP_IMAGE * aspect_of(photo)).clamp(40.0, 176.0);
                if Some(*id) == current_id {
                    current_at = Some(x + width / 2.0);
                }
                slots.push(Slot { batch_index, photo_index, id: *id, left: x, width });
                x += width + STRIP_GAP;
            }
        }
        let total = x - STRIP_GAP + 16.0;
        // The strip follows the cursor when it moves, and only then: between moves the user may
        // scroll it by hand to look elsewhere.
        // A new window width, or photos that come and go, move the middle, so it follows again.
        let current = current_id.map(|id| (id.0, ui.available_width() as u32, total as u32));
        // egui checks an offset against the length and the width of the frame before. A place past
        // that old end must not spring back, so the frame after sets it again, without the spring.
        let moved = current != self.strip_followed;
        let follow = moved || self.strip_settles;
        self.strip_settles = moved;
        self.strip_followed = current;
        if moved {
            ui.ctx().request_repaint();
        }

        let mut clicked: Option<(usize, usize)> = None;
        let frame = egui::Frame::new().fill(theme::FIELD);
        egui::Panel::bottom("filmstrip").exact_size(STRIP_HEIGHT).resizable(false).show_separator_line(false).frame(frame).show(ui, |strip| {
            let width = strip.available_width();
            let mut area = egui::ScrollArea::horizontal().auto_shrink([false, false]);
            if follow && let Some(at) = current_at {
                strip.spacing_mut().scroll.kinetic.rubber_band = false;
                area = area.horizontal_scroll_offset((at - width / 2.0).clamp(0.0, (total - width).max(0.0)));
            }
            area.show_viewport(strip, |row, viewport| {
                row.set_min_size(vec2(total, row.available_height()));
                let origin = row.min_rect().min;
                for line in lines.iter().filter(|line| viewport.x_range().contains(**line)) {
                    let y = origin.y + PLATE_MARGIN + 4.0;
                    row.painter().vline(origin.x + line, y..=y + STRIP_IMAGE, Stroke::new(1.0, theme::LINE));
                }
                let first = slots.partition_point(|slot| slot.left + slot.width + PLATE_MARGIN < viewport.min.x);
                for slot in slots.iter().skip(first).take_while(|slot| slot.left - PLATE_MARGIN <= viewport.max.x) {
                    let Some(photo) = model.photo(slot.id) else { continue };
                    let cell = Cell::of(model, photo, slot.photo_index);
                    let place = Rect::from_min_size(origin + vec2(slot.left, 8.0), vec2(slot.width, STRIP_IMAGE));
                    if self.strip_cell(row, &cell, place, images, current_id == Some(slot.id)).clicked() {
                        clicked = Some((slot.batch_index, slot.photo_index));
                    }
                }
            });
        });
        // Clicks are answered through the registry only.
        if let Some((batch_index, photo_index)) = clicked {
            select_photo(model, batch_index, photo_index);
        }
    }

    fn strip_cell(&mut self, row: &mut Ui, cell: &Cell, place: Rect, images: &FrameImages<'_>, selected: bool) -> Response {
        let hit = Rect::from_min_max(place.min - Vec2::splat(PLATE_MARGIN), place.max + vec2(PLATE_MARGIN, 24.0));
        let response = row.interact(hit, row.scope_id().with(("strip", cell.id.0)), Sense::click());
        if selected {
            row.painter().rect_filled(place.expand(PLATE_MARGIN), 6.0, theme::PLATE);
        }
        match images.thumbs.get(&cell.id.0) {
            Some(pixels) => {
                let texture = self.textures.paint(row.ctx(), cell.id.0, pixels);
                let image = Rect::from_center_size(place.center(), fit_into(place.size(), pixels.source_size));
                row.painter().image(texture, image, WHOLE, cell.tint());
            }
            None => {
                row.painter().rect_filled(place, 0.0, theme::SLOT);
                failed_mark(row.painter(), cell.id, place, images);
            }
        }
        if let Some(color) = cell.ring {
            row.painter().rect_stroke(place, 0.0, Stroke::new(2.0, color), StrokeKind::Outside);
        }
        if !cell.marks.is_empty() {
            // Five stars and a label must fit under a portrait frame too.
            let wanted: f32 = cell.marks.iter().map(|mark| if let Mark::Stars(count) = mark { f32::from(*count) } else { 1.6 }).sum();
            let size = (place.width() / wanted.max(1.0) - 1.0).clamp(7.0, 11.0);
            marks::paint(row.painter(), pos2(place.center().x, place.bottom() + 14.0), Align2::CENTER_CENTER, &cell.marks, size);
        }
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, format!("filmstrip: {}", cell.file_name)));
        response.on_hover_text(&cell.file_name)
    }

    // ---- grid ------------------------------------------------------------------------------

    /// The current batch as a contact sheet (todo.md §9.6): candidates sit next to each other, and
    /// the batch buttons travel elsewhere. A click moves the cursor; a double-click opens the
    /// photo. A frame has the same size in every batch, so the eye keeps its scale.
    pub(crate) fn grid(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        let batch_index = model.current_batch_index();
        let cells: Vec<Cell> = model
            .current_batch()
            .map(|batch| {
                let photos = batch.photo_ids.iter().enumerate();
                photos.filter_map(|(index, id)| model.photo(*id).map(|photo| Cell::of(model, photo, index))).collect()
            })
            .unwrap_or_default();
        let current_id = model.current_photo_id();
        let follow = self.grid_followed != current_id.map(|id| id.0);
        self.grid_followed = current_id.map(|id| id.0);

        let mut selected: Option<usize> = None;
        let mut opened = false;
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
            let area = panel.max_rect();
            self.photo_area = Some(area);
            let inner = area.width() - GRID_GAP * 2.0;
            let columns = (((inner + GRID_GAP) / (self.grid_size + GRID_GAP)).floor() as usize).max(1);
            let width = ((inner - GRID_GAP * (columns - 1) as f32) / columns as f32).max(40.0);
            let box_height = (width / 1.5).round();
            let pitch = box_height + GRID_CAPTION + 8.0;
            let rows = cells.len().div_ceil(columns);
            let total = GRID_GAP * 2.0 + pitch * rows as f32;
            // More rows below: the bar says so before the pointer is over the grid.
            panel.spacing_mut().scroll.dormant_handle_opacity = 0.5;
            let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
            if follow && let Some(at) = cells.iter().position(|cell| Some(cell.id) == current_id) {
                let middle = GRID_GAP + pitch * ((at / columns) as f32 + 0.5);
                scroll = scroll.vertical_scroll_offset((middle - area.height() / 2.0).clamp(0.0, (total - area.height()).max(0.0)));
            }
            scroll.show_viewport(panel, |sheet, viewport| {
                sheet.set_min_size(vec2(sheet.available_width(), total));
                let origin = sheet.min_rect().min;
                let first = ((viewport.min.y - GRID_GAP) / pitch).floor().max(0.0) as usize;
                let last = ((viewport.max.y - GRID_GAP) / pitch).ceil().max(0.0) as usize;
                let shown = cells.iter().enumerate().skip(first * columns).take(last.saturating_sub(first) * columns);
                for (position, cell) in shown {
                    let at = vec2((position % columns) as f32 * (width + GRID_GAP) + GRID_GAP, (position / columns) as f32 * pitch + GRID_GAP);
                    let place = Rect::from_min_size(origin + at, vec2(width, box_height));
                    let response = self.grid_cell(sheet, cell, place, images, Some(cell.id) == current_id);
                    if response.clicked() || response.double_clicked() {
                        selected = Some(cell.photo_index);
                    }
                    opened |= response.double_clicked();
                }
            });
        });
        if let Some(photo_index) = selected {
            select_photo(model, batch_index, photo_index);
        }
        if opened {
            self.set_view(ScreenView::Loupe);
        }
    }

    fn grid_cell(&mut self, sheet: &mut Ui, cell: &Cell, place: Rect, images: &FrameImages<'_>, selected: bool) -> Response {
        let hit = Rect::from_min_max(place.min, place.max + vec2(0.0, GRID_CAPTION));
        let response = sheet.interact(hit, sheet.scope_id().with(("grid", cell.id.0)), Sense::click());
        let thumb = images.thumbs.get(&cell.id.0);
        let sharp = if place.width() > GRID_THUMB_POINTS { images.previews.get(&cell.id.0) } else { None };
        match sharp.or(thumb) {
            Some(pixels) => {
                let image = Rect::from_center_size(place.center(), fit_into(place.size(), pixels.source_size));
                if selected {
                    sheet.painter().rect_filled(image.expand(6.0), 6.0, theme::PLATE);
                }
                let texture = self.textures.paint(sheet.ctx(), cell.id.0, pixels);
                sheet.painter().image(texture, image, WHOLE, cell.tint());
                if let Some(color) = cell.ring {
                    sheet.painter().rect_stroke(image, 0.0, Stroke::new(2.0, color), StrokeKind::Outside);
                }
            }
            None => {
                if selected {
                    sheet.painter().rect_filled(place.expand(6.0), 6.0, theme::PLATE);
                }
                sheet.painter().rect_filled(place, 0.0, theme::SLOT);
                failed_mark(sheet.painter(), cell.id, place, images);
            }
        }
        let caption = Rect::from_min_max(pos2(place.left(), place.bottom() + 8.0), hit.max);
        self.caption(sheet, cell, caption, selected);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, format!("grid: {}", cell.file_name)));
        response
    }

    /// A photo that stands for its batch, in the overview.
    pub(crate) fn cover(&mut self, sheet: &Ui, id: PhotoId, place: Rect, images: &FrameImages<'_>) {
        match images.thumbs.get(&id.0) {
            Some(pixels) => {
                let image = Rect::from_center_size(place.center(), fit_into(place.size(), pixels.source_size));
                let texture = self.textures.paint(sheet.ctx(), id.0, pixels);
                sheet.painter().image(texture, image, WHOLE, Color32::WHITE);
            }
            None => {
                sheet.painter().rect_filled(place, 0.0, theme::SLOT);
                failed_mark(sheet.painter(), id, place, images);
            }
        }
    }

    /// The name on the left and the marks on the right, on one line.
    fn caption(&self, ui: &Ui, cell: &Cell, area: Rect, selected: bool) {
        let y = area.top() + 10.0;
        let used = marks::paint(ui.painter(), pos2(area.right(), y), Align2::RIGHT_CENTER, &cell.marks, 12.0);
        let text = ui.painter().with_clip_rect(Rect::from_min_max(area.min, pos2(area.right() - used - 6.0, area.max.y + 4.0)));
        let ink = theme::ink_on(self.background, selected);
        text.text(pos2(area.left(), y), Align2::LEFT_CENTER, &cell.file_name, theme::regular(theme::SMALL), ink);
    }

    // ---- compare ---------------------------------------------------------------------------

    /// Compare (todo.md §9.6): two to four frames of the batch side by side with one zoom and one
    /// pan. Two show this photo and the next; three and four start one photo earlier. A click
    /// makes a frame current; a double-click opens it.
    pub(crate) fn compare(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>, count: usize) {
        let batch_index = model.current_batch_index();
        let current_id = model.current_photo_id();
        let batch: Vec<(usize, PhotoId)> = model
            .current_batch()
            .map(|batch| batch.photo_ids.iter().copied().enumerate().filter(|(_, id)| model.photo(*id).is_some()).collect())
            .unwrap_or_default();
        let place = batch.iter().position(|(_, id)| Some(*id) == current_id).unwrap_or(0);
        let start = compare_start(place, batch.len(), count);
        let cells: Vec<Cell> =
            batch.iter().skip(start).take(count).filter_map(|(index, id)| model.photo(*id).map(|photo| Cell::of(model, photo, *index))).collect();
        let sensor_edge = model.current_photo().map_or(0, |photo| photo.meta.width.max(photo.meta.height));
        let mut chosen: Option<usize> = None;
        let mut opened = false;
        let frame = egui::Frame::new().fill(self.background).inner_margin(egui::Margin::symmetric(12, 12));
        egui::CentralPanel::default().frame(frame).show(ui, |panel| {
            let area = panel.max_rect();
            self.photo_area = Some(area);
            let gap = 8.0;
            let panes = cells.len().max(1) as f32;
            let width = ((area.width() - gap * (panes - 1.0)) / panes).max(1.0);
            let caption = 32.0;
            let room = vec2(width, (area.height() - caption).max(1.0));
            self.viewport_pixels = room * panel.ctx().pixels_per_point();
            // One line for every name, straight below the tallest frame at fit.
            let fits: Vec<Vec2> = cells.iter().map(|cell| fit_into(room, vec2(model.photo(cell.id).map_or(1.5, aspect_of), 1.0))).collect();
            let tallest = fits.iter().map(|fit| fit.y).fold(1.0, f32::max);
            let zoomed = self.is_zoomed();
            let height = if zoomed { room.y } else { tallest };
            let top = area.top() + ((room.y - height) / 2.0).max(0.0);
            // At fit the panes are only as wide as the widest photo, so the eye moves a short way
            // from one frame to the next. Zoomed in, they use the whole width.
            let widest = fits.iter().map(|fit| fit.x).fold(160.0, f32::max);
            let width = if zoomed { width } else { widest.min(width) };
            let first_left = area.center().x - (width * panes + gap * (panes - 1.0)) / 2.0;

            let longest = fits.iter().map(|fit| fit.x.max(fit.y)).fold(0.0, f32::max);
            if std::mem::take(&mut self.zoom_to_native)
                && let Some(target) = native_zoom(sensor_edge, longest, panel.ctx().pixels_per_point())
            {
                let fit = cells.iter().zip(&fits).find(|(cell, _)| Some(cell.id) == current_id).map(|(_, fit)| *fit);
                let focus = model.current_photo().and_then(focus_of).zip(fit);
                self.pan = focus.map_or(Vec2::ZERO, |(focus, fit)| pan_to(focus, fit * target, vec2(area.width() / panes, room.y)));
                self.zoom = target;
            }
            for (position, (cell, fit)) in cells.iter().zip(&fits).enumerate() {
                let left = first_left + position as f32 * (width + gap);
                let pane = Rect::from_min_size(pos2(left, top), vec2(width, height));
                let selected = Some(cell.id) == current_id;
                let response = panel.interact(pane, panel.scope_id().with(("compare", position)), Sense::click_and_drag());
                response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, format!("compare: {}", cell.file_name)));
                let image = Rect::from_center_size(pane.center() + if zoomed { self.pan } else { Vec2::ZERO }, *fit * self.zoom);
                let id = cell.id.0;
                let pixels = images
                    .display
                    .get(&id)
                    .or_else(|| images.current.filter(|(current, _)| *current == cell.id).map(|(_, pixels)| pixels))
                    .or_else(|| images.previews.get(&id))
                    .or_else(|| images.thumbs.get(&id));
                match pixels {
                    Some(pixels) => {
                        let texture = self.textures.paint(panel.ctx(), id, pixels);
                        panel.painter().with_clip_rect(pane).image(texture, image, WHOLE, Color32::WHITE);
                    }
                    None => {
                        let text = if images.failures.contains_key(&id) { "Could not open this photo" } else { "Loading…" };
                        let ink = theme::ink_on(self.background, false);
                        panel.painter().text(pane.center(), Align2::CENTER_CENTER, text, theme::regular(theme::BODY), ink);
                    }
                }
                // As wide as the photo, so the name and the marks stand below its edges.
                let row_width = if zoomed { width } else { fit.x.clamp(160.0_f32.min(width), width) };
                let row = Rect::from_center_size(pos2(pane.center().x, pane.bottom() + 18.0), vec2(row_width, 24.0));
                if selected && cells.len() > 1 {
                    panel.painter().rect_filled(row, 6.0, theme::PLATE);
                }
                // One photo has its name and its marks in the status line below already.
                if cells.len() > 1 {
                    self.caption(panel, cell, row.shrink2(vec2(8.0, 2.0)), selected);
                }

                if response.dragged() && zoomed {
                    self.pan += response.drag_delta();
                    let slack = *fit * self.zoom + pane.size();
                    self.pan = self.pan.clamp(-slack, slack);
                }
                if response.clicked() || response.double_clicked() {
                    chosen = Some(cell.photo_index);
                }
                opened |= response.double_clicked();
            }
            if cells.len() == 1 {
                let at = pos2(area.center().x, top + height + 18.0);
                let ink = theme::ink_on(self.background, false);
                let text = "This batch has one photo, so there is nothing to compare it with.";
                panel.painter().text(at, Align2::CENTER_CENTER, text, theme::regular(theme::BODY), ink);
            }
            self.scroll_zoom(panel, area, false);
        });
        if let Some(index) = chosen {
            select_photo(model, batch_index, index);
        }
        if opened {
            self.set_view(ScreenView::Loupe);
        }
    }

    // ---- loupe -----------------------------------------------------------------------------

    pub(crate) fn loupe(&mut self, ui: &mut Ui, model: &mut Model, images: &FrameImages<'_>) {
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.background)).show(ui, |panel| {
            // The display tier decodes at exactly the viewer's backing size, so record it even
            // while the first frame is still missing.
            let available = panel.max_rect();
            self.photo_area = Some(available);
            self.viewport_pixels = available.size() * panel.ctx().pixels_per_point();

            let Some((id, pixels)) = images.current else {
                let failure = model.current_photo_id().and_then(|id| images.failures.get(&id.0));
                let ink = theme::ink_on(self.background, true);
                panel.vertical_centered(|panel| {
                    panel.add_space((panel.available_height() / 2.0 - 24.0).max(0.0));
                    match failure {
                        Some(reason) => {
                            panel.label(theme::strong("Could not open this photo").color(ink));
                            let name = model.current_photo().map(|photo| file_name_of(&photo.meta.rel_path)).unwrap_or_default();
                            panel.label(theme::note(failure_reason(reason, &name), theme::ink_on(self.background, false)));
                        }
                        None => {
                            let text = if model.current_photo().is_some() || model.phase() == Phase::Loading {
                                "Loading…"
                            } else if model.photos().is_empty() {
                                "No photos are left in this folder"
                            } else {
                                "The photos of this batch are no longer in the folder"
                            };
                            panel.label(theme::note(text, theme::ink_on(self.background, false)));
                        }
                    }
                });
                return;
            };

            // Zoom lock keeps the same level and position across a move (todo.md §7.1); with it
            // off, the next photo opens at fit.
            if self.last_photo != Some(id.0) {
                if self.last_photo.is_some() && !model.zoom_lock() {
                    self.fit();
                }
                self.last_photo = Some(id.0);
            }

            let texture = self.textures.paint(panel.ctx(), id.0, pixels);
            let fit = fit_into(available.size(), vec2(pixels.width() as f32, pixels.height() as f32));
            let points = panel.ctx().pixels_per_point();
            let sensor_edge = model.current_photo().map_or(0, |photo| photo.meta.width.max(photo.meta.height));
            let native = native_zoom(sensor_edge, fit.x.max(fit.y), points);
            self.native = native;
            if std::mem::take(&mut self.zoom_to_native)
                && let Some(target) = native
            {
                self.pan = model.current_photo().and_then(focus_of).map_or(Vec2::ZERO, |focus| pan_to(focus, fit * target, available.size()));
                self.zoom = target;
            }
            let display = fit * self.zoom;
            let rect = Rect::from_center_size(available.center() + self.pan, display);
            panel.painter().image(texture, rect, WHOLE, Color32::WHITE);

            // Overlays paint over the oriented frame. AF coordinates arrive in SENSOR space and
            // are mapped through the same EXIF transform the decoder applied; clipping samples
            // the display pixels that are already oriented.
            if self.af_visible(model)
                && let Some(photo) = model.current_photo()
            {
                draw_af_overlay(panel.painter(), rect, photo);
            }
            if self.clipping_overlay {
                let viewer = model.viewer_settings();
                let (shadow, highlight) = (viewer.clipping_shadow_threshold, viewer.clipping_highlight_threshold);
                self.textures.paint_clipping(panel.painter(), rect, (id.0, pixels), shadow, highlight);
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
                self.fit();
                let forward = response.interact_pointer_pos().is_none_or(|at| at.x >= rect.center().x);
                let _ = dispatch(model, "batch.jump", &json!({ "direction": if forward { "forward" } else { "back" } }));
            } else if response.clicked() {
                if self.is_zoomed() {
                    self.fit();
                } else if let Some(target) = native {
                    // A click turns the fit view into 1:1: one sensor pixel per physical pixel,
                    // centred where the click landed (v1's one-step click zoom).
                    let at = response.interact_pointer_pos().unwrap_or(available.center());
                    self.pan = zoom_anchor(self.pan, at - available.center(), self.zoom, target);
                    self.zoom = target;
                }
            }
            self.scroll_zoom(panel, available, true);
        });
    }

    /// Scrolling zooms; a trackpad pinch (and Ctrl + scroll) zooms about the pointer.
    fn scroll_zoom(&mut self, panel: &Ui, area: Rect, free: bool) {
        let (scroll, pinch, pointer) = panel.ctx().input(|input| (input.smooth_scroll_delta.y, input.zoom_delta(), input.pointer.hover_pos()));
        // The strip below scrolls with the same wheel, and a dialog above must not zoom the photo.
        let Some(at) = pointer.filter(|at| area.contains(*at) && panel.ctx().layer_id_at(*at) == Some(panel.layer_id())) else { return };
        let smallest = if free { 0.2 } else { 1.0 };
        if scroll != 0.0 {
            self.zoom = (self.zoom * (1.0 - scroll / 1_500.0)).clamp(smallest, 12.0);
        }
        if (pinch - 1.0).abs() > f32::EPSILON {
            let target = (self.zoom * pinch).clamp(smallest, 12.0);
            self.pan = zoom_anchor(self.pan, at - area.center(), self.zoom, target);
            self.zoom = target;
        }
    }

    /// True when the loupe still shows a stand-in for the sharp pixels, after a short wait.
    pub(crate) fn still_loading(&mut self, ctx: &egui::Context, images: &FrameImages<'_>, photo: Option<PhotoId>) -> bool {
        let waiting = images.loading.then_some(photo).flatten();
        if self.loading_since.map(|(id, _)| id) != waiting {
            self.loading_since = waiting.map(|id| (id, Instant::now()));
        }
        let Some((_, since)) = self.loading_since else { return false };
        match LOADING_NOTE.checked_sub(since.elapsed()) {
            Some(left) if !left.is_zero() => {
                ctx.request_repaint_after(left);
                false
            }
            _ => true,
        }
    }
}

/// The first frame Compare shows: this photo and the next with two, one photo earlier with
/// three or four, and always inside the batch.
fn compare_start(current: usize, batch: usize, count: usize) -> usize {
    let before = usize::from(count > 2);
    current.saturating_sub(before).min(batch.saturating_sub(count))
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

pub(crate) fn file_name_of(rel_path: &str) -> String {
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

/// The middle of what the camera focused on, in display orientation (0 to 1), or `None` when the
/// file does not say.
fn focus_of(photo: &PhotoVm) -> Option<(f32, f32)> {
    let points = photo.meta.af.as_ref()?.points.iter().filter(|point| point.in_focus);
    let (count, x, y) = points.fold((0.0f32, 0.0, 0.0), |(count, x, y), point| (count + 1.0, x + point.x, y + point.y));
    (count > 0.0).then(|| map_orientation(x / count, y / count, photo.meta.orientation))
}

/// The pan that brings the point `at` (0 to 1) of a frame drawn at `display` size to the middle of
/// the pane, but never so far that the pane shows space beside the frame.
fn pan_to(at: (f32, f32), display: Vec2, pane: Vec2) -> Vec2 {
    let slack = ((display - pane) / 2.0).max(Vec2::ZERO);
    vec2((0.5 - at.0) * display.x, (0.5 - at.1) * display.y).clamp(-slack, slack)
}

/// Draws the camera's in-focus AF points, mapped through orientation. Points the camera did not
/// report as in focus stay undrawn: the overlay's claim is "here is what it focused on".
fn draw_af_overlay(painter: &egui::Painter, image: Rect, photo: &PhotoVm) {
    let Some(af) = photo.meta.af.as_ref() else { return };
    let swaps = orientation_swaps(photo.meta.orientation);
    let clipped = painter.with_clip_rect(image);
    for point in af.points.iter().filter(|point| point.in_focus) {
        let (u, v) = map_orientation(point.x, point.y, photo.meta.orientation);
        let (w, h) = if swaps { (point.h, point.w) } else { (point.w, point.h) };
        let center = pos2(image.left() + u * image.width(), image.top() + v * image.height());
        let box_rect = Rect::from_center_size(center, vec2((w * image.width()).max(6.0), (h * image.height()).max(6.0)));
        // White inside a dark line: it shows on every subject and leans the photo to no colour.
        clipped.rect_stroke(box_rect, 0.0, Stroke::new(3.5, Color32::from_black_alpha(150)), StrokeKind::Middle);
        clipped.rect_stroke(box_rect, 0.0, Stroke::new(1.5, Color32::WHITE), StrokeKind::Middle);
    }
}

/// The clipping overlay: red where a channel is at the highlight threshold, blue where the frame
/// is crushed to shadow. One pixel of `pixels` in every `stride` is tested, and the cells that are
/// not clipped stay clear.
fn clip_mask(pixels: &egui::ColorImage, low: u8, high: u8, stride: usize) -> egui::ColorImage {
    let stride = stride.max(1);
    let size = [pixels.width().div_ceil(stride), pixels.height().div_ceil(stride)];
    let mut mask = Vec::with_capacity(size[0] * size[1]);
    for row in pixels.pixels.chunks(pixels.width().max(1)).step_by(stride) {
        mask.extend(row.iter().step_by(stride).map(|pixel| {
            let [r, g, b, _] = pixel.to_array();
            match clip_marks(r, g, b, low, high) {
                Some(Clip::Highlight) => Color32::from_rgba_unmultiplied_const(255, 60, 60, 210),
                Some(Clip::Shadow) => Color32::from_rgba_unmultiplied_const(70, 130, 255, 210),
                None => Color32::TRANSPARENT,
            }
        }));
    }
    egui::ColorImage::new(size, mask)
}

/// How many decoded pixels one mark stands for, so a mark is about one screen pixel. A frame much
/// larger than the screen (100% zoom) stops at [`CLIP_MASK_EDGE`], which bounds the work.
fn clip_stride(pixel_edge: usize, screen_edge: f32) -> usize {
    let wanted = screen_edge.clamp(1.0, CLIP_MASK_EDGE);
    ((pixel_edge as f32 / wanted).round() as usize).max(1)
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

    #[test]
    fn the_clipping_mask_marks_every_clipped_pixel_at_stride_one() {
        let (white, gray, black) = (Color32::WHITE, Color32::from_gray(128), Color32::BLACK);
        let photo = egui::ColorImage::new([3, 2], vec![white, gray, black, gray, gray, white]);
        let clear: Vec<bool> = clip_mask(&photo, 5, 250, 1).pixels.iter().map(|mark| *mark == Color32::TRANSPARENT).collect();
        assert_eq!(clear, [false, true, false, true, true, false]);
        let coarse = clip_mask(&photo, 5, 250, 2);
        assert_eq!((coarse.size, coarse.pixels.len()), ([2, 1], 2));
        assert_eq!(clip_stride(2496, 2496.0), 1, "a fitted frame is marked pixel by pixel");
        assert_eq!(clip_stride(6000, 6000.0), 3, "a 100% zoom is bounded");
    }

    #[test]
    fn z_goes_to_the_focus_point_and_stays_on_the_photo() {
        let (display, pane) = (vec2(3000.0, 2000.0), vec2(1200.0, 400.0));
        assert_eq!(pan_to((0.5, 0.5), display, pane), Vec2::ZERO);
        assert_eq!(pan_to((0.6, 0.25), display, pane).round(), vec2(-300.0, 500.0));
        assert_eq!(pan_to((1.0, 0.0), display, pane), vec2(-900.0, 800.0), "a corner stops at the frame's edge");
        assert_eq!(pan_to((1.0, 0.0), vec2(1000.0, 300.0), pane), Vec2::ZERO, "a frame inside the pane stays centred");
    }

    #[test]
    fn compare_shows_this_and_the_next_and_three_add_the_one_before() {
        assert_eq!(compare_start(4, 10, 2), 4);
        assert_eq!(compare_start(4, 10, 3), 3);
        assert_eq!(compare_start(4, 10, 4), 3);
        assert_eq!(compare_start(0, 10, 3), 0, "the first photo has none before it");
        assert_eq!(compare_start(9, 10, 2), 8, "the last photo keeps a neighbour in view");
        assert_eq!(compare_start(0, 1, 2), 0, "a one-photo batch");
    }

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

    /// Every card starts at IMG_0001, so another shoot's photo can ask for a texture that the
    /// last shoot uploaded.
    #[test]
    fn another_shoot_starts_with_no_textures() {
        let ctx = egui::Context::default();
        let mut textures = Textures::default();
        textures.enter_shoot(1);
        textures.paint(&ctx, 7, &Arc::new(egui::ColorImage::new([4, 3], vec![Color32::BLACK; 12])));
        textures.enter_shoot(1);
        assert_eq!(textures.map.len(), 1, "the open shoot keeps its textures");
        textures.enter_shoot(2);
        assert!(textures.map.is_empty() && textures.order.is_empty());
    }
}
