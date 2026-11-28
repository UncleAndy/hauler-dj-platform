import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// The registered-controllers block of the Settings window: who is registered, what profile each uses, and the
// add / remove / re-profile verbs.
//
// The devices list is config and the controller's own command line is its one writer (the same rule the profile files
// live by): this panel only routes the same words a person types (`--device …`, `--profile …`), so a window edit and
// a command-line edit can never disagree about the same file.
Rectangle {
    id: devicesBlock
    objectName: "devicesBlock"
    color: UiSettings.themeRaised
    border.color: UiSettings.themeTextDim
    border.width: 1
    radius: 3

    // "name|family|profile", as the model reads it from `dj-controller --device list`.
    property var rows: []
    property int chosen: -1

    Component.onCompleted: {
        devicesBlock.refresh();
        // Pick the first registered controller so the profile list and the layout table are never empty waiting
        // for a click the window has not told the DJ about (owner's report, 28.11: "не вижу списка профилей").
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
        rows = Settings.deviceDetails();
    }

    function chosenParts() {
        if (devicesBlock.chosen < 0 || devicesBlock.chosen >= rows.length) {
            return [];
        }
        return String(rows[devicesBlock.chosen]).split("|");
    }

    function selectedFamily() {
        const parts = devicesBlock.chosenParts();
        return parts.length > 1 ? parts[1] : "";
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
        text: qsTr("Registered controllers")
        color: UiSettings.themeText
        font.pixelSize: 11
        font.bold: true
    }

    ListView {
        id: deviceList
        objectName: "deviceRows"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: blockTitle.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 96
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

            Label {
                anchors.left: parent.left
                anchors.leftMargin: 4
                anchors.verticalCenter: parent.verticalCenter
                text: {
                    const parts = String(modelData).split("|");
                    const profile = parts.length > 2 ? parts[2] : "";
                    return parts[0] + qsTr("  ·  ") + parts[1] + qsTr("  ·  profile ") + profile;
                }
                color: UiSettings.themeText
                font.pixelSize: 10
                elide: Text.ElideRight
            }

            MouseArea {
                anchors.fill: parent
                onClicked: {
                    devicesBlock.chosen = index;
                    const parts = String(modelData).split("|");
                    if (parts.length > 1) {
                        Settings.chooseDevice(parts[1]);
                    }
                }
            }
        }
    }

    // The add row: a new controller is a name + a family (+ optionally a starting profile).
    Row {
        id: addRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: deviceList.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 24
        spacing: 4

        TextField {
            id: addName
            objectName: "deviceAddName"
            width: 140
            height: parent.height
            font.pixelSize: 11
            placeholderText: qsTr("name")
        }
        ComboBox {
            id: addFamily
            objectName: "deviceAddFamily"
            width: 90
            height: parent.height
            font.pixelSize: 11
            model: ["s4mk3", "z1", "f1", "x1"]
        }
        ComboBox {
            id: addProfile
            objectName: "deviceAddProfile"
            width: 110
            height: parent.height
            font.pixelSize: 11
            model: ["default"]
        }
        Button {
            id: addButton
            objectName: "deviceAddButton"
            height: parent.height
            text: qsTr("Add")
            font.pixelSize: 10
            padding: 3
            onClicked: {
                const ok = Settings.addDevice(addName.text.trim(), addFamily.currentText, addProfile.currentText);
                addName.text = "";
                devicesBlock.chosen = -1;
                addProfile.model = ["default"];
                devicesBlock.refresh();
            }
        }
    }

    // The verbs over the chosen controller: the profile it uses (picked from the family's list), or dropping it.
    Row {
        id: verbsRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: addRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 24
        spacing: 4

        Label {
            height: parent.height
            verticalAlignment: Text.AlignVCenter
            text: qsTr("Profile of this controller:")
            color: UiSettings.themeText
            font.pixelSize: 10
        }
        ComboBox {
            id: profilePick
            objectName: "deviceProfilePick"
            width: 150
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
                    devicesBlock.refresh();
                }
            }
        }
        Button {
            objectName: "deviceRemoveButton"
            height: parent.height
            text: qsTr("Remove")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0
            onClicked: {
                const parts = devicesBlock.chosenParts();
                if (parts.length) {
                    Settings.removeDevice(parts[0]);
                    Settings.chooseDevice("");
                    devicesBlock.chosen = -1;
                    devicesBlock.refresh();
                }
            }
        }
    }

    // The profile verbs: copy the chosen profile to a new name, or drop a profile file.
    Row {
        id: profileRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: verbsRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 6
        height: 24
        spacing: 4

        TextField {
            id: copyName
            objectName: "profileNewName"
            width: 140
            height: parent.height
            font.pixelSize: 11
            placeholderText: qsTr("copy to…")
        }
        Button {
            objectName: "profileCopyButton"
            height: parent.height
            text: qsTr("Copy profile")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0
            onClicked: {
                const parts = devicesBlock.chosenParts();
                const from = profilePick.currentText;
                if (parts.length && from !== "" && copyName.text.trim() !== "") {
                    Settings.copyProfile(parts[1], from, copyName.text.trim());
                    copyName.text = "";
                }
            }
        }
        Button {
            objectName: "profileRemoveButton"
            height: parent.height
            text: qsTr("Delete profile")
            font.pixelSize: 10
            padding: 3
            enabled: devicesBlock.chosen >= 0
            onClicked: {
                const parts = devicesBlock.chosenParts();
                const from = profilePick.currentText;
                if (parts.length && from !== "" && from !== "default") {
                    Settings.removeProfile(parts[1], from);
                    devicesBlock.refresh();
                }
            }
        }
    }

    // The layout of the chosen profile: what each organ asks for, as the file says it. The set of these rows is what
    // differs between families — an F1 lists its pads and knobs, an S4 will list its own organs once its layout is a
    // profile too.
    Item {
        id: layoutRow
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: profileRow.bottom
        anchors.leftMargin: 8
        anchors.rightMargin: 8
        anchors.topMargin: 8
        height: 130

        Label {
            id: layoutTitle
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            height: 14
            text: {
                const parts = devicesBlock.chosenParts();
                return parts.length > 2
                        ? qsTr("Layout of profile ") + parts[2] + " (" + parts[1] + ")"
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
                if (parts.length < 3) {
                    return [];
                }
                return Settings.bindingRows(parts[1], parts[2]);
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
