#include "reviewlistviz.h"

#include "palettestore.h"
#include "vizstate.h"

#include <QFont>
#include <QFontMetricsF>
#include <QKeyEvent>
#include <QLocale>
#include <QWheelEvent>

namespace {
constexpr qreal rowHeight = 34;
constexpr qreal stagger = 0.38f;   // seconds between rows
constexpr qreal fade = 0.24f;
constexpr qreal quoteSize = 13;

QString rowKey(qint64 id) { return QStringLiteral("review:%1").arg(id); }
}

ReviewListViz::ReviewListViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool additive) {
        const auto id = key.section(QLatin1Char(':'), 1).toLongLong();
        if (key.startsWith(QStringLiteral("accept:")))
            send(QStringLiteral("accept"), {id});
        else if (key.startsWith(QStringLiteral("reject:")))
            send(QStringLiteral("reject"), {id});
        else if (key.startsWith(QStringLiteral("quote:")))
            toggleQuote(id);
        else if (key.startsWith(QStringLiteral("review:")) && !additive)
            toggleQuote(id);
    });
}

void ReviewListViz::setItems(const QVariantList &items)
{
    // Only stagger when the set of rows changes, not when a verdict lands on an existing row.
    QSet<qint64> before, after;
    for (const auto &value : std::as_const(data))
        before.insert(value.toMap().value(QStringLiteral("id")).toLongLong());
    for (const auto &value : items)
        after.insert(value.toMap().value(QStringLiteral("id")).toLongLong());
    data = items;
    if (before != after) {
        revealClock = motionReduced() ? 1e6f : 0;
        startAnimation();
    }
    emit itemsChanged();
    invalidate();
}

int ReviewListViz::pendingCount() const
{
    int count = 0;
    for (const auto &value : data)
        count += value.toMap().value(QStringLiteral("accepted")).isNull() ? 1 : 0;
    return count;
}

void ReviewListViz::toggleQuote(qint64 id)
{
    if (expanded.contains(id))
        expanded.remove(id);
    else
        expanded.insert(id);
    invalidate();
}

void ReviewListViz::send(const QString &action, const QVariantList &ids)
{
    if (ids.isEmpty())
        return;
    if (action != QStringLiteral("undo")) {
        history.append(ids);
        emit undoChanged();
    }
    emit decide(action, ids);
}

void ReviewListViz::decideSelected(const QString &action)
{
    QVariantList ids;
    for (const auto &id : VizState::instance()->selectedIds(QStringLiteral("review")))
        ids.append(id);
    send(action, ids);
    VizState::instance()->clearSelection();
}

void ReviewListViz::undo()
{
    if (history.isEmpty())
        return;
    const auto ids = history.takeLast();
    emit undoChanged();
    emit decide(QStringLiteral("undo"), ids);
}

bool ReviewListViz::selectable(const QString &key) const
{
    return key.startsWith(QStringLiteral("review:"));
}

VizCanvas::MarkState ReviewListViz::emphasis(const QString &key) const
{
    const auto *state = VizState::instance();
    const auto id = key.section(QLatin1Char(':'), 1);
    const bool selected = state->isSelected(QStringLiteral("review:") + id);
    // Stagger: each row fades in 380 ms after the one above it.
    const auto index = data.isEmpty() ? 0 : [&] {
        for (int i = 0; i < data.size(); ++i) {
            if (QString::number(data.at(i).toMap().value(QStringLiteral("id")).toLongLong()) == id)
                return i;
        }
        return 0;
    }();
    const float reveal = std::clamp((revealClock - float(index * stagger)) / float(fade), 0.0f, 1.0f);
    return {reveal, selected && key.startsWith(QStringLiteral("review:")) ? 1.0f : 0.0f, -1, 0};
}

bool ReviewListViz::animating() const
{
    return revealClock < float(data.size() * stagger + fade);
}

void ReviewListViz::advance(float seconds)
{
    if (!animating())
        return;
    revealClock += seconds;
    refreshState();
    // Labels follow the same stagger.
    auto labels = this->labels();
    for (auto &value : labels) {
        auto label = value.toMap();
        const auto row = label.value(QStringLiteral("row")).toInt();
        label[QStringLiteral("opacity")] = std::clamp((revealClock - float(row * stagger)) / float(fade), 0.0f, 1.0f);
        value = label;
    }
    setLabels(labels);
}

void ReviewListViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    auto *store = PaletteStore::instance();
    const auto mint = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("mint"))));
    const auto red = store->stop(store->effective(), int(store->roles().indexOf(QStringLiteral("red"))));
    QFont prose(QStringLiteral("Alte Haas Grotesk"));
    prose.setFamilies({QStringLiteral("Alte Haas Grotesk"), QStringLiteral("Ubuntu"), QStringLiteral("Segoe UI")});
    prose.setPixelSize(int(quoteSize));
    const QFontMetricsF metrics(prose);
    const qreal quoteWidth = std::max<qreal>(80, width() - 40 - 80);
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);

    QVariantList labels;
    rowTops.clear();
    qreal top = -scroll;
    for (int index = 0; index < data.size(); ++index) {
        const auto item = data.at(index).toMap();
        const auto id = item.value(QStringLiteral("id")).toLongLong();
        const auto kind = item.value(QStringLiteral("kind")).toString();
        const auto value = item.value(QStringLiteral("value")).toString();
        const auto accepted = item.value(QStringLiteral("accepted"));
        const bool open = expanded.contains(id);
        const auto quote = item.value(QStringLiteral("evidence")).toString().simplified();
        const qreal quoteHeight = open ? metrics.boundingRect(QRectF(0, 0, quoteWidth, 1e6), Qt::TextWordWrap, quote).height() + 12 : 0;
        const qreal height = rowHeight + quoteHeight;
        rowTops.append(top + scroll);
        const qreal centre = top + rowHeight / 2;
        const bool onScreen = top + height >= 0 && top <= this->height();

        if (onScreen) {
            const auto rowId = float(keys.size());
            keys.append(rowKey(id));
            tips.append(QStringLiteral("%1 · %2  %3 %4").arg(kind, item.value(QStringLiteral("model")).toString())
                            .arg(locale.toString(item.value(QStringLiteral("confidence")).toDouble() * 100, 'f', 0))
                            .arg(QStringLiteral("%")));
            Mark hit;
            hit.x = float(width() / 2);
            hit.y = float(top + height / 2);
            hit.width = float(width());
            hit.height = float(height - 1);
            hit.a = 0;
            hit.id = rowId;
            out.append(hit);

            Mark dot;
            dot.shape = Circle;
            dot.x = 8;
            dot.y = float(centre);
            dot.width = dot.height = 7;
            dot.id = rowId;
            // Proposals carry names, not ids, so the dot hashes the proposed value.
            paint(dot, store->colour(QStringLiteral("tag"), kind + QLatin1Char(':') + value));
            out.append(dot);

            // Hairline between rows.
            out.append(rule(0, float(top + height - 0.5f), float(width()), float(top + height - 0.5f)));
            out.last().a = 0.10f;

            if (accepted.isNull()) {
                for (const bool accept : {true, false}) {
                    Mark button;
                    button.shape = accept ? Tick : Cross;
                    button.width = button.height = 12;
                    button.stroke = 1.5f;
                    button.x = float(width() - (accept ? 44 : 14));
                    button.y = float(centre);
                    button.id = float(keys.size());
                    paint(button, accept ? mint : red);
                    out.append(button);
                    keys.append((accept ? QStringLiteral("accept:") : QStringLiteral("reject:")) + QString::number(id));
                    tips.append(accept ? tr("Accept") : tr("Reject"));
                }
            }

            labels.append(QVariantMap{{QStringLiteral("x"), 22}, {QStringLiteral("y"), centre}, {QStringLiteral("row"), index},
                                      {QStringLiteral("valign"), QStringLiteral("center")}, {QStringLiteral("prose"), true},
                                      {QStringLiteral("size"), 14}, {QStringLiteral("colour"), QColor(Qt::white)},
                                      {QStringLiteral("text"), value}});
            labels.append(QVariantMap{{QStringLiteral("x"), width() - (accepted.isNull() ? 64 : 4)}, {QStringLiteral("y"), centre},
                                      {QStringLiteral("row"), index}, {QStringLiteral("align"), QStringLiteral("right")},
                                      {QStringLiteral("valign"), QStringLiteral("center")}, {QStringLiteral("small"), true},
                                      {QStringLiteral("colour"), accepted.isNull() ? QColor(255, 255, 255, 140) : QColor(Qt::white)},
                                      {QStringLiteral("text"), accepted.isNull() ? kind
                                                               : accepted.toBool() ? tr("Accepted") : tr("Rejected")}});
            if (open) {
                labels.append(QVariantMap{{QStringLiteral("x"), 22}, {QStringLiteral("y"), top + rowHeight}, {QStringLiteral("row"), index},
                                          {QStringLiteral("prose"), true}, {QStringLiteral("size"), quoteSize},
                                          {QStringLiteral("width"), quoteWidth}, {QStringLiteral("wrap"), true},
                                          {QStringLiteral("colour"), QColor(255, 255, 255, 140)},
                                          {QStringLiteral("text"), quote}});
            }
        }
        top += height;
    }
    setLabels(labels);
    if (data.isEmpty())
        setStatus(QStringLiteral("empty"), tr("Nothing waiting for review"));
    else
        setStatus(QStringLiteral("ready"));
}

void ReviewListViz::keyPressEvent(QKeyEvent *event)
{
    if (event->matches(QKeySequence::Undo)) {
        undo();
        event->accept();
        return;
    }
    // A and R decide the row under the keyboard cursor.
    if ((event->key() == Qt::Key_A || event->key() == Qt::Key_R) && cursorMark() >= 0) {
        const auto index = markAt(cursorPoint().x(), cursorPoint().y());
        Q_UNUSED(index);
        const auto point = cursorPoint();
        for (int row = 0; row < rowTops.size(); ++row) {
            const auto top = rowTops.at(row) - scroll;
            if (point.y() >= top && point.y() < top + rowHeight) {
                send(event->key() == Qt::Key_A ? QStringLiteral("accept") : QStringLiteral("reject"),
                     {data.at(row).toMap().value(QStringLiteral("id"))});
                break;
            }
        }
        event->accept();
        return;
    }
    VizCanvas::keyPressEvent(event);
}

void ReviewListViz::wheelEvent(QWheelEvent *event)
{
    const qreal content = rowTops.isEmpty() ? 0 : rowTops.last() + rowHeight * 4;
    scroll = std::clamp(scroll - event->angleDelta().y() / 2.0, 0.0, std::max(0.0, content - height()));
    invalidate();
    event->accept();
}
