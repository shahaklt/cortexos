pragma ComponentBehavior: Bound
import QtQuick
import Corpusbrain

// Labels for the current form: axis names, wedge names, and boxed cluster titles. Each label
// is pinned to a point in the world and follows the camera; all of them fade out while the
// points are in flight and back in when they land.
Item {
    id: overlay
    required property var atlas
    property int tick: 0
    readonly property real shown: {
        if (!atlas || atlas.layoutForm === "anatomy" || atlas.morphing)
            return 0
        const a = atlas.arrangement
        return Math.max(0, (a - 0.6) / 0.4)
    }
    enabled: false

    Connections {
        target: overlay.atlas
        function onViewChanged() { overlay.tick++ }
    }

    Repeater {
        model: overlay.atlas ? overlay.atlas.formLabels : []
        Item {
            id: label
            required property var modelData
            readonly property point at: {
                overlay.tick
                return overlay.atlas.projectForm(modelData.x, modelData.y, modelData.z)
            }
            x: at.x
            y: at.y
            opacity: overlay.shown * modelData.weight
            visible: opacity > 0.01
            Behavior on opacity { enabled: !VizState.reducedMotion; NumberAnimation { duration: 320; easing.type: Easing.OutCubic } }

            Item {
                // The text box hangs off the anchor point by its alignment, then rotates about it.
                rotation: label.modelData.angle
                transformOrigin: Item.TopLeft
                Rectangle {
                    id: box
                    readonly property bool boxed: label.modelData.boxed
                    x: label.modelData.align === 0 ? 0 : label.modelData.align === 1 ? -width / 2 : -width
                    y: -height / 2
                    width: text.implicitWidth + (boxed ? 10 : 0)
                    height: text.implicitHeight + (boxed ? 5 : 0)
                    color: boxed ? "#000000" : "transparent"
                    border.width: boxed ? 1 : 0
                    border.color: Qt.rgba(1, 1, 1, 0.75)
                    Text {
                        id: text
                        anchors.centerIn: parent
                        text: label.modelData.text
                        font.pixelSize: box.boxed ? 10 : 9
                        font.family: Tokens.mono
                        color: box.boxed ? "#ffffff" : Qt.rgba(1, 1, 1, 0.72)
                        renderType: Text.NativeRendering
                    }
                }
            }
        }
    }
}
