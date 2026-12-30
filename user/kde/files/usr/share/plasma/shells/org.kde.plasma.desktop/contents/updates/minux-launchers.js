// The buttons in the panel. KDE's own list has its settings and its shop, which Minux doesn't
// have. Plasma runs this once for each user, so what the user changes later stays.
for (const panel of panels()) {
    for (const tasks of panel.widgets("org.kde.plasma.icontasks")) {
        tasks.currentConfigGroup = ["General"];
        tasks.writeConfig("launchers", [
            "preferred://filemanager",
            "preferred://browser",
            "applications:org.kde.konsole.desktop",
        ]);
    }
}
