pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: panel
    required property var appearance
    required property var themes
    required property int themeIndex
    required property var activeTheme
    signal themeEdited(int index)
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
        color: panel.activeTheme.panel
        Rectangle {
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: 1
            color: panel.activeTheme.border
        }
    }

    Settings {
        id: settings
        category: "CanvasViewPanel"
        property bool themeOpen: true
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
                text: (settings.themeOpen ? "▾  " : "▸  ") + qsTr("Theme")
                onClicked: settings.themeOpen = !settings.themeOpen
            }
            GridLayout {
                Layout.fillWidth: true
                visible: settings.themeOpen
                columns: 2
                Repeater {
                    model: panel.themes
                    delegate: Button {
                        id: thumbnail
                        required property var modelData
                        required property int index
                        implicitWidth: 96
                        implicitHeight: 64
                        padding: 0
                        checkable: true
                        checked: panel.themeIndex === index
                        Accessible.name: modelData.name
                        onClicked: panel.themeEdited(index)
                        background: Rectangle {
                            color: thumbnail.modelData.background
                            border.width: thumbnail.checked || thumbnail.activeFocus ? 2 : 1
                            border.color: thumbnail.checked || thumbnail.activeFocus
                                ? thumbnail.modelData.accent : thumbnail.modelData.border
                        }
                        contentItem: Item {
                            Canvas {
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: 66
                                height: 40
                                onPaint: {
                                    const ctx = getContext("2d")
                                    ctx.clearRect(0, 0, width, height)
                                    ctx.fillStyle = thumbnail.modelData.accent.toString()
                                    for (let side = 0; side < 2; ++side) {
                                        for (let row = 0; row < 9; ++row) {
                                            for (let column = 0; column < 10; ++column) {
                                                const x = column - 4.5
                                                const y = row - 4
                                                if (x * x / 23 + y * y / 18 > 1)
                                                    continue
                                                ctx.globalAlpha = 0.44 + ((row * 7 + column * 3 + side) % 6) / 12
                                                ctx.fillRect(3 + side * 31 + column * 2.9, 6 + row * 3.1, 1.5, 1.5)
                                            }
                                        }
                                    }
                                }
                            }
                            Label {
                                anchors.horizontalCenter: parent.horizontalCenter
                                anchors.bottom: parent.bottom
                                anchors.bottomMargin: 5
                                text: thumbnail.modelData.name
                                color: thumbnail.modelData.accent
                                font.pixelSize: 11
                            }
                        }
                    }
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
                onClicked: {
                    panel.themeEdited(0)
                    recordBackend.dataPalette = "Default"
                    panel.appearanceEdited({form: "anatomy", layout: "spheres", labels: "hover", brightness: 1, quality: 3})
                }
            }
        }
    }
}
