pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import Corpusbrain

// Files: imported documents with previews and provenance (origin, hash, versions, editor, links).
// Import brings text documents in as T1 entries; changed files become new versions, binaries and
// key material are refused.
Dialog {
    id: files
    title: qsTr("Files")
    anchors.centerIn: parent
    width: Math.min(1100, parent.width - 48)
    height: Math.min(720, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle { color: "#000000"; border.width: 1; border.color: "#383838"; radius: 8 }

    signal vaultRequested()
    property var documents: []
    property int chosen: 0
    property bool loading: false
    property string status: ""
    readonly property var current: documents.length ? documents[Math.min(chosen, documents.length - 1)] : null

    function load() { loading = true; recordBackend.files(search.text) }
    function stamp(seconds) { return seconds ? new Date(seconds * 1000).toLocaleString(Qt.locale("en_GB"), "d MMM yyyy HH:mm") : "–" }
    function sourceName(source) {
        return source === "import" ? qsTr("Imported file") : source === "vault" ? qsTr("Markdown vault")
             : source === "ai-chat" ? qsTr("AI chat session") : source
    }

    onOpened: load()
    Connections {
        target: recordBackend
        enabled: files.visible
        function onFilesReady(list) { files.documents = list; files.loading = false; files.chosen = 0 }
        function onFilesImported(report) {
            files.status = qsTr("%1 imported, %2 updated, %3 unchanged%4").arg(report.imported).arg(report.updated)
                .arg(report.unchanged).arg(report.skipped.length ? qsTr(", %1 skipped").arg(report.skipped.length) : "")
            files.load()
        }
        function onFilesFailed(reason) { files.status = reason; files.loading = false }
    }

    FileDialog {
        id: picker
        fileMode: FileDialog.OpenFiles
        nameFilters: [qsTr("Text documents (*.md *.txt *.csv *.json *.html *.log *.tex *.org)"), qsTr("All files (*)")]
        onAccepted: recordBackend.importDocuments(selectedFiles)
    }

    // Mail, calendars and voice memos. Mail from your own addresses is kept as authored; other mail
    // keeps only sender and subject.
    FileDialog {
        id: sourcePicker
        property string kind: "email"
        fileMode: FileDialog.OpenFiles
        nameFilters: kind === "email" ? [qsTr("Mail (*.eml *.mbox)")]
                   : kind === "calendar" ? [qsTr("Calendars (*.ics)")]
                   : [qsTr("Audio (*.m4a *.wav *.mp3 *.ogg *.opus *.flac)")]
        onAccepted: recordBackend.importSource(kind, selectedFiles, myAddresses.text)
    }

    contentItem: ColumnLayout {
        spacing: 10
        RowLayout {
            Layout.fillWidth: true
            TextField { id: search; Layout.fillWidth: true; placeholderText: qsTr("Search documents"); onAccepted: files.load() }
            Button { text: qsTr("Import files"); onClicked: picker.open() }
            Button { text: qsTr("Mail"); onClicked: { sourcePicker.kind = "email"; sourcePicker.open() } }
            Button { text: qsTr("Calendar"); onClicked: { sourcePicker.kind = "calendar"; sourcePicker.open() } }
            Button { text: qsTr("Voice memos"); onClicked: { sourcePicker.kind = "voice"; sourcePicker.open() } }
            Button { text: qsTr("Markdown vault"); onClicked: { files.close(); files.vaultRequested() } }
        }
        RowLayout {
            Layout.fillWidth: true
            MonoLabel { text: qsTr("Your addresses") }
            TextField {
                id: myAddresses
                Layout.fillWidth: true
                placeholderText: qsTr("you@example.org, other@example.org (mail from these is yours)")
            }
        }
        MonoLabel { visible: files.status.length > 0; text: files.status; color: Tokens.ink }
        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 20
            ListView {
                id: list
                Layout.preferredWidth: 380
                Layout.fillHeight: true
                clip: true
                model: files.documents
                currentIndex: files.chosen
                delegate: Item {
                    id: row
                    required property var modelData
                    required property int index
                    width: list.width
                    height: 46
                    Rectangle { anchors.fill: parent; color: row.index === files.chosen ? Tokens.ink : "transparent" }
                    Column {
                        anchors.fill: parent
                        anchors.margins: 6
                        Text {
                            width: parent.width
                            text: row.modelData.title
                            color: row.index === files.chosen ? Tokens.ground : Tokens.ink
                            font.family: Tokens.prose
                            font.pixelSize: 13
                            elide: Text.ElideRight
                        }
                        MonoLabel {
                            width: parent.width
                            small: true
                            color: row.index === files.chosen ? Tokens.ground : Tokens.muted
                            text: files.sourceName(row.modelData.source) + "  ·  " + files.stamp(row.modelData.imported_at)
                        }
                    }
                    MouseArea { anchors.fill: parent; onClicked: files.chosen = row.index }
                }
                MonoLabel {
                    anchors.centerIn: parent
                    visible: files.documents.length === 0
                    text: files.loading ? qsTr("Loading") : qsTr("No documents yet. Import files or connect a vault.")
                }
            }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.fillHeight: true
                visible: !!files.current
                spacing: 10
                Text {
                    Layout.fillWidth: true
                    text: files.current ? files.current.title : ""
                    color: Tokens.ink
                    font.family: Tokens.prose
                    font.pixelSize: 18
                    font.weight: Font.Bold
                    elide: Text.ElideRight
                }
                // Provenance.
                Dossier {
                    Layout.fillWidth: true
                    rows: !files.current ? [] : [
                        { label: qsTr("Origin"), value: files.current.origin },
                        { label: qsTr("Source"), value: files.sourceName(files.current.source) + " · " + files.current.kind },
                        { label: qsTr("Written"), value: files.stamp(files.current.occurred_at) },
                        { label: qsTr("Imported"), value: files.stamp(files.current.imported_at) },
                        { label: qsTr("SHA-256"), value: files.current.sha256 },
                        { label: qsTr("Versions"), value: files.current.versions === 0 ? qsTr("Original only")
                              : qsTr("%1, last by %2").arg(files.current.versions).arg(files.current.last_editor) },
                        { label: qsTr("Size"), value: qsTr("%1 bytes").arg(files.current.bytes) },
                        { label: qsTr("Links"), value: String(files.current.links) },
                        { label: qsTr("Folder"), value: files.current.folder || qsTr("Inbox") },
                    ]
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: Tokens.hairline }
                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                    contentWidth: availableWidth
                    Text {
                        width: parent.width
                        text: files.current ? files.current.preview : ""
                        color: Tokens.muted
                        font.family: Tokens.prose
                        font.pixelSize: 13
                        wrapMode: Text.WordWrap
                        textFormat: Text.PlainText
                    }
                }
            }
        }
    }
}
