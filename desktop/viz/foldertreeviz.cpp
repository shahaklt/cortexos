#include "foldertreeviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QKeyEvent>
#include <QLocale>
#include <QMouseEvent>
#include <QWheelEvent>

#include <cmath>

FolderTreeViz::FolderTreeViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    // The Inbox starts open so unfiled entries are one glance away.
    open.insert(0);
}

void FolderTreeViz::setFolders(const QVariantList &folders)
{
    folderData = folders;
    emit treeChanged();
    invalidate();
}

void FolderTreeViz::setEntries(const QVariantList &entries)
{
    entryData = entries;
    emit treeChanged();
    invalidate();
}

void FolderTreeViz::setRowHeight(qreal height)
{
    pitch = std::max<qreal>(18, height);
    emit treeChanged();
    invalidate();
}

void FolderTreeViz::toggle(qint64 folder)
{
    if (open.contains(folder))
        open.remove(folder);
    else
        open.insert(folder);
    invalidate();
}

void FolderTreeViz::expandAll(bool expanded)
{
    open.clear();
    if (expanded) {
        open.insert(0);
        for (const auto &value : folderData)
            open.insert(value.toMap().value(QStringLiteral("id")).toLongLong());
    }
    invalidate();
}

QVector<FolderTreeViz::Row> FolderTreeViz::layoutRows() const
{
    QHash<qint64, QVector<QVariantMap>> entriesByFolder;
    QSet<qint64> known;
    for (const auto &value : folderData)
        known.insert(value.toMap().value(QStringLiteral("id")).toLongLong());
    for (const auto &value : entryData) {
        const auto entry = value.toMap();
        const auto folder = entry.value(QStringLiteral("folder_id")).toLongLong();
        entriesByFolder[known.contains(folder) ? folder : 0].append(entry);
    }
    QHash<qint64, QVector<QVariantMap>> children;
    for (const auto &value : folderData) {
        const auto folder = value.toMap();
        const auto parentId = folder.value(QStringLiteral("parent_id")).toLongLong();
        children[known.contains(parentId) ? parentId : 0].append(folder);
    }
    QVector<Row> result;
    QSet<qint64> visited;
    std::function<void(qint64, const QString &, int)> add = [&](qint64 id, const QString &name, int depth) {
        const auto &notes = entriesByFolder.value(id);
        const auto &kids = id == 0 ? QVector<QVariantMap>() : children.value(id);
        result.append({id, name, depth, false, int(notes.size()), !notes.isEmpty() || !kids.isEmpty()});
        if (!open.contains(id))
            return;
        for (const auto &note : notes) {
            const auto title = note.value(QStringLiteral("title")).toString();
            const auto entryId = note.value(QStringLiteral("id")).toLongLong();
            result.append({entryId, title.isEmpty() ? tr("Entry %1").arg(entryId) : title, depth + 1, true, 0, false});
        }
        for (const auto &child : kids) {
            const auto childId = child.value(QStringLiteral("id")).toLongLong();
            if (visited.contains(childId))
                continue;
            visited.insert(childId);
            add(childId, child.value(QStringLiteral("name")).toString(), depth + 1);
        }
    };
    // Inbox pinned first, then root folders; anything left over (cycles) joins the root.
    add(0, tr("Inbox"), 0);
    for (const auto &root : children.value(0)) {
        const auto id = root.value(QStringLiteral("id")).toLongLong();
        if (!visited.contains(id)) {
            visited.insert(id);
            add(id, root.value(QStringLiteral("name")).toString(), 0);
        }
    }
    for (const auto &value : folderData) {
        const auto folder = value.toMap();
        const auto id = folder.value(QStringLiteral("id")).toLongLong();
        if (!visited.contains(id)) {
            visited.insert(id);
            add(id, folder.value(QStringLiteral("name")).toString(), 0);
        }
    }
    return result;
}

int FolderTreeViz::rowAt(qreal y) const
{
    const auto index = int(std::floor((y + scroll) / pitch));
    return index >= 0 && index < rows.size() ? index : -1;
}

VizCanvas::MarkState FolderTreeViz::emphasis(const QString &key) const
{
    const auto *state = VizState::instance();
    if (state->isSelected(key))
        return {1, 1, -1, 0};
    return {};
}

void FolderTreeViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    rows = layoutRows();
    scroll = std::clamp(scroll, 0.0, std::max(0.0, rows.size() * pitch - height()));
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    const auto inboxHue = roleColour();
    QVariantList labels;
    for (int index = 0; index < rows.size(); ++index) {
        const auto &row = rows.at(index);
        const qreal top = index * pitch - scroll;
        if (top + pitch < 0 || top > height())
            continue;
        const qreal centre = top + pitch / 2;
        const qreal indent = 4 + row.depth * 14;
        const auto key = (row.entry ? QStringLiteral("entry:") : QStringLiteral("folder:")) + QString::number(row.id);
        const auto id = float(keys.size());
        keys.append(key);
        tips.append(row.entry ? row.name : row.name + QStringLiteral("  ") + locale.toString(row.count));

        // Full-width hit target so the whole row is clickable and hoverable.
        Mark hit;
        hit.x = float(width() / 2);
        hit.y = float(centre);
        hit.width = float(width());
        hit.height = float(pitch - 2);
        hit.a = 0;
        hit.id = id;
        out.append(hit);

        const auto hue = row.entry ? QColor(Qt::white)
                         : row.id == 0 ? inboxHue
                                       : PaletteStore::instance()->colour(QStringLiteral("folder"), QString::number(row.id));
        if (!row.entry) {
            // 3 px hue edge.
            Mark edge;
            edge.x = float(indent + 1.5);
            edge.y = float(centre);
            edge.width = 3;
            edge.height = float(pitch - 8);
            edge.id = id;
            paint(edge, hue);
            out.append(edge);
            if (row.expandable) {
                Mark chevron;
                chevron.shape = Chevron;
                chevron.x = float(indent + 14);
                chevron.y = float(centre);
                chevron.width = chevron.height = 8;
                chevron.stroke = 1;
                // Points down when open, right when closed.
                chevron.rotation = open.contains(row.id) ? 0.0f : float(-M_PI / 2);
                chevron.a = 0.55f;
                out.append(chevron);
            }
        } else {
            Mark dot;
            dot.shape = Circle;
            dot.x = float(indent + 1.5);
            dot.y = float(centre);
            dot.width = dot.height = 3;
            dot.a = 0.55f;
            dot.id = id;
            out.append(dot);
        }
        labels.append(QVariantMap{{QStringLiteral("x"), indent + (row.entry ? 10 : 24)}, {QStringLiteral("y"), centre},
                                  {QStringLiteral("valign"), QStringLiteral("center")},
                                  {QStringLiteral("prose"), true}, {QStringLiteral("size"), 13},
                                  {QStringLiteral("colour"), row.entry ? QColor(255, 255, 255, 140) : QColor(Qt::white)},
                                  {QStringLiteral("text"), row.name}});
        if (!row.entry) {
            labels.append(QVariantMap{{QStringLiteral("x"), width() - 4}, {QStringLiteral("y"), centre},
                                      {QStringLiteral("align"), QStringLiteral("right")},
                                      {QStringLiteral("valign"), QStringLiteral("center")},
                                      {QStringLiteral("colour"), row.id == 0 ? inboxHue : QColor(255, 255, 255, 140)},
                                      {QStringLiteral("text"), locale.toString(row.count)}});
        }
    }
    setLabels(labels);
    setStatus(QStringLiteral("ready"));
}

void FolderTreeViz::mousePressEvent(QMouseEvent *event)
{
    VizCanvas::mousePressEvent(event);
    pressPoint = event->position();
    const auto index = rowAt(event->position().y());
    dragEntry = index >= 0 && rows.at(index).entry ? rows.at(index).id : 0;
    dragText = dragEntry ? rows.at(index).name : QString();
    dragMoved = false;
}

void FolderTreeViz::mouseMoveEvent(QMouseEvent *event)
{
    if (!dragEntry)
        return;
    if (!dragMoved && (event->position() - pressPoint).manhattanLength() < 6)
        return;
    dragMoved = true;
    dragAt = event->position();
    const auto target = rowAt(event->position().y());
    dropY = target >= 0 && !rows.at(target).entry ? target * pitch - scroll : -1;
    emit dragChanged();
}

void FolderTreeViz::mouseReleaseEvent(QMouseEvent *event)
{
    if (dragEntry && dragMoved) {
        const auto target = rowAt(event->position().y());
        if (target >= 0 && !rows.at(target).entry && event->button() == Qt::LeftButton)
            emit fileRequested(dragEntry, rows.at(target).id);
        dragEntry = 0;
        dragMoved = false;
        dropY = -1;
        emit dragChanged();
        return;
    }
    dragEntry = 0;
    const auto index = rowAt(event->position().y());
    if (event->button() == Qt::LeftButton && index >= 0) {
        const auto &row = rows.at(index);
        if (row.entry) {
            emit entryChosen(row.id);
        } else {
            if (row.expandable && !(event->modifiers() & Qt::ShiftModifier))
                toggle(row.id);
            emit folderChosen(row.id, row.name);
        }
    }
    VizCanvas::mouseReleaseEvent(event);
}

void FolderTreeViz::wheelEvent(QWheelEvent *event)
{
    scroll -= event->angleDelta().y() / 2.0;
    invalidate();
    event->accept();
}

void FolderTreeViz::keyPressEvent(QKeyEvent *event)
{
    // Left and right collapse and expand the folder under the cursor; up and down walk rows.
    const auto index = cursorMark() >= 0 ? rowAt(cursorPoint().y()) : -1;
    if (index >= 0 && !rows.at(index).entry
        && (event->key() == Qt::Key_Left || event->key() == Qt::Key_Right)) {
        const bool expand = event->key() == Qt::Key_Right;
        if (expand != open.contains(rows.at(index).id))
            toggle(rows.at(index).id);
        event->accept();
        return;
    }
    VizCanvas::keyPressEvent(event);
}
