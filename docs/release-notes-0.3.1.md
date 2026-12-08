# Hauler DJ 0.3.1

**The effect catalogue is closed, the master has two effect sections of its own, and a track knows where it starts
and where it ends.** 0.3.0 gave the platform its maximiser and its controller family; this release finishes the
effects, moves the master effects out of the mixer strip and gives every track two points the DJ sets himself.

## Effects

- **Forty kinds, no placeholders.** The list of forty-three is closed at forty: octave reverb, harmonizer and the
  stretch effect stay out on purpose, and every one of the forty is a working unit with its own measured
  fingerprint — latency, tail and peak are checked on every run, so a kind that changes its sound changes a number.
- **The third-party effects are MIT and live behind a C ABI.** Airwindows provides the three reverbs (Room, Plate,
  Hall), the tape delay and nine more; Signalsmith provides stretch and the equaliser and isolator. No GPL code is
  linked and no C++ of a vendor reaches the platform.
- **Three effects were re-tuned after the owner listened to them.** `BIT` stopped squealing: six bits at the far end
  of the knob instead of four, and the sample hold grows only there, so the middle of the travel is grit rather than
  rubble. `STG` became audible: the gate is open for 100 % of the slice at the near end and 35 % at the far end,
  where it used to leave 15 % of a 62 ms slice silent at every position. `CMP` no longer just ducks the level: the
  knob walks the threshold, the wet path is complete and the level it takes is made back up to 3 dB, not 6 — six
  put the peaks past full scale at 1.0875.

## The master, in two sections

- **Four effects at once, twice.** `FX A` and `FX B` sit at the top of the window and each holds four slots that run
  in parallel: every slot contributes *its own output minus its input*, so four dry slots add nothing and two equal
  effects add twice, instead of a dry signal counted four times.
- **The sends live on the channel.** Two small arrows between the deck letter and the gain knob send a channel into
  the left section, the right one or both; the old master effects inside the mixer strip are gone.
- **The slot knobs behave like the deck's knobs:** the pointer at twelve o'clock is neutral, the travel goes both
  ways, and the engine receives −1 … 1 with zero in the middle.

## Start and Stop

- **Two points per track, set with the pad's own gestures.** `↦` and `↤` stand either side of the cue row: a click
  sets an empty point where the deck stands, a click on a set point jumps to it, a shift-click clears it. With
  **Snap** on, the point lands on the nearest beat-grid marker — and on the section of the grid the point falls in,
  which is the part a grid of several stretches needs.
- **A load puts the playhead on Start.** The decoder moves with it, so the track begins where the DJ said it begins.
- **Stop is the virtual finish.** AutoMix counts its fade back from Stop instead of the end of the file: the fade
  ends on the point and the outgoing deck pauses there. A track without the point behaves exactly as before.
- **The points live in `.djmeta`** beside the cues, so they survive a reload, a restart and a copy of the collection.
  A record written before this release carries neither, and reads as a track that has none.
- **Colours are the DJ's choice:** red for Start and white for Stop by default, both under **Settings → Interface**,
  and the buttons and the marks on both waveforms take the colour that was chosen.

## What is known to be red

- `scripts/check.sh` — the release gate — still stops at `engine-check`: the deck's key does not arrive within thirty
  seconds in that step. Everything before it is green: `cargo fmt --check`, clippy with no warnings, 210 test suites,
  the launcher, and every window check up to the deck-mode restore.
- `--press-check` is postponed by the owner: the offscreen window drops the grab a synthetic press takes, so the check
  cannot tell a lost grab from a lost press.
