//! Plays mode: neighbouring bursts merged into plays.
//!
//! [`batch_mode`] runs the burst batcher first, then [`merge_into_plays`] joins adjacent bursts
//! that belong to the same moment. A play is snap to whistle plus the celebration right after;
//! sideline, crowd and band shots between plays stay small batches of their own.

use std::collections::{HashMap, HashSet};

use firstcut_types::{BatchingMode, effective_time_ms, time_is_fallback};

use super::signals::PairSignals;
use super::visual::distance;
use super::{Batch, BatchId, BatchOutcome, BatchParams, FOCAL_FULL_STOPS, Photo, PhotoId, VisualSig, batch_with};

/// How [`merge_into_plays`] weighs the evidence for joining two neighbouring bursts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayParams {
    /// Bursts further apart than this are never one play.
    pub max_gap_ms: i64,
    /// A play is never longer than this. Each join looks only at the two photos beside it, so an
    /// even stream of photos (warm-ups, portraits) would else chain into one batch without end.
    pub max_play_ms: i64,
    /// A gap of `max_gap_ms / gap_scale` already counts in full against joining.
    pub gap_scale: f32,
    pub weight_gap: f32,
    pub weight_focal: f32,
    pub weight_orientation: f32,
    /// Counted only when both photos at the join have a signature.
    pub weight_visual: f32,
    /// Join when the weighted score is below this.
    pub merge_threshold: f32,
}

impl Default for PlayParams {
    fn default() -> Self {
        Self {
            max_gap_ms: 60_000,
            max_play_ms: 60_000,
            gap_scale: 3.0,
            weight_gap: 0.5,
            weight_focal: 0.2,
            weight_orientation: 0.1,
            weight_visual: 0.2,
            merge_threshold: 0.5,
        }
    }
}

/// The batches for one mode. `Bursts` is [`batch_with`] unchanged.
#[must_use]
pub fn batch_mode<P: Photo>(
    photos: &[P],
    sigs: &HashMap<PhotoId, VisualSig>,
    frozen: &[Batch],
    params: BatchParams,
    play: PlayParams,
    mode: BatchingMode,
) -> BatchOutcome {
    let mut outcome = batch_with(photos, sigs, frozen, params);
    if mode == BatchingMode::Plays {
        outcome.batches = merge_into_plays(&outcome.batches, photos, sigs, frozen, play);
    }
    outcome
}

/// Merges runs of neighbouring bursts into plays. `bursts` is in capture order, as the burst
/// batcher returns it. A burst that holds a photo of a `frozen` batch is never merged.
#[must_use]
pub fn merge_into_plays<P: Photo>(
    bursts: &[Batch],
    photos: &[P],
    sigs: &HashMap<PhotoId, VisualSig>,
    frozen: &[Batch],
    play: PlayParams,
) -> Vec<Batch> {
    let by_id: HashMap<PhotoId, &P> = photos.iter().map(|photo| (photo.id(), photo)).collect();
    let frozen: HashSet<PhotoId> = frozen.iter().flat_map(|batch| batch.photo_ids.iter().copied()).collect();
    let is_frozen = |batch: &Batch| batch.photo_ids.iter().any(|id| frozen.contains(id));

    let mut plays: Vec<Batch> = Vec::with_capacity(bursts.len());
    let mut previous_frozen = false;
    for burst in bursts {
        let burst_frozen = is_frozen(burst);
        let joins = !burst_frozen
            && !previous_frozen
            && plays.last().is_some_and(|open| {
                boundary(open, burst, &by_id).is_some_and(|(left, right)| same_play(left, right, sigs, play))
                    && span_ms(open, burst, &by_id).is_some_and(|span| span <= play.max_play_ms)
            });
        previous_frozen = burst_frozen;
        match plays.last_mut() {
            Some(open) if joins => {
                open.photo_ids.extend_from_slice(&burst.photo_ids);
                open.provisional |= burst.provisional;
            }
            _ => {
                let id = burst.photo_ids.first().map_or(burst.id, |first| BatchId(first.0));
                plays.push(Batch { id, ..burst.clone() });
            }
        }
    }
    for (index, batch) in (0u32..).zip(plays.iter_mut()) {
        batch.index = index;
    }
    plays
}

/// The two photos on either side of a possible join.
fn boundary<'a, P>(left: &Batch, right: &Batch, by_id: &HashMap<PhotoId, &'a P>) -> Option<(&'a P, &'a P)> {
    Some((*by_id.get(left.photo_ids.last()?)?, *by_id.get(right.photo_ids.first()?)?))
}

/// The time from the first photo of `left` to the last one of `right`.
fn span_ms<P: Photo>(left: &Batch, right: &Batch, by_id: &HashMap<PhotoId, &P>) -> Option<i64> {
    let start = effective_time_ms(*by_id.get(left.photo_ids.first()?)?)?;
    let end = effective_time_ms(*by_id.get(right.photo_ids.last()?)?)?;
    Some(end.saturating_sub(start))
}

fn same_play<P: Photo>(left: &P, right: &P, sigs: &HashMap<PhotoId, VisualSig>, play: PlayParams) -> bool {
    // No time, no claim: two bursts with an unknown gap stay apart. A file date is a guess, and a
    // copy gives a whole card one minute, so it joins nothing either (REV-63).
    if time_is_fallback(left) || time_is_fallback(right) {
        return false;
    }
    let (Some(end), Some(start)) = (effective_time_ms(left), effective_time_ms(right)) else {
        return false;
    };
    let gap_ms = start.saturating_sub(end);
    if gap_ms > play.max_gap_ms {
        return false;
    }
    let signals = PairSignals::compute(left, right);
    let focal = signals.focal_stops / FOCAL_FULL_STOPS;
    // A full stop of zoom is a new composition, whatever the other evidence says.
    if focal >= 1.0 {
        return false;
    }
    let gap = (gap_ms as f32 / (play.max_gap_ms as f32 / play.gap_scale)).clamp(0.0, 1.0);
    let orientation = if signals.orientation_changed { 1.0 } else { 0.0 };

    let mut score = gap * play.weight_gap + focal * play.weight_focal + orientation * play.weight_orientation;
    let mut weight = play.weight_gap + play.weight_focal + play.weight_orientation;
    if let (Some(a), Some(b)) = (sigs.get(&left.id()), sigs.get(&right.id())) {
        score += distance(a, b).combined * play.weight_visual;
        weight += play.weight_visual;
    }
    score / weight < play.merge_threshold
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::view::mock::MockPhoto;

    fn burst(ids: &[u64], index: u32) -> Batch {
        Batch { id: BatchId(ids[0]), index, photo_ids: ids.iter().map(|&n| PhotoId(n)).collect(), provisional: false }
    }

    /// Two bursts of two frames; the second starts `gap_ms` after the first ends.
    fn two_bursts(gap_ms: i64) -> (Vec<MockPhoto>, Vec<Batch>) {
        let photos = vec![MockPhoto::frame(1, 0), MockPhoto::frame(2, 200), MockPhoto::frame(3, 200 + gap_ms), MockPhoto::frame(4, 400 + gap_ms)];
        (photos, vec![burst(&[1, 2], 0), burst(&[3, 4], 1)])
    }

    fn merge(photos: &[MockPhoto], bursts: &[Batch], frozen: &[Batch]) -> Vec<Batch> {
        merge_into_plays(bursts, photos, &HashMap::new(), frozen, PlayParams::default())
    }

    #[test]
    fn a_three_second_gap_merges_into_one_play() {
        let (photos, bursts) = two_bursts(3_000);
        let out = merge(&photos, &bursts, &[]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].photo_ids.len(), 4);
        assert_eq!((out[0].id, out[0].index), (BatchId(1), 0));
    }

    #[test]
    fn a_forty_five_second_gap_stays_split() {
        let (photos, bursts) = two_bursts(45_000);
        assert_eq!(merge(&photos, &bursts, &[]), bursts);
    }

    #[test]
    fn a_one_stop_focal_change_keeps_bursts_apart() {
        let (mut photos, bursts) = two_bursts(1_000);
        photos[2] = photos[2].clone().focal(400.0);
        photos[3] = photos[3].clone().focal(400.0);
        assert_eq!(merge(&photos, &bursts, &[]).len(), 2);
    }

    #[test]
    fn photos_without_a_time_stay_apart() {
        let (mut photos, bursts) = two_bursts(1_000);
        photos[2] = photos[2].clone().without_capture_time();
        assert_eq!(merge(&photos, &bursts, &[]).len(), 2);
    }

    #[test]
    fn frozen_batches_are_never_merged_from_either_side() {
        let (photos, bursts) = two_bursts(3_000);
        assert_eq!(merge(&photos, &bursts, &bursts[1..]).len(), 2);
        assert_eq!(merge(&photos, &bursts, &bursts[..1]).len(), 2);
    }

    #[test]
    fn a_visited_play_stays_whole_in_either_mode() {
        let (photos, _) = two_bursts(3_000);
        let play = burst(&[1, 2, 3, 4], 0);
        for mode in [BatchingMode::Plays, BatchingMode::Bursts] {
            let out = batch_mode(&photos, &HashMap::new(), std::slice::from_ref(&play), BatchParams::default(), PlayParams::default(), mode);
            assert_eq!(out.batches.len(), 1, "{mode}");
            assert_eq!(out.batches[0].photo_ids, play.photo_ids, "{mode}");
        }
    }

    #[test]
    fn a_chain_of_bursts_becomes_one_play_and_later_ones_are_renumbered() {
        let photos: Vec<MockPhoto> =
            [(1, 0), (2, 4_000), (3, 8_000), (4, 60_000), (5, 63_000)].iter().map(|&(id, ms)| MockPhoto::frame(id, ms)).collect();
        let bursts: Vec<Batch> = (1..=5).map(|id| burst(&[id], id as u32 - 1)).collect();
        let sizes: Vec<(u32, usize)> = merge(&photos, &bursts, &[]).iter().map(|b| (b.index, b.photo_ids.len())).collect();
        assert_eq!(sizes, vec![(0, 3), (1, 2)]);
    }

    #[test]
    fn bursts_mode_equals_the_burst_batcher() {
        let (photos, _) = two_bursts(3_000);
        let sigs = HashMap::new();
        let plain = batch_with(&photos, &sigs, &[], BatchParams::default());
        let out = batch_mode(&photos, &sigs, &[], BatchParams::default(), PlayParams::default(), BatchingMode::Bursts);
        assert_eq!(out.batches, plain.batches);
    }

    #[test]
    fn an_empty_shoot_has_no_plays() {
        assert!(merge(&[], &[], &[]).is_empty());
    }

    /// Twenty copies on a card can carry file dates a few seconds apart. That is no play.
    #[test]
    fn a_file_date_joins_nothing() {
        let (photos, bursts) = two_bursts(8_000);
        assert_eq!(merge(&photos, &bursts, &[]).len(), 1, "real capture times this close are one play");
        let dated: Vec<MockPhoto> = photos.into_iter().map(|photo| MockPhoto { mtime_ms: photo.capture_ms, capture_ms: None, ..photo }).collect();
        assert_eq!(merge(&dated, &bursts, &[]).len(), 2);
    }

    /// Portraits, one each 11 seconds for an hour: each pair is close enough to join, the hour is
    /// not one play.
    #[test]
    fn a_steady_stream_of_photos_is_not_one_play() {
        let photos: Vec<MockPhoto> = (0..327).map(|n| MockPhoto::frame(n + 1, n as i64 * 11_000)).collect();
        let out = batch_mode(&photos, &HashMap::new(), &[], BatchParams::default(), PlayParams::default(), BatchingMode::Plays);
        assert_eq!(out.batches.iter().map(|batch| batch.photo_ids.len()).max(), Some(6), "six photos in 55 seconds");
        assert_eq!(out.batches.iter().map(|batch| batch.photo_ids.len()).sum::<usize>(), 327);
    }
}
