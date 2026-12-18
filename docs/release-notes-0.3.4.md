# Hauler DJ 0.3.4

**Loops enter and leave cleanly, loop sizes include 1/4 and 1/2, beat jumps land on time, the audio and UI can be given separate priorities, and ordinary Analyze now measures loudness correction.** 0.3.3 brought stems, the Detailed analyzer, playlist planning and ready MIDI layouts. This release tightens the behaviour around live loop transitions, beat jumps, real-time scheduling, level matching and the window chrome.

## Loops in the deck

- **Loop mode is also the lifetime of an unsaved loop.** Turning loop mode off removes a loop made by the Loop button or a loop-size button completely; it is not written into the track. A loop saved on a CUE pad stays in the track and comes back with the mode, and its saved edges are never changed by playback actions.
- **Loop-size buttons resize the loop that is playing.** Pressing 1/2/4/8/16/32/64 during a loop keeps the loop's start and changes its length to the chosen number of beats; if the play head is now past the shorter loop's end, playback returns to the loop start. When the playing loop was loaded from a CUE pad, only the current playback is resized and the pad record keeps its original region.
- **Resizing a playing loop has no click and reacts at once.** A shorter loop keeps playing from its captured copy truncated at the new end instead of resetting the decoder; a restart into the loop head fades the outgoing material into the head over the seam length; a longer loop keeps the old copy until its unchanged prefix ends (or the freshly prepared copy arrives) and then continues on the decoder parked there. The prepared copy for the new length is requested in the background. Resizing or moving an already playing loop does not wait for the next grid beat even when Quantize is on; only creating a loop from a standing play head still quantizes.
- **Half-beat and quarter-beat loop sizes.** The loop-size row now offers `1/4` and `1/2` beside the whole-beat sizes; a fractional length is measured from the nearest beat and the background capture and seam work as for any other loop.
- **A quantized beat jump snaps to the nearest beat, not to a multiple of its own length.** A jump of eight beats from the twelfth beat now lands on the fourth instead of rounding to the eighth; fractional jumps (1/4, 1/2) still snap to their own sub-beat lines.
- **A quantized beat jump lands on the beat, and a key-locked jump comes back at once.** Deferred actions are applied at the grid frame by splitting the render block at the crossing instead of waiting for the next block boundary (which made the jump up to a block late). A command seek under key lock now pre-calculates the stretcher's output from the destination material (`outputSeek`) when the source answers synchronously: the 60 ms refill hole and the destination's skipped first 60 ms are gone. The key-lock lead is also converted from device frames to source frames, so a 44.1 kHz track on a 48 kHz device stays aligned to its grid instead of landing about 5 ms late.
- **A beat jump that lands outside the playing loop leaves loop mode.** The jump still happens to its destination, while the mode switches off and an unsaved loop disappears; a jump that lands inside keeps looping as before. This also holds when quantize makes the jump wait for the next beat.
- **Leaving a loop in the middle returns to the main track without a click or a jump.** Turning loop mode off while the prepared copy is playing hands playback back to the decoder and all stem lanes at the exact boundary of the unchanged audio, with no seek. The key-lock phase is kept both at the native rate and when the source rate differs from the output rate (44.1 kHz files in a 48 kHz engine included).
- **The published position stays continuous at loop exit.** The deck's displayed source frame no longer steps backwards by the key-lock delay at the handover, so the waveform and position display keep moving forward.
- **The first loop transition happens on the decoder, exactly at the loop end.** When a loop is closed during playback with Snap and Quantize on, a region that already holds the play head is armed immediately; the decoder plays the first pass and wraps on `region.end`. A prepared copy arriving during that first pass no longer moves the play head by the key-lock lead (the old mid-pass entry made the first wrap come early): it takes over at the first repeat, and its baked seam still finishes the first wrap when it is ready.
- **Loop markers follow the tap, not a stale snapshot.** The closing and opening edges are taken from the extrapolated frame at the moment of the click, instead of the last snapshot frame published over the socket, which could put the end behind or ahead of the intended grid line.

## Real-time priorities

- **Audio, engine workers and UI have separate priority levels.** `realtime.priority` keeps the audio callback at FIFO priority 1–95 (default 20); `realtime.engine_priority` sets the rest of the engine threads (`below_normal` by default); `realtime.ui_priority` sets the UI process (`normal` by default). Settings exposes all three and documents which change requires an engine restart or a program restart.
- **Each platform applies the levels through its own mechanism.** Linux raises only the audio callback with `SCHED_FIFO` and gives workers a nice level from `realtime.engine_priority`; Windows maps the audio priority to MMCSS `Pro Audio` and the other levels to the process class; macOS uses the audio time-constraint policy and nice levels. The NixOS module `services.dj-audio-rt` remains the packaging-side grant of `rtprio` and `memlock`.
- **`realtime.require` checks the audio thread only and defaults to false.** It refuses to start only when the audio callback did not receive the requested real-time policy; missing permissions for the other threads produce a warning and playback continues. `realtime.require` itself is `false` when the key or the whole `[realtime]` section is absent from `config.toml`.
- **A settled priority result stays settled.** The audio backend records its first attempt with a single atomic transition, so a later block cannot overwrite a granted or refused state with another attempt.

## Analysis and library

- **Ordinary analysis has its own collection command.** `dj-engine --analyze-collection [--jobs N] [--model-jobs N] [--force]` walks indexed tracks and runs Base analysis (tempo, key and loudness correction) with parallel workers and a bounded number of tempo/key model sessions. Without `--force` it resumes with tracks that have no Base analysis yet; with `--force` it re-measures every track except locked ones. Detailed features already stored beside a track are left untouched.
- **Normal Analyze measures and stores the loudness correction.** A normal Analyze pass now runs gated loudness beside tempo and key and writes `auto_gain_db`; Detailed analysis fills the same field through the common Base path. Re-analysis reuses a stored correction unless forced.
- **Unmeasured tracks show no invented gain.** A track loaded without analysis publishes no correction and plays at unity instead of displaying 0 dB as if it had been measured; the next load uses the stored correction once analysis has run.

## Interface and packaging

- **The deck no longer carries Analyze and Detailed buttons.** Their deck-side dialog and checks are removed; analysis stays available from the browser's collection, selection and context menus.
- **The Loop button uses the normal transport text colour**, matching the neighbouring buttons instead of switching between accent and text colours.
- **Window controls sit together in the title bar.** Minimize, maximize and close are grouped with a 4 px gap; the larger gap to the right of Settings is unchanged.
- **The Windows zip carries the version in its name.** The build writes `hauler-dj-windows-0.3.4.zip`, and the release script collects only the matching zip and MSI for the version, so files from an older package cannot be picked up.

## Requirements

- **Linux:** the NixOS build is the tar.gz; deb, rpm and AppImage are built from the same set for other distributions. Rust 1.95, Qt 6.11.
- **Windows:** MSI and the versioned zip, with the CPU build of ONNX Runtime and the four MSVC runtime DLLs app-local. **Beat model → Install runtime** adds the CUDA runtime and its four NVIDIA libraries into the application's own store; the driver's `nvcuda.dll` is the only thing the machine must have and no NVIDIA library is redistributed inside the package.
- **A video card is optional.** Without the CUDA libraries the same binary measures on the CPU; on NixOS `scripts/gpu-env.sh` assembles the library path.

## Known limits

- **Prepared-loop handover happens at a loop boundary.** If the background worker has not finished before the first wrap, that wrap stays on the decoder and the prepared copy takes over at a later wrap; loops longer than the buffer budget never get a prepared copy. One prepared loop is held at a time.
- **The Windows build is unsigned**, so SmartScreen shows "More info → Run anyway".
- **`dj-live-probe` scheduling policy is Linux-specific.** Windows and macOS apply the requested priorities through their own calls, but the diagnostic report can still show `policy = "unknown"` there.

## Files

- `dist/release` — the Linux tar.gz and the files uploaded with the release.
- `dist/packages` — deb, rpm, AppImage.
- `dist/windows` — the versioned zip and the MSI.

Sizes and checksums are the assets themselves and `SHA256SUMS`, not a table here that goes stale.

## Verified

- `cargo test --workspace --no-fail-fast` — 232 test sets, 1555 tests, all passed.
- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- QML shell build and `scripts/ui.sh --smoke` — passed on the final UI change (`952b6d8c`).
