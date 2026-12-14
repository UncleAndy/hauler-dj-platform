# Stem playback in a deck

**Status: APPROVED BY OWNER (2026-12-14). Implementation authorized for the stem-playback scope.**

## Intent

Let a DJ use the separated audio already stored beside a track, switch between the original mix and any combination of Vocal, Drum, Bass, and Other while a deck is playing, and keep the deck's transport and performance controls on the same timeline.

## Goals

- Add a collapsible `Stem` control to each deck, styled and operated like the existing `Loop/Jump` strip control.
- Show four stem toggles in the confirmed order: Vocal, Drum, Bass, Other. Keep all four visible; disable only a toggle whose playable file is missing or invalid.
- Enable the `Stem` control when at least one of those four playable stem files is available.
- Make stem toggles independent. A non-empty selection plays the selected stem layers instead of the original mix. An explicit `Original` button clears the selection and plays the original mix. Proposed safe default for approval: turning off the last selected stem also returns to Original rather than silence.
- Default a newly loaded track to Original. Do not persist the stem selection as track metadata.
- Switch on the existing deck playhead without seeking, reloading the track, or changing stored cue points, loop regions, beat grids, or range points.
- Keep loop playback and stem switching compatible: changing the selection while inside a loop must change the sound immediately, including while the deck is reading a captured loop.
- Apply existing deck processing and transport behavior to the selected material as one deck: tempo, keylock, sync, slip, reverse, cues, loops, and downstream effects keep their current roles.

## Interaction and audio behavior

The collapsed control reads `Stem` with the same right-pointing chevron used by `Loop/Jump` (currently `▸`; open is `▾`); expanding it shows Vocal, Drum, Bass, Other, then Original. Stem buttons are toggles whose lit state comes from the engine snapshot, not QML-local state. Original is a one-shot action that clears every stem toggle. Implementation call for approval: fold the panel when the track changes, matching the existing folded-by-default Loop/Jump strip.

Use one shared source-frame timeline for the original and all available stem layers. The visible position, cues, range points, loops, and beat grid remain expressed in the original track's frames. Opening files, decoding, resampling, seeking, and prefetching happen off the audio callback. The callback must not block, allocate, or open files when the DJ changes a stem.

The saved FLAC stems are 44.1 kHz while a source track may use another rate. Read each FLAC's actual sample rate and frame count, convert the stem stream to the source track's timebase off the callback, and keep its output aligned to the original playhead. Reject an individual layer as unavailable if it cannot be opened, decoded, or aligned to the source duration; do not silently stretch a bad file or misplace cues to compensate.

Recommended starting transition: a 10 ms linear gain ramp. For Original-to-stems and stems-to-Original, ramp the old and new material at the same playhead; when toggling one stem within a stem mix, ramp only that layer. Do not add a loudness normalization or automatic gain change to the stems. Validate the ramp on generated and real stem audio before accepting it as click-free.

## Source layout and state

Playback reads the canonical files from `.dj-stems/<track-name>/`: `vocals.flac`, `drums.flac` and `bass.flac` each stand alone, while Other is the sum of whichever of `other.flac`, `guitar.flac` and `piano.flac` exist. The files of a lane are summed off the audio callback and played as that one lane, so the callback still sees a single reader per lane. The existing JSON manifest stays directly in `.dj-stems/`; stem creation, its manifest format, and the browser's `≣` marker are outside this change. The playback loader should use the established stem-directory helper and verify the files themselves before advertising availability.

Replace the single-material assumption at the deck source boundary with a layered source that owns the original source plus zero or more synchronized stem sources. The deck retains one transport position. A stem-selection command changes only the requested layer gains and is applied at an audio-block boundary; its ramp then runs sample-by-sample. Loading a track resets the selection to Original. The existing cache-ready transition must replace or update only the original layer and retain the attached stems. Reverse material and asynchronous seeks must be handled for every layer in the same source-frame coordinate system.

Captured loop audio must preserve the original and each available canonical stem separately, so stem selection can change while the deck is reading a loop copy. At the existing 30-second capture limit and 48 kHz source rate, five stereo f32 layers require about 57.6 MB (55 MiB) per deck, or about 230.4 MB (220 MiB) for four decks if all four hold a maximum-length captured loop; cost scales linearly with source rate and actual loop length. This memory cost is accepted because immediate switching inside loops has priority. Do not defer a selection to a loop boundary to save memory.

Publish stem availability and the active selection in the engine-owned deck state. Add a typed engine command for selection changes and defaulted snapshot fields so older serialized snapshots remain readable. Route the command through the existing bridge. QML must reflect engine state and must not claim a change that the engine refused.

## Scope and non-goals

- This changes playback and deck UI only. It does not change stem generation, the separation model, browser layout, the existing browser availability marker, or stem file placement.
- Guitar and Piano have no button of their own: they belong to Other, which plays every present
  lane that is not vocals, drums or bass (owner's clarification, 14.12). A track without a piano
  keeps its guitar.
- Do not run stem decoding, resampling, file I/O, blocking waits, or heap allocation on the realtime audio callback.
- Do not implement stems by swapping the deck source and resetting the playhead, by summing stems on top of the original, by changing stored cue/loop coordinates, or by waiting for a loop boundary.
- Do not change the browser splitter or its check as part of this work.

## Planned code areas

- `crates/dj-deck/src/lib.rs`: layered source behavior, per-layer transition ramps, and layer-aware captured-loop playback while preserving the deck's existing source-frame transport.
- `apps/dj-engine/src/lib.rs`: loader-side stem discovery and preparation, attachment with the original source, cache-ready and reverse-path handling, and engine-owned selection state.
- `crates/dj-domain/src/lib.rs`: typed selection command and backwards-readable deck snapshot fields for availability and selection.
- `apps/dj-ui/src/BridgeClient.h` and `apps/dj-ui/src/BridgeClient.cpp`: bridge method and snapshot mapping.
- `apps/dj-ui/qml/decks/DeckPanel.qml`: collapsible Stem control and the four ordered toggles plus Original.
- Add tests at the existing Rust and Qt UI test layers for protocol, source alignment, selection, loop/cue behavior, and control enablement; do not weaken or remove existing assertions.

## Acceptance criteria

- A track with none of the four playable files reports no playable stems and has a disabled Stem control. A track with one or more valid files enables Stem, and only missing/invalid individual choices are disabled.
- The UI presents Vocal, Drum, Bass, Other in that order, supports every non-empty subset, shows the active subset from engine state, and exposes Original to restore the source mix.
- Switching during playback does not change the deck's source-frame position, reset playback, issue a deck reload, or alter cues, range points, loops, grid, tempo, keylock, sync, slip, or reverse state.
- Switching remains immediate and click-free during ordinary playback and while the deck reads a captured loop. Test each transition direction and repeated rapid toggles; verify no callback blocking or allocation is introduced.
- Missing or corrupt files, unsupported audio metadata, and duration-mismatched layers cannot crash or stall the deck and are not advertised as playable. A different but valid sample rate must be resampled and can remain playable when aligned.
- Measure transitions using synthetic signals and at least one real generated-stem track. Report the exact fixture, command, output sample rate, transition locations, and the measured transient against adjacent unchanged audio; do not declare click-free from code inspection alone.

## Builder-owned implementation details

The builder chooses the existing decoder/resampler primitives and the exact layered-source and command types after inspecting their current call paths. The builder must preserve the above timing, state, callback, and loop guarantees. If the current reverse or cache paths cannot satisfy them without changing a separate product behavior, stop and return the concrete conflict before implementing a partial source swap.
