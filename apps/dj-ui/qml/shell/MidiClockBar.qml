// The MIDI clock block between the two effect sections (DJP-SYNC-006): a labelled, bordered block
// like the FX sections, with its controls stacked: header, MASTER/SYNC, then the connection state.
// Shown only while the feature is enabled in the settings; the two buttons switch the role (pressing
// a lit one turns it off) and write the mode into the settings file.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import DjPlatform.Ui 1.0
import "../controls"
import "../decks"

Rectangle {
    id: block
    objectName: "midiClockBar"
    signal settingsAsked()

    readonly property var clock: Bridge.snapshot.midi_clock !== undefined && Bridge.snapshot.midi_clock !== null
                                 ? Bridge.snapshot.midi_clock : null
    readonly property bool offered: block.clock !== null && block.clock.enabled === true
    readonly property bool linkLeads: Bridge.snapshot.link !== undefined
                                     && Bridge.snapshot.link !== null
                                     && Bridge.snapshot.link.mode === "sync"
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
        const c = block.clock;
        const bpm = c.bpm !== undefined && c.bpm > 0 ? Number(c.bpm).toFixed(1) + " BPM" : "";
        if (c.mode === "master") {
            return c.state === "sending" ? "OUT " + bpm : "OUT —";
        }
        if (c.mode === "slave") {
            if (c.state === "locked") {
                return "IN " + bpm;
            }
            if (c.state === "coasting") {
                return "IN " + bpm + " · late";
            }
            if (c.state === "stopped") {
                return "IN stopped";
            }
            return "IN no clock";
        }
        return "off";
    }

    readonly property string stateHint: {
        if (!block.offered) {
            return "";
        }
        const c = block.clock;
        let text = "";
        if (c.mode === "master") {
            text = c.state === "sending"
                   ? qsTr("Sending MIDI clock to the output port; decks sync as usual.")
                   : qsTr("Master mode, no deck is playing a track with a beat grid.");
        } else if (c.mode === "slave") {
            text = qsTr("Following the incoming MIDI clock. Deck MASTER buttons are locked; deck SYNC buttons work as usual.");
        } else {
            text = qsTr("MIDI clock is off.");
        }
        if (c.jitter_ms !== undefined && c.jitter_ms > 0) {
            text += "\n" + qsTr("Jitter %1 ms").arg(Number(c.jitter_ms).toFixed(2));
        }
        if (c.gaps !== undefined && c.gaps > 0) {
            text += "\n" + qsTr("Missing ticks: %1").arg(c.gaps);
        }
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

        RowLayout {
            Layout.fillWidth: true
            Layout.preferredHeight: 28
            spacing: 4

            Text {
                objectName: "midiClockTitle"
                text: qsTr("MIDI Sync")
                color: UiSettings.themeTextDim
                font.pixelSize: 9
                font.letterSpacing: 1
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter
            }

            // The MIDI Sync badge from assets/midi_sync.svg; clicking it opens Settings → MIDI Sync.
            Item {
                objectName: "midiSyncButton"
                Layout.preferredWidth: 86
                Layout.preferredHeight: 25
                Image {
                    anchors.fill: parent
                    source: "midi_sync.svg"
                    fillMode: Image.PreserveAspectFit
                    sourceSize.width: 172
                    sourceSize.height: 50
                }
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: block.settingsAsked()
                }
                ToolTip.visible: buttonHover.hovered
                ToolTip.text: qsTr("MIDI Sync — open its settings")
                ToolTip.delay: 500
                HoverHandler { id: buttonHover }
            }
        }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: 4

            ToggleButton {
                objectName: "midiClockMaster"
                text: qsTr("MASTER")
                font.pixelSize: 8
                Layout.preferredWidth: 62
                Layout.preferredHeight: 18
                lit: block.clock !== null && block.clock.mode === "master"
                ToolTip.visible: hovered
                ToolTip.text: qsTr("Make this application the MIDI clock source: ticks, Start/Stop/Continue and song position go out; deck sync works as usual.")
                onClicked: Settings.set("engine:midi_clock.mode",
                                        block.clock !== null && block.clock.mode === "master" ? "off" : "master")
            }
            ToggleButton {
                objectName: "midiClockSync"
                text: qsTr("SYNC")
                font.pixelSize: 8
                Layout.preferredWidth: 50
                Layout.preferredHeight: 18
                enabled: !block.linkLeads
                lit: block.clock !== null && block.clock.mode === "slave"
                ToolTip.visible: hovered
                ToolTip.text: block.linkLeads
                              ? qsTr("Ableton Link already leads the decks: only one external clock source is allowed")
                              : qsTr("Follow the incoming MIDI clock: every deck with sync on follows it instead of a master deck; deck MASTER buttons are locked.")
                onClicked: Settings.set("engine:midi_clock.mode",
                                        block.clock !== null && block.clock.mode === "slave" ? "off" : "slave")
            }
        }

        Label {
            objectName: "midiClockState"
            text: block.stateText
            color: block.clock !== null && block.clock.mode === "slave"
                   ? (block.clock.state === "lost" ? UiSettings.themeWarning
                      : (block.clock.state === "locked" ? UiSettings.themeAccent : UiSettings.themeTextDim))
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
