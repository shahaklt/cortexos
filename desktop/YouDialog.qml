pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import CortexOS

// You: what recurs in your own words, what you raised first in this period, and which ideas keep
// appearing together. Deterministic; no model calls; agent transcripts are not your words.
Dialog {
    id: you
    title: qsTr("You")
    anchors.centerIn: parent
    width: Math.min(1040, parent.width - 48)
    height: Math.min(720, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property var report: null
    property bool loading: false
    property string error: ""

    function load() {
        loading = true
        error = ""
        recordBackend.loadYou(VizState.periodStart, VizState.periodEnd)
    }
    function day(seconds) { return new Date(seconds * 1000).toLocaleDateString(Qt.locale("en_GB"), "d MMM yyyy") }

    onOpened: load()
    Connections {
        target: VizState
        enabled: you.visible
        function onPeriodChanged() { you.load() }
    }
    Connections {
        target: recordBackend
        function onYouReady(data) { you.report = data; you.loading = false }
        function onYouFailed(reason) { you.error = reason; you.loading = false }
    }

    readonly property var recurring: report ? report.recurring : []
    readonly property var apps: report && report.apps ? report.apps : []

    contentItem: RowLayout {
        spacing: 24

        ColumnLayout {
            Layout.preferredWidth: 420
            Layout.fillHeight: true
            spacing: 10
            MonoLabel { text: qsTr("What recurs"); color: Tokens.ink }
            VizFrame {
                Layout.fillWidth: true
                Layout.fillHeight: true
                canvas: recurs
                BarsViz {
                    id: recurs
                    anchors.fill: parent
                    hueRole: "tag"
                    labelWidth: 150
                    busy: you.loading
                    error: you.error
                    emptyText: qsTr("Nothing recurs yet in this period")
                    rows: you.recurring.slice(0, 18).map(theme => ({
                        key: "theme:" + theme.term,
                        label: theme.term,
                        value: theme.days,
                        display: qsTr("%1 days").arg(theme.days),
                    }))
                }
            }
            MonoLabel { text: qsTr("First raised in this period"); color: Tokens.ink }
            Repeater {
                model: you.report ? you.report.newest_ideas.slice(0, 6) : []
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    Text {
                        Layout.fillWidth: true
                        text: modelData.term
                        color: Tokens.ink
                        font.family: Tokens.prose
                        font.pixelSize: 13
                        elide: Text.ElideRight
                    }
                    MonoLabel { text: you.day(modelData.first_raised); small: true }
                }
            }
            MonoLabel {
                visible: !!you.report && you.report.newest_ideas.length === 0
                text: qsTr("No new ideas first raised in this period")
                small: true
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 10
            MonoLabel { text: qsTr("Your routine"); color: Tokens.ink }
            Repeater {
                model: you.report && you.report.habits ? you.report.habits.summary.slice(0, 5) : []
                delegate: Text {
                    required property string modelData
                    Layout.fillWidth: true
                    text: modelData
                    color: Tokens.ink
                    font.family: Tokens.prose
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                }
            }
            VizFrame {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.max(48, you.apps.length * 24 + 12)
                visible: you.apps.length > 0
                canvas: appTime
                BarsViz {
                    id: appTime
                    anchors.fill: parent
                    hueRole: "source"
                    labelWidth: 150
                    busy: you.loading
                    error: you.error
                    emptyText: qsTr("No app time in this period")
                    rows: you.apps.map(app => ({
                        key: "app:" + app.app,
                        label: app.app,
                        value: app.seconds,
                        display: app.seconds >= 3600
                            ? qsTr("%1 h %2 min").arg(Math.floor(app.seconds / 3600)).arg(Math.round(app.seconds % 3600 / 60))
                            : qsTr("%1 min").arg(Math.round(app.seconds / 60)),
                    }))
                }
            }
            Text {
                readonly property var games: you.report && you.report.games ? you.report.games : null
                function duration(seconds) {
                    return seconds >= 3600
                        ? qsTr("%1 h %2 min").arg(Math.floor(seconds / 3600)).arg(Math.round(seconds % 3600 / 60))
                        : qsTr("%1 min").arg(Math.round(seconds / 60))
                }
                objectName: "gamingSummary"
                Layout.fillWidth: true
                visible: games !== null && games.total_seconds > 0
                text: visible
                    ? qsTr("Gaming: %1 across %2 sessions, longest %3, most played %4.")
                        .arg(duration(games.total_seconds)).arg(games.sessions.length)
                        .arg(duration(games.longest_session_seconds)).arg(games.games[0][0])
                    : ""
                color: Tokens.muted
                font.family: Tokens.prose
                font.pixelSize: 12
                wrapMode: Text.WordWrap
            }
            MonoLabel { text: qsTr("Idea connections"); color: Tokens.ink }
            VizFrame {
                Layout.fillWidth: true
                Layout.fillHeight: true
                canvas: connections
                SphereViz {
                    id: connections
                    anchors.fill: parent
                    busy: you.loading
                    error: you.error
                    nodes: you.recurring.slice(0, 24).map(theme => ({ key: "theme:" + theme.term, label: theme.term, count: theme.entries }))
                    edges: you.report ? you.report.connections.map(link => ({ from: "theme:" + link.from, to: "theme:" + link.to, weight: link.weight })) : []
                }
            }
            MonoLabel {
                Layout.fillWidth: true
                small: true
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                text: you.report ? qsTr("From %1 of your own entries. Agent transcripts and screen text are left out.").arg(you.report.entries) : ""
            }
        }
    }
}
