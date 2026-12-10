import QtQuick
import QtQuick.Controls
import "Util.js" as U

// Who has seen one entry: where it came from, which agents read it, where it travels. Forget
// deletes it everywhere (the deletion syncs to every device and the cloud).
Item {
    id: root
    property var lens: null
    property real now: 0
    signal lookup(int id)
    signal forget(int id)
    implicitHeight: 220

    Row {
        id: bar
        spacing: 8
        TextField { id: idField; width: 140; placeholderText: qsTr("entry id"); inputMethodHints: Qt.ImhDigitsOnly; onAccepted: go.clicked() }
        Button { id: go; text: qsTr("Look up"); onClicked: if (idField.text !== "") root.lookup(parseInt(idField.text)) }
    }
    Column {
        visible: root.lens !== null
        anchors { top: bar.bottom; topMargin: 14; left: parent.left; right: parent.right }
        spacing: 8
        Text { color: "#fff"; font.pixelSize: 13; text: root.lens ? "#" + root.lens.id + " · " + root.lens.source + " / " + root.lens.kind + " · tier " + root.lens.tier : "" }
        Text { color: "#a8a8a8"; font.pixelSize: 11; text: root.lens ? qsTr("Came from: %1 · recorded %2").arg(root.lens.origin).arg(U.ago(root.now, root.lens.at)) : "" }
        Text {
            color: "#a8a8a8"; font.pixelSize: 11; width: parent.width; wrapMode: Text.Wrap
            text: root.lens ? (root.lens.readers.length ? qsTr("Read by: ") + root.lens.readers.map(function (r) { return r.client + " ×" + r.times + " (" + U.ago(root.now, r.last) + ")" }).join(", ") : qsTr("No agent has read it.")) : ""
        }
        Text { color: "#a8a8a8"; font.pixelSize: 11; text: root.lens ? (root.lens.cloud ? qsTr("Stored encrypted in your cloud bucket and on your other devices.") : root.lens.travels ? qsTr("Syncs to your linked devices.") : qsTr("Stays on this device.")) : "" }
        Button { text: qsTr("Forget everywhere"); onClicked: confirm.open() }
    }
    Dialog {
        id: confirm
        title: qsTr("Forget this entry?")
        anchors.centerIn: Overlay.overlay
        modal: true
        standardButtons: Dialog.Yes | Dialog.Cancel
        Label { text: qsTr("It is deleted on this device, your linked devices and the cloud copy. This cannot be undone."); wrapMode: Text.Wrap; width: 320 }
        onAccepted: root.forget(root.lens.id)
    }
}
