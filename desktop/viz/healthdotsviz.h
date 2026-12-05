#pragma once

#include "vizcanvas.h"

// Health dots: three 7 px dots for encryption, backup and indexing. Filled white is good, a
// hollow ring needs attention, and the palette's red role is failing. Clicking a dot emits
// opened(check) so the shell can open the matching setting.
//
// checks: [{ id: "encryption", state: "good" | "attention" | "failing", detail: "BitLocker off" }]
class HealthDotsViz : public VizCanvas
{
    Q_OBJECT
    Q_PROPERTY(QVariantList checks READ checks WRITE setChecks NOTIFY checksChanged)
    Q_PROPERTY(bool vertical READ vertical WRITE setVertical NOTIFY checksChanged)

public:
    explicit HealthDotsViz(QQuickItem *parent = nullptr);
    QVariantList checks() const { return data; }
    void setChecks(const QVariantList &checks);
    bool vertical() const { return stacked; }
    void setVertical(bool value);

signals:
    void checksChanged();
    void opened(const QString &check);

protected:
    void buildMarks(QVector<Mark> &out, QStringList &keys, QStringList &tips) override;
    MarkState emphasis(const QString &) const override { return {}; }

private:
    QVariantList data;
    bool stacked = false;
};
