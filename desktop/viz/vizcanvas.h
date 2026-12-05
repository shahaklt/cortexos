#pragma once

#include <QColor>
#include <QElapsedTimer>
#include <QMatrix4x4>
#include <QPointF>
#include <QQuickRhiItem>
#include <QTimer>
#include <QVariantList>
#include <QVector>

// Base class for every corpusbrain visualization.
//
// A viz describes itself as marks: instanced quads in one geometry buffer that is rebuilt
// only when data changes. Selection, filtering and pulses live in a second, much smaller
// state buffer. Text never goes through the GPU path: subclasses publish `labels`, and the
// VizFrame QML wrapper draws them, the empty-state line, the footer and the context menu.
//
// Contract (see the viz brief): one VBO, DPR-aware, idle paint at 0 fps, animation capped at
// 60 fps, 12 px hover tolerance, app-global selection through VizState, empty state keeps the
// axes, keyboard cursor, reduced motion parks animation, PNG export at 2x.
class VizCanvas : public QQuickRhiItem
{
    Q_OBJECT
    Q_PROPERTY(QString hueRole READ hueRole WRITE setHueRole NOTIFY hueRoleChanged)
    // status: "loading", "error", "empty" or "ready". The data owner sets busy and error; the
    // viz itself decides between empty and ready from its data.
    Q_PROPERTY(QString status READ status NOTIFY statusChanged)
    Q_PROPERTY(QString message READ message NOTIFY statusChanged)
    Q_PROPERTY(bool busy READ busy WRITE setBusy NOTIFY statusChanged)
    Q_PROPERTY(QString error READ error WRITE setError NOTIFY statusChanged)
    Q_PROPERTY(QVariantList labels READ labels NOTIFY labelsChanged)
    Q_PROPERTY(int hoveredMark READ hoveredMark NOTIFY hoverChanged)
    Q_PROPERTY(QString hoveredKey READ hoveredKey NOTIFY hoverChanged)
    Q_PROPERTY(QPointF hoverPoint READ hoverPoint NOTIFY hoverChanged)
    Q_PROPERTY(QString hoverText READ hoverText NOTIFY hoverChanged)
    Q_PROPERTY(int cursorMark READ cursorMark NOTIFY cursorChanged)
    Q_PROPERTY(QPointF cursorPoint READ cursorPoint NOTIFY cursorChanged)
    Q_PROPERTY(int markCount READ markCount NOTIFY marksChanged)
    Q_PROPERTY(QString railAction READ railAction WRITE setRailAction NOTIFY railActionChanged)

public:
    enum Shape {
        Rect = 0,
        Circle = 1,
        Ring = 2,
        Triangle = 3,
        Diamond = 4,
        Chevron = 5,
        Hexagon = 6,
        Cross = 7,
        Asterisk = 8,
        Square = 9,
        Sector = 10,   // annulus of thickness `stroke`, sweep in `w` (radians), centred on rotation
        Tick = 11,
    };
    Q_ENUM(Shape)

    // One instance. Kept tightly packed; the GPU reads it as-is.
    struct Mark {
        float x = 0, y = 0, z = 0, w = 0;      // position in mark space; w is a shape parameter
        float width = 0, height = 0;           // size in logical px
        float rotation = 0;                    // radians
        float stroke = 0;                      // px; 0 = filled
        float r = 1, g = 1, b = 1, a = 1;      // straight colour
        float shape = Rect;
        float id = -1;                         // index into keys(); -1 = chrome, never dimmed
    };
    static_assert(sizeof(Mark) == 14 * sizeof(float));

    struct MarkState {
        float alphaScale = 1;
        float rings = 0;
        float pulseStart = -1;
        float pad = 0;
    };

    explicit VizCanvas(QQuickItem *parent = nullptr);

    QString hueRole() const { return role; }
    void setHueRole(const QString &value);
    QString status() const;
    QString message() const;
    bool busy() const { return loading; }
    void setBusy(bool value);
    QString error() const { return failure; }
    void setError(const QString &value);
    QVariantList labels() const { return currentLabels; }
    int hoveredMark() const { return hovered; }
    QString hoveredKey() const;
    QPointF hoverPoint() const { return hoverAt; }
    QString hoverText() const;
    int cursorMark() const { return cursor; }
    QPointF cursorPoint() const;
    int markCount() const { return int(marks.size()); }
    QString railAction() const { return rail; }
    void setRailAction(const QString &value);

    Q_INVOKABLE void exportPng(const QUrl &file, const QVariant &image);
    Q_INVOKABLE void moveCursor(int dx, int dy);
    Q_INVOKABLE void activateCursor(bool additive);
    Q_INVOKABLE int markAt(qreal x, qreal y) const;

    // Render-thread access.
    const QVector<Mark> &renderMarks() const { return marks; }
    const QVector<MarkState> &renderStates() const { return states; }
    QMatrix4x4 renderTransform() const { return transform; }
    float renderTime() const { return float(clock.nsecsElapsed() / 1e9); }
    float renderHovered() const { return float(hovered >= 0 && hovered < marks.size() ? marks.at(hovered).id : -1); }
    quint64 geometryRevision() const { return geometryVersion; }
    quint64 stateRevision() const { return stateVersion; }

signals:
    void hueRoleChanged();
    void statusChanged();
    void labelsChanged();
    void hoverChanged();
    void cursorChanged();
    void marksChanged();
    void railActionChanged();
    void activated(const QString &key, bool additive);
    void contextRequested(qreal x, qreal y, const QString &key);
    void searchRequested();
    void exported(const QString &path);

protected:
    QQuickRhiItemRenderer *createRenderer() override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void keyPressEvent(QKeyEvent *event) override;

    // Subclasses rebuild their marks here, from data already held in memory. Called when data,
    // size or palette changes. Never touches the database.
    virtual void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) = 0;
    // Emphasis for one key under the current global selection: alpha scale and ring count.
    virtual MarkState emphasis(const QString &key) const;
    // Whether clicking a key joins the global selection. Controls such as tick and cross
    // buttons return false: they act, they do not select.
    virtual bool selectable(const QString &key) const { return !key.isEmpty(); }
    // True while the subclass still has something moving; drives the 60 fps timer.
    virtual bool animating() const { return false; }
    // Called each animation frame before repaint; subclasses advance their own tweens here.
    virtual void advance(float /*seconds*/) {}

    void setAccessibleRole(int role);  // QAccessible::Role; backdrops use NoRole
    void invalidate();                 // data changed: rebuild geometry
    void refreshState();               // selection or filter changed: rewrite state buffer only
    void startAnimation();
    void setStatus(const QString &status, const QString &message = {});
    void setLabels(const QVariantList &labels);
    void setTransform(const QMatrix4x4 &matrix);
    void pulse(const QStringList &keys);
    QPointF projected(const Mark &mark) const;
    QColor hue(const QString &property, const QString &key) const;
    // Colour for a mark under this viz's hueRole. A role name ("mint") is one fixed stop; a record
    // property ("folder", "project", "tag", "source") colours each mark by its own key.
    QColor roleColour(const QString &key = {}) const;
    static Mark rule(float x1, float y1, float x2, float y2, float width = 1);
    static void paint(Mark &mark, const QColor &colour, qreal alpha = 1);
    bool motionReduced() const;

    QStringList keys;
    QStringList tips;

private:
    void rebuild();
    void setHovered(int index, QPointF at);
    void tick();

    QVector<Mark> marks;
    QVector<MarkState> states;
    QHash<QString, float> pulseStarts;
    QMatrix4x4 transform;
    QElapsedTimer clock;
    QTimer frameTimer;
    QVariantList currentLabels;
    QString role;
    QString rail;
    QString currentStatus = QStringLiteral("loading");
    QString currentMessage;
    QString failure;
    bool loading = false;
    QPointF hoverAt;
    QPointF pressAt;
    int hovered = -1;
    int cursor = -1;
    quint64 geometryVersion = 1;
    quint64 stateVersion = 1;
    bool dirty = true;
};
