#pragma once

#include "vizcanvas.h"

#include <QSet>

// Kinds list: two columns of 15 px inline glyphs with 10 px labels, each togglable.
// Glyphs cycle ring, triangle, square, diamond, chevron, hexagon, cross, asterisk unless a kind
// names its own. Hidden kinds stay listed at 22% so they can be switched back on.
//
// kinds: [{ key: "source:shell", label: "Shell", glyph: "triangle", count: 412 }]
class KindsListViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList kinds READ kinds WRITE setKinds NOTIFY kindsChanged)
    Q_PROPERTY(QStringList hidden READ hidden WRITE setHidden NOTIFY hiddenChanged)
    Q_PROPERTY(qreal rowHeight READ rowHeight WRITE setRowHeight NOTIFY kindsChanged)
    Q_PROPERTY(qreal implicitListHeight READ implicitListHeight NOTIFY kindsChanged)

public:
    explicit KindsListViz(QQuickItem *parent = nullptr);
    QVariantList kinds() const { return data; }
    void setKinds(const QVariantList &kinds);
    QStringList hidden() const { return QStringList(off.cbegin(), off.cend()); }
    void setHidden(const QStringList &keys);
    qreal rowHeight() const { return pitch; }
    void setRowHeight(qreal height);
    qreal implicitListHeight() const;
    Q_INVOKABLE void toggle(const QString &key);
    Q_INVOKABLE static int glyphFor(const QString &name, int index);

signals:
    void kindsChanged();
    void hiddenChanged();
    void toggled(const QString &key, bool visible);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;

private:
    QVariantList data;
    QSet<QString> off;
    qreal pitch = 24;
};
