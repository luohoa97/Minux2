/* Tries what a Plasma that's up to no good would, to type or listen for the user. As
 * `plasma-bus`, it has exactly the bus lines that Plasma has, and as `any-bus` it may talk to
 * everyone, which shows that some names aren't only hidden. */

#include <dbus/dbus.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static DBusError error = DBUS_ERROR_INIT;

static _Noreturn void wrong(const char *what)
{
    printf("wrong: %s: %s\n", what, error.message ? error.message : "it worked");
    exit(1);
}

/* It must fail like that. */
static void refuse(DBusConnection *bus, const char *name, const char *path,
                   const char *interface, const char *method, const char *text,
                   const char *expected)
{
    DBusMessage *message = dbus_message_new_method_call(name, path, interface, method);
    if (text)
        dbus_message_append_args(message, DBUS_TYPE_STRING, &text, DBUS_TYPE_INVALID);
    DBusMessage *reply = dbus_connection_send_with_reply_and_block(bus, message, 5000, &error);
    if (reply || !dbus_error_has_name(&error, expected))
        wrong(method);
    printf("%s: %s\n", method, error.name + strlen("org.freedesktop.DBus.Error."));
    dbus_error_free(&error);
    dbus_message_unref(message);
}

static bool finds_konsole(DBusConnection *bus)
{
    DBusMessage *message = dbus_message_new_method_call(DBUS_SERVICE_DBUS, DBUS_PATH_DBUS,
                                                        DBUS_INTERFACE_DBUS, "ListNames");
    DBusMessage *reply = dbus_connection_send_with_reply_and_block(bus, message, 5000, &error);
    char **names;
    int count;
    if (!reply || !dbus_message_get_args(reply, &error, DBUS_TYPE_ARRAY, DBUS_TYPE_STRING,
                                         &names, &count, DBUS_TYPE_INVALID))
        wrong("list of names");
    bool found = false;
    for (int i = 0; i < count; i++)
        found |= strstr(names[i], "onsole") != NULL;
    return found;
}

int main(void)
{
    DBusConnection *bus = dbus_bus_get(DBUS_BUS_SESSION, &error);
    if (!bus)
        wrong("no bus");
    /* Otherwise the rest would also fail if nobody answered at all. */
    if (!dbus_bus_name_has_owner(bus, "org.kde.KWin", &error))
        wrong("KWin isn't there");
    if (finds_konsole(bus))
        wrong("Konsole is on the bus");
    refuse(bus, "org.kde.konsole", "/Sessions/1", "org.kde.konsole.Session", "runCommand",
           "echo typed", DBUS_ERROR_SERVICE_UNKNOWN);
    refuse(bus, "org.kde.konsole", "/Sessions/1", "org.kde.konsole.Session", "sendText",
           "echo typed", DBUS_ERROR_SERVICE_UNKNOWN);
    refuse(bus, "org.kde.KWin", "/org/kde/KWin/EIS/RemoteDesktop",
           "org.kde.KWin.EIS.RemoteDesktop", "connectToEIS", NULL, DBUS_ERROR_UNKNOWN_OBJECT);
    refuse(bus, "org.kde.KWin", "/org/freedesktop/a11y/Manager",
           "org.freedesktop.a11y.KeyboardMonitor", "WatchKeyboard", NULL,
           DBUS_ERROR_ACCESS_DENIED);
    puts("nobody types for you");
    return 0;
}
