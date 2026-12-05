#pragma once

#include <QObject>
#include <QSet>
#include <QStringList>
#include <QVariant>

// App-global visualization state. Every viz reads the period and selection from here, so a
// selection made in one view filters every other view immediately.
//
// Selection keys are "<kind>:<id>", for example "entry:42", "folder:3", "project:7", "tag:thesis".
class VizState final : public QObject
{
    Q_OBJECT
    Q_PROPERTY(qint64 periodStart READ periodStart NOTIFY periodChanged)
    Q_PROPERTY(qint64 periodEnd READ periodEnd NOTIFY periodChanged)
    Q_PROPERTY(QString periodLabel READ periodLabel NOTIFY periodChanged)
    Q_PROPERTY(QStringList selection READ selection NOTIFY selectionChanged)
    Q_PROPERTY(bool hasSelection READ hasSelection NOTIFY selectionChanged)
    Q_PROPERTY(bool reducedMotion READ reducedMotion WRITE setReducedMotion NOTIFY reducedMotionChanged)
    Q_PROPERTY(QString filterSummary READ filterSummary NOTIFY summaryChanged)

public:
    static VizState *instance();

    qint64 periodStart() const { return start; }
    qint64 periodEnd() const { return end; }
    QString periodLabel() const;
    Q_INVOKABLE void setPeriod(qint64 start, qint64 end);
    // Named presets: "day", "week", "month", "quarter", "year", "all".
    Q_INVOKABLE void setPeriodPreset(const QString &preset);
    Q_INVOKABLE bool inPeriod(qint64 time) const { return time >= start && time < end; }

    QStringList selection() const { return selected; }
    bool hasSelection() const { return !selected.isEmpty(); }
    Q_INVOKABLE void select(const QString &key, bool additive);
    Q_INVOKABLE void selectMany(const QStringList &keys, bool additive);
    Q_INVOKABLE void clearSelection();
    Q_INVOKABLE bool isSelected(const QString &key) const { return selectedSet.contains(key); }
    // Ids of one kind in the selection, e.g. selectedIds("entry").
    Q_INVOKABLE QVariantList selectedIds(const QString &kind) const;
    bool selectionContains(const QString &kind, qint64 id) const;
    bool selectionHasKind(const QString &kind) const;

    bool reducedMotion() const { return motionReduced; }
    void setReducedMotion(bool reduced);

    // Mono footer line burned into exports: period plus any selection.
    QString filterSummary() const;

signals:
    void periodChanged();
    void selectionChanged();
    void reducedMotionChanged();
    void summaryChanged();

private:
    explicit VizState(QObject *parent = nullptr);
    void storeSelection(QStringList next);

    qint64 start = 0;
    qint64 end = 0;
    QString preset;
    QStringList selected;
    QSet<QString> selectedSet;
    bool motionReduced = false;
};
