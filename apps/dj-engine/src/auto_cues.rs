//! Conservative hotcue suggestions for tracks with the full deep analysis layer.

use dj_library::meta::{BeatGrid, Cue, TrackMeta};

const MIN_AUTO_CUE_GAP_BARS: f64 = 4.0;
const EXISTING_CUE_GAP_BARS: f64 = 1.0;

#[derive(Clone, Copy)]
struct Candidate {
    frame: u64,
    score: f32,
    label: &'static str,
}

/// Suggest structural cues without changing the record. Only the canonical `deep` level is eligible.
pub fn generate(meta: &TrackMeta) -> Vec<Cue> {
    if dj_library::index::analysis_level::of_record(meta) != dj_library::index::analysis_level::DEEP
    {
        return Vec::new();
    }
    let Some(features) = meta.detailed.as_ref() else {
        return Vec::new();
    };
    let Some(grid) = meta.beatgrid.as_ref() else {
        return Vec::new();
    };
    let Some(sample_rate) = meta.fingerprint.sample_rate.filter(|rate| *rate > 0) else {
        return Vec::new();
    };
    let Some(duration) = meta
        .fingerprint
        .duration_frames
        .filter(|frames| *frames > 0)
    else {
        return Vec::new();
    };
    if !grid.bpm.is_finite() || grid.bpm <= 0.0 || grid.beats_per_bar == 0 {
        return Vec::new();
    }

    let occupied: Vec<u8> = (0..dj_domain::HOTCUE_SLOTS)
        .filter_map(|slot| u8::try_from(slot).ok())
        .filter(|slot| meta.cues.iter().any(|cue| cue.slot == *slot))
        .collect();
    let free_slots: Vec<u8> = (0..dj_domain::HOTCUE_SLOTS)
        .filter_map(|slot| u8::try_from(slot).ok())
        .filter(|slot| !occupied.contains(slot))
        .collect();
    if free_slots.is_empty() {
        return Vec::new();
    }

    let mut candidates = Vec::new();
    if let Some(ms) = features.intro_end_ms {
        candidates.push(Candidate {
            frame: u64::from(ms).saturating_mul(u64::from(sample_rate)) / 1_000,
            score: 2.0,
            label: "Intro end",
        });
    }
    if let Some(ms) = features.outro_start_ms {
        candidates.push(Candidate {
            frame: u64::from(ms).saturating_mul(u64::from(sample_rate)) / 1_000,
            score: 2.0,
            label: "Outro start",
        });
    }
    add_curve_candidates(
        &mut candidates,
        &features.energy_curve,
        duration,
        1.0,
        "Energy rise",
        "Energy drop",
    );
    if let Some(curve) = features.vocal_activity.as_deref() {
        add_curve_candidates(
            &mut candidates,
            curve,
            duration,
            1.5,
            "Vocal entry",
            "Vocal exit",
        );
    }
    if let Some(curve) = features.lead_activity.as_deref() {
        add_curve_candidates(
            &mut candidates,
            curve,
            duration,
            1.5,
            "Lead entry",
            "Lead exit",
        );
    }

    let mut snapped: Vec<Candidate> = Vec::new();
    for mut candidate in candidates {
        if candidate.frame >= duration {
            continue;
        }
        let Some(frame) = nearest_bar_frame(candidate.frame, grid, sample_rate, duration) else {
            continue;
        };
        if frame == 0 || frame >= duration {
            continue;
        }
        candidate.frame = frame;
        if let Some(existing) = snapped.iter_mut().find(|other| other.frame == frame) {
            if candidate.score > existing.score {
                *existing = candidate;
            }
        } else {
            snapped.push(candidate);
        }
    }

    let bar_frames = f64::from(sample_rate) * 60.0 / grid.bpm * f64::from(grid.beats_per_bar);
    if !bar_frames.is_finite() || bar_frames <= 0.0 {
        return Vec::new();
    }
    let existing_gap = (bar_frames * EXISTING_CUE_GAP_BARS).round() as u64;
    let auto_gap = (bar_frames * MIN_AUTO_CUE_GAP_BARS).round() as u64;
    snapped.retain(|candidate| {
        meta.cues
            .iter()
            .all(|cue| cue.frame.abs_diff(candidate.frame) >= existing_gap)
    });
    snapped.sort_by(|left, right| {
        right
            .score
            .total_cmp(&left.score)
            .then_with(|| left.frame.cmp(&right.frame))
    });

    let mut chosen: Vec<Candidate> = Vec::new();
    for candidate in snapped {
        if chosen
            .iter()
            .all(|other| other.frame.abs_diff(candidate.frame) >= auto_gap)
        {
            chosen.push(candidate);
            if chosen.len() == free_slots.len() {
                break;
            }
        }
    }
    chosen.sort_by_key(|candidate| candidate.frame);
    chosen
        .into_iter()
        .zip(free_slots)
        .map(|(candidate, slot)| Cue {
            slot,
            frame: candidate.frame,
            label: Some(candidate.label.to_owned()),
            color: None,
        })
        .collect()
}

fn add_curve_candidates(
    candidates: &mut Vec<Candidate>,
    curve: &[f32],
    duration: u64,
    weight: f32,
    rise_label: &'static str,
    fall_label: &'static str,
) {
    if curve.len() < 2 {
        return;
    }
    let differences: Vec<f32> = curve
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs())
        .collect();
    let maximum = differences.iter().copied().fold(0.0_f32, f32::max);
    if !maximum.is_finite() || maximum <= f32::EPSILON {
        return;
    }
    for (index, difference) in differences.iter().copied().enumerate() {
        if !difference.is_finite() || difference < maximum * 0.5 {
            continue;
        }
        let local_left = index == 0 || difference >= differences[index - 1];
        let local_right = index + 1 == differences.len() || difference > differences[index + 1];
        if !local_left || !local_right {
            continue;
        }
        let fraction = (index as f64 + 0.5) / (curve.len() - 1) as f64;
        let frame = (fraction * duration as f64).round();
        if frame.is_finite() && frame >= 0.0 && frame < duration as f64 {
            candidates.push(Candidate {
                frame: frame as u64,
                score: weight * difference / maximum,
                label: if curve[index + 1] > curve[index] {
                    rise_label
                } else {
                    fall_label
                },
            });
        }
    }
}

fn nearest_bar_frame(target: u64, grid: &BeatGrid, sample_rate: u32, duration: u64) -> Option<u64> {
    let mut stretches = vec![(grid.first_beat_frame, 0_u64, grid.bpm)];
    let mut anchors: Vec<_> = grid
        .anchors
        .iter()
        .filter(|anchor| anchor.frame >= grid.first_beat_frame && anchor.frame < duration)
        .collect();
    anchors.sort_by_key(|anchor| anchor.frame);
    for anchor in anchors {
        if stretches.last().is_some_and(|last| last.0 == anchor.frame) {
            stretches.pop();
        }
        let bpm = anchor
            .bpm
            .filter(|bpm| bpm.is_finite() && *bpm > 0.0)
            .unwrap_or(grid.bpm);
        stretches.push((anchor.frame, anchor.beat, bpm));
    }

    let beats_per_bar = u64::from(grid.beats_per_bar);
    let mut nearest: Option<(u64, u64)> = None;
    for (index, (start_frame, start_beat, bpm)) in stretches.iter().copied().enumerate() {
        if !bpm.is_finite() || bpm <= 0.0 {
            continue;
        }
        let end_frame = stretches
            .get(index + 1)
            .map(|next| next.0)
            .unwrap_or(duration)
            .min(duration);
        if end_frame <= start_frame {
            continue;
        }
        let frames_per_beat = f64::from(sample_rate) * 60.0 / bpm;
        let target_beat =
            start_beat as f64 + (target as f64 - start_frame as f64) / frames_per_beat;
        let nearest_bar = (target_beat / beats_per_bar as f64).round() as i64;
        for offset in -1_i64..=1 {
            let beat = nearest_bar + offset;
            if beat < 0 {
                continue;
            }
            let beat = (beat as u64).saturating_mul(beats_per_bar);
            if beat < start_beat {
                continue;
            }
            let frame = start_frame as f64 + (beat - start_beat) as f64 * frames_per_beat;
            if !frame.is_finite() || frame < start_frame as f64 || frame >= end_frame as f64 {
                continue;
            }
            let frame = frame.round() as u64;
            let distance = frame.abs_diff(target);
            if nearest.is_none_or(|(_, best)| distance < best) {
                nearest = Some((frame, distance));
            }
        }
    }
    nearest.map(|(frame, _)| frame)
}
