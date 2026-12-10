import QtQuick
import "Util.js" as U

// Spend by model over the window as a flowing stacked area, a dotted forecast for the rest of
// today, and the daily cap as a band. Dollars are API-equivalent (your usage is on subscriptions).
Item {
    id: root
    property var spend: []
    property var forecast: ({})
    property int days: 14
    implicitHeight: 300

    property var dayKeys: {
        var set = {}
        for (var i = 0; i < spend.length; i++) set[spend[i].day] = true
        var keys = Object.keys(set).sort()
        return keys
    }
    property var models: {
        var tot = {}
        for (var i = 0; i < spend.length; i++) tot[spend[i].model] = (tot[spend[i].model] || 0) + spend[i].cost
        return Object.keys(tot).sort(function (a, b) { return tot[b] - tot[a] })
    }
    onSpendChanged: canvas.requestPaint()
    onForecastChanged: canvas.requestPaint()
    onWidthChanged: canvas.requestPaint()

    function cost(day, model) {
        for (var i = 0; i < spend.length; i++) if (spend[i].day === day && spend[i].model === model) return spend[i].cost
        return 0
    }

    Canvas {
        id: canvas
        anchors.fill: parent
        onPaint: {
            var c = getContext("2d")
            c.reset()
            var keys = root.dayKeys, models = root.models
            var left = 44, right = width - 12, top = 14, bottom = height - 28
            if (keys.length === 0) { c.fillStyle = "#6a6a6a"; c.font = "12px sans-serif"; c.fillText("No agent calls in this window yet.", left, height / 2); return }
            var totals = keys.map(function (k) { var s = 0; models.forEach(function (m) { s += root.cost(k, m) }); return s })
            var cap = root.forecast.budget || 0
            var max = Math.max(0.01, cap * 1.1, Math.max.apply(null, totals))
            var X = function (i) { return left + (right - left) * (keys.length === 1 ? 0.5 : i / (keys.length - 1)) }
            var Y = function (v) { return bottom - (bottom - top) * v / max }
            if (cap > 0) {
                c.fillStyle = "rgba(255,255,255,0.04)"; c.fillRect(left, Y(cap), right - left, bottom - Y(cap))
                c.strokeStyle = "#555"; c.setLineDash([4, 4]); c.beginPath(); c.moveTo(left, Y(cap)); c.lineTo(right, Y(cap)); c.stroke(); c.setLineDash([])
                c.fillStyle = "#8c8c8c"; c.font = "10px sans-serif"; c.textAlign = "left"; c.fillText("daily cap " + U.money(cap), left + 6, Y(cap) - 4)
            }
            // Stacked area, smooth between days.
            var base = keys.map(function () { return 0 })
            models.forEach(function (m) {
                var col = Qt.color(U.modelColor(m)), top2 = keys.map(function (k, i) { return base[i] + root.cost(k, m) })
                c.fillStyle = Qt.rgba(col.r, col.g, col.b, 0.75)
                c.beginPath()
                c.moveTo(X(0), Y(base[0]))
                for (var i = 0; i < keys.length; i++) { var px = X(i); if (i === 0) c.lineTo(px, Y(top2[0])); else { var mx = (X(i - 1) + px) / 2; c.bezierCurveTo(mx, Y(top2[i - 1]), mx, Y(top2[i]), px, Y(top2[i])) } }
                for (var j = keys.length - 1; j >= 0; j--) { var qx = X(j); if (j === keys.length - 1) c.lineTo(qx, Y(base[j])); else { var nx = (X(j + 1) + qx) / 2; c.bezierCurveTo(nx, Y(base[j + 1]), nx, Y(base[j]), qx, Y(base[j])) } }
                c.closePath(); c.fill()
                base = top2
            })
            // Forecast: today's pace projected to the end of the day.
            if (root.forecast.per_hour > 0) {
                var last = keys.length - 1, hoursLeft = 24 - new Date().getHours()
                var proj = totals[last] + root.forecast.per_hour * hoursLeft
                c.strokeStyle = "#fff"; c.setLineDash([3, 5]); c.beginPath(); c.moveTo(X(last), Y(totals[last])); c.lineTo(Math.min(right, X(last) + 40), Y(Math.min(proj, max))); c.stroke(); c.setLineDash([])
                c.fillStyle = "#cfcfcf"; c.font = "10px sans-serif"; c.textAlign = "left"; c.fillText("pace → " + U.money(proj) + " today", Math.min(right - 90, X(last) + 6), Y(Math.min(proj, max)) - 6)
            }
            c.fillStyle = "#6a6a6a"; c.font = "10px sans-serif"; c.textAlign = "center"
            for (var d = 0; d < keys.length; d += Math.max(1, Math.ceil(keys.length / 7))) c.fillText(keys[d].substring(5), X(d), height - 8)
            c.textAlign = "right"; c.fillText(U.money(max), left - 6, top + 8); c.fillText("$0", left - 6, bottom)
        }
    }
    Row {
        anchors { right: parent.right; top: parent.top; rightMargin: 12 }
        spacing: 12
        Repeater {
            model: root.models.slice(0, 6)
            delegate: Row {
                required property string modelData
                spacing: 4
                Rectangle { width: 8; height: 8; radius: 4; y: 3; color: U.modelColor(modelData) }
                Text { text: modelData; color: "#8c8c8c"; font.pixelSize: 10 }
            }
        }
    }
}
