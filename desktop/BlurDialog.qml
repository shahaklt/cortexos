pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

// Blur regions: pick a window from its latest screenshot, drag rectangles over what must never be
// read, and save them for that window title. Future screenshots of matching windows have those
// regions pixelated before OCR and before anything is stored.
Dialog {
    id: blur
    title: qsTr("Blur regions")
    anchors.centerIn: parent
    width: Math.min(1100, parent.width - 48)
    height: Math.min(720, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle { color: "#0a0a0a"; border.width: 1; border.color: "#262626"; radius: 8 }

    property var candidates: []
    property var rules: []
    property int chosen: -1
    property string imagePath: ""
    property var draft: null          // {x, y, width, height} in fractions while dragging
    property string status: ""
    readonly property var current: chosen >= 0 && chosen < candidates.length ? candidates[chosen] : null
    // Rules that apply to the chosen window (same matching as the backend: substring, any case).
    readonly property var applying: current ? rules.filter(rule => current.title.toLowerCase().indexOf(rule.title.toLowerCase()) >= 0) : []

    // One backend call at a time: rules first, then the candidate windows.
    function reload() { recordBackend.blur(["list"]) }
    function choose(index) {
        chosen = index
        draft = null
        match.text = candidates[index].title
        imagePath = ""
        recordBackend.blur(["export", String(candidates[index].screenshot_id)])
    }

    onOpened: reload()
    Connections {
        target: recordBackend
        enabled: blur.visible
        function onBlurReady(action, response) {
            if (action === "list") {
                blur.rules = response
                if (blur.candidates.length === 0)
                    recordBackend.blur(["candidates"])
            } else if (action === "candidates") {
                blur.candidates = response
                if (blur.chosen < 0 && response.length)
                    blur.choose(0)
            } else if (action === "export") {
                blur.imagePath = response.written
            } else if (action === "add") {
                blur.status = qsTr("Saved. Screenshots of matching windows are blurred there before OCR.")
                blur.draft = null
                recordBackend.blur(["list"])
            } else if (action === "remove") {
                recordBackend.blur(["list"])
            }
        }
        function onBlurFailed(reason) { blur.status = reason }
    }

    contentItem: RowLayout {
        spacing: 16
        ListView {
            id: windows
            Layout.preferredWidth: 300
            Layout.fillHeight: true
            clip: true
            model: blur.candidates
            delegate: Item {
                id: row
                required property var modelData
                required property int index
                width: windows.width
                height: 44
                Rectangle { anchors.fill: parent; color: row.index === blur.chosen ? Tokens.ink : "transparent" }
                Column {
                    anchors.fill: parent
                    anchors.margins: 6
                    Text {
                        width: parent.width
                        text: row.modelData.title
                        elide: Text.ElideRight
                        color: row.index === blur.chosen ? Tokens.ground : Tokens.ink
                        font.family: Tokens.prose
                        font.pixelSize: 13
                    }
                    MonoLabel {
                        small: true
                        text: row.modelData.app
                        color: row.index === blur.chosen ? Tokens.ground : Tokens.muted
                    }
                }
                MouseArea { anchors.fill: parent; onClicked: blur.choose(row.index) }
            }
            MonoLabel {
                anchors.centerIn: parent
                width: parent.width - 20
                visible: blur.candidates.length === 0
                wrapMode: Text.WordWrap
                elide: Text.ElideNone
                text: qsTr("No screenshots yet. Turn on screenshot capture, then come back to mark regions.")
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 8
            RowLayout {
                Layout.fillWidth: true
                MonoLabel { text: qsTr("Window title contains") }
                TextField { id: match; Layout.fillWidth: true }
                Button {
                    text: qsTr("Save region")
                    enabled: !!blur.draft && match.text.trim().length > 0
                    onClicked: recordBackend.blur(["add", match.text.trim(), blur.draft.x.toFixed(4), blur.draft.y.toFixed(4),
                                                   blur.draft.width.toFixed(4), blur.draft.height.toFixed(4)])
                }
            }
            MonoLabel {
                Layout.fillWidth: true
                text: blur.status.length ? blur.status : qsTr("Drag over the screenshot to mark a region")
                color: blur.status.length ? Tokens.ink : Tokens.muted
                elide: Text.ElideRight
            }

            // The screenshot, fitted, with saved regions and the one being drawn on top.
            Item {
                id: stage
                Layout.fillWidth: true
                Layout.fillHeight: true
                Image {
                    id: shot
                    anchors.fill: parent
                    fillMode: Image.PreserveAspectFit
                    source: blur.imagePath ? "file:///" + blur.imagePath.replace(/\\/g, "/") : ""
                    cache: false
                }
                Item {
                    id: frame
                    x: (stage.width - shot.paintedWidth) / 2
                    y: (stage.height - shot.paintedHeight) / 2
                    width: shot.paintedWidth
                    height: shot.paintedHeight

                    Repeater {
                        model: blur.applying
                        delegate: Rectangle {
                            required property var modelData
                            x: modelData.x * frame.width
                            y: modelData.y * frame.height
                            width: modelData.width * frame.width
                            height: modelData.height * frame.height
                            color: Qt.rgba(0, 0, 0, 0.55)
                            border.color: Tokens.ink
                            MonoLabel {
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.margins: 4
                                text: qsTr("Remove")
                                color: Tokens.ink
                                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor
                                            onClicked: recordBackend.blur(["remove", String(parent.parent.modelData.id)]) }
                            }
                        }
                    }
                    Rectangle {
                        visible: !!blur.draft
                        x: blur.draft ? blur.draft.x * frame.width : 0
                        y: blur.draft ? blur.draft.y * frame.height : 0
                        width: blur.draft ? blur.draft.width * frame.width : 0
                        height: blur.draft ? blur.draft.height * frame.height : 0
                        color: Tokens.faint
                        border.color: Tokens.ink
                        border.width: 1
                    }
                    MouseArea {
                        anchors.fill: parent
                        enabled: shot.status === Image.Ready
                        cursorShape: Qt.CrossCursor
                        property point origin
                        function fraction(px, py) {
                            return Qt.point(Math.max(0, Math.min(1, px / width)), Math.max(0, Math.min(1, py / height)))
                        }
                        onPressed: mouse => { origin = fraction(mouse.x, mouse.y); blur.draft = null; blur.status = "" }
                        onPositionChanged: mouse => {
                            const at = fraction(mouse.x, mouse.y)
                            blur.draft = { x: Math.min(origin.x, at.x), y: Math.min(origin.y, at.y),
                                           width: Math.abs(at.x - origin.x), height: Math.abs(at.y - origin.y) }
                        }
                        onReleased: if (blur.draft && (blur.draft.width < 0.01 || blur.draft.height < 0.01)) blur.draft = null
                    }
                }
            }
        }
    }
}
