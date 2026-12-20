# Hauler DJ 0.3.5

**Batch analysis now fills only the measurements a track is missing, a zero or absent loudness correction is measured again, the master can be sent to mono, and the mouse on the waveform holds the record until release.** 0.3.4 tightened loop transitions, beat jumps, real-time priorities and level matching. This release makes the collection batches incremental, adds a mono main output for mono rooms, and makes the waveform behave like a jog platter's touch sensor.

## Analysis batches

- **Detailed collection runs only the missing kinds of analysis.** `dj-engine --analyze-detailed-collection` without `--force` reads each track's metadata and runs only what it lacks: Base (grid, key, loudness correction), deep-1 features, stems, duality or CLAP2 mood. A record that already has some deep layers is no longer skipped because its coarse `analysis_level` is `deep`: a track with only CLAP2 gets its stems and duality filled, and a track missing one stage is sent only to that stage. Existing stage fields are preserved when the cheap features are measured again, and only models needed by the pending work are preloaded. With `--force` every kind is re-measured for every unlocked track; locked tracks stay skipped.
- **A zero or absent loudness correction is measured again in batches.** An `auto_gain_db` equal to 0, absent or non-finite is treated as unmeasured. `--analyze-collection` without `--force` selects such tracks even when the record is already at Base or Detailed and re-measures only the correction; `--analyze-detailed-collection` counts it as a missing Base kind. A real non-zero correction is still skipped without `--force`, and the rest of a Detailed record is preserved when only the correction is written.

## Master output

- **Output to mono.** Settings → Master has an **Output to mono** switch (`master.output_mono`, off by default). At the last stage of forming the sound for output, after the master limiter and preview, the main stereo master is folded into the coherent mono sum `(L + R) / 2` and the same signal is written to both main output channels. The fold keeps both sides of the mix, cannot raise the peak, runs in the audio callback without allocating, applies live and reaches the recording too. The cue/headphone bus stays stereo. See `docs/operations/settings.md`.

## Waveform scratch

- **The mouse press on the waveform holds the record until release.** In audible-scrub mode, pressing the mouse button on the main waveform takes the record immediately, like touching the top of a jog platter: the motor stops at once and a heartbeat keeps the hand on the record while the button is down, so stopping the cursor is silence rather than continuing playback. Moving the cursor scratches at its speed; releasing the button hands the record back to the motor from where the hand left it. Silent scrub is unchanged. `--scratch-check` now covers holding the press without moving first.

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

- `cargo test --workspace --no-fail-fast` — 232 test sets, 1560 tests, all passed.
- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `scripts/check-docs.sh` — green.
- QML shell build and `scripts/ui.sh --smoke` — passed; `--master-page-check` passed with the mono switch; `--scratch-check` passed with the press-and-hold behavior.
