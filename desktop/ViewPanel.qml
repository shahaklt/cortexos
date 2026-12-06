pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import QtQuick.Layouts
import CortexOS

Pane {
    id: panel
    required property var appearance
    required property var themes
    required property int themeIndex
    required property var activeTheme
    signal themeEdited(int index)
    // The last theme is the user's own: {name, background, panel, border, accent}.
    signal customThemeEdited(var theme)
    signal screenshotRequested()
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
        property bool anatomyOpen: true
        // {name: {system: colour}}: the user's anatomy colour schemes.
        property string customSchemes: "{}"
        // [{name, camera, opacity, colours, pointSize}]: saved views.
        property string savedViews: "[]"
    }

    function parsed(text, fallback) {
        try {
            const value = JSON.parse(text)
            return value === null || typeof value !== "object" ? fallback : value
        } catch (error) {
            return fallback
        }
    }

    // Anatomy colour schemes. Chrome is the white default; the others colour each system.
    readonly property var builtInSchemes: ({
        "Chrome": {},
        "Clinical": {cortex: "#f4b6c2", deep: "#e48aa0", cerebellum: "#eaa0b0", brainstem: "#d9879b",
                     cord: "#f6e7a1", ganglia: "#f2cf5b", nerves: "#f7d35c", bone: "#e9e1cc"},
        "Neon": {cortex: "#6ef3ff", deep: "#b07bff", cerebellum: "#78ffb4", brainstem: "#ff7be6",
                 cord: "#fff27a", ganglia: "#ffb37a", nerves: "#ff52d9", bone: "#5b6b85"},
        "Thermal": {cortex: "#ffd166", deep: "#ff9f43", cerebellum: "#ffb35c", brainstem: "#ff6b3d",
                    cord: "#ff4d5e", ganglia: "#ff7a45", nerves: "#ff3d7f", bone: "#6b3f4f"},
        "Ice": {cortex: "#e0f4ff", deep: "#a9d6ff", cerebellum: "#c6e5ff", brainstem: "#8fc3ff",
                cord: "#7db3ff", ganglia: "#98c7ff", nerves: "#6ea6ff", bone: "#4a617c"},
        "Nerves": {cortex: "#8c8c8c", deep: "#8c8c8c", cerebellum: "#8c8c8c", brainstem: "#ffe27a",
                   cord: "#ffe27a", ganglia: "#ffc94d", nerves: "#ffd84d", bone: "#5c5c5c"}
    })
    readonly property var customSchemes: parsed(settings.customSchemes, {})
    readonly property var schemeNames: Object.keys(builtInSchemes).concat(
        Object.keys(customSchemes).filter(name => !(name in builtInSchemes)).sort())
    function schemeColours(name) {
        return name in builtInSchemes ? builtInSchemes[name] : (customSchemes[name] || {})
    }
    function sameColours(a, b) {
        const keys = new Set(Object.keys(a).concat(Object.keys(b)))
        for (const key of keys) {
            if (String(a[key] || "").toLowerCase() !== String(b[key] || "").toLowerCase())
                return false
        }
        return true
    }
    // The scheme the atlas shows now, or "" when its colours were edited.
    readonly property string currentScheme: {
        if (!atlas)
            return ""
        const colours = atlas.systemColours
        return schemeNames.find(name => sameColours(schemeColours(name), colours)) || ""
    }
    readonly property var savedViews: parsed(settings.savedViews, [])

    function setSystem(property, key, value) {
        if (!atlas)
            return
        const map = Object.assign({}, atlas[property])
        map[key] = value
        atlas[property] = map
    }

    ColorDialog {
        id: colourDialog
        property var apply: null
        title: qsTr("Choose a colour")
        onAccepted: if (apply) apply(selectedColor.toString())
    }
    function pickColour(current, apply) {
        colourDialog.selectedColor = current
        colourDialog.apply = apply
        colourDialog.open()
    }

    component Swatch: Button {
        id: swatch
        required property color swatchColour
        implicitWidth: 24
        implicitHeight: 24
        padding: 0
        hoverEnabled: true
        background: Rectangle {
            radius: 4
            color: swatch.swatchColour
            border.width: swatch.hovered || swatch.visualFocus ? 2 : 1
            border.color: swatch.hovered || swatch.visualFocus ? panel.activeTheme.accent : panel.activeTheme.border
        }
        contentItem: Item {}
    }

    component Caption: Label {
        font.pixelSize: 9
        font.letterSpacing: 0.9
        color: "#8c8c8c"
        Layout.topMargin: 4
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

            // The custom theme's four colours, when it is the one in use.
            RowLayout {
                Layout.fillWidth: true
                visible: settings.themeOpen && panel.themeIndex === panel.themes.length - 1
                spacing: 6
                Repeater {
                    model: [{key: "background", label: qsTr("Background")}, {key: "panel", label: qsTr("Panels")},
                            {key: "border", label: qsTr("Borders")}, {key: "accent", label: qsTr("Accent")}]
                    delegate: ColumnLayout {
                        id: themePart
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: 2
                        Swatch {
                            Layout.alignment: Qt.AlignHCenter
                            swatchColour: panel.activeTheme[themePart.modelData.key]
                            Accessible.name: themePart.modelData.label
                            onClicked: panel.pickColour(swatchColour, colour => {
                                const theme = Object.assign({}, panel.activeTheme)
                                theme[themePart.modelData.key] = colour
                                panel.customThemeEdited(theme)
                            })
                        }
                        Label {
                            Layout.alignment: Qt.AlignHCenter
                            text: themePart.modelData.label
                            font.pixelSize: 9
                            color: "#8c8c8c"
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

            // Custom data palettes: start from the palette in use, recolour any of its twelve
            // stops, save under a new name. Saved palettes join the list above.
            ColumnLayout {
                id: paletteEditor
                Layout.fillWidth: true
                visible: settings.paletteOpen
                spacing: 6
                property bool editing: false
                property var draft: []
                property string status: ""
                function begin() {
                    draft = Palettes.stops(Palettes.active).map(colour => colour.toString())
                    paletteName.text = Palettes.isCustom(Palettes.active) ? Palettes.active : Palettes.active + " " + qsTr("copy")
                    status = ""
                    editing = true
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 6
                    FlatButton {
                        Layout.fillWidth: true
                        text: paletteEditor.editing ? qsTr("Close editor") : qsTr("Edit colours")
                        onClicked: paletteEditor.editing ? paletteEditor.editing = false : paletteEditor.begin()
                    }
                    FlatButton {
                        visible: Palettes.isCustom(Palettes.active) && !paletteEditor.editing
                        text: qsTr("Delete")
                        onClicked: Palettes.removeCustom(Palettes.active)
                    }
                }
                GridLayout {
                    visible: paletteEditor.editing
                    columns: 6
                    rowSpacing: 6
                    columnSpacing: 6
                    Repeater {
                        model: paletteEditor.draft
                        delegate: Swatch {
                            required property string modelData
                            required property int index
                            swatchColour: modelData
                            Accessible.name: qsTr("Colour %1 (%2)").arg(index + 1).arg(Palettes.roles[index] || "")
                            onClicked: panel.pickColour(modelData, colour => {
                                const next = paletteEditor.draft.slice()
                                next[index] = colour
                                paletteEditor.draft = next
                            })
                        }
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    visible: paletteEditor.editing
                    spacing: 6
                    TextField {
                        id: paletteName
                        Layout.fillWidth: true
                        maximumLength: 40
                        placeholderText: qsTr("Palette name")
                        Accessible.name: qsTr("Palette name")
                    }
                    FlatButton {
                        text: qsTr("Save")
                        enabled: paletteName.text.trim().length > 0
                        onClicked: {
                            const name = paletteName.text.trim()
                            if (Palettes.saveCustom(name, paletteEditor.draft)) {
                                Palettes.active = name
                                paletteEditor.editing = false
                            } else {
                                paletteEditor.status = qsTr("A built-in palette already has that name.")
                            }
                        }
                    }
                }
                Label {
                    visible: paletteEditor.status.length > 0
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                    text: paletteEditor.status
                    color: "#8c8c8c"
                }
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

            SectionToggle {
                open: settings.anatomyOpen
                heading: qsTr("Anatomy")
                onClicked: settings.anatomyOpen = !settings.anatomyOpen
            }
            ColumnLayout {
                id: anatomy
                Layout.fillWidth: true
                visible: settings.anatomyOpen && !!panel.atlas
                spacing: 6

                Caption { text: qsTr("CAMERA") }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    FlatButton { text: qsTr("Whole body"); onClicked: panel.atlas.showBody() }
                    FlatButton { text: qsTr("Brain"); onClicked: panel.atlas.fit() }
                    Repeater {
                        model: [{key: "front", label: qsTr("Front")}, {key: "left", label: qsTr("Left")},
                                {key: "right", label: qsTr("Right")}, {key: "back", label: qsTr("Back")},
                                {key: "top", label: qsTr("Top")}]
                        delegate: FlatButton {
                            required property var modelData
                            text: modelData.label
                            onClicked: panel.atlas.lookFrom(modelData.key)
                        }
                    }
                }

                Caption { text: qsTr("COLOUR SCHEME") }
                ComboBox {
                    id: schemeBox
                    Layout.fillWidth: true
                    Accessible.name: qsTr("Anatomy colour scheme")
                    model: panel.schemeNames
                    currentIndex: panel.schemeNames.indexOf(panel.currentScheme)
                    displayText: panel.currentScheme || qsTr("Edited (not saved)")
                    onActivated: index => panel.atlas.systemColours = Object.assign({}, panel.schemeColours(panel.schemeNames[index]))
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 6
                    TextField {
                        id: schemeName
                        Layout.fillWidth: true
                        maximumLength: 40
                        placeholderText: qsTr("Save scheme as…")
                        Accessible.name: qsTr("Scheme name")
                    }
                    FlatButton {
                        text: qsTr("Save")
                        enabled: schemeName.text.trim().length > 0 && !(schemeName.text.trim() in panel.builtInSchemes)
                        onClicked: {
                            const all = Object.assign({}, panel.customSchemes)
                            all[schemeName.text.trim()] = Object.assign({}, panel.atlas.systemColours)
                            settings.customSchemes = JSON.stringify(all)
                            schemeName.text = ""
                        }
                    }
                    FlatButton {
                        visible: panel.currentScheme in panel.customSchemes && !(panel.currentScheme in panel.builtInSchemes)
                        text: qsTr("Delete")
                        onClicked: {
                            const all = Object.assign({}, panel.customSchemes)
                            delete all[panel.currentScheme]
                            settings.customSchemes = JSON.stringify(all)
                        }
                    }
                }

                Caption { text: qsTr("SYSTEMS") }
                Repeater {
                    model: panel.atlas ? panel.atlas.systems : []
                    delegate: RowLayout {
                        id: systemRow
                        required property var modelData
                        readonly property real strength: {
                            const value = panel.atlas ? panel.atlas.systemOpacity[modelData.key] : undefined
                            return value === undefined ? 1 : Number(value)
                        }
                        readonly property color colour: {
                            const value = panel.atlas ? panel.atlas.systemColours[modelData.key] : undefined
                            return value ? value : "#ffffff"
                        }
                        Layout.fillWidth: true
                        spacing: 4
                        CheckBox {
                            checked: systemRow.strength > 0
                            Accessible.name: qsTr("Show %1").arg(systemRow.modelData.name)
                            onToggled: panel.setSystem("systemOpacity", systemRow.modelData.key, checked ? 1 : 0)
                        }
                        Swatch {
                            swatchColour: systemRow.colour
                            Accessible.name: qsTr("%1 colour").arg(systemRow.modelData.name)
                            onClicked: panel.pickColour(systemRow.colour,
                                colour => panel.setSystem("systemColours", systemRow.modelData.key, colour))
                        }
                        Label {
                            Layout.fillWidth: true
                            text: systemRow.modelData.name
                            elide: Text.ElideRight
                            color: systemRow.strength > 0 ? "#ffffff" : "#8c8c8c"
                        }
                        Slider {
                            Layout.preferredWidth: 72
                            from: 0
                            to: 2
                            stepSize: 0.05
                            value: systemRow.strength
                            Accessible.name: qsTr("%1 opacity").arg(systemRow.modelData.name)
                            onMoved: panel.setSystem("systemOpacity", systemRow.modelData.key, Math.round(value * 100) / 100)
                        }
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Label { text: qsTr("Point size"); color: "#8c8c8c" }
                    Slider {
                        Layout.fillWidth: true
                        from: 0.5
                        to: 4
                        stepSize: 0.1
                        value: panel.atlas ? panel.atlas.pointSize : 1.3
                        Accessible.name: qsTr("Point size")
                        onMoved: panel.atlas.pointSize = value
                    }
                }
                CheckBox {
                    Layout.fillWidth: true
                    text: qsTr("Signals along the nerves")
                    enabled: !VizState.reducedMotion
                    checked: !!panel.atlas && panel.atlas.impulses
                    onToggled: panel.atlas.impulses = checked
                }
                FlatButton {
                    Layout.fillWidth: true
                    text: qsTr("Reset anatomy")
                    onClicked: {
                        panel.atlas.systemOpacity = {}
                        panel.atlas.systemColours = {}
                        panel.atlas.pointSize = 1.3
                        panel.atlas.impulses = true
                    }
                }

                // Saved views: the camera and the anatomy look together, under a name.
                Caption { text: qsTr("SAVED VIEWS") }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 6
                    TextField {
                        id: viewName
                        Layout.fillWidth: true
                        maximumLength: 40
                        placeholderText: qsTr("Name this view")
                        Accessible.name: qsTr("View name")
                    }
                    FlatButton {
                        text: qsTr("Save")
                        enabled: viewName.text.trim().length > 0
                        onClicked: {
                            const name = viewName.text.trim()
                            const views = panel.savedViews.filter(view => view.name !== name)
                            views.push({name: name, camera: panel.atlas.camera(),
                                        opacity: Object.assign({}, panel.atlas.systemOpacity),
                                        colours: Object.assign({}, panel.atlas.systemColours),
                                        pointSize: panel.atlas.pointSize})
                            settings.savedViews = JSON.stringify(views)
                            viewName.text = ""
                        }
                    }
                }
                Repeater {
                    model: panel.savedViews
                    delegate: RowLayout {
                        id: savedView
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: 6
                        FlatButton {
                            Layout.fillWidth: true
                            text: savedView.modelData.name
                            onClicked: {
                                const view = savedView.modelData
                                panel.atlas.systemOpacity = view.opacity || {}
                                panel.atlas.systemColours = view.colours || {}
                                if (view.pointSize)
                                    panel.atlas.pointSize = view.pointSize
                                panel.atlas.setCamera(view.camera || {})
                            }
                        }
                        FlatButton {
                            text: qsTr("×")
                            Accessible.name: qsTr("Delete view %1").arg(savedView.modelData.name)
                            onClicked: settings.savedViews = JSON.stringify(
                                panel.savedViews.filter(view => view.name !== savedView.modelData.name))
                        }
                    }
                }
                FlatButton {
                    Layout.fillWidth: true
                    Layout.topMargin: 4
                    text: qsTr("Save picture (Ctrl+Shift+S)")
                    onClicked: panel.screenshotRequested()
                }
                Label {
                    Layout.fillWidth: true
                    Layout.topMargin: 4
                    wrapMode: Text.WordWrap
                    color: "#8c8c8c"
                    font.pixelSize: 10
                    text: qsTr("Keys: W whole body · F brain · 1–6 front, left, right, back, top, bottom · B focus · N neurons · I signals · [ ] point size · V this panel")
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
