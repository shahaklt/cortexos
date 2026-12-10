import QtQuick
import "Util.js" as U

// A run as a graph: subtasks as nodes (colored by model, sized by tokens), arrows for
// dependencies, a dotted link where two agents shared a file. `cursor` (0..1) scrubs through the
// run: nodes that had not started by then are dim, the ones running at that moment pulse.
Item {
    id: root
    property var graph: null
    property real cursor: 1
    property int selected: -1
    signal picked(var node)
    implicitHeight: 300

    property var nodes: []
    property real t0: 0
    property real t1: 1

    function layout() {
        var calls = graph && graph.calls ? graph.calls : []
        var deps = graph && graph.deps ? graph.deps : ({})
        var byId = {}
        for (var i = 0; i < calls.length; i++) byId[calls[i].id] = calls[i]
        // Depth = longest dependency chain, so columns read left to right.
        var depth = {}
        function d(id, seen) {
            if (depth[id] !== undefined) return depth[id]
            if (seen[id]) return 0
            seen[id] = true
            var best = 0, list = deps[id] || []
            for (var j = 0; j < list.length; j++) best = Math.max(best, 1 + d(list[j], seen))
            depth[id] = best
            return best
        }
        var cols = {}, maxDepth = 0
        for (var k = 0; k < calls.length; k++) {
            var n = calls[k]
            var dd = d(n.id, {})
            n.depth = dd
            cols[dd] = (cols[dd] || 0) + 1
            n.row = cols[dd] - 1
            maxDepth = Math.max(maxDepth, dd)
        }
        t0 = calls.length ? calls[0].at - calls[0].ms / 1000 : 0
        t1 = calls.length ? calls[calls.length - 1].at : 1
        for (var m = 0; m < calls.length; m++) {
            calls[m].cols = maxDepth + 1
            calls[m].rows = cols[calls[m].depth]
        }
        nodes = calls
        canvas.requestPaint()
    }
    onGraphChanged: layout()
    onCursorChanged: canvas.requestPaint()
    onSelectedChanged: canvas.requestPaint()

    function pos(n) {
        var w = width - 100, h = height - 90
        return Qt.point(50 + (n.cols > 1 ? w * n.depth / (n.cols - 1) : w / 2), 36 + (n.rows > 1 ? h * n.row / (n.rows - 1) : h / 2))
    }

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            var ns = root.nodes, deps = root.graph && root.graph.deps ? root.graph.deps : ({}), files = root.graph && root.graph.files ? root.graph.files : ({})
            var pt = {}
            for (var i = 0; i < ns.length; i++) pt[ns[i].id] = root.pos(ns[i])
            var now = root.t0 + (root.t1 - root.t0) * root.cursor
            // Dependencies.
            c.lineWidth = 1
            for (var id in deps) {
                var to = pt[id]
                for (var j = 0; j < deps[id].length; j++) {
                    var from = pt[deps[id][j]]
                    if (!from || !to) continue
                    c.strokeStyle = "#4a4a4a"
                    c.beginPath(); c.moveTo(from.x, from.y); c.lineTo(to.x, to.y); c.stroke()
                    var a = Math.atan2(to.y - from.y, to.x - from.x)
                    c.beginPath(); c.moveTo(to.x - 16 * Math.cos(a) - 4 * Math.sin(a), to.y - 16 * Math.sin(a) + 4 * Math.cos(a))
                    c.lineTo(to.x - 12 * Math.cos(a), to.y - 12 * Math.sin(a)); c.lineTo(to.x - 16 * Math.cos(a) + 4 * Math.sin(a), to.y - 16 * Math.sin(a) - 4 * Math.cos(a)); c.stroke()
                }
            }
            // Shared files: dotted.
            var ids = Object.keys(files)
            c.setLineDash([2, 4])
            for (var a1 = 0; a1 < ids.length; a1++) for (var b1 = a1 + 1; b1 < ids.length; b1++) {
                var shared = (files[ids[a1]] || []).filter(function (f) { return (files[ids[b1]] || []).indexOf(f) >= 0 })
                if (shared.length && pt[ids[a1]] && pt[ids[b1]]) {
                    c.strokeStyle = "#ffd07a"
                    c.beginPath(); c.moveTo(pt[ids[a1]].x, pt[ids[a1]].y); c.lineTo(pt[ids[b1]].x, pt[ids[b1]].y); c.stroke()
                }
            }
            c.setLineDash([])
            // Nodes.
            for (var k = 0; k < ns.length; k++) {
                var n = ns[k], p = pt[n.id]
                var started = n.at - n.ms / 1000 <= now, running = started && n.at > now
                var r = 9 + Math.min(14, Math.sqrt((n.tokens || 0) / 40))
                var col = Qt.color(U.modelColor(n.model))
                c.globalAlpha = started ? 1 : 0.22
                c.fillStyle = n.status === "ok" ? Qt.rgba(col.r, col.g, col.b, 0.9) : "#f08080"
                c.beginPath(); c.arc(p.x, p.y, r, 0, Math.PI * 2); c.fill()
                if (running) { c.strokeStyle = "#ffffff"; c.lineWidth = 2; c.beginPath(); c.arc(p.x, p.y, r + 5, 0, Math.PI * 2); c.stroke() }
                if (root.selected === k) { c.strokeStyle = "#ffffff"; c.lineWidth = 1; c.beginPath(); c.arc(p.x, p.y, r + 3, 0, Math.PI * 2); c.stroke() }
                c.globalAlpha = started ? 1 : 0.35
                c.fillStyle = "#cfcfcf"; c.font = "10px sans-serif"; c.textAlign = "center"
                c.fillText(n.id, p.x, p.y + r + 13)
            }
            c.globalAlpha = 1
        }
    }
    MouseArea {
        anchors.fill: parent
        onClicked: function (m) {
            for (var i = 0; i < root.nodes.length; i++) {
                var p = root.pos(root.nodes[i])
                if (Math.hypot(p.x - m.x, p.y - m.y) < 24) { root.selected = i; root.picked(root.nodes[i]); return }
            }
            root.selected = -1
        }
    }
}
