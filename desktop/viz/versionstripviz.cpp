#include "versionstripviz.h"

#include <QDateTime>
#include <QLocale>
#include <QRegularExpression>

namespace {
QString decode(const QVariant &content)
{
    if (content.typeId() == QMetaType::QString)
        return content.toString();
    QByteArray bytes;
    for (const auto &value : content.toList())
        bytes.append(char(value.toInt()));
    return QString::fromUtf8(bytes);
}

QStringList tokens(const QString &text)
{
    // Words and the whitespace after them stay together so the diff keeps the original spacing.
    static const QRegularExpression pattern(QStringLiteral("\\S+\\s*|\\s+"));
    QStringList out;
    auto it = pattern.globalMatch(text);
    while (it.hasNext())
        out.append(it.next().captured());
    return out;
}
}

VersionStripViz::VersionStripViz(QQuickItem *parent)
    : VizCanvas(parent)
{
    connect(this, &VizCanvas::activated, this, [this](const QString &key, bool) {
        if (key.startsWith(QStringLiteral("version:")))
            setChosen(key.mid(8).toInt());
    });
}

void VersionStripViz::setVersions(const QVariantList &versions)
{
    data = versions;
    // Default to the newest version.
    int newest = -1;
    for (const auto &value : data)
        newest = std::max(newest, value.toMap().value(QStringLiteral("version")).toInt());
    chosenVersion = newest;
    emit versionsChanged();
    emit chosenChanged();
    invalidate();
}

void VersionStripViz::setChosen(int version)
{
    if (version == chosenVersion)
        return;
    chosenVersion = version;
    emit chosenChanged();
    refreshState();
}

QString VersionStripViz::textOf(int version) const
{
    for (const auto &value : data) {
        const auto item = value.toMap();
        if (item.value(QStringLiteral("version")).toInt() == version)
            return decode(item.value(QStringLiteral("content")));
    }
    return {};
}

QString VersionStripViz::diffHtml(const QString &before, const QString &after)
{
    const auto a = tokens(before), b = tokens(after);
    const auto escape = [](const QString &text) { return text.toHtmlEscaped().replace(QLatin1Char('\n'), QStringLiteral("<br>")); };
    // Word LCS. Long bodies fall back to a whole replacement rather than a slow quadratic diff.
    if (qint64(a.size()) * qint64(b.size()) > 4'000'000 || a.isEmpty()) {
        return a.isEmpty() ? escape(after)
                           : QStringLiteral("<s style=\"color:rgba(255,255,255,0.55)\">") + escape(before)
                + QStringLiteral("</s> <span style=\"background:#ffffff;color:#000000\">") + escape(after) + QStringLiteral("</span>");
    }
    const auto n = a.size(), m = b.size();
    QVector<QVector<int>> table(n + 1, QVector<int>(m + 1, 0));
    for (auto i = n - 1; i >= 0; --i)
        for (auto j = m - 1; j >= 0; --j)
            table[i][j] = a.at(i) == b.at(j) ? table[i + 1][j + 1] + 1 : std::max(table[i + 1][j], table[i][j + 1]);
    QString html;
    qsizetype i = 0, j = 0;
    const auto removed = [&](const QString &text) {
        html += QStringLiteral("<s style=\"color:rgba(255,255,255,0.55)\">") + escape(text) + QStringLiteral("</s>");
    };
    const auto added = [&](const QString &text) {
        html += QStringLiteral("<span style=\"background:#ffffff;color:#000000\">") + escape(text) + QStringLiteral("</span>");
    };
    while (i < n && j < m) {
        if (a.at(i) == b.at(j)) {
            html += escape(a.at(i));
            ++i;
            ++j;
        } else if (table[i + 1][j] >= table[i][j + 1]) {
            removed(a.at(i++));
        } else {
            added(b.at(j++));
        }
    }
    while (i < n)
        removed(a.at(i++));
    while (j < m)
        added(b.at(j++));
    return html;
}

VizCanvas::MarkState VersionStripViz::emphasis(const QString &key) const
{
    return {1, key == QStringLiteral("version:%1").arg(chosenVersion) ? 1.0f : 0.0f, -1, 0};
}

void VersionStripViz::buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips)
{
    const qreal left = 8, right = std::max<qreal>(left + 1, width() - 8), centre = height() / 2;
    out.append(rule(float(left), float(centre), float(right), float(centre)));
    if (data.isEmpty()) {
        setStatus(QStringLiteral("empty"), tr("No versions"));
        return;
    }
    qint64 first = std::numeric_limits<qint64>::max(), last = std::numeric_limits<qint64>::min();
    for (const auto &value : data) {
        const auto time = value.toMap().value(QStringLiteral("created_at")).toLongLong();
        first = std::min(first, time);
        last = std::max(last, time);
    }
    const QLocale locale(QLocale::English, QLocale::UnitedKingdom);
    // Versions are spaced evenly when their times collide, by time otherwise.
    const bool spread = last > first;
    for (int index = 0; index < data.size(); ++index) {
        const auto item = data.at(index).toMap();
        const auto version = item.value(QStringLiteral("version")).toInt();
        const auto time = item.value(QStringLiteral("created_at")).toLongLong();
        const qreal fraction = spread ? double(time - first) / double(last - first)
                                      : (data.size() == 1 ? 0.5 : double(index) / (data.size() - 1));
        Mark mark;
        mark.shape = version == 0 ? Ring : Square;
        mark.stroke = version == 0 ? 1.5f : 0;
        mark.width = mark.height = 8;
        mark.x = float(left + fraction * (right - left));
        mark.y = float(centre);
        mark.id = float(keys.size());
        out.append(mark);
        keys.append(QStringLiteral("version:%1").arg(version));
        tips.append(item.value(QStringLiteral("editor")).toString() + QStringLiteral("  ·  ")
                    + locale.toString(QDateTime::fromSecsSinceEpoch(time), QStringLiteral("d MMM yyyy HH:mm")));
    }
    setStatus(QStringLiteral("ready"));
}
