#include "tableviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QLocale>
#include <QWheelEvent>

#include <cmath>

namespace {
constexpr qreal headerHeight = 26;
constexpr qreal headerWidth = 132;
constexpr qreal minimumCell = 14;
constexpr qreal listRow = 22;

// Selection keys for table cells carry both axes so they survive a re-query.
QString cellKey(const QString &x, const QString &y)
{
    return QStringLiteral("cell:") + x + QLatin1Char('\x1f') + y;
}
}

TableViz::TableViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool) {
        if (!key.startsWith(QStringLiteral("cell:")))
            return;
        const auto pair = key.mid(5).split(QLatin1Char('\x1f'));
        const auto x = int(xs.keys.indexOf(pair.value(0))), y = int(ys.keys.indexOf(pair.value(1)));
        emit cellActivated(pair.value(0), pair.value(1),
                           xs.labels.value(x) + QStringLiteral(" · ") + ys.labels.value(y));
    });
}

void TableViz::setCells(const QVariantList &cells)
{
    data = cells;
    scrollX = scrollY = 0;
    emit cellsChanged();
    invalidate();
}

void TableViz::setMode(const QString &mode)
{
    if (mode == chart)
        return;
    chart = mode;
    emit cellsChanged();
    invalidate();
}

void TableViz::setXProperty(const QString &value)
{
    xName = value;
    emit cellsChanged();
    invalidate();
}

void TableViz::setYProperty(const QString &value)
{
    yName = value;
    emit cellsChanged();
    invalidate();
}

void TableViz::index()
{
    xs = {};
    ys = {};
    counts.clear();
    for (const auto &value : data) {
        const auto cell = value.toMap();
        const auto xKey = cell.value(QStringLiteral("x_key")).toString();
        const auto yKey = cell.value(QStringLiteral("y_key")).toString();
        auto x = xs.keys.indexOf(xKey);
        if (x < 0) {
            xs.keys.append(xKey);
            xs.labels.append(cell.value(QStringLiteral("x_label")).toString());
            x = xs.keys.size() - 1;
        }
        auto y = ys.keys.indexOf(yKey);
        if (y < 0) {
            ys.keys.append(yKey);
            ys.labels.append(cell.value(QStringLiteral("y_label")).toString());
            y = ys.keys.size() - 1;
        }
        counts[{int(x), int(y)}] += cell.value(QStringLiteral("count")).toLongLong();
    }
}

QColor TableViz::cellColour(const QString &yKey) const
{
    // A fixed role ("mint") colours every cell; a property colours each row by its own key.
    auto *store = PaletteStore::instance();
    if (store->roles().contains(hueRole()))
        return roleColour();
    return store->colour(yName, yKey);
}

VizCanvas::MarkState TableViz::emphasis(const QString &key) const
{
    // Selections made elsewhere (a folder in the brain, a tag in Waves) filter matching rows.
    const auto *state = VizState::instance();
    if (!state->hasSelection() || !key.startsWith(QStringLiteral("cell:")))
        return VizCanvas::emphasis(key);
    if (state->isSelected(key))
        return {1, 1, -1, 0};
    const auto pair = key.mid(5).split(QLatin1Char('\x1f'));
    const bool rowMatch = state->isSelected(yName + QLatin1Char(':') + pair.value(1));
    const bool columnMatch = state->isSelected(xName + QLatin1Char(':') + pair.value(0));
    if (rowMatch || columnMatch)
        return {1, 0, -1, 0};
    const bool related = state->selectionHasKind(yName) || state->selectionHasKind(xName)
                         || state->selectionHasKind(QStringLiteral("cell"));
    return {related ? 0.12f : 1.0f, 0, -1, 0};
}

void TableViz::wheelEvent(QWheelEvent *event)
{
    const auto delta = event->angleDelta();
    const bool sideways = event->modifiers() & Qt::ShiftModifier;
    scrollX -= sideways ? delta.y() / 2.0 : delta.x() / 2.0;
    scrollY -= sideways ? 0 : delta.y() / 2.0;
    invalidate();
    event->accept();
}

void TableViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    index();
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    qint64 peak = 1;
    for (const auto value : std::as_const(counts))
        peak = std::max(peak, value);
    const bool list = chart == QStringLiteral("list");
    const bool stacked = chart == QStringLiteral("stacked");
    bodyRect = QRectF(list ? 0 : headerWidth, list ? 0 : headerHeight,
                      std::max<qreal>(20, width() - (list ? 0 : headerWidth)),
                      std::max<qreal>(20, height() - (list ? 0 : headerHeight)));
    QVariantList labels;

    // Header rules stay drawn when empty, so the table keeps its frame.
    if (!list) {
        out.append(rule(float(bodyRect.left()), float(bodyRect.top()), float(bodyRect.right()), float(bodyRect.top())));
        out.append(rule(float(bodyRect.left()), float(bodyRect.top()), float(bodyRect.left()), float(bodyRect.bottom())));
    }

    const auto columns = int(xs.keys.size()), rows = int(ys.keys.size());
    if (columns == 0 || rows == 0) {
        setLabels(labels);
        setStatus(QStringLiteral("empty"), tr("No entries match this table in the period"));
        return;
    }

    const qreal cellWidth = std::max(minimumCell, bodyRect.width() / columns);
    const qreal cellHeight = stacked ? bodyRect.height() : std::max(minimumCell, std::min<qreal>(28, bodyRect.height() / rows));
    const qreal contentWidth = cellWidth * columns;
    const qreal contentHeight = list ? listRow * counts.size() : cellHeight * (stacked ? 1 : rows);
    scrollX = std::clamp(scrollX, 0.0, std::max(0.0, contentWidth - bodyRect.width()));
    scrollY = std::clamp(scrollY, 0.0, std::max(0.0, contentHeight - bodyRect.height()));
    const auto visible = [&](const QRectF &rect) { return rect.intersects(bodyRect); };

    auto addCell = [&](int x, int y, const QRectF &rect, qint64 value, Shape shape, qreal fillShare) {
        if (!visible(rect))
            return;
        Mark mark;
        mark.shape = float(shape);
        mark.x = float(rect.center().x());
        mark.y = float(rect.center().y());
        mark.width = float(rect.width());
        mark.height = float(rect.height());
        mark.id = float(keys.size());
        paint(mark, cellColour(ys.keys.at(y)), fillShare);
        out.append(mark);
        keys.append(cellKey(xs.keys.at(x), ys.keys.at(y)));
        tips.append(xs.labels.at(x) + QStringLiteral(" · ") + ys.labels.at(y) + QStringLiteral("  ")
                    + locale.toString(value));
    };

    if (list) {
        // Rows by count, each with a short bar so the list still reads as a chart.
        QVector<QPair<qint64, QPair<int, int>>> ordered;
        for (auto it = counts.cbegin(); it != counts.cend(); ++it)
            ordered.append({it.value(), it.key()});
        std::sort(ordered.begin(), ordered.end(), [](const auto &a, const auto &b) { return a.first > b.first; });
        for (int row = 0; row < ordered.size(); ++row) {
            const auto &[value, at] = ordered.at(row);
            const qreal top = bodyRect.top() + row * listRow - scrollY;
            const QRectF bar(bodyRect.right() - 160, top + listRow / 2 - 3, 100.0 * value / peak, 6);
            if (top + listRow < bodyRect.top() || top > bodyRect.bottom())
                continue;
            addCell(at.first, at.second, bar.width() > 0 ? bar : QRectF(bar.topLeft(), QSizeF(1, 6)), value, Rect, 1);
            labels.append(QVariantMap{{QStringLiteral("x"), bodyRect.left()}, {QStringLiteral("y"), top + listRow / 2},
                                      {QStringLiteral("valign"), QStringLiteral("center")},
                                      {QStringLiteral("text"), xs.labels.at(at.first) + QStringLiteral(" · ") + ys.labels.at(at.second)}});
            labels.append(QVariantMap{{QStringLiteral("x"), bodyRect.right()}, {QStringLiteral("y"), top + listRow / 2},
                                      {QStringLiteral("valign"), QStringLiteral("center")},
                                      {QStringLiteral("align"), QStringLiteral("right")},
                                      {QStringLiteral("colour"), QColor(Qt::white)},
                                      {QStringLiteral("text"), locale.toString(value)}});
        }
    } else if (stacked) {
        // One column per x; y segments stack bottom-up in their row hue.
        qint64 tallest = 1;
        for (int x = 0; x < columns; ++x) {
            qint64 sum = 0;
            for (int y = 0; y < rows; ++y)
                sum += counts.value({x, y});
            tallest = std::max(tallest, sum);
        }
        for (int x = 0; x < columns; ++x) {
            qreal base = bodyRect.bottom();
            const qreal left = bodyRect.left() + x * cellWidth - scrollX;
            for (int y = 0; y < rows; ++y) {
                const auto value = counts.value({x, y});
                if (value <= 0)
                    continue;
                const qreal segment = (bodyRect.height() - 4) * value / tallest;
                addCell(x, y, QRectF(left + 1, base - segment, std::max<qreal>(1, cellWidth - 2), segment), value, Rect, 1);
                base -= segment;
            }
        }
    } else {
        for (int y = 0; y < rows; ++y) {
            for (int x = 0; x < columns; ++x) {
                const auto value = counts.value({x, y});
                const QRectF cell(bodyRect.left() + x * cellWidth - scrollX, bodyRect.top() + y * cellHeight - scrollY,
                                  cellWidth, cellHeight);
                const qreal share = double(value) / double(peak);
                if (chart == QStringLiteral("heat")) {
                    addCell(x, y, cell, value, Rect, 0.1 + 0.9 * share);
                } else if (chart == QStringLiteral("dot")) {
                    if (value <= 0)
                        continue;
                    const qreal side = std::max<qreal>(2, std::min(cell.width(), cell.height()) - 4) * std::sqrt(share);
                    addCell(x, y, QRectF(cell.center() - QPointF(side / 2, side / 2), QSizeF(side, side)), value, Circle,
                            0.1 + 0.9 * share);
                } else if (chart == QStringLiteral("bar")) {
                    if (value <= 0)
                        continue;
                    const qreal length = std::max<qreal>(1, (cell.width() - 4) * share);
                    addCell(x, y, QRectF(cell.left() + 2, cell.center().y() - 3, length, 6), value, Rect, 1);
                } else {
                    addCell(x, y, cell.adjusted(1, 1, -1, -1), value, Rect, 0.1 + 0.9 * share);
                }
            }
        }
    }

    if (!list) {
        // Sticky headers: column labels along the top, row labels down the left, thinned so they
        // never collide.
        const int columnStride = std::max(1, int(std::ceil(72 / cellWidth)));
        for (int x = 0; x < columns; x += columnStride) {
            const qreal centre = bodyRect.left() + x * cellWidth + cellWidth / 2 - scrollX;
            if (centre < bodyRect.left() || centre > bodyRect.right())
                continue;
            labels.append(QVariantMap{{QStringLiteral("x"), centre}, {QStringLiteral("y"), bodyRect.top() - 6},
                                      {QStringLiteral("align"), QStringLiteral("center")},
                                      {QStringLiteral("valign"), QStringLiteral("bottom")},
                                      {QStringLiteral("small"), true}, {QStringLiteral("text"), xs.labels.at(x)}});
        }
        if (!stacked) {
            const int rowStride = std::max(1, int(std::ceil(14 / cellHeight)));
            for (int y = 0; y < rows; y += rowStride) {
                const qreal centre = bodyRect.top() + y * cellHeight + cellHeight / 2 - scrollY;
                if (centre < bodyRect.top() || centre > bodyRect.bottom())
                    continue;
                labels.append(QVariantMap{{QStringLiteral("x"), bodyRect.left() - 8}, {QStringLiteral("y"), centre},
                                          {QStringLiteral("align"), QStringLiteral("right")},
                                          {QStringLiteral("valign"), QStringLiteral("center")},
                                          {QStringLiteral("colour"), cellColour(ys.keys.at(y))},
                                          {QStringLiteral("text"), ys.labels.at(y)}});
            }
        }
    }
    setLabels(labels);
    setStatus(QStringLiteral("ready"));
}
