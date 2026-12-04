pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: today
    title: qsTr("Today")
    modal: true
    anchors.centerIn: parent
    width: Math.min(648, parent.width - 48)
    height: Math.min(544, parent.height - 48)
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    signal ribbonRequested()
    property var entries: []
    property bool loading: false
    property string error: ""
    onOpened: {
        entries = []
        error = ""
        loading = true
        recordBackend.loadDaySummary(0)
    }
    Connections {
        target: recordBackend
        function onDaySummaryReady(result) { today.entries = result.items; today.loading = false }
        function onDaySummaryFailed(reason) { today.error = reason; today.loading = false }
    }
    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Button {
                text: qsTr("Open day ribbon")
                onClicked: { today.close(); today.ribbonRequested() }
            }
            BusyIndicator { running: today.loading; visible: running }
        }
        Label {
            visible: text.length > 0
            textFormat: Text.PlainText
            text: today.error || (!today.loading && list.count === 0 ? qsTr("No digests, failures, or promotions today") : "")
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: today.entries
            clip: true
            ScrollBar.vertical: ScrollBar {}
            delegate: ItemDelegate {
                id: row
                required property var modelData
                width: list.width - 12
                text: modelData.kind === "digest" ? qsTr("Digest · %1").arg(modelData.label)
                    : modelData.kind === "failure" ? qsTr("Exit %1 · %2").arg(modelData.exit_code).arg(modelData.label)
                    : modelData.kind === "moment" ? qsTr("Pinned moment · %1").arg(modelData.label)
                    : qsTr("Promoted · %1").arg(modelData.label)
                contentItem: Label { text: row.text; textFormat: Text.PlainText; elide: Text.ElideRight }
                onClicked: {
                    recordBackend.patchCanvasView({entry_id: modelData.id})
                    today.close()
                }
            }
        }
    }
}
