QT += quick quickcontrols2 webenginequick sql gui gui-private quick-private
CONFIG += c++17
TARGET = corpusbrain-desktop
SOURCES = main.cpp atlas/mesh.cpp atlas/atlasview.cpp platform/dailyhotkey.cpp
HEADERS = atlas/mesh.h atlas/atlasview.h platform/dailyhotkey.h
RESOURCES = resources.qrc

# Visualization layer: one source/header pair per viz, see viz/vizcanvas.h.
VIZ = palettestore \
    vizstate \
    vizcanvas \
    vizregistry \
    barsviz \
    rungridviz \
    kindslistviz \
    healthdotsviz \
    palettewheelviz \
    wavesviz \
    sparklineviz \
    dayribbonviz \
    spinerungsviz \
    tableviz \
    foldertreeviz \
    navigatorviz \
    reviewlistviz \
    versionstripviz \
    sphereviz \
    brainpointsviz \
    brainmeshviz \
    formengine
for(unit, VIZ) {
    SOURCES += viz/$${unit}.cpp
    HEADERS += viz/$${unit}.h
}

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
