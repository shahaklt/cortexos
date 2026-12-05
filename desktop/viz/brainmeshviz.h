#pragma once

#include "vizcanvas.h"

#include "../atlas/atlasview.h"

#include <QPointer>

// The anatomy under the record points, on the GPU: skull, spine and ribs, cord, brainstem,
// cerebellum and cortex as sampled vertices, with the same budgets, level of detail and fades the
// atlas used to paint on the CPU. Geometry is built once per level of detail; orbiting only moves
// the transform and the zoom-dependent fades only touch the small state buffer.
class BrainMeshViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(AtlasView *atlas READ atlas WRITE setAtlas NOTIFY atlasChanged)

public:
    explicit BrainMeshViz(QQuickItem *parent = nullptr);
    AtlasView *atlas() const { return source; }
    void setAtlas(AtlasView *atlas);

signals:
    void atlasChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &key) const override;

private:
    void follow();

    QPointer<AtlasView> source;
    AtlasView::MeshState built;
    AtlasView::MeshState current;
};
