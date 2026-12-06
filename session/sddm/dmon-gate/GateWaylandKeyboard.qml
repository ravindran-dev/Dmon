import QtQuick
import org.kde.plasma.workspace.keyboardlayout as Keyboards

Item {
    readonly property bool available: Keyboards.KWinVirtualKeyboard.available
    function toggle() {
        if (Keyboards.KWinVirtualKeyboard.visible)
            Keyboards.KWinVirtualKeyboard.active = false
        else
            Keyboards.KWinVirtualKeyboard.forceActivate()
    }
}
