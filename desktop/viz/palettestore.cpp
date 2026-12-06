#include "palettestore.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QRegularExpression>
#include <QSaveFile>
#include <QSettings>
#include <QStandardPaths>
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
    const auto override = qEnvironmentVariable("CORTEXOS_USER_PALETTE_DIR");
    userDir = !override.isEmpty() ? override
        : QDir(QStandardPaths::writableLocation(QStandardPaths::AppDataLocation)).filePath(QStringLiteral("palettes"));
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
    if (!watcher.directories().contains(sourceDir))
        watcher.addPath(sourceDir);
    if (QDir(userDir).exists() && !watcher.directories().contains(userDir))
        watcher.addPath(userDir);
    const QDir dir(sourceDir);
    for (const auto &file : dir.entryList({QStringLiteral("*.json")}, QDir::Files))
        watcher.addPath(dir.filePath(file));
}

bool PaletteStore::readPalette(const QString &path, QString &name, QVector<QColor> &colours) const
{
    QFile handle(path);
    if (!handle.open(QIODevice::ReadOnly) || handle.size() > 64 * 1024)
        return false;
    const auto object = QJsonDocument::fromJson(handle.readAll()).object();
    name = object.value(QStringLiteral("name")).toString().trimmed();
    const auto stops = object.value(QStringLiteral("stops")).toArray();
    if (name.isEmpty() || name.size() > 40 || stops.size() != roleNames.size())
        return false;
    colours.clear();
    for (const auto &stop : stops) {
        const QColor colour(stop.toString());
        if (!colour.isValid())
            return false;
        colours.append(colour);
    }
    return true;
}

void PaletteStore::reload()
{
    QHash<QString, QVector<QColor>> loaded;
    QStringList names;
    QHash<QString, QString> custom;
    const QDir dir(sourceDir);
    for (const auto &file : dir.entryList({QStringLiteral("*.json")}, QDir::Files, QDir::Name)) {
        QString name;
        QVector<QColor> colours;
        if (!readPalette(dir.filePath(file), name, colours))
            continue;
        loaded.insert(name, colours);
        names.append(name);
    }
    // The user's palettes come after the shipped ones and never replace one.
    const QDir own(userDir);
    for (const auto &file : own.entryList({QStringLiteral("*.json")}, QDir::Files, QDir::Name)) {
        QString name;
        QVector<QColor> colours;
        if (!readPalette(own.filePath(file), name, colours) || loaded.contains(name))
            continue;
        loaded.insert(name, colours);
        names.append(name);
        custom.insert(name, own.filePath(file));
    }
    // A half-written file must never blank the record: keep the last good set if a reload fails.
    if (loaded.isEmpty() && !palettes.isEmpty())
        return;
    std::sort(names.begin(), names.end(), [](const QString &a, const QString &b) {
        const auto ia = shippedOrder.indexOf(a), ib = shippedOrder.indexOf(b);
        if (ia >= 0 || ib >= 0)
            return ia >= 0 && (ib < 0 || ia < ib);
        return a.compare(b, Qt::CaseInsensitive) < 0;
    });
    palettes = loaded;
    order = names;
    customFiles = custom;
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

bool PaletteStore::saveCustom(const QString &rawName, const QVariantList &stops)
{
    const auto name = rawName.trimmed();
    if (name.isEmpty() || name.size() > 40 || stops.size() != roleNames.size()
        || (palettes.contains(name) && !customFiles.contains(name)))
        return false;
    QJsonArray hex;
    for (const auto &stop : stops) {
        const QColor colour(stop.toString());
        if (!colour.isValid())
            return false;
        hex.append(colour.name(QColor::HexRgb));
    }
    if (!QDir().mkpath(userDir))
        return false;
    auto path = customFiles.value(name);
    if (path.isEmpty()) {
        auto stem = name.toLower();
        stem.replace(QRegularExpression(QStringLiteral("[^a-z0-9]+")), QStringLiteral("-"));
        stem = QStringLiteral("custom-") + stem.left(32);
        path = QDir(userDir).filePath(stem + QStringLiteral(".json"));
        for (int n = 2; QFile::exists(path); ++n)
            path = QDir(userDir).filePath(stem + QStringLiteral("-%1.json").arg(n));
    }
    QSaveFile file(path);
    if (!file.open(QIODevice::WriteOnly))
        return false;
    const QJsonObject object{{QStringLiteral("name"), name},
                             {QStringLiteral("roles"), QJsonArray::fromStringList(roleNames)},
                             {QStringLiteral("stops"), hex}};
    file.write(QJsonDocument(object).toJson());
    if (!file.commit())
        return false;
    reload();
    watch();
    return true;
}

bool PaletteStore::removeCustom(const QString &name)
{
    const auto path = customFiles.value(name);
    if (path.isEmpty() || !QFile::remove(path))
        return false;
    if (activeName == name)
        setActive(QStringLiteral("Default"));
    if (previewName == name)
        setPreview(QString());
    reload();
    watch();
    return true;
}
