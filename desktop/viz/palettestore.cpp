#include "palettestore.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSettings>
#include <QTimer>

namespace {
const QStringList roleNames{
    QStringLiteral("red"), QStringLiteral("coral"), QStringLiteral("orange"), QStringLiteral("yellow"),
    QStringLiteral("mint"), QStringLiteral("mintgreen"), QStringLiteral("teal"), QStringLiteral("blue"),
    QStringLiteral("navy"), QStringLiteral("violet"), QStringLiteral("pink"), QStringLiteral("magenta"),
};
const QStringList shippedOrder{
    QStringLiteral("Default"), QStringLiteral("Lava"), QStringLiteral("Ocean"), QStringLiteral("Forest"),
    QStringLiteral("Aurora"), QStringLiteral("Mono"), QStringLiteral("Sunset"),
    // Clear is ordered for colour-blind readers; the rest are themes.
    QStringLiteral("Clear"), QStringLiteral("Neon"), QStringLiteral("Dusk"), QStringLiteral("Ember"),
    QStringLiteral("Glacier"), QStringLiteral("Tide"), QStringLiteral("Moss"), QStringLiteral("Candy"),
};

quint64 mix(quint64 value)
{
    value ^= value >> 33;
    value *= 0xff51afd7ed558ccdULL;
    value ^= value >> 33;
    value *= 0xc4ceb9fe1a85ec53ULL;
    value ^= value >> 33;
    return value;
}

QString findDirectory()
{
    const auto override = qEnvironmentVariable("CORTEXOS_PALETTE_DIR");
    if (!override.isEmpty() && QDir(override).exists())
        return override;
    const QDir app(QCoreApplication::applicationDirPath());
    for (const auto &candidate : {app.filePath(QStringLiteral("palettes")),
                                  app.filePath(QStringLiteral("../share/cortexos/palettes")),
                                  app.filePath(QStringLiteral("../Resources/palettes"))}) {
        if (QDir(candidate).exists())
            return QDir::cleanPath(candidate);
    }
    return QStringLiteral(":/palettes");
}
}

PaletteStore *PaletteStore::instance()
{
    static PaletteStore *store = new PaletteStore(QCoreApplication::instance());
    return store;
}

PaletteStore::PaletteStore(QObject *parent)
    : QObject(parent)
{
    activeName = QSettings().value(QStringLiteral("CanvasShell/dataPalette"), QStringLiteral("Default")).toString();
    sourceDir = findDirectory();
    reload();
    // Editors often replace files rather than write in place, so re-arm the watch after each event.
    const auto changed = [this] { QTimer::singleShot(120, this, [this] { reload(); watch(); }); };
    connect(&watcher, &QFileSystemWatcher::fileChanged, this, changed);
    connect(&watcher, &QFileSystemWatcher::directoryChanged, this, changed);
    watch();
}

void PaletteStore::watch()
{
    if (sourceDir.startsWith(QLatin1Char(':')))
        return;
    if (!watcher.files().isEmpty())
        watcher.removePaths(watcher.files());
    if (watcher.directories().isEmpty())
        watcher.addPath(sourceDir);
    const QDir dir(sourceDir);
    for (const auto &file : dir.entryList({QStringLiteral("*.json")}, QDir::Files))
        watcher.addPath(dir.filePath(file));
}

void PaletteStore::reload()
{
    QHash<QString, QVector<QColor>> loaded;
    QStringList names;
    const QDir dir(sourceDir);
    for (const auto &file : dir.entryList({QStringLiteral("*.json")}, QDir::Files, QDir::Name)) {
        QFile handle(dir.filePath(file));
        if (!handle.open(QIODevice::ReadOnly))
            continue;
        const auto object = QJsonDocument::fromJson(handle.readAll()).object();
        const auto name = object.value(QStringLiteral("name")).toString();
        const auto stops = object.value(QStringLiteral("stops")).toArray();
        if (name.isEmpty() || stops.size() != roleNames.size())
            continue;
        QVector<QColor> colours;
        for (const auto &stop : stops) {
            const QColor colour(stop.toString());
            if (!colour.isValid())
                break;
            colours.append(colour);
        }
        if (colours.size() != roleNames.size())
            continue;
        loaded.insert(name, colours);
        names.append(name);
    }
    // A half-written file must never blank the record: keep the last good set if a reload fails.
    if (loaded.isEmpty() && !palettes.isEmpty())
        return;
    std::sort(names.begin(), names.end(), [](const QString &a, const QString &b) {
        const auto ia = shippedOrder.indexOf(a), ib = shippedOrder.indexOf(b);
        if (ia >= 0 || ib >= 0)
            return ia >= 0 && (ib < 0 || ia < ib);
        return a < b;
    });
    palettes = loaded;
    order = names;
    ++revisionCounter;
    emit palettesChanged();
    emit activeChanged();
}

QStringList PaletteStore::roles() const
{
    return roleNames;
}

void PaletteStore::setActive(const QString &name)
{
    if (name == activeName && previewName.isEmpty())
        return;
    activeName = name;
    previewName.clear();
    QSettings().setValue(QStringLiteral("CanvasShell/dataPalette"), name);
    ++revisionCounter;
    emit activeChanged();
}

void PaletteStore::setPreview(const QString &name)
{
    if (name == previewName)
        return;
    previewName = name;
    ++revisionCounter;
    emit activeChanged();
}

QColor PaletteStore::stop(const QString &palette, int role) const
{
    auto found = palettes.constFind(palette);
    if (found == palettes.constEnd())
        found = palettes.constFind(QStringLiteral("Default"));
    if (found == palettes.constEnd() || found->isEmpty())
        return QColor(Qt::white);
    const auto count = int(found->size());
    return found->at(((role % count) + count) % count);
}

QVariantList PaletteStore::stops(const QString &palette) const
{
    QVariantList result;
    for (int role = 0; role < roleNames.size(); ++role)
        result.append(stop(palette.isEmpty() ? effective() : palette, role));
    return result;
}

int PaletteStore::roleFor(const QString &, const QString &key) const
{
    // Numeric ids (folders, projects, tags) step five roles at a time: five is coprime with
    // twelve, so the first twelve ids get twelve different roles and consecutive ids sit far
    // apart on the wheel instead of colliding by chance.
    bool numeric = false;
    const auto id = key.toLongLong(&numeric);
    if (numeric && id > 0)
        return int(((id - 1) * 5) % roleNames.size());
    // Other keys hash UTF-8 explicitly so roles stay stable across Qt versions and processes.
    quint64 seed = 14695981039346656037ULL;
    for (unsigned char byte : key.toUtf8())
        seed = (seed ^ byte) * 1099511628211ULL;
    return int(mix(seed) % quint64(roleNames.size()));
}

QColor PaletteStore::colour(const QString &property, const QString &key, const QString &palette) const
{
    // Unattributed records have no role; they read as white and callers set the alpha.
    if (key.isEmpty() || ((property == QStringLiteral("folder") || property == QStringLiteral("project"))
                          && key.toLongLong() <= 0))
        return QColor(Qt::white);
    return stop(palette.isEmpty() ? effective() : palette, roleFor(property, key));
}
