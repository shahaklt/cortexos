#pragma once

#include "vizcanvas.h"

#include <QSet>
#include <QTransform>

// Spheres: nodes (folders, tags, projects) on a force layout seeded from a hash of the record,
// so the same record always settles into the same picture. Radius 2 + log(count); edges are
// white at 22%, .5 + weight px wide, drawn as quadratic beziers. Drag pans and the wheel zooms
// about the pointer; marks are rebuilt in pixels so widths stay true at any zoom. Clicking a node isolates its two-hop neighbourhood
// and dims everything else to 8%; clicking empty space clears it. Labels drop the lower-priority
// one when two collide.
//
// nodes: [{ key: "folder:3", label, count }]    edges: [{ from: key, to: key, weight }]
class SphereViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList nodes READ nodes WRITE setNodes NOTIFY graphChanged)
    Q_PROPERTY(QVariantList edges READ edges WRITE setEdges NOTIFY graphChanged)
    Q_PROPERTY(QString isolated READ isolated NOTIFY isolationChanged)

public:
    explicit SphereViz(QQuickItem *parent = nullptr);
    QVariantList nodes() const { return nodeData; }
    void setNodes(const QVariantList &nodes);
    QVariantList edges() const { return edgeData; }
    void setEdges(const QVariantList &edges);
    QString isolated() const { return focusKey; }
    Q_INVOKABLE void isolate(const QString &key);
    Q_INVOKABLE void resetView();

signals:
    void graphChanged();
    void isolationChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    bool selectable(const QString &key) const override { return !key.startsWith(QStringLiteral("edge:")); }
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;

private:
    void solve();
    void applyView();
    QPointF toScreen(const QPointF &layout) const;
    void placeLabels();

    QVariantList nodeData;
    QVariantList edgeData;
    QStringList nodeKeys;
    QHash<QString, int> nodeIndex;
    QVector<QPointF> positions;      // layout space, centred on 0
    QVector<qreal> radii;
    QVector<QString> labelsText;
    QVector<qint64> counts;
    QVector<QVector<int>> neighbours;
    QSet<QString> neighbourhood;
    QString focusKey;
    QPointF pan;
    qreal zoom = 1;
    QTransform view;                 // layout space -> item pixels
    QPointF dragFrom;
    QPointF panFrom;
    bool panning = false;
    bool solved = false;
};
