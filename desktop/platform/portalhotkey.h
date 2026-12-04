#ifndef CORPUSBRAIN_PORTALHOTKEY_H
#define CORPUSBRAIN_PORTALHOTKEY_H

#include <QDBusObjectPath>
#include <QObject>
#include <QVariantMap>
#include <functional>

class PortalHotkey : public QObject
{
    Q_OBJECT
public:
    ~PortalHotkey() override;
    void start(std::function<void()> activate, std::function<void(bool)> status);
    void stop();

private slots:
    void response(uint result, const QVariantMap &values);
    void activated(const QDBusObjectPath &session, const QString &id,
                   qulonglong timestamp, const QVariantMap &options);
    void closed();

private:
    void request(const QString &method, QVariantList arguments, QVariantMap options);
    void closeSession();
    QString pending;
    QString session;
    std::function<void()> activate;
    std::function<void(bool)> status;
    bool attempted = false;
    bool bound = false;
};

#endif
