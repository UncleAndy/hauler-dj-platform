// The Ableton Link block in the strip above the decks (D15): a labelled, bordered block like the FX
// sections, with its controls stacked: header (title and the official Ableton Link button), then
// MASTER/SYNC, then the connection state. The button art comes from the SDK (enabled/disabled),
// unedited; clicking it opens Settings → Ableton Link.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import DjPlatform.Ui 1.0
import "../controls"
import "../decks"

Rectangle {
    id: block
    objectName: "abletonLinkBar"
    signal settingsAsked()

    readonly property var link: Bridge.snapshot.link !== undefined && Bridge.snapshot.link !== null
                               ? Bridge.snapshot.link : null
    readonly property bool offered: block.link !== null && block.link.enabled === true
    readonly property bool active: block.link !== null && block.link.mode !== "off"
    readonly property bool peers: block.link !== null && block.link.peers > 0
    readonly property bool midiLeads: Bridge.snapshot.midi_clock !== undefined
                                     && Bridge.snapshot.midi_clock !== null
                                     && Bridge.snapshot.midi_clock.mode === "slave"
    visible: block.offered
    color: UiSettings.themeSurface
    radius: 3
    border.width: 1
    border.color: UiSettings.themeBorder
    implicitWidth: 184
    implicitHeight: column.implicitHeight + 10

    readonly property string stateText: {
        if (!block.offered) {
            return "";
        }
        const c = block.link;
        const bpm = c.bpm !== undefined && c.bpm > 0 ? Number(c.bpm).toFixed(1) + " BPM" : "";
        const count = (c.peers !== undefined ? Number(c.peers) : 0) + " peers";
        if (c.mode === "master") {
            return c.state === "sending" ? "OUT " + bpm + " · " + count : "OUT —";
        }
        if (c.mode === "sync") {
            if (c.state === "locked") {
                return "IN " + bpm + " · " + count;
            }
            if (c.state === "stopped") {
                return "IN stopped";
            }
            return "LINK no session";
        }
        return "off";
    }

    readonly property string stateHint: {
        if (!block.offered) {
            return "";
        }
        const c = block.link;
        let text = c.mode === "master"
                   ? qsTr("Ableton Link master: this application publishes the leader's tempo and beat.")
                   : (c.mode === "sync"
                      ? qsTr("Ableton Link sync: the incoming Link session leads every deck with sync on; deck MASTER buttons are locked.")
                      : qsTr("Ableton Link is off."));
        if (c.error !== undefined && c.error.length > 0) {
            text += "\n" + c.error;
        }
        return text;
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 5
        spacing: 2

        Item {
            Layout.fillWidth: true
            Layout.preferredHeight: 28

            // The official Link button art already says "Link": the header is the word "Ableton" beside it.
            RowLayout {
                anchors.centerIn: parent
                spacing: 2

                Text {
                    objectName: "abletonLinkTitle"
                    text: qsTr("Ableton")
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                    font.letterSpacing: 1
                    Layout.alignment: Qt.AlignVCenter
                }

                // Official Ableton Link button: the enabled/disabled art comes from the SDK and is not redrawn.
                Item {
                    objectName: "abletonLinkButton"
                    Layout.preferredWidth: 28
                    Layout.preferredHeight: 28
                Image {
                    anchors.fill: parent
                    source: block.active ? "ableton_link_button_enabled.png"
                                         : "ableton_link_button_disabled.png"
                    fillMode: Image.PreserveAspectFit
                    sourceSize.width: 56
                    sourceSize.height: 56
                }
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: block.settingsAsked()
                }
                ToolTip.visible: buttonHover.hovered
                ToolTip.text: qsTr("Ableton Link — open its settings")
                    ToolTip.delay: 500
                    HoverHandler { id: buttonHover }
                }
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: 4

            ToggleButton {
                objectName: "abletonLinkMaster"
                text: qsTr("MASTER")
                font.pixelSize: 8
                Layout.preferredWidth: 62
                Layout.preferredHeight: 18
                lit: block.link !== null && block.link.mode === "master"
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Publish this application's leader tempo and beat into the Link session; deck sync works as usual.")
                onClicked: Settings.set("engine:link.mode",
                                        block.link !== null && block.link.mode === "master" ? "off" : "master")
            }

            ToggleButton {
                objectName: "abletonLinkSync"
                text: qsTr("SYNC")
                font.pixelSize: 8
                Layout.preferredWidth: 50
                Layout.preferredHeight: 18
                enabled: !block.midiLeads
                lit: block.link !== null && block.link.mode === "sync"
                ToolTip.visible: hovered
                ToolTip.text: block.midiLeads
                              ? qsTr("MIDI clock already leads the decks: only one external clock source is allowed")
                              : qsTr("Follow the incoming Ableton Link session: every deck with sync on follows it; deck MASTER buttons are locked.")
                onClicked: Settings.set("engine:link.mode",
                                        block.link !== null && block.link.mode === "sync" ? "off" : "sync")
            }
        }

        Label {
            objectName: "abletonLinkState"
            text: block.stateText
            color: block.link !== null && block.link.mode === "sync"
                   ? (block.link.state === "lost" ? UiSettings.themeWarning
                      : (block.link.state === "locked" ? UiSettings.themeAccent : UiSettings.themeTextDim))
                   : UiSettings.themeTextDim
            font.pixelSize: 9
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            HoverHandler { id: stateHover }
            ToolTip.visible: stateHover.hovered && block.stateHint !== ""
            ToolTip.text: block.stateHint
            ToolTip.delay: 400
            ToolTip.timeout: 12000
        }
    }
}
