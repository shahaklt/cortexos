#include "atlas/atlasview.h"
#include "platform/dailyhotkey.h"
#include <QDateTime>
#include <QFileInfo>
#include <QSettings>
#include <QtWebEngineQuick/qtwebenginequickglobal.h>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonArray>
#include <QJsonObject>
#include <QJsonParseError>
#include <QJsonValue>
#include <QProcess>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QVariant>
#include <QTimer>
#include <QUrl>
#include <QWindow>
#ifdef Q_OS_LINUX
#include "platform/portalhotkey.h"
#endif
#include <QDebug>

class RecordBackend final : public QObject
{
    Q_OBJECT
    Q_PROPERTY(QString vaultPath READ vaultPath NOTIFY vaultChanged)
    Q_PROPERTY(QString vaultStatus READ vaultStatus NOTIFY vaultChanged)
    Q_PROPERTY(bool globalDailyShortcut READ globalDailyShortcut NOTIFY globalDailyShortcutChanged)

public:
    RecordBackend(QString executable, QString database)
        : executable(std::move(executable)), database(std::move(database)) {
        connect(&maintenanceTimer, &QTimer::timeout, this, &RecordBackend::maintain);
        maintenanceTimer.start(60000);
        QTimer::singleShot(0, this, &RecordBackend::maintain);
        vaultKey = QStringLiteral("vaults/") + QFileInfo(this->database).absoluteFilePath();
        connect(&vaultWatcher, &QProcess::readyReadStandardOutput, this, [this] {
            while (vaultWatcher.canReadLine()) {
                const auto report = QJsonDocument::fromJson(vaultWatcher.readLine()).object();
                if (!report.contains(QStringLiteral("created")))
                    continue;
                vaultMessage = tr("Watching Markdown files");
                emit vaultChanged();
                emit vaultUpdated();
            }
        });
        connect(&vaultWatcher, qOverload<int, QProcess::ExitStatus>(&QProcess::finished),
                this, [this] {
            if (vaultRoot.isEmpty())
                return;
            const auto details = QString::fromUtf8(vaultWatcher.readAllStandardError()).trimmed();
            vaultMessage = details.isEmpty() ? tr("Vault watcher stopped.") : details;
            emit vaultChanged();
        });
        connect(&vaultWatcher, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart) {
                vaultMessage = vaultWatcher.errorString();
                emit vaultChanged();
            }
        });
        QTimer::singleShot(0, this, [this] {
            const auto saved = QSettings().value(vaultKey).toString();
            if (!saved.isEmpty())
                selectVault(QUrl::fromLocalFile(saved));
        });
    }

    ~RecordBackend() override {
        if (vaultWatcher.state() != QProcess::NotRunning) {
            vaultWatcher.kill();
            vaultWatcher.waitForFinished();
        }
    }

    QString vaultPath() const { return vaultRoot; }
    QString vaultStatus() const { return vaultMessage; }
    bool globalDailyShortcut() const { return dailyShortcutRegistered; }
    void setGlobalDailyShortcut(bool registered) {
        if (dailyShortcutRegistered == registered)
            return;
        dailyShortcutRegistered = registered;
        emit globalDailyShortcutChanged();
    }

    Q_INVOKABLE void selectVault(const QUrl &folder) {
        if (!folder.isEmpty() && !folder.isLocalFile())
            return;
        vaultRoot.clear();
        if (vaultWatcher.state() != QProcess::NotRunning) {
            vaultWatcher.kill();
            vaultWatcher.waitForFinished();
        }
        vaultRoot = folder.toLocalFile();
        QSettings().setValue(vaultKey, vaultRoot);
        vaultMessage = vaultRoot.isEmpty() ? QString() : tr("Opening vault…");
        emit vaultChanged();
        if (!vaultRoot.isEmpty())
            vaultWatcher.start(executable, {database, "--watch-vault", vaultRoot});
    }

    Q_INVOKABLE void day(int offset) {
        const auto date = QDate::currentDate().addDays(offset);
        const auto start = date.startOfDay().toSecsSinceEpoch();
        const auto end = date.addDays(1).startOfDay().toSecsSinceEpoch();
        run({"--day-ribbon", QString::number(start), QString::number(end)}, false);
    }

    Q_INVOKABLE void moment(double timestamp) {
        run({"--moment-at", QString::number(qint64(timestamp))}, true, qint64(timestamp));
    }

    Q_INVOKABLE void pinMoment(double timestamp) {
        if (pinProcess.state() != QProcess::NotRunning)
            return;
        pinProcess.disconnect(this);
        const auto time = qint64(timestamp);
        connect(&pinProcess, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, time](int code, QProcess::ExitStatus status) {
            const auto result = QJsonDocument::fromJson(pinProcess.readAllStandardOutput()).object();
            const bool pinned = code == 0 && status == QProcess::NormalExit &&
                result.value(QStringLiteral("entry_id")).isDouble();
            emit momentPinned(time, pinned);
        });
        connect(&pinProcess, &QProcess::errorOccurred, this, [this, time](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit momentPinned(time, false);
        });
        pinProcess.start(executable, {database, "--promote-moment", QString::number(time)});
    }

    Q_INVOKABLE void captureStatus(int action, const QString &source) {
        if (captureProcess.state() != QProcess::NotRunning)
            return;
        captureProcess.disconnect(this);
        connect(&captureProcess, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this](int code, QProcess::ExitStatus status) {
            const auto report = QJsonDocument::fromJson(captureProcess.readAllStandardOutput());
            if (code == 0 && status == QProcess::NormalExit && report.isObject())
                emit captureReady(report.toVariant());
            else
                emit queryFailed(tr("Could not read capture status."));
        });
        connect(&captureProcess, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit queryFailed(captureProcess.errorString());
        });
        const auto flag = action == 1 ? "--capture-pause" : action == 2 ? "--capture-resume" : "--capture-status";
        QStringList arguments{database, flag};
        if (!source.isEmpty())
            arguments.append(source);
        captureProcess.start(executable, arguments);
    }

    Q_INVOKABLE void discardRecentCapture(int minutes) {
        if (panicProcess.state() != QProcess::NotRunning)
            return;
        panicProcess.disconnect(this);
        connect(&panicProcess, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this](int code, QProcess::ExitStatus status) {
            const auto output = QJsonDocument::fromJson(panicProcess.readAllStandardOutput());
            if (code == 0 && status == QProcess::NormalExit && output.isObject())
                emit captureDiscarded(output.toVariant());
            else
                emit queryFailed(tr("Could not discard recent capture."));
        });
        connect(&panicProcess, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit queryFailed(panicProcess.errorString());
        });
        panicProcess.start(executable, {database, "--discard-capture-window", QString::number(minutes)});
    }

    Q_INVOKABLE void loadBrainPoints() {
        canvasQuery(pointsProcess, {"--brain-points"}, [this](const QJsonDocument &document) {
            emit brainPointsReady(document.toVariant().toList());
        });
    }

    Q_INVOKABLE void loadSpineRungs(qint64 start, qint64 end) {
        canvasQuery(rungsProcess, {"--spine-rungs", QString::number(start), QString::number(end)},
                    [this, start](const QJsonDocument &document) {
            emit spineRungsReady(start, document.toVariant().toList());
        });
    }

    Q_INVOKABLE void loadCanvasLinks() {
        canvasQuery(linksProcess, {"--canvas-links"}, [this](const QJsonDocument &document) {
            emit canvasLinksReady(document.toVariant().toList());
        });
    }

    Q_INVOKABLE void loadCanvasEntry(qint64 id) {
        canvasQuery(entryProcess, {"--canvas-entry", QString::number(id)},
                    [this, id](const QJsonDocument &document) {
            emit canvasEntryReady(id, document.toVariant());
        });
    }

    Q_INVOKABLE void loadCanvasPreview(qint64 id) {
        canvasQuery(previewProcess, {"--canvas-preview", QString::number(id)},
                    [this, id](const QJsonDocument &document) {
            emit canvasPreviewReady(id, document.toVariant());
        });
    }

    Q_INVOKABLE void saveNote(qint64 id, qint64 base, const QString &content) {
        writeRevision(id, { "--note-edit", QString::number(id), QString::number(base), "user" },
                      content.toUtf8());
    }

    Q_INVOKABLE void restoreNote(qint64 id, qint64 base, qint64 revision) {
        writeRevision(id, { "--note-restore", QString::number(id), QString::number(base),
                            "user", QString::number(revision) }, {});
    }

    Q_INVOKABLE void openDailyNote(qint64 id) {
        if (dailyNoteProcess.state() != QProcess::NotRunning || (!id && vaultRoot.isEmpty()))
            return;
        const auto date = QDate::currentDate().toString(Qt::ISODate);
        const auto arguments = id ? QStringList{"--daily-note", QString::number(id), date}
                                  : QStringList{"--vault-daily-note", vaultRoot, date};
        canvasQuery(dailyNoteProcess, arguments,
                    [this](const QJsonDocument &document) {
            const auto note = document.object().value(QStringLiteral("id")).toInteger();
            if (note > 0)
                emit dailyNoteReady(note);
        });
    }

    Q_INVOKABLE void createWikiNote(qint64 id, const QString &target) {
        if (wikiCreateProcess.state() != QProcess::NotRunning)
            return;
        canvasQuery(wikiCreateProcess, {"--create-wiki-note", QString::number(id), target},
                    [this, id, target](const QJsonDocument &) {
            emit wikiNoteCreated(id, target);
        });
    }

    Q_INVOKABLE void loadWikiTargets(qint64 id, const QString &prefix) {
        canvasQuery(wikiProcess, {"--wiki-targets", QString::number(id), prefix},
                    [this, id, prefix](const QJsonDocument &document) {
            emit wikiTargetsReady(id, prefix, document.toVariant().toList());
        });
    }

    Q_INVOKABLE void loadNoteHistory(qint64 id) {
        canvasQuery(historyProcess, {"--note-history", QString::number(id)},
                    [this, id](const QJsonDocument &document) {
            QVariantList rows;
            for (const auto &value : document.array()) {
                QVariantMap row = value.toObject().toVariantMap();
                const auto values = row.take(QStringLiteral("content")).toList();
                QByteArray bytes;
                bytes.reserve(values.size());
                for (const auto &byte : values)
                    bytes.append(char(byte.toUInt()));
                row.insert(QStringLiteral("text"), QString::fromUtf8(bytes));
                rows.append(row);
            }
            emit noteHistoryReady(id, rows);
        });
    }

signals:
    void globalDailyShortcutChanged();
    void globalDailyShortcutPressed();
    void vaultChanged();
    void vaultUpdated();
    void spineRungsReady(qint64 start, const QVariantList &rungs);
    void canvasLinksReady(const QVariantList &links);
    void brainPointsReady(const QVariantList &points);
    void canvasPreviewReady(qint64 id, const QVariant &entry);
    void dailyNoteReady(qint64 id);
    void wikiNoteCreated(qint64 id, const QString &target);
    void wikiTargetsReady(qint64 id, const QString &prefix, const QVariantList &targets);
    void noteHistoryReady(qint64 id, const QVariantList &rows);
    void noteSaved(qint64 id, bool success, const QString &error);
    void canvasEntryReady(qint64 id, const QVariant &entry);
    void captureDiscarded(const QVariant &report);
    void captureReady(const QVariant &report);
    void ribbonReady(const QVariantList &hours);
    void momentReady(qint64 timestamp, const QVariant &moment);
    void momentPinned(qint64 timestamp, bool success);
    void queryFailed(const QString &message);

private:
    void writeRevision(qint64 id, QStringList arguments, const QByteArray &content) {
        if (noteProcess.state() != QProcess::NotRunning)
            return;
        noteProcess.disconnect(this);
        connect(&noteProcess, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, id](int code, QProcess::ExitStatus status) {
            const auto error = QString::fromUtf8(noteProcess.readAllStandardError()).trimmed();
            const bool saved = code == 0 && status == QProcess::NormalExit;
            emit noteSaved(id, saved, saved ? QString() :
                           error.isEmpty() ? tr("Could not save note.") : error);
        });
        connect(&noteProcess, &QProcess::errorOccurred, this, [this, id](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit noteSaved(id, false, noteProcess.errorString());
        });
        arguments.prepend(database);
        noteProcess.start(executable, arguments);
        if (!content.isEmpty())
            noteProcess.write(content);
        noteProcess.closeWriteChannel();
    }

    template<typename Handler>
    void canvasQuery(QProcess &process, QStringList arguments, Handler handler) {
        auto *request = &process;
        request->disconnect(this);
        if (request->state() != QProcess::NotRunning) {
            request->kill();
            if (!request->waitForFinished(50)) {
                emit queryFailed(tr("Previous canvas query is still stopping."));
                return;
            }
        }
        connect(request, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, request, handler](int code, QProcess::ExitStatus status) {
            const auto output = request->readAllStandardOutput().trimmed();
            if (code == 0 && status == QProcess::NormalExit) {
                const auto document = QJsonDocument::fromJson(output);
                if (!document.isNull() || output == "null") {
                    handler(document);
                    return;
                }
            }
            const auto reason = QString::fromUtf8(request->readAllStandardError()).trimmed();
            emit queryFailed(reason.isEmpty() ? tr("Could not read canvas data.") : reason);
        });
        connect(request, &QProcess::errorOccurred, this, [this, request](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit queryFailed(request->errorString());
        });
        arguments.prepend(database);
        request->start(executable, arguments);
    }

    void maintain() {
        const auto now = QDateTime::currentDateTime();
        const auto today = now.date();
        if (now.time() < QTime(4, 0) || completedMaintenance == today ||
            maintenanceProcess.state() != QProcess::NotRunning)
            return;

        maintenanceProcess.disconnect(this);
        connect(&maintenanceProcess, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, today](int code, QProcess::ExitStatus status) {
            if (code == 0 && status == QProcess::NormalExit) {
                completedMaintenance = today;
                qInfo().noquote() << maintenanceProcess.readAllStandardOutput().trimmed();
            } else {
                qWarning().noquote() << maintenanceProcess.readAllStandardError().trimmed();
            }
        });
        connect(&maintenanceProcess, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                qWarning().noquote() << maintenanceProcess.errorString();
        });
        maintenanceProcess.start(executable, {
            database, "--daily-maintenance",
            QString::number(today.addDays(-1).startOfDay().toSecsSinceEpoch()),
            QString::number(today.startOfDay().toSecsSinceEpoch()),
            QString::number(now.toSecsSinceEpoch()),
        });
    }

    void run(QStringList arguments, bool moment, qint64 timestamp = 0) {
        QProcess *&active = moment ? momentProcess : dayProcess;
        if (active) {
            auto *previous = active;
            active = nullptr;
            previous->kill();
        }
        auto *process = new QProcess(this);
        active = process;
        arguments.prepend(database);
        const auto clear = [this, moment, process]() {
            QProcess *&slot = moment ? momentProcess : dayProcess;
            const bool current = slot == process;
            if (current)
                slot = nullptr;
            process->deleteLater();
            return current;
        };
        connect(process, &QProcess::errorOccurred, this, [this, process, clear](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart && clear())
                emit queryFailed(process->errorString());
        });
        connect(process, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, process, clear, moment, timestamp](int code, QProcess::ExitStatus status) {
            if (!clear())
                return;
            if (code || status != QProcess::NormalExit) {
                emit queryFailed(QString::fromUtf8(process->readAllStandardError()).trimmed());
                return;
            }
            const auto data = process->readAllStandardOutput().trimmed();
            if (moment && data == "null") {
                emit momentReady(timestamp, {});
                return;
            }
            QJsonParseError error{};
            const auto document = QJsonDocument::fromJson(data, &error);
            if (error.error != QJsonParseError::NoError || (moment ? !document.isObject() : !document.isArray())) {
                emit queryFailed(tr("The record returned an invalid response."));
                return;
            }
            if (moment)
                emit momentReady(timestamp, document.toVariant());
            else
                emit ribbonReady(document.toVariant().toList());
        });
        process->start(executable, arguments);
    }

    QString executable;
    QString database;
    QString vaultKey;
    QString vaultRoot;
    QString vaultMessage;
    bool dailyShortcutRegistered = false;
    QProcess vaultWatcher;
    QTimer maintenanceTimer;
    QProcess maintenanceProcess;
    QProcess pinProcess;
    QProcess pointsProcess;
    QProcess linksProcess;
    QProcess rungsProcess;
    QProcess entryProcess;
    QProcess noteProcess;
    QProcess historyProcess;
    QProcess wikiProcess;
    QProcess wikiCreateProcess;
    QProcess dailyNoteProcess;
    QProcess previewProcess;
    QProcess captureProcess;
    QProcess panicProcess;
    QDate completedMaintenance;
    QProcess *dayProcess = nullptr;
    QProcess *momentProcess = nullptr;
};

int main(int argc, char *argv[])
{
    if (argc == 3 && QByteArrayView(argv[1]) == "--check-atlas") {
        Atlas atlas;
        QString error;
        if (!loadAtlas(QString::fromLocal8Bit(argv[2]), atlas, error)) {
            qCritical().noquote() << error;
            return 1;
        }
        qInfo() << "Atlas groups:" << atlas.size();
        return 0;
    }

    QtWebEngineQuick::initialize();
    QGuiApplication app(argc, argv);
    app.setDesktopFileName("corpusbrain");
    app.setOrganizationName("corpusbrain");
    app.setApplicationName("corpusbrain");
    const auto args = app.arguments();
    if (args.size() != 3 && args.size() != 4) {
        qCritical("Usage: corpusbrain-desktop <record executable> <database> [atlas.json]");
        return 2;
    }

    RecordBackend backend(args.at(1), args.at(2));
    qmlRegisterType<AtlasView>("Corpusbrain", 1, 0, "AtlasView");
    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("atlasInputPath", args.value(3, QStringLiteral(":/atlas/corpusbrain.json")));
    engine.rootContext()->setContextProperty("recordBackend", &backend);
    engine.load(QUrl(QStringLiteral("qrc:/DayRibbon.qml")));
    if (engine.rootObjects().isEmpty())
        return 1;
    DailyHotkey hotkey;
#ifdef Q_OS_LINUX
    PortalHotkey portalHotkey;
#endif
    auto *window = qobject_cast<QWindow *>(engine.rootObjects().constFirst());
    const auto activateDaily = [&] {
        if (window) {
            if (window->visibility() == QWindow::Minimized)
                window->showNormal();
            window->raise();
            window->requestActivate();
        }
        emit backend.globalDailyShortcutPressed();
    };
    QObject::connect(&backend, &RecordBackend::vaultChanged, &backend, [&] {
#ifdef Q_OS_LINUX
        if (QGuiApplication::platformName().startsWith(QStringLiteral("wayland"))) {
            if (backend.vaultPath().isEmpty())
                portalHotkey.stop();
            else
                portalHotkey.start(activateDaily, [&](bool registered) {
                    backend.setGlobalDailyShortcut(registered);
                });
            return;
        }
#endif
        if (backend.vaultPath().isEmpty()) {
            hotkey.stop();
            backend.setGlobalDailyShortcut(false);
        } else {
            backend.setGlobalDailyShortcut(hotkey.start(activateDaily));
        }
    });
    return app.exec();
}

#include "main.moc"
