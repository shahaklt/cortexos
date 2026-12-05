import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

Dialog {
    id: review
    title: qsTr("Review")
    anchors.centerIn: parent
    width: Math.min(808, parent.width - 48)
    height: Math.min(672, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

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
        spacing: 12
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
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
        }

        // Every decision, bulk action and undo goes through decideReview, the same review API
        // MCP review_decide uses, so there is one write path.
        ReviewList {
            Layout.fillWidth: true
            Layout.fillHeight: true
            items: review.rows
            busy: review.busy && review.rows.length === 0
            error: review.error
            onDecide: (action, ids) => review.submit(action, ids)
        }

        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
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
                enabled: !review.busy && review.rows.length >= 100
                onClicked: {
                    review.offset += 100
                    review.reload()
                }
            }
        }
    }
}
