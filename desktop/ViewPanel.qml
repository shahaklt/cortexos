pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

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
    // The atlas, for Motion: turning and its speed.
    property var atlas: null

    padding: 12
    font.pixelSize: 11
    background: Rectangle {
        color: panel.activeTheme.panel
        radius: 3
        border.width: 1
        border.color: panel.activeTheme.border
    }

    Settings {
        id: settings
        category: "CanvasViewPanel"
        property bool themeOpen: true
        property bool paletteOpen: true
        property bool formOpen: true
        property bool displayOpen: true
    }

    component SectionToggle: ToolButton {
        id: sectionToggle
        required property bool open
        required property string heading
        Layout.fillWidth: true
        Layout.topMargin: 8
        implicitHeight: 32
        padding: 0
        hoverEnabled: true
        Accessible.name: heading
        background: Rectangle {
            radius: 6
            color: sectionToggle.hovered || sectionToggle.visualFocus ? "#1a1a1a" : "transparent"
            border.width: sectionToggle.visualFocus ? 1 : 0
            border.color: panel.activeTheme.accent
        }
        contentItem: RowLayout {
            spacing: 8
            Label {
                text: sectionToggle.open ? "▾" : "▸"
                font.pixelSize: 12
                color: "#8c8c8c"
            }
            Label {
                Layout.fillWidth: true
                text: sectionToggle.heading
                font.pixelSize: 13
                font.weight: Font.Medium
                color: "#8c8c8c"
            }
        }
    }

    component FlatButton: Button {
        id: flatBtn
        implicitHeight: 32
        leftPadding: 12
        rightPadding: 12
        topPadding: 0
        bottomPadding: 0
        hoverEnabled: true
        background: Rectangle {
            radius: 6
            color: flatBtn.checked ? panel.activeTheme.accent
                : flatBtn.down ? "#1a1a1a"
                : flatBtn.hovered ? "#1a1a1a" : "#000000"
            border.width: 1
            border.color: flatBtn.checked || flatBtn.visualFocus
                ? panel.activeTheme.accent : panel.activeTheme.border
        }
        contentItem: Label {
            text: flatBtn.text
            font.pixelSize: 13
            font.weight: flatBtn.checked ? Font.Medium : Font.Normal
            color: flatBtn.checked ? "#000000" : "#ffffff"
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
    }

    ScrollView {
        anchors.fill: parent
        contentWidth: availableWidth
        clip: true

        ColumnLayout {
            width: panel.availableWidth
            spacing: 8

            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                Label {
                    Layout.fillWidth: true
                    text: qsTr("View")
                    font.pixelSize: 16
                    font.weight: Font.Medium
                    color: "#ffffff"
                }
                ToolButton {
                    id: closeBtn
                    implicitWidth: 32
                    implicitHeight: 32
                    padding: 0
                    hoverEnabled: true
                    Accessible.name: qsTr("Close View panel")
                    onClicked: panel.closeRequested()
                    background: Rectangle {
                        radius: 6
                        color: closeBtn.hovered ? "#1a1a1a" : "transparent"
                        border.width: closeBtn.visualFocus ? 1 : 0
                        border.color: panel.activeTheme.accent
                    }
                    contentItem: Label {
                        text: qsTr("×")
                        font.pixelSize: 16
                        color: "#8c8c8c"
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }
                }
            }

            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: panel.activeTheme.border
            }

            SectionToggle {
                open: settings.themeOpen
                heading: qsTr("Theme")
                onClicked: settings.themeOpen = !settings.themeOpen
            }
            GridLayout {
                Layout.fillWidth: true
                visible: settings.themeOpen
                columns: 2
                rowSpacing: 8
                columnSpacing: 8
                Repeater {
                    model: panel.themes
                    delegate: Button {
                        id: thumbnail
                        required property var modelData
                        required property int index
                        Layout.fillWidth: true
                        implicitWidth: 96
                        implicitHeight: 64
                        padding: 0
                        checkable: true
                        checked: panel.themeIndex === index
                        Accessible.name: modelData.name
                        onClicked: panel.themeEdited(index)
                        background: Rectangle {
                            radius: 6
                            color: thumbnail.modelData.background
                            border.width: thumbnail.checked || thumbnail.activeFocus ? 2 : 1
                            border.color: thumbnail.checked || thumbnail.activeFocus
                                ? thumbnail.modelData.accent : thumbnail.modelData.border
                        }
                        contentItem: Item {
                            Canvas {
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: 64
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
                                anchors.bottomMargin: 4
                                text: thumbnail.modelData.name
                                color: thumbnail.modelData.accent
                                font.pixelSize: 11
                            }
                        }
                    }
                }
            }

            SectionToggle {
                open: settings.paletteOpen
                heading: qsTr("Data colours")
                onClicked: settings.paletteOpen = !settings.paletteOpen
            }
            // Reduced motion: parks every animation (camera, inertia, filing, impulses, pulses,
            // staggers) on its resting state.
            CheckBox {
                objectName: "reducedMotion"
                Layout.fillWidth: true
                text: qsTr("Reduce motion")
                checked: VizState.reducedMotion
                onToggled: VizState.reducedMotion = checked
            }
            // Motion: the brain and the 3D forms turn slowly on their own.
            Label {
                text: qsTr("MOTION")
                font.pixelSize: 9
                font.letterSpacing: 0.9
                color: "#8c8c8c"
                Layout.topMargin: 4
            }
            CheckBox {
                objectName: "turning"
                Layout.fillWidth: true
                text: qsTr("Turning")
                enabled: !!panel.atlas && !VizState.reducedMotion
                checked: !!panel.atlas && panel.atlas.turning
                onToggled: if (panel.atlas) panel.atlas.turning = checked
            }
            RowLayout {
                Layout.fillWidth: true
                enabled: !!panel.atlas && panel.atlas.turning
                Label { text: qsTr("Speed"); color: "#8c8c8c" }
                Slider {
                    Layout.fillWidth: true
                    from: 0.25
                    to: 4
                    value: panel.atlas ? panel.atlas.turnSpeed : 1
                    Accessible.name: qsTr("Turning speed")
                    onMoved: if (panel.atlas) panel.atlas.turnSpeed = value
                }
                Label { text: panel.atlas ? Math.round(panel.atlas.turnSpeed * 100) + "%" : ""; color: "#8c8c8c" }
            }

            // The palette wheel: hover previews across the app, leaving reverts, click applies.
            PaletteWheel {
                Layout.fillWidth: true
                Layout.preferredHeight: 360
                visible: settings.paletteOpen
            }

            SectionToggle {
                open: settings.formOpen
                heading: qsTr("Form")
                onClicked: settings.formOpen = !settings.formOpen
            }
            RowLayout {
                Layout.fillWidth: true
                visible: settings.formOpen
                spacing: 8
                FlatButton {
                    Layout.fillWidth: true
                    text: qsTr("Anatomy")
                    checkable: true
                    checked: panel.appearance.form === "anatomy"
                    onClicked: panel.appearanceEdited({form: "anatomy"})
                }
                FlatButton {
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

            SectionToggle {
                open: settings.displayOpen
                heading: qsTr("Display")
                onClicked: settings.displayOpen = !settings.displayOpen
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                rowSpacing: 8
                columnSpacing: 12
                visible: settings.displayOpen
                Label { text: qsTr("Labels"); color: "#8c8c8c"; font.pixelSize: 13 }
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
                Label { text: qsTr("Brightness"); color: "#8c8c8c"; font.pixelSize: 13 }
                Slider {
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Brightness")
                    from: 0.25
                    to: 1.75
                    stepSize: 0.05
                    value: panel.appearance.brightness
                    onMoved: panel.appearanceEdited({brightness: Math.round(value * 100) / 100})
                }
                Label { text: qsTr("Quality"); color: "#8c8c8c"; font.pixelSize: 13 }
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

            Rectangle {
                Layout.fillWidth: true
                Layout.topMargin: 8
                height: 1
                color: panel.activeTheme.border
            }

            Switch {
                Layout.fillWidth: true
                text: qsTr("Split canvas")
                checked: panel.split
                onClicked: panel.splitEdited(checked)
            }
            FlatButton {
                Layout.fillWidth: true
                text: qsTr("Table builder")
                onClicked: panel.tableRequested()
            }
            FlatButton {
                Layout.fillWidth: true
                text: qsTr("Walkthrough")
                onClicked: panel.walkthroughRequested()
            }
            FlatButton {
                Layout.fillWidth: true
                visible: panel.demoAvailable
                text: qsTr("Demo record")
                onClicked: panel.demoRequested()
            }
            FlatButton {
                Layout.fillWidth: true
                Layout.topMargin: 4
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
