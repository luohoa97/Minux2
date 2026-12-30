/* Asks sessiond what desktops ask systemd-logind, with the same library. */

#include <dbus/dbus.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define NAME "org.freedesktop.login1"
#define PATH "/org/freedesktop/login1"

static DBusError error = DBUS_ERROR_INIT;
static DBusConnection *bus;

static void check(int is_right, const char *what)
{
    if (!is_right) {
        printf("wrong: %s: %s\n", what, error.message ? error.message : "no error");
        exit(1);
    }
}

/* The arguments are as for dbus_message_append_args. */
static DBusMessage *call(const char *path, const char *interface, const char *method, int type, ...)
{
    DBusMessage *message = dbus_message_new_method_call(NAME, path, interface, method);
    va_list arguments;
    va_start(arguments, type);
    dbus_message_append_args_valist(message, type, arguments);
    va_end(arguments);
    dbus_error_free(&error);
    DBusMessage *reply = dbus_connection_send_with_reply_and_block(bus, message, 5000, &error);
    dbus_message_unref(message);
    return reply;
}

static void check_can(const char *method, const char *expected)
{
    const char *answer = "";
    DBusMessage *reply = call(PATH, NAME ".Manager", method, DBUS_TYPE_INVALID);
    check(reply != NULL, method);
    dbus_message_get_args(reply, &error, DBUS_TYPE_STRING, &answer, DBUS_TYPE_INVALID);
    check(!strcmp(answer, expected), method);
    dbus_message_unref(reply);
}

int main(void)
{
    bus = dbus_bus_get_private(DBUS_BUS_SYSTEM, &error);
    check(bus != NULL, "no bus");
    dbus_connection_set_exit_on_disconnect(bus, FALSE);
    check(dbus_bus_name_has_owner(bus, NAME, &error), "nobody has the name");

    check_can("CanPowerOff", "yes");
    check_can("CanReboot", "yes");
    check_can("CanSuspend", "na");
    check_can("CanHibernate", "na");

    dbus_bool_t yes = TRUE;
    check(!call(PATH, NAME ".Manager", "Suspend", DBUS_TYPE_BOOLEAN, &yes, DBUS_TYPE_INVALID),
          "it sleeps");
    check(dbus_error_has_name(&error, NAME ".SleepVerbNotSupported"), "Suspend");

    /* The user's, from init through accounts. */
    const char *id = "auto";
    const char *path = "";
    DBusMessage *reply =
        call(PATH, NAME ".Manager", "GetSession", DBUS_TYPE_STRING, &id, DBUS_TYPE_INVALID);
    check(reply != NULL, "GetSession");
    check(dbus_message_get_args(reply, &error, DBUS_TYPE_OBJECT_PATH, &path, DBUS_TYPE_INVALID),
          "path");
    const char *interface = NAME ".Session";
    const char *property = "Name";
    const char *name = "";
    DBusMessageIter values, value;
    DBusMessage *get = call(path, "org.freedesktop.DBus.Properties", "Get", DBUS_TYPE_STRING,
                            &interface, DBUS_TYPE_STRING, &property, DBUS_TYPE_INVALID);
    check(get != NULL, "Get");
    dbus_message_iter_init(get, &values);
    dbus_message_iter_recurse(&values, &value);
    check(dbus_message_iter_get_arg_type(&value) == DBUS_TYPE_STRING, "type of the name");
    dbus_message_iter_get_basic(&value, &name);
    check(!strcmp(name, "me"), name);

    /* Nobody may believe that the screen is locked when it isn't. */
    check(!call(path, interface, "Lock", DBUS_TYPE_INVALID), "it locks");
    check(dbus_error_has_name(&error, DBUS_ERROR_NOT_SUPPORTED), "Lock");
    check(!call(path, interface, "Unlock", DBUS_TYPE_INVALID), "it unlocks");
    check(dbus_error_has_name(&error, DBUS_ERROR_ACCESS_DENIED), "Unlock");
    puts("all as expected");
    return 0;
}
