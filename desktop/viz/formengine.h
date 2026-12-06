#pragma once

// Forms: where every record point sits when the brain is rearranged into a chart.
//
// One engine places the same points as a grid, ribbon, wheel, spheres, shells, clusters,
// folders, tree, and as the answer charts (stream, flow, chord, clock, calendar, returns,
// lifelines, balance, waves, columns, bars, ranks, quiet). Positions are in a normalised
// space (x about -1.6..1.6, y about -1..1, z small) that AtlasView scales into the world,
// so the atlas can morph any point from one form to the next.

#include <QString>
#include <QStringList>
#include <QVector>
#include <QVector3D>
#include <QVariantList>

namespace forms {

struct Input {
    qint64 id = 0;
    qint64 time = 0;      // occurred_at, unix seconds
    qint64 added = 0;     // ingested_at, unix seconds
    qint64 folder = 0;    // 0: not in a folder
    QString folderName;
    QString source;
    QString kind;
    QString project;
    int words = 0;
    int links = 0;
};

struct Spec {
    QString form = QStringLiteral("grid");
    QString axisA;          // empty: the form's default
    QString orderA = QStringLiteral("date");
    QString axisB;
    QString orderB = QStringLiteral("count");
    bool swap = false;
    bool counts = false;
    bool threeD = false;    // clusters
    bool tree = false;      // folders: tree instead of boxes
    bool ownPeak = false;   // waves: each band scaled to its own peak
    int keep = 24;          // categorical axes keep the largest values; the rest fold into "Other"
};

struct Label {
    QString text;
    QVector3D at;
    float angle = 0;        // degrees, screen space
    int align = 0;          // 0 left, 1 centre, 2 right
    bool boxed = false;
    float weight = 1;       // 0..1, for fading minor labels
};

struct Guide {
    QVector3D at;
    int group = -1;         // band index for colour, -1 for neutral
    float alpha = 0.3f;
};

struct Result {
    QVector<QVector3D> positions;    // one per input, same order
    QVector<int> group;              // band/group index per input, for colouring by form
    QStringList groupNames;
    QVector<Guide> guides;
    QVector<Label> labels;
    QString question;
    QString answer;
    bool flat = true;                // faces the camera; false for 3D forms
};

Result layout(const QVector<Input> &points, const Spec &spec);

// The axis names the builder shows for a form, e.g. {"Wedges", "Rings"}.
QStringList axisRoles(const QString &form);
// Default axes for a form, e.g. {"month", "folder"}.
QStringList defaultAxes(const QString &form);
// Every dimension: [{key, label, group}] for the axis menus.
QVariantList dimensions();
QStringList formKeys();
QStringList answerKeys();
QString question(const QString &form);
bool isAnswer(const QString &form);

} // namespace forms
