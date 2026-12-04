QT += quick webenginequick
CONFIG += c++17
TARGET = corpusbrain-desktop
SOURCES = main.cpp atlas/mesh.cpp atlas/atlasview.cpp platform/dailyhotkey.cpp
HEADERS = atlas/mesh.h atlas/atlasview.h platform/dailyhotkey.h
RESOURCES = resources.qrc
linux: LIBS += -lxcb
