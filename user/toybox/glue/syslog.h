/* For toybox. Minux has none of this, so everything here fails. */
#pragma once

#define LOG_PID 1
#define LOG_DAEMON 24
#define LOG_AUTH 32

void openlog(const char *name, int options, int facility);
void syslog(int priority, const char *format, ...);
