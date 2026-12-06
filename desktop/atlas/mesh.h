#pragma once

#include <QHash>
#include <QPair>
#include <QString>
#include <QVector>
#include <QVector3D>

struct AtlasMesh
{
    QVector<QVector3D> vertices;
    QVector<quint32> indices;
    // Polylines (nerves): each path is a run of vertices, as {first vertex, vertex count}.
    QVector<QPair<quint32, quint32>> paths;
};

using Atlas = QHash<QString, AtlasMesh>;

bool loadAtlas(const QString &path, Atlas &destination, QString &error);
