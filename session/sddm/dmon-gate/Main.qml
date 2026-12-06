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
    readonly property bool tall: viewport.height >= 670
    readonly property real cardWidth: Math.min(width - 32, 516)
    readonly property real cardRadius: optionNumber(config.CornerRadius, 28, 12, 36)
    readonly property real cardOpacity: optionNumber(config.CardOpacity, 0.68, 0.56, 1)
    readonly property real fontSize: optionNumber(config.FontSize, 16, 12, 21)
    readonly property int motion: reducedMotion ? 0 : optionNumber(config.AnimationDuration, 250, 120, 420)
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
    readonly property color inputGlass: tinted(colors.bg0, 0.62)
    readonly property color inputEdge: tinted(colors.fg2, 0.30)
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
        source: gate.localAsset(config.Wallpaper, "wallpaper.jpg")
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
        color: gate.tinted(gate.colors.bg0, gate.optionNumber(config.BackgroundOpacity, 0.19, 0, 0.85))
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
        property string leadingSymbol: ""
        property bool tile: false
        implicitWidth: tile ? 88 : Math.max(44, contentItem.implicitWidth + 24)
        scale: down ? 0.96 : 1
        Behavior on scale { NumberAnimation { duration: gate.reducedMotion ? 0 : 120 } }
        implicitHeight: tile ? 68 : 44
        padding: 12
        font.family: gate.typeface
        font.pixelSize: gate.fontSize - 1
        font.weight: control.primary ? Font.DemiBold : Font.Medium
        hoverEnabled: true
        opacity: enabled ? 1 : 0.48
        contentItem: Item {
            implicitWidth: label.implicitWidth + (control.symbol && !control.tile ? 26 : 0)
            Column {
                anchors.verticalCenter: parent.verticalCenter
                anchors.horizontalCenter: control.leadingSymbol === "" ? parent.horizontalCenter : undefined
                x: control.leadingSymbol === "" ? 0 : 28
                spacing: 4
                GateIcon {
                    visible: control.tile
                    anchors.horizontalCenter: parent.horizontalCenter
                    name: control.symbol
                    tint: gate.colors.fg
                    width: 23
                    height: 23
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
                visible: control.leadingSymbol !== ""
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                name: control.leadingSymbol
                tint: gate.colors.fg2
            }
            GateIcon {
                visible: !control.tile && control.symbol !== "" && !(control.primary && gate.signingIn)
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                name: control.symbol
                tint: control.primary ? gate.colors.on_accent : control.leadingSymbol ? gate.colors.accent : gate.colors.fg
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
            radius: control.primary ? 16 : 12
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
        implicitHeight: 46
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
            radius: 13
            color: gate.inputGlass
            border.color: field === password && gate.message !== "" ? gate.colors.error
                : field.activeFocus ? gate.colors.accent : gate.inputEdge
            Behavior on border.color { ColorAnimation { duration: gate.reducedMotion ? 0 : 150 } }
            border.width: field.activeFocus ? 2 : 1
        }
    }

    component GateSelect: Controls.ComboBox {
        id: select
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
                readonly property url avatar: model.icon || ""
            }
            onObjectAdded: select.accountChanged()
        }
        implicitHeight: 44
        leftPadding: 13
        rightPadding: 38
        font.family: gate.typeface
        font.pixelSize: gate.fontSize - 1
        palette.text: gate.colors.fg
        palette.buttonText: gate.colors.fg
        palette.highlight: gate.colors.elevated
        indicator: Text {
            anchors.right: parent.right
            anchors.rightMargin: 14
            anchors.verticalCenter: parent.verticalCenter
            color: gate.colors.fg2
            text: "⌄"
            font.pixelSize: 18
        }
        contentItem: RowLayout {
            spacing: 12
            GateAvatar {
                visible: select.accountPicker
                Layout.preferredWidth: 38
                Layout.preferredHeight: 38
                avatar: select.selectedAccount ? select.selectedAccount.avatar : ""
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
            radius: 13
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

    RowLayout {
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.margins: gate.wide ? 32 : 16
        spacing: 14
        opacity: gate.entrance >= 2 ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: gate.motion } }
        Image {
            visible: gate.enabledOption(config.ShowLogo)
            Layout.preferredWidth: gate.wide ? 150 : 92
            Layout.preferredHeight: gate.wide ? 48 : 34
            source: "logo-horizontal.svg"
            sourceSize.width: 360
            fillMode: Image.PreserveAspectFit
        }
        Rectangle {
            visible: gate.wide && gate.enabledOption(config.ShowTagline)
            Layout.preferredWidth: 1
            Layout.preferredHeight: 24
            color: gate.colors.fg2
        }
        Caption {
            visible: gate.wide && gate.enabledOption(config.ShowTagline)
            text: qsTr("—  Own your space.  —")
            color: gate.colors.fg
            font.letterSpacing: 1.3
        }
    }

    GlassPanel {
        anchors.top: parent.top
        anchors.right: parent.right
        anchors.margins: gate.wide ? 32 : 16
        visible: gate.enabledOption(config.ShowStatus)
        width: statusRow.implicitWidth + 24
        height: 38
        radius: 19
        opacity: gate.entrance >= 2 ? 1 : 0
        Behavior on opacity { NumberAnimation { duration: gate.motion } }
        RowLayout {
            id: statusRow
            anchors.centerIn: parent
            spacing: gate.wide ? 12 : 7
            Loader { source: "GateBattery.qml"; onLoaded: { item.labelColor = Qt.binding(() => gate.colors.fg); item.typeface = Qt.binding(() => gate.typeface); item.textSize = Qt.binding(() => gate.fontSize - 2) } }
            Caption {
                visible: gate.wide
                text: Qt.formatDate(gate.now, config.DateFormat || "ddd, d MMM yyyy")
                color: gate.colors.fg
            }
            Caption {
                text: Qt.formatTime(gate.now, config.ClockFormat || "HH:mm")
                color: gate.colors.fg
            }
            GateButton {
                id: layoutButton
                visible: typeof keyboard !== "undefined" && keyboard.layouts.length > 1
                implicitHeight: 28
                padding: 4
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
    }

    Flickable {
        id: viewport
        anchors.fill: parent
        anchors.topMargin: gate.enabledOption(config.ShowStatus) || gate.enabledOption(config.ShowLogo) ? 70 : 12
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
            spacing: 18

            GlassPanel {
                id: auth
                Layout.fillWidth: true
                Layout.preferredHeight: form.implicitHeight + (gate.tall ? 60 : 34)
                opacity: gate.entrance >= 3 ? 1 : 0
                border.color: password.activeFocus ? gate.tinted(gate.colors.accent, 0.66)
                    : gate.tinted(gate.colors.fg2, 0.37)
                Behavior on opacity { NumberAnimation { duration: gate.motion } }
                transform: Translate {
                    y: gate.entrance >= 3 ? 0 : 12
                    Behavior on y { NumberAnimation { duration: gate.motion; easing.type: Easing.OutCubic } }
                }

                ColumnLayout {
                    id: form
                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.margins: gate.tall ? 36 : 22
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: gate.tall ? 13 : 9

                    Image {
                        visible: gate.enabledOption(config.ShowLogo)
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: gate.tall ? 150 : 104
                        Layout.preferredHeight: gate.tall ? 156 : 105
                        source: "logo-vertical.svg"
                        sourceSize.width: 320
                        fillMode: Image.PreserveAspectFit
                        scale: gate.accepted ? 1.06 : 1
                        Behavior on scale { NumberAnimation { duration: gate.motion } }
                    }
                    Caption {
                        visible: gate.enabledOption(config.ShowTagline)
                        Layout.alignment: Qt.AlignHCenter
                        Layout.bottomMargin: gate.tall ? 14 : 6
                        text: qsTr("—  Own your space.  —")
                        color: gate.colors.fg
                        font.letterSpacing: 1.4
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: gate.tall ? 12 : 8
                        enabled: !gate.accepted
                        opacity: gate.accepted ? 0 : 1
                        Behavior on opacity { NumberAnimation { duration: gate.motion } }

                        GateSelect {
                            id: accounts
                            Layout.fillWidth: true
                            implicitHeight: 58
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
                            Layout.preferredHeight: 54
                            GateField {
                                id: password
                                anchors.fill: parent
                                leftPadding: 42
                                rightPadding: 51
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
                                anchors.leftMargin: 14
                                anchors.verticalCenter: parent.verticalCenter
                                name: "lock"
                                tint: gate.colors.fg2
                            }
                            GateButton {
                                anchors.right: parent.right
                                anchors.rightMargin: 5
                                anchors.verticalCenter: parent.verticalCenter
                                width: 40
                                height: 40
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
                                implicitHeight: 35
                                visible: accounts.count > 0
                                checkable: true
                                checked: accounts.count === 0
                                text: checked ? qsTr("Choose account") : qsTr("Other user")
                                onClicked: checked ? username.forceActiveFocus() : password.forceActiveFocus()
                            }
                            Item { Layout.fillWidth: true }
                            GateButton {
                                implicitWidth: 44
                                implicitHeight: 35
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
                            implicitHeight: 56
                            font.pixelSize: gate.fontSize + 1
                            primary: true
                            symbol: "arrow"
                            text: gate.signingIn ? qsTr("Signing in…") : qsTr("Log In")
                            enabled: !gate.signingIn && gate.loginName.length > 0 && sessions.currentIndex >= 0
                            onClicked: gate.signIn()
                        }
                        GateSelect {
                            id: sessions
                            Layout.fillWidth: true
                            visible: !gate.wide && gate.enabledOption(config.ShowSessions)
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
                        Layout.preferredWidth: Math.min(92, (stack.width - 24) / 4)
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

        GlassPanel {
            id: sessionPanel
            visible: gate.wide && gate.enabledOption(config.ShowSessions)
            x: stack.x + stack.width + 22
            y: stack.y + Math.max(0, (auth.height - height) / 2)
            width: Math.min(286, viewport.width - x - 16)
            height: choices.implicitHeight + 32
            radius: Math.min(gate.cardRadius, 22)
            opacity: gate.entrance >= 4 && !gate.accepted ? 1 : 0
            Behavior on opacity { NumberAnimation { duration: gate.motion } }
            ColumnLayout {
                id: choices
                anchors.fill: parent
                anchors.margins: 16
                spacing: 8
                RowLayout {
                    GateIcon { name: "desktop"; tint: gate.colors.fg }
                    Caption { text: qsTr("Session"); color: gate.colors.fg; font.weight: Font.DemiBold }
                }
                ListView {
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.min(count * 44, 220)
                    clip: true
                    model: sessionModel
                    currentIndex: sessions.currentIndex
                    onCurrentIndexChanged: if (currentIndex >= 0) positionViewAtIndex(currentIndex, ListView.Contain)
                    Controls.ScrollIndicator.vertical: Controls.ScrollIndicator {}
                    delegate: GateButton {
                        width: ListView.view.width
                        height: 42
                        text: gate.sessionName(model.name)
                        leadingSymbol: "desktop"
                        symbol: sessions.currentIndex === index ? "check" : ""
                        enabled: !gate.signingIn
                        Accessible.name: text + (sessions.currentIndex === index ? qsTr(", selected") : "")
                        onClicked: sessions.currentIndex = index
                        background: Rectangle {
                            radius: 12
                            color: sessions.currentIndex === index ? gate.tinted(gate.colors.accent, 0.15)
                                : parent.hovered ? gate.tinted(gate.colors.elevated, 0.64) : "transparent"
                            border.color: sessions.currentIndex === index || parent.visualFocus
                                ? gate.colors.accent : "transparent"
                            Behavior on color { ColorAnimation { duration: gate.reducedMotion ? 0 : 120 } }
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
