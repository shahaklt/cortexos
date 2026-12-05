QT += quick webenginequick sql gui gui-private
CONFIG += c++17
TARGET = corpusbrain-desktop
SOURCES = main.cpp atlas/mesh.cpp atlas/atlasview.cpp platform/dailyhotkey.cpp \
    viz/palettestore.cpp viz/vizstate.cpp viz/vizcanvas.cpp viz/barsviz.cpp
HEADERS = atlas/mesh.h atlas/atlasview.h platform/dailyhotkey.h \
    viz/palettestore.h viz/vizstate.h viz/vizcanvas.h viz/barsviz.h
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
