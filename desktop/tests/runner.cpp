// QML test runner with the Corpusbrain types registered, so tests can load the shell and vizs.
// Build: qmake tests.pro && nmake release; run: tst_corpusbrain -input <dir with tst_*.qml>.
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
        QCoreApplication::setOrganizationName(QStringLiteral("corpusbrain-tests"));
        QCoreApplication::setApplicationName(QStringLiteral("corpusbrain-tests"));
        registerVizTypes();
        qmlRegisterType<AtlasView>("Corpusbrain", 1, 0, "AtlasView");
    }
    void qmlEngineAvailable(QQmlEngine *engine)
    {
        engine->rootContext()->setContextProperty("startupView", QString());
        engine->rootContext()->setContextProperty("galleryPage", QString());
        engine->rootContext()->setContextProperty("atlasInputPath", QString());
    }
};

QUICK_TEST_MAIN_WITH_SETUP(corpusbrain, Setup)

#include "runner.moc"
