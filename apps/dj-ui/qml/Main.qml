// Root window: two decks and a crossfader, all driven by the engine's published state.
// The shell owns no audio and no domain logic (DJP-ARCH-001, DJP-UI-001, ADR-0003).
import QtQuick
import QtQuick.Controls
import QtQuick.Window
// No QtQuick.Layouts here on purpose: the window itself lays nothing out, every panel that does imports it for itself,
// and an import this file does not use is a claim about dependencies that is not true (qmllint says so).

import "shell"
import "settings"

ApplicationWindow {
    id: root
    width: 1366
    height: 768
    minimumWidth: 1366
    minimumHeight: 768
    visible: true
    // The deck is the face of the window: no OS title bar. The global strip, the empty shell and
    // the 6 px margin drag it; the edges keep resizing it; the strip carries minimize/maximize/close.
    flags: Qt.Window | Qt.FramelessWindowHint
    title: qsTr("DJ Platform — %1").arg(Bridge.connected ? qsTr("engine connected")
                                                        : qsTr("engine offline"))
    color: UiSettings.themeBackground

    // Controls take their colours from the window palette; setting it here propagates to every
    // Pane, Button and Label in the shell. The values are the measured Traktor scheme: neutral dark
    // greys and one blue accent, so nothing glares in a dark booth.
    palette.window: UiSettings.themeSurface
    palette.windowText: UiSettings.themeText
    palette.base: UiSettings.themeBackground
    palette.alternateBase: UiSettings.themePanel
    palette.text: UiSettings.themeText
    palette.button: UiSettings.themeRaised
    palette.buttonText: UiSettings.themeText
    palette.brightText: UiSettings.themePlayhead
    palette.highlight: UiSettings.themeAccent
    palette.highlightedText: UiSettings.themeAccentDim
    palette.toolTipBase: UiSettings.themePanel
    palette.toolTipText: UiSettings.themeText
    palette.placeholderText: UiSettings.themeTextDim

    // Any part of the shell no control asks for (the margin, empty gaps, the global strip's
    // background) still reaches this layer: a left press drags the frameless window, a double click
    // toggles maximized, the way an OS title bar does.
    MouseArea {
        id: windowDrag
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton
        cursorShape: Qt.SizeAllCursor
        onPressed: root.startSystemMove()
        onDoubleClicked: {
            if (root.visibility === Window.Maximized) {
                root.showNormal()
            } else {
                root.showMaximized()
            }
        }
    }

    // The arrangement lives in ShellLayout: the proportions are settings, the splitters write them
    // back, and this window only owns the palette and the size.
    ShellLayout {
        anchors.fill: parent
        anchors.margins: 6
        onSettingsAsked: settingsWindow.open()
        onLinkSettingsAsked: settingsWindow.openSection("link")
        onMidiSettingsAsked: settingsWindow.openSection("midi_clock")
    }

    // Over everything, under nothing: the settings window takes the whole application, whichever panel asked for it.
    // A modal popup sizes itself over the overlay: no anchors and no z, both of which a Popup does not have.
    SettingsWindow {
        id: settingsWindow
    }

    // Thin edge grips keep the frameless window resizable by every edge and corner. They sit above
    // the panels but only take the outermost pixels, so the desk below stays reachable.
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
