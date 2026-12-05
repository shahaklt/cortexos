pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: history
    title: qsTr("Searches")
    modal: true
    anchors.centerIn: parent
    width: Math.min(688, parent.width - 48)
    height: Math.min(632, parent.height - 48)
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property int page: 0
    property double before: 0
    property var report: null
    property string error: ""
    property bool loading: false

    function load() {
        loading = true
        error = ""
        recordBackend.loadBrowserSearches(before, page)
    }

    function openEntry(id) {
        recordBackend.patchCanvasView({entry_id: id})
        close()
    }

    onOpened: {
        page = 0
        before = Math.floor(Date.now() / 1000) + 1
        report = null
        load()
    }

    Connections {
        target: recordBackend
        function onBrowserSearchesReady(data) {
            history.report = data
            list.positionViewAtBeginning()
            history.loading = false
        }
        function onBrowserSearchesFailed(reason) {
            history.error = reason
            history.loading = false
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        Label {
            visible: text.length > 0
            textFormat: Text.PlainText
            text: history.error || (!history.loading && list.count === 0 ? qsTr("No recorded searches") : "")
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: history.report?.searches || []
            clip: true
            ScrollBar.vertical: ScrollBar {}
            delegate: ColumnLayout {
                id: item
                required property var modelData
                width: Math.max(0, list.width - 14)
                ItemDelegate {
                    id: search
                    Layout.fillWidth: true
                    text: item.modelData.query
                    onClicked: history.openEntry(item.modelData.id)
                    contentItem: Label {
                        text: search.text
                        textFormat: Text.PlainText
                        wrapMode: Text.WrapAnywhere
                    }
                }
                Label {
                    Layout.leftMargin: 12
                    text: Qt.formatDateTime(new Date(item.modelData.at * 1000), Locale.ShortFormat)
                    font.family: "Ubuntu Mono"
                    font.pixelSize: 12
                    color: "#8c8c8c"
                }
                Label {
                    Layout.leftMargin: 12
                    visible: item.modelData.clicked.length === 0
                    text: qsTr("No linked clicks recorded")
                    font.pixelSize: 12
                    color: "#8c8c8c"
                }
                Repeater {
                    model: item.modelData.clicked
                    delegate: ItemDelegate {
                        id: click
                        required property var modelData
                        Layout.leftMargin: 16
                        Layout.fillWidth: true
                        text: modelData.label
                        onClicked: history.openEntry(modelData.id)
                        contentItem: Label { text: click.text; color: "#ffffff"; font.pixelSize: 13; textFormat: Text.PlainText; elide: Text.ElideRight }
                    }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: "#383838" }
            }
        }
        RowLayout {
            Button {
                text: qsTr("Previous")
                enabled: !history.loading && history.page > 0
                onClicked: { history.page--; history.load() }
            }
            Button {
                text: qsTr("Next")
                enabled: !history.loading && !!history.report?.has_more
                onClicked: { history.page++; history.load() }
            }
        }
    }
}
