import QtQuick
import "Util.js" as U

// One light for sync health. Ring fill is the larger of storage / writes / reads used against the
// free plan; the colour says whether syncing is fine, stale or off.
Item {
    id: root
    property var cloud: ({})
    property real now: 0
    implicitWidth: 28; implicitHeight: 28
    readonly property bool on: cloud && cloud.configured === true
    readonly property real used: !on ? 0 : Math.max((cloud.storage_bytes || 0) / (cloud.storage_cap || 1), (cloud.writes_month || 0) / 1000000, (cloud.reads_month || 0) / 10000000)
    readonly property real age: on && cloud.last_sync ? now - cloud.last_sync : -1
    readonly property color tint: !on ? "#555" : used > 0.8 ? "#f08080" : (age < 0 || age > 1800) ? "#ffd07a" : "#8be0b0"
    onUsedChanged: c.requestPaint()
    onTintChanged: c.requestPaint()
    Canvas {
        id: c
        anchors.fill: parent
        onPaint: {
            var g = getContext("2d"); g.reset()
            g.strokeStyle = "#2a2a2a"; g.lineWidth = 3; g.beginPath(); g.arc(14, 14, 10, 0, 6.2832); g.stroke()
            g.strokeStyle = root.tint; g.beginPath(); g.arc(14, 14, 10, -1.5708, -1.5708 + 6.2832 * Math.min(1, Math.max(0.04, root.used))); g.stroke()
            g.fillStyle = root.tint; g.beginPath(); g.arc(14, 14, 4, 0, 6.2832); g.fill()
        }
    }
    MouseArea { id: m; anchors.fill: parent; hoverEnabled: true }
    Rectangle {
        visible: m.containsMouse
        y: parent.height + 4; x: parent.width - width
        z: 50; color: "#111"; border.color: "#383838"; radius: 4
        width: tip.implicitWidth + 16; height: tip.implicitHeight + 12
        Text {
            id: tip; x: 8; y: 6; color: "#fff"; font.pixelSize: 11
            text: !root.on ? qsTr("Cloud sync is off") : (root.cloud.bucket + "\nstorage " + (root.cloud.storage_bytes / 1073741824).toFixed(2) + " GB of " + (root.cloud.storage_cap / 1073741824).toFixed(0) + "\nwrites " + root.cloud.writes_month + " / 1M · reads " + root.cloud.reads_month + " / 10M\n" + (root.age < 0 ? "never synced" : "synced " + U.ago(root.now, root.cloud.last_sync)))
        }
    }
}
