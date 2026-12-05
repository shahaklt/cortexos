#include "navigatorviz.h"

#include "palettestore.h"

#include <QLocale>
#include <QMouseEvent>

#include <cmath>

NavigatorViz::NavigatorViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool) {
        if (!key.startsWith(QStringLiteral("folder:")))
            return;
        const auto id = key.mid(7).toLongLong();
        QString name;
        for (const auto &value : std::as_const(data)) {
            if (value.toMap().value(QStringLiteral("id")).toLongLong() == id)
                name = value.toMap().value(QStringLiteral("name")).toString();
        }
        emit groupJump(id, name, centres.value(id));
    });
}

void NavigatorViz::setClusters(const QVariantList &clusters)
{
    data = clusters;
    emit clustersChanged();
    invalidate();
}

void NavigatorViz::setViewport(const QRectF &rect)
{
    if (rect == view)
        return;
    view = rect;
    emit viewportChanged();
    invalidate();
}

QRectF NavigatorViz::viewportPixels() const
{
    return QRectF(view.x() * width(), view.y() * height(), view.width() * width(), view.height() * height());
}

QPointF NavigatorViz::clusterCentre(qint64 id) const
{
    return centres.value(id, QPointF(0.5, 0.5));
}

void NavigatorViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    // Largest clusters sit nearest the centre; ties break by id so order is stable.
    QVector<QVariantMap> ordered;
    for (const auto &value : data)
        ordered.append(value.toMap());
    std::sort(ordered.begin(), ordered.end(), [](const QVariantMap &a, const QVariantMap &b) {
        const auto ca = a.value(QStringLiteral("count")).toLongLong(), cb = b.value(QStringLiteral("count")).toLongLong();
        return ca != cb ? ca > cb : a.value(QStringLiteral("id")).toLongLong() < b.value(QStringLiteral("id")).toLongLong();
    });
    qint64 peak = 1;
    for (const auto &cluster : ordered)
        peak = std::max(peak, cluster.value(QStringLiteral("count")).toLongLong());
    centres.clear();
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    const qreal extent = std::min(width(), height());
    const qreal maxRadius = std::max<qreal>(4, extent / std::max<qreal>(6, std::sqrt(double(ordered.size())) * 5.0));
    const qreal golden = M_PI * (3 - std::sqrt(5.0));
    for (int index = 0; index < ordered.size(); ++index) {
        const auto &cluster = ordered.at(index);
        const auto id = cluster.value(QStringLiteral("id")).toLongLong();
        const auto count = cluster.value(QStringLiteral("count")).toLongLong();
        const qreal spread = std::sqrt((index + 0.5) / std::max<qsizetype>(1, ordered.size()));
        const QPointF normal(0.5 + 0.42 * spread * std::cos(index * golden), 0.5 + 0.42 * spread * std::sin(index * golden));
        centres.insert(id, normal);
        Mark disc;
        disc.shape = Circle;
        disc.x = float(normal.x() * width());
        disc.y = float(normal.y() * height());
        disc.width = disc.height = float(std::max<qreal>(4, 2 * maxRadius * std::sqrt(double(count) / double(peak))));
        disc.id = float(keys.size());
        paint(disc, PaletteStore::instance()->colour(QStringLiteral("folder"), QString::number(id)), 0.85);
        out.append(disc);
        keys.append(QStringLiteral("folder:%1").arg(id));
        tips.append(cluster.value(QStringLiteral("name")).toString() + QStringLiteral("  ") + locale.toString(count));
    }
    // Viewport: a 1 px white outline, chrome rather than data.
    const auto rect = viewportPixels();
    Mark frame;
    frame.x = float(rect.center().x());
    frame.y = float(rect.center().y());
    frame.width = float(rect.width());
    frame.height = float(rect.height());
    frame.stroke = 1;
    frame.a = 1;
    out.append(frame);
    if (ordered.isEmpty())
        setStatus(QStringLiteral("empty"), tr("No folders yet"));
    else
        setStatus(QStringLiteral("ready"));
}

void NavigatorViz::mousePressEvent(QMouseEvent *event)
{
    VizCanvas::mousePressEvent(event);
    const auto rect = viewportPixels();
    // Grab the viewport only by its edge, so clicks inside still reach clusters.
    const bool onEdge = rect.adjusted(-4, -4, 4, 4).contains(event->position())
                        && !rect.adjusted(5, 5, -5, -5).contains(event->position());
    movingViewport = onEdge;
    grabOffset = event->position() - rect.topLeft();
}

void NavigatorViz::mouseMoveEvent(QMouseEvent *event)
{
    if (!movingViewport)
        return;
    const auto topLeft = event->position() - grabOffset;
    QRectF next(topLeft.x() / std::max<qreal>(1, width()), topLeft.y() / std::max<qreal>(1, height()), view.width(), view.height());
    next.moveLeft(std::clamp(next.left(), 0.0, 1.0 - next.width()));
    next.moveTop(std::clamp(next.top(), 0.0, 1.0 - next.height()));
    setViewport(next);
    emit viewportMoved(next);
}

void NavigatorViz::mouseReleaseEvent(QMouseEvent *event)
{
    if (movingViewport) {
        movingViewport = false;
        return;
    }
    VizCanvas::mouseReleaseEvent(event);
}
