#pragma once

#include "mesh.h"
#include <QQuickPaintedItem>
#include <QVariantList>
#include <QMatrix4x4>
#include <QElapsedTimer>
#include <QTimer>
#include <QVariantAnimation>
#include <QSet>

QColor recordColour(const QString &property, const QString &key, const QString &palette);

class AtlasView : public QQuickPaintedItem
{
    Q_OBJECT
    Q_PROPERTY(QString dataPalette WRITE setDataPalette)
    Q_PROPERTY(QString atlasPath WRITE setAtlasPath)
    Q_PROPERTY(QVariantList records WRITE setRecords)
    Q_PROPERTY(qint64 selected READ selected WRITE setSelected NOTIFY selectedChanged)
    Q_PROPERTY(QVariantList rungs WRITE setRungs)
    Q_PROPERTY(qint64 ribbonTime WRITE setRibbonTime)
    Q_PROPERTY(qint64 dayStart WRITE setDayStart)
    Q_PROPERTY(qint64 dayEnd WRITE setDayEnd)
    Q_PROPERTY(bool brainFocused READ brainFocused WRITE setBrainFocused NOTIFY brainFocusedChanged)
    Q_PROPERTY(QVariantList links WRITE setLinks)
    Q_PROPERTY(bool neurons READ neurons WRITE setNeurons NOTIFY neuronsChanged)
    Q_PROPERTY(bool filterActive WRITE setFilterActive)
    Q_PROPERTY(QVariantList filterIds WRITE setFilterIds)
    Q_PROPERTY(QString form WRITE setForm)
    Q_PROPERTY(qreal brightness WRITE setBrightness)
    Q_PROPERTY(int quality WRITE setQuality)
    Q_PROPERTY(QString labels WRITE setLabels)
    Q_PROPERTY(QString error READ error NOTIFY errorChanged)
    // False when a BrainPointsViz draws the record points on the GPU; the atlas keeps the mesh.
    Q_PROPERTY(bool drawPoints READ drawPoints WRITE setDrawPoints NOTIFY viewChanged)
    // False when a BrainMeshViz draws the anatomy vertices on the GPU.
    Q_PROPERTY(bool drawMesh READ drawMesh WRITE setDrawMesh NOTIFY viewChanged)

public:
    struct GpuPoint {
        qint64 id;
        QVector3D position;
        QColor colour;
        float radius;
        bool reviewPending;
        bool visible;
        qint64 folder;
        bool unfiled;
        qint64 time;
    };

    explicit AtlasView(QQuickItem *parent = nullptr);
    struct MeshState {
        bool visible = false;
        int lod = 3;
        float bodyOpacity = 0;
        float spineOpacity = 1;
        bool neuronMode = false;
        float brightness = 1;
    };
    bool drawMesh() const { return meshDrawn; }
    void setDrawMesh(bool enabled);
    QVector<QVector3D> meshVertices(const QString &group) const;
    MeshState meshState() const;
    bool drawPoints() const { return pointsDrawn; }
    void setDrawPoints(bool enabled);
    // World -> item pixels, for the GPU point layer.
    QMatrix4x4 pointMatrix() const;
    QVector<GpuPoint> gpuPoints() const;
    bool filingInProgress() const;
    bool inNeuronMode() const { return neuronMode; }
    bool brainFocused() const { return focused; }
    void setBrainFocused(bool enabled);
    void setDataPalette(const QString &palette);
    void setAtlasPath(const QString &path);
    QString error() const { return loadError; }
    void paint(QPainter *painter) override;
    void setLinks(const QVariantList &incoming);
    bool neurons() const { return neuronMode; }
    void setNeurons(bool enabled);
    void setRungs(const QVariantList &incoming);
    void setRibbonTime(qint64 time);
    void setDayStart(qint64 time);
    void setDayEnd(qint64 time);
    void setRecords(const QVariantList &records);
    qint64 selected() const { return selectedId; }
    void setSelected(qint64 id);
    Q_INVOKABLE QVariantMap rungAt(qreal x, qreal y) const;
    Q_INVOKABLE bool cortexAt(qreal x, qreal y) const;
    Q_INVOKABLE qint64 pointAt(qreal x, qreal y) const;
    Q_INVOKABLE void selectAt(qreal x, qreal y);
    Q_INVOKABLE void stopOrbit();
    Q_INVOKABLE void coast(qreal vx, qreal vy);
    Q_INVOKABLE void orbit(qreal horizontal, qreal vertical);
    Q_INVOKABLE void dolly(qreal steps);
    Q_INVOKABLE void fit();
    void setFilterActive(bool enabled);
    void setFilterIds(const QVariantList &ids);
    void setForm(const QString &form);
    void setBrightness(qreal value);
    void setQuality(int value);
    void setLabels(const QString &mode);
    Q_INVOKABLE void pan(qreal horizontal, qreal vertical);

signals:
    void viewChanged();
    void atlasLoaded();
    void pointsChanged();
    void errorChanged();
    void brainFocusedChanged();
    void selectedChanged();
    void neuronsChanged();

private:
    void refresh();
    bool pointsDrawn = true;
    bool meshDrawn = true;
    struct RecordPoint {
        qint64 id;
        QVector3D position;
        QColor colour;
        qreal radius;
        bool reviewPending;
        bool unfiled;
        qint64 folder;
        QString folderName;
        qint64 time = 0;
    };

    bool pointVisible(const RecordPoint &point) const;
    QString dataPalette = QStringLiteral("Default");
    bool neuronMode = false;
    qint64 neuronFolder = 0;
    QVector<QPair<qint64, qint64>> links;
    QTimer impulseTimer;
    QElapsedTimer impulseClock;
    QVector3D neuronTarget;
    QMatrix4x4 orientation() const;
    QPointF project(const QVector3D &vertex, const QMatrix4x4 &matrix) const;
    void placeRecords();
    QVector3D animatedPosition(const RecordPoint &point) const;
    QHash<qint64, QVector3D> filingOrigins;
    QVariantAnimation filingAnimation;
    qreal filingProgress = 1;
    const QVector<qsizetype> &folderPatch(qint64 folder, const QVector<QVector3D> &vertices);
    QHash<qint64, QVector<qsizetype>> folderPatches;
    void moveCamera(int duration);
    QVector3D spinePosition(qreal fraction) const;
    qreal targetZoom = 1;
    bool focused = false;
    qreal spineOpacity = 1;
    QVector3D cameraTarget;
    QVariantAnimation cameraAnimation;
    QVariantAnimation orbitAnimation;
    QPointF orbitTravel;
    qreal orbitProgress = 0;
    struct Camera {
        qreal zoom;
        QVector3D target;
        qreal spineOpacity;
    };
    Camera startCamera{};
    Camera endCamera{};
    struct Rung {
        qint64 time;
        qint64 project;
        int events;
        bool failed;
        bool screenshot;
    };

    QVector<Rung> rungs;
    qint64 ribbonTime = -1;
    qint64 dayStart = 0;
    qint64 dayEnd = 0;
    QVector3D cordTop;
    QVector3D cordBottom;
    Atlas atlas;
    QVariantList records;
    QVector<RecordPoint> points;
    qint64 selectedId = 0;
    bool filtering = false;
    QSet<qint64> matchingIds;
    bool clusterLayout = false;
    bool showLabels = false;
    qreal brightness = 1;
    int quality = 3;
    QString loadError;
    QVector3D center;
    float extent = 1;
    qreal yaw = -27;
    qreal pitch = 12;
    qreal zoom = 1;
    QPointF offset;
};
