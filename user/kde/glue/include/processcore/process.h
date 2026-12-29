/* Stands in for KDE's library about processes, which reads Linux's /proc. No program here can
 * see the processes of others, so there are never any. */
#pragma once

#include <QString>

namespace KSysGuard {
struct Process {
    qlonglong parentPid() const { return -1; }
    qlonglong pid() const { return -1; }
    QString cGroup() const { return {}; }
};
}
