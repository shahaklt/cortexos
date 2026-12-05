#include "wavesviz.h"

#include "vizstate.h"

#include <QDate>
#include <QHoverEvent>
#include <QLocale>

#include <cmath>

namespace {
constexpr qreal axisBand = 26;   // bottom band for day ticks
constexpr qreal leftBand = 112;  // tag names
}

WavesViz::WavesViz(QQuickItem *parent)
    : VizCanvas(parent)
{
}

void WavesViz::setReport(const QVariantMap &report)
{
    data = report;
    emit reportChanged();
    invalidate();
}

void WavesViz::setLogScale(bool value)
{
    if (value == logarithmic)
        return;
    logarithmic = value;
    emit shapeChanged();
    invalidate();
}

void WavesViz::setSmoothing(int value)
{
    value = std::clamp(value, 0, 100);
    if (value == smooth)
        return;
    smooth = value;
    emit shapeChanged();
    invalidate();
}

void WavesViz::prepare()
{
    series.clear();
    const auto start = data.value(QStringLiteral("start_day")).toLongLong();
    const auto end = data.value(QStringLiteral("end_day")).toLongLong();
    // Every viz obeys the global period: clip the report to it.
    const auto *state = VizState::instance();
    const qint64 periodFirst = state->periodStart() / 86400;
    const qint64 periodLast = (state->periodEnd() - 1) / 86400;
    firstDay = std::max(start, periodFirst);
    const qint64 lastDay = std::min(end, periodLast);
    dayCount = data.isEmpty() || lastDay < firstDay ? 0 : int(lastDay - firstDay + 1);
    if (dayCount <= 0)
        return;
    const int radius = int(std::round(smooth / 100.0 * dayCount / 4.0));
    for (const auto &value : data.value(QStringLiteral("series")).toList()) {
        const auto item = value.toMap();
        const auto counts = item.value(QStringLiteral("counts")).toList();
        Series line{item.value(QStringLiteral("id")).toLongLong(), item.value(QStringLiteral("name")).toString(), {}, {}};
        line.raw.resize(dayCount);
        for (int day = 0; day < dayCount; ++day)
            line.raw[day] = counts.value(int(firstDay - start) + day).toLongLong();
        line.values.resize(dayCount);
        for (int day = 0; day < dayCount; ++day) {
            const int low = std::max(0, day - radius), high = std::min(dayCount - 1, day + radius);
            double sum = 0;
            for (int i = low; i <= high; ++i)
                sum += double(line.raw[i]);
            const double mean = sum / (high - low + 1);
            line.values[day] = logarithmic ? std::log1p(mean) : mean;
        }
        series.append(line);
    }
}

void WavesViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    prepare();
    plotRect = QRectF(leftBand, 8, std::max<qreal>(40, width() - leftBand - 8),
                      std::max<qreal>(40, height() - axisBand - 8));
    emit shapeChanged();
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    QVariantList labels;

    // Axis: bottom rule plus start, middle and end ticks. Drawn even when empty.
    out.append(rule(float(plotRect.left()), float(plotRect.bottom()), float(plotRect.right()), float(plotRect.bottom())));
    if (dayCount > 0) {
        for (const int day : {0, dayCount / 2, dayCount - 1}) {
            const qreal x = plotRect.left() + (dayCount == 1 ? 0 : day * plotRect.width() / (dayCount - 1));
            out.append(rule(float(x), float(plotRect.bottom()), float(x), float(plotRect.bottom() + 4)));
            labels.append(QVariantMap{{QStringLiteral("x"), x}, {QStringLiteral("y"), plotRect.bottom() + 8},
                                      {QStringLiteral("align"), day == 0 ? QStringLiteral("left")
                                                                : day == dayCount - 1 ? QStringLiteral("right")
                                                                                      : QStringLiteral("center")},
                                      {QStringLiteral("small"), true},
                                      {QStringLiteral("text"), locale.toString(QDate(1970, 1, 1).addDays(firstDay + day),
                                                                               QStringLiteral("d MMM"))}});
        }
    }

    const auto count = int(series.size());
    // Lines overlap their neighbours' lanes a little; that offset is what reads as phase. The top
    // lane keeps a full amplitude of headroom so no peak leaves the plot.
    const qreal lane = count > 0 ? plotRect.height() / (count + 0.6) : plotRect.height();
    const qreal amplitude = lane * 1.6;
    for (int index = 0; index < count; ++index) {
        const auto &line = series.at(index);
        const auto key = QStringLiteral("tag:%1").arg(line.id);
        const auto id = float(keys.size());
        keys.append(key);
        qint64 total = 0;
        for (const auto value : line.raw)
            total += value;
        tips.append(line.name + QStringLiteral("  ") + locale.toString(total));
        const auto colour = roleColour(key);
        const qreal baseline = plotRect.top() + amplitude + index * lane;
        out.append(rule(float(plotRect.left()), float(baseline), float(plotRect.right()), float(baseline), 1));
        out.last().a = 0.10f;
        const double peak = std::max(1e-9, *std::max_element(line.values.cbegin(), line.values.cend()));
        QPointF previous;
        for (int day = 0; day < dayCount; ++day) {
            const qreal x = plotRect.left() + (dayCount == 1 ? plotRect.width() / 2 : day * plotRect.width() / (dayCount - 1));
            const QPointF point(x, baseline - line.values.at(day) / peak * amplitude);
            if (day > 0) {
                auto segment = rule(float(previous.x()), float(previous.y()), float(point.x()), float(point.y()), 2);
                // Overlap segments by 1 px so joints stay solid at any angle.
                segment.width += 1;
                segment.id = id;
                paint(segment, colour);
                out.append(segment);
            }
            previous = point;
        }
        labels.append(QVariantMap{{QStringLiteral("x"), plotRect.left() - 10}, {QStringLiteral("y"), baseline},
                                  {QStringLiteral("align"), QStringLiteral("right")},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("colour"), colour}, {QStringLiteral("text"), line.name}});
    }
    setLabels(labels);
    if (dayCount <= 0 || series.isEmpty())
        setStatus(QStringLiteral("empty"), tr("No tagged entries in this period"));
    else
        setStatus(QStringLiteral("ready"));
    setHoverDay(dayUnderPointer < dayCount ? dayUnderPointer : -1);
}

qreal WavesViz::hoverX() const
{
    if (dayUnderPointer < 0 || dayCount <= 0)
        return -1;
    return plotRect.left() + (dayCount == 1 ? plotRect.width() / 2 : dayUnderPointer * plotRect.width() / (dayCount - 1));
}

QVariantList WavesViz::hoverValues() const
{
    QVariantList values;
    if (dayUnderPointer < 0)
        return values;
    for (const auto &line : series) {
        values.append(QVariantMap{{QStringLiteral("name"), line.name},
                                  {QStringLiteral("value"), line.raw.value(dayUnderPointer)},
                                  {QStringLiteral("colour"), roleColour(QStringLiteral("tag:%1").arg(line.id))}});
    }
    return values;
}

void WavesViz::setHoverDay(int day)
{
    if (day == dayUnderPointer)
        return;
    dayUnderPointer = day;
    emit hoverDayChanged();
}

void WavesViz::hoverMoveEvent(QHoverEvent *event)
{
    VizCanvas::hoverMoveEvent(event);
    const auto x = event->position().x();
    if (dayCount <= 0 || !plotRect.adjusted(-4, 0, 4, 0).contains(QPointF(x, plotRect.center().y()))) {
        setHoverDay(-1);
        return;
    }
    const auto fraction = std::clamp((x - plotRect.left()) / std::max<qreal>(1, plotRect.width()), 0.0, 1.0);
    setHoverDay(int(std::round(fraction * (dayCount - 1))));
}

void WavesViz::hoverLeaveEvent(QHoverEvent *event)
{
    VizCanvas::hoverLeaveEvent(event);
    setHoverDay(-1);
}
