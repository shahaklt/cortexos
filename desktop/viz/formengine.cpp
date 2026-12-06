#include "formengine.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QHash>
#include <QLocale>
#include <QVariantMap>
#include <climits>
#include <algorithm>
#include <cmath>
#include <numeric>

namespace forms {
namespace {

constexpr float Pi = 3.14159265358979f;
constexpr float Width = 3.0f;   // x spans -1.5..1.5
constexpr float Height = 1.8f;  // y spans -0.9..0.9

QString tr(const char *text) { return QCoreApplication::translate("Forms", text); }

quint64 mix(quint64 value)
{
    value = (value ^ (value >> 30)) * Q_UINT64_C(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)) * Q_UINT64_C(0x94d049bb133111eb);
    return value ^ (value >> 31);
}

// Three stable random numbers in [0, 1) per point, so a point always lands on the same spot.
struct Jitter {
    float u, v, w;
};
Jitter jitter(qint64 id, quint64 salt = 0)
{
    const auto a = mix(quint64(id) * 2654435761u + salt);
    const auto b = mix(a);
    return {float(a & 0xffffff) / 16777216.0f, float((a >> 24) & 0xffffff) / 16777216.0f,
            float(b & 0xffffff) / 16777216.0f};
}

struct Dimension {
    const char *key;
    const char *label;
    const char *group;
    bool time;
};

const Dimension Dimensions[] = {
    {"day", "Day", "When it happened", true},
    {"week", "Week", "When it happened", true},
    {"month", "Month", "When it happened", true},
    {"year", "Year", "When it happened", true},
    {"hour", "Hour of the day", "When it happened", true},
    {"weekday", "Weekday", "When it happened", true},
    {"monthOfYear", "Month of the year", "When it happened", true},
    {"dayAdded", "Day added", "When it was added", true},
    {"weekAdded", "Week added", "When it was added", true},
    {"monthAdded", "Month added", "When it was added", true},
    {"yearAdded", "Year added", "When it was added", true},
    {"folder", "Folder", "Where it lives", false},
    {"project", "Project", "Where it lives", false},
    {"source", "Source", "Where it came from", false},
    {"kind", "What it is", "Where it came from", false},
    {"length", "Length", "Its shape", false},
    {"connections", "Connections", "Its shape", false},
};

bool isTime(const QString &key)
{
    for (const auto &d : Dimensions)
        if (key == QLatin1String(d.key))
            return d.time;
    return false;
}

// A point's value on one axis: a label plus a sort key (bucket start for time axes).
struct Value {
    QString label;
    qint64 sort = 0;
};

QString monthName(int month) { return QLocale().monthName(month, QLocale::ShortFormat); }

Value valueOf(const Input &p, const QString &key)
{
    const bool added = key.endsWith(QLatin1String("Added"));
    const auto stamp = added ? p.added : p.time;
    if (isTime(key)) {
        const auto at = QDateTime::fromSecsSinceEpoch(stamp);
        const auto date = at.date();
        if (key == QLatin1String("day") || key == QLatin1String("dayAdded"))
            return {QLocale().toString(date, QStringLiteral("d MMM yyyy")), date.toJulianDay()};
        if (key == QLatin1String("week") || key == QLatin1String("weekAdded")) {
            const auto monday = date.addDays(1 - date.dayOfWeek());
            return {QLocale().toString(monday, QStringLiteral("d MMM yyyy")), monday.toJulianDay()};
        }
        if (key == QLatin1String("month") || key == QLatin1String("monthAdded"))
            return {monthName(date.month()) + QLatin1Char(' ') + QString::number(date.year()),
                    qint64(date.year()) * 12 + date.month()};
        if (key == QLatin1String("year") || key == QLatin1String("yearAdded"))
            return {QString::number(date.year()), date.year()};
        if (key == QLatin1String("hour"))
            return {QStringLiteral("%1:00").arg(at.time().hour(), 2, 10, QLatin1Char('0')), at.time().hour()};
        if (key == QLatin1String("weekday"))
            return {QLocale().dayName(date.dayOfWeek(), QLocale::ShortFormat), date.dayOfWeek()};
        if (key == QLatin1String("monthOfYear"))
            return {monthName(date.month()), date.month()};
    }
    if (key == QLatin1String("folder"))
        return {p.folder ? (p.folderName.isEmpty() ? tr("Folder %1").arg(p.folder) : p.folderName) : tr("Unsorted"), 0};
    if (key == QLatin1String("project"))
        return {p.project.isEmpty() ? tr("No project") : p.project, 0};
    if (key == QLatin1String("source"))
        return {p.source.isEmpty() ? tr("Unknown") : p.source, 0};
    if (key == QLatin1String("kind"))
        return {p.kind.isEmpty() ? tr("Unknown") : p.kind, 0};
    if (key == QLatin1String("length")) {
        static const int edges[] = {50, 200, 1000, 5000};
        static const char *names[] = {"Under 50 words", "50-200 words", "200-1,000 words", "1,000-5,000 words",
                                      "Over 5,000 words"};
        int band = 0;
        while (band < 4 && p.words >= edges[band])
            ++band;
        return {tr(names[band]), band};
    }
    if (key == QLatin1String("connections")) {
        static const int edges[] = {1, 3, 10};
        static const char *names[] = {"No links", "1-2 links", "3-9 links", "10+ links"};
        int band = 0;
        while (band < 3 && p.links >= edges[band])
            ++band;
        return {tr(names[band]), band};
    }
    return {tr("All"), 0};
}

// The values of one axis, ordered, with the group of every point.
struct Axis {
    QString key;
    QStringList names;
    QVector<qint64> sort;
    QVector<int> counts;
    QVector<int> of;   // group per point
    int size() const { return int(names.size()); }
};

Axis buildAxis(const QVector<Input> &points, const QString &key, const QString &order, int keep, bool fillGaps)
{
    Axis axis;
    axis.key = key;
    struct Group {
        QString name;
        qint64 sort;
        qint64 first;
        int count = 0;
    };
    QVector<Group> groups;
    QHash<QString, int> index;
    QVector<int> raw(points.size());
    const bool time = isTime(key);
    for (qsizetype i = 0; i < points.size(); ++i) {
        const auto value = valueOf(points[i], key);
        auto found = index.constFind(value.label);
        int g;
        if (found == index.constEnd()) {
            g = int(groups.size());
            index.insert(value.label, g);
            groups.append({value.label, value.sort, points[i].time, 0});
        } else {
            g = found.value();
        }
        groups[g].count++;
        groups[g].first = std::min(groups[g].first, points[i].time);
        raw[i] = g;
    }
    // Time axes: a continuous run of buckets, empty ones included, so gaps show as gaps.
    if (time && fillGaps && !groups.isEmpty() && (key == QLatin1String("month") || key == QLatin1String("year")
                                                   || key == QLatin1String("monthAdded") || key == QLatin1String("yearAdded"))) {
        qint64 lo = groups[0].sort, hi = lo;
        for (const auto &g : groups) {
            lo = std::min(lo, g.sort);
            hi = std::max(hi, g.sort);
        }
        if (hi - lo < 600) {
            const bool month = key.startsWith(QLatin1String("month"));
            for (qint64 s = lo; s <= hi; ++s) {
                const QString name = month ? monthName(int((s - 1) % 12) + 1) + QLatin1Char(' ') + QString::number((s - 1) / 12)
                                           : QString::number(s);
                if (!index.contains(name)) {
                    index.insert(name, int(groups.size()));
                    groups.append({name, s, 0, 0});
                }
            }
        }
    }
    QVector<int> orderIndex(groups.size());
    std::iota(orderIndex.begin(), orderIndex.end(), 0);
    const auto byName = [&](int a, int b) { return groups[a].name.localeAwareCompare(groups[b].name) < 0; };
    if (time || order == QLatin1String("date")) {
        std::stable_sort(orderIndex.begin(), orderIndex.end(), [&](int a, int b) {
            return time ? groups[a].sort < groups[b].sort : groups[a].first < groups[b].first;
        });
    } else if (order == QLatin1String("name")) {
        std::stable_sort(orderIndex.begin(), orderIndex.end(), byName);
    } else {
        std::stable_sort(orderIndex.begin(), orderIndex.end(), [&](int a, int b) { return groups[a].count > groups[b].count; });
    }
    // Merge and fold: categorical axes keep the largest values and fold the rest into "Other".
    QVector<int> remap(groups.size(), -1);
    int other = -1;
    if (!time && keep > 0 && groups.size() > keep) {
        QVector<int> bySize(groups.size());
        std::iota(bySize.begin(), bySize.end(), 0);
        std::stable_sort(bySize.begin(), bySize.end(), [&](int a, int b) { return groups[a].count > groups[b].count; });
        QVector<bool> kept(groups.size(), false);
        for (int i = 0; i < keep - 1; ++i)
            kept[bySize[i]] = true;
        for (int g : orderIndex) {
            if (kept[g]) {
                remap[g] = axis.size();
                axis.names.append(groups[g].name);
                axis.sort.append(groups[g].sort);
                axis.counts.append(0);
            }
        }
        other = axis.size();
        axis.names.append(tr("Other"));
        axis.sort.append(0);
        axis.counts.append(0);
    } else {
        for (int g : orderIndex) {
            remap[g] = axis.size();
            axis.names.append(groups[g].name);
            axis.sort.append(groups[g].sort);
            axis.counts.append(0);
        }
    }
    axis.of.resize(points.size());
    for (qsizetype i = 0; i < points.size(); ++i) {
        const int g = remap[raw[i]] >= 0 ? remap[raw[i]] : other;
        axis.of[i] = g;
        axis.counts[g]++;
    }
    return axis;
}

QString withCount(const QString &name, int count, bool counts)
{
    return counts ? name + QStringLiteral(" · ") + QLocale().toString(count) : name;
}

QString when(qint64 seconds)
{
    return QLocale().toString(QDateTime::fromSecsSinceEpoch(seconds).date(), QStringLiteral("d MMMM yyyy"));
}

float smooth(float t) { return t * t * (3 - 2 * t); }

// Value of a per-bucket series at a continuous bucket position, smoothly interpolated.
float sampleSeries(const QVector<float> &series, float position)
{
    if (series.isEmpty())
        return 0;
    const float p = std::clamp(position - 0.5f, 0.0f, float(series.size() - 1));
    const int i = int(std::floor(p));
    const int j = std::min(i + 1, int(series.size()) - 1);
    return series[i] + (series[j] - series[i]) * smooth(p - float(i));
}

void addLine(Result &r, QVector3D from, QVector3D to, int group, float alpha, int steps = 40)
{
    for (int i = 0; i <= steps; ++i)
        r.guides.append({from + (to - from) * (float(i) / steps), group, alpha});
}

void addCurve(Result &r, QVector3D a, QVector3D control, QVector3D b, int group, float alpha, int steps = 48)
{
    for (int i = 0; i <= steps; ++i) {
        const float t = float(i) / steps, s = 1 - t;
        r.guides.append({a * (s * s) + control * (2 * s * t) + b * (t * t), group, alpha});
    }
}

struct Rect {
    float x, y, w, h;
};

// Squarified treemap (Bruls et al.) of values into a rectangle.
QVector<Rect> treemap(const QVector<double> &values, Rect area)
{
    QVector<Rect> out(values.size(), Rect{area.x, area.y, 0, 0});
    QVector<int> order(values.size());
    std::iota(order.begin(), order.end(), 0);
    std::stable_sort(order.begin(), order.end(), [&](int a, int b) { return values[a] > values[b]; });
    double total = 0;
    for (double v : values)
        total += v;
    if (total <= 0)
        return out;
    const double scale = double(area.w) * area.h / total;
    Rect free = area;
    qsizetype start = 0;
    while (start < order.size()) {
        const double side = std::min(free.w, free.h);
        double rowSum = 0, best = 1e300;
        qsizetype end = start;
        while (end < order.size()) {
            const double v = values[order[end]] * scale;
            const double sum = rowSum + v;
            double maxV = 0, minV = 1e300;
            for (qsizetype k = start; k <= end; ++k) {
                const double w = values[order[k]] * scale;
                maxV = std::max(maxV, w);
                minV = std::min(minV, w);
            }
            const double worst = std::max(side * side * maxV / (sum * sum), sum * sum / (side * side * std::max(minV, 1e-12)));
            if (worst > best)
                break;
            best = worst;
            rowSum = sum;
            ++end;
        }
        const bool horizontal = free.w >= free.h;
        const double thickness = rowSum / side;
        double cursor = 0;
        for (qsizetype k = start; k < end; ++k) {
            const double length = values[order[k]] * scale / std::max(thickness, 1e-12);
            out[order[k]] = horizontal ? Rect{free.x, free.y + float(cursor), float(thickness), float(length)}
                                       : Rect{free.x + float(cursor), free.y, float(length), float(thickness)};
            cursor += length;
        }
        if (horizontal) {
            free.x += float(thickness);
            free.w -= float(thickness);
        } else {
            free.y += float(thickness);
            free.h -= float(thickness);
        }
        start = end;
    }
    return out;
}

QVector3D inRect(const Rect &rect, const Jitter &j, float pad = 0.08f)
{
    const float px = rect.w * pad * 0.5f, py = rect.h * pad * 0.5f;
    return {rect.x + px + j.u * (rect.w - 2 * px), rect.y + py + j.v * (rect.h - 2 * py), (j.w - 0.5f) * 0.04f};
}

// ----- Forms ---------------------------------------------------------------------------------

void grid(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    const int n = std::max(1, a.size());
    const float column = Width / n;
    const float gap = column * (n > 40 ? 0.12f : 0.2f);
    // Inside each column the second axis stacks, sized by its share of the column.
    QVector<QVector<int>> cell(n, QVector<int>(b.size(), 0));
    for (qsizetype i = 0; i < in.size(); ++i)
        cell[a.of[i]][b.of[i]]++;
    QVector<QVector<float>> base(n, QVector<float>(b.size() + 1, 0));
    for (int c = 0; c < n; ++c) {
        const float total = float(std::max(1, a.counts[c]));
        for (int k = 0; k < b.size(); ++k)
            base[c][k + 1] = base[c][k] + Height * cell[c][k] / total;
    }
    for (qsizetype i = 0; i < in.size(); ++i) {
        const int c = a.of[i], k = b.of[i];
        const auto j = jitter(in[i].id);
        const Rect rect{-Width / 2 + c * column + gap / 2, -Height / 2 + base[c][k], column - gap, base[c][k + 1] - base[c][k]};
        r.positions[i] = inRect(rect, j, 0.0f);
        r.group[i] = k;
    }
    const int step = std::max(1, n / 40);
    for (int c = 0; c < n; c += step)
        r.labels.append({withCount(a.names[c], a.counts[c], spec.counts),
                         {-Width / 2 + (c + 0.5f) * column, -Height / 2 - 0.05f, 0}, -45, 2, false, 1});
}

void ribbon(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    // Columns sized by their share of the record, rows equal: a matrix of every pair.
    const int rows = std::max(1, b.size());
    QVector<float> left(a.size() + 1, 0);
    const float total = float(std::max<qsizetype>(1, in.size()));
    const float gap = a.size() > 60 ? 0.004f : 0.012f;
    const float usable = Width - gap * a.size();
    for (int c = 0; c < a.size(); ++c)
        left[c + 1] = left[c] + std::max(0.004f, usable * a.counts[c] / total) + gap;
    const float scaleX = Width / std::max(left.back(), 0.001f);
    const float row = Height / rows;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const int c = a.of[i], k = b.of[i];
        const Rect rect{-Width / 2 + left[c] * scaleX, Height / 2 - (k + 1) * row + row * 0.08f,
                        (left[c + 1] - left[c] - gap) * scaleX, row * 0.84f};
        r.positions[i] = inRect(rect, jitter(in[i].id), 0.0f);
        r.group[i] = k;
    }
    for (int k = 0; k < rows; ++k)
        r.labels.append({withCount(b.names[k], b.counts[k], spec.counts), {-Width / 2 - 0.04f, Height / 2 - (k + 0.5f) * row, 0}, 0, 2, false, 1});
    const int step = std::max(1, a.size() / 30);
    for (int c = 0; c < a.size(); c += step)
        r.labels.append({a.names[c], {-Width / 2 + (left[c] + left[c + 1]) * 0.5f * scaleX, -Height / 2 - 0.05f, 0}, -45, 2, false, 1});
}

void wheel(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    // Wedges by the first axis (angle by share, with a floor so small ones stay visible),
    // rings by the second.
    const int n = std::max(1, a.size());
    QVector<float> start(n + 1, 0);
    const float floor = 0.15f / n;
    float sum = 0;
    for (int c = 0; c < n; ++c)
        sum += float(a.counts[c]) / std::max<qsizetype>(1, in.size()) + floor;
    for (int c = 0; c < n; ++c)
        start[c + 1] = start[c] + (float(a.counts[c]) / std::max<qsizetype>(1, in.size()) + floor) / sum * 2 * Pi;
    const int rings = std::max(1, b.size());
    const float inner = 0.22f, outer = 0.92f, band = (outer - inner) / rings;
    const float gapAngle = n > 60 ? 0.0f : 0.012f;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int c = a.of[i], k = b.of[i];
        const float angle = start[c] + gapAngle / 2 + j.u * std::max(0.0f, start[c + 1] - start[c] - gapAngle);
        const float radius = inner + k * band + band * (0.1f + 0.8f * std::sqrt(j.v));
        r.positions[i] = {radius * std::sin(angle), radius * std::cos(angle), (j.w - 0.5f) * 0.03f};
        r.group[i] = k;
    }
    // Spokes and ring outlines as faint guides.
    for (int c = 0; c < n; ++c)
        addLine(r, {inner * std::sin(start[c]), inner * std::cos(start[c]), 0},
                {outer * std::sin(start[c]), outer * std::cos(start[c]), 0}, -1, 0.10f, 16);
    for (int k = 0; k <= rings; ++k) {
        const float radius = inner + k * band;
        for (int s = 0; s < 240; ++s) {
            const float t = s / 240.0f * 2 * Pi;
            r.guides.append({{radius * std::sin(t), radius * std::cos(t), 0}, -1, 0.08f});
        }
    }
    const int step = std::max(1, n / 48);
    for (int c = 0; c < n; c += step) {
        const float mid = (start[c] + start[c + 1]) / 2;
        float degrees = 90 - mid * 180 / Pi;
        const bool flip = std::cos(mid - Pi / 2) < 0 ? false : false;
        Q_UNUSED(flip)
        const bool leftSide = std::sin(mid) < 0;
        if (leftSide)
            degrees += 180;
        r.labels.append({withCount(a.names[c], a.counts[c], spec.counts),
                         {0.97f * std::sin(mid), 0.97f * std::cos(mid), 0}, -degrees, leftSide ? 2 : 0, false, 1});
    }
}

void spheres(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    // One ball per value of the first axis, in rows by the second axis.
    r.flat = false;
    const bool rows = b.size() > 1;
    const int columns = rows ? std::max(1, a.size()) : std::max(1, int(std::ceil(std::sqrt(a.size() * 1.8))));
    const int rowCount = rows ? b.size() : (a.size() + columns - 1) / columns;
    QHash<qint64, int> cellCount;
    int maxCell = 1;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const qint64 key = qint64(a.of[i]) * 100000 + (rows ? b.of[i] : 0);
        maxCell = std::max(maxCell, ++cellCount[key]);
    }
    const float pitchX = Width / columns, pitchY = Height / std::max(1, rowCount);
    const float largest = std::min(pitchX, pitchY) * 0.46f;
    const auto centreOf = [&](int c, int k) {
        const int col = rows ? c : c % columns;
        const int row = rows ? k : c / columns;
        return QVector3D(-Width / 2 + (col + 0.5f) * pitchX, Height / 2 - (row + 0.5f) * pitchY, 0);
    };
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int c = a.of[i], k = rows ? b.of[i] : 0;
        const float size = largest * std::cbrt(float(cellCount.value(qint64(c) * 100000 + k)) / maxCell);
        // Denser towards the surface, like the reference's glowing shells.
        const float radius = size * std::pow(j.u, 0.25f);
        const float z = 2 * j.v - 1, t = 2 * Pi * j.w, ring = std::sqrt(1 - z * z);
        r.positions[i] = centreOf(c, k) + QVector3D(radius * ring * std::cos(t), radius * z, radius * ring * std::sin(t));
        r.group[i] = rows ? k : c;
    }
    for (int c = 0; c < a.size(); ++c) {
        if (rows && rowCount > 0) {
            r.labels.append({withCount(a.names[c], a.counts[c], spec.counts), centreOf(c, rowCount - 1) - QVector3D(0, pitchY * 0.55f, 0), -45, 2, false, 1});
        } else {
            r.labels.append({withCount(a.names[c], a.counts[c], spec.counts), centreOf(c, 0) - QVector3D(0, largest * 1.1f, 0), 0, 1, true, 1});
        }
    }
    if (rows)
        for (int k = 0; k < rowCount; ++k)
            r.labels.append({b.names[k], centreOf(0, k) - QVector3D(pitchX * 0.6f, 0, 0), 0, 2, true, 1});
}

void shells(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    // Concentric spheres, one per value of the first axis; the second axis picks the longitude.
    r.flat = false;
    const int n = std::max(1, a.size());
    const int sectors = std::max(1, b.size());
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const float radius = 0.2f + 0.72f * (a.of[i] + 0.5f + (j.w - 0.5f) * 0.5f) / n;
        const float longitude = 2 * Pi * (b.of[i] + 0.1f + 0.8f * j.u) / sectors;
        const float z = 2 * j.v - 1, ring = std::sqrt(1 - z * z);
        r.positions[i] = {radius * ring * std::cos(longitude), radius * z, radius * ring * std::sin(longitude)};
        r.group[i] = a.of[i];
    }
    const int step = std::max(1, n / 16);
    for (int c = 0; c < n; c += step)
        r.labels.append({withCount(a.names[c], a.counts[c], spec.counts), {0.2f + 0.72f * (c + 0.5f) / n, 0.02f, 0}, 0, 0, true, 1});
}

void clusters(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    // Every pair of values is a bubble, area by count, packed from the middle out.
    r.flat = !spec.threeD;
    QHash<qint64, int> index;
    QVector<int> count;
    QVector<QString> names;
    QVector<int> colour;
    QVector<int> of(in.size());
    for (qsizetype i = 0; i < in.size(); ++i) {
        const qint64 key = qint64(a.of[i]) * 100000 + b.of[i];
        auto found = index.constFind(key);
        int g;
        if (found == index.constEnd()) {
            g = int(count.size());
            index.insert(key, g);
            count.append(0);
            names.append(b.size() > 1 ? a.names[a.of[i]] + QStringLiteral(" · ") + b.names[b.of[i]] : a.names[a.of[i]]);
            colour.append(b.size() > 1 ? b.of[i] : a.of[i]);
        } else {
            g = found.value();
        }
        count[g]++;
        of[i] = g;
    }
    QVector<int> order(count.size());
    std::iota(order.begin(), order.end(), 0);
    std::stable_sort(order.begin(), order.end(), [&](int x, int y) { return count[x] > count[y]; });
    struct Disc {
        float x, y, r;
    };
    QVector<Disc> placed(count.size(), Disc{0, 0, 0});
    QVector<int> done;
    for (int g : order) {
        const float radius = std::sqrt(float(count[g]));
        if (done.isEmpty()) {
            placed[g] = {0, 0, radius};
        } else {
            // Walk a spiral out from the centre until the bubble fits.
            for (float t = 0;; t += 0.15f) {
                const float spiral = 0.6f * t;
                const float x = spiral * std::cos(t) * 1.6f, y = spiral * std::sin(t);
                bool clear = true;
                for (int other : done) {
                    const float dx = x - placed[other].x, dy = y - placed[other].y;
                    const float need = radius + placed[other].r + 0.6f;
                    if (dx * dx + dy * dy < need * need) {
                        clear = false;
                        break;
                    }
                }
                if (clear) {
                    placed[g] = {x, y, radius};
                    break;
                }
            }
        }
        done.append(g);
    }
    float minX = 0, maxX = 0, minY = 0, maxY = 0;
    for (const auto &d : placed) {
        minX = std::min(minX, d.x - d.r);
        maxX = std::max(maxX, d.x + d.r);
        minY = std::min(minY, d.y - d.r);
        maxY = std::max(maxY, d.y + d.r);
    }
    const float scale = std::min(Width / std::max(0.01f, maxX - minX), Height / std::max(0.01f, maxY - minY));
    const float cx = (minX + maxX) / 2, cy = (minY + maxY) / 2;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const auto &d = placed[of[i]];
        const QVector3D centre((d.x - cx) * scale, (d.y - cy) * scale, 0);
        const float radius = d.r * scale;
        if (spec.threeD) {
            const float rr = radius * std::cbrt(j.u), z = 2 * j.v - 1, t = 2 * Pi * j.w, ring = std::sqrt(1 - z * z);
            r.positions[i] = centre + QVector3D(rr * ring * std::cos(t), rr * z, rr * ring * std::sin(t));
        } else {
            const float rr = radius * std::sqrt(j.u), t = 2 * Pi * j.v;
            r.positions[i] = centre + QVector3D(rr * std::cos(t), rr * std::sin(t), (j.w - 0.5f) * 0.02f);
        }
        r.group[i] = colour[of[i]];
    }
    const int labelled = std::min<int>(int(order.size()), 40);
    for (int k = 0; k < labelled; ++k) {
        const int g = order[k];
        const auto &d = placed[g];
        r.labels.append({withCount(names[g], count[g], spec.counts),
                         {(d.x - cx) * scale, (d.y - cy - d.r * 0.85f) * scale, 0}, 0, 1, true, k < 12 ? 1.0f : 0.55f});
    }
}

void folders(const QVector<Input> &in, const Axis &a, const Axis &b, const Spec &spec, Result &r)
{
    if (spec.tree) {
        // A tree: the record on the left, the first axis as branches, the second as leaves.
        const QVector3D root(-1.45f, 0, 0);
        QHash<qint64, int> leafIndex;
        QVector<int> leafCount;
        QVector<int> leafBranch;
        QVector<QString> leafName;
        QVector<int> leafOf(in.size());
        for (qsizetype i = 0; i < in.size(); ++i) {
            const qint64 key = qint64(a.of[i]) * 100000 + b.of[i];
            auto found = leafIndex.constFind(key);
            int g;
            if (found == leafIndex.constEnd()) {
                g = int(leafCount.size());
                leafIndex.insert(key, g);
                leafCount.append(0);
                leafBranch.append(a.of[i]);
                leafName.append(b.names[b.of[i]]);
            } else {
                g = found.value();
            }
            leafCount[g]++;
            leafOf[i] = g;
        }
        QVector<int> leaves(leafCount.size());
        std::iota(leaves.begin(), leaves.end(), 0);
        std::stable_sort(leaves.begin(), leaves.end(), [&](int x, int y) {
            return leafBranch[x] != leafBranch[y] ? leafBranch[x] < leafBranch[y] : leafCount[x] > leafCount[y];
        });
        QVector<float> leafY(leafCount.size());
        for (int k = 0; k < leaves.size(); ++k)
            leafY[leaves[k]] = Height / 2 - (k + 0.5f) * Height / std::max<qsizetype>(1, leaves.size());
        QVector<float> branchY(a.size(), 0);
        QVector<int> branchLeaves(a.size(), 0);
        for (int g = 0; g < leafCount.size(); ++g) {
            branchY[leafBranch[g]] += leafY[g];
            branchLeaves[leafBranch[g]]++;
        }
        for (int c = 0; c < a.size(); ++c) {
            branchY[c] /= std::max(1, branchLeaves[c]);
            const QVector3D node(-0.55f, branchY[c], 0);
            addCurve(r, root, QVector3D(-1.0f, branchY[c], 0), node, c, 0.25f);
            r.labels.append({withCount(a.names[c], a.counts[c], spec.counts), node + QVector3D(0, 0.03f, 0), 0, 1, true, 1});
        }
        const float maxLeaf = float(*std::max_element(leafCount.begin(), leafCount.end()));
        for (int g = 0; g < leafCount.size(); ++g) {
            const QVector3D node(0.45f, leafY[g], 0);
            addCurve(r, QVector3D(-0.55f, branchY[leafBranch[g]], 0), QVector3D(0, leafY[g], 0), node, leafBranch[g], 0.2f);
        }
        for (qsizetype i = 0; i < in.size(); ++i) {
            const auto j = jitter(in[i].id);
            const int g = leafOf[i];
            const float length = 0.08f + 0.9f * std::sqrt(leafCount[g] / maxLeaf);
            const float spread = std::min(0.4f * Height / std::max<qsizetype>(1, leaves.size()), 0.05f);
            r.positions[i] = {0.47f + j.u * length, leafY[g] + (j.v - 0.5f) * 2 * spread, (j.w - 0.5f) * 0.02f};
            r.group[i] = leafBranch[g];
        }
        return;
    }
    // Boxes: a treemap of the first axis, each box split by the second.
    QVector<double> sizes;
    for (int c = 0; c < a.size(); ++c)
        sizes.append(std::max(1, a.counts[c]));
    const auto outer = treemap(sizes, {-Width / 2, -Height / 2, Width, Height});
    QVector<QVector<int>> cell(a.size(), QVector<int>(b.size(), 0));
    for (qsizetype i = 0; i < in.size(); ++i)
        cell[a.of[i]][b.of[i]]++;
    QVector<QVector<Rect>> inner(a.size());
    for (int c = 0; c < a.size(); ++c) {
        QVector<double> parts;
        for (int k = 0; k < b.size(); ++k)
            parts.append(cell[c][k]);
        const auto &box = outer[c];
        const float pad = std::min(box.w, box.h) * 0.04f;
        const float title = std::min(0.06f, box.h * 0.18f);
        inner[c] = treemap(parts, {box.x + pad, box.y + pad, box.w - 2 * pad, box.h - 2 * pad - title});
        if (box.w * box.h > 0.02f)
            r.labels.append({withCount(a.names[c], a.counts[c], spec.counts), {box.x + pad, box.y + box.h - pad, 0}, 0, 0, false,
                             box.w * box.h > 0.15f ? 1.0f : 0.6f});
        // Box outlines, faint.
        const QVector3D corners[] = {{box.x, box.y, 0}, {box.x + box.w, box.y, 0}, {box.x + box.w, box.y + box.h, 0}, {box.x, box.y + box.h, 0}};
        for (int e = 0; e < 4; ++e)
            addLine(r, corners[e], corners[(e + 1) % 4], -1, 0.10f, 24);
    }
    for (qsizetype i = 0; i < in.size(); ++i) {
        r.positions[i] = inRect(inner[a.of[i]][b.of[i]], jitter(in[i].id), 0.06f);
        r.group[i] = b.size() > 1 ? b.of[i] : a.of[i];
    }
}

// ----- Answers -------------------------------------------------------------------------------

struct Series {
    int buckets = 0;
    int bands = 0;
    QVector<QVector<float>> count;  // [band][bucket]
    QVector<float> total;           // per bucket
};

Series series(const QVector<Input> &in, const Axis &time, const Axis &band)
{
    Series s;
    s.buckets = std::max(1, time.size());
    s.bands = std::max(1, band.size());
    s.count = QVector<QVector<float>>(s.bands, QVector<float>(s.buckets, 0));
    s.total = QVector<float>(s.buckets, 0);
    for (qsizetype i = 0; i < in.size(); ++i) {
        s.count[band.of[i]][time.of[i]]++;
        s.total[time.of[i]]++;
    }
    return s;
}

float bucketX(float position, int buckets) { return -Width / 2 + Width * position / buckets; }

void timeLabels(const Axis &time, Result &r, float y = -Height / 2 - 0.05f)
{
    const int step = std::max(1, time.size() / 24);
    for (int t = 0; t < time.size(); t += step)
        r.labels.append({time.names[t], {bucketX(t + 0.5f, time.size()), y, 0}, -45, 2, false, 1});
}

void bandLegend(const Axis &band, const Spec &spec, Result &r, const QVector<float> &y, float x = Width / 2 + 0.04f)
{
    // Labels at their band's height, pushed apart so none overlap, top to bottom.
    QVector<int> order;
    for (int k = 0; k < band.size() && k < y.size(); ++k)
        order.append(k);
    std::stable_sort(order.begin(), order.end(), [&](int a, int b) { return y[a] > y[b]; });
    const float gap = std::min(0.075f, Height * 1.2f / std::max<qsizetype>(1, order.size()));
    float last = 1e9f;
    for (int k : order) {
        const float at = std::min(y[k], last - gap);
        last = at;
        r.labels.append({withCount(band.names[k], band.counts[k], spec.counts), {x, at, 0}, 0, 0, false, 1});
    }
}

QString leaderOf(const Series &s, const Axis &band, int from, int to)
{
    int best = 0;
    float bestCount = -1;
    for (int k = 0; k < s.bands; ++k) {
        float sum = 0;
        for (int t = from; t < to && t < s.buckets; ++t)
            sum += s.count[k][t];
        if (sum > bestCount) {
            bestCount = sum;
            best = k;
        }
    }
    return band.names.value(best);
}

void stream(const QVector<Input> &in, const Axis &time, const Axis &band, const Spec &spec, Result &r, bool flow)
{
    const auto s = series(in, time, band);
    const float peak = std::max(1.0f, *std::max_element(s.total.begin(), s.total.end()));
    const float scale = Height * 0.9f / peak;
    const float gap = flow ? 0.012f : 0;
    // Per bucket, the bottom of every band. Stream: bands in a fixed order around the middle.
    // Flow: each bucket re-sorts bands by size, so you can watch one overtake another.
    QVector<QVector<float>> bottom(s.bands, QVector<float>(s.buckets, 0));
    for (int t = 0; t < s.buckets; ++t) {
        QVector<int> order(s.bands);
        std::iota(order.begin(), order.end(), 0);
        if (flow)
            std::stable_sort(order.begin(), order.end(), [&](int x, int y) { return s.count[x][t] > s.count[y][t]; });
        float y = -(s.total[t] * scale + gap * (s.bands - 1)) / 2;
        for (int k : order) {
            bottom[k][t] = y;
            y += s.count[k][t] * scale + (s.count[k][t] > 0 ? gap : 0);
        }
    }
    QVector<QVector<float>> thickness(s.bands, QVector<float>(s.buckets, 0));
    for (int k = 0; k < s.bands; ++k)
        for (int t = 0; t < s.buckets; ++t)
            thickness[k][t] = s.count[k][t] * scale;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i];
        const float position = time.of[i] + j.u;
        const float low = sampleSeries(bottom[k], position);
        const float high = std::max(0.002f, sampleSeries(thickness[k], position));
        r.positions[i] = {bucketX(position, s.buckets), low + j.v * high, (j.w - 0.5f) * 0.03f};
        r.group[i] = k;
    }
    // Outlines of every band.
    const int samples = std::min(600, s.buckets * 12);
    for (int k = 0; k < s.bands; ++k) {
        for (int m = 0; m <= samples; ++m) {
            const float position = float(m) / samples * s.buckets;
            const float low = sampleSeries(bottom[k], position);
            const float high = sampleSeries(thickness[k], position);
            if (high <= 0.0005f)
                continue;
            r.guides.append({{bucketX(position, s.buckets), low + high, 0}, k, 0.35f});
        }
    }
    timeLabels(time, r);
    QVector<float> labelY;
    for (int k = 0; k < s.bands; ++k)
        labelY.append(sampleSeries(bottom[k], s.buckets - 0.5f) + sampleSeries(thickness[k], s.buckets - 0.5f) / 2);
    bandLegend(band, spec, r, labelY);
    const int third = std::max(1, s.buckets / 3);
    const auto first = leaderOf(s, band, 0, third), last = leaderOf(s, band, s.buckets - third, s.buckets);
    if (flow) {
        // When did the lead change hands?
        int changes = 0, previous = -1;
        QString lastChange;
        for (int t = 0; t < s.buckets; ++t) {
            if (s.total[t] <= 0)
                continue;
            int lead = 0;
            for (int k = 1; k < s.bands; ++k)
                if (s.count[k][t] > s.count[lead][t])
                    lead = k;
            if (previous >= 0 && lead != previous) {
                ++changes;
                lastChange = time.names[t];
            }
            previous = lead;
        }
        r.answer = changes ? tr("The lead changed hands %1 times, last in %2.").arg(changes).arg(lastChange)
                           : tr("%1 led throughout.").arg(first);
    } else {
        r.answer = first == last ? tr("%1 led from start to finish.").arg(first)
                                 : tr("%1 led at first, %2 by the end.").arg(first, last);
    }
}

void waves(const QVector<Input> &in, const Axis &time, const Axis &band, const Spec &spec, Result &r)
{
    const auto s = series(in, time, band);
    const float row = Height / std::max(1, s.bands);
    float globalPeak = 1;
    QVector<float> ownPeak(s.bands, 1);
    for (int k = 0; k < s.bands; ++k)
        for (int t = 0; t < s.buckets; ++t) {
            globalPeak = std::max(globalPeak, s.count[k][t]);
            ownPeak[k] = std::max(ownPeak[k], s.count[k][t]);
        }
    const float amplitude = std::min(row * 3.5f, Height * 0.6f);
    QVector<QVector<float>> height(s.bands, QVector<float>(s.buckets, 0));
    for (int k = 0; k < s.bands; ++k)
        for (int t = 0; t < s.buckets; ++t)
            height[k][t] = amplitude * std::sqrt(s.count[k][t] / (spec.ownPeak ? ownPeak[k] : globalPeak));
    const auto base = [&](int k) { return Height / 2 - (k + 1) * row; };
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i];
        const float position = time.of[i] + j.u;
        r.positions[i] = {bucketX(position, s.buckets), base(k) + j.v * std::max(0.002f, sampleSeries(height[k], position)),
                          (j.w - 0.5f) * 0.03f};
        r.group[i] = k;
    }
    const int samples = std::min(600, s.buckets * 12);
    for (int k = 0; k < s.bands; ++k)
        for (int m = 0; m <= samples; ++m) {
            const float position = float(m) / samples * s.buckets;
            r.guides.append({{bucketX(position, s.buckets), base(k) + sampleSeries(height[k], position), 0}, k, 0.45f});
        }
    timeLabels(time, r);
    QVector<float> labelY;
    for (int k = 0; k < s.bands; ++k)
        labelY.append(base(k) + 0.01f);
    bandLegend(band, spec, r, labelY);
    // Which band rose as another fell? The biggest band's peak month.
    int busiest = 0;
    for (int k = 1; k < s.bands; ++k)
        if (band.counts[k] > band.counts[busiest])
            busiest = k;
    int peakAt = 0;
    for (int t = 1; t < s.buckets; ++t)
        if (s.count[busiest][t] > s.count[busiest][peakAt])
            peakAt = t;
    r.answer = tr("%1 peaked in %2.").arg(band.names.value(busiest), time.names.value(peakAt));
}

void chord(const QVector<Input> &in, const Axis &arcs, const Axis &through, const Spec &spec, Result &r)
{
    // Arcs by the first axis; two arcs are bridged when they share a value of the second axis
    // (the same month, by default).
    const int n = std::max(1, arcs.size());
    QVector<float> start(n + 1, 0);
    const float gap = 0.02f;
    const float usable = 2 * Pi - gap * n;
    for (int c = 0; c < n; ++c)
        start[c + 1] = start[c] + usable * arcs.counts[c] / std::max<qsizetype>(1, in.size()) + gap;
    QVector<QVector<int>> shared(arcs.size(), QVector<int>(through.size(), 0));
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int c = arcs.of[i];
        const float angle = start[c] + j.u * (start[c + 1] - start[c] - gap);
        const float radius = 0.84f + 0.1f * j.v;
        r.positions[i] = {radius * std::sin(angle), radius * std::cos(angle), (j.w - 0.5f) * 0.02f};
        r.group[i] = c;
        shared[c][through.of[i]]++;
    }
    struct Bridge {
        int a, b;
        int weight;
    };
    QVector<Bridge> bridges;
    for (int x = 0; x < arcs.size(); ++x)
        for (int y = x + 1; y < arcs.size(); ++y) {
            int weight = 0;
            for (int t = 0; t < through.size(); ++t)
                weight += std::min(shared[x][t], shared[y][t]);
            if (weight > 0)
                bridges.append({x, y, weight});
        }
    std::stable_sort(bridges.begin(), bridges.end(), [](const Bridge &x, const Bridge &y) { return x.weight > y.weight; });
    const int heaviest = bridges.isEmpty() ? 1 : bridges.first().weight;
    for (int k = 0; k < bridges.size() && k < 80; ++k) {
        const auto &bridge = bridges[k];
        const float strands = 1 + 5 * float(bridge.weight) / heaviest;
        for (int strand = 0; strand < int(strands); ++strand) {
            const float fa = start[bridge.a] + (start[bridge.a + 1] - start[bridge.a] - gap) * (0.2f + 0.6f * strand / strands);
            const float fb = start[bridge.b] + (start[bridge.b + 1] - start[bridge.b] - gap) * (0.2f + 0.6f * strand / strands);
            addCurve(r, {0.82f * std::sin(fa), 0.82f * std::cos(fa), 0}, {0, 0, 0}, {0.82f * std::sin(fb), 0.82f * std::cos(fb), 0},
                     bridge.a, 0.12f + 0.3f * bridge.weight / heaviest, 64);
        }
    }
    for (int c = 0; c < n; ++c) {
        const float mid = (start[c] + start[c + 1] - gap) / 2;
        const bool leftSide = std::sin(mid) < 0;
        float degrees = 90 - mid * 180 / Pi + (leftSide ? 180 : 0);
        if (start[c + 1] - start[c] > 0.05f)
            r.labels.append({withCount(arcs.names[c], arcs.counts[c], spec.counts), {1.0f * std::sin(mid), 1.0f * std::cos(mid), 0},
                             -degrees, leftSide ? 2 : 0, false, 1});
    }
    r.answer = bridges.isEmpty() ? tr("Nothing bridges two areas yet.")
                                 : tr("The strongest bridge is between %1 and %2, %3 entries.")
                                       .arg(arcs.names[bridges.first().a], arcs.names[bridges.first().b])
                                       .arg(bridges.first().weight);
}

void clock(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r)
{
    // Angle is the time of day; each band is a ring.
    const int rings = std::max(1, band.size());
    QVector<int> hours(24, 0);
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const auto at = QDateTime::fromSecsSinceEpoch(in[i].time).time();
        const float day = (at.hour() + at.minute() / 60.0f) / 24.0f;
        hours[at.hour()]++;
        const float angle = day * 2 * Pi;
        const float radius = 0.2f + 0.75f * (band.of[i] + 0.15f + 0.7f * j.u) / rings;
        r.positions[i] = {radius * std::sin(angle), radius * std::cos(angle), (j.v - 0.5f) * 0.02f};
        r.group[i] = band.of[i];
    }
    for (int h = 0; h < 24; ++h) {
        const float angle = h / 24.0f * 2 * Pi;
        addLine(r, {0.2f * std::sin(angle), 0.2f * std::cos(angle), 0}, {0.95f * std::sin(angle), 0.95f * std::cos(angle), 0}, -1,
                h % 6 == 0 ? 0.2f : 0.07f, 20);
        if (h % 3 == 0)
            r.labels.append({QStringLiteral("%1:00").arg(h, 2, 10, QLatin1Char('0')), {1.02f * std::sin(angle), 1.02f * std::cos(angle), 0}, 0, 1,
                             false, 1});
    }
    Q_UNUSED(spec)
    const int busiest = int(std::max_element(hours.begin(), hours.end()) - hours.begin());
    r.answer = tr("Most of it happens around %1:00, %2 entries in that hour.").arg(busiest, 2, 10, QLatin1Char('0')).arg(hours[busiest]);
}

void calendar(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r)
{
    // Weeks across, weekdays down, like a year planner.
    if (in.isEmpty())
        return;
    qint64 firstDay = LLONG_MAX, lastDay = 0;
    QVector<qint64> days(in.size());
    for (qsizetype i = 0; i < in.size(); ++i) {
        days[i] = QDateTime::fromSecsSinceEpoch(in[i].time).date().toJulianDay();
        firstDay = std::min(firstDay, days[i]);
        lastDay = std::max(lastDay, days[i]);
    }
    const auto firstMonday = firstDay - (QDate::fromJulianDay(firstDay).dayOfWeek() - 1);
    const int weeks = int((lastDay - firstMonday) / 7) + 1;
    const float cellW = Width / weeks, cellH = Height * 0.7f / 7;
    QHash<qint64, int> perDay;
    QVector<int> perWeekday(8, 0);
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int week = int((days[i] - firstMonday) / 7);
        const int weekday = QDate::fromJulianDay(days[i]).dayOfWeek();
        perDay[days[i]]++;
        perWeekday[weekday]++;
        r.positions[i] = {-Width / 2 + (week + 0.1f + 0.8f * j.u) * cellW, Height * 0.35f - (weekday - 1 + 0.1f + 0.8f * j.v) * cellH,
                          (j.w - 0.5f) * 0.02f};
        r.group[i] = band.of[i];
    }
    for (int d = 1; d <= 7; ++d)
        r.labels.append({QLocale().dayName(d, QLocale::ShortFormat), {-Width / 2 - 0.04f, Height * 0.35f - (d - 0.5f) * cellH, 0}, 0, 2, false, 1});
    int lastMonth = -1;
    for (int w = 0; w < weeks; ++w) {
        const auto date = QDate::fromJulianDay(firstMonday + w * 7);
        if (date.month() != lastMonth && (weeks < 80 || date.month() % 3 == 1)) {
            lastMonth = date.month();
            r.labels.append({monthName(date.month()) + QLatin1Char(' ') + QString::number(date.year() % 100).rightJustified(2, QLatin1Char('0')),
                             {-Width / 2 + w * cellW, Height * 0.35f + 0.06f, 0}, 0, 0, false, 1});
        }
    }
    Q_UNUSED(spec)
    qint64 busiestDay = 0;
    int most = 0;
    for (auto it = perDay.constBegin(); it != perDay.constEnd(); ++it)
        if (it.value() > most) {
            most = it.value();
            busiestDay = it.key();
        }
    const int weekday = int(std::max_element(perWeekday.begin() + 1, perWeekday.end()) - perWeekday.begin());
    r.answer = tr("%1 is your day; the busiest was %2, with %3 entries.")
                   .arg(QLocale().dayName(weekday), QLocale().toString(QDate::fromJulianDay(busiestDay), QStringLiteral("d MMMM yyyy")))
                   .arg(most);
}

void returns(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r)
{
    // Each point sits at its date, raised by how long its area had been quiet before it.
    if (in.isEmpty())
        return;
    qint64 lo = in[0].time, hi = in[0].time;
    QVector<QVector<int>> members(band.size());
    for (qsizetype i = 0; i < in.size(); ++i) {
        lo = std::min(lo, in[i].time);
        hi = std::max(hi, in[i].time);
        members[band.of[i]].append(int(i));
    }
    const double span = std::max<qint64>(1, hi - lo);
    QVector<double> comebacks;
    const double maxGap = std::log10(1 + 3650.0);
    for (int k = 0; k < band.size(); ++k) {
        auto &list = members[k];
        std::stable_sort(list.begin(), list.end(), [&](int x, int y) { return in[x].time < in[y].time; });
        qint64 previous = -1;
        for (int i : list) {
            const auto j = jitter(in[i].id);
            const double gapDays = previous < 0 ? 0 : double(in[i].time - previous) / 86400.0;
            if (gapDays >= 14)
                comebacks.append(gapDays);
            const float x = -Width / 2 + float(double(in[i].time - lo) / span) * Width;
            const float y = previous < 0 ? -Height / 2 - 0.02f + j.v * 0.02f
                                         : -Height / 2 + float(std::log10(1 + gapDays) / maxGap) * Height + (j.v - 0.5f) * 0.01f;
            r.positions[i] = {x, y, (j.w - 0.5f) * 0.02f};
            r.group[i] = k;
            previous = in[i].time;
        }
    }
    static const std::pair<double, const char *> marks[] = {{1, "1 day"}, {7, "1 week"}, {30, "1 month"}, {365, "1 year"}};
    for (const auto &[days, text] : marks) {
        const float y = -Height / 2 + float(std::log10(1 + days) / maxGap) * Height;
        addLine(r, {-Width / 2, y, 0}, {Width / 2, y, 0}, -1, 0.08f, 80);
        r.labels.append({tr(text), {-Width / 2 - 0.04f, y, 0}, 0, 2, false, 1});
    }
    Q_UNUSED(spec)
    if (comebacks.isEmpty()) {
        r.answer = tr("Nothing has come back after a break yet.");
        return;
    }
    std::nth_element(comebacks.begin(), comebacks.begin() + comebacks.size() / 2, comebacks.end());
    const double median = comebacks[comebacks.size() / 2];
    const QString after = median >= 60 ? tr("%1 months").arg(qRound(median / 30)) : tr("%1 days").arg(qRound(median));
    r.answer = tr("Ideas came back %1 times, after %2 as a rule.").arg(comebacks.size()).arg(after);
}

void lifelines(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r, bool quiet)
{
    if (in.isEmpty())
        return;
    qint64 lo = in[0].time, hi = in[0].time;
    for (const auto &p : in) {
        lo = std::min(lo, p.time);
        hi = std::max(hi, p.time);
    }
    const double span = std::max<qint64>(1, hi - lo);
    const int rows = std::max(1, band.size());
    const float row = Height / rows;
    QVector<qint64> first(rows, LLONG_MAX), last(rows, 0);
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i];
        first[k] = std::min(first[k], in[i].time);
        last[k] = std::max(last[k], in[i].time);
        r.positions[i] = {-Width / 2 + float(double(in[i].time - lo) / span) * Width, Height / 2 - (k + 0.5f) * row + (j.v - 0.5f) * row * 0.5f,
                          (j.w - 0.5f) * 0.02f};
        r.group[i] = k;
    }
    for (int k = 0; k < rows; ++k) {
        if (first[k] == LLONG_MAX)
            continue;
        const float y = Height / 2 - (k + 0.5f) * row;
        addLine(r, {-Width / 2 + float(double(first[k] - lo) / span) * Width, y, 0}, {-Width / 2 + float(double(last[k] - lo) / span) * Width, y, 0}, k,
                0.35f, 120);
        r.labels.append({withCount(band.names[k], band.counts[k], spec.counts), {-Width / 2 - 0.04f, y, 0}, 0, 2, false, 1});
    }
    // Year ticks along the bottom.
    const auto startYear = QDateTime::fromSecsSinceEpoch(lo).date().year();
    const auto endYear = QDateTime::fromSecsSinceEpoch(hi).date().year();
    for (int year = startYear + 1; year <= endYear; ++year) {
        const auto at = QDateTime(QDate(year, 1, 1), QTime(0, 0)).toSecsSinceEpoch();
        const float x = -Width / 2 + float(double(at - lo) / span) * Width;
        addLine(r, {x, -Height / 2, 0}, {x, Height / 2, 0}, -1, 0.06f, 60);
        r.labels.append({QString::number(year), {x, -Height / 2 - 0.05f, 0}, 0, 1, false, 1});
    }
    if (quiet) {
        // The longest stretches with nothing at all, shaded.
        QVector<qint64> times;
        for (const auto &p : in)
            times.append(p.time);
        std::sort(times.begin(), times.end());
        struct Gap {
            qint64 from, to;
        };
        QVector<Gap> gaps;
        for (qsizetype i = 1; i < times.size(); ++i)
            if (times[i] - times[i - 1] > 7 * 86400)
                gaps.append({times[i - 1], times[i]});
        std::stable_sort(gaps.begin(), gaps.end(), [](const Gap &x, const Gap &y) { return x.to - x.from > y.to - y.from; });
        for (int g = 0; g < gaps.size() && g < 8; ++g) {
            const float x0 = -Width / 2 + float(double(gaps[g].from - lo) / span) * Width;
            const float x1 = -Width / 2 + float(double(gaps[g].to - lo) / span) * Width;
            const int columns = std::max(2, int((x1 - x0) / 0.01f));
            for (int c = 0; c <= columns; ++c)
                addLine(r, {x0 + (x1 - x0) * c / columns, -Height / 2, 0}, {x0 + (x1 - x0) * c / columns, Height / 2, 0}, -1, 0.05f, 40);
        }
        if (gaps.isEmpty()) {
            r.answer = tr("No quiet week: something every week.");
        } else {
            const auto days = (gaps.first().to - gaps.first().from) / 86400;
            r.answer = tr("The longest quiet stretch was %1 days, from %2 to %3.").arg(days).arg(when(gaps.first().from), when(gaps.first().to));
        }
        return;
    }
    int longest = 0;
    for (int k = 1; k < rows; ++k)
        if (last[k] - first[k] > last[longest] - first[longest])
            longest = k;
    r.answer = tr("%1 has lived longest: %2 to %3.").arg(band.names.value(longest), when(first[longest]), when(last[longest]));
}

void balance(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r)
{
    // The record split in half by time: what each area had before and after.
    if (in.isEmpty())
        return;
    QVector<qint64> times;
    for (const auto &p : in)
        times.append(p.time);
    std::nth_element(times.begin(), times.begin() + times.size() / 2, times.end());
    const qint64 middle = times[times.size() / 2];
    const int rows = std::max(1, band.size());
    QVector<int> before(rows, 0), after(rows, 0);
    for (qsizetype i = 0; i < in.size(); ++i)
        (in[i].time < middle ? before : after)[band.of[i]]++;
    const int most = std::max(*std::max_element(before.begin(), before.end()), *std::max_element(after.begin(), after.end()));
    const float row = Height / rows;
    const float half = Width / 2 - 0.1f;
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i];
        const bool early = in[i].time < middle;
        const float length = half * (early ? before[k] : after[k]) / std::max(1, most);
        const float x = early ? -0.02f - j.u * length : 0.02f + j.u * length;
        r.positions[i] = {x, Height / 2 - (k + 0.15f + 0.7f * j.v) * row, (j.w - 0.5f) * 0.02f};
        r.group[i] = k;
    }
    addLine(r, {0, -Height / 2, 0}, {0, Height / 2, 0}, -1, 0.2f, 60);
    for (int k = 0; k < rows; ++k)
        r.labels.append({withCount(band.names[k], band.counts[k], spec.counts), {-half - 0.06f, Height / 2 - (k + 0.5f) * row, 0}, 0, 2, false, 1});
    r.labels.append({tr("Before %1").arg(when(middle)), {-0.04f, Height / 2 + 0.05f, 0}, 0, 2, false, 1});
    r.labels.append({tr("After"), {0.04f, Height / 2 + 0.05f, 0}, 0, 0, false, 1});
    int grew = 0, faded = 0;
    for (int k = 1; k < rows; ++k) {
        if (after[k] - before[k] > after[grew] - before[grew])
            grew = k;
        if (before[k] - after[k] > before[faded] - after[faded])
            faded = k;
    }
    r.answer = tr("%1 grew the most; %2 faded the most.").arg(band.names.value(grew), band.names.value(faded));
}

void columns(const QVector<Input> &in, const Axis &time, const Axis &band, const Spec &spec, Result &r)
{
    const auto s = series(in, time, band);
    const float peak = std::max(1.0f, *std::max_element(s.total.begin(), s.total.end()));
    const float column = Width / s.buckets;
    QVector<QVector<float>> bottom(s.bands, QVector<float>(s.buckets, 0));
    for (int t = 0; t < s.buckets; ++t) {
        float y = 0;
        for (int k = 0; k < s.bands; ++k) {
            bottom[k][t] = y;
            y += s.count[k][t] / peak * Height;
        }
    }
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int t = time.of[i], k = band.of[i];
        const float h = s.count[k][t] / peak * Height;
        r.positions[i] = {-Width / 2 + (t + 0.1f + 0.8f * j.u) * column, -Height / 2 + bottom[k][t] + j.v * h, (j.w - 0.5f) * 0.02f};
        r.group[i] = k;
    }
    // The running total as a rising line.
    float running = 0, total = float(in.size());
    for (int t = 0; t < s.buckets; ++t) {
        const float next = running + s.total[t];
        addLine(r, {-Width / 2 + t * column, -Height / 2 + running / std::max(1.0f, total) * Height, 0},
                {-Width / 2 + (t + 1) * column, -Height / 2 + next / std::max(1.0f, total) * Height, 0}, -1, 0.3f, 8);
        running = next;
    }
    timeLabels(time, r);
    Q_UNUSED(spec)
    const int busiest = int(std::max_element(s.total.begin(), s.total.end()) - s.total.begin());
    r.answer = tr("%1 in all over %2 %3, the most in one: %4 (%5).")
                   .arg(QLocale().toString(in.size()))
                   .arg(s.buckets)
                   .arg(tr("periods"))
                   .arg(QLocale().toString(int(s.total[busiest])))
                   .arg(time.names.value(busiest));
}

void bars(const QVector<Input> &in, const Axis &band, const Spec &spec, Result &r)
{
    Q_UNUSED(spec)
    const int rows = std::max(1, band.size());
    QVector<int> order(rows);
    std::iota(order.begin(), order.end(), 0);
    std::stable_sort(order.begin(), order.end(), [&](int x, int y) { return band.counts[x] > band.counts[y]; });
    QVector<int> rank(rows);
    for (int k = 0; k < rows; ++k)
        rank[order[k]] = k;
    const float row = Height / rows;
    const int most = std::max(1, band.counts.value(order.first()));
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i];
        const float length = (Width - 0.6f) * band.counts[k] / most;
        r.positions[i] = {-Width / 2 + 0.6f + j.u * length, Height / 2 - (rank[k] + 0.15f + 0.7f * j.v) * row, (j.w - 0.5f) * 0.02f};
        r.group[i] = k;
    }
    for (int k = 0; k < rows; ++k)
        r.labels.append({withCount(band.names[order[k]], band.counts[order[k]], true),
                         {-Width / 2 + 0.56f, Height / 2 - (k + 0.5f) * row, 0}, 0, 2, false, 1});
    r.answer = tr("%1 holds the most: %2 of %3.")
                   .arg(band.names.value(order.first()))
                   .arg(QLocale().toString(band.counts.value(order.first())), QLocale().toString(in.size()));
}

void ranks(const QVector<Input> &in, const Axis &time, const Axis &band, const Spec &spec, Result &r)
{
    const auto s = series(in, time, band);
    const int shown = std::min(s.bands, 12);
    QVector<QVector<int>> rank(s.bands, QVector<int>(s.buckets, shown));
    QVector<int> lead(s.bands, 0);
    int changes = 0, previous = -1;
    for (int t = 0; t < s.buckets; ++t) {
        QVector<int> order(s.bands);
        std::iota(order.begin(), order.end(), 0);
        std::stable_sort(order.begin(), order.end(), [&](int x, int y) { return s.count[x][t] > s.count[y][t]; });
        for (int k = 0; k < s.bands; ++k)
            rank[order[k]][t] = std::min(k, shown);
        if (s.total[t] > 0) {
            lead[order[0]]++;
            if (previous >= 0 && order[0] != previous)
                ++changes;
            previous = order[0];
        }
    }
    const float row = Height / (shown + 1);
    const auto rowY = [&](int k) { return Height / 2 - (k + 0.5f) * row; };
    const float column = Width / s.buckets;
    const float peak = std::max(1.0f, *std::max_element(s.total.begin(), s.total.end()));
    for (qsizetype i = 0; i < in.size(); ++i) {
        const auto j = jitter(in[i].id);
        const int k = band.of[i], t = time.of[i];
        const float blob = std::min(row, column) * 0.45f * std::sqrt(s.count[k][t] / peak) + 0.004f;
        const float rr = blob * std::sqrt(j.u), a = 2 * Pi * j.v;
        r.positions[i] = {-Width / 2 + (t + 0.5f) * column + rr * std::cos(a), rowY(rank[k][t]) + rr * std::sin(a), (j.w - 0.5f) * 0.02f};
        r.group[i] = k;
    }
    for (int k = 0; k < s.bands; ++k) {
        for (int t = 0; t + 1 < s.buckets; ++t) {
            if (rank[k][t] >= shown && rank[k][t + 1] >= shown)
                continue;
            const QVector3D from(-Width / 2 + (t + 0.5f) * column, rowY(rank[k][t]), 0);
            const QVector3D to(-Width / 2 + (t + 1.5f) * column, rowY(rank[k][t + 1]), 0);
            for (int m = 0; m <= 16; ++m) {
                const float u = m / 16.0f;
                r.guides.append({{from.x() + (to.x() - from.x()) * u, from.y() + (to.y() - from.y()) * smooth(u), 0}, k, 0.25f});
            }
        }
        if (rank[k][s.buckets - 1] < shown)
            r.labels.append({withCount(band.names[k], band.counts[k], spec.counts), {Width / 2 + 0.04f, rowY(rank[k][s.buckets - 1]), 0}, 0, 0,
                             false, 1});
    }
    for (int k = 0; k < shown; ++k)
        r.labels.append({QString::number(k + 1), {-Width / 2 - 0.05f, rowY(k), 0}, 0, 2, false, 1});
    timeLabels(time, r);
    const int leader = int(std::max_element(lead.begin(), lead.end()) - lead.begin());
    r.answer = tr("%1 led %2 of %3 periods; the lead changed %4 times.")
                   .arg(band.names.value(leader))
                   .arg(lead.value(leader))
                   .arg(s.buckets)
                   .arg(changes);
}

} // namespace

QStringList formKeys()
{
    return {QStringLiteral("grid"), QStringLiteral("ribbon"), QStringLiteral("wheel"), QStringLiteral("spheres"),
            QStringLiteral("shells"), QStringLiteral("clusters"), QStringLiteral("folders")};
}

QStringList answerKeys()
{
    return {QStringLiteral("stream"), QStringLiteral("flow"), QStringLiteral("chord"), QStringLiteral("clock"),
            QStringLiteral("calendar"), QStringLiteral("returns"), QStringLiteral("lifelines"), QStringLiteral("balance"),
            QStringLiteral("waves"), QStringLiteral("columns"), QStringLiteral("bars"), QStringLiteral("ranks"),
            QStringLiteral("quiet")};
}

bool isAnswer(const QString &form) { return answerKeys().contains(form); }

QStringList axisRoles(const QString &form)
{
    static const QHash<QString, QStringList> roles = {
        {QStringLiteral("grid"), {tr("Across"), tr("Down")}},
        {QStringLiteral("ribbon"), {tr("Across"), tr("Down")}},
        {QStringLiteral("wheel"), {tr("Wedges"), tr("Rings")}},
        {QStringLiteral("spheres"), {tr("Spheres"), tr("Rows")}},
        {QStringLiteral("shells"), {tr("Shells"), tr("Around")}},
        {QStringLiteral("clusters"), {tr("Clusters by"), tr("Then by")}},
        {QStringLiteral("folders"), {tr("Boxes"), tr("Inside")}},
        {QStringLiteral("stream"), {tr("Across"), tr("Bands")}},
        {QStringLiteral("flow"), {tr("Across"), tr("Bands")}},
        {QStringLiteral("chord"), {tr("Arcs"), tr("Through")}},
        {QStringLiteral("clock"), {QString(), tr("Rings")}},
        {QStringLiteral("calendar"), {QString(), tr("Colour")}},
        {QStringLiteral("returns"), {QString(), tr("Rows")}},
        {QStringLiteral("lifelines"), {QString(), tr("Lines")}},
        {QStringLiteral("balance"), {QString(), tr("Rows")}},
        {QStringLiteral("waves"), {tr("Across"), tr("Waves")}},
        {QStringLiteral("columns"), {tr("Across"), tr("Stacked")}},
        {QStringLiteral("bars"), {QString(), tr("Bars")}},
        {QStringLiteral("ranks"), {tr("Across"), tr("Ranked")}},
        {QStringLiteral("quiet"), {QString(), tr("Rows")}},
    };
    return roles.value(form, {tr("Across"), tr("Down")});
}

QStringList defaultAxes(const QString &form)
{
    if (form == QLatin1String("grid"))
        return {QStringLiteral("folder"), QStringLiteral("kind")};
    if (form == QLatin1String("ribbon"))
        return {QStringLiteral("month"), QStringLiteral("folder")};
    if (form == QLatin1String("wheel"))
        return {QStringLiteral("month"), QStringLiteral("kind")};
    if (form == QLatin1String("spheres"))
        return {QStringLiteral("folder"), QStringLiteral("year")};
    if (form == QLatin1String("shells"))
        return {QStringLiteral("year"), QStringLiteral("folder")};
    if (form == QLatin1String("clusters"))
        return {QStringLiteral("folder"), QStringLiteral("year")};
    if (form == QLatin1String("folders"))
        return {QStringLiteral("folder"), QStringLiteral("kind")};
    if (form == QLatin1String("chord"))
        return {QStringLiteral("folder"), QStringLiteral("month")};
    return {QStringLiteral("month"), QStringLiteral("folder")};
}

QVariantList dimensions()
{
    QVariantList out;
    for (const auto &d : Dimensions)
        out.append(QVariantMap{{QStringLiteral("key"), QString::fromLatin1(d.key)},
                               {QStringLiteral("label"), tr(d.label)},
                               {QStringLiteral("group"), tr(d.group)},
                               {QStringLiteral("time"), d.time}});
    out.append(QVariantMap{{QStringLiteral("key"), QStringLiteral("none")}, {QStringLiteral("label"), tr("Nothing")},
                           {QStringLiteral("group"), QString()}, {QStringLiteral("time"), false}});
    return out;
}

QString question(const QString &form)
{
    static const QHash<QString, const char *> questions = {
        {QStringLiteral("grid"), "What is in each part of the record?"},
        {QStringLiteral("ribbon"), "Which pairs are full and which are empty?"},
        {QStringLiteral("wheel"), "How does the record go round?"},
        {QStringLiteral("spheres"), "How big is each part, side by side?"},
        {QStringLiteral("shells"), "What sits inside what?"},
        {QStringLiteral("clusters"), "Which groups are biggest?"},
        {QStringLiteral("folders"), "How is the record filed?"},
        {QStringLiteral("stream"), "Which topics rose and fell, and when did my focus shift?"},
        {QStringLiteral("flow"), "Which topic led each period, and when did the lead change?"},
        {QStringLiteral("chord"), "Which areas are connected, and by what?"},
        {QStringLiteral("clock"), "When in the day do I work?"},
        {QStringLiteral("calendar"), "Which days did I show up?"},
        {QStringLiteral("returns"), "When do my ideas come back, and how long until they do?"},
        {QStringLiteral("lifelines"), "How long has each thing lived?"},
        {QStringLiteral("balance"), "What grew and what faded?"},
        {QStringLiteral("waves"), "When was each topic active, and which rose as another fell?"},
        {QStringLiteral("columns"), "How much did I write over time, and of what?"},
        {QStringLiteral("bars"), "What holds the most?"},
        {QStringLiteral("ranks"), "Which topic led each period, and when did the lead change?"},
        {QStringLiteral("quiet"), "When did I go quiet?"},
    };
    return tr(questions.value(form, ""));
}

Result layout(const QVector<Input> &points, const Spec &spec)
{
    Result r;
    r.positions.resize(points.size());
    r.group.fill(0, points.size());
    r.question = question(spec.form);
    if (points.isEmpty()) {
        r.answer = tr("Nothing to arrange yet.");
        return r;
    }
    const auto defaults = defaultAxes(spec.form);
    QString first = spec.axisA.isEmpty() ? defaults.value(0) : spec.axisA;
    QString second = spec.axisB.isEmpty() ? defaults.value(1) : spec.axisB;
    QString orderFirst = spec.orderA, orderSecond = spec.orderB;
    if (spec.swap) {
        std::swap(first, second);
        std::swap(orderFirst, orderSecond);
    }
    const bool answer = isAnswer(spec.form);
    // Answers that read across time need a time axis first; fall back to month.
    const bool needsTime = answer && !axisRoles(spec.form).value(0).isEmpty() && spec.form != QLatin1String("chord");
    if (needsTime && !isTime(first))
        first = QStringLiteral("month");
    const int keep = answer ? std::min(spec.keep, 16) : spec.keep;
    const auto a = buildAxis(points, first, orderFirst, keep, needsTime);
    const auto b = buildAxis(points, second, orderSecond, keep, false);
    r.groupNames = b.names;
    const auto &f = spec.form;
    if (f == QLatin1String("grid"))
        grid(points, a, b, spec, r);
    else if (f == QLatin1String("ribbon"))
        ribbon(points, a, b, spec, r);
    else if (f == QLatin1String("wheel"))
        wheel(points, a, b, spec, r);
    else if (f == QLatin1String("spheres"))
        spheres(points, a, b, spec, r);
    else if (f == QLatin1String("shells"))
        shells(points, a, b, spec, r), r.groupNames = a.names;
    else if (f == QLatin1String("clusters"))
        clusters(points, a, b, spec, r);
    else if (f == QLatin1String("folders"))
        folders(points, a, b, spec, r);
    else if (f == QLatin1String("stream"))
        stream(points, a, b, spec, r, false);
    else if (f == QLatin1String("flow"))
        stream(points, a, b, spec, r, true);
    else if (f == QLatin1String("chord"))
        chord(points, a, b, spec, r), r.groupNames = a.names;
    else if (f == QLatin1String("clock"))
        clock(points, b, spec, r);
    else if (f == QLatin1String("calendar"))
        calendar(points, b, spec, r);
    else if (f == QLatin1String("returns"))
        returns(points, b, spec, r);
    else if (f == QLatin1String("lifelines"))
        lifelines(points, b, spec, r, false);
    else if (f == QLatin1String("balance"))
        balance(points, b, spec, r);
    else if (f == QLatin1String("waves"))
        waves(points, a, b, spec, r);
    else if (f == QLatin1String("columns"))
        columns(points, a, b, spec, r);
    else if (f == QLatin1String("bars"))
        bars(points, b, spec, r);
    else if (f == QLatin1String("ranks"))
        ranks(points, a, b, spec, r);
    else if (f == QLatin1String("quiet"))
        lifelines(points, b, spec, r, true);
    else
        grid(points, a, b, spec, r);
    if (r.answer.isEmpty()) {
        // Forms answer with their biggest part.
        int biggest = 0;
        for (int k = 1; k < a.size(); ++k)
            if (a.counts[k] > a.counts[biggest])
                biggest = k;
        r.answer = a.size() == 1 ? tr("Everything falls in %1.").arg(a.names.value(0))
                                 : tr("%1 is the largest of %2: %3 entries.")
                                       .arg(a.names.value(biggest))
                                       .arg(a.size())
                                       .arg(QLocale().toString(a.counts.value(biggest)));
    }
    return r;
}

} // namespace forms
