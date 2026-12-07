import QtCore
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtWebEngine
import QtWebChannel
import CortexOS 1.0

Item {
    id: surface
    property var entries: []
    property var activity: []
    property var links: []
    property bool orbitHeld: false
    property var dayHours: []
    property real ribbonTime: -1
    readonly property real firstHour: dayHours.length ? dayHours[0].start : 0
    readonly property real dayEnd: dayHours.length ? dayHours[dayHours.length - 1].start + 3600 : 0

    property var entry: null
    property real pendingDailyNote: 0
    property real hoveredEntry: 0
    property var preview: null
    property bool applyingView: false
    property var sharedView: null
    property var recordFilter: null
    property alias brainFocused: canvas.brainFocused
    property alias neuronMode: canvas.neurons
    // The atlas itself, for the forms builder and the View panel's motion controls.
    readonly property alias atlas: canvas
    readonly property alias forms: formsPanel
    // Room the entry detail takes on the right, so corner controls can step aside.
    readonly property real detailWidth: detail.visible ? detail.width + 12 : 0
    property bool formsVisible: true
    signal formsCloseRequested()
    property var folders: []
    readonly property bool treeVisible: appearance.form === "layout" && appearance.layout === "tree"
    onTreeVisibleChanged: if (treeVisible) recordBackend.loadCanvasFolders()
    property var appearance: ({form: "anatomy", labels: "hover", brightness: 1, quality: 3})

    function applyView(view) {
        applyingView = true
        canvas.selected = view.entry_id || 0
        canvas.brainFocused = Boolean(view.focused)
        canvas.neurons = Boolean(view.neurons)
        recordFilter = view.filter || null
        applyingView = false
    }

    readonly property var navigatorGroups: {
        const groups = new Map()
        for (const entry of entries) {
            const id = entry.folder_id || 0
            if (!groups.has(id))
                groups.set(id, { id: id, name: entry.folder_name || qsTr("Inbox"), ids: [] })
            groups.get(id).ids.push(entry.id)
        }
        return Array.from(groups.values()).sort((a, b) => a.id - b.id)
    }
    readonly property var currentGroup: navigatorGroups.find(group => group.ids.includes(canvas.selected))

    function jumpToGroup(group) {
        if (!group.ids.length)
            return
        if (surface.treeVisible)
            recordBackend.patchCanvasView({ appearance: { layout: "spheres" } })
        canvas.selected = group.ids[0]
        if (group.id) {
            canvas.neurons = false
            canvas.neurons = true
        } else {
            canvas.fit()
        }
        recordBackend.patchCanvasView({
            filter: {kind: "search", query: group.name, entry_ids: group.ids.slice(0, 5000)}
        })
    }

    function clearPreview() {
        previewDelay.stop()
        hoveredEntry = 0
        preview = null
    }

    Timer {
        id: previewDelay
        interval: 180
        onTriggered: recordBackend.loadCanvasPreview(surface.hoveredEntry)
    }
    Timer {
        interval: 5000
        repeat: true
        running: surface.visible
        onTriggered: recordBackend.loadBrainPoints()
    }

    Connections {
        target: recordBackend
        function onRungPromoted(count) {
            if (count > 0) {
                recordBackend.loadBrainPoints()
            }
        }
        function onCanvasViewReady(view) {
            surface.sharedView = view
            surface.applyView(view)
        }
        function onCanvasFoldersReady(items) { surface.folders = items }
        function onReviewChanged() {
            if (surface.treeVisible)
                recordBackend.loadCanvasFolders()
            if (canvas.selected)
                recordBackend.loadCanvasEntry(canvas.selected)
        }
        function onGlobalDailyShortcutPressed() {
            if (!noteEditor.visible && !history.visible)
                recordBackend.openDailyNote(0)
        }
        function onCanvasLinksReady(links) { surface.links = links }
        function onBrainPointsReady(entries) {
            surface.entries = entries
            if (surface.sharedView && surface.sharedView.neurons && !canvas.neurons) {
                surface.applyingView = true
                canvas.neurons = true
                surface.applyingView = false
            }
        }
        function onCanvasPreviewReady(id, entry) {
            if (id === surface.hoveredEntry)
                surface.preview = entry
        }
        function onWikiTargetsReady(id, prefix, targets) {
            if (noteEditor.visible && id === noteEditor.entryId && prefix === noteEditor.wikiQuery) {
                noteEditor.wikiTargets = targets
                noteEditor.wikiReady = true
            }
        }
        function onDailyNoteReady(id) {
            surface.pendingDailyNote = id
            if (canvas.selected === id)
                recordBackend.loadCanvasEntry(id)
            else
                canvas.selected = id
            recordBackend.loadBrainPoints()
        }
        function onWikiNoteCreated(id, target) {
            if (noteEditor.visible && id === noteEditor.entryId && target === noteEditor.wikiQuery.trim())
                noteEditor.insertWikiTarget(target)
        }
        function onNoteHistoryReady(id, rows) {
            if (history.visible && id === history.entryId)
                history.rows = rows
            if (id === canvas.selected)
                surface.detailVersions = rows.map(row => ({ version: row.version, editor: row.editor,
                                                           created_at: row.created_at, content: row.text }))
        }
        function onNoteSaved(id, success, reason) {
            if (success && id === canvas.selected)
                recordBackend.loadNoteHistory(id)
            if (history.visible && history.saving && id === history.entryId) {
                history.saving = false
                if (success) {
                    recordBackend.loadNoteHistory(id)
                    if (canvas.selected === id)
                        recordBackend.loadCanvasEntry(id)
                } else {
                    history.error = reason
                }
                return
            }
            if (id !== noteEditor.entryId)
                return
            noteEditor.saving = false
            if (success) {
                noteEditor.close()
                if (canvas.selected === id)
                    recordBackend.loadCanvasEntry(id)
            } else {
                noteEditor.error = reason
            }
        }
        function onCanvasEntryReady(id, entry) {
            if (id === canvas.selected) {
                surface.entry = entry
                if (id === surface.pendingDailyNote) {
                    surface.pendingDailyNote = 0
                    if (entry && entry.editable)
                        noteEditor.edit(entry)
                }
            }
        }
    }

    Shortcut {
        sequence: "Ctrl+Alt+D"
        enabled: recordBackend.vaultPath.length > 0 && !recordBackend.globalDailyShortcut
            && !noteEditor.visible && !history.visible
        onActivated: recordBackend.openDailyNote(0)
    }

    Shortcut { sequence: "B"; onActivated: canvas.brainFocused = !canvas.brainFocused }
    Shortcut { sequence: "N"; onActivated: canvas.neurons = !canvas.neurons }
    Shortcut { sequence: "F"; onActivated: canvas.fit() }
    Shortcut { sequences: ["+", "="]; onActivated: canvas.dolly(1) }
    Shortcut { sequence: "-"; onActivated: canvas.dolly(-1) }
    // Whole body (brain, cord, nerves, skeleton) and back.
    Shortcut { sequence: "W"; onActivated: canvas.bodyView ? canvas.fit() : canvas.showBody() }
    Shortcut { sequence: "1"; onActivated: canvas.lookFrom("front") }
    Shortcut { sequence: "2"; onActivated: canvas.lookFrom("left") }
    Shortcut { sequence: "3"; onActivated: canvas.lookFrom("right") }
    Shortcut { sequence: "4"; onActivated: canvas.lookFrom("back") }
    Shortcut { sequence: "5"; onActivated: canvas.lookFrom("top") }
    Shortcut { sequence: "6"; onActivated: canvas.lookFrom("bottom") }
    Shortcut { sequence: "I"; onActivated: canvas.impulses = !canvas.impulses }
    Shortcut { sequence: "["; onActivated: canvas.pointSize = Math.max(0.5, canvas.pointSize - 0.2) }
    Shortcut { sequence: "]"; onActivated: canvas.pointSize = Math.min(4, canvas.pointSize + 0.2) }
    Shortcut { sequence: "Ctrl+Shift+S"; onActivated: surface.saveSnapshot() }
    // R replays the day (again: pause / play); Shift+R stops.
    Shortcut { sequence: "R"; onActivated: surface.replaying ? (surface.replayPlaying = !surface.replayPlaying) : surface.startReplay() }
    Shortcut { sequence: "Shift+R"; enabled: surface.replaying; onActivated: surface.stopReplay() }

    // Day replay: a clock sweeps the selected day (today when none) and each entry lights up as
    // the clock reaches it, then settles; spine rungs fill in minute by minute.
    property bool replaying: false
    property bool replayPlaying: false
    property real replayStartTime: 0
    property real replayEndTime: 0
    property real replayClock: 0
    // A whole day plays in this many seconds.
    property int replayDaySeconds: 60
    property int replayLit: 0
    function localDay(seconds) {
        const start = new Date(seconds * 1000)
        start.setHours(0, 0, 0, 0)
        const end = new Date(start)
        end.setDate(end.getDate() + 1)
        return [start.getTime() / 1000, end.getTime() / 1000]
    }
    // The day on the ribbon, or today; when that day has no entries, the latest day that has.
    function replayRange() {
        const range = surface.dayEnd > surface.firstHour ? [surface.firstHour, surface.dayEnd] : localDay(Date.now() / 1000)
        let latest = 0
        for (const entry of surface.entries) {
            const at = entry.occurred_at || 0
            if (at >= range[0] && at < range[1])
                return range
            if (at < range[1] && at > latest)
                latest = at
        }
        return latest > 0 ? localDay(latest) : range
    }
    function startReplay() {
        const range = replayRange()
        let first = range[1]
        for (const entry of surface.entries) {
            const at = entry.occurred_at || 0
            if (at >= range[0] && at < range[1] && at < first)
                first = at
        }
        replayStartTime = range[0]
        replayEndTime = range[1]
        // Start just before the day's first entry, so the replay doesn't open on an empty night.
        replayClock = first < range[1] ? Math.max(range[0], first - 600) : range[0]
        replaying = true
        replayPlaying = true
    }
    function stopReplay() {
        replaying = false
        replayPlaying = false
    }
    Timer {
        interval: 33
        repeat: true
        running: surface.replaying && surface.replayPlaying
        onTriggered: {
            const step = (surface.replayEndTime - surface.replayStartTime) / (surface.replayDaySeconds * 1000 / interval)
            const next = surface.replayClock + step
            if (next >= surface.replayEndTime) {
                surface.replayClock = surface.replayEndTime
                surface.replayPlaying = false
            } else {
                surface.replayClock = next
            }
        }
    }
    Timer {
        interval: 250
        repeat: true
        running: surface.replaying
        triggeredOnStart: true
        onTriggered: surface.replayLit = canvas.replayCount()
    }
    Rectangle {
        id: replayBar
        z: 7
        visible: surface.replaying
        // Top centre: the bottom of the canvas belongs to the ribbon and the resume card.
        anchors.top: parent.top
        anchors.topMargin: 16
        anchors.horizontalCenter: canvas.horizontalCenter
        width: Math.min(660, canvas.width - 140)
        height: 44
        radius: 8
        color: "#e6000000"
        border.width: 1
        border.color: "#383838"
        Accessible.role: Accessible.Grouping
        Accessible.name: qsTr("Day replay")
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 8
            anchors.rightMargin: 8
            spacing: 8
            ToolButton {
                text: surface.replayPlaying ? "❚❚" : "▶"
                font.pixelSize: 13
                Accessible.name: surface.replayPlaying ? qsTr("Pause replay") : qsTr("Play replay")
                onClicked: {
                    if (!surface.replayPlaying && surface.replayClock >= surface.replayEndTime)
                        surface.replayClock = surface.replayStartTime
                    surface.replayPlaying = !surface.replayPlaying
                }
            }
            Label {
                text: Qt.formatDateTime(new Date(surface.replayClock * 1000), "ddd d MMM  HH:mm")
                color: "#ffffff"
                font.family: "Consolas"
                font.pixelSize: 13
                Layout.preferredWidth: 128
            }
            Slider {
                id: replaySlider
                Layout.fillWidth: true
                from: surface.replayStartTime
                to: Math.max(surface.replayStartTime + 1, surface.replayEndTime)
                value: surface.replayClock
                Accessible.name: qsTr("Replay time")
                onMoved: surface.replayClock = value
            }
            Label {
                text: qsTr("%n lit", "", surface.replayLit)
                color: "#a0a0a0"
                font.pixelSize: 11
            }
            ComboBox {
                id: replaySpeed
                model: [qsTr("30 s"), qsTr("1 min"), qsTr("3 min")]
                readonly property var seconds: [30, 60, 180]
                currentIndex: 1
                onActivated: index => surface.replayDaySeconds = seconds[index]
                Layout.preferredWidth: 84
                Accessible.name: qsTr("Replay length")
            }
            ToolButton {
                text: "✕"
                Accessible.name: qsTr("Stop replay")
                onClicked: surface.stopReplay()
            }
        }
    }

    // Anatomy look, kept between runs: per-system opacity and colour, point size, impulses.
    Settings {
        id: anatomySettings
        category: "Anatomy"
        property string opacity: "{}"
        property string colours: "{}"
        property real pointSize: 1.3
        property bool impulses: true
    }
    function parsedMap(text) {
        try {
            const value = JSON.parse(text)
            return value && typeof value === "object" && !Array.isArray(value) ? value : {}
        } catch (error) {
            return {}
        }
    }
    property bool anatomyLoaded: false
    Component.onCompleted: {
        // Read everything first: each assignment below saves the whole look again.
        const opacity = parsedMap(anatomySettings.opacity)
        const colours = parsedMap(anatomySettings.colours)
        const size = anatomySettings.pointSize
        const impulses = anatomySettings.impulses
        canvas.systemOpacity = opacity
        canvas.systemColours = colours
        canvas.pointSize = size
        canvas.impulses = impulses
        anatomyLoaded = true
        recordBackend.loadBrainPoints()
    }
    Connections {
        target: canvas
        enabled: surface.anatomyLoaded
        function onAnatomyChanged() {
            anatomySettings.opacity = JSON.stringify(canvas.systemOpacity)
            anatomySettings.colours = JSON.stringify(canvas.systemColours)
            anatomySettings.pointSize = canvas.pointSize
            anatomySettings.impulses = canvas.impulses
        }
    }

    // A PNG of the brain view (anatomy and points, on the window's background) in Pictures.
    property string snapshotNote: ""
    function saveSnapshot(path, done) {
        snapshotBackground.visible = true
        canvas.grabToImage(result => {
            snapshotBackground.visible = false
            const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)
            const folder = StandardPaths.writableLocation(StandardPaths.PicturesLocation).toString()
            const target = path ? path : folder + "/CortexOS brain " + stamp + ".png"
            const saved = result.saveToFile(target)
            surface.snapshotNote = saved ? qsTr("Saved %1").arg(decodeURIComponent(target.split("/").pop()))
                                         : qsTr("Could not save the picture")
            snapshotNoteTimer.restart()
            if (done)
                done(saved)
        })
    }
    Timer { id: snapshotNoteTimer; interval: 2600; onTriggered: surface.snapshotNote = "" }
    Timer {
        readonly property string target: typeof devSnapshot === "string" ? devSnapshot : ""
        running: target.length > 0
        interval: 2500
        onTriggered: {
            const view = typeof devSnapshotView === "string" ? devSnapshotView : ""
            // The anatomy itself, whatever form was saved (set on the atlas only, not saved).
            canvas.layoutForm = "anatomy"
            if (view === "body")
                canvas.showBody()
            else if (view)
                canvas.lookFrom(view)
            snapshotQuit.start()
        }
    }
    Timer {
        id: snapshotQuit
        interval: 1500
        onTriggered: {
            const path = devSnapshot.split(String.fromCharCode(92)).join("/")
            const target = path.startsWith("file:") ? path : (path.startsWith("/") ? "file://" : "file:///") + path
            surface.saveSnapshot(target, () => Qt.quit())
        }
    }
    Label {
        z: 6
        visible: surface.snapshotNote.length > 0
        anchors.bottom: parent.bottom
        anchors.horizontalCenter: canvas.horizontalCenter
        anchors.bottomMargin: 24
        padding: 8
        text: surface.snapshotNote
        color: "#ffffff"
        font.pixelSize: 12
        background: Rectangle { color: "#000000"; border.width: 1; border.color: "#383838"; radius: 6 }
    }

    VizFrame {
        anchors.fill: canvas
        visible: surface.treeVisible
        canvas: folderTree
        FolderTreeViz {
            id: folderTree
            anchors.fill: parent
            hueRole: "mint"
            folders: surface.folders
            entries: surface.entries
            onEntryChosen: id => canvas.selected = id
            onFolderChosen: (id, name) => {
                const ids = surface.entries.filter(entry => (entry.folder_id || 0) === id).map(entry => entry.id)
                recordBackend.patchCanvasView({filter: {kind: "search", query: name, entry_ids: ids.slice(0, 5000)}})
            }
            // Dropping an entry on a folder files it through the same write MCP file_entries uses.
            onFileRequested: (entry, folder) => recordBackend.fileEntries(folder, [entry])
        }
        Rectangle {
            visible: folderTree.dragging && folderTree.dropRowY >= 0
            y: folderTree.dropRowY
            width: parent.width
            height: folderTree.rowHeight
            color: "transparent"
            border.color: Tokens.ink
        }
        MonoLabel {
            visible: folderTree.dragging
            x: folderTree.dragPoint.x + 12
            y: folderTree.dragPoint.y - 6
            text: folderTree.dragLabel
            color: Tokens.ink
        }
    }

    AtlasView {
        visible: !surface.treeVisible
        id: canvas
        dataPalette: recordBackend.dataPalette
        onActiveFocusChanged: {
            if (!activeFocus)
                surface.orbitHeld = false
        }
        Keys.onSpacePressed: event => {
            surface.orbitHeld = true
            canvas.stopOrbit()
            event.accepted = true
        }
        Keys.onEscapePressed: event => {
            canvas.selected = 0
            VizState.clearSelection()
            recordBackend.patchCanvasView({ filter: null })
            event.accepted = true
        }
        Keys.onReleased: event => {
            if (event.key === Qt.Key_Space) {
                surface.orbitHeld = false
                event.accepted = true
            }
        }
        anchors.left: parent.left
        anchors.top: parent.top
        anchors.bottom: parent.bottom
        anchors.right: detail.visible ? detail.left : parent.right

        atlasPath: atlasInputPath
        records: surface.entries
        filterActive: surface.recordFilter !== null
        filterIds: surface.recordFilter ? surface.recordFilter.entry_ids : []
        form: surface.appearance.form
        labels: surface.appearance.labels
        brightness: surface.appearance.brightness
        quality: surface.appearance.quality
        links: surface.links
        onNeuronsChanged: {
            if (neurons)
                recordBackend.loadCanvasLinks()
            if (!surface.applyingView) {
                surface.sharedView = null
                recordBackend.patchCanvasView({ neurons: neurons })
            }
        }
        onBrainFocusedChanged: {
            if (!surface.applyingView)
                recordBackend.patchCanvasView({ focused: brainFocused })
        }
        rungs: surface.activity
        dayStart: surface.firstHour
        dayEnd: surface.dayEnd
        ribbonTime: surface.ribbonTime
        replayTime: surface.replaying ? Math.round(surface.replayClock) : -1
        replayFrom: Math.round(surface.replayStartTime)
        onSelectedChanged: {
            surface.clearPreview()
            surface.entry = null
            if (selected)
                recordBackend.loadCanvasEntry(selected)
            if (!surface.applyingView)
                recordBackend.patchCanvasView({ entry_id: selected })
        }

        // Behind the anatomy, only while a snapshot is taken.
        Rectangle {
            id: snapshotBackground
            z: -1
            visible: false
            anchors.fill: parent
            color: canvas.Window.window ? canvas.Window.window.color : "#000000"
        }

        DragHandler {
            target: null
            acceptedButtons: Qt.LeftButton
            id: orbitDrag
            property var rung: null
            property bool overCortex: false
            onCanceled: { rung = null; overCortex = false }
            property vector2d releaseVelocity: Qt.vector2d(0, 0)
            onActiveChanged: {
                if (active) {
                    surface.clearPreview()
                    canvas.forceActiveFocus()
                    canvas.stopOrbit()
                    releaseVelocity = Qt.vector2d(0, 0)
                    const start = centroid.pressPosition
                    const hit = canvas.rungAt(start.x, start.y)
                    rung = hit.count ? hit : null
                } else if (rung) {
                    if (overCortex)
                        recordBackend.promoteRung(rung.time, rung.project)
                    rung = null
                    overCortex = false
                } else if (!surface.orbitHeld) {
                    canvas.coast(releaseVelocity.x, releaseVelocity.y)
                }
            }
            onTranslationChanged: delta => {
                if (active && rung) {
                    overCortex = canvas.cortexAt(centroid.position.x, centroid.position.y)
                } else if (active && !surface.orbitHeld) {
                    releaseVelocity = centroid.velocity
                    canvas.orbit(delta.x, delta.y)
                }
            }
        }

        Label {
            visible: !!orbitDrag.rung
            z: 2
            x: Math.min(canvas.width - width, Math.max(0, orbitDrag.centroid.position.x + 16))
            y: Math.min(canvas.height - height, Math.max(0, orbitDrag.centroid.position.y + 16))
            padding: 8
            color: orbitDrag.overCortex ? "#000000" : "#ffffff"
            font.pixelSize: 12
            background: Rectangle {
                color: orbitDrag.overCortex ? "#ffffff" : "#000000"
                border.width: 1
                border.color: orbitDrag.overCortex ? "#ffffff" : "#383838"
                radius: 6
            }
            text: orbitDrag.overCortex ? qsTr("Release to promote %1 entries").arg(orbitDrag.rung?.count || 0)
                : qsTr("Drag to the cortex to promote")
        }

        DragHandler {
            target: null
            acceptedButtons: Qt.RightButton
            onTranslationChanged: delta => canvas.pan(delta.x, delta.y)
        }

        WheelHandler {
            target: null
            // Mouse wheel only by default: touchpad two-finger scroll zooms too.
            acceptedDevices: PointerDevice.Mouse | PointerDevice.TouchPad
            onWheel: event => {
                surface.clearPreview()
                canvas.dolly(event.angleDelta.y ? event.angleDelta.y / 120 : event.pixelDelta.y / 40)
            }
        }

        PinchHandler {
            target: null
            // One dolly step is a factor of 1.12.
            onScaleChanged: delta => {
                surface.clearPreview()
                canvas.dolly(Math.log(delta) / Math.log(1.12))
            }
        }

        // Anatomy and record points on the GPU, under the atlas's own pointer handlers.
        BrainMeshViz {
            anchors.fill: parent
            atlas: canvas
        }
        BrainPointsViz {
            id: brainPoints
            anchors.fill: parent
            atlas: canvas
            matches: canvas.filterActive && surface.recordFilter ? surface.recordFilter.entry_ids : []
        }

        HoverHandler {
            id: pointer
            onHoveredChanged: {
                if (!hovered) {
                    surface.clearPreview()
                    brainPoints.hoverAt(-1, -1)
                }
            }
            onPointChanged: {
                if (hovered)
                    brainPoints.hoverAt(point.position.x, point.position.y)
                if (!hovered || canvas.selected)
                    return
                const id = canvas.pointAt(point.position.x, point.position.y)
                if (id === surface.hoveredEntry)
                    return
                surface.clearPreview()
                surface.hoveredEntry = id
                if (id)
                    previewDelay.start()
            }
        }

        Pane {
            visible: surface.appearance.labels !== "off" && !!surface.preview && !canvas.selected
            width: 320
            padding: 12
            x: Math.max(0, Math.min(canvas.width - width, pointer.point.position.x + 16))
            y: Math.max(0, Math.min(canvas.height - height, pointer.point.position.y + 16))
            background: Rectangle {
                color: "#000000"
                border.width: 1
                border.color: "#383838"
                radius: 8
            }

            Label {
                width: 296
                color: "#ffffff"
                font.pixelSize: 13
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                maximumLineCount: 8
                elide: Text.ElideRight
                text: surface.preview ? surface.preview.content : ""
            }
        }

        TapHandler {
            onTapped: point => {
                canvas.forceActiveFocus()
                canvas.selectAt(point.position.x, point.position.y)
            }
            onDoubleTapped: {
                canvas.selected = 0
                canvas.fit()
                recordBackend.patchCanvasView({ filter: null })
            }
        }

        Label {
            anchors.centerIn: parent
            visible: canvas.error.length > 0
            text: canvas.error
        }
    }

    Dialog {
        id: noteEditor
        title: qsTr("Edit note")
        modal: true
        anchors.centerIn: parent
        width: Math.min(760, surface.width - 32)
        height: Math.min(600, surface.height)
        closePolicy: saving ? Popup.NoAutoClose : Popup.CloseOnEscape
        background: Rectangle {
            color: "#000000"
            border.width: 1
            border.color: "#383838"
            radius: 8
        }

        property real entryId: 0
        property real baseVersion: 0
        property bool saving: false
        property string error: ""
        property string original: ""
        property bool crlf: false

        property string wikiQuery: ""
        property int wikiStart: -1
        property var wikiTargets: []
        property bool vaultBacked: false
        property bool wikiReady: false
        property int wikiEnd: 0
        property bool editorReady: false

        function updateCompletion(textBefore, cursor) {
            wikiDelay.stop()
            wikiReady = false
            wikiTargets = []
            wikiStart = -1
            wikiQuery = ""
            if (!visible || !vaultBacked)
                return
            const match = textBefore.match(/\[\[([^\[\]\n]{0,100})$/)
            if (!match)
                return
            wikiStart = cursor - textBefore.length + match.index
            wikiEnd = cursor
            wikiQuery = match[1]
            wikiDelay.start()
        }

        function insertWikiTarget(target) {
            if (wikiStart >= 0 && target) {
                noteBridge.insertTarget(wikiStart, wikiEnd, target)
                wikiTargets = []
            }
        }

        Timer {
            id: wikiDelay
            interval: 130
            onTriggered: recordBackend.loadWikiTargets(noteEditor.entryId, noteEditor.wikiQuery)
        }

        function edit(entry) {
            entryId = entry.id
            baseVersion = entry.version
            vaultBacked = entry.source === "markdown-vault"
            wikiTargets = []
            original = entry.content
            crlf = original.includes("\r\n") && !original.replace(/\r\n/g, "").includes("\n")
            error = ""
            open()
            if (editorReady)
                noteBridge.openDraft(original)
        }

        function save(text) {
            if (saving)
                return
            saving = true
            error = ""
            const normalizedOriginal = original.replace(/\r\n?/g, "\n")
            const draft = text === normalizedOriginal ? original
                : crlf ? text.replace(/\n/g, "\r\n") : text
            recordBackend.saveNote(entryId, baseVersion, draft)
        }

        QtObject {
            id: noteBridge
            WebChannel.id: "noteBridge"
            property string firstTarget: noteEditor.visible && noteEditor.wikiTargets.length
                ? noteEditor.wikiTargets[0] : ""
            signal openDraft(string text)
            signal requestDraft()
            signal insertTarget(int from, int to, string target)
            function ready() {
                noteEditor.editorReady = true
                if (noteEditor.visible)
                    openDraft(noteEditor.original)
            }
            function save(text) {
                if (noteEditor.visible)
                    noteEditor.save(text)
            }
            function selectionChanged(textBefore, cursor) {
                noteEditor.updateCompletion(textBefore, cursor)
            }
            function complete(target) {
                if (target === firstTarget)
                    noteEditor.insertWikiTarget(target)
            }
        }

        Shortcut {
            sequences: [StandardKey.Save]
            enabled: noteEditor.visible && noteEditor.editorReady
            onActivated: noteBridge.requestDraft()
        }

        contentItem: Item {
            Label {
                id: saveError
                width: parent.width
                visible: text.length > 0
                text: noteEditor.error
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: "#ffffff"
            }
            Loader {
                anchors.top: saveError.visible ? saveError.bottom : parent.top
                anchors.bottom: completion.visible ? completion.top : createTarget.visible ? createTarget.top : parent.bottom
                width: parent.width
                active: noteEditor.visible
                onActiveChanged: {
                    if (!active)
                        noteEditor.editorReady = false
                }
                sourceComponent: WebEngineView {
                    url: "qrc:/editor/index.html"
                    profile: WebEngineProfile { offTheRecord: true }
                    webChannel: WebChannel { registeredObjects: [noteBridge] }
                    settings.localContentCanAccessRemoteUrls: false
                    settings.localContentCanAccessFileUrls: false
                    onNavigationRequested: request => {
                        if (request.url.toString() !== "qrc:/editor/index.html")
                            request.reject()
                    }
                }
            }
            Button {
                id: createTarget
                anchors.bottom: parent.bottom
                visible: noteEditor.wikiReady && noteEditor.wikiQuery.trim().length > 0
                    && !noteEditor.wikiTargets.includes(noteEditor.wikiQuery.trim())
                text: qsTr("Create wiki target")
                onClicked: recordBackend.createWikiNote(noteEditor.entryId, noteEditor.wikiQuery.trim())
            }
            ComboBox {
                id: completion
                anchors.bottom: createTarget.visible ? createTarget.top : parent.bottom
                width: parent.width
                visible: noteEditor.wikiTargets.length > 0
                model: noteEditor.wikiTargets
                onActivated: index => noteEditor.insertWikiTarget(noteEditor.wikiTargets[index])
            }

        }

        footer: DialogButtonBox {
            Button {
                text: qsTr("Cancel")
                enabled: !noteEditor.saving
                onClicked: noteEditor.close()
            }
            Button {
                text: noteEditor.saving ? qsTr("Saving…") : qsTr("Save")
                enabled: noteEditor.editorReady && !noteEditor.saving
                onClicked: noteBridge.requestDraft()
            }
        }
    }

    Dialog {
        id: history
        title: qsTr("Revision history")
        anchors.centerIn: parent
        modal: true
        width: Math.min(820, surface.width - 32)
        height: Math.min(568, surface.height)
        closePolicy: saving ? Popup.NoAutoClose : Popup.CloseOnEscape
        background: Rectangle {
            color: "#000000"
            border.width: 1
            border.color: "#383838"
            radius: 8
        }

        property real entryId: 0
        property var rows: []
        property bool saving: false
        property string error: ""
        readonly property var revision: revisionPicker.currentIndex >= 0
            ? rows[revisionPicker.currentIndex] : null

        function showEntry(id) {
            rows = []
            error = ""
            entryId = id
            open()
            recordBackend.loadNoteHistory(id)
        }

        function diff() {
            if (!revision || !rows.length)
                return ""
            const oldLines = revision.text.split("\n")
            const latest = rows[0].text.split("\n")
            let start = 0
            while (start < oldLines.length && start < latest.length && oldLines[start] === latest[start])
                ++start
            let oldEnd = oldLines.length
            let newEnd = latest.length
            while (oldEnd > start && newEnd > start && oldLines[oldEnd - 1] === latest[newEnd - 1]) {
                --oldEnd
                --newEnd
            }
            if (oldEnd === start && newEnd === start)
                return qsTr("No differences from the current revision.")
            return oldLines.slice(start, oldEnd).map(line => "− " + line)
                .concat(latest.slice(start, newEnd).map(line => "+ " + line)).join("\n")
        }

        contentItem: Item {
            ComboBox {
                id: revisionPicker
                width: parent.width
                model: history.rows.map(row =>
                    qsTr("%1 · %2 · %3")
                        .arg(row.version === 0 ? qsTr("Original") : qsTr("Version %1").arg(row.version))
                        .arg(row.editor).arg(Qt.formatDateTime(new Date(row.created_at * 1000), Qt.locale().dateTimeFormat(Locale.ShortFormat))))
            }
            Label {
                id: historyStatus
                anchors.top: revisionPicker.bottom
                width: parent.width
                wrapMode: Text.Wrap
                textFormat: Text.PlainText
                text: history.error || qsTr("Selected revision compared with current")
            }
            ScrollView {
                anchors.top: historyStatus.bottom
                anchors.bottom: parent.bottom
                width: parent.width
                contentWidth: availableWidth
                TextArea {
                    readOnly: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.Wrap
                    text: history.diff()
                }
            }
        }
        footer: DialogButtonBox {
            Button {
                text: qsTr("Close")
                enabled: !history.saving
                onClicked: history.close()
            }
            Button {
                text: qsTr("Restore as new revision")
                enabled: !history.saving && revisionPicker.currentIndex > 0 && !!history.revision
                onClicked: {
                    history.saving = true
                    history.error = ""
                    recordBackend.restoreNote(history.entryId, history.rows[0].version, history.revision.version)
                }
            }
        }
    }

    FormLabels {
        anchors.fill: canvas
        atlas: canvas
    }

    FormsPanel {
        id: formsPanel
        x: 12
        y: 12
        visible: surface.formsVisible
        atlas: canvas
        maxHeight: surface.height - 24
        onCloseRequested: surface.formsCloseRequested()
    }

    // Entry detail: title, meta, body with changes against the previous version, and history
    // with restore (as a new version). Edit and the daily note stay as shell actions above it.
    property var detailVersions: []
    // `cortexos open body` (CORTEXOS_OPEN_VIEW=body) starts on the whole nervous system.
    Timer {
        running: typeof startupView !== "undefined" && startupView === "body"
        interval: 1200
        onTriggered: {
            canvas.layoutForm = "anatomy"
            canvas.showBody()
        }
    }
    // Developer aid for screenshots: CORTEXOS_OPEN_VIEW=entry:ID selects that entry.
    Timer {
        running: typeof startupView !== "undefined" && startupView.startsWith("entry:")
        interval: 2500
        onTriggered: canvas.selected = Number(startupView.slice(6))
    }
    Connections {
        target: canvas
        function onSelectedChanged() {
            surface.detailVersions = []
            if (canvas.selected !== 0)
                recordBackend.loadNoteHistory(canvas.selected)
        }
    }

    ColumnLayout {
        id: detail
        visible: canvas.selected !== 0
        width: Math.min(380, surface.width)
        spacing: 8
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom

        RowLayout {
            Layout.fillWidth: true
            visible: !!surface.entry && (surface.entry.editable || surface.entry.source === "markdown-vault")
            Button {
                visible: !!surface.entry && surface.entry.editable
                text: qsTr("Edit")
                onClicked: noteEditor.edit(surface.entry)
            }
            Button {
                visible: !!surface.entry && surface.entry.source === "markdown-vault"
                text: qsTr("Today")
                onClicked: recordBackend.openDailyNote(surface.entry.id)
            }
            Item { Layout.fillWidth: true }
        }

        DetailPanel {
            Layout.fillWidth: true
            Layout.fillHeight: true
            entry: surface.entry
            versions: surface.detailVersions
            busy: canvas.selected !== 0 && !surface.entry
            onCloseRequested: canvas.selected = 0
            onRestoreRequested: (entryId, base, version) => recordBackend.restoreNote(entryId, base, version)
        }
    }
}
