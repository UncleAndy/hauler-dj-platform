# Hauler DJ 0.3.0

**A second controller, a recording of the master, and a playlist that mixes itself.** 0.2.0 wired the S4 MK3; this
release makes the panel a *family*: the Traktor Kontrol F1 is driven key by key, and either controller is described by a
profile file instead of by compiled-in tables — its keys, its faders, its lamps, its colours and its own preferences.
Beside that: the master can be recorded to a WAV file, the master processing has a preset table and its own maximiser, a
playlist plays itself and joins its tracks by the beat, and the collection knows its genres. Everything 0.2.1 did is
still here.

> **The controller is still off by default.** With `[controller] enabled = false` no service starts and no device is
> opened. Controllers are now listed one per row with their own **Use** switch in **Settings → Controller**; everything
> there takes effect at the next start.

> **An old settings file is read, not refused.** `[controller] driver = "s4mk3"` and the section switches of earlier
> versions are migrated into `[[controller.devices]]` lines on the first start of this version.

## On the controller

- **The F1 is a controller of its own.** Pads, the four play keys, the eight command keys, the faders, the knobs and the
  browse encoder are read, and the lights answer: pads wear the colour of the cue or the loop they stand for, the
  resting light keeps the panel softly lit while the program has it, the greeting lights every key when the program
  attaches, and a **Shift lock** line holds Shift down between two presses.
- **Two panels, one service.** Two identical controllers are told apart by their USB node and each gets its own worker,
  its own profile and its own settings; an S4 with an F1 beside it works, and so does an F1 alone — the branch that used
  to demand an S4 now serves either.
- **A profile is a file.** `profiles/<family>/<name>.toml` carries the bindings (`f1.hotcue1 = hotcue_a_1`), the lighting
  lines (`f1.lights.hotcue = green`) and the behavioural ones (`modes.shift_lock = on`). A misspelled colour or action
  fails the load with its own sentence instead of quietly leaving the panel at a default. The window's **Profile** row
  creates, copies, renames and deletes them; `default` is built in and cannot be overwritten.
- **Lamp rules are a table of states.** Every state the program can be in is a row, a row carries the lamps that answer
  it, each with its own colour and mode, and the service weighs the states that hold at once — the end of the track wins
  over the ordinary news. Blinking is the service's own clock, twice a second.
- **Detect hears the key you press**, including Shift held down at the time, and names the press the way a profile
  spells it (`Shift + grid3`); **Add** writes that line. A release names nothing.
- **The mixer's knobs joined the action list** — trim, the three bands of each channel's equaliser and the crossfader as
  levels, beside the channel faders; loading actions come in pairs (`load_stopped_left`, `load_stopped_right`) so a
  profile can put the browser's row into the first stopped deck of a side.
- **The S4 reads its keys through its profile too**, and a key the profile does not name keeps the compiled-in reading,
  so an untouched layout behaves exactly as it did. The tempo fader, the jogs, the browse knob and the screen keys stay
  out on purpose: they move by differences and positions the driver reads itself.

## Recording and the master

- **Rec writes the master to a WAV file.** The button sits in the top bar with the elapsed time; the folder, the bit
  depth (16/24/32) and the rate live in **Settings → Recording**, and an empty folder means this account's music folder.
  A file is named after the moment the recording started, and an older file is never overwritten.
- **The master has a preset table**: `peak (current)`, `transparent`, `club`, `loud`, `streaming`, your own saved
  presets, and `custom` when a hand moves a control. A preset is a few numbers plus a name; the name is the window's
  business, the numbers are the engine's.
- **Our own maximiser** (v1 and v2) behind **Master processing** — `peak`, `adaptive` and `off`. The default `peak` keeps
  the previous output bit for bit, delay included; `adaptive` is the level-following one, and its auto level is a switch
  in Settings because an automatic level is a choice, not a default.
- **The reduction is visible** on the master meter while it happens.

## Auto-mix

- **A playlist plays itself.** The queue is fixed when the run starts, the next track is preloaded while the current one
  plays, and the joint starts on a sample count inside the audio callback rather than on a timer.
- **The joint is a fade and a beat match.** The outgoing track fades out over **Overlap** seconds (1…30 in Settings,
  `[automix] fade_seconds` in the file) while the incoming one fades in; when both tracks carry a grid and their tempos
  are within **Match the beat**'s percentage (10 % by default, `beat_match_percent`), the incoming track is pulled onto
  the outgoing one's tempo and phase, and both decks then walk to the new tempo on straight lines, so the two never
  drift apart inside the joint.
- **The faders are the program's own** (`FaderBank`), the crossfader is untouched, and a hand that takes a fader gets it
  back at one per cent.
- **A track without a grid is not beat-matched**: an honest fade is better than a guess about the beat. The header says
  `beat matched` only when the engine really did it.

## The collection and playlists

- **A genre column that is real**: every style of a track, comma separated, from the file's own tag or from `.djmeta`
  and the index; unknown words are collected by **`dj-genres`**, which rebuilds the style table from a dictionary, folds
  Russian spellings onto the English canon, joins an unknown word with the style that follows it and calls a track with
  no style `<Unknown>` — and says what it changed and which files were left without a style. The tool ships with the
  Linux packages; see *Known limits* for Windows.
- **The preview player**: a row under the list, visible from the start, playing in the headphones, with the title cut to
  fit, the volume in sight, and a seek that does not silence the sound or turn the button into anything but play.
- **The list holds still**: a page that arrives does not move the scroll, **Ctrl+End** reads the collection to the end in
  one question and stands on the last row, cancelling a search brings back the saved list without a new walk of the
  index, and the search is case-blind for Russian.
- **A playlist says what it is**: the header carries the total duration, the menu offers **Analyze** for the chosen
  tracks, and a playlist that lost rows in the index is rebuilt from its own file.
- **A rescan only identifies**: a file that has not changed since the last record is not opened, the identification runs
  in as many threads as the machine has free cores, and the index is rebuilt whole after `dj-genres`.
- **The columns are the DJ's**: width and order, dragged and moved, surviving a restart — including the genre column,
  which is the newest of the eight.

## The window and the engine

- **A load measures nothing the record does not already hold.** A track with no stored tempo, key or loudness plays
  at once: the deck opens the file, builds the waveform and plays, with no beat grid and no key until the analysis has
  run where it belongs — the import, or **Analyze**. Measured on the eight-second drum loop: 14 ms to load instead of
  421 ms, and on a six-minute file that is the difference between a beat and a wait. A track the record knows is
  unchanged: the grid, the key and the loudness arrive from the record as before.
- **Zoom works on a track with no beat grid.** The strip counts its window in beats, which is the scale two decks can
  share — but a beat needs a tempo, and a track nobody has measured has none: the wheel turned and the strip stood
  still. The gesture is one, the way it is counted is two: beats when the record holds a grid, and a plain fraction of
  the track when it does not. A deck left zoomed keeps its factor, and a track that later gets a grid goes back to
  beats.
- **The engine names its build** in the greeting and the shell prints it in the top bar — a stale binary is now a fact
  on the screen instead of a guess.
- **The collection's pages go through one queue** instead of overwriting each other, and a page is published once.
- **The settings page** gained the sections this release needed: **Recording**, **Auto-mix**, the controllers' own
  **Modes**, **Lighting**, **Sliders** and **Buttons** tables, and the **Lamp rules** table. A table one scrolls inside a
  page one scrolls is gone: one scroll per page.

## Requirements

- **Linux:** a 64-bit distribution with PipeWire or ALSA, a GPU driver (OpenGL), and for a controller — permission to
  write its node (a `udev` rule for `/dev/hidraw*` and for the S4's USB node, which its screens need).
- **Windows:** 64-bit Windows 10 or newer and the Microsoft Visual C++ Redistributable. Administrator rights for the
  installation, because the S4's screens' driver is bound during it, and a restart afterwards because Windows asks for
  one.
- **Qt 6.11** for a build from source; the packages carry their own.

## Known limits

- **The waveform strip is the bar-based one.** The rebuilt strip — a continuous band with a body, a cached tile that
  keeps the shape still while it scrolls, one clock per deck for the strip, the overview and the timer, and the light
  smoothing setting — is **not** in this release. It was developed on top of it and is kept on the
  `backup/main-0.3.0-waveform-tile` branch for the next version.
- **Motors are never driven** (ADR-0006 is still open). No motorised platters, no brake feel.
- **Two families, one driver each**: the S4 MK3 and the F1. No MIDI, no generic HID.
- **The manual grid tools are not in the window yet**: a grid can be split, given a tempo and removed, but a beat cannot
  be dragged by hand.
- **The Windows build is unsigned.** SmartScreen shows "More info → Run anyway", and `dj-genres` is not in it — build it
  from source with `cargo build --release -p dj-genres`.
- **The Linux packages were not installed on a live Debian or Fedora**, and the AppImage was not run (its runtime needs
  `/lib64/ld-linux-x86-64.so.2`, which NixOS does not have). A Linux tarball built in the dev shell names itself `nixos`
  for the same reason.

## Files

| file | for |
|---|---|
| `hauler-dj_0.3.0_amd64.deb` | Debian, Ubuntu and their relatives |
| `hauler-dj-0.3.0-1.x86_64.rpm` | Fedora, openSUSE and their relatives |
| `hauler-dj-0.3.0-x86_64.AppImage` | one file, any distribution — `chmod +x` and run |
| `hauler-dj-0.3.0-nixos-x86_64.tar.gz` | NixOS (the ELF interpreter points into `/nix/store`) |
| `hauler-dj-0.3.0-x64.msi` | Windows x86_64, installer — binds the S4's screens driver |
| `hauler-dj-windows.zip` | Windows x86_64, unpack and run (`dj-controller --screens-driver` for the screens) |
| `SHA256SUMS` | checksums of every file above |

Sizes and checksums are the assets themselves, not a table here that goes stale.

## Verified

- **The Rust gate**: fixtures, `cargo fmt --check`, `clippy --workspace --all-targets -D warnings` and
  `cargo test --workspace` — 189 test binaries green — and the document traceability check.
- **The window against a live engine** (offscreen, null sink, this tree): Play and Cue acknowledged and visible in the
  snapshot; the strip's link; analysis; sorting; the headphone page's rate, depth and channels; the master's six presets
  and a preset saved through the page; the key lock; the collection's hundred-row page and the list standing still
  through a six-hundred-row batch; the selection's cursors (Home, End, Shift+Home, Shift+End, a move told to the engine
  and a look around not told); the whole list read across two page boundaries; the playlist drags into a folder and back
  to the root, the file following the row.
- **The two stale assertions this release had to fix were in that same suite**, and both were wrong about a correct
  window: the collection's columns were counted instead of named (the genre column made eight of them), and the settings
  sections were matched by index instead of by the window's own list (Preview and Auto-mix moved AI).
- **What is still red**: the suite stops right after the playlist drags with exit code 1 and no sentence of its own, so
  the scenarios after it were not reached in one run. Run on its own, `--selection-check` and `--end-check` pass. This is
  the flaky area the 0.2.1 notes already named; it is older than this release and is not claimed green here.
