pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: navigation
    required property bool compact
    required property string active
    required property var actions
    property color surfaceColor: "#0a0a0a"
    property color borderColor: "#262626"
    property color hoverColor: "#141414"
    property color accentColor: "#ffffff"
    property color accentTextColor: "#000000"
    property color secondaryTextColor: "#a3a3a3"
    signal activated(string key)

    color: surfaceColor
    implicitWidth: compact ? 360 : 56
    implicitHeight: compact ? 56 : 480

    Rectangle {
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        width: 1
        visible: !navigation.compact
        color: navigation.borderColor
    }

    Rectangle {
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 1
        visible: navigation.compact
        color: navigation.borderColor
    }

    GridLayout {
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 8
        rows: navigation.compact ? 1 : -1
        columns: navigation.compact ? navigation.actions.length : 1
        rowSpacing: 4
        columnSpacing: 4

        Repeater {
            model: navigation.actions
            delegate: ToolButton {
                id: item
                required property var modelData
                readonly property bool isCurrent: navigation.active === modelData.key
                Layout.fillWidth: true
                Layout.preferredHeight: modelData.divider ? 12 : navigation.compact ? 40 : 36
                Layout.preferredWidth: 40
                padding: 0
                enabled: !modelData.divider
                hoverEnabled: true
                text: modelData.label || ""
                Accessible.name: text
                ToolTip.visible: !navigation.compact && enabled && hovered
                ToolTip.delay: 300
                ToolTip.text: text
                onClicked: navigation.activated(modelData.key)
                background: Rectangle {
                    anchors.fill: parent
                    radius: 6
                    color: !item.enabled ? "transparent"
                        : item.isCurrent ? navigation.accentColor
                        : item.hovered || item.visualFocus ? navigation.hoverColor : "transparent"
                    border.width: item.visualFocus && !item.isCurrent ? 1 : 0
                    border.color: navigation.accentColor
                    Rectangle {
                        anchors.centerIn: parent
                        visible: !item.enabled
                        width: 24
                        height: 1
                        color: navigation.borderColor
                    }
                }
                contentItem: ColumnLayout {
                    spacing: 2
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: item.modelData.icon || ""
                        font.pixelSize: navigation.compact ? 16 : 18
                        font.weight: Font.Normal
                        color: item.isCurrent ? navigation.accentTextColor
                            : item.hovered ? "#ffffff" : navigation.secondaryTextColor
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        visible: navigation.compact
                        text: item.text
                        font.pixelSize: 11
                        font.weight: item.isCurrent ? Font.Medium : Font.Normal
                        color: item.isCurrent ? navigation.accentTextColor : "#ffffff"
                    }
                }
            }
        }
    }
}
