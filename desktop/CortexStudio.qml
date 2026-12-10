pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "studio"
import "studio/Util.js" as U

// Cortex Studio: what the agents are doing and have done, drawn. One snapshot from the record
// (`--cortex-studio`), refreshed every few seconds while open. Pages: Live (brain map, running
// agents, approvals), Theatre (a run as a graph you can scrub), Day (agent lanes), Spend,
// Projects, Skills, Night (dream recap), Privacy.
Dialog {
    id: studio
    title: qsTr("Cortex Studio")
    anchors.centerIn: parent
    width: Math.min(1100, parent.width - 48)
    height: Math.min(780, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle { color: "#000000"; border.width: 1; border.color: "#383838"; radius: 8 }

    property var snap: null
    property var graph: null
    property var lens: null
    property string error: ""
    property string highlight: ""
    property var heatOverride: null
    property var searchConflicts: []
    property int selectedRun: 0
    property real now: snap ? snap.now : Date.now() / 1000

    function refresh() { recordBackend.loadStudio(14) }
    function openOn(page) { studio.open(); tabs.currentIndex = page }
    function lookup(id) { recordBackend.loadLens(id) }

    onOpened: refresh()
    Timer { interval: 5000; repeat: true; running: studio.visible; onTriggered: studio.refresh() }

    Connections {
        target: recordBackend
        function onStudioReady(s) {
            studio.snap = s
            studio.error = ""
            if (!studio.graph && s.graph) studio.graph = s.graph
        }
        function onStudioRunReady(g) { studio.graph = g }
        function onStudioLensReady(l) { studio.lens = l }
        function onStudioHeatReady(h) {
            studio.heatOverride = h.heat
            studio.searchConflicts = h.conflicts || []
            studio.highlight = (h.conflicts && h.conflicts.length) ? "planning" : ""
        }
        function onStudioActionDone(action, result) { studio.lens = action === "forget" ? null : studio.lens; studio.refresh() }
        function onStudioFailed(reason) { studio.error = reason }
    }

    header: Item {
        implicitHeight: 52
        Text { x: 18; anchors.verticalCenter: parent.verticalCenter; text: "CORTEX STUDIO"; color: "#ffffff"; font.pixelSize: 13; font.letterSpacing: 2 }
        Row {
            anchors { right: parent.right; rightMargin: 18; verticalCenter: parent.verticalCenter }
            spacing: 18
            FocusWeather { anchors.verticalCenter: parent.verticalCenter; weather: studio.snap ? studio.snap.focus : ({kind: "quiet"}) }
            CloudOrb { anchors.verticalCenter: parent.verticalCenter; cloud: studio.snap ? studio.snap.cloud : ({}); now: studio.now }
        }
    }

    contentItem: ColumnLayout {
        spacing: 10
        Label { visible: studio.error !== ""; text: studio.error; color: "#f08080"; wrapMode: Text.Wrap; Layout.fillWidth: true }
        TabBar {
            id: tabs
            Layout.fillWidth: true
            background: Rectangle { color: "transparent" }
            Repeater {
                model: [qsTr("Live"), qsTr("Theatre"), qsTr("Day"), qsTr("Spend"), qsTr("Projects"), qsTr("Skills"), qsTr("Night"), qsTr("Privacy")]
                delegate: TabButton { required property string modelData; text: modelData; width: implicitWidth }
            }
        }
        StackLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            currentIndex: tabs.currentIndex

            // Live
            RowLayout {
                spacing: 18
                ColumnLayout {
                    Layout.preferredWidth: 1
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 8
                    RowLayout {
                        TextField {
                            id: ask
                            Layout.fillWidth: true
                            placeholderText: qsTr("Where does this live in your memory? (type, Enter)")
                            onAccepted: text === "" ? (studio.heatOverride = null, studio.highlight = "", studio.searchConflicts = []) : recordBackend.loadHeat(text)
                        }
                    }
                    BrainMap {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 280
                        heat: studio.heatOverride || (studio.snap ? studio.snap.heat : ({}))
                        highlight: studio.highlight
                        pulses: studio.snap ? studio.snap.running.map(function (r) { return {region: r.region, label: r.id} }) : []
                    }
                    Repeater {
                        model: studio.searchConflicts
                        delegate: Label { required property string modelData; Layout.fillWidth: true; text: "⚠ " + modelData; color: "#ffd07a"; wrapMode: Text.Wrap; font.pixelSize: 11 }
                    }
                    Label { text: qsTr("RUNNING NOW"); color: "#8c8c8c"; font.pixelSize: 10 }
                    Label { visible: !studio.snap || studio.snap.running.length === 0; text: qsTr("No agents are working."); color: "#6a6a6a" }
                    Repeater {
                        model: studio.snap ? studio.snap.running : []
                        delegate: Label {
                            required property var modelData
                            Layout.fillWidth: true; elide: Text.ElideRight; color: "#fff"; font.pixelSize: 12
                            text: "● " + modelData.id + "  " + modelData.task
                        }
                    }
                    Item { Layout.fillHeight: true }
                }
                ColumnLayout {
                    Layout.preferredWidth: 1
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Label { text: qsTr("NEEDS YOU"); color: "#8c8c8c"; font.pixelSize: 10 }
                    ApprovalDeck {
                        Layout.fillWidth: true
                        approvals: studio.snap ? studio.snap.approvals : []
                        now: studio.now
                        onDecide: function (action, id) { recordBackend.studioAction(action, id) }
                    }
                    Label { text: qsTr("FORECAST"); color: "#8c8c8c"; font.pixelSize: 10; Layout.topMargin: 10 }
                    Label {
                        color: "#cfcfcf"; font.pixelSize: 12; wrapMode: Text.Wrap; Layout.fillWidth: true
                        text: studio.snap ? qsTr("%1 today · %2 an hour right now").arg(U.money(studio.snap.forecast.spent_day)).arg(U.money(studio.snap.forecast.per_hour)) + (studio.snap.forecast.empty_at ? qsTr(" · cap reached around %1").arg(new Date(studio.snap.forecast.empty_at * 1000).toLocaleTimeString(Qt.locale(), "hh:mm")) : "") : ""
                    }
                    Item { Layout.fillHeight: true }
                }
            }

            // Theatre
            ColumnLayout {
                spacing: 8
                RowLayout {
                    Label { text: qsTr("Run"); color: "#8c8c8c" }
                    ComboBox {
                        id: runPicker
                        Layout.preferredWidth: 420
                        model: studio.snap ? studio.snap.runs : []
                        textRole: "task"
                        displayText: currentIndex >= 0 && studio.snap && studio.snap.runs.length ? "#" + studio.snap.runs[currentIndex].id + "  " + studio.snap.runs[currentIndex].task : ""
                        onActivated: function (i) { scrub.value = 1; recordBackend.loadStudioRun(studio.snap.runs[i].id) }
                    }
                    Label { color: "#6a6a6a"; font.pixelSize: 10; text: studio.graph && studio.graph.replay_steps ? qsTr("%1 logged steps · cortex-cli replay %2").arg(studio.graph.replay_steps).arg(studio.graph.run) : "" }
                }
                RunGraph { id: theatre; Layout.fillWidth: true; Layout.fillHeight: true; graph: studio.graph; cursor: scrub.value; onPicked: function (n) { detail.text = n.id + " · " + n.model + " · L" + n.level + " · " + U.compact(n.tokens) + " tokens · " + (n.ms / 1000).toFixed(1) + " s\n" + n.task } }
                Label { id: detail; color: "#cfcfcf"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true; text: qsTr("Click a node. Drag the slider to replay the run.") }
                Slider { id: scrub; Layout.fillWidth: true; from: 0; to: 1; value: 1 }
            }

            // Day
            ColumnLayout {
                Label { text: qsTr("Every agent call in the last 24 hours, one lane per agent. Red failed; faded came from the cache."); color: "#8c8c8c"; font.pixelSize: 11 }
                LaneChart { Layout.fillWidth: true; Layout.fillHeight: true; lanes: studio.snap ? studio.snap.lanes : []; now: studio.now }
            }

            // Spend
            ColumnLayout {
                Label { text: qsTr("API-equivalent spend by model (your usage is on subscriptions; this is the comparison price)."); color: "#8c8c8c"; font.pixelSize: 11 }
                SpendRiver { Layout.fillWidth: true; Layout.fillHeight: true; spend: studio.snap ? studio.snap.spend : []; forecast: studio.snap ? studio.snap.forecast : ({}) }
            }

            // Projects
            ColumnLayout {
                Label { text: qsTr("Bigger = more recent activity. A gold halo is unfinished work night mode could pick up. Lines join projects you work on the same days."); color: "#8c8c8c"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Constellation { Layout.fillWidth: true; Layout.fillHeight: true; sky: studio.snap ? studio.snap.constellation : ({stars: [], links: []}); now: studio.now }
            }

            // Skills
            ColumnLayout {
                Label { text: qsTr("Skills grow with versions and use, and wilt when unused. Gold sprouts were written automatically and have not been used yet."); color: "#8c8c8c"; font.pixelSize: 11; wrapMode: Text.Wrap; Layout.fillWidth: true }
                SkillGarden { Layout.fillWidth: true; Layout.fillHeight: true; skills: studio.snap ? studio.snap.garden : []; now: studio.now }
            }

            // Night
            DreamRecap {
                heat: studio.snap ? studio.snap.heat : ({})
                tasks: studio.snap ? studio.snap.night.tasks : []
                calls: studio.snap ? studio.snap.lanes.filter(function (c) { var h = new Date(c.start * 1000).getHours(); return h >= 22 || h < 8 }) : []
                onDecide: function (verb, n) { recordBackend.studioAction("night-" + verb, n) }
            }

            // Privacy
            PrivacyLens {
                lens: studio.lens
                now: studio.now
                onLookup: function (id) { studio.lookup(id) }
                onForget: function (id) { recordBackend.studioAction("forget", id) }
            }
        }
    }
}
