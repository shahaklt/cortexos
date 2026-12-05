pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import Corpusbrain

// Waves for the global period: one phased line per tag on a shared axis.
Dialog {
    id: waves
    title: qsTr("Waves")
    anchors.centerIn: parent
    width: Math.min(880, parent.width - 48)
    height: Math.min(680, parent.height - 48)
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

    // The backend serves 7 to 365 days ending today; the viz clips that to the period.
    function load() {
        const days = Math.ceil((VizState.periodEnd - Math.max(VizState.periodStart, VizState.periodEnd - 365 * 86400)) / 86400)
        loading = true
        recordBackend.loadWaves(Math.max(7, Math.min(365, days)))
    }

    onOpened: load()

    Connections {
        target: VizState
        enabled: waves.visible
        function onPeriodChanged() { waves.load() }
    }

    Connections {
        target: recordBackend
        function onWavesReady(data) { waves.report = data; waves.error = ""; waves.loading = false }
        function onWavesFailed(reason) { waves.error = reason; waves.loading = false }
    }

    contentItem: Waves {
        report: waves.report || ({})
        busy: waves.loading
        error: waves.error
    }
}
