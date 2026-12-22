//! The inspector: the histogram and the file's capture fields.

use std::path::Path;

use egui::{Align, Color32, Label, Layout, Sense, Stroke, Ui, pos2, vec2};
use firstcut_engine::model::{Model, PhotoVm};
use firstcut_engine::settings::InfoFieldJson;
use firstcut_types::Histogram;

use crate::cull::CullScreen;
use crate::marks::rating_summary;
use crate::photos::file_name_of;
use crate::settings_screen::field_label;
use crate::theme;

pub(crate) const INSPECTOR_WIDTH: f32 = 264.0;

/// The rows in groups, with a thin line between two groups.
const GROUPS: &[&[InfoFieldJson]] = &[
    &[InfoFieldJson::Rating, InfoFieldJson::Batch],
    &[InfoFieldJson::Shutter, InfoFieldJson::Aperture, InfoFieldJson::Iso, InfoFieldJson::ExposureCompensation, InfoFieldJson::FocalLength],
    &[InfoFieldJson::CaptureTime, InfoFieldJson::Camera, InfoFieldJson::Lens],
    &[InfoFieldJson::Metering, InfoFieldJson::AfMode, InfoFieldJson::DriveMode, InfoFieldJson::ShutterMode, InfoFieldJson::ShutterCount],
    &[InfoFieldJson::Dimensions, InfoFieldJson::FileSize, InfoFieldJson::FolderPath],
];

impl CullScreen {
    /// The histogram is computed from the **oriented** display frame (`firstcut_decode::histogram`),
    /// so nothing here rotates or resamples.
    pub(crate) fn info_panel(&mut self, ui: &mut Ui, model: &Model, histogram: Option<&Histogram>) {
        // Settings → Viewer decides which fields show.
        let fields = model.viewer_settings().info_fields;
        let frame = egui::Frame::new().fill(theme::RAISED).inner_margin(16.0);
        egui::Panel::right("info-panel").exact_size(INSPECTOR_WIDTH).resizable(false).show_separator_line(false).frame(frame).show(ui, |panel| {
            let Some(photo) = model.current_photo() else { return };
            if fields.contains(&InfoFieldJson::FileName) {
                panel.add(Label::new(theme::strong(file_name_of(&photo.meta.rel_path))).truncate());
                panel.add_space(4.0);
            }
            // The histogram first: a cull checks it on every frame, and a short window must not
            // push it off the bottom. The rows below scroll.
            if fields.contains(&InfoFieldJson::Histogram) {
                panel.horizontal(|row| {
                    row.label(theme::secondary("Histogram"));
                    row.with_layout(Layout::right_to_left(Align::Center), |row| {
                        let choices = [("Brightness", None, None), ("RGB", None, None)];
                        if let Some(index) = theme::small_segments(row, &choices, Some(usize::from(self.histogram_rgb))) {
                            self.histogram_rgb = index == 1;
                        }
                    });
                });
                draw_histogram(panel, histogram, self.histogram_rgb);
                panel.add_space(4.0);
            }
            // The bar shows that there are more rows below.
            panel.spacing_mut().scroll.dormant_handle_opacity = 0.5;
            // The bar stands in the margin, beside the values.
            let rows = panel.available_rect_before_wrap();
            let mut panel = panel.new_child(egui::UiBuilder::new().max_rect(rows.with_max_x(rows.right() + 12.0)));
            theme::fade_scrolled_text(&mut panel);
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut panel, |panel| {
                panel.set_max_width(rows.width());
                panel.spacing_mut().item_spacing.y = 6.0;
                panel.spacing_mut().interact_size.y = 18.0;
                let mut first = true;
                for group in GROUPS {
                    let rows: Vec<(InfoFieldJson, String)> = group
                        .iter()
                        .filter(|field| fields.contains(field))
                        .filter_map(|field| info_value(*field, photo, model).map(|value| (*field, value)))
                        .collect();
                    if rows.is_empty() {
                        continue;
                    }
                    if !std::mem::take(&mut first) {
                        panel.add_space(2.0);
                        theme::divider(panel);
                        panel.add_space(2.0);
                    }
                    for (field, value) in rows {
                        info_row(panel, field_label(field), &value);
                        // Only when it matters: sharpness cannot be judged on a small preview.
                        if field == InfoFieldJson::Dimensions
                            && let Some((width, height)) = low_res_preview(photo)
                        {
                            info_row(panel, "Low-res preview", &format!("{width} × {height}"));
                        }
                    }
                }
            });
        });
    }
}

/// Label left, value right. A long value is cut with "…" and shown whole on hover, so it never
/// pushes the panel wider.
fn info_row(panel: &mut Ui, label: &str, value: &str) {
    panel.horizontal(|row| {
        row.spacing_mut().interact_size.y = 18.0;
        row.label(theme::secondary(label));
        row.with_layout(Layout::right_to_left(Align::Center), |cell| {
            cell.add(Label::new(theme::note(value, theme::TEXT)).truncate());
        });
    });
}

/// One Info panel value, or `None` when the file does not carry it (the row is then left out
/// rather than shown empty).
fn info_value(field: InfoFieldJson, photo: &PhotoVm, model: &Model) -> Option<String> {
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
        InfoFieldJson::Shutter => meta.exposure_time_s.map(|seconds| format!("{} s", shutter_time(seconds))),
        InfoFieldJson::Aperture => meta.f_number.map(|f_number| format!("f/{f_number:.1}")),
        InfoFieldJson::Iso => meta.iso.map(|iso| iso.to_string()),
        InfoFieldJson::ExposureCompensation => {
            meta.exposure_comp_ev.map(|ev| if ev.abs() < 0.05 { String::from("0 EV") } else { format!("{ev:+.1} EV") })
        }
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
            let (batch, batches) = crate::cull::place_in_shoot(model);
            let (position, size) = crate::cull::place_in_batch(model);
            Some(format!("{batch} of {batches} · photo {position} of {size}"))
        }
        InfoFieldJson::Histogram => None,
    }
}

/// The size of the camera's preview when it is half the photo or less. The photo on screen is then
/// a small JPEG scaled up, and looks softer than the file is.
pub(crate) fn low_res_preview(photo: &PhotoVm) -> Option<(u32, u32)> {
    let meta = &photo.meta;
    let best = meta.full_preview.as_ref().or(meta.preview.as_ref())?;
    is_low_res((best.width, best.height), (meta.width, meta.height)).then_some((best.width, best.height))
}

fn is_low_res(preview: (u32, u32), photo: (u32, u32)) -> bool {
    let long_side = photo.0.max(photo.1);
    long_side > 0 && preview.0.max(preview.1).saturating_mul(2) <= long_side
}

/// The time of day the camera's clock read.
pub(crate) fn clock_time(unix_ms: i64, offset_minutes: i16) -> String {
    let seconds = (unix_ms + i64::from(offset_minutes) * 60_000).rem_euclid(86_400_000) / 1000;
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds % 3600 / 60, seconds % 60)
}

fn shutter_time(seconds: f32) -> String {
    match seconds {
        seconds if seconds >= 1.0 => format!("{seconds:.1}"),
        seconds if seconds > 0.0 => format!("1/{}", (1.0 / seconds).round()),
        _ => String::from("0"),
    }
}

/// The exposure as a camera's own playback screen writes it: `1/1600  f/2.8  ISO 3200`. The next
/// lines are for less room: they leave out the aperture first, then the ISO.
pub(crate) fn exposure_lines(photo: &PhotoVm) -> [String; 3] {
    let meta = &photo.meta;
    let shutter = meta.exposure_time_s.map(|seconds| format!("{} s", shutter_time(seconds)));
    let aperture = meta.f_number.map(|f_number| format!("f/{f_number:.1}"));
    let iso = meta.iso.map(|iso| format!("ISO {iso}"));
    let line = |parts: &[&Option<String>]| parts.iter().filter_map(|part| part.as_deref()).collect::<Vec<_>>().join("   ");
    [line(&[&shutter, &aperture, &iso]), line(&[&shutter, &iso]), line(&[&shutter])]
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

/// One frame's brightness, or its three channels. Every channel is scaled on one maximum, so the
/// traces compare. The quarter lines are the ones a Canon body draws.
fn draw_histogram(panel: &mut Ui, histogram: Option<&Histogram>, rgb: bool) {
    let (rect, _) = panel.allocate_exact_size(vec2(panel.available_width(), 88.0), Sense::hover());
    let painter = panel.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_gray(24));
    for quarter in 1..4 {
        let x = rect.left() + rect.width() * quarter as f32 / 4.0;
        painter.vline(x, rect.y_range(), Stroke::new(1.0, Color32::from_gray(38)));
    }
    let Some(histogram) = histogram else { return };
    let channels: Vec<(&[f32; 64], Color32)> = if rgb {
        vec![
            (&histogram.red, Color32::from_rgb(220, 92, 88)),
            (&histogram.green, Color32::from_rgb(98, 188, 104)),
            (&histogram.blue, Color32::from_rgb(96, 140, 226)),
        ]
    } else {
        vec![(&histogram.luma, Color32::from_gray(176))]
    };
    let peak = channels.iter().flat_map(|(bins, _)| bins.iter()).copied().fold(0.000_1f32, f32::max);
    let step = rect.width() / 64.0;
    let height = |value: f32| (value / peak).clamp(0.0, 1.0) * (rect.height() - 4.0);
    for (bins, color) in channels {
        if rgb {
            let points =
                bins.iter().enumerate().map(|(index, value)| pos2(rect.left() + (index as f32 + 0.5) * step, rect.bottom() - height(*value)));
            painter.add(egui::Shape::line(points.collect(), Stroke::new(1.5, color)));
        } else {
            // One mesh, so the bars meet without the seams that anti-aliased edges leave.
            let mut mesh = egui::Mesh::default();
            for (index, value) in bins.iter().enumerate() {
                let left = rect.left() + index as f32 * step;
                let bar = egui::Rect::from_min_max(pos2(left, rect.bottom() - height(*value)), pos2(left + step, rect.bottom()));
                mesh.add_colored_rect(bar, color);
            }
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_of_half_the_photo_is_low_res() {
        assert!(is_low_res((1620, 1080), (6000, 4000)));
        assert!(is_low_res((1080, 1620), (6000, 4000)), "the camera can store a portrait frame turned");
        assert!(!is_low_res((6000, 4000), (6000, 4000)));
        assert!(!is_low_res((4096, 2731), (6000, 4000)));
        assert!(!is_low_res((1620, 1080), (0, 0)), "an unknown size is no claim");
    }

    #[test]
    fn the_clock_time_is_the_cameras_not_utc() {
        assert_eq!(clock_time(1_787_860_440_010, 0), "19:54:00");
        assert_eq!(clock_time(1_787_860_440_010, -300), "14:54:00");
        assert_eq!(clock_time(-1_000, 0), "23:59:59", "a camera without a date still shows a time");
    }

    #[test]
    fn every_field_has_a_place_in_the_inspector() {
        for field in crate::settings_screen::INFO_FIELDS {
            let placed = matches!(field, InfoFieldJson::FileName | InfoFieldJson::Histogram) || GROUPS.iter().any(|group| group.contains(&field));
            assert!(placed, "{field:?} would never show");
        }
    }

    #[test]
    fn the_capture_time_reads_as_the_camera_clock() {
        // 2026-08-27 19:54:00.37 local, written at UTC+02:00.
        let local = 1_787_860_440_370i64;
        assert_eq!(capture_time_label(local - 120 * 60_000, 120, 10), "2026-08-27 19:54:00.37");
        assert_eq!(capture_time_label(local - 370, 0, 1000), "2026-08-27 19:54:00");
    }
}
