import QtQuick
import QtQuick.Controls

// One control or indicator hotspot laid over the controller picture. It stays transparent
// enough to keep the drawing readable, lights up when the host sends an output message, and
// turns mouse presses/drags into the same MIDI messages a hand on the hardware would send.
Item {
    id: root
    property string controlId: ""
    property string kind: "button"
    property string label: ""
    property string detail: ""
    property string address: ""
    property string group: ""
    property real value: 0
    property bool pressed: false
    property real lit: 0
    property string colour: "#262626"
    property bool hasInput: true
    property bool hasOutput: false

    readonly property bool round: kind === "knob" || kind === "indicator"
    readonly property bool showLabel: width >= 54 && height >= 26

    Rectangle {
        anchors.fill: parent
        radius: root.round ? Math.min(width, height) / 2 : 4
        color: "#080808"
        opacity: 0.38
    }

    Rectangle {
        anchors.fill: parent
        radius: root.round ? Math.min(width, height) / 2 : 4
        color: "transparent"
        border.width: root.lit > 0 || root.pressed ? 2 : 1
        border.color: root.pressed ? "#5090f0"
                      : root.lit > 0 ? root.colour
                      : "#b9c2c8"
    }

    Rectangle {
        visible: root.lit > 0
        anchors.fill: parent
        anchors.margins: 2
        radius: root.round ? Math.min(width, height) / 2 : 3
        color: root.colour
        opacity: 0.22 + 0.68 * root.lit
    }

    Rectangle {
        visible: root.pressed
        anchors.fill: parent
        anchors.margins: 2
        radius: root.round ? Math.min(width, height) / 2 : 3
        color: "#5090f0"
        opacity: 0.65
    }

    // Knob: a ring with a pointer that follows the 0..127 value.
    Item {
        visible: root.kind === "knob"
        anchors.centerIn: parent
        width: Math.min(root.width, root.height) * 0.72
        height: width

        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: "transparent"
            border.width: 1
            border.color: root.lit > 0 ? root.colour : "#e6edf2"
        }
        Rectangle {
            width: 2
            height: parent.height * 0.34
            radius: 1
            color: "#f0f3f6"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: parent.height * 0.07
            transformOrigin: Item.Bottom
            rotation: -135 + Math.max(0, Math.min(1, root.value / 127)) * 270
        }
    }

    // Fader / pitch wheel: a track with a thumb.
    Item {
        visible: root.kind === "fader" || root.kind === "wheel"
        anchors.fill: parent
        anchors.margins: 3

        Rectangle {
            visible: root.kind === "fader"
            anchors.horizontalCenter: parent.horizontalCenter
            width: 4
            height: parent.height
            radius: 2
            color: "#cfd6db"

            Rectangle {
                width: 10
                height: Math.max(4, Math.min(10, parent.height * 0.3))
                x: -3
                y: (1 - Math.max(0, Math.min(1, root.value / 127))) * (parent.height - height)
                color: "#5090f0"
            }
        }

        Rectangle {
            visible: root.kind === "wheel"
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            height: 4
            radius: 2
            color: "#cfd6db"

            Rectangle {
                width: Math.max(4, Math.min(10, parent.width * 0.25))
                height: 10
                y: -3
                x: Math.max(0, Math.min(1, (root.value + 8192) / 16383)) * (parent.width - width)
                color: "#5090f0"
            }
        }
    }

    // Indicator cell: a filled LED when the host has lit it.
    Rectangle {
        visible: root.kind === "indicator"
        anchors.centerIn: parent
        width: Math.min(root.width, root.height) * 0.68
        height: width
        radius: width / 2
        color: root.lit > 0 ? root.colour : "#2a2a2a"
        border.width: 1
        border.color: root.lit > 0 ? "#ffffff" : "#9aa4aa"
        opacity: 0.45 + 0.55 * root.lit
    }

    Text {
        visible: root.showLabel
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 2
        text: root.label
        color: "#f0f3f6"
        font.pixelSize: 8
        elide: Text.ElideRight
        horizontalAlignment: Text.AlignHCenter
        style: Text.Outline
        styleColor: "#000000"
    }

    MouseArea {
        id: hover
        anchors.fill: parent
        hoverEnabled: true
        preventStealing: true

        property real startValue: 0
        property real startX: 0
        property real startY: 0
        property bool dragging: false

        onPressed: function (mouse) {
            if (!root.hasInput) {
                return
            }
            if (root.kind === "button") {
                Emu.press(root.controlId, true)
            } else {
                startValue = root.value
                startX = mouse.x
                startY = mouse.y
                dragging = true
            }
        }
        onPositionChanged: function (mouse) {
            if (!root.hasInput || !dragging) {
                return
            }
            if (root.kind === "wheel") {
                const delta = (mouse.x - startX) / Math.max(root.width, 1) * 16383
                Emu.setValue(root.controlId, Math.round(Math.max(-8192, Math.min(8191, startValue + delta))))
            } else if (root.kind === "knob" || root.kind === "fader") {
                const delta = (startY - mouse.y) / Math.max(root.height, 1) * 127
                Emu.setValue(root.controlId, Math.round(Math.max(0, Math.min(127, startValue + delta))))
            }
        }
        onReleased: function (mouse) {
            if (root.kind === "button") {
                Emu.press(root.controlId, false)
            }
            dragging = false
        }
        onCanceled: {
            if (root.kind === "button") {
                Emu.press(root.controlId, false)
            }
            dragging = false
        }
        onWheel: function (wheel) {
            if (!root.hasInput) {
                return
            }
            if (root.kind === "knob" || root.kind === "fader") {
                const step = wheel.angleDelta.y > 0 ? 1 : -1
                const next = Math.max(0, Math.min(127, Math.round(root.value) + step))
                Emu.setValue(root.controlId, next)
            } else if (root.kind === "wheel") {
                const step = (wheel.angleDelta.y > 0 ? 1 : -1) * 64
                Emu.setValue(root.controlId, Math.round(Math.max(-8192, Math.min(8191, root.value + step))))
            }
        }
        onDoubleClicked: {
            if (root.hasInput && root.kind !== "button") {
                Emu.setValue(root.controlId, 0)
            }
        }

        ToolTip.visible: hover.containsMouse && root.label !== ""
        ToolTip.delay: 200
        ToolTip.text: root.label
                       + (root.group !== "" ? "  ·  " + root.group : "")
                       + "\n" + root.address
                       + (root.hasOutput ? "  ·  LED " + Math.round(root.lit * 100) + "%" : "")
    }
}
