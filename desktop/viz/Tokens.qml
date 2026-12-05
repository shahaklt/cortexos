pragma Singleton
import QtQuick

// Design language for chrome. Chrome is monochrome; colour is data only and comes from
// Palettes. Themes recolour chrome, palettes recolour data, and the two never cross.
QtObject {
    readonly property color ground: "#000000"
    readonly property color ink: "#ffffff"
    readonly property color hairline: Qt.rgba(1, 1, 1, 0.22)
    readonly property color faint: Qt.rgba(1, 1, 1, 0.10)
    readonly property color muted: Qt.rgba(1, 1, 1, 0.55)

    readonly property string prose: "Alte Haas Grotesk, Ubuntu, Segoe UI"
    readonly property string mono: "Inter, Ubuntu, Segoe UI"
    readonly property int monoSize: 11
    readonly property int monoSmall: 10
    readonly property real tracking: 0.08 * monoSize

    readonly property int radiusCard: 11
    readonly property int radiusChip: 19

    // Spectrum: wordmark bar, active-figure underrules, job progress fills, one headline per screen.
    readonly property var spectrum: ["#e9494f", "#f2905f", "#f4b434", "#f7f13b", "#88ddb8", "#59cf6d",
                                     "#31c4ba", "#5199ec", "#475ad1", "#aa74e7", "#f17eb8", "#e25ae2"]

    function spectrumGradient(orientation) {
        const stops = spectrum.map((value, index) =>
            "GradientStop { position: " + (index / (spectrum.length - 1)) + "; color: '" + value + "' }")
        return Qt.createQmlObject("import QtQuick; Gradient { orientation: "
            + (orientation === Gradient.Vertical ? "Gradient.Vertical" : "Gradient.Horizontal")
            + "; " + stops.join("; ") + " }", this)
    }
}
