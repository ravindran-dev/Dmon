// Dmon Lock - the SDDM "dmon-lofi" greeter as a real ext-session-lock.
// Layout and petals from the Dmon Lofi greeter. Hyprlock is the fallback.
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    id: root
    property bool releasing: false
    FontLoader { id: orbitron; source: Qt.resolvedUrl("Orbitron.ttf") }

    Controller {
        id: auth
        onUnlocked: {
            root.releasing = true
            lock.locked = false
            console.log("DMON_LOCK released")
            quitTimer.start()
        }
    }
    Timer { id: quitTimer; interval: 150; onTriggered: Qt.quit() }
    Timer {
        interval: 2500
        running: !lock.secure && !root.releasing
        onTriggered: Qt.exit(1)
    }

    WlSessionLock {
        id: lock
        locked: true
        onSecureChanged: if (secure) console.log("DMON_LOCK secure")

        WlSessionLockSurface {
            color: "#0B0A0F"
            Greeter { anchors.fill: parent; ctl: auth; fontName: orbitron.name }
        }
    }
}
