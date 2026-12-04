#pragma once

#include <QHash>
#include <QString>
#include <QVector>
#include <QVector3D>

struct AtlasMesh
{
    QVector<QVector3D> vertices;
    QVector<quint32> indices;
};

using Atlas = QHash<QString, AtlasMesh>;

bool loadAtlas(const QString &path, Atlas &destination, QString &error);
