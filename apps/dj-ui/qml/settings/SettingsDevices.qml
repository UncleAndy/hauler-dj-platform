import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../controls"

// The controllers block of the Settings window, as described on 28.11 and reworked by the owner's live report:
//
//   * the first list is the DISCOVERED controllers — not a global switch; the columns are Name | Status | Use and the
//     row shows the MODEL the system reports ("Traktor Kontrol F1") when the DJ did not name the row yet;
//   * using a controller is switched PER controller, right in its row, off by default; a controller configured
//     before but unplugged now is still visible, status "Absent", its Use switch locked; no add/remove buttons;
//   * the profile list ALWAYS starts with "default" — the compiled-in layout is the first profile a family has;
//   * the bindings editor is action-centred: first column enumerates EVERY action of the section, second column is the
//     list of organs assigned to that action (any number of them, any modifier combination — "Shift + grid3" today,
//     the same format accepts "mod1+mod2+organ" tomorrow), with an organ picker + "Add", "Detect" and "Clear" beside it.
//
// The controller's command line is the one writer of the config and the profile files; this panel only routes its
// words (`--devices`, `--device set-enabled`, `--profile …`, `--organ-detect`), so a window edit and a command-line
// edit can never disagree about the same file. Who is plugged in is the command line's knowledge: `--devices` merges
// the config with the HID nodes and answers in "name|model|family|phys|status|enabled|profile|out" rows, plus one row per
// node nobody claimed (name empty, family and model filled — that is how a fresh controller appears; the last field is
// the paired MIDI output port, blank for families without one or older seven-field rows).
Rectangle {
    id: devicesBlock
    objectName: "devicesBlock"
    color: UiSettings.themeRaised
    border.color: UiSettings.themeTextDim
    border.width: 1
    radius: 3

    property var rows: []
    property int chosen: -1
    // When on, the table shows only controllers that are here right now: status "Present" or "In use". The full
    // rows stay in `rows` so the chosen row, its profile and its bindings below the table do not depend on the filter.
    property bool presentOnly: false

    readonly property var shownRows: {
        const list = [];
        for (let index = 0; index < rows.length; index += 1) {
            const row = rows[index];
            if (!devicesBlock.presentOnly || devicesBlock.isPresentOrInUse(row)) {
                list.push({ row: row, source: index });
            }
        }
        return list;
    }

    function isPresentOrInUse(row) {
        const parts = devicesBlock.splitRow(row);
        if (parts.length <= 4) {
            return false;
        }
        const status = parts[4];
        return status === "Present" || status === "In use";
    }

    function visibleIndexFor(sourceIndex) {
        for (let index = 0; index < devicesBlock.shownRows.length; index += 1) {
            if (devicesBlock.shownRows[index].source === sourceIndex) {
                return index;
            }
        }
        return -1;
    }

    onChosenChanged: {
        const at = devicesBlock.visibleIndexFor(devicesBlock.chosen);
        if (deviceList.currentIndex !== at) {
            deviceList.currentIndex = at;
        }
    }

    onPresentOnlyChanged: {
        devicesBlock.ensureVisibleChoice();
        if (devicesBlock.chosen < 0) {
            devicesBlock.reloadEditor();
        }
    }

    function ensureVisibleChoice() {
        const at = devicesBlock.visibleIndexFor(devicesBlock.chosen);
        if (at >= 0) {
            if (deviceList.currentIndex !== at) {
                deviceList.currentIndex = at;
            }
            return;
        }
        if (devicesBlock.shownRows.length > 0) {
            devicesBlock.selectIndex(devicesBlock.shownRows[0].source);
        } else {
            devicesBlock.chosen = -1;
            deviceList.currentIndex = -1;
        }
    }
    // The profile the chosen controller runs, as the window shows it (a blank column is the default). The check reads
    // this property: a QML function is not reachable through invokeMethod.
    readonly property string profileInUse: devicesBlock.chosenProfile()

    Component.onCompleted: {
        // The first row is chosen by the refresh itself: the page must not show every table empty until the DJ clicks
        // a row (owner's report: назначения default не видны сразу).
        devicesBlock.refresh();
    }

    function splitRow(row) {
        return String(row).split("|");
    }

    function refresh() {
        // A list handed a new model forgets where the cursor was, and the table is re-read after every write. The
        // cursor goes back to the controller the DJ was working with — by name, not to the top of the list (owner's
        // report, 01.12: «курсор перепрыгивает на начало»).
        const keep = devicesBlock.chosenName();
        rows = Settings.controllerStatus();
        devicesBlock.selectByName(keep);
        devicesBlock.ensureVisibleChoice();
        if (devicesBlock.chosen < 0) {
            // No row to stand on — no controller registered, or the service did not answer. The tables of states and
            // actions are still filled: what can happen does not depend on a file (the lamp table showed 0 rows and
            // the settings check said so).
            devicesBlock.reloadEditor();
        }
    }

    /// Puts the cursor on a row and reads what that row is: its family's keys, its bindings and the profile it runs.
    /// A click, a check and a refresh all come through here, so the three cannot drift apart.
    function selectIndex(index) {
        if (index < 0 || index >= rows.length) {
            devicesBlock.chosen = -1;
            deviceList.currentIndex = -1;
            return;
        }
        devicesBlock.chosen = index;
        deviceList.currentIndex = devicesBlock.visibleIndexFor(index);
        const parts = devicesBlock.splitRow(rows[index]);
        if (parts.length > 2) {
            Settings.chooseDevice(parts[2]);
        }
        devicesBlock.reloadEditor();
        devicesBlock.syncProfilePick();
    }

    /// The same, by the device's name: what a refresh keeps and a click on the row means.
    function selectByName(name) {
        let at = -1;
        if (name !== "") {
            for (let index = 0; index < rows.length; index += 1) {
                if (devicesBlock.splitRow(rows[index])[0] === name) {
                    at = index;
                    break;
                }
            }
        }
        if (at < 0 && rows.length > 0) {
            at = 0;
        }
        devicesBlock.selectIndex(at);
    }

    /// The profiles of the chosen family, kept here so the picker's model can be set and indexed in one go.
    property var profileNames: ["default"]

    /// The longest profile name of the list: the picker is as wide as that name needs, so a ready MIDI layout
    /// like Reloop_Digital_Jockey_2_Interface_Edition is readable without a tooltip (owner's request, 16.12).
    function longestProfileName() {
        let longest = "";
        for (const name of devicesBlock.profileNames) {
            if (String(name).length > longest.length) {
                longest = String(name);
            }
        }
        return longest;
    }

    TextMetrics {
        id: profilePickMetrics
        font.pixelSize: 11
        text: devicesBlock.longestProfileName()
    }

    // Which profile the controller runs is a fact of its row, so the picker must show that answer — not its first
    // entry. It is also why a chosen profile looked lost after a restart (owner's 7d.11).
    function syncProfilePick() {
        if (devicesBlock.chosen < 0) {
            return;
        }
        const list = Settings.profilesOf(devicesBlock.chosenFamily());
        if (list.indexOf("default") < 0) {
            list.unshift("default");
        }
        devicesBlock.profileNames = list;
        const wanted = devicesBlock.chosenProfile();
        const index = list.indexOf(wanted);
        profilePick.currentIndex = index >= 0 ? index : 0;
    }

    /// Shows this profile in the picker: it may have been made a moment ago.
    function chooseProfile(name) {
        const index = devicesBlock.profileNames.indexOf(name);
        if (index >= 0) {
            profilePick.currentIndex = index;
        }
    }

    /// Makes this profile the chosen controller's working one, and shows it. Both the picker and the buttons come
    /// through here, so a press in the window and a press from a check do the same thing.
    function pickProfile(name) {
        const device = devicesBlock.chosenName();
        if (device === "" || name === "") {
            return false;
        }
        Settings.setDeviceProfile(device, name === "default" ? "" : name);
        devicesBlock.refresh();
        devicesBlock.chooseProfile(name);
        return true;
    }

    /// New: a profile for this family, made the controller's own at once — the cursor stays on the controller and the
    /// picker shows what was just made (owner's request, 01.12).
    function newProfile(name) {
        const family = devicesBlock.chosenFamily();
        const device = devicesBlock.chosenName();
        if (family === "" || device === "" || name === "") {
            return false;
        }
        if (!Settings.createProfile(family, name)) {
            return false;
        }
        Settings.setDeviceProfile(device, name === "default" ? "" : name);
        devicesBlock.refresh();
        devicesBlock.chooseProfile(name);
        return true;
    }

    /// Copy: the same, from the profile the picker shows.
    function copyProfile(to) {
        const family = devicesBlock.chosenFamily();
        const device = devicesBlock.chosenName();
        const from = profilePick.currentText;
        if (family === "" || device === "" || from === "" || to === "") {
            return false;
        }
        if (!Settings.copyProfile(family, from, to)) {
            return false;
        }
        Settings.setDeviceProfile(device, to);
        devicesBlock.refresh();
        devicesBlock.chooseProfile(to);
        return true;
    }

    function chosenParts() {
        if (devicesBlock.chosen < 0 || devicesBlock.chosen >= rows.length) {
            return [];
        }
        return devicesBlock.splitRow(rows[devicesBlock.chosen]);
    }

    // name | model | family | phys | status | enabled | profile | out
    function chosenFamily() {
        const parts = devicesBlock.chosenParts();
        return parts.length > 2 ? parts[2] : "";
    }
    function chosenProfile() {
        const parts = devicesBlock.chosenParts();
        const profile = parts.length > 6 ? parts[6] : "";
        // The command line leaves the column blank for the compiled-in profile instead of writing "default": a blank
        // must read as the default, or the editor has nothing to load (owner's 7d.11: назначения default не видны).
        return profile === "" ? "default" : profile;
    }
    function chosenName() {
        const parts = devicesBlock.chosenParts();
        return parts.length > 0 ? parts[0] : "";
    }

    // A fresh node has no name yet: the Use switch turns it into a configured device under the family's own name.
    function autoName(family) {
        const taken = [];
        for (const row of rows) {
            const parts = devicesBlock.splitRow(row);
            if (parts[0] !== "") {
                taken.push(parts[0]);
            }
        }
        let name = family;
        let suffix = 2;
        while (taken.indexOf(name) >= 0) {
            name = family + "-" + suffix;
            suffix += 1;
        }
        return name;
    }

    function useToggled(checked, parts) {
        let name = parts[0];
        if (name !== "") {
            Settings.setDeviceEnabled(name, checked);
        } else if (checked) {
            // parts: ["", model, family, phys, status, enabled, profile, out]
            name = devicesBlock.autoName(parts[2]);
            Settings.addDevice(name, parts[2], "default", parts[3] === "-" ? "" : parts[3]);
        }
        devicesBlock.refresh();
        // A node that was just claimed is the device the DJ is working with now: the cursor goes there.
        if (checked && name !== "") {
            devicesBlock.selectByName(name);
            devicesBlock.syncProfilePick();
        }
    }

    // ------------------------------------------------------------------ downhill
    Label {
        id: blockTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 8
        height: 16
        text: qsTr("Controllers")
        color: UiSettings.themeText
        font.pixelSize: 11
        font.bold: true
    }

    Rectangle {
        id: headerRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: blockTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 6
        height: 16
        border.width: 1
        border.color: UiSettings.themeTextDim
        color: "transparent"
        Row {
            anchors.fill: parent
            spacing: 0
        Label {
            width: parent.width * 0.48
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            text: qsTr("Name")
            color: UiSettings.themeTextDim
            font.pixelSize: 10
            font.bold: true
        }
        Item {
            width: parent.width * 0.30
            height: parent.height
            Label {
                id: statusHeader
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                text: qsTr("Status")
                color: UiSettings.themeTextDim
                font.pixelSize: 10
                font.bold: true
            }
            CheckBox {
                id: presentOnlyBox
                objectName: "devicePresentOnly"
                anchors.left: statusHeader.right
                anchors.leftMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                width: 20
                height: 16
                padding: 0
                spacing: 0
                checked: devicesBlock.presentOnly
                onCheckedChanged: devicesBlock.presentOnly = checked
                indicator: Rectangle {
                    anchors.centerIn: parent
                    width: 12
                    height: 12
                    radius: 2
                    border.width: 1
                    border.color: UiSettings.themeTextDim
                    color: presentOnlyBox.checked ? UiSettings.themeAccentDim : "transparent"
                    Rectangle {
                        anchors.centerIn: parent
                        width: 6
                        height: 6
                        radius: 1
                        color: UiSettings.themeAccent
                        visible: presentOnlyBox.checked
                    }
                }
                contentItem: Item {}
                HoverHandler { id: presentOnlyHover }
                ToolTip.visible: presentOnlyHover.hovered
                ToolTip.text: qsTr("Show only controllers that are Present or In use")
                ToolTip.delay: 400
            }
        }
        Label {
            width: parent.width * 0.22
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            text: qsTr("Use")
            color: UiSettings.themeTextDim
            font.pixelSize: 10
            font.bold: true
        }
        }
    }

    Label {
        id: emptyHint
        objectName: "deviceRowsHint"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: headerRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 4
        height: 16
        visible: rows.length === 0
        text: qsTr("plug a controller in, or register one with dj-controller --device add")
        color: UiSettings.themeTextDim
        font.pixelSize: 10
    }

    ListView {
        id: deviceList
        objectName: "deviceRows"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: headerRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 4
        height: 132
        visible: rows.length > 0
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        model: devicesBlock.shownRows
        // Two ways, one truth: the property is what everything else reads, and the list follows it. A binding would
        // be broken by the view's own writes the first time the model is replaced — and then a click would move the
        // choice but not the highlight (owner's report, 01.12).
        onCurrentIndexChanged: {
            const source = deviceList.currentIndex >= 0 && deviceList.currentIndex < devicesBlock.shownRows.length
                           ? devicesBlock.shownRows[deviceList.currentIndex].source : -1;
            if (devicesBlock.chosen !== source) {
                devicesBlock.chosen = source;
            }
        }

        delegate: Rectangle {
            readonly property var rowParts: devicesBlock.splitRow(modelData.row)
            readonly property string modelName: rowParts.length > 1 ? rowParts[1] : ""
            readonly property string statusText: rowParts.length > 4 ? rowParts[4] : ""
            readonly property string enabledText: rowParts.length > 5 ? rowParts[5] : ""
            readonly property string rowFamily: rowParts.length > 2 ? rowParts[2] : ""
            readonly property string outputText: rowParts.length > 7 ? rowParts[7] : ""
            required property var modelData
            required property int index
            height: 22
            width: deviceList.width
            color: deviceList.currentIndex === index ? UiSettings.themeAccentDim
                                                      : (index % 2 === 0 ? UiSettings.themeBackground
                                                                         : UiSettings.themeRaised)
            border.color: UiSettings.themeTextDim
            border.width: 1

            readonly property bool absent: statusText === "Absent"

            Label {
                width: parent.width * 0.48
                height: parent.height
                anchors.left: parent.left
                anchors.leftMargin: 4
                verticalAlignment: Text.AlignVCenter
                text: {
                    // The FULL model the system reports is the title: a row called "f1" tells nothing about the
                    // hardware (owner's 7d.7 report). A MIDI controller's input and paired output share one row; the
                    // output is named only when it differs from the input, since ALSA often gives the one port both
                    // directions.
                    const name = rowParts.length > 0 ? rowParts[0] : "";
                    let shown = "";
                    if (modelName !== "") {
                        shown = name !== "" ? name + " · " + modelName : modelName;
                    } else {
                        shown = name !== "" ? name : "(new) " + rowFamily;
                    }
                    if (outputText !== "" && outputText !== modelName) {
                        shown += " · out: " + outputText;
                    }
                    return shown;
                }
                color: UiSettings.themeText
                font.pixelSize: 10
                elide: Text.ElideRight
            }
            Label {
                width: parent.width * 0.30
                height: parent.height
                anchors.left: parent.left
                anchors.leftMargin: parent.width * 0.48
                verticalAlignment: Text.AlignVCenter
                text: statusText
                color: parent.absent ? UiSettings.themeTextDim : UiSettings.themeAccent
                font.pixelSize: 10
            }
            Switch {
                objectName: "deviceUse"
                width: parent.width * 0.22
                height: parent.height
                anchors.left: parent.left
                anchors.leftMargin: parent.width * 0.78
                anchors.verticalCenter: parent.verticalCenter
                checked: enabledText === "on"
                // A controller that is configured but unplugged can still be switched off: "In use" is a
                // setting, and the DJ must be able to say «not this one» without hunting for the cable
                // (owner's report, 02.12 — the switch was dead while the device read Absent).
                enabled: true
                onToggled: devicesBlock.useToggled(checked, rowParts)
            }

            MouseArea {
                anchors.fill: parent
                anchors.rightMargin: parent.width * 0.22
                // One path for a click: the choice, the editor and the profile picker — coming back to a controller
                // must show the profile it runs, not the one the previous row had (owner's report, 01.12).
                onClicked: devicesBlock.selectIndex(modelData.source)
            }
        }
    }

    // The table owns the wheel wherever the pointer is on it — rows, the header or its own scroll bar. A thin
    // MouseArea above them takes the wheel before the page's Flickable sees it (acceptedButtons: NoButton lets every
    // click through to the row switch and its MouseArea), scrolls the list itself and clamps it at both ends. An
    // event that reaches the last controller therefore does nothing instead of scrolling the page behind it.
    MouseArea {
        id: deviceRowsWheel
        objectName: "deviceRowsWheel"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: headerRow.top
        anchors.bottom: deviceList.bottom
        z: 2
        visible: rows.length > 0
        acceptedButtons: Qt.NoButton
        onWheel: function (wheel) {
            const maxY = Math.max(0, deviceList.contentHeight - deviceList.height);
            const step = wheel.pixelDelta.y !== 0 ? wheel.pixelDelta.y
                                                  : wheel.angleDelta.y / 120.0 * 60.0;
            deviceList.contentY = Math.max(0, Math.min(maxY, deviceList.contentY - step));
            wheel.accepted = true;
        }
    }

    // The profile manager: the chosen profile is this controller's working profile (the pick applies it right away),
    // and New / Copy / Save / Delete live beside it. The built-in "default" profile is compiled in: Save and Delete
    // are locked while it is the one picked.
    Row {
        id: verbsRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: deviceList.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 24
        visible: rows.length > 0
        spacing: 4

        Label {
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            text: qsTr("Profile:")
            color: UiSettings.themeText
            font.pixelSize: 10
        }
        ComboBox {
            id: profilePick
            objectName: "deviceProfilePick"
            // Plus the drop-down arrow and the side padding a ComboBox adds around its text.
            width: Math.max(96, Math.ceil(profilePickMetrics.advanceWidth) + 34)
            height: parent.height
            font.pixelSize: 11
            enabled: devicesBlock.chosen >= 0
            // The block keeps the list (default first — the command line prints it itself, and a doubled entry
            // appeared once when the window added it again, owner's 7d.8 report).
            model: devicesBlock.profileNames
            onActivated: devicesBlock.pickProfile(currentText)
        }
        TextField {
            id: newName
            objectName: "profileNewName"
            width: 66
            height: parent.height
            font.pixelSize: 9
            placeholderText: qsTr("new name…")
        }
        HoverButton {
            objectName: "profileNewButton"
            width: 32
            height: parent.height
            text: qsTr("New")
            font.pixelSize: 9
            padding: 2
            enabled: devicesBlock.chosen >= 0 && newName.text.trim() !== ""
            onClicked: {
                if (devicesBlock.newProfile(newName.text.trim())) {
                    newName.text = "";
                }
            }
        }
        HoverButton {
            objectName: "profileCopyButton"
            width: 40
            height: parent.height
            text: qsTr("Copy")
            font.pixelSize: 9
            padding: 2
            enabled: devicesBlock.chosen >= 0 && newName.text.trim() !== ""
            onClicked: {
                if (devicesBlock.copyProfile(newName.text.trim())) {
                    newName.text = "";
                }
            }
        }
        HoverButton {
            objectName: "profileSaveButton"
            width: 38
            height: parent.height
            text: qsTr("Save")
            font.pixelSize: 9
            padding: 2
            enabled: devicesBlock.chosen >= 0 && profilePick.currentText !== "default"
            onClicked: {
                const family = devicesBlock.chosenFamily();
                const profile = profilePick.currentText;
                if (family !== "" && profile !== "" && profile !== "default") {
                    Settings.saveProfile(family, profile, devicesBlock.bindingsFromEditor());
                    devicesBlock.refresh();
                }
            }
        }
        Label {
            objectName: "profileReadOnlyHint"
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            visible: devicesBlock.profileIsReadOnly && devicesBlock.chosen >= 0
            text: qsTr("built-in profile: New or Copy makes one you can save")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            elide: Text.ElideRight
            width: Math.max(0, verbsRow.width - 640)
        }
        HoverButton {
            objectName: "profileDeleteButton"
            width: 46
            height: parent.height
            text: qsTr("Delete")
            font.pixelSize: 9
            padding: 2
            enabled: devicesBlock.chosen >= 0 && profilePick.currentText !== "default"
            onClicked: {
                const family = devicesBlock.chosenFamily();
                const profile = profilePick.currentText;
                if (family !== "" && profile !== "" && profile !== "default"
                        && Settings.removeProfile(family, profile)) {
                    // If the deleted profile was the controller's working one, point it back at the built-in default
                    // (never at a file that no longer exists).
                    if (devicesBlock.chosenProfile() === profile) {
                        Settings.setDeviceProfile(devicesBlock.chosenName(), "");
                    }
                    devicesBlock.refresh();
                }
            }
        }
    }

    // ------------------------------------------------------------------ bindings editor
    // The first column enumerates EVERY action (the closed vocabulary of the profile files), the second the organs
    // assigned to it — any number, any modifier combination. The time a key is pressed, the worker looks up the most
    // specific bound form (with the modifiers that are down); the format is the same "f1.shift+grid3" the files use.
    // Every action the program has, for every controller: the same list the deck panel's own keys speak. A profile puts
    // any of them on any organ, so the editor must offer them all (owner's request, 29.11 — the lists named only a part).
    function deckActionNames() {
        const list = [];
        const verbs = ["play", "cue", "sync", "master", "reverse", "slip", "loop", "load",
                       "beatjump_back", "beatjump_forward", "nudge_back", "nudge_forward"];
        for (const letter of ["a", "b", "c", "d"]) {
            for (const verb of verbs) {
                list.push("deck_" + letter + "." + verb);
            }
            for (let slot = 1; slot <= 8; slot += 1) {
                list.push("deck_" + letter + ".hotcue_" + slot);
                list.push("deck_" + letter + ".pad_loop_" + slot);
            }
        }
        return list;
    }
    /// The table carries more than a hundred actions; the owner could not find the headphones among them, so the list
    /// is searched and the actions this controller already answers come first (29.11).
    property string actionFilter: ""

    function actionIsAssigned(action) {
        for (const key of Object.keys(devicesBlock.editorBindings)) {
            if (String(devicesBlock.editorBindings[key]) === action) {
                return true;
            }
        }
        return false;
    }

    function refreshButtons() {
        buttonsModel.clear();
        const assigned = [];
        const rest = [];
        const needle = String(devicesBlock.actionFilter).toLowerCase();
        for (const action of devicesBlock.pushActions) {
            const hay = (action + " " + devicesBlock.actionLabel(action)).toLowerCase();
            if (needle !== "" && hay.indexOf(needle) < 0) {
                continue;
            }
            if (devicesBlock.actionIsAssigned(action)) {
                assigned.push(action);
            } else {
                rest.push(action);
            }
        }
        for (const action of assigned.concat(rest)) {
            buttonsModel.append({ action: action, isSlide: false });
        }
    }

    /// The rows the search leaves, for the check and for the DJ: the same list the table draws.
    function visibleActions() {
        const list = [];
        for (let i = 0; i < buttonsModel.count; i += 1) {
            list.push(buttonsModel.get(i).action);
        }
        return list;
    }

    property var pushActions: devicesBlock.deckActionNames().concat([
        "deck_a.jog_touch", "deck_b.jog_touch", "deck_c.jog_touch", "deck_d.jog_touch",
        "channel_cue_a", "channel_cue_b", "channel_cue_c", "channel_cue_d",
        "browser_show", "browser_place_step_up", "browser_place_step_down", "browser_place_toggle",
        "load_stopped_left", "load_stopped_right", "record"])
    // The mixer's levels: the channel faders and trims, the three bands of each channel's equaliser, the crossfader,
    // the deck pitches and the monitoring controls (owner's request, 29.11).
    function mixerActionNames() {
        const list = [];
        for (const letter of ["a", "b", "c", "d"]) {
            list.push("channel_fader_" + letter);
            list.push("channel_gain_" + letter);
            for (const band of ["low", "mid", "high"]) {
                list.push("channel_eq_" + band + "_" + letter);
            }
        }
        return list;
    }
    property var slideActions: mixerActionNames().concat([
        "crossfader",
        "deck_a.pitch", "deck_b.pitch", "deck_c.pitch", "deck_d.pitch",
        "deck_a.jog", "deck_b.jog", "deck_c.jog", "deck_d.jog",
        "cue_gain", "cue_mix", "master_gain", "browser_step"])

    // The organs of the F1 — every button the panel carries (pads, the four play keys, the encoder's push and the
    // command keys: browse, size, type, reverse, capture, quant, sync). The same editor takes another family's list
    // once that family is profiled.
    property var pushOrgans: {
        const list = [];
        for (let i = 1; i <= 16; i += 1) { list.push("grid" + i); }
        for (let i = 1; i <= 4; i += 1) { list.push("play" + i); }
        list.push("select_push");
        list.push("browse", "size", "type", "reverse", "capture", "quant", "sync");
        return list;
    }
    property var slideOrgans: ["fader1", "fader2", "fader3", "fader4",
                               "knob1", "knob2", "knob3", "knob4", "encoder"]

    // The S4 MK3's own controls, named as its protocol names them (docs/hardware/s4mk3/inputs.md). A profile is a
    // person's layout of a device, so every family shows its own keys in the editor (owner's instruction, 29.11).
    // The fallback set, generated from the driver's map (`crates/dj-controller-s4mk3/data/inputs-map.txt`): the
    // editor normally asks the service (`--organs`), and this list is what a build that cannot answer shows. A
    // control is a key when its field is one bit wide, a fader or a knob when it carries a value.
    property var s4PushOrgans: [
        "panel.view", "panel.encoder_press", "panel.view_right",
        "panel.encoder_press_right", "panel.deck_a", "panel.deck_c",
        "panel.deck_b", "panel.deck_d", "deck_a.shift",
        "deck_b.shift", "deck_a.loop_press", "deck_b.loop_press",
        "deck_a.play_pause", "deck_a.cue", "deck_a.sync",
        "deck_b.play_pause", "deck_b.cue", "deck_b.sync",
        "deck_a.master", "deck_b.master", "deck_a.reverse",
        "deck_a.slip", "deck_b.reverse", "deck_b.slip",
        "deck_a.wheel_touch", "deck_b.wheel_touch", "deck_a.hotcue1",
        "deck_a.hotcue2", "deck_a.hotcue3", "deck_a.hotcue4",
        "deck_a.hotcue5", "deck_a.hotcue6", "deck_a.hotcue7",
        "deck_a.hotcue8", "deck_b.hotcue1", "deck_b.hotcue2",
        "deck_b.hotcue3", "deck_b.hotcue4", "deck_b.hotcue5",
        "deck_b.hotcue6", "deck_b.hotcue7", "deck_b.hotcue8",
        "deck_a.pfl", "deck_b.pfl", "deck_c.pfl",
        "deck_d.pfl", "deck_a.fx", "deck_b.fx",
        "deck_c.fx", "deck_d.fx", "deck_c.fx_unit1",
        "deck_c.fx_unit2", "deck_c.gain_push", "deck_d.fx_unit1",
        "deck_d.fx_unit2", "deck_d.gain_push", "panel.fx_filter",
        "panel.fx_1", "panel.fx_2", "panel.fx_3",
        "panel.fx_4", "panel.list", "panel.rating",
        "panel.prelisten", "panel.list_right", "panel.rating_right",
        "panel.prelisten_right", "deck_a.hotcues", "deck_a.record",
        "deck_a.samples", "deck_a.mute", "deck_a.stems",
        "deck_a.grid", "deck_a.jog", "deck_a.turntable",
        "deck_a.move_press", "deck_a.fx_unit1", "deck_a.fx_unit2",
        "deck_a.gain_push", "deck_b.hotcues", "deck_b.record",
        "deck_b.samples", "deck_b.mute", "deck_b.stems",
        "deck_b.grid", "deck_b.jog", "deck_b.turntable",
        "deck_b.move_press", "deck_b.fx_unit1", "deck_b.fx_unit2",
        "deck_b.gain_push"
    ]
    property var s4SlideOrgans: [
        "panel.encoder", "panel.encoder_right", "deck_a.move",
        "deck_a.loop", "deck_b.move", "deck_b.loop",
        "mixer.crossfader", "deck_a.fader", "deck_b.fader",
        "deck_c.fader", "deck_d.fader", "deck_a.eq_high",
        "deck_a.eq_mid", "deck_a.eq_low", "deck_b.eq_high",
        "deck_b.eq_mid", "deck_b.eq_low", "deck_a.gain",
        "deck_b.gain", "deck_c.gain", "deck_d.gain",
        "mixer.master", "deck_a.fx_amount", "deck_b.fx_amount",
        "deck_c.fx_amount", "deck_d.fx_amount", "deck_a.tempo",
        "deck_b.tempo"
    ]

    /// The S4's lamps: every light the panel has (`dj-controller --organs --family s4mk3`, kind `lamp`) — the whole
    /// 94, the C and D columns included. Generated from that answer and checked against it by the gate.
    property var s4LampOrgans: [
        "deck_a.hotcue1", "deck_a.hotcue2", "deck_a.hotcue3",
        "deck_a.hotcue4", "deck_a.hotcue5", "deck_a.hotcue6",
        "deck_a.hotcue7", "deck_a.hotcue8", "deck_a.cue",
        "deck_a.hotcues", "deck_a.stems", "deck_a.pitch_zero",
        "deck_a.sync", "deck_a.master", "deck_a.jog",
        "deck_a.turntable", "deck_a.grid", "panel.view",
        "panel.list", "panel.rating", "panel.prelisten",
        "deck_a.play_pause", "deck_a.record", "deck_a.samples",
        "deck_a.mute", "deck_a.shift", "deck_a.reverse",
        "deck_a.slip", "deck_a.fx1", "deck_a.fx2",
        "deck_a.fx3", "deck_a.fx4", "deck_b.hotcue1",
        "deck_b.hotcue2", "deck_b.hotcue3", "deck_b.hotcue4",
        "deck_b.hotcue5", "deck_b.hotcue6", "deck_b.hotcue7",
        "deck_b.hotcue8", "deck_b.cue", "deck_b.hotcues",
        "deck_b.stems", "deck_b.pitch_zero", "deck_b.sync",
        "deck_b.master", "deck_b.jog", "deck_b.turntable",
        "deck_b.grid", "panel.view_right", "panel.list_right",
        "panel.rating_right", "panel.prelisten_right", "deck_b.play_pause",
        "deck_b.record", "deck_b.samples", "deck_b.mute",
        "deck_b.shift", "deck_b.reverse", "deck_b.slip",
        "deck_b.fx1", "deck_b.fx2", "deck_b.fx3",
        "deck_b.fx4", "panel.deck_a", "panel.deck_c",
        "panel.deck_b", "panel.deck_d", "deck_a.fx",
        "deck_b.fx", "deck_c.fx", "deck_d.fx",
        "panel.fx_1", "panel.fx_2", "panel.fx_3",
        "panel.fx_4", "panel.fx_filter", "deck_a.pfl",
        "deck_a.fx_unit1", "deck_a.fx_unit2", "deck_a.gain_push",
        "deck_b.pfl", "deck_b.fx_unit1", "deck_b.fx_unit2",
        "deck_b.gain_push", "deck_c.pfl", "deck_c.fx_unit1",
        "deck_c.fx_unit2", "deck_c.gain_push", "deck_d.pfl",
        "deck_d.fx_unit1", "deck_d.fx_unit2", "deck_d.gain_push",
        "panel.quant"
    ]

    /// The controls the editor offers, per family: the S4's list is generated from the driver's own map
    /// (`crates/dj-controller-s4mk3/data/inputs-map.txt`, through `dj-controller --organs`) and checked against it by
    /// the gate, so the two cannot drift apart unnoticed; the F1's is its report layout.
    ///
    /// The lists are static on purpose. A picker whose model is rebuilt from a process drops the key the DJ just
    /// detected — the Detect button met exactly that when the list was asked for on every row.
    function pushOrgansFor() {
        if (devicesBlock.chosenFamily() === "midi") {
            return [];
        }
        return devicesBlock.chosenFamily() === "s4mk3" ? devicesBlock.s4PushOrgans : devicesBlock.pushOrgans;
    }

    function slideOrgansFor() {
        if (devicesBlock.chosenFamily() === "midi") {
            return [];
        }
        return devicesBlock.chosenFamily() === "s4mk3" ? devicesBlock.s4SlideOrgans : devicesBlock.slideOrgans;
    }

    /// The lamps the editor offers for the chosen family: the S4's own table, or the F1's keys. A control with no light
    /// behind it is not offered — a rule for it would be a line nobody ever sees.
    function lampOrgansFor() {
        if (devicesBlock.chosenFamily() === "midi") {
            // A MIDI profile has no fixed panel: the candidates are the organs it already binds or lights, written
            // short (without the leading `midi.`), plus the editable field lets the DJ name a separate output organ.
            const organs = [];
            const seen = {};
            const add = (organ) => {
                const name = String(organ).trim();
                if (name !== "" && seen[name] !== true) {
                    seen[name] = true;
                    organs.push(name);
                }
            };
            for (const key of Object.keys(devicesBlock.editorBindings)) {
                if (key.startsWith("midi.lights.") && !key.startsWith("midi.lights.colours.")) {
                    const rest = key.slice("midi.lights.".length);
                    const dot = rest.lastIndexOf(".");
                    if (dot > 0) {
                        add(rest.slice(0, dot));
                    }
                }
            }
            for (const key of Object.keys(devicesBlock.editorBindings)) {
                if (!key.startsWith("midi.") || key === "midi.shift" || key.indexOf("+") >= 0
                        || key.startsWith("midi.lights.")) {
                    continue;
                }
                add(key.slice("midi.".length));
            }
            return organs;
        }
        return devicesBlock.chosenFamily() === "s4mk3" ? devicesBlock.s4LampOrgans : devicesBlock.lampOrgans;
    }

    // What Detect is listening for, and what it heard. The service answers after a press (or after eight seconds), and
    // the row that asked picks the answer up: the window must not freeze while a hand travels to the panel (owner's
    // report, 02.12: «зависание на несколько секунд» and nothing found).
    property string detectingAction: ""
    property string detectedFor: ""
    property string detectedOrgan: ""

    Connections {
        target: Settings
        function onOrganDetected(organ) {
            if (organ !== "") {
                devicesBlock.detectedFor = devicesBlock.detectingAction;
                devicesBlock.detectedOrgan = devicesBlock.organLabelForKey(organ);
            }
            devicesBlock.detectingAction = "";
        }
    }

    /// The prefix every line of a profile carries: the chosen family's name. Hard-coding `f1.` here is why the S4's profile
    /// could not hold a lamp rule at all — the editor wrote F1 lines into the S4's file (owner's report, 02.12).
    function familyPrefix() {
        return devicesBlock.chosenFamily() === "" ? "f1" : devicesBlock.chosenFamily();
    }

    // Other modifier names than Shift are the same syntax — "mod1+mod2+organ" — bound the day a controller has them;
    // the picker below offers the plain key and its Shift form.
    property var modifierNames: ["Shift"]
    property var editorBindings: ({})
    /// A plain JS object does not notify on key changes, and the Sliders rows are built once from a static list:
    /// without a revision they kept the empty state they saw before the profile was read, so a fader binding worked
    /// but was invisible after reopening the controller (owner's report, 15.12).
    property int bindingsRevision: 0

    /// How tall the block has to be for its own content: the bottom of the last table plus the frame's margin. The row
    /// that holds the block reads this instead of a guessed number, so no table can hang below the frame (owner's
    /// report, 29.11: the last table ran out of the block).
    readonly property real contentHeight: buttonsView.y + buttonsView.height + 12
    /// What the tables hold: a column of rows does not count them the way a list did, and the check reads this.
    readonly property int lampEventRows: lampEventModel.count
    readonly property int buttonRows: buttonsModel.count

    // The profile's other half: the lines that are not bindings but the controller's own preferences (owner's design,
    // 29.11). They are edited in tables of their own, one row per preference, and they travel in the same file — so a
    // second controller with a second profile carries its own palette and its own Shift behaviour.
    property var colourNames: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                               "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                               "azalea", "salmon", "white"]
    // The S4's own tables: its lights and behaviours are the engine's settings (they were rows under the controllers
    // block before), so each row names a settings path instead of a profile line. Same tables, same look, one source
    // per family (owner's instruction, 29.11).
    property var s4Lighting: [
        { path: "engine:controller.s4mk3.lights.resting", label: qsTr("Resting colour"), kind: "colour", fallback: "white" },
        { path: "engine:controller.s4mk3.lights.jog", label: qsTr("Jog ring"), kind: "colour", fallback: "white" },
        { path: "engine:controller.s4mk3.lights.play", label: qsTr("Play"), kind: "colour", fallback: "green" },
        { path: "engine:controller.s4mk3.lights.cue", label: qsTr("Cue"), kind: "colour", fallback: "carrot" },
        { path: "engine:controller.s4mk3.lights.sync", label: qsTr("Sync"), kind: "colour", fallback: "green" },
        { path: "engine:controller.s4mk3.lights.master", label: qsTr("Master"), kind: "colour", fallback: "white" },
        { path: "engine:controller.s4mk3.lights.reverse", label: qsTr("Reverse"), kind: "colour", fallback: "red" },
        { path: "engine:controller.s4mk3.lights.slip", label: qsTr("Slip"), kind: "colour", fallback: "sky" },
        { path: "engine:controller.s4mk3.lights.hotcue", label: qsTr("Hotcue"), kind: "colour", fallback: "green" },
        // The places between stored cues: a slot with nothing in it has its own colour, and `off` leaves the panel
        // saying only what the record holds (owner's request, 01.12).
        { path: "engine:controller.s4mk3.lights.hotcue_empty", label: qsTr("Hotcue (empty)"), kind: "colour", fallback: "off" },
        { path: "engine:controller.s4mk3.lights.loop", label: qsTr("Loop"), kind: "colour", fallback: "yellow" },
        { path: "engine:controller.s4mk3.lights.fx", label: qsTr("FX"), kind: "colour", fallback: "purple" },
        { path: "engine:controller.s4mk3.lights.pitch_zero_on", label: qsTr("Pitch zero, lit"), kind: "colour", fallback: "white" },
        { path: "engine:controller.s4mk3.lights.pitch_zero_off", label: qsTr("Pitch zero, dark"), kind: "colour", fallback: "off" },
        { path: "engine:controller.s4mk3.lights.pitch_zero_target", label: qsTr("Pitch zero, target"), kind: "colour", fallback: "honey" },
        { path: "engine:controller.s4mk3.fx.key1_effect", label: qsTr("FX key 1 effect"), kind: "effect", fallback: "echo" },
        { path: "engine:controller.s4mk3.fx.key1_colour", label: qsTr("FX key 1 colour"), kind: "colour", fallback: "blue" },
        { path: "engine:controller.s4mk3.fx.key2_effect", label: qsTr("FX key 2 effect"), kind: "effect", fallback: "roll" },
        { path: "engine:controller.s4mk3.fx.key2_colour", label: qsTr("FX key 2 colour"), kind: "colour", fallback: "green" },
        { path: "engine:controller.s4mk3.fx.key3_effect", label: qsTr("FX key 3 effect"), kind: "effect", fallback: "flanger" },
        { path: "engine:controller.s4mk3.fx.key3_colour", label: qsTr("FX key 3 colour"), kind: "colour", fallback: "aqua" },
        { path: "engine:controller.s4mk3.fx.key4_effect", label: qsTr("FX key 4 effect"), kind: "effect", fallback: "phaser" },
        { path: "engine:controller.s4mk3.fx.key4_colour", label: qsTr("FX key 4 colour"), kind: "colour", fallback: "aqua" }
    ]
    property var s4Modes: [
        { path: "engine:controller.s4mk3.pfl", label: qsTr("Headphone button"), kind: "pfl", fallback: "hold" },
        { path: "engine:controller.s4mk3.lights.night", label: qsTr("Light the whole panel"), kind: "switch", fallback: "false" },
        { path: "engine:controller.s4mk3.lights.pitch_zero_inverted", label: qsTr("Invert the pitch-zero lamp"), kind: "switch", fallback: "false" },
        { path: "layout:hideDeckButtonsWithController", label: qsTr("Hide deck buttons with a controller"), kind: "switch", fallback: "false" }
    ]

    /// Which table a family shows: the S4's own settings, or the F1's profile lines.
    function lightingRows() {
        if (devicesBlock.chosenFamily() === "midi") {
            return [];
        }
        return devicesBlock.chosenFamily() === "s4mk3" ? devicesBlock.s4Lighting : devicesBlock.lightingSettings;
    }

    function modeRows() {
        if (devicesBlock.chosenFamily() === "midi") {
            return [];
        }
        return devicesBlock.chosenFamily() === "s4mk3" ? devicesBlock.s4Modes : devicesBlock.modeSettings;
    }

    /// A row's value: a settings path for the S4, a profile line for the F1.
    function rowValue(row) {
        if (row.path !== undefined) {
            const value = Settings.value(row.path);
            if (value === undefined || value === null) {
                return row.fallback;
            }
            return String(value);
        }
        return devicesBlock.settingValue(row.key, row.fallback);
    }

    function writeRow(row, value) {
        if (row.path !== undefined) {
            // The engine's and the layout's settings are written by the window at once; nothing to keep here. The value
            // goes as the receiving property's own type: a switch handed the text "on" is a switch left off, because a
            // boolean property reads only `true` (owner's report, 29.11: the deck buttons stayed on screen).
            let typed = value;
            if (row.kind === "switch") {
                typed = value === true || value === "on" || value === "true";
            } else if (row.kind === "level") {
                typed = Number(value);
            }
            return Settings.set(row.path, typed);
        }
        devicesBlock.setSetting(row.key, String(value));
        // A preference that lives in the profile is written to the profile in the same breath: a switch that is only
        // remembered until the window closes is exactly what the owner reported (29.11). `default` is the compiled-in
        // layout and cannot be written — its settings hold for this run until the profile is copied under a name.
        const family = devicesBlock.chosenFamily();
        const profile = devicesBlock.chosenProfile();
        if (family === "" || profile === "" || profile === "default") {
            return true;
        }
        return Settings.saveProfile(family, profile, devicesBlock.bindingsFromEditor());
    }

    property var lightingSettings: [
        { key: "lights.hotcue", label: qsTr("Hotcue colour"), kind: "colour", fallback: "green" },
        { key: "lights.loop", label: qsTr("Loop colour"), kind: "colour", fallback: "yellow" },
        { key: "lights.resting", label: qsTr("Resting colour"), kind: "colour", fallback: "white" },
        { key: "lights.brightness", label: qsTr("Brightness"), kind: "level", fallback: "24" }
    ]
    property var effectNames: ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"]
    property var pflNames: ["hold", "toggle"]
    // The lamps of the F1 and the events a lamp may answer: a colour alone says nothing about what the deck is doing,
    // and a lamp that answers «the track is nearly over» has to be expressible (owner's design, 29.11).
    property var lampOrgans: {
        const list = [];
        for (let i = 1; i <= 16; i += 1) { list.push("grid" + i); }
        for (let i = 1; i <= 4; i += 1) { list.push("play" + i); }
        list.push("browse", "size", "type", "reverse", "shift", "capture", "quant", "sync");
        return list;
    }
    property var lampEvents: {
        // A recording is the program's own state, like the browser and the connection: the record bus takes the
        // master after processing, whatever the decks do (owner's report, 01.12: no Recording among the lamps).
        const list = ["recording", "browser_open", "connected"];
        // «In the headphones» is the app's own state and a lamp may answer it (owner's request, 29.11).
        for (const what of ["playing", "paused", "end_warning", "monitoring", "master", "synced",
                            "reversed", "slipped", "loop", "loaded", "fx", "loop_mode", "metronome",
                            "analyzing"]) {
            for (const deck of ["a", "b", "c", "d"]) {
                list.push(what + "_" + deck);
            }
        }
        for (let slot = 1; slot <= 8; slot += 1) {
            for (const deck of ["a", "b", "c", "d"]) {
                list.push("hotcue_" + slot + "_" + deck);
            }
        }
        return list;
    }
    property var lampModes: ["steady", "blink"]
    /// The table has a row for **every** state the program can be in, and each row carries the lamps that answer it:
    /// the DJ reads the table as the list of what can happen, not as a list of what he has already filled in.
    function refreshLampEvents() {
        lampEventModel.clear();
        for (const event of devicesBlock.lampEvents) {
            lampEventModel.append({
                eventName: event,
                ruleCount: devicesBlock.rulesOf(event).length
            });
        }
    }

    /// The lamps that answer one state, in the order the profile carries them.
    function rulesOf(event) {
        return devicesBlock.lampRules().filter((row) => row.event === event);
    }

    /// The first lamp of the panel that does not answer this state yet — what the row offers before the DJ picks.
    function freeOrganFor(event) {
        const used = {};
        for (const row of devicesBlock.rulesOf(event)) {
            used[row.organ] = true;
        }
        const organs = devicesBlock.lampOrgansFor();
        for (const organ of organs) {
            if (used[organ] !== true) {
                return organ;
            }
        }
        return organs.length > 0 ? organs[0] : "";
    }

    /// The lamp rules the profile carries, as rows: `f1.lights.grid1.playing_a = green/blink`.
    function lampRules() {
        const rows = [];
        for (const key of Object.keys(devicesBlock.editorBindings)) {
            const prefix = devicesBlock.familyPrefix() + ".lights.";
            if (!key.startsWith(prefix)) {
                continue;
            }
            const rest = key.slice(prefix.length);
            const dot = rest.lastIndexOf(".");
            if (dot <= 0) {
                continue;
            }
            const organ = rest.slice(0, dot);
            const event = rest.slice(dot + 1);
            const value = String(devicesBlock.editorBindings[key]);
            const parts = value.split("/");
            rows.push({
                key: key,
                organ: organ,
                event: event,
                colour: parts[0].trim(),
                mode: parts.length > 1 ? parts[1].trim() : "steady"
            });
        }
        rows.sort((left, right) => left.key.localeCompare(right.key));
        return rows;
    }

    /// Whether the picked profile can hold an edited binding at all: the compiled-in one cannot, and Save is locked
    /// while it is picked. Saying so is the difference between «read-only» and «lost» (owner's report, 02.12: the
    /// binding looked saved and was gone after a restart).
    readonly property bool profileIsReadOnly: devicesBlock.chosenProfile() === "default"

    function saveProfileNow() {
        const family = devicesBlock.chosenFamily();
        const profile = devicesBlock.chosenProfile();
        if (family === "" || profile === "" || profile === "default") {
            // Nothing was written, and the caller must not be told otherwise.
            return false;
        }
        return Settings.saveProfile(family, profile, devicesBlock.bindingsFromEditor());
    }

    /// The row's plus: this lamp answers this state, in this colour, lit or blinking.
    function addLampFor(event, organ, colour, mode) {
        if (event === "" || organ === "" || colour === "") {
            return false;
        }
        devicesBlock.editorBindings[devicesBlock.familyPrefix() + ".lights." + organ + "." + event] =
            mode === "steady" ? colour : colour + "/" + mode;
        devicesBlock.refreshLampEvents();
        return devicesBlock.saveProfileNow();
    }

    /// The row's clear: the state answers nothing any more, and every lamp it named forgets it.
    function clearLampEvent(event) {
        for (const row of devicesBlock.rulesOf(event)) {
            delete devicesBlock.editorBindings[row.key];
        }
        devicesBlock.refreshLampEvents();
        return devicesBlock.saveProfileNow();
    }

    function removeLampRule(key) {
        delete devicesBlock.editorBindings[key];
        devicesBlock.refreshLampEvents();
        return devicesBlock.saveProfileNow();
    }

    property var modeSettings: [
        { path: "engine:controller.s4mk3.pfl", label: qsTr("Headphone button"), kind: "pfl", fallback: "hold" },
        { key: "lights.night", label: qsTr("Light the whole panel"), kind: "switch", fallback: "on" },
        { key: "modes.hide_deck_buttons", label: qsTr("Hide deck buttons with a controller"), kind: "switch", fallback: "off" },
        { key: "modes.shift_lock", label: qsTr("Shift lock"), kind: "switch", fallback: "off" }
    ]

    // A preference's value: the profile's own line, or the panel's first layout where the profile is silent.
    function settingValue(key, fallback) {
        const value = devicesBlock.editorBindings[devicesBlock.familyPrefix() + "." + key];
        return (value === undefined || value === null || value === "") ? fallback : String(value);
    }

    function setSetting(key, value) {
        devicesBlock.editorBindings[devicesBlock.familyPrefix() + "." + key] = String(value);
    }

    function organChoices(organs) {
        const list = [];
        for (const organ of organs) {
            list.push(organ);
            for (const mod of devicesBlock.modifierNames) {
                list.push(mod + " + " + organ);
            }
        }
        return list;
    }

    // "grid1" or "Shift + grid3" -> the profile's key "f1.shift+grid3" (any number of modifiers, "mod1+mod2+organ").
    function keyFor(label) {
        const pieces = String(label).split(" + ");
        const organ = pieces[pieces.length - 1];
        const mods = pieces.slice(0, pieces.length - 1).map(m => m.toLowerCase()).join("+");
        // The family is the chosen controller's, not the F1's: an S4 key belongs to the S4's profile.
        const family = devicesBlock.chosenFamily() === "" ? "f1" : devicesBlock.chosenFamily();
        return family + "." + (mods === "" ? "" : mods + "+") + organ;
    }

    // Labels for display from a key, and the reverse lookup: which organs a profile binds to one action.
    function organLabelForKey(key) {
        let rest = key;
        // Any family: `f1.grid1` and `s4mk3.panel.view` both lose their prefix here.
        //
        // Only a family prefix is stripped, and only a known one: the S4's organs carry their deck and no family
        // (`deck_a.record`), and cutting at the first dot there turned the key into `record` — the DJ then bound a name
        // that exists nowhere and his key did nothing (owner's report, 02.12).
        for (const family of ["s4mk3", "f1", "z1", "x1", "midi"]) {
            if (rest.startsWith(family + ".")) {
                rest = rest.slice(family.length + 1);
                break;
            }
        }
        // The modifiers live between "f1." and the organ; "shift+grid3" -> "Shift + grid3".
        const plus = rest.indexOf("+");
        if (plus < 0) {
            return rest;
        }
        const mods = rest.slice(0, plus).split("+").map(m => m[0].toUpperCase() + m.slice(1)).join(" + ");
        return mods + " + " + rest.slice(plus + 1);
    }

    function actionOrgans(action) {
        const keys = [];
        for (const key of Object.keys(devicesBlock.editorBindings)) {
            if (devicesBlock.editorBindings[key] === action) {
                keys.push(key);
            }
        }
        keys.sort();
        return keys;
    }

    // What a row of the action list reads as: a profile spelling is not a sentence, and a list of ninety spellings is a
    // list nobody reads. The rows keep their frozen names for the file; the eye gets "A · Hotcue 3".
    function actionLabel(action) {
        const named = {
            "browser_show": qsTr("Browser show/hide"),
            "browser_step": qsTr("Browser row (encoder)"),
            "browser_place_step_up": qsTr("Rail up"),
            "browser_place_step_down": qsTr("Rail down"),
            "browser_place_toggle": qsTr("Rail open/close"),
            "load_stopped_left": qsTr("Load to stopped left"),
            "load_stopped_right": qsTr("Load to stopped right"),
            "cue_gain": qsTr("Headphones gain"),
            "cue_mix": qsTr("Headphones mix"),
            "master_gain": qsTr("Master gain"),
            "record": qsTr("Start/stop recording")
        };
        if (named[action] !== undefined) {
            return named[action];
        }
        const deck = /^deck_([a-d])\.(.+)$/.exec(action);
        if (deck !== null) {
            const rest = deck[2].replace("hotcue_", "Hotcue ").replace("pad_loop_", "Pad loop ")
                .replace("beatjump_forward", "Beat jump +").replace("beatjump_back", "Beat jump −")
                .replace("nudge_forward", "Nudge +").replace("nudge_back", "Nudge −")
                .replace("jog_touch", "Jog touch").replace("jog", "Jog wheel");
            return deck[1].toUpperCase() + " · " + rest.charAt(0).toUpperCase() + rest.slice(1);
        }
        const channel = /^channel_(fader|cue|gain)_([a-d])$/.exec(action);
        if (channel !== null) {
            // `channel_cue_x` is what the mixer's headphone button sends (`SetChannelCue`): it belongs in the headphones,
            // not merely «PFL» — the owner looked for «Headphone Monitor A» and found no such row (29.11).
            const names = {
                "fader": qsTr("Channel fader"),
                "cue": qsTr("Headphone monitor"),
                "gain": qsTr("Trim")
            };
            return channel[2].toUpperCase() + " · " + names[channel[1]];
        }
        const eq = /^channel_eq_(low|mid|high)_([a-d])$/.exec(action);
        if (eq !== null) {
            return qsTr("EQ ") + eq[1] + " " + eq[2].toUpperCase();
        }
        if (action === "crossfader") {
            return qsTr("Crossfader");
        }
        return action;
    }

    // The rows the Save button writes: "organ = action" for every bound key of the editor.
    function bindingsFromEditor() {
        const rows = [];
        for (const key of Object.keys(devicesBlock.editorBindings)) {
            const action = devicesBlock.editorBindings[key];
            if (action !== "") {
                rows.push(key + " = " + action);
            }
        }
        return rows;
    }

    function bind(organLabel, action) {
        const key = devicesBlock.keyFor(organLabel);
        if (key.indexOf(".") > 0 && !key.endsWith(".") && action !== "") {
            devicesBlock.editorBindings[key] = action;
            devicesBlock.bindingsRevision += 1;
            return true;
        }
        return false;
    }

    function unbindKey(key) {
        delete devicesBlock.editorBindings[key];
        devicesBlock.bindingsRevision += 1;
    }

    // The editor is re-read by hand (never reactively): the profile lives on the command line.
    function reloadEditor() {
        devicesBlock.editorBindings = {};
        // The table of states is complete before any profile is chosen: what can happen does not depend on the file.
        devicesBlock.refreshLampEvents();
        // The list of actions too: an empty table is a table the DJ cannot scroll to anything.
        devicesBlock.refreshButtons();
        const family = devicesBlock.chosenFamily();
        const profile = devicesBlock.chosenProfile();
        if (family === "" || profile === "") {
            return;
        }
        const rows = Settings.bindingRows(family, profile);
        for (const row of rows) {
            const eq = String(row).indexOf("=");
            if (eq > 0) {
                devicesBlock.editorBindings[String(row).slice(0, eq).trim()] = String(row).slice(eq + 1).trim();
            }
        }
        // The lamp rules come from the same file: a reloaded profile brings its own.
        devicesBlock.refreshLampEvents();
        devicesBlock.refreshButtons();
        devicesBlock.bindingsRevision += 1;
    }

    Component {
        id: bindingRowDelegate

        Rectangle {
            required property var modelData
            required property int index
            property string action: ""
            property bool isSlide: false
            height: 40
            width: parent.width
            color: index % 2 === 0 ? "transparent" : UiSettings.themeRaised
            // A cell grid: every table carries its borders and row lines now (owner's 7d.7 report).
            border.color: UiSettings.themeTextDim
            border.width: 1

            // ListView recycles delegates on scroll: the action must follow the row it is given, or half the rows
            // forget their keys once the table turns (owner's 7d.7: привязки исчезают после прокрутки).
            function applyData() {
                if (modelData) {
                    action = modelData.action;
                    isSlide = modelData.isSlide;
                    syncFromBindings();
                }
            }
            Component.onCompleted: applyData()
            onModelDataChanged: applyData()
            readonly property int bindingsRevision: devicesBlock.bindingsRevision
            onBindingsRevisionChanged: {
                if (action !== "") {
                    syncFromBindings();
                }
            }

            // Detect answers here, at the row that asked: a handler inside the button's Row cannot see the row's action,
            // and `action` there is nobody — which is why the picker stayed empty (owner's report, 02.12).
            Connections {
                target: devicesBlock
                function onDetectedOrganChanged() {
                    if (devicesBlock.detectedFor === action && devicesBlock.detectedOrgan !== "") {
                        organAdd.editText = devicesBlock.detectedOrgan;
                    }
                }
            }

            function syncFromBindings() {
                organsList.text = devicesBlock.actionOrgans(action).map(devicesBlock.organLabelForKey).join(", ");
            }

            function addOrgan() {
                const typed = organAdd.editText !== undefined ? organAdd.editText : organAdd.currentText;
                const choice = String(typed).trim() || organAdd.currentText.trim();
                if (choice === "") {
                    return;
                }
                if (devicesBlock.bind(choice, action)) {
                    organAdd.currentIndex = -1;
                    syncFromBindings();
                }
            }

            // The Action column is the longest value plus 3% (owner's 7d.7: Clear must fit, not be pushed out).
            TextMetrics {
                id: actionMetrics
                font.pixelSize: 9
                text: "deck_a.hotcue_1"
            }
            readonly property real actionWidth: actionMetrics.width * 1.03 + 2

            Row {
                anchors.fill: parent
                anchors.margins: 2
                spacing: 3

                Label {
                    width: parent.parent.actionWidth
                    anchors.verticalCenter: parent.verticalCenter
                    text: devicesBlock.actionLabel(parent.parent.action)
                    color: UiSettings.themeText
                    font.pixelSize: 9
                    elide: Text.ElideMiddle
                }
                Label {
                    id: organsList
                    objectName: "editorOrganList"
                    width: parent.width - parent.parent.actionWidth - 172 - 42 - 74 - 46 - 15
                    anchors.verticalCenter: parent.verticalCenter
                    text: ""
                    color: UiSettings.themeAccent
                    font.pixelSize: 9
                    elide: Text.ElideRight
                }
                ComboBox {
                    id: organAdd
                    objectName: "editOrgan"
                    // The organ names are long ("deck_a.play_pause", "Shift + deck_b.hotcue7") and a 76 px box cut them
                    // to their first letters (owner's request, 02.12: twice as wide).
                    width: 172
                    height: 22
                    anchors.verticalCenter: parent.verticalCenter
                    font.pixelSize: 8
                    editable: true
                    model: {
                        const organs = parent.parent.isSlide
                                       ? devicesBlock.slideOrgansFor()
                                       : devicesBlock.pushOrgansFor();
                        return devicesBlock.organChoices(organs);
                    }
                    currentIndex: -1
                }
                HoverButton {
                    objectName: "editAdd"
                    width: 42
                    height: 22
                    anchors.verticalCenter: parent.verticalCenter
                    text: qsTr("Add")
                    font.pixelSize: 8
                    padding: 2
                    onClicked: parent.parent.addOrgan()
                }
                HoverButton {
                    objectName: "editDetect"
                    width: 74
                    height: 22
                    anchors.verticalCenter: parent.verticalCenter
                    // While the service listens the button says so, and the window keeps painting: the press is made on
                    // the panel, not here.
                    text: devicesBlock.detectingAction === parent.parent.action ? qsTr("Listening…") : qsTr("Detect")
                    font.pixelSize: 8
                    padding: 2
                    enabled: devicesBlock.detectingAction === ""
                    onClicked: {
                        devicesBlock.detectedFor = "";
                        devicesBlock.detectedOrgan = "";
                        devicesBlock.detectingAction = parent.parent.action;
                        // Detect FILLS the picker; the DJ then presses Add (owner's 7d.7: «Что-бы пользователь мог
                        // нажать Add далее»). The family is always named: `familyPrefix` answers "f1" only when no row
                        // is chosen at all, which is the same default the editor has always had.
                        Settings.detectOrgan(devicesBlock.familyPrefix(), devicesBlock.chosenName(),
                                              devicesBlock.chosenParts().length > 3 ? devicesBlock.chosenParts()[3] : "");
                    }
                }
                HoverButton {
                    objectName: "editClear"
                    width: 46
                    height: 22
                    anchors.verticalCenter: parent.verticalCenter
                    text: qsTr("Clear")
                    font.pixelSize: 8
                    padding: 2
                    onClicked: {
                        // The row is the delegate, and its own action is what Clear speaks about: read it through the
                        // chain explicitly — a bare "action" inside a control's handler has not resolved to it.
                        const row = parent.parent;
                        for (const key of devicesBlock.actionOrgans(row.action)) {
                            devicesBlock.unbindKey(key);
                        }
                        row.syncFromBindings();
                    }
                }
            }
        }
    }

    Rectangle {
        id: bindingsHead
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: verbsRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 8
        // The column captions are gone: every row already names its action, and a heading over a line of rows said it
        // twice. A rule stands where they were, so the tables still start from a line instead of from nothing (owner's
        // instruction, 29.11).
        height: 1
        color: UiSettings.themeTextDim
    }

    Label {
        id: modesTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: bindingsHead.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: qsTr("Modes")
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    // A table is a column of rows, not a list of its own: a list inside the page's own scroll takes the wheel for
    // itself, and the DJ cannot scroll past it (owner's report, 29.11).
    Column {
        id: modesView
        objectName: "editorModes"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: modesTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        spacing: 0
        Repeater {
            model: devicesBlock.modeRows()
            delegate: settingRowDelegate
        }
    }

    Label {
        id: lightingTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: modesView.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: qsTr("Lighting")
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    Column {
        id: lightingView
        objectName: "editorLighting"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: lightingTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        spacing: 0
        Repeater {
            model: devicesBlock.lightingRows()
            delegate: settingRowDelegate
        }
    }

    Label {
        id: lampTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: lightingView.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: qsTr("Lamp rules")
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    // The same shape as Buttons and Sliders: one row per thing that can happen, its content on the right. No Detect —
    // a lamp cannot be seen by pressing a control — and Clear drops every lamp the state answers.
    Column {
        id: lampView
        objectName: "editorLampRules"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: lampTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        spacing: 0
        Repeater {
            model: lampEventModel
            delegate: lampEventDelegate
        }
    }


    ListModel { id: lampEventModel }

    Label {
        id: slidersTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: lampView.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: qsTr("Sliders")
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    Column {
        id: slidersView
        objectName: "editorSliders"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: slidersTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        spacing: 0
        Repeater {
        model: {
            const list = [];
            for (const action of devicesBlock.slideActions) {
                list.push({ action: action, isSlide: true });
            }
            return list;
        }
        delegate: bindingRowDelegate
        }
    }

    Label {
        id: buttonsTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: slidersView.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: qsTr("Buttons")
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    TextField {
        id: buttonsFind
        objectName: "buttonsFind"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: buttonsTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        height: 24
        placeholderText: qsTr("Find a button — «headphone», «hotcue», …")
        font.pixelSize: 9
        onTextChanged: {
            devicesBlock.actionFilter = text;
            devicesBlock.refreshButtons();
        }
    }
    Column {
        id: buttonsView
        objectName: "editorButtons"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: buttonsFind.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 28
        anchors.topMargin: 2
        spacing: 0
        Repeater {
            model: buttonsModel
            delegate: bindingRowDelegate
        }
    }
    ListModel { id: buttonsModel }

    /// One chip: a lamp already answering this state, with its colour and its mode, and a cross that forgets it.
    Component {
        id: lampChipDelegate

        Rectangle {
            required property var modelData
            height: 22
            width: chipLabel.width + 34
            radius: 3
            color: UiSettings.themeRaised
            border.width: 1
            border.color: UiSettings.themeTextDim

            Label {
                id: chipLabel
                anchors.left: parent.left
                anchors.leftMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                text: modelData.organ + ": " + modelData.colour
                      + (modelData.mode === "steady" ? "" : "/" + modelData.mode)
                color: UiSettings.themeText
                font.pixelSize: 9
            }
            HoverButton {
                objectName: "lampChipRemove"
                anchors.right: parent.right
                anchors.rightMargin: 2
                anchors.verticalCenter: parent.verticalCenter
                width: 20
                height: 18
                text: "\u00d7"
                font.pixelSize: 9
                onClicked: devicesBlock.removeLampRule(modelData.key)
            }
        }
    }

    /// One state of the program: its name on the left, the lamps that answer it on the right, and the row where the
    /// next lamp is picked — the table reads as the list of everything that can happen (owner's design, 29.11).
    Component {
        id: lampEventDelegate

        Rectangle {
            required property string eventName
            required property int ruleCount
            required property int index
            width: parent.width
            height: content.height + 10
            color: index % 2 === 1 ? UiSettings.themeRaised : "transparent"
            border.width: 1
            border.color: UiSettings.themeTextDim

            Column {
                id: content
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.leftMargin: 4
                anchors.rightMargin: 4
                anchors.topMargin: 4
                spacing: 3

                Row {
                    width: parent.width
                    height: 22
                    Label {
                        width: content.width * 0.28
                        height: parent.height
                        verticalAlignment: Text.AlignVCenter
                        text: eventName
                        color: UiSettings.themeText
                        font.pixelSize: 9
                        elide: Text.ElideRight
                    }
                    Flow {
                        width: content.width * 0.72 - 8
                        spacing: 3
                        Repeater {
                            model: devicesBlock.rulesOf(eventName)
                            delegate: lampChipDelegate
                        }
                        Label {
                            visible: ruleCount === 0
                            height: 22
                            verticalAlignment: Text.AlignVCenter
                            text: qsTr("nothing yet")
                            color: UiSettings.themeTextDim
                            font.pixelSize: 9
                        }
                    }
                }
                Row {
                    width: parent.width
                    spacing: 4
                    ComboBox {
                        id: organPick
                        objectName: "lampOrgan_" + eventName
                        // Wide enough for a whole name: the lamp organs are deck-prefixed too.
                        width: content.width * 0.4
                        height: 24
                        font.pixelSize: 9
                        // A MIDI lamp may be an output organ that is not bound as an input: the field is editable for
                        // that family, and the candidates come from the profile's own lines.
                        editable: devicesBlock.chosenFamily() === "midi"
                        model: { devicesBlock.bindingsRevision; return devicesBlock.lampOrgansFor(); }
                        Component.onCompleted: {
                            const free = devicesBlock.freeOrganFor(eventName);
                            const organs = devicesBlock.lampOrgansFor();
                            currentIndex = Math.max(0, organs.indexOf(free));
                            if (editable) {
                                editText = free;
                            }
                        }
                    }
                    ComboBox {
                        id: colourPick
                        width: content.width * 0.18
                        height: 24
                        font.pixelSize: 9
                        model: devicesBlock.colourNames
                        currentIndex: Math.max(0, devicesBlock.colourNames.indexOf("green"))
                    }
                    ComboBox {
                        id: modePick
                        width: content.width * 0.16
                        height: 24
                        font.pixelSize: 9
                        model: devicesBlock.lampModes
                    }
                    HoverButton {
                        objectName: "lampAdd_" + eventName
                        width: 28
                        height: 24
                        text: "+"
                        font.pixelSize: 11
                        onClicked: {
                            const organ = organPick.editable ? organPick.editText : organPick.currentText;
                            devicesBlock.addLampFor(eventName, String(organ).trim(),
                                                    colourPick.currentText, modePick.currentText);
                        }
                    }
                    HoverButton {
                        objectName: "lampClear_" + eventName
                        width: 44
                        height: 24
                        text: qsTr("Clear")
                        font.pixelSize: 9
                        onClicked: devicesBlock.clearLampEvent(eventName)
                    }
                }
            }
        }
    }

    /// One line of the Lighting or Modes table: the preference's name, and the value the profile keeps for it.
    Component {
        id: settingRowDelegate

        Rectangle {
        required property var modelData
        required property int index
        property string settingKey: devicesBlock.familyPrefix() + "." + modelData.key
        height: 40
        width: parent.width
        color: index % 2 === 1 ? UiSettings.themeRaised : "transparent"
        border.width: 1
        border.color: UiSettings.themeTextDim

        Label {
            id: settingLabel
            anchors.left: parent.left
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width * 0.4
            text: modelData.label
            color: UiSettings.themeText
            font.pixelSize: 9
            elide: Text.ElideRight
        }

        // The picker's list depends on what the row chooses between: a colour, an effect, or the headphone button's
        // two behaviours.
        ComboBox {
            id: settingPick
            anchors.left: settingLabel.right
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width * 0.34
            visible: modelData.kind === "colour" || modelData.kind === "effect" || modelData.kind === "pfl"
            readonly property var names: modelData.kind === "colour" ? devicesBlock.colourNames
                                       : (modelData.kind === "effect" ? devicesBlock.effectNames : devicesBlock.pflNames)
            readonly property string current: devicesBlock.rowValue(modelData)
            model: names
            font.pixelSize: 9
            currentIndex: Math.max(0, names.indexOf(current))
            onActivated: devicesBlock.writeRow(modelData, names[index])
        }

        SpinBox {
            anchors.left: settingLabel.right
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width * 0.22
            visible: modelData.kind === "level"
            from: 0
            to: 127
            editable: true
            font.pixelSize: 9
            value: Number(devicesBlock.rowValue(modelData))
            onValueModified: devicesBlock.writeRow(modelData, value)
        }

        Switch {
            id: settingSwitch
            anchors.left: settingLabel.right
            anchors.leftMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            visible: modelData.kind === "switch"
            font.pixelSize: 9
            readonly property string current: devicesBlock.rowValue(modelData)
            // The profile spells a switch `on`/`off`; the engine's settings hold a boolean.
            checked: current === "on" || current === "true"
            onToggled: devicesBlock.writeRow(modelData, checked)
        }
    }
}
}
