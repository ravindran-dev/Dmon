// Safe preview: the same greeter in an ordinary window (no session lock).
// quickshell -p preview.qml
import QtQuick
import Quickshell

ShellRoot {
    FontLoader { id: orbitron; source: Qt.resolvedUrl("Orbitron.ttf") }
    Controller { id: auth; onUnlocked: { console.log("DMON_PREVIEW unlocked"); Qt.quit() } }
    FloatingWindow {
        implicitWidth: 960
        implicitHeight: 540
        color: "#0B0A0F"
        Greeter { anchors.fill: parent; ctl: auth; fontName: orbitron.name }
    }
}
