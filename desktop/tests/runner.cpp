// QML test runner with the CortexOS types registered, so tests can load the shell and vizs.
// Build: qmake tests.pro && nmake release; run: tst_cortexos -input <dir with tst_*.qml>.
#include "../viz/vizregistry.h"
#include "../atlas/atlasview.h"

#include <QCoreApplication>
#include <QQmlContext>
#include <QQuickStyle>
#include <QQmlEngine>
#include <QtQuickTest/quicktest.h>

class Setup : public QObject
{
    Q_OBJECT
public slots:
    void applicationAvailable()
    {
        // Same controls style as the app.
        QQuickStyle::setStyle(QStringLiteral("Fusion"));
        QCoreApplication::setOrganizationName(QStringLiteral("cortexos-tests"));
        QCoreApplication::setApplicationName(QStringLiteral("cortexos-tests"));
        registerVizTypes();
        qmlRegisterType<AtlasView>("CortexOS", 1, 0, "AtlasView");
    }
    void qmlEngineAvailable(QQmlEngine *engine)
    {
        engine->rootContext()->setContextProperty("startupView", QString());
        engine->rootContext()->setContextProperty("galleryPage", QString());
        engine->rootContext()->setContextProperty("atlasInputPath", QString());
    }
};

QUICK_TEST_MAIN_WITH_SETUP(cortexos, Setup)

#include "runner.moc"
