pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls

Item {
    id: plot
    required property var result

    readonly property var cells: result ? result.cells : []
    required property string chart
    readonly property bool matrix: ["grid", "heat", "dot"].includes(chart)
    readonly property int peak: cells.reduce((max, cell) => Math.max(max, cell.count), 1)
    readonly property var groups: {
        const groups = new Map()
        for (const cell of cells) {
            if (!groups.has(cell.x_key))
                groups.set(cell.x_key, { label: cell.x_label, values: [], total: 0 })
            const group = groups.get(cell.x_key)
            group.values.push(cell)
            group.total += cell.count
        }
        return Array.from(groups.values())
    }
    readonly property int largestStack: groups.reduce((max, row) => Math.max(max, row.total), 1)
    readonly property var axes: {
        const xs = new Map()
        const ys = new Map()
        const values = new Map()
        for (const cell of cells) {
            xs.set(cell.x_key, cell.x_label)
            ys.set(cell.y_key, cell.y_label)
            if (!values.has(cell.y_key))
                values.set(cell.y_key, new Map())
            values.get(cell.y_key).set(cell.x_key, cell)
        }
        const orderedRows = Array.from(ys).sort((a, b) => a[1].localeCompare(b[1]) || a[0].localeCompare(b[0]))
        return { x: Array.from(xs), y: orderedRows, values: values }
    }

    function colour(cell, stack) {
        const definition = result.definition
        const useX = !stack && (definition.x === "folder" || definition.x === "project")
        return recordBackend.tableColour(useX ? definition.x : definition.y,
                                          useX ? cell.x_key : cell.y_key)
    }

    Flickable {
        id: viewport
        anchors.fill: parent
        visible: plot.matrix
        clip: true
        readonly property int labelWidth: 150
        readonly property int headerHeight: 32
        readonly property int columnWidth: 128
        readonly property int rowHeight: 36
        contentWidth: Math.max(width, labelWidth + plot.axes.x.length * columnWidth)
        contentHeight: Math.max(height, headerHeight + plot.axes.y.length * rowHeight)
        boundsBehavior: Flickable.StopAtBounds
        onContentXChanged: drawing.requestPaint()
        onContentYChanged: drawing.requestPaint()
        ScrollBar.horizontal: ScrollBar {}
        ScrollBar.vertical: ScrollBar {}

        Canvas {
            id: drawing
            x: viewport.contentX
            y: viewport.contentY
            width: viewport.width
            height: viewport.height
            onWidthChanged: requestPaint()
            Connections {
                target: recordBackend
                function onDataPaletteChanged() { drawing.requestPaint() }
            }
            onHeightChanged: requestPaint()
            Connections {
                target: plot
                function onChartChanged() { drawing.requestPaint() }
                function onResultChanged() {
                    viewport.contentX = 0
                    viewport.contentY = 0
                    drawing.requestPaint()
                }
            }

            onPaint: {
                const context = getContext("2d")
                context.reset()
                const left = viewport.labelWidth
                const top = viewport.headerHeight
                const cw = viewport.columnWidth
                const rh = viewport.rowHeight
                const sx = viewport.contentX
                const sy = viewport.contentY
                const axes = plot.axes
                const firstColumn = Math.floor(sx / cw)
                const firstRow = Math.floor(sy / rh)
                context.font = "13px sans-serif"
                context.textBaseline = "middle"
                context.textAlign = "left"

                for (let row = firstRow; row < axes.y.length; row++) {
                    const yy = top + row * rh - sy
                    if (yy >= height)
                        break
                    const values = axes.values.get(axes.y[row][0])
                    for (let column = firstColumn; column < axes.x.length; column++) {
                        const xx = left + column * cw - sx
                        if (xx >= width)
                            break
                        const item = values.get(axes.x[column][0])
                        context.fillStyle = "#222936"
                        context.fillRect(xx + 1, yy + 1, cw - 2, rh - 2)
                        if (!item)
                            continue
                        if (plot.chart === "heat") {
                            context.globalAlpha = 0.26 + 0.64 * item.count / plot.peak
                            context.fillStyle = String(plot.colour(item, false))
                            context.fillRect(xx + 1, yy + 1, cw - 2, rh - 2)
                            context.globalAlpha = 1
                        }
                        if (plot.chart === "dot") {
                            context.beginPath()
                            context.arc(xx + 17, yy + rh / 2, 3 + 11 * Math.sqrt(item.count / plot.peak), 0, 2 * Math.PI)
                            context.fillStyle = String(plot.colour(item, false))
                            context.fill()
                        }
                        context.fillStyle = plot.chart === "heat" ? "#ffffff" : "#e8edf5"
                        if (plot.chart === "heat") {
                            const labelWidth = context.measureText(String(item.count)).width + 12
                            context.fillStyle = "#171c26"
                            context.fillRect(xx + 8, yy + 7, labelWidth, rh - 14)
                            context.fillStyle = "#ffffff"
                        }
                        context.fillText(String(item.count), xx + (plot.chart === "dot" ? 35 : 14), yy + rh / 2)
                    }
                }
                context.fillStyle = "#171c26"
                context.fillRect(0, 0, left, height)
                context.fillRect(0, 0, width, top)
                context.fillStyle = "#d7e0ef"
                for (let row = firstRow; row < axes.y.length; row++) {
                    const yy = top + (row + 0.5) * rh - sy
                    if (yy >= height)
                        break
                    if (yy > top)
                        context.fillText(axes.y[row][1], 10, yy, left - 20)
                }
                context.save()
                context.beginPath()
                context.rect(left, 0, Math.max(0, width - left), top)
                context.clip()
                for (let column = firstColumn; column < axes.x.length; column++) {
                    const xx = left + column * cw - sx
                    if (xx >= width)
                        break
                    context.fillText(axes.x[column][1], xx + 12, top / 2, cw - 20)
                }
                context.restore()
            }
        }
    }

    ListView {
        id: rows
        anchors.fill: parent
        visible: !plot.matrix
        clip: true
        spacing: 3
        model: plot.chart === "stacked" ? plot.groups : plot.cells
        ScrollBar.vertical: ScrollBar {}

        delegate: Item {
            id: row
            required property var modelData
            readonly property bool stacked: plot.chart === "stacked"
            width: rows.width - 16
            height: 34
            Label {
                id: name
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(270, parent.width / 2)
                padding: 6
                elide: Text.ElideRight
                textFormat: Text.PlainText
                text: row.stacked ? row.modelData.label
                     : row.modelData.x_label + " · " + row.modelData.y_label
            }
            Row {
                id: bars
                anchors.left: name.right
                anchors.right: value.left
                anchors.verticalCenter: parent.verticalCenter
                height: 15
                visible: plot.chart !== "list"
                Repeater {
                    model: row.stacked ? row.modelData.values : [row.modelData]
                    Rectangle {
                        required property var modelData
                        width: bars.width * modelData.count / (row.stacked ? plot.largestStack : plot.peak)
                        height: bars.height
                        color: plot.colour(modelData, row.stacked)
                        HoverHandler { id: barHover }
                        ToolTip.visible: barHover.hovered
                        ToolTip.text: qsTr("%1: %2").arg(modelData.y_label).arg(modelData.count)
                    }
                }
            }
            Label {
                id: value
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                width: 60
                rightPadding: 6
                horizontalAlignment: Text.AlignRight
                text: row.stacked ? row.modelData.total : row.modelData.count
            }
        }
    }

    Label {
        anchors.centerIn: parent
        visible: plot.cells.length === 0
        text: qsTr("No matching entries")
    }
}
