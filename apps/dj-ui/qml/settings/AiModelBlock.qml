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

    /// How tall this block asks to be: the button, one line of state, and the margins around them.
    readonly property real contentHeight: 74

    /// True while the model's own window is open: the check presses the button and reads this, because a
    /// popup is not part of the item tree the button stands in.
    readonly property bool panelOpen: modelPanel.opened

    /// What the engine last published about the model; empty until one is installed.
    readonly property var status: Bridge.snapshot.model !== undefined ? Bridge.snapshot.model : ({})

    ColumnLayout {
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
    }

    /// Close the model's window: the settings window closes its own popups the same way.
    function closePanel() {
        modelPanel.close();
    }

    ModelPanel {
        id: modelPanel
    }
}
