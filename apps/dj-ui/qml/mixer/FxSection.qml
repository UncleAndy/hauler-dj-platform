// A global effect section: four slots, all applied at once to whatever the channels send here.
import QtQuick
import QtQuick.Layouts
import "../controls"
import "."

ColumnLayout {
    id: fxSection
    /// 0 (left) … 1 (right).
    property int section: 0
    property var slots: []
    property var catalogue: []

    spacing: 1

    // A slot the engine does not mention is an empty one, not a missing column.
    function patchAt(place) {
        if (fxSection.slots === undefined || fxSection.slots[place] === undefined
                || fxSection.slots[place].patch === undefined) {
            return { kind: "filter", amount: 0.0, enabled: false }
        }
        return fxSection.slots[place].patch
    }

    Text {
        text: fxSection.section === 0 ? qsTr("FX A") : qsTr("FX B")
        color: UiSettings.themeTextDim
        font.pixelSize: 9
        font.letterSpacing: 1
    }

    // Four slots written out one by one: a repeater around them told the window nothing a name could reach, and these
    // four knobs are pressed by a check that looks them up by name.
    RowLayout {
        spacing: 4

        FxSlot {
            section: fxSection.section
            place: 0
            patch: fxSection.patchAt(0)
            catalogue: fxSection.catalogue
        }

        FxSlot {
            section: fxSection.section
            place: 1
            patch: fxSection.patchAt(1)
            catalogue: fxSection.catalogue
        }

        FxSlot {
            section: fxSection.section
            place: 2
            patch: fxSection.patchAt(2)
            catalogue: fxSection.catalogue
        }

        FxSlot {
            section: fxSection.section
            place: 3
            patch: fxSection.patchAt(3)
            catalogue: fxSection.catalogue
        }
    }
}
