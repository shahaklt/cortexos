#include "atlas/atlasview.h"
#include "platform/dailyhotkey.h"
#include "viz/palettestore.h"
#include "viz/vizregistry.h"
#include "viz/vizstate.h"
#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QFont>
#include <QPalette>
#include <QSettings>
#include <QSqlDatabase>
#include <QSqlQuery>
#include <QtWebEngineQuick/qtwebenginequickglobal.h>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonArray>
#include <QJsonObject>
#include <QJsonParseError>
#include <QJsonValue>
#include <QProcess>
#include <QTemporaryDir>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QRegularExpression>
#include <QQuickWindow>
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
    Q_PROPERTY(QString dataPalette READ dataPalette WRITE setDataPalette NOTIFY dataPaletteChanged)
    Q_PROPERTY(QString vaultPath READ vaultPath NOTIFY vaultChanged)
    Q_PROPERTY(QString vaultStatus READ vaultStatus NOTIFY vaultChanged)
    Q_PROPERTY(bool globalDailyShortcut READ globalDailyShortcut NOTIFY globalDailyShortcutChanged)
    Q_PROPERTY(bool startWalkthrough READ startWalkthrough CONSTANT)
    Q_PROPERTY(bool isDemo READ isDemo CONSTANT)
    Q_PROPERTY(bool hostedEnabled READ hostedEnabled CONSTANT)

public:
    RecordBackend(QString executable, QString database)
        : executable(std::move(executable)), database(std::move(database)) {
        connect(PaletteStore::instance(), &PaletteStore::activeChanged, this, &RecordBackend::dataPaletteChanged);
        connect(&maintenanceTimer, &QTimer::timeout, this, &RecordBackend::maintain);
        maintenanceTimer.start(60000);
        QTimer::singleShot(0, this, &RecordBackend::maintain);
        viewReader = QSqlDatabase::addDatabase(QStringLiteral("QSQLITE"), QStringLiteral("canvas-view"));
        viewReader.setDatabaseName(this->database);
        viewReader.setConnectOptions(QStringLiteral("QSQLITE_OPEN_READONLY;QSQLITE_BUSY_TIMEOUT=100"));
        connect(&viewTimer, &QTimer::timeout, this, &RecordBackend::refreshView);
        viewTimer.start(750);
        QTimer::singleShot(0, this, &RecordBackend::refreshView);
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
        for (auto *process : {&demoSeed, &demoWindow}) {
            if (process->state() != QProcess::NotRunning) {
                process->kill();
                process->waitForFinished();
            }
        }
        viewReader = QSqlDatabase();
        QSqlDatabase::removeDatabase(QStringLiteral("canvas-view"));
    }

    QString vaultPath() const { return vaultRoot; }
    bool startWalkthrough() const { return isDemo() && qEnvironmentVariableIntValue("CORTEXOS_WALKTHROUGH") == 1; }

    bool isDemo() const { return qEnvironmentVariableIntValue("CORTEXOS_DEMO_WINDOW") == 1; }

    Q_INVOKABLE void openDemo(bool walkthrough = false) {
        if (isDemo() || demoWindow.state() != QProcess::NotRunning || demoSeed.state() != QProcess::NotRunning)
            return;
        if (!demoDirectory.isValid()) {
            emit queryFailed(tr("Could not create the temporary demo record."));
            return;
        }
        const auto demoDb = demoDirectory.filePath(QStringLiteral("demo.db"));
        const auto launch = [this, demoDb, walkthrough] {
            auto environment = QProcessEnvironment::systemEnvironment();
            environment.insert(QStringLiteral("CORTEXOS_DEMO_WINDOW"), QStringLiteral("1"));
            environment.insert(QStringLiteral("XDG_CONFIG_HOME"), demoDirectory.path());
            environment.insert(QStringLiteral("CORTEXOS_WALKTHROUGH"), walkthrough ? QStringLiteral("1") : QStringLiteral("0"));
            environment.remove(QStringLiteral("CORTEXOS_HOSTED_ENABLED"));
            environment.remove(QStringLiteral("CORTEXOS_HOSTED_API_KEY"));
            demoWindow.setProcessEnvironment(environment);
            demoWindow.start(QCoreApplication::applicationFilePath(), {executable, demoDb});
        };
        demoSeed.disconnect(this);
        connect(&demoSeed, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, launch](int code, QProcess::ExitStatus status) {
            if (code == 0 && status == QProcess::NormalExit)
                launch();
            else
                emit queryFailed(tr("Could not seed the demo record."));
        });
        connect(&demoSeed, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit queryFailed(tr("Could not start demo setup."));
        });
        demoWindow.disconnect(this);
        connect(&demoWindow, &QProcess::errorOccurred, this, [this](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                emit queryFailed(tr("Could not open the demo window."));
        });
        const auto start = QDate::currentDate().addDays(-2).startOfDay().toSecsSinceEpoch();
        demoSeed.start(executable, {demoDb, QStringLiteral("--seed-demo"), QString::number(start)});
    }

    bool hostedEnabled() const {
        return qgetenv("CORTEXOS_HOSTED_ENABLED") == "1"
            && !qEnvironmentVariableIsEmpty("CORTEXOS_HOSTED_API_KEY");
    }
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
        run({"--ribbon-and-spine", QString::number(start), QString::number(end)}, false);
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
        // Action 3 is private mode: source carries the minutes.
        const auto flag = action == 1 ? "--capture-pause" : action == 2 ? "--capture-resume"
            : action == 3 ? "--private" : "--capture-status";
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

    Q_INVOKABLE void loadCanvasFolders() {
        canvasQuery(foldersProcess, {"--canvas-folders"}, [this](const QJsonDocument &document) {
            emit canvasFoldersReady(document.toVariant().toList());
        });
    }

    Q_INVOKABLE void loadBrainPoints() {
        canvasQuery(pointsProcess, {"--brain-points"}, [this](const QJsonDocument &document) {
            emit brainPointsReady(document.toVariant().toList());
        });
    }

    Q_INVOKABLE void promoteRung(qint64 time, qint64 project) {
        if (rungPromotionProcess.state() != QProcess::NotRunning)
            return;
        canvasQuery(rungPromotionProcess, {"--promote-rung", QString::number(time), QString::number(project)},
                    [this](const QJsonDocument &document) {
                        emit rungPromoted(document.object().value(QStringLiteral("ids")).toArray().size());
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

    Q_INVOKABLE void loadReview(qint64 run, bool decided, int offset) {
        canvasQuery(reviewListProcess, {"--review-list", QString::number(run),
                                      decided ? "decided" : "pending", QString::number(offset)},
                    [this](const QJsonDocument &document) { emit reviewReady(document.toVariant().toList()); },
                    [this](const QString &reason) { emit reviewFailed(reason); });
    }

    Q_INVOKABLE void files(const QString &query) {
        canvasQuery(filesProcess, {QStringLiteral("--files"), query},
                    [this](const QJsonDocument &document) { emit filesReady(document.toVariant()); },
                    [this](const QString &reason) { emit filesFailed(reason); });
    }

    // Mail (.eml/.mbox, with the user's own addresses), calendars (.ics) or voice memos.
    Q_INVOKABLE void importSource(const QString &kind, const QList<QUrl> &urls, const QString &addresses) {
        if (importProcess.state() != QProcess::NotRunning || urls.isEmpty())
            return;
        const QHash<QString, QString> commands{{QStringLiteral("email"), QStringLiteral("--import-email")},
                                               {QStringLiteral("calendar"), QStringLiteral("--import-calendar")},
                                               {QStringLiteral("voice"), QStringLiteral("--import-voice-memos")}};
        if (!commands.contains(kind))
            return;
        QStringList arguments{commands.value(kind)};
        if (kind == QStringLiteral("email")) {
            for (const auto &address : addresses.split(QRegularExpression(QStringLiteral("[,\\s]+")), Qt::SkipEmptyParts))
                arguments << QStringLiteral("--me") << address;
        }
        for (const auto &url : urls)
            arguments.append(url.toLocalFile());
        canvasQuery(importProcess, arguments,
                    [this](const QJsonDocument &document) {
                        const auto report = document.object();
                        emit filesImported(QVariantMap{{QStringLiteral("imported"), report.value(QStringLiteral("authored")).toInt()
                                                            + report.value(QStringLiteral("context")).toInt()},
                                                       {QStringLiteral("updated"), 0}, {QStringLiteral("unchanged"), 0},
                                                       {QStringLiteral("skipped"), QVariantList()}});
                        loadBrainPoints();
                    },
                    [this](const QString &reason) { emit filesFailed(reason); });
    }

    Q_INVOKABLE void importDocuments(const QList<QUrl> &urls) {
        if (importProcess.state() != QProcess::NotRunning || urls.isEmpty())
            return;
        QStringList arguments{QStringLiteral("--import-documents")};
        for (const auto &url : urls)
            arguments.append(url.toLocalFile());
        canvasQuery(importProcess, arguments,
                    [this](const QJsonDocument &document) { emit filesImported(document.toVariant()); loadBrainPoints(); },
                    [this](const QString &reason) { emit filesFailed(reason); });
    }

    // Blur regions: list, candidates, export ID (to a private temp file), add, remove.
    Q_INVOKABLE void blur(const QStringList &request) {
        if (blurProcess.state() != QProcess::NotRunning || request.isEmpty())
            return;
        QStringList arguments{QStringLiteral("--blur-region")};
        arguments += request;
        if (request.first() == QStringLiteral("export") && request.size() == 2) {
            if (!demoDirectory.isValid())
                return;
            arguments.append(demoDirectory.filePath(QStringLiteral("blur-%1.png").arg(request.at(1))));
        }
        const auto action = request.first();
        canvasQuery(blurProcess, arguments,
                    [this, action](const QJsonDocument &document) { emit blurReady(action, document.toVariant()); },
                    [this](const QString &reason) { emit blurFailed(reason); });
    }

    // Learn: study sets, due cards and grading, as JSON on stdin.
    Q_INVOKABLE void learn(const QVariantMap &request) {
        if (learnProcess.state() != QProcess::NotRunning)
            return;
        const auto action = request.value(QStringLiteral("action")).toString();
        canvasQuery(learnProcess, {QStringLiteral("--learn")},
                    [this, action](const QJsonDocument &document) { emit learnReady(action, document.toVariant()); },
                    [this](const QString &reason) { emit learnFailed(reason); },
                    QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    // Lab items per space: list, save, open and delete, as JSON on stdin.
    Q_INVOKABLE void lab(const QVariantMap &request) {
        if (labProcess.state() != QProcess::NotRunning)
            return;
        const auto action = request.value(QStringLiteral("action")).toString();
        canvasQuery(labProcess, {QStringLiteral("--lab")},
                    [this, action](const QJsonDocument &document) { emit labReady(action, document.toVariant()); },
                    [this](const QString &reason) { emit labFailed(reason); },
                    QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void loadResume() {
        canvasQuery(resumeProcess, {QStringLiteral("--resume")},
                    [this](const QJsonDocument &document) { emit resumeReady(document.toVariant()); },
                    [](const QString &) {});
    }

    Q_INVOKABLE void loadNudges() {
        canvasQuery(nudgesProcess, {QStringLiteral("--nudges")},
                    [this](const QJsonDocument &document) { emit nudgesReady(document.toVariant()); },
                    [](const QString &) {});
    }

    Q_INVOKABLE void markNudgeSeen(qint64 id) {
        canvasQuery(nudgeSeenProcess, {QStringLiteral("--nudge-seen"), QString::number(id)},
                    [](const QJsonDocument &) {}, [](const QString &) {});
    }

    Q_INVOKABLE void loadYou(qint64 from, qint64 to) {
        canvasQuery(youProcess, {QStringLiteral("--you"), QString::number(from), QString::number(to)},
                    [this](const QJsonDocument &document) { emit youReady(document.toVariant()); },
                    [this](const QString &reason) { emit youFailed(reason); });
    }

    // OpenTimestamps: consent on/off, stamp, upgrade, status. Only stamp and upgrade go online,
    // and the backend refuses both while consent is off.
    Q_INVOKABLE void timestamps(const QStringList &arguments) {
        if (otsProcess.state() != QProcess::NotRunning || arguments.isEmpty())
            return;
        canvasQuery(otsProcess, arguments,
                    [this, arguments](const QJsonDocument &document) { emit timestampsReady(arguments.first(), document.toVariant()); },
                    [this](const QString &reason) { emit timestampsFailed(reason); });
    }

    // Filing from the folder tree. One write at a time; the tree refreshes from brain points.
    Q_INVOKABLE void fileEntries(qint64 folder, const QVariantList &ids) {
        if (fileProcess.state() != QProcess::NotRunning || folder <= 0 || ids.isEmpty())
            return;
        QStringList arguments{QStringLiteral("--file-entries"), QString::number(folder)};
        for (const auto &id : ids)
            arguments.append(QString::number(id.toLongLong()));
        canvasQuery(fileProcess, arguments,
                    [this](const QJsonDocument &) { loadBrainPoints(); },
                    [this](const QString &reason) { emit queryFailed(reason); });
    }

    Q_INVOKABLE void decideReview(const QString &decision, const QVariantList &ids) {
        if (reviewWriteProcess.state() != QProcess::NotRunning)
            return;
        QStringList arguments{"--review-decide", decision};
        for (const auto &id : ids)
            arguments.append(QString::number(id.toLongLong()));
        canvasQuery(reviewWriteProcess, arguments,
                    [this](const QJsonDocument &) { emit reviewChanged(); },
                    [this](const QString &reason) { emit reviewFailed(reason); });
    }

    Q_INVOKABLE void retention(const QVariantMap &request) {
        if (retentionProcess.state() != QProcess::NotRunning)
            return;
        const auto action = request.value(QStringLiteral("action")).toString();
        canvasQuery(retentionProcess, {"--retention"},
                    [this, action](const QJsonDocument &document) {
                        emit retentionReady(action, document.toVariant());
                    },
                    [this](const QString &reason) { emit retentionFailed(reason); },
                    QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void patchCanvasView(const QVariantMap &patch) {
        for (auto it = patch.constBegin(); it != patch.constEnd(); ++it) {
            if (it.key() == QStringLiteral("appearance")) {
                auto appearance = pendingView.value(it.key()).toMap();
                const auto changes = it.value().toMap();
                for (auto field = changes.constBegin(); field != changes.constEnd(); ++field)
                    appearance.insert(field.key(), field.value());
                pendingView.insert(it.key(), appearance);
            } else {
                pendingView.insert(it.key(), it.value());
            }
        }
        writeCanvasView();
    }

    // The active data palette lives in PaletteStore, which persists it and hot-reloads palettes/*.json.
    QString dataPalette() const { return PaletteStore::instance()->effective(); }

    void setDataPalette(const QString &palette) {
        PaletteStore::instance()->setActive(palette);
    }

    Q_INVOKABLE void checkRecordEncryption() {
        // The backend probes LUKS, BitLocker or FileVault and the OS indexer for this platform.
        canvasQuery(encryptionProcess, {"--record-encryption"},
                    [this](const QJsonDocument &document) {
                        emit recordProtectionReady(document.object().toVariantMap());
                    }, [this](const QString &) { emit recordProtectionReady({{QStringLiteral("status"), QStringLiteral("unknown")}}); });
    }

    Q_INVOKABLE QColor tableColour(const QString &property, const QString &key,
                                   const QString &palette = {}) const {
        return recordColour(property, key, palette.isEmpty() ? dataPalette() : palette);
    }

    Q_INVOKABLE void table(const QVariantMap &request) {
        if (tableProcess.state() != QProcess::NotRunning)
            return;
        const auto action = request.value(QStringLiteral("action")).toString();
        canvasQuery(tableProcess, {"--table"},
                    [this, action](const QJsonDocument &document) {
                        emit tableReady(action, document.toVariant());
                    },
                    [this](const QString &reason) { emit tableFailed(reason); },
                    QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void hostedLookup(const QVariantMap &request, const QString &approval) {
        if (hostedProcess.state() != QProcess::NotRunning)
            return;
        const bool sending = !approval.isEmpty();
        if (sending && !hostedEnabled()) {
            emit hostedFailed(tr("Hosted sending is disabled."));
            return;
        }
        const auto arguments = sending ? QStringList{"--hosted-send", approval}
                                       : QStringList{"--hosted-preview"};
        canvasQuery(hostedProcess, arguments, [this, sending](const QJsonDocument &document) {
            emit hostedReady(sending, document.toVariant());
        }, [this](const QString &reason) {
            emit hostedFailed(reason);
        }, QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void omniboxSearch(const QVariantMap &request, int ticket) {
        canvasQuery(searchProcess, {"--omnibox"},
                    [this, ticket](const QJsonDocument &document) {
                        emit omniboxReady(ticket, document.toVariant());
                    }, [this, ticket](const QString &reason) {
                        emit omniboxFailed(ticket, reason);
                    }, QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void space(const QVariantMap &request) {
        if (!pendingView.isEmpty() || viewWriter.state() != QProcess::NotRunning) {
            queuedSpace = request;
            return;
        }
        if (spaceProcess.state() != QProcess::NotRunning)
            return;
        const auto action = request.value(QStringLiteral("action")).toString();
        canvasQuery(spaceProcess, {"--space"}, [this, action](const QJsonDocument &document) {
            if (action == QStringLiteral("open"))
                refreshView();
            emit spaceReady(action, document.toVariant());
        }, [this](const QString &reason) { emit spaceFailed(reason); },
        QJsonDocument::fromVariant(request).toJson(QJsonDocument::Compact));
    }

    Q_INVOKABLE void loadDaySummary(int offset) {
        const auto day = QDate::currentDate().addDays(offset);
        canvasQuery(daySummaryProcess, {"--day-summary", QString::number(day.startOfDay().toSecsSinceEpoch()),
                    QString::number(day.addDays(1).startOfDay().toSecsSinceEpoch())},
                    [this](const QJsonDocument &document) { emit daySummaryReady(document.toVariant()); },
                    [this](const QString &reason) { emit daySummaryFailed(reason); });
    }

    Q_INVOKABLE void loadProjects() {
        canvasQuery(projectsProcess, {"--projects-overview"},
                    [this](const QJsonDocument &document) { emit projectsReady(document.toVariant()); },
                    [this](const QString &reason) { emit projectsFailed(reason); });
    }

    Q_INVOKABLE void loadBrowserSearches(qint64 before, int page) {
        canvasQuery(browserSearchesProcess, {"--browser-searches", QString::number(before), QString::number(page)},
                    [this](const QJsonDocument &document) { emit browserSearchesReady(document.toVariant()); },
                    [this](const QString &reason) { emit browserSearchesFailed(reason); });
    }

    Q_INVOKABLE void loadWaves(int days) {
        canvasQuery(wavesProcess, {"--waves", QString::number(days)},
                    [this](const QJsonDocument &document) { emit wavesReady(document.toVariant()); },
                    [this](const QString &reason) { emit wavesFailed(reason); });
    }

    // With a period (unix seconds, end exclusive) Numbers counts only that range; without, all time.
    Q_INVOKABLE void loadNumbers(qint64 from = 0, qint64 to = 0) {
        QStringList arguments{QStringLiteral("--numbers")};
        if (to > from)
            arguments << QString::number(from) << QString::number(to);
        canvasQuery(numbersProcess, arguments, [this](const QJsonDocument &document) {
            emit numbersReady(document.toVariant());
        }, [this](const QString &reason) { emit numbersFailed(reason); });
    }

    // cortex-cli panel: usage per agent and model, plus its settings. At most one change per call.
    Q_INVOKABLE void loadCortex(int days, const QStringList &change = {}) {
        QStringList arguments{QStringLiteral("--cortex-panel"), QString::number(days)};
        arguments << change;
        canvasQuery(cortexProcess, arguments, [this](const QJsonDocument &document) {
            emit cortexReady(document.toVariant());
        }, [this](const QString &reason) { emit cortexFailed(reason); });
    }

    // Cortex Studio: one snapshot (agents, runs, spend, projects, skills, approvals, cloud), one run's
    // task graph, an entry's privacy lens, and the few actions (approve/revert, forget).
    Q_INVOKABLE void loadStudio(int days) {
        canvasQuery(studioProcess, {QStringLiteral("--cortex-studio"), QString::number(days)}, [this](const QJsonDocument &document) {
            emit studioReady(document.toVariant());
        }, [this](const QString &reason) { emit studioFailed(reason); });
    }
    Q_INVOKABLE void loadStudioRun(qint64 run) {
        canvasQuery(studioRunProcess, {QStringLiteral("--cortex-run"), QString::number(run)}, [this](const QJsonDocument &document) {
            emit studioRunReady(document.toVariant());
        }, [this](const QString &reason) { emit studioFailed(reason); });
    }
    // Starts cortex-cli (installed beside this app) for `run TASK`, `resume` or `cloud sync`. It keeps
    // running after the dialog closes; progress shows in Cortex Studio.
    Q_INVOKABLE void runCortex(const QStringList &arguments) {
        static const QStringList allowed{QStringLiteral("run"), QStringLiteral("resume"), QStringLiteral("cloud")};
        if (arguments.isEmpty() || !allowed.contains(arguments.first()))
            return;
        if (arguments.first() == QLatin1String("cloud") && arguments.value(1) != QLatin1String("sync"))
            return;
        const QString program = QDir(QCoreApplication::applicationDirPath()).filePath(QStringLiteral("cortex-cli"));
        QProcess::startDetached(program, arguments, QDir::homePath());
    }
    Q_INVOKABLE void loadHeat(const QString &query) {
        canvasQuery(studioHeatProcess, {QStringLiteral("--cortex-heat"), query}, [this](const QJsonDocument &document) {
            emit studioHeatReady(document.toVariant());
        }, [this](const QString &reason) { emit studioFailed(reason); });
    }
    Q_INVOKABLE void loadLens(qint64 entry) {
        canvasQuery(studioLensProcess, {QStringLiteral("--cortex-lens"), QString::number(entry)}, [this](const QJsonDocument &document) {
            emit studioLensReady(document.toVariant());
        }, [this](const QString &reason) { emit studioFailed(reason); });
    }
    Q_INVOKABLE void studioAction(const QString &action, qint64 id, const QString &argument = {}) {
        QStringList arguments;
        if (action == QLatin1String("forget"))
            arguments = {QStringLiteral("--cortex-forget"), QString::number(id)};
        else if (action == QLatin1String("approve") || action == QLatin1String("revert"))
            arguments = {QStringLiteral("--cortex-decide"), QString::number(id), action};
        else if (action == QLatin1String("night-keep") || action == QLatin1String("night-discard"))
            arguments = {QStringLiteral("--cortex-night"), action.mid(6), QString::number(id)};
        else
            return;
        canvasQuery(studioActionProcess, arguments, [this, action](const QJsonDocument &document) {
            emit studioActionDone(action, document.toVariant());
        }, [this](const QString &reason) { emit studioFailed(reason); });
    }

    Q_INVOKABLE void addNote(const QString &text) {
        if (addNoteProcess.state() != QProcess::NotRunning)
            return;
        canvasQuery(addNoteProcess, {"--add-note"}, [this](const QJsonDocument &document) {
            const auto id = document.object().value(QStringLiteral("id")).toInteger();
            patchCanvasView({{QStringLiteral("entry_id"), id}});
            loadBrainPoints();
            emit addNoteReady();
        }, [this](const QString &reason) { emit addNoteFailed(reason); }, text.toUtf8());
    }

signals:
    void dataPaletteChanged();
    void timestampsReady(const QString &action, const QVariant &report);
    void timestampsFailed(const QString &reason);
    void resumeReady(const QVariant &report);
    void nudgesReady(const QVariant &report);
    void youReady(const QVariant &report);
    void youFailed(const QString &reason);
    void labReady(const QString &action, const QVariant &response);
    void labFailed(const QString &reason);
    void learnReady(const QString &action, const QVariant &response);
    void learnFailed(const QString &reason);
    void blurReady(const QString &action, const QVariant &response);
    void blurFailed(const QString &reason);
    void filesReady(const QVariant &documents);
    void filesImported(const QVariant &report);
    void filesFailed(const QString &reason);
    void recordProtectionReady(const QVariantMap &report);
    void addNoteReady();
    void addNoteFailed(const QString &reason);
    void rungPromoted(int count);
    void daySummaryReady(const QVariant &result);
    void daySummaryFailed(const QString &reason);
    void projectsReady(const QVariant &result);
    void projectsFailed(const QString &reason);
    void browserSearchesReady(const QVariant &result);
    void browserSearchesFailed(const QString &reason);
    void wavesReady(const QVariant &result);
    void wavesFailed(const QString &reason);
    void numbersReady(const QVariant &result);
    void cortexReady(const QVariant &result);
    void cortexFailed(const QString &reason);
    void studioReady(const QVariant &snapshot);
    void studioRunReady(const QVariant &graph);
    void studioLensReady(const QVariant &lens);
    void studioHeatReady(const QVariant &heat);
    void studioActionDone(const QString &action, const QVariant &result);
    void studioFailed(const QString &reason);
    void numbersFailed(const QString &reason);
    void spaceReady(const QString &action, const QVariant &result);
    void spaceFailed(const QString &reason);
    void omniboxReady(int ticket, const QVariant &result);
    void omniboxFailed(int ticket, const QString &reason);
    void hostedReady(bool sent, const QVariant &result);
    void hostedFailed(const QString &reason);
    void tableReady(const QString &action, const QVariant &result);
    void tableFailed(const QString &reason);
    void canvasViewReady(const QVariantMap &view);
    void retentionReady(const QString &action, const QVariant &result);
    void retentionFailed(const QString &reason);
    void reviewReady(const QVariantList &rows);
    void reviewChanged();
    void reviewFailed(const QString &reason);
    void globalDailyShortcutChanged();
    void globalDailyShortcutPressed();
    void vaultChanged();
    void vaultUpdated();
    void spineRungsReady(const QVariantList &rungs);
    void canvasLinksReady(const QVariantList &links);
    void canvasFoldersReady(const QVariantList &folders);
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
    void refreshView() {
        if (!pendingView.isEmpty() || viewWriter.state() != QProcess::NotRunning)
            return;
        if (!viewReader.isOpen() && !viewReader.open())
            return;
        QSqlQuery version(viewReader);
        if (!version.exec(QStringLiteral("PRAGMA data_version")) || !version.next())
            return;
        const auto revision = version.value(0).toLongLong();
        if (revision == viewRevision)
            return;
        QSqlQuery query(viewReader);
        if (!query.exec(QStringLiteral("SELECT value FROM settings WHERE key = 'canvas.view'")))
            return;
        const auto json = query.next() ? query.value(0).toByteArray() : QByteArrayLiteral("{}");
        const auto saved = QJsonDocument::fromJson(json);
        if (!saved.isObject())
            return;
        viewRevision = revision;
        const auto view = saved.object().toVariantMap();
        if (view != currentView) {
            currentView = view;
            emit canvasViewReady(view);
        }
    }

    void writeCanvasView() {
        if (pendingView.isEmpty() || viewWriter.state() != QProcess::NotRunning)
            return;
        const auto request = QJsonDocument::fromVariant(pendingView).toJson(QJsonDocument::Compact);
        pendingView.clear();
        canvasQuery(viewWriter, {"--set-view"}, [this](const QJsonDocument &) {
            if (pendingView.isEmpty()) {
                refreshView();
                if (!queuedSpace.isEmpty()) {
                    auto request = queuedSpace;
                    queuedSpace.clear();
                    space(request);
                }
            } else {
                writeCanvasView();
            }
        }, [this](const QString &reason) {
            viewRevision = -1;
            currentView.clear();
            if (!queuedSpace.isEmpty()) {
                queuedSpace.clear();
                emit spaceFailed(reason);
            }
            writeCanvasView();
            emit queryFailed(reason);
        }, request);
    }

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
    void canvasQuery(QProcess &process, QStringList arguments, Handler handler,
                     std::function<void(const QString &)> onError = {},
                     const QByteArray &input = {}) {
        const auto failed = onError ? onError : [this](const QString &reason) { emit queryFailed(reason); };
        auto *request = &process;
        request->disconnect(this);
        if (request->state() != QProcess::NotRunning) {
            request->kill();
            if (!request->waitForFinished(50)) {
                failed(tr("Previous canvas query is still stopping."));
                return;
            }
        }
        connect(request, qOverload<int, QProcess::ExitStatus>(&QProcess::finished), this,
                [this, request, handler, failed](int code, QProcess::ExitStatus status) {
            const auto output = request->readAllStandardOutput().trimmed();
            if (code == 0 && status == QProcess::NormalExit) {
                const auto document = QJsonDocument::fromJson(output);
                if (!document.isNull() || output == "null") {
                    handler(document);
                    return;
                }
            }
            const auto reason = QString::fromUtf8(request->readAllStandardError()).trimmed();
            failed(reason.isEmpty() ? tr("Could not read record data.") : reason);
        });
        connect(request, &QProcess::errorOccurred, this, [request, failed](QProcess::ProcessError error) {
            if (error == QProcess::FailedToStart)
                failed(request->errorString());
        });
        arguments.prepend(database);
        request->start(executable, arguments);
        if (!input.isEmpty()) {
            request->write(input);
            request->closeWriteChannel();
        }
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
            if (error.error != QJsonParseError::NoError || !document.isObject()) {
                emit queryFailed(tr("The record returned an invalid response."));
                return;
            }
            if (moment)
                emit momentReady(timestamp, document.toVariant());
            else {
                const auto result = document.object();
                emit ribbonReady(result.value(QStringLiteral("hours")).toArray().toVariantList());
                emit spineRungsReady(result.value(QStringLiteral("rungs")).toArray().toVariantList());
            }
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
    QProcess foldersProcess;
    QProcess linksProcess;
    QProcess entryProcess;
    QProcess noteProcess;
    QProcess historyProcess;
    QProcess reviewListProcess;
    QProcess reviewWriteProcess;
    QProcess fileProcess;
    QProcess otsProcess;
    QProcess youProcess;
    QProcess resumeProcess;
    QProcess nudgesProcess;
    QProcess nudgeSeenProcess;
    QProcess labProcess;
    QProcess learnProcess;
    QProcess blurProcess;
    QProcess filesProcess;
    QProcess importProcess;
    QProcess retentionProcess;
    QProcess tableProcess;
    QProcess hostedProcess;
    QProcess searchProcess;
    QProcess spaceProcess;
    QProcess numbersProcess;
    QProcess cortexProcess;
    QProcess studioProcess;
    QProcess studioRunProcess;
    QProcess studioLensProcess;
    QProcess studioHeatProcess;
    QProcess studioActionProcess;
    QProcess wavesProcess;
    QProcess browserSearchesProcess;
    QProcess projectsProcess;
    QProcess daySummaryProcess;
    QProcess rungPromotionProcess;
    QProcess addNoteProcess;
    QTemporaryDir demoDirectory;
    QProcess demoSeed;
    QProcess demoWindow;
    QProcess viewWriter;
    QSqlDatabase viewReader;
    QTimer viewTimer;
    qint64 viewRevision = -1;
    QVariantMap pendingView;
    QVariantMap queuedSpace;
    QVariantMap currentView;
    QProcess wikiProcess;
    QProcess wikiCreateProcess;
    QProcess dailyNoteProcess;
    QProcess previewProcess;
    QProcess encryptionProcess;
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
    // The shell customises control backgrounds, which the native Windows and macOS styles
    // refuse. Fusion (the Linux default) allows it and follows the app's monochrome palette.
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE"))
        QQuickStyle::setStyle(QStringLiteral("Fusion"));
    QGuiApplication app(argc, argv);
    app.setDesktopFileName("cortexos");
    app.setOrganizationName("cortexos");
    app.setApplicationName("cortexos");
    {
        // Settings saved before the rename (as corpusbrain) carry over once.
        QSettings current;
        QSettings previous(QStringLiteral("corpusbrain"), QStringLiteral("corpusbrain"));
        if (current.allKeys().isEmpty() && !previous.allKeys().isEmpty()) {
            for (const auto &key : previous.allKeys())
                current.setValue(key, previous.value(key));
            current.sync();
        }
    }
    {
        QFont uiFont(QStringLiteral("Ubuntu"), 10);
        uiFont.setStyleHint(QFont::SansSerif);
        app.setFont(uiFont);

        QPalette mono;
        mono.setColor(QPalette::Window, QColor(QStringLiteral("#000000")));
        mono.setColor(QPalette::WindowText, QColor(QStringLiteral("#ffffff")));
        mono.setColor(QPalette::Base, QColor(QStringLiteral("#000000")));
        mono.setColor(QPalette::AlternateBase, QColor(QStringLiteral("#1a1a1a")));
        mono.setColor(QPalette::ToolTipBase, QColor(QStringLiteral("#000000")));
        mono.setColor(QPalette::ToolTipText, QColor(QStringLiteral("#ffffff")));
        mono.setColor(QPalette::Text, QColor(QStringLiteral("#ffffff")));
        mono.setColor(QPalette::PlaceholderText, QColor(QStringLiteral("#8c8c8c")));
        mono.setColor(QPalette::Button, QColor(QStringLiteral("#000000")));
        mono.setColor(QPalette::ButtonText, QColor(QStringLiteral("#ffffff")));
        mono.setColor(QPalette::Highlight, QColor(QStringLiteral("#ffffff")));
        mono.setColor(QPalette::HighlightedText, QColor(QStringLiteral("#000000")));
        mono.setColor(QPalette::Mid, QColor(QStringLiteral("#383838")));
        mono.setColor(QPalette::Dark, QColor(QStringLiteral("#1a1a1a")));
        app.setPalette(mono);
    }
    // --open=VIEW (body for the brain and spinal cord) picks the first view, like CORTEXOS_OPEN_VIEW.
    auto args = app.arguments();
    QString openView = qEnvironmentVariable("CORTEXOS_OPEN_VIEW");
    for (auto it = args.begin(); it != args.end();) {
        if (it->startsWith(QStringLiteral("--open="))) {
            openView = it->mid(7);
            it = args.erase(it);
        } else {
            ++it;
        }
    }
    if (args.size() < 2 || args.size() > 4) {
        qCritical("Usage: cortexos-desktop <record executable> [database [atlas.json]]");
        return 2;
    }

    auto database = args.value(2);
    {
        QStringList locatorArgs{QStringLiteral("--record-path")};
        if (!database.isEmpty())
            locatorArgs.append(database);
        QProcess locator;
        locator.start(args.at(1), locatorArgs);
        if (!locator.waitForFinished(5000) || locator.exitStatus() != QProcess::NormalExit
                || locator.exitCode() != 0) {
            qCritical().noquote() << "Could not prepare the record:"
                                  << locator.errorString() << locator.readAllStandardError();
            return 1;
        }
        // Parse the backend's JSON string as the sole value in a JSON array.
        const auto output = QJsonDocument::fromJson("[" + locator.readAllStandardOutput() + "]");
        database = output.array().at(0).toString();
        if (database.isEmpty()) {
            qCritical("The backend did not return a record path.");
            return 1;
        }
    }

    RecordBackend backend(args.at(1), database);
    qmlRegisterType<AtlasView>("CortexOS", 1, 0, "AtlasView");
    registerVizTypes();
    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("atlasInputPath", args.value(3, QStringLiteral(":/atlas/cortexos.json")));
    engine.rootContext()->setContextProperty("recordBackend", &backend);
    engine.rootContext()->setContextProperty("galleryPage", qEnvironmentVariable("CORTEXOS_VIZ_PAGE"));
    engine.rootContext()->setContextProperty("startupView", openView);
    // Developer: open on one form (CORTEXOS_FORM=wheel), or play the scripted tour that walks
    // through every form, answer, palette and page (CORTEXOS_TOUR=1), for screenshots and video.
    engine.rootContext()->setContextProperty("devForm", qEnvironmentVariable("CORTEXOS_FORM"));
    // Development: save the brain view to this PNG after the atlas settles, then quit.
    // CORTEXOS_SNAPSHOT_VIEW picks the camera: body, front, left, right, back, top or bottom.
    engine.rootContext()->setContextProperty("devSnapshot", qEnvironmentVariable("CORTEXOS_SNAPSHOT"));
    engine.rootContext()->setContextProperty("devSnapshotView", qEnvironmentVariable("CORTEXOS_SNAPSHOT_VIEW"));
    // CORTEXOS_TOUR=2 plays the tour without captions, for music edits.
    engine.rootContext()->setContextProperty("devTour", qEnvironmentVariableIntValue("CORTEXOS_TOUR") >= 1);
    engine.rootContext()->setContextProperty("devTourCaptions", qEnvironmentVariableIntValue("CORTEXOS_TOUR") == 1);
    engine.load(QUrl(qEnvironmentVariableIntValue("CORTEXOS_VIZ_GALLERY") == 1
                         ? QStringLiteral("qrc:/viz/VizGallery.qml")
                         : QStringLiteral("qrc:/DayRibbon.qml")));
    if (engine.rootObjects().isEmpty())
        return 1;
    // Developer benchmark: orbit the brain continuously and log frames per second.
    QTimer benchOrbit;
    QTimer benchReport;
    int benchFrames = 0;
    if (qEnvironmentVariableIntValue("CORTEXOS_BENCH") == 1) {
        if (auto *root = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst())) {
            QObject::connect(root, &QQuickWindow::frameSwapped, &app, [&benchFrames] { ++benchFrames; });
            QObject::connect(&benchOrbit, &QTimer::timeout, &app, [root] {
                if (auto *atlas = root->findChild<AtlasView *>())
                    atlas->orbit(1.5, 0);
            });
            QObject::connect(&benchReport, &QTimer::timeout, &app, [&benchFrames] {
                qWarning().noquote() << "BENCH fps" << benchFrames;
                benchFrames = 0;
            });
            benchOrbit.start(8);
            benchReport.start(1000);
            // Measure with a filter applied: one folder selected dims the rest of the record.
            if (qEnvironmentVariableIntValue("CORTEXOS_BENCH_FILTER") == 1)
                VizState::instance()->select(QStringLiteral("folder:1"), false);
        }
    }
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
