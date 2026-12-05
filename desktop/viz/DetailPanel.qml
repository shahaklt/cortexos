import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

// Detail panel for one entry: title, mono meta, and the body at 14 px. When a version other than
// the original is shown, superseded words are struck and corrections are inverted. History lists
// versions newest first with editor and date; Restore asks the owner to append the chosen
// version as a new one (T1 is never rewritten in place).
//
// entry: the backend's --canvas-entry output. versions: --note-history output.
Rectangle {
    id: panel
    property var entry: null
    property var versions: []
    property bool busy: false
    property string error: ""
    property bool historyOpen: false
    signal restoreRequested(var entryId, var baseVersion, var version)
    signal closeRequested()

    readonly property bool present: entry !== null && entry !== undefined && entry.id !== undefined
    readonly property int shown: strip.chosen
    readonly property string body: present ? (versions.length ? strip.textOf(shown) || entry.content : entry.content) : ""
    readonly property string previous: {
        if (!present || shown <= 0)
            return ""
        let best = -1
        for (const v of versions)
            if (v.version < shown && v.version > best)
                best = v.version
        return best >= 0 ? strip.textOf(best) : ""
    }

    color: Tokens.ground
    border.color: Tokens.hairline
    radius: Tokens.radiusCard
    implicitWidth: 420
    Accessible.role: Accessible.Pane
    Accessible.name: qsTr("Entry detail")

    function stamp(seconds) {
        return new Date(seconds * 1000).toLocaleString(Qt.locale("en_GB"), "d MMM yyyy HH:mm")
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 16
        spacing: 10

        RowLayout {
            Layout.fillWidth: true
            Text {
                Layout.fillWidth: true
                text: panel.present ? (panel.entry.content.split("\n")[0].replace(/^#+\s*/, "") || qsTr("Entry %1").arg(panel.entry.id))
                                    : qsTr("Entry")
                color: Tokens.ink
                font.family: Tokens.prose
                font.pixelSize: 18
                font.weight: Font.Bold
                elide: Text.ElideRight
            }
            ChromeAction { text: panel.historyOpen ? qsTr("Body") : qsTr("History"); onTriggered: panel.historyOpen = !panel.historyOpen }
            ChromeAction { text: qsTr("Close"); onTriggered: panel.closeRequested() }
        }

        MonoLabel {
            visible: panel.present
            Layout.fillWidth: true
            small: true
            text: panel.present ? [panel.entry.kind, panel.entry.source, panel.stamp(panel.entry.occurred_at)]
                                  .concat(panel.entry.tags || []).join("  ·  ") : ""
        }

        VizFrame {
            visible: panel.present && panel.versions.length > 1
            Layout.fillWidth: true
            Layout.preferredHeight: 22
            canvas: strip
            VersionStripViz { id: strip; anchors.fill: parent; versions: panel.versions }
        }

        MonoLabel {
            visible: !panel.present
            text: panel.error.length ? panel.error : panel.busy ? qsTr("Loading") : qsTr("Choose an entry")
        }

        ScrollView {
            visible: panel.present && !panel.historyOpen
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
            contentWidth: availableWidth
            TextEdit {
                width: parent.width
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                textFormat: panel.previous.length ? TextEdit.RichText : TextEdit.PlainText
                text: panel.previous.length ? strip.diffHtml(panel.previous, panel.body) : panel.body
                color: Tokens.ink
                selectionColor: Tokens.ink
                selectedTextColor: Tokens.ground
                font.family: Tokens.prose
                font.pixelSize: 14
            }
        }

        ListView {
            id: history
            visible: panel.present && panel.historyOpen
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 2
            model: panel.versions.slice().sort((a, b) => b.version - a.version)
            delegate: RowLayout {
                required property var modelData
                width: history.width
                spacing: 10
                MonoLabel { text: modelData.version === 0 ? qsTr("Original") : qsTr("v%1").arg(modelData.version); Layout.preferredWidth: 64; color: Tokens.ink }
                MonoLabel { text: modelData.editor; Layout.preferredWidth: 90 }
                MonoLabel { text: panel.stamp(modelData.created_at); Layout.fillWidth: true }
                ChromeAction {
                    text: qsTr("Show")
                    onTriggered: { strip.chosen = modelData.version; panel.historyOpen = false }
                }
                ChromeAction {
                    text: qsTr("Restore")
                    visible: panel.present && panel.entry.editable && modelData.version !== panel.entry.version
                    onTriggered: panel.restoreRequested(panel.entry.id, panel.entry.version, modelData.version)
                }
            }
        }
    }

    component ChromeAction: MonoLabel {
        signal triggered()
        color: Tokens.ink
        activeFocusOnTab: visible
        Accessible.role: Accessible.Button
        Accessible.name: text
        Keys.onReturnPressed: triggered()
        Keys.onSpacePressed: triggered()
        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: parent.triggered() }
        Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
    }
}
