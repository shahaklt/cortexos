pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import CortexOS

// Nudges from your own triggers ("when I open Harbour, show what I know"): the newest unseen one,
// checked once a minute. Closing it marks it seen everywhere (MCP and the CLI too).
Rectangle {
    id: card
    property var nudge: null
    readonly property var lines: nudge && nudge.lines ? nudge.lines.slice(0, 8) : []

    function load() { recordBackend.loadNudges() }
    function dismiss() {
        if (nudge)
            recordBackend.markNudgeSeen(nudge.id)
        nudge = null
    }

    objectName: "nudgeCard"
    visible: !!nudge
    width: 360
    height: column.implicitHeight + 24
    radius: 8
    color: "#0b0b0b"
    border.width: 1
    border.color: "#383838"
    focus: visible
    Keys.onEscapePressed: dismiss()

    Connections {
        target: recordBackend
        function onNudgesReady(data) {
            card.nudge = data && data.nudges && data.nudges.length > 0 ? data.nudges[0] : null
        }
    }
    Timer {
        interval: 60000
        running: true
        repeat: true
        onTriggered: card.load()
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 12
        spacing: 4
        RowLayout {
            Layout.fillWidth: true
            MonoLabel {
                Layout.fillWidth: true
                text: card.nudge ? card.nudge.title : ""
                color: Tokens.ink
                elide: Text.ElideRight
            }
            Text {
                text: "×"
                color: Tokens.muted
                font.pixelSize: 16
                MouseArea {
                    anchors.fill: parent
                    anchors.margins: -6
                    cursorShape: Qt.PointingHandCursor
                    onClicked: card.dismiss()
                }
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Dismiss")
            }
        }
        Repeater {
            model: card.lines
            delegate: Text {
                required property string modelData
                Layout.fillWidth: true
                text: modelData
                color: Tokens.ink
                font.family: Tokens.prose
                font.pixelSize: 13
                wrapMode: Text.Wrap
                maximumLineCount: 2
                elide: Text.ElideRight
            }
        }
    }
}
