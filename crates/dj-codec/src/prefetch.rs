//! Bounded PCM prefetch between the decoder and the audio callback.
//!
//! The producer decodes in its own thread into a fixed ring; the consumer (the audio thread) only
//! copies frames out. No locks on the read path, no allocation, and no decoder work there — the
//! ring uses atomics over `f32` bits so the whole thing stays in safe Rust (`unsafe_code = "deny"`).
//!
//! Seeks come in two flavours, and the difference matters:
//!
//! * **inside the window** — the cursor moves, the decoder is not touched at all
//!   ([`SeekOutcome::InsideWindow`]);
//! * **outside the window** — the producer re-seeks and refills; this is the only case with a
//!   measurable cost, and the one the 30 ms budget in ADR-0008 talks about.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::cache::{CachedReader, PcmCache};
use crate::decode::StreamDecoder;
use crate::info::{MediaError, MediaInfo};
use dj_signalsmith_sys::{Interpolation, Resampler};

/// Sentinel for "no seek pending".
const NO_SEEK: u64 = u64::MAX;
const RESAMPLED_INPUT_CHUNK_FRAMES: usize = 4096;

/// Window and refill granularity, in frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefetchConfig {
    /// How much decoded audio the ring holds per deck.
    pub window_frames: usize,
    /// How many frames the producer decodes per wake-up.
    pub block_frames: usize,
}

impl PrefetchConfig {
    /// Window of `seconds` at `sample_rate`, refilled in 1024-frame blocks.
    pub fn for_sample_rate(sample_rate: u32, seconds: f64) -> Self {
        let window_frames = ((f64::from(sample_rate) * seconds).round() as usize).max(2048);
        Self {
            window_frames,
            block_frames: 1024,
        }
    }
}

impl Default for PrefetchConfig {
    fn default() -> Self {
        Self::for_sample_rate(48_000, 2.0)
    }
}

/// Where a seek landed relative to the prefetched window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekOutcome {
    /// Target was already in the ring: only the cursor moved.
    InsideWindow,
    /// Target was outside the ring and the producer re-filled from there.
    Refilled {
        /// Wall-clock time until the first frame at the new position was available.
        waited: Duration,
    },
    /// Target was outside the ring and the producer was asked to refill, without waiting.
    ///
    /// The audio thread gets this: it must not wait for a decoder. The ring stays empty until the
    /// producer answers, so the next read underruns and the block is rendered as silence.
    Requested,
}

/// Counters and state of the prefetch thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrefetchStats {
    /// Frames currently decoded and ready to read.
    pub buffered_frames: usize,
    /// Calls into the codec made by the producer.
    pub decoder_calls: u64,
    /// Seeks served by the producer (outside-window only).
    pub seeks: u64,
    /// Reads that found the ring empty.
    pub starved_reads: u64,
    /// True once the decoder reached the end of the file.
    pub eof: bool,
    /// First error reported by the producer, if any.
    pub error: Option<String>,
}

struct Ring {
    /// Interleaved stereo samples stored as raw bits.
    data: Box<[AtomicU32]>,
    capacity: usize,
    produced: AtomicU64,
    consumed: AtomicU64,
    seek_request: AtomicU64,
    stopped: AtomicBool,
    decoder_calls: AtomicU64,
    seeks: AtomicU64,
    starved: AtomicU64,
    eof: AtomicBool,
    error: Mutex<Option<String>>,
}

impl Ring {
    fn new(window_frames: usize) -> Self {
        Self {
            data: (0..window_frames * 2)
                .map(|_| AtomicU32::new(0))
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            capacity: window_frames,
            produced: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            seek_request: AtomicU64::new(NO_SEEK),
            stopped: AtomicBool::new(false),
            decoder_calls: AtomicU64::new(0),
            seeks: AtomicU64::new(0),
            starved: AtomicU64::new(0),
            eof: AtomicBool::new(false),
            error: Mutex::new(None),
        }
    }

    fn record_error(&self, message: String) {
        if let Ok(mut slot) = self.error.lock()
            && slot.is_none()
        {
            *slot = Some(message);
        }
    }

    fn write_frames(&self, start: u64, samples: &[f32]) {
        let frames = samples.len() / 2;
        let mut written = 0usize;
        while written < frames {
            let slot = ((start as usize + written) % self.capacity) * 2;
            let remaining = (frames - written).min(self.capacity - slot / 2);
            for index in 0..remaining {
                self.data[slot + index * 2]
                    .store(samples[(written + index) * 2].to_bits(), Ordering::Relaxed);
                self.data[slot + index * 2 + 1].store(
                    samples[(written + index) * 2 + 1].to_bits(),
                    Ordering::Relaxed,
                );
            }
            written += remaining;
        }
    }

    /// Copy frames out of the ring straight into the caller's buffer.
    ///
    /// No intermediate allocation: this runs on the audio thread.
    fn copy_out(&self, start: u64, out: &mut [f32]) {
        let frames = out.len() / 2;
        let mut read = 0usize;
        while read < frames {
            let slot = ((start as usize + read) % self.capacity) * 2;
            let remaining = (frames - read).min(self.capacity - slot / 2);
            for index in 0..remaining {
                out[(read + index) * 2] =
                    f32::from_bits(self.data[slot + index * 2].load(Ordering::Relaxed));
                out[(read + index) * 2 + 1] =
                    f32::from_bits(self.data[slot + index * 2 + 1].load(Ordering::Relaxed));
            }
            read += remaining;
        }
    }
}

/// Where the producer thread gets its frames from.
///
/// The audio side never learns the difference: both variants fill the same ring. Lossless files
/// stream from the decoder with an index, lossy files read from the PCM cache entry built at load
/// (ADR-0008).
enum Source {
    Stream(StreamDecoder),
    Cached(CachedReader),
    Resampled(ResampledStream),
}

impl Source {
    fn read_frames(&mut self, out: &mut [f32]) -> Result<usize, MediaError> {
        match self {
            Source::Stream(decoder) => decoder.read_frames(out),
            Source::Cached(reader) => reader.read_frames(out),
            Source::Resampled(stream) => stream.read_frames(out),
        }
    }

    fn seek(&mut self, frame: u64) -> Result<u64, MediaError> {
        match self {
            Source::Stream(decoder) => decoder.seek(frame),
            Source::Cached(reader) => reader.seek(frame),
            Source::Resampled(stream) => stream.seek(frame),
        }
    }

    fn decoder_calls(&self) -> u64 {
        match self {
            Source::Stream(decoder) => decoder.stats().decoder_calls,
            // A cached source has no decoder at all; that is the point of the cache.
            Source::Cached(_) => 0,
            Source::Resampled(stream) => stream.decoder.stats().decoder_calls,
        }
    }
}

/// A producer-side streaming resampler. Its coordinates are on the target-rate timeline.
struct ResampledStream {
    decoder: StreamDecoder,
    resampler: Resampler,
    source_rate: u32,
    target_rate: u32,
    target_frames: Option<u64>,
    target_position: u64,
    input: Vec<f32>,
    /// Absolute source frame represented by the first frame in `input` (negative for start padding).
    input_start: i128,
    decoder_position: u64,
    decode_scratch: Vec<f32>,
    last_frame: [f32; 2],
    lookback: usize,
    taps: usize,
    pad_start: bool,
    started: bool,
    eof: bool,
}

impl ResampledStream {
    fn new(
        decoder: StreamDecoder,
        target_rate: u32,
        target_frames: Option<u64>,
        output_block_frames: usize,
    ) -> Result<Self, MediaError> {
        let source_rate = decoder.info().sample_rate;
        if source_rate == 0 || target_rate == 0 {
            return Err(MediaError::MissingSampleRate);
        }
        let (taps, lookback) = Interpolation::KaiserSinc16.geometry();
        let input_capacity = output_block_frames
            .saturating_add(taps)
            .saturating_add(lookback)
            .saturating_add(16)
            .saturating_mul(2);
        Ok(Self {
            decoder,
            resampler: Resampler::new(Interpolation::KaiserSinc16),
            source_rate,
            target_rate,
            target_frames,
            target_position: 0,
            input: Vec::with_capacity(input_capacity),
            input_start: 0,
            decoder_position: 0,
            decode_scratch: vec![0.0; RESAMPLED_INPUT_CHUNK_FRAMES * 2],
            last_frame: [0.0; 2],
            lookback,
            taps,
            pad_start: true,
            started: false,
            eof: false,
        })
    }

    fn source_position(&self, target_frame: u64) -> Result<(u64, f64), MediaError> {
        let numerator = u128::from(target_frame) * u128::from(self.source_rate);
        let denominator = u128::from(self.target_rate);
        let whole = u64::try_from(numerator / denominator)
            .map_err(|_| MediaError::Prefetch("source frame position exceeds u64".to_string()))?;
        let fraction = (numerator % denominator) as f64 / f64::from(self.target_rate);
        Ok((whole, fraction))
    }

    fn ensure_started(&mut self) -> Result<(), MediaError> {
        if self.started {
            return Ok(());
        }
        let mut first = [0.0f32; 2];
        let read = self.decoder.read_frames(&mut first)?;
        self.started = true;
        if read == 0 {
            self.eof = true;
            if self.target_frames.is_none() {
                self.target_frames = Some(scale_frame_count(
                    self.decoder_position,
                    self.source_rate,
                    self.target_rate,
                )?);
            }
            return Ok(());
        }
        self.last_frame = first;
        if self.pad_start {
            self.input_start = -(self.lookback as i128);
            for _ in 0..self.lookback {
                self.input.extend_from_slice(&first);
            }
        } else {
            self.input_start = i128::from(self.decoder_position);
        }
        self.input.extend_from_slice(&first);
        self.decoder_position = self.decoder_position.saturating_add(1);
        Ok(())
    }

    fn ensure_input(&mut self, end_exclusive: i128) -> Result<(), MediaError> {
        self.ensure_started()?;
        let mut end = self.input_start + (self.input.len() / 2) as i128;
        while end < end_exclusive && !self.eof {
            let missing =
                usize::try_from((end_exclusive - end).min(RESAMPLED_INPUT_CHUNK_FRAMES as i128))
                    .unwrap_or(RESAMPLED_INPUT_CHUNK_FRAMES);
            let read = self
                .decoder
                .read_frames(&mut self.decode_scratch[..missing * 2])?;
            if read == 0 {
                self.eof = true;
                break;
            }
            let last = (read - 1) * 2;
            self.last_frame = [self.decode_scratch[last], self.decode_scratch[last + 1]];
            self.input
                .extend_from_slice(&self.decode_scratch[..read * 2]);
            self.decoder_position = self.decoder_position.saturating_add(read as u64);
            end += read as i128;
        }
        if self.eof {
            while end < end_exclusive {
                self.input.extend_from_slice(&self.last_frame);
                end += 1;
            }
            if self.target_frames.is_none() {
                self.target_frames = Some(scale_frame_count(
                    self.decoder_position,
                    self.source_rate,
                    self.target_rate,
                )?);
            }
        }
        Ok(())
    }

    fn trim_input(&mut self) -> Result<(), MediaError> {
        let (next_center, _) = self.source_position(self.target_position)?;
        let keep_from = i128::from(next_center) - self.lookback as i128;
        let drop_frames = usize::try_from((keep_from - self.input_start).max(0))
            .unwrap_or(usize::MAX)
            .min(self.input.len() / 2);
        if drop_frames > 0 {
            self.input.drain(..drop_frames * 2);
            self.input_start += drop_frames as i128;
        }
        Ok(())
    }

    fn read_frames(&mut self, out: &mut [f32]) -> Result<usize, MediaError> {
        let mut frames = out.len() / 2;
        if frames == 0 {
            return Ok(0);
        }
        if let Some(total) = self.target_frames {
            if self.target_position >= total {
                return Ok(0);
            }
            frames =
                frames.min(usize::try_from(total - self.target_position).unwrap_or(usize::MAX));
        }
        let frame_count = u64::try_from(frames)
            .map_err(|_| MediaError::Prefetch("output block exceeds u64 frames".to_string()))?;
        let last_target = self
            .target_position
            .checked_add(frame_count.saturating_sub(1))
            .ok_or_else(|| MediaError::Prefetch("target frame position overflow".to_string()))?;
        let (last_center, _) = self.source_position(last_target)?;
        let future = self.taps.saturating_sub(self.lookback);
        let required_end = i128::from(last_center) + future as i128;
        self.ensure_input(required_end)?;
        if let Some(total) = self.target_frames {
            frames = frames
                .min(usize::try_from(total.saturating_sub(self.target_position)).unwrap_or(0));
            if frames == 0 {
                return Ok(0);
            }
        }
        let (center, phase) = self.source_position(self.target_position)?;
        let base = usize::try_from(i128::from(center) - self.input_start).map_err(|_| {
            MediaError::Prefetch("resampler base lies outside its input window".to_string())
        })?;
        let step = f64::from(self.source_rate) / f64::from(self.target_rate);
        let reached =
            self.resampler
                .process(&self.input, &mut out[..frames * 2], base, phase, step);
        let expected = phase + frames as f64 * step;
        if reached + 1e-7 < expected {
            return Err(MediaError::Prefetch(
                "resampler input window did not cover the requested output block".to_string(),
            ));
        }
        self.target_position = self
            .target_position
            .checked_add(u64::try_from(frames).unwrap_or(u64::MAX))
            .ok_or_else(|| MediaError::Prefetch("target frame position overflow".to_string()))?;
        self.trim_input()?;
        Ok(frames)
    }

    fn seek(&mut self, target_frame: u64) -> Result<u64, MediaError> {
        if let Some(total) = self.target_frames
            && target_frame >= total
        {
            return Err(MediaError::SeekOutOfRange(target_frame));
        }
        let (center, _) = self.source_position(target_frame)?;
        let start = center.saturating_sub(self.lookback as u64);
        let landed = self.decoder.seek(start)?;
        self.input.clear();
        self.input_start = i128::from(landed);
        self.decoder_position = landed;
        self.target_position = target_frame;
        self.last_frame = [0.0; 2];
        self.pad_start = landed == 0;
        self.started = false;
        self.eof = false;
        Ok(target_frame)
    }
}

fn scale_frame_count(frames: u64, source_rate: u32, target_rate: u32) -> Result<u64, MediaError> {
    let source_rate = u128::from(source_rate);
    let numerator = u128::from(frames) * u128::from(target_rate);
    let rounded = (numerator + source_rate / 2) / source_rate;
    u64::try_from(rounded)
        .map_err(|_| MediaError::Prefetch("resampled frame count exceeds u64".to_string()))
}

/// A deck-side reader over a decoded window of a media file.
pub struct Prefetcher {
    ring: Arc<Ring>,
    handle: Option<JoinHandle<()>>,
    info: MediaInfo,
    window_frames: usize,
}

impl std::fmt::Debug for Prefetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prefetcher")
            .field("info", &self.info)
            .field("window_frames", &self.window_frames)
            .field("stats", &self.stats())
            .finish()
    }
}

impl Prefetcher {
    /// Open `path`, resampling the decoded stream to `target_sample_rate`.
    ///
    /// `MediaInfo.sample_rate` and `MediaInfo.frames` describe the target-rate timeline. Decode and
    /// resampling remain on the producer thread; the consumer still only copies from the fixed ring.
    pub fn open_resampled(
        path: &Path,
        config: PrefetchConfig,
        target_sample_rate: u32,
    ) -> Result<Self, MediaError> {
        if target_sample_rate == 0 {
            return Err(MediaError::Prefetch(
                "target sample rate must be non-zero".to_string(),
            ));
        }
        if config.window_frames < config.block_frames * 2 {
            return Err(MediaError::Prefetch(
                "window must hold at least two blocks".to_string(),
            ));
        }
        let decoder = StreamDecoder::open(path)?;
        let source_rate = decoder.info().sample_rate;
        if source_rate == 0 {
            return Err(MediaError::MissingSampleRate);
        }
        let target_frames = decoder
            .info()
            .frames
            .map(|frames| scale_frame_count(frames, source_rate, target_sample_rate))
            .transpose()?;
        let mut info = decoder.info().clone();
        info.sample_rate = target_sample_rate;
        info.frames = target_frames;
        let source = if source_rate == target_sample_rate {
            Source::Stream(decoder)
        } else {
            Source::Resampled(ResampledStream::new(
                decoder,
                target_sample_rate,
                target_frames,
                config.block_frames,
            )?)
        };
        Self::spawn(source, info, config)
    }

    /// Open `path` and start decoding into a window.
    ///
    /// The file is opened (and the codec built) synchronously so that a broken file fails here,
    /// not silently in the producer thread.
    pub fn open(path: &Path, config: PrefetchConfig) -> Result<Self, MediaError> {
        if config.window_frames < config.block_frames * 2 {
            return Err(MediaError::Prefetch(
                "window must hold at least two blocks".to_string(),
            ));
        }
        let decoder = StreamDecoder::open(path)?;
        let info = decoder.info().clone();
        Self::spawn(Source::Stream(decoder), info, config)
    }

    /// Open a file through the PCM cache policy (ADR-0008).
    ///
    /// Lossy files are decoded into `cache` once and then read from the entry; lossless files
    /// stream from the decoder exactly as [`Prefetcher::open`] does. The decision comes from the
    /// file alone — never from how the machine happens to be behaving.
    pub fn open_with_cache(
        path: &Path,
        config: PrefetchConfig,
        cache: &mut PcmCache,
    ) -> Result<Self, MediaError> {
        let probe = StreamDecoder::open(path)?;
        let info = probe.info().clone();
        drop(probe);

        let source = if info.format.needs_pcm_cache() && cache.config().enabled {
            cache.prepare(path)?;
            let key = PcmCache::key_for(path, &info, cache.config())?;
            let reader = cache.open_reader(&key)?;
            Source::Cached(reader)
        } else {
            Source::Stream(StreamDecoder::open(path)?)
        };

        Self::spawn(source, info, config)
    }

    fn spawn(
        mut decoder: Source,
        info: MediaInfo,
        config: PrefetchConfig,
    ) -> Result<Self, MediaError> {
        let ring = Arc::new(Ring::new(config.window_frames));

        let producer_ring = Arc::clone(&ring);
        let block_frames = config.block_frames;
        let handle = thread::Builder::new()
            .name(format!("dj-prefetch-{}", info.format.as_str()))
            .spawn(move || {
                let mut scratch = vec![0.0f32; block_frames * 2];
                loop {
                    if producer_ring.stopped.load(Ordering::Acquire) {
                        break;
                    }

                    let request = producer_ring.seek_request.load(Ordering::Acquire);
                    if request != NO_SEEK {
                        match decoder.seek(request) {
                            Ok(landed) => {
                                producer_ring.consumed.store(landed, Ordering::Release);
                                producer_ring.produced.store(landed, Ordering::Release);
                                producer_ring.eof.store(false, Ordering::Release);
                                producer_ring.seeks.fetch_add(1, Ordering::Relaxed);
                            }
                            Err(err) => producer_ring.record_error(err.to_string()),
                        }
                        producer_ring
                            .decoder_calls
                            .store(decoder.decoder_calls(), Ordering::Relaxed);
                        producer_ring.seek_request.store(NO_SEEK, Ordering::Release);
                        continue;
                    }

                    let consumed = producer_ring.consumed.load(Ordering::Acquire);
                    let produced = producer_ring.produced.load(Ordering::Acquire);
                    let filled = produced.saturating_sub(consumed);
                    let free = (producer_ring.capacity as u64).saturating_sub(filled);
                    if free == 0 {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }

                    let want =
                        usize::try_from(free.min(block_frames as u64)).unwrap_or(block_frames);
                    match decoder.read_frames(&mut scratch[..want * 2]) {
                        Ok(0) => {
                            producer_ring.eof.store(true, Ordering::Release);
                            thread::sleep(Duration::from_millis(5));
                        }
                        Ok(frames) => {
                            producer_ring.write_frames(produced, &scratch[..frames * 2]);
                            producer_ring
                                .produced
                                .store(produced + frames as u64, Ordering::Release);
                        }
                        Err(err) => {
                            producer_ring.record_error(err.to_string());
                            break;
                        }
                    }
                    producer_ring
                        .decoder_calls
                        .store(decoder.decoder_calls(), Ordering::Relaxed);
                }
            })
            .map_err(|err| MediaError::Prefetch(err.to_string()))?;

        Ok(Self {
            ring,
            handle: Some(handle),
            info,
            window_frames: config.window_frames,
        })
    }

    /// What the container says about the file.
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// Read up to `out.len() / 2` stereo frames from the window. Returns frames written.
    pub fn read_frames(&mut self, out: &mut [f32]) -> usize {
        let want = out.len() / 2;
        let start = self.ring.consumed.load(Ordering::Acquire);
        let end = self.ring.produced.load(Ordering::Acquire);
        let available = usize::try_from(end.saturating_sub(start)).unwrap_or(0);
        let take = want.min(available);
        if take == 0 {
            self.ring.starved.fetch_add(1, Ordering::Relaxed);
            return 0;
        }
        self.ring.copy_out(start, &mut out[..take * 2]);
        self.ring
            .consumed
            .store(start + take as u64, Ordering::Release);
        take
    }

    /// Ask the producer for `frame` without waiting for it.
    ///
    /// This is the audio-thread seek. [`Prefetcher::seek`] answers the same question but spins
    /// until the producer replies — inside a callback that spin is a stall of milliseconds, which
    /// is exactly what the RT contract forbids. A request that leaves the window therefore returns
    /// immediately and the deck plays silence (and counts an underrun) until the ring refills.
    pub fn request_seek(&mut self, frame: u64) -> Result<SeekOutcome, MediaError> {
        let start = self.ring.consumed.load(Ordering::Acquire);
        let end = self.ring.produced.load(Ordering::Acquire);
        if frame >= start && frame < end {
            self.ring.consumed.store(frame, Ordering::Release);
            return Ok(SeekOutcome::InsideWindow);
        }
        self.ring.seek_request.store(frame, Ordering::Release);
        // The window holds the place the play head is leaving. Keeping it would hand the deck the
        // material the jump was away from — a loop moved by a beat played the beat outside itself, and
        // the same window would be read as if it were the new position's. Dropping it makes the reader
        // wait for the producer, which is silence for a block and then the right material.
        self.ring.consumed.store(end, Ordering::Release);
        Ok(SeekOutcome::Requested)
    }

    /// Move the read cursor to `frame`, waiting for the producer when the target is outside the
    /// window. Offline rendering uses this for determinism; the audio callback must not.
    pub fn seek(&mut self, frame: u64) -> Result<SeekOutcome, MediaError> {
        if let SeekOutcome::InsideWindow = self.request_seek(frame)? {
            return Ok(SeekOutcome::InsideWindow);
        }

        let requested = Instant::now();
        self.ring.seek_request.store(frame, Ordering::Release);
        let deadline = requested + Duration::from_secs(2);
        while self.ring.seek_request.load(Ordering::Acquire) != NO_SEEK {
            if let Some(message) = self.error() {
                return Err(MediaError::Prefetch(message));
            }
            if Instant::now() > deadline {
                return Err(MediaError::Prefetch(
                    "the producer did not serve the seek in time".to_string(),
                ));
            }
            thread::sleep(Duration::from_micros(200));
        }
        Ok(SeekOutcome::Refilled {
            waited: requested.elapsed(),
        })
    }

    /// Wait until at least `frames` are buffered, or the file ends. Returns frames available.
    pub fn wait_ready(&mut self, frames: usize, timeout: Duration) -> Result<usize, MediaError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(message) = self.error() {
                return Err(MediaError::Prefetch(message));
            }
            let start = self.ring.consumed.load(Ordering::Acquire);
            let end = self.ring.produced.load(Ordering::Acquire);
            let available = usize::try_from(end.saturating_sub(start)).unwrap_or(0);
            if available >= frames || self.ring.eof.load(Ordering::Acquire) {
                return Ok(available);
            }
            if Instant::now() > deadline {
                return Ok(available);
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// Counters and current fill level.
    pub fn stats(&self) -> PrefetchStats {
        let start = self.ring.consumed.load(Ordering::Acquire);
        let end = self.ring.produced.load(Ordering::Acquire);
        PrefetchStats {
            buffered_frames: usize::try_from(end.saturating_sub(start)).unwrap_or(0),
            decoder_calls: self.ring.decoder_calls.load(Ordering::Relaxed),
            seeks: self.ring.seeks.load(Ordering::Relaxed),
            starved_reads: self.ring.starved.load(Ordering::Relaxed),
            eof: self.ring.eof.load(Ordering::Acquire),
            error: self.error(),
        }
    }

    /// Window size in frames.
    pub fn window_frames(&self) -> usize {
        self.window_frames
    }

    fn error(&self) -> Option<String> {
        self.ring.error.lock().ok().and_then(|slot| slot.clone())
    }
}

impl Drop for Prefetcher {
    fn drop(&mut self) {
        self.ring.stopped.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
