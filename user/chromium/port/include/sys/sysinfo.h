/* What sysconf knows, as Linux tells it. */
#pragma once
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
struct sysinfo {
  long uptime;
  unsigned long loads[3];
  unsigned long totalram, freeram, sharedram, bufferram, totalswap, freeswap;
  unsigned short procs;
  unsigned long totalhigh, freehigh;
  unsigned mem_unit;
};
static inline int sysinfo(struct sysinfo *result) {
  struct sysinfo all = {};
  struct timespec now;
  clock_gettime(CLOCK_MONOTONIC, &now);
  all.uptime = now.tv_sec;
  all.totalram = (unsigned long)sysconf(_SC_PHYS_PAGES);
  all.freeram = (unsigned long)sysconf(_SC_AVPHYS_PAGES);
  all.procs = 1;
  all.mem_unit = (unsigned)sysconf(_SC_PAGESIZE);
  *result = all;
  return 0;
}
static inline int get_nprocs(void) { return (int)sysconf(_SC_NPROCESSORS_ONLN); }
static inline int get_nprocs_conf(void) { return (int)sysconf(_SC_NPROCESSORS_CONF); }
