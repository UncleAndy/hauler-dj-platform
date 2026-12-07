// A small knob for a section slot: its value is the level of that slot's effect, nothing else.
//
// The strips' knobs are built around their own controls (a band, a trim); a section slot is a plain 0 … 1 level, so the
// knob is plain too — a circle, a pointer and a vertical drag, which is how the reference console sets these.
import QtQuick
import "../controls"

Item {
    id: knob
    /// 0.0 … 1.0, as the engine has it.
    property real value: 0.0
    property string letter: ""
    property real diameter: 34
    /// Emitted while the hand moves, with the new level.
    signal moved(real level)

    implicitWidth: diameter
    implicitHeight: diameter + 10

    Rectangle {
        id: body
        width: knob.diameter
        height: knob.diameter
        radius: width / 2
        anchors.horizontalCenter: parent.horizontalCenter
        color: mouse.pressed ? "#24242b" : "#1b1b20"
        border.width: 1
        border.color: mouse.containsMouse ? UiSettings.themeAccent : "#3a3a42"

        // The pointer sits on the centre line and turns with the value: −135° at zero, +135° at one.
        Rectangle {
            width: 2
            height: body.height * 0.34
            radius: 1
            color: "#d8d8de"
            anchors.horizontalCenter: body.horizontalCenter
            y: body.height * 0.5 - height
            transformOrigin: Item.Bottom
            rotation: -135 + 270 * Math.max(0.0, Math.min(1.0, knob.value))
        }
    }

    Text {
        anchors.top: body.bottom
        anchors.topMargin: 1
        anchors.horizontalCenter: parent.horizontalCenter
        text: knob.letter
        color: UiSettings.themeTextDim
        font.pixelSize: 8
    }

    MouseArea {
        id: mouse
        anchors.fill: body
        hoverEnabled: true
        cursorShape: Qt.SizeVerCursor
        property real from: 0.0
        property real startY: 0.0
        onPressed: (event) => {
            from = knob.value
            startY = event.y
        }
        onPositionChanged: (event) => {
            if (!pressed)
                return
            // A full range over the knob's own height: a hand that drags the whole circle goes from end to end.
            const delta = (startY - event.y) / Math.max(1.0, body.height)
            knob.moved(Math.max(0.0, Math.min(1.0, from + delta)))
        }
    }
}
