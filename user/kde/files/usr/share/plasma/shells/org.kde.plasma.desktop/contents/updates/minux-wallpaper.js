// Gives Plasma the picture that every desktop of Minux shows. Plasma runs this once for
// each user, so a picture that the user chooses later stays.
for (const desktop of desktops()) {
    desktop.wallpaperPlugin = "org.kde.image";
    desktop.currentConfigGroup = ["Wallpaper", "org.kde.image", "General"];
    desktop.writeConfig("Image", "file:///usr/share/backgrounds/default.png");
}
