#include "mesh.h"

#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <cmath>
#include <limits>

bool loadAtlas(const QString &path, Atlas &destination, QString &error)
{
    constexpr qint64 maxBytes = 128 * 1024 * 1024;
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) {
        error = file.errorString();
        return false;
    }
    const auto bytes = file.read(maxBytes + 1);
    QJsonParseError parseError;
    const auto document = QJsonDocument::fromJson(bytes, &parseError);
    if (bytes.size() > maxBytes || !document.isObject()) {
        error = QStringLiteral("Invalid atlas JSON or atlas exceeds 128 MiB.");
        return false;
    }

    Atlas atlas;
    const auto groups = document.object();
    for (auto group = groups.constBegin(); group != groups.constEnd(); ++group) {
        if (!group.value().isArray()) {
            error = QStringLiteral("Atlas group must contain a mesh array.");
            return false;
        }
        auto &mesh = atlas[group.key()];
        for (const auto &shape : group.value().toArray()) {
            const auto object = shape.toObject();
            const auto positions = object.value(QStringLiteral("positions")).toArray();
            const auto indices = object.value(QStringLiteral("indices")).toArray();
            const auto vertexCount = positions.size() / 3;
            if (positions.isEmpty() || indices.isEmpty() || positions.size() % 3
                || indices.size() % 3
                || mesh.vertices.size() + vertexCount > std::numeric_limits<quint32>::max()) {
                error = QStringLiteral("Malformed triangle mesh in %1.").arg(group.key());
                return false;
            }

            const auto offset = quint32(mesh.vertices.size());
            for (qsizetype i = 0; i < positions.size(); i += 3) {
                QVector3D vertex;
                for (int axis = 0; axis < 3; ++axis) {
                    const auto value = positions.at(i + axis).toDouble(
                        std::numeric_limits<double>::quiet_NaN());
                    if (!std::isfinite(value) || std::abs(value) > std::numeric_limits<float>::max()) {
                        error = QStringLiteral("Invalid vertex coordinate in %1.").arg(group.key());
                        return false;
                    }
                    vertex[axis] = float(value);
                }
                mesh.vertices.append(vertex);
            }
            for (const auto &index : indices) {
                const auto value = index.toInteger(-1);
                if (value < 0 || value >= vertexCount) {
                    error = QStringLiteral("Triangle index out of bounds in %1.").arg(group.key());
                    return false;
                }
                mesh.indices.append(offset + quint32(value));
            }
        }
    }

    if (!atlas.contains(QStringLiteral("cortex")) || atlas[QStringLiteral("cortex")].indices.isEmpty()) {
        error = QStringLiteral("Atlas has no cortical triangles.");
        return false;
    }
    destination = std::move(atlas);
    error.clear();
    return true;
}
