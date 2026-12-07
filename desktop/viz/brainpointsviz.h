#pragma once

#include "vizcanvas.h"

#include "../atlas/atlasview.h"

#include <QPointer>
#include <QSet>

// Record points of the brain atlas on the GPU. Layered over an AtlasView, which keeps drawing the
// body, brain, spine and labels; this item reads the atlas's placed points (one per entry, on the
// cortex by folder, size from log(words) + link degree, alpha fading with age) and its camera
// matrix, so the two always line up. Up to 50,000 points render as instances with size and alpha
// per point. Selection draws one ring, review pending two; search matches pulse for 900 ms.
// Points outside the global period are left out.
//
// Mouse input stays with the atlas (orbit, pan, zoom); the canvas forwards hover with hoverAt().
class BrainPointsViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(AtlasView *atlas READ atlas WRITE setAtlas NOTIFY atlasChanged)
    Q_PROPERTY(QVariantList matches READ matches WRITE setMatches NOTIFY matchesChanged)
    Q_PROPERTY(int pointBudget READ pointBudget WRITE setPointBudget NOTIFY atlasChanged)
    Q_PROPERTY(int pointCount READ pointCount NOTIFY marksChanged)

public:
    explicit BrainPointsViz(QQuickItem *parent = nullptr);
    AtlasView *atlas() const { return source; }
    void setAtlas(AtlasView *atlas);
    QVariantList matches() const { return matchList; }
    void setMatches(const QVariantList &ids);
    int pointBudget() const { return budget; }
    void setPointBudget(int value);
    int pointCount() const { return shown; }
    // Pointer position from the atlas's own mouse handling; -1, -1 clears.
    Q_INVOKABLE void hoverAt(qreal x, qreal y);
    // Entry id under a point, or 0.
    Q_INVOKABLE qint64 entryAt(qreal x, qreal y) const;

signals:
    void atlasChanged();
    void matchesChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;
    bool animating() const override;

private:
    void followCamera();

    QPointer<AtlasView> source;
    QVariantList matchList;
    QSet<QString> matchKeys;
    QHash<QString, qint64> folderOf;
    QHash<QString, qint64> timeOf;
    QSet<QString> reviewKeys;
    int budget = 50000;
    int shown = 0;
};
