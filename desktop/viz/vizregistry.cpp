#include "vizregistry.h"

#include "barsviz.h"
#include "healthdotsviz.h"
#include "kindslistviz.h"
#include "palettestore.h"
#include "rungridviz.h"
#include "palettewheelviz.h"
#include "wavesviz.h"
#include "sparklineviz.h"
#include "vizcanvas.h"
#include "vizstate.h"

#include <QQmlEngine>
#include <QUrl>

void registerVizTypes()
{
    constexpr auto module = "Corpusbrain";
    qmlRegisterUncreatableType<VizCanvas>(module, 1, 0, "VizCanvas", QStringLiteral("VizCanvas is a base class"));
    qmlRegisterType<BarsViz>(module, 1, 0, "BarsViz");
    qmlRegisterType<RunGridViz>(module, 1, 0, "RunGridViz");
    qmlRegisterType<KindsListViz>(module, 1, 0, "KindsListViz");
    qmlRegisterType<HealthDotsViz>(module, 1, 0, "HealthDotsViz");
    qmlRegisterType<PaletteWheelViz>(module, 1, 0, "PaletteWheelViz");
    qmlRegisterType<WavesViz>(module, 1, 0, "WavesViz");
    qmlRegisterType<SparklineViz>(module, 1, 0, "SparklineViz");
    qmlRegisterSingletonInstance(module, 1, 0, "Palettes", PaletteStore::instance());
    qmlRegisterSingletonInstance(module, 1, 0, "VizState", VizState::instance());
    qmlRegisterSingletonType(QUrl(QStringLiteral("qrc:/viz/Tokens.qml")), module, 1, 0, "Tokens");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/VizFrame.qml")), module, 1, 0, "VizFrame");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/MonoLabel.qml")), module, 1, 0, "MonoLabel");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/PaletteWheel.qml")), module, 1, 0, "PaletteWheel");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/Waves.qml")), module, 1, 0, "Waves");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/Numbers.qml")), module, 1, 0, "Numbers");
    qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/SpectrumBar.qml")), module, 1, 0, "SpectrumBar");
}
