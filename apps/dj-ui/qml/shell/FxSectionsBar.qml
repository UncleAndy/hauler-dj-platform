// The global sections: a strip across the whole window, one block at each end and room in the middle for what comes
// next (owner's decision, 06.12).
import QtQuick
import QtQuick.Layouts
import "../controls"
import "../mixer"

Rectangle {
    id: bar
    color: "#101013"
    border.color: "#2a2a31"
    border.width: 1

    implicitHeight: 96
    /// The Ableton Link button asks for its settings section (D15 guidelines: the button accesses
    /// the preference pane).
    signal linkSettingsAsked()
    /// The MIDI Sync badge asks for its settings section.
    signal midiSettingsAsked()
    /// The same measure a deck's effect knob takes, so the two blocks look like one family (owner's request, 07.12).
    readonly property real knobSide: Math.max(14, Math.min(30, height * 0.32))

    readonly property var catalogue: Bridge.snapshot.fx_catalogue !== undefined
                                     ? Bridge.snapshot.fx_catalogue : []
    /// Every published slot, section order then slot order.
    readonly property var slots: Bridge.snapshot.fx_sections !== undefined
                                  ? Bridge.snapshot.fx_sections : []

    function slotsOf(section) {
        const list = []
        for (let at = 0; at < bar.slots.length; at += 1) {
            if (bar.slots[at].section === section)
                list.push(bar.slots[at])
        }
        // Four places, filled or not: a slot the engine does not mention is an empty one, not a missing column.
        while (list.length < 4)
            list.push({ section: section, slot: list.length, patch: { kind: "filter", amount: 0.0, enabled: false } })
        return list
    }

    RowLayout {
        anchors.fill: parent
        anchors.margins: 6
        spacing: 6

        FxSection {
            objectName: "fxSection0"
            Layout.alignment: Qt.AlignLeft | Qt.AlignTop
            section: 0
            slots: bar.slotsOf(0)
            catalogue: bar.catalogue
            knobSide: bar.knobSide
        }

        // The middle belongs to the MIDI clock block (owner's request): the two effect sections keep to
        // their own edges and the clock controls stand in the space between them.
        Item {
            objectName: "fxSectionsMiddle"
            Layout.fillWidth: true
            Layout.fillHeight: true

            RowLayout {
                anchors.centerIn: parent
                spacing: 16

                MidiClockBar {
                    onSettingsAsked: bar.midiSettingsAsked()
                }
                AbletonLinkBar {
                    onSettingsAsked: bar.linkSettingsAsked()
                }
            }
        }

        FxSection {
            objectName: "fxSection1"
            Layout.alignment: Qt.AlignRight | Qt.AlignTop
            section: 1
            slots: bar.slotsOf(1)
            catalogue: bar.catalogue
            knobSide: bar.knobSide
        }
    }
}
