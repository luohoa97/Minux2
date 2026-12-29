// Much of KDE asks the bus something without a look whether there is one, and Qt has a null
// pointer for it then. This hands out one that answers every question with an error.

#include <QDBusConnection>
#include <QDBusConnectionInterface>

// The linker sends the calls of `QDBusConnection::interface` here, and those from here to Qt.
extern "C" QDBusConnectionInterface *
__real__ZNK15QDBusConnection9interfaceEv(const QDBusConnection *);
// Only Qt may make one, so this is its constructor by its name for the linker.
extern "C" void _ZN24QDBusConnectionInterfaceC1ERK15QDBusConnectionP7QObject(
    void *, const QDBusConnection &, QObject *);

extern "C" QDBusConnectionInterface *
__wrap__ZNK15QDBusConnection9interfaceEv(const QDBusConnection *connection)
{
    if (QDBusConnectionInterface *real = __real__ZNK15QDBusConnection9interfaceEv(connection))
        return real;
    alignas(QDBusConnectionInterface) static char place[sizeof(QDBusConnectionInterface)];
    static auto *stand_in = [connection] {
        _ZN24QDBusConnectionInterfaceC1ERK15QDBusConnectionP7QObject(place, *connection, nullptr);
        return reinterpret_cast<QDBusConnectionInterface *>(place);
    }();
    return stand_in;
}
