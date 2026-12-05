pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import Corpusbrain

// Numbers for the global period: counts, words, growth, source and project breakdown and
// sparklines. Deterministic; no model calls.
Dialog {
    id: numbers
    title: qsTr("Numbers")
    anchors.centerIn: parent
    width: Math.min(840, parent.width - 48)
    height: Math.min(648, parent.height - 48)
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
        recordBackend.loadNumbers(VizState.periodStart, VizState.periodEnd)
    }

    onOpened: load()

    Connections {
        target: VizState
        enabled: numbers.visible
        function onPeriodChanged() { numbers.load() }
    }

    Connections {
        target: recordBackend
        function onNumbersReady(data) {
            numbers.report = data
            numbers.loading = false
        }
        function onNumbersFailed(reason) {
            numbers.error = reason
            numbers.loading = false
        }
    }

    contentItem: Numbers {
        report: numbers.report || ({})
        busy: numbers.loading
        error: numbers.error
    }
}
