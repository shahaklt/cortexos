import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: hosted
    title: qsTr("Hosted evidence lookup")
    anchors.centerIn: parent
    width: Math.min(720, parent.width - 48)
    height: Math.min(688, parent.height - 48)
    modal: true
    closePolicy: busy ? Popup.NoAutoClose : Popup.CloseOnEscape
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    property bool busy: false
    property var preview: null
    property var evidence: null
    property string status: ""
    readonly property var ids: entryIds.text.split(",").map(text => text.trim())
    readonly property bool ready: modelName.text.trim().length > 0 && question.text.trim().length > 0
        && ids.length <= 16 && ids.every(text => /^[1-9][0-9]*$/.test(text) && Number.isSafeInteger(Number(text)))

    function resetPreview() {
        preview = null
        evidence = null
        status = ""
    }

    function run(approval) {
        busy = true
        status = ""
        recordBackend.hostedLookup({
            model: modelName.text.trim(),
            question: question.text,
            entry_ids: ids.map(Number),
            names: names.text.split("\n").map(name => name.trim()).filter(name => name)
        }, approval)
    }

    Connections {
        target: recordBackend
        function onHostedReady(sent, response) {
            hosted.busy = false
            if (sent) {
                hosted.preview = null
                hosted.evidence = response.entry_ids
            } else {
                hosted.preview = response
                hosted.evidence = null
            }
        }
        function onHostedFailed(reason) {
            hosted.busy = false
            hosted.status = reason
            hosted.preview = null
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            TextField {
                id: modelName
                Layout.fillWidth: true
                enabled: !hosted.busy
                placeholderText: qsTr("Hosted model")
                Accessible.name: qsTr("Hosted model")
                onTextChanged: hosted.resetPreview()
            }
            TextField {
                id: entryIds
                Layout.fillWidth: true
                enabled: !hosted.busy
                placeholderText: qsTr("Entry IDs, comma-separated")
                Accessible.name: qsTr("Entry IDs, comma-separated")
                onTextChanged: hosted.resetPreview()
            }
        }
        TextField {
            id: question
            Layout.fillWidth: true
            enabled: !hosted.busy
            placeholderText: qsTr("Question")
            Accessible.name: qsTr("Question")
            onTextChanged: hosted.resetPreview()
        }
        ScrollView {
            Layout.fillWidth: true
            Layout.preferredHeight: 68
            TextArea {
                id: names
                enabled: !hosted.busy
                placeholderText: qsTr("Additional names to redact, one per line")
                Accessible.name: qsTr("Additional names to redact")
                onTextChanged: hosted.resetPreview()
            }
        }
        Label {
            Layout.fillWidth: true
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            visible: text.length > 0
            text: hosted.status || (hosted.preview ? hosted.preview.destination :
                !recordBackend.hostedEnabled ? qsTr("Hosted sending is disabled. You can still preview the payload.") : "")
        }
        Label {
            Layout.fillWidth: true
            visible: hosted.preview !== null
            wrapMode: Text.Wrap
            text: qsTr("Review the payload for private details before sending.")
        }
        ScrollView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: hosted.preview !== null
            TextArea {
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                text: hosted.preview ? JSON.stringify(hosted.preview.payload, null, 2) : ""
                Accessible.name: qsTr("Exact outbound payload")
            }
        }
        ListView {
            Layout.fillWidth: true
            Layout.fillHeight: true
            visible: hosted.evidence !== null
            clip: true
            model: hosted.evidence || []
            delegate: Button {
                required property var modelData
                text: qsTr("Open entry %1").arg(modelData)
                onClicked: {
                    recordBackend.patchCanvasView({ entry_id: modelData })
                    hosted.close()
                }
            }
            Label {
                anchors.centerIn: parent
                visible: hosted.evidence?.length === 0
                text: qsTr("No supporting entries selected")
            }
        }
        Item { Layout.fillHeight: true; visible: hosted.preview === null && hosted.evidence === null }
        RowLayout {
            Layout.fillWidth: true
            Button {
                text: qsTr("Preview redacted payload")
                enabled: hosted.ready && !hosted.busy
                onClicked: hosted.run("")
            }
            Button {
                text: qsTr("Approve and send")
                enabled: recordBackend.hostedEnabled && hosted.preview !== null && !hosted.busy
                onClicked: hosted.run(hosted.preview.approval)
            }
            BusyIndicator { running: hosted.busy; visible: running }
            Item { Layout.fillWidth: true }
            Button { text: qsTr("Close"); enabled: !hosted.busy; onClicked: hosted.close() }
        }
    }
}
