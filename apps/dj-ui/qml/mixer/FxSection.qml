// A global effect section: four slots, all applied at once to whatever the channels send here, drawn as one block so
// that the two sections are seen as two units rather than as eight loose knobs (owner's request, 07.12).
import QtQuick
import QtQuick.Layouts
import "../controls"
import "."

Rectangle {
    id: fxSection
    /// 0 (left) … 1 (right).
    property int section: 0
    property var slots: []
    property var catalogue: []
    property real knobSide: 30

    color: UiSettings.themeSurface
    radius: 3
    border.width: 1
    border.color: UiSettings.themeBorder
    implicitWidth: column.implicitWidth + 12
    implicitHeight: column.implicitHeight + 8

    // A slot the engine does not mention is an empty one, not a missing column.
    function patchAt(place) {
        if (fxSection.slots === undefined || fxSection.slots[place] === undefined
                || fxSection.slots[place].patch === undefined) {
            return { kind: "filter", amount: 0.0, enabled: false }
        }
        return fxSection.slots[place].patch
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 5
        spacing: 1

        Text {
            text: fxSection.section === 0 ? qsTr("FX A") : qsTr("FX B")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            font.letterSpacing: 1
        }

        RowLayout {
            spacing: 4

            FxSlot { section: fxSection.section; place: 0; knobSide: fxSection.knobSide
                     patch: fxSection.patchAt(0); catalogue: fxSection.catalogue }
            FxSlot { section: fxSection.section; place: 1; knobSide: fxSection.knobSide
                     patch: fxSection.patchAt(1); catalogue: fxSection.catalogue }
            FxSlot { section: fxSection.section; place: 2; knobSide: fxSection.knobSide
                     patch: fxSection.patchAt(2); catalogue: fxSection.catalogue }
            FxSlot { section: fxSection.section; place: 3; knobSide: fxSection.knobSide
                     patch: fxSection.patchAt(3); catalogue: fxSection.catalogue }
        }
    }
}
