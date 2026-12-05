#include "dayribbonviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QDateTime>
#include <QKeyEvent>
#include <QLocale>
#include <QMouseEvent>

#include <cmath>

namespace {
constexpr int hourCount = 24;
constexpr qreal axisBand = 18;
}

DayRibbonViz::DayRibbonViz(QQuickItem *parent)
    : VizCanvas(parent)
{
}

void DayRibbonViz::setHours(const QVariantList &hours)
{
    data = hours;
    if (!data.isEmpty())
        day = data.first().toMap().value(QStringLiteral("start")).toLongLong();
    emit hoursChanged();
    invalidate();
}

void DayRibbonViz::setDayStart(qint64 start)
{
    if (start == day)
        return;
    day = start;
    emit hoursChanged();
    invalidate();
}

qint64 DayRibbonViz::timeAt(qreal x) const
{
    const auto fraction = std::clamp((x - plotRect.left()) / std::max<qreal>(1, plotRect.width()), 0.0, 0.999999);
    return day + qint64(fraction * hourCount * 3600);
}

void DayRibbonViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    plotRect = QRectF(0, 2, std::max<qreal>(48, width()), std::max<qreal>(12, height() - axisBand - 2));
    const qreal column = plotRect.width() / hourCount;
    QVariantList labels;
    out.append(rule(float(plotRect.left()), float(plotRect.bottom()), float(plotRect.right()), float(plotRect.bottom())));
    for (const int hour : {0, 6, 12, 18, 24}) {
        const qreal x = plotRect.left() + hour * column;
        out.append(rule(float(x), float(plotRect.bottom()), float(x), float(plotRect.bottom() + 3)));
        labels.append(QVariantMap{{QStringLiteral("x"), x}, {QStringLiteral("y"), plotRect.bottom() + 5},
                                  {QStringLiteral("align"), hour == 0 ? QStringLiteral("left")
                                                            : hour == 24 ? QStringLiteral("right") : QStringLiteral("center")},
                                  {QStringLiteral("small"), true},
                                  {QStringLiteral("text"), QStringLiteral("%1").arg(hour % 24, 2, 10, QLatin1Char('0'))}});
    }

    auto *state = VizState::instance();
    const bool inPeriod = day + 86400 > state->periodStart() && day < state->periodEnd();
    QVector<qint64> counts(hourCount, 0), failures(hourCount, 0), shots(hourCount, 0);
    for (const auto &value : data) {
        const auto hour = value.toMap();
        const auto index = int((hour.value(QStringLiteral("start")).toLongLong() - day) / 3600);
        if (index < 0 || index >= hourCount)
            continue;
        counts[index] = hour.value(QStringLiteral("authored")).toLongLong() + hour.value(QStringLiteral("activity")).toLongLong()
                        + hour.value(QStringLiteral("ambient")).toLongLong();
        failures[index] = hour.value(QStringLiteral("failures")).toLongLong();
        shots[index] = hour.value(QStringLiteral("screenshots")).toLongLong();
    }
    const qint64 peak = *std::max_element(counts.cbegin(), counts.cend());
    auto *store = PaletteStore::instance();
    const auto red = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("red"))));
    const auto colour = roleColour();
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    for (int index = 0; inPeriod && index < hourCount; ++index) {
        const qreal x = plotRect.left() + index * column;
        // Hours outside the period stay as empty slots: no viz shows a range the period isn't on.
        const auto hourStart = day + index * 3600;
        if (!state->inPeriod(hourStart) && !state->inPeriod(hourStart + 3599))
            continue;
        const auto share = peak > 0 ? std::sqrt(double(counts[index]) / double(peak)) : 0.0;
        Mark bar;
        bar.width = float(std::max<qreal>(1, column - 2));
        bar.height = float(std::max<qreal>(counts[index] > 0 ? 1 : 0, share * (plotRect.height() - 5)));
        bar.x = float(x + column / 2);
        bar.y = float(plotRect.bottom() - 5 - bar.height / 2);
        bar.id = float(keys.size());
        paint(bar, colour);
        if (counts[index] == 0) {
            // Empty hours stay clickable through a transparent full-height target.
            bar.height = float(plotRect.height() - 5);
            bar.y = float(plotRect.top() + bar.height / 2);
            bar.a = 0;
        }
        out.append(bar);
        keys.append(QStringLiteral("hour:%1").arg(hourStart));
        tips.append(QStringLiteral("%1:00  ·  %2 %3").arg(index, 2, 10, QLatin1Char('0'))
                        .arg(locale.toString(counts[index]), tr("events"))
                    + (failures[index] ? QStringLiteral("  ·  %1 %2").arg(failures[index]).arg(tr("failed")) : QString())
                    + (shots[index] ? QStringLiteral("  ·  %1 %2").arg(shots[index]).arg(tr("screens")) : QString()));
        if (failures[index] > 0) {
            Mark tick;
            tick.width = float(std::max<qreal>(1, column - 2));
            tick.height = 3;
            tick.x = bar.x;
            tick.y = float(plotRect.bottom() - 1.5);
            paint(tick, red);
            out.append(tick);
        }
    }
    setLabels(labels);
    if (!inPeriod)
        setStatus(QStringLiteral("empty"), tr("This day is outside the period"));
    else if (peak == 0)
        setStatus(QStringLiteral("empty"), tr("Nothing recorded on this day"));
    else
        setStatus(QStringLiteral("ready"));
}

void DayRibbonViz::mousePressEvent(QMouseEvent *event)
{
    VizCanvas::mousePressEvent(event);
    if (event->button() != Qt::LeftButton)
        return;
    pressed = true;
    dragStartX = dragEndX = std::clamp(event->position().x(), plotRect.left(), plotRect.right());
}

void DayRibbonViz::mouseMoveEvent(QMouseEvent *event)
{
    if (!pressed)
        return;
    dragEndX = std::clamp(event->position().x(), plotRect.left(), plotRect.right());
    const bool nowDragging = std::abs(dragEndX - dragStartX) > 4;
    if (nowDragging != isDragging || isDragging) {
        isDragging = nowDragging;
        emit dragChanged();
    }
}

void DayRibbonViz::mouseReleaseEvent(QMouseEvent *event)
{
    if (!pressed || event->button() != Qt::LeftButton) {
        VizCanvas::mouseReleaseEvent(event);
        return;
    }
    pressed = false;
    if (isDragging) {
        // Snap the drag to whole hours and make it the global period.
        const qreal column = plotRect.width() / hourCount;
        const auto first = int(std::floor((dragFrom() - plotRect.left()) / column));
        const auto last = int(std::ceil((dragTo() - plotRect.left()) / column));
        isDragging = false;
        emit dragChanged();
        VizState::instance()->setPeriod(day + std::max(0, first) * 3600, day + std::min(hourCount, last) * 3600);
        return;
    }
    // A click opens the five-minute moment under the pointer.
    const auto time = timeAt(event->position().x());
    emit momentRequested(time - time % 300);
    VizCanvas::mouseReleaseEvent(event);
}

void DayRibbonViz::keyPressEvent(QKeyEvent *event)
{
    if ((event->key() == Qt::Key_Return || event->key() == Qt::Key_Enter) && cursorMark() >= 0) {
        // Enter on an hour opens its first moment, like a click on the bar.
        emit momentRequested(timeAt(cursorPoint().x() - plotRect.width() / hourCount / 2 + 1));
    }
    VizCanvas::keyPressEvent(event);
}
