import QtQuick

// Ambient: how scattered the last three hours were, as weather. Calm sun for deep work, clouds as
// switching rises, a storm when you bounced between apps constantly.
Item {
    id: root
    property var weather: ({kind: "quiet"})
    property real phase: 0
    implicitWidth: 120; implicitHeight: 64
    NumberAnimation on phase { from: 0; to: 1; duration: 5000; loops: Animation.Infinite; running: root.visible }
    onPhaseChanged: c.requestPaint()
    Canvas {
        id: c
        anchors { left: parent.left; top: parent.top; bottom: parent.bottom }
        width: 64
        onPaint: {
            var g = getContext("2d"); g.reset()
            var kind = root.weather.kind, t = root.phase * 6.2832
            if (kind === "clear") {
                g.strokeStyle = "#ffd07a"; g.fillStyle = "#ffd07a"; g.lineWidth = 1.5
                g.beginPath(); g.arc(32, 32, 9, 0, 6.2832); g.fill()
                for (var i = 0; i < 8; i++) { var a = t / 4 + i * 0.7854; g.beginPath(); g.moveTo(32 + 14 * Math.cos(a), 32 + 14 * Math.sin(a)); g.lineTo(32 + 20 * Math.cos(a), 32 + 20 * Math.sin(a)); g.stroke() }
            } else if (kind === "quiet") {
                g.strokeStyle = "#555"; g.lineWidth = 1.5; g.beginPath(); g.arc(34, 32, 11, 0.6, 5.7); g.stroke()
            } else {
                var storm = kind === "storm"
                g.fillStyle = storm ? "#4a4a5a" : "#7a7a7a"
                g.beginPath(); g.arc(24, 30, 10, 0, 6.2832); g.arc(36, 26, 12, 0, 6.2832); g.arc(46, 32, 9, 0, 6.2832); g.fill()
                if (storm) {
                    g.strokeStyle = "#ffd07a"; g.lineWidth = 2
                    var o = Math.floor(root.phase * 3) % 2 === 0 ? 0 : 4
                    g.beginPath(); g.moveTo(36 + o, 38); g.lineTo(32 + o, 48); g.lineTo(38 + o, 48); g.lineTo(34 + o, 58); g.stroke()
                }
            }
        }
    }
    Column {
        anchors { left: parent.left; leftMargin: 66; verticalCenter: parent.verticalCenter }
        Text { text: ({quiet: qsTr("Quiet"), clear: qsTr("Clear"), cloudy: qsTr("Cloudy"), storm: qsTr("Storm")})[root.weather.kind] || ""; color: "#fff"; font.pixelSize: 13 }
        Text { text: root.weather.moments >= 3 ? qsTr("%1 app switches/h").arg(Number(root.weather.switches_per_hour).toFixed(1)) : qsTr("not enough data"); color: "#8c8c8c"; font.pixelSize: 10 }
    }
}
