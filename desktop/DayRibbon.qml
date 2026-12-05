import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Dialogs as FileDialogs
import QtQuick.Layouts
import Corpusbrain

ApplicationWindow {
    id: window
    width: 1440
    height: 900
    minimumWidth: 1024
    minimumHeight: 700
    visible: true
    title: recordBackend.isDemo ? qsTr("corpusbrain · Demo") : qsTr("corpusbrain")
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
        {name: qsTr("Graphite"), background: "#000000", panel: "#0a0a0a", border: "#262626", accent: "#ffffff"},
        {name: qsTr("Midnight"), background: "#090b10", panel: "#10131b", border: "#232a36", accent: "#e5ecf7"},
        {name: qsTr("Ink"), background: "#080c12", panel: "#0f151f", border: "#222d3d", accent: "#dce8ff"},
        {name: qsTr("Pine"), background: "#080d0a", panel: "#0f1713", border: "#223028", accent: "#dceee0"},
        {name: qsTr("Ember"), background: "#0e0a09", panel: "#17110f", border: "#302420", accent: "#f5e1d8"},
        {name: qsTr("Plum"), background: "#0c0910", panel: "#15101b", border: "#2d2338", accent: "#ece0f7"}
    ]
    readonly property var activeTheme: themes[shellSettings.themeIndex] || themes[0]
    Settings {
        id: shellSettings
        objectName: "shellSettings"
        category: "CanvasShell"
        property bool showViewPanel: false
        property bool splitCanvas: false
        property int themeIndex: 0
        property string acknowledgedEncryptionStatus: ""
    }
    Shortcut {
        sequence: "V"
        onActivated: shellSettings.showViewPanel = !shellSettings.showViewPanel
    }

    readonly property bool compactShell: width < 1100
    property string activeView: "brain"
    readonly property var railActions: [
        {key: "search", label: qsTr("Search"), icon: "⌕"},
        {key: "brain", label: qsTr("Brain"), icon: "◉"},
        {key: "today", label: qsTr("Today"), icon: "◷"},
        {divider: true},
        {key: "navigator", label: qsTr("Navigator"), icon: "⌖"},
        {key: "numbers", label: qsTr("Numbers"), icon: "▥"},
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
        case "table": tableBuilder.open(); break
        case "review": review.open(); break
        case "you": youView.open(); break
        case "lab": labView.open(); break
        case "learn": learnView.open(); break
        case "files": filesView.open(); break
        case "add": addNote.open(); break
        case "capture": capturePanel.open(); break
        case "more": navigationMenu.popup(); break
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
        MenuItem { text: qsTr("Capture"); visible: window.compactShell; onTriggered: window.navigate("capture") }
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
    YouDialog { id: youView }
    LabDialog { id: labView }
    LearnDialog { id: learnView }
    FilesDialog { id: filesView; onVaultRequested: vault.open() }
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
                    : qsTr("Ctrl+Alt+D works inside corpusbrain")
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
        if (!recordBackend.isDemo)
            recordBackend.checkRecordEncryption()
        if (recordBackend.startWalkthrough)
            walkthrough.start()
        // Developer aid for screenshots: CORPUSBRAIN_OPEN_VIEW opens one view after load.
        if (startupView.length)
            startupTimer.start()
    }
    Timer {
        id: startupTimer
        interval: 1500
        onTriggered: startupView === "waves" ? waves.open() : window.navigate(startupView)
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
            text: qsTr("<p>Adapted meshes from <a href='https://github.com/Z-Anatomy/Models-of-human-anatomy'>Z-Anatomy</a> by Gauthier Kervyn and contributors, licensed under <a href='https://creativecommons.org/licenses/by-sa/4.0/'>CC BY-SA 4.0</a>.</p><p>Includes geometry based on <a href='https://lifesciencedb.jp/bp3d/'>BodyParts3D</a>, Database Center for Life Science, originally licensed under <a href='https://creativecommons.org/licenses/by-sa/2.1/jp/'>CC BY-SA 2.1 Japan</a>.</p><p>corpusbrain groups and triangulates selected structures and converts the coordinates to Y-up. The adapted mesh is distributed under CC BY-SA 4.0.</p>")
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
            Button { text: qsTr("Discard recent capture…"); onClicked: panic.open() }
            Button { text: qsTr("Retention…"); onClicked: retention.open() }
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
            Rectangle { Layout.fillWidth: true; Layout.topMargin: 8; height: 1; color: "#262626" }
            Label {
                Layout.fillWidth: true
                font.weight: Font.Medium
                text: qsTr("Timestamp proofs")
            }
            Label {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: "#a3a3a3"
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
                : topBtn.hovered || topBtn.visualFocus ? "#141414" : "transparent"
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
        height: 40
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
                text: qsTr("corpusbrain")
                Accessible.name: qsTr("corpusbrain mindspaces")
                onClicked: spaces.showSpace("")
                background: Rectangle {
                    radius: 6
                    color: wordmarkBtn.hovered || wordmarkBtn.visualFocus ? "#141414" : "transparent"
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
                text: qsTr("Focus brain")
                checkable: true
                checked: Boolean(brainCanvas.item?.brainFocused)
                onClicked: if (brainCanvas.item) brainCanvas.item.brainFocused = checked
            }
            TopBarAction {
                text: qsTr("Neurons")
                checkable: true
                checked: Boolean(brainCanvas.item?.neuronMode)
                onClicked: if (brainCanvas.item) brainCanvas.item.neuronMode = checked
            }
            TopBarAction {
                visible: window.compactShell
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
                    color: themeChip.hovered || themeChip.visualFocus ? "#141414" : "transparent"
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

    NavigationRail {
        id: rail
        anchors.left: parent.left
        anchors.top: topBar.bottom
        anchors.bottom: parent.bottom
        width: visible ? 56 : 0
        visible: !window.compactShell
        compact: false
        active: window.activeView
        actions: window.railActions
        surfaceColor: window.activeTheme.panel
        borderColor: window.activeTheme.border
        accentColor: window.activeTheme.accent
        onActivated: key => window.navigate(key)
    }

    // Health: encryption, backup and indexing as three 7 px dots. Filled is good, hollow needs
    // attention, the red role is failing. Each opens record protection.
    VizFrame {
        anchors.horizontalCenter: rail.horizontalCenter
        anchors.bottom: rail.bottom
        anchors.bottomMargin: 10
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
                { id: "backup", state: "attention", detail: qsTr("No backup configured") },
                { id: "indexing",
                  state: window.recordPlatform === "linux"
                         ? (window.gnomeIndexerMarker && window.balooExcluded !== false ? "good" : "attention")
                         : (window.gnomeIndexerMarker ? "good" : "attention"),
                  detail: window.gnomeIndexerMarker ? qsTr("Excluded from OS search") : qsTr("Not excluded from OS search") },
            ]
            onOpened: window.showRecordTrust()
        }
    }

    ToolButton {
        anchors.left: rail.left
        anchors.bottom: rail.bottom
        anchors.bottomMargin: 28
        anchors.leftMargin: 4
        width: 48
        height: 48
        padding: 0
        visible: rail.visible
        Accessible.name: qsTr("Open group map")
        ToolTip.visible: hovered
        ToolTip.text: qsTr("Group map")
        onClicked: navigator.open()
        background: Rectangle {
            radius: 6
            color: parent.hovered ? "#141414" : "transparent"
            border.width: 1
            border.color: window.activeTheme.border
        }
        contentItem: GroupMap {
            groups: navigator.groups
            currentId: navigator.currentId
            miniature: true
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
        anchors.top: topBar.bottom
        anchors.bottom: compactBar.top
        anchors.right: parent.right
        width: visible ? 320 : 0
        visible: shellSettings.showViewPanel
        appearance: window.canvasAppearance
        themes: window.themes
        themeIndex: shellSettings.themeIndex
        activeTheme: window.activeTheme
        onThemeEdited: index => shellSettings.themeIndex = index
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
        anchors.top: topBar.bottom
        anchors.left: rail.right
        anchors.right: viewPanel.left
        anchors.bottom: compactBar.top
        anchors.margins: 16
        spacing: 8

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
            color: "#a3a3a3"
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

        Pane {
            Layout.fillWidth: true
            visible: window.selected >= 0
            padding: 16
            background: Rectangle {
                color: window.activeTheme.panel
                border.width: 1
                border.color: window.activeTheme.border
                radius: 8
            }
            ColumnLayout {
                width: parent.width
                spacing: 8
                Label {
                    text: Qt.formatTime(new Date(window.selected * 1000), Qt.locale().timeFormat(Locale.ShortFormat))
                    font.family: "Ubuntu Mono"
                    font.pixelSize: 16
                    font.weight: Font.Medium
                    color: "#ffffff"
                }
                Label {
                    text: window.currentMoment
                        ? window.currentMoment.dominant_title || window.currentMoment.dominant_app
                        : window.loadingMoment ? qsTr("Loading moment…") : qsTr("No ambient moment recorded")
                    color: "#e5e5e5"
                    font.pixelSize: 14
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                }
                Label {
                    visible: Boolean(window.currentMoment)
                    color: "#a3a3a3"
                    font.pixelSize: 12
                    text: window.currentMoment ? qsTr("%1 idle seconds · %2 screenshots")
                        .arg(window.currentMoment.idle_seconds).arg(window.currentMoment.screenshot_ids.length) : ""
                }
                Button {
                    objectName: "pinMoment"
                    visible: Boolean(window.currentMoment)
                    enabled: !window.pinPending && window.currentMoment && !window.currentMoment.promoted_entry_id
                    text: window.currentMoment && window.currentMoment.promoted_entry_id
                        ? qsTr("Pinned") : qsTr("Pin moment")
                    onClicked: {
                        window.pinPending = true
                        recordBackend.pinMoment(window.selected)
                    }
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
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
                font.pixelSize: 14
                font.weight: Font.Medium
                color: "#ffffff"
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
            Layout.preferredHeight: 85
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

            Row {
                anchors.fill: parent

                Repeater {
                    model: window.hours
                    Item {
                        required property int index
                        required property var modelData
                        width: ribbon.width / Math.max(window.hours.length, 1)
                        height: ribbon.height

                        Rectangle {
                            anchors.bottom: hourLabel.top
                            anchors.bottomMargin: 8
                            anchors.horizontalCenter: parent.horizontalCenter
                            width: 3
                            height: Math.max(4, Math.round(54 * Math.sqrt(
                                (modelData.authored + modelData.activity + modelData.ambient) / window.densityMax)))
                            color: modelData.ambient ? "#a5e6d2" : "#7585a0"

                            Rectangle {
                                visible: modelData.failures > 0
                                anchors.top: parent.bottom
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: 1
                                height: 5
                                color: "#ff967f"
                            }

                            Rectangle {
                                visible: modelData.screenshots > 0
                                anchors.left: parent.right
                                height: parent.height
                                width: 1
                                color: "#b2bbcd"
                                opacity: 0.55
                            }
                        }

                        Label {
                            id: hourLabel
                            anchors.bottom: parent.bottom
                            anchors.horizontalCenter: parent.horizontalCenter
                            visible: index % 3 === 0
                            text: Qt.formatTime(new Date(modelData.start * 1000), Qt.locale().timeFormat(Locale.ShortFormat))
                            color: "#b2bbcd"
                            font.pixelSize: 12
                        }

                        Accessible.role: Accessible.Button
                        Accessible.name: qsTr("%1, %2 authored, %3 activity, %4 ambient")
                            .arg(Qt.formatTime(new Date(modelData.start * 1000), Qt.locale().timeFormat(Locale.ShortFormat)))
                            .arg(modelData.authored).arg(modelData.activity).arg(modelData.ambient)
                        Accessible.onPressAction: window.selectMoment(modelData.start)
                    }
                }
            }

            Rectangle {
                visible: window.selected >= 0 && window.hours.length > 0
                x: visible ? ribbon.width * (0.5 + (window.selected - window.hours[0].start) / 300)
                    / (window.hours.length * 12) - width / 2 : 0
                width: 2
                height: ribbon.height - 22
                color: "#a5e6d2"
                opacity: 0.65
            }

            MouseArea {
                anchors.fill: parent
                function scrub(x) {
                    if (!window.hours.length)
                        return
                    window.selectSlot(Math.floor(x * window.hours.length * 12 / width))
                }
                onPressed: mouse => {
                    ribbon.forceActiveFocus()
                    scrub(mouse.x)
                }
                onPositionChanged: mouse => {
                    if (pressed)
                        scrub(mouse.x)
                }
            }
        }
    }
}
