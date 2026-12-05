#pragma once

#include "vizcanvas.h"

// Palette wheel: the twelve hue roles of a palette as ring segments, radial mono labels outside
// the rim, the palette name at 18 px in the hub. The selected role grows 6 px and pushes its label
// out. Shows the effective palette (so a hover preview elsewhere shows here too) unless `palette`
// is set.
class PaletteWheelViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QString palette READ palette WRITE setPalette NOTIFY paletteChanged)
    Q_PROPERTY(QString selectedRole READ selectedRole WRITE setSelectedRole NOTIFY selectedRoleChanged)

public:
    explicit PaletteWheelViz(QQuickItem *parent = nullptr);
    QString palette() const { return named; }
    void setPalette(const QString &palette);
    QString selectedRole() const { return chosen; }
    void setSelectedRole(const QString &role);

signals:
    void paletteChanged();
    void selectedRoleChanged();

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &) const override { return {}; }

private:
    QString named;
    QString chosen;
};
