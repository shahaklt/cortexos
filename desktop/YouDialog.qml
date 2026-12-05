pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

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
        color: "#0a0a0a"
        border.width: 1
        border.color: "#262626"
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
