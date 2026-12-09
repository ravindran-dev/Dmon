// Auth + state shared by the real lock (shell.qml) and the window preview.
import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Pam

Item {
    id: ctl
    visible: false

    readonly property color accent: "#F2A7A0"
    readonly property string user: Quickshell.env("USER") || ""
    // Tests point these at a throwaway PAM service; real use is "hyprlock".
    readonly property string pamDir: Quickshell.env("DMON_LOCK_PAM_DIR") || ""
    readonly property string pamService: Quickshell.env("DMON_LOCK_PAM_SERVICE") || "hyprlock"

    property string message: ""
    property bool checking: false
    property string status: ""
    property string pending: ""
    property date now: new Date()
    signal failed()
    signal unlocked()

    function submit(text) {
        if (checking || text.length === 0) return
        pending = text
        message = ""
        checking = true
        pam.start()
    }

    PamContext {
        id: pam
        config: ctl.pamService
        configDirectory: ctl.pamDir
        onPamMessage: {
            if (responseRequired) respond(ctl.pending)
        }
        onCompleted: result => {
            ctl.pending = ""
            ctl.checking = false
            if (result === PamResult.Success) {
                ctl.unlocked()
            } else {
                ctl.message = "ACCESS DENIED"
                ctl.failed()
            }
        }
        onError: error => {
            ctl.pending = ""
            ctl.checking = false
            ctl.message = "AUTH ERROR"
            ctl.failed()
        }
    }

    Process {
        id: info
        command: ["sh", "-c", "i=\"$HOME/.config/sway/graphite/lockinfo.sh\"; [ -x \"$i\" ] && echo \"$($i battery)    $($i network)\""]
        running: true
        stdout: StdioCollector { onStreamFinished: ctl.status = text.trim() }
    }
    Timer { interval: 30000; running: true; repeat: true; onTriggered: info.running = true }
    Timer { interval: 1000; running: true; repeat: true; onTriggered: ctl.now = new Date() }
}
