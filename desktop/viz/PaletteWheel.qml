import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Palette chooser: the wheel, the palette names (hover previews live across the app, leaving
// reverts, click applies) and the one-line legend.
ColumnLayout {
    id: root
    spacing: 12
    property alias wheel: wheelCanvas

    VizFrame {
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumHeight: 240
        canvas: wheelCanvas
        PaletteWheelViz { id: wheelCanvas; anchors.fill: parent }
    }

    Flow {
        Layout.fillWidth: true
        spacing: 14
        Repeater {
            model: Palettes.names
            delegate: MonoLabel {
                required property string modelData
                text: modelData
                color: Palettes.active === modelData ? Tokens.ink : Tokens.muted
                strong: Palettes.active === modelData
                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData
                activeFocusOnTab: true
                Keys.onReturnPressed: Palettes.active = modelData
                Keys.onSpacePressed: Palettes.active = modelData
                onActiveFocusChanged: Palettes.preview = activeFocus ? modelData : ""
                Rectangle {
                    visible: parent.activeFocus
                    anchors.fill: parent
                    anchors.margins: -3
                    color: "transparent"
                    border.color: Tokens.ink
                }
                MouseArea {
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onEntered: Palettes.preview = parent.modelData
                    onExited: Palettes.preview = ""
                    onClicked: Palettes.active = parent.modelData
                }
            }
        }
    }

    Text {
        Layout.fillWidth: true
        wrapMode: Text.WordWrap
        color: Tokens.muted
        font.family: Tokens.prose
        font.pixelSize: 13
        text: qsTr("One palette colours every folder, tag, project and point. Neighbours are kept apart.")
    }
}
