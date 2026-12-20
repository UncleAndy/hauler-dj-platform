//! Reading and writing a track's own metadata from the engine side (DJP-DATA-006).
//!
//! Two moments matter. When a file is loaded, the cues and the loop it carried go back on the deck,
//! so a reload looks like a reload. When the user moves a cue or sets a loop, the change is sent to
//! this module from the graph and written here — never in the callback, which must not touch a file.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dj_domain::{BeatGrid, BeatSegment};
use dj_library::{Cue, Store, TrackMeta, fingerprint};

use crate::{MetaEdit, PreparedTrack};

/// How long the shutdown waits for the last edit to reach the disk before saying it gave up.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

/// The thread that turns deck edits into files (DJP-DATA-006).
///
/// The audio callback may not write a file, so edits are queued and written here, in order. Queued
/// means "not yet stored", and the process leaves as soon as the run loop stops — so the queue is
/// closed and the thread awaited on the way out. A cue the DJ set and the engine forgot is the one
/// failure this module exists to prevent.
pub struct MetaWriter {
    /// Our own sender: dropping it closes the queue, which is what ends the thread.
    queue: Option<Sender<MetaEdit>>,
    thread: Option<JoinHandle<()>>,
}

impl MetaWriter {
    /// Start the writer for a store, a volume and a music root.
    ///
    /// The returned sender goes to whoever publishes edits; the writer itself must outlive it and
    /// is dropped last, so the queue is closed after the graph is gone.
    pub fn spawn(store: Store, volume: String, root: PathBuf) -> (Self, Sender<MetaEdit>) {
        let (queue, receiver) = mpsc::channel::<MetaEdit>();
        let handoff = queue.clone();
        let thread = thread::Builder::new()
            .name("dj-meta".to_string())
            .spawn(move || {
                while let Ok(edit) = receiver.recv() {
                    if let Err(message) = write_edit(&store, &volume, &root, &edit) {
                        eprintln!("dj-engine: {message}");
                    }
                }
            })
            .ok();
        (
            Self {
                queue: Some(queue),
                thread,
            },
            handoff,
        )
    }
}

impl Drop for MetaWriter {
    fn drop(&mut self) {
        // Closing our side is what ends the queue: the thread finishes what is already in it.
        drop(self.queue.take());
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
        if thread.is_finished() {
            let _ = thread.join();
        } else {
            // A writer still running means another sender lives somewhere we do not control.
            // Saying so beats hanging the exit or pretending the edit was stored.
            eprintln!("dj-engine: the metadata writer is still busy; the last edit may be lost");
        }
    }
}

/// Fill a prepared track with what its file remembered.
///
/// A metadata file that cannot be read is not fatal: the track plays with no cues, and the reason
/// stays in the return value so the caller can report it instead of pretending nothing happened.
pub fn restore(
    prepared: &mut PreparedTrack,
    store: &Store,
    volume: &str,
    root: &Path,
) -> Option<String> {
    let path = prepared.path.clone()?;
    match store.load(volume, root, &path) {
        Ok(loaded) => {
            prepared.cues = loaded
                .meta
                .cues
                .iter()
                .map(|cue| (cue.slot, cue.frame))
                .collect();
            prepared.cue_meta = loaded
                .meta
                .cues
                .iter()
                .map(|cue| (cue.slot, cue.label.clone(), cue.color.clone()))
                .collect();
            // The two ends of the track: Start is where a load puts the playhead, Stop is the finish AutoMix
            // counts back from. A record written before they existed carries neither, and the deck keeps its own.
            prepared.start = loaded.meta.start;
            prepared.stop = loaded.meta.stop;
            // Loops come back on their pads, not as one active loop: which four bars were being played
            // when the file was closed is not something a track remembers.
            prepared.pad_loops = loaded
                .meta
                .loops
                .iter()
                .map(|stored| (stored.slot, stored.start, stored.end))
                .collect();
            // A locked grid is a decision too: the deck must say so the moment the track arrives, and
            // refuse both the measurement and the editor from that first publish.
            prepared.static_info.analysis_lock = loaded.meta.analysis_lock;
            if let Some(track) = prepared.track.as_mut() {
                track.analysis_lock = loaded.meta.analysis_lock;
            }
            // A stored grid outranks the measurement: either the DJ moved it or the analysis was
            // locked, and both are decisions the detector may not overwrite (DJP-SYNC-003).
            if let Some(stored) = loaded.meta.beatgrid.as_ref() {
                // The file states a tempo and pins the rest with anchors; the grid is what the rest of
                // the program speaks. A stored grid that cannot be a grid is ignored rather than trusted.
                let rate = f64::from(prepared.static_info.source_rate);
                let anchors: Vec<(u64, u64, Option<f64>)> = stored
                    .anchors
                    .iter()
                    .map(|anchor| (anchor.frame, anchor.beat, anchor.bpm))
                    .collect();
                let grid = BeatGrid::from_stored(
                    stored.bpm,
                    stored.first_beat_frame,
                    &anchors,
                    rate,
                    stored.beats_per_bar,
                );
                if let Some(grid) = grid {
                    prepared.grid = Some(grid.clone());
                    prepared.static_info.grid = Some(grid.clone());
                    if let Some(track) = prepared.track.as_mut() {
                        track.bpm = Some(grid.dominant_bpm(track.duration_frames));
                        track.first_beat_frame = Some(grid.first_beat_frame());
                        track.grid = Some(grid);
                    }
                    prepared.static_info.track = prepared.track.clone();
                } else if let Some(track) = prepared.track.as_mut() {
                    track.bpm = Some(stored.bpm);
                    track.first_beat_frame = Some(stored.first_beat_frame);
                    prepared.static_info.track = prepared.track.clone();
                }
            }
            // A key in the file is a decision — the DJ's ear, or another program's — and outranks the
            // measurement the loader has just made.
            if let Some(stored) = loaded.meta.key.clone() {
                // The deck speaks the circle of fifths whatever the file holds: a key written by an
                // older build is a name (`A# major`), and a name is translated rather than shown. A
                // value this build cannot read — another program's Camelot code, a hand note — is
                // shown as it stands, because guessing at it would be worse than repeating it.
                let shown = dj_analysis::key::Key::from_name(&stored)
                    .map(|key| key.traktor())
                    .unwrap_or(stored);
                if let Some(track) = prepared.track.as_mut() {
                    track.key = Some(shown);
                }
                prepared.static_info.track = prepared.track.clone();
            }
            loaded.conflict.map(|(loser, winner)| {
                format!(
                    "{}: metadata disagreed (revision {} vs {}), used {}",
                    path.display(),
                    loser.revision,
                    winner.revision,
                    winner.revision
                )
            })
        }
        Err(error) => Some(format!("{}: {error}", path.display())),
    }
}

/// Store the measured grid, unless the file already carries one.
///
/// Returns whether a write happened. A stored grid is a decision — the DJ's manual shift, or an
/// analysis locked against re-measurement — so the detector never replaces one (DJP-MEDIA-006).
/// `force` is the DJ asking: the grid is replaced and the file is locked against the next automatic
/// measurement, because a hand edit outranks a detector.
/// One grid measurement: the answer, how sure it is and which path produced it.
pub struct GridReading<'a> {
    /// The grid to store.
    pub grid: &'a BeatGrid,
    /// How much of the onset energy the grid explains, 0…1.
    pub confidence: Option<f32>,
    /// `beat model full`, `built-in detector` or `manual`.
    pub model: &'a str,
}

/// Store a measured grid without its confidence: the old call shape, kept for edits and tests.
pub fn write_beatgrid(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    grid: &BeatGrid,
    force: bool,
) -> Result<bool, String> {
    write_beatgrid_reading(
        store,
        volume,
        root,
        path,
        &GridReading {
            grid,
            confidence: None,
            model: "manual",
        },
        force,
    )
}

/// Store a measured grid with the confidence and the model that produced it.
pub fn write_beatgrid_reading(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    reading: &GridReading<'_>,
    force: bool,
) -> Result<bool, String> {
    let grid = reading.grid;
    if !grid.bpm().is_finite() || grid.bpm() <= 0.0 {
        return Ok(false);
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            (TrackMeta::new(print, now_ms), false)
        }
    };
    // A stored grid is a decision, unless the DJ asked for the measurement again: then the answer
    // replaces it, lock or no lock.
    if !force && (meta.analysis_lock || meta.beatgrid.is_some()) {
        return Ok(false);
    }
    // A stored grid is already the decision: the condition above keeps the automatic pass away from a
    // track that has one, so no flag is needed for that. The lock is the DJ's switch and stays his —
    // setting it here took the Measure button away the moment he used it once.
    // One number stands for the track: the stretch that plays longest, not the one the file happens to start with. A
    // list built from this row shows the tempo a DJ mixes with (owner's rule, 26.11).
    let dominant = grid.dominant_bpm(meta.fingerprint.duration_frames);
    meta.beatgrid = Some(dj_library::BeatGrid {
        bpm: dominant,
        first_beat_frame: grid.first_beat_frame(),
        beats_per_bar: grid.beats_per_bar(),
        anchors: grid
            .stored_anchors()
            .into_iter()
            .map(|(frame, beat, bpm)| dj_library::Anchor {
                frame,
                beat,
                bpm: Some(bpm),
            })
            .collect(),
    });
    meta.tempo_confidence = reading.confidence;
    meta.tempo_model = Some(reading.model.to_owned());
    meta.analysis_version = dj_library::meta::ANALYSIS_VERSION;
    if existed {
        meta.bump(now_ms);
    }
    // What the file now says, in one line: a list that shows the wrong tempo is either a record written differently or
    // a list not asked again, and this line tells the two apart without guessing (owner's report, 26.11: an edited grid
    // still showed the old colour).
    let stretches: Vec<String> = grid
        .segments()
        .iter()
        .map(|segment| format!("{:.2}", segment.bpm))
        .collect();
    crate::log::info(format!(
        "{}: grid {:.2} BPM, {} stretch(es) [{}]{}",
        path.display(),
        dominant,
        stretches.len(),
        stretches.join(" / "),
        match meta
            .beatgrid
            .as_ref()
            .map(dj_library::meta::BeatGrid::bpm_trend)
        {
            None | Some("") => "",
            Some(trend) => match trend {
                "\u{2197}" => ", the list will mark it rising",
                "\u{2198}" => ", the list will mark it falling",
                _ => ", the list will mark it as moving both ways",
            },
        }
    ));
    store
        .save(volume, root, path, &meta)
        .map(|_| {
            refresh_row(path, &meta);
            // A grid the DJ asked for — an edit, or the Measure button — is what the list shows as a number and a
            // colour, and the window asks again (owner's report, 26.11). A measurement that came with an import is not
            // counted: it writes forty grids in a row, and a list replaced forty times is the list moving under the DJ's
            // hands (the selection check holds exactly that).
            if force {
                GRIDS_WRITTEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            true
        })
        .map_err(|error| error.to_string())
}

/// Raise or lower the analysis lock of one track, in both copies of its metadata.
///
/// A locked grid is a decision: the measurement must not replace it and the editor must not move it. The flag
/// travels with the file, so it is written where the rest of the decision lives — the record beside the track
/// and the mirror of it.
/// Which file a lock belongs to: the deck's own file first, then the path the client sent.
///
/// A client that reconnected to a running engine never loaded anything and carries an empty path; the
/// engine is the one that knows which file the deck plays. Writing beside `""` made the engine refuse
/// the lock with "No such file or directory" and the button looked dead (owner's report, 2026-11-19).
/// Whether the DJ has locked this track's numbers. The lock is a decision about the file, so it has to be read
/// where the file is measured — a batch that trusted the list would rewrite exactly what the lock keeps.
pub fn analysis_locked(store: &Store, volume: &str, root: &Path, path: &Path) -> bool {
    store
        .load(volume, root, path)
        .map(|loaded| loaded.meta.analysis_lock)
        .unwrap_or(false)
}

pub fn analysis_lock_target(deck_path: Option<&str>, command_path: &str) -> Option<PathBuf> {
    if let Some(path) = deck_path
        && !path.trim().is_empty()
    {
        return Some(PathBuf::from(path));
    }
    let named = command_path.trim();
    if named.is_empty() {
        None
    } else {
        Some(PathBuf::from(named))
    }
}

pub fn set_analysis_lock(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    enabled: bool,
) -> Result<bool, String> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            (TrackMeta::new(print, now_ms), false)
        }
    };
    if existed && meta.analysis_lock == enabled {
        return Ok(false);
    }
    meta.analysis_lock = enabled;
    if existed {
        meta.bump(now_ms);
    }
    store
        .save(volume, root, path, &meta)
        .map(|_| {
            refresh_row(path, &meta);
            true
        })
        .map_err(|error| error.to_string())
}

/// Whether a stored loudness correction is a real measurement.
///
/// A zero or absent correction means the field was never filled (or came from an older pass that
/// left it empty), so the batch analysis treats it as missing and measures it again.
pub fn has_loudness_correction(value: Option<f64>) -> bool {
    value.is_some_and(|db| db.is_finite() && db != 0.0)
}

/// Measure the file's gated level and store its auto-gain correction.
///
/// The correction is a property of the master: once the record carries it, measuring again only costs a
/// full decode for the same number. `force` is the DJ asking for the measurement again. A zero or
/// absent correction is not a measurement and is always replaced.
pub fn measure_auto_gain(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    force: bool,
) -> bool {
    let known = store
        .load(volume, root, path)
        .ok()
        .map(|loaded| loaded.meta);
    if !force
        && known
            .as_ref()
            .is_some_and(|meta| has_loudness_correction(meta.auto_gain_db))
    {
        return false;
    }
    match dj_analysis::loudness::analyse(path, 1.0) {
        Ok(loudness) => {
            match write_auto_gain(store, volume, root, path, loudness.correction_db, force) {
                Ok(wrote) => {
                    if wrote {
                        crate::log::info(format!(
                            "{}: loudness correction {:.2} dB",
                            path.display(),
                            loudness.correction_db
                        ));
                    }
                    wrote
                }
                Err(error) => {
                    crate::log::error(format!("{}: loudness record: {error}", path.display()));
                    false
                }
            }
        }
        Err(error) => {
            crate::log::error(format!("{}: loudness: {error}", path.display()));
            false
        }
    }
}

/// Measure a file's tempo, key and level and keep them beside it (DJP-MEDIA-004).
///
/// All three measurements are full decodes, so this never runs on a client thread: the import worker calls
/// it for a file that arrived without metadata, and the analysis worker calls it when the DJ asks.
/// Without `force` only the missing fields are measured — a stored grid or a key is a decision, and
/// measuring it again would cost a decode and could answer differently.
pub fn analyze_file(store: &Store, volume: &str, root: &Path, path: &Path, force: bool) -> bool {
    let grid = measure_grid(store, volume, root, path, force);
    let key = measure_key(store, volume, root, path, force);
    let gain = measure_auto_gain(store, volume, root, path, force);
    let kept = store
        .load(volume, root, path)
        .ok()
        .map(|loaded| loaded.meta);
    crate::log::info(format!(
        "analysis of {}: measured {}, grid {}, key {}, gain {}",
        path.display(),
        grid || key || gain,
        kept.as_ref()
            .and_then(|meta| meta.beatgrid.as_ref())
            .map(|grid| format!("{:.2}", grid.bpm))
            .unwrap_or_else(|| "none".to_string()),
        kept.as_ref()
            .and_then(|meta| meta.key.clone())
            .unwrap_or_else(|| "none".to_string()),
        kept.as_ref()
            .and_then(|meta| meta.auto_gain_db)
            .map(|db| format!("{db:.2}"))
            .unwrap_or_else(|| "none".to_string())
    ));
    grid || key || gain
}

/// Measure missing Base fields from audio already decoded by the caller.
///
/// The batch Detailed pass needs the same mono signal for Base and for deep analysis, so decoding once here
/// removes the duplicate full-file decode of an unanalysed track. The loudness correction is the one Base
/// field that still reads stereo, so it decodes the file only when the record has no correction yet.
pub fn analyze_decoded_file(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    mono: &[f32],
    rate: f64,
    force: bool,
) -> bool {
    let grid = measure_grid_with(store, volume, root, path, force, Some((mono, rate)));
    let key = measure_key_with(store, volume, root, path, force, Some((mono, rate)));
    let gain = measure_auto_gain(store, volume, root, path, force);
    grid || key || gain
}

/// Сетка и запись о ней: единственная половина измерения, которая берёт сессию модели.
///
/// Сессия одна на процесс и не может считаться из двух нитей сразу (`Session::run(&mut self)`), поэтому этот
/// проход — узкое место батареи; ключ сюда не ходит (см. `measure_key`).
pub fn measure_grid(store: &Store, volume: &str, root: &Path, path: &Path, force: bool) -> bool {
    measure_grid_with(store, volume, root, path, force, None)
}

fn measure_grid_with(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    force: bool,
    decoded: Option<(&[f32], f64)>,
) -> bool {
    let known = store
        .load(volume, root, path)
        .ok()
        .map(|loaded| loaded.meta);
    if !force && known.as_ref().is_some_and(|meta| meta.beatgrid.is_some()) {
        // A record written before confidence was stored keeps its grid, but the Detailed
        // pass still needs a number for danceability. Measure the confidence once without
        // replacing the grid: the DJ's grid is a decision, the confidence is a measurement.
        if let Some(meta) = known
            && meta.tempo_confidence.is_none()
            && let Some(found) = match decoded {
                Some((mono, rate)) => crate::beatmodel::analyse_decoded(path, mono, rate),
                None => crate::beatmodel::analyse(path),
            }
        {
            let mut meta = meta;
            meta.tempo_confidence = Some(found.confidence);
            meta.tempo_model = Some(crate::beatmodel::source().to_string());
            if store.save(volume, root, path, &meta).is_ok() {
                refresh_row(path, &meta);
                crate::log::info(format!(
                    "{}: measured tempo confidence {:.3} for the stored grid",
                    path.display(),
                    found.confidence
                ));
            }
        }
        return false;
    }
    let Some(found) = (match decoded {
        Some((mono, rate)) => crate::beatmodel::analyse_decoded(path, mono, rate),
        None => crate::beatmodel::analyse(path),
    }) else {
        return false;
    };
    let segments: Vec<BeatSegment> = found
        .segments
        .iter()
        .map(|segment| BeatSegment {
            frame: segment.first_beat_frame,
            beat: segment.beat,
            bpm: segment.bpm,
        })
        .collect();
    let Some(grid) =
        BeatGrid::from_segments(segments).map(|grid| grid.with_beats_per_bar(found.metre))
    else {
        return false;
    };
    write_beatgrid_reading(
        store,
        volume,
        root,
        path,
        &GridReading {
            grid: &grid,
            confidence: Some(found.confidence),
            model: crate::beatmodel::source(),
        },
        force,
    )
    .is_ok()
}

/// Ключ и запись о нём: полный декод, спектр и профили — чистая арифметика на CPU, без модели и без её замка.
///
/// Поэтому ключ живёт в своей очереди: он не ждёт, пока освободится сессия модели, и не заставляет её ждать.
pub fn measure_key(store: &Store, volume: &str, root: &Path, path: &Path, force: bool) -> bool {
    measure_key_with(store, volume, root, path, force, None)
}

fn measure_key_with(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    force: bool,
    decoded: Option<(&[f32], f64)>,
) -> bool {
    let known = store
        .load(volume, root, path)
        .ok()
        .map(|loaded| loaded.meta);
    if !force && known.as_ref().is_some_and(|meta| meta.key.is_some()) {
        return false;
    }
    let model_key = match decoded {
        Some((mono, rate)) => crate::keymodel::analyse_decoded(path, mono, rate),
        None => crate::keymodel::analyse(path),
    };
    if let Some((key, confidence)) = model_key {
        let reading = KeyReading {
            key: key.traktor(),
            confidence: Some(confidence),
            model: "openkeyscan3".to_string(),
        };
        return write_key(store, volume, root, path, &reading, force).is_ok();
    }
    let builtin = match decoded {
        Some((mono, rate)) => Ok(dj_analysis::key::detect(mono, rate)),
        None => dj_analysis::key::analyse(path),
    };
    match builtin {
        Ok(Some(key)) => {
            let reading = KeyReading {
                key: key.traktor(),
                confidence: None,
                model: "built-in detector".to_string(),
            };
            write_key(store, volume, root, path, &reading, force).is_ok()
        }
        Ok(None) => {
            crate::log::info(format!("{}: no key found", path.display()));
            false
        }
        Err(error) => {
            crate::log::error(format!("{}: key: {error}", path.display()));
            false
        }
    }
}

/// Whether the file has been left alone since its record was written: an older timestamp, and the same length.
///
/// A tag edited in another program rewrites the file, so its timestamp moves forward; a different file under the same
/// name almost always has a different length. Both answers come from one `stat` — no open, no read, no decode — which is
/// what makes a resumed rescan cheap on the part of the collection that is already done (owner's request, 02.12).
///
/// The one case this cannot see is a file replaced by one of exactly the same length and with an older timestamp; such
/// a copy is the exception, and the next full pass over the collection reads its tags anyway.
fn untouched_since(path: &Path, meta: &TrackMeta) -> bool {
    let Ok(found) = std::fs::metadata(path) else {
        return false;
    };
    if found.len() != meta.fingerprint.size {
        return false;
    }
    let Ok(modified) = found.modified() else {
        return false;
    };
    let Ok(since) = modified.duration_since(UNIX_EPOCH) else {
        return false;
    };
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX) <= meta.updated_at_ms
}

/// What a rescan does to one file: name it, identify it, and measure nothing else.
///
/// The rescan's job is the list — which tracks the collection holds, what they are called and which of them are the same
/// recording. The one measurement it makes is the identity: the chromaprint that says whether two files are one track
/// (DJP-MEDIA-005). Tempo, key, waveform and loudness are **not** measured here: each of them costs a full decode and
/// each of them is a decision about a track, and a rescan that quietly re-measured a whole collection is the owner's
/// complaint of 02.12 («при рескане НЕ ДЕЛАЕТСЯ ДЕТАЛЬНЫЙ АНАЛИЗ»).
///
/// A record that is already beside the file is used as it stands: its grid, key, gain and cues return from `.djmeta`
/// instead of being measured again. Only the names are read again — that is a tag read, not a decode — because a track
/// whose tag was fixed in another program has to appear under its new name. And when the file has not been touched at
/// all since its record was written (an older timestamp, the same length), even that read is skipped: the file is not
/// opened.
///
/// Returns whether the record was written.
pub fn rescan_file(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    index: Option<&mut dj_library::Index>,
) -> bool {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => match fingerprint::of_path(path) {
            Ok(print) => (TrackMeta::new(print, now_ms), false),
            // A file that cannot even be fingerprinted is not this walk's business: the caller counts it as skipped and
            // the log line below says which file it was.
            Err(error) => {
                crate::log::error(format!("{}: cannot identify: {error}", path.display()));
                return false;
            }
        },
    };
    // A record that is complete, and a file nobody has touched since: nothing to do, and nothing to open. This is the
    // whole saving of a resumed rescan — the part of the collection that is already done costs one `stat` per track
    // instead of a tag read.
    if existed && meta.chromaprint.is_some() && untouched_since(path, &meta) {
        return false;
    }
    let mut changed = !existed;
    if let Ok(tags) = dj_library::tags::read(path) {
        let genres = dj_library::genres::split(&tags.genre);
        let names = dj_library::meta::FileTags {
            artist: tags.artist,
            album: tags.album,
            title: tags.title,
            genres: genres.iter().map(|genre| genre.name.clone()).collect(),
            genre_raw: dj_library::meta::FileTags::genre_raw_from(&tags.genre),
        };
        if meta.tags.as_ref() != Some(&names) {
            meta.tags = Some(names);
            changed = true;
        }
    }
    // The identity is the only thing measured here, and only when the record does not already carry one: a collection
    // imported once has its print, and decoding every track again to learn what is already written down would make the
    // rescan as long as the import.
    if meta.chromaprint.is_none() {
        let title = meta
            .tags
            .as_ref()
            .map(|tags| tags.title.as_str())
            .unwrap_or("");
        match dj_library::identity::of_file(path, title) {
            Ok(identity) => {
                if !identity.chromaprint.is_empty() {
                    meta.chromaprint = Some(dj_library::meta::encode_print(&identity.chromaprint));
                    changed = true;
                }
                if identity.sample_rate > 0 {
                    let frames = identity
                        .duration_ms
                        .saturating_mul(u64::from(identity.sample_rate))
                        / 1_000;
                    meta.fingerprint.duration_frames = Some(frames);
                    meta.fingerprint.sample_rate = Some(identity.sample_rate);
                    changed = true;
                }
            }
            Err(error) => crate::log::error(format!(
                "{}: cannot identify the recording: {error}",
                path.display()
            )),
        }
    }
    if !changed {
        return false;
    }
    if existed {
        meta.bump(now_ms);
    }
    if store.save(volume, root, path, &meta).is_err() {
        return false;
    }
    if let Some(index) = index {
        let _ = index.upsert(&row_of(&meta, path));
    }
    true
}

/// Fill the names a collection list reads, once per file.
///
/// An import from before the names travelled in the record has none, and a list that shows an empty
/// album forever is a list nobody uses. The tags are read once and kept beside the file.
pub fn write_names(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    force: bool,
    index: Option<&mut dj_library::Index>,
) -> bool {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let Ok(print) = fingerprint::of_path(path) else {
                return false;
            };
            (TrackMeta::new(print, now_ms), false)
        }
    };
    if meta.tags.is_some() && !force {
        return false;
    }
    let Ok(tags) = dj_library::tags::read(path) else {
        return false;
    };
    let genres = dj_library::genres::split(&tags.genre);
    if tags.artist.trim().is_empty()
        && tags.title.trim().is_empty()
        && tags.album.trim().is_empty()
        && genres.is_empty()
    {
        return false;
    }
    meta.tags = Some(dj_library::meta::FileTags {
        artist: tags.artist,
        album: tags.album,
        title: tags.title,
        genres: genres.iter().map(|genre| genre.name.clone()).collect(),
        genre_raw: dj_library::meta::FileTags::genre_raw_from(&tags.genre),
    });
    if existed {
        meta.bump(now_ms);
    }
    if store.save(volume, root, path, &meta).is_err() {
        return false;
    }
    if let Some(index) = index {
        let row = row_of(&meta, path);
        // The database is a cache over the record: a failed write is reported, and the collection
        // still has its names. The rebuild fills the row later.
        if let Err(error) = index.upsert_with_genres(&row, &genres) {
            eprintln!("dj-engine: index write failed for {}: {error}", row.path);
        }
    }
    true
}

/// The index row for a record: what the browser sorts by, and what a search looks in.
///
/// The row is built from the record, not from the file: a name the DJ corrected is the name the list
/// shows. `genre` is the raw tag joined back together — the links, not this column, decide what the
/// track belongs to.
/// Put the record that was just written into the collection, so the list shows it without a rescan.
///
/// The list is built from the index, and a record on disk that the index has not seen is a track whose
/// tempo, key and rating are all missing on screen. A write that changes what the row says calls this: a
/// grid, a key, a lock, the names.
/// How many stored grids have been written since this process started.
///
/// The window holds a list it asked for once. An edit of the grid or a measurement changes the tempo and the flag behind
/// that list, and without a word from the engine the list keeps saying what used to be true — the row of a track whose
/// grid was just edited went on showing the old tempo, because nothing told the window to ask again (owner's report,
/// 26.11). The counter is that word: it moves when a grid lands, and a client asks once per move.
///
/// A lock is deliberately not counted: it changes one flag of one row, the window patches that row where it stands, and a
/// page replaced under the DJ's press drags the list out from under him (the lock check holds exactly that).
pub static GRIDS_WRITTEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn refresh_row(path: &Path, meta: &TrackMeta) {
    let row = row_of(meta, path);
    if let Ok(mut index) = dj_library::Index::open_default() {
        let _ = index.upsert(&row);
        // The base side table answers "how deep this track's analysis has gone": a row there means the measure
        // ran. A lock or a name edit must not write one onto an unmeasured track, or the page would read a
        // base-level track that was never measured at all.
        if meta.beatgrid.is_some()
            || meta.key.is_some()
            || meta.tempo_confidence.is_some()
            || meta.key_confidence.is_some()
        {
            let notes = dj_library::TrackAnalysis {
                key_confidence: meta.key_confidence,
                key_model: meta.key_model.clone().unwrap_or_default(),
                tempo_confidence: meta.tempo_confidence,
                tempo_model: meta.tempo_model.clone().unwrap_or_default(),
                analysis_version: meta.analysis_version,
            };
            let _ = index.set_analysis(&row.fingerprint, &notes);
        }
        let _ = index.set_bounds(&row.fingerprint, meta.start, meta.stop);
        if let Some(detailed) = meta.detailed.as_ref() {
            let _ = index.set_detailed(&row.fingerprint, detailed);
        }
    }
    // The index is a cache the list reads through a page; the screen needs the row itself, and it needs it
    // now — a track analysed on its way into a deck shows its tempo on the deck and, without this, nowhere
    // else until the page is asked again.
    announce_row(row);
}

/// Where a refreshed row goes so the screen hears about it. The engine sets this once, at start.
///
/// A global, like the log: the writers are the loader thread, the measurement batch and the edits, and
/// threading a handle through every one of them to reach one queue is a lot of plumbing for one line.
type RowSink = Box<dyn Fn(dj_library::TrackRow) + Send + Sync>;

static ROW_SINK: std::sync::OnceLock<std::sync::Mutex<Option<RowSink>>> =
    std::sync::OnceLock::new();

/// Say where refreshed rows go. Called once, by the engine, with the cells that publish snapshots.
pub fn set_row_sink(sink: RowSink) {
    let slot = ROW_SINK.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut held) = slot.lock() {
        *held = Some(sink);
    }
}

/// Hand a refreshed row over, if anybody is listening.
///
/// Public because it is the seam the sink is measured at: a test installs a sink and hands a row over
/// without an index on disk.
pub fn announce_row(row: dj_library::TrackRow) {
    let Some(slot) = ROW_SINK.get() else {
        return;
    };
    if let Ok(held) = slot.lock()
        && let Some(sink) = held.as_ref()
    {
        sink(row);
    }
}

pub fn row_of(meta: &TrackMeta, path: &Path) -> dj_library::TrackRow {
    let tags = meta.tags.clone().unwrap_or_default();
    dj_library::TrackRow {
        fingerprint: meta.fingerprint.key(),
        path: path.to_string_lossy().into_owned(),
        artist: tags.artist,
        title: tags.title,
        album: tags.album,
        genre: tags.genres.join(", "),
        year: None,
        bpm: meta.beatgrid.as_ref().map(|grid| grid.bpm),
        musical_key: meta.key.clone(),
        rating: meta.rating,
        duration_frames: meta.fingerprint.duration_frames,
        sample_rate: meta.fingerprint.sample_rate,
        gain: meta.gain,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: meta.analysis_lock,
        // The same reading of the record the library makes: a row refreshed after an edit must say what a row rebuilt
        // from the file says, and a hard-coded answer here once made every edited grid look like one tempo (owner's
        // report, 26.11).
        bpm_trend: meta
            .beatgrid
            .as_ref()
            .map(dj_library::meta::BeatGrid::bpm_trend)
            .unwrap_or_default()
            .to_owned(),
        // The same rule the side tables apply, read off the record.
        analysis_level: dj_library::index::analysis_level::of_record(meta).to_owned(),
    }
}

/// One key measurement: the answer, its confidence and the detector that produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyReading {
    /// The key in the app's notation (`9m`).
    pub key: String,
    /// Softmax of the winning class, when a model produced the answer.
    pub confidence: Option<f32>,
    /// `openkeyscan3`, `built-in detector` or `manual`.
    pub model: String,
}

/// Store the measured key, unless the file already carries one.
///
/// A key already in the file is a decision — the DJ's ear, or another program's — and a detector does
/// not overrule it. `force` is the DJ asking for the measurement again.
pub fn write_key(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    reading: &KeyReading,
    force: bool,
) -> Result<bool, String> {
    if reading.key.trim().is_empty() {
        return Ok(false);
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            (TrackMeta::new(print, now_ms), false)
        }
    };
    if !force && meta.key.is_some() {
        return Ok(false);
    }
    meta.key = Some(reading.key.clone());
    meta.key_confidence = reading.confidence;
    meta.key_model = Some(reading.model.clone());
    meta.analysis_version = dj_library::meta::ANALYSIS_VERSION;
    if existed {
        meta.bump(now_ms);
    }
    store
        .save(volume, root, path, &meta)
        .map(|_| {
            refresh_row(path, &meta);
            true
        })
        .map_err(|error| error.to_string())
}

/// The four quadrants of the deep-1 proxy, the second opinion beside CLAP2.
pub fn proxy_mood_label(valence: f32, arousal: f32) -> &'static str {
    if valence >= 0.5 {
        if arousal >= 0.5 { "euphoric" } else { "calm" }
    } else if arousal >= 0.5 {
        "aggressive"
    } else {
        "sad"
    }
}

/// Turn the analysis result into the record's feature set (deep-2 fields stay empty for now).
pub fn detailed_of(features: &dj_analysis::Detailed) -> dj_library::DetailedFeatures {
    dj_library::DetailedFeatures {
        version: dj_library::meta::ANALYSIS_VERSION,
        loudness_db: features.loudness_db,
        lra: features.lra,
        crest_factor: features.crest_factor,
        energy: features.energy,
        band_balance: features.band_balance,
        onset_density: features.onset_density,
        bass_punch: features.bass_punch,
        danceability: features.danceability,
        arousal: features.arousal,
        valence_proxy: features.valence_proxy,
        energy_curve: features.energy_curve.clone(),
        timbre_vec: features.timbre_vec.clone(),
        stem_balance: None,
        drum_onset_density: None,
        intro_end_ms: features.intro_end_ms,
        outro_start_ms: features.outro_start_ms,
        lead_score: None,
        backing_score: None,
        lead_activity: None,
        backing_activity: None,
        harmonic_ratio: None,
        vocal_score: None,
        vocal_activity: None,
        valence: None,
        mood_tags: None,
        mood_clap2_label: None,
        mood_clap2_scores: None,
        mood_clap2_margin: None,
        mood_proxy_label: Some(
            proxy_mood_label(features.valence_proxy, features.arousal).to_string(),
        ),
        mood_agreement: None,
        mood_model: None,
        clean_intro: None,
        clean_outro: None,
        model: Some("deep-1".to_string()),
    }
}

/// Store the cheap Detailed measurements beside the track.
///
/// The lock keeps the whole pass away from a file the DJ froze: the batch filters locked paths, and
/// this is the second guard, where the record is actually opened.
pub fn write_detailed(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    features: &dj_library::DetailedFeatures,
) -> Result<bool, String> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            (TrackMeta::new(print, now_ms), false)
        }
    };
    if meta.analysis_lock {
        return Ok(false);
    }
    meta.detailed = Some(features.clone());
    meta.analysis_version = dj_library::meta::ANALYSIS_VERSION;
    if existed {
        meta.bump(now_ms);
    }
    store
        .save(volume, root, path, &meta)
        .map(|_| {
            refresh_row(path, &meta);
            true
        })
        .map_err(|error| error.to_string())
}

/// Store the loudness correction, unless the file already carries one.
///
/// The correction is a property of the master: measuring it again would cost a full decode to reach the same
/// number. `force` is the DJ asking for the measurement again — a remaster, or a record written by a build that
/// kept no correction at all.
pub fn write_auto_gain(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
    correction_db: f32,
    force: bool,
) -> Result<bool, String> {
    if !correction_db.is_finite() {
        return Ok(false);
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    let (mut meta, existed) = match store.load(volume, root, path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            (TrackMeta::new(print, now_ms), false)
        }
    };
    if !force && has_loudness_correction(meta.auto_gain_db) {
        return Ok(false);
    }
    meta.auto_gain_db = Some(f64::from(correction_db));
    if existed {
        meta.bump(now_ms);
    }
    store
        .save(volume, root, path, &meta)
        .map(|_| {
            refresh_row(path, &meta);
            true
        })
        .map_err(|error| error.to_string())
}

/// Write the deck's cues and loop into the track's metadata file.
pub fn write_edit(store: &Store, volume: &str, root: &Path, edit: &MetaEdit) -> Result<(), String> {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    // Start from what is on disk: fields this build does not know must survive the write.
    let (mut meta, existed) = match store.load(volume, root, &edit.path) {
        Ok(loaded) => (loaded.meta, true),
        Err(_) => {
            let print = fingerprint::of_path(&edit.path)
                .map_err(|error| format!("{}: {error}", edit.path.display()))?;
            // A fresh record is already revision 1: the first write is not an edit of nothing.
            (TrackMeta::new(print, now_ms), false)
        }
    };
    // The two ends of the track travel with the record like the cues do: a point the DJ sets has to be
    // there tomorrow, and a point he clears has to be gone.
    meta.start = edit.start;
    meta.stop = edit.stop;
    meta.cues = edit
        .cues
        .iter()
        .map(|(slot, frame)| {
            let existing = meta.cues.iter().find(|cue| cue.slot == *slot);
            let asked = edit.cue_meta.iter().find(|(wanted, _, _)| wanted == slot);
            Cue {
                slot: *slot,
                frame: *frame,
                // What the deck asked for wins; otherwise the file's own record survives the rewrite.
                label: asked
                    .and_then(|(_, label, _)| label.clone())
                    .or_else(|| existing.and_then(|cue| cue.label.clone())),
                color: asked
                    .and_then(|(_, _, color)| color.clone())
                    .or_else(|| existing.and_then(|cue| cue.color.clone())),
            }
        })
        .collect();
    // Pads carry the loops now: the slot is the pad, so a stored four bars come back on the pad the DJ
    // put them on (DJP-DECK-004). The active loop is a runtime state and is not written here.
    meta.loops = edit
        .pad_loops
        .iter()
        .map(|(slot, start, end)| dj_library::Loop {
            slot: *slot,
            start: *start,
            end: *end,
        })
        .collect();
    if existed {
        meta.bump(now_ms);
    }
    store
        .save(volume, root, &edit.path, &meta)
        .map(|_| ())
        .map_err(|error| error.to_string())
}

/// What happened when the engine tried to add automatic cue points to one record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoCueOutcome {
    /// These new cues were saved to both metadata copies.
    Added(Vec<dj_library::Cue>),
    /// The record does not have the required full deep analysis.
    SkippedNotDeep,
    /// No valid candidate or free cue slot was available.
    SkippedNoCandidates,
}

/// Add automatic cues to the existing record, preserving every occupied slot and all other metadata.
pub fn write_auto_cues(
    store: &Store,
    volume: &str,
    root: &Path,
    path: &Path,
) -> Result<AutoCueOutcome, String> {
    let mut meta = store
        .load(volume, root, path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .meta;
    if dj_library::index::analysis_level::of_record(&meta)
        != dj_library::index::analysis_level::DEEP
    {
        return Ok(AutoCueOutcome::SkippedNotDeep);
    }
    let additions = crate::auto_cues::generate(&meta);
    if additions.is_empty() {
        return Ok(AutoCueOutcome::SkippedNoCandidates);
    }
    meta.cues.extend(additions.iter().cloned());
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default();
    meta.bump(now_ms);
    store
        .save(volume, root, path, &meta)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(AutoCueOutcome::Added(additions))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::row_of;

    /// A record with two tempos, the way an edit leaves one: a tempo, and an anchor that states its own.
    fn print() -> dj_library::meta::Fingerprint {
        dj_library::meta::Fingerprint {
            size: 4096,
            head: "aaaa".to_owned(),
            tail: "bbbb".to_owned(),
            duration_frames: Some(9_600_000),
            sample_rate: Some(48_000),
        }
    }

    fn two_tempos() -> dj_library::TrackMeta {
        let mut meta = dj_library::TrackMeta::new(print(), 0);
        meta.beatgrid = Some(dj_library::BeatGrid {
            bpm: 128.0,
            first_beat_frame: 0,
            anchors: vec![dj_library::Anchor {
                frame: 4_800_000,
                beat: 256,
                bpm: Some(256.0),
            }],
            beats_per_bar: 4,
        });
        meta
    }

    #[test]
    fn a_row_refreshed_after_an_edit_says_the_track_is_more_than_one_tempo() {
        let row = row_of(&two_tempos(), std::path::Path::new("/music/a.flac"));
        assert_eq!(
            row.bpm_trend, "\u{2197}",
            "the same record gives the library's row the same symbol; the engine's refresh must not answer otherwise"
        );
        assert_eq!(row.bpm, Some(128.0), "and the number is the stored one");
        let single = dj_library::TrackMeta::new(print(), 0);
        assert!(
            row_of(&single, std::path::Path::new("/music/b.flac"))
                .bpm_trend
                .is_empty(),
            "a track with no grid is not one that moves"
        );
    }
}
