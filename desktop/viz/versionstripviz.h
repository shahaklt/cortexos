#pragma once

#include "vizcanvas.h"

// Version strip for the detail panel: one mark per version along the entry's life, the original
// as a ring and each edit as a square, the chosen version selected. Also hosts the word diff the
// panel renders, so superseded text and corrections come from one place.
//
// versions: the backend's --note-history output, [{ version, editor, created_at, content }]
// where content is a UTF-8 byte array.
class VersionStripViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList versions READ versions WRITE setVersions NOTIFY versionsChanged)
    Q_PROPERTY(int chosen READ chosen WRITE setChosen NOTIFY chosenChanged)

public:
    explicit VersionStripViz(QQuickItem *parent = nullptr);
    QVariantList versions() const { return data; }
    void setVersions(const QVariantList &versions);
    int chosen() const { return chosenVersion; }
    void setChosen(int version);

    // Text of a version (content bytes decoded as UTF-8).
    Q_INVOKABLE QString textOf(int version) const;
    // Rich text for `after` against `before`: removed words struck through at 55% white, added
    // words white on black inverted to black on white. Everything else is escaped plain text.
    Q_INVOKABLE static QString diffHtml(const QString &before, const QString &after);

signals:
    void versionsChanged();
    void chosenChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    bool selectable(const QString &) const override { return false; }

private:
    QVariantList data;
    int chosenVersion = -1;
};
