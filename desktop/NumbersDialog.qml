pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: numbers
    title: qsTr("Numbers")
    anchors.centerIn: parent
    width: Math.min(840, parent.width - 48)
    height: Math.min(650, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close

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
            font.weight: Font.DemiBold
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
                width: list.width - 10
                height: 45
                radius: 4
                color: "#202735"
                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 6
                    spacing: 1
                    Label {
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                        text: line.modelData.label
                    }
                    Label {
                        color: "#bdc9d9"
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
                text: qsTr("No entries")
            }
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Layout.fillWidth: true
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
                    Layout.preferredHeight: 73
                    color: "#202735"
                    radius: 6
                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 10
                        Label {
                            color: "#bdc9d9"
                            text: total.modelData.label
                        }
                        Label {
                            font.pixelSize: 23
                            font.weight: Font.DemiBold
                            text: Number(total.modelData.value).toLocaleString(Qt.locale(), "f", 0)
                        }
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: !!numbers.report
            Label { text: qsTr("Daily growth · Last 30 days (UTC)"); font.weight: Font.DemiBold }
            Item { Layout.fillWidth: true }
            Label { text: qsTr("Authored"); color: "#91e1ce" }
            Label { text: qsTr("Activity"); color: "#bfaef4" }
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
            spacing: 14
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
