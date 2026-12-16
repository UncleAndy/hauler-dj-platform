import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: root
    width: 1360
    height: 840
    minimumWidth: 900
    minimumHeight: 620
    visible: true
    title: qsTr("Controller Emulator — %1").arg(Emu.controllerName)
    color: "#0b0b0b"

    palette.window: "#181818"
    palette.windowText: "#c8c8c8"
    palette.base: "#101010"
    palette.alternateBase: "#202020"
    palette.text: "#c8c8c8"
    palette.button: "#282828"
    palette.buttonText: "#c8c8c8"
    palette.brightText: "#f0f3f6"
    palette.highlight: "#5090f0"
    palette.highlightedText: "#f0f3f6"

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 44
            color: "#151515"
            border.color: "#2a2a2a"
            border.width: 1

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                spacing: 12

                Label {
                    text: Emu.controllerName
                    color: "#f0f3f6"
                    font.pixelSize: 16
                    font.bold: true
                }
                Label {
                    text: [Emu.controllerId, Emu.manual].filter(function (part) { return part !== "" }).join(" · ")
                    color: "#7f8a92"
                    font.pixelSize: 11
                }
                Item { Layout.fillWidth: true }
                Label {
                    text: Emu.lastMessage
                    color: "#9aa4aa"
                    font.pixelSize: 10
                    font.family: "monospace"
                }
                Label {
                    text: Emu.sentCount + " sent · " + Emu.receivedCount + " recv · " + Emu.elementCount + " controls"
                    color: "#7f8a92"
                    font.pixelSize: 10
                }
                Label {
                    text: Emu.portStatus
                    color: Emu.portStatus.indexOf("ready") === 0 ? "#66d98a" : "#e0a040"
                    font.pixelSize: 10
                    font.bold: true
                }
            }
        }

        Item {
            id: stage
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true

            Image {
                id: picture
                anchors.fill: parent
                source: Emu.imageSource
                fillMode: Image.PreserveAspectFit
                asynchronous: true
                cache: true
                visible: Emu.imageSource !== ""
            }

            ColumnLayout {
                visible: Emu.imageSource === ""
                anchors.centerIn: parent
                width: parent.width * 0.55
                spacing: 6
                Label {
                    Layout.fillWidth: true
                    text: Emu.controllerName
                    color: "#3d454c"
                    font.pixelSize: Math.max(20, stage.width * 0.045)
                    font.bold: true
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.WordWrap
                }
                Label {
                    Layout.fillWidth: true
                    text: Emu.imageHint
                    color: "#4b545c"
                    font.pixelSize: 12
                    wrapMode: Text.WordWrap
                    horizontalAlignment: Text.AlignHCenter
                }
            }

            Item {
                id: content
                x: picture.paintedWidth > 0 ? (picture.width - picture.paintedWidth) / 2 : 36
                y: picture.paintedHeight > 0 ? (picture.height - picture.paintedHeight) / 2 : 36
                width: picture.paintedWidth > 0 ? picture.paintedWidth : stage.width - 72
                height: picture.paintedHeight > 0 ? picture.paintedHeight : stage.height - 72

                Repeater {
                    model: Emu

                    delegate: ControlHotspot {
                        visible: !model.shadowed
                        z: model.z
                        x: model.px * content.width
                        y: model.py * content.height
                        width: Math.max(16, model.pw * content.width)
                        height: Math.max(13, model.ph * content.height)

                        controlId: model.id
                        kind: model.kind
                        label: model.label
                        detail: model.detail
                        address: model.address
                        group: model.group
                        value: model.value
                        pressed: model.pressed
                        lit: model.lit
                        colour: model.colour
                        hasInput: model.hasInput
                        hasOutput: model.hasOutput
                        horizontal: model.horizontal
                        localControl: model.localControl
                    }
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 24
            color: "#151515"
            border.color: "#2a2a2a"
            border.width: 1

            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                spacing: 12
                Label {
                    text: "Controls and lights are overlaid on the controller picture · hover for a label, click/drag to send MIDI"
                    color: "#6e7981"
                    font.pixelSize: 10
                }
                Item { Layout.fillWidth: true }
                Label {
                    text: Emu.imageHint
                    color: "#566068"
                    font.pixelSize: 10
                    elide: Text.ElideRight
                    Layout.maximumWidth: 420
                }
            }
        }
    }
}
