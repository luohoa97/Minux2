// The buttons in the panel are KDE's own, without its shop: Minux doesn't have that, and its
// button would be empty. Plasma runs this once for each user, so what the user changes later
// stays.
for (const panel of panels()) {
    for (const tasks of panel.widgets("org.kde.plasma.icontasks")) {
        tasks.currentConfigGroup = ["General"];
        tasks.writeConfig("launchers", ["applications:systemsettings.desktop", "preferred://filemanager", "preferred://browser"]);
    }
}
