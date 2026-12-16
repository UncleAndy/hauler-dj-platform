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
    // The controller picture is the window's face: no OS title bar, drag from any inactive place,
    // resize from the thin edge grips added below. Alt+F4 still closes it; the header has buttons.
    flags: Qt.Window | Qt.FramelessWindowHint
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

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton
                cursorShape: Qt.SizeAllCursor
                onPressed: root.startSystemMove()
            }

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
                Rectangle {
                    Layout.preferredWidth: 24
                    Layout.preferredHeight: 22
                    radius: 3
                    color: minimizeMouse.containsMouse ? "#2a2a2a" : "transparent"
                    Label {
                        anchors.centerIn: parent
                        text: "—"
                        color: "#c8c8c8"
                        font.pixelSize: 12
                    }
                    MouseArea {
                        id: minimizeMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: root.showMinimized()
                    }
                }
                Rectangle {
                    Layout.preferredWidth: 24
                    Layout.preferredHeight: 22
                    radius: 3
                    color: closeMouse.containsMouse ? "#5a2020" : "transparent"
                    Label {
                        anchors.centerIn: parent
                        text: "×"
                        color: "#d8d8d8"
                        font.pixelSize: 15
                    }
                    MouseArea {
                        id: closeMouse
                        anchors.fill: parent
                        hoverEnabled: true
                        onClicked: root.close()
                    }
                }
            }
        }

        Item {
            id: stage
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true

            // Empty picture, letterbox or a gap between controls: dragging here moves the window.
            // Hotspots are later siblings and keep their presses; output-only lamps pass through too.
            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton
                cursorShape: Qt.SizeAllCursor
                onPressed: root.startSystemMove()
            }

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

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton
                cursorShape: Qt.SizeAllCursor
                onPressed: root.startSystemMove()
            }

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

    // Thin edge grips keep the frameless window resizable by every edge and corner. They sit above
    // the picture but only take the outermost pixels, so the controls beneath stay reachable.
    Item {
        id: resizeOverlay
        anchors.fill: parent
        z: 1000
        readonly property int grip: 7

        MouseArea {
            anchors.top: parent.top
            anchors.left: parent.left
            anchors.right: parent.right
            height: resizeOverlay.grip
            cursorShape: Qt.SizeVerCursor
            onPressed: root.startSystemResize(Qt.TopEdge)
        }
        MouseArea {
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            height: resizeOverlay.grip
            cursorShape: Qt.SizeVerCursor
            onPressed: root.startSystemResize(Qt.BottomEdge)
        }
        MouseArea {
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: resizeOverlay.grip
            cursorShape: Qt.SizeHorCursor
            onPressed: root.startSystemResize(Qt.LeftEdge)
        }
        MouseArea {
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: resizeOverlay.grip
            cursorShape: Qt.SizeHorCursor
            onPressed: root.startSystemResize(Qt.RightEdge)
        }
        MouseArea {
            anchors.left: parent.left
            anchors.top: parent.top
            width: resizeOverlay.grip
            height: resizeOverlay.grip
            cursorShape: Qt.SizeFDiagCursor
            onPressed: root.startSystemResize(Qt.LeftEdge | Qt.TopEdge)
        }
        MouseArea {
            anchors.right: parent.right
            anchors.top: parent.top
            width: resizeOverlay.grip
            height: resizeOverlay.grip
            cursorShape: Qt.SizeBDiagCursor
            onPressed: root.startSystemResize(Qt.RightEdge | Qt.TopEdge)
        }
        MouseArea {
            anchors.left: parent.left
            anchors.bottom: parent.bottom
            width: resizeOverlay.grip
            height: resizeOverlay.grip
            cursorShape: Qt.SizeBDiagCursor
            onPressed: root.startSystemResize(Qt.LeftEdge | Qt.BottomEdge)
        }
        MouseArea {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            width: resizeOverlay.grip
            height: resizeOverlay.grip
            cursorShape: Qt.SizeFDiagCursor
            onPressed: root.startSystemResize(Qt.RightEdge | Qt.BottomEdge)
        }
    }
}
