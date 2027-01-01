# Controlling Hauler DJ with MCP Scripts

## Purpose

A script is a finite declarative table of `trigger -> actions`. The agent prepares the complete schedule in advance, and the engine executes it against the playhead of the selected deck. This removes precise musical timing from the AI agent's round-trip latency: do not make one MCP call for every event. After `script.start`, the engine runs the schedule autonomously; disconnecting the MCP client does not stop it.

A script is not Lua/Python code, a loop, or an arbitrary program. Its events use the normal controller actions and the engine command queue, not the audio callback.

## Workflow

1. **Check access and state.** Read `tools/list`, `state.get`, and the relevant resources (`hauler://state`, `hauler://decks`, `hauler://scripts`). `script.*` tools change state: they are unavailable in `read_only`; do not work around that refusal.
2. **Analyze the composition before building the schedule.** Find the track with `library.query_collection`; inspect published metadata, deck state, and fingerprint. MCP does not expose raw audio, so base the plan only on data it actually returns. If BPM/key measurements are needed, `library.analyze_track` is listed, and the `analysis` permission group is enabled, request the analysis and reread the metadata. That tool measures tempo and key only. Do not infer cues, loops, ranges, a beat grid, or markers from those values; do not invent missing data. An unavailable trigger prerequisite will result in `skipped`.
3. **Choose the script kind.** `kind: "global"` is reusable for any track and has no track binding. `kind: "linked"` is bound to one composition by its exact `binding.fingerprint` from the collection. `binding.path` is optional and for human reference; the fingerprint defines identity. The legacy deck-bound format has no `kind` and requires `deck` in the JSON.
4. **Plan a finite sequence.** Put events in execution order. Each event has `at` and one or both of `do` and `commands`. Use musical/source positions, not AI round-trip seconds. `beat` and `bar` use the composition's grid; `at_frame` is a 1-based source frame; cue slots are 1-8. `now` fires as soon as the script starts. A target already passed fires immediately; a future target waits for the playhead to move.
5. **Use `do` for discrete actions and `commands` for direct MCP control operations.** The names exposed in `tools/list` are MCP tool names, not the action names inside `events[].do`; `do` is the legacy closed controller-action vocabulary, while `commands` uses the engine's serialized `DjCommand` variants. Preserve values and enum casing from the examples below. A command object has the form `{ "SetChannelFader": { "deck": "A", "position": 0.35 } }`.

   A script can set channel faders, trims, EQ bands, sends, crossfader position and law, hamster, master/headphone gain and mix, deck tempo, loops, cues, effects, and the other MCP-backed engine controls. For example, `"commands": [{"SetChannelFader":{"deck":"A","position":0.35}},{"SetCrossfader":{"position":0.7}}]` schedules both values at the event trigger. Deck-targeted commands are rebased to the anchor deck for global/linked scripts; commands without a deck keep their global target.

   Do not put read-only query commands or nested `Script` commands in `commands`: scheduled events have no result channel and recursive scripts would violate the finite-schedule model. A `do` entry must be a discrete controller action; values such as `crossfader`, `channel_fader_*`, or `channel_fader_a` belong in `commands`, not `do`. The scheduler clears browser context while resolving actions, so do not depend on browser navigation or load actions.

   Know the action semantics before scheduling: `play`, `reverse`, `slip`, `stem_*`, and `channel_cue_*` toggle current state, so an accidental retry can toggle them back. A `cue`/`hotcue_N` action sets an empty cue or jumps to an existing one. `loop` requests a fixed four-beat loop; `beatjump_forward/back` moves by plus/minus four beats; `nudge_forward/back` moves by plus/minus 0.02. `stem_*` only acts when that stem lane is available on the deck. `pad_loop_N` writes loop metadata and requires the `deck_metadata` destructive permission. For `global` and `linked` scripts, every `deck_*...` action is rebased to the anchor deck selected by `script.start`.
6. **Load and inspect.** Call `script.load` with `{ "json": "<the complete JSON serialization of the script>" }`. Loading validates and stores the definition; it does not execute it. Then call `script.get` by `id` and check the exact stored definition. Loading an existing `id` replaces that script, so do this only intentionally.
7. **Start explicitly.** Call `script.start` by `id`. For `global` and `linked`, provide `deck: "a"|"b"|"c"|"d"`. For a linked script, the engine checks that the selected deck holds the bound fingerprint. Verify the deck and loaded track before starting: `now` can send an action immediately. Do not treat `script.load` as permission to execute when the user did not ask to start the script.
8. **Monitor the engine instead of executing the schedule yourself.** Read `hauler://scripts` or `hauler://scripts/{id}`. If the client supports `subscriptions/listen`, subscribe to `hauler://scripts`; otherwise reread the resource. Track `phase`, `events_total`, `fired`, `skipped`, `next_event`, and `failure`. `fired` means the event was sent by the scheduler to the command queue; it does not confirm an audible result. Check `hauler://state` for the resulting application state when needed.
9. **Interpret the outcome.** `done` means the schedule ended, possibly with skipped events; if `skipped > 0`, identify the missing trigger prerequisite and do not report the whole schedule as successful. `failed` includes a reason, usually a missing deck/source. `stopped` means the script was explicitly stopped. `script.stop` cancels future events; `script.reset` returns the script to `loaded` and clears counters; `script.remove` removes the script and its file.

## JSON example

```json
{
  "id": "track-intro-v1",
  "name": "Track intro",
  "kind": "linked",
  "binding": { "fingerprint": "<exact fingerprint from the collection>" },
  "events": [
    { "at": { "type": "beat", "beat": 1.0 }, "do": ["deck_a.play"] },
    { "at": { "type": "bar", "bar": 2.0 }, "commands": [
      { "SetChannelFader": { "deck": "A", "position": 0.35 } },
      { "SetCrossfader": { "position": 0.7 } }
    ] }
  ]
}
```

- `global`: omit `deck` and `binding`; the deck passed to `script.start` becomes the anchor.
- `linked`: `binding.fingerprint` is required and `deck` is omitted from the JSON; start it only on a deck holding that track.
- No `kind` (v1 deck-bound): `deck` is in the JSON; the `deck` argument to `script.start` is optional and, if supplied, must match.

Triggers: `now`; `at_frame` with `frame`; `beat` with `beat`; `bar` with `bar`; `cue` with `slot`; `loop_start`; `loop_end`; `range_start`; `range_stop`. Beat/bar positions are 1-based and may be fractional. A `cue` trigger requires a stored cue, loop triggers require an active loop, and range triggers require stored range points.

Position-based events wait while the deck cannot move: a pause does not fail future targets. A missing grid/cue/loop/range skips only the corresponding event and the script continues. Losing the deck or source moves the script to `failed`. After an engine restart, saved definitions return as `loaded`, not `running`.

## Limits and safety

- At most 256 events per script, 64 KiB of JSON, and 32 scripts in the engine.
- `script.*` requires MCP `control` mode. That mode does not enable destructive permission groups.
- Metadata-writing actions such as `deck_*.pad_loop_*`, `SetPadLoop`, `SetCueMeta`, and `SetRangePoint` require `[mcp.destructive].deck_metadata`. Import, analysis, playlist deletion, and model commands retain their respective `import`, `analysis`, `playlists`, and `models` gates. Every group used by a script must be enabled before `script.load`; do not bypass the gates.
- `Quit` is not in the script action vocabulary. `commands` cannot load/start/stop another script or issue read-only collection/playlist queries.
- The scheduler follows the engine playhead/audio clock, not wall-clock time. After `fired`, the command still goes through the normal engine command path.
