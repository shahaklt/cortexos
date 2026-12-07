#pragma once

#include "mesh.h"
#include "../viz/formengine.h"
#include <QQuickPaintedItem>
#include <QVariantList>
#include <QMatrix4x4>
#include <QElapsedTimer>
#include <QTimer>
#include <QVariantAnimation>
#include <QSet>

QColor recordColour(const QString &property, const QString &key, const QString &palette);

// The anatomical systems in the atlas, top of the body first. Alpha is the system's chrome
// strength at opacity 1; budget caps the vertices drawn as points (nerves are drawn as lines).
struct AnatomySystem {
    const char *key;
    const char *name;
    int alpha;
    int budget;
    bool lines;
};
const QVector<AnatomySystem> &anatomySystems();

class AtlasView : public QQuickPaintedItem
{
    Q_OBJECT
    Q_PROPERTY(QString dataPalette WRITE setDataPalette)
    Q_PROPERTY(QString atlasPath WRITE setAtlasPath)
    Q_PROPERTY(QVariantList records WRITE setRecords)
    Q_PROPERTY(qint64 selected READ selected WRITE setSelected NOTIFY selectedChanged)
    Q_PROPERTY(QVariantList rungs WRITE setRungs)
    Q_PROPERTY(qint64 ribbonTime WRITE setRibbonTime)
    // Day replay: entries light up as the clock passes them; -1 is off. replayFrom is the start
    // of the day being replayed (earlier entries stay dim).
    Q_PROPERTY(qint64 replayTime READ replayTime WRITE setReplayTime NOTIFY replayChanged)
    Q_PROPERTY(qint64 replayFrom READ replayFrom WRITE setReplayFrom NOTIFY replayChanged)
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
    // Forms: "anatomy" or one of forms::formKeys()/answerKeys(). The points morph between them.
    Q_PROPERTY(QString layoutForm READ layoutForm WRITE setLayoutForm NOTIFY formChanged)
    // {axisA, orderA, axisB, orderB, swap, counts, threeD, tree, ownPeak, keep}
    Q_PROPERTY(QVariantMap formSpec READ formSpec WRITE setFormSpec NOTIFY formChanged)
    // 0 = anatomy, 1 = the chosen layout; values between blend the two.
    Q_PROPERTY(qreal arrangement READ arrangement WRITE setArrangement NOTIFY arrangementChanged)
    Q_PROPERTY(bool turning READ turning WRITE setTurning NOTIFY motionChanged)
    Q_PROPERTY(qreal turnSpeed READ turnSpeed WRITE setTurnSpeed NOTIFY motionChanged)
    // folder, form (the layout's own groups), source, kind, project or none.
    Q_PROPERTY(QString colourBy READ colourBy WRITE setColourBy NOTIFY formChanged)
    Q_PROPERTY(bool hideUnsorted READ hideUnsorted WRITE setHideUnsorted NOTIFY formChanged)
    Q_PROPERTY(QVariantList formLabels READ formLabels NOTIFY formChanged)
    Q_PROPERTY(QString formQuestion READ formQuestion NOTIFY formChanged)
    Q_PROPERTY(QString formAnswer READ formAnswer NOTIFY formChanged)
    Q_PROPERTY(QStringList formGroups READ formGroups NOTIFY formChanged)
    Q_PROPERTY(bool morphing READ morphing NOTIFY morphingChanged)
    Q_PROPERTY(bool showGuides READ showGuides WRITE setShowGuides NOTIFY formChanged)
    // Anatomy: [{key, name}] in display order; per-system opacity (0 hides, up to 2) and colour
    // (any CSS colour; empty is the white chrome); point size; impulses along the nerves.
    Q_PROPERTY(QVariantList systems READ systems CONSTANT)
    Q_PROPERTY(QVariantMap systemOpacity READ systemOpacity WRITE setSystemOpacity NOTIFY anatomyChanged)
    Q_PROPERTY(QVariantMap systemColours READ systemColours WRITE setSystemColours NOTIFY anatomyChanged)
    Q_PROPERTY(qreal pointSize READ pointSize WRITE setPointSize NOTIFY anatomyChanged)
    Q_PROPERTY(bool impulses READ impulses WRITE setImpulses NOTIFY anatomyChanged)
    Q_PROPERTY(bool bodyView READ bodyView NOTIFY cameraChanged)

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
    struct GpuGuide {
        QVector3D position;
        QColor colour;
    };

    QString layoutForm() const { return formName; }
    void setLayoutForm(const QString &form);
    QVariantMap formSpec() const { return specMap; }
    void setFormSpec(const QVariantMap &spec);
    qreal arrangement() const { return arrangementValue; }
    void setArrangement(qreal value);
    bool turning() const { return turningOn; }
    void setTurning(bool enabled);
    qreal turnSpeed() const { return turnSpeedValue; }
    void setTurnSpeed(qreal speed);
    QString colourBy() const { return colourMode; }
    void setColourBy(const QString &mode);
    bool hideUnsorted() const { return hideUnsortedValue; }
    void setHideUnsorted(bool hide);
    QVariantList formLabels() const;
    QString formQuestion() const { return formResult.question; }
    QString formAnswer() const { return formResult.answer; }
    QStringList formGroups() const { return formResult.groupNames; }
    bool morphing() const { return morphProgress < 1; }
    bool showGuides() const { return guidesShown; }
    void setShowGuides(bool shown) { if (guidesShown == shown) return; guidesShown = shown; emit formChanged(); emit pointsChanged(); refresh(); }
    // True while anything moves on its own: morphs, facing the camera, turning, filing.
    bool formAnimating() const;
    QVector<GpuGuide> guidePoints() const;
    Q_INVOKABLE QPointF projectForm(qreal x, qreal y, qreal z) const;
    Q_INVOKABLE QStringList axisRoles(const QString &form) const { return forms::axisRoles(form); }
    Q_INVOKABLE QStringList defaultAxes(const QString &form) const { return forms::defaultAxes(form); }
    Q_INVOKABLE QVariantList dimensions() const { return forms::dimensions(); }
    Q_INVOKABLE QStringList formKeys() const { return forms::formKeys(); }
    Q_INVOKABLE QStringList answerKeys() const { return forms::answerKeys(); }
    Q_INVOKABLE QString questionFor(const QString &form) const { return forms::question(form); }

    explicit AtlasView(QQuickItem *parent = nullptr);
    struct MeshState {
        bool visible = false;
        int lod = 3;
        float bodyOpacity = 0;
        float spineOpacity = 1;
        bool neuronMode = false;
        float brightness = 1;
        quint32 styleRevision = 0;    // colours or point size: rebuild
        quint32 opacityRevision = 0;  // per-system opacity: a state write
    };
    QVariantList systems() const;
    QVariantMap systemOpacity() const { return opacityMap; }
    void setSystemOpacity(const QVariantMap &map);
    QVariantMap systemColours() const { return colourMap; }
    void setSystemColours(const QVariantMap &map);
    qreal pointSize() const { return pointSizeValue; }
    void setPointSize(qreal size);
    bool impulses() const { return impulsesOn; }
    qint64 replayTime() const { return replayClock; }
    void setReplayTime(qint64 time);
    qint64 replayFrom() const { return replayStart; }
    void setReplayFrom(qint64 time);
    // How lit an entry is during a replay: 1 just happened, less as it ages, faint before it happens.
    float replayEmphasis(qint64 time) const;
    // Entries of the replayed day the clock has reached.
    Q_INVOKABLE int replayCount() const;
    void setImpulses(bool enabled);
    bool bodyView() const { return bodyViewOn; }
    // A system's colour (alpha is its chrome strength) and its current fade: user opacity times
    // the camera's fades (body by zoom, cord and nerves by focus, cortex in neuron mode).
    QColor systemColour(const QString &key) const;
    qreal systemFade(const QString &key) const;
    // Frames the whole nervous system: brain, cord and nerves.
    Q_INVOKABLE void showBody();
    // front, back, left, right, top or bottom.
    Q_INVOKABLE void lookFrom(const QString &side);
    // {yaw, pitch, zoom, body, x, y}: saved as view presets and restored with setCamera.
    Q_INVOKABLE QVariantMap camera() const;
    Q_INVOKABLE void setCamera(const QVariantMap &camera);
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
    void formChanged();
    void arrangementChanged();
    void motionChanged();
    void morphingChanged();
    void anatomyChanged();
    void replayChanged(qint64 previous);
    void cameraChanged();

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
        QVector3D layout;       // normalised form position
        QVector3D from;         // world position when the current morph began
        float delay = 0;        // morph stagger, 0..0.4
        int formGroup = 0;
        float alpha = 1;
    };
    QString formName = QStringLiteral("anatomy");
    forms::Spec spec;
    QVariantMap specMap;
    forms::Result formResult;
    QVector<forms::Input> formInputs;
    qreal arrangementValue = 0;
    qreal morphProgress = 1;
    QVariantAnimation morphAnimation;
    QVariantAnimation faceAnimation;
    qreal faceFromYaw = 0, faceFromPitch = 0, faceToYaw = 0, faceToPitch = 0;
    QTimer turnTimer;
    bool turningOn = false;
    qreal turnSpeedValue = 1;
    QString colourMode = QStringLiteral("folder");
    bool hideUnsortedValue = false;
    bool guidesShown = true;
    void computeForm();
    void beginMorph();
    void recolour();
    void faceCamera();
    void updateTurning();
    QVector3D formWorld(const QVector3D &normalised) const;
    QVector3D displayPosition(const RecordPoint &point) const;

    bool pointVisible(const RecordPoint &point) const;
    QString dataPalette = QStringLiteral("Default");
    bool neuronMode = false;
    qint64 neuronFolder = 0;
    QVector<QPair<qint64, qint64>> links;
    QTimer impulseTimer;
    QElapsedTimer impulseClock;
    void updateImpulses();
    QVariantMap opacityMap;
    QVariantMap colourMap;
    QHash<QString, QColor> colourCache;
    QHash<QString, qreal> opacityCache;
    qreal pointSizeValue = 1.3;
    bool impulsesOn = true;
    bool bodyViewOn = false;
    QVector3D bodyCenter;
    float bodyHeight = 1;
    quint32 styleRevision = 0;
    quint32 opacityRevision = 0;
    QVector3D neuronTarget;
    QMatrix4x4 orientation() const;
    QPointF project(const QVector3D &vertex, const QMatrix4x4 &matrix) const;
    void placeRecords();
    QVector3D animatedPosition(const RecordPoint &point) const;
    QHash<qint64, QVector3D> filingOrigins;
    QVariantAnimation filingAnimation;
    qreal filingProgress = 1;
    const QVector<qsizetype> &folderPatch(qint64 folder, const QVector<QVector3D> &vertices, float share = 0);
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
    qint64 replayClock = -1;
    qint64 replayStart = 0;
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
