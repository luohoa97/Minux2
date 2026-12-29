// See KX11Extras.
#pragma once

#include <QGuiApplication>

typedef struct _XDisplay Display;

// Qt only declares it when it's built for X11. Asking for it returns nothing.
QT_BEGIN_NAMESPACE
namespace QNativeInterface {
struct QX11Application
{
    QT_DECLARE_NATIVE_INTERFACE(QX11Application, 1, QGuiApplication)
    virtual Display *display() const = 0;
};
}
QT_END_NAMESPACE
