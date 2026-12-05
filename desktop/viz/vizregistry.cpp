#include "vizregistry.h"

#include "barsviz.h"
#include "healthdotsviz.h"
#include "kindslistviz.h"
#include "palettestore.h"
#include "rungridviz.h"
#include "palettewheelviz.h"
#include "wavesviz.h"
#include "sparklineviz.h"
#include "dayribbonviz.h"
#include "spinerungsviz.h"
#include "tableviz.h"
#include "foldertreeviz.h"
#include "navigatorviz.h"
#include "reviewlistviz.h"
#include "versionstripviz.h"
#include "sphereviz.h"
#include "brainpointsviz.h"
#include "brainmeshviz.h"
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
    qmlRegisterType<DayRibbonViz>(module, 1, 0, "DayRibbonViz");
    qmlRegisterType<SpineRungsViz>(module, 1, 0, "SpineRungsViz");
    qmlRegisterType<TableViz>(module, 1, 0, "TableViz");
    qmlRegisterType<FolderTreeViz>(module, 1, 0, "FolderTreeViz");
    qmlRegisterType<NavigatorViz>(module, 1, 0, "NavigatorViz");
    qmlRegisterType<ReviewListViz>(module, 1, 0, "ReviewListViz");
    qmlRegisterType<VersionStripViz>(module, 1, 0, "VersionStripViz");
    qmlRegisterType<SphereViz>(module, 1, 0, "SphereViz");
    qmlRegisterType<BrainPointsViz>(module, 1, 0, "BrainPointsViz");
    qmlRegisterType<BrainMeshViz>(module, 1, 0, "BrainMeshViz");
    qmlRegisterSingletonInstance(module, 1, 0, "Palettes", PaletteStore::instance());
    qmlRegisterSingletonInstance(module, 1, 0, "VizState", VizState::instance());
    qmlRegisterSingletonType(QUrl(QStringLiteral("qrc:/viz/Tokens.qml")), module, 1, 0, "Tokens");
    // QML compositions of the vizs above, plus shared chrome.
    for (const auto *name : {"VizFrame", "MonoLabel", "SpectrumBar", "Dossier", "PaletteWheel", "Waves",
                             "Numbers", "MomentCard", "Navigator", "ReviewList", "DetailPanel", "JobDossier"}) {
        qmlRegisterType(QUrl(QStringLiteral("qrc:/viz/%1.qml").arg(QLatin1String(name))), module, 1, 0, name);
    }
}
