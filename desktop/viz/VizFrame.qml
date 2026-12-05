import QtQuick
import QtQuick.Controls
import QtQuick.Dialogs
import Corpusbrain

// Chrome around one VizCanvas: labels, the empty/loading/error line, the hover readout, the
// keyboard focus outline and the context menu. The canvas is the frame's child; set `canvas`.
Item {
    id: frame
    property VizCanvas canvas
    // Name used by the rail action in the context menu ("Open Waves", ...).
    property string railLabel: ""
    property bool showTooltip: true
    signal railTriggered()
    signal searchRequested()

    // Plot area inset for the empty line; subclasses with axes set this to their plot rect.
    property rect plotArea: Qt.rect(0, 0, width, height)

    // Labels published by the canvas. Drawn as text over the GPU marks.
    Repeater {
        model: frame.canvas ? frame.canvas.labels : []
        delegate: MonoLabel {
            required property var modelData
            x: modelData.align === "right" ? modelData.x - implicitWidth
               : modelData.align === "center" ? modelData.x - implicitWidth / 2 : modelData.x
            y: modelData.valign === "bottom" ? modelData.y - implicitHeight
               : modelData.valign === "center" ? modelData.y - implicitHeight / 2 : modelData.y
            text: modelData.text
            small: modelData.small === true
            font.pixelSize: modelData.size !== undefined ? modelData.size : (small ? Tokens.monoSmall : Tokens.monoSize)
            font.family: modelData.prose === true ? Tokens.prose : Tokens.mono
            font.capitalization: modelData.prose === true ? Font.MixedCase : Font.AllUppercase
            font.letterSpacing: modelData.prose === true ? 0 : 0.08 * font.pixelSize
            width: modelData.width !== undefined ? modelData.width : implicitWidth
            wrapMode: modelData.wrap === true ? Text.WordWrap : Text.NoWrap
            elide: modelData.wrap === true ? Text.ElideNone : Text.ElideRight
            strong: modelData.strong === true
            color: modelData.colour !== undefined ? modelData.colour : Tokens.muted
            rotation: modelData.rotation || 0
            transformOrigin: modelData.align === "right" ? Item.Right
                             : modelData.align === "center" ? Item.Center : Item.Left
            opacity: modelData.opacity !== undefined ? modelData.opacity : 1
        }
    }

    // Empty, loading and error states keep the axes and put one 11 px mono line in the plot area.
    MonoLabel {
        visible: frame.canvas && frame.canvas.status !== "ready"
        x: frame.plotArea.x + 12
        y: frame.plotArea.y + frame.plotArea.height / 2 - height / 2
        width: Math.max(0, frame.plotArea.width - 24)
        horizontalAlignment: Text.AlignHCenter
        color: frame.canvas && frame.canvas.status === "error" ? Tokens.ink : Tokens.muted
        text: frame.canvas ? frame.canvas.message : ""
        Accessible.role: Accessible.StaticText
    }

    // Hover readout.
    Rectangle {
        id: tip
        visible: frame.showTooltip && frame.canvas && frame.canvas.hoverText.length > 0
        color: Tokens.ground
        border.color: Tokens.hairline
        border.width: 1
        width: tipText.implicitWidth + 16
        height: tipText.implicitHeight + 10
        x: frame.canvas ? Math.min(frame.width - width - 2, Math.max(2, frame.canvas.hoverPoint.x + 14)) : 0
        y: frame.canvas ? Math.max(2, frame.canvas.hoverPoint.y - height - 10) : 0
        z: 10
        MonoLabel {
            id: tipText
            anchors.centerIn: parent
            color: Tokens.ink
            text: frame.canvas ? frame.canvas.hoverText : ""
            elide: Text.ElideNone
        }
    }

    // Focus is 1 px solid white, offset 3 px.
    Rectangle {
        visible: frame.canvas && frame.canvas.activeFocus
        anchors.fill: parent
        anchors.margins: -3
        color: "transparent"
        border.color: Tokens.ink
        border.width: 1
        z: 11
    }

    Connections {
        target: frame.canvas
        function onContextRequested(x, y, key) { menu.popup(frame, x, y) }
        function onSearchRequested() { frame.searchRequested() }
    }

    Menu {
        id: menu
        MenuItem {
            text: frame.railLabel.length ? frame.railLabel : qsTr("Open view")
            visible: frame.railLabel.length > 0
            height: visible ? implicitHeight : 0
            onTriggered: frame.railTriggered()
        }
        MenuItem { text: qsTr("Export PNG"); onTriggered: exportDialog.open() }
        MenuItem { text: qsTr("Clear selection"); enabled: VizState.hasSelection; onTriggered: VizState.clearSelection() }
    }

    FileDialog {
        id: exportDialog
        fileMode: FileDialog.SaveFile
        nameFilters: ["PNG image (*.png)"]
        defaultSuffix: "png"
        onAccepted: frame.exportTo(selectedFile)
    }

    function exportTo(url) {
        frame.grabToImage(function(result) { frame.canvas.exportPng(url, result.image) },
                          Qt.size(frame.width * 2, frame.height * 2))
    }
}
