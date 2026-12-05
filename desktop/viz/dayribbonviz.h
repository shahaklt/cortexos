#pragma once

#include "vizcanvas.h"

// Day ribbon: 24 hourly density bars for one day, scaled by sqrt(count / max) where count is
// authored + activity + ambient. Failures are 3 px ticks in the palette's red role under the
// bar. Dragging across hours sets the global period to that span; a click asks for the
// five-minute moment under the pointer. Reads ribbon rollups only, never raw events.
//
// hours: the backend's --day-ribbon output, [{ start, authored, activity, ambient, failures, screenshots }]
class DayRibbonViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList hours READ hours WRITE setHours NOTIFY hoursChanged)
    Q_PROPERTY(qint64 dayStart READ dayStart WRITE setDayStart NOTIFY hoursChanged)
    Q_PROPERTY(qreal dragFrom READ dragFrom NOTIFY dragChanged)
    Q_PROPERTY(qreal dragTo READ dragTo NOTIFY dragChanged)
    Q_PROPERTY(bool dragging READ dragging NOTIFY dragChanged)
    Q_PROPERTY(QRectF plot READ plot NOTIFY hoursChanged)

public:
    explicit DayRibbonViz(QQuickItem *parent = nullptr);
    QVariantList hours() const { return data; }
    void setHours(const QVariantList &hours);
    qint64 dayStart() const { return day; }
    void setDayStart(qint64 start);
    qreal dragFrom() const { return std::min(dragStartX, dragEndX); }
    qreal dragTo() const { return std::max(dragStartX, dragEndX); }
    bool dragging() const { return isDragging; }
    QRectF plot() const { return plotRect; }
    Q_INVOKABLE qint64 timeAt(qreal x) const;

signals:
    void hoursChanged();
    void dragChanged();
    void momentRequested(qint64 timestamp);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

private:
    QVariantList data;
    qint64 day = 0;
    QRectF plotRect;
    qreal dragStartX = 0;
    qreal dragEndX = 0;
    bool pressed = false;
    bool isDragging = false;
};
