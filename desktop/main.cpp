#include <QDateTime>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonParseError>
#include <QJsonValue>
#include <QProcess>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QVariant>
#include <QTimer>
#include <QDebug>

class RecordBackend final : public QObject
{
    Q_OBJECT

public:
    RecordBackend(QString executable, QString database)
        : executable(std::move(executable)), database(std::move(database)) {
        connect(&maintenanceTimer, &QTimer::timeout, this, &RecordBackend::maintain);
        maintenanceTimer.start(60000);
        QTimer::singleShot(0, this, &RecordBackend::maintain);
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

signals:
    void captureDiscarded(const QVariant &report);
    void captureReady(const QVariant &report);
    void ribbonReady(const QVariantList &hours);
    void momentReady(qint64 timestamp, const QVariant &moment);
    void momentPinned(qint64 timestamp, bool success);
    void queryFailed(const QString &message);

private:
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
    QTimer maintenanceTimer;
    QProcess maintenanceProcess;
    QProcess pinProcess;
    QProcess captureProcess;
    QProcess panicProcess;
    QDate completedMaintenance;
    QProcess *dayProcess = nullptr;
    QProcess *momentProcess = nullptr;
};

int main(int argc, char *argv[])
{
    QGuiApplication app(argc, argv);
    app.setDesktopFileName("corpusbrain");
    const auto args = app.arguments();
    if (args.size() != 3) {
        qCritical("Usage: corpusbrain-desktop <record executable> <database>");
        return 2;
    }

    RecordBackend backend(args.at(1), args.at(2));
    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty("recordBackend", &backend);
    engine.load(QUrl(QStringLiteral("qrc:/DayRibbon.qml")));
    if (engine.rootObjects().isEmpty())
        return 1;
    return app.exec();
}

#include "main.moc"
