#pragma once

#include <QByteArray>
#include <QString>
#include <optional>

namespace V4L2Controls {
enum class Control { Brightness, Contrast, Saturation };
struct Value {
    int minimum;
    int maximum;
    int step;
    int current;
    int defaultValue;
};
std::optional<Value> read(const QByteArray &device, Control control);
bool write(const QByteArray &device, Control control, int value, QString *error);
}
