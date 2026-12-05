import QtQuick
import QtQuick.Layouts
import Corpusbrain

// A five-minute T3 rollup, read-only: focus, window titles, clipboard, screenshots, idle time and
// the shell commands run in the window. `moment` is the backend's --moment-at output. Promote
// asks the owner to keep it as a T1 entry; nothing here writes.
Rectangle {
    id: card
    property var moment: null
    property bool busy: false
    property string error: ""
    // True while a promotion request is in flight.
    property bool pending: false
    // Optional objectName for the promote button, so a shell can find it.
    property string promoteName: ""
    signal promoteRequested(var start)
    signal closeRequested()

    readonly property bool present: moment !== null && moment !== undefined && typeof moment === "object"
    readonly property int activeSeconds: present ? 300 - (moment.idle_seconds || 0) : 0

    implicitWidth: 360
    implicitHeight: column.implicitHeight + 32
    color: Tokens.ground
    border.color: Tokens.hairline
    border.width: 1
    radius: Tokens.radiusCard
    Accessible.role: Accessible.Pane
    Accessible.name: qsTr("Moment")

    function clock(seconds) {
        return new Date(seconds * 1000).toLocaleTimeString(Qt.locale("en_GB"), "HH:mm")
    }

    ColumnLayout {
        id: column
        anchors.fill: parent
        anchors.margins: 16
        spacing: 10

        RowLayout {
            Layout.fillWidth: true
            MonoLabel {
                Layout.fillWidth: true
                color: Tokens.ink
                strong: true
                text: card.present && card.moment.start !== undefined
                      ? card.clock(card.moment.start) + " – " + card.clock(card.moment.end) : qsTr("Moment")
            }
            MonoLabel {
                text: qsTr("Close")
                activeFocusOnTab: true
                Keys.onReturnPressed: card.closeRequested()
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: card.closeRequested() }
                Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
            }
        }

        MonoLabel {
            visible: !card.present
            Layout.fillWidth: true
            text: card.error.length ? card.error : card.busy ? qsTr("Loading") : qsTr("Nothing recorded in these five minutes")
        }

        Text {
            visible: card.present
            Layout.fillWidth: true
            text: card.present ? card.moment.dominant_title : ""
            color: Tokens.ink
            font.family: Tokens.prose
            font.pixelSize: 14
            wrapMode: Text.WordWrap
            maximumLineCount: 3
            elide: Text.ElideRight
        }

        Dossier {
            visible: card.present
            Layout.fillWidth: true
            rows: !card.present ? [] : [
                { label: qsTr("Focus"), value: card.moment.dominant_app || "–" },
                { label: qsTr("Active"), value: qsTr("%1 s of 300").arg(card.activeSeconds) },
                { label: qsTr("Idle"), value: qsTr("%1 s").arg(card.moment.idle_seconds) },
                { label: qsTr("Keys"), value: String(card.moment.keystrokes || 0) },
                { label: qsTr("Clipboard"), value: card.moment.had_clipboard_change ? qsTr("1 change") : qsTr("none") },
                { label: qsTr("Screens"), value: String((card.moment.screenshot_ids || []).length) },
            ]
        }

        // Active against idle seconds, in the project's hue.
        VizFrame {
            visible: card.present
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            canvas: activity
            showTooltip: false
            BarsViz {
                id: activity
                anchors.fill: parent
                rowHeight: 20
                labelWidth: 64
                hueRole: "project"
                rows: !card.present ? [] : [
                    { key: "project:" + (card.moment.project_id || 0), label: qsTr("Active"), value: card.activeSeconds },
                    { key: "project:" + (card.moment.project_id || 0), label: qsTr("Idle"), value: card.moment.idle_seconds },
                ]
            }
        }

        MonoLabel { visible: card.present && (card.moment.titles || []).length > 0; text: qsTr("Windows"); color: Tokens.ink }
        Repeater {
            model: card.present ? (card.moment.titles || []) : []
            delegate: Text {
                required property string modelData
                Layout.fillWidth: true
                text: modelData
                color: Tokens.muted
                font.family: Tokens.prose
                font.pixelSize: 12
                elide: Text.ElideRight
            }
        }

        MonoLabel { visible: card.present && (card.moment.system_events || []).length > 0; text: qsTr("System"); color: Tokens.ink }
        Repeater {
            model: card.present ? (card.moment.system_events || []) : []
            delegate: Text {
                required property string modelData
                Layout.fillWidth: true
                text: modelData
                color: Tokens.muted
                font.family: Tokens.prose
                font.pixelSize: 12
            }
        }

        MonoLabel { visible: card.present && (card.moment.commands || []).length > 0; text: qsTr("Commands"); color: Tokens.ink }
        Repeater {
            model: card.present ? (card.moment.commands || []) : []
            delegate: RowLayout {
                required property var modelData
                Layout.fillWidth: true
                spacing: 8
                MonoLabel { text: card.clock(modelData.occurred_at); small: true }
                Text {
                    Layout.fillWidth: true
                    text: modelData.command
                    color: modelData.exit_code !== null && modelData.exit_code !== 0 ? Tokens.ink : Tokens.muted
                    font.family: "Ubuntu Mono, Consolas"
                    font.pixelSize: 12
                    font.strikeout: false
                    elide: Text.ElideRight
                }
                MonoLabel {
                    visible: modelData.exit_code !== null && modelData.exit_code !== 0
                    text: qsTr("exit %1").arg(modelData.exit_code)
                    small: true
                    color: Tokens.ink
                }
            }
        }

        // Promote to T1: the only action, and it is a request, not a write.
        Rectangle {
            visible: card.present
            Layout.alignment: Qt.AlignRight
            implicitWidth: promoteLabel.implicitWidth + 24
            implicitHeight: 28
            radius: Tokens.radiusChip
            color: promoteArea.containsMouse || activeFocus ? Tokens.ink : Tokens.ground
            border.color: Tokens.ink
            activeFocusOnTab: true
            Accessible.role: Accessible.Button
            Accessible.name: promoteLabel.text
            Keys.onReturnPressed: card.promoteRequested(card.moment.start)
            objectName: card.promoteName
            enabled: card.present && !card.moment.promoted_entry_id && !card.pending
            opacity: enabled ? 1 : 0.4
            MonoLabel {
                id: promoteLabel
                objectName: "promoteLabel"
                anchors.centerIn: parent
                color: promoteArea.containsMouse || parent.activeFocus ? Tokens.ground : Tokens.ink
                text: card.present && card.moment.promoted_entry_id ? qsTr("Kept as T1") : qsTr("Promote to T1")
            }
            MouseArea {
                id: promoteArea
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: card.promoteRequested(card.moment.start)
            }
        }
    }
}
