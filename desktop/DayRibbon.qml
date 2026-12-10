import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Dialogs as FileDialogs
import QtQuick.Layouts
import CortexOS

ApplicationWindow {
    id: window
    width: 1440
    height: 900
    minimumWidth: 360
    minimumHeight: 640
    visible: true
    title: recordBackend.isDemo ? qsTr("cortexOS · Demo") : qsTr("cortexOS")
    color: activeTheme.background
    font.family: "Ubuntu"
    Material.theme: Material.Dark
    Material.accent: activeTheme.accent
    Material.primary: activeTheme.accent
    Material.foreground: "#ffffff"
    Material.background: activeTheme.background

    property int dayOffset: 0
    property var hours: []
    property var activity: []
    property var currentMoment: null
    property real selected: -1
    property bool loadingMoment: false
    property bool pinPending: false
    property string error: ""
    property string captureNotice: ""
    property string encryptionStatus: ""
    property var backupReport: ({})
    // Good when the last backup is within twice the schedule; attention otherwise.
    readonly property string backupState: !backupReport.configured ? "attention"
        : (backupReport.last && Date.now() / 1000 - backupReport.last < 2 * 3600 * (backupReport.every_hours || 24)) ? "good" : "attention"
    readonly property string backupDetail: !backupReport.configured ? qsTr("No backup configured (cortexos backup setup <folder>)")
        : backupReport.last ? qsTr("Encrypted backup %1").arg(new Date(backupReport.last * 1000).toLocaleString(Qt.locale(), Locale.ShortFormat))
        : qsTr("Encrypted backups on; none made yet")
    property bool gnomeIndexerMarker: false
    property string recordPlatform: ""
    property bool otsConsent: false
    property string otsStatus: ""
    property var balooExcluded: null
    readonly property string encryptionLabel: {
        switch (encryptionStatus) {
        case "encrypted": return qsTr("Encrypted block device detected")
        case "unencrypted": return qsTr("Record volume has an unencrypted backing device")
        case "unknown": return qsTr("Could not verify the record volume’s encryption")
        default: return qsTr("Checking record volume encryption…")
        }
    }
    property real densityMax: hours.reduce((peak, hour) =>
        Math.max(peak, hour.authored + hour.activity + hour.ambient), 1)

    readonly property var defaultAppearance: ({form: "anatomy", layout: "spheres", labels: "hover", brightness: 1, quality: 3})
    property var canvasAppearance: defaultAppearance
    readonly property var themes: [
        {name: qsTr("Graphite"), background: "#000000", panel: "#000000", border: "#383838", accent: "#ffffff"},
        {name: qsTr("Midnight"), background: "#090b10", panel: "#10131b", border: "#232a36", accent: "#e5ecf7"},
        {name: qsTr("Ink"), background: "#080c12", panel: "#0f151f", border: "#222d3d", accent: "#dce8ff"},
        {name: qsTr("Pine"), background: "#080d0a", panel: "#0f1713", border: "#223028", accent: "#dceee0"},
        {name: qsTr("Ember"), background: "#0e0a09", panel: "#17110f", border: "#302420", accent: "#f5e1d8"},
        {name: qsTr("Plum"), background: "#0c0910", panel: "#15101b", border: "#2d2338", accent: "#ece0f7"},
        customTheme
    ]
    // The user's own theme, last in the list; its colours are edited in the View panel.
    readonly property var customTheme: {
        const fallback = {background: "#050505", panel: "#0d0d0d", border: "#333333", accent: "#ffffff"}
        let saved = {}
        try { saved = JSON.parse(shellSettings.customTheme) || {} } catch (error) {}
        const theme = {name: qsTr("Custom")}
        for (const key of Object.keys(fallback))
            theme[key] = /^#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?$/.test(saved[key] || "") ? saved[key] : fallback[key]
        return theme
    }
    readonly property var activeTheme: themes[shellSettings.themeIndex] || themes[0]
    Settings {
        id: shellSettings
        objectName: "shellSettings"
        category: "CanvasShell"
        property bool showViewPanel: false
        property bool splitCanvas: false
        property bool showForms: true
        property int themeIndex: 0
        property string customTheme: "{}"
        property string acknowledgedEncryptionStatus: ""
    }
    Shortcut {
        sequence: "V"
        onActivated: shellSettings.showViewPanel = !shellSettings.showViewPanel
    }

    readonly property bool compactShell: width < 1100
    // Phone widths: top-bar actions move into More so the bar never overflows.
    readonly property bool narrowShell: width < 600
    property string activeView: "brain"
    readonly property var railActions: [
        {key: "search", label: qsTr("Search"), icon: "⌕"},
        {key: "brain", label: qsTr("Brain"), icon: "◉"},
        {key: "today", label: qsTr("Today"), icon: "◷"},
        {divider: true},
        {key: "navigator", label: qsTr("Navigator"), icon: "⌖"},
        {key: "numbers", label: qsTr("Numbers"), icon: "▥"},
        {key: "cortex", label: qsTr("Cortex CLI"), icon: "⌘"},
        {key: "table", label: qsTr("Table"), icon: "▦"},
        {divider: true},
        {key: "you", label: qsTr("You"), icon: "◍"},
        {key: "lab", label: qsTr("Lab"), icon: "◈"},
        {key: "review", label: qsTr("Review"), icon: "✓"},
        {key: "files", label: qsTr("Files"), icon: "▱"},
        {key: "learn", label: qsTr("Learn"), icon: "◇"},
        {key: "add", label: qsTr("Add"), icon: "+"},
        {key: "capture", label: qsTr("Capture"), icon: "◌"},
        {key: "more", label: qsTr("More"), icon: "⋯"}
    ]
    readonly property var bottomActions: [
        {key: "brain", label: qsTr("Brain"), icon: "◉"},
        {key: "today", label: qsTr("Today"), icon: "◷"},
        {key: "notes", label: qsTr("Notes"), icon: "▱"},
        {key: "search", label: qsTr("Search"), icon: "⌕"},
        {key: "add", label: qsTr("Add"), icon: "+"},
        {key: "more", label: qsTr("More"), icon: "⋯"}
    ]

    function navigate(key) {
        switch (key) {
        case "brain":
            activeView = "brain"
            selected = -1
            currentMoment = null
            break
        case "today":
            activeView = "today"
            today.open()
            break
        case "notes": omnibox.showNotes(); break
        case "search": omnibox.open(); break
        case "navigator": navigator.open(); break
        case "numbers": numbers.open(); break
        case "cortex": cortexCli.open(); break
        case "studio": cortexStudio.open(); break
        case "table": tableBuilder.open(); break
        case "review": review.open(); break
        case "you": youView.open(); break
        case "lab": labView.open(); break
        case "learn": learnView.open(); break
        case "files": filesView.open(); break
        case "add": addNote.open(); break
        case "capture": capturePanel.open(); break
        case "more": navigationMenu.popup(); break
        case "protection": showRecordTrust(); break
        }
    }

    Menu {
        id: navigationMenu
        MenuItem { text: qsTr("Notes"); visible: !window.compactShell; onTriggered: window.navigate("notes") }
        MenuItem { text: qsTr("Navigator"); visible: window.compactShell; onTriggered: window.navigate("navigator") }
        MenuItem { text: qsTr("Numbers"); visible: window.compactShell; onTriggered: window.navigate("numbers") }
        MenuItem { text: qsTr("Table"); visible: window.compactShell; onTriggered: window.navigate("table") }
        MenuItem { text: qsTr("Review"); visible: window.compactShell; onTriggered: window.navigate("review") }
        MenuItem { text: qsTr("Files"); visible: window.compactShell; onTriggered: window.navigate("files") }
        MenuItem {
            text: qsTr("Focus brain"); visible: window.narrowShell; height: visible ? implicitHeight : 0
            onTriggered: if (brainCanvas.item) brainCanvas.item.brainFocused = !brainCanvas.item.brainFocused
        }
        MenuItem {
            text: qsTr("Neurons"); visible: window.narrowShell; height: visible ? implicitHeight : 0
            onTriggered: if (brainCanvas.item) brainCanvas.item.neuronMode = !brainCanvas.item.neuronMode
        }
        MenuItem {
            text: qsTr("Record protection"); visible: window.narrowShell; height: visible ? implicitHeight : 0
            onTriggered: window.showRecordTrust()
        }
        MenuItem { text: qsTr("Capture"); visible: window.compactShell; onTriggered: window.navigate("capture") }
        MenuItem {
            text: qsTr("Brain and cord")
            enabled: !!brainCanvas.item
            onTriggered: brainCanvas.item.atlas.bodyView ? brainCanvas.item.atlas.fit() : brainCanvas.item.atlas.showBody()
        }
        MenuItem {
            text: qsTr("Replay the day")
            enabled: !!brainCanvas.item
            onTriggered: brainCanvas.item.replaying ? brainCanvas.item.stopReplay() : brainCanvas.item.startReplay()
        }
        MenuItem {
            text: qsTr("Save brain picture")
            enabled: !!brainCanvas.item
            onTriggered: brainCanvas.item.saveSnapshot()
        }
        MenuItem { text: qsTr("Waves"); onTriggered: waves.open() }
        MenuItem { text: qsTr("Searches"); onTriggered: searches.open() }
        MenuItem { text: qsTr("Projects"); onTriggered: projects.open() }
        MenuItem { text: qsTr("Hosted lookup"); onTriggered: hostedLookup.open() }
        MenuItem { text: qsTr("Atlas licences"); onTriggered: licences.open() }
        MenuItem {
            text: qsTr("Daily note")
            enabled: recordBackend.vaultPath.length > 0
            onTriggered: recordBackend.openDailyNote(0)
        }
    }

    NavigatorDialog {
        id: navigator
        groups: brainCanvas.item?.navigatorGroups || []
        currentId: brainCanvas.item?.currentGroup?.id ?? -1
        onGroupChosen: group => {
            window.navigate("brain")
            brainCanvas.item?.jumpToGroup(group)
        }
    }

    AddNoteDialog { id: addNote }

    ReviewDialog { id: review }
    RetentionDialog { id: retention }
    TableDialog { id: tableBuilder }
    HostedDialog { id: hostedLookup }

    SpaceDialog { id: spaces }
    NumbersDialog { id: numbers }
    CortexCliDialog { id: cortexCli }
    CortexStudio { id: cortexStudio }
    YouDialog { id: youView }
    ResumeCard {
        id: resumeCard
        z: 40
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.rightMargin: 24
        anchors.bottomMargin: 104
        onEntryRequested: id => {
            window.navigate("brain")
            if (brainCanvas.item) brainCanvas.item.atlas.selected = id
            resumeCard.dismissed = true
        }
    }
    NudgeCard {
        id: nudgeCard
        z: 41
        anchors.right: parent.right
        anchors.bottom: resumeCard.visible ? resumeCard.top : parent.bottom
        anchors.rightMargin: 24
        anchors.bottomMargin: resumeCard.visible ? 12 : 104
    }
    LabDialog { id: labView }
    LearnDialog { id: learnView }
    FilesDialog { id: filesView; onVaultRequested: vault.open() }
    BlurDialog { id: blurRegions }
    WavesDialog { id: waves }
    SearchesDialog { id: searches }
    ProjectsDialog { id: projects }
    TodayDialog {
        id: today
        onRibbonRequested: { window.moveDay(-window.dayOffset); ribbon.forceActiveFocus() }
    }

    Omnibox {
        id: omnibox
        onTableRequested: tableBuilder.open()
        onSpaceRequested: name => spaces.showSpace(name)
        onStudioRequested: (page, entry) => { cortexStudio.openOn(page); if (entry > 0) cortexStudio.lookup(entry) }
        onDayRequested: date => {
            const now = new Date()
            const localDay = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate())
            const offset = Math.round((Date.parse(date + "T00:00:00Z") - localDay) / 86400000)
            window.moveDay(offset - window.dayOffset)
        }
    }
    Shortcut {
        sequence: "Ctrl+K"
        onActivated: omnibox.open()
    }

    FileDialogs.FolderDialog {
        id: chooseVault
        title: qsTr("Choose Markdown vault")
        onAccepted: recordBackend.selectVault(selectedFolder)
    }

    Dialog {
        id: vault
        title: qsTr("Markdown vault")
        anchors.centerIn: parent
        width: Math.min(480, window.width - 48)
        modal: true
        standardButtons: Dialog.Close
        background: Rectangle {
            color: window.activeTheme.panel
            border.width: 1
            border.color: window.activeTheme.border
            radius: 8
        }
        ColumnLayout {
            width: parent.width
            spacing: 12
            Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: recordBackend.vaultPath || qsTr("Choose a folder to import and watch its Markdown notes.")
            }
            Label {
                Layout.fillWidth: true
                visible: text.length > 0
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: recordBackend.vaultStatus
            }
            RowLayout {
                Button { text: qsTr("Choose folder…"); onClicked: chooseVault.open() }
                Button {
                    text: qsTr("Disconnect")
                    enabled: recordBackend.vaultPath.length > 0
                    onClicked: recordBackend.selectVault("")
                }
            }
            Label {
                visible: recordBackend.vaultPath.length > 0
                text: recordBackend.globalDailyShortcut ? qsTr("Global daily-note shortcut enabled")
                    : qsTr("Ctrl+Alt+D works inside cortexOS")
            }
        }
    }

    function moveDay(delta) {
        dayOffset += delta
        hours = []
        activity = []
        currentMoment = null
        selected = -1
        loadingMoment = false
        error = ""
        recordBackend.day(dayOffset)
    }

    function selectMoment(timestamp) {
        if (selected === timestamp)
            return
        selected = timestamp
        loadingMoment = true
        currentMoment = null
        recordBackend.moment(timestamp)
    }

    function selectSlot(index) {
        if (!hours.length)
            return
        const slot = Math.max(0, Math.min(hours.length * 12 - 1, index))
        selectMoment(hours[Math.floor(slot / 12)].start + 300 * (slot % 12))
    }

    function stepMoment(delta) {
        selectSlot(selected < 0 ? 0 : Math.floor((selected - hours[0].start) / 300) + delta)
    }

    function showRecordTrust() {
        recordTrust.open()
        if (!window.encryptionStatus)
            recordBackend.checkRecordEncryption()
    }

    Component.onCompleted: {
        recordBackend.day(0)
        resumeCard.load()
        nudgeCard.load()
        if (!recordBackend.isDemo)
            recordBackend.checkRecordEncryption()
        if (recordBackend.startWalkthrough)
            walkthrough.start()
        // Developer aid for screenshots: CORTEXOS_OPEN_VIEW opens one view after load.
        if (typeof startupView !== "undefined" && startupView.length && !startupView.startsWith("entry:") && startupView !== "body")
            startupTimer.start()
    }
    Timer {
        id: startupTimer
        interval: 1500
        onTriggered: startupView === "waves" ? waves.open() : startupView === "blur" ? blurRegions.open() : window.navigate(startupView)
    }

    Timer {
        interval: 15000
        repeat: true
        running: window.visible && window.dayOffset === 0
        onTriggered: recordBackend.day(0)
    }

    Shortcut {
        sequence: "Ctrl+Alt+Meta+P"
        context: Qt.ApplicationShortcut
        onActivated: panic.open()
    }
    // Private mode for 30 minutes, on every linked device.
    Shortcut {
        sequence: "Ctrl+Alt+Shift+P"
        context: Qt.ApplicationShortcut
        onActivated: recordBackend.captureStatus(3, "30")
    }

    Dialog {
        id: licences
        title: qsTr("Atlas licences")
        anchors.centerIn: parent
        width: 480
        modal: true
        standardButtons: Dialog.Close
        background: Rectangle {
            color: window.activeTheme.panel
            border.width: 1
            border.color: window.activeTheme.border
            radius: 8
        }

        contentItem: Label {
            wrapMode: Text.Wrap
            textFormat: Text.RichText
            text: qsTr("<p>Adapted meshes from <a href='https://github.com/Z-Anatomy/Models-of-human-anatomy'>Z-Anatomy</a> by Gauthier Kervyn and contributors, licensed under <a href='https://creativecommons.org/licenses/by-sa/4.0/'>CC BY-SA 4.0</a>.</p><p>Includes geometry based on <a href='https://lifesciencedb.jp/bp3d/'>BodyParts3D</a>, Database Center for Life Science, originally licensed under <a href='https://creativecommons.org/licenses/by-sa/2.1/jp/'>CC BY-SA 2.1 Japan</a>.</p><p>cortexOS groups and triangulates selected structures, drops faces that reference missing vertices, and converts the coordinates to Y-up. The adapted atlas is distributed under CC BY-SA 4.0.</p>")
            onLinkActivated: link => Qt.openUrlExternally(link)
        }
    }

    Dialog {
        id: panic
        anchors.centerIn: parent
        title: qsTr("Discard recent capture")
        modal: true
        standardButtons: Dialog.Cancel
        background: Rectangle {
            color: window.activeTheme.panel
            border.width: 1
            border.color: window.activeTheme.border
            radius: 8
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 12
            Label {
                text: qsTr("Pause capture and permanently discard recent capture from this record.")
                wrapMode: Text.Wrap
                Layout.preferredWidth: 400
            }
            RowLayout {
                Label { text: qsTr("Minutes") }
                SpinBox { id: panicMinutes; from: 1; to: 1440; value: 5; editable: true }
            }
            Button {
                text: qsTr("Pause and discard")
                onClicked: {
                    recordBackend.discardRecentCapture(panicMinutes.value)
                    panic.close()
                }
            }
        }
    }

    Dialog {
        id: capturePanel
        anchors.centerIn: parent
        title: qsTr("Capture")
        modal: true
        width: 512
        standardButtons: Dialog.Close
        background: Rectangle {
            color: window.activeTheme.panel
            border.width: 1
            border.color: window.activeTheme.border
            radius: 8
        }
        property var report: null

        onOpened: recordBackend.captureStatus(0, "")

        Timer {
            interval: 3000
            repeat: true
            running: capturePanel.visible
            onTriggered: recordBackend.captureStatus(0, "")
        }

        ColumnLayout {
            anchors.fill: parent
            spacing: 8
            Button {
                enabled: Boolean(capturePanel.report)
                text: capturePanel.report && capturePanel.report.paused
                    ? qsTr("Resume capture") : qsTr("Pause capture")
                onClicked: recordBackend.captureStatus(capturePanel.report.paused ? 2 : 1, "")
            }
            Button {
                objectName: "privateMode"
                visible: Boolean(capturePanel.report) && !capturePanel.report.paused
                text: qsTr("Private for 30 minutes")
                onClicked: recordBackend.captureStatus(3, "30")
            }
            Label {
                objectName: "privateUntil"
                visible: Boolean(capturePanel.report && capturePanel.report.paused_until)
                text: visible
                    ? qsTr("Private until %1, on every linked device. Capture resumes by itself.")
                        .arg(Qt.formatTime(new Date(capturePanel.report.paused_until * 1000), Qt.locale().timeFormat(Locale.ShortFormat)))
                    : ""
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            Button { text: qsTr("Discard recent capture…"); onClicked: panic.open() }
            Button { text: qsTr("Retention…"); onClicked: retention.open() }
            Button { text: qsTr("Blur regions…"); onClicked: blurRegions.open() }
            Repeater {
                model: capturePanel.report ? capturePanel.report.sources : []
                RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    Label {
                        text: modelData.id
                        Layout.fillWidth: true
                    }
                    Label {
                        text: qsTr("%1 stored").arg(modelData.count)
                    }
                    Label {
                        text: modelData.last_capture === null ? qsTr("Never captured")
                            : Qt.formatDateTime(new Date(modelData.last_capture * 1000), Qt.locale().dateTimeFormat(Locale.ShortFormat))
                    }
                    Button {
                        text: modelData.paused ? qsTr("Resume") : qsTr("Pause")
                        onClicked: recordBackend.captureStatus(modelData.paused ? 2 : 1, modelData.id)
                    }
                }
            }
        }
    }

    Dialog {
        id: recordTrust
        objectName: "recordTrust"
        title: qsTr("Record protection")
        anchors.centerIn: parent
        modal: true
        width: Math.min(window.width - 32, 440)
        standardButtons: Dialog.Close
        background: Rectangle {
            color: window.activeTheme.panel
            border.width: 1
            border.color: window.activeTheme.border
            radius: 8
        }
        onOpened: recordBackend.timestamps(["--ots-consent"])
        onClosed: if (window.encryptionStatus)
            shellSettings.acknowledgedEncryptionStatus = window.encryptionStatus
        contentItem: ColumnLayout {
            spacing: 8
            Label {
                Layout.fillWidth: true
                text: window.encryptionLabel
                wrapMode: Text.WordWrap
            }
            Label {
                Layout.fillWidth: true
                visible: window.recordPlatform === "windows" || window.recordPlatform === "macos"
                text: window.recordPlatform === "windows"
                      ? (window.gnomeIndexerMarker ? qsTr("Excluded from Windows Search")
                                                   : qsTr("Not yet excluded from Windows Search"))
                      : (window.gnomeIndexerMarker ? qsTr("Excluded from Spotlight")
                                                   : qsTr("Spotlight exclusion marker missing"))
                wrapMode: Text.WordWrap
            }
            Label {
                Layout.fillWidth: true
                visible: window.recordPlatform === "linux"
                text: window.gnomeIndexerMarker ? qsTr("GNOME search exclusion marker present")
                                                 : qsTr("GNOME search exclusion marker missing")
                wrapMode: Text.WordWrap
            }
            // Consent sheet for the only outbound route this dialog offers.
            Rectangle { Layout.fillWidth: true; Layout.topMargin: 8; height: 1; color: "#383838" }
            Label {
                Layout.fillWidth: true
                font.weight: Font.Medium
                text: qsTr("Timestamp proofs")
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: "#8c8c8c"
                text: qsTr("When on, Stamp sends one 32-byte checkpoint hash of the record to four public OpenTimestamps calendars. No entry content leaves this computer. Proofs are kept in the record and can be checked offline or with the standard ots client.")
            }
            RowLayout {
                Layout.fillWidth: true
                Switch {
                    id: otsConsent
                    text: checked ? qsTr("On") : qsTr("Off")
                    checked: window.otsConsent
                    onToggled: recordBackend.timestamps(["--ots-consent", checked ? "on" : "off"])
                }
                Item { Layout.fillWidth: true }
                Button {
                    text: qsTr("Stamp now")
                    enabled: otsConsent.checked
                    onClicked: { window.otsStatus = qsTr("Sending checkpoint"); recordBackend.timestamps(["--ots-stamp"]) }
                }
            }
            Label {
                Layout.fillWidth: true
                visible: window.otsStatus.length > 0
                wrapMode: Text.WordWrap
                text: window.otsStatus
            }
            Label {
                Layout.fillWidth: true
                visible: window.recordPlatform === "linux"
                text: window.balooExcluded === true ? qsTr("KDE file search exclusion configured")
                     : window.balooExcluded === false ? qsTr("KDE file search exclusion missing")
                     : qsTr("KDE file search configuration unavailable")
                wrapMode: Text.WordWrap
            }
        }
    }

    Connections {
        target: recordBackend
        function onRecordProtectionReady(report) {
            const status = report.status
            window.encryptionStatus = status
            window.recordPlatform = report.platform || ""
            window.gnomeIndexerMarker = report.gnome_marker === true
            window.balooExcluded = report.baloo_excluded
            window.backupReport = report.backup || ({})
            if (!recordBackend.isDemo && status !== "encrypted"
                    && status !== shellSettings.acknowledgedEncryptionStatus)
                recordTrust.open()
        }
        function onTimestampsReady(action, report) {
            if (action === "--ots-consent")
                window.otsConsent = report.consent === true
            else if (action === "--ots-stamp")
                window.otsStatus = qsTr("Checkpoint %1 sent to %2 calendars; the proof completes once Bitcoin confirms it.")
                    .arg(report.id).arg(report.pending.length)
        }
        function onTimestampsFailed(reason) { window.otsStatus = reason }
        function onCanvasViewReady(view) {
            window.canvasAppearance = Object.assign({}, window.defaultAppearance, view.appearance || {})
        }
        function onVaultUpdated() {
            recordBackend.loadBrainPoints()
            recordBackend.day(window.dayOffset)
        }
        function onCaptureDiscarded(report) {
            window.captureNotice = qsTr("Capture paused. Discarded %1 entries, %2 moments, and %3 screenshots.")
                .arg(report.activity).arg(report.moments).arg(report.screenshots)
            window.moveDay(0)
            recordBackend.captureStatus(0, "")
        }
        function onCaptureReady(report) { capturePanel.report = report }
        function onRibbonReady(data) { window.hours = data }
        function onSpineRungsReady(rungs) { window.activity = rungs }
        function onRungPromoted(count) {
            if (count > 0)
                recordBackend.day(window.dayOffset)
        }
        function onMomentReady(timestamp, data) {
            if (timestamp === window.selected) {
                window.currentMoment = data
                window.loadingMoment = false
            }
        }
        function onMomentPinned(timestamp, success) {
            window.pinPending = false
            if (timestamp !== window.selected)
                return
            if (success)
                recordBackend.moment(timestamp)
            else
                window.error = qsTr("Could not pin the moment.")
        }
        function onQueryFailed(message) {
            window.error = message
            window.loadingMoment = false
        }
    }

    component TopBarAction: ToolButton {
        id: topBtn
        implicitHeight: 28
        leftPadding: 12
        rightPadding: 12
        topPadding: 0
        bottomPadding: 0
        hoverEnabled: true
        background: Rectangle {
            radius: 6
            color: topBtn.checked ? window.activeTheme.accent
                : topBtn.hovered || topBtn.visualFocus ? "#1a1a1a" : "transparent"
            border.width: topBtn.checked || topBtn.visualFocus ? 1 : 0
            border.color: window.activeTheme.accent
        }
        contentItem: Label {
            text: topBtn.text
            font.pixelSize: 13
            font.weight: topBtn.checked ? Font.Medium : Font.Normal
            color: topBtn.checked ? "#000000" : topBtn.hovered ? "#ffffff" : "#d4d4d4"
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
        }
    }

    Rectangle {
        id: topBar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: window.compactShell ? 40 : 0
        visible: window.compactShell
        color: window.activeTheme.panel
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: 1
            color: window.activeTheme.border
        }
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 12
            anchors.rightMargin: 12
            spacing: 8
            ToolButton {
                id: wordmarkBtn
                implicitHeight: 28
                leftPadding: 8
                rightPadding: 8
                topPadding: 0
                bottomPadding: 0
                hoverEnabled: true
                text: qsTr("cortexOS")
                Accessible.name: qsTr("cortexOS mindspaces")
                onClicked: spaces.showSpace("")
                background: Rectangle {
                    radius: 6
                    color: wordmarkBtn.hovered || wordmarkBtn.visualFocus ? "#1a1a1a" : "transparent"
                    border.width: wordmarkBtn.visualFocus ? 1 : 0
                    border.color: window.activeTheme.accent
                }
                contentItem: Label {
                    text: wordmarkBtn.text
                    font.pixelSize: 16
                    font.weight: Font.Medium
                    color: "#ffffff"
                    verticalAlignment: Text.AlignVCenter
                }
            }
            Item { Layout.fillWidth: true }
            TopBarAction {
                visible: !window.narrowShell
                text: qsTr("Focus brain")
                checkable: true
                checked: Boolean(brainCanvas.item?.brainFocused)
                onClicked: if (brainCanvas.item) brainCanvas.item.brainFocused = checked
            }
            TopBarAction {
                visible: !window.narrowShell
                text: qsTr("Neurons")
                checkable: true
                checked: Boolean(brainCanvas.item?.neuronMode)
                onClicked: if (brainCanvas.item) brainCanvas.item.neuronMode = checked
            }
            TopBarAction {
                visible: window.compactShell && !window.narrowShell
                text: qsTr("Record protection")
                onClicked: window.showRecordTrust()
            }
            TopBarAction {
                text: qsTr("View")
                checkable: true
                checked: shellSettings.showViewPanel
                onClicked: shellSettings.showViewPanel = checked
            }
            ToolButton {
                id: themeChip
                implicitWidth: 32
                implicitHeight: 28
                padding: 0
                hoverEnabled: true
                Accessible.name: qsTr("Theme: %1").arg(window.activeTheme.name)
                onClicked: shellSettings.showViewPanel = !shellSettings.showViewPanel
                background: Rectangle {
                    radius: 6
                    color: themeChip.hovered || themeChip.visualFocus ? "#1a1a1a" : "transparent"
                    border.width: themeChip.visualFocus ? 1 : 0
                    border.color: window.activeTheme.accent
                }
                contentItem: Item {
                    Rectangle {
                        anchors.centerIn: parent
                        width: 20
                        height: 14
                        radius: 3
                        color: window.activeTheme.background
                        border.width: 1
                        border.color: window.activeTheme.accent
                        Rectangle {
                            anchors.centerIn: parent
                            width: 4
                            height: 4
                            radius: 2
                            color: window.activeTheme.accent
                        }
                    }
                }
                ToolTip.visible: hovered
                ToolTip.text: window.activeTheme.name
            }
        }
    }

    Sidebar {
        id: rail
        anchors.left: parent.left
        anchors.top: topBar.bottom
        anchors.bottom: parent.bottom
        width: visible ? 176 : 0
        visible: !window.compactShell
        active: window.activeView
        entries: brainCanvas.item?.entries || []
        groups: navigator.groups
        currentGroup: navigator.currentId
        palette: recordBackend.dataPalette
        protection: window.encryptionLabel
        onActivated: key => window.navigate(key)
        onMapRequested: navigator.open()
    }

    // Health: encryption, backup and indexing as three 7 px dots. Filled is good, hollow needs
    // attention, the red role is failing. Each opens record protection.
    VizFrame {
        anchors.right: rail.right
        anchors.rightMargin: 12
        anchors.bottom: rail.bottom
        anchors.bottomMargin: 14
        width: 36
        height: 8
        visible: rail.visible
        canvas: healthDots
        HealthDotsViz {
            id: healthDots
            anchors.fill: parent
            Accessible.name: window.encryptionLabel
            checks: [
                { id: "encryption", detail: window.encryptionLabel,
                  state: window.encryptionStatus === "encrypted" ? "good" : "attention" },
                { id: "backup", state: window.backupState, detail: window.backupDetail },
                { id: "indexing",
                  state: window.recordPlatform === "linux"
                         ? (window.gnomeIndexerMarker && window.balooExcluded !== false ? "good" : "attention")
                         : (window.gnomeIndexerMarker ? "good" : "attention"),
                  detail: window.gnomeIndexerMarker ? qsTr("Excluded from OS search") : qsTr("Not excluded from OS search") },
            ]
            onOpened: window.showRecordTrust()
        }
    }

    NavigationRail {
        id: compactBar
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: visible ? 56 : 0
        visible: window.compactShell
        compact: true
        active: window.activeView
        actions: window.bottomActions
        surfaceColor: window.activeTheme.panel
        borderColor: window.activeTheme.border
        accentColor: window.activeTheme.accent
        onActivated: key => window.navigate(key)
    }

    ViewPanel {
        id: viewPanel
        objectName: "viewPanel"
        z: 5
        anchors.top: topBar.bottom
        anchors.topMargin: 44
        anchors.right: parent.right
        anchors.rightMargin: 12 + (brainCanvas.item ? brainCanvas.item.detailWidth : 0)
        width: 248
        height: Math.min(560, window.height - topBar.height - compactBar.height - 64)
        atlas: brainCanvas.item ? brainCanvas.item.atlas : null
        visible: shellSettings.showViewPanel
        appearance: window.canvasAppearance
        themes: window.themes
        themeIndex: shellSettings.themeIndex
        activeTheme: window.activeTheme
        onThemeEdited: index => shellSettings.themeIndex = index
        onCustomThemeEdited: theme => shellSettings.customTheme = JSON.stringify(
            {background: theme.background, panel: theme.panel, border: theme.border, accent: theme.accent})
        onScreenshotRequested: if (brainCanvas.item) brainCanvas.item.saveSnapshot()
        onAppearanceEdited: patch => {
            window.canvasAppearance = Object.assign({}, window.canvasAppearance, patch)
            recordBackend.patchCanvasView({appearance: patch})
        }
        onTableRequested: tableBuilder.open()
        split: shellSettings.splitCanvas
        onSplitEdited: enabled => shellSettings.splitCanvas = enabled
        demoAvailable: !recordBackend.isDemo
        onDemoRequested: recordBackend.openDemo(false)
        onWalkthroughRequested: {
            if (recordBackend.isDemo)
                walkthrough.start()
            else
                recordBackend.openDemo(true)
        }
        onCloseRequested: shellSettings.showViewPanel = false
    }

    ColumnLayout {
        id: stage
        anchors.top: topBar.bottom
        anchors.left: rail.right
        anchors.right: parent.right
        anchors.bottom: compactBar.top
        anchors.bottomMargin: 8
        spacing: 4

        Label {
            visible: window.error.length > 0
            text: window.error
            color: "#ffffff"
            font.pixelSize: 13
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Label {
            visible: window.captureNotice.length > 0
            text: window.captureNotice
            color: "#8c8c8c"
            font.pixelSize: 13
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 12
            Loader {
                id: brainCanvas
                Layout.preferredWidth: 1
                Layout.fillHeight: true
                Layout.fillWidth: true
                source: typeof atlasInputPath !== "undefined" && atlasInputPath.length
                    ? "AtlasCanvas.qml" : ""
                onLoaded: {
                    item.formsVisible = Qt.binding(() => shellSettings.showForms && !window.narrowShell)
                    item.formsCloseRequested.connect(() => shellSettings.showForms = false)
                    item.appearance = Qt.binding(() => window.canvasAppearance)
                    item.activity = Qt.binding(() => window.activity)
                    item.dayHours = Qt.binding(() => window.hours)
                    item.ribbonTime = Qt.binding(() => window.selected)
                }
            }
            Rectangle {
                visible: comparisonLoader.active
                Layout.fillHeight: true
                Layout.preferredWidth: 1
                color: window.activeTheme.border
            }
            Loader {
                id: comparisonLoader
                active: shellSettings.splitCanvas && !!brainCanvas.item
                visible: active
                Layout.fillHeight: true
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                source: active ? "ComparisonCanvas.qml" : ""
                onLoaded: {
                    item.atlasPath = atlasInputPath
                    item.entries = Qt.binding(() => brainCanvas.item?.entries || [])
                    item.groups = Qt.binding(() => brainCanvas.item?.navigatorGroups || [])
                }
            }
        }

        Walkthrough {
            id: walkthrough
            Layout.fillWidth: true
            onPreviewRequested: step => {
                switch (step) {
                case 0:
                    recordBackend.patchCanvasView({focused: false, neurons: false, entry_id: 0,
                                                  filter: null, appearance: {form: "anatomy"}})
                    break
                case 1:
                    recordBackend.patchCanvasView({focused: true, neurons: false, entry_id: 0,
                                                  filter: null, appearance: {form: "anatomy"}})
                    break
                case 2:
                    recordBackend.patchCanvasView({focused: false, neurons: true, entry_id: 1,
                                                  filter: null, appearance: {form: "anatomy"}})
                    break
                case 3:
                    recordBackend.patchCanvasView({focused: false, neurons: false, entry_id: 0,
                                                  appearance: {form: "layout", layout: "spheres"}})
                    break
                case 4:
                    recordBackend.patchCanvasView({neurons: false, appearance: {form: "layout", layout: "tree"}})
                    break
                case 5: tableBuilder.open(); break
                case 6: waves.open(); break
                case 7: review.open(); break
                case 8: spaces.open(); break
                }
            }
        }

        // The five-minute moment under the selection: focus, titles, clipboard, screenshots,
        // idle time, commands and system events, with Promote to T1.
        MomentCard {
            Layout.fillWidth: true
            visible: window.selected >= 0
            promoteName: "pinMoment"
            moment: window.currentMoment
            busy: window.loadingMoment
            pending: window.pinPending
            onPromoteRequested: {
                window.pinPending = true
                recordBackend.pinMoment(window.selected)
            }
            onCloseRequested: window.selected = -1
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 16
            Layout.rightMargin: 16
            spacing: 8
            ToolButton {
                text: qsTr("‹")
                Accessible.name: qsTr("Previous day")
                onClicked: window.moveDay(-1)
            }
            Label {
                text: {
                    const day = new Date()
                    day.setDate(day.getDate() + window.dayOffset)
                    return Qt.formatDate(day, Qt.locale().dateFormat(Locale.LongFormat))
                }
                font.pixelSize: 11
                color: Qt.rgba(1, 1, 1, 0.8)
            }
            ToolButton {
                text: qsTr("›")
                Accessible.name: qsTr("Next day")
                enabled: window.dayOffset < 0
                onClicked: window.moveDay(1)
            }
        }

        Item {
            id: ribbon
            objectName: "dayRibbon"
            Layout.fillWidth: true
            Layout.leftMargin: 16
            Layout.rightMargin: 16
            Layout.preferredHeight: 56
            activeFocusOnTab: true
            Accessible.name: qsTr("Day ribbon")
            Keys.onLeftPressed: window.stepMoment(-1)
            Keys.onRightPressed: window.stepMoment(1)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home || event.key === Qt.Key_End) {
                    window.selectSlot(event.key === Qt.Key_Home ? 0 : window.hours.length * 12 - 1)
                    event.accepted = true
                }
            }

            // Hourly density as the shared GPU ribbon: sqrt-scaled bars, failure ticks, hours
            // outside the period left empty. Drag sets the global period; a click opens the moment.
            VizFrame {
                anchors.fill: parent
                canvas: ribbonViz
                railLabel: qsTr("Open Today")
                plotArea: ribbonViz.plot
                DayRibbonViz {
                    id: ribbonViz
                    anchors.fill: parent
                    hueRole: "mint"
                    hours: window.hours
                    dayStart: window.hours.length ? window.hours[0].start : 0
                    Accessible.name: qsTr("Day ribbon")
                    onMomentRequested: (time) => {
                        window.selectMoment(time)
                        ribbon.forceActiveFocus()
                    }
                }
                Rectangle {
                    visible: ribbonViz.dragging
                    x: ribbonViz.dragFrom
                    width: ribbonViz.dragTo - ribbonViz.dragFrom
                    y: ribbonViz.plot.y
                    height: ribbonViz.plot.height
                    color: Tokens.faint
                    border.color: Tokens.ink
                }
            }

            Rectangle {
                visible: window.selected >= 0 && window.hours.length > 0
                x: visible ? ribbon.width * (0.5 + (window.selected - window.hours[0].start) / 300)
                    / (window.hours.length * 12) - width / 2 : 0
                width: 2
                height: ribbon.height - 22
                color: "#ffffff"
                opacity: 0.65
            }
        }
    }

    Row {
        z: 6
        anchors.top: topBar.bottom
        anchors.topMargin: 12
        anchors.right: parent.right
        anchors.rightMargin: 14 + (brainCanvas.item ? brainCanvas.item.detailWidth : 0)
        spacing: 6
        visible: !!brainCanvas.item
        Repeater {
            model: [
                {key: "forms", glyph: "⌗", label: qsTr("Forms")},
                {key: "view", glyph: "◐", label: qsTr("View")}
            ]
            AbstractButton {
                id: cornerButton
                required property var modelData
                readonly property bool on: modelData.key === "forms" ? shellSettings.showForms : shellSettings.showViewPanel
                width: 24
                height: 24
                hoverEnabled: true
                Accessible.name: modelData.label
                Accessible.checked: on
                ToolTip.visible: hovered
                ToolTip.text: modelData.label
                onClicked: {
                    if (modelData.key === "forms")
                        shellSettings.showForms = !shellSettings.showForms
                    else
                        shellSettings.showViewPanel = !shellSettings.showViewPanel
                }
                background: Rectangle {
                    radius: 3
                    color: cornerButton.on ? "#ffffff" : cornerButton.hovered ? Qt.rgba(1, 1, 1, 0.1) : "transparent"
                    border.width: 1
                    border.color: cornerButton.on || cornerButton.visualFocus ? "#ffffff" : Qt.rgba(1, 1, 1, 0.22)
                }
                contentItem: Label {
                    text: cornerButton.modelData.glyph
                    font.pixelSize: 12
                    color: cornerButton.on ? "#000000" : "#ffffff"
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
            }
        }
    }

    // ---- Developer: one form on start, or the scripted tour (see main.cpp) --------------------
    property string tourCaption: ""
    property int tourStep: -1
    readonly property var tourSteps: {
        const forms = () => brainCanvas.item ? brainCanvas.item.forms : null
        const atlas = () => brainCanvas.item ? brainCanvas.item.atlas : null
        const pick = (form, extra) => () => {
            const f = forms()
            if (!f) return
            f.choose(form)
            for (const key in (extra || {}))
                f.setOption(key, extra[key])
        }
        const palette = name => () => { Palettes.active = name }
        const open = dialog => () => dialog.open()
        const close = dialog => () => dialog.close()
        return [
            {ms: 3500, caption: qsTr("your record, as a brain"), run: () => { pick("anatomy")(); atlas().turning = true; atlas().turnSpeed = 2 }},
            {ms: 4200, caption: qsTr("anatomy → layout"), run: () => { atlas().turning = false; forms().setOption("lastLayout", "wheel"); forms().glide(1, 3200) }},
            {ms: 3600, caption: qsTr("wheel · month × what it is"), run: () => {}},
            {ms: 3400, caption: qsTr("grid · folder × what it is"), run: pick("grid")},
            {ms: 3400, caption: qsTr("ribbon · month × folder"), run: pick("ribbon")},
            {ms: 3600, caption: qsTr("spheres · folder × year"), run: () => { pick("spheres")(); atlas().turning = true }},
            {ms: 3600, caption: qsTr("shells · year × folder"), run: pick("shells")},
            {ms: 3400, caption: qsTr("clusters · 2D"), run: () => { atlas().turning = false; pick("clusters", {threeD: false})() }},
            {ms: 3600, caption: qsTr("clusters · 3D"), run: () => { forms().setOption("threeD", true); atlas().turning = true }},
            {ms: 3400, caption: qsTr("folders · boxes"), run: () => { atlas().turning = false; pick("folders", {tree: false})() }},
            {ms: 3400, caption: qsTr("folders · tree"), run: () => forms().setOption("tree", true)},
            {ms: 3600, caption: qsTr("stream · which topics rose and fell?"), run: () => { palette("Ocean")(); forms().setOption("tree", false); pick("stream")() }},
            {ms: 3400, caption: qsTr("flow · when did the lead change?"), run: pick("flow")},
            {ms: 3600, caption: qsTr("chord · which areas are connected?"), run: () => { palette("Lava")(); pick("chord")() }},
            {ms: 3200, caption: qsTr("clock · when in the day?"), run: pick("clock")},
            {ms: 3200, caption: qsTr("calendar · which days?"), run: pick("calendar")},
            {ms: 3400, caption: qsTr("returns · when do ideas come back?"), run: pick("returns")},
            {ms: 3200, caption: qsTr("lifelines · how long has each lived?"), run: () => { palette("Forest")(); pick("lifelines")() }},
            {ms: 3200, caption: qsTr("balance · what grew, what faded?"), run: pick("balance")},
            {ms: 3600, caption: qsTr("waves · when was each topic active?"), run: pick("waves")},
            {ms: 3200, caption: qsTr("columns · how much, over time?"), run: () => { palette("Aurora")(); pick("columns")() }},
            {ms: 3200, caption: qsTr("bars · what holds the most?"), run: pick("bars")},
            {ms: 3400, caption: qsTr("ranks · who led each month?"), run: pick("ranks")},
            {ms: 3200, caption: qsTr("quiet · when did I go quiet?"), run: pick("quiet")},
            {ms: 3600, caption: qsTr("counts on, coloured by source"), run: () => { palette("Sunset")(); pick("clusters", {threeD: false, counts: true, colourBy: "source"})() }},
            {ms: 4200, caption: qsTr("layout → anatomy"), run: () => { forms().setOption("counts", false); forms().setOption("colourBy", "folder"); forms().glide(0, 3200) }},
            {ms: 3200, caption: qsTr("view · palette, motion, display"), run: () => { palette("Default")(); pick("anatomy")(); shellSettings.showViewPanel = true; atlas().turning = true }},
            {ms: 3400, caption: qsTr("open an entry"), run: () => {
                shellSettings.showViewPanel = false
                atlas().turning = false
                const entries = brainCanvas.item.entries
                let best = entries[0]
                for (const e of entries) if (e.words > (best ? best.words : 0)) best = e
                if (best) atlas().selected = best.id
            }},
            {ms: 2600, caption: qsTr("ask or search"), run: () => { atlas().selected = 0; omnibox.open() }},
            {ms: 2600, caption: qsTr("today"), run: () => { omnibox.close(); today.open() }},
            {ms: 2600, caption: qsTr("numbers"), run: () => { today.close(); numbers.open() }},
            {ms: 2600, caption: qsTr("lab"), run: () => { numbers.close(); labView.open() }},
            {ms: 2600, caption: qsTr("learn"), run: () => { labView.close(); learnView.open() }},
            {ms: 2600, caption: qsTr("you"), run: () => { learnView.close(); youView.open() }},
            {ms: 2600, caption: qsTr("living files"), run: () => { youView.close(); filesView.open() }},
            {ms: 2600, caption: qsTr("review"), run: () => { filesView.close(); review.open() }},
            {ms: 3000, caption: qsTr("cortexOS"), run: () => { review.close(); atlas().turning = true }},
        ]
    }
    Timer {
        id: tourTimer
        repeat: false
        onTriggered: {
            window.tourStep++
            if (window.tourStep >= window.tourSteps.length) {
                window.tourCaption = ""
                console.warn("TOUR done")
                return
            }
            const step = window.tourSteps[window.tourStep]
            window.tourCaption = step.caption
            console.warn("TOUR step", window.tourStep, Date.now(), step.caption)
            step.run()
            interval = step.ms
            start()
        }
    }
    Timer {
        // Wait for the brain to load, then open on the requested form or start the tour.
        interval: 500
        repeat: true
        running: true
        onTriggered: {
            if (!brainCanvas.item || !brainCanvas.item.entries.length)
                return
            stop()
            const dev = (typeof devForm !== "undefined" && devForm.length) || (typeof devTour !== "undefined" && devTour)
            if (dev) {
                // A clean stage for screenshots and the tour: everything in view, no panels open.
                VizState.setPeriodPreset("all")
                shellSettings.showViewPanel = false
                shellSettings.showForms = true
                brainCanvas.item.atlas.selected = 0
            }
            // CORTEXOS_FORM=you opens the You dialog instead of a form (screenshots only).
            if (typeof devForm !== "undefined" && devForm === "you")
                youView.open()
            else if (typeof devForm !== "undefined" && devForm.length)
                brainCanvas.item.forms.choose(devForm)
            if (typeof devTour !== "undefined" && devTour) {
                brainCanvas.item.forms.choose("anatomy")
                tourTimer.interval = 5000
                tourTimer.start()
            }
        }
    }
    Label {
        z: 20
        visible: window.tourCaption.length > 0 && (typeof devTourCaptions === "undefined" || devTourCaptions)
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 92
        text: window.tourCaption
        font.pixelSize: 22
        font.weight: Font.Medium
        color: "#ffffff"
        style: Text.Outline
        styleColor: "#000000"
    }
}

