import QtQuick
import QtQuick.Controls

// One rotary control bound to a CC. Dragging vertically moves the 7-bit value; the mouse wheel
// nudges it one step at a time; a double click returns it to zero.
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
    property real dragStartValue: 0
    property real dragStartY: 0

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
        id: dial
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 4
        width: 54
        height: 54

        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: "#242424"
            border.width: 2
            border.color: root.lit > 0 ? root.colour : "#4a4a4a"
        }
        Rectangle {
            width: 3
            height: 18
            radius: 1.5
            color: "#f0f3f6"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: 4
            transformOrigin: Item.Bottom
            rotation: -135 + (root.value / 127.0) * 270
        }
        Label {
            anchors.centerIn: parent
            text: Math.round(root.value)
            color: "#c8c8c8"
            font.pixelSize: 10
            font.family: "monospace"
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
            root.dragStartValue = root.value
            root.dragStartY = mouse.y
        }
        onPositionChanged: function (mouse) {
            if (!pressed) {
                return
            }
            const next = Math.max(0, Math.min(127, root.dragStartValue + (root.dragStartY - mouse.y) * 0.9))
            Emu.setValue(root.controlId, Math.round(next))
        }
        onWheel: function (wheel) {
            const step = wheel.angleDelta.y > 0 ? 1 : -1
            const next = Math.max(0, Math.min(127, Math.round(root.value) + step))
            Emu.setValue(root.controlId, next)
        }
        onDoubleClicked: {
            Emu.setValue(root.controlId, 0)
        }
    }
}
