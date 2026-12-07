// One slot of a global section: the same three things a deck's effect has — a knob, a switch and a chooser — made the
// same way, so a hand that knows a deck's effect block finds this one at once (owner's request, 07.12).
import QtQuick
import QtQuick.Controls
import "../controls"
import "."

Item {
    id: slot
    /// Section number, 0 (left) … 1 (right).
    property int section: 0
    /// Slot in the section, 0 … 3.
    property int place: 0
    /// The patch as the engine published it.
    property var patch: ({ kind: "filter", amount: 0.0, enabled: false })
    /// The catalogue the chooser reads: kind, code and long name.
    property var catalogue: []
    /// The same side a deck's effect knob has: the section uses the mixer's own measure, handed down from the bar.
    property real knobSide: 30
    property real buttonHeight: 14

    /// The slot's own level, 0 … 1: zero is no effect at all, one is the whole of it.
    ///
    /// The knob's travel runs from the bottom-left to the bottom-right (owner's request, 07.12), and the pointer stands
    /// at the bottom-left when the slot is set to nothing, which is where a fresh slot starts.
    readonly property real level: {
        const amount = patch.amount !== undefined ? patch.amount : 0.0;
        return Math.max(0.0, Math.min(1.0, amount));
    }

    function entryFor(kind) {
        for (let at = 0; at < catalogue.length; at += 1) {
            if (catalogue[at].kind === kind)
                return catalogue[at]
        }
        return null
    }

    readonly property var entry: entryFor(patch.kind)
    readonly property string code: entry !== null && entry.code !== undefined ? entry.code : "FLT"
    readonly property string name: entry !== null && entry.name !== undefined ? entry.name : qsTr("(unknown)")

    implicitWidth: Math.max(knobSide + 8, 34)
    implicitHeight: knobSide + buttonHeight * 2 + 6

    function setSlot(kind, level, enabled) {
        Bridge.setSectionSlot(slot.section, slot.place, kind, level, enabled)
    }

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        spacing: 1

        // The deck's own knob, told only to talk instead of send: `sink: "fx"` makes it report how far it turned, and
        // with no deck named it sends nothing itself. Drag and wheel both work, because they are the knob's, not ours.
        TrimKnob {
            itemName: "fxSlotKnob_" + slot.section + "_" + slot.place
            deckId: ""
            sink: "fx"
            showNumber: false
            capColor: UiSettings.themeSurface
            diameter: slot.knobSide
            // Six decibels each side of the middle make the travel even: the pointer's left end is the slot at nothing,
            // its right end the slot at everything, and twelve decibels between them is the whole of the travel.
            negativeRangeDb: 6
            gain: Math.pow(10.0, (slot.level * 12.0 - 6.0) / 20.0)
            onFxAmountAsked: function (level) {
                slot.setSlot(slot.patch.kind, level, slot.patch.enabled)
            }
        }

        Rectangle {
            objectName: "fxSlotSwitch_" + slot.section + "_" + slot.place
            readonly property bool lit: slot.patch.enabled
            width: slot.knobSide
            height: slot.buttonHeight
            radius: 2
            color: lit ? UiSettings.themeAccent : UiSettings.themeRaised
            border.width: 1
            border.color: UiSettings.themeBorder

            Text {
                anchors.centerIn: parent
                text: slot.code
                font.pixelSize: 8
                color: parent.lit ? UiSettings.themeTextOnAccent : UiSettings.themeText
            }

            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: slot.setSlot(slot.patch.kind, slot.level, !slot.patch.enabled)
            }
        }

        Rectangle {
            id: pickButton
            objectName: "fxSlotChooser_" + slot.section + "_" + slot.place
            width: slot.knobSide
            height: slot.buttonHeight
            radius: 2
            color: UiSettings.themeSurface
            border.width: 1
            border.color: UiSettings.themeBorder

            Text {
                anchors.centerIn: parent
                text: "\u25be"
                font.pixelSize: 9
                color: UiSettings.themeText
            }

            MouseArea {
                anchors.fill: parent
                cursorShape: Qt.PointingHandCursor
                onClicked: list.visible ? list.close() : list.open()
            }

            // The deck's chooser lists seven; a section has the whole catalogue to offer, so the list is as long as the
            // catalogue and scrolls — the same three-letter code marks the one in use.
            Popup {
                id: list
                objectName: "fxSlotList_" + slot.section + "_" + slot.place
                y: pickButton.height
                width: 210
                height: Math.min(360, Math.max(64, slot.catalogue.length * 18 + 8))
                modal: false
                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
                background: Rectangle {
                    color: UiSettings.themePanel
                    border.color: UiSettings.themeBorder
                }

                ListView {
                    anchors.fill: parent
                    anchors.margins: 4
                    clip: true
                    model: slot.catalogue
                    delegate: Rectangle {
                        required property var modelData
                        width: ListView.view.width
                        height: 18
                        color: row.containsMouse ? UiSettings.themeRaised : "transparent"

                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: parent.left
                            anchors.leftMargin: 4
                            text: modelData.name !== undefined ? modelData.name : modelData.kind
                            color: UiSettings.themeText
                            font.pixelSize: 11
                        }

                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.right: parent.right
                            anchors.rightMargin: 4
                            text: modelData.code !== undefined ? modelData.code : ""
                            color: UiSettings.themeTextDim
                            font.pixelSize: 10
                        }

                        MouseArea {
                            id: row
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: {
                                slot.setSlot(modelData.kind, slot.level, slot.patch.enabled)
                                list.close()
                            }
                        }
                    }
                }
            }
        }
    }
}
