import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// The controllers block of the Settings window, as the owner described it on 28.11:
//
//   * the first list is the DISCOVERED controllers — not a global "Use a DJ controller" switch;
//   * using a controller is switched PER controller, right in its row, off by default;
//   * a controller configured before but not plugged in now is still visible, status "Absent", its Use switch
//     locked;
//   * the list has NO add / remove buttons — only the columns "Name | Status | Use";
//   * statuses are Absent / Present / In use, in English.
//
// The controller's command line is the one writer of the config and the profile files (the same rule the profile
// files live by); this panel only routes its words (`--devices`, `--device set-enabled`, `--device add`), so a
// window edit and a command-line edit can never disagree about the same file. Who is plugged in is the command
// line's knowledge: `--devices` merges the config with the HID nodes and answers in "name|family|phys|status|on|profile"
// rows, plus one row per node nobody claimed (name empty, family filled — that is how a fresh controller appears).
Rectangle {
    id: devicesBlock
    objectName: "devicesBlock"
    color: UiSettings.themeRaised
    border.color: UiSettings.themeTextDim
    border.width: 1
    radius: 3

    // "name|family|phys|status|enabled|profile" rows, as read from `dj-controller --devices`.
    property var rows: []
    property int chosen: -1

    Component.onCompleted: {
        devicesBlock.refresh();
        // Pick the first controller so the profile list and the layout table are never empty waiting for a click
        // the window has not told the DJ about (owner's report, 28.11: "не вижу списка профилей").
        if (rows.length > 0) {
            devicesBlock.chosen = 0;
            const parts = String(rows[0]).split("|");
            if (parts.length > 1) {
                Settings.chooseDevice(parts[1]);
            }
        }
    }

    // The controller's command line is a process: the answers are re-read by hand, never bound reactively.
    function refresh() {
        rows = Settings.controllerStatus();
        devicesBlock.reloadEditor();
    }

    function chosenParts() {
        if (devicesBlock.chosen < 0 || devicesBlock.chosen >= rows.length) {
            return [];
        }
        return String(rows[devicesBlock.chosen]).split("|");
    }

    // The profile the chosen controller uses ("" when nothing is chosen): what Save and Delete must know.
    function chosenProfile() {
        const parts = devicesBlock.chosenParts();
        return parts.length > 5 ? parts[5] : "";
    }

    // A fresh node has no name yet: the Use switch turns it into a configured device under the family's own name
    // (a second f1 becomes f1-2, and so on).
    function autoName(family) {
        const taken = [];
        for (const row of rows) {
            const parts = String(row).split("|");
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
        if (parts[0] !== "") {
            Settings.setDeviceEnabled(parts[0], checked);
        } else if (checked) {
            const name = devicesBlock.autoName(parts[1]);
            Settings.addDevice(name, parts[1], "default", parts[2] === "-" ? "" : parts[2]);
        }
        devicesBlock.refresh();
    }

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

    // The three columns of the table, as the owner drew them: Name | Status | Use.
    Row {
        id: headerRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: blockTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 16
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
        Label {
            width: parent.width * 0.30
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            text: qsTr("Status")
            color: UiSettings.themeTextDim
            font.pixelSize: 10
            font.bold: true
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
        anchors.rightMargin: 8
        anchors.topMargin: 4
        height: 132
        visible: rows.length > 0
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        model: rows
        currentIndex: devicesBlock.chosen

        delegate: Rectangle {
            required property var modelData
            required property int index
            height: 22
            width: deviceList.width
            color: deviceList.currentIndex === index ? UiSettings.themeAccentDim
                                                      : (index % 2 === 0 ? UiSettings.themeBackground
                                                                         : UiSettings.themeRaised)
            border.color: UiSettings.themeTextDim
            border.width: 1

            readonly property var parts: String(modelData).split("|")
            readonly property bool absent: parts.length > 3 && String(parts[3]) === "Absent"

            Label {
                width: parent.width * 0.48
                height: parent.height
                anchors.left: parent.left
                anchors.leftMargin: 4
                verticalAlignment: Text.AlignVCenter
                text: parts.length > 1 && parts[0] !== "" ? parts[0] : qsTr("(new) ") + parts[1]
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
                text: parts.length > 3 ? parts[3] : ""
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
                checked: parts.length > 4 && String(parts[4]) === "on"
                enabled: !parent.absent
                onToggled: devicesBlock.useToggled(checked, parts)
            }

            MouseArea {
                anchors.fill: parent
                anchors.rightMargin: parent.width * 0.22
                onClicked: {
                    devicesBlock.chosen = index;
                    if (parts.length > 1) {
                        Settings.chooseDevice(parts[1]);
                    }
                    devicesBlock.reloadEditor();
                }
            }
        }
    }

    // The profile manager, as the owner drew it on 28.11: the chosen profile is this controller's working profile
    // (the pick applies it right away), and New / Copy / Save / Delete live beside it. The built-in "default"
    // profile is compiled in: Save and Delete are locked while it is the one picked.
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
            width: 110
            height: parent.height
            font.pixelSize: 11
            enabled: devicesBlock.chosen >= 0
            model: {
                const parts = devicesBlock.chosenParts();
                return parts.length ? Settings.profilesOf(parts[1]) : [];
            }
            onActivated: {
                const parts = devicesBlock.chosenParts();
                if (parts.length) {
                    Settings.setDeviceProfile(parts[0], currentText === "default" ? "" : currentText);
                }
                devicesBlock.reloadEditor();
            }
        }
        TextField {
            id: newName
            objectName: "profileNewName"
            width: 90
            height: parent.height
            font.pixelSize: 10
            placeholderText: qsTr("new name…")
        }
        Button {
            objectName: "profileNewButton"
            height: parent.height
            text: qsTr("New")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0 && newName.text.trim() !== ""
            onClicked: {
                const parts = devicesBlock.chosenParts();
                const name = newName.text.trim();
                if (parts.length && Settings.createProfile(parts[1], name)) {
                    newName.text = "";
                    devicesBlock.refresh();
                    // A fresh profile is empty: point the controller at it so the layout table below shows it.
                    Settings.setDeviceProfile(parts[0], name === "default" ? "" : name);
                }
            }
        }
        Button {
            objectName: "profileCopyButton"
            height: parent.height
            text: qsTr("Copy")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0 && newName.text.trim() !== ""
            onClicked: {
                const parts = devicesBlock.chosenParts();
                const from = parts[5] || "default";
                const to = newName.text.trim();
                if (parts.length && Settings.copyProfile(parts[1], from, to)) {
                    newName.text = "";
                    devicesBlock.refresh();
                }
            }
        }
        Button {
            objectName: "profileSaveButton"
            height: parent.height
            text: qsTr("Save")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0 && devicesBlock.chosenProfile() !== "default"
            onClicked: {
                const parts = devicesBlock.chosenParts();
                if (parts.length < 6) {
                    return;
                }
                const profile = parts[5];
                const rows = Settings.bindingRows(parts[1], profile);
                if (Settings.saveProfile(parts[1], profile, rows)) {
                    devicesBlock.refresh();
                }
            }
        }
        Button {
            objectName: "profileDeleteButton"
            height: parent.height
            text: qsTr("Delete")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0 && devicesBlock.chosenProfile() !== "default"
            onClicked: {
                const parts = devicesBlock.chosenParts();
                const profile = parts[5];
                if (parts.length && profile !== "default"
                        && Settings.removeProfile(parts[1], profile)) {
                    // Never leave the controller pointing at a profile that no longer exists.
                    Settings.setDeviceProfile(parts[0], "");
                    devicesBlock.refresh();
                }
            }
        }
    }

    // The bindings editor, as the owner drew it on 28.11: two tables (Buttons — presses, Sliders — knobs and
    // faders), each a row per organ with columns Action | Organ | Detect | Clear. Shift is part of the organ's name
    // (a press with Shift down is a different binding: "Shift + grid1"); the choice of organs belongs to the
    // controller's family, so Z1/X1 plug into the same editor with their own list once profiled.
    function keyFor(organText, shift) {
        return "f1." + (shift ? "shift+" : "") + organText;
    }

    // The actions are the closed vocabulary of the profile files (crates/dj-controller-core/src/actions.rs): the
    // editor shows the same spellings the service parses, and a typo cannot hide in a menu.
    property var pushActions: [
        "", "deck_a.play", "deck_b.play", "deck_c.play", "deck_d.play",
        "deck_a.hotcue_1", "deck_a.hotcue_2", "deck_a.hotcue_3", "deck_a.hotcue_4",
        "deck_a.hotcue_5", "deck_a.hotcue_6", "deck_a.hotcue_7", "deck_a.hotcue_8",
        "deck_b.hotcue_1", "deck_b.hotcue_2", "deck_b.hotcue_3", "deck_b.hotcue_4",
        "deck_b.hotcue_5", "deck_b.hotcue_6", "deck_b.hotcue_7", "deck_b.hotcue_8",
        "deck_c.hotcue_1", "deck_c.hotcue_2", "deck_c.hotcue_3", "deck_c.hotcue_4",
        "deck_c.hotcue_5", "deck_c.hotcue_6", "deck_c.hotcue_7", "deck_c.hotcue_8",
        "deck_d.hotcue_1", "deck_d.hotcue_2", "deck_d.hotcue_3", "deck_d.hotcue_4",
        "deck_d.hotcue_5", "deck_d.hotcue_6", "deck_d.hotcue_7", "deck_d.hotcue_8",
        "browser_show"]
    property var slideActions: [
        "", "channel_fader_a", "channel_fader_b", "channel_fader_c", "channel_fader_d",
        "cue_gain", "cue_mix", "master_gain", "browser_step"]

    // The organs of the F1 (grid = pads, play = the bottom keys, select_push = the encoder's push; the sliders are
    // the four faders, the four knobs and the encoder itself). Shift variants come right after the plain ones.
    property var pushOrgans: {
        const list = [];
        for (let i = 1; i <= 16; i += 1) { list.push("grid" + i); }
        for (let i = 1; i <= 4; i += 1) { list.push("play" + i); }
        list.push("select_push");
        return list;
    }
    property var slideOrgans: ["fader1", "fader2", "fader3", "fader4",
                               "knob1", "knob2", "knob3", "knob4", "encoder"]

    // organ -> action, as the profile file thinks of it ("" = no binding). Unknown organs a profile may carry are
    // kept as-is: the editor only rewrites the rows it shows.
    property var editorBindings: ({})

    // What an organ row should look like without the f1. prefix: "grid1", "Shift + grid3", …
    function organLabel(organ, shift) {
        return (shift ? "Shift + " : "") + organ;
    }

    // The organ column shows every organ of the section, plain and shift-based, so a binding can move to another
    // organ without typing. "grid1|Shift + grid1|…"
    function organChoices(organs) {
        const list = [];
        for (const organ of organs) {
            list.push(organ);
            list.push("Shift + " + organ);
        }
        return list;
    }

    function indexOfValue(combo, value) {
        for (let i = 0; i < combo.count; i += 1) {
            if (combo.textAt(i) === value) {
                return i;
            }
        }
        return -1;
    }

    // The editor is re-read by hand when the controller or its profile changes; the window never binds rows to a
    // process's answer.
    function reloadEditor() {
        devicesBlock.editorBindings = {};
        const parts = devicesBlock.chosenParts();
        if (parts.length < 6 || parts[5] === "") {
            for (const list of [buttonsView, slidersView]) {
                for (let i = 0; i < list.count; i += 1) {
                    const row = list.itemAtIndex(i);
                    if (row) {
                        row.resetRow();
                    }
                }
            }
            return;
        }
        const rows = Settings.bindingRows(parts[1], parts[5]);
        for (const row of rows) {
            const eq = String(row).indexOf("=");
            if (eq > 0) {
                devicesBlock.editorBindings[String(row).slice(0, eq).trim()] = String(row).slice(eq + 1).trim();
            }
        }
        // Apply the loaded bindings to the rows.
        for (let i = 0; i < buttonsView.count; i += 1) {
            const row = buttonsView.itemAtIndex(i);
            if (row) {
                row.applyFrom(devicesBlock.editorBindings);
            }
        }
        for (let i = 0; i < slidersView.count; i += 1) {
            const row = slidersView.itemAtIndex(i);
            if (row) {
                row.applyFrom(devicesBlock.editorBindings);
            }
        }
    }

    // The rows the Save button writes: "organ = action" for every non-empty binding of the editor.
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

    function sectionTitle(text) {
        return text;
    }

    Component {
        id: bindingRowDelegate

        Rectangle {
            property string organText: ""
            property string section: "buttons"    // "buttons" | "sliders"
            property bool shift: false
            property int rowIndex: 0
            height: 24
            width: ListView.view.width
            color: rowIndex % 2 === 0 ? "transparent" : UiSettings.themeRaised
            border.color: "transparent"

            readonly property string rowKey: devicesBlock.keyFor(organText, shift)
            property string currentAction: ""

            function resetRow() {
                currentAction = "";
                actionCombo.currentIndex = 0;
                organCombo.currentIndex = indexOfValue(organCombo, devicesBlock.organLabel(organText, shift));
            }

            function applyFrom(bindings) {
                const value = bindings[devicesBlock.keyFor(organText, shift)] || "";
                currentAction = value;
                let idx = indexOfValue(actionCombo, value);
                actionCombo.currentIndex = idx < 0 ? 0 : idx;
                organCombo.currentIndex = indexOfValue(organCombo, devicesBlock.organLabel(organText, shift));
            }

            Row {
                anchors.fill: parent
                spacing: 4

                ComboBox {
                    id: actionCombo
                    objectName: "editAction"
                    width: parent.width * 0.44
                    height: parent.height - 4
                    anchors.verticalCenter: parent.verticalCenter
                    font.pixelSize: 9
                    model: section === "buttons" ? devicesBlock.pushActions : devicesBlock.slideActions
                    onActivated: {
                        const value = currentText;
                        devicesBlock.editorBindings[rowKey] = value;
                    }
                    Component.onCompleted: {
                        applyFrom(devicesBlock.editorBindings);
                    }
                }
                ComboBox {
                    id: organCombo
                    objectName: "editOrgan"
                    width: parent.width * 0.30
                    height: parent.height - 4
                    anchors.verticalCenter: parent.verticalCenter
                    font.pixelSize: 9
                    model: {
                        const organs = section === "buttons" ? devicesBlock.pushOrgans : devicesBlock.slideOrgans;
                        return devicesBlock.organChoices(organs);
                    }
                    onActivated: {
                        // Moving a binding to another organ: drop the old key, keep the action under the new one.
                        const oldKey = rowKey;
                        const label = currentText;
                        const newKey = "f1." + label.replace("Shift + ", "shift+");
                        const action = devicesBlock.editorBindings[oldKey] || "";
                        delete devicesBlock.editorBindings[oldKey];
                        devicesBlock.editorBindings[newKey] = action;
                        organText = label.startsWith("Shift + ") ? label.slice(8) : label;
                        shift = label.startsWith("Shift + ");
                        resetRow();
                    }
                }
                Button {
                    objectName: "editDetect"
                    width: parent.width * 0.13
                    height: parent.height - 4
                    anchors.verticalCenter: parent.verticalCenter
                    text: qsTr("Detect")
                    font.pixelSize: 8
                    padding: 2
                    onClicked: {
                        const organ = Settings.detectOrgan();
                        if (organ === "") {
                            return;
                        }
                        // detected = "f1.grid5" (or "f1.shift+…") — the row takes that organ.
                        let label = organ;
                        if (label.startsWith("f1.")) {
                            label = label.slice(3);
                        }
                        organText = label.startsWith("shift+") ? label.slice(6) : label;
                        shift = label.startsWith("shift+");
                        organCombo.currentIndex = devicesBlock.indexOfValue(organCombo,
                            devicesBlock.organLabel(organText, shift));
                        if (organCombo.currentIndex < 0) {
                            // An organ of the other table was detected: leave the row alone.
                            organText = rowKey.slice(rowKey.indexOf("+") + 1);
                            shift = rowKey.indexOf("shift+") >= 0;
                        }
                    }
                }
                Button {
                    objectName: "editClear"
                    width: parent.width * 0.13
                    height: parent.height - 4
                    anchors.verticalCenter: parent.verticalCenter
                    text: qsTr("Clear")
                    font.pixelSize: 8
                    padding: 2
                    onClicked: {
                        devicesBlock.editorBindings[rowKey] = "";
                        actionCombo.currentIndex = 0;
                    }
                }
            }
        }
    }

    // --- the two tables ---------------------------------------------------------
    Row {
        id: bindingsHead
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: verbsRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 8
        height: 14
        spacing: 4
        Label {
            width: parent.width * 0.44
            text: qsTr("Action")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            font.bold: true
        }
        Label {
            width: parent.width * 0.30
            text: qsTr("Organ")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            font.bold: true
        }
        Label {
            width: parent.width * 0.26
            text: qsTr("Detect / Clear")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            font.bold: true
        }
    }

    Label {
        id: buttonsTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: bindingsHead.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: sectionTitle(qsTr("Buttons"))
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    ListView {
        id: buttonsView
        objectName: "editorButtons"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: buttonsTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 2
        height: 148
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        model: {
            const list = [];
            for (let i = 0; i < devicesBlock.pushOrgans.length; i += 1) {
                const organ = devicesBlock.pushOrgans[i];
                list.push({ organText: organ, shift: false, section: "buttons", rowIndex: i * 2 });
                list.push({ organText: organ, shift: true, section: "buttons", rowIndex: i * 2 + 1 });
            }
            return list;
        }
        delegate: bindingRowDelegate
    }

    Label {
        id: slidersTitle
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: buttonsView.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 14
        text: sectionTitle(qsTr("Sliders"))
        color: UiSettings.themeText
        font.pixelSize: 10
        font.bold: true
    }
    ListView {
        id: slidersView
        objectName: "editorSliders"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: slidersTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 2
        height: 84
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        ScrollBar.vertical: ScrollBar {}
        model: {
            const list = [];
            for (let i = 0; i < devicesBlock.slideOrgans.length; i += 1) {
                const organ = devicesBlock.slideOrgans[i];
                list.push({ organText: organ, shift: false, section: "sliders", rowIndex: i * 2 });
                list.push({ organText: organ, shift: true, section: "sliders", rowIndex: i * 2 + 1 });
            }
            return list;
        }
        delegate: bindingRowDelegate
    }

}
