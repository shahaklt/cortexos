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

    GridLayout {
        anchors.fill: parent
        anchors.margins: 24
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
