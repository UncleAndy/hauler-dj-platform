// A channel's fader, drawn as a bright line across its level meter (DJP-MIX-001).
//
// The fader is the level control a hand rides during a mix: it moves constantly, it sits after the EQ,
// and it does not boost — 1.0 is the top of the scale, 0.0 is silence. The gain is a separate knob at
// the top of the strip, because a trim correction and a fader throw must never write one number.
//
// Its law is the same curve as a knob's, with its own middle (`--fader-curve-middle`, 0,5 by default):
// a fader is ridden, so it keeps half the straight rate at the top rather than a fifth, and it is the
// bottom of the travel that pays for it.
//
// The pointer lives inside the meter's rectangle instead of beside it: a strip is narrow, and a
// separate column for the fader cost the meter a quarter of its width. The handle follows the hand
// while the button is down, because a control that waits for a round trip through the engine reads as
// dead.
import QtQuick

Item {
    id: knob

    required property string deckId
    // The channel's fader as the engine reports it, 0.0 … 1.0.
    required property real position
    // Where the hand stands, when it is not the one driving, and whether it drives at all. The mark under the
    // handle is what a pickup is steered by: without it the rule «come within one percent» is invisible and a
    // fader that does not answer reads as broken (owner's decision, 03.12).
    property real handPosition: -1
    property bool handAttached: true
    readonly property real handFraction: handPosition < 0.0
                                       ? -1.0
                                       : Math.max(0.0, Math.min(1.0, handPosition))
    readonly property real handY: knob.inset
                                  + (height - 2 * knob.inset)
                                    * (1.0 - UiSettings.faderCurvePosition(knob.handFraction))

    objectName: "fader_" + deckId

    readonly property real fraction: Math.max(0.0, Math.min(1.0, position))
    // Where the handle stands for that value: the law is not straight, so a value is not a position.
    readonly property real handleFraction: UiSettings.faderCurvePosition(knob.fraction)
    // The pointer travels inside the meter, not on its frame: at unity it would otherwise be drawn on
    // the top edge, half of it clipped, and a fader whose line cannot be seen at rest reads as dead.
    readonly property real inset: 3
    // Where the handle is drawn, from the top.
    readonly property real handleY: knob.inset
                                    + (height - 2 * knob.inset)
                                      * (1.0 - (knob.dragging ? knob.draggedHandle
                                                              : knob.handleFraction))

    // What the last gesture asked for, so a check can tell a dead fader from a refused command.
    property real lastY: -1
    property real lastPosition: -1
    property bool dragging: false
    // Where the hand put the handle, and the value that position is worth.
    property real dragged: 0.0
    property real draggedHandle: 1.0

    // Wheel: one notch is five percent of the throw, from the value the fader currently shows.
    signal scrolled(int notches)

    function set(y) {
        const travel = Math.max(1.0, height - 2 * knob.inset);
        const where = 1.0 - Math.max(0.0, Math.min(1.0, (y - knob.inset) / travel));
        const value = UiSettings.faderCurveValue(where);
        knob.lastY = y;
        knob.lastPosition = value;
        knob.dragged = value;
        knob.draggedHandle = where;
        Bridge.setChannelFader(knob.deckId, value);
    }

    /// The value a handle position is worth — the law, away from the widget, so a check can measure it.
    function valueAtHandle(where) {
        return UiSettings.faderCurveValue(where);
    }

    /// The handle position a value stands at.
    function handleOfValue(value) {
        return UiSettings.faderCurvePosition(value);
    }

    // A double click puts the fader back at the top, where a channel stands when it is open.
    function reset() {
        knob.lastPosition = 1.0;
        knob.dragged = 1.0;
        knob.draggedHandle = 1.0;
        Bridge.setChannelFader(knob.deckId, 1.0);
    }

    // The top of the scale: unity, where a fader stands when the channel is open.
    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        y: knob.inset
        height: 1
        color: UiSettings.themeBorder
    }

    // The hand's place, while it is not the one driving: a thin mark the DJ brings his fader to.
    Rectangle {
        objectName: "faderHand_" + knob.deckId
        visible: !knob.handAttached && knob.handFraction >= 0.0
        anchors.left: parent.left
        anchors.right: parent.right
        y: Math.max(0, Math.min(knob.height - height, knob.handY))
        height: 1
        color: UiSettings.themeAccent
    }

    // The fader line: a clean cut across the meter, so the level below it and the headroom above it
    // are read at a glance instead of in two separate widgets.
    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        y: knob.handleY - height / 2
        height: 2
        color: UiSettings.themeText
    }

    // The fader's number, on the fader itself (owner's decision, 20.11): under the meter it cost a row that the
    // monitoring button now uses, and the value belongs where the hand is. The outline keeps it readable over
    // the meter's colours.
    Text {
        // Above −6 dB the number goes under the fader line, below it stays above: the line is high up near the
        // top of the travel, and a number above it would leave the meter (owner's decision, 20.11).
        readonly property bool under: knob.dbForLabel() > -6.0
        readonly property real wanted: under ? knob.handleY + 4 : knob.handleY - height - 4
        anchors.horizontalCenter: parent.horizontalCenter
        // Either way it stops at the frame instead of leaving the meter.
        y: Math.max(0, Math.min(knob.height - height, wanted))
        text: knob.dbText()
        color: UiSettings.themeText
        font.pixelSize: 8
        style: Text.Outline
        styleColor: UiSettings.themePanel
    }

    /// The fader's position in decibels, for the label's side: silence has no number worth showing.
    function dbForLabel() {
        return knob.fraction > 0.0 ? 20.0 * Math.log(knob.fraction) / Math.LN10 : -60.0;
    }

    /// The fader's position in decibels, the way a DJ reads it: unity is `+0.0`, silence is `-∞`.
    function dbText() {
        if (!(knob.fraction > 0.0)) {
            return "-∞";
        }
        const db = 20.0 * Math.log(knob.fraction) / Math.LN10;
        return (db >= 0 ? "+" : "") + db.toFixed(1);
    }

    // The grip: the part the hand takes. Narrow, so most of the meter stays visible.
    Rectangle {
        width: Math.min(18, parent.width * 0.55)
        height: 7
        radius: 1
        x: (parent.width - width) / 2
        y: knob.handleY - height / 2
        color: UiSettings.themeRaised
        border.color: UiSettings.themeTextDim
        border.width: 1
    }

    MouseArea {
        anchors.fill: parent
        onPressed: function (mouse) {
            knob.dragging = true;
            knob.set(mouse.y);
        }
        onPositionChanged: function (mouse) {
            if (knob.dragging) {
                knob.set(mouse.y);
            }
        }
        onReleased: knob.dragging = false
        onCanceled: knob.dragging = false
        // The wheel is taken here, where the pointer actually is: a handler on the strip never saw a
        // wheel that this area had already claimed.
        onDoubleClicked: knob.reset()
        onWheel: function (wheel) {
            const notches = Math.max(-3, Math.min(3, Math.round(wheel.angleDelta.y / 120)));
            if (notches !== 0) {
                knob.scrolled(notches);
            }
        }
    }
}
