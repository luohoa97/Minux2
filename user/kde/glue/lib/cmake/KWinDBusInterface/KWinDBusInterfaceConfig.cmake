# KWin installs these, but the packages that KWin needs need them first. From KWin 6.7.5.
set(minux_interfaces "${CMAKE_CURRENT_LIST_DIR}/../../../interfaces")
set(KWIN_INTERFACE "${minux_interfaces}/org.kde.KWin.xml")
set(KWIN_COMPOSITING_INTERFACE "${minux_interfaces}/org.kde.kwin.Compositing.xml")
set(KWIN_EFFECTS_INTERFACE "${minux_interfaces}/org.kde.kwin.Effects.xml")
set(KWIN_VIRTUALKEYBOARD_INTERFACE "${minux_interfaces}/org.kde.kwin.VirtualKeyboard.xml")
set(KWIN_TABLETMODE_INTERFACE "${minux_interfaces}/org.kde.KWin.TabletModeManager.xml")
set(KWIN_INPUTDEVICE_INTERFACE "${minux_interfaces}/org.kde.kwin.InputDevice.xml")
set(KWIN_NIGHTLIGHT_INTERFACE "${minux_interfaces}/org.kde.KWin.NightLight.xml")
