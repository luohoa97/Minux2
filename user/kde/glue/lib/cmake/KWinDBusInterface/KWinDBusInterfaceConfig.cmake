# KWin installs these, but the packages that KWin needs need them first.
get_filename_component(kwin "${CMAKE_SOURCE_DIR}/../kwin/src" ABSOLUTE)
set(KWIN_INTERFACE "${kwin}/org.kde.KWin.xml")
set(KWIN_COMPOSITING_INTERFACE "${kwin}/org.kde.kwin.Compositing.xml")
set(KWIN_EFFECTS_INTERFACE "${kwin}/org.kde.kwin.Effects.xml")
file(GLOB_RECURSE KWIN_VIRTUALKEYBOARD_INTERFACE "${kwin}/org.kde.kwin.VirtualKeyboard.xml")
file(GLOB_RECURSE KWIN_TABLETMODE_INTERFACE "${kwin}/org.kde.KWin.TabletModeManager.xml")
file(GLOB_RECURSE KWIN_INPUTDEVICE_INTERFACE "${kwin}/org.kde.kwin.InputDevice.xml")
file(GLOB_RECURSE KWIN_NIGHTLIGHT_INTERFACE "${kwin}/org.kde.KWin.NightLight.xml")
