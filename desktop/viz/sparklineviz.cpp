#include "sparklineviz.h"

#include <QLocale>

void SparklineViz::setValues(const QVariantList &values)
{
    data = values;
    emit valuesChanged();
    invalidate();
}

void SparklineViz::setTipLabels(const QStringList &value)
{
    labels = value;
    emit valuesChanged();
    invalidate();
}

void SparklineViz::setSeriesKey(const QString &value)
{
    key = value;
    emit valuesChanged();
    invalidate();
}

void SparklineViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const qreal inset = 3;  // room for the end cap
    const QRectF area(inset, inset, std::max<qreal>(1, width() - 2 * inset), std::max<qreal>(1, height() - 2 * inset));
    if (data.size() < 2) {
        out.append(rule(float(area.left()), float(area.bottom()), float(area.right()), float(area.bottom())));
        setStatus(QStringLiteral("empty"), QString());
        return;
    }
    double peak = 0;
    for (const auto &value : data)
        peak = std::max(peak, value.toDouble());
    peak = std::max(peak, 1e-9);
    const auto colour = roleColour(key);
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    auto pointAt = [&](int index) {
        return QPointF(area.left() + index * area.width() / (data.size() - 1),
                       area.bottom() - data.at(index).toDouble() / peak * area.height());
    };
    for (int index = 1; index < data.size(); ++index) {
        const auto from = pointAt(index - 1), to = pointAt(index);
        auto segment = rule(float(from.x()), float(from.y()), float(to.x()), float(to.y()), 1);
        segment.width += 0.5f;
        paint(segment, colour);
        out.append(segment);
    }
    // Invisible per-value hit marks so hover reads each day.
    for (int index = 0; index < data.size(); ++index) {
        Mark hit;
        const auto at = pointAt(index);
        hit.x = float(at.x());
        hit.y = float(area.center().y());
        hit.width = float(std::max<qreal>(1, area.width() / data.size()));
        hit.height = float(area.height());
        hit.a = 0;
        hit.id = float(keys.size());
        keys.append(key.isEmpty() ? QStringLiteral("point:%1").arg(index) : key);
        tips.append((labels.value(index).isEmpty() ? QString() : labels.value(index) + QStringLiteral("  "))
                    + locale.toString(data.at(index).toDouble(), 'f', 0));
        out.append(hit);
    }
    Mark cap;
    cap.shape = Circle;
    const auto end = pointAt(int(data.size()) - 1);
    cap.x = float(end.x());
    cap.y = float(end.y());
    cap.width = cap.height = 4;  // 2 px radius
    paint(cap, colour);
    out.append(cap);
    setStatus(QStringLiteral("ready"));
}
