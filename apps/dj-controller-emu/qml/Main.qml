import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: root
    width: 1360
    height: 860
    minimumWidth: 980
    minimumHeight: 680
    visible: true
    title: qsTr("Controller Emulator — %1").arg(Emu.controllerName)
    color: "#131313"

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
        anchors.margins: 10
        spacing: 8

        RowLayout {
            Layout.fillWidth: true
            spacing: 12

            ColumnLayout {
                spacing: 1
                Label {
                    text: Emu.controllerName
                    color: "#f0f3f6"
                    font.pixelSize: 20
                    font.bold: true
                }
                Label {
                    text: [Emu.controllerId, Emu.manual].filter(function (part) { return part !== "" }).join(" · ")
                          || "no controller id in the mapping file"
                    color: "#8a8a8a"
                    font.pixelSize: 11
                }
            }
            Item { Layout.fillWidth: true }
            ColumnLayout {
                spacing: 1
                Label {
                    text: "MIDI: " + Emu.portStatus
                    color: Emu.portStatus.indexOf("ready") === 0 ? "#66d98a" : "#e0a040"
                    font.pixelSize: 11
                    font.bold: true
                    horizontalAlignment: Text.AlignRight
                }
                Label {
                    text: Emu.sentCount + " sent  ·  " + Emu.receivedCount + " received  ·  "
                          + Emu.elementCount + " controls"
                    color: "#8a8a8a"
                    font.pixelSize: 11
                    horizontalAlignment: Text.AlignRight
                }
            }
        }

        Rectangle {
            Layout.fillWidth: true
            height: 1
            color: "#2a2a2a"
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 10

            Rectangle {
                Layout.preferredWidth: 420
                Layout.fillHeight: true
                color: "#1b1b1b"
                border.color: "#2e2e2e"
                border.width: 1
                radius: 6

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 10
                    spacing: 6

                    Label {
                        text: "CONTROLLER PICTURE"
                        color: "#7a7a7a"
                        font.pixelSize: 10
                        font.letterSpacing: 1.4
                    }

                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        Image {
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
                            width: parent.width * 0.8
                            spacing: 8

                            Label {
                                Layout.fillWidth: true
                                text: "No picture"
                                color: "#f0f3f6"
                                font.pixelSize: 18
                                horizontalAlignment: Text.AlignHCenter
                            }
                            Label {
                                Layout.fillWidth: true
                                text: Emu.imageHint
                                color: "#8a8a8a"
                                wrapMode: Text.WordWrap
                                horizontalAlignment: Text.AlignHCenter
                            }
                        }
                    }

                    Label {
                        Layout.fillWidth: true
                        text: Emu.imageHint
                        color: "#7a7a7a"
                        font.pixelSize: 10
                        wrapMode: Text.WordWrap
                    }
                    Label {
                        Layout.fillWidth: true
                        text: Emu.sourceFiles
                        color: "#666666"
                        font.pixelSize: 9
                        wrapMode: Text.WrapAnywhere
                        maximumLineCount: 2
                        elide: Text.ElideMiddle
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: Emu.controllerDescription !== ""
                        text: Emu.controllerDescription
                        color: "#777777"
                        font.pixelSize: 10
                        wrapMode: Text.WordWrap
                        maximumLineCount: 4
                        elide: Text.ElideRight
                    }
                    Label {
                        Layout.fillWidth: true
                        visible: Emu.warnings.length > 0
                        text: Emu.warnings.join("; ")
                        color: "#d09040"
                        font.pixelSize: 10
                        wrapMode: Text.WordWrap
                    }
                }
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                color: "#161616"
                border.color: "#2e2e2e"
                border.width: 1
                radius: 6

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 6

                    RowLayout {
                        Layout.fillWidth: true
                        Label {
                            text: "CONTROL SURFACE"
                            color: "#7a7a7a"
                            font.pixelSize: 10
                            font.letterSpacing: 1.4
                        }
                        Item { Layout.fillWidth: true }
                        Label {
                            text: Emu.lastMessage
                            color: "#9aa4aa"
                            font.pixelSize: 10
                            font.family: "monospace"
                        }
                    }

                    ScrollView {
                        id: surfaceScroll
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        contentWidth: availableWidth

                        Flow {
                            id: surfaceFlow
                            width: surfaceScroll.availableWidth
                            spacing: 8

                            Repeater {
                                model: Emu

                                delegate: Item {
                                    width: model.kind === "header" ? surfaceFlow.width : 148
                                    height: model.kind === "header" ? 28 : 118

                                    Rectangle {
                                        visible: model.kind === "header"
                                        anchors.fill: parent
                                        color: "#202020"
                                        radius: 3

                                        Label {
                                            anchors.verticalCenter: parent.verticalCenter
                                            x: 8
                                            text: model.label
                                            color: "#e0b050"
                                            font.bold: true
                                            font.pixelSize: 12
                                            font.letterSpacing: 0.5
                                            elide: Text.ElideRight
                                            width: parent.width - 130
                                        }
                                        Label {
                                            anchors.verticalCenter: parent.verticalCenter
                                            anchors.right: parent.right
                                            anchors.rightMargin: 8
                                            text: model.detail
                                            color: "#7a7a7a"
                                            font.pixelSize: 10
                                        }
                                    }

                                    ControlPad {
                                        visible: model.kind === "button"
                                        anchors.fill: parent
                                        controlId: model.id
                                        label: model.label
                                        detail: model.detail
                                        address: model.address
                                        value: model.value
                                        pressed: model.pressed
                                        lit: model.lit
                                        colour: model.colour
                                        hasInput: model.hasInput
                                        hasOutput: model.hasOutput
                                    }

                                    ControlKnob {
                                        visible: model.kind === "knob"
                                        anchors.fill: parent
                                        controlId: model.id
                                        label: model.label
                                        detail: model.detail
                                        address: model.address
                                        value: model.value
                                        lit: model.lit
                                        colour: model.colour
                                        hasInput: model.hasInput
                                        hasOutput: model.hasOutput
                                    }

                                    ControlFader {
                                        visible: model.kind === "fader"
                                        anchors.fill: parent
                                        controlId: model.id
                                        label: model.label
                                        detail: model.detail
                                        address: model.address
                                        value: model.value
                                        lit: model.lit
                                        colour: model.colour
                                        hasInput: model.hasInput
                                        hasOutput: model.hasOutput
                                    }

                                    ControlFader {
                                        visible: model.kind === "wheel"
                                        anchors.fill: parent
                                        controlId: model.id
                                        label: model.label
                                        detail: model.detail
                                        address: model.address
                                        value: model.value
                                        lit: model.lit
                                        colour: model.colour
                                        hasInput: model.hasInput
                                        hasOutput: model.hasOutput
                                        bipolar: true
                                    }

                                    ControlIndicator {
                                        visible: model.kind === "indicator"
                                        anchors.fill: parent
                                        controlId: model.id
                                        label: model.label
                                        detail: model.detail
                                        address: model.address
                                        value: model.value
                                        lit: model.lit
                                        colour: model.colour
                                        hasOutput: model.hasOutput
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
