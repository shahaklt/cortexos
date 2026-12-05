pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import Corpusbrain

// Learn: study sets built from what you promoted. Each card blanks a distinctive word from the
// entry; grading schedules the next review. Review state never edits the entry.
Dialog {
    id: learn
    title: qsTr("Learn")
    anchors.centerIn: parent
    width: Math.min(960, parent.width - 48)
    height: Math.min(640, parent.height - 48)
    modal: true
    standardButtons: Dialog.Close
    background: Rectangle { color: "#000000"; border.width: 1; border.color: "#383838"; radius: 8 }

    property var sets: []
    property string setKey: ""
    property var cards: []
    property int index: 0
    property bool revealed: false
    property bool loading: false
    property string error: ""
    readonly property var card: index < cards.length ? cards[index] : null

    function loadSets() { loading = true; recordBackend.learn({ action: "sets" }) }
    function openSet(key) { setKey = key; index = 0; revealed = false; recordBackend.learn({ action: "cards", set: key }) }
    function grade(value) {
        if (!card)
            return
        recordBackend.learn({ action: "grade", entry_id: card.entry_id, grade: value })
        revealed = false
        index += 1
    }

    onOpened: loadSets()
    Connections {
        target: recordBackend
        enabled: learn.visible
        function onLearnReady(action, response) {
            learn.loading = false
            if (action === "sets") {
                learn.sets = response.sets
                if (!learn.setKey && learn.sets.length)
                    learn.openSet(learn.sets[0].key)
            } else if (action === "cards") {
                // Study what is due now; the rest waits for its day.
                const now = Date.now() / 1000
                learn.cards = response.cards.filter(card => card.due_at <= now)
            } else if (action === "grade" && learn.index >= learn.cards.length) {
                learn.loadSets()
            }
        }
        function onLearnFailed(reason) { learn.error = reason; learn.loading = false }
    }

    contentItem: RowLayout {
        spacing: 24
        ColumnLayout {
            Layout.preferredWidth: 320
            Layout.fillHeight: true
            MonoLabel { text: qsTr("Study sets"); color: Tokens.ink }
            VizFrame {
                Layout.fillWidth: true
                Layout.fillHeight: true
                canvas: setBars
                BarsViz {
                    id: setBars
                    anchors.fill: parent
                    hueRole: "folder"
                    labelWidth: 140
                    busy: learn.loading && learn.sets.length === 0
                    error: learn.error
                    emptyText: qsTr("Promote entries to study them here")
                    rows: learn.sets.map(set => ({
                        key: set.key, label: set.name, value: set.cards, highlight: set.key === learn.setKey,
                        display: set.due > 0 ? qsTr("%1 due").arg(set.due) : qsTr("%1 cards").arg(set.cards),
                    }))
                    onActivated: (key) => learn.openSet(key)
                }
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 14
            MonoLabel {
                text: learn.card ? qsTr("Card %1 of %2").arg(learn.index + 1).arg(learn.cards.length)
                                 : learn.setKey ? qsTr("Nothing due in this set") : ""
            }
            Text {
                Layout.fillWidth: true
                visible: !!learn.card
                text: learn.card ? learn.card.prompt : ""
                color: Tokens.ink
                font.family: Tokens.prose
                font.pixelSize: 20
                wrapMode: Text.WordWrap
            }
            // The answer, inverted, once revealed.
            Rectangle {
                visible: !!learn.card && learn.revealed
                color: Tokens.ink
                implicitWidth: answer.implicitWidth + 16
                implicitHeight: answer.implicitHeight + 8
                Text {
                    id: answer
                    anchors.centerIn: parent
                    text: learn.card ? learn.card.answer : ""
                    color: Tokens.ground
                    font.family: Tokens.prose
                    font.pixelSize: 20
                }
            }
            ScrollView {
                visible: !!learn.card && learn.revealed
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                ScrollBar.horizontal.policy: ScrollBar.AlwaysOff
                contentWidth: availableWidth
                Text {
                    width: parent.width
                    text: learn.card ? learn.card.context : ""
                    color: Tokens.muted
                    font.family: Tokens.prose
                    font.pixelSize: 13
                    wrapMode: Text.WordWrap
                }
            }
            Item { Layout.fillHeight: true; visible: !learn.revealed }
            RowLayout {
                visible: !!learn.card
                Button { text: qsTr("Show answer"); visible: !learn.revealed; onClicked: learn.revealed = true }
                Repeater {
                    model: learn.revealed ? [["again", qsTr("Again")], ["hard", qsTr("Hard")], ["good", qsTr("Good")], ["easy", qsTr("Easy")]] : []
                    delegate: Button {
                        required property var modelData
                        text: modelData[1]
                        onClicked: learn.grade(modelData[0])
                    }
                }
            }
        }
    }
}
