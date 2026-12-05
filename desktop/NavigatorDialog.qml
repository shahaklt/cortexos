pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

Dialog {
    id: navigator
    title: qsTr("Navigator")
    anchors.centerIn: parent
    width: Math.min(608, parent.width - 48)
    height: Math.min(544, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    required property var groups
    required property var currentId
    signal groupChosen(var group)

    function jump(group) {
        groupChosen(group)
        close()
    }

    // Cluster minimap with group jump, plus the orphans tray of unfiled entries.
    contentItem: Navigator {
        clusters: navigator.groups.filter(group => group.id !== 0)
                                  .map(group => ({ id: group.id, name: group.name, count: group.ids.length }))
        orphans: (navigator.groups.find(group => group.id === 0)?.ids || []).map(id => ({ id: id }))
        onJump: (id, name) => {
            const group = navigator.groups.find(candidate => candidate.id === id)
            if (group)
                navigator.jump(group)
        }
        onOrphanChosen: (id) => {
            VizState.select("entry:" + id, false)
            navigator.jump(navigator.groups.find(group => group.id === 0))
        }
    }
}
