#pragma once

#include "vizcanvas.h"

// Waves: one 2 px line per tag on a shared time axis, hue per tag, each line on its own phased
// baseline so neighbours read out of phase. Linear or log scale; smoothing 0-100 widens a
// centred moving average up to a quarter of the visible days. Hover exposes the day under the
// pointer so the frame can draw a full-height rule and a readout of every value at that x.
//
// report: { start_day, end_day, series: [{ id, name, counts: [..] }] }  (days since epoch, UTC)
class WavesViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantMap report READ report WRITE setReport NOTIFY reportChanged)
    Q_PROPERTY(bool logScale READ logScale WRITE setLogScale NOTIFY shapeChanged)
    Q_PROPERTY(int smoothing READ smoothing WRITE setSmoothing NOTIFY shapeChanged)
    Q_PROPERTY(int hoverDay READ hoverDay NOTIFY hoverDayChanged)
    Q_PROPERTY(qreal hoverX READ hoverX NOTIFY hoverDayChanged)
    Q_PROPERTY(QVariantList hoverValues READ hoverValues NOTIFY hoverDayChanged)
    Q_PROPERTY(QRectF plot READ plot NOTIFY shapeChanged)

public:
    explicit WavesViz(QQuickItem *parent = nullptr);
    QVariantMap report() const { return data; }
    void setReport(const QVariantMap &report);
    bool logScale() const { return logarithmic; }
    void setLogScale(bool value);
    int smoothing() const { return smooth; }
    void setSmoothing(int value);
    int hoverDay() const { return dayUnderPointer; }
    qreal hoverX() const;
    QVariantList hoverValues() const;
    QRectF plot() const { return plotRect; }

signals:
    void reportChanged();
    void shapeChanged();
    void hoverDayChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;

private:
    struct Series {
        qint64 id;
        QString name;
        QVector<double> values;  // smoothed and scaled, visible days only
        QVector<qint64> raw;     // visible days only
    };
    void prepare();
    void setHoverDay(int day);

    QVariantMap data;
    QVector<Series> series;
    QRectF plotRect;
    qint64 firstDay = 0;   // first visible day (inclusive)
    int dayCount = 0;
    int dayUnderPointer = -1;
    int smooth = 0;
    bool logarithmic = false;
};
