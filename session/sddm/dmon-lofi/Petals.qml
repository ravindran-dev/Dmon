import QtQuick

Item {
    id: motion
    property bool running: true
    property real scaleFactor: 1
    property color accent: "#F2A7A0"

    Repeater {
        model: motion.running ? 26 : 0
        Item {
            id: petal
            readonly property real size: (16 + Math.random() * 26) * motion.scaleFactor
            readonly property real startX: Math.random() * motion.width * 1.3
            readonly property int duration: 9000 + Math.random() * 11000
            property real progress: 0
            x: startX - progress * motion.width * 0.3
            y: -60 + progress * (motion.height + 120)
            opacity: 0.35 + Math.random() * 0.45
            rotation: -30 + progress * (240 + startX % 200)

            Rectangle {
                width: petal.size
                height: petal.size * 0.42
                radius: height / 2
                topLeftRadius: 0
                bottomRightRadius: 0
                color: index % 3 === 0 ? motion.accent : "#E5575F"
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
}
