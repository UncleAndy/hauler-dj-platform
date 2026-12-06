// The keys, one row per action the window can do.
//
// The list comes from the vocabulary (`dj-controller --actions`), and the rows are made here rather than in a table of
// static settings: a key is captured, not typed, and a row with a Detect button is not a row a spin box can express.
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../controls"

ColumnLayout {
    id: page
    spacing: 4

    Label {
        objectName: "keyboardMessage"
        Layout.fillWidth: true
        visible: text.length > 0
        wrapMode: Text.WordWrap
        text: Keyboard.message
        color: UiSettings.themeAccent
        font.pixelSize: 10
    }

    Label {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        text: qsTr("A combination is captured, not typed: press Detect, then the keys. Escape cancels, a combination "
                   + "already taken is refused by the name of the action that holds it, and a key typed into a field "
                   + "stays text.")
        color: UiSettings.themeTextDim
        font.pixelSize: 10
    }

    Repeater {
        model: Keyboard.actions

        Rectangle {
            required property var modelData
            Layout.fillWidth: true
            implicitHeight: row.implicitHeight + 10
            color: modelData.keys.length > 0 ? UiSettings.themePanel : UiSettings.themeSurface
            radius: 3

            RowLayout {
                id: row
                anchors.fill: parent
                anchors.margins: 5
                spacing: 6

                Label {
                    Layout.fillWidth: true
                    text: modelData.name
                    color: UiSettings.themeText
                    font.pixelSize: 11
                    elide: Text.ElideRight
                }

                Label {
                    objectName: "keyboardKeys_" + modelData.name
                    Layout.preferredWidth: 150
                    horizontalAlignment: Text.AlignRight
                    text: modelData.keys.length > 0 ? modelData.keys : qsTr("not bound")
                    color: modelData.keys.length > 0 ? UiSettings.themeText : UiSettings.themeTextDim
                    font.pixelSize: 11
                }

                HoverButton {
                    objectName: "keyboardDetect_" + modelData.name
                    text: Keyboard.capturingFor === modelData.name ? qsTr("press…") : qsTr("Detect")
                    font.pixelSize: 10
                    implicitHeight: 22
                    onClicked: Keyboard.detect(modelData.name)
                }

                HoverButton {
                    objectName: "keyboardClear_" + modelData.name
                    text: qsTr("Clear")
                    font.pixelSize: 10
                    implicitHeight: 22
                    enabled: modelData.keys.length > 0
                    onClicked: Keyboard.clear(modelData.name)
                }
            }
        }
    }
}
