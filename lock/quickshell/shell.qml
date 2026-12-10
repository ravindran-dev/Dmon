// Dmon Lock - the SDDM "dmon-lofi" greeter as a real ext-session-lock.
// Static backdrop, Orbitron type and layout from the Dmon Lofi greeter.
// Run: quickshell -c dmon-lock   (lock.sh does this; hyprlock is the fallback)
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    FontLoader { id: orbitron; source: Qt.resolvedUrl("Orbitron.ttf") }

    Controller {
        id: ctl
        onUnlocked: {
            lock.locked = false
            quitTimer.start()
        }
    }
    Timer { id: quitTimer; interval: 150; onTriggered: Qt.quit() }
    // Test hook: DMON_LOCK_AUTOUNLOCK=<seconds> releases the lock by itself.
    Timer {
        interval: (Number(Quickshell.env("DMON_LOCK_AUTOUNLOCK")) || 0) * 1000
        running: interval > 0
        onTriggered: ctl.unlocked()
    }

    WlSessionLock {
        id: lock
        locked: true
        onSecureChanged: if (secure) console.log("DMON_LOCK secure")

        WlSessionLockSurface {
            color: "#0B0A0F"
            Greeter { anchors.fill: parent; ctl: ctl; fontName: orbitron.name }
        }
    }
}
