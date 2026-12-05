#pragma once

#include "vizcanvas.h"

// Table builder plot. Two axes from the backend's table cells; six modes share palettes:
//   grid    gapped squares          heat   gapless cells
//   dot     circles by sqrt share   bar    a bar per cell
//   stacked one column per x        list   rows by count
// Cell fill is the role hue at opacity .1 + .9 * (value / max). Column and row headers stay put
// while the body scrolls under them (wheel; Shift+wheel scrolls sideways). Clicking a cell emits
// cellActivated so the owner can open its entries in the detail drawer.
//
// cells: [{ x_key, x_label, y_key, y_label, count }]
class TableViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList cells READ cells WRITE setCells NOTIFY cellsChanged)
    Q_PROPERTY(QString mode READ mode WRITE setMode NOTIFY cellsChanged)
    Q_PROPERTY(QString xProperty READ xProperty WRITE setXProperty NOTIFY cellsChanged)
    Q_PROPERTY(QString yProperty READ yProperty WRITE setYProperty NOTIFY cellsChanged)
    Q_PROPERTY(QRectF body READ body NOTIFY cellsChanged)

public:
    explicit TableViz(QQuickItem *parent = nullptr);
    QVariantList cells() const { return data; }
    void setCells(const QVariantList &cells);
    QString mode() const { return chart; }
    void setMode(const QString &mode);
    QString xProperty() const { return xName; }
    void setXProperty(const QString &value);
    QString yProperty() const { return yName; }
    void setYProperty(const QString &value);
    QRectF body() const { return bodyRect; }

signals:
    void cellsChanged();
    void cellActivated(const QString &xKey, const QString &yKey, const QString &label);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    void wheelEvent(QWheelEvent *event) override;

private:
    struct Axis {
        QStringList keys;
        QStringList labels;
    };
    void index();
    QColor cellColour(const QString &yKey) const;

    QVariantList data;
    QString chart = QStringLiteral("grid");
    QString xName = QStringLiteral("time");
    QString yName = QStringLiteral("folder");
    Axis xs;
    Axis ys;
    QHash<QPair<int, int>, qint64> counts;
    QRectF bodyRect;
    qreal scrollX = 0;
    qreal scrollY = 0;
};
