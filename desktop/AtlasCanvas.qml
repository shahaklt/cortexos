import QtQuick
import QtQuick.Controls
import Corpusbrain 1.0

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

    onDayHoursChanged: {
        if (dayHours.length)
            recordBackend.loadSpineRungs(dayHours[0].start, dayHours[dayHours.length - 1].start + 3600)
        else
            activity = []
    }
    property var entry: null
    property real hoveredEntry: 0
    property var preview: null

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
    Component.onCompleted: recordBackend.loadBrainPoints()
    Timer {
        interval: 5000
        repeat: true
        running: surface.visible
        onTriggered: recordBackend.loadBrainPoints()
    }

    Connections {
        target: recordBackend
        function onSpineRungsReady(start, rungs) {
            if (surface.dayHours.length && start === surface.firstHour)
                surface.activity = rungs
        }
        function onCanvasLinksReady(links) { surface.links = links }
        function onBrainPointsReady(entries) { surface.entries = entries }
        function onCanvasPreviewReady(id, entry) {
            if (id === surface.hoveredEntry)
                surface.preview = entry
        }
        function onCanvasEntryReady(id, entry) {
            if (id === canvas.selected)
                surface.entry = entry
        }
    }

    Shortcut { sequence: "B"; onActivated: canvas.brainFocused = !canvas.brainFocused }
    Shortcut { sequence: "N"; onActivated: canvas.neurons = !canvas.neurons }
    Shortcut { sequence: "F"; onActivated: canvas.fit() }

    Button {
        id: focusButton
        anchors.top: parent.top
        anchors.left: parent.left
        z: 1
        text: qsTr("Focus brain")
        checkable: true
        checked: canvas.brainFocused
        onClicked: canvas.brainFocused = checked
    }

    Button {
        anchors.top: focusButton.top
        anchors.left: focusButton.right
        anchors.leftMargin: 8
        z: 1
        text: qsTr("Neurons")
        highlighted: canvas.neurons
        onClicked: canvas.neurons = !canvas.neurons
    }

    AtlasView {
        id: canvas
        activeFocusOnTab: true
        onActiveFocusChanged: {
            if (!activeFocus)
                surface.orbitHeld = false
        }
        Keys.onSpacePressed: event => {
            surface.orbitHeld = true
            canvas.stopOrbit()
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
        links: surface.links
        onNeuronsChanged: {
            if (neurons)
                recordBackend.loadCanvasLinks()
        }
        rungs: surface.activity
        dayStart: surface.firstHour
        dayEnd: surface.dayEnd
        ribbonTime: surface.ribbonTime
        onSelectedChanged: {
            surface.clearPreview()
            surface.entry = null
            if (selected)
                recordBackend.loadCanvasEntry(selected)
        }

        DragHandler {
            target: null
            acceptedButtons: Qt.LeftButton
            property vector2d releaseVelocity: Qt.vector2d(0, 0)
            onActiveChanged: {
                if (active) {
                    surface.clearPreview()
                    canvas.forceActiveFocus()
                    canvas.stopOrbit()
                    releaseVelocity = Qt.vector2d(0, 0)
                } else if (!surface.orbitHeld) {
                    canvas.coast(releaseVelocity.x, releaseVelocity.y)
                }
            }
            onTranslationChanged: delta => {
                if (active && !surface.orbitHeld) {
                    releaseVelocity = centroid.velocity
                    canvas.orbit(delta.x, delta.y)
                }
            }
        }

        DragHandler {
            target: null
            acceptedButtons: Qt.RightButton
            onTranslationChanged: delta => canvas.pan(delta.x, delta.y)
        }

        WheelHandler {
            target: null
            onWheel: event => {
                surface.clearPreview()
                canvas.dolly(event.angleDelta.y / 120)
            }
        }

        HoverHandler {
            id: pointer
            onHoveredChanged: {
                if (!hovered)
                    surface.clearPreview()
            }
            onPointChanged: {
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
            visible: !!surface.preview && !canvas.selected
            width: 320
            x: Math.max(0, Math.min(canvas.width - width, pointer.point.position.x + 15))
            y: Math.max(0, Math.min(canvas.height - height, pointer.point.position.y + 15))

            Label {
                width: 292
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
            }
        }

        Label {
            anchors.centerIn: parent
            visible: canvas.error.length > 0
            text: canvas.error
        }
    }

    Pane {
        id: detail
        visible: canvas.selected !== 0
        width: 320
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.bottom: parent.bottom

        Button {
            id: close
            anchors.right: parent.right
            text: qsTr("Close")
            onClicked: canvas.selected = 0
        }

        ScrollView {
            anchors.top: close.bottom
            anchors.topMargin: 12
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            contentWidth: availableWidth

            TextArea {
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.Wrap
                text: surface.entry ? surface.entry.content : qsTr("Loading entry…")
            }
        }
    }
}
