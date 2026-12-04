#include <QDateTime>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonParseError>
#include <QJsonValue>
#include <QProcess>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QVariant>

class RecordBackend final : public QObject
{
    Q_OBJECT

public:
    RecordBackend(QString executable, QString database)
        : executable(std::move(executable)), database(std::move(database)) {}

    Q_INVOKABLE void day(int offset) {
        const auto date = QDate::currentDate().addDays(offset);
        const auto start = date.startOfDay().toSecsSinceEpoch();
        const auto end = date.addDays(1).startOfDay().toSecsSinceEpoch();
        run({"--day-ribbon", QString::number(start), QString::number(end)}, false);
    }

    Q_INVOKABLE void moment(double timestamp) {
        run({"--moment-at", QString::number(qint64(timestamp))}, true, qint64(timestamp));
    }

signals:
    void ribbonReady(const QVariantList &hours);
    void momentReady(qint64 timestamp, const QVariant &moment);
    void queryFailed(const QString &message);

private:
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
