import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Navigator: the cluster minimap with its viewport, group jump, and the orphans tray listing
// unattributed items (no folder and no project) so they are never lost off-screen.
RowLayout {
    id: root
    clip: true
    property alias clusters: minimap.clusters
    property alias viewport: minimap.viewport
    property alias canvas: minimap
    property var orphans: []
    property bool busy: false
    property string error: ""
    signal jump(var id, string name)
    signal orphanChosen(var id)
    spacing: 24

    VizFrame {
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumWidth: 200
        Layout.minimumHeight: 160
        canvas: minimap
        railLabel: qsTr("Open Navigator")
        NavigatorViz {
            id: minimap
            anchors.fill: parent
            busy: root.busy
            error: root.error
            onGroupJump: (id, name) => root.jump(id, name)
        }
    }

    ColumnLayout {
        Layout.preferredWidth: 240
        Layout.maximumWidth: 240
        Layout.fillHeight: true
        spacing: 6
        RowLayout {
            MonoLabel { text: qsTr("Orphans"); color: Tokens.ink; Layout.fillWidth: true }
            MonoLabel { text: String(root.orphans.length) }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: Tokens.hairline }
        MonoLabel {
            visible: root.orphans.length === 0
            text: qsTr("Every item has a home")
        }
        ListView {
            id: orphanList
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 4
            model: root.orphans
            delegate: Text {
                required property var modelData
                width: orphanList.width
                text: modelData.title || qsTr("Entry %1").arg(modelData.id)
                color: area.containsMouse || activeFocus ? Tokens.ink : Tokens.muted
                font.family: Tokens.prose
                font.pixelSize: 13
                elide: Text.ElideRight
                activeFocusOnTab: true
                Keys.onReturnPressed: root.orphanChosen(modelData.id)
                MouseArea { id: area; anchors.fill: parent; hoverEnabled: true; cursorShape: Qt.PointingHandCursor; onClicked: root.orphanChosen(parent.modelData.id) }
                Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
            }
        }
    }
}
