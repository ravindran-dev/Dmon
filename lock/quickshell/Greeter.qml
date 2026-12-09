import QtQuick
import QtQuick.Controls.Basic as Controls

Item {
    id: root
    property var ctl
    property string fontName: ""
    readonly property real s: Math.min(width / 1920, height / 1080)
    readonly property color accent: ctl.accent

    component Label: Text {
        font.family: root.fontName
        color: "white"
        renderType: Text.QtRendering
    }

    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.ArrowCursor
        hoverEnabled: true
        onClicked: password.forceActiveFocus()
    }

    Image {
        anchors.fill: parent
        source: Qt.resolvedUrl("wallpaper.png")
        fillMode: Image.PreserveAspectCrop
        asynchronous: true
    }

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
        model: 26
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
            text: Qt.formatTime(ctl.now, "HH:mm")
            font.pixelSize: 104 * root.s
            style: Text.Raised
            styleColor: "#66F2A7A0"
        }
        Label {
            text: {
                const english = Qt.locale("en_US")
                return (english.toString(ctl.now, "dddd") + "  //  "
                    + english.toString(ctl.now, "MMMM d")).toUpperCase()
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
            NumberAnimation { target: card; property: "nudge"; to: 10 * root.s; duration: 45 }
            NumberAnimation { target: card; property: "nudge"; to: -10 * root.s; duration: 90 }
            NumberAnimation { target: card; property: "nudge"; to: 0; duration: 45 }
        }
        Connections {
            target: ctl
            function onFailed() {
                password.clear()
                password.forceActiveFocus()
                shake.restart()
            }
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
        Label {
            x: 40 * root.s
            y: 66 * root.s
            width: 340 * root.s
            text: ctl.user.toUpperCase()
            elide: Text.ElideRight
            font.pixelSize: 32 * root.s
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
            readOnly: ctl.checking
            color: "white"
            selectionColor: root.accent
            font.pixelSize: 18 * root.s
            font.letterSpacing: 4 * root.s
            focus: true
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
            onAccepted: ctl.submit(text)
            onTextEdited: ctl.message = ""

            Label {
                anchors.verticalCenter: parent.verticalCenter
                x: password.leftPadding + 4 * root.s
                visible: password.text.length === 0
                text: ctl.checking ? "VERIFYING" : "PASSCODE"
                font.pixelSize: 13 * root.s
                font.letterSpacing: 4 * root.s
                color: "#55FFFFFF"
            }
        }

        Label {
            x: 42 * root.s
            y: 207 * root.s
            text: ctl.message
            font.pixelSize: 11 * root.s
            font.letterSpacing: 3 * root.s
            color: root.accent
        }
    }

    Label {
        x: 100 * root.s
        y: 985 * root.s
        text: ctl.status
        font.pixelSize: 14 * root.s
        font.weight: Font.Bold
        font.letterSpacing: 1.5 * root.s
        color: "#A8FFFFFF"
    }


    Component.onCompleted: password.forceActiveFocus()
}
