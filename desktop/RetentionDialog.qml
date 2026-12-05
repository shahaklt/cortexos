import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: retention
    title: qsTr("Capture retention")
    anchors.centerIn: parent
    width: Math.min(480, parent.width - 48)
    modal: true
    standardButtons: Dialog.Close
    closePolicy: busy ? Popup.NoAutoClose : Popup.CloseOnEscape
    background: Rectangle {
        color: "#000000"
        border.width: 1
        border.color: "#383838"
        radius: 8
    }

    property bool busy: false
    property bool loaded: false
    property var preview: null
    property var lastRun: null
    property string status: ""

    function send(action) {
        busy = true
        status = ""
        const request = { action: action, activity_days: activity.value, ambient_days: ambient.value }
        if (action === "apply") {
            request.preview = preview
            request.user_authorized = true
        } else {
            preview = null
        }
        recordBackend.retention(request)
    }

    onOpened: {
        loaded = false
        send("read")
    }

    Connections {
        target: recordBackend
        function onRetentionReady(action, result) {
            retention.busy = false
            if (action === "preview") {
                retention.preview = result
            } else {
                activity.value = result.activity_days
                ambient.value = result.ambient_days
                if (action === "read")
                    retention.lastRun = result.last_run
                retention.loaded = true
                retention.preview = null
                if (action === "apply")
                    retention.status = qsTr("Saved. The next maintenance run will use these settings.")
            }
        }
        function onRetentionFailed(reason) {
            retention.busy = false
            retention.preview = null
            retention.status = reason
        }
    }

    contentItem: ColumnLayout {
        spacing: 12
        GridLayout {
            Layout.fillWidth: true
            columns: 2
            rowSpacing: 8
            columnSpacing: 12
            Label {
                Layout.fillWidth: true
                text: qsTr("Activity days")
            }
            SpinBox {
                id: activity
                from: 1
                to: 730
                value: 730
                editable: true
                enabled: retention.loaded && !retention.busy
                Accessible.name: qsTr("Activity days")
                onValueModified: retention.preview = null
            }
            Label {
                Layout.fillWidth: true
                text: qsTr("Ambient days")
            }
            SpinBox {
                id: ambient
                from: 1
                to: 90
                value: 90
                editable: true
                enabled: retention.loaded && !retention.busy
                Accessible.name: qsTr("Ambient days")
                onValueModified: retention.preview = null
            }
        }

        Label {
            Layout.fillWidth: true
            visible: retention.loaded
            wrapMode: Text.Wrap
            text: {
                if (!retention.lastRun)
                    return qsTr("No scheduled expiry has run yet.")
                const counts = retention.lastRun.expired
                const date = new Date(retention.lastRun.completed_at * 1000)
                return qsTr("Last expiry: %1\n%2 activity entries · %3 moments · %4 screenshots")
                    .arg(Qt.formatDateTime(date, Qt.locale().dateTimeFormat(Locale.ShortFormat)))
                    .arg(counts.activity).arg(counts.moments).arg(counts.screenshots)
            }
        }
        Label {
            Layout.fillWidth: true
            visible: retention.preview !== null
            wrapMode: Text.Wrap
            text: {
                const counts = retention.preview?.would_expire
                return counts ? qsTr("Would expire now\n%1 activity entries · %2 moments · %3 screenshots")
                    .arg(counts.activity).arg(counts.moments).arg(counts.screenshots) : ""
            }
        }
        Label {
            Layout.fillWidth: true
            visible: retention.status.length > 0
            wrapMode: Text.Wrap
            textFormat: Text.PlainText
            text: retention.status
        }
        RowLayout {
            Button {
                text: qsTr("Preview expiry")
                enabled: retention.loaded && !retention.busy
                onClicked: retention.send("preview")
            }
            Button {
                text: qsTr("Save policy")
                enabled: retention.preview !== null && !retention.busy
                    && activity.value === retention.preview.activity_days
                    && ambient.value === retention.preview.ambient_days
                onClicked: retention.send("apply")
            }
            BusyIndicator { visible: retention.busy; running: visible }
        }
    }
}
