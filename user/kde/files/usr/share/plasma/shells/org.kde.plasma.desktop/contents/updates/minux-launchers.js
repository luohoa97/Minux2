// The buttons in the panel are KDE's own, without its settings and its shop: Minux doesn't have
// these, and their buttons would be empty. Plasma runs this once for each user, so what the user
// changes later stays.
for (const panel of panels()) {
    for (const tasks of panel.widgets("org.kde.plasma.icontasks")) {
        tasks.currentConfigGroup = ["General"];
        tasks.writeConfig("launchers", ["preferred://filemanager", "preferred://browser"]);
    }
}
