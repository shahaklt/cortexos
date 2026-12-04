pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: navigator
    title: qsTr("Navigator")
    anchors.centerIn: parent
    width: Math.min(608, parent.width - 48)
    height: Math.min(544, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    required property var groups
    required property var currentId
    signal groupChosen(var group)

    function jump(group) {
        groupChosen(group)
        close()
    }

    contentItem: ColumnLayout {
        spacing: 12
        GroupMap {
            Layout.fillWidth: true
            Layout.preferredHeight: 168
            groups: navigator.groups
            currentId: navigator.currentId
            onGroupChosen: group => navigator.jump(group)
        }
        Label {
            text: qsTr("%1 unfiled entries").arg(navigator.groups.find(group => group.id === 0)?.ids.length || 0)
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: navigator.groups
            ScrollBar.vertical: ScrollBar {}
            delegate: ItemDelegate {
                id: item
                required property var modelData
                width: Math.max(0, list.width - 14)
                highlighted: modelData.id === navigator.currentId
                text: qsTr("%1 · %2 entries").arg(modelData.name).arg(modelData.ids.length)
                contentItem: Label { text: item.text; textFormat: Text.PlainText; elide: Text.ElideRight }
                onClicked: navigator.jump(modelData)
            }
        }
    }
}
