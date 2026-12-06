pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import CortexOS

// Where you left off: after a break of 20 minutes or more, a small card with what you were in the
// middle of. Files and pages reopen in their own app; notes and agent conversations open here.
// Shown once per break when the app opens; Escape or the close button dismisses it.
Rectangle {
    id: card
    property var resume: null
    property bool dismissed: false
    readonly property var items: resume && resume.items ? resume.items.slice(0, 8) : []
    readonly property bool fresh: !!resume
        && (resume.returning_now || Date.now() / 1000 - resume.break_end < 1800)
    signal entryRequested(int id)

    function load() { recordBackend.loadResume() }
    function away(seconds) {
        const minutes = Math.round(seconds / 60)
        return minutes >= 90 ? qsTr("%1 h").arg(Math.round(minutes / 6) / 10) : qsTr("%1 min").arg(minutes)
    }
    function open(item) {
        if (item.kind === "file")
            Qt.openUrlExternally("file:///" + item.target.replace(/\\/g, "/"))
        else if (item.kind === "page" && item.target)
            Qt.openUrlExternally(item.target)
        else if (item.kind === "command" && item.target)
            Qt.openUrlExternally("file:///" + item.target.replace(/\\/g, "/"))
        else if (item.entry_id)
            card.entryRequested(item.entry_id)
    }

    objectName: "resumeCard"
    visible: !dismissed && fresh && items.length > 0
    width: 360
    height: column.implicitHeight + 24
    radius: 8
    color: "#0b0b0b"
    border.width: 1
    border.color: "#383838"
    focus: visible
    Keys.onEscapePressed: dismissed = true

    Connections {
        target: recordBackend
        function onResumeReady(data) { card.resume = data }
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 12
        spacing: 6
        RowLayout {
            Layout.fillWidth: true
            MonoLabel {
                Layout.fillWidth: true
                text: card.resume ? qsTr("Where you left off · away %1").arg(card.away(card.resume.away_seconds)) : ""
                color: Tokens.ink
            }
            Text {
                text: "×"
                color: Tokens.muted
                font.pixelSize: 16
                MouseArea {
                    anchors.fill: parent
                    anchors.margins: -6
                    cursorShape: Qt.PointingHandCursor
                    onClicked: card.dismissed = true
                }
                Accessible.role: Accessible.Button
                Accessible.name: qsTr("Dismiss")
            }
        }
        Repeater {
            model: card.items
            delegate: Rectangle {
                id: row
                required property var modelData
                readonly property bool opens: !!modelData.target || !!modelData.entry_id
                Layout.fillWidth: true
                implicitHeight: 34
                radius: 4
                color: hover.containsMouse && opens ? "#1a1a1a" : "transparent"
                ColumnLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 6
                    anchors.rightMargin: 6
                    spacing: 0
                    Text {
                        Layout.fillWidth: true
                        text: row.modelData.label
                        color: Tokens.ink
                        font.family: Tokens.prose
                        font.pixelSize: 13
                        elide: Text.ElideRight
                    }
                    MonoLabel {
                        Layout.fillWidth: true
                        small: true
                        text: row.modelData.kind + (row.modelData.detail ? " · " + row.modelData.detail : "")
                        elide: Text.ElideMiddle
                    }
                }
                MouseArea {
                    id: hover
                    anchors.fill: parent
                    hoverEnabled: true
                    enabled: row.opens
                    cursorShape: row.opens ? Qt.PointingHandCursor : Qt.ArrowCursor
                    onClicked: card.open(row.modelData)
                }
                Accessible.role: Accessible.Button
                Accessible.name: row.modelData.label
            }
        }
    }
}
