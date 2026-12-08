import QtQuick
import QtQuick.Controls.Basic as Controls

Item {
    id: root
    implicitWidth: 1920
    implicitHeight: 1080

    // Every size below is measured on a 1920x1080 canvas and scaled from there.
    readonly property real s: Math.min(width / 1920, height / 1080)
    readonly property color accent: config.Accent || "#F2A7A0"
    readonly property bool reducedMotion: String(config.ReducedMotion) === "true"
    readonly property bool petals: String(config.Petals) !== "false" && !reducedMotion

    property date now: new Date()
    property int userIndex: Math.max(0, userModel.lastIndex)
    property int sessionIndex: Math.max(0, sessionModel.lastIndex)
    property bool signingIn: false
    property string message: ""
    property string armed: ""

    readonly property var account: users.count > 0 ? users.objectAt(userIndex % users.count) : null
    readonly property var session: sessions.count > 0 ? sessions.objectAt(sessionIndex % sessions.count) : null

    FontLoader { id: orbitron; source: "Orbitron.ttf" }

    Instantiator {
        id: users
        model: userModel
        delegate: QtObject { readonly property string name: model.name }
    }
    Instantiator {
        id: sessions
        model: sessionModel
        delegate: QtObject { readonly property string name: model.name }
    }

    function nextUser() {
        if (users.count > 1) userIndex = (userIndex + 1) % users.count
        password.clear()
        message = ""
        password.forceActiveFocus()
    }
    function nextSession() {
        if (sessions.count > 0) sessionIndex = (sessionIndex + 1) % sessions.count
        password.forceActiveFocus()
    }
    function signIn() {
        if (signingIn || !account || !session) return
        signingIn = true
        message = ""
        sddm.login(account.name, password.text, sessionIndex)
    }
    // Power actions need a second click, so a stray one cannot shut the machine down.
    function power(action) {
        if (armed !== action) {
            armed = action
            disarm.restart()
        } else if (action === "poweroff") sddm.powerOff()
        else sddm.reboot()
    }

    Connections {
        target: sddm
        function onLoginFailed() {
            root.signingIn = false
            root.message = "ACCESS DENIED"
            password.clear()
            password.forceActiveFocus()
            shake.restart()
        }
    }

    Timer { interval: 1000; running: true; repeat: true; onTriggered: root.now = new Date() }
    Timer { id: disarm; interval: 3000; onTriggered: root.armed = "" }

    component Label: Text {
        font.family: orbitron.name
        color: "white"
        renderType: Text.QtRendering
    }

    component Action: Item {
        id: action
        property alias text: caption.text
        signal activated()
        width: caption.implicitWidth
        height: caption.implicitHeight + 16 * root.s
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: text
        Accessible.onPressAction: activated()
        Keys.onReturnPressed: activated()
        Keys.onSpacePressed: activated()
        Label {
            id: caption
            anchors.verticalCenter: parent.verticalCenter
            font.pixelSize: 14 * root.s
            font.weight: Font.Bold
            font.letterSpacing: 1.5 * root.s
            color: mouse.containsMouse || action.activeFocus ? root.accent : "#A8FFFFFF"
        }
        MouseArea {
            id: mouse
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: action.activated()
        }
    }

    Rectangle { anchors.fill: parent; color: "#0B0A0F" }

    Image {
        anchors.fill: parent
        source: config.Wallpaper || ""
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
    }

    // Darkens the left and bottom edges so the text stays readable.
    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0.0; color: "#8C07060A" }
            GradientStop { position: 0.45; color: "#1A07060A" }
            GradientStop { position: 1.0; color: "#0007060A" }
        }
    }
    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop { position: 0.6; color: "#0007060A" }
            GradientStop { position: 1.0; color: "#8C07060A" }
        }
    }

    Repeater {
        model: root.petals ? 26 : 0
        Item {
            id: petal
            readonly property real size: (16 + Math.random() * 26) * root.s
            readonly property real startX: Math.random() * root.width * 1.3
            readonly property int duration: 9000 + Math.random() * 11000
            property real progress: 0
            x: startX - progress * root.width * 0.3
            y: -60 + progress * (root.height + 120)
            opacity: 0.35 + Math.random() * 0.45
            rotation: -30 + progress * (240 + startX % 200)

            Rectangle {
                width: petal.size
                height: petal.size * 0.42
                radius: height / 2
                topLeftRadius: 0
                bottomRightRadius: 0
                color: index % 3 === 0 ? root.accent : "#E5575F"
                antialiasing: true
            }

            // The first pass starts part-way down so the screen is never empty.
            SequentialAnimation {
                running: true
                NumberAnimation {
                    target: petal; property: "progress"
                    from: index / 26; to: 1
                    duration: petal.duration * (1 - index / 26)
                }
                NumberAnimation {
                    target: petal; property: "progress"
                    from: 0; to: 1
                    duration: petal.duration
                    loops: Animation.Infinite
                }
            }
        }
    }

    Column {
        x: 100 * root.s
        y: 112 * root.s
        spacing: 8 * root.s

        Label {
            text: Qt.formatTime(root.now, config.ClockFormat || "HH:mm")
            font.pixelSize: 104 * root.s
            style: Text.Raised
            styleColor: "#66F2A7A0"
        }
        Label {
            text: {
                const english = Qt.locale("en_US")
                return (english.toString(root.now, "dddd") + "  //  "
                    + english.toString(root.now, "MMMM d")).toUpperCase()
            }
            font.pixelSize: 17 * root.s
            font.letterSpacing: 7 * root.s
            color: "#C0FFFFFF"
        }
    }

    Rectangle {
        id: card
        property real nudge: 0
        x: 100 * root.s + nudge
        y: 517 * root.s
        width: 418 * root.s
        height: 236 * root.s
        color: "#D90E0D11"

        SequentialAnimation {
            id: shake
            loops: 3
            NumberAnimation { target: card; property: "nudge"; to: root.reducedMotion ? 0 : 10 * root.s; duration: 45 }
            NumberAnimation { target: card; property: "nudge"; to: root.reducedMotion ? 0 : -10 * root.s; duration: 90 }
            NumberAnimation { target: card; property: "nudge"; to: 0; duration: 45 }
        }

        Rectangle { x: -5 * root.s; width: 5 * root.s; height: parent.height; color: root.accent; opacity: 0.2 }
        Rectangle { width: 4 * root.s; height: parent.height; color: root.accent }

        Label {
            x: 40 * root.s
            y: 39 * root.s
            text: "USER"
            font.pixelSize: 12 * root.s
            font.weight: Font.Bold
            font.letterSpacing: 4 * root.s
            color: "#80FFFFFF"
        }

        Row {
            x: 40 * root.s
            y: 66 * root.s
            spacing: 22 * root.s

            Label {
                id: username
                text: root.account ? root.account.name.toUpperCase() : ""
                width: Math.min(implicitWidth, 270 * root.s)
                elide: Text.ElideRight
                font.pixelSize: 32 * root.s
            }
            Rectangle {
                anchors.verticalCenter: username.verticalCenter
                width: 32 * root.s
                height: 30 * root.s
                color: switcher.containsMouse || activeFocus ? "#33FFFFFF" : "#14FFFFFF"
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Accessible.name: "Switch user"
                Keys.onReturnPressed: root.nextUser()
                Keys.onSpacePressed: root.nextUser()
                Text {
                    anchors.centerIn: parent
                    text: "↕"
                    font.pixelSize: 17 * root.s
                    color: root.accent
                }
                MouseArea {
                    id: switcher
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: root.nextUser()
                }
            }
        }

        Controls.TextField {
            id: password
            x: 42 * root.s
            y: 144 * root.s
            width: 338 * root.s
            height: 52 * root.s
            leftPadding: 20 * root.s
            rightPadding: 20 * root.s
            verticalAlignment: TextInput.AlignVCenter
            echoMode: TextInput.Password
            passwordCharacter: "•"
            inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
            readOnly: root.signingIn
            color: "white"
            selectionColor: root.accent
            font.pixelSize: 18 * root.s
            font.letterSpacing: 4 * root.s
            focus: true
            Accessible.name: "Password"
            background: Rectangle {
                color: "#12FFFFFF"
                Rectangle {
                    anchors.bottom: parent.bottom
                    width: parent.width
                    height: 1
                    color: root.accent
                    opacity: password.activeFocus ? 0.55 : 0
                }
            }
            onAccepted: root.signIn()
            onTextEdited: root.message = ""

            Label {
                anchors.verticalCenter: parent.verticalCenter
                x: password.leftPadding + 4 * root.s
                visible: password.text.length === 0
                text: root.signingIn ? "VERIFYING" : "PASSCODE"
                font.pixelSize: 13 * root.s
                font.letterSpacing: 4 * root.s
                color: "#55FFFFFF"
            }
        }

        Label {
            x: 42 * root.s
            y: 207 * root.s
            text: root.message || (typeof keyboard !== "undefined" && keyboard.capsLock ? "CAPS LOCK ON" : "")
            font.pixelSize: 11 * root.s
            font.letterSpacing: 3 * root.s
            color: root.accent
            Accessible.role: Accessible.AlertMessage
        }
    }

    Row {
        x: 100 * root.s
        y: 955 * root.s
        spacing: 52 * root.s

        Action {
            visible: sddm.canPowerOff
            text: root.armed === "poweroff" ? "CONFIRM?" : "SHUTDOWN"
            onActivated: root.power("poweroff")
        }
        Action {
            visible: sddm.canReboot
            text: root.armed === "reboot" ? "CONFIRM?" : "REBOOT"
            onActivated: root.power("reboot")
        }
        Action {
            // "Hyprland (uwsm-managed)" reads as "HYPRLAND · UWSM-MANAGED".
            text: "·  " + (root.session
                ? root.session.name.replace(/\s*\((.*)\)\s*$/, " · $1").toUpperCase() : "")
            onActivated: root.nextSession()
        }
    }

    Component.onCompleted: password.forceActiveFocus()
}
