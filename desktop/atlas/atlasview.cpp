#include "atlasview.h"
#include "../viz/palettestore.h"
#include "../viz/vizstate.h"

#include <QMatrix4x4>
#include <QPainter>
#include <QRadialGradient>
#include <QDateTime>
#include <algorithm>
#include <cmath>
#include <limits>

AtlasView::AtlasView(QQuickItem *parent) : QQuickPaintedItem(parent)
{
    // Reduced motion parks everything that moves on its own: impulses stop at once.
    connect(VizState::instance(), &VizState::reducedMotionChanged, this, [this] {
        if (VizState::instance()->reducedMotion()) {
            impulseTimer.stop();
            orbitAnimation.stop();
            filingAnimation.stop();
            filingProgress = 1;
            refresh();
        } else if (neuronMode) {
            impulseTimer.start();
        }
    });
    // Set here rather than in QML: the "Corpusbrain 1.0" registration hides QQuickItem's
    // revisioned activeFocusOnTab, which made AtlasCanvas.qml fail to load on Qt 6.8.
    setActiveFocusOnTab(true);
    impulseTimer.setInterval(33);
    connect(&impulseTimer, &QTimer::timeout, this, [this] { refresh(); });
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
        painter->setPen(QPen(opacity(colour), 1.3, Qt::SolidLine, Qt::RoundCap));
        painter->drawPoints(points);
    };

    if (!clusterLayout && meshDrawn) {
        const auto bodyOpacity = std::clamp((0.68 - zoom) / 0.1, 0.0, 1.0);
        if (bodyOpacity > 0)
            draw(QStringLiteral("bone"), QColor(255, 255, 255, int(26 * bodyOpacity)), 24000);
        draw(QStringLiteral("cord"), QColor(255, 255, 255, int(140 * spineOpacity)), 5000);
        draw(QStringLiteral("brainstem"), QColor(255, 255, 255, 140), 4000);
        draw(QStringLiteral("cerebellum"), QColor(255, 255, 255, 56), 7000);
        draw(QStringLiteral("cortex"), QColor(255, 255, 255, neuronMode ? 26 : 56), 24000);
    }

    if (neuronMode) {
        QHash<qint64, QPointF> somas;
        for (const auto &point : points) {
            if (pointVisible(point))
                somas.insert(point.id, project(animatedPosition(point), matrix));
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

    if (dayEnd > dayStart && !focused && !clusterLayout) {
        for (const auto &rung : rungs) {
            const auto fraction = std::clamp(qreal(rung.time - dayStart) / (dayEnd - dayStart), 0.0, 1.0);
            const auto screen = project(spinePosition(fraction), matrix);
            const qreal span = 3 + std::min(25.0, std::log1p(rung.events) * 4);
            const bool highlighted = ribbonTime < 0 || (rung.time >= ribbonTime && rung.time < ribbonTime + 300);
            auto colour = recordColour(QStringLiteral("project"), QString::number(rung.project), dataPalette);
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
        const auto screen = project(animatedPosition(point), matrix);
        if (!boundingRect().contains(screen))
            continue;
        painter->setPen(Qt::NoPen);
        if (showLabels && (!filtering || matchingIds.contains(point.id)) && !labels.contains(point.folder))
            labels.insert(point.folder, {screen, point.unfiled ? tr("Inbox") : point.folderName});
        if (!pointsDrawn)
            continue;
        auto colour = opacity(point.colour);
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
    targetZoom = std::clamp(targetZoom * std::pow(1.12, steps), 0.22, 5.0);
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
    setBrainFocused(false);
    moveCamera(0);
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

const QVector<qsizetype> &AtlasView::folderPatch(qint64 folder, const QVector<QVector3D> &vertices)
{
    const auto cached = folderPatches.constFind(folder);
    if (cached != folderPatches.constEnd())
        return cached.value();

    const auto anchorIndex = qsizetype(stableMix(quint64(folder)) % vertices.size());
    const auto anchor = vertices[anchorIndex];
    const auto radius = extent * 0.055f;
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
    for (const auto &point : points) {
        if (point.unfiled)
            inboxOrigins.insert(point.id, point.position);
    }
    points.clear();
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
            const auto &patch = folderPatch(folder, vertices);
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
        points.append({id, position, colour, radius,
                       item.value(QStringLiteral("review_pending")).toBool(), unfiled, folder,
                       item.value(QStringLiteral("folder_name")).toString(), qint64(time)});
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
        const auto delta = project(animatedPosition(point), matrix) - cursor;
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
    const auto target = neuronMode ? neuronTarget : onSpine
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
        targetZoom = 1;
        offset = {};
    }
    emit brainFocusedChanged();
    moveCamera(280);
}

void AtlasView::setRibbonTime(qint64 time) { ribbonTime = time; moveCamera(180); }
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
    return !neuronMode || (!point.unfiled && point.folder == neuronFolder);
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
        if (!VizState::instance()->reducedMotion())
            impulseTimer.start();
    } else {
        impulseTimer.stop();
    }
    neuronMode = enabled;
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
        out.append({point.id, animatedPosition(point), point.colour, float(point.radius), point.reviewPending,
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
    state.visible = !clusterLayout && !atlas.isEmpty();
    state.lod = std::min(quality, zoom < 0.52 ? 1 : zoom < 0.82 ? 2 : 3);
    state.bodyOpacity = float(std::clamp((0.68 - zoom) / 0.1, 0.0, 1.0));
    state.spineOpacity = float(spineOpacity);
    state.neuronMode = neuronMode;
    state.brightness = float(brightness);
    return state;
}
