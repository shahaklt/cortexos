import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

Dialog {
    id: table
    title: qsTr("Table builder")
    anchors.centerIn: parent
    width: Math.min(992, parent.width - 48)
    height: Math.min(688, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
        radius: 8
    }

    readonly property var properties: [
        { label: qsTr("Time"), key: "time" }, { label: qsTr("Folder"), key: "folder" },
        { label: qsTr("Project"), key: "project" }, { label: qsTr("Hub"), key: "hub" },
        { label: qsTr("Source"), key: "source" }, { label: qsTr("Speaker"), key: "speaker" },
        { label: qsTr("Tag"), key: "tag" }, { label: qsTr("Type"), key: "type" },
        { label: qsTr("Tier"), key: "tier" }
    ]
    readonly property var charts: [
        { label: qsTr("Grid"), key: "grid" }, { label: qsTr("Heat"), key: "heat" },
        { label: qsTr("Dot"), key: "dot" }, { label: qsTr("Bar"), key: "bar" },
        { label: qsTr("Stacked"), key: "stacked" }, { label: qsTr("List"), key: "list" }
    ]
    property bool busy: false
    property var queryResult: null
    property var savedQueries: []
    property var filterOptions: []
    property var filterToRestore: null
    property string status: ""

    property string cellLabel: ""

    // Every evaluation follows the global period; saved definitions never store it.
    function send(request) {
        busy = true
        status = ""
        if (request.action === "preview" || request.action === "open" || request.action === "entries")
            request.period = { from: VizState.periodStart, to: VizState.periodEnd }
        recordBackend.table(request)
    }

    function definition() {
        const settings = {x: xAxis.currentValue, y: yAxis.currentValue, chart: chartSelector.currentValue}
        if (filterAxis.currentValue && filterValue.currentIndex >= 0)
            settings.filter = { property: filterAxis.currentValue, key: filterValue.currentValue }
        return settings
    }

    function showDefinition(settings) {
        xAxis.currentIndex = xAxis.indexOfValue(settings.x)
        yAxis.currentIndex = yAxis.indexOfValue(settings.y)
        chartSelector.currentIndex = chartSelector.indexOfValue(settings.chart)
        filterAxis.currentIndex = settings.filter ? filterAxis.indexOfValue(settings.filter.property) : 0
        if (settings.filter) {
            filterToRestore = settings.filter.key
            send({ action: "values", property: settings.filter.property })
        }
    }

    onOpened: send({action: "list"})

    // A new period re-evaluates the table on screen.
    Connections {
        target: VizState
        enabled: table.visible && table.queryResult !== null
        function onPeriodChanged() { table.send({ action: "preview", definition: table.definition() }) }
    }

    Connections {
        target: recordBackend
        function onTableReady(action, response) {
            table.busy = false
            if (action === "list") {
                table.savedQueries = response.tables
            } else if (action === "values") {
                const restore = table.filterToRestore
                table.filterOptions = restore !== null && !response.values.some(item => item.key === restore)
                    ? response.values.concat({key: restore, label: restore}) : response.values
                filterValue.currentIndex = restore === null ? -1 : filterValue.indexOfValue(restore)
                if (filterValue.currentIndex < 0 && table.filterOptions.length)
                    filterValue.currentIndex = 0
                table.filterToRestore = null
            } else if (action === "entries") {
                VizState.selectMany(response.ids.map(id => "entry:" + id), false)
                table.status = qsTr("%1: %2 entries selected%3").arg(table.cellLabel).arg(response.ids.length)
                    .arg(response.truncated ? qsTr(" (first 500)") : "")
            } else if (action === "save") {
                table.send({action: "list"})
                table.status = qsTr("Saved %1").arg(response.name)
            } else {
                table.queryResult = response
                if (action === "open")
                    table.showDefinition(response.definition)
            }
        }
        function onTableFailed(reason) {
            table.busy = false
            table.status = reason
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Label { text: qsTr("Columns") }
            ComboBox {
                id: xAxis
                model: table.properties
                textRole: "label"
                valueRole: "key"
                Accessible.name: qsTr("Column property")
                enabled: !table.busy
            }
            Label { text: qsTr("Rows") }
            ComboBox {
                id: yAxis
                model: table.properties
                currentIndex: 4
                textRole: "label"
                valueRole: "key"
                Accessible.name: qsTr("Row property")
                enabled: !table.busy
            }
            ComboBox {
                id: chartSelector
                model: table.charts
                textRole: "label"
                valueRole: "key"
                Accessible.name: qsTr("Chart style")
                enabled: !table.busy
            }
            Item { Layout.fillWidth: true }
            Button {
                text: qsTr("Run query")
                enabled: !table.busy && (!filterAxis.currentValue || filterValue.currentIndex >= 0)
                onClicked: table.send({action: "preview", definition: table.definition()})
            }
        }

        RowLayout {
            Layout.fillWidth: true
            Label { text: qsTr("Filter") }
            ComboBox {
                id: filterAxis
                model: [{label: qsTr("None"), key: ""}].concat(table.properties)
                textRole: "label"
                valueRole: "key"
                Accessible.name: qsTr("Filter property")
                enabled: !table.busy
                onActivated: {
                    table.filterOptions = []
                    if (currentValue)
                        table.send({action: "values", property: currentValue})
                }
            }
            ComboBox {
                id: filterValue
                Layout.preferredWidth: 155
                visible: Boolean(filterAxis.currentValue)
                enabled: !table.busy
                model: table.filterOptions
                textRole: "label"
                valueRole: "key"
                Accessible.name: qsTr("Filter value")
            }
            Item { Layout.fillWidth: true }
            ComboBox {
                id: saved
                Layout.preferredWidth: 170
                model: table.savedQueries
                textRole: "name"
                valueRole: "id"
                displayText: currentIndex < 0 ? qsTr("Saved queries") : currentText
                enabled: !table.busy && count > 0
            }
            Button {
                text: qsTr("Open")
                enabled: !table.busy && saved.currentIndex >= 0
                onClicked: table.send({action: "open", id: saved.currentValue})
            }
        }

        Loader {
            Layout.fillWidth: true
            Layout.fillHeight: true
            active: table.queryResult !== null
            sourceComponent: VizFrame {
                canvas: plot
                railLabel: qsTr("Open in the brain")
                onRailTriggered: table.close()
                TableViz {
                    id: plot
                    anchors.fill: parent
                    cells: table.queryResult ? table.queryResult.cells : []
                    mode: chartSelector.currentValue || "grid"
                    xProperty: xAxis.currentValue || "time"
                    yProperty: yAxis.currentValue || "folder"
                    hueRole: yAxis.currentValue || "folder"
                    busy: table.busy && !table.queryResult
                    error: table.status.length && !table.queryResult ? table.status : ""
                    // A cell opens its entries: they become the app-wide selection, so the brain
                    // and every other view filter to them.
                    onCellActivated: (xKey, yKey, label) => {
                        table.cellLabel = label
                        table.send({ action: "entries", definition: table.definition(), x_key: xKey, y_key: yKey })
                    }
                }
            }
        }

        Label {
            Layout.fillWidth: true
            visible: table.status.length > 0 || Boolean(table.queryResult?.truncated)
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: table.status || qsTr("Showing the first 5,000 populated cells.")
        }

        RowLayout {
            Layout.fillWidth: true
            TextField {
                id: titleField
                Layout.preferredWidth: 220
                placeholderText: qsTr("Query name")
                Accessible.name: qsTr("Query name")
                maximumLength: 120
                enabled: !table.busy
            }
            Button {
                text: qsTr("Save query")
                enabled: !table.busy && titleField.text.trim().length > 0
                    && (!filterAxis.currentValue || filterValue.currentIndex >= 0)
                onClicked: table.send({action: "save", name: titleField.text, definition: table.definition()})
            }
            BusyIndicator { running: table.busy; visible: running }
        }
    }
}
