import QtQuick
import "Util.js" as U

// Projects as stars: size = recent activity, brightness = how recently touched, a slow halo on
// unfinished work (what night mode would pick up), lines between projects worked on the same days.
Item {
    id: root
    property var sky: ({stars: [], links: []})
    property real now: 0
    property int hovered: -1
    property real phase: 0
    signal picked(var star)
    implicitHeight: 320
    NumberAnimation on phase { from: 0; to: 1; duration: 3600; loops: Animation.Infinite; running: root.visible }
    onPhaseChanged: canvas.requestPaint()
    onSkyChanged: canvas.requestPaint()

    // Stable scatter from the project id, so stars keep their places between refreshes.
    function place(star, i) {
        var a = (U.hash(star.name) % 997) / 997, b = (U.hash(star.name + "#") % 991) / 991
        var ring = 0.25 + 0.7 * Math.sqrt((i + 1) / Math.max(1, sky.stars.length))
        var ang = (a * 6.2832) + i * 2.399
        return Qt.point(width / 2 + Math.cos(ang) * ring * (width / 2 - 40), height / 2 + Math.sin(ang) * ring * (height / 2 - 30) * (0.85 + 0.15 * b))
    }
    function radius(s) { return 3 + Math.min(11, Math.sqrt(s.entries) * 0.7) }

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            var st = root.sky.stars || [], pos = {}
            for (var i = 0; i < st.length; i++) pos[st[i].id] = root.place(st[i], i)
            c.lineWidth = 1
            ;(root.sky.links || []).forEach(function (l) {
                if (!pos[l.a] || !pos[l.b]) return
                c.strokeStyle = Qt.rgba(1, 1, 1, Math.min(0.35, 0.06 * l.days))
                c.beginPath(); c.moveTo(pos[l.a].x, pos[l.a].y); c.lineTo(pos[l.b].x, pos[l.b].y); c.stroke()
            })
            for (var k = 0; k < st.length; k++) {
                var s = st[k], p = pos[s.id], r = root.radius(s)
                var fresh = U.clamp(1 - (root.now - s.last) / (30 * 86400), 0.15, 1)
                if (s.unfinished > 0) {
                    var halo = r + 6 + 5 * Math.sin(root.phase * 6.283 + k)
                    c.strokeStyle = Qt.rgba(1, 0.82, 0.48, 0.5); c.beginPath(); c.arc(p.x, p.y, halo, 0, Math.PI * 2); c.stroke()
                }
                c.fillStyle = s.dim ? Qt.rgba(1, 1, 1, 0.25) : Qt.rgba(1, 1, 1, fresh)
                c.beginPath(); c.arc(p.x, p.y, r, 0, Math.PI * 2); c.fill()
                if (root.hovered === k || r > 8) { c.fillStyle = "#cfcfcf"; c.font = "10px sans-serif"; c.textAlign = "center"; c.fillText(s.name, p.x, p.y + r + 13) }
            }
        }
    }
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        function hit(m) {
            var st = root.sky.stars || []
            for (var i = 0; i < st.length; i++) { var p = root.place(st[i], i); if (Math.hypot(p.x - m.x, p.y - m.y) < root.radius(st[i]) + 8) return i }
            return -1
        }
        onPositionChanged: function (m) { root.hovered = hit(m); canvas.requestPaint() }
        onClicked: function (m) { var i = hit(m); if (i >= 0) root.picked(root.sky.stars[i]) }
    }
}
