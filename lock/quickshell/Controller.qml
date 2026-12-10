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
        if (!pam.start()) {
            pending = ""
            checking = false
            message = "AUTH ERROR"
            failed()
        }
    }

    PamContext {
        id: pam
        config: "hyprlock"
        onPamMessage: {
            if (!responseRequired) return
            if (responseVisible) abort()
            else respond(ctl.pending)
        }
        onCompleted: result => {
            ctl.pending = ""
            ctl.checking = false
            if (result === PamResult.Success) {
                ctl.unlocked()
            } else {
                ctl.message = result === PamResult.Error ? "AUTH ERROR" : "ACCESS DENIED"
                ctl.failed()
            }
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
