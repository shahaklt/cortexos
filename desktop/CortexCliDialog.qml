pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

// cortex-cli, managed from the app: what every agent it spawned used, which models it may use,
// its mode and daily cap. Reads and changes the same settings the `cortex-cli` command uses.
// Usage is the user's subscription usage; dollar figures are API-equivalent, for comparison.
Dialog {
    id: cortex
    title: qsTr("Cortex CLI")
    anchors.centerIn: parent
    width: Math.min(900, parent.width - 48)
    height: Math.min(700, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property var panel: null
    property bool loading: false
    property string error: ""
    property int days: 7
    readonly property var totals: panel ? panel.usage.totals : ({})
    readonly property var settings: panel ? panel.settings : ({models: []})

    function load(change) {
        loading = true
        error = ""
        recordBackend.loadCortex(days, change || [])
    }
    function compact(n) {
        n = Number(n || 0)
        return n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1e3 ? (n / 1e3).toFixed(1) + "k" : String(n)
    }
    function money(v) { return "$" + Number(v || 0).toFixed(2) }

    onOpened: load()

    Connections {
        target: recordBackend
        function onCortexReady(data) { cortex.panel = data; cortex.loading = false }
        function onCortexFailed(reason) { cortex.error = reason; cortex.loading = false }
    }

    contentItem: ScrollView {
        id: scroll
        clip: true
        contentWidth: availableWidth
        ColumnLayout {
            width: scroll.availableWidth
            spacing: 18

            Label {
                visible: cortex.error !== ""
                text: cortex.error
                color: "#f08080"
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Label {
                visible: cortex.loading && !cortex.panel
                text: qsTr("Loading…")
                color: "#8c8c8c"
            }

            // Tiles
            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                Repeater {
                    model: [
                        {k: qsTr("Runs"), v: String(cortex.totals.runs || 0)},
                        {k: qsTr("Agent calls"), v: String(cortex.totals.calls || 0)},
                        {k: qsTr("Tokens"), v: cortex.compact((cortex.totals.tokens_in || 0) + (cortex.totals.tokens_out || 0))},
                        {k: qsTr("API-equivalent"), v: cortex.money(cortex.totals.cost_usd)},
                        {k: qsTr("Saved by routing"), v: cortex.money(cortex.totals.saved_usd)},
                        {k: qsTr("Cache hits"), v: String(cortex.totals.cache_hits || 0)}
                    ]
                    delegate: Rectangle {
                        id: tile
                        required property var modelData
                        Layout.fillWidth: true
                        implicitHeight: 64
                        radius: 6
                        color: "#0d0d0d"
                        border.width: 1
                        border.color: "#2a2a2a"
                        Column {
                            anchors.centerIn: parent
                            spacing: 2
                            Label { text: tile.modelData.v; color: "#ffffff"; font.pixelSize: 20; anchors.horizontalCenter: parent.horizontalCenter }
                            Label { text: tile.modelData.k; color: "#8c8c8c"; font.pixelSize: 11; anchors.horizontalCenter: parent.horizontalCenter }
                        }
                    }
                }
            }

            // Settings
            RowLayout {
                spacing: 12
                Label { text: qsTr("Mode"); color: "#8c8c8c" }
                ComboBox {
                    id: modeBox
                    model: ["eco", "balanced", "max"]
                    currentIndex: Math.max(0, model.indexOf(cortex.settings.mode))
                    onActivated: cortex.load(["--set-mode", currentText])
                    Accessible.name: qsTr("Routing mode")
                }
                Label { text: qsTr("Daily cap ($)"); color: "#8c8c8c"; Layout.leftMargin: 12 }
                TextField {
                    id: budget
                    implicitWidth: 80
                    placeholderText: qsTr("off")
                    text: cortex.settings.budget_usd_day ? String(cortex.settings.budget_usd_day) : ""
                    inputMethodHints: Qt.ImhFormattedNumbersOnly
                    onEditingFinished: cortex.load(["--set-budget", text === "" ? "off" : text])
                    Accessible.name: qsTr("Daily cap in dollars")
                }
                Label { text: qsTr("Last"); color: "#8c8c8c"; Layout.leftMargin: 12 }
                ComboBox {
                    model: [1, 7, 30, 90]
                    currentIndex: Math.max(0, model.indexOf(cortex.days))
                    displayText: qsTr("%1 days").arg(currentText)
                    onActivated: { cortex.days = Number(currentText); cortex.load() }
                    Accessible.name: qsTr("Period in days")
                }
            }
            Label {
                text: cortex.settings.allow_api_keys
                      ? qsTr("API keys are allowed for agents.")
                      : qsTr("Runs on your subscriptions. API keys in the environment are removed from every agent it starts.")
                color: "#8c8c8c"
                font.pixelSize: 12
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }

            // Models
            Label { text: qsTr("Models"); color: "#ffffff"; font.pixelSize: 15 }
            Label {
                visible: !cortex.settings.models || cortex.settings.models.length === 0
                text: qsTr("No models found. Log in to claude, codex or gemini, or start Ollama, then run cortex-cli.")
                color: "#8c8c8c"
                wrapMode: Text.Wrap
                Layout.fillWidth: true
            }
            Repeater {
                model: cortex.settings.models
                delegate: RowLayout {
                    id: row
                    required property var modelData
                    readonly property var stats: {
                        const all = cortex.panel ? cortex.panel.usage.by_model : []
                        for (let i = 0; i < all.length; ++i)
                            if (all[i].model === modelData.id) return all[i]
                        return ({calls: 0, tokens_in: 0, tokens_out: 0, cost_usd: 0, failed: 0})
                    }
                    Layout.fillWidth: true
                    spacing: 10
                    Switch {
                        checked: row.modelData.enabled
                        onToggled: cortex.load(["--set-model", row.modelData.id, checked ? "on" : "off"])
                        Accessible.name: qsTr("Use %1").arg(row.modelData.id)
                    }
                    Label { text: row.modelData.id; color: "#ffffff"; Layout.preferredWidth: 150; elide: Text.ElideRight }
                    Label { text: qsTr("levels %1–%2").arg(row.modelData.min_level).arg(row.modelData.max_level); color: "#8c8c8c"; Layout.preferredWidth: 90 }
                    Label {
                        text: qsTr("%1 calls · %2 tokens · %3 · %4 failed").arg(row.stats.calls)
                              .arg(cortex.compact(row.stats.tokens_in + row.stats.tokens_out)).arg(cortex.money(row.stats.cost_usd)).arg(row.stats.failed)
                        color: "#b0b0b0"
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                    }
                }
            }

            // Runs and their agents
            Label { text: qsTr("Recent runs"); color: "#ffffff"; font.pixelSize: 15 }
            Label {
                visible: !cortex.panel || cortex.panel.usage.recent_runs.length === 0
                text: qsTr("Nothing yet. Run cortex-cli in a terminal.")
                color: "#8c8c8c"
            }
            Repeater {
                model: cortex.panel ? cortex.panel.usage.recent_runs : []
                delegate: Rectangle {
                    id: run
                    required property var modelData
                    Layout.fillWidth: true
                    implicitHeight: runColumn.implicitHeight + 20
                    radius: 6
                    color: "#0d0d0d"
                    border.width: 1
                    border.color: "#2a2a2a"
                    ColumnLayout {
                        id: runColumn
                        anchors.fill: parent
                        anchors.margins: 10
                        spacing: 4
                        Label {
                            text: run.modelData.task
                            color: "#ffffff"
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                        Label {
                            text: qsTr("%1 · %2 · %3").arg(run.modelData.mode).arg(run.modelData.status)
                                  .arg(new Date(run.modelData.started_at * 1000).toLocaleString(Qt.locale(), Locale.ShortFormat))
                            color: "#8c8c8c"
                            font.pixelSize: 11
                        }
                        Repeater {
                            model: run.modelData.agents
                            delegate: RowLayout {
                                id: agent
                                required property var modelData
                                Layout.fillWidth: true
                                spacing: 8
                                Label {
                                    text: agent.modelData.status === "ok" ? "✓" : "✗"
                                    color: agent.modelData.status === "ok" ? "#86d69d" : "#f08080"
                                    Layout.preferredWidth: 14
                                }
                                Label { text: agent.modelData.agent; color: "#ffffff"; Layout.preferredWidth: 70; elide: Text.ElideRight }
                                Label { text: agent.modelData.model; color: "#b0b0b0"; Layout.preferredWidth: 120; elide: Text.ElideRight }
                                Label { text: "L" + agent.modelData.level; color: "#8ab4f8"; Layout.preferredWidth: 24 }
                                Label {
                                    text: agent.modelData.cached ? qsTr("cached")
                                          : qsTr("%1 in · %2 out · %3 ms").arg(cortex.compact(agent.modelData.tokens_in)).arg(cortex.compact(agent.modelData.tokens_out)).arg(agent.modelData.millis)
                                    color: "#8c8c8c"
                                    Layout.preferredWidth: 190
                                }
                                Label { text: agent.modelData.task; color: "#8c8c8c"; elide: Text.ElideRight; Layout.fillWidth: true }
                            }
                        }
                    }
                }
            }
        }
    }
}
