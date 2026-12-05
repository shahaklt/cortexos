pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: spaces
    title: qsTr("Mindspaces")
    anchors.centerIn: parent
    width: Math.min(504, parent.width - 48)
    height: Math.min(480, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property var items: []
    property string requestedName: ""
    property string status: ""
    property bool busy: false

    function send(request) {
        busy = true
        recordBackend.space(request)
    }

    function showSpace(name) {
        if (visible) {
            if (name.length)
                send({action: "open", name: name})
            else
                close()
        } else {
            requestedName = name
            open()
        }
    }

    onOpened: {
        status = ""
        const name = requestedName
        requestedName = ""
        send(name.length ? {action: "open", name: name} : {action: "list"})
    }

    Connections {
        target: recordBackend
        function onSpaceReady(action, response) {
            spaces.busy = false
            if (action === "open") {
                spaces.close()
            } else if (action === "list") {
                spaces.items = response.spaces
            } else {
                spaces.status = qsTr("Saved %1").arg(response.name)
                titleField.clear()
                spaces.send({action: "list"})
            }
        }
        function onSpaceFailed(reason) {
            spaces.busy = false
            spaces.status = reason
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            model: spaces.items
            ScrollBar.vertical: ScrollBar {}
            Label {
                anchors.centerIn: parent
                visible: list.count === 0 && !spaces.busy
                text: qsTr("No mindspaces saved")
            }
            delegate: ItemDelegate {
                id: item
                required property var modelData
                width: list.width - 12
                highlighted: modelData.active
                enabled: !spaces.busy
                text: modelData.name
                contentItem: Label {
                    text: item.text
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                }
                onClicked: spaces.send({action: "open", id: modelData.id})
            }
        }

        Label {
            Layout.fillWidth: true
            visible: spaces.status.length > 0
            text: spaces.status
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }
        RowLayout {
            TextField {
                id: titleField
                Layout.fillWidth: true
                enabled: !spaces.busy
                placeholderText: qsTr("Mindspace name")
                Accessible.name: qsTr("Mindspace name")
                maximumLength: 100
                onAccepted: if (save.enabled) save.clicked()
            }
            Button {
                id: save
                text: qsTr("Save current view")
                enabled: !spaces.busy && titleField.text.trim().length > 0
                onClicked: {
                    spaces.status = ""
                    spaces.send({action: "save", name: titleField.text})
                }
            }
        }
    }
}
