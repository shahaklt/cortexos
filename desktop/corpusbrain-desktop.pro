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
