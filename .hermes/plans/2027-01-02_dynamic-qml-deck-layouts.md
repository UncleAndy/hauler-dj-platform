# Dynamic QML Deck Layouts Implementation Plan

> **For Hermes:** Use the subagent-driven-development skill to implement this plan task-by-task.

**Goal:** Allow the application to discover, validate, load, and switch user-authored QML deck configurations at runtime while preserving built-in layouts and allowing user QML to reuse the shipped deck controls.

**Architecture:** Keep `Main.qml`, `ShellLayout.qml`, and the engine bridge as the stable host boundary. Built-in layouts remain in the compiled `DjPlatform.Ui` QML module. User layouts are separate QML components loaded from a controlled per-user directory through a `Loader`/`QQmlComponent`, and they consume a versioned host contract plus the existing registered `DjPlatform.Ui` types. User QML does not receive direct audio-engine access beyond the existing `Bridge` API.

**Tech Stack:** Qt 6.11 QML/Qt Quick Controls/Layouts, `QQmlApplicationEngine`, `QQmlComponent`, C++20, CMake `qt_add_qml_module`, existing UI checks and `bash scripts/ui.sh`.

**Spec:** This plan is the specification for the runtime QML layout/plugin contract and its implementation. The contract must be documented in `docs/operations/qml-deck-layouts.md` before runtime loading is implemented.

## Global Constraints

- The audio engine, MCP protocol, and audio-thread code are out of scope; this feature belongs to `apps/dj-ui`.
- Built-in QML remains the fallback and must work when the user directory is missing, empty, malformed, or contains incompatible files.
- User layouts are untrusted executable QML from a product-safety perspective: loading is explicit, errors are isolated, and the UI must never silently replace a working layout with a broken one.
- User components must reuse the shipped `DjPlatform.Ui` module and existing controls; they must not duplicate `BridgeClient` or invent a second engine API.
- The host contract is versioned and validated before a component is made visible.
- A user layout may be added, replaced, disabled, or reloaded without recompiling the application. Switching an active deck layout must not restart the engine or interrupt playback.
- User-facing documentation, comments, and commit messages are English.
- Every implementation task ends with a focused test and a green `bash scripts/ui.sh --smoke` or the narrower command named in that task.

## Accepted Decisions

- **D1 — QML, not data-only configuration:** the user explicitly requires substantially different interfaces, so user layouts are executable QML components rather than JSON/TOML-only descriptions.
- **D2 — Stable host contract:** user files are components, not replacements for `Main.qml` or `ShellLayout.qml`; the application owns the window, global bars, settings popups, engine connection, and lifecycle.
- **D3 — Reuse through the shipped module:** built-in controls are imported with `import DjPlatform.Ui 0.1` and are exposed as public QML components. User layouts must not import source-relative paths inside the application tree.
- **D4 — Per-user directory:** user files live under a documented application directory, recommended `QStandardPaths::AppConfigLocation + /layouts/decks/`; built-in files remain in the compiled QML resource/module.
- **D5 — Safe failure:** an invalid or incompatible user layout is rejected with a persistent diagnostic and the previous/built-in layout remains active.
- **D6 — Reload is explicit:** discovery may run at startup and on a Reload action; directory watching is optional follow-up work and is not required for the first implementation.

## Current Context

- `apps/dj-ui/CMakeLists.txt` uses `qt_add_qml_module(dj-ui URI DjPlatform.Ui VERSION 0.1)` and compiles the shipped QML files into the module/resource.
- `apps/dj-ui/src/main.cpp` registers `Bridge`, `LayoutState`, `UiSettings`, `Settings`, and other singletons in `DjPlatform.Ui`, then starts the application with `engine.loadFromModule("DjPlatform.Ui", "Main")`.
- `apps/dj-ui/qml/Main.qml` owns the window and places one `ShellLayout`.
- `apps/dj-ui/qml/shell/ShellLayout.qml` currently chooses columns with `columnsFor()`, creates `DeckPanel` delegates, and exposes the stable shell surface.
- `apps/dj-ui/qml/decks/DeckPanel.qml` is the existing complete deck implementation and should remain reusable by built-in and user layouts.
- `apps/dj-ui/src/LayoutSettings.*` currently stores named built-in arrangements and layout numbers; it is not yet a registry of QML files.
- Existing UI checks find items by `objectName`, so the host must preserve stable names for built-in layouts and define a clear rule for user layout object names.

## Review Focus

1. A missing, unreadable, malformed, or syntactically invalid user QML file must leave the previous layout visible and produce an actionable diagnostic; test this in the loader task.
2. A QML file declaring an unsupported contract version or missing required host properties must be rejected before it is shown; test this in contract validation.
3. A user component must be able to import and instantiate a shipped control such as `DeckPanel`, `ToggleButton`, `WaveformView`, or `PitchFader`; test this with a fixture loaded from outside the resource tree.
4. Switching or reloading a layout must not duplicate decks, leave stale `Connections`, or continue sending commands from the unloaded component; test object ownership and repeated reloads.
5. A user QML file must not gain a second route around the existing `Bridge` boundary; document and test the exposed context/module surface rather than relying on convention alone.

---

## File and Component Map

**Create or modify only after the contract is approved:**

- Create: `docs/operations/qml-deck-layouts.md` — normative user-QML contract, directory, import rules, examples, versioning, failure behavior, and security model.
- Modify: `apps/dj-ui/CMakeLists.txt` — ensure shipped reusable components are public in the `DjPlatform.Ui` module and add only built-in layout components that are intended to ship.
- Create: `apps/dj-ui/src/DeckLayoutRegistry.h/.cpp` — discover built-in and user layout descriptors, validate metadata, resolve paths, and expose diagnostics.
- Create: `apps/dj-ui/src/DeckLayoutHost.h/.cpp` — own component creation, initial properties, replacement/rollback, and lifecycle cleanup. Keep `QQmlComponent`/`QObject` ownership here rather than in `ShellLayout.qml`.
- Modify: `apps/dj-ui/src/main.cpp` — register the registry/host with the QML engine and add the controlled user import path without changing the engine bridge.
- Create: `apps/dj-ui/qml/layouts/DeckLayoutHost.qml` or modify `apps/dj-ui/qml/shell/ShellLayout.qml` — place the active component through one host boundary and retain the existing built-in path as fallback.
- Modify: `apps/dj-ui/qml/shell/GlobalBar.qml` — add the layout selector/reload/error presentation only after the registry API is stable.
- Create: `apps/dj-ui/tests/fixtures/user-layouts/` — valid, incompatible, syntax-error, missing-contract, and reusable-control fixtures.
- Modify: `apps/dj-ui/src/checks/DeckViewChecks.cpp`, `apps/dj-ui/src/checks/BrowserChecks.cpp`, and/or add a focused `DeckLayoutChecks.cpp` — verify discovery, loading, fallback, reuse, and reload.

## Phase 0: Contract and Security Specification

### Task 0.1: Write the normative QML contract

**Files:**
- Create: `docs/operations/qml-deck-layouts.md`

Define the first contract as `DeckLayout 1.0` with an explicit root marker and required host surface. The plan assumes the following shape; implementation must use the exact names from the document:

- Root component is an `Item`-compatible object.
- Required root properties: `readonly property string layoutId`, `readonly property int contractMajor`, `required property var host`, `required property var decks`.
- The host supplies stable, documented objects/functions: `host.bridge` (the existing `Bridge` singleton), `host.layoutState` (the existing `LayoutState` singleton), `host.uiSettings` (the existing `UiSettings` singleton), `host.deckIds`, and `host.createDeck(deckId)` or a documented equivalent.
- The user component may use shipped controls through `import DjPlatform.Ui 0.1`, but it must not import `qrc:/qt/qml/...` internals, relative source paths from the installation, or private C++ headers.
- A layout owns only its visual subtree. It must not create `ApplicationWindow`, replace the engine connection, modify audio settings directly, or mutate another layout's objects.
- The host owns `objectName` prefixes, destruction, replacement, and the active layout selection.
- Contract major-version mismatch is fatal for that file; minor-version additions remain backward compatible.

Document a minimal valid example and a reusable-control example using `DeckPanel` or a smaller shipped component. Explicitly state that a user file may define helper QML types in its own directory, but the entry file and helper imports must remain inside the discovered package.

### Task 0.2: Define package metadata and validation rules

**Files:**
- Modify: `docs/operations/qml-deck-layouts.md`
- Later implementation: `apps/dj-ui/src/DeckLayoutRegistry.*`

Choose a package format before coding. Recommended: one directory per layout with `layout.qml` as the entry point and optional `qmldir`/helper files:

```text
<config>/hauler-dj/layouts/decks/<layout-id>/
  layout.json
  layout.qml
  helpers/*.qml
```

`layout.json` contains `id`, `displayName`, `contractMajor`, `contractMinor`, `entry` (must resolve inside the package), and optional `description`. Validate:

- id is lowercase `[a-z0-9][a-z0-9_-]{0,63}`;
- duplicate IDs resolve deterministically, with user packages overriding no built-in ID unless the user explicitly enables an override policy;
- entry path cannot escape the package directory after canonicalization;
- metadata and QML contract versions agree;
- only regular files are accepted;
- malformed packages are listed as rejected, not silently ignored.

Record the recommendation that arbitrary standalone `.qml` files are not discovered by filename alone: package metadata gives stable identity, display name, version, and a place for future assets.

### Task 0.3: Decide and document the trust boundary

**Files:**
- Modify: `docs/operations/qml-deck-layouts.md`
- Create/modify: `docs/adr/` only if the project requires an ADR for this boundary

Document that QML is executable code. The first release permits user QML to use only the existing registered `DjPlatform.Ui` module and host objects; it does not add filesystem, process, network, or raw engine APIs. State that directory ownership/permissions are diagnostics rather than a complete sandbox. Define an explicit future path for signed/trusted packages if distribution outside the local machine is needed.

**Gate:** A reviewer can implement a layout from the document without reading `ShellLayout.qml`, and the document names every exposed property, signal, lifecycle event, failure mode, and version rule.

## Phase 1: Registry and Runtime Component Loading

### Task 1.1: Add registry types and deterministic discovery

**Files:**
- Create: `apps/dj-ui/src/DeckLayoutRegistry.h`
- Create: `apps/dj-ui/src/DeckLayoutRegistry.cpp`
- Test: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp` or a Qt test target

Implement a QObject-backed registry with explicit types:

- `DeckLayoutDescriptor { id, displayName, description, entryUrl, packageDir, contractMajor, contractMinor, builtin, valid, error }`;
- `Q_PROPERTY(QVariantList layouts READ layouts NOTIFY layoutsChanged)`;
- `Q_INVOKABLE bool reload()`;
- `Q_INVOKABLE bool removeUserLayout(const QString &id)` is out of scope unless a UI needs it; do not add it speculatively;
- signals `layoutsChanged()` and `diagnosticChanged()`.

Discover built-ins from a compiled manifest/resource and user packages from `QStandardPaths::AppConfigLocation + /layouts/decks`. Sort built-ins first, then user layouts by display name/id. Never return a user entry with an invalid path or mismatched metadata as loadable. Preserve rejected descriptors in diagnostics so the UI can explain why a package was skipped.

**Tests:** missing directory gives built-ins only; valid user package appears; duplicate ID follows the documented policy; path traversal and malformed metadata are rejected; ordering is deterministic.

### Task 1.2: Add the host contract object

**Files:**
- Create: `apps/dj-ui/src/DeckLayoutHost.h`
- Create: `apps/dj-ui/src/DeckLayoutHost.cpp`
- Test: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp`

Implement a host QObject that receives a `QQmlEngine`, the registry, and the existing singleton objects. It must expose only the documented `host` contract and create user components with initial properties before calling `create()`/`createWithInitialProperties()`.

Required behavior:

- validate descriptor metadata before component creation;
- collect and expose all `QQmlError`s with package path and line/column;
- require the root marker/properties after creation;
- parent the created item to a dedicated host item or `ShellLayout` content item;
- keep the previous item until the replacement has passed validation and is visible;
- destroy the old item only after successful replacement;
- on failure, keep the last valid layout and emit a persistent diagnostic;
- guard against recursive reload and duplicate active objects.

Tests must load a valid external fixture, reject syntax and contract failures, and verify rollback after attempting to replace a valid layout with a broken one.

### Task 1.3: Make shipped controls public and reusable

**Files:**
- Modify: `apps/dj-ui/CMakeLists.txt`
- Possibly modify: `apps/dj-ui/qml/decks/DeckPanel.qml`, `apps/dj-ui/qml/decks/ToggleButton.qml`, `apps/dj-ui/qml/views/WaveformView.qml`, `apps/dj-ui/qml/mixer/PitchFader.qml`
- Create: `apps/dj-ui/qml/layouts/builtin/` manifest/entry files if needed
- Test: external fixture under `apps/dj-ui/tests/fixtures/user-layouts/reuse-controls/`

Ensure reusable controls are valid public module types. Do not expose private implementation details merely to make the fixture compile. If `DeckPanel` requires properties such as `deckId`, `deckLabel`, `targeted`, or state from the current shell, document and satisfy those properties through the host contract.

Create a fixture that imports `DjPlatform.Ui 0.1`, instantiates at least one shipped control, receives a deck ID/state through the contract, and renders successfully from a file outside the compiled resource tree. This is the proof that “user QML can use built-in elements” works rather than only parsing imports.

### Task 1.4: Integrate registry and host into the application

**Files:**
- Modify: `apps/dj-ui/src/main.cpp`
- Modify: `apps/dj-ui/qml/Main.qml`
- Modify: `apps/dj-ui/qml/shell/ShellLayout.qml`
- Create/modify: `apps/dj-ui/qml/layouts/DeckLayoutHost.qml`

Register the registry and host after the existing singleton registrations. Add the user package directory to the QML import path only if helper imports require it; do not add the entire home directory. Keep `engine.loadFromModule("DjPlatform.Ui", "Main")` as the stable application entry point.

Replace the hard-coded active arrangement branch only at the narrowest boundary:

- built-in layout selection continues to render current arrangements unchanged;
- a selected external descriptor is passed to the host;
- a failed external load falls back to the last built-in/valid layout;
- engine snapshots, browser targeting, settings popups, and deck IDs remain owned by the shell/host.

The host must not reload the whole `QQmlApplicationEngine`; reload only the layout component subtree so the bridge connection and global UI survive.

**Gate:** A user fixture can be selected and shown, then replaced by another fixture, without restarting the process or changing the engine connection. Existing built-in layout checks remain green.

## Phase 2: User Selection, Reload, and Diagnostics

### Task 2.1: Expose layouts in the UI

**Files:**
- Modify: `apps/dj-ui/qml/shell/GlobalBar.qml`
- Modify: `apps/dj-ui/qml/shell/ShellLayout.qml`
- Test: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp` or `BrowserChecks.cpp`

Add a selector that combines built-in and valid user descriptors, displays `displayName`, stores only the stable ID, and distinguishes user layouts from built-ins. Add a Reload action that calls the registry without restarting the app. Do not make the selector disappear or become empty when one package is invalid.

### Task 2.2: Add persistent load-error presentation

**Files:**
- Modify: `apps/dj-ui/qml/shell/GlobalBar.qml` or create `apps/dj-ui/qml/shell/DeckLayoutDiagnostics.qml`
- Modify: `apps/dj-ui/src/DeckLayoutHost.*`
- Test: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp`

Show the active layout ID, the failed package ID/path, and the first useful QML error. Keep the message until the user dismisses it or a later successful reload replaces it. Ensure diagnostics do not overwrite the existing engine `Bridge.status` message channel.

### Task 2.3: Implement repeated reload and lifecycle tests

**Files:**
- Modify: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp`
- Modify: `scripts/ui.sh` only to add the check to the existing UI gate

Exercise the real sequence: load built-in → load valid user package → reload same package → replace package file → reload → load invalid package → verify previous layout remains → load valid package again. Assert one active root, unique deck object names, no stale signal handlers, and no QML warnings on valid packages.

**Gate:** The full UI smoke run exits 0 with the new check enabled; built-in scenarios produce the same deck arrangement and object names as before.

## Phase 3: Documentation, Packaging, and Release Readiness

### Task 3.1: Add authoring examples

**Files:**
- Modify: `docs/operations/qml-deck-layouts.md`
- Create: `docs/examples/deck-layouts/minimal/` (metadata, entry QML, README if the docs convention requires it)
- Create: `docs/examples/deck-layouts/reuse-built-in/`

Document a minimal layout, a multi-deck layout, a layout using `DeckPanel`, helper imports, required properties, object ownership, and how to reload. Examples must be copyable into the user layouts directory and must not use private source-relative imports.

### Task 3.2: Add install and discovery diagnostics

**Files:**
- Modify: `apps/dj-ui/src/DeckLayoutRegistry.*`
- Modify: `docs/operations/qml-deck-layouts.md`
- Test: `apps/dj-ui/src/checks/DeckLayoutChecks.cpp`

Document and implement the exact user directory, how to print/list discovered layouts, and how to identify rejected packages. Confirm the application works when the directory is absent and when permissions prevent reading it. Do not create or modify user files during a normal discovery pass.

### Task 3.3: Run the complete verification gate

**Files:** none, unless verification finds a defect.

Run:

```bash
nix develop --command bash scripts/ui.sh --smoke
nix develop --command bash scripts/check.sh
```

Also run the focused layout check directly if the executable exposes it. Verify:

- built-in layouts remain unchanged;
- external QML loads from a user directory;
- shipped controls are importable and usable;
- invalid packages are rejected with diagnostics;
- reload does not restart the engine;
- no QML warnings are emitted for valid fixtures;
- no source-relative paths or secrets are included in examples;
- `git status` contains only the intended files.

## Open Questions

### Blocks the start

None for the recommended first implementation. The contract and package format above are concrete enough to write the specification and tests. If the owner rejects a decision, revise this plan before implementation.

### Can be decided later

1. **Should a user package be allowed to override a built-in ID?** Recommendation: no in the first release; require a distinct ID because override precedence makes diagnostics and rollback harder. Allowing overrides later costs only a registry policy change if the descriptor contract is stable.
2. **Should there be a filesystem watcher?** Recommendation: explicit Reload first; a watcher adds debounce, half-written-file handling, and surprise UI changes. Add it later without changing the contract.
3. **Should external QML be signed?** Recommendation: no for local authoring; document that QML is executable and add signing only when packages are distributed to other users.
4. **Should layouts control the global shell as well as decks?** Recommendation: first contract owns the deck-area subtree only. Expanding ownership to global bars would make lifecycle and safety substantially harder; add a second contract version if required.

## Self-Review

- Contract and authoring conventions: Tasks 0.1–0.3 and 3.1.
- Built-in and user discovery: Tasks 1.1 and 3.2.
- Runtime loading, version validation, rollback, and ownership: Tasks 1.2 and 1.4.
- Reuse of built-in QML elements: Task 1.3 and the external fixture.
- Selection, reload, and diagnostics: Tasks 2.1–2.3.
- Missing/broken/incompatible packages: Tasks 1.1, 1.2, and 2.2.
- Security/trust boundary: Task 0.3 and the documentation examples.
- Regression verification: Task 3.3.

No implementation changes are included in this plan; only the plan document should be added now.
