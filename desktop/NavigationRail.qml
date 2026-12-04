pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Rectangle {
    id: navigation
    required property bool compact
    required property string active
    required property var actions
    signal activated(string key)

    color: "#181e29"
    implicitWidth: compact ? 360 : 56
    implicitHeight: compact ? 56 : 480

    GridLayout {
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.margins: 4
        rows: navigation.compact ? 1 : -1
        columns: navigation.compact ? navigation.actions.length : 1
        rowSpacing: 3
        columnSpacing: 2

        Repeater {
            model: navigation.actions
            delegate: ToolButton {
                id: item
                required property var modelData
                Layout.fillWidth: true
                Layout.preferredHeight: modelData.divider ? 8 : navigation.compact ? 48 : 40
                Layout.preferredWidth: 40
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
                    color: !item.enabled ? "transparent" :
                        navigation.active === item.modelData.key ? "#293b41" :
                        item.hovered || item.visualFocus ? "#283142" : "transparent"
                    Rectangle {
                        anchors.centerIn: parent
                        visible: !item.enabled
                        width: 27
                        height: 1
                        color: "#354051"
                    }
                }
                contentItem: ColumnLayout {
                    spacing: 1
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        text: item.modelData.icon || ""
                        font.pixelSize: navigation.compact ? 18 : 22
                        color: navigation.active === item.modelData.key ? "#a5e6d2" : "#c5d1e4"
                    }
                    Label {
                        Layout.alignment: Qt.AlignHCenter
                        visible: navigation.compact
                        text: item.text
                        font.pixelSize: 10
                        color: "#dce5f2"
                    }
                }
            }
        }
    }
}
