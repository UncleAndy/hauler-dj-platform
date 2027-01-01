# MCP command coverage in scheduled scripts

> Status: done (2027-01-01). Preserve old `events[].do` action strings and add a typed, finite command list for the same engine commands that MCP control tools can submit. Do not add arbitrary code, recursive script operations, or read-only queries to scheduled events.

## Goal

Let an agent prepare a complete trigger-based arrangement and let the engine execute it without waiting for an AI/MCP round trip at every musical moment. Scripts must be able to schedule value-bearing mixer controls, including channel faders and crossfader, and other direct MCP control operations using the engine's existing `DjCommand` wire types.

## Root cause

`ScriptEvent` currently stores only `do: Vec<String>`. The scheduler parses each string as `dj_controller_core::Action` and resolves it through the button-oriented `ActionState` path. That path intentionally emits no command for level controls because a key press has no value. MCP's direct mixer tools do carry numeric values and construct `DjCommand` directly, so those controls are available through MCP but not through scripts.

## Design

- Keep legacy `do` actions unchanged for compatibility.
- Add optional `commands: Vec<DjCommand>` to each event. The event must contain at least one legacy action or one command.
- Reuse the engine's command protocol rather than duplicating MCP tool argument parsing. This covers direct MCP command capabilities, including faders, EQ, gains, crossfader, deck controls, FX, library operations, and metadata operations.
- Exclude read-only query commands and nested script commands from events: scripts have no response channel at a trigger and must remain finite/non-recursive.
- Rebase deck-targeted commands to the global/linked script's anchor deck, consistent with existing `do` semantics; deck-bound scripts retain their explicit deck targets.
- Keep existing destructive permission groups effective for every command in a script. A script containing multiple protected operations must require every relevant group before load.
- Update the English MCP prompt and the tools/list `script.load` description with the new shape and representative mixer examples.

## TDD stages

1. Add automation tests that parse and validate a `commands`-only event, reject empty events, and reject query/script commands.
2. Add scheduler tests asserting exact `SetChannelFader` and `SetCrossfader` commands reach the submission channel, and that an anchored script rebases deck-targeted commands.
3. Add MCP tests proving scripts with protected command variants require the relevant destructive groups, including multiple groups; preserve the old pad-loop gate.
4. Implement the domain/event contract, validation, scheduler dispatch, and MCP gate checks.
5. Update the English embedded prompt, tool description, and operations docs; run focused tests, clippy, docs checks, then `bash scripts/check.sh`.

## Acceptance criteria

- Existing string-only scripts still parse, persist, and execute unchanged.
- A script can set channel fader, channel gain/EQ, crossfader, master/cue levels, and every other MCP-backed command that the engine can execute.
- Scheduled controls go through the ordinary engine submission queue; no audio callback or MCP-client timing dependency is introduced.
- Read-only query and recursive script commands are refused at load.
- All required destructive permission groups remain closed by default and are checked before script load.
- Tests and the full project gate pass. Do not push.
