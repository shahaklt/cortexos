import QtQuick
import QtQuick.Controls
import "Util.js" as U

// What finished runs want a person to look at, one card at a time. Approve dismisses it; Revert
// (only offered for edits to protected files) restores those files with git.
Item {
    id: root
    property var approvals: []
    property real now: 0
    signal decide(string action, int id)
    implicitHeight: 190

    readonly property var card: approvals.length ? approvals[0] : null
    readonly property var kindColors: ({protected_files: "#ffd07a", tests_failing: "#f08080", review: "#9db8ff", disagreement: "#c7a6ff", branch_dropped: "#f08080", merge_ready: "#8be0b0"})

    Text { visible: !root.card; anchors.centerIn: parent; color: "#6a6a6a"; text: qsTr("Nothing waiting for you.") }

    // The cards behind, so it reads as a deck.
    Repeater {
        model: Math.min(2, Math.max(0, root.approvals.length - 1))
        delegate: Rectangle {
            required property int index
            anchors { fill: front; leftMargin: 6 * (index + 1); rightMargin: -6 * (index + 1); topMargin: 6 * (index + 1); bottomMargin: -6 * (index + 1) }
            color: "#0a0a0a"; border.color: "#2a2a2a"; radius: 6; z: -index - 1
        }
    }
    Rectangle {
        id: front
        visible: root.card !== null
        anchors { fill: parent; rightMargin: 12; bottomMargin: 12 }
        color: "#0d0d0d"; border.color: root.card ? (root.kindColors[root.card.kind] || "#383838") : "#383838"; radius: 6
        Behavior on x { NumberAnimation { duration: 140 } }
        Column {
            anchors { fill: parent; margins: 14 }
            spacing: 6
            Text { text: root.card ? root.card.kind.replace("_", " ").toUpperCase() + "  ·  run " + root.card.run + "  ·  " + U.ago(root.now, root.card.at) : ""; color: "#8c8c8c"; font.pixelSize: 10 }
            Text { width: parent.width; text: root.card ? root.card.title : ""; color: "#fff"; font.pixelSize: 14; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight }
            Text { width: parent.width; height: 56; text: root.card ? root.card.detail : ""; color: "#a8a8a8"; font.pixelSize: 11; wrapMode: Text.Wrap; maximumLineCount: 4; elide: Text.ElideRight }
            Row {
                spacing: 8
                Button { text: root.card && root.card.kind === "merge_ready" ? qsTr("Merge into checkout") : qsTr("Approve"); onClicked: root.decide("approve", root.card.id) }
                Button {
                    visible: root.card && (root.card.kind === "protected_files" || root.card.kind === "merge_ready")
                    text: root.card && root.card.kind === "merge_ready" ? qsTr("Discard changes") : qsTr("Revert files"); onClicked: root.decide("revert", root.card.id)
                }
                Text { anchors.verticalCenter: parent.verticalCenter; color: "#6a6a6a"; font.pixelSize: 10; text: root.approvals.length > 1 ? qsTr("%1 more behind this").arg(root.approvals.length - 1) : "" }
            }
        }
    }
}
