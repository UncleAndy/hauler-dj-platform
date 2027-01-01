//! The engine process: it owns the sound, the UI only asks.
//!
//! Everything a client needs is in [`dj_bridge`] and [`dj_domain`]; this binary is the loop that
//! ties them to real decks. Two modes:
//!
//! - `--null-sink` runs the whole graph against a generated tone and a clock, so the command path
//!   can be exercised without a sound card (CI, this sandbox, a headless server);
//! - `--device <substr>` opens the real output through `dj-audio-io`.
//!
//! Commands are applied at their `effective_sample`, clamped to the current audio clock: a client
//! that asks for the past gets now, never a silent no-op.
// A release build on Windows is a windowed program: a console subsystem binary is given a console window on
// startup, and that window was the "terminal" seen next to the player. Started from a console (the diagnostic
// .bat), it still inherits that console and prints there — the flag only decides whether a new one is made.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use dj_bridge::{BridgeServer, ClientMessage, ServerMessage};
use dj_deck::{Deck, DeckSource};
use dj_domain::DeckId;
use dj_engine::{
    DeckStatic, DeckUpdate, EngineGraph, GraphLoad, LoadRequest, Published, StateCells, Submission,
    prepare_track_with_key,
};
use dj_mixer::{ChannelSettings, CrossAssign, Mixer};

/// Which volume the mirror is filed under. One label for the machine's own files: the sidecar beside
/// the music is the source of truth, and this only keeps the mirror path stable.
/// The deck a command is about to stop, if it is about stopping.
///
/// A load is refused for a deck that is playing, and the flag that says so is refreshed at display
/// rate — slower than the block boundary a stop is applied at. The two commands that end playback are
/// named here so the flag can follow the intent at once.
/// The deck a command is about to start, if it is about starting.
fn starting_deck(command: &dj_domain::DjCommand) -> Option<dj_domain::DeckId> {
    match command {
        dj_domain::DjCommand::Play {
            deck,
            enabled: true,
        } => Some(*deck),
        _ => None,
    }
}

fn stopping_deck(command: &dj_domain::DjCommand) -> Option<dj_domain::DeckId> {
    match command {
        dj_domain::DjCommand::Play {
            deck,
            enabled: false,
        }
        | dj_domain::DjCommand::Eject { deck } => Some(*deck),
        _ => None,
    }
}

fn volume() -> &'static str {
    "root"
}

/// Tracks are filed in the mirror by their full path, so two files called `track.flac` in different
/// albums do not collide.
fn root() -> &'static std::path::Path {
    std::path::Path::new("/")
}

const USAGE: &str = "\
dj-engine — the audio engine process

Usage:
  dj-engine [--socket PATH] [--null-sink] [--device SUBSTR] [--block N] [--rate HZ]
            [--auto-gain-share 0..1]
            [--seconds S] [--autoplay] [--state-hz N] [--crossfader-curve LAW]
  dj-engine [--socket PATH] --stop      ask a running engine to shut down
  dj-engine --rebuild-index ROOT...     make the index out of the .djmeta records and exit
  dj-engine --analyze-detailed-collection [--jobs N] [--model-jobs N] [--force]
                                          analyze missing Detailed parts and exit
  dj-engine --analyze-collection [--jobs N] [--model-jobs N] [--force]
                                          analyze tracks not yet at Base level and exit

Defaults: socket $XDG_RUNTIME_DIR/hauler-dj-engine.sock on Linux, named pipe hauler-dj-engine-<user> on
          Windows; null sink, 48 kHz, block 256.
--device SUBSTR opens the real output (substring of the backend name); --null-sink keeps a
generated tone and a clock instead, so the command path works anywhere, including CI.
On a device with four or more outputs master goes to the first pair and cue to the second
(ADR-0005).

--seconds S renders for S seconds, prints the timing report as JSON and exits: the same
counters the probe reports, for the evidence directory.
--autoplay starts every deck playing, so a bounded run actually carries signal. Without it the
decks stay paused and every level reads zero, which says nothing about the output path.
--state-hz N publishes state N times a second (default 20, from display.state_hz in the settings).
--crossfader-curve LAW picks the crossfader law: constant_power (default), linear, smooth, sharp.
--cache-mb N keeps N megabytes of whole tracks in memory (default from pcm_cache.whole_track_gb,
one gigabyte, which holds four ten-minute tracks at 48 kHz); zero turns it off.
--cache-lossless on|off decides whether lossless files are kept there too (default on).
--stop asks the running engine to shut down over its socket. Ctrl-C works too, but a signal can be
blocked by the audio backend, so a stop must also be possible without one.
--analyze-detailed-collection runs the missing parts of Detailed analysis over indexed tracks.
Without --force each track gets only the kinds its metadata lacks (Base, deep-1, stems, duality,
mood); a zero or absent loudness correction counts as missing. --force re-measures every kind for
every unlocked track. Locked tracks are always skipped.
--analyze-collection runs ordinary Base analysis (tempo, key and loudness correction) over indexed
tracks. Without --force missing Base fields and a zero or absent loudness correction are measured,
while complete records and locked tracks are skipped; --force re-measures every unlocked track even
when it was analysed before, and keeps any Detailed features already stored.
--jobs N sets the number of parallel workers for that command (default 1).
--model-jobs N sets the number of independent ONNX sessions per model for that command
(default 1; extra sessions multiply model VRAM use, so raise it only with GPU headroom).

Exit codes: 0 stopped by a signal, 2 bad usage or a device that will not open.
";

/// A generated tone, so the command path works without a device or a file.
struct ToneSource {
    position: u64,
    frames: u64,
    phase: f32,
    step: f32,
    /// The rate the tone was generated at: a source that claims another rate is played at the wrong
    /// speed, and the measurement tone is the one thing a headless run can compare against.
    rate: u32,
}

impl ToneSource {
    fn new(sample_rate: u32, frequency: f32, seconds: f64) -> Self {
        Self {
            position: 0,
            frames: (f64::from(sample_rate) * seconds) as u64,
            phase: 0.0,
            step: std::f32::consts::TAU * frequency / sample_rate as f32,
            rate: sample_rate,
        }
    }
}

impl DeckSource for ToneSource {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn frames(&self) -> Option<u64> {
        Some(self.frames)
    }

    fn read(&mut self, out: &mut [f32]) -> Result<usize, String> {
        let want = out.len() / 2;
        let available = usize::try_from(self.frames.saturating_sub(self.position)).unwrap_or(0);
        let take = want.min(available);
        for frame in 0..take {
            let value = self.phase.sin() * 0.2;
            self.phase = (self.phase + self.step) % std::f32::consts::TAU;
            out[frame * 2] = value;
            out[frame * 2 + 1] = value;
        }
        self.position += take as u64;
        Ok(take)
    }

    fn seek(&mut self, frame: u64) -> Result<u64, String> {
        self.position = frame.min(self.frames);
        Ok(self.position)
    }
}

/// Clients currently attached to the fan-out.
///
/// The lock is taken by the publisher thread and by client threads, never by the render thread.
type Subscribers = Arc<Mutex<Vec<Sender<ServerMessage>>>>;

/// Set or read one value of the settings file, then leave.
///
/// The shell edits the same file the engine reads, and the editing has to keep comments and keys this build does not
/// know — which is a document edit, not a serialisation. It lives here, next to `dj-config`, and the shell calls it
/// with this one flag rather than keeping a second TOML writer of its own.
fn settings_request(argv: &[String]) -> Option<std::process::ExitCode> {
    let mut path: Option<String> = None;
    let mut set: Option<String> = None;
    let mut set_text: Option<String> = None;
    let mut get: Option<String> = None;
    let mut dump = false;
    let mut mcp_token = false;
    let mut arguments = argv.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--settings" => path = arguments.next().cloned(),
            "--set-config" => set = arguments.next().cloned(),
            "--set-config-string" => set_text = arguments.next().cloned(),
            "--get-config" => get = arguments.next().cloned(),
            "--dump-config" => dump = true,
            "--mcp-token" => mcp_token = true,
            _ => {}
        }
    }
    if set.is_none() && set_text.is_none() && get.is_none() && !dump && !mcp_token {
        return None;
    }
    let file = match path
        .map(std::path::PathBuf::from)
        .or_else(dj_config::Config::default_path)
    {
        Some(file) => file,
        None => {
            eprintln!("dj-engine: there is no settings file to write on this system");
            return Some(std::process::ExitCode::from(2));
        }
    };
    if dump {
        // One process answers every value of the file: the window's page asks for forty keys and
        // rebuilds them on every change, and a process per key froze the shell for seconds.
        return match dj_config::dump_values(&file) {
            Ok(values) => {
                for (key, value) in values {
                    println!("{key}\t{value}");
                }
                Some(std::process::ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(2))
            }
        };
    }
    if mcp_token {
        // Fresh token for the [mcp] table, saved to the same file the window writes, and printed once. Re-running
        // the engine is not required: the port is opened by the engine at its next start.
        return match dj_config::new_token() {
            Ok(token) => match dj_config::set_string(&file, "mcp.token", &token) {
                Ok(()) => {
                    println!("{token}");
                    Some(std::process::ExitCode::SUCCESS)
                }
                Err(error) => {
                    eprintln!("dj-engine: {error}");
                    Some(std::process::ExitCode::from(2))
                }
            },
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(2))
            }
        };
    }
    if let Some(pair) = set_text {
        let Some((key, value)) = pair.split_once('=') else {
            eprintln!("dj-engine: --set-config-string wants key=value, got {pair}");
            return Some(std::process::ExitCode::from(2));
        };
        return match dj_config::set_string(&file, key.trim(), value) {
            Ok(()) => {
                println!("{}", file.display());
                Some(std::process::ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(2))
            }
        };
    }
    if let Some(pair) = set {
        let Some((key, value)) = pair.split_once('=') else {
            eprintln!("dj-engine: --set-config wants key=value, got {pair}");
            return Some(std::process::ExitCode::from(2));
        };
        match dj_config::set_value(&file, key.trim(), value.trim()) {
            Ok(()) => {
                println!("{}", file.display());
                Some(std::process::ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(2))
            }
        }
    } else {
        match dj_config::get_value(&file, get.unwrap_or_default().trim()) {
            Ok(Some(value)) => {
                println!("{value}");
                Some(std::process::ExitCode::SUCCESS)
            }
            Ok(None) => Some(std::process::ExitCode::from(3)),
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(2))
            }
        }
    }
}

/// Give the MCP server a token when the file asks for one and carries none: generate a fresh one, save it to the
/// file (the same document edit every other engine-owned key uses, so comments survive) and hand it back. The token
/// is never logged or printed; it goes to the file only.
fn ensure_mcp_token(
    mut mcp: dj_config::McpSettings,
    file: Option<&std::path::Path>,
) -> dj_config::McpSettings {
    if !mcp.require_token || !mcp.token.is_empty() {
        return mcp;
    }
    match dj_config::new_token() {
        Ok(token) => {
            match file {
                Some(path) => {
                    if let Err(error) = dj_config::set_string(path, "mcp.token", &token) {
                        dj_engine::log::warn(format!(
                            "MCP token generated for this run, but could not be saved to {}: {error}",
                            path.display()
                        ));
                    } else {
                        dj_engine::log::info(format!(
                            "MCP token generated and saved to {}",
                            path.display()
                        ));
                    }
                }
                None => {
                    dj_engine::log::warn(
                        "MCP token generated for this run only: there is no settings file to save it to",
                    );
                }
            }
            mcp.token = token;
            mcp
        }
        Err(error) => {
            dj_engine::log::warn(format!(
                "MCP token could not be generated ({error}); the surface starts without one"
            ));
            mcp
        }
    }
}

/// What the headphones would get in each mode, so the window can show the decision instead of guessing it.
///
/// The rules live here, next to the audio device: `auto` takes the first free pair of the main interface, `same_device`
/// takes the DJ's pair when it is free, `device` would need a second stream — which this build does not open, so the cue
/// stays off and the answer says so.
fn cue_request(argv: &[String]) -> Option<std::process::ExitCode> {
    let mut mode: Option<String> = None;
    let mut path: Option<String> = None;
    let mut ask_hardware = false;
    let mut arguments = argv.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--resolve-cue" => mode = arguments.next().cloned(),
            "--cue-hardware" => ask_hardware = true,
            "--settings" => path = arguments.next().cloned(),
            _ => {}
        }
    }
    if ask_hardware {
        // The window asks who owns the headphone knobs before drawing them. The rule lives in the settings crate, so
        // the shell does not have to know which controller has which knob.
        let (config, _used) =
            match dj_config::Config::load_or_default(path.as_deref().map(std::path::Path::new)) {
                Ok(pair) => pair,
                Err(error) => {
                    eprintln!("dj-engine: settings: {error}");
                    return Some(std::process::ExitCode::from(2));
                }
            };
        let owner = if dj_config::hardware_owns_cue(&config.controller) {
            "hardware"
        } else {
            "window"
        };
        println!("{owner}");
        return Some(std::process::ExitCode::SUCCESS);
    }
    let mode = mode?;
    let (config, _used) =
        match dj_config::Config::load_or_default(path.as_deref().map(std::path::Path::new)) {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("dj-engine: settings: {error}");
                return Some(std::process::ExitCode::from(2));
            }
        };
    let master = config.audio.master.unwrap_or((0, 1));
    let shape = match dj_audio_io::resolve_device(config.audio.device.as_deref()) {
        Ok(shape) => shape,
        Err(error) => {
            eprintln!("dj-engine: {error}");
            return Some(std::process::ExitCode::from(3));
        }
    };
    let headphones = &config.audio.headphones;
    let (device, cue) = match mode.trim() {
        "auto" => (
            shape.name.clone(),
            dj_audio_io::cue_channels(shape.channels, master, None, true),
        ),
        "same_device" => (
            shape.name.clone(),
            dj_audio_io::cue_channels(shape.channels, master, headphones.pair, headphones.enabled),
        ),
        // A second device is a second stream with its own clock; this build mixes one graph into one interface.
        // A device of its own: every channel on it is free, because the main output is not there.
        "device" => {
            let name = headphones.device.clone().unwrap_or_default();
            if name.trim().is_empty() {
                (name, None)
            } else {
                let cue_shape = dj_audio_io::resolve_device(Some(&name));
                let pair = cue_shape
                    .map(|shape| dj_audio_io::free_pair_on(shape.channels, headphones.pair))
                    .unwrap_or(None);
                // The DJ's own channels are kept when they exist; a cue device with room for them gets them, not 0/1.
                let pair = if pair.is_none() && !headphones.enabled {
                    None
                } else {
                    pair
                };
                (name, pair)
            }
        }
        other => {
            eprintln!("dj-engine: --resolve-cue does not know the mode {other:?}");
            return Some(std::process::ExitCode::from(2));
        }
    };
    match cue {
        Some((left, right)) => println!("{device}\t{left}\t{right}"),
        None => println!("{device}\tnone\tnone"),
    }
    Some(std::process::ExitCode::SUCCESS)
}

/// Answer a question about the audio devices, then leave.
///
/// The settings window offers a list instead of a text field, and asks one device to describe itself before the DJ
/// commits a name to a file the engine reads at start. Both answers come from the same backend the run will use, so a
/// name that looks plausible in a dialog cannot turn out to be unknown to the engine.
fn device_request(argv: &[String]) -> Option<std::process::ExitCode> {
    let mut list = false;
    let mut check: Option<String> = None;
    let mut pairs: Option<String> = None;
    let mut routes: Option<Option<String>> = None;
    let mut arguments = argv.iter();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--list-devices" => list = true,
            "--check-device" => check = arguments.next().cloned(),
            "--device-pairs" => pairs = arguments.next().cloned(),
            // The value is optional: `--device-routes` alone means "the default device".
            "--device-routes" => {
                routes = Some(
                    argv.iter()
                        .position(|arg| arg == "--device-routes")
                        .and_then(|at| argv.get(at + 1))
                        .filter(|next| !next.starts_with("--"))
                        .cloned(),
                )
            }
            _ => {}
        }
    }
    if !list && check.is_none() && pairs.is_none() && routes.is_none() {
        return None;
    }
    if let Some(name) = routes {
        return match dj_audio_io::device_routes(name.as_deref()) {
            Ok(found) => {
                for (left, right) in found {
                    println!("[{left}, {right}]");
                }
                Some(std::process::ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(3))
            }
        };
    }
    if let Some(name) = pairs {
        return match dj_audio_io::device_pairs(Some(name.trim())) {
            Ok(found) => {
                for (left, right) in found {
                    println!("[{left}, {right}]");
                }
                Some(std::process::ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("dj-engine: {error}");
                Some(std::process::ExitCode::from(3))
            }
        };
    }
    if list {
        let devices = match dj_audio_io::output_device_list() {
            Ok(devices) => devices,
            Err(error) => {
                eprintln!("dj-engine: {error}");
                return Some(std::process::ExitCode::from(2));
            }
        };
        for device in devices {
            // One device per line, tab separated: name, channels, rate, and a star for the default one.
            println!(
                "{}\t{}\t{}\t{}\t{}",
                device.name,
                device.channels,
                device.native_channels,
                device.sample_rate,
                if device.default { "*" } else { "" }
            );
        }
        return Some(std::process::ExitCode::SUCCESS);
    }
    let needle = check.unwrap_or_default();
    match dj_audio_io::resolve_device(Some(needle.trim())) {
        Ok(shape) => {
            // Characteristics only: the window already shows the name it asked about, and repeating it wastes the one
            // line the DJ reads (owner's decision, 21.11).
            println!(
                "{}\t{}\t{}\t{}",
                shape.sample_rate, shape.bits, shape.channels, shape.format
            );
            Some(std::process::ExitCode::SUCCESS)
        }
        Err(error) => {
            eprintln!("dj-engine: {error}");
            Some(std::process::ExitCode::from(3))
        }
    }
}

fn main() -> std::process::ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // The catalogue's fingerprints: no device, no index, no logger — a table and a file to compare with.
    if let Some(exit) = dj_engine::fxcheck::run(&argv) {
        return exit;
    }
    // A settings edit is not a run: it answers and leaves before the logger, the index or the audio device.
    if let Some(exit) = settings_request(&argv) {
        return exit;
    }
    if let Some(exit) = device_request(&argv) {
        return exit;
    }
    if let Some(exit) = cue_request(&argv) {
        return exit;
    }
    // Before anything else: the level, then the environment. A report that names the file, the folders and the
    // switches is what tells two installations apart when a fix seems not to have arrived.
    // The level can be asked for in the settings file; `HAULER_LOG` still wins when it is set.
    let mut settings_path: Option<String> = None;
    let mut arguments = argv.iter();
    while let Some(argument) = arguments.next() {
        if argument == "--settings" {
            settings_path = arguments.next().cloned();
            break;
        }
    }
    let file_level = settings_path
        .as_deref()
        .map(std::path::Path::new)
        .and_then(|path| dj_config::Config::load_or_default(Some(path)).ok())
        .and_then(|(config, _used)| config.diagnostics.level().map(str::to_string));
    dj_engine::log::init_with(file_level.as_deref());
    dj_engine::log::capture_panics();
    dj_engine::log::startup_report(&argv);
    // The writer brings the database up to the current schema, once, at start. A reader no longer does
    // it — a reader that migrates takes the writer's lock away from a load that is recording names — so
    // if nobody else did, the page query would look for a column that is not there and answer "nothing".
    if !argv.iter().any(|arg| arg == "--help" || arg == "-h") {
        match dj_library::Index::open_default() {
            Ok(index) => drop(index),
            Err(error) => eprintln!("dj-engine: the index stayed as it was: {error}"),
        }
    }
    match run(&argv) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            // The same words in both places: the terminal shows them to whoever started the engine, and the log carries
            // them to the launcher, which reports a start that died and has nothing else to read (owner's report, 21.11).
            eprintln!("dj-engine: {message}");
            dj_engine::log::error(message.clone());
            std::process::ExitCode::from(2)
        }
    }
}

/// Make the index out of the `.djmeta` records under these roots, then leave.
///
/// The records are the source of truth, so this is the recovery path after a lost database and the
/// command for a collection that was filled before the index existed. The audio is never opened.
fn rebuild_index(roots: &[PathBuf]) -> Result<(), String> {
    let mut index = dj_library::Index::open_default().map_err(|error| error.to_string())?;
    let mut shown = 0usize;
    let report = index
        .rebuild_from_with(roots, &mut |progress| {
            // A line per tenth: walking a large collection is a minute, and silence looks like a hang.
            let step = (progress.total / 10).max(1);
            if progress.done >= shown + step || !progress.running {
                shown = progress.done;
                println!(
                    "dj-engine: rebuild {} of {} ({} skipped)",
                    progress.done, progress.total, progress.failed
                );
            }
        })
        .map_err(|error| error.to_string())?;
    println!(
        "dj-engine: rebuild wrote {} tracks, {} genre links, skipped {} records",
        report.tracks, report.genres, report.skipped
    );
    Ok(())
}

/// Run Detailed on every indexed track that has not completed that tier. A successful record is written beside the
/// track and to the mirror before the next file starts, so an interrupted process can be run again safely.
///
/// Work is handed to `jobs` workers. Each worker handles one track at a time (the per-track analysis already uses
/// one shared model session per model), so `--jobs` overlaps decoding, base analysis and the different model stages
/// across tracks instead of walking the collection strictly one file after another.
/// One track decoded and reduced to the cheap Detailed record before the model stages.
struct DetailedPrepared {
    id: usize,
    path: String,
    mono: Arc<Vec<f32>>,
    rate: f64,
    grid: Option<dj_analysis::detailed::BeatGrid>,
    record: dj_library::DetailedFeatures,
    kinds: DetailedKinds,
    decode_ms: u128,
    base_ms: u128,
    features_ms: u128,
}

/// The parts of the Detailed analysis a track is still missing.
///
/// A whole `analysis_level` (`detailed` or `deep`) says only that some layer exists: a record with
/// only CLAP2 is already `deep`, and skipping it would leave its stems and duality unmeasured. The
/// batch therefore reads the record itself and works only on the parts that are absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DetailedKinds {
    base: bool,
    features: bool,
    stem: bool,
    duality: bool,
    clap2: bool,
}

impl DetailedKinds {
    const ALL: Self = Self {
        base: true,
        features: true,
        stem: true,
        duality: true,
        clap2: true,
    };

    fn any(self) -> bool {
        self.base || self.features || self.stem || self.duality || self.clap2
    }

    fn stage_count(self) -> usize {
        usize::from(self.stem) + usize::from(self.duality) + usize::from(self.clap2)
    }

    fn union(self, other: Self) -> Self {
        Self {
            base: self.base || other.base,
            features: self.features || other.features,
            stem: self.stem || other.stem,
            duality: self.duality || other.duality,
            clap2: self.clap2 || other.clap2,
        }
    }

    fn describe(self) -> String {
        let mut parts = Vec::new();
        if self.base {
            parts.push("base");
        }
        if self.features {
            parts.push("deep-1");
        }
        if self.stem {
            parts.push("stems");
        }
        if self.duality {
            parts.push("duality");
        }
        if self.clap2 {
            parts.push("clap2");
        }
        if parts.is_empty() {
            "nothing".to_string()
        } else {
            parts.join(", ")
        }
    }
}

fn has_stem_fields(features: &dj_library::DetailedFeatures) -> bool {
    features.stem_balance.is_some()
        && features.vocal_score.is_some()
        && features.vocal_activity.is_some()
        && features.drum_onset_density.is_some()
        && features.harmonic_ratio.is_some()
        && features.clean_intro.is_some()
        && features.clean_outro.is_some()
}

fn has_duality_fields(features: &dj_library::DetailedFeatures) -> bool {
    features.lead_score.is_some()
        && features.backing_score.is_some()
        && features.lead_activity.is_some()
        && features.backing_activity.is_some()
}

fn has_clap2_fields(features: &dj_library::DetailedFeatures) -> bool {
    features.mood_clap2_label.is_some()
        && features.mood_clap2_scores.is_some()
        && features.mood_clap2_margin.is_some()
        && features.mood_model.is_some()
        && features.valence.is_some()
        && features.mood_agreement.is_some()
}

/// Which analysis kinds a record lacks; `force` asks for every kind again.
fn detailed_kinds(meta: Option<&dj_library::TrackMeta>, force: bool) -> DetailedKinds {
    if force {
        return DetailedKinds::ALL;
    }
    let Some(meta) = meta else {
        return DetailedKinds::ALL;
    };
    let detailed = meta.detailed.as_ref();
    DetailedKinds {
        base: meta.beatgrid.is_none()
            || meta.key.is_none()
            || !dj_engine::meta::has_loudness_correction(meta.auto_gain_db)
            || meta.tempo_confidence.is_none(),
        features: detailed.is_none(),
        stem: detailed.is_none_or(|features| !has_stem_fields(features)),
        duality: detailed.is_none_or(|features| !has_duality_fields(features)),
        clap2: detailed.is_none_or(|features| !has_clap2_fields(features)),
    }
}

/// Keep the stage measurements already in the record when only the cheap features are re-measured.
fn preserve_stage_fields(
    record: &mut dj_library::DetailedFeatures,
    old: &dj_library::DetailedFeatures,
) {
    record.stem_balance = old.stem_balance;
    record.drum_onset_density = old.drum_onset_density;
    record.harmonic_ratio = old.harmonic_ratio;
    record.vocal_score = old.vocal_score;
    record.vocal_activity = old.vocal_activity.clone();
    record.clean_intro = old.clean_intro;
    record.clean_outro = old.clean_outro;
    record.lead_score = old.lead_score;
    record.backing_score = old.backing_score;
    record.lead_activity = old.lead_activity.clone();
    record.backing_activity = old.backing_activity.clone();
    record.valence = old.valence;
    record.arousal = old.arousal;
    record.mood_tags = old.mood_tags.clone();
    record.mood_clap2_label = old.mood_clap2_label.clone();
    record.mood_clap2_scores = old.mood_clap2_scores;
    record.mood_clap2_margin = old.mood_clap2_margin;
    record.mood_agreement = old.mood_agreement;
    record.mood_model = old.mood_model.clone();
    if old.model.is_some() {
        record.model = old.model.clone();
    }
}

#[derive(Clone, Copy)]
enum DetailedStage {
    Stem,
    Duality,
    Clap2,
}

enum DetailedStageOutput {
    Stem(Option<dj_stemmodel::Summary>),
    Duality(Option<dj_duality::Summary>),
    Clap2(Option<dj_clap2::MoodScores>),
}

struct DetailedStageResult {
    prepared: Arc<DetailedPrepared>,
    output: DetailedStageOutput,
    elapsed_ms: u128,
}

type DetailedWorkReceiver = Arc<Mutex<Receiver<Arc<DetailedPrepared>>>>;

enum DetailedEvent {
    Skipped,
    Failed { path: String, reason: String },
    Prepared(Arc<DetailedPrepared>),
    Stage(DetailedStageResult),
}

struct PendingDetailed {
    prepared: Arc<DetailedPrepared>,
    remaining: usize,
    stem: Option<Option<dj_stemmodel::Summary>>,
    duality: Option<Option<dj_duality::Summary>>,
    clap2: Option<Option<dj_clap2::MoodScores>>,
}

/// Timing totals for the staged batch, printed once at the end.
#[derive(Default)]
struct DetailedTimings {
    tracks: u64,
    decode_ms: u128,
    base_ms: u128,
    features_ms: u128,
    stem_ms: u128,
    duality_ms: u128,
    clap2_ms: u128,
    write_ms: u128,
}

fn finish_detailed_job(
    store: &dj_library::Store,
    prepared: &DetailedPrepared,
    stem: Option<&dj_stemmodel::Summary>,
    duality: Option<&dj_duality::Summary>,
    clap2: Option<&dj_clap2::MoodScores>,
    timings: &mut DetailedTimings,
) -> bool {
    timings.tracks += 1;
    timings.decode_ms += prepared.decode_ms;
    timings.base_ms += prepared.base_ms;
    timings.features_ms += prepared.features_ms;
    let mut record = prepared.record.clone();
    if let Some(stems) = stem {
        record.vocal_score = Some(stems.vocal_score);
        record.vocal_activity = Some(stems.vocal_activity.clone());
        record.stem_balance = Some(stems.stem_balance);
        record.drum_onset_density = Some(stems.drum_onset_density);
        record.harmonic_ratio = Some(stems.harmonic_ratio);
        record.clean_intro = Some(stems.clean_intro);
        record.clean_outro = Some(stems.clean_outro);
        record.model = Some("deep-1+htdemucs_6s".to_string());
    }
    if let Some(split) = duality {
        record.lead_score = Some(split.lead_score);
        record.backing_score = Some(split.backing_score);
        record.lead_activity = Some(split.lead_activity.clone());
        record.backing_activity = Some(split.backing_activity.clone());
        record.model = Some("deep-1+htdemucs_6s+duality".to_string());
    }
    if let Some(mood) = clap2 {
        record.mood_clap2_label = Some(mood.label.to_string());
        record.mood_clap2_scores = Some(mood.scores);
        record.mood_clap2_margin = Some(mood.margin);
        let (valence, arousal) = dj_engine::clap2model::axes(mood.scores);
        record.valence = Some(valence);
        record.arousal = arousal;
        record.mood_agreement = Some(record.mood_proxy_label.as_deref() == Some(mood.label));
        record.mood_model = Some("clap2-large-audioxl-s1B".to_string());
    }
    let write_started = Instant::now();
    let _ = dj_engine::meta::write_detailed(
        store,
        volume(),
        root(),
        std::path::Path::new(&prepared.path),
        &record,
    );
    timings.write_ms += write_started.elapsed().as_millis();
    store
        .load(volume(), root(), std::path::Path::new(&prepared.path))
        .ok()
        .is_some_and(|loaded| loaded.meta.detailed.is_some())
}

/// Run Detailed on every indexed track that is missing any part of that analysis.
///
/// Without `force` only the missing parts run: a track with the cheap features and stems but no
/// duality is decoded, sent to the duality stage only, and its existing measurements are kept.
/// `force` re-measures every part of every unlocked track. Locked tracks are always skipped.
///
/// The batch is a small pipeline: prep workers decode once and prepare the missing parts, model
/// stages consume bounded queues with their own model sessions, and this thread collects the
/// answers per track and writes the record once.
fn analyze_detailed_collection(jobs: usize, model_jobs: usize, force: bool) -> Result<(), String> {
    use dj_library::index::{Index, PageQuery};
    use std::collections::HashMap;

    const PAGE_SIZE: usize = 512;
    const STAGE_QUEUE: usize = 2;
    let index = Index::open_default().map_err(|error| format!("index: {error}"))?;
    let store = dj_library::Store::with_default_mirror();
    let mut offset = 0usize;
    let mut already_done = 0usize;
    let mut locked = 0usize;
    let mut pending = Vec::new();
    let mut selected = DetailedKinds::default();
    let mut page = index
        .page(&PageQuery {
            offset,
            limit: PAGE_SIZE,
            ..PageQuery::default()
        })
        .map_err(|error| format!("collection page at {offset}: {error}"))?;
    let total = page.total;

    loop {
        for row in &page.rows {
            let loaded = store
                .load(volume(), root(), std::path::Path::new(&row.path))
                .ok();
            let locked_row = row.analysis_lock
                || loaded
                    .as_ref()
                    .is_some_and(|loaded| loaded.meta.analysis_lock);
            if locked_row {
                locked += 1;
                continue;
            }
            let kinds = detailed_kinds(loaded.as_ref().map(|loaded| &loaded.meta), force);
            if !kinds.any() {
                already_done += 1;
                continue;
            }
            selected = selected.union(kinds);
            pending.push(row.path.clone());
        }
        offset += page.rows.len();
        if page.rows.is_empty() || offset >= total {
            break;
        }
        page = index
            .page(&PageQuery {
                offset,
                limit: PAGE_SIZE,
                ..PageQuery::default()
            })
            .map_err(|error| format!("collection page at {offset}: {error}"))?;
    }

    println!(
        "dj-engine: Detailed collection run: {total} indexed, {already_done} already complete, {locked} locked, {} pending{}",
        pending.len(),
        if pending.is_empty() {
            String::new()
        } else {
            format!(" (missing: {})", selected.describe())
        }
    );
    if pending.is_empty() {
        println!("dj-engine: no pending tracks");
        return Ok(());
    }

    println!(
        "dj-engine: preloading {model_jobs} model session(s) per needed model ({})",
        selected.describe()
    );
    if selected.base {
        dj_engine::beatmodel::preload();
        dj_engine::keymodel::preload();
    }
    if selected.stem {
        dj_engine::stemmodel::preload();
    }
    if selected.duality {
        dj_engine::duality::preload();
    }
    if selected.clap2 {
        dj_engine::clap2model::preload();
    }

    let pending_total = pending.len();
    let prep_workers = jobs.min(pending_total).max(1);
    let stage_workers = model_jobs.min(pending_total).max(1);
    println!(
        "dj-engine: using {prep_workers} prep worker(s) and {stage_workers} worker(s) per model stage (requested --jobs {jobs}, model sessions {model_jobs})"
    );

    let next = std::sync::atomic::AtomicUsize::new(0);
    let (stem_tx, stem_rx) = std::sync::mpsc::sync_channel::<Arc<DetailedPrepared>>(STAGE_QUEUE);
    let (duality_tx, duality_rx) =
        std::sync::mpsc::sync_channel::<Arc<DetailedPrepared>>(STAGE_QUEUE);
    let (clap2_tx, clap2_rx) = std::sync::mpsc::sync_channel::<Arc<DetailedPrepared>>(STAGE_QUEUE);
    let (events_tx, events_rx) = std::sync::mpsc::channel::<DetailedEvent>();
    let stem_rx = Arc::new(Mutex::new(stem_rx));
    let duality_rx = Arc::new(Mutex::new(duality_rx));
    let clap2_rx = Arc::new(Mutex::new(clap2_rx));

    let mut failed = Vec::<String>::new();
    let mut skipped = 0usize;
    let mut completed = 0usize;
    let mut timings = DetailedTimings::default();

    std::thread::scope(|scope| {
        // Prep workers: decode once, measure missing Base and cheap Detailed features, then feed
        // only the model stages this track is missing.
        for _ in 0..prep_workers {
            let stem_tx = stem_tx.clone();
            let duality_tx = duality_tx.clone();
            let clap2_tx = clap2_tx.clone();
            let events_tx = events_tx.clone();
            let store = &store;
            let pending = &pending;
            let next = &next;
            scope.spawn(move || {
                loop {
                    let position = next.fetch_add(1, Ordering::Relaxed);
                    if position >= pending_total {
                        break;
                    }
                    let path = &pending[position];
                    let music = std::path::Path::new(path);
                    if dj_engine::meta::analysis_locked(store, volume(), root(), music) {
                        println!(
                            "dj-engine: [{}/{}] skipped locked: {path}",
                            position + 1,
                            pending_total
                        );
                        let _ = events_tx.send(DetailedEvent::Skipped);
                        continue;
                    }
                    let meta = store
                        .load(volume(), root(), music)
                        .ok()
                        .map(|loaded| loaded.meta);
                    let kinds = detailed_kinds(meta.as_ref(), force);
                    if !kinds.any() {
                        println!(
                            "dj-engine: [{}/{}] already complete: {path}",
                            position + 1,
                            pending_total
                        );
                        let _ = events_tx.send(DetailedEvent::Skipped);
                        continue;
                    }
                    println!(
                        "dj-engine: [{}/{}] analyzing: {path} (missing: {})",
                        position + 1,
                        pending_total,
                        kinds.describe()
                    );
                    let decode_started = Instant::now();
                    let (mono, rate) = match dj_analysis::tempo::decode_mono(music) {
                        Ok(decoded) => decoded,
                        Err(error) => {
                            eprintln!(
                                "dj-engine: Detailed analysis decode failed for {path}: {error}"
                            );
                            let _ = events_tx.send(DetailedEvent::Failed {
                                path: path.clone(),
                                reason: error.to_string(),
                            });
                            continue;
                        }
                    };
                    let decode_ms = decode_started.elapsed().as_millis();
                    let mut base_ms = 0u128;
                    if kinds.base {
                        let base_started = Instant::now();
                        let _ = dj_engine::meta::analyze_decoded_file(
                            store,
                            volume(),
                            root(),
                            music,
                            &mono,
                            rate,
                            force,
                        );
                        base_ms = base_started.elapsed().as_millis();
                    }
                    let meta = store
                        .load(volume(), root(), music)
                        .ok()
                        .map(|loaded| loaded.meta);
                    let existing = meta.as_ref().and_then(|meta| meta.detailed.clone());
                    let (key, confidence, grid) = meta
                        .as_ref()
                        .map(dj_engine::detailed_context)
                        .unwrap_or((None, 0.0, None));
                    let mut features_ms = 0u128;
                    let record = if kinds.features {
                        let features_started = Instant::now();
                        let Some(features) = dj_analysis::detailed::analyse_with_grid(
                            &mono, rate, key, confidence, grid,
                        ) else {
                            eprintln!("dj-engine: Detailed features returned nothing for {path}");
                            let _ = events_tx.send(DetailedEvent::Failed {
                                path: path.clone(),
                                reason: "detailed features returned nothing".to_string(),
                            });
                            continue;
                        };
                        features_ms = features_started.elapsed().as_millis();
                        let mut record = dj_engine::meta::detailed_of(&features);
                        if let Some(old) = &existing {
                            preserve_stage_fields(&mut record, old);
                        }
                        record
                    } else {
                        let Some(existing) = existing else {
                            eprintln!(
                                "dj-engine: Detailed record for {path} disappeared before staging"
                            );
                            let _ = events_tx.send(DetailedEvent::Failed {
                                path: path.clone(),
                                reason: "detailed record disappeared".to_string(),
                            });
                            continue;
                        };
                        existing
                    };
                    let prepared = Arc::new(DetailedPrepared {
                        id: position,
                        path: path.clone(),
                        mono: Arc::new(mono),
                        rate,
                        grid,
                        record,
                        kinds,
                        decode_ms,
                        base_ms,
                        features_ms,
                    });
                    if events_tx
                        .send(DetailedEvent::Prepared(Arc::clone(&prepared)))
                        .is_err()
                    {
                        break;
                    }
                    let mut enqueue_failed = false;
                    if kinds.stem && stem_tx.send(Arc::clone(&prepared)).is_err() {
                        enqueue_failed = true;
                    }
                    if kinds.duality && duality_tx.send(Arc::clone(&prepared)).is_err() {
                        enqueue_failed = true;
                    }
                    if kinds.clap2 && clap2_tx.send(Arc::clone(&prepared)).is_err() {
                        enqueue_failed = true;
                    }
                    if enqueue_failed {
                        eprintln!(
                            "dj-engine: Detailed stage channel closed before enqueueing {path}"
                        );
                        let _ = events_tx.send(DetailedEvent::Failed {
                            path: path.clone(),
                            reason: "stage channel closed".to_string(),
                        });
                        break;
                    }
                }
            });
        }

        // Model stages: each own bounded queue and its own model-session pool.
        let stages: [(DetailedStage, DetailedWorkReceiver); 3] = [
            (DetailedStage::Stem, stem_rx.clone()),
            (DetailedStage::Duality, duality_rx.clone()),
            (DetailedStage::Clap2, clap2_rx.clone()),
        ];
        for (stage, rx) in stages {
            for _ in 0..stage_workers {
                let events_tx = events_tx.clone();
                let rx = Arc::clone(&rx);
                scope.spawn(move || loop {
                    let work = {
                        let guard = rx.lock().unwrap_or_else(|error| error.into_inner());
                        guard.recv()
                    };
                    let Ok(work) = work else {
                        break;
                    };
                    let started = Instant::now();
                    let panic_guard = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match stage {
                            DetailedStage::Stem => DetailedStageOutput::Stem(
                                dj_engine::stemmodel::analyse_with_grid(
                                    work.mono.as_slice(),
                                    work.rate,
                                    work.grid.map(|grid| dj_stemmodel::BeatGrid {
                                        first_beat_seconds: grid.first_beat_seconds,
                                        bpm: grid.bpm,
                                        beats_per_bar: grid.beats_per_bar,
                                    }),
                                ),
                            ),
                            DetailedStage::Duality => DetailedStageOutput::Duality(
                                dj_engine::duality::analyse(
                                    work.mono.as_slice(),
                                    work.rate,
                                    work.grid.map(|grid| dj_duality::BarGrid {
                                        first_beat_seconds: grid.first_beat_seconds,
                                        bpm: grid.bpm,
                                        beats_per_bar: grid.beats_per_bar,
                                    }),
                                ),
                            ),
                            DetailedStage::Clap2 => DetailedStageOutput::Clap2(
                                dj_engine::clap2model::analyse(
                                    work.mono.as_slice(),
                                    work.rate,
                                ),
                            ),
                        }
                    }));
                    let output = match panic_guard {
                        Ok(output) => output,
                        Err(_) => {
                            eprintln!(
                                "dj-engine: a model stage panicked for {}; continuing without it",
                                work.path
                            );
                            match stage {
                                DetailedStage::Stem => DetailedStageOutput::Stem(None),
                                DetailedStage::Duality => DetailedStageOutput::Duality(None),
                                DetailedStage::Clap2 => DetailedStageOutput::Clap2(None),
                            }
                        }
                    };
                    let _ = events_tx.send(DetailedEvent::Stage(DetailedStageResult {
                        prepared: work,
                        output,
                        elapsed_ms: started.elapsed().as_millis(),
                    }));
                });
            }
        }

        drop(stem_tx);
        drop(duality_tx);
        drop(clap2_tx);
        drop(events_tx);

        let mut pending_jobs: HashMap<usize, PendingDetailed> = HashMap::new();
        for event in events_rx {
            match event {
                DetailedEvent::Skipped => skipped += 1,
                DetailedEvent::Failed { path, reason } => {
                    eprintln!(
                        "dj-engine: Detailed analysis did not produce a record: {path} ({reason})"
                    );
                    failed.push(path);
                }
                DetailedEvent::Prepared(prepared) => {
                    let remaining = prepared.kinds.stage_count();
                    if remaining == 0 {
                        let finished =
                            finish_detailed_job(&store, &prepared, None, None, None, &mut timings);
                        if finished {
                            completed += 1;
                        } else {
                            eprintln!(
                                "dj-engine: Detailed analysis did not produce a record: {}",
                                prepared.path
                            );
                            failed.push(prepared.path.clone());
                        }
                    } else {
                        pending_jobs.insert(
                            prepared.id,
                            PendingDetailed {
                                prepared,
                                remaining,
                                stem: None,
                                duality: None,
                                clap2: None,
                            },
                        );
                    }
                }
                DetailedEvent::Stage(result) => {
                    let id = result.prepared.id;
                    let Some(state) = pending_jobs.get_mut(&id) else {
                        continue;
                    };
                    match result.output {
                        DetailedStageOutput::Stem(value) => {
                            state.stem = Some(value);
                            timings.stem_ms += result.elapsed_ms;
                        }
                        DetailedStageOutput::Duality(value) => {
                            state.duality = Some(value);
                            timings.duality_ms += result.elapsed_ms;
                        }
                        DetailedStageOutput::Clap2(value) => {
                            state.clap2 = Some(value);
                            timings.clap2_ms += result.elapsed_ms;
                        }
                    }
                    state.remaining = state.remaining.saturating_sub(1);
                    if state.remaining > 0 {
                        continue;
                    }
                    let Some(state) = pending_jobs.remove(&id) else {
                        continue;
                    };
                    let stem = state.stem.as_ref().and_then(|value| value.as_ref());
                    let duality = state.duality.as_ref().and_then(|value| value.as_ref());
                    let clap2 = state.clap2.as_ref().and_then(|value| value.as_ref());
                    let finished = finish_detailed_job(
                        &store,
                        &state.prepared,
                        stem,
                        duality,
                        clap2,
                        &mut timings,
                    );
                    if finished {
                        completed += 1;
                    } else {
                        eprintln!(
                            "dj-engine: Detailed analysis did not produce a record: {}",
                            state.prepared.path
                        );
                        failed.push(state.prepared.path.clone());
                    }
                }
            }
        }
    });

    println!(
        "dj-engine: Detailed collection run finished: {completed} completed, {skipped} skipped, {} failed; rerunning will retry unfinished tracks",
        failed.len()
    );
    println!(
        "dj-engine: Detailed stage totals ({} tracks): decode {:.1}s, base {:.1}s, features {:.1}s, stem {:.1}s, duality {:.1}s, clap2 {:.1}s, write {:.1}s",
        timings.tracks,
        timings.decode_ms as f64 / 1000.0,
        timings.base_ms as f64 / 1000.0,
        timings.features_ms as f64 / 1000.0,
        timings.stem_ms as f64 / 1000.0,
        timings.duality_ms as f64 / 1000.0,
        timings.clap2_ms as f64 / 1000.0,
        timings.write_ms as f64 / 1000.0
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} track(s) remain unfinished; see failed paths above",
            failed.len()
        ))
    }
}

/// Run ordinary Base analysis over indexed tracks.
///
/// Without `force` only tracks with no Base analysis yet are selected; `force` re-measures every
/// unlocked track. Locked tracks are skipped in both modes. Detailed features already stored in a
/// record are kept: each Base write starts from the record on disk and changes only Base fields.
fn analyze_collection(jobs: usize, model_jobs: usize, force: bool) -> Result<(), String> {
    use dj_library::index::{Index, PageQuery};

    const PAGE_SIZE: usize = 512;
    let index = Index::open_default().map_err(|error| format!("index: {error}"))?;
    let store = dj_library::Store::with_default_mirror();
    let mut offset = 0usize;
    let mut already_done = 0usize;
    let mut locked = 0usize;
    let mut pending = Vec::new();
    let mut page = index
        .page(&PageQuery {
            offset,
            limit: PAGE_SIZE,
            ..PageQuery::default()
        })
        .map_err(|error| format!("collection page at {offset}: {error}"))?;
    let total = page.total;

    loop {
        for row in &page.rows {
            let loaded = if row.analysis_lock {
                None
            } else {
                store
                    .load(volume(), root(), std::path::Path::new(&row.path))
                    .ok()
                    .map(|loaded| loaded.meta)
            };
            let locked_row =
                row.analysis_lock || loaded.as_ref().is_some_and(|meta| meta.analysis_lock);
            let auto_gain_db = loaded.as_ref().and_then(|meta| meta.auto_gain_db);
            match base_collection_choice(&row.analysis_level, locked_row, force, auto_gain_db) {
                Some(BaseCollectionChoice::Analyze) => pending.push(row.path.clone()),
                Some(BaseCollectionChoice::AlreadyDone) => already_done += 1,
                Some(BaseCollectionChoice::Locked) => locked += 1,
                None => {
                    return Err(format!(
                        "unknown analysis level {:?} for {}",
                        row.analysis_level, row.path
                    ));
                }
            }
        }
        offset += page.rows.len();
        if page.rows.is_empty() || offset >= total {
            break;
        }
        page = index
            .page(&PageQuery {
                offset,
                limit: PAGE_SIZE,
                ..PageQuery::default()
            })
            .map_err(|error| format!("collection page at {offset}: {error}"))?;
    }

    println!(
        "dj-engine: Base collection run: {total} indexed, {already_done} already analyzed, {locked} locked, {} pending",
        pending.len()
    );
    if pending.is_empty() {
        println!("dj-engine: no pending tracks");
        return Ok(());
    }

    let pending_total = pending.len();
    let workers = jobs.min(pending_total).max(1);
    println!(
        "dj-engine: using {workers} worker(s) (requested --jobs {jobs}, model sessions {model_jobs})"
    );
    let next = std::sync::atomic::AtomicUsize::new(0);
    let skipped = std::sync::atomic::AtomicUsize::new(0);
    let completed = std::sync::atomic::AtomicUsize::new(0);
    let failed = Mutex::new(Vec::<String>::new());
    let started = Instant::now();

    std::thread::scope(|scope| {
        for _ in 0..workers {
            let pending = &pending;
            let store = &store;
            let next = &next;
            let skipped = &skipped;
            let completed = &completed;
            let failed = &failed;
            scope.spawn(move || {
                loop {
                    let position = next.fetch_add(1, Ordering::Relaxed);
                    if position >= pending_total {
                        break;
                    }
                    let path = &pending[position];
                    let music = std::path::Path::new(path);
                    if dj_engine::meta::analysis_locked(store, volume(), root(), music) {
                        println!(
                            "dj-engine: [{}/{}] skipped locked: {path}",
                            position + 1,
                            pending_total
                        );
                        skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    if !force
                        && store
                            .load(volume(), root(), music)
                            .ok()
                            .is_some_and(|loaded| {
                                dj_library::index::analysis_level::of_record(&loaded.meta)
                                    != dj_library::index::analysis_level::NONE
                                    && dj_engine::meta::has_loudness_correction(
                                        loaded.meta.auto_gain_db,
                                    )
                            })
                    {
                        println!(
                            "dj-engine: [{}/{}] already analyzed: {path}",
                            position + 1,
                            pending_total
                        );
                        skipped.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    println!(
                        "dj-engine: [{}/{}] analyzing: {path}",
                        position + 1,
                        pending_total
                    );
                    let measured = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        dj_engine::meta::analyze_file(store, volume(), root(), music, force)
                    }))
                    .unwrap_or_else(|_| {
                        eprintln!("dj-engine: Base analysis panicked for {path}");
                        false
                    });
                    if measured {
                        completed.fetch_add(1, Ordering::Relaxed);
                    } else {
                        eprintln!("dj-engine: Base analysis did not produce a record: {path}");
                        failed
                            .lock()
                            .unwrap_or_else(|error| error.into_inner())
                            .push(path.clone());
                    }
                }
            });
        }
    });

    let failed = failed
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    println!(
        "dj-engine: Base collection run finished: {} completed, {} skipped, {} failed in {:.1}s; rerunning will retry unfinished tracks",
        completed.load(Ordering::Relaxed),
        skipped.load(Ordering::Relaxed),
        failed.len(),
        started.elapsed().as_secs_f64()
    );
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} track(s) remain unfinished; see failed paths above",
            failed.len()
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BaseCollectionChoice {
    Analyze,
    AlreadyDone,
    Locked,
}

fn needs_base(level: &str) -> Option<bool> {
    match level {
        "none" => Some(true),
        "base" | "detailed" | "deep" => Some(false),
        _ => None,
    }
}

fn base_collection_choice(
    level: &str,
    locked: bool,
    force: bool,
    auto_gain_db: Option<f64>,
) -> Option<BaseCollectionChoice> {
    let needed = needs_base(level)?;
    if locked {
        Some(BaseCollectionChoice::Locked)
    } else if force || needed || !dj_engine::meta::has_loudness_correction(auto_gain_db) {
        Some(BaseCollectionChoice::Analyze)
    } else {
        Some(BaseCollectionChoice::AlreadyDone)
    }
}

fn run(argv: &[String]) -> Result<(), String> {
    if argv.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{USAGE}");
        return Ok(());
    }

    let mut socket: Option<PathBuf> = None;
    let mut null_sink = false;
    let mut device: Option<String> = None;
    let mut block = 256usize;
    let mut rate = 48_000u32;
    let mut seconds: Option<f64> = None;
    let mut autoplay = false;
    let mut request_stop = false;
    let mut analyze_detailed_requested = false;
    let mut analyze_collection_requested = false;
    let mut force = false;
    let mut jobs = 1usize;
    let mut model_jobs: Option<usize> = None;
    // Settings first, so the flags default to them rather than to numbers scattered in the code. The file
    // is found in a pre-pass, because every default below depends on it: a flag still wins over the file,
    // and a file that cannot be read is named rather than quietly ignored (docs/operations/settings.md).
    let named_settings = argv
        .iter()
        .position(|arg| arg == "--config")
        .and_then(|at| argv.get(at + 1))
        .map(PathBuf::from);
    let (defaults, settings_used) = dj_config::Config::load_or_default(named_settings.as_deref())
        .map_err(|error| format!("settings: {error}"))?;
    if let Some(path) = settings_used.as_ref() {
        eprintln!("dj-engine: settings from {}", path.display());
    }
    // Give every engine thread except the audio callback the configured class. The
    // main thread is still alone here; worker threads created later inherit the level.
    if let Err(error) = dj_priority::apply_current_thread(defaults.realtime.engine_priority) {
        eprintln!(
            "dj-engine: engine priority {:?} was not applied: {error}; keeping the inherited level",
            defaults.realtime.engine_priority
        );
    }
    // The watcher also notices a file created after a run that began without one.
    let watched_settings = settings_used
        .clone()
        .or_else(dj_config::Config::default_path);
    // The Detailed pass reads the stem switch once: a settings file can turn the heavy model off
    // without the analysis path knowing about settings.
    dj_engine::stemmodel::set_enabled(defaults.analysis.stem_model != "off");
    dj_engine::stemmodel::seed_device(&defaults.analysis.stem_device);
    dj_engine::clap2model::seed_device(&defaults.analysis.stem_device);
    dj_engine::duality::seed_device(&defaults.analysis.stem_device);
    dj_engine::duality::set_enabled(defaults.analysis.stem_model != "off");
    dj_engine::clap2model::set_enabled(defaults.analysis.mood_model != "off");
    let mut state_hz = defaults.display.state_hz;
    let frame_hz = defaults.display.frame_hz;
    // A play shorter than this is not listening, and both numbers live in `crates/dj-config` so the
    // owner can move them without a build (DJP-MEDIA-004).
    let mut history_min_seconds = defaults.library.history_min_seconds;
    // How long a track stays "played recently": the collection column is drawn against this number.
    let mut played_recently_hours = defaults.library.played_recently_hours;
    // Every law is a choice, not a constant: the default is the DJ one, and a person can ask for any.
    let mut crossfader_curve = dj_mixer::CrossfaderCurve::default();
    // How much of the measured level correction a deck applies. Nine tenths is the default because a
    // full one puts peaks in the limiter; the flag is here so that is a choice, not a constant.
    let mut auto_gain_share = defaults.analysis.share();
    // What the master runs through. The default is the limiter every earlier build shipped, so a
    // file that says nothing about the master still sounds exactly as it did.
    let mut master_limiter = defaults.master.limiter;
    let mut master_boost_db = defaults.master.boost_db;
    let mut master_ceiling_db = defaults.master.ceiling_db;
    let mut master_character = defaults.master.character;
    let mut master_true_peak = defaults.master.true_peak;
    let mut master_bands = defaults.master.bands;
    let mut master_auto_gain = defaults.master.auto_gain;
    // The whole-track cache. The budget is the owner's setting (`pcm_cache.whole_track_gb`), because a
    // gigabyte is a number about tracks, not about the machine: four ten-minute tracks at 48 kHz are
    // 922 MB, and anything larger only waits to be evicted.
    let mut cache_mb: u64 = (defaults.pcm_cache.whole_track_gb * 1024.0)
        .round()
        .max(0.0) as u64;
    let mut cache_lossless = defaults.pcm_cache.lossless;
    // Which sockets carry which bus: the settings file names them, the plan refuses what the device does not have.
    let chosen_routes = ChosenRoutes {
        master: defaults.audio.master,
        cue: defaults.audio.headphones.pair,
        mode: defaults.audio.headphones.mode,
        cue_enabled: defaults.audio.headphones.enabled,
        cue_device: defaults.audio.headphones.device.clone(),
    };

    let mut index = 0;
    while index < argv.len() {
        let flag = argv[index].as_str();
        let value = |offset: usize| -> Result<String, String> {
            argv.get(index + offset)
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match flag {
            "--socket" => {
                socket = Some(PathBuf::from(value(1)?));
                index += 2;
            }
            "--rebuild-index" => {
                // Everything after the flag is a collection root. This run makes the database out of
                // the records and exits: no socket, no audio, no engine.
                let roots: Vec<PathBuf> = argv[index + 1..].iter().map(PathBuf::from).collect();
                if roots.is_empty() {
                    return Err("--rebuild-index needs at least one collection root".to_string());
                }
                return rebuild_index(&roots);
            }
            "--analyze-detailed-collection" => {
                analyze_detailed_requested = true;
                index += 1;
            }
            "--analyze-collection" => {
                analyze_collection_requested = true;
                index += 1;
            }
            "--force" => {
                force = true;
                index += 1;
            }
            "--jobs" => {
                let parsed: usize = value(1)?
                    .parse()
                    .map_err(|_| "--jobs expects a positive whole number".to_string())?;
                if parsed == 0 {
                    return Err("--jobs must be at least 1".to_string());
                }
                jobs = parsed;
                index += 2;
            }
            "--model-jobs" => {
                let parsed: usize = value(1)?
                    .parse()
                    .map_err(|_| "--model-jobs expects a positive whole number".to_string())?;
                if parsed == 0 {
                    return Err("--model-jobs must be at least 1".to_string());
                }
                model_jobs = Some(parsed);
                index += 2;
            }
            "--null-sink" => {
                null_sink = true;
                index += 1;
            }
            "--device" => {
                device = Some(value(1)?);
                index += 2;
            }
            "--block" => {
                block = value(1)?.parse().map_err(|_| "--block expects a number")?;
                index += 2;
            }
            "--rate" => {
                rate = value(1)?.parse().map_err(|_| "--rate expects a number")?;
                index += 2;
            }
            "--state-hz" => {
                let parsed: u32 = value(1)?
                    .parse()
                    .map_err(|_| "--state-hz expects a number")?;
                if !(1..=120).contains(&parsed) {
                    return Err("--state-hz must be 1..=120 snapshots a second".to_string());
                }
                state_hz = parsed;
                index += 2;
            }
            "--played-recently-hours" => {
                let parsed: u32 = value(1)?
                    .parse()
                    .map_err(|_| "--played-recently-hours expects a number")?;
                if !(1..=168).contains(&parsed) {
                    return Err("--played-recently-hours must be 1..=168 hours".to_string());
                }
                played_recently_hours = parsed;
                index += 2;
            }
            "--config" => {
                // Read in the pre-pass above: the defaults of every other flag came from it.
                let _ = value(1)?;
                index += 2;
            }
            "--history-min-seconds" => {
                let parsed: u32 = value(1)?
                    .parse()
                    .map_err(|_| "--history-min-seconds expects a number")?;
                if !(1..=3600).contains(&parsed) {
                    return Err("--history-min-seconds must be 1..=3600 seconds".to_string());
                }
                history_min_seconds = parsed;
                index += 2;
            }
            "--auto-gain-share" => {
                let parsed: f32 = value(1)?
                    .parse()
                    .map_err(|_| "--auto-gain-share expects a number")?;
                if !(0.0..=1.0).contains(&parsed) {
                    return Err("--auto-gain-share must be 0..=1".to_string());
                }
                auto_gain_share = parsed;
                index += 2;
            }
            "--master-limiter" => {
                master_limiter = match value(1)?.as_str() {
                    "peak" => dj_config::MasterLimiter::Peak,
                    "adaptive" => dj_config::MasterLimiter::Adaptive,
                    "off" => dj_config::MasterLimiter::Off,
                    other => {
                        return Err(format!(
                            "--master-limiter wants peak, adaptive or off, got {other:?}"
                        ));
                    }
                };
                index += 2;
            }
            "--master-auto-gain" => {
                master_auto_gain = match value(1)?.as_str() {
                    "off" => dj_config::MasterAutoGain::Off,
                    "slow_rms" | "slow-rms" => dj_config::MasterAutoGain::SlowRms,
                    other => {
                        return Err(format!(
                            "--master-auto-gain wants off or slow_rms, got {other:?}"
                        ));
                    }
                };
                index += 2;
            }
            "--master-boost" => {
                let parsed: f32 = value(1)?
                    .parse()
                    .map_err(|_| "--master-boost expects a number")?;
                if !(0.0..=12.0).contains(&parsed) {
                    return Err("--master-boost must be 0..=12 dB".to_string());
                }
                master_boost_db = parsed;
                index += 2;
            }
            "--master-ceiling" => {
                let parsed: f32 = value(1)?
                    .parse()
                    .map_err(|_| "--master-ceiling expects a number")?;
                if !(-3.0..=-0.1).contains(&parsed) {
                    return Err("--master-ceiling must be -3..=-0.1 dB".to_string());
                }
                master_ceiling_db = parsed;
                index += 2;
            }
            "--master-character" => {
                let parsed: f32 = value(1)?
                    .parse()
                    .map_err(|_| "--master-character expects a number")?;
                if !(0.0..=10.0).contains(&parsed) {
                    return Err("--master-character must be 0..=10".to_string());
                }
                master_character = parsed;
                index += 2;
            }
            "--master-true-peak" => {
                master_true_peak = match value(1)?.as_str() {
                    "on" | "true" | "yes" => true,
                    "off" | "false" | "no" => false,
                    _ => return Err("--master-true-peak expects on or off".to_string()),
                };
                index += 2;
            }
            "--master-bands" => {
                let parsed: u8 = value(1)?
                    .parse()
                    .map_err(|_| "--master-bands expects 1 or 3")?;
                if parsed != 1 && parsed != 3 {
                    return Err("--master-bands must be 1 or 3".to_string());
                }
                master_bands = parsed;
                index += 2;
            }
            "--cache-mb" => {
                cache_mb = value(1)?
                    .parse()
                    .map_err(|_| "--cache-mb expects megabytes")?;
                index += 2;
            }
            "--cache-lossless" => {
                cache_lossless = match value(1)?.as_str() {
                    "on" | "true" | "yes" => true,
                    "off" | "false" | "no" => false,
                    _ => return Err("--cache-lossless expects on or off".to_string()),
                };
                index += 2;
            }
            "--crossfader-curve" => {
                let name = value(1)?;
                crossfader_curve = dj_mixer::CrossfaderCurve::parse(&name).ok_or_else(|| {
                    let known: Vec<&str> = dj_mixer::CrossfaderCurve::ALL
                        .iter()
                        .map(|law| law.as_str())
                        .collect();
                    format!("--crossfader-curve expects one of: {}", known.join(", "))
                })?;
                index += 2;
            }
            "--stop" => {
                request_stop = true;
                index += 1;
            }
            "--autoplay" => {
                autoplay = true;
                index += 1;
            }
            "--seconds" => {
                let parsed: f64 = value(1)?
                    .parse()
                    .map_err(|_| "--seconds expects a number")?;
                if !parsed.is_finite() || parsed <= 0.0 {
                    return Err("--seconds must be a positive number".to_string());
                }
                seconds = Some(parsed);
                index += 2;
            }
            other => return Err(format!("unknown option {other:?}")),
        }
    }

    // The terminal batch has no device, socket or audio engine to open. It uses the same Detailed worker and
    // settings as the interactive command, but builds its work list from the complete index and reports progress.
    if analyze_detailed_requested && analyze_collection_requested {
        return Err(
            "--analyze-detailed-collection and --analyze-collection cannot be combined".to_string(),
        );
    }
    let model_jobs = model_jobs.unwrap_or(1);
    dj_engine::beatmodel::set_jobs(model_jobs);
    dj_engine::keymodel::set_jobs(model_jobs);
    dj_engine::stemmodel::set_jobs(model_jobs);
    dj_engine::duality::set_jobs(model_jobs);
    dj_engine::clap2model::set_jobs(model_jobs);

    if analyze_detailed_requested {
        return analyze_detailed_collection(jobs, model_jobs, force);
    }
    if analyze_collection_requested {
        println!(
            "dj-engine: preloading {model_jobs} model session(s) per model before the analysis batch"
        );
        dj_engine::beatmodel::preload();
        dj_engine::keymodel::preload();
        return analyze_collection(jobs, model_jobs, force);
    }

    // Live-safe settings: the watcher below updates these when the file is edited, and the graph/loader read
    // them without a lock. The initial values include any command-line override.
    let initial_master = dj_config::MasterSettings {
        limiter: master_limiter,
        boost_db: master_boost_db,
        ceiling_db: master_ceiling_db,
        character: master_character,
        true_peak: master_true_peak,
        bands: master_bands,
        auto_gain: master_auto_gain,
        output_mono: defaults.master.output_mono,
        preset: defaults.master.preset.clone(),
    };
    let live = Arc::new(dj_engine::LiveSettings::new(
        auto_gain_share,
        history_min_seconds,
        played_recently_hours,
        &initial_master,
    ));

    // Look at the device before claiming the socket: a wrong name should not leave a socket behind
    // that a client can connect to and then wait on for ever.
    if request_stop {
        let socket = socket.unwrap_or_else(default_socket);
        let (mut client, _welcome) =
            dj_bridge::connect_with_timeout(&socket, Some(Duration::from_secs(2)))
                .map_err(|err| format!("no engine at {}: {err}", socket.display()))?;
        client
            .send_client(&dj_bridge::ClientMessage::Quit)
            .map_err(|err| format!("cannot ask the engine to stop: {err}"))?;
        eprintln!("dj-engine: stop requested at {}", socket.display());
        return Ok(());
    }

    // A device that will not open costs the DJ the sound, not the program: the engine keeps running on the null
    // sink and says so, so the shell still starts and the log names the reason. Exiting left a window with no
    // engine at all, which is a worse answer than a silent one.
    // What to open. The launcher passes an empty `--device` because it has no business knowing a device name; the
    // answer to "which interface" belongs to the settings file, where the DJ chose it (owner's report, 2026-11-23:
    // the controller was chosen in the window, the interface was not the system default, and there was no sound).
    let mut device =
        dj_config::chosen_output_device(device.as_deref(), defaults.audio.device.as_deref());
    let device_channels = match &device {
        Some(requested) => match dj_audio_io::output_channels(Some(requested), 4) {
            Ok(channels) => Some(channels),
            Err(err) => {
                let named = if requested.is_empty() {
                    "the default output device".to_string()
                } else {
                    format!("the device {requested:?}")
                };
                dj_engine::log::info(format!(
                    "{named} would not open: {err}; falling back to the null sink"
                ));
                device = None;
                None
            }
        },
        None => None,
    };

    if device.is_some() {
        dj_engine::log::output_report();
    }
    // Which output the engine took: a silent app on Windows was the null sink, and nothing in the log said so.
    match &device {
        Some(name) if name.is_empty() => {
            dj_engine::log::info("output: the system's default device");
        }
        Some(name) => dj_engine::log::info(format!("output: device matching {name:?}")),
        None => dj_engine::log::info(
            "output: null sink (a generated tone; pass --device for real sound)",
        ),
    }

    let socket = socket.unwrap_or_else(default_socket);
    let server = BridgeServer::bind(&socket).map_err(|err| err.to_string())?;
    eprintln!("dj-engine: listening on {}", server.path().display());

    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1);

    // Decks and mixer live on the render loop; clients only ever send commands to it.
    let mut decks: Vec<Deck> = Vec::new();
    // Four decks, because the shell draws four and the mixer has a strip for each: a deck the engine
    // does not create is a panel whose controls can never do anything.
    for id in [DeckId::A, DeckId::B, DeckId::C, DeckId::D] {
        let mut deck = Deck::new(id);
        // What rate the deck is played at: a file recorded at another rate is resampled to this one
        // instead of being played at the wrong speed.
        deck.set_output_rate(rate);
        // A deck starts empty: "Ready" has to mean "a file is in the deck", or a client cannot tell
        // a track from the measurement tone that used to sit here.
        if autoplay {
            deck.attach(Box::new(ToneSource::new(rate, 440.0, 600.0)), None);
        }
        deck.set_blocking(false);
        // The loop seam is a setting in the deck; until it reaches the settings file (A08/A10) the ear
        // that matters can choose it here: DJ_LOOP_SEAM_MS=0 plays the seam as a cut, 5 as a longer
        // crossfade. The default one millisecond is the best of the measured values on three of four,
        // and a longer fade blurs the attack of whatever the loop starts with.
        if let Ok(value) = std::env::var("DJ_LOOP_SEAM_MS")
            && let Ok(milliseconds) = value.trim().parse::<f64>()
            && milliseconds.is_finite()
        {
            // The shape is measurable but not yet in the settings file either: `DJ_LOOP_SEAM_SHAPE=power`
            // mixes the two sides by power (the classic micro-crossfade for uncorrelated material),
            // anything else by gain (the sum stays at one, right for the same track a millisecond apart).
            let shape = match std::env::var("DJ_LOOP_SEAM_SHAPE").as_deref() {
                Ok("power") => dj_deck::SeamShape::EqualPower,
                _ => dj_deck::SeamShape::EqualGain,
            };
            deck.set_loop_config(dj_deck::LoopConfig {
                buffer_max_seconds: 30.0,
                seam_shape: shape,
                seam_ms: milliseconds.max(0.0),
            });
        }
        decks.push(deck);
    }
    let master_processing = match master_limiter {
        dj_config::MasterLimiter::Peak => dj_mixer::MasterProcessing::Peak,
        dj_config::MasterLimiter::Off => dj_mixer::MasterProcessing::Off,
        dj_config::MasterLimiter::Adaptive => {
            dj_mixer::MasterProcessing::Adaptive(dj_mixer::MasterMaximizerSettings {
                boost_db: master_boost_db,
                ceiling_db: master_ceiling_db,
                character: master_character,
                true_peak: master_true_peak,
                bands: master_bands,
            })
        }
    };
    let mut mixer = Mixer::new(decks.len());
    mixer.set_master_processing(master_processing);
    mixer.set_master_auto_gain(master_auto_gain == dj_config::MasterAutoGain::SlowRms);
    mixer.prepare(rate, block);
    // The recorder writes the master to disk on a thread of its own (DJP-MIX-005): the callback only
    // hands it blocks, and nothing in the audio path opens a file.
    let record_settings = defaults.record.clamped();
    let record_folder = recording_folder(&record_settings.directory);
    let recorder =
        match dj_recording::Recorder::start(&record_folder, record_settings.bit_depth, rate) {
            Ok(recorder) => {
                dj_engine::log::info(format!(
                    "recordings go to {} at {rate} Hz, {} bits",
                    record_folder.display(),
                    record_settings.bit_depth
                ));
                Some(recorder)
            }
            Err(failure) => {
                dj_engine::log::warn(format!(
                    "the recorder is off: {} could not be used ({failure})",
                    record_folder.display()
                ));
                None
            }
        };
    let record_bits = record_settings.bit_depth;
    if let Some(recorder) = recorder.as_ref() {
        dj_engine::install_recorder(Arc::clone(recorder));
    }
    // The file is closed on the way out of this function, whatever the way out is. A guard at the function's
    // own scope, not a line at the end and not a binding inside the block above: the first version called the
    // shutdown before the audio run, and the writer was dead before the DJ pressed Rec (owner's report, 30.11:
    // started, stopped, no file).
    let _recording_is_closed = RecorderGuard;
    // The S4 MK3 is an audio interface as well as a controller: its headphone volume and its cue/master knob are
    // physical, and the hardware never reports where they stand. Two stages for one job means the knob on screen
    // lies about what the DJ hears, so the software bus is held at unity and full monitoring and the hands do the
    // rest (owner's instruction, 23.11).
    if dj_config::hardware_owns_cue(&defaults.controller) {
        mixer.set_cue_gain(1.0);
        mixer.set_cue_mix(1.0);
        dj_engine::log::info(
            "the headphones' volume and mix are on the controller: the window's two knobs stay at unity",
        );
    }
    mixer.set_curve(crossfader_curve);
    for index in 0..decks.len() {
        mixer.set_channel(
            index,
            ChannelSettings {
                trim_db: 0.0,
                // Closed, like the faders on the panel: the controller only reports a knob when a hand moves it, so this
                // number is what the window shows until the first touch, and a channel that starts at unity opens a track
                // into the room by itself (owner's decision, 24.11).
                fader: 0.0,
                // Replaced below by the deck's side of the crossfader.
                assign: CrossAssign::Thru,
                cue: false,
            },
        );
    }
    let ids: Vec<DeckId> = decks.iter().map(dj_deck::Deck::id).collect();
    dj_engine::assign_crossfader_sides(&mut mixer, &ids);

    // A measurement of silence proves nothing about the signal path, and decks start paused.
    if autoplay {
        for deck in &mut decks {
            deck.play();
        }
    }

    // The render thread writes scalars here; nothing in the audio path allocates or locks.
    let cells = Arc::new(StateCells::new());
    // The end-of-track warning is a display setting read once, like the sample rate: how long before a track's end the
    // decks start flashing, from the settings the DJ saved (owner's request, 25.11).
    cells.set_end_warning_seconds(defaults.display.end_warning());
    // Что уже стоит в хранилище — с первой публикации, а не после команды: иначе после рестарта
    // экран говорит «built-in» про установленную модель, пока её не скачают заново.
    dj_engine::beatmodel::seed_model(&cells, &dj_models::Store::default_root());
    // Which provider the model may use: the DJ's setting, or `DJ_BEATMODEL` over it (a run forces one path).
    dj_engine::beatmodel::seed_device(defaults.analysis.beatmodel_device.as_str());
    dj_engine::beatmodel::announce();
    dj_engine::keymodel::announce();
    // The playlists come back before anything else: the index says what this session has, the mirror says
    // what survived it, and the tree is published once so the panel opens on it (DJP-MEDIA-004).
    if let Some(mirror) = dj_engine::playlists::default_mirror() {
        let outcome = dj_library::Index::open_default()
            .map_err(|error| error.to_string())
            .and_then(|mut index| dj_engine::playlists::startup_pass(&mut index, &mirror));
        match outcome {
            Ok(tree) => {
                eprintln!(
                    "dj-engine: playlists ready: {} folders, {} playlists",
                    tree.folders.len(),
                    tree.playlists.len()
                );
                cells.set_playlists(tree);
            }
            Err(message) => eprintln!("dj-engine: playlists: {message}"),
        }
    }
    let statics = decks
        .iter()
        .map(|deck| DeckStatic::from_snapshot(&deck.snapshot()))
        .collect::<Vec<_>>();
    let subscribers: Subscribers = Arc::new(Mutex::new(Vec::new()));
    // Whether a client has ever been here. An engine nobody has opened yet is not an idle engine: the grace is
    // for the one a shell has left, not for one that is still being set up by a script.
    let seen_client = Arc::new(AtomicBool::new(false));
    let (submissions, submissions_rx) = std::sync::mpsc::channel::<Submission>();
    // Requests to measure a tempo again; the worker below owns the answers.
    let (analysis_requests, analysis_requests_rx) = std::sync::mpsc::channel::<AnalysisRequest>();
    // Requests to edit a grid. The grid in force lives with the deck; the publisher hands a copy to
    // this map on every change, and the edit worker is the only one who reads it.
    let (grid_edits, grid_edits_rx) = std::sync::mpsc::channel::<GridEditRequest>();
    // A locked grid is a decision the DJ made about the track: the handler refuses an edit before it is
    // sent and the worker refuses one that slipped in, so the file cannot be rewritten behind his back.
    let locks: Arc<Mutex<Vec<bool>>> = Arc::new(Mutex::new(vec![false; dj_domain::DeckId::COUNT]));
    let grids: Arc<Mutex<Vec<Option<dj_domain::BeatGrid>>>> =
        Arc::new(Mutex::new(vec![None; dj_domain::DeckId::COUNT]));
    // The source rate of each deck's file: the grid is expressed in it, and a shift past the start
    // rebases by whole squares, which is a number of frames that needs the rate.
    let rates: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(vec![0; dj_domain::DeckId::COUNT]));
    // The file each deck holds. A reconnecting client never loaded anything and cannot name it, so the
    // engine answers for the deck: an edit that names only the deck still knows what to write beside.
    let paths: Arc<Mutex<Vec<Option<String>>>> =
        Arc::new(Mutex::new(vec![None; dj_domain::DeckId::COUNT]));
    // Loads never enter the audio callback: clients hand them to a loader thread, which hands a
    // prepared source back to the graph and a new description to the publisher.
    // The preview player: one source of its own, heard in the headphones when the settings name a monitor and
    // in the master when they do not (owner's rule, 02.12). The window draws its bar from the shared state, and
    // the audio callback is the only writer of the playhead.
    let preview_shared = Arc::new(dj_engine::PreviewShared::default());
    cells.attach_preview(Arc::clone(&preview_shared));
    // One queue for the preview: the worker that opens the files is started once the graph's own channel
    // exists, and the clients speak to this queue from the first command.
    let (preview_requests, preview_rx) = std::sync::mpsc::channel::<dj_domain::PreviewAction>();
    let preview_in_monitor = {
        let phones = &defaults.audio.headphones;
        let named = phones
            .device
            .as_deref()
            .is_some_and(|device| !device.trim().is_empty());
        phones.enabled
            && match phones.mode {
                dj_config::HeadphoneMode::Device => named,
                _ => true,
            }
    };
    dj_engine::log::info(format!(
        "preview: {}, {:.1} dB",
        if preview_in_monitor {
            "the monitor bus"
        } else {
            "the master (no monitor is set up)"
        },
        defaults.preview.gain_db
    ));
    preview_shared.set_gain_db(defaults.preview.gain_db as f32);
    preview_shared.set_keep_after_stop(!defaults.preview.hide_when_stopped);

    // A row the loader refreshed (a tempo, a key, a grid) goes to the screen through the snapshot, not
    // through a page asked again: the list patches the row where it stands and does not move.
    {
        let row_cells = Arc::clone(&cells);
        dj_engine::meta::set_row_sink(Box::new(move |row| row_cells.publish_row(row)));
    }
    let (load_requests, load_requests_rx) = std::sync::mpsc::channel::<LoadRequest>();
    // Cue and loop edits become files here, on a thread of their own (DJP-DATA-006). The audio
    // callback only sends; a disk call inside it is the one thing the RT contract forbids.
    let store = dj_library::Store::with_default_mirror();
    // The writer owns the queue and is dropped before the process leaves, so an edit answered just
    // before the shutdown still reaches the disk (A13).
    // Kept alive until this function returns: dropping the writer closes the queue and waits for
    // the last edit, so an edit answered just before the shutdown still reaches the disk (A13).
    // The journal of plays: a finished interval goes to its own thread, the way a metadata edit does,
    // because the audio callback may not touch a database (DJP-MEDIA-004).
    let (_play_writer, play_records) = dj_engine::plays::PlayWriter::spawn();
    let journal = Arc::new(Mutex::new(dj_engine::history::History::new(
        history_min_seconds,
    )));
    let (_meta_writer, meta_edits) = dj_engine::meta::MetaWriter::spawn(
        store.clone(),
        volume().to_string(),
        root().to_path_buf(),
    );

    let (graph_loads, graph_loads_rx) = std::sync::mpsc::channel::<GraphLoad>();
    let (deck_updates, deck_updates_rx) = std::sync::mpsc::channel::<Published>();

    // Ctrl-C must stop the engine. PipeWire's thread loop blocks signals in the thread that creates
    // it, so the flag and the receiving thread have to exist before the stream does.
    let stop = Arc::new(AtomicBool::new(false));
    register_signals(&stop)?;
    keep_a_signal_receiving_thread(&stop);
    // D17: the OSC worker lives on its own thread; the audio callback only hands it lock-free
    // frames and atomics. It starts disabled by the default config and can be switched live.
    let osc = match dj_ext::Bridge::start(&defaults.osc, rate) {
        Ok(bridge) => {
            if defaults.osc.enabled {
                dj_engine::log::info(format!(
                    "OSC output: {} {}:{} at {} Hz",
                    match defaults.osc.delivery {
                        dj_config::OscDelivery::Unicast => "unicast",
                        dj_config::OscDelivery::Broadcast => "broadcast",
                    },
                    defaults.osc.address,
                    defaults.osc.port,
                    defaults.osc.rate_hz.clamp(30, 60)
                ));
            }
            Some(bridge)
        }
        Err(error) => {
            dj_engine::log::warn(format!("OSC output is off: {error}"));
            None
        }
    };
    // DJP-SYNC-006: MIDI clock (master or slave) lives on its own thread, like the OSC bridge.
    let midi_clock = match dj_midi::ClockBridge::start(&defaults.midi_clock) {
        Ok(bridge) => {
            if defaults.midi_clock.enabled {
                let mode = match defaults.midi_clock.mode {
                    dj_config::MidiClockMode::Master => "master",
                    dj_config::MidiClockMode::Slave => "slave",
                    dj_config::MidiClockMode::Off => "off",
                };
                dj_engine::log::info(format!(
                    "MIDI clock: mode {mode}, output {:?}, input {:?}, offset {:.1} ms",
                    defaults.midi_clock.output_port,
                    defaults.midi_clock.input_port,
                    defaults.midi_clock.offset_ms
                ));
            }
            cells.attach_midi_clock(Arc::clone(&bridge));
            Some(bridge)
        }
        Err(error) => {
            dj_engine::log::warn(format!("MIDI clock is off: {error}"));
            None
        }
    };
    // D15: Ableton Link behind the `link` feature; without it the bridge is a stub that says so.
    let link = match dj_link::LinkBridge::start(&defaults.link) {
        Ok(bridge) => {
            if defaults.link.enabled {
                let mode = match defaults.link.mode {
                    dj_config::LinkMode::Master => "master",
                    dj_config::LinkMode::Sync => "sync",
                    dj_config::LinkMode::Off => "off",
                };
                dj_engine::log::info(format!(
                    "Ableton Link: mode {mode}, start/stop sync {}, quantum {:.0} beats",
                    defaults.link.start_stop_sync, defaults.link.quantum
                ));
            }
            cells.attach_link(Arc::clone(&bridge));
            Some(bridge)
        }
        Err(error) => {
            if defaults.link.enabled {
                dj_engine::log::warn(format!("Ableton Link is off: {error}"));
            }
            None
        }
    };
    if let Some(path) = watched_settings {
        let live = Arc::clone(&live);
        let cells = Arc::clone(&cells);
        let preview = Arc::clone(&preview_shared);
        let journal = Arc::clone(&journal);
        let stop = Arc::clone(&stop);
        let osc = osc.clone();
        let midi_clock = midi_clock.clone();
        let link = link.clone();
        let initial = defaults.clone();
        std::thread::spawn(move || {
            watch_settings(
                path, live, cells, preview, journal, stop, osc, midi_clock, link, initial,
            );
        });
    }

    // The publisher owns snapshot assembly: one allocation, at display rate, off the audio path.
    // The count is kept so a bounded run can report the rate it actually achieved: the setting is
    // only worth having if the wire carries what it promises.
    let published = Arc::new(std::sync::atomic::AtomicU64::new(0));
    // Per-deck "is playing", refreshed by the publisher. A load has to be refused for a deck that is
    // playing, and the thread that answers the client never sees the graph.
    let playing: Arc<Vec<AtomicBool>> =
        Arc::new((0..DeckId::COUNT).map(|_| AtomicBool::new(false)).collect());
    // A stop is applied at the next block boundary, and the flag above is refreshed from the published
    // snapshot — so for one publish after an accepted stop it still says "playing", and a load sent in
    // that window is refused for a state that no longer exists. This flag says "the deck was told to
    // stop and has not been seen stopped yet", which is what a load has to respect: the DJ pressing
    // stop and then load is not cutting a track out from under anyone.
    let stopping: Arc<Vec<AtomicBool>> =
        Arc::new((0..DeckId::COUNT).map(|_| AtomicBool::new(false)).collect());
    {
        let cells = Arc::clone(&cells);
        let published = Arc::clone(&published);
        let playing = Arc::clone(&playing);
        let stopping = Arc::clone(&stopping);
        let subscribers = Arc::clone(&subscribers);
        let grids = Arc::clone(&grids);
        let rates = Arc::clone(&rates);
        let paths = Arc::clone(&paths);
        let locks = Arc::clone(&locks);
        // The state rate is a parameter (display.state_hz): twenty snapshots a second is the
        // default, and raising it trades IPC for less projection between snapshots.
        let publish_every = Duration::from_micros(1_000_000 / u64::from(state_hz));
        let journal = Arc::clone(&journal);
        let play_records = play_records.clone();
        let stop = Arc::clone(&stop);
        let live = Arc::clone(&live);
        std::thread::spawn(move || {
            let mut revision: u64 = 0;
            let mut statics = statics;
            // Asked for a key only when an interval opens: one fingerprint per play, not one per snapshot.
            let print_of = |path: &str| {
                dj_library::fingerprint::of_path(std::path::Path::new(path))
                    .ok()
                    .map(|print| print.key())
            };
            let mut ticks: u64 = 0;
            let mut last_report = std::time::Instant::now();
            loop {
                std::thread::sleep(publish_every);
                // Once a second: is anything moving? A deck that says `Ready` while the graph renders nothing
                // looks exactly like a deck playing silence, and only the numbers tell them apart.
                if last_report.elapsed() >= Duration::from_secs(1) {
                    last_report = std::time::Instant::now();
                    let clients = subscribers.lock().map(|list| list.len()).unwrap_or(0);
                    let states: Vec<String> = statics
                        .iter()
                        .map(|entry| {
                            format!(
                                "{:?}={}{}",
                                entry.deck,
                                match &entry.load {
                                    dj_domain::DeckLoad::Empty => "Empty".to_string(),
                                    dj_domain::DeckLoad::Loading { .. } => "Loading".to_string(),
                                    dj_domain::DeckLoad::Ready => "Ready".to_string(),
                                    dj_domain::DeckLoad::Failed { message } => {
                                        format!("Failed({message})")
                                    }
                                },
                                entry
                                    .path
                                    .as_ref()
                                    .map(|path| format!(" {path}"))
                                    .unwrap_or_default()
                            )
                        })
                        .collect();
                    dj_engine::log::debug(format!(
                        "state: rev {revision}, ticks {ticks}, snapshots {}, clients {clients}, decks [{}]",
                        published.load(Ordering::Relaxed),
                        states.join(", ")
                    ));
                }
                ticks += 1;
                if stop.load(Ordering::Relaxed) {
                    // The way out: close what is still open and hand it over before leaving, or the play
                    // the DJ is listening to right now is the one nobody records.
                    if let Ok(mut held) = journal.lock() {
                        for record in held.close_all() {
                            let _ = play_records.send(dj_engine::plays::record_of(&record));
                        }
                    }
                    break;
                }
                // A load changes what the deck is; only this thread reads the description, so the
                // audio path never sees a lock.
                while let Ok(update) = deck_updates_rx.try_recv() {
                    match update {
                        Published::Deck(update) => {
                            let deck = update.deck;
                            let static_info = update.static_info;
                            let grid = static_info.grid.clone();
                            let rate = static_info.source_rate;
                            // A track that arrives already locked must refuse an edit at once, not after the
                            // DJ touches the button: the deck is the one that knows what the file said. That
                            // knowledge is as old as the load, though, and a load already in flight lands
                            // after the press — the rule that keeps the two apart, with its reasoning and its
                            // case, is `dj_engine::apply_deck_publication`.
                            let lock = match statics.iter_mut().find(|entry| entry.deck == deck) {
                                Some(slot) => dj_engine::apply_deck_publication(slot, static_info),
                                None => static_info.analysis_lock,
                            };
                            if let Ok(mut held) = grids.lock()
                                && let Some(slot) = held.get_mut(deck.index())
                            {
                                *slot = grid;
                            }
                            if let Ok(mut held) = rates.lock()
                                && let Some(slot) = held.get_mut(deck.index())
                            {
                                *slot = rate;
                            }
                            if let Ok(mut held) = locks.lock()
                                && let Some(slot) = held.get_mut(deck.index())
                            {
                                *slot = lock;
                            }
                        }
                        Published::AnalysisLock { deck, enabled } => {
                            if let Some(slot) = statics.iter_mut().find(|entry| entry.deck == deck)
                            {
                                slot.analysis_lock = enabled;
                            }
                        }
                        Published::Grid { deck, grid } => {
                            if let Ok(mut held) = grids.lock()
                                && let Some(slot) = held.get_mut(deck.index())
                            {
                                *slot = Some(*grid.clone());
                            }
                            if let Some(slot) = statics.iter_mut().find(|entry| entry.deck == deck)
                            {
                                slot.grid = Some(*grid.clone());
                                if let Some(track) = slot.track.as_mut() {
                                    track.bpm = Some(grid.dominant_bpm(track.duration_frames));
                                    track.first_beat_frame = Some(grid.first_beat_frame());
                                    track.grid = Some(*grid);
                                }
                            }
                        }
                        Published::Analyzing { deck, analyzing } => {
                            if let Some(slot) = statics.iter_mut().find(|entry| entry.deck == deck)
                            {
                                slot.analyzing = analyzing;
                            }
                        }
                    }
                }
                // The tempo base of every deck, refreshed from what the decks say rather than from
                // load events: a client that reconnects to an engine whose decks are already loaded
                // sends no load, and an editor with no rate refuses every shift — the buttons look dead.
                if let Ok(mut held) = rates.lock() {
                    for entry in &statics {
                        if let Some(slot) = held.get_mut(entry.deck.index()) {
                            *slot = entry.source_rate;
                        }
                    }
                }
                if let Ok(mut held) = paths.lock() {
                    for entry in &statics {
                        if let Some(slot) = held.get_mut(entry.deck.index()) {
                            *slot = entry.path.clone();
                        }
                    }
                }
                revision += 1;
                published.fetch_add(1, Ordering::Relaxed);
                let mut snapshot = cells.read(&statics, rate, epoch, revision);
                snapshot.recording =
                    dj_engine::recorder()
                        .filter(|it| it.is_recording())
                        .map(|it| dj_domain::RecordingState {
                            frames: it.frames(),
                            overruns: it.overruns(),
                            sample_rate: rate,
                            bit_depth: dj_engine::recorder()
                                .map_or(record_bits, |recorder| recorder.bit_depth()),
                        });
                for deck in &snapshot.decks {
                    if let Some(flag) = playing.get(deck.deck.index()) {
                        flag.store(deck.playing, Ordering::Relaxed);
                    }
                    // The graph has been seen with this deck standing still: the stop has landed, and a
                    // load is judged on the plain flag again.
                    if !deck.playing
                        && let Some(flag) = stopping.get(deck.deck.index())
                    {
                        flag.store(false, Ordering::Relaxed);
                    }
                }
                // The journal follows every deck at the state rate: what a deck is doing now decides
                // what the interval that just ended was worth (DJP-MEDIA-004).
                if let Ok(mut held) = journal.lock() {
                    for deck in &snapshot.decks {
                        let path = paths
                            .lock()
                            .ok()
                            .and_then(|slots| slots.get(deck.deck.index()).cloned())
                            .flatten();
                        held.observe(
                            deck.deck.index(),
                            deck.playing,
                            path.as_deref(),
                            snapshot.audio_clock_samples,
                            snapshot.sample_rate,
                            &print_of,
                        );
                    }
                    for record in held.take_finished() {
                        let _ = play_records.send(dj_engine::plays::record_of(&record));
                    }
                    snapshot.plays = held.recent();
                }
                snapshot.recent_window_ms = live.recent_window_ms();
                snapshot.frame_hz = frame_hz;
                let message = ServerMessage::Snapshot(Box::new(snapshot));

                if let Ok(mut list) = subscribers.lock() {
                    list.retain(|subscriber| match subscriber.send(message.clone()) {
                        Ok(()) => true,
                        Err(_) => {
                            // The channel is closed: this client's writer has stopped, and the reason is in the line
                            // the writer itself printed.
                            dj_engine::log::info(
                                "a client stopped listening; it is dropped from the stream",
                            );
                            false
                        }
                    });
                }
            }
        });
    }

    // Files the collection asks to measure: a full decode each, so a worker of their own, never a
    // client thread and never the audio callback.
    let (file_requests, file_requests_rx) = std::sync::mpsc::channel::<AnalysisBatch>();
    let analysis_cancel = Arc::new(AtomicBool::new(false));
    let analysis_running = Arc::new(AtomicBool::new(false));
    let (auto_cue_requests, auto_cue_requests_rx) = std::sync::mpsc::channel::<Vec<String>>();
    {
        let store = store.clone();
        let cells = Arc::clone(&cells);
        let cancel = Arc::clone(&analysis_cancel);
        let running = Arc::clone(&analysis_running);
        std::thread::spawn(move || {
            while let Ok(job) = file_requests_rx.recv() {
                running.store(true, Ordering::Relaxed);
                cancel.store(false, Ordering::Relaxed);
                // A panic inside a batch used to kill this worker for good: `running` stayed true, the window stood
                // still and every later press queued behind a thread that no longer existed. The batch is healed
                // here, and the journal says what happened.
                let healed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if job.create_stems {
                        dj_engine::run_stem_creation(
                            job.paths,
                            Arc::clone(&cells),
                            Arc::clone(&cancel),
                            Arc::clone(&running),
                        );
                    } else {
                        let target = dj_engine::AnalysisTarget {
                            store: store.clone(),
                            volume: volume().to_string(),
                            root: root().to_path_buf(),
                        };
                        if job.detailed {
                            dj_engine::run_detailed(
                                job.paths,
                                Arc::clone(&cells),
                                target,
                                Arc::clone(&cancel),
                                Arc::clone(&running),
                            );
                        } else {
                            dj_engine::run_analysis(
                                job.paths,
                                Arc::clone(&cells),
                                target,
                                Arc::clone(&cancel),
                                Arc::clone(&running),
                                job.parallel,
                            );
                        }
                    }
                }));
                if healed.is_err() {
                    dj_engine::log::error(
                        "the file operation panicked; the worker stays up and the next press is heard",
                    );
                    // The state must not stay `running` after a fault: the window would never close.
                    if let Some(mut state) = cells.analysis() {
                        state.running = false;
                        state.current = None;
                        cells.set_analysis(Some(state));
                    }
                    running.store(false, Ordering::Relaxed);
                }
            }
        });
    }

    // Cue generation reads only stored metadata and writes through the metadata store; it never runs on a client
    // connection or on the audio callback.
    {
        let store = store.clone();
        let graph_loads = graph_loads.clone();
        std::thread::spawn(move || {
            while let Ok(paths) = auto_cue_requests_rx.recv() {
                let mut added = 0_usize;
                let mut skipped = 0_usize;
                for path in paths {
                    match dj_engine::meta::write_auto_cues(
                        &store,
                        volume(),
                        root(),
                        std::path::Path::new(&path),
                    ) {
                        Ok(dj_engine::meta::AutoCueOutcome::Added(cues)) => {
                            added += cues.len();
                            if let Err(error) = graph_loads.send(dj_engine::GraphLoad::AutoCues {
                                path: std::path::PathBuf::from(&path),
                                cues,
                            }) {
                                dj_engine::log::error(format!(
                                    "Auto cues could not reach loaded decks: {error}"
                                ));
                            }
                        }
                        Ok(_) => skipped += 1,
                        Err(error) => dj_engine::log::error(format!("Auto cues failed: {error}")),
                    }
                }
                dj_engine::log::info(format!(
                    "Auto cues finished: {added} added, {skipped} skipped"
                ));
            }
        });
    }

    // The playlist player's slot: the callback reads it every block, the player's own thread keeps the queue.
    let automix_slot = Arc::new(dj_engine::automix::Slot::new());

    // The scripts the engine holds: the command thread adds and removes them, the scheduler thread fires them,
    // and the publisher hands the rendered states to every snapshot.
    let script_registry = Arc::new(Mutex::new(dj_engine::ScriptRegistry::default()));

    // The persisted scripts, read back at startup. A restart is not a reason to forget a trigger
    // table; the scripts come back as Loaded — the owner or the client starts them — and a file
    // that cannot be used is skipped with a warning, never deleted.
    {
        let mut registry = script_registry
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut loaded = 0usize;
        for outcome in dj_engine::scripts_store::restore() {
            match outcome {
                dj_engine::scripts_store::RestoreOutcome::Loaded { script, .. } => {
                    if loaded >= dj_automation::MAX_SCRIPTS {
                        dj_engine::log::warn(format!(
                            "script {} skipped: the engine holds {} scripts",
                            script.id,
                            dj_automation::MAX_SCRIPTS
                        ));
                        continue;
                    }
                    registry.load(script);
                    loaded += 1;
                }
                dj_engine::scripts_store::RestoreOutcome::Skipped { id, reason } => {
                    dj_engine::log::warn(format!("script {id} skipped during restore: {reason}"));
                }
            }
        }
        if loaded > 0 {
            dj_engine::log::info(format!("restored {loaded} script(s) from the store"));
            cells.set_scripts(registry.states());
        }
    }

    // The script scheduler: a non-RT thread that wakes, resolves each running script's next event
    // against the deck the script anchors on, and fires it through the ordinary submission path — the
    // same one a pad's press takes. The audio callback never sees a script: it only applies the command
    // that comes out, clamped to the current clock, exactly as it does for a press.
    {
        let (script_commands, script_command_rx) =
            std::sync::mpsc::channel::<dj_domain::ScheduledCommand>();
        let script_socket = server.path().to_path_buf();
        let script_stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            script_command_pump(script_socket, script_command_rx, script_stop);
        });
        let script_cells = Arc::clone(&cells);
        let script_grids = Arc::clone(&grids);
        let script_rates = Arc::clone(&rates);
        let script_registry = Arc::clone(&script_registry);
        let stop = Arc::clone(&stop);
        let rate = rate;
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let report = dj_engine::scheduler_wake(
                    &script_registry,
                    &script_cells,
                    &script_grids,
                    &script_rates,
                    &script_commands,
                    rate,
                );
                // Sleep until the earliest deadline, or a short beat when everything is already due.
                let wait = match report.wake {
                    Some(wake) => {
                        let now = std::time::Instant::now();
                        if wake > now {
                            wake - now
                        } else {
                            std::time::Duration::from_millis(2)
                        }
                    }
                    None => std::time::Duration::from_millis(2),
                };
                std::thread::sleep(wait);
            }
        });
    }

    // Client threads: they never touch a deck, only the channel.
    {
        let subscribers = Arc::clone(&subscribers);
        let cells = Arc::clone(&cells);
        let work = Workers {
            cells: Arc::clone(&cells),
            store: store.clone(),
            files: file_requests.clone(),
            auto_cues: auto_cue_requests.clone(),
            analysis_cancel: Arc::clone(&analysis_cancel),
            analysis_running: Arc::clone(&analysis_running),
            loads: load_requests.clone(),
            analyses: analysis_requests.clone(),
            grids: grid_edits.clone(),
            locks: Arc::clone(&locks),
            paths: Arc::clone(&paths),
            published: deck_updates.clone(),
            preview: preview_requests.clone(),
            automix: Arc::clone(&automix_slot),
            scripts: Arc::clone(&script_registry),
            rate,
        };
        let stop_handle = Arc::clone(&stop);
        let accept_seen = Arc::clone(&seen_client);
        std::thread::spawn(move || {
            // The build, not just the version: two installs of one version look the same in a log, and «is this
            // the file I just installed?» is the first question when a fix seems not to have arrived.
            let exe = std::env::current_exe().unwrap_or_default();
            let built = std::fs::metadata(&exe)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_millis().to_string())
                .unwrap_or_else(|| "unknown".to_string());
            dj_engine::log::info(format!(
                "engine {} from {} (file time {}) listening on {}",
                env!("CARGO_PKG_VERSION"),
                exe.display(),
                built,
                server.path().display()
            ));
            // Accept forever: a refused connection must not take the engine down with it.
            let mut accepted = 0;
            loop {
                let mut connection = match server.accept() {
                    Ok(connection) => connection,
                    Err(err) => {
                        dj_engine::log::info(format!("accept failed: {err}"));
                        continue;
                    }
                };
                accepted += 1;
                // Who connected, in the order they came: a shell that never appears here never reached the
                // engine, and that is the first thing to know when a window looks empty.
                dj_engine::log::info(format!("client #{accepted} connected"));
                if let Err(err) = BridgeServer::handshake(&mut connection, epoch, dj_engine::BUILD)
                {
                    dj_engine::log::info(format!("client #{accepted}: handshake refused: {err}"));
                    continue;
                }
                dj_engine::log::info(format!("client #{accepted}: handshake done"));
                accept_seen.store(true, Ordering::Relaxed);
                let (outgoing, receiver) = std::sync::mpsc::channel::<ServerMessage>();
                // Greet with the counters as they are now; the publisher fills the rest within one
                // tick, so the client is never left without a snapshot.
                let _ = cells;
                let outgoing_clone = outgoing.clone();
                if let Ok(mut list) = subscribers.lock() {
                    list.push(outgoing);
                }
                let submissions = submissions.clone();
                let alerts = outgoing_clone;
                let work = work.clone();
                let stop = Arc::clone(&stop_handle);
                let flags = DeckFlags {
                    playing: Arc::clone(&playing),
                    stopping: Arc::clone(&stopping),
                };
                std::thread::spawn(move || {
                    serve_client(connection, receiver, alerts, submissions, work, stop, flags)
                });
            }
        });
    }

    // The engine leaves a grace period after its last client: closing the shell closes the application, and a
    // shell started again inside the window finds a warm engine. `HAULER_IDLE_EXIT_MS=0` switches it off, which
    // is what a check that shares one engine across runs needs.
    {
        let grace_ms: u64 = std::env::var("HAULER_IDLE_EXIT_MS")
            .ok()
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(10_000);
        if grace_ms > 0 {
            let grace = Duration::from_millis(grace_ms);
            let idle_stop = Arc::clone(&stop);
            let idle_subs = Arc::clone(&subscribers);
            let idle_seen = Arc::clone(&seen_client);
            dj_engine::log::info(format!(
                "idle exit: the engine leaves {} ms after its last client",
                grace_ms
            ));
            std::thread::spawn(move || {
                let mut idle_since: Option<std::time::Instant> = None;
                loop {
                    std::thread::sleep(Duration::from_millis(500));
                    if idle_stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let connected = idle_subs.lock().map(|list| list.len()).unwrap_or(0);
                    if connected > 0 || !idle_seen.load(Ordering::Relaxed) {
                        idle_since = None;
                        continue;
                    }
                    let since = *idle_since.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed() >= grace {
                        dj_engine::log::info(format!(
                            "no client for {} ms: the engine leaves",
                            grace.as_millis()
                        ));
                        idle_stop.store(true, Ordering::Relaxed);
                        return;
                    }
                }
            });
        }
    }

    // MCP server (ADR-0017): the AI-facing surface. Off by default; when on, the server connects to
    // this engine as an ordinary client and serves the whole state read-only. A failure here never
    // takes the engine down — the DJ's sound is not optional.
    let _mcp_handle: Option<dj_mcp::McpHandle>;
    if !matches!(defaults.mcp.mode, dj_config::McpMode::Off) {
        let mcp = defaults.mcp.clone();
        // A start with require_token and no token in the file gets a fresh one, saved to the file, so the
        // client can authenticate after a restart (ADR-0017). The token is never logged or echoed.
        let mcp = ensure_mcp_token(mcp, settings_used.as_deref());
        let settings = defaults.clone();
        let socket = socket.to_path_buf();
        match dj_mcp::BridgeEngine::start(&socket, settings) {
            Ok(engine) => {
                let engine = std::sync::Arc::new(engine);
                match dj_mcp::McpServer::start(
                    &mcp,
                    engine,
                    dj_engine::BUILD,
                    std::sync::Arc::new(|message| dj_engine::log::warn(message)),
                ) {
                    Ok(handle) => {
                        dj_engine::log::info(format!(
                            "MCP server on {}://{}",
                            handle.scheme(),
                            handle.bound()
                        ));
                        _mcp_handle = Some(handle);
                    }
                    Err(error) => {
                        dj_engine::log::error(format!("MCP server: {error}"));
                        _mcp_handle = None;
                    }
                }
            }
            Err(error) => {
                dj_engine::log::error(format!("MCP server: {error}"));
                _mcp_handle = None;
            }
        }
    }

    // Re-measuring a tempo is another full decode, so it gets a thread of its own: the DJ asks for it
    // by hand, and the answer replaces the grid the deck and the file carry (B02).
    {
        let prepared = graph_loads.clone();
        let published_to = deck_updates.clone();
        let store = store.clone();
        std::thread::spawn(move || {
            while let Ok(request) = analysis_requests_rx.recv() {
                let deck = request.deck;
                // The screen says what is happening while it happens: a decode of a five-minute track
                // is long enough that a silent button reads as a button that did nothing.
                let started = std::time::Instant::now();
                let _ = published_to.send(Published::Analyzing {
                    deck,
                    analyzing: true,
                });
                let _ = prepared.send(GraphLoad::SetAnalyzing {
                    deck,
                    analyzing: true,
                });
                let path = std::path::PathBuf::from(&request.path);
                match dj_engine::beatmodel::analyse(&path) {
                    Some(found) => {
                        // An explicit request outranks what the file remembers: that is the whole
                        // point of the button — the stored grid was wrong.
                        let segments: Vec<dj_domain::BeatSegment> = found
                            .segments
                            .iter()
                            .map(|segment| dj_domain::BeatSegment {
                                frame: segment.first_beat_frame,
                                beat: segment.beat,
                                bpm: segment.bpm,
                            })
                            .collect();
                        let Some(grid) = dj_domain::BeatGrid::from_segments(segments)
                            .map(|grid| grid.with_beats_per_bar(found.metre))
                        else {
                            eprintln!("dj-engine: the measurement is not a grid");
                            continue;
                        };
                        if let Err(message) = dj_engine::meta::write_beatgrid(
                            &store,
                            volume(),
                            root(),
                            &path,
                            &grid,
                            true,
                        ) {
                            eprintln!("dj-engine: {message}");
                        }
                        // The publisher carries the wire: the deck's own numbers are for the graph,
                        // the description is what a client reads, and both have to change together.
                        let _ = published_to.send(Published::Grid {
                            deck,
                            grid: Box::new(grid.clone()),
                        });
                        let _ = prepared.send(GraphLoad::SetGrid {
                            deck,
                            grid: Box::new(grid),
                        });
                    }
                    None => eprintln!(
                        "dj-engine: no tempo found in {} — the grid is unchanged",
                        request.path
                    ),
                }
                // The answer is published at once, the badge lingers: a state that lasts a couple of
                // frames is not information, it is a flicker. The measurement is over either way.
                let shown = std::time::Duration::from_millis(400);
                if let Some(left) = shown.checked_sub(started.elapsed()) {
                    std::thread::sleep(left);
                }
                let _ = published_to.send(Published::Analyzing {
                    deck,
                    analyzing: false,
                });
                let _ = prepared.send(GraphLoad::SetAnalyzing {
                    deck,
                    analyzing: false,
                });
            }
        });
    }

    // Grid edits: no decode, but they write the file and must land at a block boundary in the deck, so
    // they get the same treatment as a measurement — a worker, not the callback, not the client thread.
    {
        let prepared = graph_loads.clone();
        let published_to = deck_updates.clone();
        let store = store.clone();
        let grids = Arc::clone(&grids);
        let rates = Arc::clone(&rates);
        let paths = Arc::clone(&paths);
        std::thread::spawn(move || {
            while let Ok(request) = grid_edits_rx.recv() {
                let deck = request.deck;
                let current = grids
                    .lock()
                    .ok()
                    .and_then(|held| held.get(deck.index()).cloned().flatten());
                // No grid is a state a track is in, not a reason to ignore the DJ: the edit that places
                // a beat or names a tempo makes the grid it needs (B02). A track nobody has measured
                // would otherwise have no way to a grid at all.
                let rate = rates
                    .lock()
                    .ok()
                    .and_then(|held| held.get(deck.index()).copied())
                    .unwrap_or(0);
                let Some(edited) = dj_engine::edit_grid(current.as_ref(), &request.edit, rate)
                else {
                    eprintln!("dj-engine: the edit does not make a grid; nothing changed");
                    continue;
                };
                // The grid in the map is published a snapshot late, and two edits arriving together —
                // a tapped tempo and the shift that puts it on the taps — would otherwise compose from
                // the same stale copy and the last one would win. The worker owns the grid it edits.
                if let Ok(mut held) = grids.lock()
                    && let Some(slot) = held.get_mut(deck.index())
                {
                    *slot = Some(edited.clone());
                }
                // The deck's own file first: a client that reconnected knows no path at all, and an
                // edit that named the wrong file would write the grid beside the wrong track.
                let path = std::path::PathBuf::from(
                    paths
                        .lock()
                        .ok()
                        .and_then(|held| held.get(deck.index()).cloned().flatten())
                        .unwrap_or_else(|| request.path.clone()),
                );
                if let Err(message) =
                    dj_engine::meta::write_beatgrid(&store, volume(), root(), &path, &edited, true)
                {
                    eprintln!("dj-engine: {message}");
                }
                let _ = published_to.send(Published::Grid {
                    deck,
                    grid: Box::new(edited.clone()),
                });
                // The lock is the DJ's switch and nothing else. A grid that is already saved is what
                // beats the next automatic pass, and it says so by existing; pinning the track here would
                // grey the Measure button the moment a DJ used it once.
                let _ = prepared.send(GraphLoad::SetGrid {
                    deck,
                    grid: Box::new(edited),
                });
            }
        });
    }

    // The preview player: one thread of its own, like the loader. Opening a file is a decode window and a
    // probe of the container, and the command thread answers every key of the desk.
    {
        let preview_shared = Arc::clone(&preview_shared);
        let preview_loads = graph_loads.clone();
        std::thread::spawn(move || {
            while let Ok(action) = preview_rx.recv() {
                match action {
                    dj_domain::PreviewAction::Stop => {
                        let _ = preview_loads.send(GraphLoad::PreviewStop);
                    }
                    dj_domain::PreviewAction::Seek { position_frames } => {
                        let _ = preview_loads.send(GraphLoad::PreviewSeek(position_frames));
                    }
                    dj_domain::PreviewAction::Gain { gain_db } => {
                        preview_shared.set_gain_db(gain_db);
                    }
                    // Resolved before it reaches this queue: a button's press becomes a file in the
                    // command arm, where the browser is.
                    dj_domain::PreviewAction::StartCursor => {}
                    // The bar's play button: the same file, from the frame the DJ stopped at. A player that
                    // forgets its place is a player nobody presses twice.
                    dj_domain::PreviewAction::Play => {
                        if let Some(state) = preview_shared.state()
                            && !state.playing
                            && !state.path.is_empty()
                            && !preview_shared.is_playing()
                        {
                            let file = std::path::PathBuf::from(&state.path);
                            if let Ok(track) = dj_engine::open_preview(&file, rate) {
                                let title = file
                                    .file_stem()
                                    .and_then(|stem| stem.to_str())
                                    .unwrap_or("preview")
                                    .to_owned();
                                let at = state.position_frames.min(track.duration_frames);
                                preview_shared.start(
                                    state.path.clone(),
                                    title,
                                    track.duration_frames,
                                    preview_in_monitor,
                                );
                                preview_shared.set_position(at);
                                let _ = preview_loads.send(GraphLoad::Preview(Box::new(track)));
                                let _ = preview_loads.send(GraphLoad::PreviewSeek(at));
                                dj_engine::log::info(format!(
                                    "preview: {} again at {at}",
                                    state.path
                                ));
                            }
                        }
                    }
                    dj_domain::PreviewAction::Start { path } => {
                        let file = std::path::PathBuf::from(&path);
                        match dj_engine::open_preview(&file, rate) {
                            Ok(track) => {
                                let title = file
                                    .file_stem()
                                    .and_then(|stem| stem.to_str())
                                    .unwrap_or("preview")
                                    .to_owned();
                                dj_engine::log::info(format!(
                                    "preview: {path} ({} frames)",
                                    track.duration_frames
                                ));
                                // The name goes up before the audio starts, so the bar is drawn with the
                                // track it belongs to.
                                preview_shared.start(
                                    path,
                                    title,
                                    track.duration_frames,
                                    preview_in_monitor,
                                );
                                let _ = preview_loads.send(GraphLoad::Preview(Box::new(track)));
                            }
                            Err(message) => {
                                dj_engine::log::info(format!("preview refused {path}: {message}"));
                                preview_shared.stop();
                            }
                        }
                    }
                }
            }
        });
    }

    // The loader: one thread, because a load is a second of work that must not touch the callback.
    let waveform_cache = dj_analysis::WaveformCache::new(peaks_directory());
    // The track cache builds in its own thread.
    //
    // A decode into memory is a whole second pass over the file. Left in the loader, it would make the
    // next load wait for it — a DJ loading two decks would watch the second one sit a file behind. Here
    // the deck starts on the stream and the entry arrives when it arrives.
    let (cache_requests, cache_work) = std::sync::mpsc::channel::<(std::path::PathBuf, DeckId)>();
    {
        let prepared = graph_loads.clone();
        std::thread::spawn(move || {
            // The budget is the owner's setting (`pcm_cache.whole_track_gb`): a gigabyte holds four
            // ten-minute tracks at 48 kHz, and a larger number only waits to be evicted.
            //
            // f32 and not i16: a cached track must play the same samples the stream played. Memory and
            // not disk: the point is a read path that cannot be late.
            let mut cache = if cache_mb == 0 {
                None
            } else {
                match dj_codec::PcmCache::new(
                    std::env::temp_dir().join("hauler-dj-pcm"),
                    dj_codec::CacheConfig {
                        enabled: true,
                        lossless: cache_lossless,
                        storage: dj_codec::CacheStorage::Memory,
                        max_bytes: cache_mb.saturating_mul(1024 * 1024),
                        sample_format: dj_codec::PcmSampleFormat::F32,
                    },
                ) {
                    Ok(cache) => Some(cache),
                    Err(error) => {
                        eprintln!("dj-engine: no track cache: {error}");
                        None
                    }
                }
            };
            match cache.as_ref() {
                Some(_) => eprintln!(
                    "dj-engine: track cache {cache_mb} MB in memory, lossless {}",
                    if cache_lossless { "on" } else { "off" }
                ),
                None => eprintln!("dj-engine: track cache off"),
            }
            while let Ok((path, deck)) = cache_work.recv() {
                let Some(store) = cache.as_mut() else {
                    continue;
                };
                if let Some((source, _key)) = dj_engine::cached_source(&path, store) {
                    let _ = prepared.send(GraphLoad::CacheReady { deck, path, source });
                }
            }
        });
    }
    {
        let prepared = graph_loads.clone();
        let updates = deck_updates.clone();
        let load_cells = Arc::clone(&cells);
        let live = Arc::clone(&live);
        std::thread::spawn(move || {
            while let Ok(request) = load_requests_rx.recv() {
                dj_engine::log::info(format!(
                    "load arrived for {:?}: {}",
                    request.deck, request.path
                ));
                let _ = updates.send(Published::Deck(Box::new(DeckUpdate {
                    deck: request.deck,
                    static_info: DeckStatic {
                        deck: request.deck,
                        load: dj_domain::DeckLoad::Loading { progress: 0.0 },
                        track: None,
                        total_frames: None,
                        waveform: None,
                        auto_gain: 1.0,
                        auto_gain_db: None,
                        auto_gain_correction_db: None,
                        analyzing: false,
                        analysis_lock: false,
                        grid: None,
                        source_rate: 0,
                        path: Some(request.path.clone()),
                    },
                })));
                let path = std::path::PathBuf::from(&request.path);
                // Stream first, cache behind: a ten-minute file is two decodes, and the deck should
                // not wait for the second one to start playing. The entry is handed over at a block
                // boundary once it exists (GraphLoad::CacheReady).
                // What the file already says about its key saves a whole decode below: a track with a
                // stored key is not measured again.
                // One read of the record answers three of the four decodes a load would otherwise pay for: the
                // key, the loudness correction and the grid.
                let record = store
                    .load(volume(), root(), &path)
                    .ok()
                    .map(|loaded| loaded.meta);
                let known = dj_engine::KnownMeta {
                    key: record.as_ref().and_then(|meta| meta.key.clone()),
                    auto_gain_db: record
                        .as_ref()
                        .and_then(|meta| meta.auto_gain_db)
                        .map(|db| db as f32),
                    grid: record.as_ref().is_some_and(|meta| meta.beatgrid.is_some()),
                };
                // A load measures nothing the record does not already hold: three full decodes of the file before the
                // deck can play is the wait the owner called critical on the first beat of a set. What the record
                // knows arrives with it; the rest is measured by the import or by Analyze, and the next load finds it.
                match prepare_track_with_key(
                    &path,
                    rate,
                    2.0,
                    live.auto_gain_share(),
                    None,
                    &known,
                    false,
                )
                .map(|mut prepared| {
                    if let Some(problem) =
                        dj_engine::meta::restore(&mut prepared, &store, volume(), root())
                    {
                        eprintln!("dj-engine: {problem}");
                    }
                    prepared
                }) {
                    Ok(mut prepared_track) => {
                        // What this load measured, kept for the next one. It is written below, after the
                        // deck already holds the track: the record and the library index are files like
                        // any other, and a disk busy with another job must not hold a load at
                        // "loading" while the track itself is ready underneath.
                        let taught_grid = prepared_track.grid.clone();
                        let taught_key = prepared_track
                            .track
                            .as_ref()
                            .and_then(|track| track.key.clone());
                        let taught_correction = prepared_track.auto_gain_correction_db;
                        dj_engine::log::info(format!(
                            "load prepared {}: {} frames at {} Hz",
                            request.path,
                            prepared_track.static_info.total_frames.unwrap_or(0),
                            prepared_track.static_info.source_rate
                        ));
                        prepared_track.deck = request.deck;
                        prepared_track.static_info.deck = request.deck;
                        // Second decode of the file, off the audio path: this is why a load is a
                        // worker job and not something the callback can do.
                        match dj_engine::prepare_waveform(&path, &waveform_cache) {
                            Ok(waveform) => prepared_track.static_info.waveform = Some(waveform),
                            Err(message) => {
                                eprintln!("dj-engine: no waveform for {}: {message}", request.path)
                            }
                        }
                        // The attach goes first: whoever hears "Ready" may act on it at once, and
                        // a cue sent before the deck holds the track would belong to nothing.
                        let static_info = prepared_track.static_info.clone();
                        dj_engine::log::info(format!(
                            "load attaching {} to {:?}",
                            request.path, request.deck
                        ));
                        let _ = prepared.send(GraphLoad::Attach(Box::new(prepared_track)));
                        // Now the same file again, into memory. The deck is already playing from the
                        // stream, so this second decode costs the loader thread and nobody's ears.
                        // Ask for the entry; the cache thread answers with CacheReady when it has one.
                        let _ = cache_requests.send((path.clone(), request.deck));
                        // The word "ready" goes out with a number: until the graph has applied as many attaches
                        // as there were publications, the snapshot keeps saying `Loading`.
                        load_cells.note_publication(request.deck);
                        let _ = updates.send(Published::Deck(Box::new(DeckUpdate {
                            deck: request.deck,
                            static_info: static_info.clone(),
                        })));
                        // Now the writing. The grid is worth keeping: measuring it is a decode of the
                        // whole file, and the next load should not pay for it again. A stored grid is
                        // left alone by the write.
                        if let Some(grid) = taught_grid.as_ref() {
                            match dj_engine::meta::write_beatgrid(
                                &store,
                                volume(),
                                root(),
                                &path,
                                grid,
                                false,
                            ) {
                                Ok(true) | Ok(false) => {}
                                Err(message) => eprintln!("dj-engine: {message}"),
                            }
                        }
                        // Names for a collection list: the tags are read here anyway, and an import from
                        // before they travelled in the record has none of them. The same read gives the
                        // genres, and they go into the index the browser reads.
                        let mut index = dj_library::Index::open_default().ok();
                        dj_engine::meta::write_names(
                            &store,
                            volume(),
                            root(),
                            &path,
                            false,
                            index.as_mut(),
                        );
                        // The correction, for the same reason as the key: measuring it is a full decode
                        // of the file, and a track loaded twice should pay for it once.
                        if let Some(correction) = taught_correction
                            && let Err(message) = dj_engine::meta::write_auto_gain(
                                &store,
                                volume(),
                                root(),
                                &path,
                                correction,
                                false,
                            )
                        {
                            eprintln!("dj-engine: {message}");
                        }
                        // The key is worth keeping for the same reason: a key already in the file is
                        // left alone by the write.
                        if let Some(key) = taught_key
                            && let Err(message) = dj_engine::meta::write_key(
                                &store,
                                volume(),
                                root(),
                                &path,
                                &dj_engine::meta::KeyReading {
                                    key,
                                    confidence: None,
                                    model: "manual".to_string(),
                                },
                                false,
                            )
                        {
                            eprintln!("dj-engine: {message}");
                        }
                    }
                    Err(message) => {
                        // The same line the console gets, and it is the one that explains a deck standing
                        // still: a path the engine could not open says why.
                        dj_engine::log::info(format!("cannot load {}: {message}", request.path));
                        let _ = updates.send(Published::Deck(Box::new(DeckUpdate {
                            deck: request.deck,
                            static_info: DeckStatic {
                                deck: request.deck,
                                load: dj_domain::DeckLoad::Failed { message },
                                track: None,
                                total_frames: None,
                                waveform: None,
                                auto_gain: 1.0,
                                auto_gain_db: None,
                                auto_gain_correction_db: None,
                                analyzing: false,
                                analysis_lock: false,
                                grid: None,
                                source_rate: 0,
                                path: None,
                            },
                        })));
                    }
                }
            }
        });
    }

    // Reversed windows for streamed tracks: the deck asks from the audio callback, this thread does the
    // decoding and the reading, and the answer arrives at a block boundary like any other load.
    let (reverse_requests, reverse_work) = std::sync::mpsc::channel::<dj_engine::ReverseRequest>();
    {
        let prepared = graph_loads.clone();
        std::thread::spawn(move || {
            let mut decoder: Option<(std::path::PathBuf, dj_codec::StreamDecoder)> = None;
            // One reader per lane, keyed by the files summed into it: a lane whose sidecar set
            // changed is a lane whose window is stale.
            let mut stem_lanes: [Option<(Vec<std::path::PathBuf>, dj_engine::stems::LaneReader)>;
                4] = std::array::from_fn(|_| None);
            while let Ok(request) = reverse_work.recv() {
                let fresh = !matches!(decoder.as_ref(), Some((path, _)) if path == &request.path);
                if fresh {
                    match dj_codec::StreamDecoder::open(&request.path) {
                        Ok(open) => decoder = Some((request.path.clone(), open)),
                        Err(error) => {
                            eprintln!("dj-engine: reversed window: {error}");
                            decoder = None;
                            continue;
                        }
                    }
                }
                let Some((_, open)) = decoder.as_mut() else {
                    continue;
                };
                if let Err(error) = open.seek(request.start) {
                    eprintln!("dj-engine: reversed window seek: {error}");
                    continue;
                }
                let frames = usize::try_from(request.frames).unwrap_or(0);
                let mut material = vec![0.0f32; frames * 2];
                let mut read = 0usize;
                while read < frames {
                    match open.read_frames(&mut material[read * 2..]) {
                        Ok(0) => break,
                        Ok(got) => read += got,
                        Err(_) => break,
                    }
                }
                if read == 0 {
                    continue;
                }
                material.truncate(read * 2);
                let mut stems: [Option<Vec<f32>>; 4] = std::array::from_fn(|_| None);
                for (index, lanes) in request.stem_paths.iter().enumerate() {
                    let Some(first) = lanes.first() else {
                        continue;
                    };
                    let current =
                        matches!(stem_lanes[index].as_ref(), Some((cached, _)) if cached == lanes);
                    if !current {
                        let config = dj_codec::PrefetchConfig {
                            window_frames: frames.max(2048),
                            block_frames: 1024,
                        };
                        match dj_engine::stems::LaneReader::open(lanes, config, request.sample_rate)
                        {
                            Ok(reader) => stem_lanes[index] = Some((lanes.clone(), reader)),
                            Err(error) => {
                                eprintln!(
                                    "dj-engine: reversed stem lane {}: {error}",
                                    first.display()
                                );
                                stem_lanes[index] = None;
                                continue;
                            }
                        }
                    }
                    let Some((_, reader)) = stem_lanes[index].as_mut() else {
                        continue;
                    };
                    if let Err(error) = reader.seek(request.start) {
                        eprintln!(
                            "dj-engine: reversed stem lane seek {}: {error}",
                            first.display()
                        );
                        continue;
                    }
                    let ready = reader
                        .wait_ready(read, std::time::Duration::from_secs(60))
                        .unwrap_or(0);
                    if ready < read {
                        continue;
                    }
                    let mut lane = vec![0.0f32; read * 2];
                    let mut lane_read = 0usize;
                    while lane_read < read {
                        let got = reader.read(&mut lane[lane_read * 2..]).unwrap_or(0);
                        if got == 0 {
                            break;
                        }
                        lane_read += got;
                    }
                    if lane_read == read {
                        stems[index] = Some(lane);
                    }
                }
                let _ = prepared.send(dj_engine::GraphLoad::ReverseWindow {
                    deck: request.deck,
                    path: request.path,
                    start: request.start,
                    material,
                    stems: Box::new(stems),
                    stem_paths: Box::new(request.stem_paths),
                });
            }
        });
    }

    // Loop buffers for the active loop: the worker decodes the region and its pre-roll, bakes the
    // seam once, and answers through the same load channel as every other prepared material.
    let (loop_requests, loop_work) = std::sync::mpsc::channel::<dj_engine::LoopPrepRequest>();
    {
        let prepared = graph_loads.clone();
        std::thread::spawn(move || {
            while let Ok(request) = loop_work.recv() {
                match dj_engine::prepare_loop_audio(&request) {
                    Ok(loop_audio) => {
                        let _ = prepared.send(dj_engine::GraphLoad::PreparedLoop {
                            deck: request.deck,
                            path: request.path.clone(),
                            start: request.start,
                            frames: request.frames,
                            sample_rate: request.sample_rate,
                            config: request.config,
                            material: loop_audio.material,
                            stems: Box::new(loop_audio.stems),
                            stem_paths: Box::new(request.stem_paths.clone()),
                        });
                    }
                    Err(error) => {
                        eprintln!("dj-engine: loop preparation: {error}");
                    }
                }
            }
        });
    }

    let graph = EngineGraph::new(
        decks,
        mixer,
        submissions_rx,
        Arc::clone(&cells),
        block,
        graph_loads_rx,
    )
    .with_meta_sink(meta_edits)
    .with_reverse_worker(reverse_requests)
    .with_loop_worker(loop_requests)
    .with_cache_budget(cache_mb.saturating_mul(1024 * 1024))
    .with_recorder(recorder.clone())
    .with_preview_shared(Arc::clone(&preview_shared))
    .with_automix(Arc::clone(&automix_slot))
    .with_osc(osc.clone())
    .with_midi_clock(midi_clock.clone())
    .with_link(link.clone())
    .with_live_settings(Arc::clone(&live));

    // One bag of run parameters for both paths.
    let options = RunOptions {
        block,
        rate,
        seconds,
        state_hz,
        published: Arc::clone(&published),
        realtime_priority: defaults.realtime.priority,
        require_realtime: defaults.realtime.require,
    };

    let outcome = match (device, device_channels) {
        (Some(requested), Some(channels)) => {
            let outcome = run_device(graph, &requested, channels, &options, chosen_routes, &stop);
            remove_socket(&socket);
            outcome
        }
        _ => {
            let _ = null_sink;
            run_null(graph, &options, &stop);
            // The listener lives in the accept thread, which is parked in accept() and therefore
            // never runs its own destructor; the socket has to be removed here or the next engine
            // sees a live path with nobody behind it.
            remove_socket(&socket);
            Ok(())
        }
    };
    // The publisher closes the open play when it sees the stop flag; give it a couple of ticks to hand
    // that play to the writer, whose own exit waits for its queue.
    std::thread::sleep(Duration::from_millis(200));
    outcome
}

/// Ask for SIGINT and SIGTERM to set the stop flag instead of killing the process outright.
///
/// A hard kill would skip the clean shutdown: the stream would stop mid-block and the socket would
/// be left behind for the next engine to clean up.
/// Keep one thread whose signal mask never gets blocked by PipeWire.
///
/// PipeWire's thread loop blocks signals in the thread that creates it — ours — so SIGINT stays
/// pending there for ever and Ctrl-C does nothing, handler or not. A thread created before the
/// stream starts keeps the mask it was born with, and the kernel delivers the signal there, where
/// the handler sets the stop flag.
fn keep_a_signal_receiving_thread(stop: &Arc<AtomicBool>) {
    let stop = Arc::clone(stop);
    std::thread::Builder::new()
        .name("dj-signals".to_string())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        })
        .ok();
}

fn register_signals(stop: &Arc<AtomicBool>) -> Result<(), String> {
    for signal in [signal_hook::consts::SIGINT, signal_hook::consts::SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(stop))
            .map_err(|err| format!("cannot install a signal handler: {err}"))?;
    }
    Ok(())
}

/// What a run needs beyond its graph: the block, the rate, how long to run, and how often to publish.
///
/// One struct rather than nine arguments: the two paths (device and null sink) share them, and the
/// list had already grown past what a call site can read.
struct RunOptions {
    block: usize,
    rate: u32,
    seconds: Option<f64>,
    state_hz: u32,
    published: Arc<std::sync::atomic::AtomicU64>,
    realtime_priority: u8,
    require_realtime: bool,
}

/// The sockets the settings file named: the main output's pair and the headphones' pair.
///
/// A struct rather than two options in one parameter: a pair of optional pairs reads as noise at the call site, and
/// clippy rightly calls that type complex.
#[derive(Debug, Clone)]
struct ChosenRoutes {
    master: Option<(usize, usize)>,
    cue: Option<(usize, usize)>,
    /// Which arrangement the headphones are in: the cue's channels are a consequence of it.
    mode: dj_config::HeadphoneMode,
    /// The switch the window shows as "None".
    cue_enabled: bool,
    /// The interface the headphones are on, when the mode puts them on another one.
    cue_device: Option<String>,
}

/// Closes the recording when the engine leaves its run, however it leaves it.
struct RecorderGuard;

impl Drop for RecorderGuard {
    fn drop(&mut self) {
        if let Some(recorder) = dj_engine::recorder() {
            recorder.shutdown();
        }
    }
}

/// Watch the settings file and apply the live-safe parts when it settles after an edit.
///
/// The file is read on a quiet timer, not in the callback. A short quiet period lets a preset that writes six values
/// in a row land as one change instead of six intermediate mixes.
#[allow(clippy::too_many_arguments)]
fn watch_settings(
    path: PathBuf,
    live: Arc<dj_engine::LiveSettings>,
    cells: Arc<StateCells>,
    preview: Arc<dj_engine::PreviewShared>,
    journal: Arc<Mutex<dj_engine::history::History>>,
    stop: Arc<AtomicBool>,
    osc: Option<Arc<dj_ext::Bridge>>,
    midi_clock: Option<Arc<dj_midi::ClockBridge>>,
    link: Option<Arc<dj_link::LinkBridge>>,
    mut last: dj_config::Config,
) {
    let mut applied = std::fs::read_to_string(&path).unwrap_or_default();
    let mut pending: Option<(String, Instant)> = None;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(100));
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            pending = None;
            continue;
        };
        if text == applied {
            pending = None;
            continue;
        }
        match pending.as_ref() {
            Some((candidate, since)) if *candidate == text => {
                if since.elapsed() < Duration::from_millis(150) {
                    continue;
                }
                match dj_config::Config::from_toml(&text) {
                    Ok(config) => {
                        apply_live_config(
                            &config,
                            &last,
                            &live,
                            &cells,
                            &preview,
                            &journal,
                            osc.as_ref(),
                            midi_clock.as_ref(),
                            link.as_ref(),
                        );
                        last = config;
                    }
                    Err(error) => {
                        dj_engine::log::warn(format!(
                            "settings: the file was not applied: {error}"
                        ));
                    }
                }
                applied = text;
                pending = None;
            }
            _ => pending = Some((text, Instant::now())),
        }
    }
}

/// Apply only the sections that changed, so an unrelated edit does not reset the preview volume or the recording
/// target the DJ adjusted during the run.
#[allow(clippy::too_many_arguments)]
fn apply_live_config(
    config: &dj_config::Config,
    previous: &dj_config::Config,
    live: &dj_engine::LiveSettings,
    cells: &StateCells,
    preview: &dj_engine::PreviewShared,
    journal: &Mutex<dj_engine::history::History>,
    osc: Option<&Arc<dj_ext::Bridge>>,
    midi_clock: Option<&Arc<dj_midi::ClockBridge>>,
    link: Option<&Arc<dj_link::LinkBridge>>,
) {
    if config.analysis != previous.analysis {
        live.set_auto_gain_share(config.analysis.share());
    }
    if config.library != previous.library {
        live.set_history_min_seconds(config.library.history_min_seconds);
        live.set_played_recently_hours(config.library.played_recently_hours);
        if let Ok(mut held) = journal.lock() {
            held.set_min_seconds(config.library.history_min_seconds);
        }
    }
    if config.master != previous.master {
        live.apply_master(&config.master);
    }
    if config.display != previous.display {
        cells.set_end_warning_seconds(config.display.end_warning());
    }
    if config.preview != previous.preview {
        let preview_settings = config.preview.clamped();
        preview.set_gain_db(preview_settings.gain_db as f32);
        preview.set_keep_after_stop(!preview_settings.hide_when_stopped);
    }
    if config.record != previous.record
        && let Some(recorder) = dj_engine::recorder()
    {
        let record = config.record.clamped();
        let folder = recording_folder(&record.directory);
        if let Err(error) = recorder.set_config(&folder, record.bit_depth) {
            dj_engine::log::warn(format!(
                "settings: the recording target could not be changed: {error}"
            ));
        }
    }
    if config.diagnostics != previous.diagnostics {
        dj_engine::log::apply_settings_level(config.diagnostics.level());
    }
    if config.osc != previous.osc
        && let Some(osc) = osc
    {
        osc.apply_settings(&config.osc);
    }
    if config.midi_clock != previous.midi_clock
        && let Some(midi_clock) = midi_clock
    {
        midi_clock.apply_settings(&config.midi_clock);
    }
    if config.link != previous.link
        && let Some(link) = link
    {
        link.apply_settings(&config.link);
    }
}

/// The folder a recording goes into: the settings' if it is set, the account's home folder if not.
///
/// `~` is honoured because the settings file is written by hand as often as by the window, and a path
/// that means nothing to a shell means nothing to a DJ either. The window shows the same answer for an
/// empty setting, so what the DJ reads is what the engine writes into.
fn recording_folder(configured: &str) -> std::path::PathBuf {
    let home = dj_paths::home_dir().unwrap_or_default();
    if configured.trim().is_empty() {
        return home;
    }
    match configured.trim().strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => std::path::PathBuf::from(configured.trim()),
    }
}

/// The device path: the graph lives inside the callback, which is the only place it may run.
fn run_device(
    graph: EngineGraph,
    requested: &str,
    channels: usize,
    options: &RunOptions,
    pairs: ChosenRoutes,
    stop: &Arc<AtomicBool>,
) -> Result<(), String> {
    let RunOptions {
        block,
        rate,
        seconds,
        state_hz,
        published,
        realtime_priority,
        require_realtime,
    } = options;
    let (block, rate, seconds, state_hz) = (*block, *rate, *seconds, *state_hz);
    // The DJ's own channels, where they fit: `audio.master` for the main output and `audio.headphones.pair` for the
    // cue. The plan refuses a pair that reaches past the device and keeps its own.
    // Which channels the cue gets is a decision, not a number: `auto` takes the first free pair of the main interface,
    // `same_device` the DJ's pair when it is free, `device` would need a second stream this build does not open.
    let master_pair = pairs.master.unwrap_or((0, 1));
    // On a second interface the cue does not go into this device at all: it leaves through the ring, and the other stream
    // plays it at its own rate. The two clocks are held together by `cue::CuePull`, not by a shared buffer size.
    let mut cue_ring: Option<std::sync::Arc<dj_audio_io::cue::CueRing>> = None;
    let mut cue_output: Option<dj_audio_io::CueOutput> = None;
    let mut cue_telemetry: Option<std::sync::Arc<dj_audio_io::cue::CueTelemetry>> = None;
    let cue = match pairs.mode {
        dj_config::HeadphoneMode::Auto => {
            dj_audio_io::cue_channels(channels, master_pair, None, pairs.cue_enabled)
        }
        dj_config::HeadphoneMode::SameDevice => {
            dj_audio_io::cue_channels(channels, master_pair, pairs.cue, pairs.cue_enabled)
        }
        dj_config::HeadphoneMode::Device => {
            let name = pairs.cue_device.clone().unwrap_or_default();
            if !pairs.cue_enabled || name.trim().is_empty() {
                dj_engine::log::info(
                    "monitoring is on another device but none is named: the cue stays off",
                );
                None
            } else {
                // What rate the other interface likes, not what this one asked for: they are separate clocks.
                let cue_rate = dj_audio_io::resolve_device(Some(&name))
                    .map(|shape| shape.sample_rate)
                    .unwrap_or(rate);
                let ring =
                    dj_audio_io::cue::CueRing::new(usize::try_from(rate.max(1)).unwrap_or(48_000));
                let pair = pairs.cue.unwrap_or((0, 1));
                let telemetry = std::sync::Arc::new(dj_audio_io::cue::CueTelemetry::default());
                match dj_audio_io::CueOutput::start(
                    &name,
                    cue_rate,
                    block,
                    pair,
                    dj_audio_io::cue::CuePull::new(std::sync::Arc::clone(&ring), rate, cue_rate)
                        .with_telemetry(std::sync::Arc::clone(&telemetry)),
                    *realtime_priority,
                ) {
                    Ok(output) => {
                        dj_engine::log::info(format!(
                            "monitoring on {} at {cue_rate} Hz, cue on {}/{}, the main device at {rate} Hz",
                            output.device(),
                            pair.0,
                            pair.1
                        ));
                        cue_ring = Some(ring);
                        cue_output = Some(output);
                        cue_telemetry = Some(telemetry);
                        None
                    }
                    Err(error) => {
                        dj_engine::log::warn(format!(
                            "the headphone interface did not open: {error}"
                        ));
                        None
                    }
                }
            }
        }
    };
    match (pairs.mode, cue) {
        (dj_config::HeadphoneMode::Device, _) => {}
        (_, Some((left, right))) => {
            dj_engine::log::info(format!("monitoring on channels {left}/{right}"))
        }
        (_, None) => {
            dj_engine::log::info("no spare channels for monitoring: the cue is mixed but silent")
        }
    }
    let mut plan = dj_audio_io::RoutePlan::with_pairs(channels, pairs.master, cue);
    // The decision is final:  fills an empty cue with the plan.s own pair, which is right for a device with
    // four channels and wrong when the cue left for another interface, or when the DJ said None.
    plan.cue = cue;
    let config = dj_audio_io::LiveConfig {
        device: Some(requested.to_string()),
        sample_rate: rate,
        block_frames: block,
        seconds: f64::INFINITY,
        thresholds: dj_audio_io::Thresholds::default(),
        realtime_priority: *realtime_priority,
    };

    let output =
        dj_audio_io::LiveOutput::start_with_cue(&config, plan, Box::new(graph), cue_ring.clone())
            .map_err(|err| format!("cannot open {requested:?}: {err}"))?;
    let report = output.snapshot();
    // What the backend actually gave: a request for 256 frames can come back as 480, and a rate the device does
    // not support is quietly replaced. Silence and crackle both start here.
    dj_engine::log::info(format!(
        "device opened: {:?}, {} channel(s), {} Hz, {} frames per callback",
        report.device, report.channels, report.sample_rate, report.frames_per_callback
    ));
    // A stream that opened is not a stream that runs: the callback may never be called, and then the deck plays to
    // nobody. Two seconds is enough to tell the two apart.
    let mut settled = output.snapshot();
    for _ in 0..20 {
        if settled.callbacks > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        settled = output.snapshot();
    }
    if settled.callbacks == 0 {
        dj_engine::log::error(
            "the device opened but no audio callback arrived in 2 s: the deck will be silent",
        );
        if *require_realtime {
            return Err(format!(
                "realtime.require is set, but the audio callback on {requested:?} did not start"
            ));
        }
    } else {
        dj_engine::log::info(format!(
            "device running: {} callbacks, {} frames per callback, {} Hz, late {}, errors {}",
            settled.callbacks,
            settled.frames_per_callback,
            settled.sample_rate,
            settled.late_callbacks,
            settled.errors
        ));
        match output.audio_priority_result() {
            Some(Ok(())) => dj_engine::log::info(format!(
                "audio thread real-time priority {} applied",
                realtime_priority
            )),
            Some(Err(error)) => {
                let message = format!(
                    "audio thread real-time priority {} was not granted: {error}",
                    realtime_priority
                );
                if *require_realtime {
                    return Err(message);
                }
                eprintln!("dj-engine: {message}");
                dj_engine::log::warn(message);
            }
            None => {
                let message = format!(
                    "audio thread real-time priority {} was not confirmed",
                    realtime_priority
                );
                if *require_realtime {
                    return Err(message);
                }
                eprintln!("dj-engine: {message}");
                dj_engine::log::warn(message);
            }
        }
    }
    eprintln!(
        "dj-engine: playing on {:?} — {} channel(s), master {}/{} cue {}",
        report.device,
        report.channels,
        plan.master.0,
        plan.master.1,
        plan.cue
            .map(|(left, right)| format!("{left}/{right}"))
            .unwrap_or_else(|| "none".to_string())
    );

    // A bounded run is how the owner checks the device without listening for ever: the same
    // counters the probe reports, printed as JSON for the evidence directory.
    if let Some(seconds) = seconds {
        let report = output.finish(seconds);
        let json = serde_json::json!({
            "device": report.device,
            "channels": report.channels,
            "sample_rate": report.sample_rate,
            "block_frames_requested": report.block_frames_requested,
            "block_honoured": report.honoured_block(),
            "frames_per_callback": report.frames_per_callback,
            "callbacks": report.callbacks,
            "frames": report.frames,
            "audio_seconds": report.audio_seconds,
            "late_callbacks": report.late_callbacks,
            "early_callbacks": report.early_callbacks,
            "errors": report.errors,
            "interval_p50_ms": report.interval_p50_ms,
            "interval_p99_ms": report.interval_p99_ms,
            "interval_max_ms": report.interval_max_ms,
            "render_p50_us": report.render_p50_us,
            "render_p99_us": report.render_p99_us,
            "render_max_us": report.render_max_us,
            "render_budget": report.render_budget,
            "state_hz_requested": state_hz,
            "snapshots_published": published.load(Ordering::Relaxed),
            "stalled_blocks": report.stalled_blocks,
            "off_cpu_max_us": report.off_cpu_max_us,
            "peaks": report.peaks,
            "route": {
                "master": [plan.master.0, plan.master.1],
                "cue": plan.cue.map(|(left, right)| [left, right]),
            },
        });
        println!(
            "{}",
            serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string())
        );
        // A run that ends on its own clock still has to say what the two clocks did.
        log_cue_link(cue_telemetry.as_ref(), rate);
        drop(cue_output);
        return Ok(());
    }

    // PipeWire's thread loop takes the signal when the stream starts, so the handlers are installed
    // again now that it exists; otherwise Ctrl-C reaches nobody and the engine runs until killed.
    register_signals(stop)?;

    // The engine owns the device for as long as it lives; the stream stops when this value drops.
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let report = output.snapshot();
    eprintln!(
        "dj-engine: stopping — {} callbacks, {} frames, late {}, render p99 {:.1} us",
        report.callbacks, report.frames, report.late_callbacks, report.render_p99_us
    );
    log_cue_link(cue_telemetry.as_ref(), rate);
    drop(cue_output);
    Ok(())
}

/// What the two clocks did with each other: the cushion, the lean of the read pointer, and how often the cue had to hold
/// a sample. A large or growing correction is a pair of crystals worth telling the DJ about.
fn log_cue_link(telemetry: Option<&std::sync::Arc<dj_audio_io::cue::CueTelemetry>>, rate: u32) {
    let Some(telemetry) = telemetry else {
        return;
    };
    let stats = telemetry.read();
    let produced = telemetry.produced().max(1);
    // More than a percent of held frames is not a cushion problem: the other device is not keeping the same time at all,
    // and the DJ has to hear about it before the set rather than during it.
    if stats.starved * 100 > produced {
        dj_engine::log::warn(format!(
            "cue link: {} of {} frames were held — the headphone interface is not keeping time",
            stats.starved, produced
        ));
    }
    dj_engine::log::info(format!(
        "cue link: {:.0} ms of cushion, correction {:+.1} ppm, {} held, {} dropped, {} frames played",
        stats.fill as f64 * 1000.0 / f64::from(rate.max(1)),
        stats.correction * 1_000_000.0,
        stats.starved,
        stats.dropped,
        telemetry.produced()
    ));
}

/// The null path: same graph, same rules, paced by a clock instead of a sound card.
fn run_null(mut graph: EngineGraph, options: &RunOptions, stop: &Arc<AtomicBool>) {
    let RunOptions {
        block,
        rate,
        seconds,
        state_hz,
        published,
        ..
    } = options;
    let (block, rate, seconds, state_hz) = (*block, *rate, *seconds, *state_hz);
    let period = Duration::from_secs_f64(f64::from(block as u32) / f64::from(rate));
    let mut master = vec![0.0f32; block * 2];
    let mut cue = vec![0.0f32; block * 2];
    let started = Instant::now();
    let mut next_block = started;
    let mut callbacks: u64 = 0;
    let limit = seconds.map(|seconds| (seconds * f64::from(rate)) as u64);

    while !stop.load(Ordering::Relaxed) {
        graph.render_pair(&mut master, &mut cue, block);
        callbacks += 1;
        if let Some(limit) = limit
            && graph.clock() >= limit
        {
            let deck_peaks: Vec<f32> = graph
                .decks()
                .iter()
                .map(|deck| deck.levels().peak_left.max(deck.levels().peak_right))
                .collect();
            let json = serde_json::json!({
                "mode": "null_sink",
                "deck_peaks": deck_peaks,
                "callbacks": callbacks,
                "frames": graph.clock(),
                "audio_seconds": graph.clock() as f64 / f64::from(rate),
                "sample_rate": rate,
                "block_frames": block,
                // The rate the wire actually carried, next to the one that was asked for: the
                // figure is what the UI can project between, not what the flag promised.
                "state_hz_requested": state_hz,
                "snapshots_published": published.load(Ordering::Relaxed),
            });
            println!(
                "{}",
                serde_json::to_string(&json).unwrap_or_else(|_| "{}".to_string())
            );
            return;
        }
        next_block += period;
        let now = Instant::now();
        if next_block > now {
            std::thread::sleep(next_block - now);
        } else {
            next_block = now;
        }
    }
}

/// Where waveform envelopes are cached: the user's cache directory, never the collection.
fn peaks_directory() -> PathBuf {
    let base = dj_paths::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("hauler-dj").join("peaks")
}

/// Remove the socket file the accept thread still holds open. A pipe name has no file.
fn remove_socket(path: &std::path::Path) {
    let _ = dj_bridge::transport::remove_stale(path);
}

/// Where the engine listens by default: the platform decides, and `dj-paths` is the one place that knows.
///
/// A socket file on Linux, a named pipe on Windows. Spelling this out here instead was a real fault: on Windows
/// the engine still built an XDG path, while the shell connected to a pipe name, and the two never met.
fn default_socket() -> PathBuf {
    dj_paths::default_endpoint()
}

/// A request to edit the grid of the deck's track (DJP-SYNC-003).
#[derive(Debug, Clone)]
struct GridEditRequest {
    /// Deck whose grid is being edited.
    deck: dj_domain::DeckId,
    /// The file the deck holds.
    path: String,
    /// What the DJ asked for.
    edit: dj_domain::GridEdit,
}

/// The per-deck flags a client connection reads.
///
/// `playing` is refreshed by the publisher from the snapshot; `stopping` says a stop was accepted and
/// the graph has not been seen standing still yet. A load is refused for a deck that is playing, and
/// the second flag is what keeps that refusal from outliving the stop it belongs to.
#[derive(Clone)]
struct DeckFlags {
    /// True while the deck is playing, as last published.
    playing: Arc<Vec<AtomicBool>>,
    /// True between an accepted stop and the publish that shows the deck standing still.
    stopping: Arc<Vec<AtomicBool>>,
}

/// The background work a client connection may ask for: a decode, or a second measurement.
/// Whether this deck's grid is locked.
fn locked(locks: &Arc<Mutex<Vec<bool>>>, deck: dj_domain::DeckId) -> bool {
    locks
        .lock()
        .map(|held| held.get(deck.index()).copied().unwrap_or(false))
        .unwrap_or(false)
}

#[derive(Clone)]
struct Workers {
    /// The publisher's cells: the import worker publishes its progress through them.
    cells: Arc<StateCells>,
    /// The metadata store: the import worker writes the analysis of what it placed through it.
    store: dj_library::Store,
    /// Files to measure that are not on a deck (DJP-MEDIA-004).
    files: Sender<AnalysisBatch>,
    /// Generates cue points from existing full-deep metadata off the client and audio threads.
    auto_cues: Sender<Vec<String>>,
    /// Stops the running batch between files.
    analysis_cancel: Arc<AtomicBool>,
    /// Whether a batch is being measured right now: a second press queues behind it, and the journal says so.
    analysis_running: Arc<AtomicBool>,
    /// Decodes a track and prepares a deck.
    loads: Sender<LoadRequest>,
    /// Measures a deck's tempo again (B02).
    analyses: Sender<AnalysisRequest>,
    /// Edits the grid of what a deck plays (DJP-SYNC-003).
    grids: Sender<GridEditRequest>,
    /// The playlist player's slot: the callback reads it, the player's thread keeps the queue (03.12).
    automix: Arc<dj_engine::automix::Slot>,
    /// Device rate, for turning the joint's seconds into frames.
    rate: u32,
    /// Which decks hold a locked grid: the command handler reads it, the grid worker keeps it current.
    locks: Arc<Mutex<Vec<bool>>>,
    /// The file each deck holds: a command that names no path is answered with this one, because the
    /// deck is what plays and a client that reconnected never loaded anything.
    paths: Arc<Mutex<Vec<Option<String>>>>,
    /// The channel the decks publish on: a lock written here reaches the snapshot through it.
    published: Sender<dj_engine::Published>,
    /// What the window asks the preview player to do: play a file, stop, seek, change the volume.
    preview: Sender<dj_domain::PreviewAction>,
    /// The scripts the command thread adds and removes, shared with the scheduler thread.
    scripts: Arc<Mutex<dj_engine::ScriptRegistry>>,
}

/// Files for one collection worker operation: Base, Detailed, or stem creation.
#[derive(Debug, Clone)]
struct AnalysisBatch {
    /// The files to process.
    paths: Vec<String>,
    /// Spread a Base pass over several workers.
    parallel: bool,
    /// Run the Detailed pass instead of the Base pass.
    detailed: bool,
    /// Create audio stems without writing analysis metadata.
    create_stems: bool,
}

/// A request to measure a deck's tempo again (B02).
#[derive(Debug, Clone)]
struct AnalysisRequest {
    /// Deck whose grid will be replaced.
    deck: dj_domain::DeckId,
    /// The file the deck holds.
    path: String,
}

/// The panel's word, kept only as long as the connection that gave it.
///
/// The service says "a controller is here" and the engine believes it until the socket closes; then the window's deck
/// buttons come back. This is why the fact is not a command-only flag: a command that is never contradicted would hide
/// the buttons of a desk with no controller on it, for the rest of the engine's life.
struct PanelPresence {
    cells: Arc<dj_engine::StateCells>,
    declared: bool,
}

impl Drop for PanelPresence {
    fn drop(&mut self) {
        if self.declared {
            self.cells.set_panel_present(false);
        }
    }
}

fn script_command_pump(
    socket: PathBuf,
    commands: Receiver<dj_domain::ScheduledCommand>,
    stop: Arc<AtomicBool>,
) {
    let mut connection = None;
    let mut next_id = 1_u64;
    while !stop.load(Ordering::Relaxed) {
        let mut command = match commands.recv_timeout(Duration::from_millis(250)) {
            Ok(command) => command,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                connection = None;
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
        };
        command.id = next_id;
        next_id = next_id.wrapping_add(1);
        if connection.is_none() {
            match dj_bridge::connect_with_timeout(&socket, Some(Duration::from_secs(10))) {
                Ok((opened, _welcome)) => {
                    if let Err(error) = opened.set_read_timeout(Duration::from_secs(30)) {
                        dj_engine::log::warn(format!(
                            "script command connection could not set a read timeout: {error}"
                        ));
                        continue;
                    }
                    connection = Some(opened);
                }
                Err(error) => {
                    dj_engine::log::warn(format!("script command connection failed: {error}"));
                    continue;
                }
            }
        }
        let send_result = match connection.as_mut() {
            Some(connection) => send_script_command(connection, &command),
            None => continue,
        };
        if let Err(error) = send_result {
            let name = dj_engine::log::command_name(&command.command).unwrap_or("unknown");
            dj_engine::log::warn(format!(
                "script command {} ({name}) was not applied: {error}",
                command.id
            ));
            connection = None;
        }
    }
}

fn send_script_command(
    connection: &mut dj_bridge::Connection,
    command: &dj_domain::ScheduledCommand,
) -> Result<(), String> {
    connection
        .send_client(&ClientMessage::Command(command.clone()))
        .map_err(|error| format!("cannot send command: {error}"))?;
    loop {
        match connection.recv_server() {
            Ok(ServerMessage::Ack(ack)) if ack.command_id == command.id => {
                return match ack.status {
                    dj_domain::AckStatus::Applied { .. } | dj_domain::AckStatus::Accepted => Ok(()),
                    dj_domain::AckStatus::Rejected(reason) => {
                        Err(format!("engine rejected command: {reason:?}"))
                    }
                };
            }
            Ok(_) => {}
            Err(error) => return Err(format!("engine command route failed: {error}")),
        }
    }
}

fn serve_client(
    connection: dj_bridge::Connection,
    outgoing: Receiver<ServerMessage>,
    alerts: Sender<ServerMessage>,
    submissions: Sender<Submission>,
    work: Workers,
    stop: Arc<AtomicBool>,
    flags: DeckFlags,
) {
    let cells = Arc::clone(&work.cells);
    // Whether this client declared itself the panel, and taking the word back on every way out of the loop below: a
    // service that is stopped — the launcher's own stop, a crash, `kill -9` — closes its socket, and the window's deck
    // buttons come back on their own. A flag nobody clears is worse than no flag: it hides the buttons for ever.
    let mut presence = PanelPresence {
        cells: Arc::clone(&cells),
        declared: false,
    };
    let (mut reader, mut writer) = connection.split();

    // The writer only writes: it blocks on the channel, never polls with a deadline.
    std::thread::spawn(move || {
        for message in outgoing {
            if let Err(error) = writer.send(&message) {
                // A message that cannot be framed ends this client's stream. Saying so is the difference between a
                // window that went quiet for a reason and one that went quiet for none: a page too large to send was
                // dropped here in silence, and the DJ saw a lost engine (owner's report, 02.12).
                dj_engine::log::error(format!("the client cannot be sent its message: {error}"));
                return;
            }
        }
    });

    // The import this client started, if any: the answer channel and the stop flag. One batch at a
    // time, because a second batch would ask questions the DJ never sees.
    let mut import: Option<dj_engine::ImportJob> = None;

    // The rescan in flight, if any. It is a batch of the same shape, and the DJ's Cancel reaches it the same way — a
    // walk that ignores the button is a window that lies about being stoppable (owner's report, 27.11).
    let mut rescan: Option<dj_engine::ScanJob> = None;

    // The reader only reads, so a quiet client cannot starve the snapshot stream.
    let alerts = alerts;
    // How many messages of each kind arrive, once a second: a hand on the platter sends a seek every block, and
    // a log line per message would bury everything else. The count tells the same story at trace level.
    let mut seen: std::collections::BTreeMap<&'static str, u32> = std::collections::BTreeMap::new();
    let mut counting_since = std::time::Instant::now();
    loop {
        if counting_since.elapsed() >= Duration::from_secs(1) && !seen.is_empty() {
            let parts: Vec<String> = seen
                .iter()
                .map(|(name, count)| format!("{name} x{count}"))
                .collect();
            dj_engine::log::trace(format!("client in 1 s: {}", parts.join(", ")));
            seen.clear();
            counting_since = std::time::Instant::now();
        }
        match reader.recv_client() {
            Ok(ClientMessage::Command(command)) => {
                // A name from the shared vocabulary becomes commands here, in front of the ordinary dispatch, so each
                // resolved command is routed exactly like the command a pad sends — loader, browser, graph and all.
                let mut pending: std::collections::VecDeque<dj_domain::ScheduledCommand> =
                    std::collections::VecDeque::new();
                pending.push_back(command);
                while let Some(command) = pending.pop_front() {
                    let kind = dj_engine::log::command_name(&command.command).unwrap_or("deck");
                    *seen.entry(kind).or_insert(0) += 1;
                    // One line per command the DJ asked for; the ones a moving hand sends every block are named
                    // `None` and stay out of the file.
                    dj_engine::log::debug(format!(
                        "command #{}: {}",
                        command.id,
                        dj_engine::log::command_name(&command.command).unwrap_or("a deck command")
                    ));
                    // A load is answered here, not by the audio callback: it is `Accepted`, and the
                    // deck becomes playable only when the state says `Ready`.
                    if let dj_domain::DjCommand::Action {
                        name,
                        browser_cursor,
                        browser_open,
                    } = &command.command
                    {
                        let mut state = work.cells.action_state();
                        // The browser is the window's to see: it says where its cursor stands and whether it is open.
                        state.browser_cursor = browser_cursor.clone();
                        state.browser_open = *browser_open;
                        let ack = match dj_controller_core::Action::parse(name) {
                            Some(action) => {
                                let resolved = dj_controller_core::resolve(action, &state);
                                if resolved.is_empty() {
                                    dj_domain::Ack::rejected(
                                        command.id,
                                        dj_domain::RejectReason::InvalidValue,
                                    )
                                } else {
                                    eprintln!(
                                        "dj-engine: press {name} became {} command(s)",
                                        resolved.len()
                                    );
                                    // Pushed in front, in order: a press that plays and loops must not loop first.
                                    for resolved in resolved.into_iter().rev() {
                                        pending.push_front(dj_engine::scheduled_now(
                                            command.id, resolved,
                                        ));
                                    }
                                    dj_domain::Ack::accepted(command.id)
                                }
                            }
                            None => dj_domain::Ack::rejected(
                                command.id,
                                dj_domain::RejectReason::InvalidValue,
                            ),
                        };
                        if alerts.send(ServerMessage::Ack(ack)).is_err() {
                            return;
                        }
                        continue;
                    }
                    match dj_engine::route(&command) {
                        dj_engine::Routed::PanelPresent { present } => {
                            // Said while this client's connection lives, and taken back when it ends: the guard below clears
                            // it on every way out of this loop, so a killed service leaves no hidden buttons behind.
                            presence.declared = present;
                            cells.set_panel_present(present);
                            let ack = dj_domain::Ack::applied(command.id, 0);
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::PanelDeck { side, deck } => {
                            cells.set_panel_deck(side, deck);
                            let ack = dj_domain::Ack::applied(command.id, 0);
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Record => {
                            // On this thread, never in the callback: the writer opens and closes files.
                            match dj_engine::recorder() {
                                Some(recorder) => {
                                    let on = !recorder.is_recording();
                                    recorder.set_recording(on);
                                    dj_engine::log::info(format!(
                                        "recording {}",
                                        if on { "started" } else { "stopped" }
                                    ));
                                    let ack = dj_domain::Ack::applied(command.id, 0);
                                    if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                        return;
                                    }
                                }
                                None => {
                                    let ack = dj_domain::Ack::rejected(
                                        command.id,
                                        dj_domain::RejectReason::NotSupported,
                                    );
                                    if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                        return;
                                    }
                                }
                            }
                            continue;
                        }
                        dj_engine::Routed::Browser(change) => {
                            // A place in a list, not a sound: applied where the command arrived, acknowledged at once.
                            use dj_engine::BrowserChange;
                            match change {
                                BrowserChange::Open(open) => cells.set_browser_open(open),
                                BrowserChange::Toggle => {
                                    let now = cells.browser_open();
                                    cells.set_browser_open(!now);
                                }
                                BrowserChange::Cursor(path) => cells.set_browser_cursor(path),
                                BrowserChange::Step(delta) => cells.note_browser_step(delta),
                                BrowserChange::PlaceStep(delta) => cells.note_browser_place(delta),
                                BrowserChange::PlaceToggle => cells.note_browser_place_toggle(),
                            }
                            let ack = dj_domain::Ack::applied(command.id, 0);
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Load(request) => {
                            // A deck that is playing refuses a load: cutting the track the room is
                            // dancing to is the one mistake a DJ never forgives. The playing flag comes
                            // from the published state, which is at most one publish interval old.
                            // A deck that is playing refuses a load: cutting the track the room is
                            // dancing to is the one mistake a DJ never forgives. The flag comes from the
                            // publisher, so it is at most one publish interval old.
                            let busy = flags
                                .playing
                                .get(request.deck.index())
                                .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                && !flags
                                    .stopping
                                    .get(request.deck.index())
                                    .is_some_and(|flag| flag.load(Ordering::Relaxed));
                            if busy {
                                let ack = dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::Busy,
                                );
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            // The path is read before the request is handed over: the request is moved into the
                            // queue, and a line about a load that says nothing about which file is a line wasted.
                            let loading_path = request.path.clone();
                            let ack = match work.loads.send(request) {
                                Ok(()) => {
                                    dj_engine::log::info(format!(
                                        "load #{} handed to the loader: {loading_path}",
                                        command.id
                                    ));
                                    dj_domain::Ack::accepted(command.id)
                                }
                                Err(_) => {
                                    dj_engine::log::info(format!(
                                        "load #{} refused: the loader is gone",
                                        command.id
                                    ));
                                    dj_domain::Ack::rejected(
                                        command.id,
                                        dj_domain::RejectReason::InvalidValue,
                                    )
                                }
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Preview(request) => {
                            // One worker, one queue: a preview that opened a second file while the first was still
                            // opening would be two players with one bar.
                            // A button names no path: it means the row the browser stands on, and the engine is
                            // the one that knows where that is.
                            let action = match request.action {
                                dj_domain::PreviewAction::StartCursor => {
                                    let cursor = cells.browser_cursor();
                                    if cursor.trim().is_empty() {
                                        dj_domain::PreviewAction::Stop
                                    } else {
                                        dj_domain::PreviewAction::Start { path: cursor }
                                    }
                                }
                                other => other,
                            };
                            let ack = match work.preview.send(action) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Playlists { command_id, op } => {
                            // The playlists live in the index and their mirror on disk: both are written here,
                            // off the audio path, and the tree this answers with is published so the panel
                            // redraws (DJP-MEDIA-004).
                            let playlist_cells = Arc::clone(&cells);
                            let playlist_alerts = alerts.clone();
                            std::thread::spawn(move || {
                                let outcome = dj_engine::playlists::default_mirror()
                                    .ok_or_else(|| {
                                        "no data folder for the playlist mirror".to_string()
                                    })
                                    .and_then(|mirror| {
                                        dj_library::Index::open_default()
                                            .map_err(|error| error.to_string())
                                            .and_then(|mut index| {
                                                let now = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map(|elapsed| elapsed.as_millis() as i64)
                                                    .unwrap_or(0);
                                                dj_engine::playlists::apply(
                                                    &mut index, &mirror, &op, now,
                                                )
                                            })
                                    });
                                let ack = match outcome {
                                    Ok(tree) => {
                                        eprintln!(
                                            "dj-engine: playlists now hold {} folders, {} playlists",
                                            tree.folders.len(),
                                            tree.playlists.len()
                                        );
                                        playlist_cells.set_playlists(tree);
                                        dj_domain::Ack::applied(command_id, 0)
                                    }
                                    Err(message) => {
                                        eprintln!("dj-engine: playlists: {message}");
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        )
                                    }
                                };
                                let _ = playlist_alerts.send(ServerMessage::Ack(ack));
                            });
                            // The answer comes from its own thread: the command must not also reach the audio
                            // graph, which knows no playlists and refuses it with `NotSupported` — and that
                            // refusal is what the shell read, so an edit looked refused while the index took it
                            // (owner's report, 03.12: the add went in and the panel said no).
                            continue;
                        }
                        dj_engine::Routed::Script { command_id, op } => {
                            // Scripts live in the registry the scheduler thread reads; the command thread
                            // never fires anything itself. The answer is sent here, not on a worker: a script
                            // press is one gesture, and the states it changes go out with the next snapshot.
                            let ack = match op {
                                dj_domain::ScriptOp::Load { json } => {
                                    match dj_automation::parse(&json) {
                                        Ok(script) => {
                                            let mut registry = work
                                                .scripts
                                                .lock()
                                                .unwrap_or_else(|error| error.into_inner());
                                            let id = script.id.clone();
                                            // The engine holds a handful of trigger tables, not a program:
                                            // loading a new script over the limit replaces the oldest one,
                                            // and the answer says so.
                                            let existed = registry
                                                .states()
                                                .iter()
                                                .any(|state| state.id == id);
                                            if !existed
                                                && registry.states().len()
                                                    >= dj_automation::MAX_SCRIPTS
                                            {
                                                dj_engine::log::warn(format!(
                                                    "script refused: the engine holds {} scripts",
                                                    dj_automation::MAX_SCRIPTS
                                                ));
                                                dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                )
                                            } else {
                                                // The file is the durable half of the load: the script
                                                // survives a restart, so it is written before it is
                                                // loaded, and an unwritable store refuses the load.
                                                let persist =
                                                    dj_engine::scripts_store::scripts_dir().map(
                                                        |dir| {
                                                            dj_engine::scripts_store::save(
                                                                &dir, &id, &json,
                                                            )
                                                            .map_err(|error| error.to_string())
                                                        },
                                                    );
                                                match persist {
                                                    None => {
                                                        dj_engine::log::warn(format!(
                                                            "script {id} refused: the data directory is unavailable"
                                                        ));
                                                        dj_domain::Ack::rejected(
                                                            command_id,
                                                            dj_domain::RejectReason::InvalidValue,
                                                        )
                                                    }
                                                    Some(Err(reason)) => {
                                                        dj_engine::log::warn(format!(
                                                            "script {id} refused: cannot store it: {reason}"
                                                        ));
                                                        dj_domain::Ack::rejected(
                                                            command_id,
                                                            dj_domain::RejectReason::InvalidValue,
                                                        )
                                                    }
                                                    Some(Ok(())) => {
                                                        registry.load(script);
                                                        work.cells.set_scripts(registry.states());
                                                        dj_engine::log::info(format!(
                                                            "script {id} loaded"
                                                        ));
                                                        dj_domain::Ack::applied(command_id, 0)
                                                    }
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            dj_engine::log::warn(format!(
                                                "script refused: {error}"
                                            ));
                                            dj_domain::Ack::rejected(
                                                command_id,
                                                dj_domain::RejectReason::InvalidValue,
                                            )
                                        }
                                    }
                                }
                                dj_domain::ScriptOp::Start { id, deck } => {
                                    let mut registry = work
                                        .scripts
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner());
                                    let Some(script) = registry.find(&id).cloned() else {
                                        let ack = dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        );
                                        if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                            return;
                                        }
                                        continue;
                                    };
                                    let kind = script.kind.unwrap_or(dj_domain::ScriptKind::Deck);
                                    let anchor: Option<dj_domain::DeckId> = match kind {
                                        dj_domain::ScriptKind::Global => match deck {
                                            Some(anchor_deck) => Some(anchor_deck),
                                            None => {
                                                dj_engine::log::warn(format!(
                                                    "script {id} refused: a global script needs a deck"
                                                ));
                                                let ack = dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                );
                                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                                    return;
                                                }
                                                continue;
                                            }
                                        },
                                        dj_domain::ScriptKind::Linked => {
                                            let Some(anchor_deck) = deck else {
                                                dj_engine::log::warn(format!(
                                                    "script {id} refused: a linked script needs a deck"
                                                ));
                                                let ack = dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                );
                                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                                    return;
                                                }
                                                continue;
                                            };
                                            let Some(binding) = script.binding.as_ref() else {
                                                dj_engine::log::warn(format!(
                                                    "script {id} refused: a linked script carries no binding"
                                                ));
                                                let ack = dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                );
                                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                                    return;
                                                }
                                                continue;
                                            };
                                            let held_path =
                                                work.paths.lock().ok().and_then(|held| {
                                                    held.get(anchor_deck.index()).cloned().flatten()
                                                });
                                            let verified = held_path
                                                .as_deref()
                                                .map(|path| {
                                                    dj_library::fingerprint::of_path(
                                                        std::path::Path::new(path),
                                                    )
                                                    .map(|fp| fp.key() == binding.fingerprint)
                                                    .unwrap_or(false)
                                                })
                                                .unwrap_or(false);
                                            if !verified {
                                                dj_engine::log::warn(format!(
                                                    "script {id} refused: the deck holds no track bound to {:?}",
                                                    binding.fingerprint
                                                ));
                                                let ack = dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                );
                                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                                    return;
                                                }
                                                continue;
                                            }
                                            Some(anchor_deck)
                                        }
                                        dj_domain::ScriptKind::Deck => match deck {
                                            Some(anchor_deck)
                                                if Some(anchor_deck) != script.deck =>
                                            {
                                                dj_engine::log::warn(format!(
                                                    "script {id} refused: the deck differs from the script's deck"
                                                ));
                                                let ack = dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                );
                                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                                    return;
                                                }
                                                continue;
                                            }
                                            _ => None,
                                        },
                                    };
                                    match registry.start(&id, anchor) {
                                        Some(before) => {
                                            work.cells.set_scripts(registry.states());
                                            if before == dj_domain::ScriptPhase::Running {
                                                dj_domain::Ack::applied(command_id, 0)
                                            } else if matches!(
                                                before,
                                                dj_domain::ScriptPhase::Done
                                                    | dj_domain::ScriptPhase::Failed
                                                    | dj_domain::ScriptPhase::Stopped
                                            ) {
                                                dj_domain::Ack::rejected(
                                                    command_id,
                                                    dj_domain::RejectReason::InvalidValue,
                                                )
                                            } else {
                                                dj_domain::Ack::applied(command_id, 0)
                                            }
                                        }
                                        None => dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        ),
                                    }
                                }
                                dj_domain::ScriptOp::Stop { id } => {
                                    let mut registry = work
                                        .scripts
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner());
                                    let was_running = registry.stop(&id);
                                    work.cells.set_scripts(registry.states());
                                    if was_running {
                                        dj_domain::Ack::applied(command_id, 0)
                                    } else if registry.states().iter().any(|state| state.id == id) {
                                        // The script exists but was not running: the stop is a no-op, and a
                                        // client that asked for it is told why.
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        )
                                    } else {
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        )
                                    }
                                }
                                dj_domain::ScriptOp::Get { id } => {
                                    let registry = work
                                        .scripts
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner());
                                    match registry.definition(&id) {
                                        Some(script) => {
                                            work.cells.set_script_definition(
                                                dj_domain::ScriptDefinitionResult {
                                                    id: command_id,
                                                    script: script.clone(),
                                                },
                                            );
                                            dj_domain::Ack::applied(command_id, 0)
                                        }
                                        None => dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        ),
                                    }
                                }
                                dj_domain::ScriptOp::Reset { id } => {
                                    let mut registry = work
                                        .scripts
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner());
                                    match registry.reset(&id) {
                                        Some(_) => {
                                            work.cells.set_scripts(registry.states());
                                            dj_domain::Ack::applied(command_id, 0)
                                        }
                                        None => dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        ),
                                    }
                                }
                                dj_domain::ScriptOp::Remove { id } => {
                                    let mut registry = work
                                        .scripts
                                        .lock()
                                        .unwrap_or_else(|error| error.into_inner());
                                    let existed = registry.remove(&id);
                                    // The file goes first: a restart must not bring back a script the
                                    // client removed.
                                    if let Some(dir) = dj_engine::scripts_store::scripts_dir()
                                        && let Err(error) =
                                            dj_engine::scripts_store::remove_file(&dir, &id)
                                    {
                                        dj_engine::log::warn(format!(
                                            "script {id} could not be removed from the store: {error}"
                                        ));
                                    }
                                    work.cells.set_scripts(registry.states());
                                    if existed {
                                        dj_domain::Ack::applied(command_id, 0)
                                    } else {
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::NotFound,
                                        )
                                    }
                                }
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::PlaylistPlan {
                            command_id,
                            request,
                        } => {
                            let plan_cells = Arc::clone(&cells);
                            let plan_alerts = alerts.clone();
                            std::thread::spawn(move || {
                                let outcome = dj_library::Index::reader_default()
                                    .map_err(|error| error.to_string())
                                    .and_then(|index| {
                                        dj_engine::playlists::preview(&index, &request, command_id)
                                    });
                                let ack = match outcome {
                                    Ok(plan) => {
                                        plan_cells.set_playlist_plan(plan);
                                        dj_domain::Ack::applied(command_id, 0)
                                    }
                                    Err(message) => {
                                        eprintln!("dj-engine: playlist plan: {message}");
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        )
                                    }
                                };
                                let _ = plan_alerts.send(ServerMessage::Ack(ack));
                            });
                            continue;
                        }
                        dj_engine::Routed::PlaylistQuery { command_id, query } => {
                            let playlist_cells = Arc::clone(&cells);
                            let playlist_alerts = alerts.clone();
                            std::thread::spawn(move || {
                                // A reader, not a writer: the list of a playlist must not queue behind an import.
                                let outcome = dj_library::Index::reader_default()
                                    .map_err(|error| error.to_string())
                                    .and_then(|index| {
                                        dj_engine::playlists::page(&index, query.playlist, &query)
                                    });
                                let ack = match outcome {
                                    Ok(page) => {
                                        eprintln!(
                                            "dj-engine: playlist {} answered with {} rows",
                                            query.playlist, page.total
                                        );
                                        playlist_cells.set_playlist_page(page);
                                        dj_domain::Ack::applied(command_id, 0)
                                    }
                                    Err(message) => {
                                        eprintln!("dj-engine: playlists: {message}");
                                        dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        )
                                    }
                                };
                                let _ = playlist_alerts.send(ServerMessage::Ack(ack));
                            });
                            // The answer comes from its own thread: the command must not also reach the audio
                            // graph, which knows no playlists and refuses it with `NotSupported` — and that
                            // refusal is what the shell read, so an edit looked refused while the index took it
                            // (owner's report, 03.12: the add went in and the panel said no).
                            continue;
                        }
                        dj_engine::Routed::AutoMix { command_id, op } => {
                            use dj_domain::{AutoMixOp, AutoMixState};
                            let slot = Arc::clone(&work.automix);
                            match op {
                                AutoMixOp::Start {
                                    playlist,
                                    from,
                                    fade_seconds,
                                    beat_match,
                                    beat_match_percent,
                                } => {
                                    let paths: Vec<String> = dj_library::Index::reader_default()
                                        .and_then(|index| index.playlist_tracks(playlist))
                                        .map(|tracks| {
                                            tracks.into_iter().map(|track| track.path).collect()
                                        })
                                        .unwrap_or_default();
                                    let Some(plan) = dj_engine::automix::Plan::new(
                                        playlist,
                                        paths,
                                        from,
                                        fade_seconds,
                                        work.rate,
                                    ) else {
                                        dj_engine::log::warn(format!(
                                            "automix: playlist {playlist} holds nothing to play"
                                        ));
                                        let ack = dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        );
                                        if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                            return;
                                        }
                                        continue;
                                    };
                                    // Two decks that are not playing: the mode never cuts what the room dances
                                    // to, and a track a hand put in a deck is the hand's (owner's decision, 03.12).
                                    let idle: Vec<dj_domain::DeckId> = [
                                        dj_domain::DeckId::A,
                                        dj_domain::DeckId::B,
                                        dj_domain::DeckId::C,
                                        dj_domain::DeckId::D,
                                    ]
                                    .into_iter()
                                    .filter(|deck| {
                                        !flags
                                            .playing
                                            .get(deck.index())
                                            .is_some_and(|flag| flag.load(Ordering::Relaxed))
                                    })
                                    .collect();
                                    if idle.len() < 2 {
                                        dj_engine::log::warn(
                                            "automix: fewer than two decks are free; the playthrough waits",
                                        );
                                        let ack = dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::Busy,
                                        );
                                        if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                            return;
                                        }
                                        continue;
                                    }
                                    let (first_deck, next_deck) = (idle[0], idle[1]);
                                    let Some(first_path) = plan.current().map(str::to_string)
                                    else {
                                        continue;
                                    };
                                    let next_path = plan.next().unwrap_or_default().to_string();
                                    let samples = plan.fade_frames;
                                    if work
                                        .loads
                                        .send(dj_engine::LoadRequest {
                                            command_id,
                                            deck: first_deck,
                                            path: first_path.clone(),
                                        })
                                        .is_err()
                                    {
                                        let ack = dj_domain::Ack::rejected(
                                            command_id,
                                            dj_domain::RejectReason::InvalidValue,
                                        );
                                        if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                            return;
                                        }
                                        continue;
                                    }
                                    slot.begin(
                                        first_deck.index(),
                                        next_deck.index(),
                                        samples,
                                        beat_match,
                                        beat_match_percent,
                                    );
                                    cells.set_automix(Some(AutoMixState {
                                        playlist,
                                        position: plan.at,
                                        of: plan.of(),
                                        current_path: first_path.clone(),
                                        next_path,
                                        fade_seconds: samples as f64 / f64::from(work.rate.max(1)),
                                        // The first row starts plain: no joint has been made yet.
                                        beat_matched: false,
                                        phase: dj_engine::automix::Phase::Playing
                                            .word()
                                            .to_string(),
                                    }));
                                    dj_engine::log::info(format!(
                                        "automix: playlist {playlist} plays on {first_deck:?} and {next_deck:?}, \
                                     row {} of {}",
                                        plan.at + 1,
                                        plan.of()
                                    ));
                                    dj_engine::log::info(format!(
                                        "automix: the joints match the beat: {}, within {beat_match_percent} %",
                                        if beat_match { "yes" } else { "no" }
                                    ));
                                    let thread_slot = Arc::clone(&work.automix);
                                    let thread_cells = Arc::clone(&cells);
                                    let loads = work.loads.clone();
                                    let decks = (first_deck, next_deck);
                                    let rate = work.rate;
                                    std::thread::spawn(move || {
                                        dj_engine::automix::run(
                                            plan,
                                            thread_slot,
                                            thread_cells,
                                            loads,
                                            decks,
                                            rate,
                                        );
                                    });
                                    let ack = dj_domain::Ack::applied(command_id, 0);
                                    if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                        return;
                                    }
                                }
                                AutoMixOp::Stop => {
                                    slot.stop();
                                    cells.set_automix(None);
                                    dj_engine::log::info("automix: stopped");
                                    let ack = dj_domain::Ack::applied(command_id, 0);
                                    if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                        return;
                                    }
                                }
                                AutoMixOp::Next => {
                                    slot.request_cut();
                                    let ack = dj_domain::Ack::applied(command_id, 0);
                                    if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                        return;
                                    }
                                }
                            }
                            // The player answers for itself: the audio graph must not hear this command.
                            continue;
                        }
                        dj_engine::Routed::Query { command_id, query } => {
                            if let Err(message) = query.validate() {
                                dj_engine::log::info(format!(
                                    "page question {command_id} refused: {message}"
                                ));
                                let _ = alerts.send(ServerMessage::Ack(dj_domain::Ack::rejected(
                                    command_id,
                                    dj_domain::RejectReason::InvalidValue,
                                )));
                                continue;
                            }
                            // The index lives on disk: opening it runs the schema and its migrations, which is
                            // a write. That must not happen in the loop that acks deck commands — a DJ who
                            // opens the collection should not find his deck unresponsive. So the query gets
                            // its own thread, and the answer comes back the way every other answer does:
                            // through the cells and the alerts.
                            let query_cells = Arc::clone(&cells);
                            let query_alerts = alerts.clone();
                            std::thread::spawn(move || {
                                // The index is a cache over the records: a query that cannot open it is an
                                // empty answer, not a failure — the browser then shows what it walked itself.
                                if query.genres_only {
                                    // The boxes ask the genre table itself: a count over a page of two
                                    // hundred rows is a count over a page, not over the collection.
                                    let folders: Vec<std::path::PathBuf> =
                                        query.roots.iter().map(std::path::PathBuf::from).collect();
                                    let genres = dj_library::Index::reader_default()
                                        .and_then(|index| index.genre_list_in(&folders))
                                        .map(|list| {
                                            list.into_iter()
                                                .map(|(name, count)| dj_domain::GenreCount {
                                                    name,
                                                    count: usize::try_from(count)
                                                        .unwrap_or(usize::MAX),
                                                })
                                                .collect::<Vec<_>>()
                                        })
                                        .unwrap_or_default();
                                    dj_engine::log::info(format!(
                                        "genre question answered with {} genres over {:?}",
                                        genres.len(),
                                        folders
                                    ));
                                    query_cells.set_genres(genres);
                                    let _ = query_alerts.send(ServerMessage::Ack(
                                        dj_domain::Ack::applied(command_id, 0),
                                    ));
                                    return;
                                }
                                let folders: Vec<std::path::PathBuf> =
                                    query.roots.iter().map(std::path::PathBuf::from).collect();
                                let asked = dj_engine::page_query(&query);
                                // Reading the index is cheap and never takes a write lock: the importer and
                                // the walks are writing, and a question that queues behind them is a list that
                                // never appears.
                                let mut page = dj_library::Index::reader_default()
                                    .and_then(|index| index.page(&asked))
                                    .unwrap_or_default();
                                if page.total == 0 && !folders.is_empty() {
                                    // Nothing for these folders, and the folders hold records: the cache is made
                                    // from them. The whole index need not be empty — a database that holds rows
                                    // under a folder the DJ no longer opens is still a database this root is
                                    // missing from. A running import is the one thing to keep out of the way of:
                                    // it writes the same file.
                                    let importing = query_cells
                                        .import()
                                        .map(|state| state.running)
                                        .unwrap_or(false);
                                    if !importing {
                                        match dj_library::Index::open_default() {
                                            Ok(mut index) => match index.fill_from(&folders) {
                                                Ok(report) => eprintln!(
                                                    "dj-engine: the index had nothing for {} folders, filled \
                                                 {} rows",
                                                    folders.len(),
                                                    report.tracks
                                                ),
                                                Err(error) => eprintln!(
                                                    "dj-engine: the index could not be filled: {error}"
                                                ),
                                            },
                                            Err(error) => eprintln!(
                                                "dj-engine: the index could not be opened to fill it: {error}"
                                            ),
                                        }
                                        if let Ok(index) = dj_library::Index::reader_default() {
                                            match index.page(&asked) {
                                                Ok(fresh) => page = fresh,
                                                // A page that cannot be read is not an empty collection: the
                                                // error has to be said out loud, or the list blames the folders.
                                                Err(error) => {
                                                    eprintln!(
                                                        "dj-engine: the page could not be read: {error}"
                                                    )
                                                }
                                            }
                                            if page.total == 0 {
                                                // Still nothing for these folders after a fill: the rows are in
                                                // the index and the question cannot see them, so the two are put
                                                // side by side — asked folders first, stored paths after.
                                                dj_engine::log::info(format!("asked {folders:?}"));
                                                if let Ok(paths) = index.sample_paths(3) {
                                                    dj_engine::log::info(format!(
                                                        "stored {paths:?}"
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                                let page = dj_domain::CollectionPage {
                                    id: query.id,
                                    total: page.total,
                                    rows: page.rows.iter().map(dj_engine::collection_row).collect(),
                                };
                                // The question and the answer, side by side: a list that stays empty is either a
                                // question that never arrived or an answer with nothing in it.
                                dj_engine::log::info(format!(
                                    "page question {} over {:?}: {} rows of {}",
                                    query.id,
                                    query.roots,
                                    page.rows.len(),
                                    page.total
                                ));
                                {
                                    let sample: Vec<String> = page
                                        .rows
                                        .iter()
                                        .take(3)
                                        .map(|row| row.path.clone())
                                        .collect();
                                    dj_engine::log::info(format!(
                                        "page {} gives {:?}",
                                        query.id, sample
                                    ));
                                }
                                query_cells.set_collection(page);
                                let _ = query_alerts.send(ServerMessage::Ack(
                                    dj_domain::Ack::applied(command_id, 0),
                                ));
                            });
                            continue;
                        }
                        dj_engine::Routed::Import {
                            command_id,
                            paths,
                            root,
                            parallel,
                        } => {
                            // One batch at a time: two workers would ask the DJ two questions at once.
                            if import
                                .as_ref()
                                .is_some_and(|job| job.running.load(Ordering::Relaxed))
                            {
                                let ack = dj_domain::Ack::rejected(
                                    command_id,
                                    dj_domain::RejectReason::Busy,
                                );
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            eprintln!("dj-engine: import asked for {} files", paths.len());
                            let (answers_tx, answers_rx) = std::sync::mpsc::channel();
                            let cancel = Arc::new(AtomicBool::new(false));
                            let running = Arc::new(AtomicBool::new(true));
                            import = Some(dj_engine::ImportJob {
                                answers: answers_tx,
                                cancel: Arc::clone(&cancel),
                                running: Arc::clone(&running),
                            });
                            let worker_cells = Arc::clone(&cells);
                            let request = dj_engine::ImportRequest {
                                paths,
                                root,
                                parallel,
                            };
                            std::thread::spawn(move || {
                                // The index is a cache: if it cannot be opened the import still runs, and
                                // the rebuild fills it later.
                                let mut index = dj_library::Index::open_default().ok();
                                dj_engine::run_import(
                                    request,
                                    worker_cells,
                                    answers_rx,
                                    cancel,
                                    running,
                                    // Base Analyzer runs only on the Analyze button: an import places a
                                    // file and reads its tags, it does not measure tempo or key.
                                    std::sync::Arc::new(|_: &std::path::Path| {}),
                                    index.as_mut(),
                                );
                            });
                            if alerts
                                .send(ServerMessage::Ack(dj_domain::Ack::accepted(command_id)))
                                .is_err()
                            {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Model { command_id, op } => {
                            // Модель — это сеть и диск, не аудио: команда принимается сразу, работа идёт
                            // на своём потоке, а состояние едет в снапшоте.
                            let mut status = dj_engine::beatmodel::installed_status();
                            status.busy = true;
                            status.error.clear();
                            let target = match &op {
                                dj_domain::ModelOp::Download { variant }
                                | dj_domain::ModelOp::Delete { variant } => {
                                    Some(("beat_this", variant.as_str()))
                                }
                                dj_domain::ModelOp::DownloadAsset { id, variant } => {
                                    Some((id.as_str(), variant.as_str()))
                                }
                                dj_domain::ModelOp::InstallRuntime
                                | dj_domain::ModelOp::DeleteRuntime => None,
                            };
                            if let Some((id, variant)) = target
                                && let Some(asset) = status
                                    .assets
                                    .iter_mut()
                                    .find(|asset| asset.id == id && asset.variant == variant)
                            {
                                asset.busy = true;
                                asset.error.clear();
                            }
                            cells.set_model(status);
                            if alerts
                                .send(ServerMessage::Ack(dj_domain::Ack::accepted(command_id)))
                                .is_err()
                            {
                                return;
                            }
                            let worker_cells = Arc::clone(&cells);
                            std::thread::spawn(move || {
                                let outcome = match &op {
                                    dj_domain::ModelOp::Download { variant } => {
                                        dj_engine::beatmodel::download(variant)
                                    }
                                    dj_domain::ModelOp::Delete { variant } => {
                                        dj_engine::beatmodel::remove(variant)
                                    }
                                    dj_domain::ModelOp::DownloadAsset { id, variant } => {
                                        dj_engine::model_files::download(id, variant)
                                            .map(|()| dj_engine::beatmodel::installed_status())
                                    }
                                    dj_domain::ModelOp::InstallRuntime => {
                                        dj_engine::beatmodel::install_runtime().map(|installed| {
                                            eprintln!(
                                                "dj-engine: runtime installed, {installed} archive(s) unpacked"
                                            );
                                            dj_engine::beatmodel::installed_status()
                                        })
                                    }
                                    dj_domain::ModelOp::DeleteRuntime => {
                                        dj_engine::beatmodel::remove_runtime().map(|removed| {
                                            eprintln!(
                                                "dj-engine: runtime removed, {removed} archive(s) deleted"
                                            );
                                            dj_engine::beatmodel::installed_status()
                                        })
                                    }
                                };
                                match outcome {
                                    Ok(status) => worker_cells.set_model(status),
                                    Err(error) => {
                                        let mut status = dj_engine::beatmodel::installed_status();
                                        status.error = error.clone();
                                        let target = match &op {
                                            dj_domain::ModelOp::Download { variant }
                                            | dj_domain::ModelOp::Delete { variant } => {
                                                Some(("beat_this", variant.as_str()))
                                            }
                                            dj_domain::ModelOp::DownloadAsset { id, variant } => {
                                                Some((id.as_str(), variant.as_str()))
                                            }
                                            dj_domain::ModelOp::InstallRuntime
                                            | dj_domain::ModelOp::DeleteRuntime => None,
                                        };
                                        if let Some((id, variant)) = target
                                            && let Some(asset) =
                                                status.assets.iter_mut().find(|asset| {
                                                    asset.id == id && asset.variant == variant
                                                })
                                        {
                                            asset.error = error;
                                        }
                                        worker_cells.set_model(status);
                                    }
                                }
                            });
                            continue;
                        }
                        dj_engine::Routed::Rescan { command_id, roots } => {
                            // The walk belongs to the engine: the browser must not touch the disks for a list.
                            // Every file is asked for what it knows — a record with a grid and a key is left
                            // alone, a file without one is measured and gets a record. Then the index is
                            // rebuilt from the records, which is where the genre counts come from.
                            let worker_cells = Arc::clone(&cells);
                            let worker_store = work.store.clone();
                            // The stop flag lives here as well as in the walk: the loop has to be able to answer a Cancel,
                            // and the walk has to be the one that decides when the job is over.
                            let stop = Arc::new(AtomicBool::new(false));
                            let walking = Arc::new(AtomicBool::new(true));
                            // A second rescan stops the first: two walks writing the same records is one walk too many,
                            // and the DJ asked for this one.
                            if let Some(previous) = rescan.take() {
                                previous.cancel.store(true, Ordering::Relaxed);
                            }
                            rescan = Some(dj_engine::ScanJob {
                                cancel: Arc::clone(&stop),
                                running: Arc::clone(&walking),
                            });
                            std::thread::spawn(move || {
                                // A rescan names a track and identifies it, and measures nothing else: tempo, key,
                                // waveform and loudness are decisions about a track, they cost a decode each, and a
                                // collection being re-listed is not the moment to make them (owner's instruction,
                                // 02.12: «НЕ ДЕЛАЕТСЯ ДЕТАЛЬНЫЙ АНАЛИЗ… только тот анализ, который создаёт
                                // chromakey для идентификации»). A record that is already beside the file is used as it
                                // stands — its grid and key come from `.djmeta`, not from a second measurement.
                                let step =
                                |file: &std::path::Path, index: Option<&mut dj_library::Index>| {
                                    dj_engine::meta::rescan_file(
                                        &worker_store,
                                        volume(),
                                        self::root(),
                                        file,
                                        index,
                                    )
                                };
                                dj_engine::run_rescan(
                                    &roots,
                                    &worker_cells,
                                    &stop,
                                    &walking,
                                    dj_engine::rescan_workers(),
                                    &step,
                                    dj_library::Index::open_default().ok(),
                                );
                            });
                            if alerts
                                .send(ServerMessage::Ack(dj_domain::Ack::accepted(command_id)))
                                .is_err()
                            {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::ImportCancel { command_id } => {
                            // An answer, not a gesture: a cancel with no batch to stop is refused, because a
                            // panel that shows "stopping" for a batch that already ended is lying. A rescan is a
                            // batch too — the same button, the same window (owner's report, 27.11: the button
                            // answered nothing while the collection was being rescanned).
                            let imported = import
                                .as_ref()
                                .map(|job| job.cancel.store(true, Ordering::Relaxed))
                                .is_some();
                            let scanning = rescan
                                .as_ref()
                                .filter(|job| job.running.load(Ordering::Relaxed))
                                .map(|job| job.cancel.store(true, Ordering::Relaxed))
                                .is_some();
                            let asked = imported || scanning;
                            // A cancel that leaves no trace in the log cannot be argued with: either the
                            // command arrives and the batch ignores it, or it never arrives at all.
                            eprintln!(
                                "dj-engine: cancel asked (import: {imported}, rescan: {scanning})"
                            );
                            let ack = if asked {
                                dj_domain::Ack::accepted(command_id)
                            } else {
                                dj_domain::Ack::rejected(
                                    command_id,
                                    dj_domain::RejectReason::InvalidValue,
                                )
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::ImportAnswer { command_id, answer } => {
                            // An answer nobody asked for is refused: the DJ's click must not be applied to
                            // the next question, which he has not seen.
                            let sent = import
                                .as_ref()
                                .is_some_and(|job| job.answers.send(answer).is_ok());
                            let ack = if sent {
                                dj_domain::Ack::accepted(command_id)
                            } else {
                                dj_domain::Ack::rejected(
                                    command_id,
                                    dj_domain::RejectReason::InvalidValue,
                                )
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Eject { deck } => {
                            // The graph clears the deck at its next block boundary; the loader owns no
                            // state for it, so nothing is queued here.
                            let (reply, answer) = std::sync::mpsc::channel();
                            if submissions
                                .send(Submission {
                                    command: command.clone(),
                                    reply,
                                })
                                .is_err()
                            {
                                return;
                            }
                            if let Ok(ack) = answer.recv_timeout(Duration::from_millis(500)) {
                                // The deck is emptied at the next block boundary, and the flag that refuses a
                                // load is refreshed from the published snapshot — for one publish it still
                                // says "playing", and a load sent right after the eject is refused for a
                                // state that no longer exists. An accepted eject is a deck with nothing in
                                // it: say so now, and let the publisher clear the mark once it sees the
                                // deck standing still.
                                if matches!(ack.status, dj_domain::AckStatus::Applied { .. }) {
                                    if let Some(flag) = flags.playing.get(deck.index()) {
                                        flag.store(false, Ordering::Relaxed);
                                    }
                                    if let Some(flag) = flags.stopping.get(deck.index()) {
                                        flag.store(true, Ordering::Relaxed);
                                    }
                                }
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                            }
                            continue;
                        }
                        dj_engine::Routed::SetAnalysisLock {
                            deck,
                            path,
                            enabled,
                        } => {
                            // Which file the lock belongs to: the deck's own first, then the path the client
                            // sent. A client that reconnected to a running engine names nothing, and a lock
                            // written beside "" was refused with "No such file or directory" (owner's report,
                            // 2026-11-19).
                            let deck_path = work
                                .paths
                                .lock()
                                .ok()
                                .and_then(|held| held.get(deck.index()).cloned().flatten());
                            let Some(target) =
                                dj_engine::meta::analysis_lock_target(deck_path.as_deref(), &path)
                            else {
                                eprintln!(
                                    "dj-engine: the lock was not written: the deck holds no file and the command named none"
                                );
                                let ack = dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                );
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                                continue;
                            };
                            // The record beside the track and its mirror first, then the collection: the flag
                            // travels with the file, and the list draws it in its own cell.
                            let store = dj_library::Store::with_default_mirror();
                            let written = dj_engine::meta::set_analysis_lock(
                                &store,
                                volume(),
                                root(),
                                &target,
                                enabled,
                            );
                            let ack = match written {
                                Ok(_) => {
                                    // The row in the collection is drawn from the index, so a lock that is written
                                    // beside the file and not into the index is a lock the DJ never sees. Both, and
                                    // the journal says which of them failed.
                                    match (
                                        store.load(volume(), root(), &target),
                                        dj_library::Index::open_default(),
                                    ) {
                                        (Ok(loaded), Ok(mut index)) => {
                                            let row =
                                                dj_engine::meta::row_of(&loaded.meta, &target);
                                            match index.upsert(&row) {
                                                Ok(()) => dj_engine::log::info(format!(
                                                    "lock {enabled} written for {} and into the index",
                                                    target.display()
                                                )),
                                                Err(error) => dj_engine::log::error(format!(
                                                    "lock {enabled} written for {} but the index refused the row: {error}",
                                                    target.display()
                                                )),
                                            }
                                        }
                                        (Err(error), _) => dj_engine::log::error(format!(
                                            "lock {enabled} written for {} but the record did not load back: {error}",
                                            target.display()
                                        )),
                                        (_, Err(error)) => dj_engine::log::error(format!(
                                            "lock {enabled} written for {} but the index did not open: {error}",
                                            target.display()
                                        )),
                                    }
                                    let _ = work
                                        .published
                                        .send(dj_engine::Published::AnalysisLock { deck, enabled });
                                    if let Ok(mut held) = work.locks.lock()
                                        && let Some(slot) = held.get_mut(deck.index())
                                    {
                                        *slot = enabled;
                                    }
                                    dj_domain::Ack::accepted(command.id)
                                }
                                Err(error) => {
                                    eprintln!("dj-engine: the lock was not written: {error}");
                                    dj_domain::Ack::rejected(
                                        command.id,
                                        dj_domain::RejectReason::InvalidValue,
                                    )
                                }
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::EditGrid { deck, path, edit } => {
                            if locked(&work.locks, deck) {
                                // A locked grid is the DJ's decision: the edit is refused, not undone later.
                                let ack = dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                );
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            // Like a measurement, answered at once and carried out where the file can be
                            // written: an edit is a decision about the track, and the deck shows it when the
                            // worker has written and published it.
                            let ack = match work.grids.send(GridEditRequest { deck, path, edit }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::AnalyzeFile { path } => {
                            // Answered at once: the measurement takes as long as a decode, and the new
                            // numbers reach the file and the next listing, not this snapshot.
                            let ack = match work.files.send(AnalysisBatch {
                                paths: vec![path],
                                parallel: false,
                                detailed: false,
                                create_stems: false,
                            }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::AutoCues { command_id, paths } => {
                            let ack = match work.auto_cues.send(paths) {
                                Ok(()) => dj_domain::Ack::accepted(command_id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command_id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::DetailedFiles { paths } => {
                            if work.analysis_running.load(Ordering::Relaxed) {
                                dj_engine::log::info(format!(
                                    "detailed analysis queued behind the batch in hand: {} file(s)",
                                    paths.len()
                                ));
                            }
                            let ack = match work.files.send(AnalysisBatch {
                                paths,
                                parallel: false,
                                detailed: true,
                                create_stems: false,
                            }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::CreateStems { paths } => {
                            if work.analysis_running.load(Ordering::Relaxed) {
                                dj_engine::log::info(format!(
                                    "stem creation queued behind the file operation in hand: {} file(s)",
                                    paths.len()
                                ));
                            }
                            let ack = match work.files.send(AnalysisBatch {
                                paths,
                                parallel: false,
                                detailed: false,
                                create_stems: true,
                            }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::AnalyzeFiles { paths, parallel } => {
                            // A batch is measured one file at a time: a second press waits for the first, and without a
                            // line of its own that wait looks like a hang (owner's report, Windows, 2026-11-20).
                            if work.analysis_running.load(Ordering::Relaxed) {
                                dj_engine::log::info(format!(
                                    "analysis queued behind the batch in hand: {} file(s)",
                                    paths.len()
                                ));
                            }
                            let ack = match work.files.send(AnalysisBatch {
                                paths,
                                parallel,
                                detailed: false,
                                create_stems: false,
                            }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::AnalyzeStop => {
                            // Between files, never inside one: a measurement in hand is finished, and its
                            // answer is still written.
                            work.analysis_cancel.store(true, Ordering::Relaxed);
                            let ack = dj_domain::Ack::accepted(command.id);
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Analyze { deck, path } => {
                            if locked(&work.locks, deck) {
                                let ack = dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                );
                                if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                    return;
                                }
                                continue;
                            }
                            // Answered at once, not when the answer is ready: the measurement takes as long
                            // as a decode, and the state publishes the new grid when it lands.
                            let ack = match work.analyses.send(AnalysisRequest { deck, path }) {
                                Ok(()) => dj_domain::Ack::accepted(command.id),
                                Err(_) => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Action => {
                            // One name from the shared vocabulary. The resolver owns the meaning, the cells own the
                            // state, and what comes out goes down the ordinary path — the same one a pad's command takes.
                            let (name, cursor, browser_open) = match &command.command {
                                dj_domain::DjCommand::Action {
                                    name,
                                    browser_cursor,
                                    browser_open,
                                } => (name.clone(), browser_cursor.clone(), *browser_open),
                                _ => (String::new(), String::new(), false),
                            };
                            let ack = match dj_controller_core::Action::parse(&name) {
                                Some(action) => {
                                    let mut state = work.cells.action_state();
                                    // The browser is the window's to see: it says where its cursor stands and whether it
                                    // is open, and a load or a toggle means what those say.
                                    state.browser_cursor = cursor;
                                    state.browser_open = browser_open;
                                    let resolved = dj_controller_core::resolve(action, &state);
                                    if resolved.is_empty() {
                                        dj_domain::Ack::rejected(
                                            command.id,
                                            dj_domain::RejectReason::InvalidValue,
                                        )
                                    } else {
                                        for resolved in resolved {
                                            // No answer is waited for: the press is one gesture, and its ack is sent
                                            // below. A command that the graph refuses writes its own line in the log.
                                            let (reply, _answer) = std::sync::mpsc::channel();
                                            let _ = submissions.send(dj_engine::Submission {
                                                command: dj_engine::scheduled_now(
                                                    command.id, resolved,
                                                ),
                                                reply,
                                            });
                                        }
                                        dj_domain::Ack::accepted(command.id)
                                    }
                                }
                                None => dj_domain::Ack::rejected(
                                    command.id,
                                    dj_domain::RejectReason::InvalidValue,
                                ),
                            };
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                            continue;
                        }
                        dj_engine::Routed::Render => {
                            // A command the router does not know reaches the renderer, which refuses it with a word
                            // that says nothing about which command it was. The name is written here, so a refusal
                            // in the client's log can be matched to the variant that caused it (owner's report, 03.12).
                            if let Some(name) = dj_engine::log::command_name(&command.command)
                                && !matches!(
                                    command.command,
                                    dj_domain::DjCommand::SetGridModes { .. }
                                )
                            {
                                // A named command that reaches the renderer is one the router does not handle:
                                // the renderer answers `NotSupported`, which names nothing at all.
                                dj_engine::log::warn(format!(
                                    "command {} ({name}) went to the renderer",
                                    command.id
                                ));
                            }
                        }
                    }
                    let (reply, answer) = std::sync::mpsc::channel();
                    // Read before the command is handed over: after the send it belongs to the graph.
                    let stop_of = stopping_deck(&command.command);
                    let start_of = starting_deck(&command.command);
                    if submissions.send(Submission { command, reply }).is_err() {
                        return;
                    }
                    match answer.recv_timeout(Duration::from_millis(500)) {
                        Ok(ack) => {
                            // A deck that is playing refuses a load, and that refusal reads a flag the
                            // publisher refreshes at display rate. A stop is applied by the audio thread at
                            // the next block boundary, so between this ack and that block the flag still
                            // says "playing" — and a load sent right after a stop is refused as Busy. The
                            // DJ presses stop, then loads, and the load is dropped for a state that no
                            // longer exists. The command was accepted, so the deck is going to stop: say so
                            // now. The publisher corrects the flag either way, so a refusal cannot leak.
                            if matches!(ack.status, dj_domain::AckStatus::Applied { .. })
                                && let Some(deck) = stop_of
                            {
                                if let Some(flag) = flags.playing.get(deck.index()) {
                                    flag.store(false, Ordering::Relaxed);
                                }
                                if let Some(flag) = flags.stopping.get(deck.index()) {
                                    flag.store(true, Ordering::Relaxed);
                                }
                            }
                            // A deck told to play again is a deck a load would cut: the window closes here.
                            if matches!(ack.status, dj_domain::AckStatus::Applied { .. })
                                && let Some(deck) = start_of
                                && let Some(flag) = flags.stopping.get(deck.index())
                            {
                                flag.store(false, Ordering::Relaxed);
                            }
                            if alerts.send(ServerMessage::Ack(ack)).is_err() {
                                return;
                            }
                        }
                        Err(_) => {
                            // An engine that is behind is not a client's fault: report the wait instead
                            // of dropping the command silently.
                            let _ = alerts.send(ServerMessage::Error {
                                message: "the engine did not acknowledge the command in time"
                                    .to_string(),
                            });
                        }
                    }
                }
            }
            // A client can always stop the engine, whatever the signal mask looks like.
            Ok(ClientMessage::Quit) => {
                eprintln!("dj-engine: stop requested over the bridge");
                stop.store(true, Ordering::Relaxed);
                return;
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod detailed_collection_tests {
    use super::{
        BaseCollectionChoice, DetailedKinds, base_collection_choice, detailed_kinds, needs_base,
        preserve_stage_fields,
    };

    fn record() -> dj_library::TrackMeta {
        let mut meta = dj_library::TrackMeta::new(
            dj_library::Fingerprint {
                size: 1,
                head: "a".to_string(),
                tail: "b".to_string(),
                duration_frames: None,
                sample_rate: None,
            },
            1,
        );
        meta.beatgrid = Some(dj_library::BeatGrid {
            bpm: 120.0,
            first_beat_frame: 0,
            anchors: Vec::new(),
            beats_per_bar: 4,
        });
        meta.key = Some("Am".to_string());
        meta.auto_gain_db = Some(-1.0);
        meta.tempo_confidence = Some(0.9);
        meta
    }

    fn features() -> dj_library::DetailedFeatures {
        dj_library::DetailedFeatures {
            version: 1,
            model: Some("deep-1".to_string()),
            ..dj_library::DetailedFeatures::default()
        }
    }

    fn with_stems(mut value: dj_library::DetailedFeatures) -> dj_library::DetailedFeatures {
        value.stem_balance = Some([0.1; 6]);
        value.vocal_score = Some(0.1);
        value.vocal_activity = Some(vec![0.1; 4]);
        value.drum_onset_density = Some(0.1);
        value.harmonic_ratio = Some(0.1);
        value.clean_intro = Some(false);
        value.clean_outro = Some(false);
        value
    }

    fn with_duality(mut value: dj_library::DetailedFeatures) -> dj_library::DetailedFeatures {
        value.lead_score = Some(0.1);
        value.backing_score = Some(0.9);
        value.lead_activity = Some(vec![0.1; 4]);
        value.backing_activity = Some(vec![0.9; 4]);
        value
    }

    fn with_clap2(mut value: dj_library::DetailedFeatures) -> dj_library::DetailedFeatures {
        value.mood_clap2_label = Some("calm".to_string());
        value.mood_clap2_scores = Some([0.1; 4]);
        value.mood_clap2_margin = Some(0.1);
        value.mood_model = Some("clap2-large-audioxl-s1B".to_string());
        value.valence = Some(0.1);
        value.mood_agreement = Some(true);
        value
    }

    #[test]
    fn detailed_kinds_lists_only_the_parts_the_record_lacks() {
        let mut meta = record();
        let missing = detailed_kinds(Some(&meta), false);
        assert_eq!(
            missing,
            DetailedKinds {
                base: false,
                features: true,
                stem: true,
                duality: true,
                clap2: true,
            }
        );

        meta.detailed = Some(features());
        let missing = detailed_kinds(Some(&meta), false);
        assert!(!missing.features, "the cheap pass is already in the record");
        assert!(missing.stem && missing.duality && missing.clap2);

        meta.detailed = Some(with_stems(features()));
        let missing = detailed_kinds(Some(&meta), false);
        assert!(!missing.stem, "stems are present");
        assert!(missing.duality && missing.clap2);

        meta.detailed = Some(with_clap2(with_stems(features())));
        let missing = detailed_kinds(Some(&meta), false);
        assert!(!missing.stem && !missing.clap2);
        assert!(missing.duality);

        meta.detailed = Some(with_clap2(with_duality(with_stems(features()))));
        assert_eq!(detailed_kinds(Some(&meta), false), DetailedKinds::default());

        assert_eq!(detailed_kinds(Some(&meta), true), DetailedKinds::ALL);
        assert_eq!(detailed_kinds(None, false), DetailedKinds::ALL);

        meta.key = None;
        assert!(detailed_kinds(Some(&meta), false).base);
        meta.key = Some("Am".to_string());
        meta.auto_gain_db = None;
        assert!(detailed_kinds(Some(&meta), false).base);
        meta.auto_gain_db = Some(-1.0);
        meta.tempo_confidence = None;
        assert!(detailed_kinds(Some(&meta), false).base);
        meta.tempo_confidence = Some(0.9);
        meta.auto_gain_db = Some(0.0);
        assert!(
            detailed_kinds(Some(&meta), false).base,
            "a zero loudness correction counts as missing Base"
        );
        meta.auto_gain_db = Some(-1.0);
        assert!(!detailed_kinds(Some(&meta), false).base);
    }

    #[test]
    fn re_measuring_the_cheap_features_keeps_the_deep_layers() {
        let old = with_clap2(with_duality(with_stems(features())));
        let mut fresh = features();
        preserve_stage_fields(&mut fresh, &old);
        assert_eq!(fresh.stem_balance, old.stem_balance);
        assert_eq!(fresh.vocal_activity, old.vocal_activity);
        assert_eq!(fresh.lead_score, old.lead_score);
        assert_eq!(fresh.mood_clap2_label, old.mood_clap2_label);
        assert_eq!(fresh.model, old.model);
    }

    #[test]
    fn base_resume_selects_unmeasured_tracks_and_force_takes_every_unlocked_one() {
        assert_eq!(needs_base("none"), Some(true));
        assert_eq!(needs_base("base"), Some(false));
        assert_eq!(needs_base("detailed"), Some(false));
        assert_eq!(needs_base("deep"), Some(false));
        assert_eq!(needs_base("unexpected"), None);
        assert_eq!(
            base_collection_choice("none", false, false, None),
            Some(BaseCollectionChoice::Analyze)
        );
        assert_eq!(
            base_collection_choice("deep", false, false, Some(-1.0)),
            Some(BaseCollectionChoice::AlreadyDone)
        );
        assert_eq!(
            base_collection_choice("deep", false, true, Some(-1.0)),
            Some(BaseCollectionChoice::Analyze)
        );
        assert_eq!(
            base_collection_choice("none", true, true, None),
            Some(BaseCollectionChoice::Locked)
        );
        assert_eq!(
            base_collection_choice("deep", true, false, Some(-1.0)),
            Some(BaseCollectionChoice::Locked)
        );
        assert_eq!(
            base_collection_choice("unexpected", false, true, Some(-1.0)),
            None
        );
        assert_eq!(
            base_collection_choice("deep", false, false, Some(0.0)),
            Some(BaseCollectionChoice::Analyze),
            "a zero loudness correction is not a measurement"
        );
        assert_eq!(
            base_collection_choice("deep", false, false, None),
            Some(BaseCollectionChoice::Analyze),
            "an absent loudness correction is measured again"
        );
    }
}
