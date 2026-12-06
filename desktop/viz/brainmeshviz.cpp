#include "brainmeshviz.h"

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
    if (next.lod != built.lod || next.visible != built.visible || next.styleRevision != built.styleRevision) {
        current = next;
        invalidate();
        return;
    }
    if (next.bodyOpacity != current.bodyOpacity || next.spineOpacity != current.spineOpacity
        || next.neuronMode != current.neuronMode || next.brightness != current.brightness
        || next.opacityRevision != current.opacityRevision) {
        current = next;
        refreshState();
    }
}

VizCanvas::MarkState BrainMeshViz::emphasis(const QString &key) const
{
    // The atlas owns the fades (user opacity, zoom, focus, neuron mode) so both renderers agree.
    float scale = current.brightness;
    if (source && key.startsWith(QStringLiteral("mesh:")))
        scale *= float(source->systemFade(key.mid(5)));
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
    // Anatomy is chrome, not data: each system in its scheme colour at its chrome alpha. Nerves
    // are lines, which the atlas draws itself.
    const auto size = float(1.6 * source->pointSize() / 1.3);
    for (const auto &group : anatomySystems()) {
        if (group.lines)
            continue;
        const auto vertices = source->meshVertices(QLatin1String(group.key));
        if (vertices.isEmpty())
            continue;
        const auto colour = source->systemColour(QLatin1String(group.key));
        const auto budget = std::max<qsizetype>(1, group.budget * built.lod / 3);
        const auto stride = std::max<qsizetype>(1, (vertices.size() + budget - 1) / budget);
        // One key per group so fades are a state-buffer write, not a rebuild. The id stays
        // negative-free for emphasis but marks are never hit-tested (no mouse input here).
        const auto id = float(keys.size());
        keys.append(QStringLiteral("mesh:") + QLatin1String(group.key));
        tips.append(QString());
        for (qsizetype i = 0; i < vertices.size(); i += stride) {
            Mark mark;
            mark.shape = Circle;
            mark.x = vertices[i].x();
            mark.y = vertices[i].y();
            mark.z = vertices[i].z();
            mark.width = mark.height = size;
            paint(mark, colour);
            mark.id = id;
            out.append(mark);
        }
    }
    setTransform(source->pointMatrix());
    setStatus(QStringLiteral("ready"));
}
