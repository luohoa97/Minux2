/* Part of Minux's C library. What is in memory: the program and its shared libraries. */
#pragma once
#include <elf.h>
#include <stddef.h>
#define ElfW(type) Elf64_##type
struct dl_phdr_info {
  Elf64_Addr dlpi_addr;
  const char *dlpi_name;
  const Elf64_Phdr *dlpi_phdr;
  Elf64_Half dlpi_phnum;
  unsigned long long dlpi_adds;
  unsigned long long dlpi_subs;
  size_t dlpi_tls_modid;
  void *dlpi_tls_data;
};
struct link_map {
  Elf64_Addr l_addr;
  char *l_name;
  Elf64_Dyn *l_ld;
  struct link_map *l_next, *l_prev;
};
#ifdef __cplusplus
extern "C"
#endif
int dl_iterate_phdr(int (*call)(struct dl_phdr_info *, size_t, void *), void *argument);
