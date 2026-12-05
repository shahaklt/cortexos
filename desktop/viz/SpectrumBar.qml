import QtQuick
import Corpusbrain

// The spectrum, red to magenta. Only for the wordmark bar, active-figure underrules and job
// progress fills; `fill` clips it for progress.
Item {
    id: bar
    property real fill: 1
    implicitHeight: 2
    clip: true
    Rectangle {
        width: bar.width
        height: bar.height
        // Clip from the right so the colours stay put while progress grows.
        x: 0
        gradient: Gradient {
            orientation: Gradient.Horizontal
            GradientStop { position: 0 / 11; color: Tokens.spectrum[0] }
            GradientStop { position: 1 / 11; color: Tokens.spectrum[1] }
            GradientStop { position: 2 / 11; color: Tokens.spectrum[2] }
            GradientStop { position: 3 / 11; color: Tokens.spectrum[3] }
            GradientStop { position: 4 / 11; color: Tokens.spectrum[4] }
            GradientStop { position: 5 / 11; color: Tokens.spectrum[5] }
            GradientStop { position: 6 / 11; color: Tokens.spectrum[6] }
            GradientStop { position: 7 / 11; color: Tokens.spectrum[7] }
            GradientStop { position: 8 / 11; color: Tokens.spectrum[8] }
            GradientStop { position: 9 / 11; color: Tokens.spectrum[9] }
            GradientStop { position: 10 / 11; color: Tokens.spectrum[10] }
            GradientStop { position: 11 / 11; color: Tokens.spectrum[11] }
        }
    }
    // Progress fills mask the unfilled share instead of squeezing the gradient.
    Rectangle {
        x: bar.width * Math.max(0, Math.min(1, bar.fill))
        width: bar.width - x
        height: bar.height
        color: Tokens.ground
        Rectangle { anchors.fill: parent; color: Tokens.faint }
    }
}
