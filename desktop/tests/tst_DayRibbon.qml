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
        property real pinRequested: -1
        property string vaultPath: ""
        property string vaultStatus: ""
        property bool globalDailyShortcut: false
        property bool hostedEnabled: false
        property string dataPalette: "Default"
        property bool isDemo: false
        property bool startWalkthrough: false
        signal recordProtectionReady(var report)
        function checkRecordEncryption() {}
        signal vaultUpdated()
        signal canvasViewReady(var view)
        signal omniboxReady(int ticket, var result)
        signal omniboxFailed(int ticket, string reason)
        signal daySummaryReady(var result)
        signal daySummaryFailed(string reason)
        signal projectsReady(var result)
        signal projectsFailed(string reason)
        signal browserSearchesReady(var result)
        signal browserSearchesFailed(string reason)
        signal wavesReady(var result)
        signal wavesFailed(string reason)
        signal numbersReady(var result)
        signal numbersFailed(string reason)
        signal spaceReady(string action, var result)
        signal spaceFailed(string reason)
        signal hostedReady(bool sent, var result)
        signal hostedFailed(string reason)
        signal tableReady(string action, var result)
        signal tableFailed(string reason)
        signal retentionReady(string action, var result)
        signal retentionFailed(string reason)
        signal reviewReady(var rows)
        signal reviewChanged()
        signal reviewFailed(string reason)
        signal addNoteReady()
        signal addNoteFailed(string reason)
        signal ribbonReady(var data)
        signal spineRungsReady(var rungs)
        signal rungPromoted(int count)
        signal momentReady(real timestamp, var data)
        signal captureDiscarded(var report)
        signal captureReady(var report)
        signal queryFailed(string message)
        signal momentPinned(real timestamp, bool success)
        signal timestampsReady(string action, var report)
        signal timestampsFailed(string reason)
        signal resumeReady(var report)
        function loadResume() {}
        signal youReady(var report)
        signal youFailed(string reason)
        signal labReady(string action, var response)
        signal labFailed(string reason)
        signal learnReady(string action, var response)
        signal learnFailed(string reason)
        signal filesReady(var documents)
        signal filesImported(var report)
        signal filesFailed(string reason)
        signal blurReady(string action, var response)
        signal blurFailed(string reason)
        function timestamps(argumentsList) {}

        function day(offset) {
            ribbonReady([
                { start: 3600, authored: 1, activity: 2, ambient: 0, failures: 0, screenshots: 0 },
                { start: 7200, authored: 0, activity: 1, ambient: 1, failures: 1, screenshots: 1 }
            ])
        }

        function pinMoment(timestamp) {
            pinRequested = timestamp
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
    function test_resumeCardShowsAfterABreakAndDismisses() {
        const window = createTemporaryObject(ribbonWindow, testCase)
        verify(window)
        const card = findChild(window, "resumeCard")
        verify(card)
        compare(card.visible, false)
        const now = Math.floor(Date.now() / 1000)
        // An old break is not worth a card.
        backend.resumeReady({ break_start: now - 90000, break_end: now - 86400, away_seconds: 3600, returning_now: false,
                              items: [{ kind: "note", label: "Plan", entry_id: 7, at: now - 90000 }] })
        compare(card.visible, false)
        backend.resumeReady({ break_start: now - 3600, break_end: now, away_seconds: 3600, returning_now: true,
                              items: [{ kind: "note", label: "Harbour plan", entry_id: 7, at: now - 3600 }] })
        tryCompare(card, "visible", true)
        let opened = -1
        card.entryRequested.connect(id => opened = id)
        card.open(card.items[0])
        compare(opened, 7)
        compare(card.visible, false)
    }

    function test_encryptionWarningAndAcknowledgment() {
        const window = createTemporaryObject(ribbonWindow, testCase)
        verify(window)
        window.requestActivate()
        tryCompare(window, "active", true)
        const settings = findChild(window, "shellSettings")
        verify(settings)
        settings.acknowledgedEncryptionStatus = ""
        const dialog = findChild(window, "recordTrust")
        verify(dialog)
        backend.recordProtectionReady({status: "encrypted", gnome_marker: true, baloo_excluded: false})
        verify(window.gnomeIndexerMarker)
        compare(window.balooExcluded, false)
        verify(!dialog.visible)
        backend.recordProtectionReady({status: "unencrypted"})
        compare(window.encryptionStatus, "unencrypted")
        tryCompare(dialog, "visible", true)
        dialog.close()
        tryCompare(dialog, "visible", false)
        backend.recordProtectionReady({status: "unencrypted"})
        verify(!dialog.visible)
    }

    function test_themeControlsChangeWindowColour() {
        const window = createTemporaryObject(ribbonWindow, testCase)
        verify(window)
        const panel = findChild(window, "viewPanel")
        verify(panel)
        panel.themeEdited(3)
        compare(window.activeTheme.name, "Pine")
        compare(window.color, window.activeTheme.background)
        compare(panel.themeIndex, 3)
        panel.themeEdited(0)
        compare(window.activeTheme.name, "Graphite")
        compare(window.activeTheme.background, "#000000")
        compare(window.activeTheme.panel, "#000000")
        compare(window.activeTheme.accent, "#ffffff")
        compare(window.font.family, "Ubuntu")
    }

    function test_pinMoment() {
        const window = createTemporaryObject(ribbonWindow, testCase)
        verify(window)
        const pin = findChild(window, "pinMoment")
        verify(pin)
        window.selectMoment(3600)
        const card = {
            dominant_title: "Generated fixture",
            idle_seconds: 0,
            screenshot_ids: [],
            promoted_entry_id: null
        }
        backend.momentReady(3600, card)
        verify(pin.enabled)
        mouseClick(pin)
        compare(backend.pinRequested, 3600)
        verify(!pin.enabled)
        backend.momentPinned(3600, true)
        card.promoted_entry_id = 7
        backend.momentReady(3600, card)
        compare(findChild(pin, "promoteLabel").text, "Kept as T1")
        verify(!pin.enabled)
    }

}
