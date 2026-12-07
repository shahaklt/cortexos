#include "atlasview.h"
#include "../viz/palettestore.h"
#include "../viz/vizstate.h"

#include <QMatrix4x4>
#include <QPainter>
#include <QRadialGradient>
#include <QDateTime>
#include <QQuickWindow>
#include <algorithm>
#include <cmath>
#include <limits>

const QVector<AnatomySystem> &anatomySystems()
{
    // Drawn in this order (back to front); listed for people top of the body first.
    static const QVector<AnatomySystem> systems{
        {"cord", QT_TRANSLATE_NOOP("AtlasView", "Spinal cord"), 140, 8000, false},
        {"ganglia", QT_TRANSLATE_NOOP("AtlasView", "Ganglia"), 110, 3000, false},
        {"nerves", QT_TRANSLATE_NOOP("AtlasView", "Nerves"), 120, 0, true},
        {"brainstem", QT_TRANSLATE_NOOP("AtlasView", "Brainstem"), 140, 6000, false},
        {"deep", QT_TRANSLATE_NOOP("AtlasView", "Thalamus and deep nuclei"), 90, 3000, false},
        {"cerebellum", QT_TRANSLATE_NOOP("AtlasView", "Cerebellum"), 56, 7000, false},
        {"cortex", QT_TRANSLATE_NOOP("AtlasView", "Cortex"), 56, 24000, false},
    };
    return systems;
}

AtlasView::AtlasView(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    impulseClock.start();
    // Reduced motion parks everything that moves on its own: impulses stop at once.
    connect(VizState::instance(), &VizState::reducedMotionChanged, this, [this] {
        if (VizState::instance()->reducedMotion()) {
            updateImpulses();
            orbitAnimation.stop();
            filingAnimation.stop();
            filingProgress = 1;
            if (morphAnimation.state() == QAbstractAnimation::Running) {
                morphAnimation.stop();
                morphProgress = 1;
                emit morphingChanged();
            }
            updateTurning();
            refresh();
        } else {
            updateImpulses();
            updateTurning();
        }
    });
    // Set here rather than in QML: the "CortexOS 1.0" registration hides QQuickItem's
    // revisioned activeFocusOnTab, which made AtlasCanvas.qml fail to load on Qt 6.8.
    setActiveFocusOnTab(true);
    impulseTimer.setInterval(33);
    connect(&impulseTimer, &QTimer::timeout, this, [this] {
        // Nothing to animate for a hidden or minimised window.
        const auto shown = window() && window()->isVisible() && window()->visibility() != QWindow::Minimized;
        if (isVisible() && shown)
            refresh();
    });
    filingAnimation.setStartValue(0.0);
    filingAnimation.setEndValue(1.0);
    filingAnimation.setDuration(900);
    filingAnimation.setEasingCurve(QEasingCurve::OutBack);
    connect(&filingAnimation, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
        filingProgress = value.toReal();
        refresh();
    });
    connect(&filingAnimation, &QVariantAnimation::finished, this, [this] {
        filingOrigins.clear();
        refresh();
    });
    orbitAnimation.setStartValue(0.0);
    orbitAnimation.setEndValue(1.0);
    orbitAnimation.setDuration(400);
    orbitAnimation.setEasingCurve(QEasingCurve::OutCubic);
    connect(&orbitAnimation, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
        const auto progress = value.toReal();
        const auto delta = orbitTravel * (progress - orbitProgress);
        orbitProgress = progress;
        orbit(delta.x(), delta.y());
    });
    connect(VizState::instance(), &VizState::periodChanged, this, [this] {
        if (formName == QStringLiteral("anatomy"))
            return;
        beginMorph();
        computeForm();
        recolour();
        emit pointsChanged();
        refresh();
    });
    morphAnimation.setStartValue(0.0);
    morphAnimation.setEndValue(1.0);
    morphAnimation.setDuration(1500);
    connect(&morphAnimation, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
        morphProgress = value.toReal();
        refresh();
    });
    connect(&morphAnimation, &QVariantAnimation::finished, this, [this] {
        morphProgress = 1;
        emit morphingChanged();
        refresh();
    });
    faceAnimation.setStartValue(0.0);
    faceAnimation.setEndValue(1.0);
    faceAnimation.setDuration(1100);
    faceAnimation.setEasingCurve(QEasingCurve::InOutCubic);
    connect(&faceAnimation, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
        const auto t = value.toReal();
        yaw = faceFromYaw + (faceToYaw - faceFromYaw) * t;
        pitch = faceFromPitch + (faceToPitch - faceFromPitch) * t;
        refresh();
    });
    turnTimer.setInterval(16);
    connect(&turnTimer, &QTimer::timeout, this, [this] {
        if (faceAnimation.state() == QAbstractAnimation::Running)
            return;
        yaw = std::remainder(yaw + 0.12 * turnSpeedValue, 360.0);
        refresh();
    });
    cameraAnimation.setStartValue(0.0);
    cameraAnimation.setEndValue(1.0);
    cameraAnimation.setEasingCurve(QEasingCurve::OutCubic);
    connect(&cameraAnimation, &QVariantAnimation::valueChanged, this, [this](const QVariant &value) {
        const auto t = value.toReal();
        zoom = startCamera.zoom + (endCamera.zoom - startCamera.zoom) * t;
        cameraTarget = startCamera.target + (endCamera.target - startCamera.target) * float(t);
        spineOpacity = startCamera.spineOpacity + (endCamera.spineOpacity - startCamera.spineOpacity) * t;
        refresh();
    });
}

void AtlasView::setAtlasPath(const QString &path)
{
    folderPatches.clear();
    filingAnimation.stop();
    filingOrigins.clear();
    points.clear();
    if (!loadAtlas(path, atlas, loadError)) {
        atlas.clear();
        points.clear();
        emit errorChanged();
        refresh();
        return;
    }

    QVector3D minimum(std::numeric_limits<float>::max(), std::numeric_limits<float>::max(),
                      std::numeric_limits<float>::max());
    QVector3D maximum = -minimum;
    for (const auto &position : atlas.value(QStringLiteral("cortex")).vertices) {
        for (int axis = 0; axis < 3; ++axis) {
            minimum[axis] = std::min(minimum[axis], position[axis]);
            maximum[axis] = std::max(maximum[axis], position[axis]);
        }
    }
    center = (minimum + maximum) * 0.5f;
    extent = std::max((maximum - minimum).length(), 0.0001f);
    cordTop = center - QVector3D(0, extent * 0.35f, 0);
    cordBottom = center - QVector3D(0, extent * 1.5f, 0);
    const auto cord = atlas.constFind(QStringLiteral("cord"));
    if (cord != atlas.constEnd() && !cord->vertices.isEmpty()) {
        const auto range = std::minmax_element(cord->vertices.cbegin(), cord->vertices.cend(),
            [](const auto &left, const auto &right) { return left.y() < right.y(); });
        cordBottom = *range.first;
        cordTop = *range.second;
    }
    // The whole nervous system, for showBody(): every group, nerves included.
    QVector3D low = minimum, high = maximum;
    for (const auto &group : std::as_const(atlas)) {
        for (const auto &position : group.vertices) {
            for (int axis = 0; axis < 3; ++axis) {
                low[axis] = std::min(low[axis], position[axis]);
                high[axis] = std::max(high[axis], position[axis]);
            }
        }
    }
    bodyCenter = (low + high) * 0.5f;
    bodyHeight = std::max(high.y() - low.y(), extent);
    updateImpulses();
    emit errorChanged();
    emit atlasLoaded();
    placeRecords();
    fit();
}

void AtlasView::paint(QPainter *painter)
{
    if (atlas.isEmpty())
        return;

    const auto matrix = orientation();
    const auto opacity = [&](QColor colour) {
        colour.setAlphaF(float(std::clamp(colour.alphaF() * brightness, 0.0, 1.0)));
        return colour;
    };
    const auto draw = [&](const QString &group, const QColor &colour, qsizetype budget) {
        const auto it = atlas.constFind(group);
        if (it == atlas.constEnd())
            return;
        const auto lod = std::min(quality, zoom < 0.52 ? 1 : zoom < 0.82 ? 2 : 3);
        budget = std::max<qsizetype>(1, budget * lod / 3);
        QPolygonF points;
        const auto &vertices = it->vertices;
        const auto stride = std::max<qsizetype>(1, (vertices.size() + budget - 1) / budget);
        points.reserve(std::min(vertices.size(), budget));
        for (qsizetype i = 0; i < vertices.size(); i += stride) {
            const auto screen = project(vertices[i], matrix);
            if (boundingRect().contains(screen))
                points.append(screen);
        }
        painter->setPen(QPen(opacity(colour), pointSizeValue, Qt::SolidLine, Qt::RoundCap));
        painter->drawPoints(points);
    };

    // Nerves are lines, so the atlas draws them even when a BrainMeshViz draws the points.
    const auto drawNerves = [&](const AnatomySystem &system) {
        const auto it = atlas.constFind(QLatin1String(system.key));
        // Like the points, nerves fade out as the record is arranged into a form.
        const auto arranged = formName == QStringLiteral("anatomy") ? 0.0 : arrangementValue;
        const auto fade = systemFade(QLatin1String(system.key)) * (1 - arranged);
        if (it == atlas.constEnd() || it->paths.isEmpty() || fade <= 0.01)
            return;
        auto colour = systemColour(QLatin1String(system.key));
        colour.setAlphaF(float(colour.alphaF() * fade));
        const auto lod = std::min(quality, zoom < 0.52 ? 1 : zoom < 0.82 ? 2 : 3);
        const qsizetype stride = 4 - lod;
        const auto bounds = boundingRect().adjusted(-40, -40, 40, 40);
        painter->save();
        painter->setRenderHint(QPainter::Antialiasing);
        painter->setPen(QPen(opacity(colour), std::max(0.6, pointSizeValue * 0.6), Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
        QPolygonF line;
        for (const auto &[first, count] : it->paths) {
            line.clear();
            bool seen = false;
            for (qsizetype i = 0; i < count; i += stride) {
                const auto screen = project(it->vertices[first + i], matrix);
                seen = seen || bounds.contains(screen);
                line.append(screen);
                if (i + stride >= count && i != count - 1)
                    line.append(project(it->vertices[first + count - 1], matrix));
            }
            if (seen)
                painter->drawPolyline(line);
        }
        // Impulses: bright dots running out along about 160 of the nerves.
        if (impulsesOn && !VizState::instance()->reducedMotion()) {
            painter->setPen(Qt::NoPen);
            auto bright = opacity(colour.lighter(160));
            bright.setAlphaF(std::min(1.0f, bright.alphaF() * 2.2f));
            painter->setBrush(bright);
            const auto every = std::max<qsizetype>(1, it->paths.size() / 160);
            const auto clock = impulseClock.elapsed();
            for (qsizetype p = 0; p < it->paths.size(); p += every) {
                const auto &[first, count] = it->paths[p];
                const qreal period = 1600 + (p % 7) * 260;
                const auto phase = std::fmod(clock / period + (p % 13) / 13.0, 1.0);
                const auto at = phase * (count - 1);
                const auto i = std::min<qsizetype>(qsizetype(at), count - 2);
                const auto t = float(at - i);
                const auto point = it->vertices[first + i] * (1 - t) + it->vertices[first + i + 1] * t;
                const auto screen = project(point, matrix);
                if (bounds.contains(screen))
                    painter->drawEllipse(screen, pointSizeValue * 1.3, pointSizeValue * 1.3);
            }
        }
        painter->restore();
    };
    if (!clusterLayout) {
        for (const auto &system : anatomySystems()) {
            if (system.lines) {
                drawNerves(system);
                continue;
            }
            if (!meshDrawn)
                continue;
            const auto fade = systemFade(QLatin1String(system.key));
            if (fade <= 0.01)
                continue;
            auto colour = systemColour(QLatin1String(system.key));
            colour.setAlphaF(float(std::min(1.0, colour.alphaF() * fade)));
            draw(QLatin1String(system.key), colour, system.budget);
        }
    }

    if (neuronMode) {
        QHash<qint64, QPointF> somas;
        for (const auto &point : points) {
            if (pointVisible(point))
                somas.insert(point.id, project(displayPosition(point), matrix));
        }
        for (const auto &[from, to] : links) {
            if (!somas.contains(from) || !somas.contains(to))
                continue;
            const auto a = somas.value(from);
            const auto b = somas.value(to);
            painter->setPen(QPen(QColor(255, 255, 255, 56), 1));
            painter->drawLine(a, b);
            const auto phase = std::fmod(impulseClock.elapsed() / 1900.0 + (from % 31) / 31.0, 1.0);
            painter->setPen(Qt::NoPen);
            painter->setBrush(QColor(255, 255, 255, 230));
            painter->drawEllipse(a + (b - a) * phase, 2, 2);
        }
    }

    if (dayEnd > dayStart && !focused && !clusterLayout && (formName == QStringLiteral("anatomy") || arrangementValue < 0.3)) {
        for (const auto &rung : rungs) {
            const auto fraction = std::clamp(qreal(rung.time - dayStart) / (dayEnd - dayStart), 0.0, 1.0);
            const auto screen = project(spinePosition(fraction), matrix);
            const qreal span = 3 + std::min(25.0, std::log1p(rung.events) * 4);
            const bool highlighted = ribbonTime < 0 || (rung.time >= ribbonTime && rung.time < ribbonTime + 300);
            auto colour = recordColour(QStringLiteral("project"), QString::number(rung.project), dataPalette);
            if (replayClock >= 0)
                // Replay: the current five minutes bright, what already happened lit, the rest faint.
                colour.setAlpha(rung.time > replayClock ? 25 : (replayClock - rung.time < 300 ? 255 : 150));
            else
                colour.setAlpha(highlighted ? 235 : 40);
            painter->setPen(QPen(opacity(colour), 1.3));
            const QPointF endpoint = screen + QPointF(span, 0);
            painter->drawLine(screen - QPointF(span, 0), endpoint);
            if (rung.failed)
                painter->drawLine(endpoint, endpoint + QPointF(0, 4));
            if (rung.screenshot)
                painter->drawLine(screen - QPointF(span, 2), screen + QPointF(span, -2));
        }
    }

    painter->setRenderHint(QPainter::Antialiasing);
    QHash<qint64, QPair<QPointF, QString>> labels;
    for (const auto &point : points) {
        if (!pointVisible(point))
            continue;
        const auto screen = project(displayPosition(point), matrix);
        if (!boundingRect().contains(screen))
            continue;
        painter->setPen(Qt::NoPen);
        if (showLabels && (!filtering || matchingIds.contains(point.id)) && !labels.contains(point.folder))
            labels.insert(point.folder, {screen, point.unfiled ? tr("Inbox") : point.folderName});
        if (!pointsDrawn)
            continue;
        auto colour = opacity(point.colour);
        colour.setAlphaF(colour.alphaF() * replayEmphasis(point.time));
        const bool match = filtering && matchingIds.contains(point.id);
        if (filtering && !match)
            colour.setAlphaF(colour.alphaF() * 0.12);
        else if (match)
            colour.setAlphaF(std::min(1.0f, colour.alphaF() * 3));
        painter->setBrush(colour);
        if (neuronMode) {
            const qreal radius = point.radius + 3;
            QRadialGradient glow(screen, radius * 3);
            glow.setColorAt(0, colour.lighter(145));
            glow.setColorAt(0.3, colour);
            auto transparent = colour;
            transparent.setAlpha(0);
            glow.setColorAt(1, transparent);
            painter->setBrush(glow);
            painter->drawEllipse(screen, radius * 3, radius * 3);
        } else {
            painter->drawEllipse(screen, point.radius, point.radius);
            if (match) {
                const qreal width = point.radius + 2;
                painter->setBrush(Qt::NoBrush);
                painter->setPen(QPen(colour, 0.8));
                painter->drawEllipse(screen, width, width);
            }
        }
        if (point.id == selectedId || point.reviewPending) {
            painter->setBrush(Qt::NoBrush);
            painter->setPen(QPen(point.colour.lighter(150), 1));
            painter->drawEllipse(screen, point.radius + 3, point.radius + 3);
            if (point.reviewPending)
                painter->drawEllipse(screen, point.radius + 6, point.radius + 6);
        }
    }
    painter->setPen(QColor(255, 255, 255, 140));
    for (const auto &[position, name] : labels) {
        if (!name.isEmpty())
            painter->drawText(position + QPointF(9, -7), painter->fontMetrics().elidedText(name, Qt::ElideRight, 140));
    }
}

void AtlasView::setForm(const QString &form)
{
    const bool layout = form == QStringLiteral("layout");
    if (layout == clusterLayout)
        return;
    clusterLayout = layout;
    updateImpulses();
    placeRecords();
    if (neuronMode) {
        const auto point = std::find_if(points.cbegin(), points.cend(), [this](const auto &record) {
            return !record.unfiled && record.folder == neuronFolder;
        });
        if (point != points.cend())
            neuronTarget = point->position;
    }
    moveCamera(240);
}

void AtlasView::setBrightness(qreal value)
{
    brightness = std::clamp(value, 0.25, 1.75);
    refresh();
}

void AtlasView::setQuality(int value)
{
    quality = std::clamp(value, 1, 3);
    refresh();
}

void AtlasView::setLabels(const QString &mode)
{
    showLabels = mode == QStringLiteral("always");
    refresh();
}

void AtlasView::setFilterActive(bool enabled)
{
    filtering = enabled;
    refresh();
}

void AtlasView::setFilterIds(const QVariantList &ids)
{
    matchingIds.clear();
    for (const auto &id : ids)
        matchingIds.insert(id.toLongLong());
    refresh();
}

void AtlasView::stopOrbit()
{
    orbitAnimation.stop();
}

void AtlasView::coast(qreal vx, qreal vy)
{
    stopOrbit();
    if (selectedId || !std::isfinite(vx) || !std::isfinite(vy))
        return;
    // OutCubic starts at three times the average speed.
    orbitTravel = QPointF(std::clamp(vx, -2000.0, 2000.0),
                          std::clamp(vy, -2000.0, 2000.0)) * (0.4 / 3);
    if (orbitTravel.manhattanLength() < 1 || VizState::instance()->reducedMotion())
        return;
    orbitProgress = 0;
    orbitAnimation.start();
}

void AtlasView::orbit(qreal horizontal, qreal vertical)
{
    yaw = std::remainder(yaw + horizontal * 0.35, 360.0);
    pitch = std::clamp(pitch + vertical * 0.35, -70.0, 70.0);
    refresh();
}

void AtlasView::pan(qreal horizontal, qreal vertical)
{
    offset += QPointF(horizontal, vertical);
    refresh();
}

void AtlasView::dolly(qreal steps)
{
    // Far enough out for the whole body (nerves reach the feet).
    targetZoom = std::clamp(targetZoom * std::pow(1.12, steps), 0.05, 5.0);
    moveCamera(180);
}

void AtlasView::fit()
{
    stopOrbit();
    setNeurons(false);
    yaw = -27;
    pitch = 12;
    targetZoom = 1;
    offset = {};
    const bool wasBody = bodyViewOn;
    bodyViewOn = false;
    setBrainFocused(false);
    moveCamera(0);
    if (wasBody)
        emit cameraChanged();
}

QMatrix4x4 AtlasView::orientation() const
{
    QMatrix4x4 matrix;
    matrix.rotate(float(pitch), 1, 0, 0);
    matrix.rotate(float(yaw), 0, 1, 0);
    return matrix;
}

QPointF AtlasView::project(const QVector3D &vertex, const QMatrix4x4 &matrix) const
{
    const auto relative = matrix.map(vertex - cameraTarget);
    const qreal scale = std::min(width(), height()) * zoom * 1.35 / extent;
    const qreal depth = std::max(0.4, 1.0 - relative.z() * zoom / (extent * 3));
    return QPointF(width() * 0.5, height() * 0.46) + offset
        + QPointF(relative.x(), -relative.y()) * (scale / depth);
}

static quint64 stableMix(quint64 value)
{
    value = (value ^ (value >> 30)) * Q_UINT64_C(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)) * Q_UINT64_C(0x94d049bb133111eb);
    return value ^ (value >> 31);
}

void AtlasView::setRecords(const QVariantList &incoming)
{
    if (records == incoming)
        return;
    records = incoming;
    placeRecords();
    refresh();
}

const QVector<qsizetype> &AtlasView::folderPatch(qint64 folder, const QVector<QVector3D> &vertices, float share)
{
    const auto cached = folderPatches.constFind(folder);
    if (cached != folderPatches.constEnd())
        return cached.value();

    const auto anchorIndex = qsizetype(stableMix(quint64(folder)) % vertices.size());
    const auto anchor = vertices[anchorIndex];
    // Bigger folders claim more cortex, so a full record lights the whole brain.
    const auto radius = extent * (0.055f + 0.2f * std::sqrt(std::clamp(share, 0.0f, 1.0f)));
    const auto stride = std::max<qsizetype>(1, vertices.size() / 20000);
    QVector<qsizetype> patch{anchorIndex};
    for (qsizetype index = 0; index < vertices.size(); index += stride) {
        if (index != anchorIndex && (vertices[index] - anchor).lengthSquared() <= radius * radius)
            patch.append(index);
    }
    return folderPatches.insert(folder, std::move(patch)).value();
}

QVector3D AtlasView::animatedPosition(const RecordPoint &point) const
{
    const auto origin = filingOrigins.constFind(point.id);
    if (origin == filingOrigins.constEnd())
        return point.position;
    const auto t = float(filingProgress);
    if (t < 0.5f)
        return *origin + (cordTop - *origin) * (t * 2);
    return cordTop + (point.position - cordTop) * (t * 2 - 1);
}

void AtlasView::placeRecords()
{
    QHash<qint64, QVector3D> inboxOrigins;
    // Where each point is drawn now: a morph that is running continues from there. Without it
    // the rebuilt points would start the morph from the world origin and leave the canvas empty
    // (re-colouring by folder mid-glide did exactly that).
    QHash<qint64, QVector3D> shownAt;
    for (const auto &point : points) {
        if (point.unfiled)
            inboxOrigins.insert(point.id, point.position);
        if (morphProgress < 1)
            shownAt.insert(point.id, displayPosition(point));
    }
    points.clear();
    formInputs.clear();
    folderPatches.clear();
    QHash<qint64, int> folderSizes;
    for (const auto &value : records)
        folderSizes[value.toMap().value(QStringLiteral("folder_id")).toLongLong()]++;
    const auto recordCount = float(std::max<qsizetype>(1, records.size()));
    const auto cortex = atlas.constFind(QStringLiteral("cortex"));
    const auto cord = atlas.constFind(QStringLiteral("cord"));
    if (cortex == atlas.constEnd())
        return;
    const auto now = QDateTime::currentSecsSinceEpoch();
    QList<qint64> groups;
    QHash<qint64, qsizetype> groupOrder;
    if (clusterLayout) {
        QSet<qint64> unique;
        for (const auto &record : records)
            unique.insert(record.toMap().value(QStringLiteral("folder_id")).toLongLong());
        groups = unique.values();
        std::sort(groups.begin(), groups.end());
        for (qsizetype i = 0; i < groups.size(); ++i)
            groupOrder.insert(groups[i], i);
    }
    const qsizetype columns = std::max<qsizetype>(1, qsizetype(std::ceil(std::sqrt(groups.size()))));
    const qsizetype rows = (groups.size() + columns - 1) / columns;
    const float spacing = extent * 0.68f / float(std::max(columns, rows));
    points.reserve(records.size());
    for (const auto &value : records) {
        const auto item = value.toMap();
        const auto id = item.value(QStringLiteral("id")).toLongLong();
        const auto folderValue = item.value(QStringLiteral("folder_id"));
        const auto folder = folderValue.toLongLong();
        const auto time = item.value(QStringLiteral("occurred_at")).toLongLong();
        const bool unfiled = folderValue.isNull();
        QVector3D position;
        if (clusterLayout) {
            const auto slot = groupOrder.value(folder);
            const float x = (float(slot % columns) - float(columns - 1) / 2) * spacing;
            const float y = (float(rows - 1) / 2 - float(slot / columns)) * spacing;
            const auto seed = stableMix(quint64(id));
            const qreal height = qreal(seed & 0xffff) / 32767.5 - 1;
            const qreal angle = qreal((seed >> 16) & 0xffff) / 65536 * 6.283185307179586;
            const qreal radius = spacing * 0.36 * std::cbrt(qreal((seed >> 32) & 0xffff) / 65535);
            const qreal band = radius * std::sqrt(1 - height * height);
            position = center + QVector3D(x + band * std::cos(angle), y + radius * height, band * std::sin(angle));
        } else if (unfiled && cord != atlas.constEnd() && !cord->vertices.isEmpty()) {
            const auto &vertices = cord->vertices;
            const auto seed = stableMix(quint64(id)) % vertices.size();
            position = vertices[seed];
            position.setY(cordBottom.y() + (position.y() - cordBottom.y()) * 0.16f);
        } else {
            const auto &vertices = cortex->vertices;
            const auto &patch = folderPatch(folder, vertices, folderSizes.value(folder) / recordCount);
            position = vertices[patch[stableMix(quint64(id)) % patch.size()]];
        }
        auto colour = recordColour(QStringLiteral("folder"), QString::number(folder), dataPalette);
        if (dataPalette == QStringLiteral("Mono") && item.value(QStringLiteral("links")).toInt() >= 5)
            colour = QColor(Qt::white);
        const auto ageDays = std::clamp((double(now) - double(time)) / 86400.0, 0.0, 90.0);
        colour.setAlphaF(float((unfiled ? 0.64 : 1.0) * (1.0 - 0.46 * ageDays / 90.0)));
        const auto words = item.value(QStringLiteral("words")).toDouble();
        const auto degree = item.value(QStringLiteral("links")).toDouble();
        const auto radius = std::min(3.0, 0.75 + std::min(1.25, std::log1p(words) / 5)
                                     + std::min(1.0, std::log1p(degree) / 4));
        RecordPoint point{id, position, colour, radius,
                          item.value(QStringLiteral("review_pending")).toBool(), unfiled, folder,
                          item.value(QStringLiteral("folder_name")).toString(), qint64(time)};
        point.alpha = float(colour.alphaF());
        points.append(point);
        forms::Input input;
        input.id = id;
        input.time = time;
        input.added = item.value(QStringLiteral("added_at"), time).toLongLong();
        input.folder = unfiled ? 0 : folder;
        input.folderName = point.folderName;
        input.source = item.value(QStringLiteral("source")).toString();
        input.kind = item.value(QStringLiteral("kind")).toString();
        input.project = item.value(QStringLiteral("project")).toString();
        input.words = int(words);
        input.links = int(degree);
        formInputs.append(input);
    }
    filingAnimation.stop();
    filingOrigins.clear();
    for (const auto &point : points) {
        const auto origin = inboxOrigins.constFind(point.id);
        if (!point.unfiled && origin != inboxOrigins.constEnd())
            filingOrigins.insert(point.id, origin.value());
    }
    if (clusterLayout)
        filingOrigins.clear();
    if (!filingOrigins.isEmpty() && VizState::instance()->reducedMotion())
        filingOrigins.clear();
    if (!filingOrigins.isEmpty()) {
        filingProgress = 0;
        filingAnimation.start();
    }
    computeForm();
    recolour();
    if (morphProgress < 1) {
        for (auto &point : points)
            point.from = shownAt.value(point.id, point.position);
    }
    emit pointsChanged();
}

void AtlasView::setSelected(qint64 id)
{
    if (selectedId == id)
        return;
    stopOrbit();
    selectedId = id;
    emit selectedChanged();
    refresh();
}

qint64 AtlasView::pointAt(qreal x, qreal y) const
{
    const auto matrix = orientation();
    const QPointF cursor(x, y);
    qreal nearest = 100;
    qint64 found = 0;
    for (const auto &point : points) {
        if (!pointVisible(point))
            continue;
        const auto delta = project(displayPosition(point), matrix) - cursor;
        const auto distance = QPointF::dotProduct(delta, delta);
        if (distance < nearest) {
            nearest = distance;
            found = point.id;
        }
    }
    return found;
}

void AtlasView::selectAt(qreal x, qreal y)
{
    setSelected(pointAt(x, y));
}

void AtlasView::setRungs(const QVariantList &incoming)
{
    rungs.clear();
    rungs.reserve(incoming.size());
    for (const auto &value : incoming) {
        const auto row = value.toMap();
        rungs.append({row.value(QStringLiteral("start")).toLongLong(),
                      row.value(QStringLiteral("project_id")).toLongLong(),
                      row.value(QStringLiteral("events")).toInt(),
                      row.value(QStringLiteral("failed")).toBool(),
                      row.value(QStringLiteral("screenshot")).toBool()});
    }
    refresh();
}

void AtlasView::moveCamera(int duration)
{
    const bool onSpine = !clusterLayout && !focused && ribbonTime >= dayStart && ribbonTime < dayEnd && dayEnd > dayStart;
    const auto target = neuronMode ? neuronTarget : bodyViewOn ? bodyCenter : onSpine
        ? spinePosition(qreal(ribbonTime - dayStart) / (dayEnd - dayStart))
        : center;
    cameraAnimation.stop();
    startCamera = { zoom, cameraTarget, spineOpacity };
    endCamera = { targetZoom, target, focused ? 0.08 : 1.0 };
    if (duration == 0 || VizState::instance()->reducedMotion()) {
        zoom = endCamera.zoom;
        cameraTarget = endCamera.target;
        spineOpacity = endCamera.spineOpacity;
        refresh();
        return;
    }
    cameraAnimation.setDuration(duration);
    cameraAnimation.start();
}

void AtlasView::setBrainFocused(bool enabled)
{
    if (focused == enabled)
        return;
    focused = enabled;
    if (focused) {
        bodyViewOn = false;
        targetZoom = 1;
        offset = {};
    }
    emit brainFocusedChanged();
    emit cameraChanged();
    moveCamera(280);
}

void AtlasView::setRibbonTime(qint64 time) { ribbonTime = time; moveCamera(180); }

void AtlasView::setReplayTime(qint64 time)
{
    time = std::max<qint64>(-1, time);
    if (time == replayClock)
        return;
    const auto previous = replayClock;
    replayClock = time;
    emit replayChanged(previous);
    update();
}

void AtlasView::setReplayFrom(qint64 time)
{
    if (time == replayStart)
        return;
    replayStart = time;
    emit replayChanged(replayClock);
    update();
}

float AtlasView::replayEmphasis(qint64 time) const
{
    if (replayClock < 0)
        return 1;
    if (time < replayStart || time > replayClock)
        return 0.06f;
    // Fresh for fifteen minutes of replayed time, then settles at half.
    const auto age = double(replayClock - time);
    return float(0.5 + 0.5 * std::clamp(1.0 - age / 900.0, 0.0, 1.0));
}

int AtlasView::replayCount() const
{
    if (replayClock < 0)
        return 0;
    return int(std::count_if(points.cbegin(), points.cend(), [this](const RecordPoint &point) {
        return point.time >= replayStart && point.time <= replayClock;
    }));
}
void AtlasView::setDayStart(qint64 time) { dayStart = time; moveCamera(180); }
void AtlasView::setDayEnd(qint64 time) { dayEnd = time; moveCamera(180); }

void AtlasView::setLinks(const QVariantList &incoming)
{
    links.clear();
    for (const auto &value : incoming) {
        const auto link = value.toMap();
        links.append({link.value(QStringLiteral("from")).toLongLong(),
                      link.value(QStringLiteral("to")).toLongLong()});
    }
    refresh();
}

bool AtlasView::pointVisible(const RecordPoint &point) const
{
    if (hideUnsortedValue && point.unfiled && formName != QStringLiteral("anatomy"))
        return false;
    return !neuronMode || (!point.unfiled && point.folder == neuronFolder);
}

// ----- Forms -----------------------------------------------------------------------------------

static float easeInOutCubic(float t)
{
    return t < 0.5f ? 4 * t * t * t : 1 - std::pow(-2 * t + 2, 3.0f) / 2;
}

QVector3D AtlasView::formWorld(const QVector3D &normalised) const
{
    return center + normalised * (extent * 0.3f);
}

QVector3D AtlasView::displayPosition(const RecordPoint &point) const
{
    const auto anatomy = animatedPosition(point);
    QVector3D target = anatomy;
    if (formName != QStringLiteral("anatomy") && arrangementValue > 0) {
        const auto a = float(arrangementValue);
        const auto blend = a * a * (3 - 2 * a);
        target = anatomy + (formWorld(point.layout) - anatomy) * blend;
    }
    if (morphProgress >= 1)
        return target;
    // Each point leaves on its own beat (left to right, with a little noise) and arcs towards
    // the viewer mid-flight, so a change of form reads as one flowing sweep.
    const float t = std::clamp((float(morphProgress) - point.delay) / 0.6f, 0.0f, 1.0f);
    const float e = easeInOutCubic(t);
    const float lift = std::sin(e * 3.14159265f) * extent * 0.06f;
    return point.from + (target - point.from) * e + QVector3D(0, 0, lift);
}

void AtlasView::computeForm()
{
    if (formName == QStringLiteral("anatomy") || formInputs.isEmpty()) {
        formResult = {};
        emit formChanged();
        return;
    }
    spec.form = formName;
    // Forms use the global time window: only entries inside it are arranged (the rest are not
    // drawn), so the answers speak for the window too.
    const auto *state = VizState::instance();
    QVector<forms::Input> chosen;
    QVector<qsizetype> slot(points.size(), -1);
    chosen.reserve(formInputs.size());
    for (qsizetype i = 0; i < formInputs.size(); ++i) {
        if (state->inPeriod(formInputs[i].time)) {
            slot[i] = chosen.size();
            chosen.append(formInputs[i]);
        }
    }
    formResult = forms::layout(chosen, spec);
    for (qsizetype i = 0; i < points.size(); ++i) {
        auto &point = points[i];
        const auto k = slot.value(i, -1);
        point.layout = k >= 0 ? formResult.positions.value(k) : QVector3D();
        point.formGroup = k >= 0 ? formResult.group.value(k) : 0;
        const auto jitter = float(stableMix(quint64(point.id) ^ 0x5bd1e995u) & 0xffff) / 65536.0f;
        const auto across = std::clamp((point.layout.x() + 1.6f) / 3.2f, 0.0f, 1.0f);
        point.delay = 0.4f * (0.7f * across + 0.3f * jitter);
    }
    emit formChanged();
}

void AtlasView::beginMorph()
{
    for (auto &point : points)
        point.from = displayPosition(point);
    if (VizState::instance()->reducedMotion()) {
        morphProgress = 1;
        return;
    }
    morphAnimation.stop();
    morphProgress = 0;
    emit morphingChanged();
    morphAnimation.start();
}

void AtlasView::recolour()
{
    if (colourMode == QStringLiteral("folder") && formName == QStringLiteral("anatomy"))
        return;
    for (qsizetype i = 0; i < points.size(); ++i) {
        auto &point = points[i];
        QColor colour;
        const auto &input = formInputs.value(i);
        if (colourMode == QStringLiteral("form"))
            colour = formName == QStringLiteral("anatomy") ? recordColour(QStringLiteral("folder"), QString::number(point.folder), dataPalette)
                                                           : recordColour(QStringLiteral("group"), QString::number(point.formGroup + 1), dataPalette);
        else if (colourMode == QStringLiteral("source"))
            colour = recordColour(QStringLiteral("source"), input.source, dataPalette);
        else if (colourMode == QStringLiteral("kind"))
            colour = recordColour(QStringLiteral("kind"), input.kind, dataPalette);
        else if (colourMode == QStringLiteral("project"))
            colour = recordColour(QStringLiteral("tag"), input.project, dataPalette);
        else if (colourMode == QStringLiteral("none"))
            colour = QColor(Qt::white);
        else
            colour = recordColour(QStringLiteral("folder"), QString::number(point.unfiled ? 0 : point.folder), dataPalette);
        // Arranged points glow brighter than the anatomy's aged ones, like the reference.
        colour.setAlphaF(formName == QStringLiteral("anatomy") ? point.alpha : std::min(1.0f, 0.35f + point.alpha));
        point.colour = colour;
    }
}

void AtlasView::setLayoutForm(const QString &form)
{
    const auto next = form.isEmpty() ? QStringLiteral("anatomy") : form;
    if (next == formName)
        return;
    beginMorph();
    formName = next;
    computeForm();
    recolour();
    if (formName != QStringLiteral("anatomy") && arrangementValue <= 0) {
        arrangementValue = 1;
        emit arrangementChanged();
    }
    faceCamera();
    updateTurning();
    emit pointsChanged();
    refresh();
}

void AtlasView::setFormSpec(const QVariantMap &incoming)
{
    if (incoming == specMap)
        return;
    specMap = incoming;
    spec.axisA = incoming.value(QStringLiteral("axisA")).toString();
    spec.orderA = incoming.value(QStringLiteral("orderA"), QStringLiteral("date")).toString();
    spec.axisB = incoming.value(QStringLiteral("axisB")).toString();
    spec.orderB = incoming.value(QStringLiteral("orderB"), QStringLiteral("count")).toString();
    spec.swap = incoming.value(QStringLiteral("swap")).toBool();
    spec.counts = incoming.value(QStringLiteral("counts")).toBool();
    spec.threeD = incoming.value(QStringLiteral("threeD")).toBool();
    spec.tree = incoming.value(QStringLiteral("tree")).toBool();
    spec.ownPeak = incoming.value(QStringLiteral("ownPeak")).toBool();
    spec.keep = incoming.value(QStringLiteral("keep"), 24).toInt();
    if (formName == QStringLiteral("anatomy")) {
        emit formChanged();
        return;
    }
    beginMorph();
    computeForm();
    recolour();
    faceCamera();
    updateTurning();
    emit pointsChanged();
    refresh();
}

void AtlasView::setArrangement(qreal value)
{
    value = std::clamp(value, 0.0, 1.0);
    if (qFuzzyCompare(value + 1, arrangementValue + 1))
        return;
    const bool crossed = (value > 0.5) != (arrangementValue > 0.5);
    arrangementValue = value;
    emit arrangementChanged();
    if (crossed) {
        faceCamera();
        updateTurning();
    }
    emit pointsChanged();
    refresh();
}

void AtlasView::faceCamera()
{
    // Flat forms turn to face the viewer; anatomy and 3D forms return to the three-quarter view.
    const bool flat = formName != QStringLiteral("anatomy") && arrangementValue > 0.5 && formResult.flat;
    faceToYaw = flat ? 0 : -27;
    faceToPitch = flat ? 0 : 12;
    if (qFuzzyCompare(yaw + 1000, faceToYaw + 1000) && qFuzzyCompare(pitch + 1000, faceToPitch + 1000))
        return;
    faceFromYaw = std::remainder(yaw, 360.0);
    faceFromPitch = pitch;
    if (VizState::instance()->reducedMotion()) {
        yaw = faceToYaw;
        pitch = faceToPitch;
        refresh();
        return;
    }
    faceAnimation.stop();
    faceAnimation.start();
}

void AtlasView::setTurning(bool enabled)
{
    if (turningOn == enabled)
        return;
    turningOn = enabled;
    emit motionChanged();
    updateTurning();
}

void AtlasView::setTurnSpeed(qreal speed)
{
    speed = std::clamp(speed, 0.1, 4.0);
    if (qFuzzyCompare(speed, turnSpeedValue))
        return;
    turnSpeedValue = speed;
    emit motionChanged();
}

void AtlasView::updateTurning()
{
    // Turning only spins things with depth: the anatomy and the 3D forms.
    const bool flat = formName != QStringLiteral("anatomy") && arrangementValue > 0.5 && formResult.flat;
    const bool run = turningOn && !flat && !VizState::instance()->reducedMotion();
    if (run && !turnTimer.isActive())
        turnTimer.start();
    else if (!run)
        turnTimer.stop();
}

void AtlasView::setColourBy(const QString &mode)
{
    if (colourMode == mode)
        return;
    colourMode = mode;
    if (mode == QStringLiteral("folder"))
        placeRecords();
    else
        recolour();
    emit formChanged();
    emit pointsChanged();
    refresh();
}

void AtlasView::setHideUnsorted(bool hide)
{
    if (hideUnsortedValue == hide)
        return;
    hideUnsortedValue = hide;
    emit formChanged();
    emit pointsChanged();
    refresh();
}

QVariantList AtlasView::formLabels() const
{
    QVariantList out;
    for (const auto &label : formResult.labels) {
        const auto world = formWorld(label.at);
        out.append(QVariantMap{{QStringLiteral("text"), label.text},
                               {QStringLiteral("x"), world.x()}, {QStringLiteral("y"), world.y()}, {QStringLiteral("z"), world.z()},
                               {QStringLiteral("angle"), label.angle}, {QStringLiteral("align"), label.align},
                               {QStringLiteral("boxed"), label.boxed}, {QStringLiteral("weight"), label.weight}});
    }
    return out;
}

QPointF AtlasView::projectForm(qreal x, qreal y, qreal z) const
{
    return project(QVector3D(float(x), float(y), float(z)), orientation());
}

bool AtlasView::formAnimating() const
{
    return morphProgress < 1 || faceAnimation.state() == QAbstractAnimation::Running || turnTimer.isActive() || filingProgress < 1;
}

QVector<AtlasView::GpuGuide> AtlasView::guidePoints() const
{
    QVector<GpuGuide> out;
    if (!guidesShown || formName == QStringLiteral("anatomy") || arrangementValue <= 0.02)
        return out;
    const auto a = float(arrangementValue);
    const float fade = a * a * (3 - 2 * a) * float(morphProgress * morphProgress);
    if (fade <= 0.01f)
        return out;
    out.reserve(formResult.guides.size());
    for (const auto &guide : formResult.guides) {
        QColor colour = guide.group < 0 ? QColor(Qt::white)
                                        : recordColour(QStringLiteral("group"), QString::number(guide.group + 1), dataPalette);
        if (guide.group >= 0 && colourMode == QStringLiteral("none"))
            colour = QColor(Qt::white);
        colour.setAlphaF(std::clamp(guide.alpha * fade, 0.0f, 1.0f));
        out.append({formWorld(guide.at), colour});
    }
    return out;
}

void AtlasView::setNeurons(bool enabled)
{
    if (neuronMode == enabled)
        return;
    if (enabled) {
        const auto seed = std::find_if(points.cbegin(), points.cend(), [this](const auto &point) {
            return !point.unfiled && (selectedId == 0 || point.id == selectedId);
        });
        if (seed == points.cend())
            return;
        neuronFolder = seed->folder;
        neuronTarget = seed->position;
        impulseClock.start();
        bodyViewOn = false;
    }
    neuronMode = enabled;
    updateImpulses();
    emit cameraChanged();
    targetZoom = enabled ? 4.5 : 1;
    moveCamera(280);
    emit neuronsChanged();
}

QColor recordColour(const QString &property, const QString &key, const QString &palette)
{
    // Folders, projects, tags and sources keep their hue role across palettes; see PaletteStore.
    return PaletteStore::instance()->colour(property, key, palette);
}

void AtlasView::setDataPalette(const QString &palette)
{
    if (dataPalette == palette)
        return;
    dataPalette = palette;
    placeRecords();
    refresh();
}

QVector3D AtlasView::spinePosition(qreal fraction) const
{
    return center - QVector3D(0, extent * float(0.27 + 0.23 * fraction), 0);
}

QVariantMap AtlasView::rungAt(qreal x, qreal y) const
{
    if (focused || clusterLayout || neuronMode || dayEnd <= dayStart)
        return {};
    const auto matrix = orientation();
    qreal nearest = 64;
    const Rung *found = nullptr;
    for (const auto &rung : rungs) {
        if (!rung.events)
            continue;
        const auto fraction = std::clamp(qreal(rung.time - dayStart) / (dayEnd - dayStart), 0.0, 1.0);
        const auto screen = project(spinePosition(fraction), matrix);
        const qreal span = 3 + std::min(25.0, std::log1p(rung.events) * 4);
        const qreal dx = std::max(0.0, std::abs(screen.x() - x) - span);
        const qreal dy = screen.y() - y;
        const qreal distance = dx * dx + dy * dy;
        if (distance < nearest) {
            nearest = distance;
            found = &rung;
        }
    }
    if (!found)
        return {};
    return {{QStringLiteral("time"), found->time}, {QStringLiteral("project"), found->project},
            {QStringLiteral("count"), found->events}};
}

bool AtlasView::cortexAt(qreal x, qreal y) const
{
    const auto cortex = atlas.constFind(QStringLiteral("cortex"));
    if (cortex == atlas.constEnd())
        return false;
    const auto matrix = orientation();
    const auto &vertices = cortex->vertices;
    const auto stride = std::max<qsizetype>(1, vertices.size() / 6000);
    for (qsizetype i = 0; i < vertices.size(); i += stride) {
        const auto delta = project(vertices[i], matrix) - QPointF(x, y);
        if (QPointF::dotProduct(delta, delta) < 144)
            return true;
    }
    return false;
}

void AtlasView::refresh()
{
    emit viewChanged();
    update();
}

void AtlasView::setDrawPoints(bool enabled)
{
    if (enabled == pointsDrawn)
        return;
    pointsDrawn = enabled;
    refresh();
}

QMatrix4x4 AtlasView::pointMatrix() const
{
    // The same projection as project(), as a homogeneous matrix: w carries the perspective
    // depth 1 - z * zoom / (3 * extent), so the GPU divide matches the CPU path. The CPU path
    // clamps depth at 0.4, which only matters for points behind the camera plane.
    const auto scale = float(std::min(width(), height()) * zoom * 1.35 / extent);
    const auto k = float(zoom / (extent * 3));
    const auto cx = float(width() * 0.5 + offset.x());
    const auto cy = float(height() * 0.46 + offset.y());
    const QMatrix4x4 perspective(scale, 0, -cx * k, cx,
                                 0, -scale, -cy * k, cy,
                                 0, 0, 0, 0,
                                 0, 0, -k, 1);
    QMatrix4x4 relative = orientation();
    relative.translate(-cameraTarget);
    return perspective * relative;
}

QVector<AtlasView::GpuPoint> AtlasView::gpuPoints() const
{
    QVector<GpuPoint> out;
    out.reserve(points.size());
    for (const auto &point : points) {
        out.append({point.id, displayPosition(point), point.colour, float(point.radius), point.reviewPending,
                    pointVisible(point), point.folder, point.unfiled, point.time});
    }
    return out;
}

bool AtlasView::filingInProgress() const
{
    return filingProgress < 1;
}

void AtlasView::setDrawMesh(bool enabled)
{
    if (enabled == meshDrawn)
        return;
    meshDrawn = enabled;
    refresh();
}

QVector<QVector3D> AtlasView::meshVertices(const QString &group) const
{
    const auto it = atlas.constFind(group);
    return it == atlas.constEnd() ? QVector<QVector3D>() : it->vertices;
}

AtlasView::MeshState AtlasView::meshState() const
{
    // Same rules as paint(): level of detail from zoom and the quality cap, body fades in below
    // zoom 0.68, the cord follows the spine opacity, the cortex dims in neuron mode.
    MeshState state;
    // The anatomy fades out as the record is arranged into a form.
    const float arranged = formName == QStringLiteral("anatomy") ? 0.0f : float(arrangementValue);
    state.visible = !clusterLayout && !atlas.isEmpty() && arranged < 0.98f;
    state.lod = std::min(quality, zoom < 0.52 ? 1 : zoom < 0.82 ? 2 : 3);
    state.bodyOpacity = float(std::clamp((0.68 - zoom) / 0.1, 0.0, 1.0));
    state.spineOpacity = float(spineOpacity);
    state.neuronMode = neuronMode;
    state.brightness = float(brightness) * (1 - arranged);
    state.styleRevision = styleRevision;
    state.opacityRevision = opacityRevision;
    return state;
}

QVariantList AtlasView::systems() const
{
    // People read the body from the top down; drawing order is the reverse.
    QVariantList out;
    const auto &all = anatomySystems();
    for (auto it = all.crbegin(); it != all.crend(); ++it)
        out.append(QVariantMap{{QStringLiteral("key"), QLatin1String(it->key)},
                               {QStringLiteral("name"), tr(it->name)},
                               {QStringLiteral("lines"), it->lines}});
    return out;
}

void AtlasView::setSystemOpacity(const QVariantMap &map)
{
    if (map == opacityMap)
        return;
    opacityMap = map;
    opacityCache.clear();
    for (auto it = map.constBegin(); it != map.constEnd(); ++it) {
        bool ok = false;
        const auto value = it.value().toReal(&ok);
        if (ok && std::isfinite(value))
            opacityCache.insert(it.key(), std::clamp(value, 0.0, 2.0));
    }
    ++opacityRevision;
    updateImpulses();
    emit anatomyChanged();
    refresh();
}

void AtlasView::setSystemColours(const QVariantMap &map)
{
    if (map == colourMap)
        return;
    colourMap = map;
    colourCache.clear();
    for (auto it = map.constBegin(); it != map.constEnd(); ++it) {
        const QColor colour(it.value().toString());
        if (colour.isValid())
            colourCache.insert(it.key(), colour);
    }
    ++styleRevision;
    emit anatomyChanged();
    refresh();
}

void AtlasView::setPointSize(qreal size)
{
    size = std::clamp(size, 0.5, 4.0);
    if (qFuzzyCompare(size, pointSizeValue))
        return;
    pointSizeValue = size;
    ++styleRevision;
    emit anatomyChanged();
    refresh();
}

void AtlasView::setImpulses(bool enabled)
{
    if (enabled == impulsesOn)
        return;
    impulsesOn = enabled;
    updateImpulses();
    emit anatomyChanged();
    refresh();
}

QColor AtlasView::systemColour(const QString &key) const
{
    const auto &all = anatomySystems();
    const auto system = std::find_if(all.cbegin(), all.cend(), [&](const auto &s) { return key == QLatin1String(s.key); });
    auto colour = colourCache.value(key, QColor(255, 255, 255));
    colour.setAlpha(system == all.cend() ? 56 : system->alpha);
    return colour;
}

qreal AtlasView::systemFade(const QString &key) const
{
    qreal fade = opacityCache.value(key, 1.0);
    if (key == QStringLiteral("cord") || key == QStringLiteral("nerves") || key == QStringLiteral("ganglia"))
        fade *= spineOpacity;
    else if (key == QStringLiteral("cortex") && neuronMode)
        fade *= 26.0 / 56.0;
    return fade;
}

void AtlasView::updateImpulses()
{
    const auto nerves = atlas.constFind(QStringLiteral("nerves"));
    const bool nervesShown = impulsesOn && nerves != atlas.constEnd() && !nerves->paths.isEmpty()
        && opacityCache.value(QStringLiteral("nerves"), 1.0) > 0.01 && !clusterLayout;
    const bool run = !VizState::instance()->reducedMotion() && (neuronMode || nervesShown);
    // Neuron links pulse at 30 frames a second; nerve signals are slower and need only 20.
    impulseTimer.setInterval(neuronMode ? 33 : 50);
    if (run && !impulseTimer.isActive())
        impulseTimer.start();
    else if (!run)
        impulseTimer.stop();
}

void AtlasView::showBody()
{
    stopOrbit();
    setNeurons(false);
    setBrainFocused(false);
    bodyViewOn = true;
    offset = {};
    // project() maps extent to 1.35 x the short side at zoom 1; leave a margin around the body.
    targetZoom = std::clamp(0.62 * extent / bodyHeight, 0.05, 1.0);
    moveCamera(VizState::instance()->reducedMotion() ? 0 : 420);
    emit cameraChanged();
}

void AtlasView::lookFrom(const QString &side)
{
    static const QHash<QString, QPair<qreal, qreal>> angles{
        {QStringLiteral("front"), {0, 0}}, {QStringLiteral("back"), {180, 0}},
        {QStringLiteral("left"), {90, 0}}, {QStringLiteral("right"), {-90, 0}},
        {QStringLiteral("top"), {0, 70}}, {QStringLiteral("bottom"), {0, -70}},
    };
    const auto it = angles.constFind(side);
    if (it == angles.constEnd())
        return;
    stopOrbit();
    // Glide there through the face animation (which also stops any glide already running,
    // so a form change cannot pull the camera back), the short way round.
    faceAnimation.stop();
    faceFromYaw = std::remainder(yaw, 360.0);
    faceFromPitch = pitch;
    faceToYaw = faceFromYaw + std::remainder(it->first - faceFromYaw, 360.0);
    faceToPitch = it->second;
    if (VizState::instance()->reducedMotion()) {
        yaw = faceToYaw;
        pitch = faceToPitch;
        refresh();
    } else {
        faceAnimation.start();
    }
    emit cameraChanged();
}

QVariantMap AtlasView::camera() const
{
    return {{QStringLiteral("yaw"), yaw}, {QStringLiteral("pitch"), pitch}, {QStringLiteral("zoom"), targetZoom},
            {QStringLiteral("body"), bodyViewOn}, {QStringLiteral("x"), offset.x()}, {QStringLiteral("y"), offset.y()}};
}

void AtlasView::setCamera(const QVariantMap &camera)
{
    const auto number = [&](const char *key, qreal fallback) {
        bool ok = false;
        const auto value = camera.value(QLatin1String(key)).toReal(&ok);
        return ok && std::isfinite(value) ? value : fallback;
    };
    stopOrbit();
    faceAnimation.stop();
    setNeurons(false);
    setBrainFocused(false);
    yaw = std::remainder(number("yaw", yaw), 360.0);
    pitch = std::clamp(number("pitch", pitch), -70.0, 70.0);
    targetZoom = std::clamp(number("zoom", 1), 0.05, 5.0);
    bodyViewOn = camera.value(QStringLiteral("body")).toBool();
    offset = QPointF(std::clamp(number("x", 0), -4000.0, 4000.0), std::clamp(number("y", 0), -4000.0, 4000.0));
    moveCamera(VizState::instance()->reducedMotion() ? 0 : 320);
    emit cameraChanged();
}
