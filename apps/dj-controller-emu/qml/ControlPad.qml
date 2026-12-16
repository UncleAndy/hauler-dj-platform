import QtQuick
import QtQuick.Controls

// One push button (Note / Program Change / CC switch). Press sends the down edge, release
// sends the up edge; the face reflects the mapping's LED state when the host answers.
Item {
    id: root
    property string controlId: ""
    property string label: ""
    property string detail: ""
    property string address: ""
    property real value: 0
    property bool pressed: false
    property real lit: 0
    property string colour: "#262626"
    property bool hasInput: true
    property bool hasOutput: false

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: "#1b1b1b"
        border.width: 1
        border.color: root.pressed ? "#5090f0" : (root.lit > 0 ? root.colour : "#2e2e2e")
    }

    Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 7
        text: root.label
        color: "#e6e6e6"
        font.pixelSize: 11
        elide: Text.ElideRight
    }

    Rectangle {
        id: face
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 4
        width: 58
        height: 44
        radius: 8
        color: root.pressed ? "#5090f0"
               : root.lit > 0 ? root.colour
               : "#262626"
        border.width: 1
        border.color: root.lit > 0 ? "#ffffff" : "#3a3a3a"
        opacity: root.hasInput ? 1.0 : 0.85

        Label {
            anchors.centerIn: parent
            visible: root.hasOutput && root.lit > 0
            text: "LED"
            color: "#101010"
            font.pixelSize: 9
            font.bold: true
        }
    }

    Label {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 6
        text: root.address
        color: "#6f7a82"
        font.pixelSize: 8
        font.family: "monospace"
        elide: Text.ElideRight
    }

    MouseArea {
        anchors.fill: parent
        enabled: root.hasInput
        onPressed: function (mouse) {
            Emu.press(root.controlId, true)
        }
        onReleased: function (mouse) {
            Emu.press(root.controlId, false)
        }
        onCanceled: {
            Emu.press(root.controlId, false)
        }
    }
}
