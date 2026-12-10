import QtQuick
import "Util.js" as U

// One lane per agent across the last day. Bars run from the call's start to its end, colored by
// model; red when it failed, hatched when it was answered from the cache.
Item {
    id: root
    property var lanes: []
    property real now: 0
    // The window fits the data: from a little before the first call to a little after the last,
    // never wider than a day, so a ten-minute run is not a sliver on a 24-hour axis.
    readonly property real first: { var f = now; for (var i = 0; i < lanes.length; i++) f = Math.min(f, lanes[i].start); return f }
    readonly property real last: { var l = first; for (var i = 0; i < lanes.length; i++) l = Math.max(l, lanes[i].end); return l }
    readonly property real winStart: Math.max(now - 24 * 3600, first - 300)
    readonly property real winEnd: Math.max(last + 300, winStart + 1800)
    readonly property real span: winEnd - winStart
    property int hovered: -1
    implicitHeight: 280

    property var agents: {
        var seen = {}, out = []
        for (var i = 0; i < lanes.length; i++) {
            var key = "run" + lanes[i].run + " · " + lanes[i].agent
            if (!seen[key]) { seen[key] = true; out.push(key) }
        }
        return out
    }
    onLanesChanged: canvas.requestPaint()
    onSpanChanged: canvas.requestPaint()
    onHoveredChanged: canvas.requestPaint()
    onWidthChanged: canvas.requestPaint()

    function xOf(t) { return 150 + (width - 170) * (t - winStart) / span }
    function laneOf(c) { return agents.indexOf("run" + c.run + " · " + c.agent) }
    property real laneH: Math.max(14, Math.min(26, (height - 40) / Math.max(1, agents.length)))

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            c.font = "10px sans-serif"
            var step = root.span > 6 * 3600 ? 3600 * 3 : root.span > 2 * 3600 ? 1800 : root.span > 3600 ? 900 : 300
            for (var t = Math.ceil(root.winStart / step) * step; t <= root.winEnd; t += step) {
                var x = root.xOf(t)
                c.strokeStyle = "#1b1b1b"; c.beginPath(); c.moveTo(x, 18); c.lineTo(x, height); c.stroke()
                c.fillStyle = "#6a6a6a"; c.textAlign = "center"
                var d = new Date(t * 1000)
                c.fillText(("0" + d.getHours()).slice(-2) + ":" + ("0" + d.getMinutes()).slice(-2), x, 12)
            }
            c.textAlign = "right"
            for (var i = 0; i < root.agents.length; i++) {
                c.fillStyle = "#8c8c8c"
                c.fillText(root.agents[i], 144, 36 + i * root.laneH + 4)
            }
            for (var k = 0; k < root.lanes.length; k++) {
                var l = root.lanes[k], y = 28 + root.laneOf(l) * root.laneH
                var x0 = root.xOf(l.start), x1 = Math.max(x0 + 3, root.xOf(l.end))
                var col = Qt.color(U.modelColor(l.model))
                c.fillStyle = l.status === "ok" ? Qt.rgba(col.r, col.g, col.b, l.cached ? 0.45 : 0.9) : "#f08080"
                c.fillRect(x0, y, x1 - x0, root.laneH - 6)
                if (root.hovered === k) { c.strokeStyle = "#fff"; c.strokeRect(x0, y, x1 - x0, root.laneH - 6) }
            }
        }
    }
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        onPositionChanged: function (m) {
            var found = -1
            for (var k = 0; k < root.lanes.length; k++) {
                var l = root.lanes[k], y = 28 + root.laneOf(l) * root.laneH
                if (m.x >= root.xOf(l.start) - 2 && m.x <= Math.max(root.xOf(l.start) + 3, root.xOf(l.end)) + 2 && m.y >= y && m.y <= y + root.laneH - 6) found = k
            }
            root.hovered = found
        }
        onExited: root.hovered = -1
    }
    Rectangle {
        visible: root.hovered >= 0
        color: "#111"; border.color: "#383838"; radius: 4
        x: Math.min(root.width - width - 4, Math.max(4, hoverArea.mouseX + 12)); y: Math.max(4, hoverArea.mouseY - 56)
        width: tip.implicitWidth + 16; height: tip.implicitHeight + 12
        Text {
            id: tip; x: 8; y: 6; color: "#fff"; font.pixelSize: 11
            property var l: root.hovered >= 0 ? root.lanes[root.hovered] : null
            text: l ? l.model + " · L" + l.level + " · " + U.compact(l.tokens) + " tokens\n" + String(l.task).substring(0, 70) + (l.cached ? "\n(answered from cache)" : "") : ""
        }
    }
    HoverHandler { id: hoverArea; property real mouseX: point.position.x; property real mouseY: point.position.y }
}
