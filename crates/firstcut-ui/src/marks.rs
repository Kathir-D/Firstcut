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
        // A reject wins. An older session can hold both.
        RatingMode::KeepNotKeep if rating.keep && !rating.is_rejected() => marks.push(Mark::Keep),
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
            theme::paint_icon(painter, pos2(left + width / 2.0, at.y), glyph, size, color);
        };
        match mark {
            Mark::Stars(count) => {
                for index in 0..*count {
                    let centre = pos2(left + star * (f32::from(index) + 0.5), at.y);
                    theme::paint_icon(painter, centre, icon::STAR, size, theme::TEXT);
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

/// The word for a photo that still waits for a decision. Keep mode does not say "unrated": the
/// photo can have stars from Stars mode that are too few for a keep.
pub(crate) fn undecided(mode: RatingMode) -> &'static str {
    match mode {
        RatingMode::Stars => "Unrated",
        RatingMode::KeepNotKeep => "Not marked",
    }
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
        (RatingMode::KeepNotKeep, _) if rating.keep && !rating.is_rejected() => parts.push(String::from("Keep")),
        _ if parts.is_empty() && (mode == RatingMode::KeepNotKeep || rating.stars == 0) => parts.push(String::from(undecided(mode))),
        (RatingMode::Stars, 1) => parts.push(String::from("1 star")),
        (RatingMode::Stars, stars) if stars > 1 => parts.push(format!("{stars} stars")),
        _ => {}
    }
    if let Some(label) = rating.label {
        parts.push(format!("{} label", label.as_str()));
    }
    parts.join(", ")
}

/// The picked photos that Finish does not keep. A pick alone is not a keep, so the counts and the
/// Finish sheet name these photos instead of calling them unrated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Picks {
    /// Picked, and nothing else said about them.
    pub(crate) unrated: usize,
    pub(crate) not_kept: usize,
}

impl Picks {
    pub(crate) fn of<'a>(ratings: impl Iterator<Item = &'a Rating>, settings: &GeneralSettings) -> Self {
        let mut picks = Self::default();
        for rating in ratings.filter(|rating| rating.flag == Flag::Pick) {
            let tier = rating.tier_at(settings.rating_mode, settings.keep_stars);
            picks.unrated += usize::from(tier == Tier::Unrated);
            picks.not_kept += usize::from(tier != Tier::Keep);
        }
        picks
    }

    /// The warning for the Finish sheet, or `None` when Finish keeps every pick.
    pub(crate) fn warning(self, settings: &GeneralSettings) -> Option<String> {
        let (verb, count) = match self.not_kept {
            0 => return None,
            1 => (("is", "It counts"), 1),
            many => (("are", "They count"), many),
        };
        let photos = theme::plural(count, "picked photo");
        Some(match settings.rating_mode {
            RatingMode::Stars => match firstcut_types::clamp_keep_stars(settings.keep_stars) {
                5 => format!("{photos} {} not rated 5 stars. {} as not kept.", verb.0, verb.1),
                keep => format!("{photos} {} not rated {keep} stars or more. {} as not kept.", verb.0, verb.1),
            },
            RatingMode::KeepNotKeep => format!("{photos} {} not marked as a keep. {} as not kept.", verb.0, verb.1),
        })
    }
}

/// The shoot's counts for the status line. A count of zero is left out, except what is still to
/// do. The photos rated below a keep are one number, in stars, because stars are what the user gave.
pub(crate) fn tier_line(counts: &HashMap<Tier, usize>, picks: Picks, settings: &GeneralSettings) -> String {
    let get = |tier: Tier| counts.get(&tier).copied().unwrap_or(0);
    let under = format!("under {} stars", firstcut_types::clamp_keep_stars(settings.keep_stars));
    let counted = [
        (get(Tier::Keep), "kept"),
        (get(Tier::Good) + get(Tier::Maybe), under.as_str()),
        (get(Tier::Rejected), "rejected"),
        (picks.unrated, "picked"),
    ];
    let mut parts: Vec<String> = counted.into_iter().filter(|(count, _)| *count > 0).map(|(count, word)| format!("{count} {word}")).collect();
    let left = get(Tier::Unrated).saturating_sub(picks.unrated);
    parts.push(format!("{left} {}", undecided(settings.rating_mode).to_lowercase()));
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
        assert_eq!(rating_summary(&Rating::default(), &keep), "Not marked");
        assert_eq!(rating_summary(&Rating { stars: 2, ..Rating::default() }, &keep), "Not marked");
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
        let both = Rating { flag: Flag::Reject, ..Rating::stars(5) };
        assert_eq!(marks(&both, &keep), vec![Mark::Reject], "one answer for each photo");
        assert_eq!(rating_summary(&both, &keep), "Rejected");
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
        let stars = GeneralSettings::default();
        assert_eq!(tier_line(&counts, Picks::default(), &stars), "2 kept   5 unrated");
        counts.insert(Tier::Rejected, 1);
        assert_eq!(tier_line(&counts, Picks::default(), &stars), "2 kept   1 rejected   5 unrated");
        assert_eq!(tier_line(&counts, Picks { unrated: 3, not_kept: 4 }, &stars), "2 kept   1 rejected   3 picked   2 unrated");
        counts.insert(Tier::Good, 1);
        counts.insert(Tier::Maybe, 2);
        assert_eq!(tier_line(&counts, Picks::default(), &stars), "2 kept   3 under 4 stars   1 rejected   5 unrated");
    }

    #[test]
    fn a_pick_that_finish_does_not_keep_is_named() {
        let stars = GeneralSettings::default();
        let pick = |stars: u8| Rating { stars, flag: Flag::Pick, ..Rating::default() };
        let ratings = [pick(0), pick(2), pick(4), Rating::stars(5), Rating::default()];
        let picks = Picks::of(ratings.iter(), &stars);
        assert_eq!(picks, Picks { unrated: 1, not_kept: 2 });
        assert_eq!(picks.warning(&stars).as_deref(), Some("2 picked photos are not rated 4 stars or more. They count as not kept."));
        let one = Picks { unrated: 1, not_kept: 1 };
        assert_eq!(one.warning(&keep_mode()).as_deref(), Some("1 picked photo is not marked as a keep. It counts as not kept."));
        assert_eq!(Picks::of([pick(4)].iter(), &stars).warning(&stars), None);
    }
}
