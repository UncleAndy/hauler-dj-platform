// Browser: the folder the user is looking at and its tracks (DJP-MEDIA-001).
//
// A click selects a track, a double click loads it into the deck chosen on the right, and a folder
// opens on the same gesture. Selection is a real state here: the row stays lit, the header shows what
// is chosen, and the Load button acts on it — a list you cannot pick from is a picture of a list.
//
// The way up is the first row of the list (".."), not a button of its own: that is how every file
// manager on this desktop works, and a separate button is a second way to say the same thing.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window

import "../controls"

import "../mixer"

Pane {
    id: browser
    objectName: "browserPanel"

    // Which deck a double click loads into; the header shows it, nothing is assumed.
    property string target: "A"
    /// The decks the chosen layout puts on the screen: the shell says which, and the browser offers
    /// exactly those as targets. Default is every deck, for a panel built outside the shell.
    property var shownDecks: ["A", "B", "C", "D"]
    // What the last activation did: read by --browser-check, so the click path can be measured.
    property string lastAction: ""
    // How many times the deck buttons have been built. A delegate rebuilt under the hand is a button that has to cancel
    // the press it just took, and the count is the cheapest way to see it happen (owner's report, 06.12).
    property int deckButtonBirths: 0
    // The last nudge the panel asked for, as a number: applied once, so a step is never taken twice.
    property int browserStepSeen: 0
    // A load in flight: what was asked for, and how long the deck has had to take it.
    property string pendingDeck: ""
    property string pendingPath: ""
    property int pendingTicks: 0
    // A load pressed while the page was still on its way: the cursor already names the place, and
    // the press waits for its row instead of being refused. Loading right after the window opens is
    // the first thing a DJ does, and a refused press there reads as a dead button (owner's report, 14.12).
    property string waitingLoadDeck: ""
    // Which section the list is showing. The browser object holds the mode; this is its name, so the
    // rail can light the row the list belongs to instead of guessing.
    readonly property string section: Browser.mode === "playlists" ? "playlists"
                                      : (Browser.mode === "collection" ? "collection" : "files")
    // ---- the keys belong to the browser while it is on screen -------------------------------------------
    //
    // The owner's rule (05.12): with the browser open, the arrows, PgUp/PgDown and Home/End walk the list at once,
    // without a click, and the keyboard does not wander off to whatever was pressed last. One dispatcher answers for
    // the list and for the search field, so a hand on the keyboard never has to know which of them has the focus.

    /// The keyboard's navigation, in one place: the list, the search field and the check all come here. True when the
    /// key was used, so a caller can accept it and a field can let the rest through.
    function navigate(event) {
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0;
        const control = (event.modifiers & Qt.ControlModifier) !== 0;
        switch (event.key) {
        case Qt.Key_Up:
            if (control) {
                return false;
            }
            if (shift) {
                moveCursorRow(cursorRow() - 1, true);
            } else {
                stepCursor(-1);
                anchorIndex = cursorRow();
            }
            return true;
        case Qt.Key_Down:
            if (control) {
                return false;
            }
            if (shift) {
                moveCursorRow(cursorRow() + 1, true);
            } else {
                stepCursor(1);
                anchorIndex = cursorRow();
            }
            return true;
        case Qt.Key_PageUp:
            if (control) {
                return false;
            }
            moveCursorRow(cursorRow() - pageRows(), shift);
            return true;
        case Qt.Key_PageDown:
            if (control) {
                return false;
            }
            moveCursorRow(cursorRow() + pageRows(), shift);
            return true;
        case Qt.Key_Home:
            if (control) {
                return false;
            }
            moveCursorRow(0, shift);
            return true;
        case Qt.Key_End:
            // Ctrl+End is the end of the collection, not of the page that happens to be read.
            if (control) {
                Browser.jumpToLast();
            } else {
                moveCursorRow(showingRows.length - 1, shift);
            }
            return true;
        default:
            return false;
        }
    }

    /// The list's own keys, wherever in the list the focus stands: on the view, or on the row a click left the
    /// focus on. A clicked row is the active focus item, and `Keys.onPressed` of the view is then not called at
    /// all — every key without a handler of its own (Home, End, PageUp, PageDown, the deck digits) went dead after
    /// the first click (measured, 10.12). Callers accept the key when this answers true.
    function listKeys(event) {
        // A page moves the cursor, not just the picture: PgUp/PgDown are the same step as an
        // arrow, only longer, and with Shift they carry the selection with them.
        const shift = (event.modifiers & Qt.ShiftModifier) !== 0;
        const control = (event.modifiers & Qt.ControlModifier) !== 0;
        if (!control && event.key === Qt.Key_PageUp) {
            moveCursorRow(cursorRow() - pageRows(), shift);
            return true;
        }
        if (!control && event.key === Qt.Key_PageDown) {
            moveCursorRow(cursorRow() + pageRows(), shift);
            return true;
        }
        // Home and End are the same jump with and without Shift: the cursor goes to the first
        // (last) row, and with Shift the run goes with it from the anchor.
        if (!control && event.key === Qt.Key_Home) {
            moveCursorRow(0, shift);
            return true;
        }
        if (event.key === Qt.Key_End) {
            // Ctrl+End is the end of the collection, not the end of the page that happens to be
            // read: the shell reads the rest first, then stands on the last row. End alone stays
            // the end of what has arrived (owner's decision, 02.12).
            if (control) {
                Browser.jumpToLast();
            } else {
                moveCursorRow(showingRows.length - 1, shift);
            }
            return true;
        }
        const deck = ["1", "2", "3", "4"].indexOf(event.text);
        if (deck >= 0) {
            loadInto(deckIds[deck]);
            return true;
        }
        return false;
    }

    /// True when `item` sits inside a field the DJ is typing in: a field keeps the keys it needs.
    ///
    /// Asked by type, never by the name `toString()` prints: in Qt 6 that name is `TextField_QMLTYPE_4`, not
    /// `QQuickTextField`, and a test against the old spelling answered "not a field" about a field — the list
    /// then took the keys back from the search box on the same click that gave them to it (owner's report, 10.12).
    /// The whole family that takes typed text is named, so a second field cannot be forgotten.
    function typingIn(item) {
        let node = item;
        while (node) {
            if (node instanceof TextField || node instanceof TextArea || node instanceof TextInput
                    || node instanceof TextEdit || node instanceof SpinBox) {
                return true;
            }
            node = node.parent;
        }
        return false;
    }

    /// True when `item` belongs to an open popup or menu: that is its own place, and the browser waits for it.
    function insidePopup(item) {
        let node = item;
        while (node) {
            if (node === Overlay.overlay) {
                return true;
            }
            node = node.parent;
        }
        return false;
    }

    /// The list takes the keyboard: on open, and again whenever focus wandered to something that is not a field.
    function takeKeys() {
        if (visible && list && list.visible) {
            list.forceActiveFocus();
        }
    }

    /// Focus left the list for something that does not type: the browser takes the keys back, so the next arrow walks
    /// the list instead of doing nothing.
    function takeKeysIfLost() {
        if (!visible) {
            return;
        }
        // The window itself, not the type of the same name: `Window.window` is the window the panel stands in,
        // and its `activeFocusItem` is where the keys are right now.
        const win = Window.window;
        const item = win ? win.activeFocusItem : null;
        if (item && (typingIn(item) || insidePopup(item))) {
            return;
        }
        takeKeys();
    }

    onVisibleChanged: if (visible) {
        Qt.callLater(takeKeys);
    }

    // The table is the collection's table, and a playlist is drawn by the same one: the same header, the
    // same cells, the same widths. Everything that belongs to the table asks this, never the section's
    // name, so a new place with tracks gets the table without a second set of conditions.
    readonly property bool tabular: browser.section === "collection" || Browser.inPlaylists

    // Where the playlist tree stands: `all`, or a folder, or the playlist the DJ opened. `All` and a
    // folder are places, not playlists — the right side of the panel is for tracks (owner's decision,
    // 14.11.2026) — and the place is remembered so the tree can light it.
    property string playlistPlace: "all"
    property string playlistPlaceName: ""
    // The rail the panel walks with Shift held: the three places and, inside the playlists, the rows of the tree. A folded
    // folder hides its children — the tree is a filter over the rows the engine publishes, not a second model.
    // The whole tree under `Playlists`, open or closed: the section is a level too, and closing it is what the press does when
    // the cursor stands on the section itself.
    property int placeSeen: 0
    property int placeToggleSeen: 0
    // The name a dialog is asking for, and what it will do with it when the DJ says yes.
    property string askedName: ""
    property string askedWhat: ""
    // A playlist being carried by the hand: which one, where the row was when the press came, and which
    // folder it would drop into. A drag of a list row is done by the hand and hit-tested, not by moving the
    // delegate: a ListView writes the delegate's `y` on every layout, and `drag.target` on it is a fight
    // the view wins.
    // A row carried inside the open playlist: which row, and the boundary it would be inserted at — the
    // plate between two rows that the DJ sees while the hand is down (owner's decision, 15.11.2026).
    property int playlistDragRow: -1
    property int playlistInsertAt: -1
    property int draggedPlaylist: 0
    property real draggedFromY: 0
    property bool draggingPlaylist: false
    property bool playlistDropKnown: false
    property string playlistDropFolder: ""

    /// The folder a playlist would drop into at this scene point: a folder row of the tree, or the
    /// `Playlists` entry of the rail (the root). `null` is no target at all.
    function playlistDropAt(sceneX, sceneY) {
        const tree = playlistTreeList;
        if (tree !== null && tree.visible) {
            const local = tree.mapFromItem(null, sceneX, sceneY);
            if (local.x >= 0 && local.x <= tree.width && local.y >= 0 && local.y <= tree.height) {
                const at = tree.indexAt(local.x, local.y);
                if (at >= 0 && at < Browser.playlistTree.length) {
                    const node = Browser.playlistTree[at];
                    if (node.kind === "folder") {
                        return {folder: node.folder, name: node.name};
                    }
                }
                return null;
            }
        }
        const entry = browser.sectionRow("playlists");
        if (entry !== null && entry !== undefined) {
            const local = entry.mapFromItem(null, sceneX, sceneY);
            if (local.x >= 0 && local.x <= entry.width && local.y >= 0 && local.y <= entry.height) {
                return {folder: "", name: qsTr("the root")};
            }
        }
        return null;
    }

    /// Carry the row under the cursor one place up (`-1`) or down (`+1`). The keys and the plate both end
    /// in the same command, and the cursor stays on the track it was on.
    function moveCurrentRow(delta) {
        const from = browser.cursorRow();
        const to = from + delta;
        if (!Browser.inPlaylists || from < 0 || to < 0 || to >= Browser.playlistRows.length) {
            return false;
        }
        Browser.playlistReorder(from, to);
        browser.lastAction = "row " + (from + 1) + " moved to " + (to + 1);
        return true;
    }

    /// The boundary a carried row would be inserted at, for a point of the window: `0` is above the first
    /// row, `count` is below the last. `-1` is no boundary at all — outside the list.
    function playlistInsertIndexAt(sceneX, sceneY) {
        if (!Browser.inPlaylists || list === null) {
            return -1;
        }
        const local = list.mapFromItem(null, sceneX, sceneY);
        if (local.x < 0 || local.x > list.width || local.y < 0 || local.y > list.height) {
            return -1;
        }
        const contentY = local.y + list.contentY;
        const at = Math.round(contentY / browser.rowHeight);
        return Math.max(0, Math.min(Browser.playlistRows.length, at));
    }

    /// Caret of the rail's entry for a section, found by its name: a Repeater's delegates have no ids of their own.
    function sectionRow(key) {
        const rail = sectionsRail;
        for (let index = 0; index < rail.children.length; ++index) {
            const child = rail.children[index];
            if (child.objectName === "section_" + key) {
                return child;
            }
        }
        return null;
    }

    // Ctrl with the arrows carries the current row one place up or down: the hand on the keys must be able
    // to fix an order without the mouse (owner's decision, 15.11.2026). A shortcut rather than a key handler
    // on the list: the shortcut belongs to the window and does not depend on which row has the focus.
    Shortcut {
        objectName: "playlistRowUp"
        sequence: "Ctrl+Up"
        enabled: Browser.inPlaylists
        onActivated: browser.moveCurrentRow(-1)
    }
    Shortcut {
        objectName: "playlistRowDown"
        sequence: "Ctrl+Down"
        enabled: Browser.inPlaylists
        onActivated: browser.moveCurrentRow(1)
    }

    // Ctrl+End reads the rest of the collection and stands on its last row. A shortcut for the same reason the
    // row moves above are shortcuts: the combination belongs to the window, not to whichever row happens to
    // hold the focus — and a focused row is exactly where the key stops being delivered (measured, 10.12).
    Shortcut {
        objectName: "browserEndOfList"
        sequence: "Ctrl+End"
        enabled: browser.visible
        onActivated: Browser.jumpToLast()
    }

    // The rows the DJ picked: a list of paths, so a folder and a file can travel to the collection
    // together. Ctrl toggles one, Shift takes the run between the anchor and the click.
    property var selection: []
    property bool playlistPlanPending: false
    property int playlistPlanCommandId: 0
    property var playlistPlanResult: null
    property var playlistPreviewTracks: []
    property var playlistPlanEnergySegments: []
    property string playlistPlanFolder: ""
    property string playlistPlanStartFingerprint: ""
    property real playlistPlanMinSeconds: 0
    property real playlistPlanMaxSeconds: 0
    readonly property real playlistPreviewDuration: {
        let total = 0;
        for (const track of browser.playlistPreviewTracks) {
            total += Number(track.duration_seconds || 0);
        }
        return total;
    }
    readonly property bool playlistPreviewWithinBounds: browser.playlistPlanResult !== null
        && browser.playlistPreviewTracks.length > 0
        && browser.playlistPreviewDuration >= browser.playlistPlanMinSeconds
        && browser.playlistPreviewDuration <= browser.playlistPlanMaxSeconds

    /// Auto cues is available only when every selected collection row has the full deep analysis.
    readonly property bool selectedTracksAreDeep: {
        const rows = browser.showingRows;
        const chosen = browser.selection;
        if (chosen.length === 0) {
            return false;
        }
        for (const path of chosen) {
            let selectedRow = null;
            for (const row of rows) {
                if (row.path === path) {
                    selectedRow = row;
                    break;
                }
            }
            if (selectedRow === null || browser.analysisLevel(selectedRow) !== "deep") {
                return false;
            }
        }
        return true;
    }

    /// The rows the rail offers: collection, playlists, the tree under them, files. One flat list, so one index
    /// names the cursor's place and nothing else has to agree with it.
    readonly property var railRows: {
        const rows = [
            {kind: "collection", name: "Collection"},
            {kind: "playlists", name: "Playlists"}
        ];
        if (Browser.inPlaylists) {
            const tree = Browser.playlistTree;
            for (let index = 0; index < tree.length; ++index) {
                rows.push(tree[index]);
            }
        }
        rows.push({kind: "files", name: "Files"});
        return rows;
    }

    /// The rail's single cursor: the index into `railRows` the DJ stands on. It is written in exactly the same
    /// places a click or a step writes, so the marker and the list cannot disagree. It is not derived from the
    /// window's mode — the cursor is its own state and the window follows it (owner's report, 24.11).
    property int railCursor: 0

    /// True once the rail has been put back where the last session left it. Until then a move is the restore
    /// itself and is not written back, or the first write would overwrite what is being restored.
    property bool railSettled: false

    /// A place inside the tree that is still waiting for the engine's playlists: the window opens before the
    /// library does, so the row it names cannot be found on the first pass.
    property string railPending: ""

    /// The index a section key stands at in `railRows`: collection first, playlists after it, files last.
    function sectionIndex(key) {
        if (key === "collection") {
            return 0;
        }
        if (key === "files") {
            return Math.max(0, browser.railRows.length - 1);
        }
        return 1;
    }

    /// The place a rail row names, spelled so it survives a restart: a section, a playlist by its id, a folder by
    /// its path. An index would not do — the tree's rows come and go between runs.
    function placeOf(row) {
        if (!row) {
            return "";
        }
        if (row.kind === "collection" || row.kind === "playlists" || row.kind === "files") {
            return row.kind;
        }
        if (row.kind === "all") {
            return "all";
        }
        if (row.kind === "folder") {
            return "folder:" + row.folder;
        }
        if (row.kind === "playlist") {
            return "playlist:" + row.id;
        }
        return "";
    }

    /// Where the rail's cursor stands, as a place.
    function railPlace() {
        return browser.placeOf(browser.railRows[browser.railCursor]);
    }

    /// The index `railRows` gives a saved place, or -1 when it is not on offer.
    function railIndex(place) {
        const rows = browser.railRows;
        for (let index = 0; index < rows.length; ++index) {
            if (browser.placeOf(rows[index]) === place) {
                return index;
            }
        }
        return -1;
    }

    /// Put the cursor on a tree place, unfolding what hides it. False when the row is not on offer — the playlists
    /// arrive from the engine after the window opens, and a place saved in the tree waits for them.
    function settleRailPlace(place) {
        if (place === "") {
            return false;
        }
        // Cleared first: unfolding the folders emits the tree change that comes back here.
        browser.railPending = "";
        if (!Browser.revealRailPlace(place)) {
            browser.railPending = place;
            return false;
        }
        const index = browser.railIndex(place);
        if (index < 0) {
            browser.railPending = place;
            return false;
        }
        browser.railCursor = index;
        browser.openTreeRow(browser.railRows[index]);
        const treeRow = index - 2;
        if (treeRow >= 0) {
            playlistTreeList.positionViewAtIndex(treeRow, ListView.Contain);
        }
        return true;
    }

    /// Stand the rail where the last session left it. The place is opened first — a tree row can only be reached
    /// through an open tree — and the cursor lands on the row it names. A place this build no longer has, or no
    /// place at all, opens the collection: that is where a first session starts (owner's request, 25.11).
    function restoreRail(place) {
        if (place === "collection" || place === "files" || place === "playlists") {
            browser.railPending = "";
            browser.railCursor = browser.sectionIndex(place);
            browser.showSection(place);
            return;
        }
        if (place === "all" || place.indexOf("folder:") === 0 || place.indexOf("playlist:") === 0) {
            // The tree lives under Playlists, so the section opens first and the node is revealed in it. A tree that
            // is not here yet leaves the place waiting instead of losing it.
            browser.showSection("playlists");
            browser.railCursor = browser.sectionIndex("playlists");
            browser.settleRailPlace(place);
            return;
        }
        browser.railPending = "";
        browser.railCursor = 0;
        browser.showSection("collection");
    }

    /// Clamp the cursor to the rows on offer: the tree appears and disappears under it.
    function clampRailCursor() {
        const count = browser.railRows.length;
        if (count === 0) {
            return;
        }
        browser.railCursor = Math.max(0, Math.min(browser.railCursor, count - 1));
    }

    /// Move the rail's cursor and stand where it lands: a place opens, a tree row opens its playlist or folder.
    function railStep(delta) {
        const rows = browser.railRows;
        if (rows.length === 0) {
            return;
        }
        browser.railCursor = Math.max(0, Math.min(rows.length - 1, browser.railCursor + delta));
        const row = rows[browser.railCursor];
        if (!row) {
            return;
        }
        if (row.kind === "collection" || row.kind === "playlists" || row.kind === "files") {
            browser.showSection(row.kind);
            return;
        }
        browser.openTreeRow(row);
        const treeRow = browser.railCursor - 2;
        if (treeRow >= 0) {
            playlistTreeList.positionViewAtIndex(treeRow, ListView.Contain);
        }
    }

    /// Open or close the level the rail's cursor stands on: the tree under `Playlists`, or a folder's children.
    function railToggle() {
        const rows = browser.railRows;
        const row = rows[browser.railCursor];
        if (!row) {
            return;
        }
        if (row.kind === "collection" || row.kind === "playlists" || row.kind === "files") {
            browser.showSection(row.kind);
            return;
        }
        if (row.kind === "all") {
            Browser.togglePlaylistNode("all", "");
            return;
        }
        if (row.kind === "folder") {
            Browser.togglePlaylistNode("folder", row.folder);
            browser.openTreeRow(row);
            return;
        }
        browser.openTreeRow(row);
    }

        // A click in the tree: `All` and a folder are places to stand in, a playlist opens its tracks.
    function openTreeRow(row) {
        browser.selection = [];
        if (row.kind === "playlist") {
            browser.playlistPlace = "";
            browser.playlistPlaceName = "";
            Browser.openPlaylist(row.id, row.name);
            browser.lastAction = "playlist " + row.name;
            return true;
        }
        browser.playlistPlace = row.kind;
        browser.playlistPlaceName = row.kind === "folder" ? row.folder : "";
        Browser.openPlaylist(0, row.kind === "all" ? "All" : row.name);
        browser.lastAction = row.kind + " " + row.name;
        return true;
    }

    // The places a chosen row sits in the open playlist: a playlist may hold a track twice, so the place
    // is what is removed, not the track.
    function playlistPositions() {
        const positions = [];
        const rows = Browser.playlistRows;
        for (let index = 0; index < rows.length; ++index) {
            if (browser.isChosen(rows[index].path)) {
                positions.push(index);
            }
        }
        return positions;
    }

    // Ask for a name before doing the thing: a playlist made by accident is a playlist the DJ has to find
    // and delete, and a name he cannot see is a name he cannot check.
    function askName(what, current) {
        browser.askedWhat = what;
        browser.askedName = current;
        askNameField.text = current;
        askNameDialog.open();
    }

    function applyAskedName() {
        const name = askNameField.text.trim();
        if (name.length > 0) {
            const folder = browser.playlistPlace === "folder" ? browser.playlistPlaceName : "";
            if (browser.askedWhat === "new-playlist") {
                Browser.playlistCreate(name, folder);
                browser.lastAction = "playlist " + name + " created";
            } else if (browser.askedWhat === "new-folder") {
                Browser.playlistFolderCreate(folder.length > 0 ? folder + "/" + name : name);
                browser.lastAction = "folder " + name + " created";
            } else if (browser.askedWhat === "rename-playlist") {
                Browser.playlistRename(playlistMenu.row === null ? 0 : playlistMenu.row.id, name);
                browser.lastAction = "playlist renamed to " + name;
            } else if (browser.askedWhat === "rename-folder") {
                Browser.playlistFolderRename(browser.playlistPlaceName,
                                             browser.playlistPlaceName + "/" + name);
                browser.lastAction = "folder renamed to " + name;
            }
        }
        askNameDialog.close();
    }
    /// The face of the two lists: the system's fixed-pitch font at the size the browser is set to. The
    /// panel never names a family — asking the desktop for "the monospaced one" is the whole point.
    readonly property font listFace: Qt.font({
        family: UiSettings.monoFamily,
        pixelSize: browser.listFont
    })
    /// The chosen tracks whose grid is locked. A locked grid is the DJ's decision, so the analysis stands
    /// down for these: the collection cannot rewrite what the lock protects.
    readonly property var lockedSelection: {
        // The flags come from their own list: a press changes a flag, not the page, so the rows keep their
        // identity and the list does not move under the DJ.
        const locked = [];
        const flags = Browser.lockedPaths;
        for (const path of browser.selection) {
            if (flags.indexOf(path) >= 0) {
                locked.push(path);
            }
        }
        return locked;
    }
    property int anchorIndex: -1
    /// The anchor's track, so the anchor can survive a page that replaces the rows under it.
    ///
    /// The cursor moving to the bottom of the list asks the collection for the next page, and the answer replaces every
    /// row. The run the DJ is drawing is still the run he meant, so the anchor is a *path*: it is looked up again in the
    /// new list, and only a page that lost that track starts a new run (see the page branch in `onChanged`).
    property string anchorPath: ""

    /// Put the anchor on a row: the index for this list, and the track behind it.
    function setAnchor(index) {
        const row = browser.showingRows[index];
        browser.anchorIndex = index;
        browser.anchorPath = row !== undefined ? row.path : "";
    }

    /// Start a new run: there is nothing to keep.
    function clearAnchor() {
        browser.anchorIndex = -1;
        browser.anchorPath = "";
    }

    // What the engine says about the import, if one was started since it came up.
    readonly property var importState: Bridge.snapshot !== undefined && Bridge.snapshot.import !== undefined
                                       ? Bridge.snapshot.import : null
    // The batch exists from the moment the command leaves this panel, not from the first snapshot that says so. A
    // fast import (four files, one and a half seconds) otherwise shows its window for a blink — or not at all when
    // the next snapshot carries `running: false` already (owner's report, Windows, 2026-11-19).
    property bool importPending: false
    // The batch the engine had already reported when this one was asked for. Its last word is `running: false`
    // and says nothing about the batch that has just started: without remembering it, the window for the new
    // batch would never open (the second import of a session).
    property string importBaseline: ""
    property bool importSawRunning: false
    /// Whether the batch under the list has been seen running: the refresh waits for it to stop, so the rows the DJ is
    /// reading stay where they are while the files are written (owner's report, 27.11).
    property bool importSawRunningForList: false
    // How the window is shown: from our own note, until the engine's word about *this* batch.
    // The window is shown by our own note or by the engine's word, whichever comes first: a batch started by
    // something other than this panel (a check, a future caller) still gets its window.
    readonly property bool importShowing: importPending
                                          || (importState !== null && importState.running === true)
    function importSignature(state) {
        if (state === null || state === undefined) {
            return "";
        }
        return "%1/%2/%3/%4".arg(state.total).arg(state.placed).arg(state.skipped).arg(state.failed);
    }
    readonly property var importQuestion: browser.importState !== null
                                          && browser.importState.question !== undefined
                                          ? browser.importState.question : null
    // The engine has the last word, but only about the batch it was asked about: a state that was already finished
    // when the command left is the previous batch, and a state that is running is this one.
    onImportStateChanged: {
        // The list is read again once the batch has stopped, and never under it: every answer replaces every row, and a
        // replaced row is a list that jumps under the eye. A rescan was asked for again every 900 ms, and that was
        // exactly the jerk the DJ saw (owner's report, 27.11). A rescan and an import are one batch here — the engine
        // reports both through the same state — so the latch is per batch, and the engine's word is what ends it.
        if (importState !== null && importState.running === true) {
            importSawRunningForList = true;
        } else if (importSawRunningForList) {
            importSawRunningForList = false;
            if (browser.section === "collection") {
                Browser.refreshCollection();
            }
        }
        if (!importPending || importState === null) {
            return;
        }
        // The numbers the window draws, in the journal: a window of zeros is then a fact with a name, not a report.
        Bridge.note("import state %1 of %2 added, %3 skipped, %4 failed, %5"
                    .arg(importState.done).arg(importState.total)
                    .arg(importState.skipped).arg(importState.failed)
                    .arg(importState.running === true ? "running" : "stopped"));
        if (importState.running === true) {
            importSawRunning = true;
            return;
        }
        if (importState.running === false &&
                (importSawRunning || importSignature(importState) !== importBaseline)) {
            importPending = false;
            importSawRunning = false;
        }
    }
    // A batch that never reports back must not leave a modal window in the way for ever.
    Timer {
        interval: 120000
        running: browser.importPending
        repeat: false
        onTriggered: {
            browser.importPending = false;
            Bridge.note("import: no word from the engine in two minutes, the window is put away");
        }
    }

    // What the engine says about the analysis started from this panel.
    readonly property var analysisState: Bridge.snapshot !== undefined && Bridge.snapshot.analysis !== undefined
                                         ? Bridge.snapshot.analysis : null

    // The numbers land in the files, not in a snapshot: the list is read again once, when the batch stops.
    // Once, not on every snapshot: the snapshot also carries the meters and the playheads, and a refresh
    // on each of those reopens the collection under the answer that is already on its way — the list then
    // never fills, because every answer is an answer to a question that has just been replaced.
    property bool analysisWasRunning: false
    /// Read the open list again after a batch: the collection and a playlist are both lists of the same
    /// rows, and a measurement that lands in one and not the other leaves the DJ looking at old numbers.
    /// Whether the order of the open list depends on a column a batch fills. Sorted by tempo, key or length the rows
    /// have to move, and a read of the page is the only thing that moves them; sorted by artist, album, title, or in a
    /// playlist, nothing the batch writes can move a row, and the numbers arrived in the patches already (owner's
    /// question, 11.12: why touch the list at all when it is already showing the numbers).
    function orderFollowsTheMeasure() {
        if (Browser.inPlaylists) {
            // A playlist is the DJ's own order, never sorted: the batch cannot move a row in it.
            return false;
        }
        const keys = Browser.collectionSort;
        if (keys === undefined || keys === null) {
            return false;
        }
        for (let index = 0; index < keys.length; ++index) {
            const column = keys[index] !== null && keys[index] !== undefined
                           ? String(keys[index].column) : "";
            if (column === "bpm" || column === "key" || column === "time") {
                return true;
            }
        }
        return false;
    }

    function refreshAfterAnalysis() {
        Bridge.refreshStemPresence();
        if (!browser.orderFollowsTheMeasure()) {
            // Nothing to reorder: the rows in hand take the numbers, and the list is left where the DJ has it.
            Browser.foldRows(Bridge.rowPatches);
            return;
        }
        browser.resetInFlight = true;
        browser.revealOnNextRows = true;
        browser.resetSettle.restart();
        Browser.refreshCollection();
    }
    onAnalysisStateChanged: {
        const running = browser.analysisState !== null && browser.analysisState.running === true;
        if (analysisWasRunning && !running) {
            refreshAfterAnalysis();
        }
        analysisWasRunning = running;
        // The window of a batch follows the same rule as the import window: it exists from the moment the batch is
        // asked for, and the engine's word about *this* batch closes it. See `analyzePending` below.
        if (browser.analyzePending && browser.analysisState !== null) {
            if (running) {
                browser.analyzeSawRunning = true;
            }
            Bridge.note("analyze state %1 of %2 measured, %3 failed, %4"
                        .arg(browser.analysisState.done).arg(browser.analysisState.total)
                        .arg(browser.analysisState.failed)
                        .arg(running ? "running" : "stopped"));
            // The window closes on the engine's word about this batch: it ran (seen running), it changed the
            // numbers, or it is over and said so with a count. A batch that measured nothing is still over.
            if (!running && (browser.analyzeSawRunning
                             || analyzeSignature(browser.analysisState) !== browser.analyzeBaseline
                             || (browser.analysisState.total !== undefined
                                 && browser.analysisState.total > 0
                                 && browser.analysisState.done >= browser.analysisState.total))) {
                browser.analyzePending = false;
                browser.analyzeSawRunning = false;
                refreshAfterAnalysis();
            }
        }
    }

    function isChosen(path) {
        return browser.selection.indexOf(path) >= 0;
    }

    function choose(index, modifiers) {
        if (index < 0 || index >= browser.showingRows.length) {
            return;
        }
        const path = browser.showingRows[index].path;
        let chosen = browser.selection.slice();
        if ((modifiers & Qt.ShiftModifier) !== 0 && browser.anchorIndex >= 0) {
            const from = Math.min(browser.anchorIndex, index);
            const to = Math.max(browser.anchorIndex, index);
            chosen = [];
            for (let row = from; row <= to; ++row) {
                chosen.push(browser.showingRows[row].path);
            }
        } else if ((modifiers & Qt.ControlModifier) !== 0) {
            const at = chosen.indexOf(path);
            if (at >= 0) {
                chosen.splice(at, 1);
            } else {
                chosen.push(path);
            }
            browser.setAnchor(index);
        } else {
            chosen = [path];
            browser.setAnchor(index);
        }
        browser.selection = chosen;
    }

    // One file goes straight in: the confirmation exists for batches, not for a single click.
    function askImport() {
        const chosen = browser.selection.slice();
        Bridge.note("import asked: %1 selected, section %2, folder %3"
                    .arg(chosen.length).arg(browser.section).arg(browser.folder));
        if (chosen.length === 0) {
            browser.lastAction = "nothing to add";
            Bridge.note("import asked with nothing selected: the button will say so and send nothing");
            return false;
        }
        if (chosen.length === 1 && Browser.entryIsFile(chosen[0])) {
            browser.startImport(chosen, true);
            return true;
        }
        importDialog.open();
        return true;
    }

    /// Play the open playlist by itself, from the chosen row when exactly one is chosen.
    function startAutoMix() {
        if (Browser.playlistId === 0) {
            return;
        }
        const positions = browser.playlistPositions();
        const from = positions.length === 1 ? positions[0] : 0;
        const stored = Settings.value("engine:automix.fade_seconds");
        const fade = stored === undefined || stored === null || stored === ""
                     ? 4.0 : Number(stored);
        const match = Settings.value("engine:automix.beat_match");
        const limit = Settings.value("engine:automix.beat_match_percent");
        Bridge.automixStart(Browser.playlistId, from, fade,
                            match === undefined || match === null ? true : Boolean(match),
                            limit === undefined || limit === null || limit === "" ? 10.0 : Number(limit));
    }

    /// True while a playlist plays itself: the header's button then offers the stop (owner's request, 03.12).
    readonly property bool autoMixRunning: Bridge.autoMixRunning

    /// Measure the chosen tracks: one batch, with a window that says how far it has come. A single
    /// track asks nothing — there is nothing to decide — and goes straight to the progress.
    function analyzeSelection() {
        // The locked tracks are left out rather than measured: the engine refuses them anyway, and a
        // batch that quietly rewrote a locked grid would be the one thing the lock exists to prevent.
        const chosen = [];
        for (const path of browser.selection) {
            if (browser.lockedSelection.indexOf(path) < 0) {
                chosen.push(path);
            }
        }
        const skipped = browser.selection.length - chosen.length;
        if (chosen.length === 0) {
            browser.lastAction = skipped > 0 ? "all chosen tracks are locked" : "nothing to analyse";
            return false;
        }
        if (skipped > 0) {
            browser.lastAction = "analysing %1, %2 locked".arg(chosen.length).arg(skipped);
        }
        if (chosen.length === 1) {
            browser.beginAnalyze();
            Bridge.analyzePaths(chosen, true);
            if (skipped === 0) {
                browser.lastAction = "analysing 1";
            }
            return true;
        }
        analyzeDialog.paths = chosen;
        Bridge.note("analyze dialog opened with %1 paths, %2 locked of %3 chosen"
                    .arg(chosen.length).arg(skipped).arg(browser.selection.length));
        analyzeDialog.open();
        return true;
    }

    /// Measure the detailed features of the chosen tracks: Base when missing, then deep-1. The
    /// same batch and progress window as Analyze; locked tracks are left out for the same reason.
    function analyzeDetailedSelection() {
        const chosen = [];
        for (const path of browser.selection) {
            if (browser.lockedSelection.indexOf(path) < 0) {
                chosen.push(path);
            }
        }
        const skipped = browser.selection.length - chosen.length;
        if (chosen.length === 0) {
            browser.lastAction = skipped > 0 ? "all chosen tracks are locked" : "nothing to analyse";
            return false;
        }
        browser.beginAnalyze();
        Bridge.analyzeDetailed(chosen);
        browser.lastAction = "detailed analysis of %1%2"
            .arg(chosen.length)
            .arg(skipped > 0 ? ", %1 locked".arg(skipped) : "");
        return true;
    }

    /// Create stem audio only; analysis locks protect metadata edits, not derived audio files.
    function createStemsSelection() {
        const chosen = browser.selection.slice();
        if (chosen.length === 0) {
            browser.lastAction = "nothing selected";
            return false;
        }
        browser.beginAnalyze();
        Bridge.createStems(chosen);
        browser.lastAction = "creating stems for %1 track(s)".arg(chosen.length);
        return true;
    }

    function openPlaylistPlanner(path) {
        browser.playlistPlanStartFingerprint = "";
        if (path !== undefined && path.length > 0) {
            const rows = Browser.trackRows([path]);
            if (rows.length > 0) {
                browser.playlistPlanStartFingerprint = String(rows[0].fingerprint || "");
            }
        }
        browser.playlistPlanFolder = browser.playlistPlace === "folder"
                                     ? browser.playlistPlaceName : "";
        playlistNameField.text = "";
        playlistMinField.text = "";
        playlistMaxField.text = "";
        playlistGenresField.text = "";
        playlistEnergyField.text = "30:0.5";
        playlistPlanInputDialog.open();
    }

    function submitPlaylistPlan() {
        const name = playlistNameField.text.trim();
        const minMinutes = Number(playlistMinField.text);
        const maxMinutes = Number(playlistMaxField.text);
        const genres = playlistGenresField.text.split(",").map(value => value.trim()).filter(value => value.length > 0);
        const segments = [];
        for (const item of playlistEnergyField.text.split(";")) {
            const parts = item.trim().split(":");
            const minutes = parts.length === 2 ? Number(parts[0]) : NaN;
            const energy = parts.length === 2 ? Number(parts[1]) : NaN;
            if (!Number.isFinite(minutes) || minutes <= 0 || !Number.isFinite(energy)
                    || energy < 0 || energy > 1) {
                browser.lastAction = "energy segments use minutes:energy, separated by semicolons; energy is 0–1";
                return false;
            }
            segments.push({duration_seconds: minutes * 60, energy: energy});
        }
        if (name.length === 0 || !Number.isFinite(minMinutes) || minMinutes <= 0
                || !Number.isFinite(maxMinutes) || maxMinutes < minMinutes || segments.length === 0) {
            browser.lastAction = "enter a playlist name and valid minimum/maximum durations";
            return false;
        }
        browser.playlistPlanMinSeconds = minMinutes * 60;
        browser.playlistPlanMaxSeconds = maxMinutes * 60;
        browser.playlistPlanEnergySegments = segments;
        browser.playlistPlanResult = null;
        const request = {
            genres: genres,
            duration_min_seconds: browser.playlistPlanMinSeconds,
            duration_max_seconds: browser.playlistPlanMaxSeconds,
            energy_segments: segments,
            start_fingerprint: browser.playlistPlanStartFingerprint.length > 0
                               ? browser.playlistPlanStartFingerprint : null
        };
        browser.playlistPlanCommandId = Bridge.planPlaylist(request);
        if (browser.playlistPlanCommandId <= 0) {
            browser.lastAction = "playlist preview could not be sent to the engine";
            return false;
        }
        browser.playlistPlanPending = true;
        browser.playlistPreviewTracks = [];
        playlistPlanInputDialog.close();
        playlistPlanPreviewDialog.open();
        browser.lastAction = "building playlist preview";
        return true;
    }

    function receivePlaylistPlan() {
        const state = Bridge.snapshot !== undefined && Bridge.snapshot.playlist_plan !== undefined
                      ? Bridge.snapshot.playlist_plan : null;
        if (!browser.playlistPlanPending || state === null
                || Number(state.id) !== browser.playlistPlanCommandId) {
            return;
        }
        browser.playlistPlanPending = false;
        browser.playlistPlanResult = state;
        browser.playlistPreviewTracks = state.tracks ? state.tracks.slice() : [];
        playlistEnergyCanvas.requestPaint();
    }

    function movePlaylistPreview(index, delta) {
        const target = index + delta;
        if (target < 0 || target >= browser.playlistPreviewTracks.length) {
            return;
        }
        const tracks = browser.playlistPreviewTracks.slice();
        const moved = tracks.splice(index, 1)[0];
        tracks.splice(target, 0, moved);
        browser.playlistPreviewTracks = tracks;
        playlistEnergyCanvas.requestPaint();
    }

    function removePlaylistPreview(index) {
        const tracks = browser.playlistPreviewTracks.slice();
        tracks.splice(index, 1);
        browser.playlistPreviewTracks = tracks;
        playlistEnergyCanvas.requestPaint();
    }

    function savePlaylistPreview() {
        if (!browser.playlistPreviewWithinBounds) {
            return;
        }
        const tracks = browser.playlistPreviewTracks.map(track => ({
            fingerprint: track.fingerprint,
            path: track.path
        }));
        Bridge.editPlaylists({CreateWithTracks: {
            name: playlistNameField.text.trim(),
            folder: browser.playlistPlanFolder,
            tracks: tracks
        }});
        browser.lastAction = "generated playlist requested: " + playlistNameField.text.trim();
        playlistPlanPreviewDialog.close();
    }

    /// Ask the engine to add cues only where full deep analysis exists; the engine owns that gate and the save.
    function autoCuesSelection() {
        const chosen = [];
        for (const path of browser.selection) {
            if (browser.lockedSelection.indexOf(path) < 0)
                chosen.push(path);
        }
        const skipped = browser.selection.length - chosen.length;
        if (chosen.length === 0) {
            browser.lastAction = skipped > 0 ? "all chosen tracks are locked" : "nothing selected";
            return false;
        }
        Bridge.autoCues(chosen);
        browser.lastAction = "Auto cues requested for %1%2"
            .arg(chosen.length)
            .arg(skipped > 0 ? ", %1 locked".arg(skipped) : "");
        return true;
    }

    function startImport(paths, parallel) {
        // An empty list is not a request: sending it would put a command in the journal with nothing in it and tell
        // the DJ only that nothing happened.
        if (!paths || paths.length === 0) {
            browser.lastAction = "nothing to add";
            Bridge.note("import refused here: nothing selected");
            return false;
        }
        const root = LayoutState.roomiestRoot();
        Bridge.note("import sending %1 path(s) to %2, first %3".arg(paths.length).arg(root).arg(paths[0]));
        browser.importBaseline = importSignature(browser.importState);
        browser.importSawRunning = false;
        browser.importPending = true;
        Bridge.importPaths(paths, root, parallel);
        browser.lastAction = "import " + paths.length + " into " + root;
        return true;
    }

    // The collection's columns: order and widths are a setting, because what matters in a table is
    // the DJ's business. Widths are shares of the list, so a wider window does not lose the shape.
    readonly property var columns: LayoutState.collectionColumns
    function columnId(index) {
        return index < columns.length ? columns[index].id : "";
    }
    function columnShare(index) {
        return index < columns.length ? columns[index].width : 0;
    }
    // The row number sits in its own gutter to the left of the columns. It is a position, not data: it cannot
    // be dragged away, sorted or hidden, and every column shares what is left of the width after it.
    readonly property real numberWidth: LayoutState.collectionNumberWidth > 0
                                        ? Math.round(LayoutState.collectionNumberWidth)
                                        : Math.round(browser.listFont * 2.4)
    // The lock column sits beside the number: a locked grid is a fact about the track, and the DJ reads it
    // where he reads the position. Empty for a track nobody locked, so the list stays quiet.
    readonly property real lockWidth: Math.round(browser.listFont * 1.6)
    // Fixed status gutter: the analysis-level square and the optional stem glyph sit together beside
    // the lock. Neither is sortable or hideable.
    readonly property real analysisWidth: Math.round(browser.listFont * 2.4)

    /// The colour of the analysis square: four levels, four colours, one rule — the same reading
    /// everywhere, so a colour is never a surprise. Unknown strings read as `none` (red).
    function analysisColour(level) {
        switch (level) {
        case "base": return "#ffeb3b";           // bright yellow
        case "detailed": return "#9e9e9e";       // gray
        case "deep": return "#f2f2f2";           // white
        default: return "#e0453a";               // red — none
        }
    }

    /// The level a row carries, as the engine last knew it.
    function analysisLevel(entry) {
        return String(browser.rowField(entry, "analysis_level", "none"));
    }
    function columnWidth(index, total) {
        return columnShare(index) * (total - numberWidth - lockWidth - analysisWidth);
    }
    function columnX(index, total) {
        let x = numberWidth + lockWidth + analysisWidth;
        for (let i = 0; i < index && i < columns.length; ++i) {
            x += columns[i].width * (total - numberWidth - lockWidth - analysisWidth);
        }
        return x;
    }
    // Which column the pointer is over: the drop target of a dragged header.
    /// Move the cursor by one row and remember it: the keyboard is a hand too.
    ///
    /// The row is counted from the remembered cursor, not from the view's index: the index follows the
    /// cursor through a binding, and reading it in the same call gives the row the list had before the
    /// key — the view then moves a step behind the hand.
    function stepCursor(delta) {
        const count = browser.showingRows.length;
        if (count === 0) {
            return;
        }
        const row = Browser.rowOf(Browser.cursor);
        const from = row < 0 ? 0 : row;
        const next = Math.max(0, Math.min(count - 1, from + delta));
        Browser.setCursor(browser.showingRows[next].path);
        // The row the DJ is on sits in the middle of the window, not against its edge: a list that
        // parks the cursor under the last visible row gives the eye nothing below it to read next.
        list.positionViewAtIndex(next, ListView.Center);
    }

    // The engine is the channel between the panel and this window: the browse encoder asks for a row, and the row the
    // cursor stands on is published back so a press of the encoder knows what to load. The list that is showing decides
    // what a step means — a folder, the collection and a playlist are three different lists.
    // How many rows the engine had written when the list in hand was last asked for. A number that moved means the
    // record changed behind the list — an edit of the grid, a measurement, an import — and the list is asked again once.
    // Only the counter is watched: the snapshot also carries the meters and the playheads, and a refresh on each of those
    // reopens the collection under an answer that is already on its way (the rule the analysis window follows too).
    property real librarySeen: -1
    // Waiting for the counter to stand still: a hand on the tempo may write a few grids a second, and the list is asked
    // once, after the last of them.
    Timer {
        id: libraryRefresh
        objectName: "libraryRefresh"
        interval: 400
        repeat: false
        onTriggered: {
            // Each says nothing when its section is not the one open: `refreshCollection` is for the collection,
            // `refreshPlaylist` for the playlist the DJ holds. Both replace every row, so the place is said to be
            // the panel's own before either is asked.
            browser.resetInFlight = true;
            browser.resetSettle.restart();
            Browser.refreshCollection();
            Browser.refreshPlaylist();
        }
    }
    Connections {
        target: Bridge
        function onSnapshotChanged() {
            browser.receivePlaylistPlan();
            const revision = Bridge.snapshot !== undefined && Bridge.snapshot.library_revision !== undefined
                             ? Number(Bridge.snapshot.library_revision) : 0;
            if (browser.librarySeen >= 0 && revision > browser.librarySeen) {
                // Every measured file moves the revision, and a read per file replaces every row under the DJ's eye
                // (owner's report, 11.12). The end of the batch reads the list once; under it the cells take the
                // patches the engine hands them.
                if (!browser.batchRunning) {
                    libraryRefresh.restart();
                }
            }
            browser.librarySeen = revision;
        }
        function onBrowserChanged() {
            if (Bridge.browserStepSeq !== browser.browserStepSeen) {
                browser.browserStepSeen = Bridge.browserStepSeq;
                browser.stepCursor(Bridge.browserStep);
            }
            // The highlight follows the remembered cursor through its own binding, and the list is not scrolled from here: a
            // second `positionViewAtIndex` fights the DJ's own scrolling and the glide it leaves behind outlives the gesture.
            // The engine's cursor is not applied back to the window: the window is the only client that sets it, and putting
            // an older one back in the middle of a Shift+arrow run fights the keys (measured: `--selection-check`,
            // `--scroll-check`). What it is for is the panel — a press of the encoder loads the row it names.
            // And once, when the engine knows nothing yet: a cursor set before the link came up was never published at all,
            // and a press of the panel's encoder then found no row to load. Only the empty case is repeated here — telling
            // the engine the cursor on every snapshot is a command per snapshot, and the traffic it makes keeps a list from
            // settling where the DJ put it (`--scroll-check`: 491 -> 473).
            if (Bridge.browserCursor.length === 0 && Browser.cursor.length > 0) {
                Bridge.browserCursorTo(Browser.cursor);
            }
            // Shift on a deck turns the browse encoder into a walk through the rail, and its press into opening or closing the
            // level the rail stands on. Both arrive as counted asks, so one turn is applied once.
            if (Bridge.browserPlaceSeq !== browser.placeSeen) {
                browser.placeSeen = Bridge.browserPlaceSeq;
                browser.railStep(Bridge.browserPlaceStep);
            }
            if (Bridge.browserPlaceToggleSeq !== browser.placeToggleSeen) {
                browser.placeToggleSeen = Bridge.browserPlaceToggleSeq;
                browser.railToggle();
            }
        }
    }

    // Wherever the cursor goes — a click, an arrow key, the panel's encoder — the engine is told, because a press of the
    // panel's encoder loads the row it points at.
    Connections {
        target: Browser
        function onCursorChanged() {
            Bridge.browserCursorTo(Browser.cursor);
        }
    }

    // The place the rail stands on is part of the session, like the folder: the next start opens where the DJ was.
    // Not while the restore is still running — its own moves are not the DJ's choice. The file is written when the
    // shell exits (owner's request, 25.11).
    Connections {
        target: browser
        function onRailCursorChanged() {
            if (browser.railSettled) {
                // A hand on the rail after the restore: a place still waiting for the tree is no longer where the
                // DJ stands.
                browser.railPending = "";
                Session.rememberRail(browser.railPlace());
            }
        }
    }

    // A saved place inside the tree can be finished only when the engine's playlists arrive: the section opens at
    // once, and the cursor lands on the row when the tree does (owner's report, 25.11).
    Connections {
        target: Browser
        function onPlaylistsChanged() {
            if (browser.railPending !== "") {
                browser.settleRailPlace(browser.railPending);
            }
        }
    }

    /// The row the cursor stands on, or -1 when the list has no cursor yet.
    function cursorRow() {
        const row = Browser.rowOf(Browser.cursor);
        return row < 0 ? -1 : row;
    }

    /// How many rows a page holds: the window's height in rows, less one so the row that was at the
    /// bottom is still visible after the jump (a page move that lands two rows past the edge leaves the
    /// DJ guessing where he came from).
    function pageRows() {
        const height = list.height;
        const step = Math.floor(height / Math.max(1, browser.rowHeight));
        return Math.max(1, step - 1);
    }

    /// The run from the anchor to `index`, inclusive: what Shift+arrow means in every file list.
    ///
    /// The anchor is where the run started — the cursor the first Shift press found, or the row the DJ
    /// last clicked. Growing and shrinking both come from it, which is why the anchor is remembered and
    /// not the previous selection.
    function extendSelectionTo(index) {
        const count = browser.showingRows.length;
        if (count === 0) {
            return;
        }
        const to = Math.max(0, Math.min(count - 1, index));
        if (browser.anchorIndex < 0) {
            browser.setAnchor(Math.max(0, browser.cursorRow()));
        }
        const from = Math.min(browser.anchorIndex, to);
        const last = Math.max(browser.anchorIndex, to);
        const chosen = [];
        for (let row = from; row <= last; ++row) {
            chosen.push(browser.showingRows[row].path);
        }
        browser.selection = chosen;
    }

    /// True while a Shift move is in flight: the cursor changes, and the anchor must not follow it, because
    /// following is exactly what would turn every run into a single row.
    property bool extending: false

    /// Move the cursor to a row, extending the selection from the anchor when `extend` is set.
    function moveCursorRow(index, extend) {
        const count = browser.showingRows.length;
        if (count === 0) {
            return;
        }
        const to = Math.max(0, Math.min(count - 1, index));
        if (extend) {
            browser.extendSelectionTo(to);
        } else {
            // A plain move starts a new run: the next Shift press begins where the hand stopped.
            browser.setAnchor(to);
        }
        // The anchor follows every cursor move that is not a Shift move: the wheel, a load, the lock. A DJ
        // who wheels down the list and then presses Shift+End means from where he is, not from where he was.
        browser.extending = extend;
        Browser.setCursor(browser.showingRows[to].path);
        browser.extending = false;
        list.positionViewAtIndex(to, ListView.Center);
    }

    /// Put the cursor row in the middle of the window.
    ///
    /// A key is not the only way a cursor arrives: a remembered row comes back when the section is
    /// opened, a click lands anywhere in the list, the list itself is rebuilt under the cursor. Qt
    /// scrolls to a new current row on its own, but it scrolls the row to the nearest edge — the very
    /// placement the DJ reported as wrong — so the middle has to be asked for after that scroll.
    function centreOnCursor(attempt) {
        const row = Browser.rowOf(Browser.cursor);
        if (row < 0) {
            return;
        }
        list.positionViewAtIndex(row, ListView.Center);
        // The list is laid out lazily and the window is sized after it: when the cursor comes back while
        // the rows are still arriving, one `positionViewAtIndex` is computed against a half-built list
        // and lands short — the row ends up below the window. Ask again on the next turns until the
        // offset the row needs is the offset the view has.
        const wanted = Math.max(0, Math.min(row * rowHeight + rowHeight / 2 - list.height / 2,
                                            list.contentHeight - list.height));
        const tries = attempt === undefined ? 0 : attempt;
        if (Math.abs(list.contentY - wanted) <= 0.5 || tries >= 12) {
            return;
        }
        Qt.callLater(function () {
            centreOnCursor(tries + 1);
        });
    }

    /// Centre the cursor row only if the window has lost it.
    ///
    /// A key is centred by `stepCursor` itself; this is for the cursor that arrives on its own — the
    /// remembered row of a section being opened, a row rebuilt under the cursor. A click lands on a row
    /// that is already visible, and moving the list under the mouse would put a different row there for
    /// the second click of a double click.
    function centreIfLost() {
        const row = Browser.rowOf(Browser.cursor);
        if (row < 0 || row >= list.count) {
            return;
        }
        const top = row * rowHeight;
        if (top < list.contentY || top + rowHeight > list.contentY + list.height) {
            centreOnCursor();
        }
    }

    // A click selects a row that is already under the pointer; it must not move the list, or the second
    // click of a double click lands on a different row. Everything else that moves the cursor — a key, a
    // remembered row coming back with its section, a list rebuilt under it — centres the row.
    property bool keepScrollOnCursor: false

    /// The scroll the DJ left the list at, and the place to put it back.
    ///
    /// A page answer replaces the whole list: a view handed a new model resets to the top, and the DJ who
    /// pressed the lock on a track in the middle of a collection finds the list at its beginning and the
    /// cursor somewhere off screen. The offset is remembered as the list moves, and put back — exactly, not
    /// centred — when the rows are replaced. `scrollingBack` keeps the restore from being remembered as a
    /// scroll of its own.
    property real keptScrollY: 0
    property bool scrollingBack: false
    /// The page count the list has already taken into account.
    property int seenGeneration: 0
    /// How many rows the list held the last time it changed: a list that is only longer is a page appended
    /// under the scroll, not a new list.
    property int seenRows: 0
    /// A read of the list the panel asked for, whose rows have not arrived yet. Qt parks the view at the top while
    /// it lays a new model out, and with the same number of rows that zero is indistinguishable from a scroll of the
    /// DJ's — it was remembered as his place and the restore then put the window at the beginning (owner's report,
    /// 11.12).
    property bool resetInFlight: false
    /// A read the panel asked for at the end of a batch: the DJ looks for the rows he chose, so the window goes to
    /// them — and to the offset it had when they are on another page.
    property bool revealOnNextRows: false
    /// The guard that lifts the flag when no answer comes: a refresh of a section that is not open asks nothing.
    readonly property var resetSettle: Timer {
        interval: 1200
        repeat: false
        onTriggered: browser.resetInFlight = false
    }

    function rememberScroll() {
        // A reset that lands together with new rows is the view being handed a new model, not the DJ
        // scrolling: the offset worth keeping is the one from before the rows arrived. A read of the *same* rows is
        // the harder case — the count does not change, so the flag above is what tells them apart.
        if (browser.scrollingBack || browser.resetInFlight
                || Browser.entries.length !== browser.seenRows) {
            return;
        }
        browser.keptScrollY = list.contentY;
    }

    /// The rows the DJ chose, in the window: the row in the middle when the list can place it, the offset he left
    /// when it cannot (a list hands one page at a time, and his cursor may be on another). Never the beginning.
    function showTheCursor() {
        const row = Browser.rowOf(Browser.cursor);
        if (row < 0) {
            browser.restoreScrollTo(browser.keptScrollY, 0);
            return;
        }
        browser.restoreScrollTo(Math.max(0, row * rowHeight - (list.height - rowHeight) / 2), 0);
    }

    function restoreScroll() {
        // Two different arrivals wear the same clothes. A page replaced under the DJ's eyes (the lock asks
        // the collection again) must leave the window exactly where he had it; a section opened with a
        // remembered row must put that row in the middle, which is what the DJ expects of a list he is
        // returning to. The row being visible in the window he left is what tells them apart.
        const row = Browser.rowOf(Browser.cursor);
        const top = row * rowHeight;
        const height = list.height;
        const seen = row >= 0 && height > 0 && top + rowHeight > browser.keptScrollY &&
                     top < browser.keptScrollY + height;
        if (!seen) {
            browser.scrollingBack = false;
            browser.centreOnCursor();
            return;
        }
        // The offset can only be put back once the rows are laid out: until then `contentHeight` is the height
        // of a list that has not been built, and clamping to it sets the view short. So the restore is asked
        // again on the next turns — the same remedy the centring uses — until the view holds the offset the
        // DJ left or the budget runs out.
        browser.restoreScrollTo(browser.keptScrollY, 0);
    }

    function restoreScrollTo(wanted, attempt) {
        const tries = attempt === undefined ? 0 : attempt;
        const most = Math.max(0, list.contentHeight - list.height);
        const target = Math.max(0, Math.min(wanted, most));
        browser.scrollingBack = true;
        list.contentY = target;
        browser.scrollingBack = false;
        if (Math.abs(list.contentY - target) <= 0.5 || tries >= 12) {
            // The list may have shrunk under the cursor: then the offset has to give way to the row.
            browser.centreIfLost();
            return;
        }
        Qt.callLater(function () {
            browser.restoreScrollTo(wanted, tries + 1);
        });
    }

    /// Does this snapshot value, anywhere inside it, name the file?
    function snapshotHas(value, name) {
        if (value === null || value === undefined) {
            return false;
        }
        if (Array.isArray(value)) {
            for (let index = 0; index < value.length; ++index) {
                if (browser.snapshotHas(value[index], name)) {
                    return true;
                }
            }
            return false;
        }
        if (typeof value === "object") {
            for (const key in value) {
                if (browser.snapshotHas(value[key], name)) {
                    return true;
                }
            }
            return false;
        }
        return String(value).indexOf(name) >= 0;
    }

    // 200 ms is quick enough to look instant and cheap enough to cost nothing; 300 ticks are a minute,
    // which is what a long lossless file needs before it can be called loaded.
    Timer {
        id: loadWatch
        objectName: "loadWatch"
        interval: 200
        repeat: true
        running: browser.pendingDeck !== ""
        onTriggered: {
            // The name, not the tail of a split on `/`: a Windows path has no forward slash in it, and the load
            // watch then waited for a deck to report a file called `C:\\Users\\…\\x.flac` — which it never would.
            const name = Browser.fileName(browser.pendingPath);
            if (browser.snapshotHas(Bridge.snapshot, name)) {
                browser.lastAction = "loaded " + browser.pendingPath + " into " + browser.pendingDeck;
                browser.pendingDeck = "";
                return;
            }
            browser.pendingTicks += 1;
            if (browser.pendingTicks >= 300) {
                browser.lastAction = "deck " + browser.pendingDeck + " did not take " + name;
                browser.pendingDeck = "";
            }
        }
    }

    Connections {
        target: Browser
        function onCursorChanged() {
            // A Shift press moves the cursor itself, and that move arrives from the engine a moment later — long after the
            // press stopped extending. So the test is not a flag but the list: a cursor that landed **inside the run the
            // DJ drew** is the head of that run, and the anchor stays where the press put it. A cursor that landed outside
            // the run began a new one (owner's report, 25.11: «shift-home» picked 0..39 instead of the anchor's run).
            //
            // A cursor that cannot be placed at all — its track is on another page, so `rowOf` says -1 — is not a new run
            // either: anchoring to -1 wiped the anchor, and the next Shift press began one from the cursor's far end
            // (that is the «0..39» this check kept seeing under load).
            const row = browser.cursorRow();
            if (!browser.extending && row >= 0 && !browser.selection.includes(row)) {
                browser.setAnchor(row);
            }
            if (!browser.keepScrollOnCursor) {
                centreOnCursor();
            }
        }
        // Another list under the cursor: a playlist's page, a section being opened. The anchor of a Shift
        // run counts rows, and rows of the previous list mean other tracks here — a run would cover a
        // stretch nobody asked for.
        function onPlaylistPageChanged() {
            browser.clearAnchor();
        }
        function onModeChanged() {
            browser.clearAnchor();
        }
        function onChanged() {
            // The rows a read asked for are here, so the reset it was allowed to cause has landed.
            browser.resetInFlight = false;
            // Three different arrivals wear the same signal.
            //
            // A page appended under a scroll is the one the DJ never asked to see move: the collection gives
            // its next page while he is wheeling through the list, and the list was centring the cursor on
            // every answer, so the window jumped under his hand (owner's report, 02.12). An append changes
            // nothing here — not the offset, not the centring.
            const rows = Browser.entries.length;
            const replaced = Browser.pageGeneration !== browser.seenGeneration;
            const appended = !replaced && browser.seenRows > 0 && rows > browser.seenRows;
            browser.seenGeneration = Browser.pageGeneration;
            browser.seenRows = rows;
            if (appended) {
                // The longer list is a new model, and Qt lays a new model out from the top. The DJ's offset
                // goes back exactly — without centring anything, because a page arriving is not a reason to
                // move the window under his hand (owner's report, 02.12).
                browser.restoreScrollTo(browser.keptScrollY, 0);
                return;
            }
            // A page answer replaces every row (the lock asks the collection again), and a view handed a new
            // model starts at the top: the DJ's place goes back before anything else is asked of the list.
            if (replaced) {
                browser.seenGeneration = Browser.pageGeneration;
                // New rows are not always a new list: the cursor reaching the bottom asks for the next page, and the run
                // being drawn is still the run the DJ meant. The anchor is a **row of the list**, and a page is only a
                // window onto that list: when the page carries the anchor's track the anchor moves to where it is now,
                // and when it does not (the track is on another page) the anchor stays where it was — the index is still
                // the same place in the same ordered list. A real change of list goes through `clearAnchor` (another
                // mode, another playlist, another filter), which is where an anchor that means nothing is dropped.
                const kept = browser.anchorPath;
                const at =
                    kept === "" ? -1 : browser.showingRows.findIndex((row) => row.path === kept);
                if (at >= 0) {
                    browser.anchorIndex = at;
                }
                // A read the panel asked for: the offset goes back exactly, and the cursor is not asked where it
                // stands. A list of a few hundred rows is one page, and a cursor on it can still be off screen; the
                // `seen` test then centred nothing and the window stayed where the reset left it — the beginning
                // (owner's report, 11.12).
                if (browser.revealOnNextRows) {
                    browser.revealOnNextRows = false;
                    browser.showTheCursor();
                    return;
                }
                // The list was replaced under the DJ: his offset goes back, and the cursor is not centred —
                // centring would move the window he is looking at, which is the report this answers.
                browser.restoreScroll();
                return;
            }
            // The rows can arrive after the cursor, and Qt then scrolls the row to the nearest edge —
            // which makes it «visible» and would keep it out of the middle. With the wheel moving the
            // cursor, the middle is where the DJ put it, so the request is unconditional here too.
            centreOnCursor();
        }
    }

    /// Where a named column sits now: a row cell belongs to its column, not to a position, so a
    /// moved column takes its numbers with it.
    /// The mark a sorted column carries: filled for the key that decides, hollow for the one after it.
    /// The playlists have no sorting — their order is the DJ's — so nothing is marked there (owner's
    /// decision, 15.11.2026).
    function sortMark(id) {
        if (browser.section !== "collection") {
            return "";
        }
        const keys = Browser.collectionSort;
        for (let index = 0; index < keys.length; ++index) {
            if (keys[index].column === id) {
                if (index === 0) {
                    return keys[index].ascending ? " ▼" : " ▲";
                }
                return keys[index].ascending ? " ▽" : " △";
            }
        }
        return "";
    }

    /// The colour of a row's own text. A chosen row wears the accent as its face — the loudest thing in
    /// the list — so its text is written dark on it; the playhead's white belongs to the row the cursor
    /// stands on; every other row keeps the greys of the list. Reading only "is it chosen" was not
    /// enough: a chosen row the cursor had left kept the grey of an ordinary row on a bright blue face,
    /// and the DJ could not read the track a batch was about to take. Dark on the accent also tells a
    /// chosen row apart from the cursor's own row, which is white on the dim blue.
    function rowTextColour(chosen, current, ordinary) {
        return chosen ? UiSettings.themeTextOnAccent
                      : (current ? UiSettings.themePlayhead : ordinary);
    }

    /// The panel's colour names, which are the window's too: a key colour is chosen from the same eighteen words the
    /// hardware uses, so a DJ reads one vocabulary in both places. `off` is the empty string — no highlight.
    readonly property var keyColourNames: ({
        "off": "", "red": "#cc0000", "carrot": "#cc5e00", "orange": "#cc7800", "honey": "#cc9200",
        "yellow": "#cccc00", "lime": "#81cc00", "green": "#00cc00", "aqua": "#00cc49",
        "celeste": "#00cccc", "sky": "#0091cc", "blue": "#0000cc", "purple": "#cc00cc",
        "fuscia": "#ad65ff", "magenta": "#cc0079", "azalea": "#cc477e", "salmon": "#cc4761",
        "white": "#cccccc"
    })

    /// The colour a key wears when it mixes with the one playing, or "" when no rule applies.
    ///
    /// The rules are one function's to know (`Browser.keyRelation`) and the colour is the layout's: the rules answer with
    /// a word, and the layout says what that word looks like. Nothing here guesses about the music — a track whose key
    /// was never measured, and a room with nothing playing, both answer with no colour at all.
    function keyHighlight(entry) {
        if (entry === undefined || entry === null) {
            return "";
        }
        const reference = Bridge.snapshot !== undefined && Bridge.snapshot.key_reference !== undefined
                          && Bridge.snapshot.key_reference !== null
                          ? String(Bridge.snapshot.key_reference) : "";
        if (reference === "") {
            return "";
        }
        // The key the engine last measured, not only the one the page carried: a track analysed on load has
        // a key the row it came from never had, and its colour must follow it.
        const rule = Browser.keyRelation(String(browser.rowField(entry, "key", "")), reference);
        if (rule === "") {
            return "";
        }
        const names = {
            same: LayoutState.keySame, up: LayoutState.keyUp, down: LayoutState.keyDown,
            parallel: LayoutState.keyParallel, boost: LayoutState.keyBoost,
            diagonal: LayoutState.keyDiagonal
        };
        const colour = browser.keyColourNames[String(names[rule]).toLowerCase()];
        return colour === undefined ? "" : colour;
    }

    /// The key column's colour: a chosen row keeps its own, then the highlight, then the ordinary rule.
    function keyTextColour(entry, chosen, current, ordinary) {
        if (chosen) {
            return UiSettings.themeTextOnAccent;
        }
        const highlight = browser.keyHighlight(entry);
        if (highlight !== "") {
            return highlight;
        }
        return current ? UiSettings.themePlayhead : ordinary;
    }

    function columnIndexOf(id) {
        for (let i = 0; i < columns.length; ++i) {
            if (columns[i].id === id) {
                return i;
            }
        }
        return -1;
    }
    function columnIndexAt(x, total) {
        // The columns start after the row number and the lock, and share what is left of the header. Summing
        // their shares from the header's left edge counts the gutter twice: the answer comes out one column
        // to the right, and a click on BPM asks the index for Key.
        const gutter = numberWidth + lockWidth + analysisWidth;
        const usable = total - gutter;
        if (usable <= 0 || x < gutter) {
            // The number and the lock are not columns: a press there is neither a sort nor a move.
            return -1;
        }
        let edge = gutter;
        for (let i = 0; i < columns.length; ++i) {
            edge += columns[i].width * usable;
            if (x < edge) {
                return i;
            }
        }
        return Math.max(0, columns.length - 1);
    }
    function columnTitle(id) {
        switch (id) {
        case "artist": return qsTr("Artist");
        case "album": return qsTr("Album");
        case "title": return qsTr("Title");
        case "time": return qsTr("Time");
        case "bpm": return "BPM";
        case "key": return "Key";
        case "genre": return qsTr("Genre");
        case "recent": return qsTr("Played");
        }
        return "";
    }
    function columnAlign(id) {
        return (id === "time" || id === "bpm" || id === "key") ? Text.AlignRight : Text.AlignLeft;
    }
    /// The preview the engine is playing, or null: the bar is drawn from it and nothing else.
    readonly property var preview: Bridge.snapshot !== undefined && Bridge.snapshot.preview !== undefined
                                   && Bridge.snapshot.preview !== null ? Bridge.snapshot.preview : null
    // The player is remembered as used: from then on, only the engine can take it away.
    onPreviewChanged: {
        if (preview !== null) {
            previewSeen = true;
        }
    }

    /// The time of the last tap on a row, and on which row: a double click is counted here because the
    /// delegate that takes the first tap is rebuilt by the choice itself, and Qt's own double-tap never
    /// sees the second one.
    property double lastTapMs: 0
    property int lastTapRow: -1

    /// One tap chooses the row; the second one, in the same place and soon, hears it.
    function tapRow(index) {
        const now = Date.now();
        const again = (browser.lastTapRow === index) && (now - browser.lastTapMs < 450);
        browser.choose(index, Qt.NoModifier);
        const entry = browser.showingRows[index];
        if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: row ' + index + ' tapped, cursorRow now ' + browser.cursorRow()
                    + ', selection ' + browser.selection.length
                    + ', path ' + (entry === undefined || entry === null ? 'none' : entry.path));
        if (entry !== undefined && entry !== null) {
            Browser.setCursor(entry.path);
        }
        if (again) {
            browser.previewRow(index);
        }
        browser.lastTapRow = index;
        browser.lastTapMs = now;
    }

    /// What Enter does on a row: a folder opens, a track is previewed (owner's request, 02.12).
    function activateRow(index) {
        const entry = browser.showingRows[index];
        if (entry === undefined || entry === null) {
            return;
        }
        if (entry.dir === true || entry.parent === true) {
            browser.openFolder(index);
            return;
        }
        browser.previewRow(index);
    }

    /// Preview a row: hear it in the monitor before loading it (owner's request, 02.12).
    ///
    /// One gesture on the row that is going to be loaded, never on the decks: a preview that cut what the room
    /// is dancing to would be the one mistake a DJ does not forgive. Pressing the same track again stops it.
    function previewRow(index) {
        if (index < 0 || index >= browser.showingRows.length) {
            return;
        }
        const entry = browser.showingRows[index];
        if (entry === undefined || entry === null || entry.dir === true || entry.parent === true) {
            return;
        }
        const path = String(entry.path !== undefined ? entry.path : "");
        if (path === "") {
            return;
        }
        const playing = browser.preview;
        if (playing !== null && String(playing.path) === path && playing.playing === true) {
            Bridge.previewStop();
            return;
        }
        Bridge.previewPlay(path);
    }

    /// Move the preview to a share of the file: the bar's playhead is clicked, not dragged by hand.
    function seekPreview(share) {
        const playing = browser.preview;
        if (playing === null) {
            return;
        }
        const frames = Math.round(Math.max(0, Math.min(1, Number(share))) * Number(playing.duration_frames));
        Bridge.previewSeek(frames);
    }

    /// True while the preview sounds: the bar's own button is a stop then, and a play otherwise.
    readonly property bool previewPlaying: browser.preview !== null && browser.preview.playing === true

    /// Whether a preview has ever been shown: the player stands at startup, and only a preview the DJ
    /// stopped can take it away.
    property bool previewSeen: false

    /// Where the volume slider stands: the strip runs from silence to the file as it is.
    function previewGainShare() {
        const db = browser.preview !== null ? Number(browser.preview.gain_db) : -12;
        return Math.max(0, Math.min(1, (db + 60) / 60));
    }

    /// A share of the strip as decibels.
    function previewGainAt(share) {
        const clamped = Math.max(0, Math.min(1, Number(share)));
        return Math.round((-60 + clamped * 60) * 10) / 10;
    }

    /// Ask the engine for a new preview volume: the bar follows the snapshot, so nothing is guessed here.
    function setPreviewGain(db) {
        Bridge.previewGain(db);
    }

    /// Preview the row under the cursor: what Enter does.
    function previewCursor() {
        browser.previewRow(Browser.rowOf(Browser.cursor));
    }

    /// The playhead as a share of the file, for the bar's own geometry.
    function previewShare() {
        const playing = browser.preview;
        if (playing === null || Number(playing.duration_frames) <= 0) {
            return 0;
        }
        return Math.max(0, Math.min(1, Number(playing.position_frames) / Number(playing.duration_frames)));
    }

    /// «1:23»: the bar says where it is, and how long the file is.
    ///
    /// The frames are the file's, and the rate is the engine's: a bar is not a clock that has to be right to the
    /// millisecond, and a preview at 44.1 kHz on a 48 kHz engine is off by a twelfth of a second at most.
    function previewClock(frames) {
        const rate = Bridge.snapshot !== undefined && Bridge.snapshot.sample_rate !== undefined
                     ? Number(Bridge.snapshot.sample_rate) : 48000;
        return Number(frames) > 0 ? browser.clock(Math.round(Number(frames) * 1000 / Math.max(1, rate)))
                                  : "0:00";
    }

    /// The numbers the engine patched into this row after the page was drawn.
    ///
    /// A track loaded from the collection is analysed on its way into a deck: the deck shows the tempo and the
    /// key, and the page the list was built from knows nothing about them. Asking the page again would replace
    /// every row and move the DJ's window; instead the engine hands the row over, and the cells read it. The
    /// patch is keyed by fingerprint, so a row that is not in the list costs nothing.
    function rowPatch(entry) {
        if (entry === undefined || entry === null || entry.fingerprint === undefined) {
            return null;
        }
        // The client that receives the snapshots holds the patch: the engine sends it, the browser draws it.
        const patches = Bridge.rowPatches;
        if (patches === undefined || patches === null) {
            return null;
        }
        const patch = patches[String(entry.fingerprint)];
        return patch === undefined ? null : patch;
    }

    /// A field of a row as the engine last knew it: the patch first, the page second.
    function rowField(entry, name, fallback) {
        const patch = browser.rowPatch(entry);
        if (patch !== null && patch[name] !== undefined && patch[name] !== null) {
            return patch[name];
        }
        return entry[name] !== undefined ? entry[name] : fallback;
    }

    function columnText(entry, id) {
        switch (id) {
        case "artist": return entry.artist !== undefined ? entry.artist : "";
        case "album": return entry.album !== undefined ? entry.album : "";
        case "title": return entry.title !== undefined ? entry.title : "";
        case "time": return browser.clock(browser.rowField(entry, "duration_ms", 0));
        // A hundredth, always: the index keeps the tempo to two places, and a column of whole numbers
        // is a column of rounded guesses — 128,00 and 128,004 must not read the same.
        case "bpm": {
            const bpm = browser.rowField(entry, "bpm", 0);
            if (bpm === undefined || !(bpm > 0)) {
                return "";
            }
            // The suffix says the number is not the whole track: an arrow for a tempo that only moves one way, a tilde
            // for one that wanders. It arrives with its own spacing, so a list appends it and copies nothing (owner's
            // request, 26.11).
            const trend = String(browser.rowField(entry, "bpm_trend", ""));
            return Number(bpm).toFixed(2) + trend;
        }
        case "key": return browser.rowField(entry, "key", "");
        // Every style the track belongs to, in the order the index keeps them: a comma-separated list, because
        // a DJ reading the column wants the set of styles, not the first one (owner's request, 02.12).
        case "genre": {
            // The engine joins the styles into `genres_text` when it makes the row. A `QStringList` reaches
            // QML as a list-like object rather than a JS array, so `Array.isArray` said no to every row and the
            // cell stayed empty (owner's report, 02.12 — and this is the branch that was empty).
            const text = browser.rowField(entry, "genres_text", "");
            if (text !== "" && text !== undefined && text !== null) {
                return String(text);
            }
            const styles = browser.rowField(entry, "genres", []);
            return styles !== undefined && styles !== null ? String(styles) : "";
        }
        case "recent": return browser.playedRecently(entry) ? "\u2713" : "";
        }
        return "";
    }

    /// True when the track was played inside the window the engine publishes: the fact is the engine's
    /// (it writes when a play happened), the window is a setting it sends with every snapshot, and the
    /// comparison is the client's. Zero means the build had no opinion, and then nothing is marked.
    function playedRecently(entry) {
        if (entry === undefined || entry.last_played_ms === undefined || entry.last_played_ms === null) {
            return false;
        }
        // Both numbers are coerced: the row arrives as JSON, and a comparison against a string would be
        // a comparison against nothing.
        const played = Number(entry.last_played_ms);
        const window = Bridge.snapshot !== undefined && Bridge.snapshot.recent_window_ms !== undefined
                       ? Number(Bridge.snapshot.recent_window_ms) : 0;
        if (!(played > 0) || !(window > 0)) {
            return false;
        }
        return Date.now() - played < window;
    }

    /// A length in milliseconds as a DJ reads it: `3:21`. Empty when nothing measured it.
    function clock(ms) {
        if (!(ms > 0)) {
            return "";
        }
        const seconds = Math.round(ms / 1000);
        return Math.floor(seconds / 60) + ":" + ("0" + (seconds % 60)).slice(-2);
    }

    /// One line of facts for the duplicate dialog: what the two copies are, in numbers a DJ reads.
    function factsLine(facts) {
        if (facts === undefined || facts === null) {
            return "";
        }
        const parts = [];
        if (facts.format !== undefined && facts.format.length > 0) {
            parts.push(facts.format);
        }
        if (facts.lossless === true) {
            parts.push("lossless");
        }
        if (facts.sample_rate > 0) {
            parts.push((facts.sample_rate / 1000).toFixed(1) + " kHz");
        }
        if (facts.bits > 0) {
            parts.push(facts.bits + " bit");
        }
        if (facts.bitrate_kbps > 0) {
            parts.push(Math.round(facts.bitrate_kbps) + " kbps");
        }
        const seconds = Math.round(facts.duration_ms / 1000);
        parts.push(Math.floor(seconds / 60) + ":" + ("0" + (seconds % 60)).slice(-2));
        parts.push((facts.size_bytes / (1024 * 1024)).toFixed(1) + " MB");
        return parts.join(" · ");
    }

    background: Rectangle {
        color: UiSettings.themePanel
        border.color: UiSettings.themeBorder
        border.width: 1
    }

    // The rows under the hand: the collection (or the folder) in one place, the open playlist's tracks in
    // the other. Selection, the cursor and the keyboard belong to the list that is showing — a playlist
    // navigated with the collection's rows is a list with no cursor at all.
    readonly property var showingRows: Browser.inPlaylists ? Browser.playlistRows : Browser.entries
    // The row the deck buttons load: read from the cursor at the moment the question is asked.
    //
    // Not a bound property. A binding whose body calls a function sees no dependency inside that function, so it was
    // evaluated once — at startup, when the cursor was still empty — and answered `null` for the rest of the session,
    // while `cursorRow()` called in the same breath answered the right row. The owner's log shows both numbers side by
    // side: `cursorRow 7 rows 200 selected null` (owner's report, 06.12).
    function selectedRow() {
        const row = browser.cursorRow();
        return row >= 0 && row < browser.showingRows.length ? browser.showingRows[row] : null;
    }

    onShowingRowsChanged: {
        if (browser.waitingLoadDeck === "") {
            return;
        }
        const deck = browser.waitingLoadDeck;
        browser.waitingLoadDeck = "";
        browser.loadInto(deck);
    }

    // Loading is deliberate: a deck button, or the number key of that deck. A double click only
    // opens a folder — it never puts a track into a deck, because a stray double click during a set
    // is a ruined transition.
    readonly property var deckIds: ["A", "B", "C", "D"]

    // Size of the list's text, in pixels. The range is generous on purpose: 8 is a dense list for a
    // wide screen, 20 is a list read from across the booth.
    // The list's text size and the rail's width are the DJ's settings, not the file's: they are read
    // from the layout file at start and written back when they change (DJP-UI-001).
    property int listFont: LayoutState.browserFont
    onListFontChanged: LayoutState.browserFont = browser.listFont
    readonly property int minListFont: 8
    readonly property int maxListFont: 20
    // The row grows with its text: a bigger font in a fixed row is a clipped font.
    readonly property int rowHeight: browser.listFont + 7

    // The genre chips the DJ left on: read from the layout file at start and written back when they
    // change, like the font and the rail width (DJP-UI-001).
    property bool genresSeeded: false
    Component.onCompleted: {
        Browser.genreFilter = LayoutState.collectionGenres;
        genresSeeded = true;
        // The rail opens where the last session left it, and a first session opens the collection: the DJ's tracks
        // are what the window is for, and a start on a file folder asks for a click before anything is visible
        // (owner's requests, 25.11).
        browser.restoreRail(Session.rail);
        // From here on the rail is the DJ's hand: every move is remembered for the next start.
        browser.railSettled = true;
        // The keys belong to the browser from the first frame: a start that needs a click before an arrow is a start
        // that reads as broken (owner's rule, 05.12).
        Qt.callLater(browser.takeKeys);
    }
    Connections {
        target: Browser
        // Only a pick is a decision of the DJ: a reload also moves the chips, and writing the layout
        // from it would re-open the collection the layout change asks for.
        function onGenresPicked() {
            if (browser.genresSeeded) {
                LayoutState.collectionGenres = Browser.genreFilter;
            }
        }
    }

    // Width of the sections rail, in pixels, and the range a drag may leave it in: a rail narrower
    // than its longest word is a smudge, a rail wider than the download is a list with no room.
    property int railWidth: LayoutState.browserRailWidth
    onRailWidthChanged: LayoutState.browserRailWidth = browser.railWidth
    readonly property int minRailWidth: 72
    readonly property int maxRailWidth: 260

    // Section text follows the list's text: one control for the browser's type, not two.
    readonly property int sectionFont: Math.max(8, browser.listFont - 1)

    /// The header is part of the browser, not a widget bolted on top of it: the title, the path, the two
    /// text-size buttons and the deck buttons all follow the same type size. A browser whose list grows
    /// while its own controls stay small is two panels stacked, and the hand keeps missing the small one.
    readonly property int titleFont: Math.max(10, browser.listFont + 1)
    readonly property int headerFont: Math.max(9, browser.listFont)
    readonly property int headerButtonFont: Math.max(9, browser.listFont - 1)
    readonly property int headerButtonHeight: Math.max(18, browser.listFont + 10)
    readonly property int headerTextButtonWidth: Math.max(24, browser.listFont + 16)
    readonly property int headerDeckButtonWidth: Math.max(20, browser.listFont + 12)

    // The sections rail. Today there is one section; the collection and the playlists are the next
    // two entries and need no new layout, only a row in sectionModel.

    function stepFont(delta) {
        browser.listFont = Math.max(browser.minListFont,
                                    Math.min(browser.maxListFont, browser.listFont + delta));
    }

    function deckIsPlaying(id) {
        const decks = Bridge.snapshot.decks;
        if (decks === undefined || decks === null) {
            return false;
        }
        for (let index = 0; index < decks.length; ++index) {
            if (decks[index].deck === id) {
                return decks[index].playing === true;
            }
        }
        return false;
    }

    // Double click and Enter on a folder: open it. Nothing else acts on a double click.
    function openFolder(index) {
        if (index < 0 || index >= browser.showingRows.length) {
            return false;
        }
        const entry = browser.showingRows[index];
        if (entry.dir !== true) {
            browser.lastAction = "not a folder";
            return false;
        }
        Browser.open(entry.path);
        browser.lastAction = "opened " + entry.path;
        return true;
    }

    // A section is a place, not a label: pressing one moves the list there.
    function showSection(key) {
        browser.clampRailCursor();
        if (key === "collection") {
            Browser.openCollection(LayoutState.collectionRoots);
            browser.lastAction = "collection " + Browser.folder;
            return true;
        }
        if (key === "playlists") {
            Browser.showPlaylists();
            browser.lastAction = "playlists: " + Browser.playlistName;
            return true;
        }
        if (key === "files") {
            Browser.showFiles();
            browser.lastAction = "files " + Browser.folder;
            return true;
        }
        browser.lastAction = key + " is not built yet";
        return false;
    }

    // Load the selected track into `deck`; refuses a deck that is playing rather than cutting the
    // track the room is dancing to.
    function loadInto(deck) {
        // Every guard says what it saw, in the terminal: a load that answers "nothing to load" without naming the row,
        // the cursor and the link leaves the next reader guessing which of the three was empty (owner's request, 06.12).
        const debugRow = browser.cursorRow();
        const chosen = browser.selectedRow();
        if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: deck ' + deck
                    + ' cursorRow ' + debugRow
                    + ' rows ' + browser.showingRows.length
                    + ' cursor [' + Browser.cursor + ']'
                    + ' selected ' + (chosen === null ? 'null' : chosen.path)
                    + ' selection ' + browser.selection.length
                    + ' connected ' + Bridge.connected
                    + ' playing ' + browser.deckIsPlaying(deck));
        if (chosen === null && Browser.cursor !== "" && browser.showingRows.length === 0) {
            // The list has not arrived yet, so the row is unknown — but the cursor names the place
            // the DJ highlighted. Keep the deck and send it the moment the page lands.
            browser.waitingLoadDeck = deck;
            browser.lastAction = "waiting for " + Browser.cursor;
            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: the list is still empty, waiting for the page before loading ' + Browser.cursor);
            return true;
        }
        if (chosen === null || chosen.dir === true) {
            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: refused — nothing to load (selected '
                        + (chosen === null ? 'null' : 'a folder: ' + chosen.path) + ')');
            browser.lastAction = "nothing to load";
            return false;
        }
        // No engine, no deck: saying "loaded" here would be the same lie the panel used to tell.
        if (!Bridge.connected) {
            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: refused — the link is closed, so the command would go nowhere');
            browser.lastAction = "no engine for " + deck;
            return false;
        }
        if (browser.deckIsPlaying(deck)) {
            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: refused — deck ' + deck + ' is playing');
            browser.lastAction = "deck " + deck + " is playing";
            return false;
        }
        // Read once: a load moves the folder the browser shows, so the second read of the selection
        // would be a different row — and the panel would report a path it never sent.
        const path = chosen.path;
        browser.target = deck;
        if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: sending Load for deck ' + deck + ' path [' + path + ']');
        Bridge.load(deck, path);
        // A load is a request, not an outcome: the deck is the only witness. Until the engine shows the
        // track the panel says "loading", and if it never shows it the panel says that instead — a
        // panel that claims a load the deck never took hides a deck that is stuck.
        browser.pendingDeck = deck;
        browser.pendingPath = path;
        browser.pendingTicks = 0;
        browser.lastAction = "loading " + path + " into " + deck;
        return true;
    }

    // What a playlist row offers: the edits of a playlist, and of the tracks inside it.
    Menu {
        id: playlistMenu
        objectName: "playlistMenu"
        property var row: null
        property bool onPlaylist: row !== null && row.kind === "playlist"
        property bool onFolder: row !== null && row.kind === "folder"
        MenuItem {
            objectName: "playlistNew"
            text: qsTr("New playlist…")
            onTriggered: browser.askName("new-playlist", "")
        }
        MenuItem {
            objectName: "playlistNewFolder"
            text: qsTr("New folder…")
            onTriggered: browser.askName("new-folder", "")
        }
        MenuItem {
            objectName: "playlistRename"
            text: qsTr("Rename…")
            enabled: playlistMenu.onPlaylist
            onTriggered: browser.askName("rename-playlist", playlistMenu.row.name)
        }
        MenuItem {
            objectName: "playlistDelete"
            text: qsTr("Delete")
            enabled: playlistMenu.onPlaylist
            onTriggered: Browser.playlistDelete(playlistMenu.row.id)
        }
        MenuItem {
            objectName: "playlistDeleteFolder"
            text: qsTr("Delete folder")
            // A folder goes; its playlists do not — they come back to the root, where nothing is lost.
            enabled: playlistMenu.onFolder && playlistMenu.row.folder.length > 0
            onTriggered: Browser.playlistFolderDelete(playlistMenu.row.folder)
        }
        MenuSeparator {}
        MenuItem {
            objectName: "playlistRemoveRows"
            text: qsTr("Remove from playlist")
            enabled: browser.playlistPositions().length > 0
            onTriggered: Browser.playlistRemoveRows(browser.playlistPositions())
        }
        MenuItem {
            objectName: "playlistRemoveDups"
            text: qsTr("Remove dups")
            // The owner asked for it by name: the repeats of a track go, the first of each stays.
            enabled: Browser.playlistId !== 0
            onTriggered: Browser.playlistRemoveDuplicates()
        }
        MenuItem {
            objectName: "playlistMoveRoot"
            text: qsTr("Move to the root")
            enabled: playlistMenu.onPlaylist && playlistMenu.row.folder.length > 0
            onTriggered: Browser.playlistMove(playlistMenu.row.id, "")
        }
        MenuSeparator {}
        MenuItem {
            objectName: "playlistAutoMix"
            text: qsTr("Play with auto-mix")
            enabled: Browser.inPlaylists && Browser.playlistId !== 0
            onTriggered: browser.startAutoMix()
        }
        MenuItem {
            objectName: "playlistAutoMixStop"
            text: qsTr("Stop auto-mix")
            enabled: browser.autoMixRunning
            onTriggered: Bridge.automixStop()
        }
        MenuSeparator {}
        MenuItem {
            objectName: "playlistAnalyze"
            text: qsTr("Analyze…")
            // Tempo and key are the track's, not the list's: the measurement is the collection's own entry,
            // on the rows chosen here. A locked track is left out — the same rule, and for the same reason:
            // a batch that rewrote a locked grid would be the one thing the lock exists to prevent
            // (owner's request, 03.12).
            // The entry follows the choice, not the place the menu was opened from: the rows chosen in a
            // playlist are the rows it measures, and a menu opened on the tree beside them says the same.
            enabled: Browser.inPlaylists && browser.selection.length > 0
                     && browser.lockedSelection.length < browser.selection.length
            onTriggered: browser.analyzeSelection()
        }
        MenuItem {
            objectName: "playlistAnalyzeDetailed"
            text: qsTr("Detailed Analyze…")
            enabled: Browser.inPlaylists && browser.selection.length > 0
                     && browser.lockedSelection.length < browser.selection.length
            onTriggered: browser.analyzeDetailedSelection()
        }
        MenuItem {
            objectName: "playlistCreateStems"
            text: qsTr("Stem Create…")
            enabled: Browser.inPlaylists && browser.selection.length > 0
            onTriggered: browser.createStemsSelection()
        }
    }

    // The name dialog: one field, and the Enter key does what the button does.
    Dialog {
        id: askNameDialog
        objectName: "askNameDialog"
        modal: true
        anchors.centerIn: parent
        standardButtons: Dialog.NoButton
        title: browser.askedWhat === "new-playlist" ? qsTr("New playlist")
               : (browser.askedWhat === "new-folder" ? qsTr("New folder")
                  : (browser.askedWhat === "rename-playlist" ? qsTr("Rename playlist")
                     : qsTr("Rename folder")))
        contentItem: ColumnLayout {
            spacing: 8
            TextField {
                id: askNameField
                objectName: "askNameField"
                Layout.preferredWidth: 260
                onAccepted: browser.applyAskedName()
            }
            RowLayout {
                spacing: 8
                HoverButton {
                    objectName: "askNameOk"
                    text: qsTr("OK")
                    onClicked: browser.applyAskedName()
                }
                HoverButton {
                    objectName: "askNameCancel"
                    text: qsTr("Cancel")
                    onClicked: askNameDialog.close()
                }
            }
        }
    }

    Dialog {
        id: playlistPlanInputDialog
        objectName: "playlistPlanInputDialog"
        title: qsTr("Generate playlist")
        modal: true
        anchors.centerIn: Overlay.overlay
        standardButtons: Dialog.NoButton
        contentItem: ColumnLayout {
            spacing: 8
            Label { text: qsTr("Name") }
            TextField { id: playlistNameField; objectName: "playlistNameField"; Layout.fillWidth: true }
            RowLayout {
                Label { text: qsTr("Duration (minutes)") }
                TextField { id: playlistMinField; objectName: "playlistMinField"; placeholderText: qsTr("Minimum"); Layout.preferredWidth: 100 }
                TextField { id: playlistMaxField; objectName: "playlistMaxField"; placeholderText: qsTr("Maximum"); Layout.preferredWidth: 100 }
            }
            Label { text: qsTr("Allowed genres, comma-separated; leave blank for any genre") }
            TextField { id: playlistGenresField; objectName: "playlistGenresField"; Layout.fillWidth: true }
            Label { text: qsTr("Energy: minutes:level, separated by semicolons (level 0–1)") }
            TextField { id: playlistEnergyField; objectName: "playlistEnergyField"; Layout.fillWidth: true }
            RowLayout {
                Item { Layout.fillWidth: true }
                HoverButton { objectName: "playlistPlanCancel"; text: qsTr("Cancel"); onClicked: playlistPlanInputDialog.close() }
                HoverButton { objectName: "playlistPlanSubmit"; text: qsTr("Preview"); onClicked: browser.submitPlaylistPlan() }
            }
        }
    }

    Dialog {
        id: playlistPlanPreviewDialog
        objectName: "playlistPlanDialog"
        title: qsTr("Playlist preview")
        modal: true
        anchors.centerIn: Overlay.overlay
        standardButtons: Dialog.NoButton
        contentItem: ColumnLayout {
            spacing: 8
            Label {
                objectName: "playlistPlanSummary"
                text: browser.playlistPlanPending ? qsTr("Building preview…")
                      : (browser.playlistPlanResult === null ? ""
                         : qsTr("%1 tracks · %2 min · %3 candidates skipped as uncertain")
                           .arg(browser.playlistPreviewTracks.length)
                           .arg((browser.playlistPreviewDuration / 60).toFixed(1))
                           .arg(browser.playlistPlanResult.skipped_uncertain || 0))
            }
            Label {
                objectName: "playlistPlanBoundsStatus"
                text: browser.playlistPlanPending ? ""
                      : (browser.playlistPreviewTracks.length === 0 ? qsTr("No tracks fit these settings; adjust them and try again.")
                         : (browser.playlistPreviewWithinBounds ? qsTr("Duration is within the requested bounds.")
                            : qsTr("The edited preview is outside the requested duration bounds.")))
            }
            Canvas {
                id: playlistEnergyCanvas
                objectName: "playlistEnergyCanvas"
                Layout.fillWidth: true
                Layout.preferredHeight: 88
                onPaint: {
                    const context = getContext("2d");
                    context.clearRect(0, 0, width, height);
                    const tracks = browser.playlistPreviewTracks;
                    const total = browser.playlistPreviewDuration;
                    if (total <= 0 || width <= 0 || height <= 0) return;
                    const target = browser.playlistPlanEnergySegments;
                    const targetAt = time => {
                        let elapsed = 0;
                        let value = target.length > 0 ? target[target.length - 1].energy : 0.5;
                        for (const segment of target) {
                            if (time < elapsed + segment.duration_seconds) return segment.energy;
                            elapsed += segment.duration_seconds;
                            value = segment.energy;
                        }
                        return value;
                    };
                    context.lineWidth = 2;
                    context.strokeStyle = "#65c7ff";
                    context.beginPath();
                    for (let point = 0; point <= 100; ++point) {
                        const x = width * point / 100;
                        const y = height * (1 - targetAt(total * point / 100));
                        if (point === 0) context.moveTo(x, y); else context.lineTo(x, y);
                    }
                    context.stroke();
                    context.strokeStyle = "#ffb45c";
                    context.beginPath();
                    let elapsed = 0;
                    let started = false;
                    for (const track of tracks) {
                        const curve = track.energy_curve || [];
                        const duration = Number(track.duration_seconds || 0);
                        if (curve.length > 0 && duration > 0) {
                            for (let point = 0; point < curve.length; ++point) {
                                const x = width * (elapsed + duration * point / Math.max(1, curve.length - 1)) / total;
                                const y = height * (1 - Math.max(0, Math.min(1, Number(curve[point]))));
                                if (!started) { context.moveTo(x, y); started = true; }
                                else context.lineTo(x, y);
                            }
                        }
                        elapsed += duration;
                    }
                    if (started) context.stroke();
                }
            }
            Label { text: qsTr("Target energy") + "  ·  " + qsTr("Track energy") }
            ListView {
                objectName: "playlistPreviewList"
                Layout.fillWidth: true
                Layout.preferredHeight: 220
                model: browser.playlistPreviewTracks
                delegate: RowLayout {
                    required property var modelData
                    required property int index
                    width: ListView.view.width
                    Label {
                        Layout.fillWidth: true
                        text: (index + 1) + ". " + (modelData.artist || "") + " — " + (modelData.title || modelData.path)
                        elide: Text.ElideRight
                    }
                    Label { text: (Number(modelData.duration_seconds || 0) / 60).toFixed(1) + " min" }
                    HoverButton { text: "↑"; enabled: index > 0; onClicked: browser.movePlaylistPreview(index, -1) }
                    HoverButton { text: "↓"; enabled: index + 1 < browser.playlistPreviewTracks.length; onClicked: browser.movePlaylistPreview(index, 1) }
                    HoverButton { text: qsTr("Remove"); onClicked: browser.removePlaylistPreview(index) }
                }
            }
            RowLayout {
                Item { Layout.fillWidth: true }
                HoverButton {
                    objectName: "playlistPlanAgain"
                    text: qsTr("Adjust settings…")
                    enabled: !browser.playlistPlanPending
                    onClicked: { playlistPlanPreviewDialog.close(); playlistPlanInputDialog.open(); }
                }
                HoverButton {
                    objectName: "playlistPlanSave"
                    text: qsTr("Create playlist")
                    enabled: browser.playlistPreviewWithinBounds
                    onClicked: browser.savePlaylistPreview()
                }
                HoverButton { text: qsTr("Close"); onClicked: playlistPlanPreviewDialog.close() }
            }
        }
    }

    // The context menu: what a DJ does with the rows he picked. One entry today; the place is here
    // so the next one (analyse, reveal, remove) has somewhere to go.
    Menu {
        id: fileMenu
        objectName: "browserMenu"
        MenuEntry {
            objectName: "addToCollection"
            text: qsTr("Add files to collection…")
            // The entry is always there: hiding it leaves a row of nothing, and a menu with holes is a
            // menu the DJ has to guess at. It acts in the file list, with something chosen.
            enabled: browser.section !== "collection" && browser.selection.length > 0
            onClicked: browser.askImport()
        }
        Menu {
            id: addToPlaylistMenu
            objectName: "addToPlaylistMenu"
            title: qsTr("Add to playlist")
            enabled: browser.selection.length > 0
                     && (browser.section === "collection" || browser.section === "files")
            // Every playlist once, flat: the tree repeats a playlist under `All` and under its folder, and
            // a menu is not the place for the same line twice. The folder names stay out of the menu — the
            // menu adds tracks, it does not browse the structure (owner's decision, 24.11).
            Instantiator {
                model: Browser.playlistMenu
                delegate: MenuItem {
                    required property var modelData
                    objectName: "addToPlaylist_" + modelData.id
                    text: modelData.name + (modelData.tracks > 0
                                            ? "  (" + modelData.tracks + ")" : "")
                    onTriggered: Browser.playlistAddTracks(
                                     modelData.id,
                                     Browser.trackRows(browser.selection))
                }
                onObjectAdded: (index, object) => addToPlaylistMenu.insertItem(index, object)
                onObjectRemoved: (index, object) => addToPlaylistMenu.removeItem(object)
            }
        }
        MenuEntry {
            objectName: "rescanCollection"
            text: qsTr("Rescan collection…")
            // Tags and metadata read from the files again, and the genre counts recounted. Files that
            // already have a record keep their measured tempo and key; only the missing ones are measured.
            enabled: browser.section === "collection"
            onClicked: Browser.rescanCollection()
        }
        MenuEntry {
            objectName: "analyzeSelection"
            text: qsTr("Analyze…")
            // Tempo and key, measured again: what an import could not measure, or what the DJ wants
            // re-measured after a remaster. Nothing chosen is nothing to ask for, and every chosen track
            // locked is a request the lock has already answered: the entry stands down instead of
            // promising a rewrite.
            enabled: browser.section === "collection" && browser.selection.length > 0
                     && browser.lockedSelection.length < browser.selection.length
            onClicked: browser.analyzeSelection()
        }
        MenuEntry {
            objectName: "analyzeDetailedSelection"
            text: qsTr("Detailed Analyze…")
            // The same chosen rows and the same lock rule as Analyze: the detailed pass includes
            // Base, and a locked track is the DJ's decision.
            enabled: browser.section === "collection" && browser.selection.length > 0
                     && browser.lockedSelection.length < browser.selection.length
            onClicked: browser.analyzeDetailedSelection()
        }
        MenuEntry {
            objectName: "createStemsSelection"
            text: qsTr("Stem Create…")
            enabled: browser.selection.length > 0
            onClicked: browser.createStemsSelection()
        }
        MenuEntry {
            objectName: "playlistPlanMenu"
            text: browser.selection.length === 1 ? qsTr("Playlist from this…") : qsTr("Generate playlist…")
            enabled: browser.section === "collection"
            onClicked: browser.openPlaylistPlanner(browser.selection.length === 1 ? browser.selection[0] : "")
        }
        MenuEntry {
            objectName: "autoCuesSelection"
            text: qsTr("Auto cues")
            enabled: browser.section === "collection" && browser.selection.length > 0
                     && browser.lockedSelection.length < browser.selection.length
                     && browser.selectedTracksAreDeep
            onClicked: browser.autoCuesSelection()
        }
    }

    // A list that comes back — another folder, the collection, the same folder after a restart —
    // puts the highlight where the DJ left it.
    // The analysis writes the file, not a snapshot: the numbers appear when the worker is done, so
    // the list is read again a few times instead of being waited on once.
    // The batch writes the files, and the numbers reach the rows when it is done. Asking the engine for the
    // page under the running batch was the jerk the DJ saw: every answer replaces every row, and a replaced
    // row is a list that jumps under the eye three times a second. So the list is read again once — when the
    // batch has stopped, however it stopped.
    readonly property bool batchRunning: browser.analysisState !== null
                                         && browser.analysisState.running === true
    // The window exists from the moment the batch is asked for, not from the first snapshot that mentions it: a
    // single track is measured in seconds, and a window that waits for the engine is a window the DJ never sees
    // (owner's report, Windows, 2026-11-19). The same shape as the import window, and for the same reason.
    property bool analyzePending: false
    property string analyzeBaseline: ""
    property bool analyzeSawRunning: false
    // Either our own note or the engine's word: a batch started from anywhere still shows its window.
    readonly property bool analyzeShowing: analyzePending
                                           || (analysisState !== null && analysisState.running === true)
    /// How long the batch has been asked for: a measurement of a long file takes minutes, and a window with a number
    /// that does not move is a window that looks frozen.
    property int analyzeSeconds: 0
    readonly property var analyzeClock: Timer {
        interval: 1000
        repeat: true
        running: browser.analyzePending
        onTriggered: browser.analyzeSeconds += 1
    }
    onAnalyzePendingChanged: {
        if (browser.analyzePending) {
            browser.analyzeSeconds = 0;
        }
    }
    function analyzeSignature(state) {
        if (state === null || state === undefined) {
            return "";
        }
        return "%1/%2/%3".arg(state.total).arg(state.done).arg(state.failed)
    }
    function beginAnalyze() {
        browser.analyzeBaseline = analyzeSignature(browser.analysisState);
        browser.analyzeSawRunning = false;
        browser.analyzePending = true;
    }
    // A batch that never reports back must not leave a modal window in the way for ever.
    Timer {
        interval: 120000
        running: browser.analyzePending
        repeat: false
        onTriggered: {
            browser.analyzePending = false;
            Bridge.note("analyze: no word from the engine in five minutes, the window is put away");
        }
    }
    /// The DJ's Cancel was heard and the batch is winding down: the files already being decoded finish and
    /// nothing new starts, which takes as long as the slowest file in flight. The window says so instead of
    /// counting on as though the press had been lost.
    property bool batchStopping: false
    onBatchRunningChanged: {
        browser.batchStopping = false;
        // The list is read again by `refreshAfterAnalysis`, on this same transition and for a playlist as well:
        // asking here too replaced every row twice within a moment, and the second reset landed on the window the
        // first had just put back (owner's report, 11.12).
    }

    // The collection's batch: how many tracks, and whether to measure them at once. A single track
    // skips the question — there is nothing to decide — and goes straight to the progress window.
    Dialog {
        id: analyzeDialog
        objectName: "analyzeDialog"
        title: qsTr("Analyze")
        modal: true
        anchors.centerIn: Overlay.overlay
        closePolicy: Popup.NoAutoClose
        standardButtons: Dialog.NoButton
        property var paths: []
        // The checkbox lives in the dialog's content, and its id is not visible from the footer:
        // the choice is kept here, where both sides can read it.
        property bool parallel: true
        ColumnLayout {
            spacing: 8
            Label {
                objectName: "analyzeDialogText"
                text: qsTr("%1 track(s) will be measured: tempo and key, written beside the files.")
                      .arg(analyzeDialog.paths.length)
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            CheckBox {
                objectName: "analyzeParallelBox"
                text: qsTr("Run in parallel")
                checked: analyzeDialog.parallel
                onToggled: analyzeDialog.parallel = checked
                font.pixelSize: browser.listFont
            }
        }
        footer: RowLayout {
            Item { Layout.fillWidth: true }
            HoverButton {
                objectName: "analyzeStart"
                text: qsTr("Analyze")
                font.pixelSize: browser.listFont
                onClicked: {
                    analyzeDialog.close();
                    browser.beginAnalyze();
                    Bridge.note("analyze start: %1 paths, parallel %2"
                                .arg(analyzeDialog.paths.length).arg(analyzeDialog.parallel));
                    Bridge.analyzePaths(analyzeDialog.paths, analyzeDialog.parallel);
                }
            }
            HoverButton {
                objectName: "analyzeDialogCancel"
                text: qsTr("Cancel")
                font.pixelSize: browser.listFont
                onClicked: analyzeDialog.close()
            }
        }
    }

    // What the batch is doing: a decode per file takes seconds, and a list that changes with no
    // explanation is a list the DJ does not trust.
    Dialog {
        id: analyzeProgress
        objectName: "analyzeProgress"
        title: qsTr("Analyzing")
        modal: true
        anchors.centerIn: Overlay.overlay
        closePolicy: Popup.NoAutoClose
        standardButtons: Dialog.NoButton
        visible: browser.analyzeShowing
        ColumnLayout {
            spacing: 8
            Label {
                objectName: "analyzeProgressText"
                // Zeros are a number, and a number that is not known yet must not be dressed as one: until the
                // engine says how many files the batch has, the window says that it is starting.
                text: browser.batchStopping
                      ? qsTr("Stopping: the files being measured now are finished, nothing new starts")
                      : (browser.analysisState !== null && browser.analysisState.total !== undefined
                         && browser.analysisState.total > 0
                         ? qsTr("%1 of %2 measured — %3 s")
                           .arg(browser.analysisState.done).arg(browser.analysisState.total)
                           .arg(browser.analyzeSeconds)
                         : qsTr("starting…"))
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "analyzeProgressCurrent"
                text: browser.analysisState !== null && browser.analysisState.current !== undefined
                      ? browser.analysisState.current : ""
                elide: Text.ElideMiddle
                Layout.preferredWidth: 320
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            ProgressBar {
                objectName: "analyzeProgressBar"
                from: 0
                to: browser.analysisState !== null ? Math.max(1, browser.analysisState.total) : 1
                value: browser.analysisState !== null ? browser.analysisState.done : 0
                Layout.fillWidth: true
            }
        }
        footer: RowLayout {
            Item { Layout.fillWidth: true }
            HoverButton {
                objectName: "analyzeStop"
                text: browser.batchStopping ? qsTr("Stopping…") : qsTr("Cancel")
                enabled: !browser.batchStopping
                font.pixelSize: browser.listFont
                onClicked: {
                    browser.batchStopping = true;
                    Bridge.cancelAnalysis();
                }
            }
        }
    }

    // The batch's confirmation: how many, and whether to use several workers. A single file skips it.
    Dialog {
        id: importDialog
        objectName: "importDialog"
        title: qsTr("Add to collection")
        modal: true
        anchors.centerIn: Overlay.overlay
        standardButtons: Dialog.NoButton
        ColumnLayout {
            spacing: 8
            Label {
                objectName: "importCount"
                text: qsTr("%1 item(s) selected").arg(browser.selection.length)
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "importRoot"
                text: qsTr("into %1").arg(LayoutState.roomiestRoot())
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            CheckBox {
                id: parallelBox
                objectName: "importParallel"
                text: qsTr("Run in parallel")
                checked: true
                font.pixelSize: browser.listFont
            }
        }
        footer: RowLayout {
            spacing: 6
            Item { Layout.fillWidth: true }
            HoverButton {
                objectName: "importCancel"
                text: qsTr("Cancel")
                font.pixelSize: browser.listFont
                onClicked: importDialog.close()
            }
            HoverButton {
                objectName: "importConfirm"
                text: qsTr("Add")
                font.pixelSize: browser.listFont
                onClicked: {
                    browser.startImport(browser.selection, parallelBox.checked);
                    importDialog.close();
                }
            }
        }
    }

    // The batch at work: the counts come from the engine's snapshot, not from this panel.
    Dialog {
        id: importProgress
        objectName: "importProgress"
        title: qsTr("Adding to collection")
        modal: true
        anchors.centerIn: Overlay.overlay
        closePolicy: Popup.NoAutoClose
        standardButtons: Dialog.NoButton
        visible: browser.importShowing && browser.importQuestion === null
        ColumnLayout {
            spacing: 8
            Label {
                objectName: "importProgressText"
                // Zeros are a number, and a number that is not yet known must not be dressed as one: until the
                // engine says how many files the batch has, the window says that it is starting rather than
                // "0 of 0".
                text: browser.importState !== null && browser.importState.total !== undefined
                      ? qsTr("%1 of %2 added, %3 skipped, %4 failed")
                        .arg(browser.importState.done)
                        .arg(browser.importState.total)
                        .arg(browser.importState.skipped)
                        .arg(browser.importState.failed)
                      : qsTr("starting…")
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "importProgressCurrent"
                text: browser.importState !== null && browser.importState.current !== undefined
                      ? browser.importState.current : ""
                elide: Text.ElideMiddle
                Layout.preferredWidth: 320
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            ProgressBar {
                objectName: "importProgressBar"
                from: 0
                to: browser.importState !== null ? Math.max(1, browser.importState.total) : 1
                value: browser.importState !== null ? browser.importState.done : 0
                Layout.fillWidth: true
            }
        }
        footer: RowLayout {
            Item { Layout.fillWidth: true }
            HoverButton {
                objectName: "importStop"
                text: qsTr("Cancel")
                font.pixelSize: browser.listFont
                onClicked: Bridge.cancelImport()
            }
        }
    }

    // Why the genre button has nothing to show. Two very different reasons wear the same empty face: the
    // collection is empty or unmeasured, or the shell is not talking to the engine at all. Saying which one it
    // is saves the DJ from hunting for a fault that is not there.
    Dialog {
        id: genreEmptyDialog
        objectName: "genreEmptyDialog"
        title: qsTr("Genres")
        modal: true
        anchors.centerIn: Overlay.overlay
        standardButtons: Dialog.Ok
        // An explicit width ends the question of where the size comes from: a dialog that asks its content for
        // `implicitWidth` while the content asks the dialog for its width is a loop, and Qt reported it.
        width: 480

        // The text sets its own preferred width inside a layout: a `width` on a direct child of a Dialog is a
        // binding loop (the dialog sizes itself from the child, the child from the dialog), and Qt said so in the
        // log of the owner's machine.
        contentItem: ColumnLayout {
            spacing: 6
            Label {
                objectName: "genreEmptyText"
                wrapMode: Text.WordWrap
                Layout.preferredWidth: 420
                font.pixelSize: browser.listFont
                text: !Bridge.connected
                      ? qsTr("The engine is not answering, so there is nothing to list. The genres live in the "
                             + "engine's index; the shell only asks.")
                      : qsTr("The collection has no genres yet. A genre comes from a track that carries one — "
                             + "after the track is imported, and its tags are read or it is analyzed.")
            }
        }
    }

    // The genre filter: the whole list with how many tracks carry each genre, and the choice applied
    // only when the DJ says so. A box that narrows the list on the spot is a list that changes under
    // the hand that is still choosing.
    Dialog {
        id: genreFilterDialog
        objectName: "genreFilterDialog"
        title: qsTr("Genre filter")
        modal: true
        anchors.centerIn: Overlay.overlay
        standardButtons: Dialog.NoButton
        closePolicy: Popup.NoAutoClose
        // What Filter will apply. The panel's own filter is untouched until then, so Cancel is free.
        property var pending: []

        onAboutToShow: pending = Browser.genreFilter.slice()

        contentItem: ColumnLayout {
            spacing: 6
            Label {
                objectName: "genreFilterHint"
                text: qsTr("%1 genre(s), %2 chosen")
                      .arg(Browser.genres.length).arg(genreFilterDialog.pending.length)
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            ListView {
                id: genreFilterList
                objectName: "genreFilterList"
                Layout.preferredWidth: 340
                // Tall enough to read, short enough to leave the footer on the screen. Past that the
                // list scrolls: a collection with two hundred genres must not be a dialog off the
                // bottom of the window.
                Layout.preferredHeight: Math.min(320, Math.max(60, contentHeight))
                clip: true
                interactive: true
                model: Browser.genres
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar {
                    objectName: "genreFilterBar"
                    policy: ScrollBar.AsNeeded
                }

                delegate: Item {
                    id: genreRow
                    required property var modelData
                    objectName: "genreRow_" + genreRow.modelData.name
                    // What the row says, read by the check: the census is the point of the dialog.
                    property string label: genreRow.modelData.name + "  " + genreRow.modelData.count
                    width: genreFilterList.width
                    height: Math.round(browser.rowHeight * 0.8)

                    CheckBox {
                        objectName: "genreBox_" + genreRow.modelData.name
                        anchors.left: parent.left
                        anchors.verticalCenter: parent.verticalCenter
                        text: genreRow.label
                        font.pixelSize: browser.listFont
                        // Bound, never toggled by the control itself: the choice lives in `pending`
                        // until Filter is pressed, and a box that keeps its own value would disagree
                        // with the list after the dialog is reopened.
                        checked: genreFilterDialog.pending.indexOf(genreRow.modelData.name) >= 0
                    }

                    MouseArea {
                        anchors.fill: parent
                        onClicked: {
                            const wanted = genreFilterDialog.pending.slice();
                            const at = wanted.indexOf(genreRow.modelData.name);
                            if (at >= 0) {
                                wanted.splice(at, 1);
                            } else {
                                wanted.push(genreRow.modelData.name);
                            }
                            genreFilterDialog.pending = wanted;
                        }
                    }
                }
            }
        }

        footer: RowLayout {
            spacing: 6
            Item { Layout.fillWidth: true }
            HoverButton {
                objectName: "genreFilterCancel"
                text: qsTr("Cancel")
                font.pixelSize: browser.listFont
                onClicked: genreFilterDialog.close()
            }
            HoverButton {
                objectName: "genreFilterApply"
                text: qsTr("Filter")
                font.pixelSize: browser.listFont
                onClicked: {
                    Browser.genreFilter = genreFilterDialog.pending.slice();
                    genreFilterDialog.close();
                }
            }
        }
    }

    // The duplicate: both copies in numbers, and four answers that mean different things.
    Dialog {
        id: duplicateDialog
        objectName: "duplicateDialog"
        title: qsTr("This track is already in the collection")
        modal: true
        anchors.centerIn: Overlay.overlay
        closePolicy: Popup.NoAutoClose
        standardButtons: Dialog.NoButton
        visible: browser.importQuestion !== null
        ColumnLayout {
            spacing: 6
            Label {
                objectName: "duplicateAgreement"
                text: qsTr("match %1 %").arg(browser.importQuestion !== null
                                             ? Math.round(browser.importQuestion.agreement * 100) : 0)
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "duplicateExisting"
                text: qsTr("In the collection: %1").arg(browser.importQuestion !== null
                                                        ? browser.importQuestion.existing.name : "")
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "duplicateExistingFacts"
                text: browser.importQuestion !== null
                      ? browser.factsLine(browser.importQuestion.existing) : ""
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "duplicateIncoming"
                text: qsTr("Adding: %1").arg(browser.importQuestion !== null
                                             ? browser.importQuestion.incoming.name : "")
                color: UiSettings.themeText
                font.pixelSize: browser.listFont
            }
            Label {
                objectName: "duplicateIncomingFacts"
                text: browser.importQuestion !== null
                      ? browser.factsLine(browser.importQuestion.incoming) : ""
                color: UiSettings.themeTextDim
                font.pixelSize: browser.listFont
            }
        }
        footer: RowLayout {
            spacing: 4
            HoverButton {
                objectName: "duplicateSkip"
                text: qsTr("Skip")
                font.pixelSize: browser.listFont
                onClicked: Bridge.answerImport("skip")
            }
            HoverButton {
                objectName: "duplicateReplace"
                text: qsTr("Replace")
                font.pixelSize: browser.listFont
                onClicked: Bridge.answerImport("replace")
            }
            HoverButton {
                objectName: "duplicateAdd"
                text: qsTr("Add")
                font.pixelSize: browser.listFont
                onClicked: Bridge.answerImport("add")
            }
            HoverButton {
                objectName: "duplicateAddMarked"
                text: qsTr("Add as variant")
                font.pixelSize: browser.listFont
                onClicked: Bridge.answerImport("add_marked")
            }
        }
    }

    RowLayout {
        anchors.fill: parent
        anchors.margins: 6
        spacing: 6

        // The rail of sections: Files is the list on the right; the collection and the playlists will
        // be their own views behind their own entries.
        ColumnLayout {
            id: sectionsRail
            objectName: "browserSections"
            // The rail takes exactly what the divider gives it: a layout that may stretch it would
            // make the divider a decoration.
            Layout.preferredWidth: browser.railWidth
            Layout.minimumWidth: browser.railWidth
            Layout.maximumWidth: browser.railWidth
            Layout.fillHeight: true
            spacing: 2

            Label {
                objectName: "sectionHeading"
                text: qsTr("Sections")
                font.pixelSize: Math.max(8, browser.sectionFont - 1)
                font.bold: true
                color: UiSettings.themeTextDim
            }
            // Places, not labels: a DJ starts in the collection and digs in the file list, so the
            // collection sits at the top of the rail and the files at its bottom. Playlists goes with
            // the collection — it is a place the same way, and an empty one is still a place.
            Component {
                id: sectionRow
                Rectangle {
                    required property string key
                    required property string title
                    required property bool ready
                    objectName: "section_" + key
                    Layout.fillWidth: true
                    height: browser.rowHeight
                    // The section the list is showing is lit. Playlists has nothing behind it yet, so
                    // it stays dim rather than pretending to be a place that holds nothing.
                    readonly property bool current: ready && browser.section === key
                    // The `Playlists` entry is the root a carried playlist comes back to, and it says so
                    // while the hand is over it.
                    readonly property bool dropTarget: browser.draggingPlaylist
                                                       && browser.playlistDropKnown
                                                       && key === "playlists"
                                                       && browser.playlistDropFolder.length === 0
                    // Walking the rail with Shift lights the row the cursor stands on, so the DJ sees the place change
                    // before the list beside it does.
                    // One marker for the rail: the row the cursor stands on is the row the list shows, so it is the only one
                    // that is lit (owner's report, 24.11).
                    readonly property bool walked: browser.railCursor === browser.sectionIndex(key)
                    color: walked || dropTarget ? UiSettings.themeAccentDim : "transparent"
                    // The rail is the mouse's too: a wheel over a place moves the same single cursor the encoder moves, so the
                    // hand on the controller and the hand on the mouse mean the same thing (owner's request, 24.11).
                    WheelHandler {
                        onWheel: event => browser.railStep(event.angleDelta.y > 0 ? -1 : 1)
                    }
                    border.width: walked ? 1 : 0
                    border.color: UiSettings.themeAccent
                    radius: 2
                    Label {
                        objectName: "sectionLabel_" + key
                        anchors.left: parent.left
                        anchors.leftMargin: 6
                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - 8
                        text: title
                        font.pixelSize: browser.sectionFont
                        elide: Text.ElideRight
                        color: walked ? UiSettings.themeText
                                     : (ready ? UiSettings.themeTextDim
                                              : UiSettings.themeWaveOutline)
                    }
                    MouseArea {
                        anchors.fill: parent
                        enabled: ready
                        cursorShape: ready ? Qt.PointingHandCursor : Qt.ArrowCursor
                        onClicked: {
                            browser.railCursor = browser.sectionIndex(key);
                            browser.showSection(key);
                        }
                    }
                }
            }
            ListModel {
                id: sectionTop
                ListElement {
                    key: "collection"
                    title: "Collection"
                    ready: true
                }
                ListElement {
                    key: "playlists"
                    title: "Playlists"
                    ready: true
                }
            }
            Repeater {
                model: sectionTop
                delegate: sectionRow
            }
            // The playlists are the children of the Playlists entry (owner's decision, 15.11.2026): `All`,
            // the folders and the playlists they hold are one tree in the rail, and the right side of the
            // panel is only ever the tracks of the playlist the DJ opened. The tree takes the rail's free
            // height, so Files stays where it is.
            ListView {
                id: playlistTreeList
                objectName: "playlistTree"
                visible: Browser.inPlaylists
                Layout.fillWidth: true
                Layout.fillHeight: visible
                clip: true
                model: Browser.playlistTree
                boundsBehavior: Flickable.StopAtBounds
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                currentIndex: -1

                delegate: Rectangle {
                    id: treeRow
                    required property var modelData
                    required property int index
                    width: playlistTreeList.width
                    height: browser.rowHeight
                    readonly property int depth: treeRow.modelData.depth === undefined
                                                  ? 0 : treeRow.modelData.depth
                    // The row the panel's own cursor stands on: the rail is walked from the encoder, and a row the DJ
                    // cannot see is a row the DJ cannot stop on.
                    readonly property bool walked: treeRow.index + 2 === browser.railCursor
                    readonly property bool chosen: Browser.playlistId === treeRow.modelData.id
                                                   && treeRow.modelData.kind === "playlist"
                    // `All` is neither a folder nor a playlist: it is the flat view of every playlist, and
                    // it says so in its face — bold, in the header's colour, with a mark of its own.
                    readonly property bool isAll: treeRow.modelData.kind === "all"
                    // The rail is a tree, not a table: rows carry no stripes and no second colour. Two
                    // things light a row — the playlist the DJ opened, and the folder a carried playlist
                    // would drop into (owner's decision, 15.11.2026).
                    readonly property bool dropTarget: browser.draggingPlaylist
                                                       && browser.playlistDropKnown
                                                       && treeRow.modelData.kind === "folder"
                                                       && browser.playlistDropFolder
                                                          === treeRow.modelData.folder
                    border.width: treeRow.walked ? 1 : 0
                    border.color: UiSettings.themeAccent
                    WheelHandler {
                        onWheel: event => browser.railStep(event.angleDelta.y > 0 ? -1 : 1)
                    }
                    color: treeRow.walked ? UiSettings.themeAccent
                                          : (treeRow.dropTarget ? UiSettings.themeAccentDim
                                                               : "transparent")
                    radius: 2

                    Label {
                        objectName: "playlistTreeRow_" + treeRow.index
                        // One step in for a playlist inside a folder: the indent is what says the
                        // playlist belongs to the folder above it.
                        x: 6 + treeRow.depth * 14
                        width: parent.width - 10 - treeRow.depth * 14
                        anchors.verticalCenter: parent.verticalCenter
                        elide: Text.ElideRight
                        // One value, not a group and a field: `font` assigned and then `font.bold` set is
                        // the same property given twice, and QML refuses to load the scene.
                        font: treeRow.isAll
                              ? Qt.font({family: browser.listFace.family,
                                         pixelSize: browser.listFace.pixelSize, bold: true})
                              : browser.listFace
                        color: treeRow.walked ? UiSettings.themeBackground
                                              : (treeRow.isAll ? UiSettings.themeHeaderText
                                                               : UiSettings.themeText)
                        // A node that holds playlists wears a mark that says whether it is open: a tree
                        // with no mark is a list the DJ has to guess at.
                        text: {
                            const node = treeRow.modelData;
                            if (node.kind === "playlist") {
                                return node.name
                                       + (node.tracks > 0 ? "  (" + node.tracks + ")" : "");
                            }
                            const mark = node.open === true ? "\u25BE " : "\u25B8 ";
                            if (node.kind === "all") {
                                // A list mark, not a folder: the flat view of every playlist.
                                return mark + "\u2261 " + node.name;
                            }
                            return mark + "\uD83D\uDCC1 " + node.name;
                        }
                    }

                    // A playlist is carried by the hand onto a folder, or onto the `Playlists` entry to go
                    // back to the root (owner's decision, 15.11.2026). The gesture belongs to a DragHandler,
                    // not to the row's mouse area: a vertical drag inside a list is a flick to the view, and
                    // the view takes the grab before the row ever sees the release — the handler keeps it.
                    // The delegate itself is not moved; the row under the pointer decides the place.
                    DragHandler {
                        id: treeDrag
                        target: null
                        enabled: treeRow.modelData.kind === "playlist"
                        onActiveChanged: {
                            if (active) {
                                browser.draggedPlaylist = treeRow.modelData.id;
                                browser.draggingPlaylist = true;
                                browser.playlistDropKnown = false;
                                return;
                            }
                            if (!browser.draggingPlaylist) {
                                return;
                            }
                            const place = centroid.scenePosition;
                            const target = browser.playlistDropAt(place.x, place.y);
                            const id = browser.draggedPlaylist;
                            browser.draggingPlaylist = false;
                            browser.playlistDropKnown = false;
                            browser.draggedPlaylist = 0;
                            if (target !== null && id !== 0) {
                                Browser.playlistMove(id, target.folder);
                                browser.lastAction = "playlist " + id + " moved to " + target.name;
                            }
                        }
                        onCentroidChanged: {
                            if (!active) {
                                return;
                            }
                            const place = centroid.scenePosition;
                            const target = browser.playlistDropAt(place.x, place.y);
                            browser.playlistDropKnown = target !== null;
                            browser.playlistDropFolder = target === null ? "" : target.folder;
                        }
                    }

                    MouseArea {
                        id: treeMouse
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                        onClicked: function (mouse) {
                            if (mouse.button === Qt.RightButton) {
                                playlistMenu.row = treeRow.modelData;
                                playlistMenu.popup();
                                return;
                            }
                            const node = treeRow.modelData;
                            browser.railCursor = treeRow.index + 2;
                            if (node.kind === "playlist") {
                                browser.openTreeRow(node);
                                return;
                            }
                            // `All` and a folder open and close under the click, as in any tree.
                            Browser.togglePlaylistNode(node.kind,
                                                       node.folder === undefined ? "" : node.folder);
                        }
                    }
                }
            }
            Item {
                Layout.fillHeight: true
                visible: !Browser.inPlaylists
            }
            ListModel {
                id: sectionBottom
                ListElement {
                    key: "files"
                    title: "Files"
                    ready: true
                }
            }
            Repeater {
                model: sectionBottom
                delegate: sectionRow
            }
        }

        // The divider: its width is the rail's width, and dragging it is the only way to change it.
        Rectangle {
            id: railSplitter
            objectName: "browserRailSplitter"
            Layout.fillHeight: true
            Layout.preferredWidth: 5
            color: railDrag.pressed ? UiSettings.themeAccent : UiSettings.themeBorder

            MouseArea {
                id: railDrag
                anchors.fill: parent
                anchors.leftMargin: -3
                anchors.rightMargin: -3
                cursorShape: Qt.SplitHCursor
                property real anchorX: 0
                property int anchorWidth: 0
                onPressed: {
                    railDrag.anchorX = mouse.x;
                    railDrag.anchorWidth = browser.railWidth;
                }
                onPositionChanged: {
                    if (!railDrag.pressed) {
                        return;
                    }
                    const moved = Math.round(mouse.x - railDrag.anchorX);
                    browser.railWidth = Math.max(browser.minRailWidth,
                                                 Math.min(browser.maxRailWidth,
                                                          railDrag.anchorWidth + moved));
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 4

            RowLayout {
                objectName: "browserHeaderRow"
                Layout.fillWidth: true
                spacing: 6
                Label {
                    objectName: "browserTitle"
                    text: qsTr("Browser")
                    font.bold: true
                    font.pixelSize: browser.titleFont
                    color: UiSettings.themeText
                }
                // What the list is showing right now: the section, or the playlist the DJ opened. One line
                // next to the title, so a playlist opened from the tree is named instead of guessed.
                Label {
                    objectName: "browserPlace"
                    text: browser.section === "playlists"
                          ? Browser.playlistName
                          : (browser.section === "collection" ? qsTr("Collection") : qsTr("Files"))
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                // The playlist player (owner's request, 03.12): one press plays the list by itself, a second
                // stops making joints and leaves the track running. The overlap comes from the settings.
                HoverButton {
                    objectName: "playlistPlay"
                    visible: browser.section === "playlists" && Browser.playlistId !== 0
                    text: browser.autoMixRunning ? qsTr("\u25A0 Auto-mix") : qsTr("\u25B6 Auto-mix")
                    font.pixelSize: browser.headerButtonFont
                    implicitHeight: browser.headerButtonHeight
                    padding: 4
                    ToolTip.visible: hovered
                    ToolTip.text: browser.autoMixRunning
                                  ? qsTr("Stop making joints: the track that plays goes on")
                                  : qsTr("Play this playlist by itself, with a joint between the tracks")
                    onClicked: {
                        if (browser.autoMixRunning) {
                            Bridge.automixStop();
                            return;
                        }
                        browser.startAutoMix();
                    }
                }
                // What the player is doing: which row of how many plays now.
                Label {
                    objectName: "playlistAutoMixState"
                    visible: Bridge.autoMixRunning
                    text: Bridge.autoMixLabel
                    color: UiSettings.themeAccent
                    font.pixelSize: browser.headerFont
                }
                // The rows are a window over the index, not a walk over the disks: the header says
                // which one the DJ is looking at, so a batch that arrives later is not a surprise.
                Label {
                    objectName: "collectionSource"
                    visible: browser.section === "collection" && Browser.paged
                    text: qsTr("for collection")
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                // The collection may live on several roots: a path here would be one of them and a lie
                // about the others. What the DJ needs is how many tracks it holds.
                Label {
                    objectName: "collectionTotal"
                    visible: browser.tabular
                    text: qsTr("(%1)").arg(Browser.inPlaylists ? Browser.playlistTotal
                                                              : Browser.total)
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                Label {
                    objectName: "browserPath"
                    Layout.fillWidth: true
                    visible: browser.section === "files"
                    text: Browser.folder
                    elide: Text.ElideMiddle
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                // How much the collection holds and how much of it the search is showing: a filter
                // that hides everything must not look like an empty collection.
                Label {
                    objectName: "collectionCount"
                    visible: browser.tabular
                    text: Browser.inPlaylists
                          ? (Browser.playlistLength.length > 0
                             ? qsTr("%1 tracks · %2").arg(Browser.playlistTotal)
                                                     .arg(Browser.playlistLength)
                             : qsTr("%1 tracks").arg(Browser.playlistTotal))
                          : (Browser.filter.length > 0
                             ? qsTr("%1 of %2").arg(Browser.entries.length).arg(Browser.total)
                             : qsTr("%1 tracks").arg(Browser.total))
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                // The controls that belong to the whole browser — the type size and the deck buttons —
                // sit at the right edge, apart from the count that talks about the collection. In a
                // folder the path fills the row and does the separating; in the collection there is no
                // path, so this spacer does the separating.
                Item {
                    objectName: "headerSpacer"
                    Layout.fillWidth: true
                    visible: browser.tabular
                }
                // The text size, changed where it is read: a browser whose font cannot be changed is
                // a browser for one pair of eyes.
                HoverButton {
                    objectName: "fontMinus"
                    text: qsTr("A−")
                    font.pixelSize: browser.headerButtonFont
                    padding: 2
                    implicitWidth: browser.headerTextButtonWidth
                    implicitHeight: browser.headerButtonHeight
                    enabled: browser.listFont > browser.minListFont
                    onClicked: browser.stepFont(-1)
                }
                HoverButton {
                    objectName: "fontPlus"
                    text: qsTr("A+")
                    font.pixelSize: browser.headerButtonFont
                    padding: 2
                    implicitWidth: browser.headerTextButtonWidth
                    implicitHeight: browser.headerButtonHeight
                    enabled: browser.listFont < browser.maxListFont
                    onClicked: browser.stepFont(1)
                }
                // The target is named in words, not painted into one of the buttons: at rest every
                // deck button looks the same, and only a playing deck stands out.
                Label {
                    objectName: "browserTarget"
                    text: qsTr("→ %1").arg(browser.target)
                    color: UiSettings.themeTextDim
                    font.pixelSize: browser.headerFont
                }
                Repeater {
                    model: ["A", "B", "C", "D"]
                    delegate: RefusalButton {
                        required property string modelData
                        objectName: "deckButton_" + modelData
                        text: modelData
                        // Only the decks the layout shows can be the target: a button for a deck that is
                        // not on the screen would load a track nobody can see.
                        visible: browser.shownDecks.indexOf(modelData) >= 0
                        width: visible ? implicitWidth : 0
                        Layout.preferredWidth: visible ? implicitWidth : 0
                        font.pixelSize: browser.headerButtonFont
                        padding: 2
                        implicitWidth: browser.headerDeckButtonWidth
                        implicitHeight: browser.headerButtonHeight
                        Component.onCompleted: {
                            browser.deckButtonBirths += 1;
                            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('click-debug: ' + objectName + ' created, born ' + browser.deckButtonBirths);
                        }
                        Component.onDestruction: if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('click-debug: ' + objectName + ' destroyed')
                        // Blue for a playing deck: the browser tells the truth about the decks it feeds.
                        // The chosen target is not a colour of its own — it is written in the header.
                        playing: browser.deckIsPlaying(modelData)
                        // Not disabled: pressing a playing deck's button is how a person learns why
                        // nothing happened. It blinks red instead of doing nothing at all.
                        ToolTip.visible: hovered && browser.deckIsPlaying(modelData)
                        ToolTip.text: qsTr("deck %1 is playing").arg(modelData)
                        // The whole gesture is named: a press that never reaches the button, a press that reaches it
                        // and a click that follows are three different faults (owner's report, 06.12: a load that
                        // takes six presses).
                        onPressed: if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('press-debug: deck button ' + modelData + ' pressed')
                        onReleased: if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('press-debug: deck button ' + modelData + ' released')
                        onClicked: {
                            // The press is named before anything is decided: a button that blinks and says nothing
                            // in the log could be a button whose handler never ran, and that is a different fault
                            // from a load that was refused.
                            if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('load-debug: the deck button ' + modelData + ' was pressed');
                            if (!browser.loadInto(modelData)) {
                                refuse();
                            }
                        }
                    }
                }
            }

            // The filter button and the search share one row. The rows of the header are the space the
            // list does not get, and a row holding one button is the most expensive row there is.
            RowLayout {
                objectName: "collectionFilterRow"
                // The collection is the place with a search and with genres: a playlist is worked on whole,
                // and a search box left over from the collection under a playlist's name is a lie about
                // what the list holds (owner's report, 03.12).
                visible: browser.tabular && browser.section === "collection"
                Layout.fillWidth: true
                Layout.preferredHeight: browser.headerButtonHeight
                spacing: 6

                // The genre filter is a question, not a row of chips: the collection may carry fifty
                // genres, and fifty boxes in the header push the list off the screen. One button says
                // whether a filter is on; the choosing happens in a dialog that scrolls.
                HoverButton {
                    objectName: "genreFilter"
                    // Genres belong to the collection: a playlist is the DJ's own list and is narrowed by
                    // the search alone (owner's decision: no filters in playlists).
                    visible: browser.section === "collection"
                    text: Browser.genreFilter.length > 0
                          ? qsTr("Genre filter… (%1)").arg(Browser.genreFilter.length)
                          : qsTr("Genre filter…")
                    font.pixelSize: browser.headerButtonFont
                    implicitHeight: browser.headerButtonHeight
                    // A button that is greyed out says nothing at all: the DJ presses it and gets no answer.
                    // When there is nothing to choose, it says why — an empty collection explains itself only
                    // when it is asked.
                    onClicked: {
                        if (Browser.genres.length > 0) {
                            genreFilterDialog.open();
                            return;
                        }
                        genreEmptyDialog.open();
                    }
                }

                // The search lives in the section that needs it: a field that is always there is a field
                // that means nothing in a folder.
                TextField {
                    objectName: "collectionSearch"
                    Layout.fillWidth: true
                    Layout.preferredHeight: browser.headerButtonHeight
                    font.pixelSize: browser.listFont
                    selectByMouse: true
                    // A click hands the field the keys. Qt 6 leaves a TextField on TabFocus, where a press
                    // moves nothing and the DJ types into the list while the field stands empty (owner's
                    // report, 10.12).
                    focusPolicy: Qt.StrongFocus
                    placeholderText: qsTr("search artist or title")
                    // Typing stays typing; the keys that walk a list walk it from here too, because the hand on the
                    // keyboard should not have to move to the list first.
                    Keys.onPressed: function (event) {
                        if (browser.navigate(event)) {
                            event.accepted = true;
                        }
                    }
                    text: Browser.filter
                    onTextChanged: {
                        // The filter is the browser's state, not the field's: writing it back from here
                        // would make the field a second source of truth for what the list shows.
                        if (text !== Browser.filter) {
                            Browser.setFilter(text);
                        }
                    }
                }
            }

            // The collection's columns, named: a row of numbers with no header is a puzzle. The file
            // name is not among them — a DJ looks for the artist, the album and the title.
            Item {
                id: header
                objectName: "collectionHeader"
                visible: browser.tabular
                Layout.fillWidth: true
                Layout.preferredHeight: Math.round(browser.rowHeight * 0.85)

                // Where a column ends, in pixels: the line the pointer catches to change a width. One
                // definition, because a check that measures the edge from the cells and a header that
                // measures it from the shares disagree by the inset, and a press beside the line is a click.
                function boundaryX(index) {
                    return browser.columnX(index, header.width)
                        + browser.columnWidth(index, header.width);
                }

                function boundaryAt(x) {
                    // The edge between the number gutter and the first column: the number is a column like the
                    // rest, so its edge takes the pointer too (owner's request, 02.12). -2 is the number's own
                    // index here — the columns themselves are 0..n-1.
                    if (Math.abs(x - (browser.numberWidth + browser.lockWidth + browser.analysisWidth)) <= 5) {
                        return -2;
                    }
                    for (let index = 0; index < browser.columns.length; ++index) {
                        const edge = boundaryX(index);
                        if (Math.abs(x - edge) <= 5) {
                            return index;
                        }
                    }
                    return -1;
                }

                Label {
                    objectName: "collectionHeaderNumber"
                    x: 0
                    width: browser.numberWidth - 6
                    text: "#"
                    horizontalAlignment: Text.AlignRight
                    color: UiSettings.themeHeaderText
                    font: browser.listFace
                    elide: Text.ElideRight
                }

                LockGlyph {
                    objectName: "collectionHeaderLock"
                    x: browser.numberWidth + Math.round((browser.lockWidth - width) / 2)
                    y: Math.round((parent.height - height) / 2)
                    colour: UiSettings.themeHeaderText
                    width: browser.listFont
                    height: Math.round(browser.listFont * 1.15)
                }
                // The analysis header cell: the square column is not sortable, so it carries a hint
                // instead of a name.
                Rectangle {
                    objectName: "collectionHeaderAnalysis"
                    x: browser.numberWidth + browser.lockWidth
                    width: browser.analysisWidth
                    height: parent.height
                    color: "transparent"
                    MouseArea {
                        anchors.fill: parent
                        acceptedButtons: Qt.NoButton
                        hoverEnabled: true
                        ToolTip.visible: hovered
                        ToolTip.text: qsTr("Analysis and stems")
                    }
                }

                // One cell per column, made from the settings rather than written out by hand: the
                // order is the DJ's, and a column added to the table needs no new markup (DJP-MEDIA-004).
                Repeater {
                    model: browser.columns.length
                    delegate: Label {
                        objectName: "collectionHeaderCell_" + index
                        x: browser.columnX(index, header.width) + 6
                        width: Math.max(0, browser.columnWidth(index, header.width) - 12)
                        visible: browser.columnId(index) !== ""
                        text: browser.columnTitle(browser.columnId(index))
                              + browser.sortMark(browser.columnId(index))
                        horizontalAlignment: browser.columnAlign(browser.columnId(index))
                        color: browser.sortMark(browser.columnId(index)) === ""
                               ? UiSettings.themeHeaderText : UiSettings.themeAccent
                        font: browser.listFace
                        elide: Text.ElideRight
                    }
                }

                // The edges are drawn: a column that can be resized has to show where its edge is,
                // otherwise the DJ aims at a fifteen-pixel strip in the dark.
                Rectangle {
                    x: browser.columnX(1, header.width) - 1
                    width: 2
                    height: parent.height
                    visible: browser.columns.length > 1
                    color: UiSettings.themePanel
                }
                Rectangle {
                    x: browser.columnX(2, header.width) - 1
                    width: 2
                    height: parent.height
                    visible: browser.columns.length > 2
                    color: UiSettings.themePanel
                }
                Rectangle {
                    x: browser.columnX(3, header.width) - 1
                    width: 2
                    height: parent.height
                    visible: browser.columns.length > 3
                    color: UiSettings.themePanel
                }
                Rectangle {
                    x: browser.columnX(4, header.width) - 1
                    width: 2
                    height: parent.height
                    visible: browser.columns.length > 4
                    color: UiSettings.themePanel
                }
                Rectangle {
                    x: browser.columnX(5, header.width) - 1
                    width: 2
                    height: parent.height
                    visible: browser.columns.length > 5
                    color: UiSettings.themePanel
                }

                // One pointer does both jobs: on a column's edge it changes the width, anywhere else
                // it moves the column. Two targets on a fifteen-pixel strip would fight each other.
                MouseArea {
                    id: headerDrag
                    objectName: "collectionHeaderDrag"
                    anchors.fill: parent
                    property int resizeIndex: -1
                    property real startX: 0
                    property real startShare: 0
                    property int dragIndex: -1
                    property int dropIndex: -1
                    // Where the press started: a release in the same place is a click, and a click on a
                    // column's name sorts by it — the strip already owns the width and the move.
                    property real pressX: -1
                    property int pressIndex: -1
                    // Where a press landed in the number column: that header is not a column, so it
                    // neither sorts nor moves — it is the way out, and the release has to know.
                    property real pressGutterX: -1
                    // The cursor says what the strip does: a splitter under the pointer is the only
                    // way a DJ learns that the edge is draggable at all.
                    property int hoverBoundary: -1
                    hoverEnabled: true
                    cursorShape: (hoverBoundary !== -1 || resizeIndex !== -1)
                                 ? Qt.SizeHorCursor
                                 : (dragIndex >= 0 ? Qt.ClosedHandCursor : Qt.ArrowCursor)
                    onPressed: function (mouse) {
                        pressGutterX = mouse.x < browser.numberWidth ? mouse.x : -1;
                        const edge = header.boundaryAt(mouse.x);
                        if (edge === -2) {
                            // The number column: its width is pixels, not a share of what is left.
                            resizeIndex = -2;
                            startX = mouse.x;
                            startShare = browser.numberWidth;
                            dragIndex = -1;
                        } else if (edge >= 0) {
                            resizeIndex = edge;
                            startX = mouse.x;
                            startShare = browser.columnShare(edge);
                            dragIndex = -1;
                        } else {
                            resizeIndex = -1;
                            dragIndex = browser.columnIndexAt(mouse.x, header.width);
                            dropIndex = dragIndex;
                            pressX = mouse.x;
                            pressIndex = dragIndex;
                        }
                    }
                    onPositionChanged: function (mouse) {
                        hoverBoundary = header.boundaryAt(mouse.x);
                        if (resizeIndex === -2) {
                            LayoutState.setCollectionNumberWidth(startShare + (mouse.x - startX));
                        } else if (resizeIndex >= 0) {
                            LayoutState.setCollectionColumnWidth(
                                browser.columnId(resizeIndex),
                                startShare + (mouse.x - startX) / Math.max(1, header.width));
                        } else if (dragIndex >= 0) {
                            dropIndex = browser.columnIndexAt(mouse.x, header.width);
                        }
                    }
                    onReleased: function (mouse) {
                        // Sorting is the collection's business: a playlist's order is the DJ's, and a
                        // header that sorts the collection from under the playlist would be a switch in
                        // the wrong view (owner's report, 15.11.2026). Width and order of the columns
                        // stay where they are: they are the table's, not the list's.
                        const sortable = browser.section === "collection";
                        if (sortable && resizeIndex === -1 && pressGutterX >= 0
                            && Math.abs(mouse.x - pressGutterX) <= 4) {
                            // A click on the number column: no key decides the order any more.
                            Browser.clearCollectionSort();
                        } else if (sortable && resizeIndex === -1 && pressIndex >= 0
                                   && dropIndex === pressIndex
                                   && Math.abs(mouse.x - pressX) <= 4
                                   && browser.columnId(pressIndex) !== "genre") {
                            // A click on the name: sort by this column, or by it second with Shift. The
                            // genre column is not sorted yet — the index has no order for a list of styles,
                            // and a key that quietly sorts by something else is a lie (owner's request,
                            // 02.12: the column is for reading).
                            Browser.sortCollection(browser.columnId(pressIndex),
                                                   (mouse.modifiers & Qt.ShiftModifier) !== 0);
                        } else if (dragIndex >= 0 && dropIndex >= 0 && dropIndex !== dragIndex) {
                            LayoutState.moveCollectionColumn(browser.columnId(dragIndex), dropIndex);
                        }
                        resizeIndex = -1;
                        dragIndex = -1;
                        dropIndex = -1;
                        pressIndex = -1;
                        pressX = -1;
                        pressGutterX = -1;
                    }
                }

                // Where the column will land: a line at the edge it would take.
                Rectangle {
                    objectName: "collectionDropMark"
                    visible: headerDrag.dragIndex >= 0 && headerDrag.dropIndex >= 0
                    x: browser.columnX(headerDrag.dropIndex, header.width)
                    width: 2
                    height: parent.height
                    color: UiSettings.themeAccent
                }
            }

            ListView {
                id: list
                objectName: "browserList"
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                // In the playlists section the list on the right is one playlist's tracks, in the DJ's
                // order; in the others it is the collection or the folder he walked to.
                model: Browser.inPlaylists ? Browser.playlistRows : Browser.entries
                boundsBehavior: Flickable.StopAtBounds
                // The list stays one continuous thing: when its end comes into view, the next batch of
                // the index is asked for and appended — no pages, no seams.
                onAtYEndChanged: if (atYEnd) Browser.loadMore()
                keyNavigationWraps: false
                focus: true
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded }
                // The highlight is where the browser remembers the cursor stood: a list that comes
                // back puts it there, and a row that is gone leaves no highlight at all. Written as a
                // binding on purpose — setting the index by hand would break it and lose the place.
                currentIndex: browser.showingRows.length >= 0 ? Browser.rowOf(Browser.cursor) : -1
                // The cursor is placed by hand, and the view goes there at once: a list that glides to
                // the row it already knows reads as lag, not as motion.
                highlightMoveDuration: 0
                highlightResizeDuration: 0
                // The window is laid out after the list: a height that arrives late must not leave the
                // cursor outside the new window.
                onHeightChanged: browser.centreIfLost()
                // The DJ's place is remembered as he moves, so a replaced page can be put back exactly.
                onContentYChanged: browser.rememberScroll()
                // The keys come back the moment they wander: a knob, a button or an empty place does not need them.
                onActiveFocusChanged: if (!activeFocus && browser.visible) {
                    Qt.callLater(browser.takeKeysIfLost);
                }
                // Arrow keys move the cursor and say so. Deliberately not `onCurrentIndexChanged`:
                // a view handed a new model resets its index to the first row, and that reset would
                // be remembered as the DJ's choice, wiping the place he actually left.
                // Plain arrows move the cursor. With Ctrl held the same keys carry the row itself (the
                // shortcut below), and a cursor that steps first would leave no row to carry.
                Keys.onUpPressed: function (event) {
                    if ((event.modifiers & Qt.ControlModifier) !== 0) {
                        return;
                    }
                    if ((event.modifiers & Qt.ShiftModifier) !== 0) {
                        browser.moveCursorRow(browser.cursorRow() - 1, true);
                        return;
                    }
                    browser.stepCursor(-1);
                    browser.anchorIndex = browser.cursorRow();
                }
                Keys.onDownPressed: function (event) {
                    if ((event.modifiers & Qt.ControlModifier) !== 0) {
                        return;
                    }
                    if ((event.modifiers & Qt.ShiftModifier) !== 0) {
                        browser.moveCursorRow(browser.cursorRow() + 1, true);
                        return;
                    }
                    browser.stepCursor(1);
                    browser.anchorIndex = browser.cursorRow();
                }

                // The wheel moves the cursor, not only the picture. The row the DJ is on sits in the
                // middle of the window, so a scroll that moved the picture alone would slide the
                // selection out of the window — which is exactly what the DJ saw.
                WheelHandler {
                    onWheel: function (event) {
                        const rows = Math.round(-event.angleDelta.y / 120);
                        if (rows !== 0) {
                            browser.stepCursor(rows);
                        }
                    }
                }
                // A click selects; Enter acts, as in any file list: a folder opens, a track is heard in the
                // monitor (owner's request, 02.12 — Enter is the default key for a preview). The specific
                // handlers win over `Keys.onPressed`, which is why the rule lives in `activateRow`: the branch
                // inside `onPressed` never ran, and Enter did nothing to a track.
                Keys.onReturnPressed: browser.activateRow(list.currentIndex)
                Keys.onEnterPressed: browser.activateRow(list.currentIndex)
                Keys.onPressed: function (event) {
                    if (browser.listKeys(event)) {
                        event.accepted = true;
                    }
                }

                // The plate between two rows: where the carried track will land. It is declared inside
                // the view, so it scrolls with the rows and is clipped by the list: an overlay of the
                // panel had to be kept in step with the list's place by hand, and a child of the layout
                // was placed by the layout — the line ran across the rail as well.
                Rectangle {
                    objectName: "playlistInsertLine"
                    visible: browser.playlistDragRow >= 0 && browser.playlistInsertAt >= 0
                    z: 100
                    x: 0
                    width: list.width
                    height: 2
                    color: UiSettings.themeAccent
                    // Explicitly a child of the view's CONTENT: a child of a Flickable belongs to the viewport, which
                    // never scrolls, so the plate stood where the row would be with the list at its beginning and
                    // vanished once the list was scrolled (owner's report, 11.12).
                    parent: list.contentItem
                    // Content coordinates: the rows stand at `originY + place * rowHeight`.
                    y: list.originY + browser.playlistInsertAt * browser.rowHeight
                }

                // A carried row that reaches the top or the bottom of the view scrolls it: the hand keeps the row and
                // the list follows, as it does in every list a person drags in (owner's report, 11.12). The pointer's
                // place is kept as it last was, because a hand held still at the edge sends no moves — and a timer
                // that ran off the moves alone would stop scrolling the moment the hand stopped.
                property point dragScene: Qt.point(-1, -1)
                readonly property int dragEdgeZone: 24
                readonly property int dragScrollStep: 6
                readonly property bool dragAtEdge: {
                    if (browser.playlistDragRow < 0 || dragScene.x < 0) {
                        return false;
                    }
                    const place = list.mapFromItem(null, dragScene.x, dragScene.y);
                    if (place.y < 0 || place.y > list.height) {
                        return false;
                    }
                    return place.y < list.dragEdgeZone || place.y > list.height - list.dragEdgeZone;
                }

                Timer {
                    objectName: "playlistDragScroll"
                    interval: 30
                    repeat: true
                    running: list.dragAtEdge
                    onTriggered: {
                        const place = list.mapFromItem(null, list.dragScene.x, list.dragScene.y);
                        const lowest = list.originY + Math.max(0, list.contentHeight - list.height);
                        if (place.y < list.dragEdgeZone) {
                            list.contentY = Math.max(list.originY, list.contentY - list.dragScrollStep);
                        } else {
                            list.contentY = Math.min(lowest, list.contentY + list.dragScrollStep);
                        }
                        // The boundary under the pointer moved with the content, so the plate moves with it.
                        const at = browser.playlistInsertIndexAt(list.dragScene.x, list.dragScene.y);
                        if (at >= 0) {
                            browser.playlistInsertAt = at;
                        }
                    }
                }

                delegate: Rectangle {
                    id: row
                    required property var modelData
                    required property int index
                    width: list.width
                    height: browser.rowHeight
                    // The clicked row is the focus item, so the list's keys are answered here too: the view's
                    // `Keys.onPressed` never runs while a row has the focus.
                    Keys.onPressed: function (event) {
                        if (browser.listKeys(event)) {
                            event.accepted = true;
                        }
                    }
                    readonly property bool isFolder: row.modelData.dir === true
                    readonly property bool isParent: row.modelData.parent === true
                    readonly property bool current: browser.cursorRow() === row.index
                    readonly property bool chosen: browser.isChosen(row.modelData.path)
                    // A chosen row is the loudest thing in the list: the DJ must see what a batch
                    // will take before he adds it.
                    color: row.chosen ? UiSettings.themeAccent
                                      : (row.current ? UiSettings.themeAccentDim
                                                     : (row.index % 2 === 0 ? UiSettings.themePanel
                                                                            : UiSettings.themeBackground))

                    // One tap chooses the row and takes the focus (the keys belong to the list), two taps
                    // hear it: the gesture the owner asked for, and the one the table had never answered.
                    // A mouse area, not a pointer handler: a TapHandler next to a DragHandler in the same
                    // delegate never saw the press, and the files list — which answers the mouse with a
                    // MouseArea — was the only one that ever worked.
                    MouseArea {
                        objectName: "collectionRowTap_" + row.index
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton
                        preventStealing: false
                        onPressed: if (Bridge.pressDebug) if (Bridge.pressDebug) Bridge.warn('press-debug: row ' + row.index + ' of the list was pressed')
                        onClicked: {
                            list.forceActiveFocus();
                            browser.tapRow(row.index);
                        }
                        onDoubleClicked: {
                            list.forceActiveFocus();
                            browser.previewRow(row.index);
                        }
                    }

                    // In a playlist a row is dragged to another place in the same list: the order of a
                    // playlist is the DJ's, and the gesture is how he changes it (DJP-MEDIA-004). In the
                    // collection the same press does nothing — that list is the index's order, not his.
                    // The gesture is a DragHandler's: inside a list a mouse area loses the grab to the
                    // flick, and the row itself is not moved — the boundary under the pointer decides.
                    DragHandler {
                        id: rowDrag
                        target: null
                        enabled: Browser.inPlaylists
                        onActiveChanged: {
                            if (active) {
                                browser.playlistDragRow = row.index;
                                browser.playlistInsertAt = row.index;
                                // The hand's place from the first moment: the plate follows it before the first move,
                                // and the edge the row was taken from is known to the timer at once.
                                list.dragScene = Qt.point(centroid.scenePosition.x, centroid.scenePosition.y);
                                return;
                            }
                            list.dragScene = Qt.point(-1, -1);
                            if (browser.playlistDragRow < 0) {
                                return;
                            }
                            const place = centroid.scenePosition;
                            const at = browser.playlistInsertIndexAt(place.x, place.y);
                            const from = browser.playlistDragRow;
                            browser.playlistDragRow = -1;
                            browser.playlistInsertAt = -1;
                            if (at < 0) {
                                return;
                            }
                            // The engine takes the row out first and puts it back at `to`: a boundary
                            // below the original place is one step nearer once the row is gone.
                            const to = at > from ? at - 1 : at;
                            if (to !== from && to >= 0 && to < Browser.playlistRows.length) {
                                Browser.playlistReorder(from, to);
                                browser.lastAction = "row " + (from + 1) + " moved to " + (to + 1);
                            }
                        }
                        onCentroidChanged: {
                            if (!active) {
                                return;
                            }
                            const place = centroid.scenePosition;
                            list.dragScene = Qt.point(place.x, place.y);
                            const at = browser.playlistInsertIndexAt(place.x, place.y);
                            if (at >= 0) {
                                browser.playlistInsertAt = at;
                            }
                        }
                    }

                    // A collection row is about the track, not about the file: artist, album, title,
                    // how long it plays, its tempo and its key. The file name says none of that.
                    Item {
                        objectName: "collectionRow_" + row.index
                        anchors.fill: parent
                        visible: browser.tabular && !row.isFolder

                        Label {
                            objectName: "collectionCell_number_" + row.index
                            x: 0
                            width: browser.numberWidth - 6
                            anchors.verticalCenter: parent.verticalCenter
                            text: (row.index + 1)
                            horizontalAlignment: Text.AlignRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current,
                                                         UiSettings.themeTextDim)
                            elide: Text.ElideRight
                        }
                        LockGlyph {
                            objectName: "collectionCell_lock_" + row.index
                            readonly property bool locked: Browser.lockedPaths.indexOf(row.modelData.path) >= 0
                            visible: locked
                            x: browser.numberWidth + Math.round((browser.lockWidth - width) / 2)
                            width: browser.listFont
                            height: Math.round(browser.listFont * 1.15)
                            anchors.verticalCenter: parent.verticalCenter
                            colour: browser.rowTextColour(row.chosen, row.current,
                                                          UiSettings.themeTextDim)
                        }
                        // The analysis square: one for every row, coloured by the level. It answers the tool
                        // tip with the words, so a colour never has to mean anything by itself.
                        Rectangle {
                            id: analysisCell
                            objectName: "collectionCell_analysis_" + row.index
                            readonly property string level: browser.analysisLevel(row.modelData)
                            readonly property real markerWidth: Math.round(browser.listFont * 0.85)
                            readonly property real markerGap: Math.round(browser.listFont * 0.18)
                            x: browser.numberWidth + browser.lockWidth
                                 + Math.round((browser.analysisWidth - width - markerGap - markerWidth) / 2)
                            width: Math.round(browser.listFont * 0.75)
                            height: width
                            radius: 2
                            anchors.verticalCenter: parent.verticalCenter
                            color: browser.analysisColour(level)
                            border.width: 1
                            border.color: "#40000000"
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.NoButton
                                hoverEnabled: true
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Analysis: %1").arg(analysisCell.level)
                            }
                        }
                        Label {
                            objectName: "collectionCell_stems_" + row.index
                            readonly property bool present: browser.rowField(row.modelData, "has_stems", false)
                            readonly property real markerWidth: Math.round(browser.listFont * 0.85)
                            readonly property real markerGap: Math.round(browser.listFont * 0.18)
                            x: browser.numberWidth + browser.lockWidth
                                 + Math.round((browser.analysisWidth - Math.round(browser.listFont * 0.75)
                                               - markerGap - markerWidth) / 2)
                                 + Math.round(browser.listFont * 0.75) + markerGap
                            width: markerWidth
                            height: Math.round(browser.listFont * 1.2)
                            anchors.verticalCenter: parent.verticalCenter
                            visible: present
                            text: "≣"
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeTextDim)
                            Accessible.name: qsTr("Stems available")
                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.NoButton
                                hoverEnabled: true
                                ToolTip.visible: hovered
                                ToolTip.text: qsTr("Stems available")
                            }
                        }
                        Label {
                            objectName: "collectionCell_artist_" + row.index
                            readonly property int column: browser.columnIndexOf("artist")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "artist")
                            elide: Text.ElideRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeText)
                        }
                        Label {
                            objectName: "collectionCell_album_" + row.index
                            readonly property int column: browser.columnIndexOf("album")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "album")
                            elide: Text.ElideRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeTextDim)
                        }
                        Label {
                            objectName: "collectionCell_title_" + row.index
                            readonly property int column: browser.columnIndexOf("title")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "title")
                            elide: Text.ElideRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeText)
                        }
                        Label {
                            objectName: "collectionCell_genre_" + row.index
                            readonly property int column: browser.columnIndexOf("genre")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "genre")
                            elide: Text.ElideRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeTextDim)
                        }
                        Label {
                            objectName: "collectionCell_time_" + row.index
                            readonly property int column: browser.columnIndexOf("time")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "time")
                            horizontalAlignment: Text.AlignRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current, UiSettings.themeTextDim)
                        }
                        Label {
                            objectName: "collectionCell_bpm_" + row.index
                            readonly property int column: browser.columnIndexOf("bpm")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "bpm")
                            horizontalAlignment: Text.AlignRight
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current,
                                                         UiSettings.themeTextDim)
                        }
                        Label {
                            objectName: "collectionCell_recent_" + row.index
                            readonly property int column: browser.columnIndexOf("recent")
                            x: column >= 0 ? browser.columnX(column, row.width) : 0
                            width: column >= 0 ? browser.columnWidth(column, row.width) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "recent")
                            horizontalAlignment: Text.AlignHCenter
                            font: browser.listFace
                            color: browser.rowTextColour(row.chosen, row.current,
                                                         UiSettings.themeTextDim)
                        }
                        Label {
                            objectName: "collectionCell_key_" + row.index
                            readonly property int column: browser.columnIndexOf("key")
                            x: column >= 0 ? browser.columnX(column, row.width) + 6 : 0
                            width: column >= 0 ? Math.max(0, browser.columnWidth(column, row.width) - 12) : 0
                            visible: column >= 0
                            anchors.verticalCenter: parent.verticalCenter
                            text: browser.columnText(row.modelData, "key")
                            horizontalAlignment: Text.AlignRight
                            font: browser.listFace
                            color: browser.keyTextColour(row.modelData, row.chosen, row.current,
                                                         UiSettings.themeTextDim)
                        }
                    }
                    Label {
                        // The folder list keeps the names it has: a file is a file, and its name is
                        // how a DJ recognises it there.
                        visible: browser.section === "files"
                        anchors.left: parent.left
                        anchors.leftMargin: 6
                        anchors.right: parent.right
                        anchors.rightMargin: 6
                        anchors.verticalCenter: parent.verticalCenter
                        // ".." is the way up and is written as such: no folder arrow, because it is
                        // not a folder you can do anything else with.
                        objectName: "fileRow_" + row.index
                        text: row.isParent ? ".." : (row.isFolder ? "▸ " : "  ") + row.modelData.name
                        color: browser.rowTextColour(
                                   row.chosen, row.current,
                                   row.isFolder && !row.isParent ? UiSettings.themeText
                                                                 : UiSettings.themeTextDim)
                        font: browser.listFace
                        elide: Text.ElideRight
                    }
                    MouseArea {
                        anchors.fill: parent
                        acceptedButtons: Qt.LeftButton | Qt.RightButton
                        onClicked: function (mouse) {
                            list.forceActiveFocus();
                            if (mouse.button === Qt.RightButton) {
                                // A right click on a row that is not chosen picks it first: a menu
                                // that acts on something else is a trap.
                                if (!row.chosen) {
                                    browser.choose(row.index, Qt.NoModifier);
                                }
                                // A right click in a playlist is about the playlist: the menu that offers
                                // Remove dups and Rename is the one that belongs there.
                                if (Browser.inPlaylists) {
                                    playlistMenu.row = {kind: "playlist"};
                                    playlistMenu.popup();
                                } else {
                                    fileMenu.popup();
                                }
                                return;
                            }
                            browser.choose(row.index, mouse.modifiers);
                            // A click is a choice of place, not only of row.
                            browser.keepScrollOnCursor = true;
                            Browser.setCursor(row.modelData.path);
                            browser.keepScrollOnCursor = false;
                        }
                        onDoubleClicked: {
                            // A folder opens, a track is previewed — never loaded: a double click that cut
                            // what the room is dancing to would be the one mistake a DJ does not forgive.
                            browser.activateRow(row.index);
                        }
                    }
                }
            }

    // The preview player: a bar along the bottom of the list, drawn from the engine's own preview state
    // (owner's request, 02.12). It stands from the first moment the window opens — a player that appears
    // only after a preview would be a player the DJ has to find first.
    Rectangle {
        objectName: "previewBar"
        // A row of the panel's own layout, under the list: an anchored item inside a layout is undefined
        // behaviour, and Qt says so once per frame.
        Layout.fillWidth: true
        Layout.preferredHeight: 40
        // Visible until the engine takes the player away: `hide_when_stopped` drops the record only after a
        // preview has been stopped, and only when the setting is on.
        visible: browser.preview !== null || !browser.previewSeen
        color: UiSettings.themePanel
        border.width: 1
        border.color: UiSettings.themeBorder

        // A layout, not a row: fixed widths walked off the right edge of the window as soon as the title was
        // long, and took the playhead and the volume with them (owner's report, 02.12).
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 10
            anchors.rightMargin: 10
            spacing: 10

            // Stop: the one control a preview must have. A player that can only be stopped by loading a
            // deck is not a player.
            Rectangle {
                objectName: "previewStop"
                Layout.preferredWidth: 28
                Layout.preferredHeight: 28
                Layout.alignment: Qt.AlignVCenter
                radius: 3
                color: previewStopArea.containsMouse ? UiSettings.themeAccentDim : UiSettings.themeBackground
                border.width: 1
                border.color: UiSettings.themeBorder
                // One button, two states: the square stops what sounds, the triangle starts it again from the
                // frame the DJ stopped at (owner's request, 02.12).
                Label {
                    objectName: "previewPlayIcon"
                    anchors.centerIn: parent
                    text: browser.previewPlaying ? "\u25A0" : "\u25B6"
                    color: UiSettings.themeText
                    font.pixelSize: 12
                }
                MouseArea {
                    id: previewStopArea
                    objectName: "previewStopArea"
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: {
                        if (browser.previewPlaying) {
                            Bridge.previewStop();
                        } else {
                            Bridge.previewResume();
                        }
                    }
                }
            }

            // The name of the track: cut to a fixed width, never to nothing. A player wide enough to hold a
            // whole title is a player with no room for the playhead.
            Label {
                objectName: "previewTitle"
                Layout.preferredWidth: 220
                Layout.minimumWidth: 120
                Layout.maximumWidth: 220
                Layout.alignment: Qt.AlignVCenter
                text: browser.preview !== null ? String(browser.preview.title) : qsTr("no preview")
                color: browser.preview !== null ? UiSettings.themeText : UiSettings.themeTextDim
                font: browser.listFace
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
            }

            // The playhead: a line the DJ clicks to move the preview to that place. It takes what is left,
            // so it can neither leave the bar nor squeeze the volume out of it.
            Item {
                objectName: "previewSeek"
                Layout.fillWidth: true
                Layout.minimumWidth: 60
                // A gap before the clock: the playhead ran into the timer, and two numbers touching a line
                // are read as one control (owner's report, 02.12).
                Layout.rightMargin: 14
                Layout.preferredHeight: 22
                Layout.alignment: Qt.AlignVCenter
                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width
                    height: 4
                    radius: 2
                    color: UiSettings.themeBorder
                }
                Rectangle {
                    objectName: "previewSeekDone"
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width * browser.previewShare()
                    height: 4
                    radius: 2
                    color: UiSettings.themeAccent
                }
                Rectangle {
                    objectName: "previewSeekHead"
                    anchors.verticalCenter: parent.verticalCenter
                    x: Math.max(0, Math.min(parent.width - 3, parent.width * browser.previewShare() - 1.5))
                    width: 3
                    height: 12
                    color: UiSettings.themeText
                }
                MouseArea {
                    objectName: "previewSeekArea"
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onPressed: function (mouse) {
                        browser.seekPreview(mouse.x / Math.max(1, parent.width));
                    }
                    onPositionChanged: function (mouse) {
                        if (mouse.buttons & Qt.LeftButton) {
                            browser.seekPreview(mouse.x / Math.max(1, parent.width));
                        }
                    }
                }
            }

            Label {
                objectName: "previewClock"
                Layout.preferredWidth: 104
                Layout.alignment: Qt.AlignVCenter
                text: browser.preview !== null
                      ? browser.previewClock(browser.preview.position_frames) + " / "
                        + browser.previewClock(browser.preview.duration_frames)
                      : "0:00 / 0:00"
                color: UiSettings.themeTextDim
                font: browser.listFace
                horizontalAlignment: Text.AlignRight
                verticalAlignment: Text.AlignVCenter
            }

            // The preview's own volume: the only processing a preview gets. Wide enough to be seen and hit,
            // and drawn even when nothing plays — a control that appears only sometimes is a control the DJ
            // has to hunt for.
            Item {
                objectName: "previewVolume"
                Layout.preferredWidth: 150
                Layout.minimumWidth: 90
                Layout.preferredHeight: 22
                Layout.alignment: Qt.AlignVCenter
                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width
                    height: 4
                    radius: 2
                    color: UiSettings.themeBorder
                }
                Rectangle {
                    objectName: "previewVolumeDone"
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width * browser.previewGainShare()
                    height: 4
                    radius: 2
                    color: UiSettings.themeTextDim
                }
                Rectangle {
                    objectName: "previewVolumeHead"
                    anchors.verticalCenter: parent.verticalCenter
                    x: Math.max(0, Math.min(parent.width - 3, parent.width * browser.previewGainShare() - 1.5))
                    width: 3
                    height: 12
                    color: UiSettings.themeText
                }
                MouseArea {
                    objectName: "previewVolumeArea"
                    anchors.fill: parent
                    cursorShape: Qt.SizeHorCursor
                    onPressed: function (mouse) {
                        browser.setPreviewGain(browser.previewGainAt(mouse.x / Math.max(1, parent.width)));
                    }
                    onPositionChanged: function (mouse) {
                        if (mouse.buttons & Qt.LeftButton) {
                            browser.setPreviewGain(browser.previewGainAt(mouse.x / Math.max(1, parent.width)));
                        }
                    }
                }
            }
        }
    }

            Label {
                visible: Browser.entries.length === 0
                text: Browser.error.length > 0 ? Browser.error : qsTr("no tracks here")
                color: UiSettings.themeWaveOutline
                font.pixelSize: browser.headerFont
            }
        }
    }
}
