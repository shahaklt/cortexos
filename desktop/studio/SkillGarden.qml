import QtQuick
import "Util.js" as U

// Skills as plants. Height grows with how many versions it has had and how often agents used it;
// auto-written skills are a different shape (sprouts) until they are used. Wilts when unused.
Item {
    id: root
    property var skills: []
    property real now: 0
    property int hovered: -1
    implicitHeight: 260
    onSkillsChanged: canvas.requestPaint()
    onWidthChanged: canvas.requestPaint()

    function slot(i) { return 40 + i * Math.min(90, (width - 80) / Math.max(1, skills.length)) }
    function stem(s) { return 36 + Math.min(height - 120, (s.uses * 9 + s.versions * 14) * height / 260) }

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            var ground = height - 36
            c.strokeStyle = "#383838"; c.beginPath(); c.moveTo(10, ground); c.lineTo(width - 10, ground); c.stroke()
            if (!root.skills.length) { c.fillStyle = "#6a6a6a"; c.font = "12px sans-serif"; c.fillText("No skills yet. They appear when agents sync or learn one.", 20, height / 2); return }
            for (var i = 0; i < root.skills.length; i++) {
                var s = root.skills[i], x = root.slot(i), h = root.stem(s)
                var idle = s.last_used ? (root.now - s.last_used) / 86400 : s.age_days
                var wilt = U.clamp(idle / 60, 0, 1)
                var col = s.auto && s.uses === 0 ? "#ffd07a" : "#8be0b0"
                c.strokeStyle = col; c.lineWidth = 2
                c.beginPath(); c.moveTo(x, ground); c.quadraticCurveTo(x + 12 * wilt, ground - h / 2, x + 18 * wilt, ground - h); c.stroke()
                var leaves = Math.min(7, 1 + s.versions + Math.floor(s.uses / 3))
                for (var l = 0; l < leaves; l++) {
                    var ly = ground - h * (0.25 + 0.75 * l / Math.max(1, leaves)), side = l % 2 ? 1 : -1
                    c.fillStyle = Qt.rgba(Qt.color(col).r, Qt.color(col).g, Qt.color(col).b, 0.85 - 0.5 * wilt)
                    c.beginPath(); c.ellipse(x + side * 14 - 7 + 9 * wilt, ly - 4, 14, 8); c.fill()
                }
                if (root.hovered === i) { c.strokeStyle = "#fff"; c.lineWidth = 1; c.strokeRect(x - 22, ground - h - 12, 60, h + 14) }
                c.fillStyle = "#8c8c8c"; c.font = "9px sans-serif"; c.textAlign = "center"
                c.fillText(s.name.length > 13 ? s.name.substring(0, 12) + "…" : s.name, x + 8, ground + 14)
            }
        }
    }
    MouseArea {
        anchors.fill: parent; hoverEnabled: true
        onPositionChanged: function (m) {
            var f = -1
            for (var i = 0; i < root.skills.length; i++) if (Math.abs(m.x - root.slot(i) - 8) < 30) f = i
            root.hovered = f; canvas.requestPaint()
        }
    }
    Rectangle {
        visible: root.hovered >= 0
        anchors { left: parent.left; top: parent.top; margins: 8 }
        color: "#111"; border.color: "#383838"; radius: 4
        width: info.implicitWidth + 16; height: info.implicitHeight + 12
        Text {
            id: info; x: 8; y: 6; color: "#fff"; font.pixelSize: 11
            property var s: root.hovered >= 0 ? root.skills[root.hovered] : null
            text: s ? s.name + (s.auto ? "  (written automatically)" : "") + "\n" + s.versions + " version(s) · used " + s.uses + " time(s)\n" + String(s.description).substring(0, 90) : ""
        }
    }
}
