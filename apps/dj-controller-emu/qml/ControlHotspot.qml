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
    property bool horizontal: false
    property bool localControl: false
    property real spinAngle: 0

    readonly property bool round: kind === "knob" || kind === "rotary" || kind === "indicator"
    readonly property bool interactive: root.hasInput || root.localControl
    // A jog platter is a big endless encoder: a DDJ-class wheel is 720 ticks a revolution, so a
    // drag across the platter width sends one turn and a half-platter drag sends half a turn.
    readonly property bool jogPlatter: kind === "rotary"
            && ((label + " " + detail).toLowerCase().indexOf("jog") >= 0
                || (label + " " + detail).toLowerCase().indexOf("platter") >= 0
                || (label + " " + detail).toLowerCase().indexOf("scratch") >= 0
                || (label + " " + detail).toLowerCase().indexOf("seek") >= 0)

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

    // Knob / endless rotary: a ring with a pointer. Knobs follow the 0..127 value
    // (-135..+135 deg); rotary encoders (jogs, browse) spin without limits.
    Item {
        visible: root.kind === "knob" || root.kind === "rotary"
        anchors.centerIn: parent
        width: Math.min(root.width, root.height) * 0.72
        height: width

        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: "transparent"
            border.width: 1
            border.color: root.lit > 0 ? root.colour
                          : root.kind === "rotary" ? "#7fd3ff" : "#e6edf2"
        }
        Item {
            anchors.fill: parent
            rotation: root.kind === "rotary"
                      ? root.spinAngle
                      : -135 + Math.max(0, Math.min(1, root.value / 127)) * 270
            Rectangle {
                width: 2
                height: parent.height * 0.34
                radius: 1
                color: root.kind === "rotary" ? "#bfe6ff" : "#f0f3f6"
                x: (parent.width - width) / 2
                y: parent.height * 0.07
            }
        }
    }

    // Vertical fader (tempo, channel fader): a track with a thumb.
    Item {
        visible: root.kind === "fader" && !root.horizontal
        anchors.fill: parent
        anchors.margins: 3

        Rectangle {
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
    }

    // Horizontal fader (crossfader): a horizontal track with a thumb.
    Item {
        visible: root.kind === "fader" && root.horizontal
        anchors.fill: parent
        anchors.margins: 3

        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width
            height: 4
            radius: 2
            color: "#cfd6db"

            Rectangle {
                width: Math.max(8, Math.min(16, parent.width * 0.18))
                height: 12
                y: -4
                x: Math.max(0, Math.min(1, root.value / 127)) * (parent.width - width)
                color: "#5090f0"
            }
        }
    }

    // Pitch wheel (pitch bend): horizontal track around the centre.
    Item {
        visible: root.kind === "wheel"
        anchors.fill: parent
        anchors.margins: 3

        Rectangle {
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

    MouseArea {
        id: hover
        anchors.fill: parent
        hoverEnabled: true
        preventStealing: true
        // A lamp with no input is part of the picture, not a handle: a press on it drags the window.
        acceptedButtons: root.interactive ? Qt.LeftButton : Qt.NoButton

        property real startValue: 0
        property real startX: 0
        property real startY: 0
        property bool dragging: false

        property real lastX: 0
        property real lastY: 0
        // Relative encoders send whole MIDI ticks; keep the fraction between small mouse moves and
        // wheel events, otherwise a slow drag loses every sub-tick step and a wheel notch sends too much.
        property real rotaryTicks: 0
        property real wheelTicks: 0

        onPressed: function (mouse) {
            if (!root.interactive) {
                return
            }
            if (root.kind === "button") {
                if (root.hasInput) {
                    Emu.press(root.controlId, true)
                }
            } else {
                startValue = root.value
                startX = mouse.x
                startY = mouse.y
                lastX = mouse.x
                lastY = mouse.y
                rotaryTicks = 0
                wheelTicks = 0
                if (root.kind === "rotary") {
                    Emu.touch(root.controlId, true)
                }
                dragging = true
            }
        }
        onPositionChanged: function (mouse) {
            if (!root.interactive || !dragging) {
                return
            }
            if (root.kind === "rotary") {
                const deltaPx = (mouse.x - lastX) + (lastY - mouse.y)
                lastX = mouse.x
                lastY = mouse.y
                if (root.jogPlatter) {
                    rotaryTicks += deltaPx * 720.0 / Math.max(root.width, 1.0)
                } else {
                    root.spinAngle += deltaPx * 1.5
                    rotaryTicks += deltaPx * 0.25
                }
                const ticks = Math.trunc(rotaryTicks)
                if (ticks !== 0) {
                    rotaryTicks -= ticks
                    if (root.jogPlatter) {
                        root.spinAngle += ticks * 0.5
                    }
                    if (root.hasInput) {
                        Emu.rotate(root.controlId, ticks)
                    }
                }
            } else if (root.kind === "wheel") {
                const delta = (mouse.x - startX) / Math.max(root.width, 1) * 16383
                if (root.hasInput) {
                    Emu.setValue(root.controlId, Math.round(Math.max(-8192, Math.min(8191, startValue + delta))))
                }
            } else if (root.kind === "knob" || root.kind === "fader") {
                const delta = (root.kind === "fader" && root.horizontal)
                              ? (mouse.x - startX) / Math.max(root.width, 1) * 127
                              : (startY - mouse.y) / Math.max(root.height, 1) * 127
                Emu.setValue(root.controlId, Math.round(Math.max(0, Math.min(127, startValue + delta))))
            }
        }
        onReleased: function (mouse) {
            if (root.kind === "button" && root.hasInput) {
                Emu.press(root.controlId, false)
            } else if (root.kind === "rotary") {
                Emu.touch(root.controlId, false)
                // Centre tells a relative jog the hand let go (browser encoders ignore it).
                if (root.hasInput) {
                    Emu.rotate(root.controlId, 0)
                }
            }
            dragging = false
        }
        onCanceled: {
            if (root.kind === "button" && root.hasInput) {
                Emu.press(root.controlId, false)
            } else if (root.kind === "rotary") {
                Emu.touch(root.controlId, false)
                if (root.hasInput) {
                    Emu.rotate(root.controlId, 0)
                }
            }
            dragging = false
        }
        onWheel: function (wheel) {
            if (!root.interactive || wheel.angleDelta.y === 0) {
                return
            }
            const up = wheel.angleDelta.y > 0
            if (root.kind === "rotary") {
                // A wheel notch is 120 units and one detent of the encoder; accumulate partial
                // trackpad deltas so smooth scrolling still sends one tick when it reaches a notch.
                // On a jog one notch means fifteen degrees of the 720-tick platter.
                const perNotch = root.jogPlatter ? 30.0 : 1.0
                wheelTicks += (wheel.angleDelta.y / 120.0) * perNotch
                const ticks = Math.trunc(wheelTicks)
                if (ticks !== 0) {
                    wheelTicks -= ticks
                    root.spinAngle += root.jogPlatter ? ticks * 0.5 : ticks * 15
                    if (root.hasInput) {
                        Emu.rotate(root.controlId, ticks)
                    }
                }
            } else if (root.kind === "knob" || root.kind === "fader") {
                const step = up ? 1 : -1
                const next = Math.max(0, Math.min(127, Math.round(root.value) + step))
                Emu.setValue(root.controlId, next)
            } else if (root.kind === "wheel") {
                const step = (up ? 1 : -1) * 64
                if (root.hasInput) {
                    Emu.setValue(root.controlId, Math.round(Math.max(-8192, Math.min(8191, root.value + step))))
                }
            }
        }
        onDoubleClicked: {
            if (root.kind === "rotary") {
                root.spinAngle = 0
            } else if (root.interactive && root.kind !== "button") {
                if (root.kind === "wheel") {
                    if (root.hasInput) {
                        Emu.setValue(root.controlId, 0)
                    }
                } else {
                    Emu.setValue(root.controlId, 64)
                }
            }
        }

        ToolTip.visible: hover.containsMouse && root.label !== ""
        ToolTip.delay: 200
        ToolTip.text: root.label
                       + (root.group !== "" ? "  ·  " + root.group : "")
                       + "\n" + root.address
                       + (root.localControl ? "  ·  local (hardware, no MIDI)" : "")
                       + (root.hasOutput ? "  ·  LED " + Math.round(root.lit * 100) + "%" : "")
    }
}
