pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: panel
    required property var appearance
    required property bool split
    required property bool demoAvailable
    signal walkthroughRequested()
    signal demoRequested()
    signal splitEdited(bool enabled)
    signal appearanceEdited(var patch)
    signal tableRequested()
    signal closeRequested()

    padding: 14
    background: Rectangle {
        color: "#1a202c"
        Rectangle {
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: 1
            color: "#303a4b"
        }
    }

    Settings {
        id: settings
        category: "CanvasViewPanel"
        property bool paletteOpen: true
        property bool formOpen: true
        property bool displayOpen: true
    }

    ScrollView {
        anchors.fill: parent
        contentWidth: availableWidth
        clip: true

        ColumnLayout {
            width: panel.availableWidth
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                Label {
                    Layout.fillWidth: true
                    text: qsTr("View")
                    font.pixelSize: 17
                    font.weight: Font.DemiBold
                }
                ToolButton {
                    text: qsTr("×")
                    Accessible.name: qsTr("Close View panel")
                    onClicked: panel.closeRequested()
                }
            }
            ToolButton {
                Layout.fillWidth: true
                text: (settings.paletteOpen ? "▾  " : "▸  ") + qsTr("Data colours")
                onClicked: settings.paletteOpen = !settings.paletteOpen
            }
            Flow {
                Layout.fillWidth: true
                visible: settings.paletteOpen
                spacing: 4
                Repeater {
                    model: ["Default", "Lava", "Ocean", "Forest", "Aurora", "Mono", "Sunset"]
                    delegate: Button {
                        required property string modelData
                        text: modelData
                        checkable: true
                        checked: recordBackend.dataPalette === modelData
                        onClicked: recordBackend.dataPalette = modelData
                    }
                }
            }
            ToolButton {
                Layout.fillWidth: true
                text: (settings.formOpen ? "▾  " : "▸  ") + qsTr("Form")
                Accessible.name: qsTr("Form")
                onClicked: settings.formOpen = !settings.formOpen
            }
            RowLayout {
                Layout.fillWidth: true
                visible: settings.formOpen
                Button {
                    Layout.fillWidth: true
                    text: qsTr("Anatomy")
                    checkable: true
                    checked: panel.appearance.form === "anatomy"
                    onClicked: panel.appearanceEdited({form: "anatomy"})
                }
                Button {
                    Layout.fillWidth: true
                    text: qsTr("Layout")
                    checkable: true
                    checked: panel.appearance.form === "layout"
                    onClicked: panel.appearanceEdited({form: "layout"})
                }
            }
            ComboBox {
                Layout.fillWidth: true
                visible: settings.formOpen && panel.appearance.form === "layout"
                Accessible.name: qsTr("Layout")
                textRole: "label"
                valueRole: "key"
                model: [{label: qsTr("Spheres"), key: "spheres"}, {label: qsTr("Folder tree"), key: "tree"}]
                currentIndex: indexOfValue(panel.appearance.layout)
                onActivated: panel.appearanceEdited({layout: currentValue})
            }
            ToolButton {
                Layout.fillWidth: true
                text: (settings.displayOpen ? "▾  " : "▸  ") + qsTr("Display")
                Accessible.name: qsTr("Display")
                onClicked: settings.displayOpen = !settings.displayOpen
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                visible: settings.displayOpen
                Label { text: qsTr("Labels") }
                ComboBox {
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Labels")
                    textRole: "label"
                    valueRole: "key"
                    model: [{label: qsTr("Off"), key: "off"}, {label: qsTr("Hover"), key: "hover"},
                            {label: qsTr("Always"), key: "always"}]
                    currentIndex: indexOfValue(panel.appearance.labels)
                    onActivated: panel.appearanceEdited({labels: currentValue})
                }
                Label { text: qsTr("Brightness") }
                Slider {
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Brightness")
                    from: 0.25
                    to: 1.75
                    stepSize: 0.05
                    value: panel.appearance.brightness
                    onMoved: panel.appearanceEdited({brightness: Math.round(value * 100) / 100})
                }
                Label { text: qsTr("Quality") }
                Slider {
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Quality")
                    from: 1
                    to: 3
                    stepSize: 1
                    snapMode: Slider.SnapAlways
                    value: panel.appearance.quality
                    onMoved: panel.appearanceEdited({quality: Math.round(value)})
                }
            }
            Switch {
                text: qsTr("Split canvas")
                checked: panel.split
                onClicked: panel.splitEdited(checked)
            }
            Button {
                Layout.fillWidth: true
                text: qsTr("Table builder")
                onClicked: panel.tableRequested()
            }
            Button {
                Layout.fillWidth: true
                text: qsTr("Walkthrough")
                onClicked: panel.walkthroughRequested()
            }
            Button {
                Layout.fillWidth: true
                visible: panel.demoAvailable
                text: qsTr("Demo record")
                onClicked: panel.demoRequested()
            }
            Button {
                Layout.fillWidth: true
                text: qsTr("Reset display settings")
                onClicked: panel.appearanceEdited({form: "anatomy", layout: "spheres", labels: "hover", brightness: 1, quality: 3})
            }
        }
    }
}
