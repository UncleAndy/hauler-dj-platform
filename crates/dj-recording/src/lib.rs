//! Writing the master to a WAV file while it plays (DJP-MIX-005).
//!
//! The audio callback hands its frames to a lock-free ring and returns; a thread of its own drains
//! the ring into the file. Nothing in the callback touches a disk, allocates, or waits — the same
//! rule the engine keeps for everything else it does in the audio path (DJP-NFR-001).
//!
//! The recorder is started once with the folder and the depth the settings chose, and switched on and
//! off as often as the DJ likes: every switch on opens a new file named for the moment it began.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

pub mod clock;
pub mod ring;
pub mod wav;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::Ring;
use wav::Wav;

/// How often the writer looks at the ring.
const WRITER_INTERVAL: Duration = Duration::from_millis(4);

/// Frames the ring holds: four seconds of 48 kHz, far more than a late writer ever needs.
const RING_FRAMES: usize = 48_000 * 4;

/// What the next file will be: the folder and the accepted bit depth.
#[derive(Debug, Clone)]
struct Target {
    directory: PathBuf,
    bits: u8,
}

/// Where the recorder keeps its state between the callback and the writer.
#[derive(Debug)]
pub struct Recorder {
    ring: Arc<Ring>,
    /// Whether the DJ asked for a recording: read by the callback every block, written by the shell.
    wanted: Arc<AtomicBool>,
    /// Frames written into the current file.
    frames: Arc<AtomicU64>,
    /// Frames the ring dropped because the writer was late.
    overruns: Arc<AtomicU64>,
    /// Set to end the writer when the engine stops.
    stop: Arc<AtomicBool>,
    /// Where the next recording goes and how deep it is. Read by the writer when it opens a new file, so the
    /// engine can apply a settings change without restarting or disturbing a recording already in progress.
    target: Arc<Mutex<Target>>,
    /// The file the writer has open, for the report.
    current: Arc<Mutex<Option<PathBuf>>>,
    /// The last thing that went wrong, for the log.
    error: Arc<Mutex<Option<String>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Recorder {
    /// Start the writer over `directory`, writing `bits`-deep files at `rate`.
    ///
    /// The writer opens no file until the recording is switched on, so a machine that never records
    /// never touches the disk.
    pub fn start(directory: &Path, bits: u8, rate: u32) -> io::Result<Arc<Self>> {
        std::fs::create_dir_all(directory)?;
        let ring = Ring::new(RING_FRAMES);
        let wanted = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let overruns = Arc::new(AtomicU64::new(0));
        let current = Arc::new(Mutex::new(None::<PathBuf>));
        let error = Arc::new(Mutex::new(None::<String>));
        let target = Arc::new(Mutex::new(Target {
            directory: directory.to_path_buf(),
            bits: wav::accepted_bits(bits),
        }));

        let recorder = Arc::new(Self {
            ring: Arc::clone(&ring),
            wanted: Arc::clone(&wanted),
            frames: Arc::clone(&frames),
            overruns: Arc::clone(&overruns),
            stop: Arc::clone(&stop),
            target: Arc::clone(&target),
            current: Arc::clone(&current),
            error: Arc::clone(&error),
            thread: Mutex::new(None),
        });

        let rate = rate.max(1);
        let wanted_for_thread = Arc::clone(&wanted);
        let handle = std::thread::Builder::new()
            .name("dj-record".into())
            .spawn(move || {
                writer_loop(
                    ring,
                    wanted_for_thread,
                    stop,
                    frames,
                    overruns,
                    current,
                    error,
                    target,
                    rate,
                );
            })?;
        if let Ok(mut slot) = recorder.thread.lock() {
            *slot = Some(handle);
        }
        Ok(recorder)
    }

    /// Whether a recording is running.
    #[must_use]
    pub fn is_recording(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// Where the next file goes and how deep it is. Takes effect when a new recording is switched on; a file
    /// already being written keeps the folder and depth it was opened with.
    pub fn set_config(&self, directory: &Path, bits: u8) -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let bits = wav::accepted_bits(bits);
        let mut target = self
            .target
            .lock()
            .map_err(|_| io::Error::other("the recorder target lock is poisoned"))?;
        *target = Target {
            directory: directory.to_path_buf(),
            bits,
        };
        Ok(())
    }

    /// The depth the next recording will use, accepted by the WAV writer.
    #[must_use]
    pub fn bit_depth(&self) -> u8 {
        self.target.lock().map_or(24, |target| target.bits)
    }

    /// Switch the recording on, and return whether it is on now.
    pub fn set_recording(&self, on: bool) -> bool {
        if on && !self.is_recording() {
            // A new run counts its own frames and its own overruns: the numbers belong to the file.
            self.frames.store(0, Ordering::Relaxed);
            self.overruns.store(0, Ordering::Relaxed);
        }
        self.wanted.store(on, Ordering::Release);
        on
    }

    /// Frames written into the current file.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// Frames the writer had to drop.
    #[must_use]
    pub fn overruns(&self) -> u64 {
        self.overruns.load(Ordering::Relaxed)
    }

    /// The file being written, if any.
    #[must_use]
    pub fn path(&self) -> Option<PathBuf> {
        self.current.lock().ok().and_then(|slot| slot.clone())
    }

    /// The last thing that went wrong, if anything did.
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.error.lock().ok().and_then(|slot| slot.clone())
    }

    /// Hand one block of the master to the writer. The callback's only call.
    ///
    /// Does nothing at all while the recording is off: an idle recorder costs one atomic read.
    pub fn push(&self, block: &[f32], frames: usize) {
        if !self.wanted.load(Ordering::Relaxed) {
            return;
        }
        let frames = frames.min(block.len() / 2);
        for frame in 0..frames {
            let _ = self.ring.push(block[frame * 2], block[frame * 2 + 1]);
        }
    }

    /// Stop the writer and close the file.
    ///
    /// The last frames still in the ring are written before the file is closed: a recording that
    /// loses its tail is a recording that lost the mix.
    pub fn shutdown(&self) {
        self.wanted.store(false, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        if let Ok(mut slot) = self.thread.lock()
            && let Some(handle) = slot.take()
        {
            let _ = handle.join();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn writer_loop(
    ring: Arc<Ring>,
    wanted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    overruns: Arc<AtomicU64>,
    current: Arc<Mutex<Option<PathBuf>>>,
    error: Arc<Mutex<Option<String>>>,
    target: Arc<Mutex<Target>>,
    rate: u32,
) {
    let mut file: Option<Wav> = None;
    let mut chunk: Vec<f32> = Vec::with_capacity(16_384);
    loop {
        let stopping = stop.load(Ordering::Acquire);
        let on = wanted.load(Ordering::Acquire) && !stopping;

        if on && file.is_none() {
            let seconds = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|since| since.as_secs() as i64)
                .unwrap_or(0);
            // The lock is taken for a copy of two values, never while a file is written: the writer thread is not the
            // audio callback, and a settings change must not hold a recording up.
            let (directory, bits) = target.lock().map_or_else(
                |_| (std::env::temp_dir(), 24),
                |target| (target.directory.clone(), target.bits),
            );
            let path = unique_path(&directory, &clock::file_stem(seconds));
            match Wav::create(&path, rate, bits) {
                Ok(opened) => {
                    if let Ok(mut slot) = current.lock() {
                        *slot = Some(path);
                    }
                    file = Some(opened);
                }
                Err(failure) => {
                    if let Ok(mut slot) = error.lock() {
                        *slot = Some(format!("the recording file did not open: {failure}"));
                    }
                    wanted.store(false, Ordering::Release);
                }
            }
        }

        if let Some(opened) = file.as_mut() {
            chunk.clear();
            while let Some((left, right)) = ring.pop() {
                chunk.push(left);
                chunk.push(right);
                if chunk.len() >= 16_384 {
                    flush_chunk(opened, &mut chunk, &frames, &error);
                }
            }
            if !chunk.is_empty() {
                flush_chunk(opened, &mut chunk, &frames, &error);
            }
        } else {
            // Nothing is being written: what the callback pushed is nobody's, and a stale block must
            // not turn up at the head of the next file.
            while ring.pop().is_some() {}
        }
        overruns.store(ring.dropped(), Ordering::Relaxed);

        if !on && file.is_some() {
            if let Some(opened) = file.take()
                && let Err(failure) = opened.finish()
                && let Ok(mut slot) = error.lock()
            {
                *slot = Some(format!("the recording file did not close: {failure}"));
            }
            continue;
        }
        if stopping {
            // Drain what arrived after the last look, so the tail of the mix is in the file.
            if let Some(opened) = file.as_mut() {
                chunk.clear();
                while let Some((left, right)) = ring.pop() {
                    chunk.push(left);
                    chunk.push(right);
                }
                if !chunk.is_empty() {
                    flush_chunk(opened, &mut chunk, &frames, &error);
                }
            }
            if let Some(opened) = file.take()
                && let Err(failure) = opened.finish()
                && let Ok(mut slot) = error.lock()
            {
                *slot = Some(format!("the recording file did not close: {failure}"));
            }
            break;
        }
        std::thread::sleep(WRITER_INTERVAL);
    }
}

fn flush_chunk(
    file: &mut Wav,
    chunk: &mut Vec<f32>,
    frames: &AtomicU64,
    error: &Arc<Mutex<Option<String>>>,
) {
    let count = chunk.len() / 2;
    if let Err(failure) = file.write(chunk, count) {
        if let Ok(mut slot) = error.lock() {
            *slot = Some(format!(
                "the recording file did not take a block: {failure}"
            ));
        }
    } else {
        frames.fetch_add(count as u64, Ordering::Relaxed);
    }
    chunk.clear();
}

/// A path in `directory` that no earlier file has taken.
fn unique_path(directory: &Path, stem: &str) -> PathBuf {
    let first = directory.join(format!("{stem}.wav"));
    if !first.exists() {
        return first;
    }
    for suffix in 2.. {
        let candidate = directory.join(format!("{stem}-{suffix}.wav"));
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("the suffix loop has no end")
}
