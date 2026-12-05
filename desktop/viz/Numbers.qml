import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Numbers: counts, words, growth, source and project breakdown, sparklines. Deterministic, no
// model calls. `report` is the backend's --numbers output for the global period.
Item {
    id: root
    property var report: ({})
    property bool busy: false
    property string error: ""
    // The figure whose underrule carries the spectrum; one per screen.
    property int activeFigure: 0

    readonly property var growth: report && report.growth ? report.growth : []
    readonly property var totals: report && report.totals ? report.totals : ({ authored: 0, activity: 0, words: 0 })
    readonly property var dayLabels: growth.map(day => new Date(day.day * 1000).toLocaleDateString(Qt.locale("en_GB"), "d MMM"))

    function series(field) { return growth.map(day => day[field]) }
    // Growth: the second half of the period against the first.
    function change(field) {
        const values = series(field)
        const half = Math.floor(values.length / 2)
        if (half < 1)
            return ""
        const before = values.slice(0, half).reduce((a, b) => a + b, 0)
        const after = values.slice(values.length - half).reduce((a, b) => a + b, 0)
        if (before === 0)
            return after > 0 ? qsTr("new") : "0%"
        const percent = Math.round((after - before) / before * 100)
        return (percent > 0 ? "+" : "") + percent + "%"
    }
    function format(value) { return Number(value || 0).toLocaleString(Qt.locale("en_GB"), "f", 0) }

    ColumnLayout {
        anchors.fill: parent
        spacing: 20

        RowLayout {
            Layout.fillWidth: true
            spacing: 24
            Repeater {
                model: [
                    { label: qsTr("Authored"), value: root.totals.authored, field: "authored" },
                    { label: qsTr("Activity"), value: root.totals.activity, field: "activity" },
                    { label: qsTr("Words"), value: root.totals.words, field: "" },
                    { label: qsTr("Moments"), value: root.report && root.report.moments || 0, field: "" },
                ]
                delegate: Item {
                    id: figure
                    required property var modelData
                    required property int index
                    Layout.fillWidth: true
                    Layout.preferredHeight: 92
                    activeFocusOnTab: true
                    Keys.onReturnPressed: root.activeFigure = index
                    Accessible.role: Accessible.StaticText
                    Accessible.name: modelData.label + " " + root.format(modelData.value)
                    MouseArea { anchors.fill: parent; onClicked: root.activeFigure = figure.index }

                    MonoLabel { id: figureLabel; text: figure.modelData.label }
                    Text {
                        id: figureValue
                        anchors.top: figureLabel.bottom
                        anchors.topMargin: 4
                        text: root.busy ? "–" : root.format(figure.modelData.value)
                        color: Tokens.ink
                        font.family: Tokens.prose
                        font.pixelSize: 28
                        font.weight: Font.Bold
                        font.features: { "tnum": 1 }
                    }
                    MonoLabel {
                        anchors.left: figureValue.right
                        anchors.leftMargin: 8
                        anchors.baseline: figureValue.baseline
                        visible: figure.modelData.field.length > 0
                        text: root.change(figure.modelData.field)
                        small: true
                    }
                    SparklineViz {
                        visible: figure.modelData.field.length > 0
                        anchors.top: figureValue.bottom
                        anchors.topMargin: 6
                        width: parent.width
                        height: 22
                        hueRole: "mint"
                        values: figure.modelData.field.length ? root.series(figure.modelData.field) : []
                        tipLabels: root.dayLabels
                    }
                    // Active-figure underrule in the spectrum.
                    SpectrumBar {
                        anchors.bottom: parent.bottom
                        width: parent.width
                        height: 2
                        visible: root.activeFigure === figure.index
                    }
                    Rectangle {
                        anchors.bottom: parent.bottom
                        width: parent.width
                        height: 1
                        visible: root.activeFigure !== figure.index
                        color: Tokens.hairline
                    }
                    Rectangle {
                        visible: figure.activeFocus
                        anchors.fill: parent; anchors.margins: -3
                        color: "transparent"; border.color: Tokens.ink
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 24
            Repeater {
                model: [
                    { label: qsTr("Sources"), rows: root.report && root.report.sources || [], kind: "source" },
                    { label: qsTr("Projects"), rows: root.report && root.report.projects || [], kind: "project" },
                ]
                delegate: ColumnLayout {
                    id: breakdown
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 8
                    MonoLabel { text: breakdown.modelData.label; color: Tokens.ink }
                    VizFrame {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        canvas: bars
                        railLabel: qsTr("Open Numbers")
                        BarsViz {
                            id: bars
                            anchors.fill: parent
                            hueRole: breakdown.modelData.kind
                            busy: root.busy
                            error: root.error
                            emptyText: qsTr("Nothing recorded in this period")
                            rows: breakdown.modelData.rows.slice(0, 12).map(part => ({
                                key: breakdown.modelData.kind + ":" + (part.id !== null && part.id !== undefined ? part.id : part.label),
                                label: part.label,
                                value: part.counts.authored + part.counts.activity,
                            }))
                        }
                    }
                }
            }
        }
    }
}
