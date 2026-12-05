pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

// Lab: author tables and waves over a saved space. Each space keeps its own named analyses; the
// preview follows the global period, and saving stores only the definition, never data.
Dialog {
    id: lab
    title: qsTr("Lab")
    anchors.centerIn: parent
    width: Math.min(1080, parent.width - 48)
    height: Math.min(720, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle { color: "#0a0a0a"; border.width: 1; border.color: "#262626"; radius: 8 }

    property var spaces: []
    property var items: []
    property int spaceId: 0
    property string kind: "table"
    property var tableResult: null
    property var wavesReport: null
    property var chosenTags: []
    property bool previewPending: false
    property string status: ""
    readonly property var properties: ["time", "folder", "project", "source", "tag", "type", "tier"]
    readonly property var charts: ["grid", "heat", "dot", "bar", "stacked", "list"]

    function definition() {
        return kind === "table"
            ? { x: xAxis.currentText, y: yAxis.currentText, chart: chart.currentText }
            : { tags: chosenTags, log: logScale.checked, smoothing: Math.round(smoothing.value) }
    }
    function preview() {
        if (kind === "table") {
            previewPending = true
            recordBackend.table({ action: "preview", definition: definition(),
                                  period: { from: VizState.periodStart, to: VizState.periodEnd } })
        } else {
            recordBackend.loadWaves(365)
        }
    }
    function reloadItems() { if (spaceId > 0) recordBackend.lab({ action: "list", space_id: spaceId }) }
    // Waves shows only the tags chosen for this wave.
    function filteredWaves() {
        if (!wavesReport)
            return ({})
        return Object.assign({}, wavesReport, { series: wavesReport.series.filter(s => chosenTags.indexOf(s.id) >= 0) })
    }

    onOpened: { recordBackend.space({ action: "list" }); preview() }
    Connections {
        target: VizState
        enabled: lab.visible
        function onPeriodChanged() { lab.preview() }
    }
    Connections {
        target: recordBackend
        enabled: lab.visible
        function onSpaceReady(action, response) {
            if (action !== "list")
                return
            lab.spaces = response.spaces
            if (lab.spaceId === 0 && lab.spaces.length) {
                const active = lab.spaces.find(space => space.active)
                lab.spaceId = (active || lab.spaces[0]).id
            }
            lab.reloadItems()
        }
        function onTableReady(action, response) {
            if (lab.previewPending && action === "preview") {
                lab.previewPending = false
                lab.tableResult = response
            }
        }
        function onWavesReady(data) {
            lab.wavesReport = data
            if (lab.chosenTags.length === 0)
                lab.chosenTags = data.series.slice(0, 4).map(s => s.id)
        }
        function onLabReady(action, response) {
            if (action === "list") {
                lab.items = response.items
            } else if (action === "save") {
                lab.status = qsTr("Saved %1").arg(response.name)
                lab.reloadItems()
            } else if (action === "delete") {
                lab.reloadItems()
            } else if (action === "open") {
                const d = response.definition
                lab.kind = response.kind
                name.text = response.name
                if (response.kind === "table") {
                    xAxis.currentIndex = lab.properties.indexOf(d.x)
                    yAxis.currentIndex = lab.properties.indexOf(d.y)
                    chart.currentIndex = lab.charts.indexOf(d.chart)
                } else {
                    lab.chosenTags = d.tags
                    logScale.checked = d.log === true
                    smoothing.value = d.smoothing
                }
                lab.preview()
            }
        }
        function onLabFailed(reason) { lab.status = reason }
    }

    contentItem: RowLayout {
        spacing: 20

        ColumnLayout {
            Layout.preferredWidth: 240
            Layout.fillHeight: true
            spacing: 8
            MonoLabel { text: qsTr("Space"); color: Tokens.ink }
            ComboBox {
                Layout.fillWidth: true
                model: lab.spaces
                textRole: "name"
                valueRole: "id"
                currentIndex: lab.spaces.findIndex(space => space.id === lab.spaceId)
                onActivated: { lab.spaceId = currentValue; lab.reloadItems() }
            }
            MonoLabel {
                visible: lab.spaces.length === 0
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                small: true
                text: qsTr("Save a space first; Lab keeps its analyses inside one.")
            }
            MonoLabel { text: qsTr("Saved here"); color: Tokens.ink; Layout.topMargin: 8 }
            ListView {
                id: saved
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                model: lab.items
                delegate: RowLayout {
                    required property var modelData
                    width: saved.width
                    MonoLabel { text: modelData.kind; small: true; Layout.preferredWidth: 44 }
                    Text {
                        Layout.fillWidth: true
                        text: modelData.name
                        color: Tokens.ink
                        font.family: Tokens.prose
                        font.pixelSize: 13
                        elide: Text.ElideRight
                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor
                                    onClicked: recordBackend.lab({ action: "open", space_id: lab.spaceId, id: modelData.id }) }
                    }
                    MonoLabel {
                        text: qsTr("Delete")
                        small: true
                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor
                                    onClicked: recordBackend.lab({ action: "delete", space_id: lab.spaceId, id: modelData.id }) }
                    }
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            RowLayout {
                Layout.fillWidth: true
                Repeater {
                    model: ["table", "wave"]
                    delegate: Button {
                        required property string modelData
                        text: modelData === "table" ? qsTr("Table") : qsTr("Wave")
                        checkable: true
                        checked: lab.kind === modelData
                        onClicked: { lab.kind = modelData; lab.preview() }
                    }
                }
                Item { Layout.fillWidth: true }
                TextField { id: name; placeholderText: qsTr("Name"); Layout.preferredWidth: 200 }
                Button {
                    text: qsTr("Save to space")
                    enabled: lab.spaceId > 0 && name.text.trim().length > 0 && (lab.kind === "table" || lab.chosenTags.length > 0)
                    onClicked: recordBackend.lab({ action: "save", space_id: lab.spaceId, kind: lab.kind,
                                                   name: name.text, definition: lab.definition() })
                }
            }

            RowLayout {
                visible: lab.kind === "table"
                MonoLabel { text: qsTr("Columns") }
                ComboBox { id: xAxis; model: lab.properties; onActivated: lab.preview() }
                MonoLabel { text: qsTr("Rows") }
                ComboBox { id: yAxis; model: lab.properties; currentIndex: 1; onActivated: lab.preview() }
                ComboBox { id: chart; model: lab.charts; onActivated: lab.preview() }
            }
            Flow {
                visible: lab.kind === "wave"
                Layout.fillWidth: true
                spacing: 6
                Repeater {
                    model: lab.wavesReport ? lab.wavesReport.series : []
                    delegate: CheckBox {
                        required property var modelData
                        text: modelData.name
                        checked: lab.chosenTags.indexOf(modelData.id) >= 0
                        onToggled: lab.chosenTags = checked ? lab.chosenTags.concat([modelData.id])
                                                            : lab.chosenTags.filter(id => id !== modelData.id)
                    }
                }
                CheckBox { id: logScale; text: qsTr("Log scale") }
                Slider { id: smoothing; from: 0; to: 100; stepSize: 1; width: 120 }
            }

            VizFrame {
                visible: lab.kind === "table"
                Layout.fillWidth: true
                Layout.fillHeight: true
                canvas: labTable
                TableViz {
                    id: labTable
                    anchors.fill: parent
                    cells: lab.tableResult ? lab.tableResult.cells : []
                    mode: chart.currentText || "grid"
                    xProperty: xAxis.currentText || "time"
                    yProperty: yAxis.currentText || "folder"
                    hueRole: yAxis.currentText || "folder"
                    busy: lab.previewPending
                }
            }
            Waves {
                visible: lab.kind === "wave"
                Layout.fillWidth: true
                Layout.fillHeight: true
                report: lab.filteredWaves()
                canvas.logScale: logScale.checked
                canvas.smoothing: Math.round(smoothing.value)
            }
            MonoLabel { visible: lab.status.length > 0; text: lab.status }
        }
    }
}
