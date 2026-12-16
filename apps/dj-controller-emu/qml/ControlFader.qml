import QtQuick
import QtQuick.Controls

// A vertical fader for a CC (0..127), or a horizontal bipolar wheel for Pitch Bend
// (-8192..8191). Both keep their own value only as a view of the model; the model is the
// owner and every move goes through Emu.setValue().
Item {
    id: root
    property string controlId: ""
    property string label: ""
    property string detail: ""
    property string address: ""
    property real value: 0
    property real lit: 0
    property string colour: "#262626"
    property bool hasInput: true
    property bool hasOutput: false
    property bool bipolar: false

    readonly property real normalized: bipolar
                                         ? (value + 8192) / 16383
                                         : Math.max(0, Math.min(1, value / 127))
    readonly property real minimum: bipolar ? -8192 : 0
    readonly property real maximum: bipolar ? 8191 : 127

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

    Item {
        id: trackArea
        visible: !root.bipolar
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 5
        width: 28
        height: 66

        Rectangle {
            anchors.fill: parent
            radius: 4
            color: "#101010"
            border.width: 1
            border.color: "#3a3a3a"
        }
        Rectangle {
            x: 3
            width: parent.width - 6
            height: 10
            radius: 3
            y: (1 - root.normalized) * (parent.height - height)
            color: root.hasInput ? "#5090f0" : "#555555"
        }
    }

    Item {
        id: wheelArea
        visible: root.bipolar
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 4
        width: 108
        height: 30

        Rectangle {
            anchors.fill: parent
            radius: 5
            color: "#101010"
            border.width: 1
            border.color: "#3a3a3a"
        }
        Rectangle {
            width: 6
            height: parent.height - 6
            radius: 2
            x: 3 + root.normalized * (parent.width - width - 6)
            y: 3
            color: root.hasInput ? "#5090f0" : "#555555"
        }
        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.verticalCenter: parent.verticalCenter
            width: 1
            height: parent.height
            color: "#555555"
        }
    }

    Label {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 22
        text: root.bipolar ? Math.round(root.value) : Math.round(root.value)
        color: "#c8c8c8"
        font.pixelSize: 10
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

    MouseArea {
        anchors.fill: parent
        enabled: root.hasInput
        onPressed: function (mouse) {
            updateFromMouse(mouse)
        }
        onPositionChanged: function (mouse) {
            if (pressed) {
                updateFromMouse(mouse)
            }
        }
        function updateFromMouse(mouse) {
            const norm = root.bipolar
                         ? Math.max(0, Math.min(1, mouse.x / root.width))
                         : Math.max(0, Math.min(1, 1 - mouse.y / root.height))
            const raw = root.minimum + norm * (root.maximum - root.minimum)
            Emu.setValue(root.controlId, Math.round(raw))
        }
    }
}
