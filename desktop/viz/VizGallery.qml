import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Window
import Corpusbrain

// Developer gallery: every viz with generated data, for checking states, palettes, keyboard and
// export without a record. Launch with CORPUSBRAIN_VIZ_GALLERY=1.
ApplicationWindow {
    id: gallery
    width: 1440
    height: 900
    visible: true
    color: Tokens.ground
    title: "corpusbrain viz gallery"

    property var folders: [
        { key: "folder:1", label: "Thesis", value: 412 },
        { key: "folder:2", label: "Harbour sensor", value: 288 },
        { key: "folder:3", label: "Tide logger", value: 166 },
        { key: "folder:4", label: "Violin", value: 92, highlight: true },
        { key: "folder:5", label: "Sourdough", value: 61 },
        { key: "folder:6", label: "Running", value: 0 },
    ]
    property string state: "full"

    header: Rectangle {
        height: 48
        color: Tokens.ground
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: Tokens.hairline }
        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: 16
            anchors.rightMargin: 16
            spacing: 16
            MonoLabel { text: "Palette"; }
            Repeater {
                model: Palettes.names
                delegate: MonoLabel {
                    required property string modelData
                    text: modelData
                    color: Palettes.active === modelData ? Tokens.ink : Tokens.muted
                    strong: Palettes.active === modelData
                    MouseArea {
                        anchors.fill: parent
                        hoverEnabled: true
                        onEntered: Palettes.preview = parent.modelData
                        onExited: Palettes.preview = ""
                        onClicked: Palettes.active = parent.modelData
                    }
                }
            }
            Item { Layout.fillWidth: true }
            Repeater {
                model: gallery.pages
                delegate: MonoLabel {
                    required property string modelData
                    text: modelData
                    color: gallery.page === modelData ? Tokens.ink : Tokens.muted
                    MouseArea { anchors.fill: parent; onClicked: gallery.page = parent.modelData }
                }
            }
            Item { Layout.preferredWidth: 24 }
            MonoLabel { id: tableOpened; color: Tokens.ink }
            MonoLabel { text: VizState.filterSummary; color: Tokens.ink }
            Repeater {
                model: ["full", "empty", "loading", "error"]
                delegate: MonoLabel {
                    required property string modelData
                    text: modelData
                    color: gallery.state === modelData ? Tokens.ink : Tokens.muted
                    MouseArea { anchors.fill: parent; onClicked: gallery.state = parent.modelData }
                }
            }
            MonoLabel {
                text: VizState.reducedMotion ? "Motion parked" : "Motion on"
                color: Tokens.ink
                MouseArea { anchors.fill: parent; onClicked: VizState.reducedMotion = !VizState.reducedMotion }
            }
        }
    }

    property string page: galleryPage.length ? galleryPage : "parts"
    readonly property var pages: ["parts", "numbers", "time", "table", "structure", "review", "detail", "spheres"]

    StackLayout {
        anchors.fill: parent
        anchors.margins: 24
        currentIndex: Math.max(0, gallery.pages.indexOf(gallery.page))

    GridLayout {
        columns: 3
        columnSpacing: 24
        rowSpacing: 24

        GalleryCell {
            title: "Bars"
            VizFrame {
                anchors.fill: parent
                canvas: bars
                railLabel: qsTr("Open Numbers")
                BarsViz {
                    id: bars
                    objectName: "bars"
                    anchors.fill: parent
                    hueRole: "folder"
                    rows: gallery.state === "full" ? gallery.folders : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read the record") : ""
                    emptyText: qsTr("No folders in this period")
                }
            }
        }

        GalleryCell {
            title: "Run grid"
            VizFrame {
                anchors.fill: parent
                canvas: runGrid
                railLabel: qsTr("Open Review")
                RunGridViz {
                    id: runGrid
                    width: parent.width
                    height: implicitGridHeight
                    hueRole: "mint"
                    cells: gallery.state === "full" ? gallery.runCells : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read the run") : ""
                }
                plotArea: Qt.rect(0, 0, width, Math.max(40, runGrid.height))
            }
        }

        GalleryCell {
            title: "Kinds"
            VizFrame {
                anchors.fill: parent
                canvas: kindsList
                KindsListViz {
                    id: kindsList
                    width: parent.width
                    height: implicitListHeight
                    hueRole: "source"
                    kinds: gallery.state === "full" ? [
                        { key: "source:notes", label: "Notes", count: 412 },
                        { key: "source:shell", label: "Shell", count: 3120 },
                        { key: "source:web", label: "Web", count: 1804 },
                        { key: "source:files", label: "Files", count: 960 },
                        { key: "source:git", label: "Git", count: 211 },
                        { key: "source:chats", label: "AI chats", count: 88 },
                        { key: "source:clipboard", label: "Clipboard", count: 340 },
                        { key: "source:screens", label: "Screenshots", count: 1440 },
                    ] : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read sources") : ""
                }
                plotArea: Qt.rect(0, 0, width, Math.max(40, kindsList.height))
            }
        }

        GalleryCell {
            title: "Health"
            VizFrame {
                anchors.fill: parent
                canvas: health
                HealthDotsViz {
                    id: health
                    width: 36
                    height: 8
                    checks: [
                        { id: "encryption", state: "failing", detail: "BitLocker is off on C:" },
                        { id: "backup", state: "attention", detail: "Last backup 9 days ago" },
                        { id: "indexing", state: "good", detail: "Excluded from Windows Search" },
                    ]
                    onOpened: (check) => healthOpened.text = "Opened " + check
                }
                MonoLabel { id: healthOpened; y: 24; text: "Click a dot" }
            }
        }

        GalleryCell {
            title: "Palette wheel"
            Layout.rowSpan: 1
            PaletteWheel { anchors.fill: parent }
        }

        GalleryCell {
            title: "Waves"
            Waves {
                anchors.fill: parent
                report: gallery.state === "full" ? gallery.wavesReport : ({})
                busy: gallery.state === "loading"
                error: gallery.state === "error" ? qsTr("Could not read tags") : ""
            }
        }
    }

        Numbers {
            report: gallery.state === "full" ? gallery.numbersReport : ({})
            busy: gallery.state === "loading"
            error: gallery.state === "error" ? qsTr("Could not read the record") : ""
        }

        // Time: ribbon across the top, spine on the left, moment card when an hour is clicked.
        Item {
            VizFrame {
                id: ribbonFrame
                x: 160
                width: parent.width - 160 - 400
                height: 96
                canvas: ribbon
                railLabel: qsTr("Open Today")
                plotArea: ribbon.plot
                DayRibbonViz {
                    id: ribbon
                    anchors.fill: parent
                    hueRole: "mint"
                    dayStart: gallery.todayStart
                    hours: gallery.state === "full" ? gallery.ribbonHours : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read the day") : ""
                    onMomentRequested: (time) => { gallery.momentShown = gallery.sampleMoment(time) }
                }
                Rectangle {
                    visible: ribbon.dragging
                    x: ribbon.dragFrom; width: ribbon.dragTo - ribbon.dragFrom
                    y: ribbon.plot.y; height: ribbon.plot.height
                    color: Tokens.faint; border.color: Tokens.ink
                }
            }
            VizFrame {
                width: 140
                height: parent.height
                canvas: spine
                SpineRungsViz {
                    id: spine
                    anchors.fill: parent
                    rangeStart: gallery.todayStart
                    rangeEnd: gallery.todayStart + 86400
                    rungs: gallery.state === "full" ? gallery.spineRungs : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read the spine") : ""
                }
                Rectangle {
                    visible: spine.dragging
                    y: spine.dragFrom; height: spine.dragTo - spine.dragFrom
                    width: parent.width
                    color: Tokens.faint; border.color: Tokens.ink
                }
            }
            MomentCard {
                anchors.right: parent.right
                width: 380
                moment: gallery.momentShown
                onCloseRequested: gallery.momentShown = null
                onPromoteRequested: (start) => gallery.momentShown = Object.assign({}, gallery.momentShown, { promoted_entry_id: 1 })
            }
            MonoLabel {
                x: 160; y: 120
                text: "Drag the ribbon or the spine to set the period. Click an hour for its moment. Period: " + VizState.periodLabel
            }
        }

        // Table: the six modes over the same cells.
        GridLayout {
            columns: 3
            columnSpacing: 24
            rowSpacing: 24
            Repeater {
                model: ["grid", "heat", "dot", "bar", "stacked", "list"]
                delegate: GalleryCell {
                    id: tableCell
                    required property string modelData
                    title: modelData
                    VizFrame {
                        anchors.fill: parent
                        canvas: table
                        railLabel: qsTr("Open Table")
                        TableViz {
                            id: table
                            anchors.fill: parent
                            mode: tableCell.modelData
                            xProperty: "time"
                            yProperty: "folder"
                            hueRole: "folder"
                            cells: gallery.state === "full" ? gallery.tableCells : []
                            busy: gallery.state === "loading"
                            error: gallery.state === "error" ? qsTr("Could not run the table") : ""
                            onCellActivated: (x, y, label) => tableOpened.text = "Open " + label
                        }
                    }
                }
            }
        }

        // Structure: the folder tree, then the navigator minimap.
        RowLayout {
            spacing: 24
            GalleryCell {
                title: "Folder tree"
                Layout.preferredWidth: 360
                Layout.fillWidth: false
                VizFrame {
                    anchors.fill: parent
                    canvas: tree
                    railLabel: qsTr("Open Files")
                    FolderTreeViz {
                        id: tree
                        anchors.fill: parent
                        hueRole: "mint"
                        folders: gallery.state === "full" ? gallery.treeFolders : []
                        entries: gallery.state === "full" ? gallery.treeEntries : []
                        busy: gallery.state === "loading"
                        error: gallery.state === "error" ? qsTr("Could not read folders") : ""
                        onFileRequested: (entry, folder) => structureStatus.text = "File entry " + entry + " into folder " + folder
                        Component.onCompleted: expandAll(true)
                    }
                    Rectangle {
                        visible: tree.dragging && tree.dropRowY >= 0
                        y: tree.dropRowY; width: parent.width; height: tree.rowHeight
                        color: "transparent"; border.color: Tokens.ink
                    }
                    MonoLabel {
                        visible: tree.dragging
                        x: tree.dragPoint.x + 12; y: tree.dragPoint.y - 6
                        text: tree.dragLabel; color: Tokens.ink
                    }
                }
            }
            ColumnLayout {
                id: structureRight
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.minimumWidth: 480
                MonoLabel { id: structureStatus; text: "Drag an entry onto a folder"; color: Tokens.ink }
                Navigator {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clusters: gallery.state === "full" ? gallery.treeFolders.map(f => ({ id: f.id, name: f.name, count: 3 + (f.id * 37) % 40 })) : []
                    orphans: gallery.state === "full" ? gallery.treeEntries.filter(e => e.folder_id === 0) : []
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("Could not read clusters") : ""
                    onJump: (id, name) => structureStatus.text = "Jump to " + name
                    onOrphanChosen: (id) => structureStatus.text = "Open entry " + id
                }
            }
        }

        // Review: proposals with quotes, decisions applied locally to show the round trip.
        ReviewList {
            Component.onCompleted: if (gallery.page === "review") canvas.toggleQuote(1)
            items: gallery.state === "full" ? gallery.reviewItems : []
            busy: gallery.state === "loading"
            error: gallery.state === "error" ? qsTr("Could not read the review queue") : ""
            onDecide: (action, ids) => {
                gallery.reviewItems = gallery.reviewItems.map(item => ids.indexOf(item.id) < 0 ? item
                    : Object.assign({}, item, { accepted: action === "undo" ? null : action === "accept" }))
            }
        }

        // Detail: an entry with three versions; the newest shows its changes against the last.
        RowLayout {
            spacing: 24
            DetailPanel {
                Layout.preferredWidth: 520
                Layout.fillHeight: true
                entry: gallery.state === "full" ? gallery.detailEntry : null
                versions: gallery.state === "full" ? gallery.detailVersions : []
                busy: gallery.state === "loading"
                error: gallery.state === "error" ? qsTr("Could not read the entry") : ""
                onRestoreRequested: (id, base, version) => detailStatus.text = "Restore v" + version + " of entry " + id + " on top of v" + base
            }
            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignTop
                MonoLabel { id: detailStatus; text: "History lists versions newest first"; color: Tokens.ink }
                Item { height: 24 }
                JobDossier {
                    Layout.preferredWidth: 520
                    busy: gallery.state === "loading"
                    error: gallery.state === "error" ? qsTr("The run stopped") : ""
                    job: gallery.state === "full" ? {
                        title: "Tag run 3 · thesis themes", stage: 4, progress: 0.62, state: "running",
                        rows: [
                            { label: "Schema", value: "thesis-themes v2" }, { label: "Model", value: "ollama · llama3.2 · local" },
                            { label: "Scope", value: "501 entries in Thesis, last 90 days" }, { label: "Sample", value: "20 approved, A/B against v1" },
                            { label: "Batch", value: "12 of 21 · resumable by run id 3" }, { label: "Route key", value: "", revealed: false },
                        ],
                        cells: gallery.runCells,
                    } : ({})
                    onRevealRequested: (row) => detailStatus.text = "Reveal requested for row " + row
                }
            }
        }

        // Spheres: folders and tags with co-occurrence edges.
        VizFrame {
            canvas: spheres
            railLabel: qsTr("Open Spheres")
            SphereViz {
                id: spheres
                anchors.fill: parent
                nodes: gallery.state === "full" ? gallery.sphereGraph.nodes : []
                edges: gallery.state === "full" ? gallery.sphereGraph.edges : []
                busy: gallery.state === "loading"
                error: gallery.state === "error" ? qsTr("Could not read the graph") : ""
                Component.onCompleted: if (gallery.page === "spheres") isolate("folder:2")
            }
        }
    }

    readonly property real todayStart: { const d = new Date(); d.setHours(0, 0, 0, 0); return d.getTime() / 1000 }
    property var tableCells: {
        const folders = ["Thesis", "Harbour sensor", "Tide logger", "Violin", "Sourdough"]
        const cells = []
        for (let d = 6; d >= 0; --d) {
            const date = new Date(Date.now() - d * 86400000).toISOString().slice(0, 10)
            folders.forEach((name, i) => {
                const count = (d * 7 + i * 5) % 9
                if (count > 0)
                    cells.push({ x_key: date, x_label: date.slice(5), y_key: String(i + 1), y_label: name, count: count })
            })
        }
        return cells
    }
    property var treeFolders: [
        { id: 1, name: "Thesis", parent_id: 0 }, { id: 6, name: "Chapter 3", parent_id: 1 },
        { id: 2, name: "Harbour sensor", parent_id: 0 }, { id: 3, name: "Tide logger", parent_id: 2 },
        { id: 4, name: "Violin", parent_id: 0 }, { id: 5, name: "Sourdough", parent_id: 0 },
    ]
    property var treeEntries: [
        { id: 101, title: "Unsorted reading notes", folder_id: 0 }, { id: 102, title: "Voice memo 14:02", folder_id: 0 },
        { id: 103, title: "Literature map", folder_id: 1 }, { id: 104, title: "Tidal offsets derivation", folder_id: 6 },
        { id: 105, title: "Sensor housing v2", folder_id: 2 }, { id: 106, title: "Bowing exercises", folder_id: 4 },
        { id: 107, title: "Starter feeding log", folder_id: 5 }, { id: 108, title: "Calibration run", folder_id: 3 },
    ]
    property var reviewItems: [
        { id: 1, entry_id: 101, run_id: 3, kind: "tag", value: "thesis", model: "ollama:llama3.2", confidence: 0.91, accepted: null,
          evidence: "Chapter three needs the tidal offsets derivation before the literature map can be finalised; the supervisor asked for both by Friday." },
        { id: 2, entry_id: 102, run_id: 3, kind: "folder", value: "Harbour sensor", model: "ollama:llama3.2", confidence: 0.74, accepted: null,
          evidence: "Voice memo: the housing leaks at the cable gland again, try the second O-ring size and re-run calibration tonight." },
        { id: 3, entry_id: 106, run_id: 3, kind: "tag", value: "practice", model: "no-ai", confidence: 1, accepted: true,
          evidence: "Bowing exercises, slow full bows on open strings, then the Kreutzer etude at 60." },
        { id: 4, entry_id: 107, run_id: 2, kind: "tag", value: "baking", model: "no-ai", confidence: 1, accepted: false,
          evidence: "Starter feeding log: 1:5:5 at 21 degrees, doubled in six hours." },
    ]
    property var detailEntry: ({
        id: 104, kind: "note", source: "vault", occurred_at: Date.now() / 1000 - 7200, version: 2, editable: true,
        tags: ["thesis", "tides"],
        content: "# Tidal offsets derivation

The harbour gauge lags the open-sea prediction by about 34 minutes at springs. Use the cosine fit from the March run, not the linear one.",
    })
    property var detailVersions: [
        { version: 0, editor: "original", created_at: Date.now() / 1000 - 86400 * 3,
          content: "# Tidal offsets

The harbour gauge lags the open-sea prediction by about 20 minutes. Use the linear fit." },
        { version: 1, editor: "you", created_at: Date.now() / 1000 - 86400,
          content: "# Tidal offsets derivation

The harbour gauge lags the open-sea prediction by about 34 minutes. Use the linear fit from the March run." },
        { version: 2, editor: "claude", created_at: Date.now() / 1000 - 7200,
          content: "# Tidal offsets derivation

The harbour gauge lags the open-sea prediction by about 34 minutes at springs. Use the cosine fit from the March run, not the linear one." },
    ]
    property var sphereGraph: {
        const folders = ["Thesis", "Harbour sensor", "Tide logger", "Violin", "Sourdough", "Running", "Reading group", "Fantasy league"]
        const tags = ["tides", "calibration", "literature", "practice", "baking", "training", "novels", "draft", "bugs", "ideas",
                      "supervisor", "hardware", "recipes", "races", "etudes", "maps", "sensors", "chapters", "trades", "notes"]
        const nodes = folders.map((name, i) => ({ key: "folder:" + (i + 1), label: name, count: 20 + (i * 53) % 180 }))
            .concat(tags.map((name, i) => ({ key: "tag:" + (i + 1), label: name, count: 3 + (i * 31) % 60 })))
        const edges = []
        tags.forEach((name, i) => {
            edges.push({ from: "tag:" + (i + 1), to: "folder:" + (1 + i % folders.length), weight: 1 + (i % 3) })
            if (i % 3 === 0)
                edges.push({ from: "tag:" + (i + 1), to: "folder:" + (1 + (i * 5 + 2) % folders.length), weight: 0.5 })
            if (i > 0 && i % 4 === 1)
                edges.push({ from: "tag:" + (i + 1), to: "tag:" + i, weight: 0.3 })
        })
        edges.push({ from: "folder:2", to: "folder:3", weight: 2.5 })
        edges.push({ from: "folder:1", to: "folder:7", weight: 1 })
        return { nodes: nodes, edges: edges }
    }
    property var momentShown: null
    Component.onCompleted: if (page === "time") momentShown = sampleMoment(todayStart + 14 * 3600 + 600)
    function sampleMoment(time) {
        return {
            start: time, end: time + 300, dominant_app: "code", dominant_title: "thesis/chapter-3.md — corpusbrain",
            titles: ["thesis/chapter-3.md", "Harbour sensor dashboard", "Pull request #12"],
            had_clipboard_change: true, screenshot_ids: [41, 42], keystrokes: 612, idle_seconds: 48,
            project_id: 1, promoted_entry_id: null, system_events: ["Resumed from sleep", "VPN Work connected"],
            commands: [
                { entry_id: 7, occurred_at: time + 30, command: "cargo test --locked", exit_code: 101 },
                { entry_id: 8, occurred_at: time + 140, command: "git commit -m \"Fix tide offsets\"", exit_code: 0 },
            ],
        }
    }
    property var ribbonHours: {
        const hours = []
        for (let h = 0; h < 24; ++h) {
            const busy = h >= 8 && h <= 22 ? Math.round(40 + 60 * Math.sin((h - 8) / 14 * Math.PI)) : (h === 1 ? 6 : 0)
            hours.push({ start: todayStart + h * 3600, authored: Math.round(busy / 10), activity: busy, ambient: busy ? 12 : 0,
                         failures: h === 11 || h === 16 ? 2 : 0, screenshots: busy ? 6 : 0 })
        }
        return hours
    }
    property var spineRungs: {
        const rungs = []
        for (let m = 8 * 60; m < 22 * 60; m += 3) {
            if ((m * 7) % 11 < 4)
                continue
            rungs.push({ start: todayStart + m * 60, project_id: m < 13 * 60 ? 1 : m < 17 * 60 ? 2 : null,
                         events: 1 + (m * 13) % 9, failed: m % 97 === 0, screenshot: m % 10 === 0 })
        }
        return rungs
    }

    property var numbersReport: {
        const today = Math.floor(Date.now() / 86400000)
        const growth = []
        for (let day = 6; day >= 0; --day)
            growth.push({ day: (today - day) * 86400, authored: 4 + (day * 5) % 7, activity: 60 + (day * 37) % 50 })
        return {
            totals: { authored: 38, activity: 512, words: 18240 },
            moments: 1204,
            growth: growth,
            sources: [
                { id: null, label: "shell", counts: { authored: 0, activity: 288, words: 0 } },
                { id: null, label: "web", counts: { authored: 0, activity: 160, words: 0 } },
                { id: null, label: "notes", counts: { authored: 31, activity: 0, words: 15100 } },
                { id: null, label: "git", counts: { authored: 7, activity: 64, words: 3140 } },
            ],
            projects: [
                { id: 1, label: "Thesis", counts: { authored: 20, activity: 210, words: 9800 } },
                { id: 2, label: "Harbour sensor", counts: { authored: 9, activity: 180, words: 4100 } },
                { id: null, label: "Unattributed", counts: { authored: 9, activity: 122, words: 4340 } },
            ],
        }
    }

    // Run grid: 120 rows of a tagging batch, a third accepted, a few highlighted.
    property var runCells: {
        const cells = []
        for (let i = 0; i < 120; ++i) {
            const state = i % 17 === 3 ? "highlight" : i % 3 === 0 ? "normal" : "idle"
            cells.push({ key: "entry:" + (1000 + i), state: state, label: "Entry " + (1000 + i) + " · " + state })
        }
        return cells
    }

    // Waves: four tags over 60 days with different periods so the phasing is visible.
    property var wavesReport: {
        const today = Math.floor(Date.now() / 86400000)
        const names = ["thesis", "violin", "running", "reading group"]
        const series = names.map((name, index) => {
            const counts = []
            for (let day = 0; day < 60; ++day)
                counts.push(Math.max(0, Math.round(6 + 5 * Math.sin(day / (3 + index * 1.7) + index) + (day * 7 + index * 13) % 4)))
            return { id: index + 1, name: name, counts: counts }
        })
        return { start_day: today - 59, end_day: today, series: series }
    }

    component GalleryCell: Item {
        property string title
        default property alias content: body.data
        Layout.fillWidth: true
        Layout.fillHeight: true
        Layout.minimumHeight: 200
        MonoLabel { id: heading; text: parent.title; color: Tokens.ink }
        Rectangle { anchors.top: heading.bottom; anchors.topMargin: 6; width: parent.width; height: 1; color: Tokens.hairline }
        Item { id: body; anchors.fill: parent; anchors.topMargin: 28 }
    }
}
