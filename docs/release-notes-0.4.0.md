# Hauler DJ 0.4.0

**MIDI clock and Ableton Link synchronise the decks with hardware and other applications, an OSC bridge feeds lighting and visual software, and the settings window opens at once.** 0.3.5 made collection analysis incremental, added the mono main output and the waveform hand-scratch. This release adds the two external tempo sources beside the internal master deck, a non-blocking OSC output for show controllers, and removes the seconds-long freeze of the settings window.

## MIDI clock (DJP-SYNC-006)

- **MIDI clock in both directions.** Settings → MIDI clock (`[midi_clock]` in `config.toml`): `enabled`, `mode` (`off`, `master`, `slave`), `output_port`, `input_port`, `input_clock_only` and `offset_ms` (−100…100 ms). In `master` the engine sends 24 PPQN ticks, Start/Stop/Continue and song position from the beat timeline of the leader deck (an explicit MASTER deck, otherwise the loudest playing deck with a grid). In `slave` the incoming clock leads every deck with sync on and the deck MASTER flags are put down and locked in the window; deck SYNC still decides which deck follows. Settings apply live without an engine restart.
- **Ports survive replugging and silence.** The non-real-time worker rechecks the open port against the system's MIDI list every 500 ms and reopens it when it returns; an input that has been quiet for 250 ms is treated as lost, and the decks hold their last tempo without jumping back to the internal master. When the clock returns the tempo is acquired smoothly (at most 0.5 %/s, beat jump only after 0.5 s of lock). A fresh input connection gets a grace period before its first tick is expected, and the running transport is kept across an input reconnect.
- **Clock-only input for devices that send no transport.** With `input_clock_only = true` the input follows `Clock` ticks and ignores Start/Stop/Continue and song position (the tracker assumes the transport is running); the outgoing master clock is not affected.
- **MIDI Sync block in the strip.** Between the FX sections, visible while the feature is enabled: the `MIDI Sync` badge (SVG, click opens Settings → MIDI clock), our `MASTER`/`SYNC` buttons and the state line (BPM, input lost/stopped, jitter and gaps on hover). Pressing a lit button turns the mode off.

## Ableton Link (D15, DJP-SYNC-007)

- **Ableton Link as the second external tempo source.** Settings → Ableton Link (`[link]`): `enabled`, `mode` (`off`, `master`, `sync`), `start_stop_sync` and `quantum` (1/4/8/16 beats, clamped 0.25…64). `master` publishes the leader's tempo and beat into the Link session; `sync` follows the incoming Link session, and with `peers = 0` the state is `Lost`, the decks hold their last tempo. `start_stop_sync` is off by default: only tempo and phase are shared, and the decks are never started or stopped by Link. Changes apply live.
- **One external leader, two outgoing paths allowed.** `midi_clock.mode = "slave"` together with `link.mode = "sync"` is refused by the config; MIDI master and Link master may run together. While either external leader drives the decks, the deck MASTER buttons are locked.
- **Ableton Link block in the top strip.** The header composes the word "Ableton" with the official Link button art (click opens Settings → Ableton Link), followed by our `MASTER`/`SYNC` buttons and the state line (BPM, peers, Locked/Lost/Stopped); the settings row shows Enabled/Disabled in words. Two SuperCollider peers (`scripts/supercollider/ableton_link_master.scd` and `ableton_link_sync.scd`) are included for checking MASTER and SYNC by hand.
- **Ableton Link is built into the normal engine build.** `dj-build`, `scripts/ui.sh`, `scripts/release.sh`, `scripts/linux-packages.sh` and the engine-building check scripts pass `--features link` whenever the licensed SDK is found (`LINK_SDK_DIR` or `tmp/ableton-link`) on Linux/macOS; a build without the SDK stays the stub that never touches the network and reports "Ableton Link is not built into this binary" in the block. The Link session is enabled only with `enabled = true` and `mode = master|sync` — then the engine listens on the Link UDP port 20808.

## OSC bridge (D17)

- **Show lighting and visuals over OSC.** Settings → OSC (`[osc]`): `enabled` (off by default — no socket is opened), `delivery` (`unicast` or `broadcast`), `address`, `port` (7700), `rate_hz` (30–60), `source` (`master` = what the room hears, after faders, EQ, FX, limiter and mono sum; `pre_master` = the summed bus before the master gain and limiter), `bpm_source` (`master` leader or loudest playing deck, `loudest` always the loudest playing deck) and the six message paths (`[osc.paths]`, defaults `/audio/low`, `/audio/mid`, `/audio/high`, `/audio/energy`, `/audio/beat`, `/audio/bpm`).
- **Messages:** `low`/`mid`/`high`/`energy` are floats 0…1 (RMS bands split at 200 Hz / 4 kHz, overall RMS; attack 20 ms, release 150 ms) at the configured rate; `beat` is an event `Int(1)` on each beat and `Int(0)` about 20 ms later; `bpm` is the raw tempo as a float and `0.0` while nothing plays. The audio callback only writes the master into a lock-free ring and updates atomics — band filtering, smoothing and the UDP socket live in the separate non-real-time `dj-osc` thread.

## Settings window

- **Opens at once.** The settings window used to freeze the shell for about 2.3 s on first open (its stall watchdog measured 2270 ms): all eighteen pages were built at once, every row started a process to read its key, and the master preset bar was built once per page. Pages are now built the first time they are opened, the engine's config is read in one process into a snapshot (`dj-engine --dump-config`), a change reloads only the rows showing that value, machine facts (outputs, device shape, routes, MIDI ports, cue ownership) are kept for two seconds, and PresetBar/KeyboardPage exist only on their own page. Measured: the first open no longer stalls, and the whole `--settings-window-check` run spawned 95 processes instead of 10 580.
- **Unset settings show the engine's own default.** A key absent from `config.toml` is drawn with the engine default instead of the bottom of the field or the first list item: OSC port 7700, address 127.0.0.1, message paths `/audio/…`, preview volume −12 dB. Reading the window writes nothing to the file.

## Requirements

- **Linux:** the NixOS build is the tar.gz; deb, rpm and AppImage are built from the same set for other distributions. Rust 1.95, Qt 6.11.
- **Windows:** MSI and the versioned zip, with the CPU build of ONNX Runtime and the four MSVC runtime DLLs app-local. **Beat model → Install runtime** adds the CUDA runtime and its four NVIDIA libraries into the application's own store; the driver's `nvcuda.dll` is the only thing the machine must have and no NVIDIA library is redistributed inside the package.
- **A video card is optional.** Without the CUDA libraries the same binary measures on the CPU; on NixOS `scripts/gpu-env.sh` assembles the library path.
- **Ableton Link needs its licensed SDK at build time.** The SDK sources are not in the repository; the normal build links them statically into the engine when the checkout is present (`tmp/ableton-link` or `LINK_SDK_DIR`; Asio comes from the dev shell). A build made without the SDK carries the stub instead.

## Known limits

- **Prepared-loop handover happens at a loop boundary.** If the background worker has not finished before the first wrap, that wrap stays on the decoder and the prepared copy takes over at a later wrap; loops longer than the buffer budget never get a prepared copy. One prepared loop is held at a time.
- **The Windows build is unsigned**, so SmartScreen shows "More info → Run anyway".
- **`dj-live-probe` scheduling policy is Linux-specific.** Windows and macOS apply the requested priorities through their own calls, but the diagnostic report can still show `policy = "unknown"` there.
- **One external leader at a time.** MIDI clock `slave` and Ableton Link `sync` cannot both drive the decks; both outgoing `master` modes may run together. In `slave`/`sync` the deck MASTER buttons are locked, and a lost clock or Link session holds the last tempo instead of falling back to the internal master.
- **Ableton Link live peers are checked by hand.** The native SDK build, unit tests and synthetic sync tests are in the gate; discovery with Ableton Live or another Link application on the LAN and the aggressiveness of `force_beat_at_time` with real peers are stand checks. The engine listens on UDP 20808 only with a Link-capable build and `enabled = true` with `mode = master|sync`; with `mode = off` the block is shown but no session is opened.
- **The OSC bridge is send-only.** It reports audio state out and has no feedback or control input; `broadcast` is IPv4; QLC+ Auto Detect still wants a hand check on the stand.

## Files

- `dist/release` — the Linux tar.gz and the files uploaded with the release.
- `dist/packages` — deb, rpm, AppImage.
- `dist/windows` — the versioned zip and the MSI.

Sizes and checksums are the assets themselves and `SHA256SUMS`, not a table here that goes stale.

## Verified

- `cargo test --workspace --no-fail-fast` with clean `XDG_CONFIG_HOME`/`XDG_DATA_HOME` — 241 test sets, 1605 tests, all passed.
- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `scripts/check-docs.sh` — green.
- GitHub Actions run #228 on `3edbd7b2` — all three jobs green (rust gate, shell build + offscreen smoke, traceability coverage).
- `scripts/ui.sh --smoke` — passed; `--settings-defaults-check`, `--master-page-check`, `--settings-check`, `--device-use-check`, `--profile-use-check` passed; `--midi-clock-check` with `[midi_clock] enabled=true` and `[link] enabled=true` passed, including deck MASTER locked in MIDI slave mode and in Ableton Link sync.
