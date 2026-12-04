#include "portalhotkey.h"

#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusMetaType>
#include <QDBusPendingCallWatcher>
#include <QDBusPendingReply>
#include <QUuid>

namespace {
const auto service = QStringLiteral("org.freedesktop.portal.Desktop");
const auto desktop = QStringLiteral("/org/freedesktop/portal/desktop");
const auto shortcuts = QStringLiteral("org.freedesktop.portal.GlobalShortcuts");
const auto requests = QStringLiteral("org.freedesktop.portal.Request");
const auto sessions = QStringLiteral("org.freedesktop.portal.Session");
const auto daily = QStringLiteral("daily-note");

QString token()
{
    return QStringLiteral("corpusbrain_") + QUuid::createUuid().toString(QUuid::Id128);
}

void closeObject(const QString &path, const QString &interface)
{
    if (!path.isEmpty())
        QDBusConnection::sessionBus().asyncCall(
            QDBusMessage::createMethodCall(service, path, interface, QStringLiteral("Close")));
}
}

struct PortalShortcut {
    QString id;
    QVariantMap options;
};
Q_DECLARE_METATYPE(PortalShortcut)

QDBusArgument &operator<<(QDBusArgument &out, const PortalShortcut &shortcut)
{
    out.beginStructure();
    out << shortcut.id << shortcut.options;
    out.endStructure();
    return out;
}

const QDBusArgument &operator>>(const QDBusArgument &in, PortalShortcut &shortcut)
{
    in.beginStructure();
    in >> shortcut.id >> shortcut.options;
    in.endStructure();
    return in;
}

PortalHotkey::~PortalHotkey()
{
    status = {};
    stop();
}

void PortalHotkey::start(std::function<void()> onActivate, std::function<void(bool)> onStatus)
{
    if (attempted)
        return;
    attempted = true;
    activate = std::move(onActivate);
    status = std::move(onStatus);
    qDBusRegisterMetaType<PortalShortcut>();
    qDBusRegisterMetaType<QList<PortalShortcut>>();
    request(QStringLiteral("CreateSession"), {},
            {{QStringLiteral("session_handle_token"), token()}});
}

void PortalHotkey::request(const QString &method, QVariantList arguments, QVariantMap options)
{
    auto bus = QDBusConnection::sessionBus();
    if (!bus.isConnected())
        return;
    auto sender = bus.baseService().mid(1);
    sender.replace('.', '_');
    const auto handle = token();
    pending = desktop + QStringLiteral("/request/") + sender + '/' + handle;
    bus.connect(service, pending, requests, QStringLiteral("Response"),
                this, SLOT(response(uint,QVariantMap)));
    options.insert(QStringLiteral("handle_token"), handle);
    arguments.append(options);
    auto message = QDBusMessage::createMethodCall(service, desktop, shortcuts, method);
    message.setArguments(arguments);
    auto *call = new QDBusPendingCallWatcher(bus.asyncCall(message), this);
    connect(call, &QDBusPendingCallWatcher::finished, this, [this, path = pending](auto *call) {
        const QDBusPendingReply<QDBusObjectPath> reply = *call;
        call->deleteLater();
        if (pending == path && (reply.isError() || reply.value().path() != path))
            response(2, {});
    });
}

void PortalHotkey::response(uint result, const QVariantMap &values)
{
    if (pending.isEmpty())
        return;
    auto bus = QDBusConnection::sessionBus();
    bus.disconnect(service, pending, requests, QStringLiteral("Response"),
                   this, SLOT(response(uint,QVariantMap)));
    pending.clear();
    if (result) {
        closeSession();
        return;
    }
    if (session.isEmpty()) {
        session = values.value(QStringLiteral("session_handle")).toString();
        if (!session.startsWith(desktop + QStringLiteral("/session/"))) {
            session.clear();
            return;
        }
        bus.connect(service, session, sessions, QStringLiteral("Closed"),
                    this, SLOT(closed()));
        const QList<PortalShortcut> bindings{{daily, {
            {QStringLiteral("description"), tr("Open today's corpusbrain note")},
            {QStringLiteral("preferred_trigger"), QStringLiteral("CTRL+ALT+d")}
        }}};
        request(QStringLiteral("BindShortcuts"),
                {QVariant::fromValue(QDBusObjectPath(session)), QVariant::fromValue(bindings), QString()}, {});
        return;
    }
    const auto bindings = qdbus_cast<QList<PortalShortcut>>(values.value(QStringLiteral("shortcuts")));
    for (const auto &binding : bindings) {
        if (binding.id != daily)
            continue;
        bound = bus.connect(service, desktop, shortcuts, QStringLiteral("Activated"), this,
                            SLOT(activated(QDBusObjectPath,QString,qulonglong,QVariantMap)));
        if (status)
            status(bound);
        return;
    }
    closeSession();
}

void PortalHotkey::activated(const QDBusObjectPath &path, const QString &id,
                             qulonglong, const QVariantMap &)
{
    if (bound && path.path() == session && id == daily && activate)
        activate();
}

void PortalHotkey::closed()
{
    closeSession();
}

void PortalHotkey::closeSession()
{
    auto bus = QDBusConnection::sessionBus();
    if (bound)
        bus.disconnect(service, desktop, shortcuts, QStringLiteral("Activated"), this,
                       SLOT(activated(QDBusObjectPath,QString,qulonglong,QVariantMap)));
    bound = false;
    if (!session.isEmpty()) {
        bus.disconnect(service, session, sessions, QStringLiteral("Closed"),
                       this, SLOT(closed()));
        closeObject(session, sessions);
        session.clear();
    }
    if (status)
        status(false);
}

void PortalHotkey::stop()
{
    attempted = false;
    if (!pending.isEmpty()) {
        QDBusConnection::sessionBus().disconnect(
            service, pending, requests, QStringLiteral("Response"),
            this, SLOT(response(uint,QVariantMap)));
        closeObject(pending, requests);
        pending.clear();
    }
    closeSession();
    status = {};
    activate = {};
}
