// A button that shows the cursor is on it (owner's request, 06.12: a light but noticeable highlight on hover).
//
// It is a plain Button with one thing added: an overlay drawn on top of whatever face the button already paints, so a
// hovered button is recognisable without every component learning a new colour. The overlay takes no events — it has
// no mouse area — so it can never eat a press that belongs to the button under it, and it never changes the button's
// size: the target the hand aims at stays exactly the face it sees.
import QtQuick
import QtQuick.Controls

Button {
    id: control

    // The tint follows the theme's accent: one highlight for the whole shell, in the same family as the focus ring.
    readonly property color hoverColour: UiSettings.themeAccent

    // The whole gesture, named: a press that arrives and a click that never follows is a different fault from a press
    // that never arrives, and only the log can tell them apart (owner's report, 06.12: a button answers from the sixth
    // try). Silent unless something is wrong? No — these lines are cheap, and a gesture that fails once in six is
    // exactly what a person cannot describe and a log can.
    readonly property string traceName: objectName.length > 0 ? objectName : "unnamed button"

    onPressedChanged: Bridge.warn('click-debug: ' + control.traceName + ' pressed ' + control.pressed)
    onDownChanged: Bridge.warn('click-debug: ' + control.traceName + ' down ' + control.down)
    onReleased: Bridge.warn('click-debug: ' + control.traceName + ' released')
    // What the button looked like at the moment it lost the press: a button that is being resized, hidden or re-laid out
    // under the hand is a button Quick has to cancel, and these numbers say which of those it was.
    onCanceled: Bridge.warn('click-debug: ' + control.traceName + ' canceled — the press was taken away'
                            + ' [width ' + control.width.toFixed(1)
                            + ' height ' + control.height.toFixed(1)
                            + ' visible ' + control.visible
                            + ' enabled ' + control.enabled
                            + ' font ' + control.font.pixelSize
                            + ' parentWidth ' + (control.parent ? control.parent.width.toFixed(1) : 'none') + ']')
    onClicked: Bridge.warn('click-debug: ' + control.traceName + ' clicked')

    Rectangle {
        anchors.fill: parent
        anchors.margins: -1
        radius: 3
        z: 100
        visible: control.hovered && control.enabled
        color: Qt.rgba(control.hoverColour.r, control.hoverColour.g, control.hoverColour.b, 0.12)
        border.width: 1
        border.color: Qt.rgba(control.hoverColour.r, control.hoverColour.g, control.hoverColour.b, 0.65)
    }
}
