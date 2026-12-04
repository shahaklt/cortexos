import QtQuick
import QtTest
import ".."

TestCase {
    id: testCase
    name: "DayRibbon"
    when: windowShown

    property alias recordBackend: backend

    QtObject {
        id: backend
        property real requested: -1
        signal ribbonReady(var data)
        signal momentReady(real timestamp, var data)
        signal queryFailed(string message)

        function day(offset) {
            ribbonReady([
                { start: 3600, authored: 1, activity: 2, ambient: 0, failures: 0, screenshots: 0 },
                { start: 7200, authored: 0, activity: 1, ambient: 1, failures: 1, screenshots: 1 }
            ])
        }

        function moment(timestamp) {
            requested = timestamp
        }
    }

    Component {
        id: ribbonWindow
        DayRibbon {}
    }

    function test_keyboardAndStaleReply() {
        const window = createTemporaryObject(ribbonWindow, testCase)
        verify(window)
        window.requestActivate()
        tryCompare(window, "active", true)
        const ribbon = findChild(window, "dayRibbon")
        verify(ribbon)
        ribbon.forceActiveFocus()
        tryCompare(ribbon, "activeFocus", true)
        compare(window.hours.length, 2)
        window.transientParent = null
        const originalParent = testCase.parent
        testCase.parent = window.contentItem

        keyClick(Qt.Key_Home)
        compare(backend.requested, 3600)
        keyClick(Qt.Key_Right)
        compare(backend.requested, 3900)
        keyClick(Qt.Key_End)
        compare(backend.requested, 10500)
        keyClick(Qt.Key_Right)
        compare(backend.requested, 10500)

        window.moveDay(-1)
        backend.momentReady(10500, { dominant_title: "Stale fixture" })
        compare(window.selected, -1)
        compare(window.currentMoment, null)
        testCase.parent = originalParent
    }
}
