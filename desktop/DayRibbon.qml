import QtQuick
import QtQuick.Controls
import QtQuick.Controls.Material
import QtQuick.Layouts

ApplicationWindow {
    id: window
    width: 1440
    height: 900
    minimumWidth: 1024
    minimumHeight: 700
    visible: true
    title: qsTr("corpusbrain")
    color: "#141822"
    Material.theme: Material.Dark
    Material.accent: "#a5e6d2"

    property int dayOffset: 0
    property var hours: []
    property var currentMoment: null
    property real selected: -1
    property bool loadingMoment: false
    property bool pinPending: false
    property string error: ""
    property real densityMax: hours.reduce((peak, hour) =>
        Math.max(peak, hour.authored + hour.activity + hour.ambient), 1)

    function moveDay(delta) {
        dayOffset += delta
        hours = []
        currentMoment = null
        selected = -1
        loadingMoment = false
        error = ""
        recordBackend.day(dayOffset)
    }

    function selectMoment(timestamp) {
        if (selected === timestamp)
            return
        selected = timestamp
        loadingMoment = true
        currentMoment = null
        recordBackend.moment(timestamp)
    }

    function selectSlot(index) {
        if (!hours.length)
            return
        const slot = Math.max(0, Math.min(hours.length * 12 - 1, index))
        selectMoment(hours[Math.floor(slot / 12)].start + 300 * (slot % 12))
    }

    function stepMoment(delta) {
        selectSlot(selected < 0 ? 0 : Math.floor((selected - hours[0].start) / 300) + delta)
    }

    Component.onCompleted: recordBackend.day(0)

    Timer {
        interval: 15000
        repeat: true
        running: window.visible && window.dayOffset === 0
        onTriggered: recordBackend.day(0)
    }

    Connections {
        target: recordBackend
        function onRibbonReady(data) { window.hours = data }
        function onMomentReady(timestamp, data) {
            if (timestamp === window.selected) {
                window.currentMoment = data
                window.loadingMoment = false
            }
        }
        function onMomentPinned(timestamp, success) {
            window.pinPending = false
            if (timestamp !== window.selected)
                return
            if (success)
                recordBackend.moment(timestamp)
            else
                window.error = qsTr("Could not pin the moment.")
        }
        function onQueryFailed(message) {
            window.error = message
            window.loadingMoment = false
        }
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: 32
        spacing: 22

        RowLayout {
            Layout.fillWidth: true
            Label {
                text: qsTr("corpusbrain")
                font.pixelSize: 22
                font.weight: Font.DemiBold
            }
            Item { Layout.fillWidth: true }
            Button { text: qsTr("Previous day"); onClicked: window.moveDay(-1) }
            Label {
                text: {
                    const day = new Date()
                    day.setDate(day.getDate() + window.dayOffset)
                    return Qt.formatDate(day, Qt.locale().dateFormat(Locale.LongFormat))
                }
                font.pixelSize: 15
            }
            Button {
                text: qsTr("Next day")
                enabled: window.dayOffset < 0
                onClicked: window.moveDay(1)
            }
        }

        Label {
            visible: window.error.length > 0
            text: window.error
            color: "#ffc0ac"
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }

        Item { Layout.fillHeight: true }

        Pane {
            Layout.fillWidth: true
            visible: window.selected >= 0
            padding: 20
            ColumnLayout {
                width: parent.width
                spacing: 8
                Label {
                    text: Qt.formatTime(new Date(window.selected * 1000), Qt.locale().timeFormat(Locale.ShortFormat))
                    font.pixelSize: 18
                    font.weight: Font.DemiBold
                }
                Label {
                    text: window.currentMoment
                        ? window.currentMoment.dominant_title || window.currentMoment.dominant_app
                        : window.loadingMoment ? qsTr("Loading moment…") : qsTr("No ambient moment recorded")
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
                }
                Label {
                    visible: Boolean(window.currentMoment)
                    text: window.currentMoment ? qsTr("%1 idle seconds · %2 screenshots")
                        .arg(window.currentMoment.idle_seconds).arg(window.currentMoment.screenshot_ids.length) : ""
                }
                Button {
                    objectName: "pinMoment"
                    visible: Boolean(window.currentMoment)
                    enabled: !window.pinPending && window.currentMoment && !window.currentMoment.promoted_entry_id
                    text: window.currentMoment && window.currentMoment.promoted_entry_id
                        ? qsTr("Pinned") : qsTr("Pin moment")
                    onClicked: {
                        window.pinPending = true
                        recordBackend.pinMoment(window.selected)
                    }
                }
            }
        }

        Item {
            id: ribbon
            objectName: "dayRibbon"
            Layout.fillWidth: true
            Layout.preferredHeight: 110
            activeFocusOnTab: true
            Accessible.name: qsTr("Day ribbon")
            Keys.onLeftPressed: window.stepMoment(-1)
            Keys.onRightPressed: window.stepMoment(1)
            Keys.onPressed: event => {
                if (event.key === Qt.Key_Home || event.key === Qt.Key_End) {
                    window.selectSlot(event.key === Qt.Key_Home ? 0 : window.hours.length * 12 - 1)
                    event.accepted = true
                }
            }

            Row {
                anchors.fill: parent

                Repeater {
                    model: window.hours
                    Item {
                        required property int index
                        required property var modelData
                        width: ribbon.width / Math.max(window.hours.length, 1)
                        height: ribbon.height

                        Rectangle {
                            anchors.bottom: hourLabel.top
                            anchors.bottomMargin: 8
                            anchors.horizontalCenter: parent.horizontalCenter
                            width: 3
                            height: Math.max(4, Math.round(76 * Math.sqrt(
                                (modelData.authored + modelData.activity + modelData.ambient) / window.densityMax)))
                            color: modelData.ambient ? "#a5e6d2" : "#7585a0"

                            Rectangle {
                                visible: modelData.failures > 0
                                anchors.top: parent.bottom
                                anchors.horizontalCenter: parent.horizontalCenter
                                width: 1
                                height: 5
                                color: "#ff967f"
                            }

                            Rectangle {
                                visible: modelData.screenshots > 0
                                anchors.left: parent.right
                                height: parent.height
                                width: 1
                                color: "#b2bbcd"
                                opacity: 0.55
                            }
                        }

                        Label {
                            id: hourLabel
                            anchors.bottom: parent.bottom
                            anchors.horizontalCenter: parent.horizontalCenter
                            visible: index % 3 === 0
                            text: Qt.formatTime(new Date(modelData.start * 1000), Qt.locale().timeFormat(Locale.ShortFormat))
                            color: "#b2bbcd"
                            font.pixelSize: 12
                        }

                        Accessible.role: Accessible.Button
                        Accessible.name: qsTr("%1, %2 authored, %3 activity, %4 ambient")
                            .arg(Qt.formatTime(new Date(modelData.start * 1000), Qt.locale().timeFormat(Locale.ShortFormat)))
                            .arg(modelData.authored).arg(modelData.activity).arg(modelData.ambient)
                        Accessible.onPressAction: window.selectMoment(modelData.start)
                    }
                }
            }

            Rectangle {
                visible: window.selected >= 0 && window.hours.length > 0
                x: visible ? ribbon.width * (0.5 + (window.selected - window.hours[0].start) / 300)
                    / (window.hours.length * 12) - width / 2 : 0
                width: 2
                height: ribbon.height - 22
                color: "#a5e6d2"
                opacity: 0.65
            }

            MouseArea {
                anchors.fill: parent
                function scrub(x) {
                    if (!window.hours.length)
                        return
                    window.selectSlot(Math.floor(x * window.hours.length * 12 / width))
                }
                onPressed: mouse => {
                    ribbon.forceActiveFocus()
                    scrub(mouse.x)
                }
                onPositionChanged: mouse => {
                    if (pressed)
                        scrub(mouse.x)
                }
            }
        }
    }
}
