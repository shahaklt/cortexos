import QtQuick
import QtQuick.Controls
import "Util.js" as U

// Night mode as a show: replays last night's agent calls on the brain map at speed, then lists the
// branches it left with keep / discard buttons.
Item {
    id: root
    property var calls: []        // last night's calls, oldest first
    property var tasks: []        // night::review rows
    property var heat: ({})
    property string report: ""
    signal decide(string verb, int n)
    property real t: 0            // 0..1 through the night
    property bool playing: false
    implicitHeight: 360

    readonly property real from: calls.length ? calls[0].start : 0
    readonly property real to: calls.length ? calls[calls.length - 1].end : 1
    readonly property var active: {
        var at = from + (to - from) * t, out = []
        for (var i = 0; i < calls.length; i++) if (calls[i].start <= at && calls[i].end >= at - 20) out.push({region: calls[i].region, label: calls[i].agent})
        return out
    }
    Timer { interval: 40; running: root.playing; repeat: true; onTriggered: { root.t = Math.min(1, root.t + 0.004); if (root.t >= 1) root.playing = false } }

    BrainMap { id: map; anchors.left: parent.left; anchors.top: parent.top; width: parent.width * 0.5; height: 230; heat: root.heat; pulses: root.active }
    Column {
        anchors { left: map.right; right: parent.right; top: parent.top; leftMargin: 12 }
        spacing: 6
        Text { color: "#fff"; font.pixelSize: 13; text: root.calls.length ? qsTr("%1 agent calls overnight").arg(root.calls.length) : qsTr("No overnight run to replay yet.") }
        Row {
            spacing: 8
            Button { text: root.playing ? qsTr("Pause") : qsTr("Play the night"); enabled: root.calls.length > 0; onClicked: { if (root.t >= 1) root.t = 0; root.playing = !root.playing } }
        }
        Slider { width: parent.width; from: 0; to: 1; value: root.t; onMoved: root.t = value; enabled: root.calls.length > 0 }
        Repeater {
            model: root.tasks
            delegate: Rectangle {
                required property var modelData
                width: parent.width; height: 54; color: "#0d0d0d"; border.color: "#2a2a2a"; radius: 5
                Text { x: 10; y: 6; color: "#fff"; font.pixelSize: 12; text: (modelData.ok ? "✓ " : "✗ ") + modelData.project }
                Text { x: 10; y: 24; color: "#8c8c8c"; font.pixelSize: 10; width: parent.width - 150; elide: Text.ElideRight; text: modelData.stat + " · " + modelData.status }
                Row {
                    anchors { right: parent.right; rightMargin: 8; verticalCenter: parent.verticalCenter }
                    spacing: 6
                    visible: modelData.status === "pending"
                    Button { text: qsTr("Keep"); onClicked: root.decide("keep", modelData.n) }
                    Button { text: qsTr("Discard"); onClicked: root.decide("discard", modelData.n) }
                }
            }
        }
    }
}
