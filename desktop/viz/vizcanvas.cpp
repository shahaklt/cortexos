#include "vizcanvas.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QAccessible>
#include <QFile>
#include <QtQuick/private/qquickaccessibleattached_p.h>
#include <QHoverEvent>
#include <QKeyEvent>
#include <QMouseEvent>
#include <cstring>
#include <limits>
#include <QFont>
#include <QFontMetricsF>
#include <QImage>
#include <QPainter>
#include <QQuickWindow>
#include <QUrl>
#include <rhi/qrhi.h>

#include <cmath>
#include <memory>

namespace {

struct FrameUniforms {
    float transform[16];
    float viewport[2];
    float yFlip;
    float time;
    float hoveredId;
    float globalAlpha;
    float pixelRatio;
    float pad;
};
static_assert(sizeof(FrameUniforms) == 96);

QShader loadShader(const QString &path)
{
    QFile file(path);
    return file.open(QIODevice::ReadOnly) ? QShader::fromSerialized(file.readAll()) : QShader();
}

class MarksRenderer final : public QQuickRhiItemRenderer
{
public:
    void initialize(QRhiCommandBuffer *) override
    {
        if (pipeline && pipelineSamples == renderTarget()->sampleCount())
            return;
        auto *rhi = this->rhi();
        if (!quad) {
            static const float corners[] = {-1, -1, 1, -1, -1, 1, 1, 1};
            quad.reset(rhi->newBuffer(QRhiBuffer::Immutable, QRhiBuffer::VertexBuffer, sizeof(corners)));
            quad->create();
            pendingQuad = true;
            uniforms.reset(rhi->newBuffer(QRhiBuffer::Dynamic, QRhiBuffer::UniformBuffer, sizeof(FrameUniforms)));
            uniforms->create();
            bindings.reset(rhi->newShaderResourceBindings());
            bindings->setBindings({QRhiShaderResourceBinding::uniformBuffer(
                0, QRhiShaderResourceBinding::VertexStage | QRhiShaderResourceBinding::FragmentStage,
                uniforms.get())});
            bindings->create();
        }
        pipeline.reset(rhi->newGraphicsPipeline());
        QRhiGraphicsPipeline::TargetBlend blend;
        blend.enable = true;
        blend.srcColor = QRhiGraphicsPipeline::One;
        blend.dstColor = QRhiGraphicsPipeline::OneMinusSrcAlpha;
        blend.srcAlpha = QRhiGraphicsPipeline::One;
        blend.dstAlpha = QRhiGraphicsPipeline::OneMinusSrcAlpha;
        pipeline->setTargetBlends({blend});
        pipeline->setTopology(QRhiGraphicsPipeline::TriangleStrip);
        pipeline->setSampleCount(renderTarget()->sampleCount());
        pipeline->setShaderStages({
            {QRhiShaderStage::Vertex, loadShader(QStringLiteral(":/viz/shaders/marks.vert.qsb"))},
            {QRhiShaderStage::Fragment, loadShader(QStringLiteral(":/viz/shaders/marks.frag.qsb"))},
        });
        QRhiVertexInputLayout layout;
        layout.setBindings({
            {2 * sizeof(float)},
            {sizeof(VizCanvas::Mark), QRhiVertexInputBinding::PerInstance},
            {sizeof(VizCanvas::MarkState), QRhiVertexInputBinding::PerInstance},
        });
        layout.setAttributes({
            {0, 0, QRhiVertexInputAttribute::Float2, 0},
            {1, 1, QRhiVertexInputAttribute::Float4, 0},
            {1, 2, QRhiVertexInputAttribute::Float4, 4 * sizeof(float)},
            {1, 3, QRhiVertexInputAttribute::Float4, 8 * sizeof(float)},
            {1, 4, QRhiVertexInputAttribute::Float2, 12 * sizeof(float)},
            {2, 5, QRhiVertexInputAttribute::Float4, 0},
        });
        pipeline->setVertexInputLayout(layout);
        pipeline->setShaderResourceBindings(bindings.get());
        pipeline->setRenderPassDescriptor(renderTarget()->renderPassDescriptor());
        pipeline->create();
        pipelineSamples = renderTarget()->sampleCount();
    }

    void synchronize(QQuickRhiItem *item) override
    {
        auto *canvas = static_cast<VizCanvas *>(item);
        if (canvas->geometryRevision() != geometryRevision) {
            marks = canvas->renderMarks();
            geometryRevision = canvas->geometryRevision();
            geometryDirty = true;
        }
        if (canvas->stateRevision() != stateRevision) {
            states = canvas->renderStates();
            stateRevision = canvas->stateRevision();
            stateDirty = true;
        }
        transform = canvas->renderTransform();
        time = canvas->renderTime();
        hovered = canvas->renderHovered();
        size = canvas->size();
        pixelRatio = canvas->window() ? float(canvas->window()->effectiveDevicePixelRatio()) : 1.0f;
    }

    void render(QRhiCommandBuffer *cb) override
    {
        auto *rhi = this->rhi();
        auto *updates = rhi->nextResourceUpdateBatch();
        if (pendingQuad) {
            static const float corners[] = {-1, -1, 1, -1, -1, 1, 1, 1};
            updates->uploadStaticBuffer(quad.get(), corners);
            pendingQuad = false;
        }
        const auto count = quint32(std::min(marks.size(), states.size()));
        if (geometryDirty) {
            const auto bytes = quint32(std::max<qsizetype>(1, marks.size()) * sizeof(VizCanvas::Mark));
            if (!geometry || geometry->size() < bytes) {
                geometry.reset(rhi->newBuffer(QRhiBuffer::Static, QRhiBuffer::VertexBuffer, bytes * 3 / 2));
                geometry->create();
            }
            if (!marks.isEmpty())
                updates->uploadStaticBuffer(geometry.get(), 0, quint32(marks.size() * sizeof(VizCanvas::Mark)), marks.constData());
            geometryDirty = false;
        }
        if (stateDirty) {
            const auto bytes = quint32(std::max<qsizetype>(1, states.size()) * sizeof(VizCanvas::MarkState));
            if (!stateBuffer || stateBuffer->size() < bytes) {
                stateBuffer.reset(rhi->newBuffer(QRhiBuffer::Dynamic, QRhiBuffer::VertexBuffer, bytes * 3 / 2));
                stateBuffer->create();
            }
            if (!states.isEmpty())
                updates->updateDynamicBuffer(stateBuffer.get(), 0, quint32(states.size() * sizeof(VizCanvas::MarkState)), states.constData());
            stateDirty = false;
        }
        FrameUniforms frame{};
        std::memcpy(frame.transform, transform.constData(), sizeof(frame.transform));
        frame.viewport[0] = float(std::max<qreal>(1, size.width()));
        frame.viewport[1] = float(std::max<qreal>(1, size.height()));
        frame.yFlip = rhi->isYUpInNDC() ? 1.0f : -1.0f;
        frame.time = time;
        frame.hoveredId = hovered;
        frame.globalAlpha = 1;
        frame.pixelRatio = pixelRatio;
        updates->updateDynamicBuffer(uniforms.get(), 0, sizeof(frame), &frame);

        const auto outputSize = renderTarget()->pixelSize();
        cb->beginPass(renderTarget(), QColor(0, 0, 0, 0), {1.0f, 0}, updates);
        if (count > 0 && geometry && stateBuffer) {
            cb->setGraphicsPipeline(pipeline.get());
            cb->setViewport(QRhiViewport(0, 0, outputSize.width(), outputSize.height()));
            cb->setShaderResources();
            const QRhiCommandBuffer::VertexInput inputs[] = {
                {quad.get(), 0}, {geometry.get(), 0}, {stateBuffer.get(), 0}};
            cb->setVertexInput(0, 3, inputs);
            cb->draw(4, count);
        }
        cb->endPass();
    }

private:
    std::unique_ptr<QRhiBuffer> quad;
    std::unique_ptr<QRhiBuffer> geometry;
    std::unique_ptr<QRhiBuffer> stateBuffer;
    std::unique_ptr<QRhiBuffer> uniforms;
    std::unique_ptr<QRhiShaderResourceBindings> bindings;
    std::unique_ptr<QRhiGraphicsPipeline> pipeline;
    QVector<VizCanvas::Mark> marks;
    QVector<VizCanvas::MarkState> states;
    QMatrix4x4 transform;
    QSizeF size;
    quint64 geometryRevision = 0;
    quint64 stateRevision = 0;
    float time = 0;
    float hovered = -1;
    float pixelRatio = 1;
    int pipelineSamples = 0;
    bool geometryDirty = false;
    bool stateDirty = false;
    bool pendingQuad = false;
};

QString kindOf(const QString &key)
{
    return key.section(QLatin1Char(':'), 0, 0);
}

} // namespace

VizCanvas::VizCanvas(QQuickItem *parent)
    : QQuickRhiItem(parent)
{
    setAlphaBlending(true);
    setAcceptHoverEvents(true);
    setAcceptedMouseButtons(Qt::LeftButton | Qt::RightButton);
    setActiveFocusOnTab(true);
    setFlag(ItemIsFocusScope, false);
    // Qt Quick only stops Tab at items whose accessible role reads as a control; a viz is a list
    // of marks, which also tells screen readers what it is.
    setAccessibleRole(QAccessible::List);
    clock.start();
    frameTimer.setInterval(16);
    frameTimer.setTimerType(Qt::PreciseTimer);
    connect(&frameTimer, &QTimer::timeout, this, &VizCanvas::tick);
    connect(PaletteStore::instance(), &PaletteStore::activeChanged, this, &VizCanvas::invalidate);
    connect(VizState::instance(), &VizState::periodChanged, this, &VizCanvas::invalidate);
    connect(VizState::instance(), &VizState::selectionChanged, this, &VizCanvas::refreshState);
    connect(VizState::instance(), &VizState::reducedMotionChanged, this, [this] {
        if (motionReduced()) {
            pulseStarts.clear();
            refreshState();
        }
        startAnimation();
    });
}

void VizCanvas::setAccessibleRole(int role)
{
    if (auto *attached = qobject_cast<QQuickAccessibleAttached *>(
            qmlAttachedPropertiesObject<QQuickAccessibleAttached>(this, true)))
        attached->setRole(QAccessible::Role(role));
}

QQuickRhiItemRenderer *VizCanvas::createRenderer()
{
    return new MarksRenderer;
}

void VizCanvas::setHueRole(const QString &value)
{
    if (value == role)
        return;
    role = value;
    emit hueRoleChanged();
    invalidate();
}

void VizCanvas::setRailAction(const QString &value)
{
    if (value == rail)
        return;
    rail = value;
    emit railActionChanged();
}

QString VizCanvas::hoveredKey() const
{
    if (hovered < 0 || hovered >= marks.size())
        return {};
    const auto id = int(marks.at(hovered).id);
    return id >= 0 && id < keys.size() ? keys.at(id) : QString();
}

QString VizCanvas::hoverText() const
{
    if (hovered < 0 || hovered >= marks.size())
        return {};
    const auto id = int(marks.at(hovered).id);
    return id >= 0 && id < tips.size() ? tips.at(id) : QString();
}

QPointF VizCanvas::cursorPoint() const
{
    return cursor >= 0 && cursor < marks.size() ? projected(marks.at(cursor)) : QPointF(-1, -1);
}

void VizCanvas::geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry)
{
    QQuickRhiItem::geometryChange(newGeometry, oldGeometry);
    if (newGeometry.size() != oldGeometry.size())
        invalidate();
}

void VizCanvas::invalidate()
{
    dirty = true;
    // Rebuild on the next event-loop turn so a burst of property writes costs one rebuild.
    QMetaObject::invokeMethod(this, [this] {
        if (dirty)
            rebuild();
    }, Qt::QueuedConnection);
}

void VizCanvas::rebuild()
{
    dirty = false;
    QVector<Mark> next;
    QStringList nextKeys;
    QStringList nextTips;
    buildMarks(next, nextKeys, nextTips);
    marks = std::move(next);
    keys = std::move(nextKeys);
    tips = std::move(nextTips);
    ++geometryVersion;
    if (hovered >= marks.size())
        setHovered(-1, {});
    if (cursor >= marks.size()) {
        cursor = -1;
        emit cursorChanged();
    }
    emit marksChanged();
    refreshState();
}

VizCanvas::MarkState VizCanvas::emphasis(const QString &key) const
{
    const auto *state = VizState::instance();
    if (!state->hasSelection() || key.isEmpty())
        return {};
    if (state->isSelected(key))
        return {1, 1, -1, 0};
    // A selection of the same kind filters this mark out; other kinds leave it alone.
    if (state->selectionHasKind(kindOf(key)))
        return {0.12f, 0, -1, 0};
    return {};
}

void VizCanvas::refreshState()
{
    states.resize(marks.size());
    QHash<int, MarkState> byId;
    for (qsizetype i = 0; i < marks.size(); ++i) {
        const auto id = int(marks.at(i).id);
        if (id < 0 || id >= keys.size()) {
            states[i] = {};
            continue;
        }
        auto found = byId.constFind(id);
        if (found == byId.constEnd()) {
            auto state = emphasis(keys.at(id));
            const auto pulseFound = pulseStarts.constFind(keys.at(id));
            if (pulseFound != pulseStarts.constEnd())
                state.pulseStart = pulseFound.value();
            found = byId.insert(id, state);
        }
        states[i] = found.value();
    }
    ++stateVersion;
    update();
}

void VizCanvas::pulse(const QStringList &matched)
{
    if (motionReduced())
        return;
    const auto now = float(clock.nsecsElapsed() / 1e9);
    for (const auto &key : matched)
        pulseStarts.insert(key, now);
    refreshState();
    startAnimation();
}

void VizCanvas::startAnimation()
{
    if (!frameTimer.isActive())
        frameTimer.start();
}

void VizCanvas::tick()
{
    const auto now = float(clock.nsecsElapsed() / 1e9);
    bool pulsing = false;
    for (auto it = pulseStarts.begin(); it != pulseStarts.end();) {
        if (now - it.value() > 0.9f) {
            it = pulseStarts.erase(it);
        } else {
            pulsing = true;
            ++it;
        }
    }
    advance(1.0f / 60.0f);
    const bool moving = !motionReduced() && animating();
    update();
    // Idle paint is 0 fps: stop the timer as soon as nothing moves.
    if (!pulsing && !moving)
        frameTimer.stop();
}

bool VizCanvas::motionReduced() const
{
    return VizState::instance()->reducedMotion();
}

QString VizCanvas::status() const
{
    if (!failure.isEmpty())
        return QStringLiteral("error");
    return loading ? QStringLiteral("loading") : currentStatus;
}

QString VizCanvas::message() const
{
    if (!failure.isEmpty())
        return failure;
    return loading ? tr("Loading") : currentMessage;
}

void VizCanvas::setBusy(bool value)
{
    if (value == loading)
        return;
    loading = value;
    emit statusChanged();
}

void VizCanvas::setError(const QString &value)
{
    if (value == failure)
        return;
    failure = value;
    emit statusChanged();
}

void VizCanvas::setStatus(const QString &status, const QString &text)
{
    if (status == currentStatus && text == currentMessage)
        return;
    currentStatus = status;
    currentMessage = text;
    emit statusChanged();
}

void VizCanvas::setLabels(const QVariantList &next)
{
    currentLabels = next;
    emit labelsChanged();
}

void VizCanvas::setTransform(const QMatrix4x4 &matrix)
{
    transform = matrix;
    update();
}

QPointF VizCanvas::projected(const Mark &mark) const
{
    const auto point = transform.map(QVector4D(mark.x, mark.y, mark.z, 1));
    const auto w = std::max(1e-6f, point.w());
    return {point.x() / w, point.y() / w};
}

QColor VizCanvas::hue(const QString &property, const QString &key) const
{
    return PaletteStore::instance()->colour(property, key);
}

QColor VizCanvas::roleColour(const QString &key) const
{
    auto *store = PaletteStore::instance();
    const auto roleIndex = store->roles().indexOf(role);
    if (roleIndex >= 0)
        return store->stop(store->effective(), int(roleIndex));
    const auto property = role.isEmpty() ? QStringLiteral("folder") : role;
    const auto id = key.section(QLatin1Char(':'), 1);
    return store->colour(property, id.isEmpty() ? key : id);
}

VizCanvas::Mark VizCanvas::rule(float x1, float y1, float x2, float y2, float width)
{
    Mark mark;
    mark.x = (x1 + x2) / 2;
    mark.y = (y1 + y2) / 2;
    mark.width = std::hypot(x2 - x1, y2 - y1);
    mark.height = width;
    mark.rotation = std::atan2(y2 - y1, x2 - x1);
    // Edges, axes and rules are always white at 22%.
    mark.a = 0.22f;
    return mark;
}

void VizCanvas::paint(Mark &mark, const QColor &colour, qreal alpha)
{
    mark.r = colour.redF();
    mark.g = colour.greenF();
    mark.b = colour.blueF();
    mark.a = float(colour.alphaF() * alpha);
}

int VizCanvas::markAt(qreal x, qreal y) const
{
    // 12 px hover tolerance measured from the mark's edge; nearest interactive mark wins.
    constexpr qreal tolerance = 12;
    int best = -1;
    qreal bestDistance = tolerance;
    for (qsizetype i = marks.size() - 1; i >= 0; --i) {
        const auto &mark = marks.at(i);
        if (mark.id < 0)
            continue;
        const auto centre = projected(mark);
        const auto halfWidth = mark.width / 2.0, halfHeight = mark.height / 2.0;
        // Measure in the mark's own rotated frame so diagonal segments hit-test correctly.
        const auto c = std::cos(-mark.rotation), s = std::sin(-mark.rotation);
        const auto px = x - centre.x(), py = y - centre.y();
        const auto lx = c * px - s * py, ly = s * px + c * py;
        const auto dx = std::max(0.0, std::abs(lx) - halfWidth);
        const auto dy = std::max(0.0, std::abs(ly) - halfHeight);
        const auto distance = std::hypot(dx, dy);
        if (distance < bestDistance || (distance == 0 && bestDistance == 0 && best >= 0
                                        && mark.width * mark.height < marks.at(best).width * marks.at(best).height)) {
            best = int(i);
            bestDistance = distance;
        }
    }
    return best;
}

void VizCanvas::setHovered(int index, QPointF at)
{
    if (index == hovered && at == hoverAt)
        return;
    const bool changed = index != hovered;
    hovered = index;
    hoverAt = at;
    emit hoverChanged();
    if (changed)
        update();
}

void VizCanvas::hoverMoveEvent(QHoverEvent *event)
{
    setHovered(markAt(event->position().x(), event->position().y()), event->position());
}

void VizCanvas::hoverLeaveEvent(QHoverEvent *)
{
    setHovered(-1, {});
}

void VizCanvas::mousePressEvent(QMouseEvent *event)
{
    pressAt = event->position();
    forceActiveFocus(Qt::MouseFocusReason);
    event->accept();
}

void VizCanvas::mouseReleaseEvent(QMouseEvent *event)
{
    if ((event->position() - pressAt).manhattanLength() > 4)
        return;
    const auto index = markAt(event->position().x(), event->position().y());
    const auto id = index >= 0 ? int(marks.at(index).id) : -1;
    const auto key = id >= 0 && id < keys.size() ? keys.at(id) : QString();
    if (event->button() == Qt::RightButton) {
        emit contextRequested(event->position().x(), event->position().y(), key);
        return;
    }
    const bool additive = event->modifiers() & Qt::ShiftModifier;
    if (key.isEmpty()) {
        if (!additive)
            VizState::instance()->clearSelection();
        return;
    }
    if (selectable(key))
        VizState::instance()->select(key, additive);
    emit activated(key, additive);
}

void VizCanvas::moveCursor(int dx, int dy)
{
    QVector<int> interactive;
    for (qsizetype i = 0; i < marks.size(); ++i) {
        if (marks.at(i).id >= 0)
            interactive.append(int(i));
    }
    if (interactive.isEmpty())
        return;
    if (cursor < 0 || marks.value(cursor).id < 0) {
        cursor = interactive.first();
    } else if (dy == 0) {
        // Left and right walk the marks in their reading order.
        const auto at = interactive.indexOf(cursor);
        cursor = interactive.at(std::clamp<qsizetype>(at + dx, 0, interactive.size() - 1));
    } else {
        // Up and down jump to the nearest mark in that direction.
        const auto from = projected(marks.at(cursor));
        int best = cursor;
        qreal bestScore = std::numeric_limits<qreal>::max();
        for (const auto i : interactive) {
            const auto to = projected(marks.at(i));
            const auto along = (to.y() - from.y()) * dy;
            if (along <= 0.5)
                continue;
            const auto score = along + 2 * std::abs(to.x() - from.x());
            if (score < bestScore) {
                bestScore = score;
                best = i;
            }
        }
        cursor = best;
    }
    setHovered(cursor, projected(marks.at(cursor)));
    emit cursorChanged();
}

void VizCanvas::activateCursor(bool additive)
{
    if (cursor < 0 || cursor >= marks.size())
        return;
    const auto id = int(marks.at(cursor).id);
    if (id < 0 || id >= keys.size())
        return;
    if (selectable(keys.at(id)))
        VizState::instance()->select(keys.at(id), additive);
    emit activated(keys.at(id), additive);
}

void VizCanvas::keyPressEvent(QKeyEvent *event)
{
    switch (event->key()) {
    case Qt::Key_Left: moveCursor(-1, 0); break;
    case Qt::Key_Right: moveCursor(1, 0); break;
    case Qt::Key_Up: moveCursor(0, -1); break;
    case Qt::Key_Down: moveCursor(0, 1); break;
    case Qt::Key_Return:
    case Qt::Key_Enter: activateCursor(event->modifiers() & Qt::ShiftModifier); break;
    case Qt::Key_Escape: VizState::instance()->clearSelection(); break;
    case Qt::Key_Slash: emit searchRequested(); break;
    default:
        QQuickRhiItem::keyPressEvent(event);
        return;
    }
    event->accept();
}

void VizCanvas::exportPng(const QUrl &file, const QVariant &grabbed)
{
    auto image = grabbed.value<QImage>();
    if (image.isNull())
        return;
    // Burn the period and filters into an 11 px mono footer, at the export's 2x scale.
    const qreal scale = 2;
    const int footer = int(28 * scale);
    QImage out(image.width(), image.height() + footer, QImage::Format_ARGB32_Premultiplied);
    out.fill(Qt::black);
    QPainter painter(&out);
    painter.drawImage(0, 0, image);
    painter.setPen(QColor(255, 255, 255, 56));
    painter.drawLine(QPointF(0, image.height() + 0.5), QPointF(out.width(), image.height() + 0.5));
    QFont font(QStringLiteral("Inter"));
    font.setPixelSize(int(11 * scale));
    font.setCapitalization(QFont::AllUppercase);
    font.setLetterSpacing(QFont::PercentageSpacing, 108);
    painter.setFont(font);
    painter.setPen(QColor(255, 255, 255, 140));
    const auto text = QStringLiteral("CORPUSBRAIN  ·  ") + VizState::instance()->filterSummary();
    painter.drawText(QRectF(12 * scale, image.height(), out.width() - 24 * scale, footer),
                     Qt::AlignVCenter | Qt::AlignLeft, text);
    painter.end();
    const auto path = file.isLocalFile() ? file.toLocalFile() : file.toString();
    if (out.save(path, "PNG"))
        emit exported(path);
}
