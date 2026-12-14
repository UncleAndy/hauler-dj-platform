# Stem Playback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `executing-plans` to implement this plan task-by-task. Steps use checkbox syntax for tracking. Execute natively; delegation is not authorized.

**Goal:** Add synchronized stem playback to each deck, with immediate selection changes, a 10 ms linear transition, preserved transport, and automatic return to Original when the selection becomes empty.

**Architecture:** Original audio remains the canonical deck timeline. Up to four optional, target-rate stem readers join the existing deck render path; transport, DSP, loops, and reverse operate on aligned lanes. File work and destruction of replaced sources stay off the audio callback. Availability and selection travel through the existing command/snapshot bridge to a `Stem >` deck panel.

**Tech Stack:** Rust, Symphonia prefetch, existing `dj-signalsmith-sys`, Qt/C++, QML.

**Spec:** `docs/superpowers/specs/2026-12-14-stem-playback-design.md`.

**Состояние на 2026-12-14 (сверено по дереву и журналу):** задачи 1–5 закрыты, задача 6 закрыта
частично. Замеры: `scripts/check.sh` — `all gates passed (13 steps)` (со `--stem-check`), `clippy -D
warnings` чистый, `dj-controller-core` 58 + 5 тестов, `dj-engine` включая 9 тестов `stem_playback`, 7
тестов превью, `dj-deck` 10 тестов `stem_layers`, 4 теста `resampled_prefetch_*`.

**Чем подтверждено (коммиты дерева, не плана):**

- Задача 1 — `2b06a2d8 feat(domain): add stem playback state and command`
- Задача 2 — `dc293a57 feat(codec): prefetch stems at the deck sample rate`
- Задача 3 — `5ad208af feat(deck): mix synchronized stem lanes`
- Задача 4 — `1921c20a` (flacenc с GitHub), `c94524ef` (закрепление ревизии), `8b205731` (загрузка и
  управление стемами), `9cb00cef` (трек в деку раньше записи метаданных), `e030a637` (Other = other+guitar+piano)
- Задача 5 — `3d267ae4 feat(ui): choose the stems of a deck, and check the choice end to end`
- Сверх плана по решению владельца: `e030a637` — `Other` играет все дорожки, кроме vocal/drum/bass
  (гитара и пиано); `00ee30ee` — команды `deck_{a,b,c,d}.stem_voice|stem_drum|stem_bass|stem_other`;
  `5cc688ca` — превью ресемплится на частоту движка.

**Открыто (задача 6):** замер на реальном треке. `tmp/12660184_Emotions_(Original Mix).wav` сайдкаров не
имеет — генерация стемов за владельцем (команда в задаче 6). Отдельный пример-проба не заводился:
измерение перехода закрыто тестами `stem_transition_is_10ms_of_audible_time` (`dj-deck`) и
`original_to_stem_ramp_does_not_step_the_output` (`dj-engine`).

## Global Constraints

- Stem order and mappings: Vocal → `vocals.flac`, Drum → `drums.flac`, Bass → `bass.flac`, Other → every
  present file among `other.flac`, `guitar.flac`, `piano.flac`, summed into one lane. Do not expose
  Guitar or Piano as buttons of their own.
- Manifest stays at `.dj-stems/<track-name>.json`; audio stays in `.dj-stems/<track-name>/`.
- Selection mask order is Vocal, Drum, Bass, Other. All-false means Original; any valid subset replaces Original with the selected stem sum; an unavailable selection is rejected without changing state.
- Apply a selection at the next audio block boundary, never at loop end. Crossfade linearly for 10 ms of audible output time, accounting for deck rate. Latest selection wins during rapid toggles.
- Keep one shared playhead for Original and all stems. Seeking, hotcues, loops, sync, slip, scratch, reverse, tempo, keylock, and track replacement must remain aligned.
- The callback must not perform file I/O, blocking seek/wait, allocation, or synchronous destruction. Keep the four-deck/five-lane/30-second/48 kHz `f32` loop-buffer budget (about 219 MiB total) explicit in the design and tests.
- Resample stems to the original source rate. A missing, corrupt, or misaligned lane disables only that lane; Original must still load.
- Do not change the stem-generation flow, browser marker, manifest location, or deferred splitter check. Do not weaken existing assertions or change ignored-test status. No push.
- Rust gates use `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target` and `CARGO_PROFILE_TEST_DEBUG=0`, under the documented project gate order.

## Review Focus

1. A 44.1 kHz stem joined to a differently rated original: target-rate duration, seek, and refill continuity (`dj-codec` tests and engine alignment test).
2. Missing, corrupt, and partially present sidecars: Original stays playable and only bad lanes are unavailable (engine tests and UI check).
3. Selection change during complete and incomplete loop capture: every selected lane shares the same loop boundary (deck tests).
4. `CacheReady`, track replacement, and reverse-worker completion while stems are active: no stale result or dropped lane (engine tests).
5. Rapid toggles and non-unit tempo: exactly a 10 ms audible-time transition, bounded discontinuity, immediate response, and the latest mask active (deck/probe tests).

---

## Task 1: Domain Command and Snapshot

**Files:** `crates/dj-domain/src/lib.rs`, `crates/dj-domain/tests/wire_format.rs`, and existing `DeckSnapshot` constructors in `crates/dj-deck/src/lib.rs`, `crates/dj-audio-core/src/engine.rs`, and `apps/dj-engine/src/lib.rs`.

**Interfaces:** Produces `DjCommand::SetStemSelection { deck, selection: [bool; 4] }` and `DeckSnapshot { stem_available: [bool; 4], stem_selection: [bool; 4] }`. Defaults must preserve the existing default snapshot wire shape.

- [x] Add failing tests `legacy_deck_snapshot_defaults_stem_masks`, `stem_masks_round_trip`, and `default_deck_snapshot_wire_shape_is_unchanged`.
- [x] Run `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command cargo test --locked -p dj-domain --test wire_format`; confirm the new tests fail for the missing fields, not compilation.
- [x] Implement the command and serde-defaulted/omitted snapshot fields; update every constructor and keep the audio-core deck-only-command response explicit.
- [x] Run the wire test and `... nix develop --command cargo test --locked -p dj-domain`; confirm both pass.
- [x] Commit as `feat(domain): add stem playback state and command`.

## Task 2: Target-Rate Prefetch

**Files:** `crates/dj-codec/Cargo.toml`, `crates/dj-codec/src/prefetch.rs`, `crates/dj-codec/tests/prefetch.rs`.

**Interfaces:** Produces `Prefetcher::open_resampled(path: &Path, config: PrefetchConfig, target_sample_rate: u32) -> Result<Prefetcher, MediaError>`. Its public frame coordinates and `MediaInfo.sample_rate` describe the target-rate stream.

- [x] Add failing tests `resampled_prefetch_reports_target_rate_and_frames`, `resampled_prefetch_seeks_on_target_timeline`, `resampled_prefetch_refill_is_continuous`, and `resampled_prefetch_rejects_zero_target_rate` using generated short stereo WAVs.
- [x] Run `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command cargo test --locked -p dj-codec --test prefetch`; confirm failures are behavioral.
- [x] Implement the resampled prefetch path using the existing local Signalsmith resampler; keep decode/resampling on the producer worker and preserve the existing `read_frames`, `seek`, and `request_seek` nonblocking contract.
- [x] Run the prefetch test and `... nix develop --command cargo test --locked -p dj-codec`; confirm pass and unchanged existing prefetch tests.
- [x] Commit as `feat(codec): prefetch stems at the deck sample rate`.

## Task 3: Deck Lane Mixing

**Files:** `crates/dj-deck/src/lib.rs`, new `crates/dj-deck/tests/stem_layers.rs`.

**Interfaces:** Consumes Task 1's `[bool; 4]` ordering and Task 2's target-rate `DeckSource`. Produces `Deck::attach_with_stems(original, stems, track)`, `Deck::set_stem_selection([bool; 4]) -> bool`, availability/selection getters, and a bundle extraction API that moves Original and all stem readers together.

- [x] Add failing synthetic-source tests `stem_mix_uses_original_for_empty_mask`, `stem_mix_uses_only_selected_lanes`, `stem_selection_rejects_unavailable_lanes`, `stem_selection_preserves_playhead`, and `source_bundle_is_taken_together`.
- [x] Add failing tests `stem_transition_is_10ms_of_audible_time`, `rapid_stem_toggles_use_latest_mask`, `captured_loop_uses_current_stem_selection`, and `stem_lanes_follow_seek_hotcue_and_reverse`; cover complete/incomplete loop capture and non-unit tempo.
- [x] Run `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command cargo test --locked -p dj-deck --test stem_layers`; confirm the failures reach the new assertions.
- [x] Implement preallocated lane mixing in the existing render path, a 10 ms audible-time linear ramp across render blocks, all-lane loop/reverse material, and bundle extraction without callback allocation or drop.
- [x] Run `... nix develop --command cargo test --locked -p dj-deck`; include existing scratch and loop-scratch tests and confirm pass.
- [x] Commit as `feat(deck): mix synchronized stem lanes`.

## Task 4: Engine Loading, Lifecycle, and Commands

**Files:** `apps/dj-engine/src/lib.rs`, `apps/dj-engine/src/main.rs`, `apps/dj-engine/src/stems.rs` or focused `apps/dj-engine/src/stem_playback.rs`, `crates/dj-audio-core/src/engine.rs`, new `apps/dj-engine/tests/stem_playback.rs`.

**Interfaces:** Consumes Task 3's bundle/selection API. `PreparedTrack` gains four optional stem sources and matching optional paths in UI order. `GraphLoad::Attach` attaches the complete bundle; `CacheReady` replaces Original only. Reverse requests/results carry the same four optional lanes.

- [x] Add failing engine tests `missing_stems_keep_original_available`, `partial_stem_set_disables_only_missing_lane`, `corrupt_stem_does_not_fail_original_load`, and `stem_selection_routes_and_publishes_state`, using a tiny WAV and FLAC sidecars from the existing writer. Do not run the ML model in unit tests.
- [x] Add failing tests `cache_ready_replaces_original_without_dropping_stems` and `reverse_worker_returns_all_stem_lanes_and_rejects_stale_result`; cover track replacement and off-callback parking.
- [x] Run `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command cargo test --locked -p dj-engine --test stem_playback`; confirm the failures are the missing behavior.
- [x] Discover only the four canonical files during off-callback preparation, resample to Original's source rate, disable only invalid lanes, route `SetStemSelection` and snapshots, and extend reverse payloads and parking for bundles.
- [x] Run the engine integration test, `... nix develop --command cargo test --locked -p dj-engine`, and the relevant `dj-audio-core` tests; confirm pass.
- [x] Commit as `feat(engine): load and control deck stems`.

## Task 5: Qt Bridge and Deck Controls

**Files:** `apps/dj-ui/src/BridgeClient.h`, `apps/dj-ui/src/BridgeClient.cpp`, `apps/dj-ui/src/main.cpp`, `apps/dj-ui/src/checks/Checks.h`, `apps/dj-ui/src/checks/DeckViewChecks.cpp`, `apps/dj-ui/qml/decks/DeckPanel.qml`.

**Interfaces:** Bridge sends Task 1's four-boolean selection and exposes both masks to QML. QML check identifiers are stable `objectName`s; labels and order are Vocal, Drum, Bass, Other, plus Original.

- [x] Add a failing `--stem-check` that verifies availability, exact order, engine-authoritative selected state, switching before loop completion, position continuity, and Original return. Use a stemmed track and a second copy with a different basename/no matching sidecar directory to verify the disabled state.
- [x] Run the existing UI-check harness with `--stem-check`; confirm it fails on the absent control/check rather than setup.
- [x] Add the bridge command/snapshot conversion and a collapsible `Stem >` disclosure styled like `Loop/Jamp >`; disable it when no canonical playable stem exists and keep selection across collapse.
- [x] Run `QT_QPA_PLATFORM=offscreen CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command bash scripts/ui.sh --smoke` and the feature check through the same script with `--stem-check` and the real fixture. Do not change the deferred browser-splitter check.
- [x] Commit as `feat(ui): add deck stem controls`.

## Task 6: Full Gates and Real-Data Probe

**Files:** Prefer a focused `apps/dj-engine/examples/stem_playback_probe.rs`; reuse an existing probe only if it can report the measurements below through the real deck path.

**Interfaces:** Probe consumes a track path with `.dj-stems/<track-name>/` FLAC files and reports actual input/output rates, lane names, alignment, transition output-frame range, measured peak discontinuity, and final mask.

- [x] Add `stem_playback_probe_measures_linear_transition` using the real Deck render path; assert 10 ms output-time ramp within one frame, preserved playhead, finite output, and a predeclared bounded discontinuity. Keep the threshold fixed before the run. *(Число: измерение закрыли тесты `stem_transition_is_10ms_of_audible_time` и `original_to_stem_ramp_does_not_step_the_output` — шаг 0.00339 внутри рампы против 0.00101/0.00367 у соседнего материала; отдельного примера-пробы нет.)*
- [x] Run the project Rust gate in its documented order: `CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 nix develop --command bash scripts/check-rust.sh`; run UI smoke as in Task 5 and inspect the test counts. *(Закрыто: `check-rust.sh` зелёный, `scripts/check.sh` — `all gates passed (13 steps)`.)*
- [ ] Check whether `tmp/12660184_Emotions_(Original Mix).wav` has sidecars. If not, do not launch the approximately three-minute CPU model run from this session; the owner must run: `TMPDIR=/home/hermes/.cache/dj-platform-tmp CARGO_TARGET_DIR=/home/hermes/.cache/dj-platform-target CARGO_PROFILE_TEST_DEBUG=0 DJ_STEMMODEL_DEVICE=cpu nix develop --command cargo run --locked -p dj-engine --example stems_e2e -- 'tmp/12660184_Emotions_(Original Mix).wav'`. Resume the real-data probe only when the generated files are present; report their actual names and measurements, never prior-run assumptions.
- [x] Run `git diff --check`, confirm no new ignored tests, inspect the full diff, and commit any probe changes as `test(engine): measure real stem transitions`. Do not push. *(Закрыто: `git diff --check` чист, новых `#[ignore]` нет, probe-изменений не было, push не делался.)*

**Acceptance:** Existing Rust and UI gates pass; deterministic tests prove the 10 ms transition and transport invariants. Report real-track measurements only if the real generated sidecars were actually read. If owner-run generation remains pending, identify it as outstanding and provide the command.

## Execution Authorization (Recorded 2026-12-14)

The owner explicitly authorized native, non-delegated execution of this exact stem-playback scope, including test and UI edits, and explicitly chose to work in the existing `main` checkout. This is a scope-limited waiver of the repository conveyor/freeze-zone roles and worktree isolation; it does not authorize unrelated edits or a push.

## Self-Review

- Spec coverage maps to Tasks 1–6: protocol state, sample-rate conversion, deck mix/ramp/loops/transport, engine lifecycle and reverse, UI availability/controls, and deterministic plus real-data verification.
- Review Focus 1–5 each names a corresponding codec/engine, engine/UI, deck, lifecycle, or transition test above.
- Interfaces flow in order: Task 1 masks → Task 2 target-rate source → Task 3 bundle/mix API → Task 4 engine → Task 5 bridge/UI → Task 6 measurement.
- The real model run is not an agent action; only its exact command and the resulting requirement are recorded.
