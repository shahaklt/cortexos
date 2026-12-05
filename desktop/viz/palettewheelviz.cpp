#include "palettewheelviz.h"

#include "palettestore.h"

#include <QtMath>

PaletteWheelViz::PaletteWheelViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool) {
        const auto role = key.section(QLatin1Char(':'), 1);
        setSelectedRole(role == chosen ? QString() : role);
    });
}

void PaletteWheelViz::setPalette(const QString &palette)
{
    if (palette == named)
        return;
    named = palette;
    emit paletteChanged();
    invalidate();
}

void PaletteWheelViz::setSelectedRole(const QString &role)
{
    if (role == chosen)
        return;
    chosen = role;
    emit selectedRoleChanged();
    invalidate();
}

void PaletteWheelViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    auto *store = PaletteStore::instance();
    const auto shown = named.isEmpty() ? store->effective() : named;
    const auto roles = store->roles();
    const QPointF centre(width() / 2, height() / 2);
    // Leave room outside the rim for the longest radial label plus the 6 px growth.
    const qreal outer = std::max<qreal>(24, std::min(width(), height()) / 2 - 80);
    const qreal thickness = std::clamp<qreal>(outer * 0.2, 8, 28);
    // The hub name is 18 px when it fits inside the ring, smaller only when the wheel is tight.
    const qreal inner = outer - thickness - 8;
    const qreal hubSize = std::clamp<qreal>(inner * 2 / std::max<qsizetype>(4, shown.size()) / 0.78, 10, 18);
    const qreal sweep = 2 * M_PI / roles.size();
    const qreal gapAngle = 1.5 / outer;  // a 1.5 px seam between segments
    QVariantList labels;
    for (int index = 0; index < roles.size(); ++index) {
        const auto &role = roles.at(index);
        const bool selected = role == chosen;
        // Start at twelve o'clock and run clockwise.
        const qreal angle = -M_PI / 2 + index * sweep;
        const qreal radius = outer + (selected ? 6 : 0);
        Mark segment;
        segment.shape = Sector;
        segment.x = float(centre.x());
        segment.y = float(centre.y());
        segment.w = float(sweep - gapAngle);
        segment.width = segment.height = float(radius * 2);
        segment.stroke = float(thickness + (selected ? 6 : 0));
        segment.rotation = float(angle);
        segment.id = float(keys.size());
        paint(segment, store->stop(shown, index));
        out.append(segment);
        keys.append(QStringLiteral("role:") + role);
        tips.append(role + QStringLiteral("  ") + store->stop(shown, index).name());

        const qreal labelRadius = radius + 10;
        const QPointF anchor = centre + QPointF(std::cos(angle), std::sin(angle)) * labelRadius;
        // Keep text upright: labels on the left half read inwards, from their right edge.
        const bool left = std::cos(angle) < -1e-3;
        const qreal degrees = qRadiansToDegrees(angle) + (left ? 180 : 0);
        labels.append(QVariantMap{{QStringLiteral("x"), anchor.x()}, {QStringLiteral("y"), anchor.y()},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("align"), left ? QStringLiteral("right") : QStringLiteral("left")},
                                  {QStringLiteral("rotation"), degrees},
                                  {QStringLiteral("small"), true},
                                  {QStringLiteral("strong"), selected},
                                  {QStringLiteral("colour"), selected ? QColor(Qt::white) : QColor(255, 255, 255, 140)},
                                  {QStringLiteral("text"), role}});
    }
    labels.append(QVariantMap{{QStringLiteral("x"), centre.x()}, {QStringLiteral("y"), centre.y()},
                              {QStringLiteral("align"), QStringLiteral("center")},
                              {QStringLiteral("valign"), QStringLiteral("center")},
                              {QStringLiteral("size"), hubSize}, {QStringLiteral("strong"), true},
                              {QStringLiteral("colour"), QColor(Qt::white)},
                              {QStringLiteral("text"), shown}});
    setLabels(labels);
    setStatus(QStringLiteral("ready"));
}
