#pragma once

#include "vizcanvas.h"

// Navigator minimap: one disc per cluster (folder), placed on a golden-angle spiral by size so
// the layout is stable, with the main view's viewport as a white rectangle. Clicking a cluster
// emits groupJump; dragging the viewport emits viewportMoved with its new normalised rect.
//
// clusters: [{ id, name, count }]      viewport: normalised rect (0..1) of what the main view shows
class NavigatorViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList clusters READ clusters WRITE setClusters NOTIFY clustersChanged)
    Q_PROPERTY(QRectF viewport READ viewport WRITE setViewport NOTIFY viewportChanged)
    Q_PROPERTY(QRectF viewportPixels READ viewportPixels NOTIFY viewportChanged)

public:
    explicit NavigatorViz(QQuickItem *parent = nullptr);
    QVariantList clusters() const { return data; }
    void setClusters(const QVariantList &clusters);
    QRectF viewport() const { return view; }
    void setViewport(const QRectF &rect);
    QRectF viewportPixels() const;
    // Normalised centre of a cluster, for the main view to frame it.
    Q_INVOKABLE QPointF clusterCentre(qint64 id) const;

signals:
    void clustersChanged();
    void viewportChanged();
    void groupJump(qint64 id, const QString &name, QPointF centre);
    void viewportMoved(QRectF rect);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;

private:
    QVariantList data;
    QHash<qint64, QPointF> centres;  // normalised
    QRectF view = QRectF(0.25, 0.25, 0.5, 0.5);
    bool movingViewport = false;
    QPointF grabOffset;
};
