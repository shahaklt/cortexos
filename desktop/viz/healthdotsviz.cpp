#include "healthdotsviz.h"

#include "palettestore.h"
#include "vizstate.h"

HealthDotsViz::HealthDotsViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    // Dots open settings; they never join the global selection.
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool) {
        VizState::instance()->clearSelection();
        emit opened(key.section(QLatin1Char(':'), 1));
    });
}

void HealthDotsViz::setChecks(const QVariantList &checks)
{
    data = checks;
    emit checksChanged();
    invalidate();
}

void HealthDotsViz::setVertical(bool value)
{
    if (value == stacked)
        return;
    stacked = value;
    emit checksChanged();
    invalidate();
}

void HealthDotsViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    static const QStringList order{QStringLiteral("encryption"), QStringLiteral("backup"), QStringLiteral("indexing")};
    static const QHash<QString, QString> names{
        {QStringLiteral("encryption"), tr("Encryption")},
        {QStringLiteral("backup"), tr("Backup")},
        {QStringLiteral("indexing"), tr("Indexing")},
    };
    QHash<QString, QVariantMap> byId;
    for (const auto &value : data) {
        const auto check = value.toMap();
        byId.insert(check.value(QStringLiteral("id")).toString(), check);
    }
    auto *store = PaletteStore::instance();
    const auto red = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("red"))));
    const qreal step = 14;
    for (int index = 0; index < order.size(); ++index) {
        const auto &id = order.at(index);
        const auto check = byId.value(id);
        // Unknown checks read as attention, never as good.
        const auto state = check.value(QStringLiteral("state"), QStringLiteral("attention")).toString();
        Mark dot;
        dot.width = dot.height = 7;
        dot.x = float(stacked ? 3.5 : 3.5 + index * step);
        dot.y = float(stacked ? 3.5 + index * step : 3.5);
        dot.id = float(keys.size());
        if (state == QStringLiteral("good")) {
            dot.shape = Circle;
        } else if (state == QStringLiteral("failing")) {
            dot.shape = Circle;
            paint(dot, red);
        } else {
            dot.shape = Ring;
            dot.stroke = 1;
        }
        out.append(dot);
        keys.append(QStringLiteral("health:") + id);
        const auto detail = check.value(QStringLiteral("detail")).toString();
        tips.append(names.value(id) + QStringLiteral("  ·  ") + (detail.isEmpty() ? state : detail));
    }
    setStatus(QStringLiteral("ready"));
}
