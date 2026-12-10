pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import CortexOS

// The left column: wordmark, ask-or-search, a short text menu, a living miniature of the
// record and the legend of its spaces.
Rectangle {
    id: bar
    objectName: "sidebar"
    property string active: "brain"
    property var entries: []
    property var groups: []
    property int currentGroup: -1
    property string protection: ""
    property string palette: ""
    signal activated(string key)
    signal mapRequested()
    color: "#000000"

    // Folders by size, for the legend: name, entries, and a palette dot.
    readonly property var legend: {
        const counts = {}
        const names = {}
        for (let i = 0; i < entries.length; ++i) {
            const e = entries[i]
            const id = e.folder_id || 0
            counts[id] = (counts[id] || 0) + 1
            if (id && e.folder_name)
                names[id] = e.folder_name
        }
        const rows = Object.keys(counts).map(id => ({id: Number(id), name: Number(id) ? (names[id] || qsTr("Folder %1").arg(id)) : qsTr("Not in a folder"),
                                                    count: counts[id]}))
        rows.sort((a, b) => b.count - a.count)
        return rows
    }
    property bool moreOpen: false
    property bool legendOpen: false

    Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Tokens.faint }

    component NavLink: AbstractButton {
        id: link
        property string key: ""
        property int indent: 0
        implicitHeight: 19
        hoverEnabled: true
        focusPolicy: Qt.StrongFocus
        Accessible.name: text
        onClicked: bar.activated(key)
        background: Rectangle {
            color: link.visualFocus ? Tokens.faint : "transparent"
            // The active page carries a short spectrum tick, like the reference.
            Rectangle {
                visible: bar.active === link.key
                x: -8
                y: 4
                width: 2
                height: parent.height - 8
                color: Tokens.spectrum[0]
            }
        }
        contentItem: Label {
            leftPadding: link.indent
            text: link.text
            font.pixelSize: 12
            font.weight: bar.active === link.key ? Font.DemiBold : Font.Normal
            color: link.hovered || bar.active === link.key ? "#ffffff" : Qt.rgba(1, 1, 1, 0.82)
        }
    }
    component Caps: Label {
        font.pixelSize: 9
        font.letterSpacing: 0.9
        font.capitalization: Font.AllUppercase
        color: Tokens.muted
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.leftMargin: 16
        anchors.rightMargin: 12
        anchors.topMargin: 14
        anchors.bottomMargin: 12
        spacing: 0

        Label {
            textFormat: Text.StyledText
            text: "<b>cortex</b>OS"
            font.pixelSize: 18
            color: "#ffffff"
            Accessible.name: qsTr("cortexOS")
        }

        // Ask or search, with the spectrum underneath.
        AbstractButton {
            id: ask
            Layout.fillWidth: true
            Layout.topMargin: 10
            implicitHeight: 24
            hoverEnabled: true
            Accessible.name: qsTr("Ask or search")
            onClicked: bar.activated("search")
            background: Rectangle { color: ask.hovered || ask.visualFocus ? Tokens.faint : "transparent"; radius: 2 }
            contentItem: RowLayout {
                spacing: 6
                Label { text: "⌕"; font.pixelSize: 12; color: Tokens.muted; Layout.leftMargin: 2 }
                Label { text: qsTr("Ask or search"); font.pixelSize: 11; color: Qt.rgba(1, 1, 1, 0.7); Layout.fillWidth: true }
                Label { text: "Ctrl K"; font.pixelSize: 9; color: Tokens.muted; Layout.rightMargin: 2 }
            }
        }
        SpectrumBar { Layout.fillWidth: true; implicitHeight: 1 }

        ColumnLayout {
            Layout.topMargin: 14
            spacing: 1
            NavLink { key: "brain"; text: qsTr("Brain") }
            NavLink { key: "notes"; text: qsTr("Notes") }
            NavLink { key: "files"; text: qsTr("Living files") }
            RowLayout {
                spacing: 12
                NavLink { key: "add"; text: qsTr("Write") }
                NavLink { key: "today"; text: qsTr("Today") }
            }
            NavLink { key: "capture"; text: qsTr("+  Add"); Layout.topMargin: 8 }
            NavLink { key: "review"; text: qsTr("Review") }
            NavLink {
                key: "__more"
                text: bar.moreOpen ? qsTr("More  ⌃") : qsTr("More  ⌄")
                Accessible.name: qsTr("More pages")
                onClicked: bar.moreOpen = !bar.moreOpen
            }
            ColumnLayout {
                visible: bar.moreOpen
                spacing: 1
                Caps { text: qsTr("Look ahead"); Layout.topMargin: 4 }
                NavLink { key: "numbers"; text: qsTr("Numbers"); indent: 8 }
                NavLink { key: "studio"; text: qsTr("Cortex Studio"); indent: 8 }
                NavLink { key: "cortex"; text: qsTr("Cortex CLI"); indent: 8 }
                NavLink { key: "navigator"; text: qsTr("Navigator"); indent: 8 }
                Caps { text: qsTr("Organise"); Layout.topMargin: 4 }
                NavLink { key: "lab"; text: qsTr("Lab"); indent: 8 }
                NavLink { key: "table"; text: qsTr("Table"); indent: 8 }
                Caps { text: qsTr("Learn and connect"); Layout.topMargin: 4 }
                NavLink { key: "learn"; text: qsTr("Learn"); indent: 8 }
                NavLink { key: "you"; text: qsTr("You"); indent: 8 }
                Caps { text: qsTr("Record"); Layout.topMargin: 4 }
                NavLink { key: "more"; text: qsTr("Everything else…"); indent: 8 }
            }
        }

        Item { Layout.fillHeight: true; Layout.minimumHeight: 12 }

        // A living miniature of the record: its groups as a small turning network.
        AbstractButton {
            id: miniature
            Layout.preferredWidth: 110
            Layout.preferredHeight: 96
            visible: bar.legend.length > 0 && bar.height > 560
            hoverEnabled: true
            Accessible.name: qsTr("Open group map")
            onClicked: bar.mapRequested()
            background: Item {}
            property real turn: 0
            NumberAnimation on turn {
                from: 0; to: Math.PI * 2; duration: 40000
                loops: Animation.Infinite
                running: miniature.visible && !VizState.reducedMotion
            }
            onTurnChanged: net.requestPaint()
            contentItem: Canvas {
                id: net
                readonly property var nodes: {
                    // Up to 40 nodes on a sphere, one per folder plus filler, sized by count.
                    const out = []
                    const n = Math.max(18, Math.min(40, bar.legend.length * 3))
                    for (let i = 0; i < n; ++i) {
                        const y = 1 - (i + 0.5) / n * 2
                        const r = Math.sqrt(1 - y * y)
                        const t = i * 2.399963
                        const row = bar.legend[i % Math.max(1, bar.legend.length)] || {id: 0, count: 1}
                        out.push({x: r * Math.cos(t), y: y, z: r * Math.sin(t), id: row.id, big: i < bar.legend.length})
                    }
                    return out
                }
                onNodesChanged: requestPaint()
                onPaint: {
                    const ctx = getContext("2d")
                    ctx.reset()
                    const w = width, h = height, cx = w / 2, cy = h / 2, rad = Math.min(w, h) * 0.42
                    const c = Math.cos(miniature.turn), s = Math.sin(miniature.turn)
                    const projected = nodes.map(n => {
                        const x = n.x * c - n.z * s, z = n.x * s + n.z * c
                        return {x: cx + x * rad, y: cy - n.y * rad * 0.92, z: z, id: n.id, big: n.big}
                    })
                    ctx.lineWidth = 0.6
                    for (let i = 0; i < projected.length; ++i) {
                        for (let j = i + 1; j < projected.length; ++j) {
                            const a = projected[i], b = projected[j]
                            const d = Math.hypot(a.x - b.x, a.y - b.y)
                            if (d > rad * 0.62) continue
                            ctx.strokeStyle = Qt.rgba(1, 1, 1, 0.08 + 0.1 * (1 - d / (rad * 0.62)) * (a.z + 1) / 2)
                            ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.stroke()
                        }
                    }
                    Palettes.revision
                    for (const p of projected) {
                        const depth = (p.z + 1) / 2
                        const colour = p.big ? Palettes.colour("folder", String(p.id), bar.palette) : Qt.rgba(1, 1, 1, 1)
                        ctx.fillStyle = Qt.rgba(colour.r, colour.g, colour.b, 0.35 + 0.65 * depth)
                        ctx.beginPath(); ctx.arc(p.x, p.y, (p.big ? 2.2 : 1.2) * (0.7 + 0.5 * depth), 0, Math.PI * 2); ctx.fill()
                    }
                }
            }
        }

        Item { Layout.fillHeight: true; Layout.minimumHeight: 8 }

        RowLayout {
            Caps { text: qsTr("Folders"); Layout.fillWidth: true }
            Caps { text: qsTr("Notes") }
        }
        Repeater {
            model: bar.legend.slice(0, bar.legendOpen ? 24 : 7)
            RowLayout {
                id: row
                required property var modelData
                Layout.fillWidth: true
                spacing: 6
                Rectangle {
                    implicitWidth: 5
                    implicitHeight: 5
                    radius: 2.5
                    color: { Palettes.revision; return Palettes.colour("folder", String(row.modelData.id), bar.palette) }
                }
                Label {
                    Layout.fillWidth: true
                    text: row.modelData.name
                    font.pixelSize: 10
                    color: Qt.rgba(1, 1, 1, 0.8)
                    elide: Text.ElideRight
                }
                Label { text: Number(row.modelData.count).toLocaleString(Qt.locale(), "f", 0); font.pixelSize: 10; color: Tokens.muted }
            }
        }
        AbstractButton {
            visible: bar.legend.length > 7
            implicitHeight: 16
            Accessible.name: bar.legendOpen ? qsTr("Fewer folders") : qsTr("More folders")
            onClicked: bar.legendOpen = !bar.legendOpen
            contentItem: Label { text: bar.legendOpen ? qsTr("Fewer") : qsTr("%1 more").arg(bar.legend.length - 7); font.pixelSize: 10; color: Tokens.muted }
            background: Item {}
        }

        AbstractButton {
            Layout.topMargin: 10
            Layout.fillWidth: true
            implicitHeight: 16
            Accessible.name: qsTr("Record protection")
            Layout.rightMargin: 44
            onClicked: bar.activated("protection")
            contentItem: Label {
                text: bar.protection
                font.pixelSize: 10
                color: Tokens.muted
                elide: Text.ElideRight
            }
            background: Item {}
        }
    }
}
