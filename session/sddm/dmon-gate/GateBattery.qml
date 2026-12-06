import QtQuick
import QtQuick.Layouts
import org.kde.plasma.private.battery as Power

RowLayout {
    property color labelColor: "white"
    property string typeface: "sans-serif"
    property int textSize: 13
    Power.BatteryControlModel { id: battery }
    visible: battery.hasInternalBatteries && battery.hasCumulative && battery.percent >= 0
    spacing: 4
    GateIcon { name: battery.state === Power.BatteryControlModel.Charging ? "charging" : "battery" }
    Text {
        text: qsTr("%1%").arg(battery.percent)
        color: labelColor
        font.family: typeface
        font.pixelSize: textSize
        Accessible.name: battery.pluggedIn ? qsTr("Battery %1%, plugged in").arg(battery.percent)
            : qsTr("Battery %1%").arg(battery.percent)
    }
}
