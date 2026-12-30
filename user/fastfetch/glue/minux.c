// What fastfetch asks in another way on every system, for Minux. What Minux has no answer for
// says so, and fastfetch leaves out that line.

#include "common/binary.h"
#include "common/color.h"
#include "common/io.h"
#include "common/netif.h"
#include "common/networking.h"
#include "detection/cpu/cpu.h"
#include "detection/cpuusage/cpuusage.h"
#include "detection/disk/disk.h"
#include "detection/gpu/gpu.h"
#include "detection/initsystem/initsystem.h"
#include "detection/localip/localip.h"
#include "detection/memory/memory.h"
#include "detection/packages/packages.h"
#include "detection/swap/swap.h"
#include "detection/users/users.h"
#include "logo/logo.h"

#include <cpuid.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/statvfs.h>

#define UNKNOWN "Minux doesn't tell"

/// In `main.rs`. In bytes.
bool minux_memory(uint64_t* total, uint64_t* free);

const char* ffDetectMemory(FFMemoryResult* ram) {
    uint64_t free;
    if (!minux_memory(&ram->bytesTotal, &free)) {
        return UNKNOWN;
    }
    ram->bytesUsed = ram->bytesTotal - free;
    return nullptr;
}

/// The processor says its name itself. Nobody tells programs how many of them Minux uses, so
/// that number stays out.
const char* ffDetectCPUImpl([[maybe_unused]] const FFCPUOptions* options, FFCPUResult* cpu) {
    uint32_t text[13] = {}, last, ignored;
    __cpuid(0x80000000, last, ignored, ignored, ignored);
    if (last >= 0x80000004) {
        for (uint32_t i = 0; i < 3; i++) {
            uint32_t* part = &text[4 * i];
            __cpuid(0x80000002 + i, part[0], part[1], part[2], part[3]);
        }
        ffStrbufSetS(&cpu->name, (const char*) text);
        ffStrbufTrimSpace(&cpu->name);
    }
    uint32_t vendor[4] = {};
    __cpuid(0, last, vendor[0], vendor[2], vendor[1]);
    ffStrbufSetS(&cpu->vendor, (const char*) vendor);
    ffCPUDetectByCpuid(cpu);
    return nullptr;
}

/// Only the disk with the user's home, and that through fastfetch's own directory in there,
/// because it has no other.
const char* ffDetectDisksImpl(FFDiskOptions* options, FFlist* disks) {
    const char* home = getenv("HOME");
    if (home == nullptr) {
        return "HOME isn't set";
    }
    if (options->folders.length &&
        !ffStrbufSeparatedContainS(&options->folders, home, FF_DISK_FOLDER_SEPARATOR)) {
        return nullptr;
    }
    FF_STRBUF_AUTO_DESTROY own = ffStrbufCreateF("%s/.config/fastfetch", home);
    struct statvfs room;
    if (statvfs(own.chars, &room) != 0) {
        return UNKNOWN;
    }
    FFDisk* disk = FF_LIST_ADD(FFDisk, *disks);
    *disk = (FFDisk) {
        .mountFrom = ffStrbufCreate(),
        .mountpoint = ffStrbufCreateS(home),
        // The file service adds ext3's journal to every disk. Only one that was too full for it
        // is still ext2, and nobody tells programs that.
        .filesystem = ffStrbufCreateStatic("ext3"),
        .name = ffStrbufCreate(),
        .type = FF_DISK_VOLUME_TYPE_REGULAR_BIT,
        .bytesTotal = room.f_blocks * room.f_frsize,
        .bytesFree = room.f_bavail * room.f_frsize,
        .filesTotal = (uint32_t) room.f_files,
        .filesUsed = (uint32_t) (room.f_files - room.f_ffree),
    };
    return nullptr;
}

const char* ffGetCpuUsageInfo([[maybe_unused]] FFlist* times) {
    return UNKNOWN;
}

const char* ffDetectGPUImpl([[maybe_unused]] const FFGPUOptions* options, [[maybe_unused]] FFlist* gpus) {
    return UNKNOWN;
}

const char* ffDetectInitSystem([[maybe_unused]] FFInitSystemResult* result) {
    return UNKNOWN;
}

const char* ffDetectLocalIps([[maybe_unused]] const FFLocalIpOptions* options, [[maybe_unused]] FFlist* results) {
    return UNKNOWN;
}

const char* ffDetectSwap([[maybe_unused]] FFlist* result) {
    return "Minux has no swap";
}

const char* ffDetectUsers([[maybe_unused]] FFUsersOptions* options, [[maybe_unused]] FFlist* users) {
    return UNKNOWN;
}

const char* ffDetectPackages([[maybe_unused]] FFPackagesResult* result, [[maybe_unused]] FFPackagesOptions* options) {
    return UNKNOWN;
}

/// For the versions of editors, which it isn't allowed to read.
const char* ffBinaryExtractStrings(
    [[maybe_unused]] const char* file,
    [[maybe_unused]] bool (*f)(const char* text, uint32_t length, void* data),
    [[maybe_unused]] void* data,
    [[maybe_unused]] uint32_t shortest) {
    return UNKNOWN;
}

bool ffNetifGetDefaultRouteImplV4([[maybe_unused]] FFNetifDefaultRouteResult* result) {
    return false;
}

bool ffNetifGetDefaultRouteImplV6([[maybe_unused]] FFNetifDefaultRouteResult* result) {
    return false;
}

/// For the weather and the public address. It has no network, on purpose.
const char* ffNetworkingSendHttpRequest(
    [[maybe_unused]] FFNetworkingState* state,
    [[maybe_unused]] const char* host,
    [[maybe_unused]] uint16_t port,
    [[maybe_unused]] const char* path,
    [[maybe_unused]] const char* headers) {
    return "fastfetch has no network on Minux";
}

const char* ffNetworkingRecvHttpResponse(
    [[maybe_unused]] FFNetworkingState* state,
    [[maybe_unused]] FFstrbuf* buffer) {
    return "fastfetch has no network on Minux";
}

/// Puts Minux's logo in front of the others with an M. It's a file, so a distro can bring its
/// own. Fastfetch takes this one if `ID` or `ID_LIKE` in `os-release` is `minux`.
static void add_logo(void) {
    static FFstrbuf lines;
    ffStrbufInit(&lines);
    if (!ffReadFileBuffer("/usr/share/fastfetch/logo.txt", &lines)) {
        return;
    }
    ffStrbufTrimRight(&lines, '\n');
    const FFlogo** place = &ffLogoBuiltins['M' - 'A'];
    size_t count = 0;
    while ((*place)[count].names[0] != nullptr) {
        count++;
    }
    // With the empty one at the end.
    FFlogo* all = calloc(count + 2, sizeof(FFlogo));
    if (all == nullptr) {
        return;
    }
    all[0] = (FFlogo) {
        .names = { "Minux" },
        .lines = lines.chars,
        .colors = { FF_COLOR_FG_CYAN, FF_COLOR_FG_BLUE },
        .colorKeys = FF_COLOR_FG_CYAN,
        .colorTitle = FF_COLOR_FG_BLUE,
    };
    memcpy(&all[1], *place, count * sizeof(FFlogo));
    *place = all;
}

int fastfetch_main(int count, char** arguments);

int main(int count, char** arguments) {
    add_logo();
    return fastfetch_main(count, arguments);
}
