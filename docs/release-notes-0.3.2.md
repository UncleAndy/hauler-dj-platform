# Hauler DJ 0.3.2

**The beat model runs on the video card, in the same build that runs without one; the key no longer waits behind the
grid; and the list stops moving under the DJ's hand.** 0.3.1 closed the effect catalogue. This release is about the
machinery underneath: where the measurement runs, in what order, and what the window does while it runs.

## The beat model on the video card

- **One runtime, one build, the provider chosen at run time.** ONNX Runtime 1.32.0 with the CUDA 12 provider is pinned in
  `models/runtime.toml` and installed into the application's own store by `scripts/ort-runtime.sh`; the engine asks for
  CUDA when there is a card and the libraries it needs, and measures on the CPU when there is not. No second build, no
  separate artifact per card: the CUDA kernels in this runtime cover sm_70 … sm_121.
- **`DJ_BEATMODEL` says which way to try** — `auto` (the default), `cuda`, `cpu` or `off` — and the journal names the
  device it settled on: `beat model ready: full (MIT) — device cuda`.
- **A refused card says why.** The old message named the build; the new one names the library and the reason the
  provider would not load, which is the difference between an hour and a minute.
- **A failure during a run costs nothing.** A session that fails on the card falls back to the CPU and the grid still
  lands; the CUDA session no longer doubles its arena, so a large collection does not run out of video memory on the
  second file.
- **The installed runtime wins.** A copy of `libonnxruntime.so` lying beside the engine no longer shadows the store's
  build, which is what made a machine with the CUDA runtime installed keep measuring on the CPU.
- **The dev shell carries the libraries the provider loads** (CUDA runtime, cuBLAS, cuRAND, cuDNN, the driver's own
  `/run/opengl-driver/lib`), so `nix develop` is enough to use the card.
- **Windows gets the same thing by one button.** `models/runtime.toml` describes the archives per platform — the Linux
  tarball, the Windows zip, and the four NVIDIA redistributables — and **Beat model → Install runtime** unpacks what
  this platform needs into the store, verifying each archive by size and SHA-256 before a single DLL is written. The
  provider then finds its libraries because the launcher starts the engine with those directories on its `PATH` — the
  Windows counterpart of `LD_LIBRARY_PATH`, set for the child because the loader reads it before the engine can say a
  word.

## Analysis: the key and the grid in two queues

- **The key never needed the model.** Measured here on a six-minute 44.1 kHz track: the grid spends 3.4 s building the
  mel spectrogram and 9.6 s in the model on the CPU, the key 5.1 s of pure arithmetic with no model at all. Run as one
  queue, a file's key always trailed its grid, and every worker queued behind the model.
- **Two queues, but only where they buy something:** with **Run in parallel** ticked and more than one file, the grid
  pass takes a quarter of the cores (more only queue behind the model) and the key pass takes the rest. One file, or
  one at a time, keeps the old path — grid then key, in order.
- **Keys land while the grids are still grinding:** three files in parallel, the keys at 4.2 s each, all written while
  the grids stood at 10.6, 20.3 and 29.9 s.
- **The progress carries both counts** (`grids`, `keys` beside `done`), so a window can say which half is behind.

## The list under a batch

- **A measured row arrives as a patch**, not as a new page: tempo, its trend, the key and the length reach the cells as
  each file lands, and the list is no longer replaced once per measured track — the twitch the DJ saw while a batch ran.
- **The end of a batch puts the window on the rows he chose.** The cursor's row goes to the middle; when it is on
  another page (a list hands one page at a time) the offset he left is restored; the beginning of the list is never
  one of the answers. Measured on the six-hundred-row battery with the window wheeled away to 9000 px and the cursor on
  row 300: after the batch the window stood at 5395 px — the cursor's row — where before it stood at 0.
- **When the order cannot move, the list is not read at all.** Sorted by artist, album or title — or in a playlist,
  which is the DJ's own order — nothing the batch writes can move a row, so the rows in hand take the numbers
  (`foldRows`) and the window is left exactly where it is. Sorted by tempo, key or length the rows must move, and the
  page is read as before.
- **A reset is not a scroll:** the offset is no longer remembered from the moment Qt parks a replaced list at the top,
  which is what sent the window to the beginning at the end of a batch.

## The browser and the mixer

- **The search field takes the click and keeps the keys.** Arrows walk the list under the search without the focus
  running away, and `Ctrl+End` belongs to the shell, not to the field.
- **The playlist's insert plate scrolls with the list**, and a row carried to the edge of the window scrolls it, so a
  track can be dropped anywhere without the list being scrolled by hand first.
- **Two layout defects the checks found are fixed:** the master knob stands on the line of the channel gain knobs again,
  and `snap`/`quant` hang ten pixels below the knob block instead of onto the headphone mix.

## The gate and the CI

- **The gate walks every step and names every red.** `check.sh`, the Rust gates and the battery no longer stop at the
  first failure: a red step is reported with its exit code and the run goes on, so one report carries the whole list.
- **Six deck checks and a few others were brought to the contract the product now has** — the grid in a check is
  measured by the deck (`analyzeTempo`) instead of written, and the fixtures an analysis writes keep their own
  fingerprint.
- **Eight checks are out of the gate by the owner's decision** (settings-window, lock, playlist, transport, scenario,
  load-busy, selection, loop): they are red in the series and green on their own, and their code and flags stay for the
  day they are taken up again.
- **CI is fixed, and the cause was the checkout, not a test.** The rust job had been red since 6 December:
  `actions/checkout` fetches no submodules, so `dj-airwindows-sys` stopped at
  `verbity.cpp: fatal error: Verbity.h: No such file or directory` before anything ran — and the job reported it as two
  reds, clippy and the tests, because both compile the same tree. Both jobs that enter the dev shell now take the
  submodules. Proven on a clean clone: without them it ends `2 red: clippy, tests`; with
  `git submodule update --init --recursive` the same clone ends `fmt, clippy and the workspace tests are clean`.
  The first push after this release is what turns the badge green — this tree could not run the runner itself.

## Requirements

- **Linux:** the NixOS build is the tar.gz; deb, rpm and AppImage are built from the same set for other distributions.
  Rust 1.95, Qt 6.11.
- **A video card is optional, and its libraries are the machine's, not the package's.** The CUDA build of ONNX
  Runtime comes from the application's own store (`models/runtime.toml`, variant `gpu_cuda12`); CUDA 12 and cuDNN 9 —
  `libcublasLt.so.12`, `libcublas.so.12`, `libcudart.so.12`, `libcurand.so.10`, `libcudnn.so.9` — are not redistributed
  here (NVIDIA's licence) and must be on the machine beside the driver's `libcuda.so.1`. On NixOS `scripts/gpu-env.sh`
  assembles the path from the user's nixpkgs; on other distributions the CUDA runtime packages put it where the loader
  looks. Without them the same binary measures on the CPU, and the journal names the library it wanted. The Linux
  packages carry no ONNX Runtime at all, only the description in `models/runtime.toml`.
- **Windows:** MSI and zip, as before, with the CPU build of ONNX Runtime inside the package, so the model measures out
  of the box. **Beat model → Install runtime** adds the CUDA build of the runtime and the four NVIDIA libraries its
  provider loads — cuDNN, cuBLAS, cuRAND, CUDA Runtime, about 1.7 GB of archives — into the application's own store;
  with them the measurement goes to the card, without them it stays on the CPU and the journal names what is missing.
  The driver's own `nvcuda.dll` is the only thing the machine must have for it, and no NVIDIA library is redistributed
  inside the package.

## Known limits

- **The grid pass still measures one file at a time.** The mel spectrogram and the model share one lock (the model is
  one session and `Session::run` takes it exclusively), so the keys run beside the grids but the grids do not run beside
  each other yet.
- **The tap check is load-sensitive.** It passed three runs out of three on its own stand, and failed once inside a
  loaded gate run — 111.13 BPM against the hand's 111.94, where the threshold is 0.6 %.
- **Row patches travel in a sixty-four-slot queue.** A client that stalls for long enough can miss a row's numbers until
  the page is read again; the end-of-batch read covers the sorts where the order moves, not the ones where it does not.

## Files

- `dist/release` — the Linux tar.gz, and the files uploaded with the release.
- `dist/packages` — deb, rpm, AppImage.
- `dist/windows` — the zip and the MSI.

Sizes and checksums are the assets themselves and `SHA256SUMS`, not a table here that goes stale.

## Verified

- **The Rust gate**: fixtures, `cargo fmt --check`, `clippy --workspace --all-targets -D warnings` and
  `cargo test --workspace` — 211 test sets, 1339 tests green — and the document traceability check.
- **The window against a live engine** (offscreen, null sink, this tree): `check.sh` passes all twelve steps and the
  battery all sixty calls, with 673 witness lines in the log — the search field taking the click, the grid measured by
  the deck, the key measured where the product measures it, the collection's page and the list standing still through a
  six-hundred-row batch, the restored row in the middle, the window on the rows the DJ chose at the end of that batch,
  the master's curve outliving a restart, the cue hardware keeping its two knobs.
- **The measurement numbers in these notes** were taken on this tree with the model on the CPU: decode 106 ms, resample
  0.5–0.7 s, mel 3.4–3.8 s, model 9.6 s for a six-minute track, key 5.1 s.
- **The card itself is measured by the engine's own journal** (`device cuda`), on the machine that has one; this tree's
  runs take the CPU path.
