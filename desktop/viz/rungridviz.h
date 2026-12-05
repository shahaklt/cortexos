#pragma once

#include "vizcanvas.h"

// Run grid: batch coverage for tagging runs and imports. 16 columns of 7 px squares per row:
// idle 9% white, normal 40%, highlight in the hue. Tooltip names the row and value.
//
// cells: [{ key: "entry:12", state: "idle" | "normal" | "highlight", label: "Entry 12 · accepted" }]
class RunGridViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList cells READ cells WRITE setCells NOTIFY cellsChanged)
    Q_PROPERTY(int columns READ columns WRITE setColumns NOTIFY cellsChanged)
    Q_PROPERTY(QString emptyText READ emptyText WRITE setEmptyText NOTIFY cellsChanged)
    Q_PROPERTY(qreal implicitGridHeight READ implicitGridHeight NOTIFY cellsChanged)
    Q_PROPERTY(QVariantMap counts READ counts NOTIFY cellsChanged)

public:
    using VizCanvas::VizCanvas;
    QVariantList cells() const { return data; }
    void setCells(const QVariantList &cells);
    int columns() const { return columnCount; }
    void setColumns(int columns);
    QString emptyText() const { return empty; }
    void setEmptyText(const QString &text);
    qreal implicitGridHeight() const;
    QVariantMap counts() const;

signals:
    void cellsChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;

private:
    static constexpr qreal cell = 7;
    static constexpr qreal gap = 3;
    QVariantList data;
    QString empty = tr("No batch has run yet");
    int columnCount = 16;
};
