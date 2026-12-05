#include "spinerungsviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QDateTime>
#include <QLocale>
#include <QMouseEvent>

#include <cmath>

namespace {
constexpr qreal margin = 6;
}

SpineRungsViz::SpineRungsViz(QQuickItem *parent)
    : VizCanvas(parent)
{
}

void SpineRungsViz::setRungs(const QVariantList &rungs)
{
    data = rungs;
    emit rungsChanged();
    invalidate();
}

void SpineRungsViz::setRangeStart(qint64 value)
{
    from = value;
    emit rungsChanged();
    invalidate();
}

void SpineRungsViz::setRangeEnd(qint64 value)
{
    to = value;
    emit rungsChanged();
    invalidate();
}

qint64 SpineRungsViz::timeAt(qreal y) const
{
    const auto span = std::max<qint64>(60, to - from);
    const auto fraction = std::clamp((y - margin) / std::max<qreal>(1, height() - 2 * margin), 0.0, 1.0);
    return from + qint64(fraction * span);
}

void SpineRungsViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const qreal centre = width() / 2;
    const qreal top = margin, bottom = std::max(top + 1, height() - margin);
    // The spine itself: a 22% rule down the middle, drawn even when empty.
    out.append(rule(float(centre), float(top), float(centre), float(bottom)));

    auto *state = VizState::instance();
    const auto shownFrom = std::max(from, state->periodStart());
    const auto shownTo = std::min(to, state->periodEnd());
    const auto span = double(std::max<qint64>(60, to - from));
    qint64 peak = 1;
    for (const auto &value : data)
        peak = std::max(peak, value.toMap().value(QStringLiteral("events")).toLongLong());

    auto *store = PaletteStore::instance();
    const auto red = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("red"))));
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    const qreal reach = std::max<qreal>(6, centre - 4);
    // One pixel per minute at most; denser days overlap and alpha builds the density.
    const float pitch = float(std::max<qreal>(1, (bottom - top) / (span / 60.0)));
    int shown = 0;
    for (const auto &value : data) {
        const auto rung = value.toMap();
        const auto start = rung.value(QStringLiteral("start")).toLongLong();
        if (start < shownFrom || start >= shownTo)
            continue;
        ++shown;
        const auto events = rung.value(QStringLiteral("events")).toLongLong();
        const auto projectValue = rung.value(QStringLiteral("project_id"));
        const auto project = projectValue.isNull() ? QString() : QString::number(projectValue.toLongLong());
        const auto key = project.isEmpty() ? QStringLiteral("minute:%1").arg(start) : QStringLiteral("project:") + project;
        const float y = float(top + (start - from) / span * (bottom - top));
        const auto colour = PaletteStore::instance()->colour(QStringLiteral("project"), project);
        const auto id = float(keys.size());
        keys.append(key);
        tips.append(QDateTime::fromSecsSinceEpoch(start).toString(QStringLiteral("HH:mm")) + QStringLiteral("  ·  ")
                    + locale.toString(events) + QLatin1Char(' ') + tr("events")
                    + (rung.value(QStringLiteral("failed")).toBool() ? QStringLiteral("  ·  ") + tr("failed") : QString()));

        Mark bar;
        bar.width = float(std::max<qreal>(2, reach * 2 * std::sqrt(double(events) / double(peak))));
        bar.height = std::max(1.0f, std::min(3.0f, pitch));
        bar.x = float(centre);
        bar.y = y;
        bar.id = id;
        paint(bar, colour, project.isEmpty() ? 0.55 : 1.0);
        if (events == 0) {
            bar.width = 2;  // screenshot-only minute: keep a sliver on the spine
        }
        out.append(bar);

        if (rung.value(QStringLiteral("failed")).toBool()) {
            Mark tick;
            tick.width = 1;
            tick.height = 3;
            tick.x = float(centre + bar.width / 2 + 2);
            tick.y = y + 1.5f;
            paint(tick, red);
            out.append(tick);
        }
        if (rung.value(QStringLiteral("screenshot")).toBool()) {
            Mark block;
            block.width = 4;
            block.height = std::max(2.0f, std::min(4.0f, pitch));
            block.x = float(centre - bar.width / 2 - 4);
            block.y = y;
            block.a = 0.85f;
            block.id = id;
            out.append(block);
        }
    }
    QVariantList labels;
    for (const auto time : {from, from + (to - from) / 2, to}) {
        labels.append(QVariantMap{{QStringLiteral("x"), 0}, {QStringLiteral("y"), top + (time - from) / span * (bottom - top)},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("small"), true},
                                  {QStringLiteral("text"), QDateTime::fromSecsSinceEpoch(time).toString(QStringLiteral("HH:mm"))}});
    }
    setLabels(labels);
    if (shownTo <= shownFrom)
        setStatus(QStringLiteral("empty"), tr("Outside the period"));
    else if (shown == 0)
        setStatus(QStringLiteral("empty"), tr("No activity in these minutes"));
    else
        setStatus(QStringLiteral("ready"));
}

void SpineRungsViz::mousePressEvent(QMouseEvent *event)
{
    VizCanvas::mousePressEvent(event);
    if (event->button() != Qt::LeftButton)
        return;
    pressed = true;
    dragStartY = dragEndY = std::clamp<qreal>(event->position().y(), margin, height() - margin);
}

void SpineRungsViz::mouseMoveEvent(QMouseEvent *event)
{
    if (!pressed)
        return;
    dragEndY = std::clamp<qreal>(event->position().y(), margin, height() - margin);
    const bool nowDragging = std::abs(dragEndY - dragStartY) > 4;
    if (nowDragging != isDragging || isDragging) {
        isDragging = nowDragging;
        emit dragChanged();
    }
}

void SpineRungsViz::mouseReleaseEvent(QMouseEvent *event)
{
    if (!pressed || event->button() != Qt::LeftButton || !isDragging) {
        pressed = false;
        VizCanvas::mouseReleaseEvent(event);
        return;
    }
    pressed = false;
    isDragging = false;
    emit dragChanged();
    // Snap to whole minutes.
    const auto start = timeAt(dragFrom());
    const auto end = timeAt(dragTo());
    VizState::instance()->setPeriod(start - start % 60, end - end % 60 + 60);
}
