import QtQuick
import QtQuick.Effects

MultiEffect {
    property Item wallpaper
    source: wallpaper
    opacity: wallpaper ? wallpaper.opacity : 0
    blurEnabled: true
    blur: 0.26
    blurMax: 16
    autoPaddingEnabled: false
}
