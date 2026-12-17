import QtQuick
import QtQuick.Controls.Basic as Controls

Item {
    id: root
    required property Controller ctl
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
            GradientStop { position: 0.0; color: "#CC07060A" }
            GradientStop { position: 0.34; color: "#B307060A" }
            GradientStop { position: 0.56; color: "#1A07060A" }
            GradientStop { position: 1.0; color: "#0007060A" }
        }
    }
    Rectangle {
        anchors.fill: parent
        gradient: Gradient {
            GradientStop { position: 0.63; color: "#0007060A" }
            GradientStop { position: 0.86; color: "#B307060A" }
            GradientStop { position: 1.0; color: "#CB07060A" }
        }
    }

    Petals {
        anchors.fill: parent
        scaleFactor: root.s
        accent: root.accent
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
            color: "#EDFFFFFF"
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
            color: "#D9FFFFFF"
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
            selectedTextColor: "#200F16"
            font.pixelSize: 18 * root.s
            font.letterSpacing: 4 * root.s
            focus: true
            background: Rectangle {
                color: "#12FFFFFF"
                Rectangle {
                    anchors.bottom: parent.bottom
                    width: parent.width
                    height: 2
                    color: root.accent
                    opacity: password.activeFocus ? 1 : 0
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
                color: "#D9FFFFFF"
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
        y: 955 * root.s
        text: "LOCKED · DMON    " + ctl.status
        font.pixelSize: 14 * root.s
        font.weight: Font.Bold
        font.letterSpacing: 1.5 * root.s
        color: "#EDFFFFFF"
    }


    Component.onCompleted: password.forceActiveFocus()
}
