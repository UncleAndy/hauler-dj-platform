// The MCP surface (ADR-0017), as a block of the settings window.
//
// The engine owns the file: every edit goes through the same `engine:` path as every other setting, so the window has
// one writer and the engine reads one source. Keys the file does not carry show the engine's own default instead of
// a bottom of a range; the whole section is after-restart, exactly like the sound lines, and the hint says so.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../controls"

Item {
    id: block
    objectName: "settingsMcp"
    width: parent ? parent.width : 0

    // Read in reload(), never inside a binding: an invokable called from a binding answers once and never again.
    property string mode: ""
    property string bind: ""
    property int port: 8765
    property bool requireToken: false
    property bool tls: false
    property string tlsCertPath: ""
    property string tlsKeyPath: ""
    property bool checkOrigin: false
    property string token: ""
    property string rawOrigins: ""
    property bool groupImport: false
    property bool groupAnalysis: false
    property bool groupPlaylists: false
    property bool groupDeckMetadata: false
    property bool groupModels: false

    readonly property var origins: parseOrigins(rawOrigins)
    readonly property bool isLoopback: bind === "127.0.0.1" || bind === "::1" || bind === "localhost"
                                        || bind.indexOf("127.") === 0
    readonly property bool surfaceOn: mode !== "" && mode !== "off"
    readonly property int modeIndex: {
        const index = ["off", "read_only", "control"].indexOf(block.mode === "" ? "off" : block.mode);
        return index >= 0 ? index : 0;
    }
    readonly property real contentHeight: body.implicitHeight + 12
    implicitHeight: contentHeight

    // The file's TOML array, read back as a list: origins are quoted strings, so the quoted spans are the answer.
    function parseOrigins(text) {
        const out = [];
        const re = /"((?:[^"\\]|\\.)*)"/g;
        let match;
        while ((match = re.exec(text)) !== null) {
            out.push(match[1]);
        }
        return out;
    }

    function reload() {
        mode = String(Settings.value("engine:mcp.mode"));
        bind = String(Settings.value("engine:mcp.bind"));
        const portValue = Number(Settings.value("engine:mcp.port"));
        port = isNaN(portValue) || portValue <= 0 ? 8765 : portValue;
        requireToken = Settings.value("engine:mcp.require_token") === true;
        tls = Settings.value("engine:mcp.tls") === true;
        tlsCertPath = String(Settings.value("engine:mcp.tls_cert_path"));
        tlsKeyPath = String(Settings.value("engine:mcp.tls_key_path"));
        checkOrigin = Settings.value("engine:mcp.check_origin") === true;
        token = String(Settings.value("engine:mcp.token"));
        rawOrigins = String(Settings.value("engine:mcp.allowed_origins"));
        groupImport = Settings.value("engine:mcp.destructive.import") === true;
        groupAnalysis = Settings.value("engine:mcp.destructive.analysis") === true;
        groupPlaylists = Settings.value("engine:mcp.destructive.playlists") === true;
        groupDeckMetadata = Settings.value("engine:mcp.destructive.deck_metadata") === true;
        groupModels = Settings.value("engine:mcp.destructive.models") === true;
    }

    // The origins field holds one origin per line; the file holds a TOML array of quoted strings.
    function writeOrigins(text) {
        const lines = text.split("\n").map((s) => s.trim()).filter((s) => s.length > 0);
        const array = lines.map((origin) => JSON.stringify(origin)).join(", ");
        Settings.set("engine:mcp.allowed_origins", "[" + array + "]");
    }

    function copyToken() {
        if (token !== "") {
            Settings.copyText(token);
        }
    }

    function regenerate() {
        if (Settings.regenerateMcpToken() !== "") {
            reload();
        }
    }

    Component.onCompleted: reload()
    Connections {
        target: Settings
        function onChanged(path) {
            if (String(path) === "" || String(path).indexOf("mcp") >= 0) {
                block.reload();
            }
        }
    }

    ColumnLayout {
        id: body
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.topMargin: 6
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 6
        spacing: 5

        Label {
            Layout.fillWidth: true
            text: qsTr("MCP server (ADR-0017)")
            color: UiSettings.themeText
            font.pixelSize: 12
            font.bold: true
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: qsTr("An AI-facing read-only or full-control surface over the engine. Off by default; changes apply after Restart engine. Never expose it on a network without a token.")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.preferredWidth: 100
                text: qsTr("Mode")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            ComboBox {
                id: modeChoice
                objectName: "mcpMode"
                model: ["off", "read_only", "control"]
                Layout.fillWidth: true
                Layout.maximumWidth: 220
                font.pixelSize: 11
                currentIndex: block.modeIndex
                onActivated: Settings.set("engine:mcp.mode", currentText)
            }
        }
        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.preferredWidth: 100
                text: qsTr("Bind")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            TextField {
                id: bindField
                objectName: "mcpBind"
                Layout.fillWidth: true
                Layout.maximumWidth: 180
                text: block.bind === "" ? "127.0.0.1" : block.bind
                font.pixelSize: 11
                onEditingFinished: Settings.set("engine:mcp.bind", text)
            }
            Label {
                Layout.preferredWidth: 100
                text: qsTr("Port")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            SpinBox {
                id: portBox
                objectName: "mcpPort"
                Layout.maximumWidth: 90
                from: 1
                to: 65535
                font.pixelSize: 11
                editable: true
                value: block.port
                onValueModified: Settings.set("engine:mcp.port", value)
            }
        }
        Label {
            Layout.fillWidth: true
            visible: block.surfaceOn && !block.isLoopback
            wrapMode: Text.WordWrap
            text: qsTr("Warning: the surface is reachable from the network (bind %1). Enable a token before exposing it.").arg(block.bind)
            color: UiSettings.themeWarning
            font.pixelSize: 10
            font.bold: true
        }
        Label {
            Layout.fillWidth: true
            visible: block.surfaceOn && !block.isLoopback && !block.tls
            wrapMode: Text.WordWrap
            text: qsTr("The surface is served over plain HTTP. Enable TLS (HTTPS) before exposing it.")
            color: UiSettings.themeWarning
            font.pixelSize: 10
            font.bold: true
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.preferredWidth: 100
                text: qsTr("TLS (HTTPS)")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            Switch {
                id: tlsSwitch
                objectName: "mcpTls"
                checked: block.tls
                onToggled: Settings.set("engine:mcp.tls", checked)
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            visible: block.tls
            spacing: 3
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2
                Label {
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: qsTr("Leave both empty to serve the engine's own self-signed certificate (generated once and reused across restarts). The key file is written 0600 on Linux.")
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                }
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.preferredWidth: 100
                        text: qsTr("Cert file")
                        color: UiSettings.themeTextDim
                        font.pixelSize: 10
                    }
                    TextField {
                        id: certField
                        objectName: "mcpTlsCertPath"
                        Layout.fillWidth: true
                        text: block.tlsCertPath
                        font.pixelSize: 10
                        placeholderText: "/path/to/cert.pem"
                        onEditingFinished: Settings.set("engine:mcp.tls_cert_path", text)
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.preferredWidth: 100
                        text: qsTr("Key file")
                        color: UiSettings.themeTextDim
                        font.pixelSize: 10
                    }
                    TextField {
                        id: keyField
                        objectName: "mcpTlsKeyPath"
                        Layout.fillWidth: true
                        text: block.tlsKeyPath
                        font.pixelSize: 10
                        placeholderText: "/path/to/key.pem"
                        onEditingFinished: Settings.set("engine:mcp.tls_key_path", text)
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.preferredWidth: 100
                text: qsTr("Require token")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            Switch {
                id: requireTokenSwitch
                objectName: "mcpRequireToken"
                checked: block.requireToken
                onToggled: Settings.set("engine:mcp.require_token", checked)
            }
        }
        Label {
            Layout.fillWidth: true
            visible: block.requireToken
            wrapMode: Text.WordWrap
            text: qsTr("Token: %1").arg(block.token === "" ? qsTr("(generated at the next engine start)") : block.token)
            color: block.token === "" ? UiSettings.themeTextDim : UiSettings.themeText
            font.pixelSize: 10
        }
        RowLayout {
            Layout.fillWidth: true
            visible: block.requireToken
            Label { Layout.preferredWidth: 100 }
            HoverButton {
                objectName: "mcpTokenCopy"
                text: qsTr("Copy")
                font.pixelSize: 9
                padding: 3
                enabled: block.token !== ""
                onClicked: block.copyToken()
            }
            HoverButton {
                objectName: "mcpTokenRegenerate"
                text: qsTr("Regenerate")
                font.pixelSize: 9
                padding: 3
                onClicked: block.regenerate()
            }
            Item { Layout.fillWidth: true }
        }

        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.preferredWidth: 100
                text: qsTr("Check Origin")
                color: UiSettings.themeText
                font.pixelSize: 11
            }
            Switch {
                id: checkOriginSwitch
                objectName: "mcpCheckOrigin"
                checked: block.checkOrigin
                onToggled: Settings.set("engine:mcp.check_origin", checked)
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            visible: block.checkOrigin
            spacing: 3
            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                text: qsTr("Allowed origins, one per line (https://…). Requests whose Origin is not in the list are refused.")
                color: UiSettings.themeTextDim
                font.pixelSize: 9
            }
            TextArea {
                id: originsField
                objectName: "mcpAllowedOrigins"
                Layout.fillWidth: true
                font.pixelSize: 10
                placeholderText: "https://example.com"
                text: block.origins.join("\n")
                wrapMode: TextArea.Wrap
                topPadding: 4
                bottomPadding: 4
                implicitHeight: 56
                onEditingFinished: block.writeOrigins(text)
            }
        }

        Rectangle {
            Layout.fillWidth: true
            height: 1
            color: UiSettings.themeTextDim
            opacity: 0.4
            Accessible.ignored: true
        }

        Label {
            Layout.fillWidth: true
            text: qsTr("Destructive groups (all off by default)")
            color: UiSettings.themeText
            font.pixelSize: 10
            font.bold: true
        }
        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: qsTr("Each group enables exactly the tools it names; everything else is refused. Groups are written to the file, never by a MCP call.")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
        }
        Repeater {
            model: [
                { key: "import", name: qsTr("Import and collection"), hint: qsTr("library.import, import_answer, rescan") },
                { key: "analysis", name: qsTr("Analysis and measurement"), hint: qsTr("analyze_*, create_stems, auto_cues, grid edit") },
                { key: "playlists", name: qsTr("Playlists"), hint: qsTr("library.playlists: delete, remove rows, remove duplicates") },
                { key: "deck_metadata", name: qsTr("Deck metadata"), hint: qsTr("cue_meta, range_point, pad_loop") },
                { key: "models", name: qsTr("Models"), hint: qsTr("library.model: download, install, delete") }
            ]
            RowLayout {
                required property var modelData
                Layout.fillWidth: true
                spacing: 6
                Switch {
                    objectName: "mcpGroup_" + modelData.key
                    checked: modelData.key === "import" ? block.groupImport
                            : modelData.key === "analysis" ? block.groupAnalysis
                            : modelData.key === "playlists" ? block.groupPlaylists
                            : modelData.key === "deck_metadata" ? block.groupDeckMetadata
                            : modelData.key === "models" ? block.groupModels
                            : false
                    onToggled: Settings.set("engine:mcp.destructive." + modelData.key, checked)
                }
                Label {
                    Layout.fillWidth: true
                    text: modelData.name
                    color: UiSettings.themeText
                    font.pixelSize: 11
                }
                Label {
                    text: modelData.hint
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                }
            }
        }

        Label {
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            text: qsTr("Changes apply after Restart engine. The engine warns — without refusing — when the surface is reachable from the network.")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
        }
    }
}
