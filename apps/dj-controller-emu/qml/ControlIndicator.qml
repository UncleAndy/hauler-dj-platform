import QtQuick
import QtQuick.Controls

// An indicator cell for an output address that has no matching input in the mapping. Its
// colour and brightness come from the last MIDI message the host sent to that address.
Item {
    id: root
    property string controlId: ""
    property string label: ""
    property string detail: ""
    property string address: ""
    property real value: 0
    property real lit: 0
    property string colour: "#262626"
    property bool hasOutput: true

    Rectangle {
        anchors.fill: parent
        radius: 6
        color: "#1b1b1b"
        border.width: 1
        border.color: root.lit > 0 ? root.colour : "#2e2e2e"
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
        id: led
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 4
        width: 34
        height: 34
        radius: width / 2
        color: root.lit > 0 ? root.colour : "#242424"
        border.width: 2
        border.color: root.lit > 0 ? "#ffffff" : "#3a3a3a"
        opacity: 0.35 + 0.65 * root.lit
    }

    Label {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 21
        text: root.lit > 0 ? Math.round(root.lit * 100) + "%" : "off"
        color: "#8a8a8a"
        font.pixelSize: 8
        font.family: "monospace"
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
}
