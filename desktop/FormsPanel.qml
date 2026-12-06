pragma ComponentBehavior: Bound
import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

// The forms builder: one point cloud, arranged as anatomy or as any form or answer. Every
// control applies at once and the points glide to their new places.
Rectangle {
    id: panel
    objectName: "formsPanel"
    required property var atlas
    signal closeRequested()
    readonly property bool isAnswer: atlas ? atlas.answerKeys().indexOf(state_.form) >= 0 : false
    readonly property var roles: atlas ? atlas.axisRoles(state_.form) : []
    readonly property var dims: atlas ? atlas.dimensions() : []
    property bool collapsed: false

    width: 224
    implicitHeight: Math.min(body.implicitHeight + header.height + 20, maxHeight)
    property real maxHeight: 640
    height: collapsed ? header.height + 12 : implicitHeight
    color: "#000000"
    border.width: 1
    border.color: Tokens.hairline
    radius: 3
    clip: true
    Behavior on height { enabled: !VizState.reducedMotion; NumberAnimation { duration: 220; easing.type: Easing.OutCubic } }

    // Everything the builder knows survives restarts.
    Settings {
        id: state_
        category: "Forms"
        property string form: "anatomy"
        property string lastLayout: "wheel"
        property real arrangement: 0
        property string axisA: ""
        property string orderA: "date"
        property string axisB: ""
        property string orderB: "count"
        property bool swap: false
        property bool counts: false
        property bool lines: true
        property bool threeD: false
        property bool tree: false
        property bool ownPeak: false
        property int keep: 24
        property string colourBy: "folder"
        property bool hideUnsorted: false
        property bool answersOpen: true
        property bool showsOpen: false
        property bool foldOpen: false
        property bool savedOpen: false
        property string saved: "[]"
    }

    function spec() {
        return {axisA: state_.axisA, orderA: state_.orderA, axisB: state_.axisB, orderB: state_.orderB,
                swap: state_.swap, counts: state_.counts, threeD: state_.threeD, tree: state_.tree,
                ownPeak: state_.ownPeak, keep: state_.keep}
    }
    function apply() {
        if (!atlas)
            return
        atlas.formSpec = spec()
        atlas.colourBy = state_.colourBy
        atlas.hideUnsorted = state_.hideUnsorted
        atlas.showGuides = state_.lines
        atlas.layoutForm = state_.form
        if (state_.form !== "anatomy")
            atlas.arrangement = state_.arrangement
    }
    // Picking a form resets its axes to the form's defaults, like the reference.
    function choose(form) {
        if (state_.form === form)
            return
        state_.axisA = ""
        state_.axisB = ""
        state_.swap = false
        state_.form = form
        if (form !== "anatomy") {
            state_.lastLayout = form
            if (state_.arrangement < 0.5)
                state_.arrangement = 1
        }
        apply()
    }
    function setOption(name, value) {
        state_[name] = value
        apply()
    }
    // Slides the arrangement over `ms` milliseconds (the tour uses it to show the blend).
    function glide(to, ms) {
        glideAnim.stop()
        glideAnim.from = state_.form === "anatomy" ? 0 : state_.arrangement
        glideAnim.to = to
        glideAnim.duration = ms
        glideAnim.start()
    }
    NumberAnimation {
        id: glideAnim
        target: panel
        property: "glideValue"
        easing.type: Easing.InOutSine
    }
    property real glideValue: 0
    onGlideValueChanged: {
        if (!glideAnim.running)
            return
        if (state_.form === "anatomy" && glideValue > 0.01) {
            state_.form = state_.lastLayout
            state_.arrangement = glideValue
            apply()
        } else if (state_.form !== "anatomy") {
            state_.arrangement = glideValue
            atlas.arrangement = glideValue
        }
    }
    function setAxis(which, key) {
        if (which === 0) state_.axisA = key
        else state_.axisB = key
        apply()
    }
    function axisValue(which) {
        const explicit = which === 0 ? state_.axisA : state_.axisB
        if (explicit.length)
            return explicit
        const defaults = atlas ? atlas.defaultAxes(state_.form) : []
        return defaults[which] || "none"
    }
    function savedTables() {
        try { return JSON.parse(state_.saved) } catch (e) { return [] }
    }
    function saveTable() {
        const list = savedTables()
        const dimName = key => (dims.find(d => d.key === key) || {label: key}).label
        list.unshift({name: formLabel(state_.form) + " · " + dimName(axisValue(0)) + " × " + dimName(axisValue(1)),
                      form: state_.form, spec: spec(), colourBy: state_.colourBy})
        state_.saved = JSON.stringify(list.slice(0, 20))
    }
    function loadTable(table) {
        state_.form = table.form
        state_.lastLayout = table.form
        state_.axisA = table.spec.axisA; state_.orderA = table.spec.orderA
        state_.axisB = table.spec.axisB; state_.orderB = table.spec.orderB
        state_.swap = table.spec.swap; state_.counts = table.spec.counts
        state_.threeD = table.spec.threeD; state_.tree = table.spec.tree
        state_.ownPeak = table.spec.ownPeak; state_.keep = table.spec.keep
        state_.colourBy = table.colourBy || "folder"
        state_.arrangement = 1
        apply()
    }
    function removeTable(index) {
        const list = savedTables()
        list.splice(index, 1)
        state_.saved = JSON.stringify(list)
    }
    function formLabel(key) {
        return ({anatomy: qsTr("Anatomy"), grid: qsTr("Grid"), ribbon: qsTr("Ribbon"), wheel: qsTr("Wheel"),
                 spheres: qsTr("Spheres"), shells: qsTr("Shells"), clusters: qsTr("Clusters"), folders: qsTr("Folders"),
                 stream: qsTr("Stream"), flow: qsTr("Flow"), chord: qsTr("Chord"), clock: qsTr("Clock"),
                 calendar: qsTr("Calendar"), returns: qsTr("Returns"), lifelines: qsTr("Lifelines"),
                 balance: qsTr("Balance"), waves: qsTr("Waves"), columns: qsTr("Columns"), bars: qsTr("Bars"),
                 ranks: qsTr("Ranks"), quiet: qsTr("Quiet")})[key] || key
    }

    Component.onCompleted: Qt.callLater(apply)
    onAtlasChanged: Qt.callLater(apply)
    Connections {
        target: panel.atlas
        // The arrangement slider and the atlas stay in step both ways.
        function onArrangementChanged() {
            if (panel.atlas.layoutForm !== "anatomy")
                state_.arrangement = panel.atlas.arrangement
        }
    }

    // ---- Small parts, styled like the reference: 11 px text, hairlines, white for "on" ----------

    component Caps: Label {
        font.pixelSize: 9
        font.letterSpacing: 0.9
        font.capitalization: Font.AllUppercase
        color: Tokens.muted
    }
    component Seg: AbstractButton {
        id: seg
        property bool on: false
        implicitHeight: 20
        Layout.fillWidth: true
        hoverEnabled: true
        focusPolicy: Qt.StrongFocus
        Accessible.name: text
        Accessible.checked: on
        background: Rectangle {
            radius: 2
            color: seg.on ? "#ffffff" : seg.hovered ? Tokens.faint : "transparent"
            border.width: seg.visualFocus ? 1 : 0
            border.color: "#ffffff"
            Behavior on color { enabled: !VizState.reducedMotion; ColorAnimation { duration: 160 } }
        }
        contentItem: Label {
            text: seg.text
            font.pixelSize: 11
            color: seg.on ? "#000000" : "#ffffff"
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
    }
    component Toggle: AbstractButton {
        id: tog
        property bool on: false
        signal flipped(bool value)
        implicitHeight: 18
        Layout.fillWidth: true
        hoverEnabled: true
        focusPolicy: Qt.StrongFocus
        Accessible.name: text
        Accessible.checked: on
        onClicked: flipped(!on)
        background: Rectangle { color: tog.hovered ? Tokens.faint : "transparent"; radius: 2 }
        contentItem: RowLayout {
            spacing: 6
            Label { text: tog.text; font.pixelSize: 11; color: "#ffffff"; Layout.fillWidth: true; elide: Text.ElideRight }
            Rectangle {
                implicitWidth: 18
                implicitHeight: 10
                radius: 1
                color: "transparent"
                border.width: 1
                border.color: tog.on || tog.visualFocus ? "#ffffff" : Tokens.muted
                Rectangle {
                    width: 6
                    height: 6
                    y: 2
                    x: tog.on ? parent.width - width - 2 : 2
                    color: tog.on ? "#ffffff" : Tokens.muted
                    Behavior on x { enabled: !VizState.reducedMotion; NumberAnimation { duration: 140 } }
                }
            }
        }
    }
    component Pick: ComboBox {
        id: pick
        implicitHeight: 20
        Layout.fillWidth: true
        font.pixelSize: 11
        background: Rectangle {
            color: pick.hovered ? Tokens.faint : "transparent"
            border.width: 1
            border.color: pick.visualFocus ? "#ffffff" : Tokens.hairline
            radius: 2
        }
        contentItem: Label {
            leftPadding: 6
            text: pick.displayText
            font.pixelSize: 11
            color: "#ffffff"
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
        }
        indicator: Label {
            x: pick.width - width - 6
            anchors.verticalCenter: parent.verticalCenter
            text: "⌄"
            font.pixelSize: 10
            color: Tokens.muted
        }
        delegate: ItemDelegate {
            id: option
            required property var modelData
            required property int index
            width: pick.width
            implicitHeight: 22
            highlighted: pick.highlightedIndex === index
            contentItem: Label {
                text: option.modelData[pick.textRole] ?? option.modelData
                font.pixelSize: 11
                color: option.highlighted ? "#000000" : "#ffffff"
                verticalAlignment: Text.AlignVCenter
            }
            background: Rectangle { color: option.highlighted ? "#ffffff" : "#000000" }
        }
        popup.background: Rectangle { color: "#000000"; border.color: Tokens.hairline; border.width: 1 }
    }
    component Section: AbstractButton {
        id: section
        property bool open: true
        property string hint: ""
        Layout.fillWidth: true
        Layout.topMargin: 6
        implicitHeight: hint.length ? 28 : 16
        hoverEnabled: true
        Accessible.name: text
        contentItem: ColumnLayout {
            spacing: 1
            RowLayout {
                Caps { text: section.text; Layout.fillWidth: true }
                Label { text: section.open ? "⌄" : "›"; font.pixelSize: 10; color: Tokens.muted }
            }
            Label {
                visible: section.hint.length > 0 && !section.open
                text: section.hint
                font.pixelSize: 10
                color: Tokens.muted
                elide: Text.ElideRight
                Layout.fillWidth: true
            }
        }
        background: Item {}
    }
    component Rule: Rectangle { Layout.fillWidth: true; implicitHeight: 1; color: Tokens.faint; Layout.topMargin: 4 }

    // ---- Header ----------------------------------------------------------------------------------

    RowLayout {
        id: header
        x: 10
        y: 8
        width: parent.width - 20
        height: 18
        Label {
            textFormat: Text.StyledText
            text: "<b>corpus</b>sight"
            font.pixelSize: 12
            color: "#ffffff"
            Layout.fillWidth: true
        }
        ToolButton {
            implicitWidth: 18; implicitHeight: 18; padding: 0
            Accessible.name: panel.collapsed ? qsTr("Expand forms") : qsTr("Collapse forms")
            onClicked: panel.collapsed = !panel.collapsed
            contentItem: Label { text: panel.collapsed ? "⌄" : "⌃"; font.pixelSize: 11; color: Tokens.muted; horizontalAlignment: Text.AlignHCenter }
            background: Item {}
        }
        ToolButton {
            implicitWidth: 18; implicitHeight: 18; padding: 0
            Accessible.name: qsTr("Close forms")
            onClicked: panel.closeRequested()
            contentItem: Label { text: "×"; font.pixelSize: 13; color: Tokens.muted; horizontalAlignment: Text.AlignHCenter }
            background: Item {}
        }
    }

    ScrollView {
        id: scroller
        visible: !panel.collapsed
        anchors.top: header.bottom
        anchors.topMargin: 6
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.leftMargin: 10
        anchors.rightMargin: 6
        anchors.bottomMargin: 8
        contentWidth: availableWidth
        clip: true
        ScrollBar.vertical.policy: ScrollBar.AsNeeded

        ColumnLayout {
            id: body
            width: scroller.availableWidth - 4
            spacing: 3

            Caps { text: qsTr("Arrangement") }
            RowLayout {
                spacing: 6
                Label { text: qsTr("Anatomy"); font.pixelSize: 11; color: state_.form === "anatomy" ? "#ffffff" : Tokens.muted }
                Slider {
                    id: arrangement
                    objectName: "arrangementSlider"
                    Layout.fillWidth: true
                    implicitHeight: 16
                    from: 0
                    to: 1
                    value: state_.form === "anatomy" ? 0 : state_.arrangement
                    Accessible.name: qsTr("Anatomy to layout")
                    onMoved: {
                        if (value > 0.01 && state_.form === "anatomy") {
                            state_.form = state_.lastLayout
                            state_.arrangement = value
                            panel.apply()
                        } else if (state_.form !== "anatomy") {
                            state_.arrangement = value
                            panel.atlas.arrangement = value
                        }
                    }
                    background: Rectangle {
                        x: arrangement.leftPadding
                        y: arrangement.topPadding + arrangement.availableHeight / 2 - 0.5
                        width: arrangement.availableWidth
                        height: 1
                        color: Tokens.hairline
                        Rectangle { width: arrangement.visualPosition * parent.width; height: 1; color: "#ffffff" }
                    }
                    handle: Rectangle {
                        x: arrangement.leftPadding + arrangement.visualPosition * (arrangement.availableWidth - width)
                        y: arrangement.topPadding + arrangement.availableHeight / 2 - height / 2
                        width: 7
                        height: 7
                        color: "#ffffff"
                        border.width: arrangement.visualFocus ? 2 : 0
                        border.color: "#ffffff"
                    }
                }
                Label { text: qsTr("Layout"); font.pixelSize: 11; font.weight: Font.Medium; color: state_.form !== "anatomy" ? "#ffffff" : Tokens.muted }
            }

            // The time window the forms are drawn from, with a way out.
            RowLayout {
                visible: VizState.periodLabel.length > 0 && VizState.periodStart > 0
                spacing: 4
                Label {
                    Layout.fillWidth: true
                    text: qsTr("Only %1, the charts' time window.").arg(VizState.periodLabel)
                    font.pixelSize: 10
                    color: Tokens.muted
                    wrapMode: Text.Wrap
                }
                AbstractButton {
                    implicitHeight: 16
                    Accessible.name: qsTr("Show everything")
                    onClicked: VizState.setPeriodPreset("all")
                    contentItem: Label { text: qsTr("Show all"); font.pixelSize: 10; color: "#ffffff"; font.underline: true }
                    background: Item {}
                }
            }
            Caps { text: qsTr("Form"); Layout.topMargin: 4 }
            GridLayout {
                Layout.fillWidth: true
                columns: 4
                columnSpacing: 2
                rowSpacing: 2
                Repeater {
                    model: ["grid", "ribbon", "wheel", "spheres", "shells", "clusters", "folders"]
                    Seg {
                        required property string modelData
                        text: panel.formLabel(modelData)
                        on: state_.form === modelData
                        onClicked: panel.choose(modelData)
                    }
                }
            }
            RowLayout {
                visible: state_.form === "clusters" || state_.form === "folders"
                spacing: 2
                Seg {
                    text: state_.form === "clusters" ? "2D" : qsTr("Boxes")
                    on: state_.form === "clusters" ? !state_.threeD : !state_.tree
                    onClicked: { if (state_.form === "clusters") state_.threeD = false; else state_.tree = false; panel.apply() }
                }
                Seg {
                    text: state_.form === "clusters" ? "3D" : qsTr("Tree")
                    on: state_.form === "clusters" ? state_.threeD : state_.tree
                    onClicked: { if (state_.form === "clusters") state_.threeD = true; else state_.tree = true; panel.apply() }
                }
            }
            // The question each form answers, and its answer from your record.
            Label {
                visible: state_.form !== "anatomy"
                Layout.fillWidth: true
                Layout.topMargin: 2
                text: panel.atlas ? panel.atlas.formQuestion : ""
                wrapMode: Text.Wrap
                font.pixelSize: 10
                color: Tokens.muted
            }
            Label {
                objectName: "formAnswer"
                visible: state_.form !== "anatomy"
                Layout.fillWidth: true
                text: panel.atlas ? panel.atlas.formAnswer : ""
                wrapMode: Text.Wrap
                font.pixelSize: 11
                color: "#ffffff"
            }
            RowLayout {
                spacing: 10
                Toggle { text: qsTr("Counts"); on: state_.counts; onFlipped: v => { state_.counts = v; panel.apply() } }
                Toggle { text: qsTr("Lines"); on: state_.lines; onFlipped: v => { state_.lines = v; panel.apply() } }
            }

            Rule {}
            Section {
                text: qsTr("Answers")
                hint: qsTr("Forms that answer a question")
                open: state_.answersOpen
                onClicked: state_.answersOpen = !state_.answersOpen
            }
            GridLayout {
                visible: state_.answersOpen
                Layout.fillWidth: true
                columns: 4
                columnSpacing: 2
                rowSpacing: 2
                Repeater {
                    model: panel.atlas ? panel.atlas.answerKeys() : []
                    Seg {
                        required property string modelData
                        text: panel.formLabel(modelData)
                        on: state_.form === modelData
                        onClicked: panel.choose(modelData)
                    }
                }
            }
            Toggle {
                visible: state_.form === "waves"
                text: qsTr("Each to its own peak")
                on: state_.ownPeak
                onFlipped: v => { state_.ownPeak = v; panel.apply() }
            }

            Rule { visible: state_.form !== "anatomy" }
            Caps { visible: state_.form !== "anatomy"; text: qsTr("Axes") }
            Repeater {
                model: state_.form === "anatomy" ? [] : [0, 1]
                ColumnLayout {
                    id: axisRow
                    required property int modelData
                    visible: (panel.roles[modelData] || "").length > 0
                    Layout.fillWidth: true
                    spacing: 2
                    RowLayout {
                        spacing: 4
                        Label { text: panel.roles[axisRow.modelData] || ""; font.pixelSize: 11; color: "#ffffff"; Layout.preferredWidth: 62; elide: Text.ElideRight }
                        Pick {
                            Accessible.name: panel.roles[axisRow.modelData] || qsTr("Axis")
                            model: panel.dims
                            textRole: "label"
                            valueRole: "key"
                            currentIndex: panel.dims.findIndex(d => d.key === panel.axisValue(axisRow.modelData))
                            onActivated: index => panel.setAxis(axisRow.modelData, panel.dims[index].key)
                        }
                    }
                    RowLayout {
                        spacing: 4
                        Label { text: qsTr("Order"); font.pixelSize: 11; color: Tokens.muted; Layout.preferredWidth: 62 }
                        Pick {
                            Accessible.name: qsTr("Order")
                            model: [qsTr("Date"), qsTr("Count"), qsTr("Name")]
                            readonly property var keys: ["date", "count", "name"]
                            currentIndex: keys.indexOf(axisRow.modelData === 0 ? state_.orderA : state_.orderB)
                            onActivated: index => {
                                if (axisRow.modelData === 0) state_.orderA = keys[index]; else state_.orderB = keys[index]
                                panel.apply()
                            }
                        }
                    }
                }
            }
            AbstractButton {
                visible: state_.form !== "anatomy"
                implicitHeight: 18
                text: qsTr("Swap")
                Accessible.name: qsTr("Swap the axes")
                onClicked: { state_.swap = !state_.swap; panel.apply() }
                contentItem: Label { text: qsTr("Swap") + (state_.swap ? "  ⇄" : ""); font.pixelSize: 11; color: "#ffffff" }
                background: Item {}
            }

            Rule {}
            Section {
                text: qsTr("What shows")
                hint: qsTr("Colour, unsorted and lines")
                open: state_.showsOpen
                onClicked: state_.showsOpen = !state_.showsOpen
            }
            ColumnLayout {
                visible: state_.showsOpen
                spacing: 2
                RowLayout {
                    spacing: 4
                    Label { text: qsTr("Colour"); font.pixelSize: 11; color: "#ffffff"; Layout.preferredWidth: 62 }
                    Pick {
                        Accessible.name: qsTr("Colour by")
                        model: [qsTr("Folder"), qsTr("The form's groups"), qsTr("Source"), qsTr("What it is"), qsTr("Project"), qsTr("Nothing")]
                        readonly property var keys: ["folder", "form", "source", "kind", "project", "none"]
                        currentIndex: keys.indexOf(state_.colourBy)
                        onActivated: index => { state_.colourBy = keys[index]; panel.apply() }
                    }
                }
                Toggle { text: qsTr("Hide unsorted"); on: state_.hideUnsorted; onFlipped: v => { state_.hideUnsorted = v; panel.apply() } }
            }

            Rule {}
            Section {
                text: qsTr("Merge and fold")
                hint: qsTr("Merge values or keep the largest")
                open: state_.foldOpen
                onClicked: state_.foldOpen = !state_.foldOpen
            }
            RowLayout {
                visible: state_.foldOpen
                spacing: 4
                Label { text: qsTr("Keep %1").arg(state_.keep); font.pixelSize: 11; color: "#ffffff"; Layout.preferredWidth: 62 }
                Slider {
                    Layout.fillWidth: true
                    from: 4; to: 60; stepSize: 1
                    value: state_.keep
                    Accessible.name: qsTr("Keep the largest values")
                    onMoved: { state_.keep = value; foldTimer.restart() }
                }
                Timer { id: foldTimer; interval: 250; onTriggered: panel.apply() }
            }

            Rule {}
            Section {
                text: qsTr("Saved tables")
                hint: panel.savedTables().length ? qsTr("%1 saved").arg(panel.savedTables().length) : qsTr("None saved yet")
                open: state_.savedOpen
                onClicked: state_.savedOpen = !state_.savedOpen
            }
            ColumnLayout {
                visible: state_.savedOpen
                spacing: 2
                AbstractButton {
                    enabled: state_.form !== "anatomy"
                    implicitHeight: 18
                    Accessible.name: qsTr("Save this table")
                    onClicked: panel.saveTable()
                    contentItem: Label { text: qsTr("+ Save this table"); font.pixelSize: 11; color: parent.enabled ? "#ffffff" : Tokens.muted }
                    background: Item {}
                }
                Repeater {
                    model: state_.savedOpen ? panel.savedTables() : []
                    RowLayout {
                        id: savedRow
                        required property var modelData
                        required property int index
                        spacing: 4
                        AbstractButton {
                            Layout.fillWidth: true
                            implicitHeight: 18
                            Accessible.name: savedRow.modelData.name
                            onClicked: panel.loadTable(savedRow.modelData)
                            contentItem: Label { text: savedRow.modelData.name; font.pixelSize: 11; color: "#ffffff"; elide: Text.ElideRight }
                            background: Item {}
                        }
                        AbstractButton {
                            implicitWidth: 14; implicitHeight: 18
                            Accessible.name: qsTr("Delete %1").arg(savedRow.modelData.name)
                            onClicked: panel.removeTable(savedRow.index)
                            contentItem: Label { text: "×"; font.pixelSize: 11; color: Tokens.muted }
                            background: Item {}
                        }
                    }
                }
            }
        }
    }
}
