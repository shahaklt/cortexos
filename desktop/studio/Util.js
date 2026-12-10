.pragma library

// Shared by the Studio pages: colors, formatting, small geometry.
function hash(text) {
    var h = 0
    for (var i = 0; i < text.length; i++) h = (h * 31 + text.charCodeAt(i)) | 0
    return Math.abs(h)
}
// A distinct colour per model, handed out in the order models are first seen, so two models never
// look alike on one chart and a model keeps its colour on every page. (Red is reserved for failure.)
var palette = ["#7fd6e8", "#ffb86b", "#b79cff", "#8be0b0", "#ff9fd0", "#e5e07a", "#8fa8ff", "#d4d4d4"]
var seen = ({})
var seenCount = 0
function modelColor(model) {
    var key = String(model)
    if (seen[key] === undefined) seen[key] = seenCount++
    return palette[seen[key] % palette.length]
}
function money(v) { return "$" + Number(v || 0).toFixed(2) }
function compact(n) {
    n = Number(n || 0)
    return n >= 1e6 ? (n / 1e6).toFixed(1) + "M" : n >= 1e3 ? (n / 1e3).toFixed(1) + "k" : String(Math.round(n))
}
function ago(now, t) {
    var s = Math.max(0, now - t)
    return s < 90 ? s + "s ago" : s < 5400 ? Math.round(s / 60) + " min ago" : s < 129600 ? Math.round(s / 3600) + " h ago" : Math.round(s / 86400) + " d ago"
}
function clamp(v, a, b) { return Math.max(a, Math.min(b, v)) }

// Region anchors on the brain map, in 0..1 of its box (planning front, coding top, ...).
var regions = {
    planning: {x: 0.20, y: 0.40, label: "planning"},
    coding:   {x: 0.42, y: 0.28, label: "coding"},
    research: {x: 0.66, y: 0.30, label: "research"},
    review:   {x: 0.82, y: 0.48, label: "review"},
    testing:  {x: 0.58, y: 0.72, label: "testing"},
    memory:   {x: 0.36, y: 0.64, label: "memory"}
}
var regionColors = {
    planning: "#9db8ff", coding: "#8be0b0", research: "#ffd07a", review: "#ff9fb2", testing: "#c7a6ff", memory: "#7fd6e8"
}
