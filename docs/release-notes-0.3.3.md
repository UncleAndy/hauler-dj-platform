# Hauler DJ 0.3.3

**Stems reach the deck, the Detailed analyzer turns measurements into a playable set, and any MIDI controller can be put to work from the profile list.** 0.3.2 took the beat model to the video card. This release is about what the deck can play and what the library can tell it: the four stem lanes beside a track, a second analyzer that measures mood, timbre and structure, and a browser that turns those measurements into a playlist — plus the long-promised MIDI path that works without a hand-written profile for each device.

This refreshed 0.3.3 build also carries the work since the first 0.3.3 draft: prepared gapless loops with exact grid timing, live settings without a restart, a bundled MIDI controller emulator, controller profile auto-match and lamp output, and a collection-scale Detailed pipeline.

## Stems in the deck

- **A track with FLAC sidecars plays its four lanes on one timeline.** A load opens the canonical `vocals.flac`, `drums.flac`, `bass.flac` and `other.flac` sidecars beside the track and attaches them with the original source on one source-frame timeline. A lane that is missing, will not open or does not match the original's length after resampling is left out and named, rather than stretched or compensated by moving cues.
- **`Stem >` selects what the deck plays.** Vocal, Drum, Bass and Other are switches; an empty mask is Original. `Other` is every present lane that is not vocals, drums or bass — guitar and piano stay in it. The mask takes effect at a block boundary with the deck's own 10 ms ramp and never seeks, reloads or touches cues, loops, grid, tempo, keylock, sync or reverse.
- **Loops and reverse carry every lane.** A captured loop keeps the selected lanes' material, so clearing or changing the mask inside a loop is heard at once; the reverse worker reads every lane of the window it was asked for.
- **Stem keys and pads drive the same mask.** Keyboard and pad actions `deck_*.stem_voice`, `.stem_drum`, `.stem_bass` and `.stem_other` toggle a lane on the deck, and a press on a deck without stems is ignored, not refused.
- **Stems are created explicitly.** **Stem Create…** in the browser's selection and context menus produces the sidecars for the selected tracks only; it does not run Base or Detailed analysis and stays available for locked tracks. A track that has sidecars is marked in the browser, and sidecar audio lives in `.dj-stems/<track>/` with its manifests directly in `.dj-stems/`.
- **Stem creation and catalog markers are explicit:** the split graph is the only stem model now (the old in-graph `htdemucs_6s.onnx` export is gone). The six-lane separator is `htdemucs_6s_splited` — `mix+mag -> spec+wav` with Rust STFT/iSTFT, 607 ms first and 322 ms steady on the card against 41 s for the old whole graph.

## Loops in the deck

- **Loops play from a prepared copy with the seam already baked in.** A background worker decodes the loop region and its pre-roll, bakes the seam once and hands the audio callback a buffer exactly `N` frames long; the callback only swaps buffers. The online crossfade no longer shortens the loop by the seam length, so the period stays exact against the beat grid, and the first wrap already uses the baked tail. The copy is prepared for the Loop button's loop, saved pad loops, and an armed loop the playhead is about to enter; pressing a loop pad keeps a prepared copy that belongs to its loop.
- **Key lock stays continuous across the seam.** The prepared stream is fed to the stretcher as a continuous periodic stream, without resetting the vocoder on every wrap; the knock on the second pass is gone. If the background worker has not finished before the loop starts, the deck falls back to the decoder path and switches as soon as the copy arrives.
- **Snap sets every marker; quantize defers every performance action.** Snap places CUE, Start/Stop and loop edges on the grid, with both loop edges going to the first grid line ahead of the play head rather than to the nearest one; a pending loop start marker lands on the grid immediately. Quantize applies loop on/off, beat jump, cue jump and pad loop activation at the next grid boundary in the engine, for the button, keyboard and controller alike.
- **Loop memory is bounded by the existing policy.** Loops longer than the buffer budget remain on the decoder fallback; the prepared copy holds the loop the deck is about to repeat, not every saved pad at once.

## Base and Detailed analysis

- **Base runs only on Analyze.** Import and deck load place a track without measuring; **Analyze…** measures the beat grid and key, respects the DJ's analysis lock, and stores `tempo_confidence`, `key_confidence` and the key model beside the answer. A saved grid or key is the DJ's decision and is not re-measured without a forced pass.
- **The key comes from `openkeyscan3`.** The MIT 18.8 MB model runs on a Rust CQT frontend (105 bins, 24 bins per octave, 44.1 kHz) and gives 71.03 % exact / 76.87 % weighted on the official 604 GiantSteps tracks; the built-in chroma detector remains the fallback when the model is absent. Beat and key models share one ONNX Runtime environment per process.
- **Detailed Analyze sits below Analyze** in the menu and the selection/context menus. It runs Base when a track has none, then one common decode for deep-1 and the deeper pass when stems and mood are available:
  - deep-1: gated loudness, LRA, crest factor and phase counters; energy and its per-bar curve; onset density; bass punch; danceability; band balance; intro/outro ends; MFCC timbre; arousal and a clearly named valence proxy;
  - deep-2: stems from `htdemucs_6s_splited`, Duality lead/backing vocals, drum onset density, clean intro/outro flags, six-lane stem balance, and CLAP2 as the default second mood opinion. When the proxy and CLAP2 disagree the row is `uncertain`.
- **Detailed features live in the track record and the index** (additive `.djmeta` fields, no schema bump), alongside the Base columns; a missing model is never an error — the pass falls back or skips that part and says so.

## Detailed collection at scale

- **A collection pass decodes each track once and can run several jobs.** `--analyze-detailed-collection` splits preparation from the model passes (`--jobs`), with bounded per-stage queues, optional session preload (`--model-jobs`), and opt-in pooled ONNX sessions that fall back to CPU when GPU initialisation fails.
- **A batch no longer competes with the window.** Detailed collection workers run in the background and publish progress through the existing progress/state path, while the collection list fills in bounded background chunks instead of one huge page.

## Generate playlist

- **A playlist built from the measurements.** **Playlist from this…** / **Generate playlist…** opens the planner; `PlanPlaylist` filters by tempo, energy, mood, vocal share, agreement and clean ends, orders the survivors by Camelot compatibility, tempo and energy, and pins uncertain rows out of the plan.
- **A set has a first track and a closing track.** A clean first track stays first; a clean track is swapped into the closing place because that is where the clean outro is needed.
- **Preview is free; saving is explicit.** The planner previews a plan without touching the database, then saves it as an ordinary playlist through the existing playlist methods.

## Controllers: any MIDI device and ready layouts

- **MIDI is a device family, not a special case.** A MIDI controller is added with **Detect** or by hand in Settings → Controller, gets its own profile file under `<data>/hauler-dj/profiles/midi/`, and maps organs spelled `midi.ch<1..16|any>.<note|cc|pc>.<n>` or `midi.ch<n>.pb` to the same `Action` vocabulary the keyboard and F1 use. A held Shift is heard as `midi.shift+n…`, and the profile list is shared by every MIDI device.
- **132 ready layouts for real controllers** ship compiled in: 4413 bindings from the facts of Mixxx MIDI presets and from reading its controller scripts as behaviour — no GPL code or mapping file is copied; the action vocabulary and organ spelling are ours. Akai LPD8 RK is hand-mapped (84 bindings, four program banks to decks A–D, six pads to hotcues, beat jumps, loop and program-change transport).
- **Twelve Mixxx presets remain without a ready layout:** three have no `<control>` in their XML (Behringer BCR2000, DDM4000, MIDI for light) and nine use banked/table-mode JS (Novation Launchpad ×4, DJ-Tech Kontrol One, MIDI Fighter Spectra, Stanton SCS.3d/3m, Vestax VCI-100 Hile); those organs are assigned with Detect/Add.
- **The wiring defects a hand finds are fixed:** the profile picker is as wide as the longest profile name (`Reloop_Digital_Jockey_2_Interface_Edition` fits whole); a fader or encoder binding is visible after reopening the profile; **Detect** hears a live press instead of a stale port and drops the virtual `Midi Through` port; the raw port row keeps seven fields so the window can parse it.

## Controller emulator and MIDI details

- **`dj-controller-emu` is a bundled controller emulator.** It is a separate window that paints a controller picture, overlays its controls and lights on the image, and drives the same MIDI path as real hardware; 39 controllers have hotspot layouts derived from their pictures, including rebuilt DDJ-400 and DDJ-200 layouts and mappings. The window is frameless, draggable and resizable by its edges like the main shell.
- **The emulated hardware behaves like the hardware.** Long presses send the alternate MIDI note, 14-bit CC pairs send both halves, relative browser encoders send one tick per notch, the pitch fader follows the product direction (down = faster, up = slower), jog platters accelerate with rotation, and a jog touch sensor holds the platter until release. The MIDI log decodes messages and matches them to profile bindings.
- **MIDI lamps and profiles went further.** Profiles now carry lamp rules and a colour palette, drive SysEx palette/refresh/events, handle numeric position and VU lamp rules, combine 14-bit CC pairs into a level, and group output ports per controller. The profile picker is filtered to controllers that are present; Detect matches a profile from the device name and ignores the virtual `Midi Through` port.
- **Controller pad colours follow the cue colours** on colour-capable MIDI pads, and the S4/DDJ profile fixes include long-press Beat Sync enabling Sync on both decks and the Master/Beat Sync binding.

## Loading, preview and browser

- **The deck gets its track before the metadata record is written.** Grid, names, key and gain are taken off the prepared track, the deck is attached and only then are the record and library index written, so a busy disk no longer leaves a prepared track sitting at “loading”.
- **A load pressed before the list arrives waits for its row** instead of failing or loading the wrong file.
- **The preview plays at the deck's rate.** Preview files are resampled onto the engine's rate, so a 44.1 kHz file in a 48 kHz engine is 48 000 frames for one second, not the 44 100 the old path produced (8.8 % fast).

## Settings without a restart

- **Settings that can change live do.** The engine watcher applies master processing, end-warning time, preview settings, history/recent-window thresholds, diagnostics log level, next-recording folder/bit depth and deck FX session state through lock-free shared values; the UI follows the snapshot and restores deck effects on the first frame. Settings that genuinely need the audio device or controller to reopen are marked as such, and dead settings are locked with an explanation instead of pretending to work.
- **Restart only the engine when needed.** The launcher accepts a request file and restarts just the engine process (or just the controller service); the UI reconnects and asks for state without closing the window.

## Windows and packages

- **The MSVC runtime travels with the Windows package.** The four DLLs `MSVCP140.dll`, `MSVCP140_1.dll`, `VCRUNTIME140.dll` and `VCRUNTIME140_1.dll` are unpacked app-local beside `onnxruntime.dll` (from the redistributable with its licence text), and `scripts/windows-msvc-runtime.sh --check` / the dependency check now fail when they are absent. The CPU build loads out of the box; `--all` builds zip and MSI with them.
- **The video card path works on Windows by one button too.** `models/runtime.toml` now names six artifacts with `platform`, `files` and `into`: the Linux ONNX Runtime tarball, the Windows zip of the same runtime, and the four NVIDIA redistributables the CUDA provider loads (cuDNN 9.13, cuBLAS 12.9, cuRAND 10.3, CUDA Runtime 12.9), each pinned by size and SHA-256. **Beat model → Install runtime** downloads and verifies before staging, resolves the tar symlink chain, and the launcher puts the store's directories on the engine's `PATH` without `unsafe`.
- Linux packages still carry no ONNX Runtime and no NVIDIA libraries; the store / machine split is unchanged (see Requirements).

## Build and gate

- **`flacenc` is pinned to a fixed GitHub revision** with the tail-frame fix, fetched from source in the build instead of an unpinned path.
- **CI has room on disk, no debug information for the gate, and hands a failed Rust gate's reason up as annotations.**
- **The gate lost its two load-sensitive checks** (tap and grid-lines), the preview far-seek wait is deterministic, and the workspace gate runs with a clean XDG config/data pair in CI.

## Requirements

- **Linux:** the NixOS build is the tar.gz; deb, rpm and AppImage are built from the same set for other distributions. Rust 1.95, Qt 6.11.
- **Windows:** MSI and zip, with the CPU build of ONNX Runtime and the four MSVC runtime DLLs app-local. **Beat model → Install runtime** adds the CUDA build of the runtime and the four NVIDIA libraries its provider loads — cuDNN, cuBLAS, cuRAND and CUDA Runtime, about 1.7 GB of archives — into the application's own store; the driver's `nvcuda.dll` is the only thing the machine must have, and no NVIDIA library is redistributed inside the package.
- **A video card is optional, and its libraries are the machine's, not the package's.** The CUDA build of ONNX Runtime comes from the application's own store (`models/runtime.toml`, variant `gpu_cuda12`); CUDA 12 and cuDNN 9 — `libcublasLt.so.12`, `libcublas.so.12`, `libcudart.so.12`, `libcurand.so.10`, `libcudnn.so.9` — are not redistributed here (NVIDIA's licence) and must be on the machine beside the driver's `libcuda.so.1`. On NixOS `scripts/gpu-env.sh` assembles the path from the user's nixpkgs; without them the same binary measures on the CPU and the journal names the missing library.

## Known limits

- **Twelve Mixxx MIDI presets have no ready layout** (three empty XML control tables, nine banked/table-mode scripts); their organs are assigned with Detect/Add.
- **Stems are playback of existing sidecars.** A track without sidecars plays Original; a bad or missing lane is disabled rather than guessed, and sidecars are produced by **Stem Create…**, not by Detailed Analyze.
- **Detailed analysis is explicit and expensive:** deep-2 runs stems and mood on a track and can take minutes; the grid pass still measures one file at a time because the beat model session is one lock.
- **Row patches travel in a sixty-four-slot queue.** A client that stalls long enough can miss a row's numbers until the page is read again; the end-of-batch read covers sorts where the order moves, not the ones where it does not.
- **Prepared-loop fallback:** if the background loop worker has not finished before the loop starts, the first pass still uses the decoder fallback and the prepared copy takes over when it arrives; loops longer than the buffer budget never get a prepared copy.
- **One prepared loop is held at a time** — the loop the playhead is about to repeat; other armed loops are prepared when they become the next target.

## Files

- `dist/release` — the Linux tar.gz, and the files uploaded with the release.
- `dist/packages` — deb, rpm, AppImage.
- `dist/windows` — the versioned zip and the MSI.

Sizes and checksums are the assets themselves and `SHA256SUMS`, not a table here that goes stale.

## Verified

- GitHub Actions CI run **#202** on `f259715f` — `traceability coverage`, `rust gate (fmt, clippy, test)` and `qt/qml shell build + offscreen smoke`: all green.
- `cargo test --workspace` in a clean `XDG_CONFIG_HOME` / `XDG_DATA_HOME` — 229 test sets, 1520 tests, all green.
- Controller profiles: `dj-profiles` loads all 132 built-in MIDI layouts, every organ/action parses, copy/save/remove behave as built-in (`every_ready_midi_layout_loads_lists_and_copies`).
