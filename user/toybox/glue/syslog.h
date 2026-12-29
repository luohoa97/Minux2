/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

#include <stdarg.h>

#define LOG_PID 1
#define LOG_DAEMON 24
#define LOG_AUTH 32

void openlog(const char *name, int options, int facility);
void syslog(int priority, const char *format, ...);
void vsyslog(int priority, const char *format, va_list arguments);
void closelog(void);
