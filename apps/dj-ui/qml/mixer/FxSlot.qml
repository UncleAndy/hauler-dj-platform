// One slot of a global section: a knob for its level, a switch, and a chooser that names the effect.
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

    implicitWidth: 64
    implicitHeight: 94

    function entryFor(kind) {
        for (let at = 0; at < catalogue.length; at += 1) {
            if (catalogue[at].kind === kind)
                return catalogue[at]
        }
        return null
    }

    readonly property var entry: entryFor(patch.kind)
    readonly property string code: entry !== null && entry.code !== undefined ? entry.code : "—"
    readonly property real amount: patch.amount !== undefined ? patch.amount : 0.0

    Column {
        anchors.horizontalCenter: parent.horizontalCenter
        spacing: 2

        FxKnob {
            objectName: "fxSlotKnob_" + slot.section + "_" + slot.place
            anchors.horizontalCenter: parent.horizontalCenter
            diameter: Math.min(38, slot.width - 8)
            value: Math.max(0.0, Math.min(1.0, slot.amount))
            letter: slot.code
            onMoved: (level) => Bridge.setSectionSlot(slot.section, slot.place, slot.patch.kind,
                                                      level, slot.patch.enabled)
        }

        HoverButton {
            objectName: "fxSlotSwitch_" + slot.section + "_" + slot.place
            width: 46
            height: 14
            text: slot.patch.enabled ? qsTr("ON") : qsTr("OFF")
            onClicked: Bridge.setSectionSlot(slot.section, slot.place, slot.patch.kind,
                                             slot.amount, !slot.patch.enabled)
        }

        HoverButton {
            id: chooser
            objectName: "fxSlotChooser_" + slot.section + "_" + slot.place
            width: 54
            height: 14
            text: slot.code
            onClicked: list.visible ? list.close() : list.open()

            Popup {
                id: list
                y: chooser.height
                width: 200
                height: Math.min(320, Math.max(64, slot.catalogue.length * 18 + 8))
                modal: false
                closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
                background: Rectangle { color: "#141418"; border.color: "#2a2a31" }

                ListView {
                    anchors.fill: parent
                    anchors.margins: 4
                    clip: true
                    model: slot.catalogue
                    delegate: Rectangle {
                        required property var modelData
                        width: ListView.view.width
                        height: 18
                        color: hover.containsMouse ? "#24242b" : "transparent"
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.left: parent.left
                            anchors.leftMargin: 4
                            text: modelData.name !== undefined ? modelData.name : modelData.kind
                            color: "#d8d8de"
                            font.pixelSize: 11
                        }
                        MouseArea {
                            id: hover
                            anchors.fill: parent
                            hoverEnabled: true
                            onClicked: {
                                Bridge.setSectionSlot(slot.section, slot.place, modelData.kind,
                                                      slot.amount, slot.patch.enabled)
                                list.close()
                            }
                        }
                    }
                }
            }
        }
    }
}
