# DJ Platform

An independent DJ platform for Linux/NixOS, built to reach practical functional parity with
Traktor Pro 4 through our own engine, our own UI and our own effects — no Traktor, Native
Instruments or Mixxx code, graphics, samples or firmware are used or copied.

**Status: R0 demo works and is closed — A00–A08 and A11–A14 are closed.** Two decks play through the engine,
the mixer has channel strips with a gain pointer on the meter, a crossfader with four laws and a
master knob with its own coloured meter; waveforms zoom to 400×, and cue points and loops survive a
restart because they are written next to the music (`.djmeta`). The engine talks to the UI over a
unix socket; the UI is a separate process by design (ADR-003). Three-band EQ is done (A14) — low, mid
and high on every channel. Next: the S4 MK3 controller skeleton (A09), which needs the hardware on the
desk; the R0 demo itself is closed with its evidence in `docs/qa/evidence/A13/summary.md`.

| Area | State |
|---|---|
| Specification / plan / backlog | `DJ_Platform_TZ_v0.1_RU.md`, `DJ_Platform_Implementation_Plan_v0.1_RU.md`, `DJ_Platform_Initial_Backlog_v0.1.yaml` |
| Rust workspace | 13 crates: boundaries, owners and lint rules fixed |
| Engine core (A01) | `dj-domain` contracts, bounded queue, sample-accurate scheduler, offline render, RT guards |
| Media (A02) | `dj-codec`: WAV/FLAC/MP3/Vorbis decode, exact seek, bounded prefetch; PCM cache for lossy formats (ADR-0008) |
| Decks (A03) | `dj-deck`: transport, sample-exact loop, eight hotcues, display state; `dj-headless mix` renders two decks to WAV |
| Mixer (A04) | `dj-mixer`: channel strips, crossfader laws, master limiter, peak/RMS meters, cue bus; `--cue-out` writes the headphone bus |
| Bridge (A06) | `dj-bridge`: framed `command-v1`/`state-v1` over a Unix socket; `dj-engine` applies commands at their sample and publishes state at display rate |
| Audio backend (A05) | `dj-audio-io`: CPAL 0.18 with the PipeWire backend on Linux (ADR-002), ALSA fallback, measured callback timing |
| Waveforms (A07) | `dj-analysis` + `WaveformPainter`: envelope with its own cache, zoom 1…400×, smoothing as a function of zoom |
| Storage (A08) | `dj-library`: `.djmeta/<file>.json` next to the music, a mirror for read-only volumes, SQLite index built from it; `dj-session`: atomic session with backup and migrations |
| Qt 6 / QML shell | decks, mixer, browser, waveform strip; meters, master section, curve buttons; runs headless (`--smoke`) |
| QA (A11) | golden audio fixtures under a `sha256` manifest, traceability with teeth, agent contracts |
| Build environment | `flake.nix` + `flake.lock` + `rust-toolchain.toml` (Rust 1.95.0, Qt 6.11.2) |
| CI | fixtures, fmt, clippy `-D warnings`, tests, toolchain pin, QML smoke, requirement coverage |

## Demo (R0)

```bash
nix develop                                   # Rust 1.95.0, Qt 6.11.2, CMake
bash scripts/check.sh                         # fixtures, fmt, clippy, tests, traceability, UI smoke

# Two decks through the real engine, no sound card needed:
bash scripts/ui.sh --engine-check             # loads a track, plays it, checks the snapshot

# With your own files and a real device:
cargo run -p dj-engine -- --device default_output &
bash scripts/ui.sh                            # the window connects to the engine's socket
```

Load a track with the deck's Load button or its hotkey — a double click in the browser does nothing
by design, and a playing deck refuses a track instead of cutting it. Cue points and loops are written
to `.djmeta/<file name>.json` beside the music, so copying a folder takes the work with it; delete the
SQLite index and a rescan brings every cue back.

A headless run is byte-for-byte reproducible, which is what makes the fixtures below mean something:

```bash
cargo run -p dj-headless -- sine --frames 48000 --out take.wav
```

## Architecture

```text
 Qt/QML UI  ──►  UI bridge / command gateway  ──►  bounded RT command queue
     ▲                                                      │
     │                                                      ▼
     │                                        audio engine (RT thread, fixed blocks)
     │                                                      │
     └──── read-only snapshot: revision, sample clock ◄──────┤
                                                            ├──► audio device adapter
 MIDI/HID controllers ──► controller service ──► gateway     │      (ALSA / PipeWire)
                                                            └──► recording ring ─► writer
 media workers (decode, prefetch) ──► PCM ring ──► engine
 analysis workers ──► waveform/cache ──► UI      storage workers ──► SQLite
```

The audio callback never allocates, locks, logs, touches disk/network, calls Qt or runs ML. State
changes reach the engine only as typed commands with an ack; the UI renders engine snapshots and
never treats its own optimistic state as confirmation. See `docs/architecture/rt-contract.md`.

## Stack

| Layer | Choice |
|---|---|
| Core, DSP, state | Rust stable 1.95.0, Cargo workspace, edition 2024 |
| UI | Qt 6.11.2 + QML + Qt Quick, separate from DSP |
| Bridge | separate UI process over a versioned local protocol (`command-v1`/`state-v1`), ADR-003 |
| Audio backend | CPAL vs native PipeWire/JACK — decision pending (ADR-002) |
| Decoders | Symphonia (WAV/FLAC first; MP3 after license review) |
| Storage | SQLite in WAL mode, versioned migrations |
| Build | Nix flake (NixOS 26.05), CMake + Ninja for the Qt part |

## Layout

```text
Cargo.toml            rust workspace (crates/*, apps/dj-headless, apps/dj-cli)
CMakeLists.txt        native build entry point (apps/dj-ui)
flake.nix             dev shell: rust, qt6, cmake, alsa/pipewire/openssl, bindgen config
scripts/check.sh      full local gate (rust + docs + UI smoke)
scripts/ui.sh         build and run the Qt/QML shell
apps/dj-ui            Qt/C++ shell + QML (not a cargo member)
apps/dj-headless      offline renderer / scenario runner (scaffold)
apps/dj-cli           collection and diagnostics CLI (scaffold)
crates/               13 domain crates, see docs/architecture/crate-map.md
schemas/              protocol JSON schemas (empty until A01)
docs/                 architecture, ADR, requirements, QA evidence, agent rules
assets/, benchmarks/  own graphics/audio only; measurement scripts and results
```

## Requirements

- Linux x86_64; the supported build host is NixOS 26.05 with flakes enabled.
- The priority controls below also cover Windows and macOS; this only describes the runtime permissions,
  not the currently supported build-host matrix.
- No network needed at runtime (DJP-ENV-004); Nix needs it for the first environment build.
- Wayland and X11 are separate test targets; the shell is verified with the offscreen platform in CI.

## Real-time priority (audio, engine workers, UI)

The engine and the UI apply their own scheduling priorities from `~/.config/hauler-dj/config.toml`
(`%APPDATA%\hauler-dj\config.toml` on Windows). The settings are:

| Setting | Default | Values / recommended value | What it controls |
|---|---|---|---|
| `realtime.priority` | 20 | 1–95; recommended 20–30 | Real-time class/priority of the audio callback thread |
| `realtime.engine_priority` | `below_normal` | `idle`, `below_normal`, `normal`, `above_normal`, `high`; recommended `below_normal` (`idle` on a busy machine) | Every engine thread except the audio callback: decoding, analysis, prefetch, I/O |
| `realtime.ui_priority` | `normal` | Same values; recommended `normal` (`below_normal` on a busy machine) | The UI process; passed by the launcher |
| `realtime.require` | false | `true` / `false` | `true`: refuse to start if the **audio thread** does not get the requested real-time policy; `false`: warn and continue |

Example:

```toml
[realtime]
priority = 20
require = false
engine_priority = "below_normal"
ui_priority = "normal"
```

`realtime.priority` and `realtime.engine_priority` take effect after **Restart engine**;
`realtime.ui_priority` takes effect after the UI is restarted. The non-audio engine threads never
need real-time privileges at the default `below_normal`; the UI at `normal` needs none either.
`above_normal`/`high` on Unix require an additional nice/`CAP_SYS_NICE` privilege and are optional.

### Linux

The kernel grants real-time scheduling to a user process only through `RLIMIT_RTPRIO`
(`ulimit -r`) or `CAP_SYS_NICE`. The application requests `SCHED_FIFO` itself on the audio thread;
you only need to grant the limit once. Check the current session after logging in:

```bash
ulimit -r        # must be at least realtime.priority (20 by default), not 0
id -nG           # the user must be in the group named below (audio)
```

If `ulimit -r` is 0, use the instructions for your distribution below, then **log out and log in
again** (PAM limits are applied at login, not to the already running session). `realtime.require =
true` turns a missing limit into a refusal to start; the engine log then says `permission denied`.

#### NixOS (flake, recommended)

The repository exports the NixOS module `nixosModules.dj-audio-rt`. It is not part of nixpkgs and is
not active until it is imported into the **system** configuration (`/etc/nixos`, which may be a
symlink to your NixOS configuration directory). In the system `flake.nix`:

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

    hauler-dj = {
      url = "path:/path/to/Hauler-DJ-Platform";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = { self, nixpkgs, hauler-dj, ... }: {
    nixosConfigurations.<hostname> = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        ./configuration.nix
        hauler-dj.nixosModules.dj-audio-rt
      ];
    };
  };
}
```

In `configuration.nix` (or any module of that host):

```nix
{
  services.dj-audio-rt = {
    enable = true;
    realtimePriority = 20;      # must be >= realtime.priority in config.toml
    memlockUnlimited = true;
  };

  users.users.<username>.extraGroups = [ "audio" ];
}
```

Rebuild and log in again:

```bash
sudo nixos-rebuild switch --flake /etc/nixos#<hostname>
# log out completely, log in again, open a new terminal:
ulimit -r        # should now be at least 20
```

If your NixOS configuration does not use flakes, do not add the `hauler-dj` input; put the same
settings directly in `/etc/nixos/configuration.nix`:

```nix
{
  security.rtkit.enable = true;
  security.pam.loginLimits = [
    { domain = "@audio"; item = "rtprio"; value = "20"; type = "-"; }
    { domain = "@audio"; item = "memlock"; value = "unlimited"; type = "-"; }
  ];
  users.users.<username>.extraGroups = [ "audio" ];
}
```

and run `sudo nixos-rebuild switch`, then log in again.

#### Debian, Ubuntu, Linux Mint, Pop!_OS

Create the limit file, add the user to the `audio` group, and log in again:

```bash
sudo groupadd -f audio
sudo usermod -aG audio "$USER"
sudo tee /etc/security/limits.d/95-hauler-dj.conf >/dev/null <<'EOF'
@audio - rtprio 20
@audio - memlock unlimited
EOF
# log out and log in again
ulimit -r
```

If you do not want to use a group, use `$USER - rtprio 20` instead of `@audio - rtprio 20`.
Make sure PAM limits are enabled in the login stack (the default on these distributions includes
`pam_limits.so`; if `ulimit -r` stays 0 after a fresh login, check `/etc/pam.d/common-session` and
`/etc/pam.d/login`).

#### Fedora, RHEL, Rocky Linux, AlmaLinux, openSUSE/SLES

The `audio` group may not exist on a minimal installation; create it if needed:

```bash
sudo groupadd -f audio
sudo usermod -aG audio "$USER"
sudo tee /etc/security/limits.d/95-hauler-dj.conf >/dev/null <<'EOF'
@audio - rtprio 20
@audio - memlock unlimited
EOF
# log out and log in again
ulimit -r
```

On systems with SELinux or a minimal login manager, verify after re-login that `id -nG` contains
`audio` and `ulimit -r` is at least 20. The `pam_limits.so` module is part of the default PAM stack.

#### Arch Linux, Manjaro, EndeavourOS, CachyOS

```bash
sudo usermod -aG audio "$USER"
sudo tee /etc/security/limits.d/95-hauler-dj.conf >/dev/null <<'EOF'
@audio - rtprio 20
@audio - memlock unlimited
EOF
# log out and log in again
ulimit -r
```

The `audio` group and `pam_limits.so` are supplied by the default Arch installation. Only the group
membership and the limits file are needed.

#### Other Linux distributions

Any distribution with PAM `pam_limits` works the same way: create a group containing the user (or
name the user directly), add `- rtprio 20` and optionally `- memlock unlimited` for that group/user
in `/etc/security/limits.d/` (or `/etc/security/limits.conf`), and log in again. Confirm with
`ulimit -r` in a new session. If your session is started without PAM limits, the fallback is to
start the process with an already granted capability (for example a systemd service with
`AmbientCapabilities=CAP_SYS_NICE`), not to run the whole application under `chrt -f`: a
process-wide `chrt` would give FIFO priority to all engine threads and the UI, defeating the
separation between the three priority levels.

### Windows

No administrator rights or system-wide configuration are normally required:

- The audio callback requests the MMCSS `Pro Audio` class through
  `AvSetMmThreadCharacteristicsW`. `realtime.priority` maps to `AvSetMmThreadPriority`: 1–19 =
  normal, 20–49 = high, 50+ = critical. Recommended is 20–30.
- The rest of the engine and the UI use Windows process priority classes from
  `realtime.engine_priority` / `realtime.ui_priority` (`Idle`, `Below normal`, `Normal`, `Above
  normal`, `High`).
- Keep the **Windows Audio** service (`Audiosrv`) running. `realtime.require = true` makes the
  engine refuse to start when MMCSS cannot be registered; with `false` it logs a warning and runs
  without real-time audio.
- No registry edits or `setcap`-like tools are needed. Changes to `realtime.*` take effect after
  restarting the engine / UI as noted above.

### macOS

No system-wide priority configuration is normally required:

- The audio callback requests Mach `THREAD_TIME_CONSTRAINT_POLICY` through `thread_policy_set`.
  The numeric `realtime.priority` is validated (1–95), but Mach has no FIFO priority scale; the
  policy is real-time time-constraint scheduling. Recommended is 20.
- `realtime.engine_priority` and `realtime.ui_priority` map to nice values 19/10/0/-5/-10.
  `above_normal` and `high` need administrator/root privileges for negative nice; the defaults
  (`below_normal`, `normal`) work without any changes.
- If `realtime.require = true` and the OS refuses the time-constraint policy, the engine refuses to
  start and logs the error; with `false` it warns and keeps running. Check the engine log for
  `audio thread real-time priority ... applied` vs `was not granted`.

### Verifying the result

After starting the launcher/engine, look at the engine log (stderr or
`~/.local/share/hauler-dj/logs/dj-engine.log`, `%LOCALAPPDATA%\hauler-dj\logs\dj-engine.log` on
Windows):

```text
audio thread real-time priority 20 applied
```

If instead it says `was not granted: permission denied` (Linux) or `was not granted: OS error ...`,
the system limit/policy above is missing; `realtime.require = false` is the warning-only fallback.
On Linux `ulimit -r` in the same terminal that launches `cargo run` must be at least
`realtime.priority`; launching from the project directory through `cargo run` works exactly like
launching the built binary because child processes inherit the session limit.

## Quickstart

```bash
nix develop                  # enters the pinned shell (rust 1.95.0, qt 6.11.2, cmake)
bash scripts/check.sh        # fmt, clippy, tests, toolchain pin, traceability, QML smoke
bash scripts/ui.sh           # build and open the two-deck window (needs a display and an engine)
bash scripts/ui.sh --smoke   # build, load QML offscreen, fail on any Qt warning
bash scripts/ui.sh --engine-check  # run a real engine and a real UI: Play and Cue must be acked
cargo run -p dj-audio-probe  # what CPAL sees on this machine (audio backend evidence, ADR-002)

# The engine on a real device for a minute, then the timing report as JSON.
# --autoplay matters: without it the decks are paused and every level reads zero, which measures
# the clock but says nothing about the output path.
cargo run --release -p dj-engine -- --device default_output --seconds 60 --autoplay > engine-report.json
cargo run -p dj-engine -- --null-sink --seconds 5 --autoplay   # the same graph, no sound card

# A01: render without a sound card and inspect the result
cargo run -p dj-headless -- sine --frames 48000 --measure --out /tmp/tone.wav
cargo run -p dj-headless -- scenario --file apps/dj-headless/tests/scenarios/play-stop.json
```

`dj-headless` prints a JSON report: exact frame count, peak/RMS, the sample at which each command
was applied, and — with `--measure` — p50/p99/max of the callback. Scenario files are JSON
(`{"frames": 4800, "commands": [{"at": 1000, "command": {"Play": {"deck": "A", "enabled": true}}}]}`);
the format is documented in `apps/dj-headless/src/scenario.rs`.

`nix develop` exports `CARGO_TARGET_DIR` to `~/.cache/dj-platform-target` so build artifacts stay
out of the checkout, and `scripts/ui.sh` builds in `~/.cache/dj-platform-ui-build` for the same
reason — a CMake cache belongs to the absolute path it was created for, so a shared checkout with a
repository-local `build/` fails with "the source ... does not match the source ... used to generate
cache". `BUILD_DIR=/path` overrides it; a cache configured for another checkout is discarded and
rebuilt rather than reported as a CMake error. `direnv allow` picks the shell up automatically
(`.envrc`).

On NixOS there is no `/usr/bin/env`, so invoke the scripts as `bash scripts/check.sh` — the
`#!/usr/bin/env bash` shebang is kept for the CI runners, where that path does exist.

## Documentation

- `docs/README.md` — document map and what is deliberately missing.
- `docs/architecture/crate-map.md` — crate ownership, planned crates, dependency rules.
- `docs/architecture/rt-contract.md` — the real-time rules and how they are verified.
- `docs/adr/` — license (0001), audio backend (0002), UI bridge (0003): all `accepted`.
- `docs/qa/evidence/A01/` — the deterministic render, the RT guards and the first block timings.
- `docs/qa/evidence/A02/` — decode speed, load-to-ready and seek measurements per format.
- `docs/qa/evidence/A03/` — two decks mixed headlessly, loop and hotcue boundaries.
- `docs/qa/evidence/A04/` — crossfader and cue routing measured from the rendered WAVs.
- `docs/requirements/traceability.csv` — every `DJP-*` requirement with an owning role.
- `docs/agents/AGENTS.md` — mandatory rules for AI agents working in this repository.
- `docs/qa/evidence/` — actual command output per task; `docs/qa/reference-rig.md` — test rig.

## License

Dual-licensed under **MIT OR Apache-2.0**, at your option: `LICENSE` (pointer), `LICENSE-MIT`,
`LICENSE-APACHE`; contributions are accepted under the same dual terms.

The policy is recorded in `docs/adr/0001-license.md` (accepted): GPL/AGPL dependencies are excluded
(so Encdr and Ableton Link are out), LGPL components (Qt, ALSA) only through dynamic linking with the
usual notices. Third-party inventory: `THIRD_PARTY.md`.

## Ableton Link Integration & Licensing (draft)

~~Hauler DJ Platform supports optional integration with **Ableton Link** for tempo and beat synchronization with compatible applications and devices.~~

Hauler DJ Platform is developing optional integration with Ableton Link for tempo and beat synchronization with compatible applications and devices.

**Important licensing notice:**

- **Hauler DJ Platform**, including its original Ableton Link integration code, is licensed under **MIT OR Apache-2.0**.
- **Ableton Link** is third-party software developed by Ableton AG and is subject to its own separate licensing terms. It is **not covered by the MIT or Apache-2.0 licenses** of this project.
- The Ableton Link source code is not copied into or redistributed as part of this repository. Instead, it is referenced through a Git submodule pointing to the official [Ableton Link repository](https://github.com/Ableton/link).
- Any use, modification, or redistribution of Ableton Link, including distribution of binaries incorporating it, must comply with the applicable Ableton Link license or a separate agreement with Ableton.
- Any separate license agreement granted to the maintainers of Hauler DJ Platform does **not automatically grant the same rights** to third-party developers, distributors, or forks.

For further information about Ableton Link licensing, please refer to the [official Ableton Link repository](https://github.com/Ableton/link) or contact Ableton directly.

**Ableton Link remains the intellectual property of Ableton AG.**