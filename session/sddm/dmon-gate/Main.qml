import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Layouts

Item {
    id: gate
    implicitWidth: 1280
    implicitHeight: 800

    GatePalette { id: dmonPalette }
    readonly property var colors: dmonPalette
    readonly property bool reducedMotion: String(config.ReducedMotion) === "true"
    readonly property bool wayland: Qt.platform.pluginName.includes("wayland")
    readonly property bool wide: width >= 1060
    readonly property bool tall: viewport.height >= 600
    readonly property real cardWidth: Math.min(width - 32, 380)
    readonly property real cardRadius: optionNumber(config.CornerRadius, 16, 12, 26)
    readonly property real cardOpacity: optionNumber(config.CardOpacity, 0.90, 0.86, 1)
    readonly property real fontSize: optionNumber(config.FontSize, 15, 12, 21)
    readonly property int motion: reducedMotion ? 0 : optionNumber(config.AnimationDuration, 190, 120, 420)
    property int entrance: 0
    property bool revealPassword: false
    property bool accepted: false
    function optionNumber(value, fallback, low, high) {
        if (value === undefined || String(value).trim() === "") return fallback
        const number = Number(value)
        return Number.isFinite(number) ? Math.min(high, Math.max(low, number)) : fallback
    }
    function enabledOption(value) { return String(value) !== "false" }
    function localAsset(value, fallback) {
        const path = String(value || fallback)
        if (path.startsWith("/")) return "file://" + path
        if (path.includes(":")) return Qt.resolvedUrl(fallback)
        return Qt.resolvedUrl(path)
    }
    function tinted(color, opacity) { return Qt.rgba(color.r, color.g, color.b, opacity) }
    readonly property color inputGlass: tinted(colors.bg0, 0.52)
    readonly property color inputEdge: tinted(colors.border, 0.88)
    readonly property color popupGlass: tinted(colors.bg1, 0.92)
    function sessionName(name) {
        return name.startsWith("Dmon Desktop (SwayFX") ? "Dmon (Sway)" : name
    }
    FontLoader { id: inter; source: "Inter-Regular.ttf" }
    FontLoader { source: "Inter-SemiBold.ttf" }
    readonly property string typeface: config.FontFamily || inter.name || "sans-serif"
    property date now: new Date()
    property bool signingIn: false
    property bool keyboardRequested: false
    property string message: ""
    property string powerAction: ""

    function signIn() {
        if (signingIn || loginName.length === 0 || sessions.currentIndex < 0)
            return
        const secret = password.text
        signingIn = true
        revealPassword = false
        password.clear()
        keyboardRequested = false
        Qt.inputMethod.hide()
        sddm.login(loginName, secret, sessions.currentIndex)
    }

    readonly property string loginName: manual.checked ? username.text.trim() : accounts.currentValue || ""

    Connections {
        target: sddm
        function onLoginFailed() {
            gate.signingIn = false
            gate.message = qsTr("Sign-in failed. Check your username and password.")
            password.forceActiveFocus()
        }
        function onLoginSucceeded() {
            gate.accepted = true
            gate.signingIn = false
        }
    }

    Timer {
        interval: 1000
        running: true
        repeat: true
        onTriggered: gate.now = new Date()
    }

    Rectangle {
        anchors.fill: parent
        color: gate.colors.bg0
    }

    Image {
        id: wallpaper
        anchors.fill: parent
        asynchronous: true
        fillMode: Image.PreserveAspectCrop
        source: gate.localAsset(config.Wallpaper, "arch-rise.svg")
        opacity: gate.entrance > 0 ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: gate.motion } }
    }

    Loader {
        anchors.fill: parent
        active: String(config.Blur) === "true" && GraphicsInfo.api !== GraphicsInfo.Software
        source: "GateBlur.qml"
        onLoaded: item.wallpaper = wallpaper
    }

    Rectangle {
        anchors.fill: parent
        color: gate.tinted(gate.colors.bg0, gate.optionNumber(config.BackgroundOpacity, 0.04, 0, 0.85))
    }

    Timer {
        id: entryTimer
        interval: 85
        repeat: true
        onTriggered: {
            gate.entrance++
            if (gate.entrance >= 5) {
                stop()
                gate.focusLogin()
            }
        }
    }

    function focusLogin() {
        if (loginName.length > 0) password.forceActiveFocus()
        else username.forceActiveFocus()
    }

    component GlassPanel: Rectangle {
        radius: gate.cardRadius
        color: gate.tinted(gate.colors.bg1, gate.cardOpacity)
        border.color: gate.tinted(gate.colors.fg2, 0.37)
        Rectangle {
            anchors.fill: parent
            anchors.margins: -3
            z: -1
            radius: parent.radius + 3
            color: gate.tinted(gate.colors.shadow, 0.22)
        }
    }

    component Caption: Text {
        renderType: Text.QtRendering
        font.family: gate.typeface
        font.pixelSize: gate.fontSize - 2
        color: gate.colors.fg2
    }

    component GateButton: Controls.Button {
        id: control
        property bool primary: false
        property string symbol: ""
        property bool tile: false
        implicitWidth: tile ? 76 : Math.max(36, contentItem.implicitWidth + 20)
        scale: down ? 0.96 : 1
        Behavior on scale { NumberAnimation { duration: gate.reducedMotion ? 0 : 120 } }
        implicitHeight: tile ? 50 : 40
        padding: 9
        font.family: gate.typeface
        font.pixelSize: tile ? gate.fontSize - 3 : gate.fontSize - 1
        font.weight: control.primary ? Font.DemiBold : Font.Medium
        hoverEnabled: true
        opacity: enabled ? 1 : 0.48
        contentItem: Item {
            implicitWidth: label.implicitWidth + (control.symbol && !control.tile ? 20 : 0)
            Column {
                anchors.centerIn: parent
                spacing: 3
                GateIcon {
                    visible: control.tile
                    anchors.horizontalCenter: parent.horizontalCenter
                    name: control.symbol
                    tint: gate.colors.fg
                    width: 17
                    height: 17
                }
                Text {
                    id: label
                    anchors.horizontalCenter: parent.horizontalCenter
                    text: control.text
                    font: control.font
                    renderType: Text.QtRendering
                    color: control.primary ? gate.colors.on_accent : gate.colors.fg
                }
            }
            GateIcon {
                visible: !control.tile && control.symbol !== "" && !(control.primary && gate.signingIn)
                anchors.right: label.text.length > 0 ? parent.right : undefined
                anchors.horizontalCenter: label.text.length === 0 ? parent.horizontalCenter : undefined
                anchors.verticalCenter: parent.verticalCenter
                width: 17
                height: 17
                name: control.symbol
                tint: control.primary ? gate.colors.on_accent : gate.colors.fg2
            }
            GateLoader {
                visible: control.primary && gate.signingIn
                running: visible && !gate.reducedMotion
                tint: gate.colors.on_accent
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
            }
        }
        background: Rectangle {
            radius: control.primary ? 10 : 8
            color: control.hovered || control.down
                ? gate.tinted(gate.colors.elevated, 0.77) : gate.tinted(gate.colors.surface, 0.52)
            Behavior on color { ColorAnimation { duration: gate.reducedMotion ? 0 : 120 } }
            gradient: control.primary ? loginGradient : null
            Gradient {
                id: loginGradient
                GradientStop {
                    position: 0
                    color: control.down ? gate.colors.accent : gate.colors.accent_hover
                    Behavior on color { ColorAnimation { duration: gate.reducedMotion ? 0 : 120 } }
                }
                GradientStop {
                    position: 1
                    color: control.hovered && !control.down ? gate.colors.accent_hover : gate.colors.accent
                    Behavior on color { ColorAnimation { duration: gate.reducedMotion ? 0 : 120 } }
                }
            }
            border.color: control.visualFocus
                ? (control.primary ? gate.colors.fg : gate.colors.accent)
                : (control.primary ? gate.tinted(gate.colors.on_accent, 0.25) : gate.inputEdge)
            border.width: control.visualFocus ? 2 : 1
        }
    }
    component GateField: Controls.TextField {
        id: field
        implicitHeight: 40
        leftPadding: 13
        rightPadding: 13
        font.family: gate.typeface
        font.pixelSize: gate.fontSize
        color: gate.colors.fg
        placeholderTextColor: gate.colors.fg2
        renderType: Text.QtRendering
        selectionColor: gate.colors.accent
        selectedTextColor: gate.colors.on_accent
        background: Rectangle {
            radius: 9
            color: gate.inputGlass
            border.color: field === password && gate.message !== "" ? gate.colors.error
                : field.activeFocus ? gate.colors.accent : gate.inputEdge
            Behavior on border.color { ColorAnimation { duration: gate.reducedMotion ? 0 : 150 } }
            border.width: field.activeFocus ? 2 : 1
        }
    }

    component GateSelect: Controls.ComboBox {
        id: select
        property string symbol: accountPicker ? "user" : "desktop"
        property bool accountPicker: false
        property var selectedAccount: null
        function accountChanged() {
            if (accountPicker && currentIndex >= 0)
                selectedAccount = accountDetails.objectAt(currentIndex)
        }
        onCurrentIndexChanged: accountChanged()
        Instantiator {
            id: accountDetails
            model: select.accountPicker ? userModel : null
            delegate: QtObject {
                readonly property string fullName: model.realName || model.name
                readonly property string username: model.name
            }
            onObjectAdded: select.accountChanged()
        }
        implicitHeight: 40
        leftPadding: 12
        rightPadding: 32
        font.family: gate.typeface
        font.pixelSize: gate.fontSize - 1
        palette.text: gate.colors.fg
        palette.buttonText: gate.colors.fg
        palette.highlight: gate.colors.elevated
        indicator: GateIcon {
            anchors.right: parent.right
            anchors.rightMargin: 11
            anchors.verticalCenter: parent.verticalCenter
            name: "chevron"
            tint: gate.colors.fg2
            width: 16
            height: 16
        }
        contentItem: RowLayout {
            spacing: 10
            GateIcon {
                visible: !select.accountPicker || !config.DefaultAvatar
                name: select.symbol
                tint: gate.colors.fg2
                Layout.preferredWidth: 17
                Layout.preferredHeight: 17
            }
            GateAvatar {
                visible: select.accountPicker && !!config.DefaultAvatar
                Layout.preferredWidth: 24
                Layout.preferredHeight: 24
                fallback: config.DefaultAvatar ? gate.localAsset(config.DefaultAvatar, "") : ""
            }
            ColumnLayout {
                Layout.fillWidth: true
                spacing: 1
                Text {
                    Layout.fillWidth: true
                    text: select.selectedAccount ? select.selectedAccount.fullName
                        : gate.sessionName(select.displayText)
                    font: select.font
                    color: gate.colors.fg
                    elide: Text.ElideRight
                }
                Caption {
                    visible: select.selectedAccount !== null && select.selectedAccount.fullName !== select.selectedAccount.username
                    text: select.selectedAccount ? select.selectedAccount.username : ""
                }
            }
        }
        background: Rectangle {
            radius: 9
            color: gate.inputGlass
            border.color: select.activeFocus ? gate.colors.accent : gate.inputEdge
            border.width: select.activeFocus ? 2 : 1
        }
        delegate: Controls.ItemDelegate {
            width: select.width - 8
            height: 40
            highlighted: select.highlightedIndex === index
            contentItem: Text {
                text: select.accountPicker ? (model.realName || model.name) : gate.sessionName(model.name)
                color: gate.colors.fg
                font: select.font
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
            }
            background: Rectangle {
                radius: 6
                color: parent.highlighted || parent.hovered ? gate.tinted(gate.colors.elevated, 0.80) : "transparent"
            }
        }
        popup: Controls.Popup {
            y: select.height + 4
            width: select.width
            padding: 4
            enter: Transition {
                NumberAnimation { property: "opacity"; from: 0; to: 1; duration: gate.reducedMotion ? 0 : 180 }
            }
            implicitHeight: Math.min(contentItem.contentHeight + 8, 208)
            contentItem: ListView {
                clip: true
                model: select.popup.visible ? select.delegateModel : null
                currentIndex: select.highlightedIndex
                Controls.ScrollIndicator.vertical: Controls.ScrollIndicator {}
            }
            background: Rectangle {
                radius: 14
                color: gate.popupGlass
                border.color: gate.colors.border
            }
        }
    }

    Rectangle {
        anchors.fill: status
        anchors.margins: -6
        radius: 12
        color: gate.popupGlass
        visible: status.visible && status.width > 0
        opacity: status.opacity
    }

    RowLayout {
        id: status
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: 18
        visible: gate.enabledOption(config.ShowStatus)
        spacing: 8
        opacity: gate.entrance >= 2 ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: gate.motion } }
        Loader {
            source: "GateBattery.qml"
            onLoaded: {
                item.labelColor = Qt.binding(() => gate.colors.fg2)
                item.typeface = Qt.binding(() => gate.typeface)
                item.textSize = Qt.binding(() => gate.fontSize - 2)
            }
        }
        GateButton {
            id: layoutButton
            visible: typeof keyboard !== "undefined" && keyboard.layouts.length > 1
            implicitHeight: 30
            text: visible ? keyboard.layouts[keyboard.currentLayout]?.shortName || qsTr("Layout") : ""
            Accessible.name: qsTr("Keyboard layout")
            onClicked: layoutMenu.open()
            Controls.Menu {
                id: layoutMenu
                Repeater {
                    model: layoutButton.visible ? keyboard.layouts : []
                    Controls.MenuItem {
                        text: modelData.longName
                        checkable: true
                        checked: index === keyboard.currentLayout
                        onTriggered: keyboard.currentLayout = index
                    }
                }
            }
        }
    }

    Flickable {
        id: viewport
        anchors.fill: parent
        anchors.topMargin: gate.enabledOption(config.ShowStatus) ? 48 : 12
        anchors.bottomMargin: virtualKeyboard.visible ? virtualKeyboard.height + 8 : 12
        clip: true
        contentWidth: width
        contentHeight: Math.max(height, stack.implicitHeight + 16)
        boundsBehavior: Flickable.StopAtBounds

        ColumnLayout {
            id: stack
            width: gate.cardWidth
            x: gate.wide && config.CardPosition === "left" ? (viewport.width - width) * 0.28
                : (viewport.width - width) / 2
            y: Math.max(8, (viewport.height - implicitHeight) / 2)
            spacing: gate.tall ? 16 : 10

            GlassPanel {
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: clockText.implicitWidth + 28
                Layout.preferredHeight: clockText.implicitHeight + 12
                visible: gate.enabledOption(config.ShowStatus)
                opacity: gate.entrance >= 2 ? 1 : 0
                color: gate.popupGlass
                Behavior on opacity { NumberAnimation { duration: gate.motion } }
                ColumnLayout {
                    id: clockText
                    anchors.centerIn: parent
                    spacing: 2
                    Caption {
                        Layout.alignment: Qt.AlignHCenter
                        text: Qt.formatTime(gate.now, config.ClockFormat || "HH:mm")
                        font.pixelSize: gate.tall ? 54 : 37
                        font.weight: Font.Medium
                        font.letterSpacing: -2
                        color: gate.colors.fg
                    }
                    Caption {
                        Layout.alignment: Qt.AlignHCenter
                        text: Qt.formatDate(gate.now, config.DateFormat || "dddd · d MMMM")
                        font.pixelSize: gate.fontSize - 1
                    }
                }
            }

            GlassPanel {
                id: auth
                Layout.fillWidth: true
                Layout.preferredHeight: form.implicitHeight + 36
                opacity: gate.entrance >= 3 ? 1 : 0
                border.color: gate.colors.border
                Behavior on opacity { NumberAnimation { duration: gate.motion } }
                transform: Translate {
                    y: gate.entrance >= 3 ? 0 : 12
                    Behavior on y { NumberAnimation { duration: gate.motion; easing.type: Easing.OutCubic } }
                }

                ColumnLayout {
                    id: form
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.margins: 18
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 7

                    Image {
                        visible: gate.enabledOption(config.ShowLogo)
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: 112
                        Layout.preferredHeight: 36
                        source: "logo-horizontal.svg"
                        sourceSize.width: 320
                        fillMode: Image.PreserveAspectFit
                        scale: gate.accepted ? 1.06 : 1
                        Behavior on scale { NumberAnimation { duration: gate.motion } }
                    }
                    Caption {
                        visible: gate.enabledOption(config.ShowTagline)
                        Layout.alignment: Qt.AlignHCenter
                        Layout.bottomMargin: 7
                        text: qsTr("Own your space.")
                        font.pixelSize: gate.fontSize - 3
                        font.letterSpacing: 0.7
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 7
                        enabled: !gate.accepted
                        opacity: gate.accepted ? 0 : 1
                        Behavior on opacity { NumberAnimation { duration: gate.motion } }

                        GateSelect {
                            id: accounts
                            Layout.fillWidth: true
                            implicitHeight: 40
                            visible: !manual.checked
                            enabled: !gate.signingIn
                            accountPicker: true
                            model: userModel
                            textRole: "name"
                            valueRole: "name"
                            Accessible.name: qsTr("Account")
                        }
                        GateField {
                            id: username
                            visible: manual.checked
                            enabled: !gate.signingIn
                            Layout.fillWidth: true
                            placeholderText: qsTr("Username")
                            Accessible.name: placeholderText
                            onAccepted: password.forceActiveFocus()
                        }

                        Item {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 44
                            GateField {
                                id: password
                                anchors.fill: parent
                                leftPadding: 37
                                rightPadding: 44
                                enabled: !gate.signingIn
                                echoMode: gate.revealPassword ? TextInput.Normal : TextInput.Password
                                inputMethodHints: Qt.ImhHiddenText | Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                                Accessible.name: qsTr("Password")
                                placeholderText: qsTr("Password")
                                onAccepted: gate.signIn()
                                onTextEdited: gate.message = ""
                            }
                            GateIcon {
                                anchors.left: parent.left
                                anchors.leftMargin: 12
                                width: 17
                                height: 17
                                anchors.verticalCenter: parent.verticalCenter
                                name: "lock"
                                tint: gate.colors.fg2
                            }
                            GateButton {
                                anchors.right: parent.right
                                anchors.rightMargin: 5
                                anchors.verticalCenter: parent.verticalCenter
                                width: 32
                                height: 32
                                symbol: gate.revealPassword ? "eye-off" : "eye"
                                Accessible.name: gate.revealPassword ? qsTr("Hide password") : qsTr("Show password")
                                onClicked: { gate.revealPassword = !gate.revealPassword; password.forceActiveFocus() }
                            }
                        }
                        Caption {
                            Layout.fillWidth: true
                            visible: gate.message !== "" || (typeof keyboard !== "undefined" && keyboard.capsLock === true)
                            text: gate.message || qsTr("Caps Lock is on")
                            color: gate.message !== "" ? gate.colors.error : gate.colors.fg
                            wrapMode: Text.WordWrap
                            Accessible.role: Accessible.AlertMessage
                        }
                        RowLayout {
                            Layout.fillWidth: true
                            GateButton {
                                id: manual
                                implicitHeight: 30
                                visible: accounts.count > 0
                                checkable: true
                                checked: accounts.count === 0
                                text: checked ? qsTr("Choose account") : qsTr("Other user")
                                onClicked: checked ? username.forceActiveFocus() : password.forceActiveFocus()
                            }
                            Item { Layout.fillWidth: true }
                            GateButton {
                                implicitWidth: 44
                                implicitHeight: 30
                                visible: gate.wayland ? !!waylandKeyboard.item?.available : virtualKeyboard.status === Loader.Ready
                                symbol: "keyboard"
                                Accessible.name: qsTr("Toggle on-screen keyboard")
                                onClicked: {
                                    if (gate.wayland) {
                                        gate.focusLogin()
                                        waylandKeyboard.item.toggle()
                                        return
                                    }
                                    gate.keyboardRequested = !gate.keyboardRequested
                                    if (gate.keyboardRequested) {
                                        gate.focusLogin()
                                        Qt.inputMethod.show()
                                    } else Qt.inputMethod.hide()
                                }
                            }
                        }
                        GateButton {
                            Layout.fillWidth: true
                            implicitHeight: 42
                            font.pixelSize: gate.fontSize
                            primary: true
                            symbol: "arrow"
                            text: gate.signingIn ? qsTr("Signing in…") : qsTr("Sign in")
                            enabled: !gate.signingIn && gate.loginName.length > 0 && sessions.currentIndex >= 0
                            onClicked: gate.signIn()
                        }
                        GateSelect {
                            id: sessions
                            Layout.fillWidth: true
                            visible: gate.enabledOption(config.ShowSessions)
                            enabled: !gate.signingIn
                            model: sessionModel
                            textRole: "name"
                            currentIndex: sessionModel.lastIndex >= 0 && sessionModel.lastIndex < count
                                ? sessionModel.lastIndex : (count > 0 ? 0 : -1)
                            Accessible.name: qsTr("Desktop session")
                        }
                    }
                }
            }

            RowLayout {
                Layout.alignment: Qt.AlignHCenter
                visible: gate.enabledOption(config.ShowPower) && (sddm.canPowerOff || sddm.canReboot || sddm.canSuspend || sddm.canHibernate)
                opacity: gate.entrance >= 5 && !gate.accepted ? 1 : 0
                spacing: 8
                Behavior on opacity { NumberAnimation { duration: gate.motion } }
                Repeater {
                    model: [
                        { label: qsTr("Shutdown"), icon: "power", action: "poweroff", supported: sddm.canPowerOff },
                        { label: qsTr("Restart"), icon: "restart", action: "reboot", supported: sddm.canReboot },
                        { label: qsTr("Suspend"), icon: "moon", action: "suspend", supported: sddm.canSuspend },
                        { label: qsTr("Hibernate"), icon: "hibernate", action: "hibernate", supported: sddm.canHibernate }
                    ].filter(entry => entry.supported)
                    GateButton {
                        Layout.preferredWidth: Math.min(78, (stack.width - 24) / 4)
                        tile: true
                        text: modelData.label
                        symbol: modelData.icon
                        onClicked: {
                            if (modelData.action === "suspend") sddm.suspend()
                            else if (modelData.action === "hibernate") sddm.hibernate()
                            else { gate.powerAction = modelData.action; confirmation.open() }
                        }
                    }
                }
            }
        }

    }

    Loader {
        id: waylandKeyboard
        active: gate.wayland
        source: "GateWaylandKeyboard.qml"
    }

    Loader {
        id: virtualKeyboard
        active: !gate.wayland
        z: 2
        width: parent.width
        anchors.bottom: parent.bottom
        source: "GateKeyboard.qml"
        visible: gate.keyboardRequested && item !== null && item.active
    }

    Controls.Popup {
        id: confirmation
        anchors.centerIn: Controls.Overlay.overlay
        modal: true
        focus: true
        padding: 20
        onOpened: cancel.forceActiveFocus()
        background: Rectangle {
            radius: 14
            color: gate.colors.bg1
            border.color: gate.colors.border
        }
        contentItem: ColumnLayout {
            spacing: 14
            Caption {
                text: gate.powerAction === "reboot" ? qsTr("Restart this computer?") : qsTr("Shut down this computer?")
                color: gate.colors.fg
                font.pixelSize: 17
            }
            RowLayout {
                GateButton { id: cancel; text: qsTr("Cancel"); onClicked: confirmation.close() }
                GateButton {
                    primary: true
                    text: gate.powerAction === "reboot" ? qsTr("Restart") : qsTr("Shut down")
                    onClicked: {
                        confirmation.close()
                        if (gate.powerAction === "reboot")
                            sddm.reboot()
                        else
                            sddm.powerOff()
                    }
                }
            }
        }
    }

    Component.onCompleted: {
        const previousAccount = accounts.indexOfValue(userModel.lastUser)
        if (previousAccount >= 0)
            accounts.currentIndex = previousAccount
        if (reducedMotion) {
            entrance = 5
            focusLogin()
        } else {
            entrance = 1
            entryTimer.start()
        }
    }
}
