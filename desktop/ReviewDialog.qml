import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: review
    title: qsTr("Review")
    anchors.centerIn: parent
    width: Math.min(810, parent.width - 48)
    height: Math.min(670, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close

    property var rows: []
    property var selectedIds: []
    property int offset: 0
    property bool busy: false
    property string error: ""

    function reload() {
        busy = true
        error = ""
        selectedIds = []
        recordBackend.loadReview(Number(runFilter.text || "0"), decided.checked, offset)
    }

    function submit(action, ids) {
        busy = true
        error = ""
        recordBackend.decideReview(action, ids)
    }

    onOpened: {
        offset = 0
        reload()
    }

    Connections {
        target: recordBackend
        function onReviewReady(items) {
            review.rows = items
            review.busy = false
        }
        function onReviewChanged() {
            recordBackend.loadBrainPoints()
            if (review.visible) {
                review.offset = 0
                review.reload()
            }
        }
        function onReviewFailed(reason) {
            review.error = reason
            review.busy = false
        }
    }

    contentItem: ColumnLayout {
        RowLayout {
            Layout.fillWidth: true
            TextField {
                id: runFilter
                placeholderText: qsTr("Run ID")
                Accessible.name: qsTr("Filter by run ID")
                validator: IntValidator { bottom: 1 }
                enabled: !review.busy
                onAccepted: {
                    review.offset = 0
                    review.reload()
                }
            }
            Button {
                text: qsTr("Apply filter")
                enabled: !review.busy && (runFilter.text.length === 0 || runFilter.acceptableInput)
                onClicked: {
                    review.offset = 0
                    review.reload()
                }
            }
            CheckBox {
                id: decided
                text: qsTr("Show decisions")
                enabled: !review.busy
                onToggled: {
                    review.offset = 0
                    review.reload()
                }
            }
            Item { Layout.fillWidth: true }
            Button {
                text: qsTr("Accept selected")
                visible: !decided.checked
                enabled: !review.busy && review.selectedIds.length > 0
                onClicked: review.submit("accept", review.selectedIds)
            }
            Button {
                text: qsTr("Reject selected")
                visible: !decided.checked
                enabled: !review.busy && review.selectedIds.length > 0
                onClicked: review.submit("reject", review.selectedIds)
            }
        }

        Label {
            Layout.fillWidth: true
            visible: text.length > 0
            text: review.error
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }

        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 8
            model: review.rows
            ScrollBar.vertical: ScrollBar {}
            Label {
                anchors.centerIn: parent
                visible: list.count === 0 && !review.busy
                text: decided.checked ? qsTr("No decisions found") : qsTr("Nothing to review")
            }
            delegate: Pane {
                required property var modelData
                width: ListView.view.width - 16
                RowLayout {
                    width: parent.width
                    CheckBox {
                        visible: !decided.checked
                        enabled: !review.busy
                        Accessible.name: qsTr("Select review item %1").arg(modelData.id)
                        checked: review.selectedIds.includes(modelData.id)
                        onToggled: review.selectedIds = checked
                            ? review.selectedIds.concat(modelData.id)
                            : review.selectedIds.filter(id => id !== modelData.id)
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        Label {
                            Layout.fillWidth: true
                            elide: Text.ElideRight
                            textFormat: Text.PlainText
                            text: qsTr("%1 · Entry %2 · Run %3 · %4")
                                .arg(modelData.kind).arg(modelData.entry_id)
                                .arg(modelData.run_id).arg(modelData.model)
                        }
                        Label {
                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            wrapMode: Text.WrapAnywhere
                            text: modelData.value
                        }
                        Label {
                            Layout.fillWidth: true
                            visible: modelData.evidence.length > 0
                            textFormat: Text.PlainText
                            wrapMode: Text.WrapAnywhere
                            text: qsTr("Source excerpt: %1").arg(modelData.evidence)
                        }
                    }
                    Button {
                        visible: decided.checked
                        enabled: !review.busy
                        text: modelData.accepted ? qsTr("Undo accept") : qsTr("Undo reject")
                        onClicked: review.submit("undo", [modelData.id])
                    }
                }
            }
        }

        RowLayout {
            Button {
                text: qsTr("Previous")
                enabled: !review.busy && review.offset > 0
                onClicked: {
                    review.offset -= 100
                    review.reload()
                }
            }
            Button {
                text: qsTr("Next")
                enabled: !review.busy && review.rows.length === 100
                onClicked: {
                    review.offset += 100
                    review.reload()
                }
            }
            BusyIndicator { running: review.busy; visible: running }
        }
    }
}
