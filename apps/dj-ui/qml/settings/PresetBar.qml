import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import DjPlatform.Ui 1.0
import "../controls"

// The master processing presets: the combinations worth having in one click, and the DJ's own.
//
// The built-ins are a table here rather than in the presets file: what ships with the program must not
// be editable by editing a file the program owns, and a name that can be replaced behind the label is a
// label that lies. The DJ's own presets live in `Presets` (master-presets.json).
//
// Choosing a preset writes the six engine values, exactly as the rows below would: the file keeps one
// source of truth, the values, and the name is a label beside them. "custom" is what the list shows
// when the values match no preset, and choosing it changes nothing.
ColumnLayout {
    id: bar
    objectName: "masterPresetBar"
    spacing: 2

    readonly property var builtinPresets: [
        // The limiter this platform used before the maximizer existed.
        { name: "peak (current)", limiter: "peak", boost_db: 0.0, ceiling_db: -0.3,
          character: 5.0, true_peak: false, bands: 1 },
        // Measured 30.11: +0.6 dB RMS over the peak limiter, p95 reduction 1 dB — the level is the same,
        // and the peaks are held by a gentler rule.
        { name: "transparent", limiter: "adaptive", boost_db: 0.0, ceiling_db: -0.3,
          character: 5.0, true_peak: true, bands: 3 },
        // Measured: +2.5 dB RMS on a two-track overlap, p95 4 dB — the recommendation.
        { name: "club", limiter: "adaptive", boost_db: 3.0, ceiling_db: -0.3,
          character: 5.0, true_peak: true, bands: 3 },
        // Measured: +3.7 dB RMS, p95 6 dB — the edge of the "no more than 6 dB" rule.
        { name: "loud", limiter: "adaptive", boost_db: 6.0, ceiling_db: -0.3,
          character: 5.0, true_peak: true, bands: 3 },
        // For material that will be re-encoded: the deeper ceiling costs 0.13 dB of RMS and buys the
        // room an encoder needs.
        { name: "streaming", limiter: "adaptive", boost_db: 3.0, ceiling_db: -0.8,
          character: 5.0, true_peak: true, bands: 3 }
    ]

    readonly property var keys: [
        "engine:master.limiter", "engine:master.boost_db", "engine:master.ceiling_db",
        "engine:master.character", "engine:master.true_peak", "engine:master.bands"
    ]
    readonly property string labelKey: "engine:master.preset"
    // Names read once per refresh, never inside a binding: an invokable called from a binding answers
    // once and never again (the same rule SettingRow follows for the device lists).
    property var savedNames: []

    // A number the file holds, or the engine's own default when it says nothing: a file without a
    // [master] section is the normal case, not an error, and a preset saved from it must carry the
    // defaults rather than zeros.
    function numberOr(path, fallback) {
        const value = Settings.value(path);
        if (value === undefined || value === null || String(value) === "") {
            return fallback;
        }
        const parsed = Number(value);
        return parsed === parsed ? parsed : fallback;
    }

    // What the six values are right now, as the file holds them.
    function currentValues() {
        const limiter = Settings.value(bar.keys[0]);
        return {
            limiter: (limiter === undefined || limiter === null || String(limiter) === "")
                     ? "peak" : String(limiter),
            boost_db: bar.numberOr(bar.keys[1], 0.0),
            ceiling_db: bar.numberOr(bar.keys[2], -0.3),
            character: bar.numberOr(bar.keys[3], 5.0),
            true_peak: Settings.value(bar.keys[4]) === true,
            bands: bar.numberOr(bar.keys[5], 1)
        };
    }

    function sameAs(first, second) {
        return String(first.limiter) === String(second.limiter)
            && Math.abs(Number(first.boost_db) - Number(second.boost_db)) < 0.05
            && Math.abs(Number(first.ceiling_db) - Number(second.ceiling_db)) < 0.05
            && Math.abs(Number(first.character) - Number(second.character)) < 0.05
            && Boolean(first.true_peak) === Boolean(second.true_peak)
            && Number(first.bands) === Number(second.bands)
    }

    function presetByName(name) {
        for (let index = 0; index < bar.builtinPresets.length; ++index) {
            if (bar.builtinPresets[index].name === name) {
                return bar.builtinPresets[index];
            }
        }
        if (bar.savedNames.indexOf(name) >= 0) {
            return Presets.values(name);
        }
        return undefined;
    }

    function refresh() {
        const model = [];
        for (let index = 0; index < bar.builtinPresets.length; ++index) {
            model.push(bar.builtinPresets[index].name);
        }
        const saved = Presets.names();
        bar.savedNames = saved;
        for (let index = 0; index < saved.length; ++index) {
            model.push(saved[index]);
        }
        model.push("custom");
        chooser.model = model;
        // The numbers decide, not the label: a hand on "Master processing" changes the combination,
        // and a label left over from the last preset would keep naming a preset the values no longer
        // are (owner's report, 30.11: off after streaming still read "streaming"). The label is only
        // the DJ's own name for the numbers that do match — two presets can hold the same values.
        const values = bar.currentValues();
        const candidates = [];
        for (let index = 0; index < bar.builtinPresets.length; ++index) {
            if (bar.sameAs(values, bar.builtinPresets[index])) {
                candidates.push(bar.builtinPresets[index].name);
            }
        }
        for (let index = 0; index < saved.length; ++index) {
            if (bar.sameAs(values, Presets.values(saved[index]))) {
                candidates.push(saved[index]);
            }
        }
        const label = Settings.value(bar.labelKey);
        const labelText = label === undefined || label === null ? "" : String(label);
        let matched = candidates.length > 0 ? candidates[0] : "custom";
        if (candidates.indexOf(labelText) >= 0) {
            matched = labelText;
        }
        chooser.currentIndex = model.indexOf(matched);
        if (chooser.currentIndex < 0) {
            chooser.currentIndex = model.indexOf("custom");
        }
        status.text = matched === "custom" ? qsTr("these values match no preset")
                                           : qsTr("the values match %1").arg(matched);
    }

    function apply(values) {
        if (values === undefined) {
            return;
        }
        Settings.set(bar.keys[0], String(values.limiter));
        Settings.set(bar.keys[1], Number(values.boost_db));
        Settings.set(bar.keys[2], Number(values.ceiling_db));
        Settings.set(bar.keys[3], Number(values.character));
        Settings.set(bar.keys[4], Boolean(values.true_peak));
        Settings.set(bar.keys[5], Number(values.bands));
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 6

        Label {
            text: qsTr("Preset")
            color: UiSettings.themeText
            font.pixelSize: 11
            Layout.preferredWidth: 120
        }

        ComboBox {
            id: chooser
            objectName: "masterPresetChooser"
            Layout.fillWidth: true
            Layout.maximumWidth: 260
            font.pixelSize: 11
            Component.onCompleted: bar.refresh()
            onActivated: {
                const name = chooser.currentText;
                if (name === "custom") {
                    status.text = qsTr("adjust the values below, or save them as a new preset");
                    return;
                }
                const values = bar.presetByName(name);
                bar.apply(values);
                Settings.set(bar.labelKey, name);
                status.text = qsTr("applied %1").arg(name);
            }
        }

        Item { Layout.fillWidth: true }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: 6

        Label {
            text: qsTr("Save as")
            color: UiSettings.themeTextDim
            font.pixelSize: 10
            Layout.preferredWidth: 120
        }

        TextField {
            id: nameField
            objectName: "masterPresetName"
            Layout.fillWidth: true
            Layout.maximumWidth: 200
            font.pixelSize: 11
            placeholderText: qsTr("preset name")
            selectByMouse: true
        }

        HoverButton {
            objectName: "masterPresetSave"
            text: qsTr("Save")
            font.pixelSize: 10
            enabled: nameField.text.trim() !== ""
            onClicked: {
                const name = nameField.text.trim();
                if (Presets.save(name, bar.currentValues())) {
                    Settings.set(bar.labelKey, name);
                    nameField.text = "";
                    bar.refresh();
                    status.text = qsTr("saved %1").arg(name);
                } else {
                    status.text = Presets.problem();
                }
            }
        }

        HoverButton {
            objectName: "masterPresetRemove"
            text: qsTr("Remove")
            font.pixelSize: 10
            enabled: bar.savedNames.indexOf(chooser.currentText) >= 0
            onClicked: {
                const name = chooser.currentText;
                if (Presets.remove(name)) {
                    bar.refresh();
                    status.text = qsTr("removed %1").arg(name);
                } else {
                    status.text = Presets.problem();
                }
            }
        }

        Item { Layout.fillWidth: true }
    }

    Label {
        id: status
        objectName: "masterPresetStatus"
        text: qsTr("the values match no preset")
        color: UiSettings.themeTextDim
        font.pixelSize: 10
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
        Layout.leftMargin: 126
    }

    Connections {
        target: Presets
        function onChanged() { bar.refresh() }
    }

    Connections {
        target: Settings
        function onChanged(path) {
            // The bar reads the master lines only: any other change leaves it where it was.
            if (path === "" || String(path).startsWith("engine:master.")) {
                bar.refresh();
            }
        }
    }
}
