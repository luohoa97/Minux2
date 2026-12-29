/* Three programs that talk over the bus, or try to. What each one may do is in its needs
 * file, and which one this is in its name. */

#include <dbus/dbus.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define NAME "org.minux.Test"
#define PATH "/org/minux/Test"

static DBusError error = DBUS_ERROR_INIT;

static void check(int is_right, const char *what)
{
    if (!is_right) {
        printf("wrong: %s: %s\n", what, error.message ? error.message : "no error");
        exit(1);
    }
}

/* It must fail like that. */
static void check_error(const char *name, const char *what)
{
    check(dbus_error_has_name(&error, name), what);
    dbus_error_free(&error);
}

static void send_signal(DBusConnection *bus, const char *text)
{
    DBusMessage *message = dbus_message_new_signal(PATH, NAME, "Said");
    dbus_message_append_args(message, DBUS_TYPE_STRING, &text, DBUS_TYPE_INVALID);
    dbus_connection_send(bus, message, NULL);
    dbus_connection_flush(bus);
    dbus_message_unref(message);
}

/* Says everything back that it's told, to whoever said it and to everyone else. */
static int serve(DBusConnection *bus)
{
    int result = dbus_bus_request_name(bus, NAME, DBUS_NAME_FLAG_DO_NOT_QUEUE, &error);
    check(result == DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER, "own name");
    dbus_bus_request_name(bus, "org.minux.Other", 0, &error);
    check_error(DBUS_ERROR_ACCESS_DENIED, "another name");
    /* What came while it waited for an answer is there already. */
    do {
        DBusMessage *message;
        while ((message = dbus_connection_pop_message(bus))) {
            const char *text = "";
            if (dbus_message_is_method_call(message, NAME, "Say")) {
                dbus_message_get_args(message, &error, DBUS_TYPE_STRING, &text, DBUS_TYPE_INVALID);
                DBusMessage *reply = dbus_message_new_method_return(message);
                dbus_message_append_args(reply, DBUS_TYPE_STRING, &text, DBUS_TYPE_INVALID);
                dbus_connection_send(bus, reply, NULL);
                dbus_message_unref(reply);
                send_signal(bus, text);
            } else if (dbus_message_is_method_call(message, NAME, "End")) {
                return 0;
            }
            dbus_message_unref(message);
        }
    } while (dbus_connection_read_write(bus, -1));
    return 1;
}

static DBusMessage *call(DBusConnection *bus, const char *method, const char *text)
{
    DBusMessage *message = dbus_message_new_method_call(NAME, PATH, NAME, method);
    dbus_message_append_args(message, DBUS_TYPE_STRING, &text, DBUS_TYPE_INVALID);
    DBusMessage *reply = dbus_connection_send_with_reply_and_block(bus, message, 5000, &error);
    dbus_message_unref(message);
    return reply;
}

static int use(DBusConnection *bus)
{
    for (int i = 0; !dbus_bus_name_has_owner(bus, NAME, &error); i++) {
        check(i < 100, "nobody has the name");
        usleep(50000);
    }
    dbus_bus_add_match(bus, "type='signal',interface='" NAME "'", &error);
    check(!dbus_error_is_set(&error), "rule");
    /* More than fits through at once. */
    static char large[100000];
    memset(large, 'x', sizeof(large) - 1);
    const char *texts[] = {"hello", large};
    for (int i = 0; i < 2; i++) {
        const char *said = "";
        DBusMessage *reply = call(bus, "Say", texts[i]);
        check(reply != NULL, "call");
        dbus_message_get_args(reply, &error, DBUS_TYPE_STRING, &said, DBUS_TYPE_INVALID);
        check(!strcmp(said, texts[i]), "reply");
        DBusMessage *signal = NULL;
        do {
            signal = dbus_connection_pop_message(bus);
            if (signal && !dbus_message_is_signal(signal, NAME, "Said")) {
                dbus_message_unref(signal);
                signal = NULL;
            }
        } while (!signal && dbus_connection_read_write(bus, 5000));
        check(signal != NULL, "signal");
        dbus_message_get_args(signal, &error, DBUS_TYPE_STRING, &said, DBUS_TYPE_INVALID);
        check(!strcmp(said, texts[i]), "text of the signal");
    }
    dbus_bus_request_name(bus, NAME, 0, &error);
    check_error(DBUS_ERROR_ACCESS_DENIED, "name of the other one");
    puts("heard it");
    return 0;
}

/* For it, the others don't exist, and it hears nothing, whatever it asks for. */
static int spy(DBusConnection *bus)
{
    check(!dbus_bus_name_has_owner(bus, NAME, &error), "it sees the name");
    dbus_error_free(&error);
    check(!call(bus, "Say", "secret"), "it can call");
    check_error(DBUS_ERROR_SERVICE_UNKNOWN, "call");
    dbus_bus_add_match(bus, "eavesdrop=true", &error);
    dbus_error_free(&error);
    dbus_bus_add_match(bus, "type='signal'", &error);
    dbus_error_free(&error);
    puts("listening");
    fflush(stdout);
    /* The one that ends this program is the test. */
    while (dbus_connection_read_write(bus, 6000)) {
        DBusMessage *message = dbus_connection_pop_message(bus);
        if (!message)
            break;
        const char *from = dbus_message_get_sender(message);
        check(from && !strcmp(from, DBUS_SERVICE_DBUS), "it heard something");
        dbus_message_unref(message);
    }
    puts("heard nothing");
    return 0;
}

int main(int count, char **arguments)
{
    (void)count;
    DBusConnection *bus = dbus_bus_get_private(DBUS_BUS_SESSION, &error);
    check(bus != NULL, "no bus");
    dbus_connection_set_exit_on_disconnect(bus, FALSE);
    const char *name = strrchr(arguments[0], '/');
    name = name ? name + 1 : arguments[0];
    if (!strcmp(name, "bus-server"))
        return serve(bus);
    if (!strcmp(name, "bus-client"))
        return use(bus);
    return spy(bus);
}
