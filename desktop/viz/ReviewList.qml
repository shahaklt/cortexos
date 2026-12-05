import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Review: the list with bulk actions and undo. Decisions go out through `decide`; the owner sends
// them to the review API (the same path MCP review_decide uses) and feeds the refreshed items back.
ColumnLayout {
    id: root
    property alias items: list.items
    property alias canvas: list
    property bool busy: false
    property string error: ""
    signal decide(string action, var ids)
    spacing: 10

    RowLayout {
        Layout.fillWidth: true
        spacing: 16
        MonoLabel { text: qsTr("%1 pending").arg(list.pendingCount); color: Tokens.ink; Layout.fillWidth: true }
        Repeater {
            model: [
                { label: qsTr("Accept selected"), action: "accept" },
                { label: qsTr("Reject selected"), action: "reject" },
            ]
            delegate: MonoLabel {
                required property var modelData
                text: modelData.label
                // Reading VizState.selection keeps the binding live as rows are selected.
                enabled: VizState.selection.length >= 0 && VizState.selectedIds("review").length > 0
                opacity: enabled ? 1 : 0.4
                color: Tokens.ink
                activeFocusOnTab: true
                Accessible.role: Accessible.Button
                Keys.onReturnPressed: list.decideSelected(modelData.action)
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: list.decideSelected(parent.modelData.action) }
                Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
            }
        }
        MonoLabel {
            text: qsTr("Undo")
            enabled: list.canUndo
            opacity: enabled ? 1 : 0.4
            color: Tokens.ink
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Keys.onReturnPressed: list.undo()
            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: list.undo() }
            Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
        }
    }
    Rectangle { Layout.fillWidth: true; height: 1; color: Tokens.hairline }

    VizFrame {
        Layout.fillWidth: true
        Layout.fillHeight: true
        canvas: list
        railLabel: qsTr("Open Review")
        ReviewListViz {
            id: list
            anchors.fill: parent
            busy: root.busy
            error: root.error
            onDecide: (action, ids) => root.decide(action, ids)
        }
    }

    Shortcut {
        sequences: [StandardKey.Undo]
        enabled: list.canUndo
        onActivated: list.undo()
    }
}
