import QtQuick
import "Util.js" as U

// A stylised brain with six work regions. Heat is how much of your recent record falls in a
// region; pulses are agents working there right now (or replayed, in dream mode). Not the 3D
// atlas: it is a map of what kind of work is happening, readable at a glance.
Item {
    id: root
    property var heat: ({})
    property var pulses: []          // [{region, label}]
    property string highlight: ""    // a region to ring (memory search / contradiction)
    property real phase: 0
    implicitHeight: 260
    implicitWidth: 380

    NumberAnimation on phase { from: 0; to: 1; duration: 2400; loops: Animation.Infinite; running: root.visible }
    onPhaseChanged: canvas.requestPaint()
    onHeatChanged: canvas.requestPaint()
    onPulsesChanged: canvas.requestPaint()
    onHighlightChanged: canvas.requestPaint()

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            var w = width, h = height
            // Silhouette: two lobes, a cerebellum bump and a stem.
            c.strokeStyle = "#383838"
            c.lineWidth = 1.5
            c.fillStyle = "#070707"
            c.beginPath()
            c.moveTo(w * 0.10, h * 0.50)
            c.bezierCurveTo(w * 0.06, h * 0.16, w * 0.38, h * 0.02, w * 0.56, h * 0.08)
            c.bezierCurveTo(w * 0.80, h * 0.04, w * 0.96, h * 0.30, w * 0.90, h * 0.54)
            c.bezierCurveTo(w * 0.88, h * 0.70, w * 0.74, h * 0.78, w * 0.62, h * 0.80)
            c.bezierCurveTo(w * 0.52, h * 0.92, w * 0.36, h * 0.82, w * 0.30, h * 0.74)
            c.bezierCurveTo(w * 0.16, h * 0.70, w * 0.11, h * 0.62, w * 0.10, h * 0.50)
            c.closePath()
            c.fill()
            c.stroke()
            c.beginPath(); c.moveTo(w * 0.52, h * 0.80); c.lineTo(w * 0.50, h * 0.98); c.stroke()
            var max = 1
            for (var k in root.heat) max = Math.max(max, root.heat[k])
            for (var name in U.regions) {
                var r = U.regions[name], x = r.x * w, y = r.y * h
                var heat = (root.heat[name] || 0) / max
                var col = U.regionColors[name]
                var g = c.createRadialGradient(x, y, 0, x, y, 20 + 46 * heat)
                g.addColorStop(0, Qt.rgba(Qt.color(col).r, Qt.color(col).g, Qt.color(col).b, 0.10 + 0.5 * heat))
                g.addColorStop(1, "rgba(0,0,0,0)")
                c.fillStyle = g
                c.beginPath(); c.arc(x, y, 20 + 46 * heat, 0, Math.PI * 2); c.fill()
                c.fillStyle = "#8c8c8c"
                c.font = "10px sans-serif"
                c.textAlign = "center"
                c.fillText(r.label.toUpperCase(), x, y + 32 + 20 * heat)
                if (root.highlight === name) {
                    c.strokeStyle = "#ffffff"; c.lineWidth = 1
                    c.beginPath(); c.arc(x, y, 30 + 8 * Math.sin(root.phase * 6.283), 0, Math.PI * 2); c.stroke()
                    c.strokeStyle = "#383838"; c.lineWidth = 1.5
                }
            }
            // Agent pulses: a ring expanding from the region, one per agent, offset so they do not sync.
            for (var i = 0; i < root.pulses.length; i++) {
                var p = root.pulses[i], rr = U.regions[p.region] || U.regions.coding
                var t = (root.phase + i * 0.23) % 1
                var px = rr.x * w + (i % 3 - 1) * 9, py = rr.y * h + (Math.floor(i / 3) % 3 - 1) * 9
                c.strokeStyle = Qt.rgba(1, 1, 1, 0.8 * (1 - t))
                c.lineWidth = 1.2
                c.beginPath(); c.arc(px, py, 4 + 22 * t, 0, Math.PI * 2); c.stroke()
                c.fillStyle = "#ffffff"
                c.beginPath(); c.arc(px, py, 2.6, 0, Math.PI * 2); c.fill()
            }
        }
    }
}
