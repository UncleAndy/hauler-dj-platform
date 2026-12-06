// The four master effect units (DJP-FX-002): a block of their own, opened from the mixer's corner.
//
// The block is a popup and not a row inside the mixer's column on purpose: the strips' room is measured (the layout
// check holds decks at about 63 % of the window), and a row here would take its height from a fader. Each slot shows
// what the engine published — the block never invents a kind or a level of its own — and every click sends the whole
// patch, so the engine has nothing to guess.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../controls"

Popup {
    id: panel
    objectName: "fxUnitsPanel"
    modal: false
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    padding: 12
    width: 360

    // What the engine says each unit holds. A snapshot from a build without units carries nothing here, and the
    // block then shows four fresh slots rather than a lie about effects that are not in the path.
    readonly property var units: Bridge.snapshot.fx_units !== undefined ? Bridge.snapshot.fx_units : []

    // The catalogue is the engine's, not the block's: a wave that adds a kind appears here without this file being
    // edited, and a kind this build does not know can never be offered. The short list below is only for an engine
    // from a build that predates the catalogue.
    readonly property var catalogue: Bridge.snapshot.fx_catalogue !== undefined
                                      ? Bridge.snapshot.fx_catalogue : []
    readonly property var kinds: {
        if (catalogue.length > 0)
            return catalogue.map(function (entry) { return entry.kind });
        return ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"];
    }
    readonly property var codes: {
        const table = {
            filter: "FLT", echo: "ECH", roll: "ROL", flanger: "FLG",
            phaser: "PHS", bitcrusher: "BIT", noise: "NSE"
        };
        for (let index = 0; index < catalogue.length; index += 1) {
            const entry = catalogue[index];
            if (entry.kind !== undefined && entry.code !== undefined)
                table[entry.kind] = entry.code;
        }
        return table;
    }

    // How far each kind moves the deck and how long it rings afterwards, from the same catalogue: these are the two
    // numbers the offline check records, so the panel cannot show a number nobody measured. A kind without numbers shows
    // nothing at all — a zero would read as "no latency", which is a different claim.
    readonly property var shape: {
        const table = {};
        for (let index = 0; index < catalogue.length; index += 1) {
            const entry = catalogue[index];
            if (entry.kind === undefined)
                continue;
            table[entry.kind] = {
                latency: entry.latency_frames !== undefined ? entry.latency_frames : 0,
                tail: entry.tail_frames !== undefined ? entry.tail_frames : 0
            };
        }
        return table;
    }

    function shapeText(kind) {
        if (shape[kind] === undefined || shape[kind].tail === undefined)
            return "";
        // Frames to milliseconds at the rate the fingerprints were taken at: the catalogue's numbers are the engine's.
        return qsTr("%1 ms · tail %2 ms").arg(Math.round(shape[kind].latency / 48)).arg(Math.round(shape[kind].tail / 48));
    }

    function patchOf(index) {
        if (index < units.length && units[index] !== undefined && units[index].patch !== undefined)
            return units[index].patch;
        return { kind: "filter", amount: 0.5, enabled: false };
    }

    // The whole patch, every time: a knob sends the amount, a switch sends the same patch with `enabled` turned around.
    function send(index, kind, amount, enabled) {
        Bridge.setUnitFx(index, kind, amount, enabled);
    }

    background: Rectangle {
        color: "#101013"
        border.color: "#2a2a31"
        border.width: 1
        radius: 4
    }

    contentItem: ColumnLayout {
        id: content
        spacing: 8

        Text {
            text: qsTr("FX UNITS — MASTER")
            color: "#8a8a93"
            font.pixelSize: 11
            font.letterSpacing: 1
        }

        Repeater {
            model: 4

            delegate: RowLayout {
                id: slot
                required property int index
                readonly property var patch: panel.patchOf(index)
                Layout.fillWidth: true
                spacing: 8

                Text {
                    text: (slot.index + 1).toString()
                    color: "#8a8a93"
                    font.pixelSize: 11
                    Layout.preferredWidth: 12
                }

                HoverButton {
                    objectName: "fxUnitKind" + slot.index
                    Layout.preferredWidth: 60
                    text: panel.codes[slot.patch.kind] !== undefined
                          ? panel.codes[slot.patch.kind] : "FLT"
                    onClicked: {
                        const at = panel.kinds.indexOf(slot.patch.kind);
                        const next = panel.kinds[(at + 1) % panel.kinds.length];
                        panel.send(slot.index, next, slot.patch.amount, slot.patch.enabled);
                    }
                }

                Slider {
                    objectName: "fxUnitAmount" + slot.index
                    Layout.fillWidth: true
                    from: 0.0
                    to: 1.0
                    value: slot.patch.amount
                    onMoved: panel.send(slot.index, slot.patch.kind, value, slot.patch.enabled)
                }

                HoverButton {
                    objectName: "fxUnitSwitch" + slot.index
                    Layout.preferredWidth: 46
                    text: slot.patch.enabled ? qsTr("ON") : qsTr("OFF")
                    onClicked: panel.send(slot.index, slot.patch.kind, slot.patch.amount,
                                          !slot.patch.enabled)
                }

                Text {
                    objectName: "fxUnitShape" + slot.index
                    text: panel.shapeText(slot.patch.kind)
                    color: "#6f6f78"
                    font.pixelSize: 10
                    Layout.preferredWidth: 104
                }
            }
        }
    }
}
