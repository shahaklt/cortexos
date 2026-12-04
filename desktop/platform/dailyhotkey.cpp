#include "dailyhotkey.h"

#include <QGuiApplication>

#ifdef Q_OS_LINUX
#include <QSocketNotifier>
#include <array>
#include <cstdlib>
#include <xcb/xcb.h>

namespace {
constexpr xcb_keysym_t lowerD = 0x64;
constexpr xcb_keysym_t numLockSymbol = 0xff7f;
constexpr uint16_t shortcut = XCB_MOD_MASK_CONTROL | XCB_MOD_MASK_1;

template <typename T>
using XReply = std::unique_ptr<T, decltype(&std::free)>;
}

struct DailyHotkey::Session
{
    explicit Session(xcb_connection_t *connection)
        : connection(connection, xcb_disconnect) {}

    std::unique_ptr<xcb_connection_t, decltype(&xcb_disconnect)> connection;
    std::unique_ptr<QSocketNotifier> notifier;
};

DailyHotkey::DailyHotkey() = default;
DailyHotkey::~DailyHotkey() = default;

bool DailyHotkey::start(std::function<void()> activate)
{
    if (session)
        return true;
    if (QGuiApplication::platformName() != QStringLiteral("xcb"))
        return false;

    int screen = 0;
    auto candidate = std::make_unique<Session>(xcb_connect(nullptr, &screen));
    auto *connection = candidate->connection.get();
    if (xcb_connection_has_error(connection))
        return false;

    const auto *setup = xcb_get_setup(connection);
    auto roots = xcb_setup_roots_iterator(setup);
    for (int index = 0; index < screen && roots.rem; ++index)
        xcb_screen_next(&roots);
    if (!roots.rem)
        return false;

    const auto count = setup->max_keycode - setup->min_keycode + 1;
    const auto mapping = xcb_get_keyboard_mapping(connection, setup->min_keycode, count);
    XReply<xcb_get_keyboard_mapping_reply_t> keys(
        xcb_get_keyboard_mapping_reply(connection, mapping, nullptr), std::free);
    const auto modifiers = xcb_get_modifier_mapping(connection);
    XReply<xcb_get_modifier_mapping_reply_t> modKeys(
        xcb_get_modifier_mapping_reply(connection, modifiers, nullptr), std::free);
    if (!keys || !modKeys || !keys->keysyms_per_keycode)
        return false;

    const auto *symbols = xcb_get_keyboard_mapping_keysyms(keys.get());
    xcb_keycode_t key = 0;
    for (int index = 0; index < count; ++index) {
        if (symbols[index * keys->keysyms_per_keycode] == lowerD) {
            key = setup->min_keycode + index;
            break;
        }
    }
    if (!key)
        return false;

    uint16_t numLock = 0;
    const auto *modCodes = xcb_get_modifier_mapping_keycodes(modKeys.get());
    for (int mod = 0; mod < 8; ++mod) {
        for (int index = 0; index < modKeys->keycodes_per_modifier; ++index) {
            const auto code = modCodes[mod * modKeys->keycodes_per_modifier + index];
            if (code < setup->min_keycode || code > setup->max_keycode)
                continue;
            const auto *assigned = symbols + (code - setup->min_keycode) * keys->keysyms_per_keycode;
            for (int slot = 0; slot < keys->keysyms_per_keycode; ++slot) {
                if (assigned[slot] == numLockSymbol)
                    numLock |= 1u << mod;
            }
        }
    }
    numLock &= ~(shortcut | XCB_MOD_MASK_LOCK);

    for (const uint16_t locks : std::array<uint16_t, 4>{
             0, XCB_MOD_MASK_LOCK, numLock, uint16_t(XCB_MOD_MASK_LOCK | numLock)}) {
        const auto request = xcb_grab_key_checked(connection, false, roots.data->root,
                                                  shortcut | locks, key,
                                                  XCB_GRAB_MODE_ASYNC, XCB_GRAB_MODE_ASYNC);
        XReply<xcb_generic_error_t> error(xcb_request_check(connection, request), std::free);
        if (error)
            return false;
    }

    candidate->notifier = std::make_unique<QSocketNotifier>(xcb_get_file_descriptor(connection),
                                                            QSocketNotifier::Read);
    QObject::connect(candidate->notifier.get(), &QSocketNotifier::activated,
                     candidate->notifier.get(), [connection, key, activate = std::move(activate)] {
        while (auto *raw = xcb_poll_for_event(connection)) {
            XReply<xcb_generic_event_t> event(raw, std::free);
            if ((event->response_type & 0x7f) == XCB_KEY_PRESS &&
                reinterpret_cast<xcb_key_press_event_t *>(raw)->detail == key)
                activate();
        }
    });
    session = std::move(candidate);
    return true;
}
#elif defined(Q_OS_WIN)
#include <QAbstractNativeEventFilter>
#include <QCoreApplication>
#include <windows.h>

struct DailyHotkey::Session : public QAbstractNativeEventFilter
{
    int id = 0xCB01;
    bool registered = false;
    std::function<void()> callback;

    bool nativeEventFilter(const QByteArray &eventType, void *message, qintptr *) override
    {
        if (eventType != "windows_generic_MSG" && eventType != "windows_dispatcher_MSG")
            return false;
        auto *msg = static_cast<MSG *>(message);
        if (msg->message == WM_HOTKEY && static_cast<int>(msg->wParam) == id) {
            if (callback)
                callback();
            return true;
        }
        return false;
    }

    ~Session() override
    {
        if (auto *app = QCoreApplication::instance())
            app->removeNativeEventFilter(this);
        if (registered)
            UnregisterHotKey(nullptr, id);
    }
};

DailyHotkey::DailyHotkey() = default;
DailyHotkey::~DailyHotkey() = default;

bool DailyHotkey::start(std::function<void()> activate)
{
    if (session)
        return true;
    auto *app = QCoreApplication::instance();
    if (!app)
        return false;
    auto candidate = std::make_unique<Session>();
    candidate->callback = std::move(activate);
    if (!RegisterHotKey(nullptr, candidate->id, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'D'))
        return false;
    candidate->registered = true;
    app->installNativeEventFilter(candidate.get());
    session = std::move(candidate);
    return true;
}
#else
struct DailyHotkey::Session {};
DailyHotkey::DailyHotkey() = default;
DailyHotkey::~DailyHotkey() = default;
bool DailyHotkey::start(std::function<void()>)
{
    return false;
}
#endif

void DailyHotkey::stop()
{
    session.reset();
}
