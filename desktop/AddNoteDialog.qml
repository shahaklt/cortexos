import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: add
    title: qsTr("New note")
    anchors.centerIn: parent
    width: Math.min(632, parent.width - 48)
    height: Math.min(448, parent.height - 48)
    modal: true
    closePolicy: saving ? Popup.NoAutoClose : Popup.CloseOnEscape
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    property bool saving: false
    property string error: ""

    function save() {
        if (saving || !body.text.trim())
            return
        saving = true
        error = ""
        recordBackend.addNote(body.text)
    }

    onOpened: body.forceActiveFocus()

    Shortcut {
        sequences: [StandardKey.Save]
        enabled: add.visible && !add.saving
        onActivated: add.save()
    }
    Connections {
        target: recordBackend
        function onAddNoteReady() {
            add.saving = false
            body.clear()
            add.close()
        }
        function onAddNoteFailed(reason) {
            add.saving = false
            add.error = reason
        }
    }
    contentItem: ColumnLayout {
        spacing: 12
        ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            TextArea {
                id: body
                enabled: !add.saving
                Accessible.name: qsTr("Note text")
                placeholderText: qsTr("Write a note in Markdown")
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.Wrap
            }
        }
        Label {
            Layout.fillWidth: true
            text: add.error
            visible: text.length > 0
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }
        RowLayout {
            Layout.fillWidth: true
            Item { Layout.fillWidth: true }
            Button { text: qsTr("Cancel"); enabled: !add.saving; onClicked: add.close() }
            Button {
                text: qsTr("Save note")
                enabled: !add.saving && body.text.trim().length > 0
                onClicked: add.save()
            }
        }
    }
}
