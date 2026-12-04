pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Pane {
    id: tour
    property int step: -1
    signal previewRequested(int step)

    readonly property var steps: [
        {title: qsTr("Anatomy"), hint: qsTr("Drag to orbit. Scroll out to reveal the body or in to inspect the cortex.")},
        {title: qsTr("Focus brain"), hint: qsTr("Frame the brain and fade the spine and its activity rungs.")},
        {title: qsTr("Notes and links"), hint: qsTr("Open a note beside the canvas. In neuron view, axons show its recorded links.")},
        {title: qsTr("Spheres"), hint: qsTr("See the same entries grouped into folder clusters.")},
        {title: qsTr("Folder tree"), hint: qsTr("Expand a folder to browse its notes. Select a note to open it.")},
        {title: qsTr("Table"), hint: qsTr("Choose two properties and run the query. Change the chart style to compare displays.")},
        {title: qsTr("Waves"), hint: qsTr("Compare tag activity on a common time axis. Zoom the scale or smooth daily variation.")},
        {title: qsTr("Review"), hint: qsTr("Inspect pending suggestions alongside their source excerpts before making a decision.")},
        {title: qsTr("Mindspaces"), hint: qsTr("Save a named view and reopen it from the wordmark or with /space.")}
    ]

    function start() {
        step = 0
        previewRequested(step)
    }

    visible: step >= 0
    padding: 12
    background: Rectangle {
        radius: 6
        color: "#1a202c"
        border.color: "#354051"
    }

    contentItem: ColumnLayout {
        spacing: 7
        Label {
            Layout.fillWidth: true
            color: "#e6edf6"
            font.weight: Font.DemiBold
            text: tour.step >= 0 ? qsTr("%1 of %2 · %3").arg(tour.step + 1)
                .arg(tour.steps.length).arg(tour.steps[tour.step].title) : ""
        }
        Label {
            Layout.fillWidth: true
            color: "#e6edf6"
            wrapMode: Text.Wrap
            text: tour.step >= 0 ? tour.steps[tour.step].hint : ""
        }
        RowLayout {
            Button { text: qsTr("Exit"); onClicked: tour.step = -1 }
            Item { Layout.fillWidth: true }
            Button {
                text: qsTr("Back")
                enabled: tour.step > 0
                onClicked: { tour.step--; tour.previewRequested(tour.step) }
            }
            Button {
                text: qsTr("Show step")
                onClicked: tour.previewRequested(tour.step)
            }
            Button {
                text: tour.step < tour.steps.length - 1 ? qsTr("Next") : qsTr("Done")
                onClicked: {
                    if (tour.step === tour.steps.length - 1)
                        tour.step = -1
                    else {
                        tour.step++
                        tour.previewRequested(tour.step)
                    }
                }
            }
        }
    }
}
