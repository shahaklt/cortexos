#ifndef CORPUSBRAIN_DAILYHOTKEY_H
#define CORPUSBRAIN_DAILYHOTKEY_H

#include <functional>
#include <memory>

class DailyHotkey
{
public:
    DailyHotkey();
    ~DailyHotkey();
    bool start(std::function<void()> activate);
    void stop();

private:
    struct Session;
    std::unique_ptr<Session> session;
};

#endif
