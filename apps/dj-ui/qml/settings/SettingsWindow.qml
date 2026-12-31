import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import DjPlatform.Ui 1.0
import "../controls"

// The settings window (plan `.hermes/plans/2026-11-21_120622-settings-window.md`).
//
// The window is a view over SettingsModel and nothing else: every line names a path, the model says which file owns
// it, and the control writes through that owner. Lines that only the engine reads at start are marked "after restart",
// lines this build stores but does not apply are marked "does nothing yet", and the launcher's button restarts only
// the engine (or only the controller) when a device or routing change asks for it — the window stays where it is.
// A modal popup, not an overlay item: modality is what stops the mouse wheel over this window from reaching the
// waveform behind it and zooming the deck under the DJ's hand (owner's report, 21.11).
Popup {
    id: window
    objectName: "settingsWindow"
    modal: true
    focus: true
    closePolicy: Popup.CloseOnEscape
    anchors.centerIn: Overlay.overlay
    width: Overlay.overlay ? Overlay.overlay.width : 0
    height: Overlay.overlay ? Overlay.overlay.height : 0
    padding: 0

    /// The window's content is built on the first open, not when the shell loads: every settings row
    /// asks the model for its value and the controller block starts a device scan, and none of that
    /// belongs in the startup of the deck window (owner's report, 16.12: startup lag and a transient
    /// MIDI device). It stays built after the first open so reopening keeps the page and its state.
    property bool contentLoaded: false
    /// A section to raise when the window opens (the Ableton Link button asks for `link`).
    property string requestedSection: ""
    onClosed: window.requestedSection = ""
    function openSection(key) {
        window.requestedSection = String(key)
        window.open()
    }
    onAboutToShow: window.contentLoaded = true
    onVisibleChanged: if (visible) window.contentLoaded = true

    // The theme sets belong to UiSettings, which owns the palette; the model only routes writes.
    readonly property var themeNames: UiSettings.themeSets()
    /// The colours a point can wear: the same names the controller lights use, so a colour is something a DJ can
    /// say out loud rather than a hexadecimal number he has to copy.
    readonly property var pointColourNames: ["red", "carrot", "orange", "honey", "yellow", "lime", "green",
                                             "cyan", "deepskyblue", "blue", "violet", "magenta", "pink",
                                             "white", "silver", "grey", "black"]

    // A dimmed field: the panels behind stay visible, so the DJ keeps his place, and a click on it closes the window.
    background: Rectangle {
        color: "#99000000"
        MouseArea {
            anchors.fill: parent
            onClicked: window.close()
        }
    }

    contentItem: Item {
        Loader {
            id: panelLoader
            anchors.fill: parent
            active: window.contentLoaded
            sourceComponent: panelComponent
        }
    }

    Component {
        id: panelComponent

        Rectangle {
            id: panel
            objectName: "settingsPanel"
            anchors.centerIn: parent
            width: Math.max(320, Math.min(parent.width - 60, 820))
            height: Math.max(240, Math.min(parent.height - 60, 560))
        color: UiSettings.themeBackground
        border.color: UiSettings.themeTextDim
        border.width: 1
        radius: 4

        property string restartNotice: ""

        Connections {
            target: window
            function onAboutToShow() { pages.applyRequested() }
        }

        function askRestart(kind) {
            const ok = kind === "controller" ? Settings.restartController() : Settings.restartEngine();
            if (ok) {
                panel.restartNotice = kind === "controller" ? qsTr("restarting controller...")
                                                            : qsTr("restarting engine...");
            } else {
                panel.restartNotice = qsTr("the launcher did not accept the restart");
            }
            restartClear.restart();
        }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 12
            spacing: 8

            RowLayout {
                Layout.fillWidth: true
                Label {
                    text: qsTr("Settings")
                    color: UiSettings.themeText
                    font.pixelSize: 14
                    font.bold: true
                }
                Item { Layout.fillWidth: true }
                Label {
                    objectName: "settingsRestartNotice"
                    visible: panel.restartNotice !== ""
                    text: panel.restartNotice
                    color: UiSettings.themeAccent
                    font.pixelSize: 10
                }
                HoverButton {
                    objectName: "settingsRestartEngine"
                    visible: Settings.canRestartEngine()
                    text: qsTr("Restart engine")
                    font.pixelSize: 10
                    padding: 4
                    onClicked: panel.askRestart("engine")
                }
                HoverButton {
                    objectName: "settingsRestartController"
                    visible: Settings.canRestartController()
                    text: qsTr("Restart controller")
                    font.pixelSize: 10
                    padding: 4
                    onClicked: panel.askRestart("controller")
                }
                HoverButton {
                    objectName: "settingsClose"
                    text: qsTr("Close")
                    font.pixelSize: 11
                    onClicked: window.close()
                }
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                spacing: 12

                // The sections, on the left.
                ColumnLayout {
                    objectName: "settingsNav"
                    // A set width, not a preference: the list of sections is a margin, and a margin that can grow
                    // takes the room the parameters need (owner's report, 21.11).
                    Layout.preferredWidth: 176
                    Layout.minimumWidth: 176
                    Layout.maximumWidth: 176
                    Layout.fillWidth: false
                    Layout.fillHeight: true
                    spacing: 2
                    Repeater {
                        model: window.sections
                        HoverButton {
                            required property var modelData
                            required property int index
                            objectName: "settingsSection_" + modelData.key
                            Layout.fillWidth: true
                            text: modelData.title
                            font.pixelSize: 11
                            padding: 4
                            checkable: true
                            checked: pages.currentIndex === index
                            onClicked: pages.currentIndex = index
                        }
                    }
                    Item { Layout.fillHeight: true }
                }

                Rectangle {
                    objectName: "settingsContent"
                    Layout.fillWidth: true
                    Layout.minimumWidth: 320
                    Layout.fillHeight: true
                    color: "transparent"
                    border.color: UiSettings.themeTextDim
                    border.width: 1

                    StackLayout {
                        id: pages
                        objectName: "settingsPages"
                        anchors.fill: parent
                        anchors.margins: 8
                        currentIndex: 0
                        /// Pages are built the first time the DJ opens them: all eighteen pages built at once
                        /// froze the first open for two seconds (owner's report, 21.12).
                        property int builtPages: 0
                        function pageIsBuilt(page) {
                            return page === currentIndex || ((builtPages >> page) & 1) === 1;
                        }
                        function markPageBuilt(page) {
                            if (page >= 0 && ((builtPages >> page) & 1) === 0) {
                                builtPages = builtPages | (1 << page);
                            }
                        }
                        onCurrentIndexChanged: markPageBuilt(currentIndex)
                        function applyRequested() {
                            const key = window.requestedSection;
                            if (key === "") {
                                return;
                            }
                            const list = window.sections;
                            for (let index = 0; index < list.length; ++index) {
                                if (list[index].key === key) {
                                    pages.currentIndex = index;
                                    return;
                                }
                            }
                        }
                        property string requested: window.requestedSection
                        onRequestedChanged: applyRequested()
                        Component.onCompleted: {
                            markPageBuilt(currentIndex);
                            applyRequested();
                        }

                        Repeater {
                            model: window.sections

                            Flickable {
                                id: settingsPage
                                objectName: "settingsPage"
                                required property var modelData
                                required property int index
                                contentWidth: width
                                contentHeight: pageBody.height
                                clip: true
                                ScrollBar.vertical: ScrollBar {}

                                // The page's content is built the first time the page is current; after that it
                                // stays, so coming back keeps its scroll and its state.
                                Loader {
                                    id: pageBody
                                    width: pages.width - 8
                                    active: pages.pageIsBuilt(settingsPage.index)
                                    sourceComponent: pageComponent
                                }

                                Component {
                                    id: pageComponent

                                ColumnLayout {
                                    id: sectionColumn
                                    width: pageBody.width
                                    spacing: 2

                                    Label {
                                        text: settingsPage.modelData.about
                                        visible: settingsPage.modelData.about !== ""
                                        wrapMode: Text.WordWrap
                                        Layout.fillWidth: true
                                        color: UiSettings.themeTextDim
                                        font.pixelSize: 10
                                    }

                                    // Each of these belongs to one page only, so a Loader keeps the other
                                    // pages from building a hidden copy: eighteen copies of the preset bar
                                    // asked the engine on every change and were 126 of the 220 processes of
                                    // the first open.
                                    Loader {
                                        Layout.fillWidth: true
                                        active: settingsPage.modelData.key === "keyboard"
                                        visible: active
                                        sourceComponent: Component { KeyboardPage { } }
                                    }

                                    Loader {
                                        Layout.fillWidth: true
                                        active: settingsPage.modelData.key === "mcp"
                                        visible: active
                                        sourceComponent: Component { SettingsMcp { } }
                                    }

                                    Loader {
                                        Layout.fillWidth: true
                                        active: settingsPage.modelData.key === "master"
                                        visible: active
                                        sourceComponent: Component { PresetBar { } }
                                    }

                                    Repeater {
                                        model: modelData.rows

                                        SettingRow {
                                            required property var modelData
                                            Layout.fillWidth: true
                                            label: modelData.label
                                            hint: modelData.hint === undefined ? "" : modelData.hint
                                            path: modelData.path
                                            kind: modelData.kind === undefined ? "text" : modelData.kind
                                            values: modelData.values === undefined ? [] : modelData.values
                                            fallback: modelData.fallback === undefined ? "" : String(modelData.fallback)
                                            pairSide: modelData.pairSide === undefined ? -1 : modelData.pairSide
                                            allowNone: modelData.allowNone === true
                                            channelDevicePath: modelData.channelDevicePath === undefined
                                                               ? "engine:audio.device" : modelData.channelDevicePath
                                            gatePath: modelData.gatePath === undefined ? "" : modelData.gatePath
                                            gateValues: modelData.gateValues === undefined
                                                        ? [] : modelData.gateValues
                                            hideWhenClosed: modelData.hideWhenClosed === true
                                            itemName: modelData.name === undefined ? "" : modelData.name
                                            midiPortDirection: modelData.midiPortDirection === undefined
                                                               ? "" : modelData.midiPortDirection
                                            showStateWord: modelData.showStateWord === true
                                            onlyWhenDistinct: modelData.onlyWhenDistinct === true
                                            alsoPath: modelData.alsoPath === undefined ? "" : modelData.alsoPath
                                            alsoValue: modelData.alsoValue === undefined
                                                       ? "" : modelData.alsoValue
                                            onEdited: function (value) {
                                                // The headphones are a decision about other lines: the mode, and in
                                                // "device" mode the device itself, decide which channels are free. The
                                                // engine says what they mean, and the window stores that answer — a
                                                // device chosen without asking left the channels greyed out (owner's
                                                // report, 21.11).
                                                const changed = modelData.path;
                                                if (changed === "engine:audio.headphones.mode"
                                                    || changed === "engine:audio.headphones.device") {
                                                    const mode = String(Settings.value(
                                                                        "engine:audio.headphones.mode"));
                                                    Settings.applyHeadphoneMode(mode);
                                                }
                                            }
                                            numeric: modelData.numeric === true
                                            from: modelData.from === undefined ? 0 : modelData.from
                                            to: modelData.to === undefined ? 1 : modelData.to
                                            decimals: modelData.decimals === undefined ? 2 : modelData.decimals
                                        }
                                    }

                                    // The pages that show rather than set: versions, files, and the report button.
                                    Repeater {
                                        model: settingsPage.modelData.info === undefined ? []
                                                                                        : settingsPage.modelData.info
                                        Label {
                                            required property var modelData
                                            Layout.fillWidth: true
                                            text: modelData
                                            color: UiSettings.themeTextDim
                                            font.pixelSize: 10
                                            wrapMode: Text.WordWrap
                                        }
                                    }

                                    HoverButton {
                                        visible: settingsPage.modelData.key === "about"
                                        text: qsTr("Copy report to the clipboard")
                                        font.pixelSize: 11
                                        onClicked: Settings.copyReport()
                                    }

                                    Item { Layout.fillHeight: true; Layout.preferredHeight: 4 }
                                }
                                }
                            }
                        }
                    }
                }
            }
        }

        Timer {
            id: restartClear
            interval: 5000
            onTriggered: panel.restartNotice = ""
        }
        }
    }

    // What the window holds. Every line is something the code reads: a control without a reader is a promise the
    // program does not keep.
    readonly property var sections: [
        {
            key: "sound",
            title: qsTr("Sound"),
            about: qsTr("The device, routing, rate and block are read when the engine starts: those lines say \"after restart\". Restart engine above restarts only the engine; this window stays open."),
            rows: [
                // The outputs the engine can open, asked for when the window opens. Text only when the engine named
                // none at all, and then the row says why.
                { label: qsTr("Device"),
                  hint: qsTr("The output the engine opens. The list is what the engine names on this machine; a machine it cannot ask shows a field for a name instead."), path: "engine:audio.device", kind: "device" },
                { label: qsTr("Device check"),
                  hint: qsTr("Asks the engine about the current device and shows its format — sample rate, sample format and channel count — without opening a stream."), path: "engine:audio.device", kind: "check" },
                // One channel per row: a booth with an odd interface numbers its sockets, not pairs, and a main output
                // that can only be chosen in twos cannot express [0, 2] (owner's decision, 21.11).
                { label: qsTr("Main channel L"),
                  hint: qsTr("Which hardware channel the main output leaves on. A pair the device does not have is refused; swapping L and R inverts the stereo image."), path: "engine:audio.master", kind: "choice", pairSide: 0 },
                { label: qsTr("Main channel R"),
                  hint: qsTr("The right half of the main pair. Both halves are stored together, as one pair of channels."), path: "engine:audio.master", kind: "choice", pairSide: 1 },
                { label: qsTr("Sample rate"),
                  hint: qsTr("The rate the engine runs at. Tracks are resampled to it, and both the device and the engine must accept it. Takes effect after Restart engine."), path: "engine:audio.sample_rate", kind: "choice",
                  values: ["44100", "48000", "96000"], numeric: true },
                { label: qsTr("Block, frames"),
                  hint: qsTr("Size of one audio callback. Smaller is lower latency and more wake-ups: 256 frames is about 5 ms at 48 kHz."), path: "engine:audio.block_frames", kind: "choice",
                  values: ["128", "256", "512", "1024"], numeric: true },
                { label: qsTr("Prefetch, seconds"),
                  hint: qsTr("How far ahead of the playhead the decoder reads. More is safer on a slow disk and costs memory."), path: "engine:audio.prefetch_seconds", kind: "number",
                  from: 1, to: 30 },
                { label: qsTr("Headphones"),
                  hint: qsTr("Where the cue bus goes. auto takes spare channels of the main device; same_device keeps the main device; device opens a second one with its own clock."), path: "engine:audio.headphones.mode", kind: "choice",
                  values: ["auto", "same_device", "device"] },
                // A device by name only in "device" mode: "auto" and "same_device" pick it themselves, and the line
                // says so instead of pretending the name is doing something.
                { label: qsTr("Headphone device"),
                  hint: qsTr("The second device, when the mode is device. In the other modes the engine decides, and this line is locked."), path: "engine:audio.headphones.device", kind: "device",
                  gatePath: "engine:audio.headphones.mode", gateValues: ["device"] },
                // The cue takes one channel per row too, and it may have none: an interface whose every socket carries
                // the main output has nothing left for monitoring, and "None" says so instead of offering a lie.
                // The same characteristics for the interface that carries the cue, shown only when it is a device of its
                // own: on the main interface the line above has already answered.
                { label: qsTr("Headphone device check"),
                  hint: qsTr("Asks the engine about the headphone device and shows its format, the way the main device check does."), path: "engine:audio.headphones.device", kind: "check",
                  name: "settingRow_headphoneDeviceCheck",
                  gatePath: "engine:audio.headphones.mode", gateValues: ["device"],
                  onlyWhenDistinct: true },
                // Editable where the interface has spare channels and the DJ is the one choosing; locked to "None" when
                // it does not, because monitoring that cannot exist must not offer a choice.
                { label: qsTr("Headphone channel L"),
                  hint: qsTr("Which channel of the headphone device carries the left side of the cue. Only channels the device really has are offered."), path: "engine:audio.headphones.pair", kind: "choice",
                  pairSide: 0, allowNone: true, channelDevicePath: "engine:audio.headphones.device",
                  gatePath: "engine:audio.headphones.mode", gateValues: ["same_device", "device"],
                  alsoPath: "engine:audio.headphones.enabled", alsoValue: "true" },
                { label: qsTr("Headphone channel R"),
                  hint: qsTr("The right half of the cue pair."), path: "engine:audio.headphones.pair", kind: "choice",
                  pairSide: 1, allowNone: true, channelDevicePath: "engine:audio.headphones.device",
                  gatePath: "engine:audio.headphones.mode", gateValues: ["same_device", "device"],
                  alsoPath: "engine:audio.headphones.enabled", alsoValue: "true" },
                { label: qsTr("Headphone gain"),
                  hint: qsTr("Level of the cue bus before it leaves for the headphones."), path: "engine:audio.headphones.gain", kind: "slider",
                  from: 0, to: 1, decimals: 2 },
                { label: qsTr("Headphone mix"),
                  hint: qsTr("Blend in the headphones between the master mix and the cued channel: at 0 the DJ hears the cue alone."), path: "engine:audio.headphones.mix", kind: "slider",
                  from: 0, to: 1, decimals: 2 }
            ]
        },
        {
            key: "analysis",
            title: qsTr("Analysis"),
            about: qsTr("How a track is measured when it is loaded."),
            rows: [
                { label: qsTr("Warn before the end"),
                  hint: qsTr("How long before a track ends the decks start flashing: the deck's frame, the jog's ring and the panel's screen. Nothing plays a loop inside a warning, and 0 is off. Takes effect at once."),
                  path: "engine:display.end_warning_seconds", kind: "slider",
                  from: 0, to: 120, decimals: 0 },
                { label: qsTr("Auto gain share"),
                  hint: qsTr("How much of the automatic gain is applied to the track itself rather than left to the channel fader. Takes effect on the next track you load."), path: "engine:analysis.auto_gain_share", kind: "slider",
                  from: 0, to: 1, decimals: 2 }
            ]
        },
        {
            key: "master",
            title: qsTr("Master"),
            about: qsTr("What the master bus runs through before it leaves for the room. Changes reach the running engine at once."),
            rows: [
                { label: qsTr("Master processing"),
                  hint: qsTr("peak is the look-ahead limiter this platform has always used and the default. adaptive is the platform's own maximizer: a boost into a limiter whose release follows the material, optionally in three bands. off passes the sum through untouched — a bypass for measurements, not a recommendation."),
                  path: "engine:master.limiter", kind: "choice",
                  values: ["peak", "adaptive", "off"] },
                { label: qsTr("Auto level"),
                  hint: qsTr("off is the DJ's hand only. slowly rms measures the master over seconds and moves one gain towards -12 dBFS RMS, bounded to 3 dB either way: it keeps a set at a similar loudness without being heard, and it cannot undo a fader."),
                  path: "engine:master.auto_gain", kind: "choice", values: ["off", "slow_rms"] },
                { label: qsTr("Output to mono"),
                  hint: qsTr("Sums left and right into one mono signal — (L + R) / 2 — and sends it to both main output channels at the last stage before the sound card: a mono room gets the whole mix, with no clipping from the extra sum. Headphones stay stereo. Takes effect at once."),
                  path: "engine:master.output_mono", kind: "switch" },
                { label: qsTr("Boost, dB"),
                  hint: qsTr("Gain added before the adaptive limiter: what the maximizer buys in loudness. The ceiling still holds, so the boost becomes gain reduction, not clipping."),
                  path: "engine:master.boost_db", kind: "slider", from: 0, to: 12, decimals: 1,
                  gatePath: "engine:master.limiter", gateValues: ["adaptive"], hideWhenClosed: true },
                { label: qsTr("Ceiling, dB"),
                  hint: qsTr("Highest level the adaptive limiter lets out. -0.3 dB leaves room for the peaks between samples; a deeper ceiling is for material that will be re-encoded."),
                  path: "engine:master.ceiling_db", kind: "slider", from: -3, to: -0.1, decimals: 1,
                  gatePath: "engine:master.limiter", gateValues: ["adaptive"], hideWhenClosed: true },
                { label: qsTr("Character"),
                  hint: qsTr("Ballistics of the release: 0 is the quickest, 10 the slowest. Quicker keeps transients sharp; slower pumps less on sustained bass."),
                  path: "engine:master.character", kind: "slider", from: 0, to: 10, decimals: 1,
                  gatePath: "engine:master.limiter", gateValues: ["adaptive"], hideWhenClosed: true },
                { label: qsTr("True peak"),
                  hint: qsTr("The detector watches the curve between samples, not only the samples: an analogue peak can sit more than 3 dB above the digital one. Costs a little CPU; does not add latency."),
                  path: "engine:master.true_peak", kind: "switch",
                  gatePath: "engine:master.limiter", gateValues: ["adaptive"], hideWhenClosed: true },
                { label: qsTr("Bands"),
                  hint: qsTr("1 is one gain envelope for the whole master. 3 splits at 120 Hz and 2.5 kHz, each band with its own release, so a kick does not duck a vocal."),
                  path: "engine:master.bands", kind: "choice", values: ["1", "3"], numeric: true,
                  gatePath: "engine:master.limiter", gateValues: ["adaptive"], hideWhenClosed: true }
            ]
        },
        {
            key: "osc",
            title: qsTr("OSC"),
            about: qsTr("External lighting and visual integration (D17): sends beat, BPM and master band levels as OSC over UDP to QLC+ or another show controller. Changes apply live; nothing is sent while disabled."),
            rows: [
                { label: qsTr("Enabled"),
                  hint: qsTr("Send the OSC messages to the destination below. Off by default: no socket is opened, and the audio callback only checks one flag."),
                  path: "engine:osc.enabled", kind: "switch" },
                { label: qsTr("Delivery"),
                  hint: qsTr("unicast sends to one address; broadcast sets SO_BROADCAST and sends to a local-network broadcast address such as 255.255.255.255 or 192.168.1.255."),
                  path: "engine:osc.delivery", kind: "choice", values: ["unicast", "broadcast"] },
                { label: qsTr("Address"),
                  hint: qsTr("Destination IPv4/IPv6 address or hostname for unicast, or the broadcast address for broadcast mode. 127.0.0.1 is this machine."),
                  path: "engine:osc.address", kind: "text", fallback: "127.0.0.1" },
                { label: qsTr("Port"),
                  hint: qsTr("UDP port the receiving OSC input listens on. QLC+ commonly uses 7700."),
                  path: "engine:osc.port", kind: "number", from: 1, to: 65535, fallback: "7700" },
                { label: qsTr("Rate, Hz"),
                  hint: qsTr("How often the continuous values (bands, energy and BPM) are sent, 30–60 Hz. Beat pulses are separate events and are not tied to this rate."),
                  path: "engine:osc.rate_hz", kind: "number", from: 30, to: 60, fallback: "30" },
                { label: qsTr("Audio source"),
                  hint: qsTr("master is what the room hears, after faders, EQ, FX, limiter and preview; pre_master is the summed bus before the master gain and limiter."),
                  path: "engine:osc.source", kind: "choice", values: ["master", "pre_master"] },
                { label: qsTr("BPM source"),
                  hint: qsTr("master follows the explicit master or leading sync deck, falling back to the loudest playing deck; loudest always follows the deck whose channel is loudest."),
                  path: "engine:osc.bpm_source", kind: "choice", values: ["master", "loudest"] },
                { label: qsTr("Low path"),
                  hint: qsTr("OSC address for the low band, default /audio/low. Kept configurable because QLC+ Auto Detect binds the exact path."),
                  path: "engine:osc.paths.low", kind: "text", fallback: "/audio/low" },
                { label: qsTr("Mid path"),
                  hint: qsTr("OSC address for the mid band, default /audio/mid."),
                  path: "engine:osc.paths.mid", kind: "text", fallback: "/audio/mid" },
                { label: qsTr("High path"),
                  hint: qsTr("OSC address for the high band, default /audio/high."),
                  path: "engine:osc.paths.high", kind: "text", fallback: "/audio/high" },
                { label: qsTr("Energy path"),
                  hint: qsTr("OSC address for the overall master energy, default /audio/energy."),
                  path: "engine:osc.paths.energy", kind: "text", fallback: "/audio/energy" },
                { label: qsTr("Beat path"),
                  hint: qsTr("OSC address for the beat pulse, default /audio/beat: Int 1 on each beat and Int 0 after about 20 ms."),
                  path: "engine:osc.paths.beat", kind: "text", fallback: "/audio/beat" },
                { label: qsTr("BPM path"),
                  hint: qsTr("OSC address for the raw BPM value, default /audio/bpm; 0.0 while nothing plays."),
                  path: "engine:osc.paths.bpm", kind: "text", fallback: "/audio/bpm" }
            ]
        },
        {
            key: "midi_clock",
            title: qsTr("MIDI clock"),
            about: qsTr("MIDI clock in and out (DJP-SYNC-006): send our tempo to hardware, or follow an incoming clock. The MASTER and SYNC buttons in the strip above the decks switch the mode while the feature is enabled; they are not repeated here."),
            rows: [
                { label: qsTr("Enabled"),
                  hint: qsTr("Offer the MIDI clock block between the effect sections and allow a MIDI port to open. Off: no port is touched and the block is hidden."),
                  path: "engine:midi_clock.enabled", kind: "switch", fallback: "false" },
                { label: qsTr("Output port"),
                  hint: qsTr("MIDI output port for master mode (24 PPQN clock, Start, Stop, Continue and song position). Choose “—” to name none; an unplugged port keeps its name and is opened again when it returns."),
                  path: "engine:midi_clock.output_port", kind: "midi_port", midiPortDirection: "out", fallback: "—" },
                { label: qsTr("Input port"),
                  hint: qsTr("MIDI input port for follow mode: the incoming clock leads every deck with sync on. Choose “—” to name none."),
                  path: "engine:midi_clock.input_port", kind: "midi_port", midiPortDirection: "in", fallback: "—" },
                { label: qsTr("Use only CLOCK messages"),
                  hint: qsTr("Input MIDI sync only: follow Clock ticks and ignore Start/Stop/Continue and song position, for devices that send tempo without transport messages. Master output is not affected."),
                  path: "engine:midi_clock.input_clock_only", kind: "switch", fallback: "false" },
                { label: qsTr("Offset, ms"),
                  hint: qsTr("Phase shift of the clock against the music, from −100 to 100 ms: positive makes MIDI events later (outgoing ticks later, an incoming beat later). Used to compensate cable and device latency."),
                  path: "engine:midi_clock.offset_ms", kind: "number", from: -100, to: 100, fallback: "0" }
            ]
        },
        {
            key: "link",
            title: qsTr("Ableton Link"),
            about: qsTr("Ableton Link shares tempo and beat with other Link-enabled applications on the local network. The MASTER and SYNC buttons in the strip above the decks switch the mode while the feature is enabled. Only one external leader (MIDI clock SYNC or Ableton Link SYNC) can drive the decks at a time; both outgoing directions may run together."),
            rows: [
                { label: qsTr("Ableton Link"),
                  hint: qsTr("Offer the Ableton Link block in the strip above the decks and allow the bridge to join a Link session. Disabled: no network session is opened."),
                  path: "engine:link.enabled", kind: "switch", showStateWord: true, fallback: "false" },
                { label: qsTr("Mode"),
                  hint: qsTr("Off: no Link session. Master: publish the leader deck's tempo and beat into the session. Sync: follow the incoming Link session; every deck with sync on follows it and deck MASTER buttons are locked."),
                  path: "engine:link.mode", kind: "choice", values: ["off", "master", "sync"], fallback: "off" },
                { label: qsTr("Start/Stop sync"),
                  hint: qsTr("Share Ableton Link's transport start/stop state. Off: only tempo and phase are used and decks are never started or stopped by a Link peer. On: Link's isPlaying gates following (as MIDI Start/Stop does) and the leader transport is published in master mode."),
                  path: "engine:link.start_stop_sync", kind: "switch", fallback: "false" },
                { label: qsTr("Quantum"),
                  hint: qsTr("Beats per Link phase cycle: 4 is one bar of 4/4, 1 is a single beat. Used for the phase calculations."),
                  path: "engine:link.quantum", kind: "choice", values: ["1", "4", "8", "16"], numeric: true, fallback: "4" }
            ]
        },
        {
            key: "record",
            title: qsTr("Recording"),
            about: qsTr("What the Rec button writes, and where: the master after its processing, on a thread of its own. Folder and depth apply to the next recording."),
            rows: [
                { label: qsTr("Folder"),
                  hint: qsTr("Where a recording goes. An empty setting is the home folder of this account, and the field shows which one that is; Choose picks another. The file is named for the moment the recording began. The next recording uses the chosen folder."),
                  path: "engine:record.directory", kind: "directory" },
                { label: qsTr("Depth"),
                  hint: qsTr("Bits per sample of the written file: 16 for mixes meant to be sent on, 24 for a master, 32 only when the next tool insists. The next recording uses this depth."),
                  path: "engine:record.bit_depth", kind: "choice", values: ["16", "24", "32"],
                  numeric: true },
                { label: qsTr("Rate"),
                  hint: qsTr("Locked to the rate the engine plays at: this build writes the file at the playback rate, and a different value needs a resampler that is not written yet."),
                  path: "engine:record.sample_rate", kind: "choice",
                  values: ["44100", "48000", "88200", "96000"], numeric: true },
            ],
        },
        {
            key: "preview",
            title: qsTr("Preview"),
            about: qsTr("Hearing a track before it is loaded: the band under the list, and the volume it plays at."),
            rows: [
                { label: qsTr("Hide the player"),
                  hint: qsTr("Hide the preview bar when playback stops. Off leaves the bar in place with the playhead where it was, so the same track can be heard again with one press."),
                  path: "engine:preview.hide_when_stopped", kind: "switch" },
                { label: qsTr("Volume"),
                  hint: qsTr("Volume of a preview, in decibels. A preview is heard over a room, not instead of it; the bar's own slider changes it without coming here."),
                  path: "engine:preview.gain_db", kind: "number", from: -60, to: 12, fallback: "-12" },
            ],
        },
        {
            key: "automix",
            title: qsTr("Auto-mix"),
            about: qsTr("A playlist that plays itself: the next track comes in over the one before it, both by "
                        + "their own channel faders. The crossfader is not touched, and the hardware faders are "
                        + "ignored until the mode ends."),
            rows: [
                { label: qsTr("Overlap"),
                  hint: qsTr("Seconds of overlap at each joint, one to thirty. Read when a playthrough "
                             + "starts, so a change reaches the next press without a restart."),
                  path: "engine:automix.fade_seconds", kind: "number", from: 1, to: 30 },
                { label: qsTr("Match the beat"),
                  hint: qsTr("Bring the incoming track onto the beat of the one playing — its tempo and its "
                             + "phase — and let it drift back to its own speed over the joint. Tracks further "
                             + "apart than the limit below are left alone."),
                  path: "engine:automix.beat_match", kind: "switch", fallback: "true" },
                { label: qsTr("Match within"),
                  hint: qsTr("How far apart two tempos may stand and still be matched, in percent. Ten is a "
                             + "mix of neighbours; twenty-five will stretch a record onto a beat it was not "
                             + "made for. Read when a playthrough starts."),
                  path: "engine:automix.beat_match_percent", kind: "number", from: 1, to: 50 },
            ],
        },
        {
            key: "ai",
            title: qsTr("AI"),
            about: qsTr("The models the engine can use. Nothing here is required: without a model the built-in "
                        + "detector measures the tempo by itself."),
            rows: [
                { label: qsTr("Beat model"),
                  hint: qsTr("The external model that measures tempo (ADR-0012). The button opens its own window — "
                             + "what is installed, what it costs, its licence and its attribution — the same window "
                             + "the top bar used to open."),
                  path: "", kind: "ai", name: "settingRow_ai_model" }
            ]
        },
        {
            key: "library",
            title: qsTr("Library"),
            about: qsTr("Where the music is, and how much of it the engine remembers."),
            rows: [
                // The collection folders, editable here: a list with a way to add and take away, not a path typed into
                // a file (owner's request, 22.11).
                { label: qsTr("Collection folders"),
                  hint: qsTr("Every folder the collection is built from, scanned recursively. A folder that is gone is marked in the warning colour; nothing is dropped from the list behind your back."), path: "layout:collectionRoots", kind: "folders" },
                { label: qsTr("History, seconds"),
                  hint: qsTr("How much play history is kept, for the marks that show what has been played."), path: "engine:library.history_min_seconds", kind: "number",
                  from: 0, to: 600 },
                { label: qsTr("Recently played, hours"),
                  hint: qsTr("A track played within this window is marked as recently played in the browser."), path: "engine:library.played_recently_hours", kind: "number",
                  from: 1, to: 720 },
                { label: qsTr("PCM cache"),
                  hint: qsTr("Keeps decoded audio of lossy files on disk, so loading the same track again does not decode it again."), path: "engine:pcm_cache.enabled", kind: "switch" },
                { label: qsTr("PCM cache, GB"),
                  hint: qsTr("Upper bound for the cache. When it is reached the oldest entries are dropped."), path: "engine:pcm_cache.max_size_gb", kind: "number",
                  from: 1, to: 500 },
                { label: qsTr("Long file, minutes"),
                  hint: qsTr("Files longer than this are not cached: decoding them again is cheaper than holding them."), path: "engine:pcm_cache.long_file_minutes", kind: "number",
                  from: 1, to: 240 },
                { label: qsTr("Key highlight: the same key"),
                  hint: qsTr("The collection colours a track's key when it mixes with the key playing — the master's deck while one plays, otherwise the deck that is playing. This rule is the same key: the simplest mix there is. The colours are the controller palette's eighteen names; `off` turns this rule's highlight away."),
                  path: "layout:keySame", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] },
                { label: qsTr("Key highlight: a step up (+1)"),
                  hint: qsTr("One step up the wheel: the dominant, a lift in energy. Twelve wraps to one."),
                  path: "layout:keyUp", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] },
                { label: qsTr("Key highlight: a step down (-1)"),
                  hint: qsTr("One step down the wheel: the subdominant, a drop in energy. One wraps to twelve."),
                  path: "layout:keyDown", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] },
                { label: qsTr("Key highlight: the parallel key"),
                  hint: qsTr("The same number in the other mode: a minor track against a major one on the same step. The classic way to change the mood without moving the bass."),
                  path: "layout:keyParallel", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] },
                { label: qsTr("Key highlight: two steps up (+2 / +7)"),
                  hint: qsTr("The energy lift: two steps up the wheel, which is seven the other way. Off by default — a rule for a set that wants a jump, not for every mix."),
                  path: "layout:keyBoost", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] },
                { label: qsTr("Key highlight: the diagonal (+1, other mode)"),
                  hint: qsTr("One step up and across to the other mode. Off by default, for the same reason as the lift."),
                  path: "layout:keyDiagonal", kind: "choice",
                  values: ["off", "red", "carrot", "orange", "honey", "yellow", "lime", "green",
                           "aqua", "celeste", "sky", "blue", "purple", "fuscia", "magenta",
                           "azalea", "salmon", "white"] }
            ]
        },
        {
            key: "mixer",
            title: qsTr("Mixer"),
            about: qsTr("The faders' own laws and the crossfader stay on the mixer: here are the defaults of the shell."),
            rows: [
                { label: qsTr("Deck rows"),
                  hint: qsTr("How many rows of decks the mixer shows: one row puts every deck side by side, two rows stack them."), path: "layout:deckRows", kind: "number", from: 1, to: 4 },
                { label: qsTr("Channel order"),
                  hint: qsTr("Left-to-right order of the channel strips on the mixer, by deck letter."), path: "layout:channelOrder", kind: "text" }
            ]
        },
        {
            key: "effects",
            title: qsTr("Effects"),
            about: qsTr("The unit each deck comes up with. Changing it on the mixer changes it here too."),
            rows: [
                { label: qsTr("Deck A"),
                  hint: qsTr("Which effect deck A's unit holds. The amount knob and the on/off button stay on the mixer."), path: "session:deckFx.A", kind: "choice",
                  values: ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"] },
                { label: qsTr("Deck B"),
                  hint: qsTr("Which effect deck B's unit holds."), path: "session:deckFx.B", kind: "choice",
                  values: ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"] },
                { label: qsTr("Deck C"),
                  hint: qsTr("Which effect deck C's unit holds."), path: "session:deckFx.C", kind: "choice",
                  values: ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"] },
                { label: qsTr("Deck D"),
                  hint: qsTr("Which effect deck D's unit holds."), path: "session:deckFx.D", kind: "choice",
                  values: ["filter", "echo", "roll", "flanger", "phaser", "bitcrusher", "noise"] }
            ]
        },
        {
            key: "interface",
            title: qsTr("Interface"),
            about: qsTr("Arrangement and the waveform. Everything here applies at once."),
            rows: [
                { label: qsTr("Global band, share"),
                  hint: qsTr("Share of the window height taken by the band above the panels."), path: "layout:globalPercent", kind: "slider",
                  from: 3, to: 25, decimals: 1 },
                { label: qsTr("Browser width, share"),
                  hint: qsTr("Share of the middle row taken by the browser."), path: "layout:browserPercent", kind: "slider",
                  from: 8, to: 77, decimals: 1 },
                { label: qsTr("Mixer width, share"),
                  hint: qsTr("Share of the middle row taken by the mixer; the waveform takes what is left."), path: "layout:mixerPercent", kind: "slider",
                  from: 8, to: 40, decimals: 1 },
                { label: qsTr("Waveform window, beats"),
                  hint: qsTr("Length of the beat window used when the strip is zoomed in."), path: "layout:waveformBeats", kind: "number",
                  from: 4, to: 128 },
                { label: qsTr("Browser font, px"),
                  hint: qsTr("Text size in the browser list."), path: "layout:browserFont", kind: "number", from: 8, to: 24 },
                { label: qsTr("Browser rail, px"),
                  hint: qsTr("Width of the browser's section rail."), path: "layout:browserRailWidth", kind: "number",
                  from: 40, to: 260 },
                { label: qsTr("Snap to beats"),
                  hint: qsTr("Stored cues and Start/Stop points land on the nearest beat-grid line; loop edges land on the first line ahead of the play head."), path: "layout:snapGrid", kind: "switch" },
                { label: qsTr("Quantize actions"),
                  hint: qsTr("Cue jumps, loop switches, loop moves and beat jumps happen when playback reaches the next beat-grid line."), path: "layout:quantizeGrid", kind: "switch" },
                { label: qsTr("Sub-pixel scrolling"),
                  hint: qsTr("The waveform slides between two pixels instead of jumping a whole one. Turn it off to get the old hard steps back."),
                  path: "layout:waveformSubpixel", kind: "switch", fallback: "true" },
                { label: qsTr("Bilinear filtering"),
                  hint: qsTr("Mixes the two neighbouring columns when the strip sits between pixels: the movement reads as continuous. Off, the picture lands on the nearest pixel and the bars stay crisp."),
                  path: "layout:waveformBilinear", kind: "switch", fallback: "true" },
                { label: qsTr("Audible scrubbing"),
                  hint: qsTr("Dragging the waveform plays the audio under the hand instead of staying silent."), path: "layout:scrubAudible", kind: "switch" },
                { label: qsTr("Theme"),
                  hint: qsTr("Colour set for the whole interface. The choice is stored with the layout, not with the engine."), path: "ui:themeSet", kind: "choice", values: window.themeNames },
                { label: qsTr("Start point colour"),
                  hint: qsTr("The colour of the Start mark on both waveforms and of its button. The mark names where a load puts the playhead."),
                  path: "ui:startPointColor", kind: "choice", values: window.pointColourNames },
                { label: qsTr("Stop point colour"),
                  hint: qsTr("The colour of the Stop mark on both waveforms and of its button. The mark names the finish AutoMix counts back from."),
                  path: "ui:stopPointColor", kind: "choice", values: window.pointColourNames },
                { label: qsTr("Frames per second"),
                  hint: qsTr("How often the interface redraws. Higher is smoother and costs more CPU; audio never depends on it."), path: "ui:frameHz", kind: "number", from: 5, to: 240 },
                { label: qsTr("Pitch range, percent"),
                  hint: qsTr("Range of the tempo fader, in percent either side of the track's own tempo."), path: "ui:pitchRangePercent", kind: "number",
                  from: 1, to: 50 },
                { label: qsTr("Level knob law"),
                  hint: qsTr("The curve a level knob follows between its ends."), path: "ui:gainCurve", kind: "choice",
                  values: ["linear", "cubic"] },
                { label: qsTr("Knob law, middle"),
                  hint: qsTr("Where the middle of the knob law sits, as a share of the travel."), path: "ui:gainCurveMiddle", kind: "slider", decimals: 2 },
                { label: qsTr("Fader law"),
                  hint: qsTr("The curve a channel fader follows between its ends."), path: "ui:faderCurve", kind: "choice",
                  values: ["linear", "logarithmic"] },
                { label: qsTr("Fader law, middle"),
                  hint: qsTr("Where the middle of the fader law sits, as a share of the travel."), path: "ui:faderCurveMiddle", kind: "slider", decimals: 2 },
                { label: qsTr("Waveform style"),
                  hint: qsTr("How the waveform is drawn: bars, an outline or filled."), path: "ui:waveformStyle", kind: "choice",
                  values: ["coloured", "plain"] },
                { label: qsTr("Waveform zoom"),
                  hint: qsTr("Magnification of the waveform strip, from the whole track to a few beats."), path: "ui:waveformZoom", kind: "number", from: 1, to: 400 },
                { label: qsTr("Waveform bar, px"),
                  hint: qsTr("Width of one bar when the waveform is drawn as bars."), path: "ui:waveformBarWidth", kind: "number", from: 1, to: 8 },
                { label: qsTr("Waveform gap, px"),
                  hint: qsTr("Space between bars."), path: "ui:waveformBarGap", kind: "number", from: 0, to: 4 }
            ]
        },
        {
            key: "controller",
            title: qsTr("Controller"),
            about: qsTr("A DJ controller is optional. Controllers appear here as they are plugged in; the Use switch "
                        + "of one turns it on. With every switch off nothing else starts: no service, no device opened, "
                        + "and the program is the mouse-and-keyboard one you already know. Changes here apply after Restart controller above (or the next start)."),
            rows: [
                // Everything else of the panel — its lights and its behaviours — is now a table inside the controllers
                // block, where it belongs to the controller it speaks about (owner's instruction, 29.11).
                { label: qsTr("Controllers"),
                  hint: qsTr("Who is plugged in (and who was configured before): one row per controller, with its status — Absent, Present, In use. Use turns a controller on and off; a controller configured earlier stays in the list even while it is unplugged or off, and everything takes effect the next time the program starts."),
                  path: "", kind: "devices", name: "settingRow_devices" }
            ]
        },
        {
            key: "diagnostics",
            title: qsTr("Diagnostics"),
            about: qsTr("The logs and the thresholds that decide when a run is reported as struggling."),
            rows: [
                { label: qsTr("Log level"),
                  hint: qsTr("How much the engine writes to its log. The environment variable HAULER_LOG, when it is set, wins over this line."), path: "engine:diagnostics.log_level", kind: "choice",
                  values: ["error", "warn", "info", "debug", "trace"] },
                { label: qsTr("Audio real-time priority"),
                  hint: qsTr("Priority requested for the audio callback thread (1–95). Recommended: 20–30; above 50 is rarely needed. Linux: SCHED_FIFO; Windows: MMCSS Pro Audio (1–19 normal, 20–49 high, 50+ critical); macOS: time-constraint policy. Takes effect after Restart engine."), path: "engine:realtime.priority", kind: "number",
                  from: 1, to: 95, fallback: "20" },
                { label: qsTr("Engine background priority"),
                  hint: qsTr("Scheduling class for every engine thread except the audio callback: decoding, analysis, prefetch and I/O. Recommended: below_normal (idle on a busy machine). Linux/macOS: nice 19/10/0/-5/-10; Windows: process priority class. Above normal and high need privileges on Unix. Takes effect after Restart engine."), path: "engine:realtime.engine_priority", kind: "choice",
                  values: ["idle", "below_normal", "normal", "above_normal", "high"], fallback: "below_normal" },
                { label: qsTr("UI priority"),
                  hint: qsTr("Scheduling class for the interface process. Recommended: normal (below_normal on a busy machine). Above normal and high need privileges on Unix. Takes effect after restarting the program."), path: "engine:realtime.ui_priority", kind: "choice",
                  values: ["idle", "below_normal", "normal", "above_normal", "high"], fallback: "normal" },
                { label: qsTr("Require real time"),
                  hint: qsTr("Refuse to start when the audio callback thread cannot get the requested real-time priority, instead of running with the risk of dropouts. Only the audio thread is checked; engine workers and the UI keep their own levels."), path: "engine:realtime.require", kind: "switch", fallback: "false" },
                { label: qsTr("Stall threshold, µs"),
                  hint: qsTr("A callback that takes longer than this is counted as a stall and written to the log."), path: "engine:diagnostics.stall_threshold_us", kind: "number",
                  from: 100, to: 5000 }
            ]
        },
        {
            key: "mcp",
            title: qsTr("MCP"),
            about: qsTr("The AI-facing control surface (ADR-0017). Off by default; everything here is after-restart."),
            rows: [],
        },
        {
            key: "keyboard",
            title: qsTr("Keyboard"),
            about: qsTr("A key does what a pad does: the names are the ones a controller profile writes. A combination "
                        + "is captured, not typed, and it is applied at once."),
            rows: [],
        },
        {
            key: "about",
            title: qsTr("About"),
            about: "",
            rows: [],
            info: [
                qsTr("hauler-dj %1").arg(Qt.application.version),
                qsTr("protocol bridge-v1 / state-v1"),
                qsTr("settings: %1").arg(Settings.fileOf("engine:audio.device")),
                qsTr("layout: %1").arg(Settings.fileOf("layout:deckRows")),
                qsTr("session: %1").arg(Settings.fileOf("session:deckFx.A")),
                qsTr("Licences: LICENSES/ and THIRD_PARTY.md beside the program. The beat model is MIT; "
                     + "ONNX Runtime is MIT; the C++ runtime is shipped beside the program.")
            ]
        }
    ]
}
