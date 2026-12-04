pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: waves
    title: qsTr("Waves")
    anchors.centerIn: parent
    width: Math.min(880, parent.width - 48)
    height: Math.min(680, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    property var report: null
    property string error: ""
    readonly property var series: report?.series || []
    onOpened: recordBackend.loadWaves(range.currentValue)

    Connections {
        target: recordBackend
        function onWavesReady(data) { waves.report = data; waves.error = "" }
        function onWavesFailed(reason) { waves.error = reason }
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            spacing: 8
            Label { text: qsTr("Range") }
            ComboBox {
                id: range
                textRole: "name"
                valueRole: "days"
                model: [{name: qsTr("30 days"), days: 30}, {name: qsTr("90 days"), days: 90},
                        {name: qsTr("365 days"), days: 365}]
                onActivated: recordBackend.loadWaves(currentValue)
            }
            Label { text: qsTr("Scale") }
            Slider { id: scale; from: 0.5; to: 2; value: 1 }
            Label { text: qsTr("Smoothing") }
            SpinBox { id: smoothing; from: 0; to: 14; Accessible.name: qsTr("Smoothing days on either side") }
        }

        Label {
            visible: waves.error.length > 0 || waves.series.length === 0
            text: waves.error || (waves.report ? qsTr("No tagged entries in this range") : qsTr("Loading…"))
            textFormat: Text.PlainText
        }

        ListView {
            id: list
            Layout.fillHeight: true
            Layout.fillWidth: true
            clip: true
            model: waves.series
            ScrollBar.vertical: ScrollBar {}
            delegate: RowLayout {
                id: row
                required property var modelData
                width: list.width - 14
                height: 44
                Label {
                    Layout.preferredWidth: 120
                    text: row.modelData.name
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                }
                Canvas {
                    id: line
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    readonly property real amplitude: scale.value
                    readonly property int radius: smoothing.value
                    onAmplitudeChanged: requestPaint()
                    onRadiusChanged: requestPaint()
                    onWidthChanged: requestPaint()
                    Connections {
                        target: recordBackend
                        function onDataPaletteChanged() { line.requestPaint() }
                    }
                    Connections {
                        target: row
                        function onModelDataChanged() { line.requestPaint() }
                    }
                    onPaint: {
                        const ctx = getContext("2d")
                        const values = row.modelData.counts
                        const peak = values.reduce((max, count) => Math.max(max, count), 1)
                        ctx.reset()
                        ctx.strokeStyle = String(recordBackend.tableColour("tag", String(row.modelData.id)))
                        ctx.lineWidth = 1.6
                        ctx.beginPath()
                        for (let day = 0; day < values.length; day++) {
                            const low = Math.max(0, day - radius)
                            const high = Math.min(values.length - 1, day + radius)
                            let sum = 0
                            for (let i = low; i <= high; i++)
                                sum += values[i]
                            const x = day * (width - 1) / (values.length - 1)
                            const y = height - 6 - Math.min(height - 12, (height - 12) * amplitude
                                * sum / ((high - low + 1) * peak))
                            if (day === 0)
                                ctx.moveTo(x, y)
                            else
                                ctx.lineTo(x, y)
                        }
                        ctx.stroke()
                    }
                }
            }
        }
        RowLayout {
            Layout.fillWidth: true
            visible: waves.report !== null
            Label { text: waves.report ? new Date(waves.report.start_day * 86400000).toISOString().slice(0, 10) : "" }
            Item { Layout.fillWidth: true }
            Label { text: qsTr("UTC") }
            Item { Layout.fillWidth: true }
            Label { text: waves.report ? new Date(waves.report.end_day * 86400000).toISOString().slice(0, 10) : "" }
        }
    }
}
