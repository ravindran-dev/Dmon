#include "window.h"
#include "integrations.h"
#include <QApplication>
#include <QSettings>
#include <QTextStream>
#include <QWidget>
#include <memory>

extern "C" int dmon_camera_run_qt(int argc, char **argv)
{
    QApplication::setOrganizationName("Dmon");
    QApplication::setApplicationName("dmon-camera");
    QApplication::setApplicationVersion(DMON_CAMERA_VERSION);
    QApplication app(argc, argv);
    if (!QSettings().value("hardwareEncoding", true).toBool() && !qEnvironmentVariableIsSet("QT_FFMPEG_ENCODING_HW_DEVICE_TYPES"))
        qputenv("QT_FFMPEG_ENCODING_HW_DEVICE_TYPES", ",");
    app.setApplicationDisplayName("Dmon Camera");
    app.setDesktopFileName("org.dmon.Camera");
    if (app.arguments().contains("--version")) {
        QTextStream(stdout) << app.applicationDisplayName() << " " << app.applicationVersion() << Qt::endl;
        return 0;
    }
    app.setStyle("Fusion");
    DmonTheme theme(app);
    const std::unique_ptr<QWidget> window(createCameraWindow(theme));
    window->show();
    return app.exec();
}
