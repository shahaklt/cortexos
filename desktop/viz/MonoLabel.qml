import QtQuick
import Corpusbrain

// Inter 400/500, 10-11 px, uppercase, .08em tracking: every label, tick, unit and count.
Text {
    property bool small: false
    property bool strong: false
    // Size lives outside `font` so tracking can follow it without a binding loop.
    property int size: small ? Tokens.monoSmall : Tokens.monoSize
    color: Tokens.muted
    font.family: Tokens.mono
    font.pixelSize: size
    font.weight: strong ? Font.Medium : Font.Normal
    font.capitalization: Font.AllUppercase
    font.letterSpacing: 0.08 * size
    font.features: { "tnum": 1 }
    elide: Text.ElideRight
}
