#include "v4l2controls.h"
#include <QRegularExpression>
#include <QObject>
#include <cerrno>
#include <fcntl.h>
#include <linux/videodev2.h>
#include <sys/ioctl.h>
#include <sys/stat.h>
#include <unistd.h>

namespace V4L2Controls {
namespace {
class Device {
public:
    explicit Device(const QByteArray &name)
    {
        static const QRegularExpression path(R"(^/dev/video[0-9]+$)");
        if (!path.match(QString::fromLatin1(name)).hasMatch()) return;
        fd = ::open(name.constData(), O_RDWR | O_CLOEXEC | O_NONBLOCK | O_NOFOLLOW);
        if (fd < 0) return;
        struct stat details{};
        if (::fstat(fd, &details) < 0 || !S_ISCHR(details.st_mode)) {
            ::close(fd);
            fd = -1;
        }
    }
    ~Device() { if (fd >= 0) ::close(fd); }
    Device(const Device &) = delete;
    Device &operator=(const Device &) = delete;
    bool call(unsigned long operation, void *argument) const
    {
        if (fd < 0) return false;
        int result;
        do { result = ::ioctl(fd, operation, argument); } while (result < 0 && errno == EINTR);
        return result >= 0;
    }
private:
    int fd = -1;
};

unsigned int id(Control control)
{
    switch (control) {
    case Control::Brightness: return V4L2_CID_BRIGHTNESS;
    case Control::Contrast: return V4L2_CID_CONTRAST;
    case Control::Saturation: return V4L2_CID_SATURATION;
    }
    return 0;
}

std::optional<Value> read(const Device &device, Control control)
{
    const auto identifier = id(control);
    v4l2_queryctrl query{};
    query.id = identifier;
    if (!device.call(VIDIOC_QUERYCTRL, &query) || query.type != V4L2_CTRL_TYPE_INTEGER ||
        (query.flags & (V4L2_CTRL_FLAG_DISABLED | V4L2_CTRL_FLAG_READ_ONLY | V4L2_CTRL_FLAG_INACTIVE | V4L2_CTRL_FLAG_GRABBED)))
        return {};
    v4l2_control value{};
    value.id = identifier;
    if (!device.call(VIDIOC_G_CTRL, &value)) return {};
    return Value{query.minimum, query.maximum, qMax(1, query.step), value.value, query.default_value};
}
}

std::optional<Value> read(const QByteArray &device, Control control)
{
    return read(Device(device), control);
}

bool write(const QByteArray &name, Control control, int value, QString *error)
{
    const Device device(name);
    const auto bounds = read(device, control);
    if (!bounds || value < bounds->minimum || value > bounds->maximum) {
        *error = QObject::tr("This camera setting is unavailable.");
        return false;
    }
    v4l2_control update{};
    update.id = id(control);
    update.value = value;
    if (!device.call(VIDIOC_S_CTRL, &update)) {
        *error = QObject::tr("The camera rejected the setting.");
        return false;
    }
    return true;
}
}
