//! Background preparation of a loop buffer with its seam baked in.
//!
//! The audio callback only asks for this; the worker decodes the loop region and the pre-roll before it,
//! bakes the seam once, and hands the ready buffer back through the graph's load channel.
use std::path::PathBuf;
use std::time::Duration;

use dj_codec::{PrefetchConfig, StreamDecoder};
use dj_deck::{DeckSource, LoopConfig, bake_loop_seam};
use dj_domain::DeckId;

use crate::stems::LaneReader;

/// One deck asking for a prepared loop buffer.
pub struct LoopPrepRequest {
    /// Deck the loop belongs to.
    pub deck: DeckId,
    /// File the track is read from.
    pub path: PathBuf,
    /// Loop start in source frames.
    pub start: u64,
    /// Loop length in source frames.
    pub frames: u64,
    /// Source sample rate the region is measured in.
    pub sample_rate: u32,
    /// Capture policy whose seam length and shape are baked in.
    pub config: LoopConfig,
    /// Sidecars summed into each stem lane, in Vocal, Drum, Bass, Other order.
    pub stem_paths: [Vec<PathBuf>; 4],
}

/// A loop buffer whose seam is already processed.
pub struct PreparedLoopAudio {
    /// Original material, exactly `frames` stereo frames.
    pub material: Vec<f32>,
    /// Synchronized stem buffers for lanes present in the request.
    pub stems: [Option<Vec<f32>>; 4],
}

fn read_decoder(
    decoder: &mut StreamDecoder,
    start: u64,
    frames: usize,
) -> Result<Vec<f32>, String> {
    decoder
        .seek(start)
        .map_err(|error| format!("seek to {start}: {error}"))?;
    let mut raw = vec![0.0f32; frames * 2];
    let mut read = 0usize;
    while read < frames {
        let got = decoder
            .read_frames(&mut raw[read * 2..])
            .map_err(|error| format!("read at {start} + {read}: {error}"))?;
        if got == 0 {
            break;
        }
        read += got;
    }
    if read < frames {
        return Err(format!(
            "short read at {start}: wanted {frames} frames, got {read}"
        ));
    }
    Ok(raw)
}

fn read_lane(
    lanes: &[PathBuf],
    start: u64,
    frames: usize,
    sample_rate: u32,
) -> Result<Vec<f32>, String> {
    let first = lanes
        .first()
        .ok_or_else(|| "a stem lane has no files".to_string())?;
    let config = PrefetchConfig {
        window_frames: frames.max(2048),
        block_frames: 1024,
    };
    let mut reader = LaneReader::open(lanes, config, sample_rate)
        .map_err(|error| format!("open {}: {error}", first.display()))?;
    reader
        .seek(start)
        .map_err(|error| format!("seek {} to {start}: {error}", first.display()))?;
    let ready = reader
        .wait_ready(frames, Duration::from_secs(60))
        .map_err(|error| format!("wait {}: {error}", first.display()))?;
    if ready < frames {
        return Err(format!(
            "short lane {}: ready {ready} of {frames} frames",
            first.display()
        ));
    }
    let mut raw = vec![0.0f32; frames * 2];
    let mut read = 0usize;
    while read < frames {
        let got = reader
            .read(&mut raw[read * 2..])
            .map_err(|error| format!("read {}: {error}", first.display()))?;
        if got == 0 {
            break;
        }
        read += got;
    }
    if read < frames {
        return Err(format!(
            "short lane {}: wanted {frames} frames, got {read}",
            first.display()
        ));
    }
    Ok(raw)
}

/// Decode the region and its pre-roll, bake the seam, and return a buffer exactly `frames` long.
pub fn prepare_loop_audio(request: &LoopPrepRequest) -> Result<PreparedLoopAudio, String> {
    let frames = usize::try_from(request.frames)
        .map_err(|_| format!("loop too long: {} frames", request.frames))?;
    if frames == 0 {
        return Err("an empty loop cannot be prepared".to_string());
    }
    let seam = request.config.seam_frames(request.sample_rate);
    let pre_frames = usize::try_from(request.start.min(seam as u64)).unwrap_or(0);
    let total = pre_frames
        .checked_add(frames)
        .ok_or_else(|| "loop length overflow".to_string())?;
    let read_start = request.start.saturating_sub(pre_frames as u64);

    let mut decoder = StreamDecoder::open(&request.path)
        .map_err(|error| format!("open {}: {error}", request.path.display()))?;
    if decoder.info().sample_rate != request.sample_rate {
        return Err(format!(
            "{} is {} Hz, the deck expects {} Hz",
            request.path.display(),
            decoder.info().sample_rate,
            request.sample_rate
        ));
    }
    let original_raw = read_decoder(&mut decoder, read_start, total)?;
    let pre_end = pre_frames * 2;
    let loop_end = pre_end + frames * 2;
    let material = bake_loop_seam(
        &original_raw[pre_end..loop_end],
        &original_raw[..pre_end],
        seam,
        request.config.seam_shape,
    );

    let mut stems: [Option<Vec<f32>>; 4] = std::array::from_fn(|_| None);
    for (index, lanes) in request.stem_paths.iter().enumerate() {
        if lanes.is_empty() {
            continue;
        }
        let raw = read_lane(lanes, read_start, total, request.sample_rate)?;
        let baked = bake_loop_seam(
            &raw[pre_end..loop_end],
            &raw[..pre_end],
            seam,
            request.config.seam_shape,
        );
        stems[index] = Some(baked);
    }

    Ok(PreparedLoopAudio { material, stems })
}
