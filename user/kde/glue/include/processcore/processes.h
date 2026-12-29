#pragma once

#include "process.h"

namespace KSysGuard {
struct Processes {
    void updateOrAddProcess(qlonglong) {}
    void updateAllProcesses() {}
    Process *getProcess(qlonglong) const { return nullptr; }
};
}
