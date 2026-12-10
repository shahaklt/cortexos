import QtQuick
import QtQuick.Controls
ApplicationWindow {
    id: win
    width: 1180; height: 840; visible: true
    color: "#000"
    property var snapData: null
    property int step: 0
    readonly property var names: ["live","theatre","day","spend","projects","skills","night","privacy"]
    QtObject {
        id: mock
        signal studioReady(var s)
        signal studioRunReady(var g)
        signal studioLensReady(var l)
        signal studioHeatReady(var h)
        signal studioActionDone(string action, var result)
        signal studioFailed(string reason)
        property var log: []
        function loadStudio(d) { mock.studioReady(win.snapData) }
        function loadStudioRun(r) { mock.studioRunReady(win.snapData.graph) }
        function loadLens(id) { mock.studioLensReady({id: id, source: "browser", kind: "page", tier: 2, origin: "laptop", at: win.snapData.now - 7200, readers: [{client: "claude-code", times: 3, last: win.snapData.now - 600}], travels: true, cloud: true}) }
        function loadHeat(q) { mock.studioHeatReady({heat: {planning: 3, coding: 1, research: 60, review: 0, testing: 0, memory: 5}, conflicts: ["a recorded decision says \"We use SQLite, not Postgres\", but this task mentions postgres"]}) }
        function studioAction(a, id) { console.log("ACTION", a, id) }
        function runCortex(a) { console.log("RUN", a) }
    }
    CortexStudio { id: studio; recordBackend: mock; parent: win.contentItem; width: win.width - 48; height: win.height - 48 }
    Component.onCompleted: {
        var x = new XMLHttpRequest()
        x.open("GET", "file:///private/tmp/claude-501/s/051002215701/scratchpad/qtest/snap.json", false)
        x.send()
        snapData = JSON.parse(x.responseText)
        studio.open()
        shot.start()
    }
    property bool grabbing: false
    Timer {
        id: shot; interval: 900; repeat: true
        onTriggered: {
            if (!win.grabbing) {
                if (win.step >= win.names.length) { quitTimer.start(); shot.stop(); return }
                if (win.step === 7) studio.lookup(42)
                studio.openOn(win.step)
                win.grabbing = true
            } else {
                var n = win.names[win.step]
                studio.contentItem.grabToImage(function (r) { r.saveToFile("/private/tmp/claude-501/s/051002215701/scratchpad/qtest/out_" + n + ".png") })
                win.grabbing = false
                win.step++
            }
        }
    }
    Timer { id: quitTimer; interval: 900; onTriggered: Qt.quit() }
}
