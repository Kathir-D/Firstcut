//! The look of every screen: grays, type sizes, icons and the few controls the app draws itself.
//!
//! The rules and their reasons are in `docs/ui/design-brief.md`. In short: every surface is a
//! neutral gray, because people judge colour here; blue marks the default button and a control
//! that is on, in dialogs only; green, red and amber always carry a state; nothing is smaller
//! than 11 points.

use std::sync::{Arc, LazyLock};

use egui::{
    Align, Align2, Color32, ComboBox, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Modal, Rect, Response, RichText, Role, Sense, Shadow,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use firstcut_engine::keymap::{KeyChord, KeyName, Modifier};

// ---- colour -------------------------------------------------------------------------------

/// The window: toolbar, status line and filmstrip.
pub(crate) const FIELD: Color32 = Color32::from_gray(31);
/// The inspector and dialogs, one step above the window.
pub(crate) const RAISED: Color32 = Color32::from_gray(42);
/// A control at rest.
pub(crate) const CONTROL: Color32 = Color32::from_gray(62);
pub(crate) const CONTROL_HOVER: Color32 = Color32::from_gray(74);
/// The plate behind the selected frame and behind the toolbar button that is on.
pub(crate) const PLATE: Color32 = Color32::from_gray(84);
pub(crate) const LINE: Color32 = Color32::from_gray(58);
pub(crate) const TEXT: Color32 = Color32::from_gray(226);
pub(crate) const SECONDARY: Color32 = Color32::from_gray(160);
pub(crate) const FAINT: Color32 = Color32::from_gray(104);
/// A place whose photo has not been read yet.
pub(crate) const SLOT: Color32 = Color32::from_gray(44);

pub(crate) const BLUE: Color32 = Color32::from_rgb(47, 111, 208);
pub(crate) const GREEN: Color32 = Color32::from_rgb(98, 190, 110);
pub(crate) const RED: Color32 = Color32::from_rgb(236, 112, 104);
pub(crate) const RED_FILL: Color32 = Color32::from_rgb(190, 52, 46);
pub(crate) const AMBER: Color32 = Color32::from_rgb(224, 172, 84);

// ---- type ---------------------------------------------------------------------------------

static SEMIBOLD: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("semibold".into()));
static ICONS: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("icons".into()));

pub(crate) const BODY: f32 = 13.0;
pub(crate) const SMALL: f32 = 12.0;

pub(crate) fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub(crate) fn semibold(size: f32) -> FontId {
    FontId::new(size, SEMIBOLD.clone())
}

pub(crate) fn icon_font(size: f32) -> FontId {
    FontId::new(size, ICONS.clone())
}

/// Text on the photo field, whose gray the user chooses: light on a dark field, dark on a light
/// one. `strong` is the current frame's text.
pub(crate) fn ink_on(field: Color32, strong: bool) -> Color32 {
    match (field.r() > 100, strong) {
        (false, true) => TEXT,
        (false, false) => Color32::from_gray(176),
        (true, _) => Color32::from_gray(16),
    }
}

pub(crate) fn body(text: impl Into<String>) -> RichText {
    RichText::new(text).font(regular(BODY)).color(TEXT)
}

pub(crate) fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).font(semibold(BODY)).color(TEXT)
}

pub(crate) fn secondary(text: impl Into<String>) -> RichText {
    RichText::new(text).font(regular(SMALL)).color(SECONDARY)
}

pub(crate) fn note(text: impl Into<String>, color: Color32) -> RichText {
    RichText::new(text).font(regular(SMALL)).color(color)
}

// ---- icons --------------------------------------------------------------------------------

/// The Lucide subset in `assets/fonts/Lucide-subset.ttf`. Each has one meaning in the app.
pub(crate) mod icon {
    pub(crate) const PREVIOUS: char = '\u{e06e}';
    pub(crate) const NEXT: char = '\u{e06f}';
    pub(crate) const STAR: char = '\u{e900}';
    pub(crate) const REJECT: char = '\u{e1b2}';
    pub(crate) const PICK: char = '\u{e0d1}';
    pub(crate) const CHECK: char = '\u{e06c}';
    pub(crate) const INSPECTOR: char = '\u{e431}';
    pub(crate) const GRID: char = '\u{e4ff}';
    pub(crate) const COMPARE: char = '\u{e098}';
    pub(crate) const BATCHES: char = '\u{e4d2}';
    pub(crate) const FOLDER: char = '\u{e247}';
    pub(crate) const LOUPE: char = '\u{e0f6}';
    pub(crate) const WARNING: char = '\u{e193}';
    pub(crate) const KEYBOARD: char = '\u{e284}';
    pub(crate) const GENERAL: char = '\u{e154}';
    pub(crate) const VIEWER: char = '\u{e0ba}';
    pub(crate) const METADATA: char = '\u{e17f}';
    pub(crate) const PERFORMANCE: char = '\u{e1bf}';
}

/// Paints an icon with its ink on `center`. A glyph's own box has uneven space around the ink, so
/// centring that box leaves the icon beside the middle of its button.
pub(crate) fn paint_icon(painter: &egui::Painter, center: egui::Pos2, glyph: char, size: f32, color: Color32) {
    let galley = painter.layout_no_wrap(glyph.to_string(), icon_font(size), color);
    let ink = galley.mesh_bounds;
    let at = if ink.is_finite() && ink.is_positive() { center - ink.center().to_vec2() } else { center - galley.size() / 2.0 };
    painter.galley(at, galley, color);
}

// ---- install ------------------------------------------------------------------------------

/// Whether this context already draws with the app's fonts. Asking for a family that is not
/// bound is a panic in egui, so no screen paints before this is true.
pub(crate) fn is_installed(ctx: &egui::Context) -> bool {
    ctx.fonts(|fonts| fonts.definitions().families.contains_key(&*ICONS))
}

/// Installs the bundled fonts (Inter and the Lucide subset, decision D10) and the widget style.
/// egui applies new fonts at the start of the next pass.
pub fn install_theme(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("inter-regular", &include_bytes!("../../../assets/fonts/Inter-Regular.ttf")[..]),
        ("inter-semibold", &include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")[..]),
        ("lucide", &include_bytes!("../../../assets/fonts/Lucide-subset.ttf")[..]),
    ] {
        fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_static(bytes)));
    }
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    proportional.insert(0, "inter-regular".to_owned());
    // The heavier faces fall back the same way the regular one does, so a file name in a script
    // Inter does not cover still shows something.
    let fallback = proportional.clone();
    for (family, face) in [(&*SEMIBOLD, "inter-semibold"), (&*ICONS, "lucide")] {
        let mut faces = vec![face.to_owned()];
        faces.extend(fallback.iter().cloned());
        fonts.families.insert(family.clone(), faces);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(style);
}

fn style(style: &mut egui::Style) {
    use egui::TextStyle;
    style.text_styles = [
        (TextStyle::Small, regular(SMALL)),
        (TextStyle::Body, regular(BODY)),
        (TextStyle::Button, regular(BODY)),
        (TextStyle::Heading, regular(15.0)),
        (TextStyle::Monospace, FontId::monospace(SMALL)),
    ]
    .into();
    style.animation_time = 0.0;
    let spacing = &mut style.spacing;
    spacing.item_spacing = vec2(8.0, 8.0);
    spacing.button_padding = vec2(12.0, 5.0);
    spacing.interact_size = vec2(40.0, 26.0);
    spacing.menu_margin = Margin::same(5);
    spacing.combo_width = 220.0;
    spacing.slider_width = 200.0;
    spacing.slider_rail_height = 4.0;
    spacing.icon_width = 14.0;
    spacing.scroll.floating = true;
    spacing.scroll.bar_width = 8.0;
    spacing.scroll.floating_width = 4.0;
    // egui darkens the edge of what scrolls. Photos scroll in the grid and the strip, and nothing dark
    // goes over a photo.
    spacing.scroll.fade.strength = 0.0;
    let visuals = &mut style.visuals;
    visuals.dark_mode = true;
    visuals.override_text_color = None;
    visuals.weak_text_color = Some(SECONDARY);
    visuals.panel_fill = FIELD;
    visuals.window_fill = RAISED;
    visuals.window_stroke = Stroke::new(1.0, LINE);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.popup_shadow = Shadow { offset: [0, 4], blur: 12, spread: 0, color: Color32::from_black_alpha(90) };
    visuals.window_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: Color32::from_black_alpha(110) };
    visuals.extreme_bg_color = Color32::from_gray(24);
    visuals.text_edit_bg_color = Some(Color32::from_gray(26));
    visuals.selection.bg_fill = BLUE;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.warn_fg_color = AMBER;
    visuals.error_fg_color = RED;
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    let radius = CornerRadius::same(5);
    let widgets = &mut visuals.widgets;
    for (widget, fill, text) in [
        (&mut widgets.noninteractive, RAISED, TEXT),
        (&mut widgets.inactive, CONTROL, TEXT),
        (&mut widgets.hovered, CONTROL_HOVER, Color32::WHITE),
        (&mut widgets.active, PLATE, Color32::WHITE),
        (&mut widgets.open, CONTROL_HOVER, Color32::WHITE),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0, text);
        widget.corner_radius = radius;
        widget.expansion = 0.0;
    }
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
}

// ---- keys ---------------------------------------------------------------------------------

/// A chord the way the platform writes it: `⇧⌘Z` on macOS, `Ctrl+Shift+Z` elsewhere. The engine
/// keeps its plain words for the CLI and the keymap file.
pub(crate) fn chord_text(ctx: &egui::Context, chord: &KeyChord) -> String {
    let mac = matches!(ctx.os(), egui::os::OperatingSystem::Mac | egui::os::OperatingSystem::IOS);
    let key = match chord.key {
        KeyName::LeftArrow => "←",
        KeyName::RightArrow => "→",
        KeyName::UpArrow => "↑",
        KeyName::DownArrow => "↓",
        KeyName::Return | KeyName::KeypadEnter if mac => "↩",
        KeyName::Delete if mac => "⌫",
        KeyName::Escape if mac => "esc",
        key => key.symbol(),
    };
    if mac {
        let modifiers: String = chord
            .modifiers
            .iter()
            .map(|modifier| match modifier {
                Modifier::Control => "⌃",
                Modifier::Option => "⌥",
                Modifier::Shift => "⇧",
                Modifier::Command => "⌘",
                Modifier::CapsLock => "⇪",
                Modifier::Function => "fn ",
            })
            .collect();
        return format!("{modifiers}{key}");
    }
    // Windows and Linux put Ctrl first, then Alt, then Shift.
    let has = |wanted: Modifier| chord.modifiers.contains(&wanted);
    let mut parts = Vec::new();
    if has(Modifier::Command) || has(Modifier::Control) {
        parts.push("Ctrl");
    }
    if has(Modifier::Option) {
        parts.push("Alt");
    }
    if has(Modifier::Shift) {
        parts.push("Shift");
    }
    parts.push(key);
    parts.join("+")
}

// ---- controls -----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Emphasis {
    Plain,
    /// A second choice beside a plain button: text alone until the pointer is on it.
    Quiet,
    /// The default button of a dialog. One per dialog.
    Default,
    /// The button that deletes files for good.
    Danger,
}

/// A text button. `enabled` false leaves it visible and dim, so the layout does not move.
pub(crate) fn button(ui: &mut Ui, text: &str, emphasis: Emphasis, enabled: bool) -> Response {
    ui.scope(|ui| {
        let (rest, hover, color) = match emphasis {
            Emphasis::Plain => (CONTROL, CONTROL_HOVER, TEXT),
            Emphasis::Quiet => (Color32::TRANSPARENT, CONTROL, SECONDARY),
            Emphasis::Default => (BLUE, Color32::from_rgb(62, 125, 220), Color32::WHITE),
            Emphasis::Danger => (RED_FILL, Color32::from_rgb(206, 64, 58), Color32::WHITE),
        };
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = rest;
        widgets.hovered.weak_bg_fill = hover;
        widgets.active.weak_bg_fill = hover;
        ui.add_enabled(enabled, egui::Button::new(RichText::new(text).font(regular(BODY)).color(color)).min_size(vec2(76.0, 28.0)))
    })
    .inner
}

/// A toolbar button that is one icon. `name` is what a screen reader says and the tooltip shows,
/// with the key after it.
pub(crate) fn icon_button(ui: &mut Ui, glyph: char, name: &str, key: Option<&str>, on: Option<bool>, enabled: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    let selected = on.unwrap_or(false);
    if selected || (response.hovered() && enabled) {
        ui.painter().rect_filled(rect, 6.0, if selected { PLATE } else { CONTROL });
    }
    let color = if !enabled { FAINT } else { TEXT };
    paint_icon(ui.painter(), rect.center(), glyph, 17.0, color);
    focus_ring(ui, &response, rect);
    response.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(Role::Button, enabled, on, name),
        None => WidgetInfo::labeled(Role::Button, enabled, name),
    });
    response.on_hover_text(match key {
        Some(key) => format!("{name}  {key}"),
        None => name.to_string(),
    })
}

/// One of a few choices, all visible: a track with a lighter plate on the choice that is on.
pub(crate) fn segments(ui: &mut Ui, choices: &[(&str, Option<char>, Option<String>)], selected: Option<usize>) -> Option<usize> {
    segments_of(ui, choices, selected, 28.0, BODY, RAISED)
}

/// The same control in a form or a dialog, whose field is as light as the toolbar's track.
pub(crate) fn form_segments(ui: &mut Ui, choices: &[(&str, Option<char>, Option<String>)], selected: usize) -> Option<usize> {
    segments_of(ui, choices, Some(selected), 28.0, BODY, FIELD)
}

/// The same control for the inspector, where the row is 12-point text.
pub(crate) fn small_segments(ui: &mut Ui, choices: &[(&str, Option<char>, Option<String>)], selected: Option<usize>) -> Option<usize> {
    segments_of(ui, choices, selected, 22.0, SMALL, FIELD)
}

fn segments_of(
    ui: &mut Ui,
    choices: &[(&str, Option<char>, Option<String>)],
    selected: Option<usize>,
    height: f32,
    size: f32,
    track_color: Color32,
) -> Option<usize> {
    let widths: Vec<f32> = choices
        .iter()
        .map(|(text, glyph, _)| match glyph {
            Some(_) => 36.0,
            None => (ui.painter().layout_no_wrap((*text).to_string(), regular(size), TEXT).size().x + size * 1.6).max(40.0),
        })
        .collect();
    let (track, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), height), Sense::hover());
    ui.painter().rect_filled(track, 6.0, track_color);
    let mut chosen = None;
    let mut left = track.left();
    for (index, ((text, glyph, key), width)) in choices.iter().zip(widths).enumerate() {
        let rect = Rect::from_min_size(pos2(left, track.top()), vec2(width, height));
        left += width;
        let response = ui.interact(rect, ui.scope_id().with(("segment", text)), Sense::click());
        let on = selected == Some(index);
        if on {
            ui.painter().rect_filled(rect, 6.0, PLATE);
        } else if response.hovered() {
            ui.painter().rect_filled(rect, 6.0, CONTROL);
        }
        let color = if on { Color32::WHITE } else { TEXT };
        match glyph {
            Some(glyph) => paint_icon(ui.painter(), rect.center(), *glyph, 17.0, color),
            None => {
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, *text, regular(size), color);
            }
        }
        focus_ring(ui, &response, rect);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, *text));
        if response.clicked() {
            chosen = Some(index);
        }
        if glyph.is_some() || key.is_some() {
            response.on_hover_text(match key {
                Some(key) => format!("{text}  {key}"),
                None => (*text).to_string(),
            });
        }
    }
    chosen
}

/// A message from the engine as a sentence: a capital first letter and a full stop. A message that
/// starts with a file name keeps it as it is on disk.
pub(crate) fn sentence(message: &str) -> String {
    let message = message.trim();
    let is_word = message.split_whitespace().next().is_some_and(|word| word.chars().all(char::is_alphabetic));
    let mut letters = message.chars();
    let mut text = match letters.next() {
        Some(first) if is_word => first.to_uppercase().chain(letters).collect(),
        _ => message.to_string(),
    };
    if !text.ends_with(['.', '!', '?', ')']) {
        text.push('.');
    }
    text
}

/// The outline of the control the keyboard is on.
fn focus_ring(ui: &Ui, response: &Response, rect: Rect) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 6.0, Stroke::new(1.5, TEXT), StrokeKind::Inside);
    }
}

/// A checkbox with its text. Returns true when the user changed it.
pub(crate) fn check(ui: &mut Ui, on: &mut bool, text: &str) -> bool {
    let galley = ui.painter().layout(text.to_string(), regular(BODY), TEXT, (ui.available_width() - 24.0).max(80.0));
    let size = vec2(24.0 + galley.size().x, galley.size().y.max(26.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
    }
    let mark = Rect::from_center_size(pos2(rect.left() + 8.0, rect.center().y), Vec2::splat(15.0));
    let fill = if *on {
        BLUE
    } else if response.hovered() {
        CONTROL_HOVER
    } else {
        CONTROL
    };
    ui.painter().rect_filled(mark, 4.0, fill);
    if *on {
        paint_icon(ui.painter(), mark.center(), icon::CHECK, 12.0, Color32::WHITE);
    } else {
        ui.painter().rect_stroke(mark, 4.0, Stroke::new(1.0, FAINT), StrokeKind::Inside);
    }
    if response.has_focus() {
        ui.painter().rect_stroke(mark.expand(2.0), 5.0, Stroke::new(1.5, TEXT), StrokeKind::Outside);
    }
    ui.painter().galley(pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, TEXT);
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, *on, text));
    response.clicked()
}

/// A drop-down menu over a small list. `name` is for a screen reader; the visible label sits in
/// the form's own column. Returns true when the choice changed.
pub(crate) fn choice<T: Copy + PartialEq>(ui: &mut Ui, name: &str, width: f32, value: &mut T, options: &[(T, &str)]) -> bool {
    let before = *value;
    let current = options.iter().find(|(option, _)| *option == before).map_or("", |(_, text)| *text);
    let shown = ComboBox::from_id_salt(name).width(width).selected_text(body(current)).show_ui(ui, |list| {
        for (option, text) in options {
            list.selectable_value(value, *option, *text);
        }
    });
    shown.response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, format!("{name}: {current}")));
    *value != before
}

/// One row of a form: the label right-aligned in its column, the control after it.
pub(crate) fn form_row<R>(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    form_row_with(ui, FORM_LABEL, label, control)
}

/// `form_row` for a small dialog, where the full label column would leave a hole at the left.
pub(crate) fn form_row_with<R>(ui: &mut Ui, label_width: f32, label: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|row| {
        row.allocate_ui_with_layout(vec2(label_width, 26.0), Layout::right_to_left(Align::Center), |cell| {
            cell.set_min_width(label_width);
            if !label.is_empty() {
                cell.label(body(label));
            }
        });
        row.add_space(4.0);
        row.vertical(|cell| {
            cell.spacing_mut().item_spacing.y = 4.0;
            control(cell)
        })
        .inner
    })
    .inner
}

pub(crate) const FORM_LABEL: f32 = 170.0;

/// A text field with a name for screen readers.
pub(crate) fn text_field(ui: &mut Ui, name: &str, value: &mut String, hint: &str, width: f32) -> Response {
    let response =
        ui.add(egui::TextEdit::singleline(value).hint_text(RichText::new(hint).color(FAINT)).desired_width(width).margin(Margin::symmetric(8, 5)));
    response.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, name));
    response
}

/// Scrolled text fades out over half a row at its edge, so no line is cut hard through its letters
/// and the last full row does not look disabled. Photos never fade (see [`install_theme`]).
pub(crate) fn fade_scrolled_text(ui: &mut Ui) {
    ui.spacing_mut().scroll.fade = egui::style::ScrollFadeStyle { strength: 1.0, size: 12.0 };
}

/// egui gives a slider's knob the gray of its track. A light knob, drawn over it, does not look
/// disabled. The numbers are the ones egui places its own knob with.
pub(crate) fn paint_knob(ui: &Ui, slider: &Response, part: f32) {
    let radius = slider.rect.height() / 2.5;
    let track = slider.rect.x_range().shrink(radius);
    let knob = pos2(egui::lerp(track, part.clamp(0.0, 1.0)), slider.rect.center().y);
    let gray = if slider.hovered() || slider.dragged() { 236 } else { 206 };
    ui.painter().circle_filled(knob, radius + 0.5, Color32::from_gray(gray));
}

/// A slider with its value written after it. The response says whether the value changed and
/// whether the user holds the knob.
pub(crate) fn slider<N: egui::emath::Numeric>(ui: &mut Ui, name: &str, value: &mut N, range: std::ops::RangeInclusive<N>, shown: &str) -> Response {
    let (start, end) = (range.start().to_f64(), range.end().to_f64());
    ui.horizontal(|row| {
        let response = row.scope(|ui| {
            ui.visuals_mut().widgets.inactive.bg_fill = Color32::from_gray(74);
            ui.visuals_mut().widgets.inactive.fg_stroke = Stroke::NONE;
            let response = ui.add(egui::Slider::new(value, range).show_value(false));
            let part = (value.to_f64() - start) / (end - start);
            paint_knob(ui, &response, part as f32);
            response
        });
        response.inner.widget_info(|| WidgetInfo::labeled(Role::Slider, true, name));
        row.label(secondary(shown));
        response.inner
    })
    .inner
}

/// Key caps for a command's shortcuts.
pub(crate) fn keycap(ui: &mut Ui, text: &str) {
    let galley = ui.painter().layout_no_wrap(text.to_string(), regular(SMALL), TEXT);
    let (rect, response) = ui.allocate_exact_size(vec2((galley.size().x + 12.0).max(22.0), 20.0), Sense::hover());
    ui.painter().rect_filled(rect, 4.0, CONTROL);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, TEXT);
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
}

/// A count with its noun: `1 photo`, `1,384 photos`.
pub(crate) fn plural(count: usize, noun: &str) -> String {
    let ending = if count == 1 { "" } else { "s" };
    let noun = if count != 1 && noun.ends_with("ch") { format!("{noun}e") } else { noun.to_string() };
    format!("{} {noun}{ending}", number(count))
}

/// A whole number with a comma between thousands.
pub(crate) fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

// ---- dialogs ------------------------------------------------------------------------------

/// The one frame every dialog uses: centred, no title band, the title in the text column.
/// Returns what `content` returned. Closing keys belong to the caller.
pub(crate) fn dialog<R>(ctx: &egui::Context, id: &str, width: f32, title: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    dialog_over(ctx, id, width, title, Color32::from_black_alpha(120), content)
}

/// A dialog with its own dimming of the window behind it.
pub(crate) fn dialog_over<R>(ctx: &egui::Context, id: &str, width: f32, title: &str, backdrop: Color32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let width = width.min(ctx.content_rect().width() - 56.0);
    let frame = Frame::new()
        .fill(RAISED)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(10.0)
        .inner_margin(20.0)
        .shadow(ctx.global_style().visuals.window_shadow);
    let id = egui::Id::unique(("dialog", id));
    // Centred in the part of the window below the toolbar, so its edge does not cut the toolbar.
    let room = (ctx.content_rect().height() - crate::cull::TOOLBAR_HEIGHT - 56.0).max(0.0);
    let before = ctx.memory(|memory| memory.area_rect(id)).map(|rect| rect.size());
    let shown = Modal::new(id)
        .area(Modal::default_area(id).anchor(Align2::CENTER_CENTER, vec2(0.0, crate::cull::TOOLBAR_HEIGHT / 2.0)))
        .backdrop_color(backdrop)
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(width);
            // egui counts the free height from the top edge of the last frame, so a list that
            // grows would take many frames to reach its size.
            ui.set_max_height(room);
            // A list that goes on below its edge says so before the pointer is over it.
            ui.spacing_mut().scroll.dormant_handle_opacity = 0.5;
            fade_scrolled_text(ui);
            if !title.is_empty() {
                ui.label(RichText::new(title).font(semibold(15.0)).color(TEXT));
                ui.add_space(4.0);
            }
            content(ui)
        });
    // egui centres an area by its size in the last frame. Without one more frame, a dialog that
    // changed its height stays off centre until the next input.
    if before.is_some_and(|size| (size - shown.response.rect.size()).length() > 0.5) {
        ctx.request_repaint();
    }
    shown.inner
}

/// The button row at the bottom of a dialog. The first button added is the rightmost.
pub(crate) fn dialog_buttons<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(12.0);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::right_to_left(Align::Center), add).inner
}

/// Return with nothing focused: the key of a dialog's default button. A focused button already
/// answers Return itself, and a held key must not run through several dialogs.
pub(crate) fn return_pressed(ctx: &egui::Context) -> bool {
    !egui::Popup::is_any_open(ctx)
        && ctx.memory(|memory| memory.focused()).is_none()
        && ctx.input(|input| {
            input.events.iter().any(|event| {
                matches!(event, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, modifiers, .. } if modifiers.is_none())
            })
        })
}

/// A warning line: the triangle and the sentence, wrapped together.
pub(crate) fn warning(ui: &mut Ui, text: &str, color: Color32) {
    ui.horizontal_top(|row| {
        row.spacing_mut().item_spacing.x = 6.0;
        row.label(RichText::new(icon::WARNING).font(icon_font(14.0)).color(color));
        row.add(egui::Label::new(note(text, color)).wrap());
    });
}

/// A thin line across the column.
pub(crate) fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, LINE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_becomes_a_sentence_and_a_file_name_stays() {
        assert_eq!(sentence("the folder could not be read"), "The folder could not be read.");
        assert_eq!(sentence("img_1.cr3: no preview"), "img_1.cr3: no preview.");
        assert_eq!(sentence("Already done."), "Already done.");
    }

    /// The dialog is centred with the size of its last frame, so its buttons are in the wrong place
    /// for one frame when the content changes height.
    #[test]
    fn a_dialog_that_changes_height_asks_for_one_more_frame() {
        let ctx = egui::Context::default();
        install_theme(&ctx);
        let time = std::cell::Cell::new(0.0);
        let frame = |height: f32| {
            time.set(time.get() + 1.0);
            let input = egui::RawInput {
                time: Some(time.get()),
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(1200.0, 700.0))),
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                dialog(ui.ctx(), "test", 400.0, "", |ui| ui.allocate_space(vec2(100.0, height)));
            });
            output.textures_delta.clear();
            output.viewport_output.values().any(|view| view.repaint_delay.is_zero())
        };
        assert!((0..10).any(|_| !frame(200.0)), "a dialog that stays the same comes to rest");
        assert!(frame(120.0), "a new height needs one more frame");
        assert!((0..3).any(|_| !frame(120.0)), "and then it rests again");
    }

    #[test]
    fn a_chord_reads_the_way_the_platform_writes_it() {
        let ctx = egui::Context::default();
        let undo = KeyChord::new(KeyName::Z, vec![Modifier::Command, Modifier::Shift]);
        let full = KeyChord::new(KeyName::F, vec![Modifier::Command, Modifier::Control]);
        ctx.set_os(egui::os::OperatingSystem::Mac);
        assert_eq!(chord_text(&ctx, &undo), "⇧⌘Z");
        assert_eq!(chord_text(&ctx, &full), "⌃⌘F");
        ctx.set_os(egui::os::OperatingSystem::Windows);
        assert_eq!(chord_text(&ctx, &undo), "Ctrl+Shift+Z");
        assert_eq!(chord_text(&ctx, &KeyChord::new(KeyName::LeftArrow, vec![Modifier::Command])), "Ctrl+←");
    }

    #[test]
    fn counts_read_as_a_person_writes_them() {
        assert_eq!(plural(1, "photo"), "1 photo");
        assert_eq!(plural(1384, "photo"), "1,384 photos");
        assert_eq!(plural(2, "batch"), "2 batches");
        assert_eq!(number(1_234_567), "1,234,567");
        assert_eq!(number(0), "0");
    }

    /// The brief's contrast rule: 4.5 to 1 for every text the app sets on its own surfaces.
    #[test]
    fn text_is_readable_on_every_surface_it_sits_on() {
        let luminance = |color: Color32| {
            let part = |value: u8| {
                let value = f64::from(value) / 255.0;
                if value <= 0.040_45 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(color.r()) + 0.7152 * part(color.g()) + 0.0722 * part(color.b())
        };
        let ratio = |a: Color32, b: Color32| {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for (text, surface) in [
            (TEXT, FIELD),
            (TEXT, RAISED),
            (TEXT, CONTROL),
            (TEXT, PLATE),
            (SECONDARY, FIELD),
            (SECONDARY, RAISED),
            (RED, FIELD),
            (RED, RAISED),
            (GREEN, FIELD),
            (AMBER, RAISED),
            (Color32::WHITE, BLUE),
            (Color32::WHITE, RED_FILL),
        ] {
            assert!(ratio(text, surface) >= 4.5, "{text:?} on {surface:?} is {:.2}", ratio(text, surface));
        }
    }
}
