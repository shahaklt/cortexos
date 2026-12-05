#include "vizstate.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QLocale>
#include <QSettings>

VizState *VizState::instance()
{
    static VizState *state = new VizState(QCoreApplication::instance());
    return state;
}

VizState::VizState(QObject *parent)
    : QObject(parent)
{
    QSettings settings;
    motionReduced = settings.value(QStringLiteral("Viz/reducedMotion"), false).toBool();
    setPeriodPreset(settings.value(QStringLiteral("Viz/periodPreset"), QStringLiteral("week")).toString());
}

QString VizState::periodLabel() const
{
    if (preset == QStringLiteral("all"))
        return tr("All time");
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    const auto from = QDateTime::fromSecsSinceEpoch(start).date();
    const auto to = QDateTime::fromSecsSinceEpoch(end - 1).date();
    if (from == to)
        return locale.toString(from, QStringLiteral("d MMM yyyy"));
    return locale.toString(from, QStringLiteral("d MMM")) + QStringLiteral(" – ")
        + locale.toString(to, QStringLiteral("d MMM yyyy"));
}

void VizState::setPeriod(qint64 nextStart, qint64 nextEnd)
{
    if (nextEnd <= nextStart)
        std::swap(nextStart, nextEnd);
    if (nextEnd == nextStart)
        nextEnd = nextStart + 60;
    if (nextStart == start && nextEnd == end && preset.isEmpty())
        return;
    start = nextStart;
    end = nextEnd;
    preset.clear();
    emit periodChanged();
    emit summaryChanged();
}

void VizState::setPeriodPreset(const QString &name)
{
    const auto today = QDate::currentDate();
    const auto tomorrow = today.addDays(1).startOfDay().toSecsSinceEpoch();
    qint64 from = 0;
    if (name == QStringLiteral("day"))
        from = today.startOfDay().toSecsSinceEpoch();
    else if (name == QStringLiteral("month"))
        from = today.addDays(-29).startOfDay().toSecsSinceEpoch();
    else if (name == QStringLiteral("quarter"))
        from = today.addDays(-89).startOfDay().toSecsSinceEpoch();
    else if (name == QStringLiteral("year"))
        from = today.addDays(-364).startOfDay().toSecsSinceEpoch();
    else if (name == QStringLiteral("all"))
        from = 0;
    else
        from = today.addDays(-6).startOfDay().toSecsSinceEpoch();
    preset = name == QStringLiteral("day") || name == QStringLiteral("month") || name == QStringLiteral("quarter")
            || name == QStringLiteral("year") || name == QStringLiteral("all") ? name : QStringLiteral("week");
    start = from;
    end = tomorrow;
    QSettings().setValue(QStringLiteral("Viz/periodPreset"), preset);
    emit periodChanged();
    emit summaryChanged();
}

void VizState::storeSelection(QStringList next)
{
    next.removeDuplicates();
    if (next == selected)
        return;
    selected = next;
    selectedSet = QSet<QString>(selected.cbegin(), selected.cend());
    emit selectionChanged();
    emit summaryChanged();
}

void VizState::select(const QString &key, bool additive)
{
    if (key.isEmpty())
        return;
    if (!additive) {
        storeSelection({key});
        return;
    }
    auto next = selected;
    // Shift-clicking a selected mark removes it, so additive selection can also be trimmed.
    if (selectedSet.contains(key))
        next.removeAll(key);
    else
        next.append(key);
    storeSelection(next);
}

void VizState::selectMany(const QStringList &keys, bool additive)
{
    storeSelection(additive ? selected + keys : keys);
}

void VizState::clearSelection()
{
    storeSelection({});
}

QVariantList VizState::selectedIds(const QString &kind) const
{
    QVariantList ids;
    const auto prefix = kind + QLatin1Char(':');
    for (const auto &key : selected) {
        if (key.startsWith(prefix))
            ids.append(key.mid(prefix.size()).toLongLong());
    }
    return ids;
}

bool VizState::selectionContains(const QString &kind, qint64 id) const
{
    return selectedSet.contains(kind + QLatin1Char(':') + QString::number(id));
}

bool VizState::selectionHasKind(const QString &kind) const
{
    const auto prefix = kind + QLatin1Char(':');
    return std::any_of(selected.cbegin(), selected.cend(), [&](const QString &key) { return key.startsWith(prefix); });
}

void VizState::setReducedMotion(bool reduced)
{
    if (reduced == motionReduced)
        return;
    motionReduced = reduced;
    QSettings().setValue(QStringLiteral("Viz/reducedMotion"), reduced);
    emit reducedMotionChanged();
}

QString VizState::filterSummary() const
{
    auto summary = periodLabel().toUpper();
    if (!selected.isEmpty())
        summary += QStringLiteral("  ·  ") + tr("%n SELECTED", nullptr, int(selected.size()));
    return summary;
}
