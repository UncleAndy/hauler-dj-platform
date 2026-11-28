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

    // The layout of the chosen profile: what each organ asks for, as the file says it. The set of these rows is what
    // differs between families — an F1 lists its pads and knobs, an S4 will list its own organs once its layout is a
    // profile too. An editable table (Buttons / Sliders, Clear / Detect) is the next step (7d.3).
    Item {
        id: layoutRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: verbsRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 8
        height: 150

        Label {
            id: layoutTitle
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: 14
            text: {
                const parts = devicesBlock.chosenParts();
                return parts.length > 5
                        ? qsTr("Layout of profile ") + parts[5] + " (" + parts[1] + ")"
                        : qsTr("Layout of the chosen profile");
            }
            color: UiSettings.themeText
            font.pixelSize: 10
            font.bold: true
        }

        Label {
            id: layoutHint
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: layoutTitle.bottom
            anchors.topMargin: 2
            height: 14
            text: qsTr("pick a controller above to see its profile's layout here")
            visible: devicesBlock.chosen < 0
            color: UiSettings.themeTextDim
            font.pixelSize: 10
        }

        ListView {
            id: bindingList
            objectName: "bindingRows"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: layoutHint.bottom
            anchors.bottom: parent.bottom
            anchors.topMargin: 4
            anchors.bottomMargin: 2
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {}
            // Re-read whenever the picked controller (or its profile choice) changes: the value depends on the pick.
            model: {
                const parts = devicesBlock.chosenParts();
                if (parts.length < 6 || parts[5] === "") {
                    return [];
                }
                return Settings.bindingRows(parts[1], parts[5]);
            }

            delegate: Rectangle {
                required property var modelData
                required property int index
                height: 18
                width: bindingList.width
                color: index % 2 === 0 ? "transparent" : UiSettings.themeRaised
                border.color: "transparent"

                Label {
                    anchors.left: parent.left
                    anchors.leftMargin: 2
                    anchors.verticalCenter: parent.verticalCenter
                    text: String(modelData)
                    color: UiSettings.themeText
                    font.pixelSize: 10
                    elide: Text.ElideRight
                }
            }
        }
    }
}
