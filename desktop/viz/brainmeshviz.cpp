#include "brainmeshviz.h"

namespace {
struct Group {
    const char *name;
    QColor colour;     // alpha at full strength; fades scale it
    int budget;
};
// Anatomy is chrome, not data: white at the chrome alphas (10%, 22%, 55%), matching AtlasView.
const Group groups[] = {
    {"bone", QColor(255, 255, 255, 26), 24000},
    {"cord", QColor(255, 255, 255, 140), 5000},
    {"brainstem", QColor(255, 255, 255, 140), 4000},
    {"cerebellum", QColor(255, 255, 255, 56), 7000},
    {"cortex", QColor(255, 255, 255, 56), 24000},
};
}

BrainMeshViz::BrainMeshViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    // Pure backdrop: never hovered, clicked or focused.
    setAcceptedMouseButtons(Qt::NoButton);
    setAcceptHoverEvents(false);
    setActiveFocusOnTab(false);
    setAccessibleRole(0); // QAccessible::NoRole: the atlas itself is the tab stop
}

void BrainMeshViz::setAtlas(AtlasView *atlas)
{
    if (atlas == source)
        return;
    if (source) {
        disconnect(source, nullptr, this, nullptr);
        source->setDrawMesh(true);
    }
    source = atlas;
    if (source) {
        source->setDrawMesh(false);
        connect(source, &AtlasView::viewChanged, this, &BrainMeshViz::follow);
        connect(source, &AtlasView::atlasLoaded, this, [this] { invalidate(); });
    }
    emit atlasChanged();
    invalidate();
}

void BrainMeshViz::follow()
{
    if (!source)
        return;
    setTransform(source->pointMatrix());
    const auto next = source->meshState();
    if (next.lod != built.lod || next.visible != built.visible) {
        current = next;
        invalidate();
        return;
    }
    if (next.bodyOpacity != current.bodyOpacity || next.spineOpacity != current.spineOpacity
        || next.neuronMode != current.neuronMode || next.brightness != current.brightness) {
        current = next;
        refreshState();
    }
}

VizCanvas::MarkState BrainMeshViz::emphasis(const QString &key) const
{
    float scale = current.brightness;
    if (key == QStringLiteral("mesh:bone"))
        scale *= current.bodyOpacity;
    else if (key == QStringLiteral("mesh:cord"))
        scale *= current.spineOpacity;
    else if (key == QStringLiteral("mesh:cortex") && current.neuronMode)
        scale *= 26.0f / 56.0f;
    return {scale, 0, -1, 0};
}

void BrainMeshViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    if (!source) {
        setStatus(QStringLiteral("empty"), QString());
        return;
    }
    current = built = source->meshState();
    if (!built.visible) {
        setStatus(QStringLiteral("empty"), QString());
        return;
    }
    out.reserve(64000);
    for (const auto &group : groups) {
        const auto vertices = source->meshVertices(QLatin1String(group.name));
        if (vertices.isEmpty())
            continue;
        const auto budget = std::max<qsizetype>(1, group.budget * built.lod / 3);
        const auto stride = std::max<qsizetype>(1, (vertices.size() + budget - 1) / budget);
        // One key per group so fades are a state-buffer write, not a rebuild. The id stays
        // negative-free for emphasis but marks are never hit-tested (no mouse input here).
        const auto id = float(keys.size());
        keys.append(QStringLiteral("mesh:") + QLatin1String(group.name));
        tips.append(QString());
        for (qsizetype i = 0; i < vertices.size(); i += stride) {
            Mark mark;
            mark.shape = Circle;
            mark.x = vertices[i].x();
            mark.y = vertices[i].y();
            mark.z = vertices[i].z();
            mark.width = mark.height = 1.6f;
            paint(mark, group.colour);
            mark.id = id;
            out.append(mark);
        }
    }
    setTransform(source->pointMatrix());
    setStatus(QStringLiteral("ready"));
}
