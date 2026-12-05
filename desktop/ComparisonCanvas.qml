import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain 1.0

Item {
    id: comparison
    property string atlasPath: ""
    property var entries: []
    property var groups: []
    property var activeGroup: groupSelector.currentValue || null

    ColumnLayout {
        anchors.fill: parent
        spacing: 4
        RowLayout {
            Layout.fillWidth: true
            ComboBox {
                id: form
                model: [qsTr("Anatomy"), qsTr("Spheres")]
                Accessible.name: qsTr("Comparison layout")
                Layout.fillWidth: true
            }
            ComboBox {
                id: groupSelector
                Accessible.name: qsTr("Comparison group")
                Layout.fillWidth: true
                textRole: "name"
                valueRole: "group"
                model: [{name: qsTr("All groups"), group: null}].concat(
                    comparison.groups.map(group => ({name: group.name, group: group})))
            }
            ToolButton {
                text: qsTr("Fit")
                onClicked: canvas.fit()
            }
        }

        AtlasView {
            id: canvas
            dataPalette: recordBackend.dataPalette
            Layout.fillWidth: true
            Layout.fillHeight: true
            atlasPath: comparison.atlasPath
            records: comparison.entries
            form: form.currentIndex === 0 ? "anatomy" : "layout"
            filterActive: comparison.activeGroup !== null
            filterIds: comparison.activeGroup?.ids || []

            // Both sides share the global period and selection; anatomy and points draw on the GPU.
            BrainMeshViz {
                anchors.fill: parent
                atlas: canvas
            }
            BrainPointsViz {
                anchors.fill: parent
                atlas: canvas
                matches: comparison.activeGroup?.ids || []
            }

            DragHandler {
                target: null
                acceptedButtons: Qt.LeftButton
                onTranslationChanged: delta => canvas.orbit(delta.x, delta.y)
            }
            DragHandler {
                target: null
                acceptedButtons: Qt.RightButton
                onTranslationChanged: delta => canvas.pan(delta.x, delta.y)
            }
            WheelHandler {
                acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
                onWheel: event => canvas.dolly(event.angleDelta.y / 120)
            }
            TapHandler {
                onTapped: point => canvas.selectAt(point.position.x, point.position.y)
                onDoubleTapped: canvas.fit()
            }
        }

        Label {
            Layout.fillWidth: true
            visible: canvas.selected > 0
            textFormat: Text.PlainText
            elide: Text.ElideRight
            text: comparison.entries.find(entry => entry.id === canvas.selected)?.title || ""
        }
    }
}
