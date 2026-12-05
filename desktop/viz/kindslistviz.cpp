#include "kindslistviz.h"

#include <QLocale>

namespace {
const QStringList glyphNames{
    QStringLiteral("ring"), QStringLiteral("triangle"), QStringLiteral("square"), QStringLiteral("diamond"),
    QStringLiteral("chevron"), QStringLiteral("hexagon"), QStringLiteral("cross"), QStringLiteral("asterisk"),
};
const int glyphShapes[] = {
    VizCanvas::Ring, VizCanvas::Triangle, VizCanvas::Square, VizCanvas::Diamond,
    VizCanvas::Chevron, VizCanvas::Hexagon, VizCanvas::Cross, VizCanvas::Asterisk,
};
}

KindsListViz::KindsListViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool additive) {
        // A plain click toggles the kind; Shift-click keeps the default additive selection.
        if (!additive)
            toggle(key);
    });
}

int KindsListViz::glyphFor(const QString &name, int index)
{
    const auto named = glyphNames.indexOf(name);
    return glyphShapes[named >= 0 ? named : index % glyphNames.size()];
}

void KindsListViz::setKinds(const QVariantList &kinds)
{
    data = kinds;
    emit kindsChanged();
    invalidate();
}

void KindsListViz::setHidden(const QStringList &keys)
{
    const QSet<QString> next(keys.cbegin(), keys.cend());
    if (next == off)
        return;
    off = next;
    emit hiddenChanged();
    invalidate();
}

void KindsListViz::setRowHeight(qreal height)
{
    pitch = std::max<qreal>(18, height);
    emit kindsChanged();
    invalidate();
}

qreal KindsListViz::implicitListHeight() const
{
    return std::max<qreal>(pitch, ((data.size() + 1) / 2) * pitch);
}

void KindsListViz::toggle(const QString &key)
{
    const bool nowVisible = off.contains(key);
    if (nowVisible)
        off.remove(key);
    else
        off.insert(key);
    emit hiddenChanged();
    emit toggled(key, nowVisible);
    invalidate();
}

VizCanvas::MarkState KindsListViz::emphasis(const QString &key) const
{
    // Toggle state is this list's own; it does not dim under the global selection.
    return {off.contains(key) ? 0.22f : 1.0f, 0, -1, 0};
}

void KindsListViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const qreal column = width() / 2;
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    QVariantList labels;
    for (int index = 0; index < data.size(); ++index) {
        const auto kind = data.at(index).toMap();
        const auto key = kind.value(QStringLiteral("key")).toString();
        const auto label = kind.value(QStringLiteral("label")).toString();
        const bool hidden = off.contains(key);
        const qreal left = (index % 2) * column;
        const qreal centre = (index / 2) * pitch + pitch / 2;
        const auto id = float(keys.size());
        keys.append(key);
        const auto count = kind.value(QStringLiteral("count"));
        tips.append(label + (count.isValid() ? QStringLiteral("  ") + locale.toString(count.toLongLong()) : QString())
                    + (hidden ? QStringLiteral("  ·  ") + tr("hidden") : QString()));

        Mark glyph;
        glyph.shape = float(glyphFor(kind.value(QStringLiteral("glyph")).toString(), index));
        glyph.width = glyph.height = 15;
        glyph.x = float(left + 7.5);
        glyph.y = float(centre);
        glyph.stroke = 1.5f;
        glyph.id = id;
        paint(glyph, roleColour(key));
        out.append(glyph);

        // Invisible hit target across the label, so the whole row toggles.
        Mark hit;
        hit.width = float(std::max<qreal>(20, column - 28));
        hit.height = float(pitch - 4);
        hit.x = float(left + 24 + hit.width / 2);
        hit.y = float(centre);
        hit.a = 0;
        hit.id = id;
        out.append(hit);

        labels.append(QVariantMap{{QStringLiteral("x"), left + 24}, {QStringLiteral("y"), centre},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("text"), label}, {QStringLiteral("small"), true},
                                  {QStringLiteral("opacity"), hidden ? 0.4 : 1.0},
                                  {QStringLiteral("colour"), hidden ? QColor(255, 255, 255, 140) : QColor(Qt::white)}});
    }
    setLabels(labels);
    setStatus(data.isEmpty() ? QStringLiteral("empty") : QStringLiteral("ready"),
              data.isEmpty() ? tr("No kinds in this record") : QString());
}
