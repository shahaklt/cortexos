QT += quick webenginequick sql
CONFIG += c++17
TARGET = corpusbrain-desktop
SOURCES = main.cpp atlas/mesh.cpp atlas/atlasview.cpp platform/dailyhotkey.cpp
HEADERS = atlas/mesh.h atlas/atlasview.h platform/dailyhotkey.h
RESOURCES = resources.qrc
linux: LIBS += -lxcb
linux {
    QT += dbus
    SOURCES += platform/portalhotkey.cpp
    HEADERS += platform/portalhotkey.h
}
macx {
    QMAKE_MACOSX_DEPLOYMENT_TARGET = 14.0
    QMAKE_INFO_PLIST = ../packaging/macos/Info.plist
}
win32 {
    LIBS += -luser32
}
