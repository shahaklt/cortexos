pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ListView {
    id: tree
    required property var folders
    required property var entries
    required property var filter
    signal folderChosen(string label, var ids)
    signal entryChosen(var id)
    property var expanded: new Set()

    function toggle(id) {
        const next = new Set(expanded)
        if (next.has(id))
            next.delete(id)
        else
            next.add(id)
        expanded = next
    }

    clip: true
    spacing: 4
    ScrollBar.vertical: ScrollBar {}
    model: {
        const groups = new Map()
        groups.set(0, [])
        for (const folder of folders)
            groups.set(folder.id, [])
        for (const entry of entries) {
            const group = groups.get(entry.folder_id) || groups.get(0)
            group.push(entry)
        }
        const children = new Map()
        for (const folder of folders) {
            const parent = groups.has(folder.parent_id) ? folder.parent_id : 0
            if (!children.has(parent))
                children.set(parent, [])
            children.get(parent).push(folder)
        }

        const rows = []
        function addRow(id, name, depth) {
            const notes = groups.get(id)
            rows.push({id: id, name: name, depth: depth, entries: notes})
            if (tree.expanded.has(id)) {
                for (const note of notes)
                    rows.push({id: note.id, name: note.title || qsTr("Entry %1").arg(note.id),
                               depth: depth + 1, note: true})
            }
        }
        addRow(0, qsTr("Inbox"), 0)
        const visited = new Set()
        function add(folder, depth) {
            if (visited.has(folder.id))
                return
            visited.add(folder.id)
            addRow(folder.id, folder.name, depth)
            for (const child of children.get(folder.id) || [])
                add(child, depth + 1)
        }
        for (const root of children.get(0) || [])
            add(root, 0)
        for (const folder of folders)
            add(folder, 0)
        return rows
    }

    delegate: ItemDelegate {
        id: branch
        required property var modelData
        width: Math.max(0, tree.width - 12)
        implicitHeight: 36
        highlighted: !modelData.note && tree.filter?.query === modelData.name
        text: modelData.note ? modelData.name
            : qsTr("%1, %2 entries").arg(modelData.name).arg(modelData.entries.length)
        Accessible.name: text
        onClicked: {
            if (modelData.note) {
                tree.entryChosen(modelData.id)
            } else {
                tree.toggle(modelData.id)
                tree.folderChosen(modelData.name, modelData.entries.map(entry => entry.id))
            }
        }
        background: Rectangle {
            radius: 6
            color: branch.highlighted ? "#1a1a1a" :
                branch.hovered || branch.visualFocus ? "#141414" : "#0a0a0a"
            border.width: 1
            border.color: branch.highlighted || branch.visualFocus ? "#ffffff" : "#262626"
        }
        contentItem: RowLayout {
            spacing: 8
            Item { Layout.preferredWidth: Math.min(branch.modelData.depth, 12) * 16 }
            Rectangle {
                Layout.preferredWidth: 6
                Layout.preferredHeight: 6
                radius: 3
                color: branch.modelData.note ? "#737373"
                    : recordBackend.tableColour("folder", String(branch.modelData.id), recordBackend.dataPalette)
            }
            Label {
                Layout.fillWidth: true
                text: branch.modelData.name
                color: "#ffffff"
                font.pixelSize: 13
                textFormat: Text.PlainText
                elide: Text.ElideRight
            }
            Label {
                visible: !branch.modelData.note
                text: branch.modelData.entries?.length ?? ""
                font.family: "Ubuntu Mono"
                font.pixelSize: 12
                color: "#a3a3a3"
            }
        }
    }
}
