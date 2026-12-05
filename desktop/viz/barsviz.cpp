#include "barsviz.h"

#include "palettestore.h"

#include <QLocale>

void BarsViz::setRows(const QVariantList &rows)
{
    data = rows;
    setStatus(QStringLiteral("loading"));
    emit rowsChanged();
    invalidate();
}

void BarsViz::setLabelWidth(qreal width)
{
    if (qFuzzyCompare(width, labelColumn))
        return;
    labelColumn = width;
    emit rowsChanged();
    invalidate();
}

void BarsViz::setRowHeight(qreal height)
{
    if (qFuzzyCompare(height, pitch))
        return;
    pitch = std::max<qreal>(14, height);
    emit rowsChanged();
    invalidate();
}

void BarsViz::setEmptyText(const QString &text)
{
    empty = text;
    emit rowsChanged();
    invalidate();
}

void BarsViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const qreal valueColumn = 56;
    const qreal trackLeft = labelColumn + 8;
    const qreal trackWidth = std::max<qreal>(24, width() - trackLeft - valueColumn - 8);
    qreal maximum = 0;
    for (const auto &row : data)
        maximum = std::max(maximum, row.toMap().value(QStringLiteral("value")).toDouble());

    auto *store = PaletteStore::instance();
    const auto mint = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("mint"))));
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    QVariantList labels;
    for (int index = 0; index < data.size(); ++index) {
        const auto row = data.at(index).toMap();
        const auto key = row.value(QStringLiteral("key")).toString();
        const auto value = row.value(QStringLiteral("value")).toDouble();
        const bool highlight = row.value(QStringLiteral("highlight")).toBool();
        const auto display = row.contains(QStringLiteral("display"))
            ? row.value(QStringLiteral("display")).toString() : locale.toString(value, 'f', 0);
        const auto label = row.value(QStringLiteral("label")).toString();
        const qreal centre = index * pitch + pitch / 2;
        const auto id = float(keys.size());
        keys.append(key.isEmpty() ? QStringLiteral("row:%1").arg(index) : key);
        tips.append(label + QStringLiteral("  ") + display);

        Mark track;
        track.x = float(trackLeft + trackWidth / 2);
        track.y = float(centre);
        track.width = float(trackWidth);
        track.height = 6;
        track.a = 0.12f;
        out.append(track);

        const qreal share = maximum > 0 ? value / maximum : 0;
        if (share > 0) {
            Mark fill;
            fill.width = float(std::max<qreal>(1, trackWidth * share));
            fill.height = 6;
            fill.x = float(trackLeft + fill.width / 2);
            fill.y = float(centre);
            fill.id = id;
            paint(fill, highlight ? mint : roleColour(key));
            out.append(fill);
        } else {
            // Zero rows stay hoverable through an invisible hit mark on the track.
            Mark hit = track;
            hit.id = id;
            hit.a = 0;
            out.append(hit);
        }

        labels.append(QVariantMap{{QStringLiteral("x"), 0}, {QStringLiteral("y"), centre},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("text"), label},
                                  {QStringLiteral("strong"), highlight},
                                  {QStringLiteral("colour"), highlight ? QColor(Qt::white) : QColor(255, 255, 255, 140)}});
        labels.append(QVariantMap{{QStringLiteral("x"), width()}, {QStringLiteral("y"), centre},
                                  {QStringLiteral("align"), QStringLiteral("right")},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("text"), display},
                                  {QStringLiteral("strong"), highlight},
                                  {QStringLiteral("colour"), highlight ? QColor(Qt::white) : QColor(255, 255, 255, 140)}});
    }
    setLabels(labels);
    if (data.isEmpty())
        setStatus(QStringLiteral("empty"), empty);
    else
        setStatus(QStringLiteral("ready"));
}
