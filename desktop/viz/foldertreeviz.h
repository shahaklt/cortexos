#pragma once

#include "vizcanvas.h"

#include <QSet>

// Folder tree: collapsible rows, a 3 px hue edge per folder, a mono count, Inbox pinned at the
// top with its count in the viz hue. Entries can be dragged onto a folder row; the tree only
// emits fileRequested, the owner performs the write through the existing filing path.
//
// folders: [{ id, name, parent_id }]   entries: [{ id, title, folder_id }]
class FolderTreeViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList folders READ folders WRITE setFolders NOTIFY treeChanged)
    Q_PROPERTY(QVariantList entries READ entries WRITE setEntries NOTIFY treeChanged)
    Q_PROPERTY(qreal rowHeight READ rowHeight WRITE setRowHeight NOTIFY treeChanged)
    Q_PROPERTY(bool dragging READ dragging NOTIFY dragChanged)
    Q_PROPERTY(QString dragLabel READ dragLabel NOTIFY dragChanged)
    Q_PROPERTY(QPointF dragPoint READ dragPoint NOTIFY dragChanged)
    Q_PROPERTY(qreal dropRowY READ dropRowY NOTIFY dragChanged)

public:
    explicit FolderTreeViz(QQuickItem *parent = nullptr);
    QVariantList folders() const { return folderData; }
    void setFolders(const QVariantList &folders);
    QVariantList entries() const { return entryData; }
    void setEntries(const QVariantList &entries);
    qreal rowHeight() const { return pitch; }
    void setRowHeight(qreal height);
    bool dragging() const { return dragEntry > 0 && dragMoved; }
    QString dragLabel() const { return dragText; }
    QPointF dragPoint() const { return dragAt; }
    qreal dropRowY() const { return dropY; }
    Q_INVOKABLE void toggle(qint64 folder);
    Q_INVOKABLE void expandAll(bool expanded);

signals:
    void treeChanged();
    void dragChanged();
    void folderChosen(qint64 folder, const QString &name);
    void entryChosen(qint64 entry);
    void fileRequested(qint64 entry, qint64 folder);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

private:
    struct Row {
        qint64 id;          // folder id (0 = Inbox) or entry id
        QString name;
        int depth;
        bool entry;
        int count;          // entries directly in the folder
        bool expandable;
    };
    QVector<Row> layoutRows() const;
    int rowAt(qreal y) const;

    QVariantList folderData;
    QVariantList entryData;
    QSet<qint64> open;
    QVector<Row> rows;
    qreal pitch = 24;
    qreal scroll = 0;
    qint64 dragEntry = 0;
    bool dragMoved = false;
    QString dragText;
    QPointF dragAt;
    QPointF pressPoint;
    qreal dropY = -1;
};
