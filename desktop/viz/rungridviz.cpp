#include "rungridviz.h"

void RunGridViz::setCells(const QVariantList &cells)
{
    data = cells;
    emit cellsChanged();
    invalidate();
}

void RunGridViz::setColumns(int columns)
{
    columns = std::max(1, columns);
    if (columns == columnCount)
        return;
    columnCount = columns;
    emit cellsChanged();
    invalidate();
}

void RunGridViz::setEmptyText(const QString &text)
{
    empty = text;
    emit cellsChanged();
    invalidate();
}

qreal RunGridViz::implicitGridHeight() const
{
    const auto rows = (data.size() + columnCount - 1) / columnCount;
    return std::max<qreal>(cell, rows * (cell + gap) - gap);
}

QVariantMap RunGridViz::counts() const
{
    int idle = 0, normal = 0, highlight = 0;
    for (const auto &value : data) {
        const auto state = value.toMap().value(QStringLiteral("state")).toString();
        if (state == QStringLiteral("highlight"))
            ++highlight;
        else if (state == QStringLiteral("normal"))
            ++normal;
        else
            ++idle;
    }
    return {{QStringLiteral("idle"), idle}, {QStringLiteral("normal"), normal},
            {QStringLiteral("highlight"), highlight}, {QStringLiteral("total"), int(data.size())}};
}

void RunGridViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const auto highlight = roleColour();
    out.reserve(data.size());
    // An empty run still shows one row of idle squares so the grid keeps its shape.
    const auto shown = data.isEmpty() ? columnCount : int(data.size());
    for (int index = 0; index < shown; ++index) {
        const auto item = data.value(index).toMap();
        const auto state = item.value(QStringLiteral("state")).toString();
        Mark square;
        square.shape = Rect;
        square.width = square.height = float(cell);
        square.x = float((index % columnCount) * (cell + gap) + cell / 2);
        square.y = float((index / columnCount) * (cell + gap) + cell / 2);
        if (state == QStringLiteral("highlight"))
            paint(square, highlight);
        else
            square.a = state == QStringLiteral("normal") ? 0.40f : 0.09f;
        if (!data.isEmpty()) {
            square.id = float(keys.size());
            auto key = item.value(QStringLiteral("key")).toString();
            keys.append(key.isEmpty() ? QStringLiteral("cell:%1").arg(index) : key);
            const auto label = item.value(QStringLiteral("label")).toString();
            tips.append(tr("Row %1").arg(index / columnCount + 1) + QStringLiteral("  ·  ")
                        + (label.isEmpty() ? state : label));
        }
        out.append(square);
    }
    if (data.isEmpty())
        setStatus(QStringLiteral("empty"), empty);
    else
        setStatus(QStringLiteral("ready"));
}
