// Which programs can open a file. LXQt asks GLib for this, and ours has no such part. This
// reads the same files: what each program says in its `.desktop` file, and what the user
// chose in `mimeapps.list`.

#include "xdgmimeappsglibbackend.h"

#include "xdgdesktopfile.h"
#include "xdgdirs.h"

#include <QDirIterator>
#include <QFile>
#include <QFileInfo>
#include <QMap>
#include <QSet>
#include <QTextStream>

using namespace Qt::StringLiterals;

namespace {

const QString DEFAULTS = u"Default Applications"_s;
const QString ADDED = u"Added Associations"_s;
const QString REMOVED = u"Removed Associations"_s;

using Section = QMap<QString, QStringList>;
using List = QMap<QString, Section>;

QString userFile()
{
    return XdgDirs::configHome(true) + "/mimeapps.list"_L1;
}

/// Reads one `mimeapps.list`. What was read before it counts first.
void read(const QString &path, List &list)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text))
        return;
    QTextStream text(&file);
    QString line, section;
    while (text.readLineInto(&line)) {
        line = line.trimmed();
        if (line.startsWith(u'[') && line.endsWith(u']')) {
            section = line.sliced(1, line.size() - 2);
            continue;
        }
        const qsizetype equals = line.indexOf(u'=');
        if (equals <= 0 || line.startsWith(u'#'))
            continue;
        QStringList &names = list[section][line.first(equals).trimmed()];
        names += line.sliced(equals + 1).split(u';', Qt::SkipEmptyParts);
        names.removeDuplicates();
    }
}

bool write(const List &list)
{
    QByteArray content;
    QTextStream text(&content);
    for (auto section = list.begin(); section != list.end(); ++section) {
        text << '[' << section.key() << "]\n";
        for (auto type = section->begin(); type != section->end(); ++type) {
            if (!type->isEmpty())
                text << type.key() << '=' << type->join(u';') << ";\n";
        }
        text << '\n';
    }
    text.flush();

    // The settings page has only this file, and not the directory for a new one beside it. So
    // this can't be a QSaveFile, whose way around that needs an errno that Minux doesn't give.
    QFile file(userFile());
    return file.open(QIODevice::WriteOnly) && file.write(content) == content.size()
        && file.flush();
}

/// The user's file, then those of the system.
List choices()
{
    List list;
    read(userFile(), list);
    const QStringList directories = XdgDirs::configDirs(u"/mimeapps.list"_s);
    for (const QString &path : directories)
        read(path, list);
    return list;
}

List userChoices()
{
    List list;
    read(userFile(), list);
    return list;
}

/// The name of a `.desktop` file in those lists.
QString nameOf(const XdgDesktopFile &app)
{
    return XdgDesktopFile::id(app.fileName(), false);
}

void deleteOthers(const QList<XdgDesktopFile *> &apps, const XdgDesktopFile *keep)
{
    for (XdgDesktopFile *app : apps) {
        if (app != keep)
            delete app;
    }
}

} // namespace

XdgMimeAppsGLibBackend::XdgMimeAppsGLibBackend(QObject *parent)
    : XdgMimeAppsBackendInterface(parent)
    , mWatcher(nullptr)
{
}

XdgMimeAppsGLibBackend::~XdgMimeAppsGLibBackend() = default;

QList<XdgDesktopFile *> XdgMimeAppsGLibBackend::allApps()
{
    QList<XdgDesktopFile *> apps;
    QSet<QString> seen;
    // A program of the user comes before one of the system with the same name.
    QStringList directories{XdgDirs::dataHome(false)};
    directories += XdgDirs::dataDirs();
    for (const QString &directory : std::as_const(directories)) {
        QDirIterator files(directory + "/applications"_L1, {u"*.desktop"_s}, QDir::Files,
                           QDirIterator::Subdirectories);
        while (files.hasNext()) {
            auto app = std::make_unique<XdgDesktopFile>();
            if (!app->load(files.next()) || !app->isValid())
                continue;
            const QString name = nameOf(*app);
            if (seen.contains(name))
                continue;
            seen.insert(name);
            apps.append(app.release());
        }
    }
    return apps;
}

QList<XdgDesktopFile *> XdgMimeAppsGLibBackend::apps(const QString &mimeType)
{
    const List list = choices();
    const QStringList chosen = list.value(DEFAULTS).value(mimeType);
    const QStringList added = list.value(ADDED).value(mimeType);
    const QStringList removed = list.value(REMOVED).value(mimeType);
    QMap<qsizetype, QList<XdgDesktopFile *>> found;
    const QList<XdgDesktopFile *> all = allApps();
    for (XdgDesktopFile *app : all) {
        const QString name = nameOf(*app);
        const QStringList order = chosen + added;
        const qsizetype place = order.indexOf(name);
        const bool can = app->mimeTypes().contains(mimeType) && !removed.contains(name);
        if (place >= 0)
            found[place].append(app);
        else if (can)
            found[order.size()].append(app);
        else
            delete app;
    }
    QList<XdgDesktopFile *> result;
    for (const auto &apps : std::as_const(found))
        result += apps;
    return result;
}

QList<XdgDesktopFile *> XdgMimeAppsGLibBackend::recommendedApps(const QString &mimeType)
{
    return apps(mimeType);
}

QList<XdgDesktopFile *> XdgMimeAppsGLibBackend::fallbackApps(const QString &)
{
    // Every program that says it can open the type is already recommended.
    return {};
}

XdgDesktopFile *XdgMimeAppsGLibBackend::defaultApp(const QString &mimeType)
{
    const QList<XdgDesktopFile *> all = apps(mimeType);
    XdgDesktopFile *first = all.value(0);
    deleteOthers(all, first);
    return first;
}

bool XdgMimeAppsGLibBackend::addAssociation(const QString &mimeType, const XdgDesktopFile &app)
{
    List list = userChoices();
    const QString name = nameOf(app);
    list[REMOVED][mimeType].removeAll(name);
    QStringList &names = list[ADDED][mimeType];
    if (!names.contains(name))
        names.append(name);
    if (!write(list))
        return false;
    Q_EMIT changed();
    return true;
}

bool XdgMimeAppsGLibBackend::removeAssociation(const QString &mimeType, const XdgDesktopFile &app)
{
    List list = userChoices();
    const QString name = nameOf(app);
    list[DEFAULTS][mimeType].removeAll(name);
    list[ADDED][mimeType].removeAll(name);
    QStringList &names = list[REMOVED][mimeType];
    if (!names.contains(name))
        names.append(name);
    if (!write(list))
        return false;
    Q_EMIT changed();
    return true;
}

bool XdgMimeAppsGLibBackend::reset(const QString &mimeType)
{
    List list = userChoices();
    for (const QString &section : {DEFAULTS, ADDED, REMOVED})
        list[section].remove(mimeType);
    if (!write(list))
        return false;
    Q_EMIT changed();
    return true;
}

bool XdgMimeAppsGLibBackend::setDefaultApp(const QString &mimeType, const XdgDesktopFile &app)
{
    List list = userChoices();
    const QString name = nameOf(app);
    list[REMOVED][mimeType].removeAll(name);
    QStringList &names = list[DEFAULTS][mimeType];
    names.removeAll(name);
    names.prepend(name);
    if (!write(list))
        return false;
    Q_EMIT changed();
    return true;
}
