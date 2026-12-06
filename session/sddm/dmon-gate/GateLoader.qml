import QtQuick

Item {
    id: loader
    property color tint
    property bool running: false
    property int step: 0
    width: 20
    height: 20
    Timer {
        interval: 300
        repeat: true
        running: loader.running
        onTriggered: loader.step = (loader.step + 1) % 4
    }
    Grid {
        anchors.centerIn: parent
        columns: 2
        spacing: 3
        Repeater {
            model: 4
            Rectangle {
                width: 7
                height: 7
                radius: 2
                color: loader.tint
                opacity: !loader.running || [0, 1, 3, 2][index] === loader.step ? 1 : 0.25
                Behavior on opacity { enabled: loader.running; NumberAnimation { duration: 130 } }
            }
        }
    }
}
