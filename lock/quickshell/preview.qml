// Safe preview: the same greeter in an ordinary window (no session lock).
// quickshell -p preview.qml   -   handy with DMON_LOCK_PAM_* for a fake login.
import QtQuick
import Quickshell

ShellRoot {
    FontLoader { id: orbitron; source: Qt.resolvedUrl("Orbitron.ttf") }
    Controller { id: ctl; onUnlocked: { console.log("DMON_PREVIEW unlocked"); Qt.quit() } }
    FloatingWindow {
        implicitWidth: 960
        implicitHeight: 540
        color: "#0B0A0F"
        Greeter { anchors.fill: parent; ctl: ctl; fontName: orbitron.name }
    }
}
