#pragma once

#include "vizcanvas.h"

// Bars: label, 6 px track at 12%, fill in the hue, tabular value right-aligned.
// A highlighted row swaps to mint and bolds.
//
// rows: [{ key: "folder:3", label: "Thesis", value: 42, highlight: false, display: "42" }]
class BarsViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList rows READ rows WRITE setRows NOTIFY rowsChanged)
    Q_PROPERTY(qreal labelWidth READ labelWidth WRITE setLabelWidth NOTIFY rowsChanged)
    Q_PROPERTY(qreal rowHeight READ rowHeight WRITE setRowHeight NOTIFY rowsChanged)
    Q_PROPERTY(QString emptyText READ emptyText WRITE setEmptyText NOTIFY rowsChanged)

public:
    using VizCanvas::VizCanvas;
    QVariantList rows() const { return data; }
    void setRows(const QVariantList &rows);
    qreal labelWidth() const { return labelColumn; }
    void setLabelWidth(qreal width);
    qreal rowHeight() const { return pitch; }
    void setRowHeight(qreal height);
    QString emptyText() const { return empty; }
    void setEmptyText(const QString &text);

signals:
    void rowsChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;

private:
    QVariantList data;
    QString empty = tr("No values in this period");
    qreal labelColumn = 132;
    qreal pitch = 24;
};
