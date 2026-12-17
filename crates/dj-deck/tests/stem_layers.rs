//! Synchronized stem lanes retain one transport and one deck timeline.

#![allow(clippy::cast_precision_loss, clippy::expect_used)]

use dj_deck::{Deck, DeckSource};
use dj_domain::{DeckId, FrameRange, SourceFrame};

const RATE: u32 = 48_000;
const RAMP_FRAMES: usize = RATE as usize / 100;

#[derive(Clone)]
struct SignalSource {
    frames: u64,
    position: u64,
    value: f32,
    frame_code: bool,
}

impl SignalSource {
    fn constant(value: f32) -> Self {
        Self {
            frames: u64::from(RATE) * 10,
            position: 0,
            value,
            frame_code: false,
        }
    }

    fn coded() -> Self {
        Self {
            frames: u64::from(RATE) * 10,
            position: 0,
            value: 0.0,
            frame_code: true,
        }
    }
}

impl DeckSource for SignalSource {
    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn frames(&self) -> Option<u64> {
        Some(self.frames)
    }

    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        let count = (out.len() / 2)
            .min(usize::try_from(self.frames.saturating_sub(self.position)).unwrap_or(0));
        for frame in 0..count {
            let value = if self.frame_code {
                (self.position + frame as u64) as f32 / 100_000.0
            } else {
                self.value
            };
            out[frame * 2] = value;
            out[frame * 2 + 1] = value;
        }
        self.position += count as u64;
        Ok(count)
    }

    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        self.position = frame.min(self.frames.saturating_sub(1));
        Ok(self.position)
    }

    fn seeks_are_immediate(&self) -> bool {
        true
    }
}

fn deck_with_stems(values: [Option<f32>; 4]) -> Deck {
    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(RATE);
    deck.set_keylock(false);
    deck.attach_with_stems(
        Box::new(SignalSource::constant(1.0)),
        values.map(|value| {
            value.map(|level| Box::new(SignalSource::constant(level)) as Box<dyn DeckSource>)
        }),
        None,
    );
    deck
}

fn render(deck: &mut Deck, frames: usize) -> Vec<f32> {
    let mut output = vec![0.0; frames * 2];
    deck.render(&mut output);
    output
}

#[test]
fn stem_mix_uses_original_for_empty_mask() {
    let mut deck = deck_with_stems([Some(2.0), Some(3.0), Some(4.0), Some(5.0)]);
    deck.play();
    let output = render(&mut deck, 32);
    assert!(output.iter().all(|sample| (*sample - 1.0).abs() < 1e-6));
    assert_eq!(deck.stem_selection(), [false; 4]);
}

#[test]
fn stem_mix_uses_only_selected_lanes() {
    let mut deck = deck_with_stems([Some(2.0), Some(3.0), Some(4.0), Some(5.0)]);
    assert!(deck.set_stem_selection([true, false, true, false]));
    deck.play();
    let output = render(&mut deck, RAMP_FRAMES + 2);
    assert!(
        (output[0] - 1.0).abs() < 1e-6,
        "transition starts on Original"
    );
    let settled = &output[(RAMP_FRAMES + 1) * 2..];
    assert!(settled.iter().all(|sample| (*sample - 6.0).abs() < 1e-5));
}

#[test]
fn stem_selection_rejects_unavailable_lanes() {
    let mut deck = deck_with_stems([Some(2.0), None, Some(4.0), None]);
    assert_eq!(deck.stem_available(), [true, false, true, false]);
    assert!(!deck.set_stem_selection([false, true, false, false]));
    assert_eq!(deck.stem_selection(), [false; 4]);
    assert!(deck.set_stem_selection([true, false, false, false]));
}

#[test]
fn stem_selection_preserves_playhead() {
    let mut deck = deck_with_stems([Some(2.0), Some(3.0), Some(4.0), Some(5.0)]);
    deck.seek(12_345);
    let before = deck.position();
    assert!(deck.set_stem_selection([false, true, false, false]));
    assert_eq!(deck.position(), before);
    deck.play();
    let _ = render(&mut deck, RAMP_FRAMES + 8);
    assert!(deck.position() > before);
}

#[test]
fn source_bundle_is_taken_together() {
    let mut deck = deck_with_stems([Some(2.0), None, Some(4.0), None]);
    let bundle = deck.take_source_bundle().expect("attached bundle");
    assert_eq!(bundle.original.sample_rate(), RATE);
    assert!(bundle.stems[0].is_some());
    assert!(bundle.stems[1].is_none());
    assert!(bundle.stems[2].is_some());
    assert!(bundle.stems[3].is_none());
    assert!(deck.take_source_bundle().is_none());
}

#[test]
fn stem_transition_is_10ms_of_audible_time() {
    let mut deck = deck_with_stems([Some(2.0), None, None, None]);
    deck.set_tempo_ratio(2.0);
    assert!(deck.set_stem_selection([true, false, false, false]));
    deck.play();
    let output = render(&mut deck, RAMP_FRAMES / 2 + 2);
    assert!((output[0] - 1.0).abs() < 1e-6);
    assert!((output[(RAMP_FRAMES / 4) * 2] - 1.5).abs() < 0.02);
    assert!((output[(RAMP_FRAMES / 2 + 1) * 2] - 2.0).abs() < 1e-5);
}

#[test]
fn rapid_stem_toggles_use_latest_mask() {
    let mut deck = deck_with_stems([Some(2.0), Some(3.0), None, None]);
    deck.play();
    assert!(deck.set_stem_selection([true, false, false, false]));
    let _ = render(&mut deck, 64);
    assert!(deck.set_stem_selection([false, true, false, false]));
    let output = render(&mut deck, RAMP_FRAMES + 8);
    assert!(
        output[(RAMP_FRAMES + 7) * 2..]
            .iter()
            .all(|sample| (*sample - 3.0).abs() < 1e-5)
    );
    assert_eq!(deck.stem_selection(), [false, true, false, false]);
}

#[test]
fn prepared_loop_uses_baked_stem_selection() {
    let mut deck = deck_with_stems([Some(2.0), None, None, None]);
    let start = 2_000u64;
    let end = 3_000u64;
    let range = FrameRange {
        start: SourceFrame(start),
        end: SourceFrame(end),
    };
    assert!(deck.set_loop(Some(range)));
    let material = vec![1.0f32; (end - start) as usize * 2];
    let vocal = vec![2.0f32; (end - start) as usize * 2];
    assert!(
        deck.install_prepared_loop(range, material.clone(), [Some(vocal), None, None, None])
            .is_some()
    );
    assert!(deck.loop_is_prepared());
    let missing = vec![1.0f32; (end - start) as usize * 2];
    assert!(
        deck.install_prepared_loop(range, missing, std::array::from_fn(|_| None))
            .is_none(),
        "a present lane must be supplied"
    );

    assert!(deck.set_stem_selection([true, false, false, false]));
    deck.seek(start);
    assert!(deck.play());
    let _ = render(&mut deck, (end - start) as usize + 8);
    let output = render(&mut deck, 32);
    assert!(
        output.iter().all(|sample| (*sample - 2.0).abs() < 1e-5),
        "the prepared copy must play the baked stem lane"
    );
}

#[test]
fn captured_loop_uses_current_stem_selection() {
    let mut deck = deck_with_stems([Some(2.0), None, None, None]);
    let start = 2_000;
    let end = start + 1_000;
    let range = FrameRange {
        start: SourceFrame(start),
        end: SourceFrame(end),
    };
    assert!(deck.set_loop(Some(range)));
    assert!(!deck.loop_is_buffered(), "capture begins incomplete");
    deck.seek(start);
    deck.play();
    let _ = render(&mut deck, 1_200);
    assert!(
        deck.loop_is_buffered(),
        "captured original and stem lanes are complete"
    );
    assert!(deck.set_stem_selection([true, false, false, false]));
    let output = render(&mut deck, RAMP_FRAMES + 16);
    assert!(
        output[(RAMP_FRAMES + 15) * 2..]
            .iter()
            .all(|sample| (*sample - 2.0).abs() < 1e-5)
    );
}

#[test]
fn reverse_window_mixes_synchronized_stem_material() {
    let mut deck = deck_with_stems([Some(2.0), None, None, None]);
    assert!(deck.set_stem_selection([true, false, false, false]));
    assert!(deck.set_reverse(true));
    let original = vec![1.0; RAMP_FRAMES * 2 + 2 * 2];
    let vocal = vec![2.0; original.len()];
    deck.fill_reverse_window_with_stems(0, &original, [Some(&vocal), None, None, None]);
    deck.play();
    let output = render(&mut deck, RAMP_FRAMES + 2);
    assert!(
        output[(RAMP_FRAMES + 1) * 2..]
            .iter()
            .all(|sample| (*sample - 2.0).abs() < 1e-5)
    );
}

#[test]
fn stem_lanes_follow_seek_hotcue_and_reverse() {
    let mut deck = Deck::new(DeckId::A);
    deck.set_output_rate(RATE);
    deck.set_keylock(false);
    deck.attach_with_stems(
        Box::new(SignalSource::coded()),
        [
            Some(Box::new(SignalSource::coded()) as Box<dyn DeckSource>),
            None,
            None,
            None,
        ],
        None,
    );
    assert!(deck.set_stem_selection([true, false, false, false]));
    deck.seek(20_000);
    assert!(deck.store_hotcue(0));
    deck.seek(1_000);
    assert!(deck.jump_hotcue(0).is_some());
    deck.set_tempo_ratio(1.25);
    deck.play();
    let forward = render(&mut deck, RAMP_FRAMES + 8);
    assert!(forward[(RAMP_FRAMES + 7) * 2] > 0.19);
    assert!(deck.set_reverse(true));
    let backward = render(&mut deck, 32);
    assert!(
        backward[2] < backward[0],
        "reverse follows the same selected lane"
    );
}
