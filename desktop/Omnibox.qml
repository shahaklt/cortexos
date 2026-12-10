pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: search
    title: qsTr("Search record")
    anchors.centerIn: parent
    width: Math.min(680, parent.width - 48)
    height: Math.min(496, parent.height - 48)
    modal: true
    closePolicy: Popup.CloseOnEscape
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    signal tableRequested()
    signal dayRequested(string date)
    signal spaceRequested(string name)
    signal studioRequested(int page, int entry)

    property int ticket: 0
    property var rows: []
    property string message: ""
    property string filterLabel: ""
    property bool applyingFilter: false
    property bool recentNotes: false

    function showNotes() {
        recentNotes = true
        open()
    }

    function request(parameters, filter) {
        applyingFilter = filter
        recordBackend.omniboxSearch(parameters, ++ticket)
    }

    function choose(item) {
        if (item.type === "entry") {
            recordBackend.patchCanvasView({entry_id: item.id})
            close()
        } else {
            filterLabel = item.label
            request({facet: {kind: item.type, id: item.id}}, true)
        }
    }

    function execute() {
        const text = input.text.trim()
        const parts = /^\/(\S+)(?:\s+(.*))?$/.exec(text)
        if (!parts) {
            if (list.currentIndex >= 0)
                choose(rows[list.currentIndex])
            return
        }
        const command = parts[1]
        const value = (parts[2] || "").trim()
        if (command === "open" && /^[1-9][0-9]*$/.test(value) && Number.isSafeInteger(Number(value))) {
            recordBackend.patchCanvasView({entry_id: Number(value)})
            close()
        } else if (command === "table" && !value) {
            close()
            tableRequested()
        } else if (command === "space") {
            close()
            spaceRequested(value)
        } else if (command === "timeline" && /^\d{4}-\d{2}-\d{2}$/.test(value)) {
            const date = new Date(value + "T00:00:00Z")
            if (!Number.isNaN(date.getTime()) && date.toISOString().slice(0, 10) === value) {
                close()
                dayRequested(value)
            } else {
                message = qsTr("Enter a valid date.")
            }
        } else if (command === "studio") {
            const pages = ["live", "theatre", "day", "spend", "projects", "skills", "night", "privacy"]
            close()
            studioRequested(Math.max(0, pages.indexOf(value)), 0)
        } else if (command === "lens" && /^[1-9][0-9]*$/.test(value)) {
            close()
            studioRequested(7, Number(value))
        } else if (command === "run" && value) {
            recordBackend.runCortex(["run", value])
            message = qsTr("Started: the agents are working. Watch them in /studio.")
        } else if (command === "resume") {
            recordBackend.runCortex(["resume"])
            message = qsTr("Resuming the last unfinished run.")
        } else if (command === "sync") {
            recordBackend.runCortex(["cloud", "sync"])
            message = qsTr("Cloud sync started.")
        } else if (command === "filter") {
            if (!value) {
                recordBackend.patchCanvasView({filter: null})
                close()
            } else {
                filterLabel = value
                request({query: value, filter: true}, true)
            }
        } else if (command === "view" && ["focus", "neurons", "brain"].includes(value)) {
            recordBackend.patchCanvasView({focused: value === "focus", neurons: value === "neurons"})
            close()
        } else {
            message = qsTr("Try /open ID, /table, /timeline YYYY-MM-DD, /filter text, /space name, /view focus, /studio [page], /lens ID, /run task, /resume or /sync.")
        }
    }

    onOpened: {
        input.clear()
        rows = []
        message = ""
        input.forceActiveFocus()
        if (recentNotes)
            request({recent_notes: true}, false)
    }
    onClosed: recentNotes = false

    Connections {
        target: recordBackend
        function onOmniboxReady(serial, response) {
            if (!search.visible || serial !== search.ticket)
                return
            if (search.applyingFilter) {
                recordBackend.patchCanvasView({
                    filter: {kind: "search", query: search.filterLabel, entry_ids: response.entry_ids}
                })
                search.close()
            } else {
                search.rows = response.results
                list.currentIndex = search.rows.length ? 0 : -1
                search.message = search.rows.length ? "" : qsTr("No matches")
            }
        }
        function onOmniboxFailed(serial, reason) {
            if (serial === search.ticket)
                search.message = reason
        }
    }

    Timer {
        id: delay
        interval: 135
        onTriggered: search.request({query: input.text.trim()}, false)
    }

    contentItem: ColumnLayout {
        spacing: 12
        TextField {
            id: input
            Layout.fillWidth: true
            placeholderText: qsTr("Search")
            Accessible.name: qsTr("Search entries, folders, and tags")
            maximumLength: 256
            onTextChanged: {
                search.ticket++
                search.rows = []
                search.message = ""
                delay.stop()
                const text = input.text.trim()
                if (text.length && !text.startsWith("/"))
                    delay.start()
            }
            onAccepted: search.execute()
            Keys.onDownPressed: list.currentIndex = Math.min(list.count - 1, list.currentIndex + 1)
            Keys.onUpPressed: list.currentIndex = Math.max(0, list.currentIndex - 1)
        }
        Label {
            Layout.fillWidth: true
            visible: text.length > 0
            color: "#8c8c8c"
            font.family: "Ubuntu Mono"
            font.pixelSize: 12
            textFormat: Text.PlainText
            wrapMode: Text.Wrap
            text: search.message || (input.text.startsWith("/") ?
                qsTr("/open ID  ·  /table  ·  /timeline YYYY-MM-DD  ·  /filter text  ·  /space name  ·  /view focus") : "")
        }
        ListView {
            id: list
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            spacing: 4
            model: search.rows
            ScrollBar.vertical: ScrollBar {}
            delegate: ItemDelegate {
                id: searchRow
                required property var modelData
                required property int index
                width: list.width - 12
                implicitHeight: 36
                highlighted: index === list.currentIndex
                text: qsTr("%1 · %2").arg(modelData.kind || modelData.type).arg(modelData.label)
                background: Rectangle {
                    radius: 6
                    color: searchRow.highlighted ? "#ffffff"
                        : searchRow.hovered ? "#1a1a1a" : "transparent"
                }
                contentItem: Label {
                    text: searchRow.text
                    font.pixelSize: 13
                    color: searchRow.highlighted ? "#000000" : "#ffffff"
                    textFormat: Text.PlainText
                    elide: Text.ElideRight
                    verticalAlignment: Text.AlignVCenter
                }
                onClicked: search.choose(modelData)
            }
        }
    }
}
