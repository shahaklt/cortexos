#pragma once

#include <QColor>
#include <QFileSystemWatcher>
#include <QHash>
#include <QObject>
#include <QStringList>
#include <QVariant>
#include <QVector>

// Data palettes. Each palette is a twelve-stop remap of the same hue roles, so a folder keeps
// its role when the palette changes and only its value moves. Palettes never colour chrome.
class PaletteStore final : public QObject
{
    Q_OBJECT
    Q_PROPERTY(QStringList names READ names NOTIFY palettesChanged)
    Q_PROPERTY(QStringList roles READ roles CONSTANT)
    Q_PROPERTY(QString active READ active WRITE setActive NOTIFY activeChanged)
    Q_PROPERTY(QString preview READ preview WRITE setPreview NOTIFY activeChanged)
    Q_PROPERTY(QString effective READ effective NOTIFY activeChanged)
    Q_PROPERTY(int revision READ revision NOTIFY activeChanged)

public:
    static PaletteStore *instance();

    QStringList names() const { return order; }
    QStringList roles() const;
    QString active() const { return activeName; }
    void setActive(const QString &name);
    QString preview() const { return previewName; }
    void setPreview(const QString &name);
    QString effective() const { return previewName.isEmpty() ? activeName : previewName; }
    // Bumped on every reload or switch; QML bindings read it to re-evaluate colours.
    int revision() const { return revisionCounter; }

    Q_INVOKABLE QColor stop(const QString &palette, int role) const;
    Q_INVOKABLE QVariantList stops(const QString &palette) const;
    Q_INVOKABLE int roleFor(const QString &property, const QString &key) const;
    // Colour for a record property in the effective palette (or the named one).
    Q_INVOKABLE QColor colour(const QString &property, const QString &key, const QString &palette = {}) const;
    QString directory() const { return sourceDir; }
    // The user's own palettes, kept in the app data folder beside the shipped ones. A custom
    // palette cannot take a shipped name. Saving an existing custom name replaces it.
    Q_INVOKABLE bool isCustom(const QString &name) const { return customFiles.contains(name); }
    Q_INVOKABLE bool saveCustom(const QString &name, const QVariantList &stops);
    Q_INVOKABLE bool removeCustom(const QString &name);
    QString userDirectory() const { return userDir; }

signals:
    void palettesChanged();
    void activeChanged();

private:
    explicit PaletteStore(QObject *parent = nullptr);
    void reload();
    bool readPalette(const QString &path, QString &name, QVector<QColor> &colours) const;
    void watch();

    QHash<QString, QVector<QColor>> palettes;
    QStringList order;
    QString activeName;
    QString previewName;
    QString sourceDir;
    QString userDir;
    QHash<QString, QString> customFiles;
    QFileSystemWatcher watcher;
    int revisionCounter = 0;
};
