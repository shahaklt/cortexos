#pragma once

#include "vizcanvas.h"

// Spine rungs: minute-by-minute activity along the spine, earliest at the top. One rung per
// populated minute, its length from the event count, in the project's hue. Failures add a 3 px
// tick in the palette's red role; screenshot minutes carry a filled block. Dragging a range of
// rungs sets the global period to those minutes.
//
// rungs: the backend's --spine-rungs output, [{ start, project_id, events, failed, screenshot }]
class SpineRungsViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList rungs READ rungs WRITE setRungs NOTIFY rungsChanged)
    Q_PROPERTY(qint64 rangeStart READ rangeStart WRITE setRangeStart NOTIFY rungsChanged)
    Q_PROPERTY(qint64 rangeEnd READ rangeEnd WRITE setRangeEnd NOTIFY rungsChanged)
    Q_PROPERTY(qreal dragFrom READ dragFrom NOTIFY dragChanged)
    Q_PROPERTY(qreal dragTo READ dragTo NOTIFY dragChanged)
    Q_PROPERTY(bool dragging READ dragging NOTIFY dragChanged)

public:
    explicit SpineRungsViz(QQuickItem *parent = nullptr);
    QVariantList rungs() const { return data; }
    void setRungs(const QVariantList &rungs);
    qint64 rangeStart() const { return from; }
    void setRangeStart(qint64 value);
    qint64 rangeEnd() const { return to; }
    void setRangeEnd(qint64 value);
    qreal dragFrom() const { return std::min(dragStartY, dragEndY); }
    qreal dragTo() const { return std::max(dragStartY, dragEndY); }
    bool dragging() const { return isDragging; }
    Q_INVOKABLE qint64 timeAt(qreal y) const;

signals:
    void rungsChanged();
    void dragChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;

private:
    QVariantList data;
    qint64 from = 0;
    qint64 to = 0;
    qreal dragStartY = 0;
    qreal dragEndY = 0;
    bool pressed = false;
    bool isDragging = false;
};
