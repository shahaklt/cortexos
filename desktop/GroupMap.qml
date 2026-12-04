pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls

Item {
    id: map
    required property var groups
    required property var currentId
    property bool miniature: false
    signal groupChosen(var group)

    readonly property int count: miniature ? Math.min(groups.length, 25) : groups.length
    readonly property int columns: Math.max(1, Math.ceil(Math.sqrt(count)))
    readonly property int rows: Math.max(1, Math.ceil(count / columns))
    readonly property real cell: Math.min(width / columns, height / rows)

    Repeater {
        model: map.count
        delegate: Rectangle {
            id: cluster
            required property int index
            readonly property var group: map.groups[index]
            readonly property bool active: group.id === map.currentId
            readonly property real diameter: map.cell * Math.min(0.76, 0.3 + Math.log1p(group.ids.length) / 14)
            width: diameter
            height: diameter
            radius: width / 2
            x: (map.width - map.columns * map.cell) / 2 + (index % map.columns + 0.5) * map.cell - width / 2
            y: (map.height - map.rows * map.cell) / 2 + (Math.floor(index / map.columns) + 0.5) * map.cell - height / 2
            color: recordBackend.tableColour("folder", String(group.id), recordBackend.dataPalette)
            opacity: active || !map.miniature ? 1 : 0.55
            border.width: active ? 2 : 0
            border.color: "#ffffff"
            HoverHandler { id: hover; enabled: !map.miniature }
            TapHandler { enabled: !map.miniature; onTapped: map.groupChosen(cluster.group) }
            ToolTip.visible: hover.hovered
            ToolTip.text: group.name
        }
    }
}
