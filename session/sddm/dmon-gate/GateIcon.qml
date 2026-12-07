import QtQuick
import QtQuick.Shapes

Item {
    id: icon
    property string name
    property color tint: "white"
    width: 20
    height: 20
    implicitWidth: 20
    implicitHeight: 20

    readonly property var paths: ({
        "chevron": "M6 9 L12 15 L18 9",
        "clock": "M21 12 A9 9 0 1 0 3 12 A9 9 0 1 0 21 12 M12 7 V12 L15 14",
        "lock": "M6 11 H18 V21 H6 Z M8 11 V8 A4 4 0 0 1 16 8 V11 M12 15 V17",
        "eye": "M2 12 C6 6 9 5 12 5 C15 5 18 6 22 12 C18 18 15 19 12 19 C9 19 6 18 2 12 Z M15 12 A3 3 0 1 0 9 12 A3 3 0 1 0 15 12",
        "eye-off": "M3 3 L21 21 M2 12 Q4 9 6 7 M9 5 Q15 3 22 12 Q20 15 18 17 M2 12 Q7 19 14 19",
        "arrow": "M4 12 H20 M14 6 L20 12 L14 18",
        "keyboard": "M2 5 H22 V19 H2 Z M5 9 H6 M9 9 H10 M14 9 H15 M18 9 H19 M5 13 H6 M9 13 H10 M14 13 H15 M18 13 H19 M8 16 H16",
        "desktop": "M2 3 H22 V17 H2 Z M12 17 V21 M7 21 H17",
        "check": "M4 12 L9 17 L20 6",
        "power": "M12 2 V12 M7 5 A9 9 0 1 0 17 5",
        "restart": "M20 9 A8 8 0 1 0 20 15 M20 3 V9 H14",
        "moon": "M20 16 A9 9 0 0 1 8 4 A9 9 0 1 0 20 16 Z",
        "hibernate": "M3 5 H21 V15 H3 Z M7 20 H17 M12 15 V20",
        "user": "M16 8 A4 4 0 1 0 8 8 A4 4 0 1 0 16 8 M4 21 V19 Q4 14 12 14 Q20 14 20 19 V21",
        "battery": "M2 6 H20 V18 H2 Z M22 10 V14 M5 9 H16 V15 H5 Z",
        "charging": "M13 2 L5 14 H11 L10 22 L19 10 H13 Z",
        "bluetooth": "M7 6 L17 16 L12 21 V3 L17 8 L7 18",
        "network": "M2 8 Q12 -1 22 8 M5 12 Q12 6 19 12 M8 16 Q12 12 16 16 M12 20 H12.01"
    })

    Shape {
        width: 24
        height: 24
        anchors.centerIn: parent
        scale: icon.width / 24
        ShapePath {
            strokeWidth: 1.7
            strokeColor: icon.tint
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            PathSvg { path: icon.paths[icon.name] || "" }
        }
    }
}
