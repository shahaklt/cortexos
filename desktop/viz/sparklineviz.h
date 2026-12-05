#pragma once

#include "vizcanvas.h"

// Sparkline: a 1 px line in the hue with a 2 px end cap on the latest value. Values are evenly
// spaced; an empty series keeps a 22% baseline.
class SparklineViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList values READ values WRITE setValues NOTIFY valuesChanged)
    Q_PROPERTY(QStringList tipLabels READ tipLabels WRITE setTipLabels NOTIFY valuesChanged)
    Q_PROPERTY(QString seriesKey READ seriesKey WRITE setSeriesKey NOTIFY valuesChanged)

public:
    using VizCanvas::VizCanvas;
    QVariantList values() const { return data; }
    void setValues(const QVariantList &values);
    QStringList tipLabels() const { return labels; }
    void setTipLabels(const QStringList &labels);
    QString seriesKey() const { return key; }
    void setSeriesKey(const QString &value);

signals:
    void valuesChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;

private:
    QVariantList data;
    QStringList labels;
    QString key;
};
