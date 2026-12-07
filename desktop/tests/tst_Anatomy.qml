import QtQuick
import QtTest
import CortexOS
import ".."

// The nervous-system atlas, per-system styling, the camera and custom data palettes.
TestCase {
    id: root
    name: "Anatomy"
    when: windowShown
    width: 640
    height: 480

    Component {
        id: panelComponent
        ViewPanel {
            width: 248
            height: 480
            appearance: ({form: "anatomy", layout: "spheres", labels: "hover", brightness: 1, quality: 3})
            themes: [{name: "Graphite", background: "#000000", panel: "#000000", border: "#383838", accent: "#ffffff"},
                     {name: "Custom", background: "#050505", panel: "#0d0d0d", border: "#333333", accent: "#ffffff"}]
            themeIndex: 1
            activeTheme: themes[1]
            split: false
            demoAvailable: false
        }
    }

    AtlasView {
        id: atlas
        width: 640
        height: 480
        atlasPath: ":/atlas/cortexos.json"
    }

    function test_systemsCoverTheNervousSystem() {
        compare(atlas.error, "")
        const keys = atlas.systems.map(system => system.key)
        for (const key of ["cortex", "deep", "cerebellum", "brainstem", "cord", "ganglia", "nerves"])
            verify(keys.includes(key), key)
        verify(!keys.includes("bone"), "no skeleton, just the nervous system")
        verify(atlas.systems.find(system => system.key === "nerves").lines)
        compare(keys[0], "cortex", "listed top of the body first")
    }

    function test_opacityColoursAndSizeAreKeptAndClamped() {
        atlas.systemOpacity = {nerves: 0, cortex: 1.5}
        compare(atlas.systemOpacity.nerves, 0)
        atlas.systemColours = {nerves: "#ffd84d"}
        compare(atlas.systemColours.nerves, "#ffd84d")
        atlas.pointSize = 99
        compare(atlas.pointSize, 4)
        atlas.pointSize = 1.3
        atlas.impulses = false
        verify(!atlas.impulses)
        atlas.systemOpacity = {}
        atlas.systemColours = {}
        atlas.impulses = true
    }

    function test_bodyViewAndSavedCameras() {
        atlas.showBody()
        verify(atlas.bodyView)
        const saved = atlas.camera()
        verify(saved.body)
        verify(saved.zoom < 1, "the body is framed further out than the brain")
        atlas.fit()
        verify(!atlas.bodyView)
        atlas.lookFrom("left")
        tryVerify(() => Math.round(atlas.camera().yaw) === 90, 2000, "glides to the left view")
        atlas.setCamera(saved)
        verify(atlas.bodyView)
        compare(atlas.camera().zoom, saved.zoom)
        atlas.setCamera({yaw: "x", pitch: 400})
        compare(atlas.camera().pitch, 70)
        atlas.fit()
    }

    function test_customPalettesAreSavedAndRemoved() {
        const stops = Palettes.stops("Default").map(colour => colour.toString())
        stops[0] = "#123456"
        verify(!Palettes.saveCustom("Default", stops), "a built-in name is refused")
        verify(!Palettes.saveCustom("Short", stops.slice(1)), "twelve stops are needed")
        verify(Palettes.saveCustom("Test anatomy palette", stops))
        verify(Palettes.names.includes("Test anatomy palette"))
        verify(Palettes.isCustom("Test anatomy palette"))
        compare(Palettes.stop("Test anatomy palette", 0).toString(), "#123456")
        verify(!Palettes.isCustom("Default"))
        verify(Palettes.removeCustom("Test anatomy palette"))
        verify(!Palettes.names.includes("Test anatomy palette"))
    }

    function test_replayLightsEntriesAsTheClockPasses() {
        atlas.records = [
            {id: 1, occurred_at: 1000, folder_id: 1, folder_name: "A"},
            {id: 2, occurred_at: 5000, folder_id: 1, folder_name: "A"},
            {id: 3, occurred_at: 50, folder_id: null},
        ]
        compare(atlas.replayTime, -1)
        compare(atlas.replayCount(), 0, "no replay, nothing counted")
        atlas.replayFrom = 100
        atlas.replayTime = 2000
        compare(atlas.replayCount(), 1, "only the entry the clock has passed, not the one before the day")
        atlas.replayTime = 6000
        compare(atlas.replayCount(), 2)
        atlas.replayTime = -1
        compare(atlas.replayCount(), 0)
        atlas.replayFrom = 0
        atlas.records = []
    }

    function test_viewPanelDrivesTheAnatomy() {
        const panel = createTemporaryObject(panelComponent, root, {atlas: atlas})
        verify(panel)
        compare(panel.currentScheme, "Chrome")
        atlas.systemColours = Object.assign({}, panel.schemeColours("Neon"))
        compare(panel.currentScheme, "Neon")
        panel.setSystem("systemColours", "nerves", "#010203")
        compare(panel.currentScheme, "", "an edited scheme has no name until saved")
        panel.setSystem("systemOpacity", "cerebellum", 0)
        compare(atlas.systemOpacity.cerebellum, 0)
        verify(panel.schemeNames.includes("Clinical"))
        atlas.systemColours = {}
        atlas.systemOpacity = {}
    }
}
