# QML tests with the Corpusbrain C++ types available.
QT += quick quickcontrols2 qml qmltest sql gui gui-private quick-private
CONFIG += c++17 warn_on
TARGET = tst_corpusbrain
SOURCES = runner.cpp ../atlas/mesh.cpp ../atlas/atlasview.cpp
HEADERS = ../atlas/mesh.h ../atlas/atlasview.h
RESOURCES = ../resources.qrc
VIZ = palettestore vizstate vizcanvas vizregistry barsviz rungridviz kindslistviz healthdotsviz \
      palettewheelviz wavesviz sparklineviz dayribbonviz spinerungsviz tableviz foldertreeviz \
      navigatorviz reviewlistviz versionstripviz sphereviz brainpointsviz brainmeshviz formengine
for(unit, VIZ) {
    SOURCES += ../viz/$${unit}.cpp
    HEADERS += ../viz/$${unit}.h
}
