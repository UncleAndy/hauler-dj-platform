//! Automatic playlist construction over the Detailed measurements.
//!
//! The generator is deliberately conservative: a track whose two mood opinions disagree is never
//! selected, and a track without a Detailed row is never invented. What remains is filtered by the
//! request and then ordered as a short set: the first track is the closest to the requested key,
//! tempo and energy, and every next track prefers a compatible Camelot key, a nearby tempo and the
//! requested energy.
//!
//! This is a core, not a UI. `Index::playlist_create_from_plan` writes the result through the same
//! playlist methods the shell already uses, so a caller can preview a `Plan` before saving it.

use std::path::PathBuf;

use crate::index::{DetailedQuery, DetailedRow, Index, IndexError, PlaylistTrackRow};
use crate::meta::MoodStatus;

/// What the DJ asks the generator for.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanRequest {
    /// Folders to search; empty means the whole collection.
    pub roots: Vec<PathBuf>,
    /// Text over artist, album and title.
    pub search: Option<String>,
    /// Preferred tempo, BPM.
    pub bpm: Option<f32>,
    /// How far from `bpm` a track may sit.
    pub bpm_spread: f32,
    /// Preferred energy, 0…1.
    pub energy: Option<f32>,
    /// How far from `energy` a track may sit.
    pub energy_spread: f32,
    /// CLAP2 labels to keep; empty means any.
    pub moods: Vec<String>,
    /// Highest vocal share; `None` means any.
    pub vocal_max: Option<f32>,
    /// Keep only tracks whose two mood opinions agree.
    pub require_agreement: bool,
    /// Prefer a clean intro for the first track.
    pub clean_intro: bool,
    /// Prefer a clean outro for the closing track.
    pub clean_outro: bool,
    /// How many tracks to select at most.
    pub length: usize,
    /// A Camelot key to start from, e.g. `8A`.
    pub start_key: Option<String>,
    /// Loudness range, LU.
    pub lra_min: Option<f32>,
    pub lra_max: Option<f32>,
    /// Onsets per second.
    pub onset_min: Option<f32>,
    pub onset_max: Option<f32>,
    /// Low-band onset strength.
    pub bass_min: Option<f32>,
    pub bass_max: Option<f32>,
    /// Danceability proxy.
    pub danceability_min: Option<f32>,
    pub danceability_max: Option<f32>,
    /// The DJ's rating.
    pub rating_min: Option<u8>,
    pub rating_max: Option<u8>,
    /// Release year.
    pub year_min: Option<i64>,
    pub year_max: Option<i64>,
    /// Play count.
    pub play_min: Option<u64>,
    pub play_max: Option<u64>,
    /// Useful length in seconds.
    pub duration_min: Option<f32>,
    pub duration_max: Option<f32>,
    /// Grid confidence.
    pub tempo_confidence_min: Option<f32>,
    /// Key confidence.
    pub key_confidence_min: Option<f32>,
    /// Backing share of vocals.
    pub backing_min: Option<f32>,
    pub backing_max: Option<f32>,
    /// Mean vocal activity over 64 bar positions.
    pub vocal_activity_max: Option<f32>,
    /// Any of these styles.
    pub genres: Vec<String>,
    /// Prefer tracks whose tempo is one number over `↗/↘/~` tracks.
    pub bpm_trend_bonus: bool,
    /// Preferred timbre vector, when the caller has one.
    pub timbre_target: Option<Vec<f32>>,
    /// Preferred stem balance, in drums/bass/other/vocals/guitar/piano order.
    pub stem_target: Option<[f32; 6]>,
    /// Preferred low/mid/high balance.
    pub band_target: Option<[f32; 3]>,
    /// Preferred energy arc in 32 bar positions.
    pub energy_curve_target: Option<Vec<f32>>,
    /// Desired energy by elapsed playlist time. If non-empty, this uses the v1 80/10/10 score.
    pub energy_segments: Vec<EnergySegment>,
    /// Hard lower bound for the sum of track durations, in seconds.
    pub duration_min_seconds: Option<f64>,
    /// Hard upper bound for the sum of track durations, in seconds.
    pub duration_max_seconds: Option<f64>,
    /// Fingerprint to pin as the first track; it must pass the same candidate filters.
    pub start_fingerprint: Option<String>,
}

/// A piecewise-constant energy target on the playlist timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnergySegment {
    /// Length of this segment, in seconds.
    pub duration_seconds: f64,
    /// Relative energy from 0.0 to 1.0.
    pub energy: f32,
}

impl Default for PlanRequest {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            search: None,
            bpm: None,
            bpm_spread: 6.0,
            energy: None,
            energy_spread: 0.15,
            moods: Vec::new(),
            vocal_max: None,
            require_agreement: true,
            clean_intro: false,
            clean_outro: false,
            length: 20,
            start_key: None,
            lra_min: None,
            lra_max: None,
            onset_min: None,
            onset_max: None,
            bass_min: None,
            bass_max: None,
            danceability_min: None,
            danceability_max: None,
            rating_min: None,
            rating_max: None,
            year_min: None,
            year_max: None,
            play_min: None,
            play_max: None,
            duration_min: None,
            duration_max: None,
            tempo_confidence_min: None,
            key_confidence_min: None,
            backing_min: None,
            backing_max: None,
            vocal_activity_max: None,
            genres: Vec::new(),
            bpm_trend_bonus: true,
            timbre_target: None,
            stem_target: None,
            band_target: None,
            energy_curve_target: None,
            energy_segments: Vec::new(),
            duration_min_seconds: None,
            duration_max_seconds: None,
            start_fingerprint: None,
        }
    }
}

/// The result of one planning pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    /// Tracks in play order.
    pub tracks: Vec<DetailedRow>,
    /// How many rows the index offered.
    pub considered: usize,
    /// Rows dropped because CLAP2 and the proxy disagreed.
    pub skipped_uncertain: usize,
    /// Rows dropped by tempo, energy, mood, vocal or missing measurements.
    pub skipped_filter: usize,
    /// Sum of the selected tracks' useful durations, in seconds.
    pub duration_seconds: f64,
    /// Whether the selected duration satisfies every requested hard bound.
    pub satisfies_duration_bounds: bool,
}

/// Filter and order a set of Detailed rows without touching the database.
pub fn plan(rows: &[DetailedRow], request: &PlanRequest) -> Plan {
    let wanted_key = request.start_key.as_deref().and_then(Camelot::parse);
    let mut candidates = Vec::new();
    let mut skipped_uncertain = 0;
    let mut skipped_filter = 0;
    for row in rows {
        match row.mood_status() {
            MoodStatus::Uncertain => {
                skipped_uncertain += 1;
                continue;
            }
            MoodStatus::NoOpinion if request.require_agreement => {
                skipped_uncertain += 1;
                continue;
            }
            _ => {}
        }
        if request.require_agreement && row.mood_status() != MoodStatus::Agreed {
            skipped_uncertain += 1;
            continue;
        }
        if let Some(bpm) = request.bpm {
            match row.bpm {
                Some(actual) if (actual as f32 - bpm).abs() <= request.bpm_spread => {}
                _ => {
                    skipped_filter += 1;
                    continue;
                }
            }
        }
        if let Some(energy) = request.energy {
            match row.energy {
                Some(actual) if (actual - energy).abs() <= request.energy_spread => {}
                _ => {
                    skipped_filter += 1;
                    continue;
                }
            }
        }
        if let Some(max) = request.vocal_max
            && let Some(vocal) = row.vocal_score
            && vocal > max
        {
            skipped_filter += 1;
            continue;
        }
        if !range_ok(row.lra, request.lra_min, request.lra_max)
            || !range_ok(row.onset_density, request.onset_min, request.onset_max)
            || !range_ok(row.bass_punch, request.bass_min, request.bass_max)
            || !range_ok(
                row.danceability,
                request.danceability_min,
                request.danceability_max,
            )
            || !range_ok(Some(row.rating), request.rating_min, request.rating_max)
            || !range_ok(row.year, request.year_min, request.year_max)
            || !range_ok(Some(row.play_count), request.play_min, request.play_max)
            || !range_ok(
                row.useful_seconds().map(|value| value as f32),
                request.duration_min,
                request.duration_max,
            )
            || !range_ok(row.tempo_confidence, request.tempo_confidence_min, None)
            || !range_ok(row.key_confidence, request.key_confidence_min, None)
            || !range_ok(row.backing_score, request.backing_min, request.backing_max)
        {
            skipped_filter += 1;
            continue;
        }
        if let Some(max) = request.vocal_activity_max {
            let mean = row
                .vocal_activity
                .as_ref()
                .filter(|values| !values.is_empty())
                .map(|values| values.iter().sum::<f32>() / values.len() as f32)
                .unwrap_or(0.0);
            if mean > max {
                skipped_filter += 1;
                continue;
            }
        }
        if !request.genres.is_empty()
            && !row.genres.split(',').any(|genre| {
                request
                    .genres
                    .iter()
                    .any(|wanted| wanted.eq_ignore_ascii_case(genre.trim()))
            })
        {
            skipped_filter += 1;
            continue;
        }
        if !request.moods.is_empty() {
            let wanted = row
                .mood_clap2_label
                .as_deref()
                .map(|label| {
                    request
                        .moods
                        .iter()
                        .any(|mood| mood.eq_ignore_ascii_case(label))
                })
                .unwrap_or(false);
            if !wanted {
                skipped_filter += 1;
                continue;
            }
        }
        candidates.push(row.clone());
    }

    let bounded = request.duration_min_seconds.is_some() || request.duration_max_seconds.is_some();
    let invalid_duration_bounds = request
        .duration_min_seconds
        .is_some_and(|value| !value.is_finite() || value < 0.0)
        || request
            .duration_max_seconds
            .is_some_and(|value| !value.is_finite() || value <= 0.0)
        || matches!(
            (request.duration_min_seconds, request.duration_max_seconds),
            (Some(min), Some(max)) if min > max
        );
    let invalid_energy_segments = request.energy_segments.iter().any(|segment| {
        !segment.duration_seconds.is_finite()
            || segment.duration_seconds <= 0.0
            || !segment.energy.is_finite()
            || !(0.0..=1.0).contains(&segment.energy)
    });
    if invalid_duration_bounds || invalid_energy_segments {
        skipped_filter += candidates.len();
        candidates.clear();
    }
    if bounded {
        let before = candidates.len();
        candidates.retain(|candidate| {
            candidate
                .useful_seconds()
                .is_some_and(|seconds| seconds.is_finite() && seconds > 0.0)
        });
        skipped_filter += before - candidates.len();
    }

    let mut selected: Vec<DetailedRow> = Vec::new();
    let mut pinned_missing = false;
    if let Some(fingerprint) = request.start_fingerprint.as_deref() {
        if let Some(position) = candidates
            .iter()
            .position(|candidate| candidate.fingerprint == fingerprint)
        {
            let pinned = candidates.remove(position);
            let pinned_duration = pinned.useful_seconds().unwrap_or(0.0);
            if request
                .duration_max_seconds
                .is_none_or(|maximum| pinned_duration <= maximum)
            {
                selected.push(pinned);
            } else {
                pinned_missing = true;
                skipped_filter += 1;
            }
        } else {
            pinned_missing = true;
            skipped_filter += 1;
        }
    }

    while selected.len() < request.length && !candidates.is_empty() {
        let elapsed = selected
            .iter()
            .filter_map(DetailedRow::useful_seconds)
            .sum::<f64>();
        if request
            .duration_min_seconds
            .is_some_and(|minimum| elapsed >= minimum)
        {
            break;
        }
        let current = selected.last().and_then(camelot_of);
        let current_bpm = selected.last().and_then(|row| row.bpm);
        let mut best: Option<(usize, f32)> = None;
        for (index, candidate) in candidates.iter().enumerate() {
            let duration = candidate.useful_seconds().unwrap_or(0.0);
            if request
                .duration_max_seconds
                .is_some_and(|maximum| elapsed + duration > maximum)
            {
                continue;
            }
            let candidate_score = if request.energy_segments.is_empty() {
                score(candidate, current, wanted_key, selected.is_empty(), request)
            } else {
                timeline_score(candidate, current, current_bpm, elapsed, request)
            };
            if best.is_none_or(|(_, best_score)| candidate_score > best_score) {
                best = Some((index, candidate_score));
            }
        }
        let Some((best, _)) = best else {
            break;
        };
        selected.push(candidates.remove(best));
    }

    // A clean outro is a property of the closing track, not a bonus that every candidate earns.
    if request.clean_outro
        && selected.len() > 1
        && let Some(clean) = selected
            .iter()
            .skip(1)
            .position(|track| track.clean_outro == Some(true))
            .map(|index| index + 1)
    {
        let last = selected.len() - 1;
        selected.swap(clean, last);
    }

    let duration_seconds = selected
        .iter()
        .filter_map(DetailedRow::useful_seconds)
        .sum::<f64>();
    let satisfies_duration_bounds = !invalid_duration_bounds
        && !invalid_energy_segments
        && !pinned_missing
        && request
            .duration_min_seconds
            .is_none_or(|minimum| duration_seconds >= minimum)
        && request
            .duration_max_seconds
            .is_none_or(|maximum| duration_seconds <= maximum);
    Plan {
        tracks: selected,
        considered: rows.len(),
        skipped_uncertain,
        skipped_filter,
        duration_seconds,
        satisfies_duration_bounds,
    }
}

fn timeline_score(
    candidate: &DetailedRow,
    current_key: Option<Camelot>,
    current_bpm: Option<f64>,
    elapsed_seconds: f64,
    request: &PlanRequest,
) -> f32 {
    let energy = timeline_energy_score(candidate, elapsed_seconds, &request.energy_segments);
    let bpm = match (current_bpm, candidate.bpm) {
        (Some(from), Some(to)) => (1.0 - ((to - from).abs() as f32 / 6.0)).clamp(0.0, 1.0),
        _ => 0.5,
    };
    let key = if current_key.is_some() {
        key_score(current_key, camelot_of(candidate))
    } else {
        0.5
    };
    0.80 * energy + 0.10 * bpm + 0.10 * key
}

fn timeline_energy_score(
    candidate: &DetailedRow,
    elapsed_seconds: f64,
    segments: &[EnergySegment],
) -> f32 {
    let Some(curve) = candidate
        .energy_curve
        .as_deref()
        .filter(|curve| !curve.is_empty())
    else {
        return 0.5;
    };
    let duration = candidate.useful_seconds().unwrap_or(0.0);
    if duration <= 0.0 || segments.is_empty() {
        return 0.5;
    }
    let distance = curve
        .iter()
        .enumerate()
        .map(|(index, actual)| {
            let fraction = if curve.len() == 1 {
                0.0
            } else {
                index as f64 / (curve.len() - 1) as f64
            };
            let target = target_energy_at(segments, elapsed_seconds + duration * fraction);
            (actual - target).abs()
        })
        .sum::<f32>()
        / curve.len() as f32;
    (1.0 - distance).clamp(0.0, 1.0)
}

fn target_energy_at(segments: &[EnergySegment], elapsed_seconds: f64) -> f32 {
    let mut elapsed = 0.0;
    for segment in segments {
        elapsed += segment.duration_seconds;
        if elapsed_seconds < elapsed {
            return segment.energy;
        }
    }
    segments.last().map_or(0.5, |segment| segment.energy)
}

/// How well one candidate follows the current track.
fn score(
    candidate: &DetailedRow,
    current: Option<Camelot>,
    wanted_key: Option<Camelot>,
    first: bool,
    request: &PlanRequest,
) -> f32 {
    let mut total = 0.0_f32;
    if let Some(current) = current {
        total += 0.55 * key_score(Some(current), camelot_of(candidate));
    } else {
        total += 0.35 * key_score(wanted_key, camelot_of(candidate));
    }
    let bpm_score = match (request.bpm, candidate.bpm) {
        (Some(target), Some(actual)) => {
            (1.0 - (actual as f32 - target).abs() / request.bpm_spread.max(1.0)).clamp(0.0, 1.0)
        }
        _ => 0.5,
    };
    total += 0.25 * bpm_score;
    let target = request.energy.unwrap_or(0.5);
    let energy_score = candidate
        .energy
        .map(|energy| (1.0 - (energy - target).abs()).clamp(0.0, 1.0))
        .unwrap_or(0.5);
    total += 0.20 * energy_score;
    if first && request.clean_intro && candidate.clean_intro == Some(true) {
        total += 0.15;
    }
    if !first && request.clean_outro && candidate.clean_outro == Some(true) && request.length > 1 {
        total += 0.05;
    }
    if request.bpm_trend_bonus && candidate.bpm_trend.is_empty() {
        total += 0.03;
    }
    let mut vector_weight = 0.0_f32;
    let mut vector_score = 0.0_f32;
    if let Some(target) = &request.timbre_target {
        vector_weight += 0.10;
        vector_score += 0.10 * vector_similarity(target, candidate.timbre_vec.as_deref());
    }
    if let Some(target) = &request.stem_target {
        vector_weight += 0.08;
        vector_score += 0.08
            * vector_similarity(
                target,
                candidate
                    .stem_balance
                    .as_ref()
                    .map(|values| values.as_slice()),
            );
    }
    if let Some(target) = &request.band_target {
        vector_weight += 0.05;
        vector_score += 0.05
            * vector_similarity(
                target,
                candidate
                    .band_balance
                    .as_ref()
                    .map(|values| values.as_slice()),
            );
    }
    if let Some(target) = &request.energy_curve_target {
        vector_weight += 0.12;
        vector_score += 0.12 * curve_similarity(target, candidate.energy_curve.as_deref());
    }
    if vector_weight > 0.0 {
        total += vector_score;
    }
    total
}

fn range_ok<T: PartialOrd + Copy>(value: Option<T>, min: Option<T>, max: Option<T>) -> bool {
    if min.is_none() && max.is_none() {
        return true;
    }
    let Some(value) = value else {
        return false;
    };
    min.is_none_or(|min| value >= min) && max.is_none_or(|max| value <= max)
}

fn vector_similarity(target: &[f32], candidate: Option<&[f32]>) -> f32 {
    let Some(candidate) = candidate else {
        return 0.0;
    };
    if target.len() != candidate.len() || target.is_empty() {
        return 0.0;
    }
    let distance = target
        .iter()
        .zip(candidate)
        .map(|(left, right)| (left - right).abs())
        .sum::<f32>()
        / target.len() as f32;
    (1.0 - distance).clamp(0.0, 1.0)
}

fn curve_similarity(target: &[f32], candidate: Option<&[f32]>) -> f32 {
    let Some(candidate) = candidate else {
        return 0.0;
    };
    if target.len() != candidate.len() || target.is_empty() {
        return 0.0;
    }
    let mean_a = target.iter().sum::<f32>() / target.len() as f32;
    let mean_b = candidate.iter().sum::<f32>() / candidate.len() as f32;
    let mut covariance = 0.0;
    let mut variance_a = 0.0;
    let mut variance_b = 0.0;
    for (a, b) in target.iter().zip(candidate) {
        let da = a - mean_a;
        let db = b - mean_b;
        covariance += da * db;
        variance_a += da * da;
        variance_b += db * db;
    }
    if variance_a <= f32::EPSILON || variance_b <= f32::EPSILON {
        return 0.0;
    }
    ((covariance / (variance_a * variance_b).sqrt() + 1.0) / 2.0).clamp(0.0, 1.0)
}

/// How well two Camelot keys sit together.
fn key_score(from: Option<Camelot>, to: Option<Camelot>) -> f32 {
    let (Some(from), Some(to)) = (from, to) else {
        return 0.25;
    };
    if from.number == to.number && from.side == to.side {
        return 1.0;
    }
    if from.number == to.number {
        return 0.8;
    }
    let step = from.number.abs_diff(to.number);
    let step = step.min(12 - step);
    match (step, from.side == to.side) {
        (1, true) => 0.7,
        (1, false) => 0.45,
        _ => 0.05,
    }
}

/// A key on the Camelot wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Camelot {
    number: u8,
    side: char,
}

impl Camelot {
    /// Parse `8A`/`8B` or the Traktor spelling stored in `musical_key` (`5m`/`5d`).
    fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let side = text.chars().last()?.to_ascii_uppercase();
        let number: u8 = text.get(..text.len().checked_sub(1)?)?.parse().ok()?;
        if !(1..=12).contains(&number) {
            return None;
        }
        match side {
            'A' | 'B' => Some(Self { number, side }),
            'D' | 'M' => {
                const TRAKTOR_MAJOR: [u8; 12] = [1, 8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6];
                const TRAKTOR_MINOR: [u8; 12] = [10, 5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3];
                const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
                const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];
                let (table, camelot, side) = if side == 'D' {
                    (&TRAKTOR_MAJOR, &CAMELOT_MAJOR, 'B')
                } else {
                    (&TRAKTOR_MINOR, &CAMELOT_MINOR, 'A')
                };
                let tonic = table.iter().position(|known| *known == number)?;
                Some(Self {
                    number: camelot[tonic],
                    side,
                })
            }
            _ => None,
        }
    }
}

fn camelot_of(row: &DetailedRow) -> Option<Camelot> {
    row.musical_key.as_deref().and_then(Camelot::parse)
}

impl Index {
    /// Plan a playlist from the current index without writing anything.
    pub fn plan_playlist(&self, request: &PlanRequest) -> Result<Plan, IndexError> {
        let mut query = DetailedQuery {
            roots: request.roots.clone(),
            search: request.search.clone(),
            vocal_max: request.vocal_max,
            backing_min: request.backing_min,
            backing_max: request.backing_max,
            lra_min: request.lra_min,
            lra_max: request.lra_max,
            onset_min: request.onset_min,
            onset_max: request.onset_max,
            bass_min: request.bass_min,
            bass_max: request.bass_max,
            danceability_min: request.danceability_min,
            danceability_max: request.danceability_max,
            rating_min: request.rating_min,
            rating_max: request.rating_max,
            year_min: request.year_min,
            year_max: request.year_max,
            play_min: request.play_min,
            play_max: request.play_max,
            duration_min: request.duration_min,
            duration_max: request.duration_max,
            tempo_confidence_min: request.tempo_confidence_min,
            key_confidence_min: request.key_confidence_min,
            genres: request.genres.clone(),
            limit: 1000,
            ..DetailedQuery::default()
        };
        if let Some(bpm) = request.bpm {
            query.bpm_min = Some(bpm - request.bpm_spread);
            query.bpm_max = Some(bpm + request.bpm_spread);
        }
        if let Some(energy) = request.energy {
            query.energy_min = Some(energy - request.energy_spread);
            query.energy_max = Some(energy + request.energy_spread);
        }
        if request.require_agreement {
            query.mood_status = Some(MoodStatus::Agreed);
        }
        let mut rows = Vec::new();
        let mut offset = 0;
        loop {
            query.offset = offset;
            let page = self.detailed_page(&query)?;
            let received = page.rows.len();
            rows.extend(page.rows);
            offset += received;
            if received == 0 || offset >= page.total {
                break;
            }
        }
        Ok(plan(&rows, request))
    }

    /// Plan a playlist and save it as one new playlist in `folder`.
    ///
    /// An empty plan is an error, not an empty playlist: the DJ asked for a set and the index did
    /// not have one, so the caller must say why instead of leaving a nameless empty list.
    pub fn playlist_create_from_plan(
        &mut self,
        name: &str,
        folder: &str,
        request: &PlanRequest,
        now_ms: i64,
    ) -> Result<(i64, Plan), IndexError> {
        let plan = self.plan_playlist(request)?;
        if plan.tracks.is_empty() {
            return Err(IndexError::EmptyPlan);
        }
        let playlist = self.playlist_create(name, folder, now_ms)?;
        let rows: Vec<PlaylistTrackRow> = plan
            .tracks
            .iter()
            .map(|track| PlaylistTrackRow {
                fingerprint: track.fingerprint.clone(),
                path: track.path.clone(),
            })
            .collect();
        self.playlist_set_tracks(playlist, &rows, now_ms)?;
        Ok((playlist, plan))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use super::*;
    use crate::index::{Index, TrackRow};
    use crate::meta::DetailedFeatures;

    fn row(
        fingerprint: &str,
        bpm: f32,
        energy: f32,
        key: &str,
        mood: &str,
        agreed: bool,
    ) -> DetailedRow {
        DetailedRow {
            fingerprint: fingerprint.to_string(),
            path: format!("/music/{fingerprint}.flac"),
            artist: "Artist".to_string(),
            title: fingerprint.to_string(),
            album: "Album".to_string(),
            bpm: Some(f64::from(bpm)),
            musical_key: Some(key.to_string()),
            energy: Some(energy),
            loudness_db: Some(-9.0),
            valence_proxy: Some(0.5),
            arousal: Some(energy),
            vocal_score: Some(0.1),
            drum_onset_density: Some(2.0),
            intro_end_ms: Some(1_000),
            outro_start_ms: Some(3_000),
            lead_score: Some(0.6),
            backing_score: Some(0.4),
            lead_activity: Some(vec![0.6; 64]),
            backing_activity: Some(vec![0.4; 64]),
            valence: Some(0.5),
            harmonic_ratio: Some(0.7),
            clean_intro: Some(true),
            clean_outro: Some(true),
            mood_clap2_label: Some(mood.to_string()),
            mood_clap2_margin: Some(0.2),
            mood_proxy_label: Some(if agreed { mood } else { "sad" }.to_string()),
            mood_agreement: Some(agreed),
            bpm_trend: String::new(),
            tempo_confidence: Some(0.9),
            key_confidence: Some(0.8),
            lra: Some(6.0),
            onset_density: Some(4.0),
            bass_punch: Some(0.5),
            danceability: Some(0.6),
            band_balance: Some([0.3, 0.4, 0.3]),
            timbre_vec: Some(vec![0.0; 32]),
            stem_balance: Some([0.1, 0.2, 0.2, 0.3, 0.1, 0.1]),
            genres: "House".to_string(),
            duration_frames: Some(44_100 * 300),
            sample_rate: Some(44_100),
            start_frame: Some(0),
            stop_frame: Some(44_100 * 300),
            rating: 4,
            year: Some(2024),
            play_count: 3,
            last_played_ms: Some(1_000),
            auto_gain_db: -3.0,
            energy_curve: Some(vec![0.5; 32]),
            vocal_activity: Some(vec![0.2; 64]),
        }
    }

    #[test]
    fn uncertain_rows_never_enter_a_plan() {
        let rows = vec![
            row("a", 128.0, 0.40, "8A", "euphoric", true),
            row("b", 129.0, 0.45, "8B", "euphoric", true),
            row("c", 140.0, 0.90, "9A", "aggressive", true),
            row("d", 128.0, 0.50, "8A", "calm", false),
        ];
        let plan = plan(
            &rows,
            &PlanRequest {
                bpm: Some(128.0),
                bpm_spread: 2.0,
                energy: Some(0.40),
                energy_spread: 0.20,
                length: 10,
                ..PlanRequest::default()
            },
        );
        assert_eq!(
            plan.tracks
                .iter()
                .map(|track| track.fingerprint.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(plan.skipped_uncertain, 1);
        assert_eq!(plan.skipped_filter, 1);
    }

    #[test]
    fn the_wider_filters_apply_and_a_steady_tempo_wins() {
        let stable = row("a", 128.0, 0.40, "8A", "euphoric", true);
        let mut wobble = row("b", 128.0, 0.40, "8A", "euphoric", true);
        wobble.bpm_trend = "~".to_string();
        wobble.rating = 5;
        let plan = plan(
            &[stable, wobble],
            &PlanRequest {
                genres: vec!["House".to_string()],
                rating_min: Some(4),
                duration_min: Some(200.0),
                tempo_confidence_min: Some(0.8),
                backing_min: Some(0.3),
                vocal_activity_max: Some(0.5),
                length: 1,
                ..PlanRequest::default()
            },
        );
        assert_eq!(plan.tracks.len(), 1);
        assert_eq!(plan.tracks[0].fingerprint, "a");
        assert_eq!(plan.skipped_filter, 0);
    }

    #[test]
    fn the_next_track_prefers_a_neighbouring_key() {
        let rows = vec![
            row("a", 128.0, 0.40, "8A", "euphoric", true),
            row("b", 128.0, 0.50, "8B", "euphoric", true),
            row("c", 128.0, 0.60, "10A", "euphoric", true),
        ];
        let plan = plan(
            &rows,
            &PlanRequest {
                length: 3,
                start_key: Some("8A".to_string()),
                ..PlanRequest::default()
            },
        );
        assert_eq!(plan.tracks[0].fingerprint, "a");
        assert_eq!(plan.tracks[1].fingerprint, "b");
    }

    #[test]
    fn pinned_start_and_hard_total_duration_bounds_are_respected() {
        let mut short = row("short", 128.0, 0.5, "8A", "euphoric", true);
        short.duration_frames = Some(300 * 44_100);
        short.stop_frame = short.duration_frames;
        let mut pinned = row("pinned", 128.0, 0.5, "8A", "euphoric", true);
        pinned.duration_frames = Some(400 * 44_100);
        pinned.stop_frame = pinned.duration_frames;
        let mut too_long = row("too-long", 128.0, 0.5, "8A", "euphoric", true);
        too_long.duration_frames = Some(600 * 44_100);
        too_long.stop_frame = too_long.duration_frames;

        let plan = plan(
            &[short, pinned, too_long],
            &PlanRequest {
                duration_min_seconds: Some(700.0),
                duration_max_seconds: Some(800.0),
                start_fingerprint: Some("pinned".to_string()),
                ..PlanRequest::default()
            },
        );

        assert_eq!(
            plan.tracks
                .iter()
                .map(|track| track.fingerprint.as_str())
                .collect::<Vec<_>>(),
            ["pinned", "short"]
        );
        assert_eq!(plan.duration_seconds, 700.0);
        assert!(plan.satisfies_duration_bounds);
    }

    #[test]
    fn energy_segments_select_the_track_curve_that_matches_elapsed_playlist_time() {
        let mut low = row("low", 128.0, 0.5, "8A", "euphoric", true);
        low.duration_frames = Some(600 * 44_100);
        low.stop_frame = low.duration_frames;
        low.energy_curve = Some(vec![0.1; 32]);
        let mut high = row("high", 128.0, 0.5, "8A", "euphoric", true);
        high.duration_frames = Some(600 * 44_100);
        high.stop_frame = high.duration_frames;
        high.energy_curve = Some(vec![0.9; 32]);

        let plan = plan(
            &[low, high],
            &PlanRequest {
                duration_min_seconds: Some(600.0),
                duration_max_seconds: Some(600.0),
                energy_segments: vec![EnergySegment {
                    duration_seconds: 600.0,
                    energy: 0.9,
                }],
                ..PlanRequest::default()
            },
        );

        assert_eq!(plan.tracks[0].fingerprint, "high");
        assert_eq!(plan.duration_seconds, 600.0);
        assert!(plan.satisfies_duration_bounds);
    }

    #[test]
    fn traktor_keys_are_read_on_the_camelot_wheel() {
        assert_eq!(
            Camelot::parse("5m"),
            Some(Camelot {
                number: 12,
                side: 'A'
            })
        );
        assert_eq!(
            Camelot::parse("1d"),
            Some(Camelot {
                number: 8,
                side: 'B'
            })
        );
        assert_eq!(Camelot::parse("13A"), None);
    }

    #[test]
    fn a_plan_can_become_a_saved_playlist() {
        let dir = std::env::temp_dir().join(format!("dj-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        let mut index = Index::open(&dir.join("library.db")).expect("index");
        for (fingerprint, key, energy) in [("a", "8A", 0.40_f32), ("b", "8B", 0.45_f32)] {
            index
                .upsert(&TrackRow {
                    fingerprint: fingerprint.to_string(),
                    path: format!("/music/{fingerprint}.flac"),
                    artist: "Artist".to_string(),
                    title: fingerprint.to_string(),
                    album: "Album".to_string(),
                    genre: String::new(),
                    year: None,
                    bpm: Some(128.0),
                    musical_key: Some(key.to_string()),
                    rating: 0,
                    duration_frames: None,
                    sample_rate: None,
                    gain: 0.0,
                    play_count: 0,
                    last_played_ms: None,
                    analysis_lock: false,
                    bpm_trend: String::new(),
                    analysis_level: "none".to_owned(),
                })
                .expect("track");
            index
                .set_detailed(
                    fingerprint,
                    &DetailedFeatures {
                        version: 1,
                        energy,
                        arousal: energy,
                        valence_proxy: 0.5,
                        vocal_score: Some(0.1),
                        mood_clap2_label: Some("euphoric".to_string()),
                        mood_clap2_scores: Some([0.4, 0.1, 0.1, 0.4]),
                        mood_clap2_margin: Some(0.2),
                        mood_proxy_label: Some("euphoric".to_string()),
                        mood_agreement: Some(true),
                        model: Some("test".to_string()),
                        ..DetailedFeatures::default()
                    },
                )
                .expect("detailed");
        }
        let (playlist, plan) = index
            .playlist_create_from_plan(
                "Set",
                "",
                &PlanRequest {
                    bpm: Some(128.0),
                    bpm_spread: 2.0,
                    energy: Some(0.4),
                    energy_spread: 0.1,
                    length: 5,
                    ..PlanRequest::default()
                },
                1,
            )
            .expect("plan");
        assert_eq!(plan.tracks.len(), 2);
        assert_eq!(index.playlist_tracks(playlist).expect("rows").len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
