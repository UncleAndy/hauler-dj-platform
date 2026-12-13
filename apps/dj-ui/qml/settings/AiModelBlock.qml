// The beat model, as a block of the settings window (owner's request, 02.12: «кнопку Model перенесем в новую
// секцию AI в Settings, оставив её функционал таким как он был»).
//
// The button and the dialog are the same ones the top bar used to carry: what changed is the place, not the
// behaviour. The dialog itself (licence, sizes, download and remove) stays in `shell/ModelPanel.qml` — one
// panel, one set of objectNames, so the checks that press its buttons keep pressing the same buttons.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../controls"

Item {
    id: block
    objectName: "aiModelBlock"

    /// True while the model's own window is open: the check presses the button and reads this, because a
    /// popup is not part of the item tree the button stands in.
    readonly property bool panelOpen: modelPanel.opened

    /// What the engine last published about the model; empty until one is installed.
    readonly property var status: Bridge.snapshot.model !== undefined ? Bridge.snapshot.model : ({})
    /// Model rows come from the engine's embedded manifests and the user's model store.
    readonly property var modelAssets: status.assets !== undefined ? status.assets : []
    readonly property real contentHeight: body.implicitHeight + 12
    implicitHeight: contentHeight

    ColumnLayout {
        id: body
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: 6
        spacing: 6

        HoverButton {
            objectName: "modelButton"
            Layout.preferredWidth: 200
            text: block.status.variant !== undefined
                  ? qsTr("Model: %1").arg(block.status.variant)
                  : qsTr("Model: built-in")
            font.pixelSize: 11
            padding: 6
            onClicked: modelPanel.open()
        }

        Label {
            Layout.fillWidth: true
            text: block.status.variant !== undefined
                  ? qsTr("The tempo of a new track is measured by this model. Delete it to go back to the built-in detector.")
                  : qsTr("The tempo is measured by the built-in detector. A model is optional: the program works without one.")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            wrapMode: Text.WordWrap
        }

        Repeater {
            Layout.fillWidth: true
            model: block.modelAssets

            delegate: ColumnLayout {
                required property var modelData
                objectName: "modelAsset_" + modelData.id + "_" + modelData.variant
                Layout.fillWidth: true
                spacing: 3

                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.fillWidth: true
                        text: modelData.title
                        font.pixelSize: 10
                        font.bold: true
                        wrapMode: Text.WordWrap
                    }
                }

                Label {
                    Layout.fillWidth: true
                    text: qsTr("License: %1").arg(modelData.license)
                    font.pixelSize: 9
                    wrapMode: Text.WordWrap
                }
                Label {
                    Layout.fillWidth: true
                    text: modelData.attribution
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                    wrapMode: Text.WordWrap
                }
                Text {
                    Layout.fillWidth: true
                    text: '<a href="' + modelData.license_url + '">' + modelData.license_url + '</a>'
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                    textFormat: Text.RichText
                    wrapMode: Text.WrapAnywhere
                    onLinkActivated: function(link) { Qt.openUrlExternally(link); }
                }
                Label {
                    Layout.fillWidth: true
                    text: qsTr("Files: %1").arg(modelData.files.join(", "))
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                    wrapMode: Text.WordWrap
                }
                Label {
                    Layout.fillWidth: true
                    text: qsTr("Download size: %1 MiB").arg((modelData.bytes / 1048576).toFixed(1))
                    color: UiSettings.themeTextDim
                    font.pixelSize: 9
                }
                Label {
                    Layout.fillWidth: true
                    visible: modelData.error !== ""
                    text: modelData.error
                    color: UiSettings.themeDanger
                    font.pixelSize: 9
                    wrapMode: Text.WordWrap
                }
                RowLayout {
                    Layout.fillWidth: true
                    Label {
                        Layout.fillWidth: true
                        text: modelData.busy ? qsTr("Downloading…")
                              : (modelData.installed ? qsTr("Present") : qsTr("Missing"))
                        color: modelData.installed ? UiSettings.themeAccent : UiSettings.themeTextDim
                        font.pixelSize: 9
                    }
                    HoverButton {
                        objectName: "modelAssetDownload_" + modelData.id + "_" + modelData.variant
                        text: modelData.installed ? qsTr("Installed") : qsTr("Download")
                        font.pixelSize: 9
                        padding: 4
                        enabled: !block.status.busy && !modelData.installed
                        onClicked: Bridge.downloadModelAsset(modelData.id, modelData.variant)
                    }
                }
                Rectangle {
                    Layout.fillWidth: true
                    height: 1
                    color: UiSettings.themeRaised
                    Accessible.ignored: true
                }
            }
        }

        Label {
            Layout.fillWidth: true
            visible: block.status.busy === true
            text: qsTr("A model file is downloading. Other downloads are paused until it finishes.")
            color: UiSettings.themeTextDim
            font.pixelSize: 9
            wrapMode: Text.WordWrap
        }
    }

    /// Close the model's window: the settings window closes its own popups the same way.
    function closePanel() {
        modelPanel.close();
    }

    ModelPanel {
        id: modelPanel
    }
}
