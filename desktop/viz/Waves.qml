import QtQuick
import QtQuick.Controls
import Corpusbrain

// Waves with its controls: scale and smoothing as two 120 px range inputs top right, a
// full-height 1 px white rule under the pointer and a top-left readout of every value there.
Item {
    id: root
    property alias report: waves.report
    property alias canvas: waves
    property alias busy: waves.busy
    property alias error: waves.error

    VizFrame {
        id: frame
        anchors.fill: parent
        anchors.topMargin: 28
        canvas: waves
        railLabel: qsTr("Open Waves")
        plotArea: waves.plot
        WavesViz {
            id: waves
            anchors.fill: parent
            hueRole: "tag"
            logScale: scaleInput.value >= 0.5
            smoothing: Math.round(smoothingInput.value)
        }

        Rectangle {
            visible: waves.hoverDay >= 0
            x: Math.round(waves.hoverX)
            y: waves.plot.y
            width: 1
            height: waves.plot.height
            color: Tokens.ink
        }

        Column {
            visible: waves.hoverDay >= 0
            x: waves.plot.x + 8
            y: waves.plot.y + 4
            spacing: 2
            Repeater {
                model: waves.hoverValues
                delegate: Row {
                    required property var modelData
                    spacing: 6
                    Rectangle { width: 7; height: 2; y: 6; color: modelData.colour }
                    MonoLabel { text: modelData.name; small: true }
                    MonoLabel { text: modelData.value; small: true; color: Tokens.ink }
                }
            }
        }
    }

    Row {
        anchors.right: parent.right
        spacing: 16
        RangeInput {
            id: scaleInput
            label: value >= 0.5 ? qsTr("Log") : qsTr("Linear")
            from: 0; to: 1; stepSize: 1
            accessibleName: qsTr("Scale")
        }
        RangeInput {
            id: smoothingInput
            label: qsTr("Smooth %1").arg(Math.round(value))
            from: 0; to: 100; stepSize: 1
            accessibleName: qsTr("Smoothing")
        }
    }

    component RangeInput: Row {
        property alias value: slider.value
        property alias from: slider.from
        property alias to: slider.to
        property alias stepSize: slider.stepSize
        property string label
        property string accessibleName
        spacing: 8
        MonoLabel { text: parent.label; width: 84; horizontalAlignment: Text.AlignRight; anchors.verticalCenter: parent.verticalCenter }
        Slider {
            id: slider
            width: 120
            snapMode: Slider.SnapAlways
            Accessible.name: parent.accessibleName
            background: Item {
                implicitWidth: 120
                implicitHeight: 16
                Rectangle { y: parent.height / 2; width: parent.width; height: 1; color: Tokens.hairline }
                Rectangle { y: parent.height / 2 - 0.5; width: slider.visualPosition * parent.width; height: 2; color: Tokens.ink }
            }
            handle: Rectangle {
                x: slider.leftPadding + slider.visualPosition * (slider.availableWidth - width)
                y: slider.topPadding + slider.availableHeight / 2 - height / 2
                width: 7; height: 7
                color: Tokens.ink
                border.color: slider.activeFocus ? Tokens.ink : "transparent"
                Rectangle {
                    visible: slider.activeFocus
                    anchors.fill: parent; anchors.margins: -4
                    color: "transparent"; border.color: Tokens.ink
                }
            }
        }
    }
}
