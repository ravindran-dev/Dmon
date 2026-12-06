import QtQuick

Rectangle {
    id: frame
    property url avatar
    property url fallback
    width: 38
    height: width
    radius: 9
    color: "#24302E"
    Image {
        id: picture
        anchors.fill: parent
        anchors.margins: 2
        source: frame.avatar
        sourceSize.width: 76
        sourceSize.height: 76
        fillMode: Image.PreserveAspectCrop
        visible: status === Image.Ready
    }
    Image {
        anchors.fill: parent
        anchors.margins: 3
        id: fallbackImage
        source: frame.fallback
        fillMode: Image.PreserveAspectCrop
        visible: !picture.visible && status === Image.Ready
    }
    GateIcon {
        anchors.centerIn: parent
        visible: !picture.visible && !fallbackImage.visible
        name: "user"
    }
}
