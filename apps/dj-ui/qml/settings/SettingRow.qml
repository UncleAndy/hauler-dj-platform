import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import DjPlatform.Ui 1.0
import "../controls"

// One line of the settings window: a name, a control, and where the value lands.
//
// The value is never copied into the window as its own truth: it is read from the owner every time the model says
// something changed, and written through the owner when the DJ moves the control. A control that keeps its own copy
// drifts from the file the engine reads, and the drift is only noticed at the next start.
Item {
    id: row

    property string label: ""
    property string path: ""
    // Two lines can point at one path — a choice and a check of the same device — so a line may name itself.
    property string itemName: ""
    // "switch" | "choice" | "slider" | "number" | "text" | "check" | "device" | "pair" | "heading"
    property string kind: "text"
    // The collection folders, when this row is one. Read in reload(), not in a binding: an invokable called from a
    // binding answers once and never again (the lock on the headphone row taught that the hard way).
    property var folders: []
    // What the engine answered about the device (kind "check").
    property string answer: ""
    property var values: []
    // MIDI port rows (kind "midi_port"): the direction to list and the ports the system named.
    property string midiPortDirection: ""
    property var midiPortChoices: []
    // The value to show when the file does not carry this key yet: the default the engine applies. A choice that shows
    // the first word of its list instead tells the DJ a setting he does not have (the FX keys, 25.11).
    property string fallback: ""
    // What this line is for, in a sentence or two: shown as a tooltip when the pointer rests on the label. The window
    // carries a description for every line, and the check refuses to pass when one is missing — a settings window that
    // does not say what a value does is a list of words.
    property string hint: ""
    property real from: 0
    property real to: 1
    property int decimals: 2
    property bool restart: Settings ? Settings.needsRestart(path) : false
    // The value is written to its file, but nothing in this build reads it: it is locked and labelled instead of
    // looking like a switch that works.
    property bool unsupported: Settings ? Settings.isUnsupported(path) : false
    // Some values are the hardware's while a controller is in use: the S4 MK3 has its own headphone volume and its own
    // cue/master knob, and a second control for the same job would fight the hand that is already turning it.
    // Settings this build stores but does not yet obey: the row stays visible and locked, and the hint says
    // why, because a control that looks free and does nothing is worse than one that says so.
    property string barePath: path.indexOf(":") >= 0 ? path.slice(path.indexOf(":") + 1) : path
    property bool lockedAlso: barePath === "record.sample_rate"
    // The hardware's own knobs, matched on the bare path: the row's path carries its file prefix.
    property bool hardwareOwned: (barePath === "audio.headphones.gain"
                                  || barePath === "audio.headphones.mix")
                                 && (Settings ? Settings.hardwareOwnsCue() : false)
    // Every control asks this one question, so a locked row cannot be half locked.
    property bool locked: hardwareOwned || lockedAlso || unsupported
    // A line that only makes sense under one setting of another line: the headphone device is chosen by name only in
    // the "device" mode, and in the other modes the engine picks it. The control stays visible and locked — hiding it
    // would leave the DJ wondering where the device went (owner's report, 21.11).
    property string gatePath: ""
    // The family whose profile group this row belongs to. A row with a family is hidden while the window looks at
    // another family's controller; rows without one are always visible.
    property string family: ""
    // A second condition, for a line whose openness depends on two things at once: the cue has channels only where the
    // mode lets the DJ choose and the interface has a spare pair to give.
    property string alsoPath: ""
    property string alsoValue: ""
    // Which line names the device the pairs belong to.
    property string pairDevicePath: "engine:audio.device"
    // Which half of a pair this row is: 0 or 1. A pair is written by two rows, one channel each — a DJ in a booth with
    // an odd interface numbers his sockets, not pairs (owner's decision, 21.11).
    property int pairSide: -1
    // Which device's channel count the list is built from.
    property string channelDevicePath: "engine:audio.device"
    // "None" is offered for the cue, never for the main output: silence on the main output is not a route.
    property bool allowNone: false
    property var channelChoices: []
    // A check is worth its own line only when there is a second device to ask about: the main line already answers for the
    // main one (owner's decision, 21.11).
    property bool onlyWhenDistinct: false
    property bool distinct: true
    property var gateValues: []
    // A row whose parameters mean nothing without the mode above it is hidden, not dimmed: a grey line
    // a DJ cannot use is a line he still reads (owner's report, 30.11 — a preset that chose `peak` left
    // the maximizer's five rows on screen).
    property bool hideWhenClosed: false
    // The gate's value is read in reload(), not inside the binding: a binding cannot see the inside of an invokable, so
    // `Settings.value()` in a binding would answer once and never again — and the line stayed locked in every mode.
    property string gateValue: ""
    property string alsoCurrent: ""
    readonly property bool open: (row.gatePath === "" ? true : row.gateValues.indexOf(row.gateValue) >= 0)
                                 && (row.alsoPath === "" ? true : row.alsoCurrent === row.alsoValue)
    // A list of numbers: the file holds `48000`, and a control that carried the text would write it as a string the
    // engine then refuses to read.
    property bool numeric: false
    /// Show the explicit Enabled/Disabled word next to a switch (Ableton Link guidelines: the state
    /// is always written out in the settings list).
    property bool showStateWord: false

    signal edited(var value)

    // The row is as tall as what it holds, and never less than one line: a multi-line row (the collection table) has
    // to push the next line down instead of being drawn over it (owner's report, 22.11).
    implicitHeight: Math.max(30, inner.implicitHeight)
    implicitWidth: 600
    visible: (!row.onlyWhenDistinct || row.distinct)
              && (row.family === ""
                  || row.family === Settings.chosenDeviceFamily)
              && (!row.hideWhenClosed || row.open)

    // `engine:audio.block_frames` reads as `settingRow_engine_audio_block_frames`: a check has to find the very line
    // the hand would use, not a copy of it.
    objectName: itemName !== "" ? itemName : ("settingRow_" + path.replace(/[:.]/g, "_"))

    // What the list offers. The engine is asked in reload(), never inside a binding: a binding cannot see the inside of
    // an invokable, so a list read in one would be a list from the first moment and never again.
    property var engineDevices: []
    property var enginePairs: []
    readonly property var choices: row.pairSide >= 0 ? row.channelChoices
                                   : row.kind === "device" ? row.engineDevices
                                   : row.kind === "pair" ? row.enginePairs
                                   : row.kind === "midi_port" ? row.midiPortChoices
                                   : row.values
    // The value stored in the file stays visible even when the device it names is no longer plugged in: hiding it
    // would look like the setting had been lost.
    readonly property var offered: {
        const list = [];
        for (let index = 0; index < row.choices.length; ++index) {
            list.push(String(row.choices[index]));
        }
        if (row.currentText !== "" && list.indexOf(row.currentText) < 0) {
            list.push(row.currentText);
        }
        return list;
    }
    readonly property bool asList: row.pairSide >= 0 ? row.channelChoices.length > 0
                                   : row.kind === "device" || row.kind === "pair"
                                   ? row.choices.length > 0
                                   : row.kind === "midi_port" ? row.choices.length > 0
                                   : row.kind === "choice"
    // A row that shows neither a list nor a field is a row the DJ cannot see: this is what "the setting is not there"
    // looks like when the engine had no answer (owner's report, 21.11).
    /// A folder the DJ picks: what the engine will use, shown as a path, never as an empty box.
    readonly property bool asDirectory: row.kind === "directory"
    /// The folder in force: the stored one, or the home folder the engine falls back to.
    readonly property string shownFolder: row.currentText !== "" ? row.currentText : Settings.homeFolder()

    readonly property bool asField: row.kind === "text" || row.kind === "directory"
                                    || ((row.kind === "device" || row.kind === "pair") && !row.asList)
                                    || (row.kind === "midi_port" && !row.asList)
                                    // A channel row with no device to ask still takes a number by hand: an organ that
                                    // shows neither a list nor a field is a row that is not there at all.
                                    || (row.pairSide >= 0 && !row.asList)

    property var current: undefined
    readonly property string currentText: row.current === undefined || row.current === null
                                       ? "" : String(row.current)

    // A key the file does not have is "nothing", not the word "undefined": `String(undefined)` in QML is a string, and
    // it went to the engine as a device name (found by the check, 21.11).
    function text(path) {
        const value = Settings.value(path);
        return value === undefined || value === null ? "" : String(value);
    }

    // A key the file does not have is the engine's own default, not the bottom of the range: the row names that
    // default in `fallback` (the same word a choice and a switch already read), and only a row that names none
    // starts at its lower bound. Showing `from` here told the DJ port 1 where the engine sends to 7700.
    function fallbackNumber(elseValue) {
        const number = Number(row.fallback);
        return row.fallback !== "" && !Number.isNaN(number) ? number : elseValue;
    }

    function reload() {
        if (row.pairSide >= 0) {
            // One channel of a pair: the number the file holds, or "None" when there is none.
            const channel = Settings.channelAt(row.path, row.pairSide);
            row.current = channel < 0 ? "None" : channel;
            // The device's own numbering: the count comes from the list the device rows have already
            // asked for, not from a second process that opens the device to learn one number.
            const count = Number(Settings.deviceChannels(row.text(row.channelDevicePath)));
            const list = [];
            for (let index = 0; index < count; ++index) {
                list.push(String(index));
            }
            if (row.allowNone) {
                list.push("None");
            }
            row.channelChoices = list;
        } else if (row.path !== "") {
            row.current = Settings.value(row.path);
        }
        if (row.gatePath !== "") {
            row.gateValue = row.text(row.gatePath);
        }
        if (row.onlyWhenDistinct) {
            row.distinct = Settings.headphoneDeviceDiffers();
        }
        if (row.alsoPath !== "") {
            // Read here, not in the binding: an invokable called from a binding answers once and never again.
            row.alsoCurrent = row.text(row.alsoPath);
        }
        if (row.kind === "folders") {
            row.loadFolders();
        }
        if (row.kind === "device") {
            row.engineDevices = Settings.devices();
        } else if (row.kind === "pair") {
            // The pairs belong to the device the DJ picked above: a pair list that ignores the device is a list of
            // channel numbers that may not exist on the card.
            const device = row.pairDevicePath === "" ? "" : row.text(row.pairDevicePath);
            row.enginePairs = Settings.devicePairs(device);
        } else if (row.kind === "midi_port") {
            // "—" stands for "no port chosen": an empty key must not read as the first port in the system.
            const portList = Settings.midiPorts(row.midiPortDirection);
            row.midiPortChoices = portList.length > 0 ? ["—"].concat(portList) : [];
        }
        // Last, so the list it picks from is the one just read: a list that follows the file, not only
        // the hand — a preset written by another control is still a change of this row's value, and a
        // stale list keeps showing the old one.
        row.syncChoice();
    }

    function loadFolders() {
        row.folders = row.kind === "folders" ? Settings.collectionRoots() : [];
    }

    /// What the folder dialog's answer means when it lands in the field: a local file URL becomes a path.
    ///
    /// A dialog speaks URLs (`file:///home/x`) and the collection speaks paths; written through as it came, the URL
    /// became the shell's own folder with the URL glued to it — `…/file:/home/x` — and the collection scanned nothing
    /// (owner's report, 02.12: «странный путь относительно текущего пути… с префиксом file:»).
    function folderFromAnswer(answer) {
        let text = String(answer);
        if (!text.startsWith("file:")) {
            return text;
        }
        // `file:///home/x` loses its scheme and its slashes become the path's own; `file://localhost/home/x` keeps the
        // same path. A space arrives as `%20`, so the escape goes too — the field holds what the DJ would have typed.
        text = text.replace(/^file:\/\/(localhost)?/, "");
        try {
            return decodeURIComponent(text);
        } catch (error) {
            return text;
        }
    }

    function addFolder(path) {
        if (Settings.addCollectionRoot(path)) {
            row.loadFolders();
            return true;
        }
        return false;
    }

    function removeFolder(path) {
        if (Settings.removeCollectionRoot(path)) {
            row.loadFolders();
        }
    }

    function folderMissing(path) {
        return !Settings.collectionRootExists(path);
    }

    function write(value) {
        if (row.path === "" || !Settings) {
            return;
        }
        // A list of numbers is a number, whoever asked for the write: the engine's file reads `bit_depth = 16`,
        // and `"16"` stopped it from starting at all (owner's report, 01.12).
        if (row.numeric) {
            const number = Number(value);
            if (!Number.isNaN(number)) {
                value = number;
            }
        }
        if (row.pairSide >= 0) {
            const channel = String(value) === "None" ? -1 : Number(value);
            if (Settings.setChannelAt(row.path, row.pairSide, channel)) {
                row.reload();
                row.syncChoice();
                row.edited(value);
            }
            return;
        }
        if (Settings.set(row.path, value)) {
            row.reload();
            row.syncChoice();
            row.edited(value);
        }
    }

    /// Reload only when the change is one this line shows: its own value, the value that gates it, the
    /// line its channels or pairs come from, or a global change (an empty path, as a controller edit).
    /// Reloading every line on every write ran a process per line per edit (measured 21.12: ~130 children
    /// after one switch).
    function reloadFor(path) {
        if (path === "" || path === row.path || path === row.gatePath || path === row.alsoPath
            || path === row.channelDevicePath || path === row.pairDevicePath
            || (row.onlyWhenDistinct && path === "engine:audio.device")) {
            row.reload();
        }
    }

    Component.onCompleted: row.reload()
    Connections {
        target: Settings
        function onChanged(path) { row.reloadFor(String(path)) }
    }

    RowLayout {
        id: inner
        anchors.fill: parent
        spacing: 8

        Label {
            id: labelText
            Layout.preferredWidth: 200
            // The collection block and the devices block carry their own labels inside their frames; a second one on
            // the left would say it twice.
            visible: row.kind !== "folders" && row.kind !== "devices" && row.kind !== "heading"
                     && row.kind !== "ai"
            text: row.label
            color: row.open ? UiSettings.themeText : UiSettings.themeTextDim
            font.pixelSize: 11
            elide: Text.ElideRight

            HoverHandler { id: labelHover }
            ToolTip.visible: labelHover.hovered && row.hint !== ""
            ToolTip.text: row.unsupported
                         ? row.hint + "\n\n" + qsTr("Not wired yet: the value is stored, but the engine does not use it.")
                         : row.hint
            ToolTip.delay: 400
            ToolTip.timeout: 12000
        }

        // A section heading of the Controller page (Lighting, Modes — owner's 8 points): just a bold line, no value.
        Label {
            visible: row.kind === "heading"
            Layout.fillWidth: true
            text: row.label
            color: UiSettings.themeText
            font.pixelSize: 11
            font.bold: true
        }

        // A switch, for what is on or off.
        Switch {
            visible: row.kind === "switch"
            enabled: row.open && !row.locked
            Layout.preferredWidth: 60
            // A key the file does not have shows what the engine does without it: an absent switch is not
            // "off", and a fresh config with the beat match on by default must not read as a joint without it.
            checked: row.current === true
                     || (row.current === undefined && row.fallback === "true")
            onToggled: row.write(checked)
        }

        Label {
            visible: row.kind === "switch" && row.showStateWord
            text: row.current === true || (row.current === undefined && row.fallback === "true")
                  ? qsTr("Enabled") : qsTr("Disabled")
            color: row.current === true || (row.current === undefined && row.fallback === "true")
                   ? UiSettings.themeAccent : UiSettings.themeTextDim
            font.pixelSize: 10
            Layout.preferredWidth: 58
        }

        // A list of named choices. It carries text; the owner writes back the type the file already had.
        ComboBox {
            id: choice
            // A check has to find the very control the hand would use, one per row.
            objectName: "settingChoice_" + row.path.replace(/[:.]/g, "_")
            visible: row.asList
            enabled: row.open && !row.locked
            Layout.fillWidth: true
            Layout.maximumWidth: 320
            model: row.offered
            font.pixelSize: 11
            Component.onCompleted: row.syncChoice()
            onActivated: row.write(row.numeric ? Number(currentText)
                                               : (row.kind === "midi_port" && currentText === "—"
                                                  ? "" : currentText))
        }

        // A slider for a share between two ends, with the number beside it.
        Slider {
            visible: row.kind === "slider"
            enabled: row.open && !row.locked
            Layout.fillWidth: true
            Layout.maximumWidth: 220
            from: row.from
            to: row.to
            stepSize: 1 / Math.pow(10, row.decimals)
            value: row.current === undefined ? row.fallbackNumber(row.from) : Number(row.current)
            onMoved: row.write(value)
        }

        Label {
            visible: row.kind === "slider"
            Layout.preferredWidth: 48
            horizontalAlignment: Text.AlignRight
            text: Number(row.current === undefined ? row.fallbackNumber(row.from)
                                                    : row.current).toFixed(row.decimals)
            color: UiSettings.themeTextDim
            font.pixelSize: 11
        }

        SpinBox {
            visible: row.kind === "number"
            enabled: row.open && !row.locked
            Layout.preferredWidth: 120
            from: Math.round(row.from)
            to: Math.round(row.to)
            value: Math.round(row.current === undefined ? row.fallbackNumber(row.from)
                                                        : Number(row.current))
            editable: true
            onValueModified: row.write(value)
        }

        // A device the engine is asked about before the DJ commits a name to a file read at start.
        HoverButton {
            visible: row.kind === "check"
            enabled: row.open && !row.locked
            text: qsTr("Check")
            font.pixelSize: 10
            padding: 3
            onClicked: row.answer = Settings.describeDevice(String(row.current !== undefined
                                                                 ? row.current : ""))
        }
        Label {
            visible: row.kind === "check"
            Layout.fillWidth: true
            text: row.answer
            color: row.answer.startsWith(qsTr("no answer")) ? UiSettings.themeWarning : UiSettings.themeTextDim
            font.pixelSize: 10
            elide: Text.ElideRight
        }

        // The collection folders, in one framed block of their own: the label, the table, the path field with its
        // picker, and the two buttons. Every size here is a number and every child is anchored to its neighbour — the
        // layout negotiation froze the table at zero height twice, and the owner has already told me twice what he sees
        // instead of what I intended (22.11): no header row, the frame ending under the fourth row, and the whole block
        // told apart from the page.
        Rectangle {
            id: folderBlock
            objectName: "folderBlock"
            visible: row.kind === "folders"
            // Plain width and height, not Layout.*: in this row the layout left the block zero-sized (measured:
            // block x 481..481, y 170..170) while the children kept their own geometry. The block spans the whole row:
            // its own label lives inside the frame, so there is no 200 px label column to leave room for, and the table
            // ends at the same 8 px from the frame as it starts (owner's report, 22.11).
            width: parent.width
            height: 184
            // The layout takes a child's implicit height, not its set height: without this the page believed the row was
            // one line tall and scrolled no further than that, while the block went on for thousands of pixels below
            // (owner's report, 29.11: the tables below cannot be scrolled to).
            Layout.preferredHeight: height
            color: UiSettings.themeRaised
            border.color: UiSettings.themeTextDim
            border.width: 1
            radius: 3

            Label {
                id: folderTitle
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.leftMargin: 8
                anchors.rightMargin: 8
                anchors.topMargin: 8
                height: 16
                text: row.label
                color: UiSettings.themeText
                font.pixelSize: 11
                font.bold: true
                elide: Text.ElideRight

                HoverHandler { id: blockTitleHover }
                ToolTip.visible: blockTitleHover.hovered && row.hint !== ""
                ToolTip.text: row.hint
                ToolTip.delay: 400
                ToolTip.timeout: 12000
            }

            // Four rows of 20 px and a 1 px border on each side: 82 px, so the bottom border sits under the fourth row
            // instead of hanging below it.
            Rectangle {
                id: folderFrame
                objectName: "folderTable"
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: folderTitle.bottom
                anchors.leftMargin: 8
                anchors.rightMargin: 8
                anchors.topMargin: 6
                height: 82
                color: UiSettings.themeBackground
                border.color: UiSettings.themeTextDim
                border.width: 1
                clip: true

                // Empty cells under the rows: an empty table still reads as a table, and the last cell's border is the
                // frame's own border.
                Column {
                    anchors.fill: parent
                    anchors.margins: 1
                    spacing: 0

                    Repeater {
                        model: 4
                        Rectangle {
                            width: parent ? parent.width : 0
                            height: 20
                            color: "transparent"
                            border.color: UiSettings.themeTextDim
                            border.width: 1
                        }
                    }
                }

                ListView {
                    id: folderList
                    objectName: "folderRows"
                    anchors.fill: parent
                    anchors.margins: 1
                    clip: true
                    model: row.folders
                    currentIndex: -1
                    boundsBehavior: Flickable.StopAtBounds
                    ScrollBar.vertical: ScrollBar {}

                    delegate: Rectangle {
                        required property var modelData
                        required property int index
                        width: folderList.width
                        height: 20
                        color: folderList.currentIndex === index ? UiSettings.themeAccentDim : UiSettings.themeBackground
                        border.color: UiSettings.themeTextDim
                        border.width: 1

                        Label {
                            anchors.left: parent.left
                            anchors.leftMargin: 4
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - 8
                            text: modelData
                            // A folder that is gone is shown as gone: a quiet line would promise tracks that are not
                            // there any more.
                            color: row.folderMissing(modelData) ? UiSettings.themeWarning : UiSettings.themeText
                            font.pixelSize: 10
                            elide: Text.ElideLeft
                        }

                        MouseArea {
                            anchors.fill: parent
                            onClicked: folderList.currentIndex = index
                        }
                    }
                }
            }

            Row {
                id: folderPathRow
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: folderFrame.bottom
                anchors.leftMargin: 8
                anchors.rightMargin: 8
                anchors.topMargin: 6
                height: 26
                spacing: 4

                TextField {
                    id: folderField
                    objectName: "folderAddField"
                    width: parent.width - browseButton.width - parent.spacing
                    height: parent.height
                    font.pixelSize: 11
                    placeholderText: qsTr("/path/to/music")
                    onAccepted: row.addFolder(text)
                }

                // A path is easier to pick than to type. The dialog only fills the field: a folder becomes part of the
                // collection when the DJ presses Add, not when he closes a window.
                HoverButton {
                    id: browseButton
                    objectName: "folderBrowse"
                    width: 28
                    height: parent.height
                    text: qsTr("…")
                    font.pixelSize: 11
                    onClicked: folderDialog.open()
                }
            }

            Row {
                id: folderButtons
                anchors.left: parent.left
                anchors.top: folderPathRow.bottom
                anchors.leftMargin: 8
                anchors.topMargin: 6
                height: 26
                spacing: 8

                HoverButton {
                    id: folderAddButton
                    objectName: "folderAdd"
                    height: parent.height
                    text: qsTr("Add")
                    font.pixelSize: 9
                    enabled: folderField.text.trim() !== ""
                    onClicked: {
                        // The field keeps what the DJ typed when nothing was added: a path the collection cannot take is
                        // an answer, and clearing the text hid it (owner's report, 02.12).
                        if (row.addFolder(folderField.text)) {
                            folderField.text = "";
                        }
                    }
                }

                HoverButton {
                    id: folderRemoveButton
                    objectName: "folderRemove"
                    height: parent.height
                    text: qsTr("Remove")
                    font.pixelSize: 9
                    enabled: folderList.currentIndex >= 0
                    onClicked: {
                        if (folderList.currentIndex >= 0) {
                            row.removeFolder(row.folders[folderList.currentIndex]);
                            folderList.currentIndex = -1;
                        }
                    }
                }
            }

            FolderDialog {
                id: folderDialog
                // Named so a check can hand it a folder and press the same button the DJ presses: the dialog's answer is
                // what went wrong (a URL in a list of paths), and a check that calls the row's function instead skips
                // exactly the line that broke (owner's report, 02.12).
                objectName: "folderDialog"
                title: qsTr("Choose a music folder")
                // The dialog's answer goes through the same conversion the check measures: a URL becomes a path.
                onAccepted: folderField.text = row.folderFromAnswer(folderDialog.selectedFolder)
            }
        }

        // The registered controllers, in a framed block of their own: who is registered, which profile each uses, and
        // the add / remove / re-profile verbs. The block routes the controller's own command line, so the window and a
        // person typing commands agree about the same file.
        // Only the controllers line carries this block. Declared here unconditionally it was built for every settings
        // line — dozens of copies per page, each asking the controller program about devices and each starting with
        // nothing chosen (owner's report: no keys shown, and a chosen profile never stayed; the window's log showed
        // the same two commands repeating twenty times a second).
        // The beat model's block: one button and the line that says what measures the tempo now. Its dialog is
        // the panel the top bar used to open, with the same objectNames (owner's request, 02.12).
        Loader {
            id: aiLoader
            visible: row.kind === "ai"
            active: row.kind === "ai"
            width: parent.width - 28
            height: aiLoader.item !== null ? aiLoader.item.contentHeight : 74
            Layout.preferredHeight: height
            sourceComponent: aiBlock
        }

        Component {
            id: aiBlock

            AiModelBlock {
                width: aiLoader.width
            }
        }

        Loader {
            id: controllersLoader
            visible: row.kind === "devices"
            active: row.kind === "devices"
            // Narrower than the page and shorter than the window's own scroll bar area: the block's frame must not
            // run under the window's scrollbar or let its lists draw past its bottom border (owner's 7d.7 report).
            width: parent.width - 28
            // The block is as tall as its own tables ask (SettingsDevices.contentHeight): the S4 has far more rows of
            // lights than the F1, and a guessed number left the last table hanging below the frame (owner's report,
            // 29.11).
            height: controllersLoader.item !== null ? controllersLoader.item.contentHeight : 1010
            Layout.preferredHeight: height
            sourceComponent: controllersBlock
        }

        Component {
            id: controllersBlock

            SettingsDevices {
                width: controllersLoader.width
                height: controllersLoader.height
            }
        }

        TextField {
            id: fieldBox
            objectName: "settingField_" + row.path.replace(/[:.]/g, "_")
            visible: row.asField
            enabled: row.open && !row.locked
            Layout.fillWidth: true
            Layout.maximumWidth: 300
            font.pixelSize: 11
            // An empty folder setting is the home folder, and saying so beats a box with nothing in it
            // (owner's report, 30.11).
            text: row.asDirectory ? row.shownFolder : row.currentText
            // The grey text names the engine's default when the row knows it: "by default" alone leaves the DJ
            // guessing which address or path the engine is using while the key is absent.
            placeholderText: row.fallback !== "" ? row.fallback : qsTr("by default")
            // Room for the picker inside the field: a path is easier to pick than to type, and the folder
            // the DJ already has open is the one he means (owner's request, 30.11).
            rightPadding: row.asDirectory ? 92 : 8
            onEditingFinished: row.write(text)

            HoverButton {
                objectName: "recordFolderPick"
                visible: row.asDirectory
                enabled: row.open && !row.locked
                anchors.right: parent.right
                anchors.rightMargin: 4
                anchors.verticalCenter: parent.verticalCenter
                width: 82
                height: Math.max(18, parent.height - 8)
                font.pixelSize: 10
                padding: 2
                text: qsTr("Choose…")
                onClicked: folderPicker.open()
            }
        }

        // The same dialog the collection folders use, so picking a folder looks and works the same way
        // wherever the window asks for one.
        FolderDialog {
            id: folderPicker
            title: qsTr("Where the recordings go")
            currentFolder: row.shownFolder !== "" ? "file://" + row.shownFolder : "file:///"
            onAccepted: row.write(Settings.localPath(selectedFolder))
        }

        Label {
            Layout.fillWidth: true
            // The collection table and the devices block carry their own explanation inside the frame, and a hint that
            // shares the width with it leaves the table with none.
            visible: row.kind !== "folders" && row.kind !== "devices"
            // Why a device is typed rather than chosen: the engine could not be asked, and saying so is better than a
            // list that silently is not one.
            text: !row.open
                  ? qsTr("chosen by the mode")
                  : (row.unsupported
                     ? qsTr("does nothing yet")
                     : (row.restart
                        ? qsTr("after restart")
                        : (row.asField && row.kind !== "text"
                           ? qsTr("the engine named nothing; type it") : "")))
            color: row.unsupported ? UiSettings.themeWarning : UiSettings.themeTextDim
            font.pixelSize: 9
            elide: Text.ElideRight
        }
    }

    // Keeping the list on the value the file has, rather than on the first entry: an unset key must not show as if
    // the first choice had been made.
    function syncChoice() {
        if (!row.asList) {
            return;
        }
        const wanted = row.currentText !== "" ? row.currentText : row.fallback;
        const index = row.offered.indexOf(wanted);
        choice.currentIndex = index >= 0 ? index : 0;
        if (row.pairSide >= 0 && row.current !== undefined) {
            // A channel row shows what it has, and "None" when it has nothing: an empty list is not a state.
            choice.currentIndex = row.offered.indexOf(row.currentText);
        }
    }
}
