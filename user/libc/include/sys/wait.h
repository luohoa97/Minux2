/* Part of Minux's C library. */
#pragma once

#include <signal.h>

#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

#define WNOHANG 1
#define WUNTRACED 2
#define WEXITED 4
#define WNOWAIT 0x1000000

typedef enum { P_ALL, P_PID, P_PGID, P_PIDFD } idtype_t;

#define WIFEXITED(status) (((status) & 0x7f) == 0)
#define WEXITSTATUS(status) ((status) >> 8 & 0xff)
#define WIFSIGNALED(status) (((status) & 0x7f) != 0)
#define WTERMSIG(status) ((status) & 0x7f)
/* Nothing stops programs. */
#define WIFSTOPPED(status) 0
#define WSTOPSIG(status) 0

/* For programs from <spawn.h>. */
pid_t wait(int *status);
pid_t waitpid(pid_t which, int *status, int options);
struct rusage;
pid_t wait3(int *status, int options, struct rusage *usage);
pid_t wait4(pid_t which, int *status, int options, struct rusage *usage);
int waitid(idtype_t kind, id_t which, siginfo_t *about, int options);
#define WCONTINUED 8
#define WCOREDUMP(status) 0
#define WIFCONTINUED(status) 0
#define W_EXITCODE(code, number) ((code) << 8 | (number))

#ifdef __cplusplus
}
#endif
