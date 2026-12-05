import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Definition grid with a 78 px mono label column. Used for the moment card and the job dossier.
// rows: [{ label, value, stage?, revealed? }]. With `stage` set, rows fade in once `stage` reaches
// their index; `revealed: false` shows a reveal mark instead of the value.
GridLayout {
    id: grid
    property var rows: []
    property int stage: -1
    signal revealRequested(int index)
    columns: 2
    columnSpacing: 12
    rowSpacing: 6

    Repeater {
        model: grid.rows
        delegate: MonoLabel {
            required property var modelData
            required property int index
            Layout.row: index
            Layout.column: 0
            Layout.preferredWidth: 78
            Layout.alignment: Qt.AlignTop
            text: modelData.label
            small: true
            opacity: grid.stage < 0 || index <= grid.stage ? 1 : 0
            Behavior on opacity { enabled: !VizState.reducedMotion; NumberAnimation { duration: 240 } }
        }
    }
    Repeater {
        model: grid.rows
        delegate: Item {
            id: cell
            required property var modelData
            required property int index
            Layout.row: index
            Layout.column: 1
            Layout.fillWidth: true
            implicitHeight: valueText.implicitHeight
            opacity: grid.stage < 0 || index <= grid.stage ? 1 : 0
            Behavior on opacity { enabled: !VizState.reducedMotion; NumberAnimation { duration: 240 } }
            Text {
                id: valueText
                width: parent.width
                visible: cell.modelData.revealed !== false
                text: cell.modelData.value !== undefined ? String(cell.modelData.value) : ""
                color: Tokens.ink
                font.family: Tokens.prose
                font.pixelSize: 13
                wrapMode: Text.WordWrap
            }
            // Reveal mark: masked until the owner explicitly reveals it.
            MonoLabel {
                visible: cell.modelData.revealed === false
                text: "••••  " + qsTr("Reveal")
                color: Tokens.ink
                activeFocusOnTab: visible
                Accessible.role: Accessible.Button
                Keys.onReturnPressed: grid.revealRequested(cell.index)
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: grid.revealRequested(cell.index) }
                Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
            }
        }
    }
}
