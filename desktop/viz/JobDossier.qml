import QtQuick
import QtQuick.Layouts
import Corpusbrain

// Job dossier: shown beside every tagging run and import. A definition grid (78 px mono label
// column) whose rows fade in as the job reaches their stage, a spectrum progress fill, and the run
// grid for batch coverage. Secret values arrive masked; the reveal mark asks the owner to reveal.
//
// job: { title, stage, progress (0..1), state: "running" | "paused" | "done" | "failed",
//        rows: [{ label, value, revealed? }], cells: run grid cells }
ColumnLayout {
    id: root
    property var job: ({})
    property bool busy: false
    property string error: ""
    signal revealRequested(int row)
    signal pauseRequested()
    signal resumeRequested()
    spacing: 12

    readonly property string state: job.state || ""

    RowLayout {
        Layout.fillWidth: true
        Text {
            Layout.fillWidth: true
            text: root.job.title || qsTr("No job running")
            color: Tokens.ink
            font.family: Tokens.prose
            font.pixelSize: 16
            font.weight: Font.Bold
            elide: Text.ElideRight
        }
        MonoLabel {
            text: root.state === "running" ? qsTr("Pause") : root.state === "paused" ? qsTr("Resume") : ""
            visible: text.length > 0
            color: Tokens.ink
            activeFocusOnTab: visible
            Accessible.role: Accessible.Button
            function trigger() { root.state === "running" ? root.pauseRequested() : root.resumeRequested() }
            Keys.onReturnPressed: trigger()
            MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: parent.trigger() }
            Rectangle { visible: parent.activeFocus; anchors.fill: parent; anchors.margins: -3; color: "transparent"; border.color: Tokens.ink }
        }
    }

    // Progress: the spectrum fills from the left; failed jobs stop where they failed.
    SpectrumBar {
        Layout.fillWidth: true
        height: 2
        fill: root.job.progress || 0
        Behavior on fill { enabled: !VizState.reducedMotion; NumberAnimation { duration: 300 } }
    }
    RowLayout {
        Layout.fillWidth: true
        MonoLabel { text: Math.round((root.job.progress || 0) * 100) + "%"; color: Tokens.ink }
        MonoLabel { Layout.fillWidth: true; horizontalAlignment: Text.AlignRight
                    text: root.error.length ? root.error : root.busy ? qsTr("Loading") : root.state }
    }

    Dossier {
        Layout.fillWidth: true
        rows: root.job.rows || []
        stage: root.job.stage === undefined ? -1 : root.job.stage
        onRevealRequested: (row) => root.revealRequested(row)
    }

    MonoLabel { text: qsTr("Coverage"); color: Tokens.ink; visible: (root.job.cells || []).length > 0 }
    VizFrame {
        visible: (root.job.cells || []).length > 0
        Layout.fillWidth: true
        Layout.preferredHeight: grid.implicitGridHeight
        canvas: grid
        RunGridViz {
            id: grid
            width: parent.width
            height: implicitGridHeight
            hueRole: "mint"
            cells: root.job.cells || []
        }
    }
    MonoLabel {
        visible: (root.job.cells || []).length > 0
        small: true
        text: qsTr("%1 accepted · %2 proposed · %3 untouched")
              .arg(grid.counts.highlight).arg(grid.counts.normal).arg(grid.counts.idle)
    }
}
