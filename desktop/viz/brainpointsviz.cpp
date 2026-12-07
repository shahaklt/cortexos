#include "brainpointsviz.h"

#include "../atlas/atlasview.h"
#include "vizstate.h"

BrainPointsViz::BrainPointsViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    // The atlas owns pointer input; this layer only draws and answers hit tests.
    setAcceptedMouseButtons(Qt::NoButton);
    setAcceptHoverEvents(false);
    setActiveFocusOnTab(false);
    setAccessibleRole(0); // QAccessible::NoRole: the atlas itself is the tab stop
}

void BrainPointsViz::setAtlas(AtlasView *atlas)
{
    if (atlas == source)
        return;
    if (source) {
        disconnect(source, nullptr, this, nullptr);
        source->setDrawPoints(true);
    }
    source = atlas;
    if (source) {
        source->setDrawPoints(false);
        connect(source, &AtlasView::viewChanged, this, [this] {
            followCamera();
            // Filing, morphs between forms and the guides' fade move points every frame.
            if (source->filingInProgress() || source->morphing())
                invalidate();
        });
        connect(source, &AtlasView::formChanged, this, [this] { invalidate(); });
        connect(source, &AtlasView::arrangementChanged, this, [this] { invalidate(); });
        connect(source, &AtlasView::pointsChanged, this, [this] { invalidate(); });
        connect(source, &AtlasView::neuronsChanged, this, [this] { invalidate(); });
        // Day replay: entries the clock just passed pulse; everything re-lights by time.
        connect(source, &AtlasView::replayChanged, this, [this](qint64 previous) {
            const auto now = source->replayTime();
            QStringList fresh;
            if (now >= 0 && previous >= 0 && now > previous && now - previous < 3 * 3600) {
                for (auto it = timeOf.cbegin(); it != timeOf.cend() && fresh.size() < 64; ++it) {
                    if (it.value() > previous && it.value() <= now && it.value() >= source->replayFrom())
                        fresh.append(it.key());
                }
            }
            refreshState();
            if (!fresh.isEmpty())
                pulse(fresh);
        });
        connect(source, &AtlasView::selectedChanged, this, [this] {
            if (source->selected() > 0)
                VizState::instance()->select(QStringLiteral("entry:%1").arg(source->selected()), false);
        });
    }
    emit atlasChanged();
    followCamera();
    invalidate();
}

void BrainPointsViz::setMatches(const QVariantList &ids)
{
    matchList = ids;
    QStringList fresh;
    QSet<QString> next;
    for (const auto &id : ids) {
        const auto key = QStringLiteral("entry:%1").arg(id.toLongLong());
        next.insert(key);
        if (!matchKeys.contains(key))
            fresh.append(key);
    }
    matchKeys = next;
    emit matchesChanged();
    refreshState();
    // New matches pulse for 900 ms; reduced motion skips the pulse.
    if (!fresh.isEmpty())
        pulse(fresh);
}

void BrainPointsViz::setPointBudget(int value)
{
    budget = std::max(1, value);
    emit atlasChanged();
    invalidate();
}

void BrainPointsViz::followCamera()
{
    if (source)
        setTransform(source->pointMatrix());
}

bool BrainPointsViz::animating() const
{
    return source && source->formAnimating();
}

void BrainPointsViz::hoverAt(qreal x, qreal y)
{
    if (x < 0 || y < 0) {
        QHoverEvent leave(QEvent::HoverLeave, QPointF(-1, -1), QPointF(-1, -1), QPointF(-1, -1));
        hoverLeaveEvent(&leave);
        return;
    }
    QHoverEvent move(QEvent::HoverMove, QPointF(x, y), QPointF(x, y), QPointF(x, y));
    hoverMoveEvent(&move);
}

qint64 BrainPointsViz::entryAt(qreal x, qreal y) const
{
    const auto index = markAt(x, y);
    if (index < 0)
        return 0;
    const auto id = int(renderMarks().at(index).id);
    return id >= 0 && id < keys.size() ? keys.at(id).section(QLatin1Char(':'), 1).toLongLong() : 0;
}

VizCanvas::MarkState BrainPointsViz::emphasis(const QString &key) const
{
    const auto *state = VizState::instance();
    MarkState result;
    // Review pending draws two rings; a selected point draws one (and wins).
    if (reviewKeys.contains(key))
        result.rings = 2;
    if (state->isSelected(key)) {
        result.rings = 1;
        return result;
    }
    if (source && source->replayTime() >= 0) {
        result.alphaScale = source->replayEmphasis(timeOf.value(key, 0));
        return result;
    }
    if (!matchKeys.isEmpty()) {
        // Search: matches stay lit, the rest of the record drops to 12%.
        result.alphaScale = matchKeys.contains(key) ? 1.0f : 0.12f;
        return result;
    }
    if (state->hasSelection()) {
        const auto folder = folderOf.value(key, -1);
        const bool related = state->isSelected(QStringLiteral("folder:%1").arg(folder));
        const bool filtering = state->selectionHasKind(QStringLiteral("entry")) || state->selectionHasKind(QStringLiteral("folder"));
        if (filtering && !related)
            result.alphaScale = 0.12f;
    }
    return result;
}

void BrainPointsViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    folderOf.clear();
    timeOf.clear();
    reviewKeys.clear();
    shown = 0;
    if (!source) {
        setStatus(QStringLiteral("empty"), tr("No atlas"));
        return;
    }
    const auto points = source->gpuPoints();
    const auto *state = VizState::instance();
    const bool neurons = source->inNeuronMode();
    out.reserve(std::min<qsizetype>(points.size(), budget));
    keys.reserve(out.capacity());
    for (const auto &point : points) {
        // Every viz obeys the global period.
        if (!point.visible || shown >= budget || !state->inPeriod(point.time))
            continue;
        ++shown;
        Mark mark;
        mark.shape = Circle;
        mark.x = point.position.x();
        mark.y = point.position.y();
        mark.z = point.position.z();
        // Size and alpha per point: the atlas already derived them from words, links and age.
        const float diameter = neurons ? (point.radius + 3) * 2.4f : point.radius * 2;
        mark.width = mark.height = std::max(1.5f, diameter);
        paint(mark, point.colour);
        mark.id = float(keys.size());
        const auto key = QStringLiteral("entry:%1").arg(point.id);
        keys.append(key);
        tips.append(QString());
        folderOf.insert(key, point.unfiled ? 0 : point.folder);
        timeOf.insert(key, point.time);
        if (point.reviewPending)
            reviewKeys.insert(key);
        out.append(mark);
    }
    // Form guides: axes, outlines, chords and tree branches, as fine dots under the points.
    const auto guides = source->guidePoints();
    for (const auto &guide : guides) {
        Mark mark;
        mark.shape = Circle;
        mark.x = guide.position.x();
        mark.y = guide.position.y();
        mark.z = guide.position.z();
        mark.width = mark.height = 1.6f;
        paint(mark, guide.colour);
        mark.id = float(keys.size());
        keys.append(QStringLiteral("guide:0"));
        tips.append(QString());
        out.append(mark);
    }
    followCamera();
    if (shown == 0)
        setStatus(QStringLiteral("empty"), tr("No entries in this period"));
    else
        setStatus(QStringLiteral("ready"));
}
