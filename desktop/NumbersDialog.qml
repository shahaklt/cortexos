pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: numbers
    title: qsTr("Numbers")
    anchors.centerIn: parent
    width: Math.min(840, parent.width - 48)
    height: Math.min(648, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    property var report: null
    property bool loading: false
    property string error: ""
    readonly property var growth: report ? report.growth : []
    readonly property int activityPeak: growth.reduce((max, day) => Math.max(max, day.activity), 1)
    readonly property int authoredPeak: growth.reduce((max, day) => Math.max(max, day.authored), 1)

    function load() {
        loading = true
        error = ""
        recordBackend.loadNumbers()
    }

    onOpened: load()

    Connections {
        target: recordBackend
        function onNumbersReady(data) {
            numbers.report = data
            numbers.loading = false
        }
        function onNumbersFailed(reason) {
            numbers.error = reason
            numbers.loading = false
        }
    }

    component Breakdown: ColumnLayout {
        id: breakdown
        required property string title
        required property var records
        Label {
            font.pixelSize: 13
            font.weight: Font.Medium
            color: "#a3a3a3"
            text: breakdown.title
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: breakdown.records
            clip: true
            spacing: 4
            ScrollBar.vertical: ScrollBar {}
            delegate: Rectangle {
                id: line
                required property var modelData
                width: list.width - 12
                height: 48
                radius: 6
                color: "#000000"
                border.width: 1
                border.color: "#262626"
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 8
                    spacing: 2
                    Label {
                        Layout.fillWidth: true
                        color: "#ffffff"
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        text: line.modelData.label
                    }
                    Label {
                        color: "#a3a3a3"
                        font.family: "Ubuntu Mono"
                        font.pixelSize: 12
                        text: qsTr("%1 authored · %2 activity · %3 words")
                            .arg(line.modelData.counts.authored)
                            .arg(line.modelData.counts.activity)
                            .arg(line.modelData.counts.words)
                    }
                }
            }
            Label {
                anchors.centerIn: parent
                visible: !list.count
                color: "#737373"
                text: qsTr("No entries")
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Layout.fillWidth: true
            spacing: 12
            visible: !!numbers.report
            Repeater {
                model: numbers.report ? [
                    { label: qsTr("Authored entries"), value: numbers.report.totals.authored },
                    { label: qsTr("Activity entries"), value: numbers.report.totals.activity },
                    { label: qsTr("Authored words"), value: numbers.report.totals.words },
                    { label: qsTr("Ambient moments"), value: numbers.report.moments }
                ] : []
                delegate: Rectangle {
                    id: total
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.preferredHeight: 76
                    color: "#000000"
                    border.width: 1
                    border.color: "#262626"
                    radius: 8
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 12
                        spacing: 4
                        Label {
                            color: "#a3a3a3"
                            font.pixelSize: 12
                            text: total.modelData.label
                        }
                        Label {
                            color: "#ffffff"
                            font.family: "Ubuntu Mono"
                            font.pixelSize: 24
                            font.weight: Font.Medium
                            text: Number(total.modelData.value).toLocaleString(Qt.locale(), "f", 0)
                        }
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: !!numbers.report
            Label { text: qsTr("Daily growth · Last 30 days (UTC)"); font.pixelSize: 13; font.weight: Font.Medium; color: "#ffffff" }
            Item { Layout.fillWidth: true }
            Label { text: qsTr("Authored"); color: "#91e1ce"; font.pixelSize: 12 }
            Label { text: qsTr("Activity"); color: "#bfaef4"; font.pixelSize: 12 }
        }
        Canvas {
            id: chart
            Layout.fillWidth: true
            Layout.preferredHeight: 84
            visible: !!numbers.report
            Accessible.name: qsTr("Daily authored and activity entry counts, each scaled to its own peak")
            onWidthChanged: requestPaint()
            onHeightChanged: requestPaint()
            Connections {
                target: numbers
                function onReportChanged() { chart.requestPaint() }
            }
            onPaint: {
                const context = getContext("2d")
                context.reset()
                context.fillStyle = "#1a202d"
                context.fillRect(0, 0, width, height)
                if (!numbers.growth.length)
                    return
                const inset = 8
                const baseline = height - inset
                function line(field, peak, color) {
                    context.strokeStyle = color
                    context.lineWidth = 1.8
                    context.beginPath()
                    for (let i = 0; i < numbers.growth.length; i++) {
                        const x = inset + i * (width - 2 * inset) / (numbers.growth.length - 1)
                        const y = baseline - numbers.growth[i][field] * (height - 2 * inset) / peak
                        if (i === 0)
                            context.moveTo(x, y)
                        else
                            context.lineTo(x, y)
                    }
                    context.stroke()
                }
                line("activity", numbers.activityPeak, "#bfaef4")
                line("authored", numbers.authoredPeak, "#91e1ce")
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: !!numbers.report
            spacing: 16
            Breakdown {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                title: qsTr("By source")
                records: numbers.report ? numbers.report.sources : []
            }
            Breakdown {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                title: qsTr("By project")
                records: numbers.report ? numbers.report.projects : []
            }
        }

        Item { Layout.fillHeight: true; visible: !numbers.report }
        RowLayout {
            Layout.fillWidth: true
            Label {
                Layout.fillWidth: true
                text: numbers.error
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
            }
            BusyIndicator { running: numbers.loading; visible: running }
            Button { text: qsTr("Refresh"); enabled: !numbers.loading; onClicked: numbers.load() }
        }
    }
}
