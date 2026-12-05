#pragma once

#include "vizcanvas.h"

#include <QSet>

// Review list: one row per proposal, newest first. A row is a hue dot, the proposed tag or
// folder, the verdict, and a tick/cross pair while pending. Source quotes expand under the row.
// Rows stagger in 380 ms apart. The list never writes: it emits decide(action, ids), and the
// owner sends that through the existing review API, so MCP review_decide stays the single write
// path. Ctrl/Cmd+Z emits decide("undo", ...) for the last batch.
//
// items: the backend's --review-list output, [{ id, entry_id, run_id, kind, value, model, confidence, accepted, evidence }]
class ReviewListViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList items READ items WRITE setItems NOTIFY itemsChanged)
    Q_PROPERTY(int pendingCount READ pendingCount NOTIFY itemsChanged)
    Q_PROPERTY(bool canUndo READ canUndo NOTIFY undoChanged)

public:
    explicit ReviewListViz(QQuickItem *parent = nullptr);
    QVariantList items() const { return data; }
    void setItems(const QVariantList &items);
    int pendingCount() const;
    bool canUndo() const { return !history.isEmpty(); }
    Q_INVOKABLE void toggleQuote(qint64 id);
    // Bulk actions over the rows selected in this list (Shift-click to add rows).
    Q_INVOKABLE void decideSelected(const QString &action);
    Q_INVOKABLE void undo();

signals:
    void itemsChanged();
    void undoChanged();
    void decide(const QString &action, const QVariantList &ids);
    void entryRequested(qint64 entry);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    bool selectable(const QString &key) const override;
    bool animating() const override;
    void advance(float seconds) override;
    void keyPressEvent(QKeyEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;

private:
    void send(const QString &action, const QVariantList &ids);

    QVariantList data;
    QSet<qint64> expanded;
    QVector<QVariantList> history;   // batches of ids, most recent last
    QVector<qreal> rowTops;
    qreal scroll = 0;
    float revealClock = 0;           // seconds since the items arrived
};
