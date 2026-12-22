//! What a rating looks like and how it reads: the marks under a frame and the words in the
//! status line. One rule for the strip, the grid, Compare and the status line, so a frame never
//! says two things.

use std::collections::HashMap;

use egui::{Align2, Color32, Painter, Pos2, pos2};
use firstcut_engine::model::GeneralSettings;
use firstcut_types::{ColorLabel, Flag, Rating, RatingMode, Tier, display_rating_at};

use crate::theme::{self, icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    Stars(u8),
    Keep,
    Reject,
    Pick,
    Label(ColorLabel),
}

/// The marks of one photo, in the order they are drawn. An unrated photo has none.
pub(crate) fn marks(rating: &Rating, settings: &GeneralSettings) -> Vec<Mark> {
    let rating = display_rating_at(rating, settings.rating_mode, settings.keep_stars);
    let mut marks = Vec::new();
    match rating.flag {
        Flag::Reject => marks.push(Mark::Reject),
        Flag::Pick => marks.push(Mark::Pick),
        Flag::None => {}
    }
    match settings.rating_mode {
        RatingMode::KeepNotKeep if rating.keep => marks.push(Mark::Keep),
        RatingMode::Stars if rating.stars > 0 => marks.push(Mark::Stars(rating.stars)),
        _ => {}
    }
    marks.extend(rating.label.map(Mark::Label));
    marks
}

/// The ring around a strip frame in Keep mode: green for a keep, red for a reject, none until
/// the photo is judged. Stars mode has no rings.
pub(crate) fn ring(rating: &Rating, settings: &GeneralSettings) -> Option<Color32> {
    if settings.rating_mode != RatingMode::KeepNotKeep {
        return None;
    }
    let rating = display_rating_at(rating, settings.rating_mode, settings.keep_stars);
    match (rating.flag, rating.keep) {
        (Flag::Reject, _) => Some(theme::RED),
        (_, true) => Some(theme::GREEN),
        _ => None,
    }
}

pub(crate) fn label_color(label: ColorLabel) -> Color32 {
    match label {
        ColorLabel::Red => Color32::from_rgb(222, 74, 68),
        ColorLabel::Yellow => Color32::from_rgb(228, 196, 72),
        ColorLabel::Green => Color32::from_rgb(92, 180, 96),
        ColorLabel::Blue => Color32::from_rgb(82, 134, 222),
        ColorLabel::Purple => Color32::from_rgb(158, 106, 206),
    }
}

/// Draws the marks in one row and returns its width. `anchor` says which end `at` is.
pub(crate) fn paint(painter: &Painter, at: Pos2, anchor: Align2, marks: &[Mark], size: f32) -> f32 {
    let star = size + 1.0;
    let gap = 4.0;
    let width_of = |mark: &Mark| match mark {
        Mark::Stars(count) => star * f32::from(*count),
        Mark::Label(_) => size * 0.7,
        _ => size + 1.0,
    };
    let total = marks.iter().map(width_of).sum::<f32>() + gap * marks.len().saturating_sub(1) as f32;
    let mut left = at.x - total * anchor.x().to_factor();
    for mark in marks {
        let width = width_of(mark);
        let icon = |glyph: char, color: Color32, size: f32| {
            painter.text(pos2(left + width / 2.0, at.y), Align2::CENTER_CENTER, glyph, theme::icon_font(size), color);
        };
        match mark {
            Mark::Stars(count) => {
                for index in 0..*count {
                    let centre = pos2(left + star * (f32::from(index) + 0.5), at.y);
                    painter.text(centre, Align2::CENTER_CENTER, icon::STAR, theme::icon_font(size), theme::TEXT);
                }
            }
            Mark::Keep => icon(icon::CHECK, theme::GREEN, size + 2.0),
            Mark::Reject => icon(icon::REJECT, theme::RED, size + 2.0),
            Mark::Pick => icon(icon::PICK, theme::TEXT, size),
            Mark::Label(label) => {
                painter.circle_filled(pos2(left + width / 2.0, at.y), size * 0.35, label_color(*label));
            }
        }
        left += width + gap;
    }
    total
}

/// The rating in words, as the current mode shows it: the same rule Finish uses to decide a
/// keep, so a 5-star photo in Keep mode reads "Keep" because Finish will keep it.
pub(crate) fn rating_summary(rating: &Rating, settings: &GeneralSettings) -> String {
    let mode = settings.rating_mode;
    let rating = &display_rating_at(rating, mode, settings.keep_stars);
    let mut parts = Vec::new();
    match rating.flag {
        Flag::Pick => parts.push(String::from("Pick")),
        Flag::Reject => parts.push(String::from("Rejected")),
        Flag::None => {}
    }
    match (mode, rating.stars) {
        (RatingMode::KeepNotKeep, _) if rating.keep => parts.push(String::from("Keep")),
        // Too few stars for a keep count as unrated in Keep mode, here as in the shoot counts.
        _ if parts.is_empty() && (mode == RatingMode::KeepNotKeep || rating.stars == 0) => parts.push(String::from("Unrated")),
        (RatingMode::Stars, 1) => parts.push(String::from("1 star")),
        (RatingMode::Stars, stars) if stars > 1 => parts.push(format!("{stars} stars")),
        _ => {}
    }
    if let Some(label) = rating.label {
        parts.push(format!("{} label", label.as_str()));
    }
    parts.join(", ")
}

/// The shoot's counts for the status line. A count of zero is left out, except what is still to
/// do.
pub(crate) fn tier_line(counts: &HashMap<Tier, usize>) -> String {
    let get = |tier: Tier| counts.get(&tier).copied().unwrap_or(0);
    let mut parts: Vec<String> = [(Tier::Keep, "kept"), (Tier::Good, "good"), (Tier::Maybe, "maybe"), (Tier::Rejected, "rejected")]
        .into_iter()
        .filter(|(tier, _)| get(*tier) > 0)
        .map(|(tier, word)| format!("{} {word}", get(tier)))
        .collect();
    parts.push(format!("{} unrated", get(Tier::Unrated)));
    parts.join("   ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep_mode() -> GeneralSettings {
        GeneralSettings { rating_mode: RatingMode::KeepNotKeep, ..GeneralSettings::default() }
    }

    #[test]
    fn the_words_follow_the_active_mode() {
        let rated = Rating { stars: 4, flag: Flag::Pick, label: Some(ColorLabel::Red), ..Rating::default() };
        let stars = GeneralSettings::default();
        let keep = keep_mode();
        assert_eq!(rating_summary(&rated, &stars), "Pick, 4 stars, Red label");
        assert_eq!(rating_summary(&Rating::default(), &stars), "Unrated");
        assert_eq!(rating_summary(&Rating { keep: true, ..Rating::default() }, &keep), "Keep");
        assert_eq!(rating_summary(&Rating::default(), &keep), "Unrated");
        assert_eq!(rating_summary(&Rating { stars: 2, ..Rating::default() }, &keep), "Unrated");
        // Finish keeps a photo at the keep threshold in Keep mode; the words must say so.
        assert_eq!(rating_summary(&Rating::stars(5), &keep), "Keep");
        // A keep made in Keep mode reads as one star in Stars mode, not as unrated.
        assert_eq!(rating_summary(&Rating { keep: true, ..Rating::default() }, &stars), "1 star");
        assert_eq!(rating_summary(&Rating { flag: Flag::Reject, ..Rating::default() }, &stars), "Rejected");
    }

    #[test]
    fn the_marks_show_what_finish_will_do() {
        let stars = GeneralSettings::default();
        let keep = keep_mode();
        assert_eq!(marks(&Rating::stars(3), &stars), vec![Mark::Stars(3)]);
        assert!(marks(&Rating::default(), &stars).is_empty(), "an unrated photo has no mark");
        assert_eq!(marks(&Rating::stars(5), &keep), vec![Mark::Keep]);
        assert!(marks(&Rating::stars(2), &keep).is_empty());
        assert_eq!(marks(&Rating { flag: Flag::Reject, ..Rating::default() }, &stars), vec![Mark::Reject]);
    }

    #[test]
    fn keep_mode_rings_appear_only_after_a_decision() {
        let keep = keep_mode();
        assert_eq!(ring(&Rating::default(), &keep), None);
        assert_eq!(ring(&Rating { keep: true, ..Rating::default() }, &keep), Some(theme::GREEN));
        assert_eq!(ring(&Rating { flag: Flag::Reject, ..Rating::default() }, &keep), Some(theme::RED));
        assert_eq!(ring(&Rating::stars(5), &GeneralSettings::default()), None, "stars mode has no rings");
    }

    #[test]
    fn the_counts_leave_out_what_is_zero() {
        let mut counts = HashMap::new();
        counts.insert(Tier::Keep, 2);
        counts.insert(Tier::Unrated, 5);
        assert_eq!(tier_line(&counts), "2 kept   5 unrated");
        counts.insert(Tier::Rejected, 1);
        assert_eq!(tier_line(&counts), "2 kept   1 rejected   5 unrated");
    }
}
