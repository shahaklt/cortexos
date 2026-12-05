#include "sphereviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QCryptographicHash>
#include <QFontMetricsF>
#include <QLocale>
#include <QMouseEvent>
#include <QRandomGenerator>
#include <QWheelEvent>

#include <cmath>

namespace {
constexpr int iterations = 360;
constexpr int bezierSteps = 12;
}

SphereViz::SphereViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool additive) {
        if (!additive && nodeIndex.contains(key))
            isolate(key == focusKey ? QString() : key);
    });
}

void SphereViz::setNodes(const QVariantList &nodes)
{
    nodeData = nodes;
    solved = false;
    emit graphChanged();
    invalidate();
}

void SphereViz::setEdges(const QVariantList &edges)
{
    edgeData = edges;
    solved = false;
    emit graphChanged();
    invalidate();
}

void SphereViz::isolate(const QString &key)
{
    focusKey = key;
    neighbourhood.clear();
    // Before the first layout the key cannot be resolved yet; buildMarks isolates again after it.
    if (!solved) {
        emit isolationChanged();
        return;
    }
    if (!key.isEmpty() && !nodeIndex.contains(key))
        focusKey.clear();
    if (nodeIndex.contains(key)) {
        // Two hops out from the chosen node.
        QSet<int> reached{nodeIndex.value(key)};
        QSet<int> frontier = reached;
        for (int hop = 0; hop < 2; ++hop) {
            QSet<int> next;
            for (const int node : std::as_const(frontier))
                for (const int peer : neighbours.at(node))
                    if (!reached.contains(peer))
                        next.insert(peer);
            reached.unite(next);
            frontier = next;
        }
        for (const int node : std::as_const(reached))
            neighbourhood.insert(nodeKeys.at(node));
    }
    emit isolationChanged();
    refreshState();
    placeLabels();
}

void SphereViz::resetView()
{
    pan = {};
    zoom = 1;
    invalidate();
}

void SphereViz::solve()
{
    const auto count = int(nodeData.size());
    nodeKeys.clear();
    nodeIndex.clear();
    labelsText.clear();
    counts.clear();
    radii.clear();
    neighbours = QVector<QVector<int>>(count);
    QCryptographicHash hash(QCryptographicHash::Sha256);
    for (const auto &value : std::as_const(nodeData)) {
        const auto node = value.toMap();
        const auto key = node.value(QStringLiteral("key")).toString();
        nodeIndex.insert(key, int(nodeKeys.size()));
        nodeKeys.append(key);
        labelsText.append(node.value(QStringLiteral("label")).toString());
        const auto amount = std::max<qint64>(1, node.value(QStringLiteral("count")).toLongLong());
        counts.append(amount);
        radii.append(2 + std::log(double(amount)) * 2.2);
        hash.addData(key.toUtf8());
        hash.addData(QByteArray::number(amount));
    }
    struct Spring { int a; int b; double weight; };
    QVector<Spring> springs;
    for (const auto &value : std::as_const(edgeData)) {
        const auto edge = value.toMap();
        const auto a = nodeIndex.value(edge.value(QStringLiteral("from")).toString(), -1);
        const auto b = nodeIndex.value(edge.value(QStringLiteral("to")).toString(), -1);
        if (a < 0 || b < 0 || a == b)
            continue;
        const auto weight = std::max(0.1, edge.value(QStringLiteral("weight")).toDouble());
        springs.append({a, b, weight});
        neighbours[a].append(b);
        neighbours[b].append(a);
        hash.addData(QByteArray::number(a) + '-' + QByteArray::number(b) + ':' + QByteArray::number(weight));
    }
    // Seed from the record's own hash: the same record always yields the same layout.
    const auto digest = hash.result();
    quint64 seed = 0;
    for (int i = 0; i < 8; ++i)
        seed = (seed << 8) | quint8(digest.at(i));
    QRandomGenerator random(seed);
    positions = QVector<QPointF>(count);
    const double spread = 40 * std::sqrt(double(std::max(1, count)));
    for (auto &point : positions)
        point = QPointF((random.generateDouble() - 0.5) * spread, (random.generateDouble() - 0.5) * spread);

    // Fruchterman-Reingold with a cooling step, run to rest before the first paint.
    const double ideal = 36;
    for (int step = 0; step < iterations && count > 1; ++step) {
        const double temperature = spread * 0.1 * (1.0 - double(step) / iterations) + 0.5;
        QVector<QPointF> force(count);
        for (int i = 0; i < count; ++i) {
            for (int j = i + 1; j < count; ++j) {
                auto delta = positions[i] - positions[j];
                const double distance = std::max(0.5, std::hypot(delta.x(), delta.y()));
                const double push = ideal * ideal / distance + (radii[i] + radii[j]) * 2 / distance;
                const auto unit = delta / distance;
                force[i] += unit * push;
                force[j] -= unit * push;
            }
        }
        for (const auto &spring : std::as_const(springs)) {
            auto delta = positions[spring.a] - positions[spring.b];
            const double distance = std::max(0.5, std::hypot(delta.x(), delta.y()));
            const double pull = distance * distance / ideal * std::min(3.0, spring.weight);
            const auto unit = delta / distance;
            force[spring.a] -= unit * pull;
            force[spring.b] += unit * pull;
        }
        for (int i = 0; i < count; ++i) {
            // Gentle gravity keeps disconnected nodes from drifting off.
            force[i] -= positions[i] * 0.02;
            const double length = std::max(1e-9, std::hypot(force[i].x(), force[i].y()));
            positions[i] += force[i] / length * std::min(length, temperature);
        }
    }
    solved = true;
}

void SphereViz::applyView()
{
    // Fit the layout to the item, then apply the user's pan and zoom.
    QRectF bounds;
    for (int i = 0; i < positions.size(); ++i)
        bounds |= QRectF(positions[i] - QPointF(radii[i], radii[i]), QSizeF(radii[i] * 2, radii[i] * 2));
    const qreal fit = bounds.isEmpty() ? 1 : std::min((width() - 48) / bounds.width(), (height() - 48) / bounds.height());
    QTransform next;
    next.translate(width() / 2 + pan.x(), height() / 2 + pan.y());
    next.scale(fit * zoom, fit * zoom);
    next.translate(-bounds.center().x(), -bounds.center().y());
    view = next;
}

QPointF SphereViz::toScreen(const QPointF &layout) const
{
    return view.map(layout);
}

void SphereViz::placeLabels()
{
    QFont font(QStringLiteral("Inter"));
    font.setPixelSize(11);
    const QFontMetricsF metrics(font);
    // Highest count first; a label that would overlap one already placed is dropped.
    QVector<int> order(positions.size());
    std::iota(order.begin(), order.end(), 0);
    std::sort(order.begin(), order.end(), [&](int a, int b) { return counts[a] > counts[b]; });
    QVector<QRectF> taken;
    QVariantList labels;
    for (const int i : order) {
        const auto key = nodeKeys.at(i);
        if (!focusKey.isEmpty() && !neighbourhood.contains(key))
            continue;
        const auto centre = toScreen(positions[i]);
        const auto text = labelsText.at(i).toUpper();
        const QRectF box(centre.x() + radii[i] + 4, centre.y() - 7, metrics.horizontalAdvance(text) * 1.08 + 4, 14);
        if (!QRectF(0, 0, width(), height()).contains(box.center()))
            continue;
        if (std::any_of(taken.cbegin(), taken.cend(), [&](const QRectF &other) { return other.intersects(box); }))
            continue;
        taken.append(box);
        labels.append(QVariantMap{{QStringLiteral("x"), box.x()}, {QStringLiteral("y"), centre.y()},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("colour"), key == focusKey ? QColor(Qt::white) : QColor(255, 255, 255, 140)},
                                  {QStringLiteral("text"), labelsText.at(i)}});
    }
    setLabels(labels);
}

VizCanvas::MarkState SphereViz::emphasis(const QString &key) const
{
    if (!focusKey.isEmpty()) {
        if (key.startsWith(QStringLiteral("edge:"))) {
            const auto ends = key.mid(5).split(QLatin1Char('\x1f'));
            const bool inside = neighbourhood.contains(ends.value(0)) && neighbourhood.contains(ends.value(1));
            return {inside ? 1.0f : 0.08f, 0, -1, 0};
        }
        if (!neighbourhood.contains(key))
            return {0.08f, 0, -1, 0};
        return {1, key == focusKey ? 1.0f : 0.0f, -1, 0};
    }
    if (key.startsWith(QStringLiteral("edge:")))
        return {};
    return VizCanvas::emphasis(key);
}

void SphereViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    if (!solved) {
        solve();
        if (!focusKey.isEmpty())
            isolate(focusKey);
    }
    // Marks are built in pixels so line widths and lengths stay true at any zoom.
    applyView();
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    // Edges first so nodes sit on top. Quadratic beziers bowed to one side by a fixed share.
    for (const auto &value : std::as_const(edgeData)) {
        const auto edge = value.toMap();
        const auto fromKey = edge.value(QStringLiteral("from")).toString();
        const auto toKey = edge.value(QStringLiteral("to")).toString();
        const auto a = nodeIndex.value(fromKey, -1), b = nodeIndex.value(toKey, -1);
        if (a < 0 || b < 0 || a == b)
            continue;
        const auto weight = std::max(0.0, edge.value(QStringLiteral("weight")).toDouble());
        const auto p0 = toScreen(positions[a]), p2 = toScreen(positions[b]);
        const auto middle = (p0 + p2) / 2;
        const QPointF normal(-(p2 - p0).y(), (p2 - p0).x());
        const auto p1 = middle + normal * 0.18;
        const auto id = float(keys.size());
        keys.append(QStringLiteral("edge:") + fromKey + QLatin1Char('\x1f') + toKey);
        tips.append(labelsText[a] + QStringLiteral(" – ") + labelsText[b]);
        QPointF previous = p0;
        for (int step = 1; step <= bezierSteps; ++step) {
            const double t = double(step) / bezierSteps;
            const auto point = (1 - t) * (1 - t) * p0 + 2 * (1 - t) * t * p1 + t * t * p2;
            // Width is in pixels, independent of zoom, so the transform does not thicken lines.
            auto segment = rule(float(previous.x()), float(previous.y()), float(point.x()), float(point.y()),
                                float(std::min(3.0, 0.5 + weight)));
            segment.width += 0.5f;
            segment.id = id;
            out.append(segment);
            previous = point;
        }
    }
    for (int i = 0; i < positions.size(); ++i) {
        Mark node;
        node.shape = Circle;
        const auto at = toScreen(positions[i]);
        node.x = float(at.x());
        node.y = float(at.y());
        node.width = node.height = float(radii[i] * 2);
        node.id = float(keys.size());
        const auto key = nodeKeys.at(i);
        const auto kind = key.section(QLatin1Char(':'), 0, 0);
        paint(node, PaletteStore::instance()->colour(kind, key.section(QLatin1Char(':'), 1)));
        out.append(node);
        keys.append(key);
        tips.append(labelsText.at(i) + QStringLiteral("  ") + locale.toString(counts.at(i)));
    }
    placeLabels();
    if (positions.isEmpty())
        setStatus(QStringLiteral("empty"), tr("No groups to lay out"));
    else
        setStatus(QStringLiteral("ready"));
}

void SphereViz::mousePressEvent(QMouseEvent *event)
{
    VizCanvas::mousePressEvent(event);
    dragFrom = event->position();
    panFrom = pan;
    panning = false;
}

void SphereViz::mouseMoveEvent(QMouseEvent *event)
{
    const auto delta = event->position() - dragFrom;
    if (!panning && delta.manhattanLength() < 4)
        return;
    panning = true;
    pan = panFrom + delta;
    invalidate();
}

void SphereViz::mouseReleaseEvent(QMouseEvent *event)
{
    if (panning) {
        panning = false;
        return;
    }
    if (event->button() == Qt::LeftButton && markAt(event->position().x(), event->position().y()) < 0 && !focusKey.isEmpty())
        isolate({});
    VizCanvas::mouseReleaseEvent(event);
}

void SphereViz::wheelEvent(QWheelEvent *event)
{
    // Zoom about the pointer.
    const auto factor = std::pow(1.0015, event->angleDelta().y());
    const auto next = std::clamp(zoom * factor, 0.25, 8.0);
    const auto anchor = event->position() - QPointF(width() / 2, height() / 2);
    pan = anchor - (anchor - pan) * (next / zoom);
    zoom = next;
    invalidate();
    event->accept();
}
