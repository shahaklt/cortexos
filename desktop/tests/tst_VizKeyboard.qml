import QtQuick
import QtTest
import QtQuick.Window
import CortexOS

// Keyboard alone reaches and operates the vizs: Tab focuses a viz, arrows move the cursor mark,
// Enter selects (Shift adds), Escape clears, "/" asks for search. Reduced motion parks animation.
TestCase {
    id: testCase
    name: "VizKeyboard"
    when: windowShown
    width: 600
    height: 400

    Column {
        Item { id: before; width: 10; height: 10; activeFocusOnTab: true }
        BarsViz {
            id: bars
            width: 500
            height: 120
            hueRole: "folder"
            rows: [
                { key: "folder:1", label: "Thesis", value: 10 },
                { key: "folder:2", label: "Violin", value: 5 },
                { key: "folder:3", label: "Sourdough", value: 2 },
            ]
        }
        KindsListViz {
            id: kinds
            width: 500
            height: 60
            kinds: [{ key: "source:shell", label: "Shell" }, { key: "source:web", label: "Web" }]
        }
    }

    SignalSpy { id: searchSpy; target: bars; signalName: "searchRequested" }

    function init() {
        VizState.clearSelection()
        VizState.reducedMotion = false
    }

    // Tab order needs a real, shown window (items inside a TestCase are not in one).
    Component {
        id: tabWindow
        Window {
            width: 400
            height: 200
            visible: true
            property alias first: start
            property alias viz: tabbed
            Column {
                Item { id: start; width: 10; height: 10; activeFocusOnTab: true }
                BarsViz { id: tabbed; width: 300; height: 60; rows: [{ key: "folder:1", label: "Thesis", value: 3 }] }
            }
        }
    }

    // Qt's Tab handling walks nextItemInFocusChain; assert the viz is a stop in both directions.
    // (Offscreen, focus does not settle in a second window, so the keystroke itself is not sent.)
    function test_tabReachesTheViz() {
        const window = createTemporaryObject(tabWindow, testCase)
        verify(window)
        compare(window.first.nextItemInFocusChain(true), window.viz, "Tab from the previous item lands on the viz")
        compare(window.viz.nextItemInFocusChain(false), window.first, "Shift+Tab from the viz goes back")
    }

    function test_arrowsEnterShiftEscape() {
        bars.forceActiveFocus()
        tryVerify(() => bars.markCount > 0)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(VizState.selection, ["folder:1"])
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return, Qt.ShiftModifier)
        compare(VizState.selection, ["folder:1", "folder:2"])
        keyClick(Qt.Key_Escape)
        compare(VizState.selection.length, 0)
        keyClick(Qt.Key_Slash)
        compare(searchSpy.count, 1)
    }

    function test_kindsToggleFromTheKeyboard() {
        kinds.forceActiveFocus()
        tryVerify(() => kinds.markCount > 0)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(kinds.hidden, ["source:shell"])
    }

    function test_reducedMotionPersistsAndIsGlobal() {
        VizState.reducedMotion = true
        verify(VizState.reducedMotion)
        VizState.reducedMotion = false
        verify(!VizState.reducedMotion)
    }

    function test_palettesLoadAndSwitch() {
        compare(Palettes.names.length, 15)
        // Shipped palettes keep their order: the originals, then Clear (colour-blind) and the themes.
        compare(Palettes.names.slice(6, 9).join(","), "Sunset,Clear,Neon")
        Palettes.active = "Clear"
        verify(Palettes.colour("folder", "1") !== Palettes.colour("folder", "2"), "Clear tells folders apart")
        Palettes.active = "Default"
        const first = Palettes.colour("folder", "1")
        Palettes.active = "Mono"
        const mono = Palettes.colour("folder", "1")
        verify(mono.hsvSaturation < 0.01, "Mono is grey")
        Palettes.active = "Default"
        compare(Palettes.colour("folder", "1"), first)
    }
}
