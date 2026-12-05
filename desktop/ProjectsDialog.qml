pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: projects
    title: qsTr("Projects")
    modal: true
    anchors.centerIn: parent
    width: Math.min(760, parent.width - 48)
    height: Math.min(640, parent.height - 48)
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property var report: null
    property string error: ""
    readonly property var current: selector.currentIndex >= 0 ? report?.projects[selector.currentIndex] : null

    onOpened: {
        report = null
        error = ""
        recordBackend.loadProjects()
    }
    Connections {
        target: recordBackend
        function onProjectsReady(data) { projects.report = data }
        function onProjectsFailed(reason) { projects.error = reason }
    }

    contentItem: ColumnLayout {
        spacing: 12
        ComboBox {
            id: selector
            Layout.fillWidth: true
            visible: count > 0
            model: projects.report?.projects || []
            textRole: "name"
            Accessible.name: qsTr("Project")
        }
        Label {
            visible: !projects.current
            text: projects.error || (projects.report ? qsTr("No projects recorded") : qsTr("Loading…"))
            textFormat: Text.PlainText
        }
        Label {
            visible: !!projects.current
            text: projects.current?.status || ""
            textFormat: Text.PlainText
        }
        Label {
            Layout.fillWidth: true
            visible: text.length > 0
            text: projects.current?.description || ""
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
        }
        Label {
            Layout.fillWidth: true
            visible: !!projects.current
            text: qsTr("Domains · %1").arg(projects.current?.domains.join(", ") || qsTr("None"))
            textFormat: Text.PlainText
            wrapMode: Text.WrapAnywhere
        }
        Label { visible: !!projects.current; text: qsTr("Activity · 30 days (UTC)") }
        RowLayout {
            Layout.fillWidth: true
            visible: !!projects.current
            readonly property real peak: Math.max(1, ...(projects.current?.activity || []))
            Repeater {
                model: projects.current?.activity || []
                delegate: Rectangle {
                    id: bucket
                    required property var modelData
                    required property int index
                    Layout.fillWidth: true
                    Layout.preferredHeight: 22
                    color: Qt.rgba(0.55, 0.87, 0.79, modelData ? 0.2 + 0.8 * modelData / parent.peak : 0.07)
                    HoverHandler { id: hover }
                    ToolTip.visible: hover.hovered
                    ToolTip.text: qsTr("%1 · %2 entries").arg(
                        new Date((projects.report.first_day + index) * 86400000).toISOString().slice(0, 10)).arg(modelData)
                }
            }
        }
        Label { visible: !!projects.current; text: qsTr("Recent entries") }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            model: projects.current?.recent_entries || []
            clip: true
            delegate: ItemDelegate {
                id: row
                required property var modelData
                width: list.width
                text: qsTr("%1 · %2").arg(modelData.kind).arg(modelData.label)
                contentItem: Label { text: row.text; textFormat: Text.PlainText; elide: Text.ElideRight }
                onClicked: {
                    recordBackend.patchCanvasView({ entry_id: modelData.id })
                    projects.close()
                }
            }
        }
    }
}
