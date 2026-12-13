#include "camera.h"
#include "integrations.h"
#include "processing.h"
#include "playback.h"
#include <QAudioOutput>
#include <QMediaPlayer>
#include <QSlider>
#include "v4l2controls.h"
#include "window.h"
#include <QFile>
#include <QDir>
#include <QElapsedTimer>
#include <QImageReader>
#include <QListWidget>
#include <QLabel>
#include <QPushButton>
#include <QSettings>
#include <QJsonDocument>
#include <QPainter>
#include <QSaveFile>
#include <QSignalSpy>
#include <QStandardPaths>
#include <QTemporaryDir>
#include <QTest>
#include <ZXing/CreateBarcode.h>
#include <ZXing/WriteBarcode.h>

class CameraTests : public QObject {
    Q_OBJECT
private slots:
    void document();
    void barcode();
    void outputs();
    void themeChanges();
    void portrait();
    void windowAndGallery();
    void pulseProtocol();
    void galleryPlayback();
    void existingClipPlayback();
    void hardware();
};

void CameraTests::document()
{
    QImage source(640, 480, QImage::Format_RGB32);
    source.fill(QColor("#343434"));
    QPainter painter(&source);
    painter.setBrush(Qt::white);
    painter.setPen(Qt::NoPen);
    painter.drawPolygon(QPolygonF{{115, 78}, {510, 105}, {544, 400}, {90, 421}});
    painter.setBrush(Qt::black);
    painter.drawRect(180, 180, 195, 16);
    painter.end();
    const auto corners = Processing::findDocument(source);
    QCOMPARE(corners.size(), 4);
    QVERIFY(QLineF(corners[0], QPointF(115.0 / 640, 78.0 / 480)).length() < 0.04);
    const auto page = Processing::scan(source, corners, 2);
    QVERIFY(!page.isNull());
    QCOMPARE(page.format(), QImage::Format_Grayscale8);
    QVERIFY(Processing::scan(source, {{0, 0}, {1, 1}, {1, 0}, {0, 1}}, 0).isNull());
    QImage blank(source.size(), source.format());
    blank.fill(Qt::white);
    QVERIFY(Processing::findDocument(blank).isEmpty());
}

void CameraTests::barcode()
{
    for (const auto &format : {ZXing::BarcodeFormat::QRCode, ZXing::BarcodeFormat::Code128}) {
        const std::string text = "Dmon Camera test 413";
        const auto barcode = ZXing::CreateBarcodeFromText(text, format);
        const auto rendered = ZXing::WriteBarcodeToImage(barcode, ZXing::WriterOptions().scale(4));
        const QImage image(rendered.data(), rendered.width(), rendered.height(), rendered.rowStride(), QImage::Format_Grayscale8);
        QVERIFY(Processing::decode(image).contains(QString::fromStdString(text)));
    }
    QVERIFY(Processing::decode({}).isEmpty());
}

void CameraTests::outputs()
{
    QTemporaryDir directory;
    QVERIFY(directory.isValid());
    const auto file = Processing::storagePath(directory.path(), "yyyy/MM/dd", "png");
    QCOMPARE(QFileInfo(file).absolutePath(), directory.path());
    QVERIFY(file != Processing::storagePath(directory.path(), "yyyy/MM/dd", "png"));
    QVERIFY(Processing::storagePath("relative", "yyyy", "png").isEmpty());
    QImage image(160, 120, QImage::Format_RGB32);
    image.fill(Qt::blue);
    QString error;
    const auto photo = Processing::adjust(image, {.aspect = 1, .filter = "Monochrome"});
    QCOMPARE(photo.size(), QSize(120, 120));
    QVERIFY(Processing::saveImage(photo, file, 95, &error));
    QCOMPARE(QImageReader(file).size(), photo.size());
    const auto pdf = directory.filePath("scan.pdf");
    QVERIFY(Processing::savePdf({photo, photo}, pdf, &error));
    QFile saved(pdf);
    QVERIFY(saved.open(QIODevice::ReadOnly));
    QVERIFY(saved.read(5) == "%PDF-");
    QVERIFY(!Processing::savePdf({}, pdf, &error));
    QVERIFY(!Processing::saveImage(photo, file, 95, &error));
    QVERIFY(!Processing::savePdf({photo}, pdf, &error));
}

void CameraTests::themeChanges()
{
    QTemporaryDir temporary;
    QVERIFY(temporary.isValid());
    const auto original = qgetenv("XDG_CONFIG_HOME");
    qputenv("XDG_CONFIG_HOME", temporary.path().toUtf8());
    const auto path = temporary.filePath("dmon/theme/tokens.json");
    QVERIFY(QDir().mkpath(QFileInfo(path).path()));
    const auto themeFile = [&](const QByteArray &body) {
        QSaveFile file(path);
        return file.open(QIODevice::WriteOnly) && file.write(body) == body.size() && file.commit();
    };
    QVERIFY(themeFile(R"({"name":"Dark test","mode":"dark","colors":{"accent":"#735ada"}})"));
    DmonTheme theme(*qApp);
    QCOMPARE(theme.color("accent"), QColor("#735ada"));
    QVERIFY(!theme.light());
    QSignalSpy changed(&theme, &DmonTheme::changed);
    QVERIFY(themeFile(R"({"name":"Light test","mode":"light","colors":{"accent":"#175a40"},"appearance":{"reduced_motion":true,"corner_radius":16}})"));
    QTRY_COMPARE(theme.color("accent"), QColor("#175a40"));
    QVERIFY(theme.light());
    QVERIFY(changed.count() >= 1);
    QCOMPARE(theme.animation(120), 0);
    QCOMPARE(theme.radius(), 16);
    if (original.isEmpty()) qunsetenv("XDG_CONFIG_HOME");
    else qputenv("XDG_CONFIG_HOME", original);
}

void CameraTests::portrait()
{
    QImage source(360, 360, QImage::Format_RGB32);
    source.fill(Qt::blue);
    QPainter painter(&source);
    painter.setPen(Qt::NoPen);
    painter.setBrush(Qt::red);
    painter.drawEllipse(QRect(100, 78, 160, 212));
    painter.end();
    QImage replacement(200, 120, QImage::Format_RGB32);
    replacement.fill(Qt::green);
    bool segmented = false;
    const auto result = Processing::portrait(source, 35, 0, replacement, &segmented);
    QVERIFY(segmented);
    QCOMPARE(result.pixelColor(180, 180), QColor(Qt::red));
    QCOMPARE(result.pixelColor(15, 15), QColor(Qt::green));
    const auto fallback = Processing::portrait(replacement, 45, 0, {}, &segmented);
    QVERIFY(!segmented);
    QCOMPARE(fallback, replacement);
}

void CameraTests::windowAndGallery()
{
    QTemporaryDir temporary;
    QVERIFY(temporary.isValid());
    const auto original = qgetenv("XDG_CONFIG_HOME");
    qputenv("XDG_CONFIG_HOME", temporary.path().toUtf8());
    QCoreApplication::setOrganizationName("Dmon Camera Tests");
    QCoreApplication::setApplicationName("camera-ui");
    QSettings prefs;
    prefs.setValue("photoDir", temporary.path());
    prefs.setValue("videoDir", temporary.filePath("video"));
    prefs.setValue("documentDir", temporary.filePath("docs"));
    prefs.setValue("startup", false);
    prefs.sync();
    const auto screenshots = qEnvironmentVariable("DMON_CAMERA_TEST_SCREENSHOTS");
    if (!screenshots.isEmpty()) {
        QVERIFY(QDir().mkpath(screenshots));
        QVERIFY(QDir().mkpath(temporary.filePath("dmon/theme")));
        QVERIFY(QFile::copy(QFINDTESTDATA("../../branding/themes/mono.json"), temporary.filePath("dmon/theme/tokens.json")));
        QVERIFY(QFile::copy(QFINDTESTDATA("dmon-camera.png"), temporary.filePath("sample.png")));
    } else {
        QImage image(120, 90, QImage::Format_RGB32);
        image.fill(Qt::white);
        QVERIFY(image.save(temporary.filePath("sample.png")));
    }
    DmonTheme theme(*qApp);
    const std::unique_ptr<QWidget> window(createCameraWindow(theme));
    window->resize(1120, 720);
    window->show();
    QVERIFY(QTest::qWaitForWindowExposed(window.get()));
    QPushButton *start = nullptr, *gallery = nullptr, *controls = nullptr, *photo = nullptr, *stop = nullptr, *settings = nullptr;
    for (auto *button : window->findChildren<QPushButton *>()) {
        if (button->text() == "Start camera") start = button;
        if (button->accessibleName() == "Gallery") gallery = button;
        if (button->accessibleName() == "Controls") controls = button;
        if (button->accessibleName() == "Photo") photo = button;
        if (button->accessibleName() == "Stop camera") stop = button;
        if (button->accessibleName() == "Settings") settings = button;
    }
    QVERIFY(start);
    QCOMPARE(start->isEnabled(), !QMediaDevices::videoInputs().isEmpty());
    QVERIFY(gallery && gallery->isVisible());
    QVERIFY(controls && controls->isVisible());
    auto *panel = window->findChild<QWidget *>("captureControlsPanel");
    QVERIFY(panel && !panel->isVisible());
    QVERIFY(photo && settings);
    QVERIFY(photo->property("railItem").toBool());
    if (!screenshots.isEmpty()) {
        QPushButton *thumbnail = nullptr;
        for (auto *control : window->findChildren<QPushButton *>())
            if (control->accessibleName() == "Latest capture") thumbnail = control;
        QVERIFY(thumbnail);
        QTRY_VERIFY(thumbnail->isVisible());
        QTRY_VERIFY(photo->isVisible());
        QVERIFY(window->grab().save(screenshots + "/wide.png"));
        QTest::mouseClick(settings, Qt::LeftButton);
        QTRY_VERIFY(!start->isEnabled());
        QVERIFY(window->grab().save(screenshots + "/settings.png"));
        auto *back = window->findChild<QPushButton *>("backToCamera");
        if (back) QTest::mouseClick(back, Qt::LeftButton);
        else QTest::keyClick(window.get(), Qt::Key_P);
        QTRY_VERIFY(photo->isVisible());
    }
    window->resize(720, 570);
    QTRY_VERIFY(gallery->isVisible());
    QVERIFY(window->width() <= 740);
    QVERIFY(gallery->isVisible());
    auto *stage = window->findChild<QWidget *>("cameraStage");
    QVERIFY(stage && stage->isVisible());
    const QSize beforeOpeningControls = stage->size();
    QTest::mouseClick(controls, Qt::LeftButton);
    QTRY_VERIFY(panel->isVisible());
    QVERIFY(window->width() <= 740);
    QCOMPARE(stage->size(), beforeOpeningControls);
    QVERIFY(stage->rect().contains(panel->geometry()));
    if (start->isVisible())
        QTRY_VERIFY(start->mapTo(stage, start->rect().topRight()).x() < panel->x());
    if (!screenshots.isEmpty()) QVERIFY(window->grab().save(screenshots + "/compact-controls.png"));
    QTest::keyClick(window.get(), Qt::Key_Escape);
    QTRY_VERIFY(!panel->isVisible());
    QTest::keyClick(window.get(), Qt::Key_G);
    QListWidget *media = nullptr;
    for (auto *list : window->findChildren<QListWidget *>())
        if (list->accessibleName() == "Media gallery") media = list;
    QVERIFY(media);
    QTRY_VERIFY(media->isVisible());
    QTRY_COMPARE(media->count(), 1);
    QCOMPARE(media->item(0)->data(Qt::UserRole).toString(), temporary.filePath("sample.png"));
    QVERIFY(!start->isEnabled());
    if (!screenshots.isEmpty()) {
        QVERIFY(window->grab().save(screenshots + "/gallery.png"));
        const auto tokens = temporary.filePath("dmon/theme/tokens.json");
        QVERIFY(QFile::remove(tokens));
        QVERIFY(QFile::copy(QFINDTESTDATA("../../branding/themes/frost.json"), tokens));
        QTRY_VERIFY(theme.light());
        QVERIFY(photo);
        QTest::mouseClick(photo, Qt::LeftButton);
        window->resize(1120, 720);
        QTRY_VERIFY(start->isVisible());
        QVERIFY(window->grab().save(screenshots + "/light.png"));
    }
    if (qEnvironmentVariableIntValue("DMON_CAMERA_TEST_HARDWARE") == 1) {
        QVERIFY(photo && stop);
        QTest::mouseClick(photo, Qt::LeftButton);
        QTRY_VERIFY(start->isVisible());
        auto *activity = window->findChild<QLabel *>("cameraActivity");
        QVERIFY(activity);
        QTest::mouseClick(start, Qt::LeftButton);
        QTRY_VERIFY_WITH_TIMEOUT(activity->text().startsWith("Camera active"), 12000);
        QVERIFY(stop->isVisible());
        QTest::mouseClick(stop, Qt::LeftButton);
        QTRY_VERIFY(start->isVisible());
    }
    window->close();
    if (original.isEmpty()) qunsetenv("XDG_CONFIG_HOME");
    else qputenv("XDG_CONFIG_HOME", original);
}

void CameraTests::pulseProtocol()
{
    QTemporaryDir directory;
    QVERIFY(directory.isValid());
    const auto destination = directory.filePath("events");
    const auto program = directory.filePath("dmon-popups");
    QFile fake(program);
    QVERIFY(fake.open(QIODevice::WriteOnly));
    const auto script = QString("#!/bin/sh\n/bin/cat > '%1'\n").arg(destination).toUtf8();
    QCOMPARE(fake.write(script), script.size());
    fake.close();
    QVERIFY(fake.setPermissions(QFileDevice::ReadOwner | QFileDevice::WriteOwner | QFileDevice::ExeOwner));
    const auto wayland = qgetenv("WAYLAND_DISPLAY"), path = qgetenv("PATH");
    qputenv("WAYLAND_DISPLAY", "dmon-pulse-test");
    qputenv("PATH", directory.path().toUtf8() + ':' + path);
    QObject context;
    auto *operation = new Pulse("Testing camera operation", &context);
    operation->progress("Waiting for frames");
    operation->progress("Encoding", 0.25);
    operation->finish(false, "Sample failure");
    qputenv("PATH", path);
    if (wayland.isEmpty()) qunsetenv("WAYLAND_DISPLAY");
    else qputenv("WAYLAND_DISPLAY", wayland);
    QFile events(destination);
    QTRY_VERIFY(events.size() > 100);
    QVERIFY(events.open(QIODevice::ReadOnly));
    const auto entries = events.readAll().trimmed().split('\n');
    QCOMPARE(entries.size(), 3);
    const auto event = [&entries](int i) { return QJsonDocument::fromJson(entries[i]).object(); };
    QVERIFY(event(0).value("fraction").isNull());
    QCOMPARE(event(1).value("fraction").toDouble(), 0.25);
    QCOMPARE(event(2).value("result").toString(), QString("failed"));
}

void CameraTests::galleryPlayback()
{
    const auto encoder = QStandardPaths::findExecutable("ffmpeg");
    if (encoder.isEmpty()) QSKIP("FFmpeg is required to generate the playback fixture.");
    QTemporaryDir folder;
    QVERIFY(folder.isValid());
    const auto file = folder.filePath("playback.mp4");
    QProcess create;
    create.start(encoder, {"-nostdin", "-loglevel", "error", "-f", "lavfi", "-i", "color=red:s=320x180:r=20:d=1",
        "-f", "lavfi", "-i", "color=blue:s=320x180:r=20:d=1", "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0",
        "-c:v", "mpeg4", "-g", "1", "-pix_fmt", "yuv420p", file});
    QVERIFY(create.waitForFinished(8000));
    QVERIFY2(create.exitCode() == 0, create.readAllStandardError().constData());
    Playback playback(QUrl::fromLocalFile(file));
    playback.resize(560, 404);
    playback.show();
    auto *player = playback.findChild<QMediaPlayer *>();
    auto *surface = playback.findChild<QWidget *>("playbackVideo");
    auto *toggle = playback.findChild<QPushButton *>("playbackToggle");
    auto *slider = playback.findChild<QSlider *>();
    QVERIFY(player && surface && toggle && slider);
    QVERIFY(!surface->testAttribute(Qt::WA_NativeWindow));
    const auto painted = [&] {
        const auto pixmap = surface->grab();
        const auto frame = pixmap.toImage();
        return frame.pixelColor(frame.rect().center());
    };
    QTRY_VERIFY_WITH_TIMEOUT(painted().red() > 175 && painted().blue() < 80, 4500);
    QVERIFY(surface->width() > 0);
    QTRY_COMPARE_WITH_TIMEOUT(player->mediaStatus(), QMediaPlayer::EndOfMedia, 4500);
    QCOMPARE(toggle->text(), QStringLiteral("Replay"));
    QVERIFY(painted().blue() > 175 && painted().red() < 80);

    QTest::mouseClick(toggle, Qt::LeftButton);
    QTRY_VERIFY(player->isPlaying() && player->position() < 900);
    QTRY_VERIFY_WITH_TIMEOUT(painted().red() > 175 && painted().blue() < 80, 3000);
    QTest::mouseClick(toggle, Qt::LeftButton);
    QTRY_COMPARE(player->playbackState(), QMediaPlayer::PausedState);
    QVERIFY(slider->isEnabled());
    slider->setValue(7500);
    QTRY_VERIFY_WITH_TIMEOUT(player->position() >= 1450, 3000);
    QTRY_VERIFY_WITH_TIMEOUT(painted().blue() > 175 && painted().red() < 80, 3000);
}

void CameraTests::existingClipPlayback()
{
    const auto file = qEnvironmentVariable("DMON_CAMERA_PLAYBACK_FILE");
    if (file.isEmpty()) QSKIP("Set DMON_CAMERA_PLAYBACK_FILE to test a local recording.");
    QVERIFY(QFileInfo::exists(file));
    Playback playback(QUrl::fromLocalFile(file));
    playback.findChild<QAudioOutput *>()->setMuted(true);
    playback.resize(840, 560);
    playback.show();
    auto *player = playback.findChild<QMediaPlayer *>();
    auto *surface = playback.findChild<QWidget *>("playbackVideo");
    auto *sink = playback.findChild<QVideoSink *>();
    auto *toggle = playback.findChild<QPushButton *>("playbackToggle");
    QVERIFY(player && surface && sink && toggle);
    int validFrames = 0;
    connect(sink, &QVideoSink::videoFrameChanged, &playback, [&](const QVideoFrame &frame) {
        if (frame.isValid()) ++validFrames;
    });
    QTRY_VERIFY_WITH_TIMEOUT(validFrames >= 10, 6000);
    const auto first = surface->grab().toImage();
    QTRY_COMPARE_WITH_TIMEOUT(player->mediaStatus(), QMediaPlayer::EndOfMedia, 12000);
    QVERIFY(player->error() == QMediaPlayer::NoError);
    const auto last = surface->grab().toImage();
    QVERIFY(first != last && !last.isNull());
    QCOMPARE(toggle->text(), QStringLiteral("Replay"));
    QTest::mouseClick(toggle, Qt::LeftButton);
    QTRY_VERIFY(player->isPlaying() && player->position() < 1000);
}

void CameraTests::hardware()
{
    if (qEnvironmentVariableIntValue("DMON_CAMERA_TEST_HARDWARE") != 1)
        QSKIP("Set DMON_CAMERA_TEST_HARDWARE=1 to use the local webcam. The microphone stays off unless DMON_CAMERA_TEST_AUDIO=1.");
    QTemporaryDir temporary;
    QVERIFY(temporary.isValid());
    QVideoSink sink;
    Camera camera;
    camera.setPreview(&sink);
    QVERIFY(!camera.cameras().isEmpty());
    QSignalSpy errors(&camera, &Camera::error);
    QSignalSpy saved(&camera, &Camera::saved);
    QSignalSpy photos(&camera, &Camera::photoReady);
    QElapsedTimer timer;
    timer.start();
    camera.enable(true);
    QTRY_VERIFY_WITH_TIMEOUT(camera.hasFrame() || !errors.isEmpty(), 12000);
    const auto id = camera.device()->cameraDevice().id();
    if (id.startsWith("/dev/video")) {
        const auto hardware = V4L2Controls::read(id, V4L2Controls::Control::Brightness);
        if (hardware) QVERIFY(hardware->current >= hardware->minimum && hardware->current <= hardware->maximum);
    }
    QVERIFY2(camera.hasFrame(), qPrintable(errors.isEmpty() ? QString() : errors.last().first().toString()));
    qInfo() << "First frame:" << camera.device()->cameraDevice().description()
            << sink.videoFrame().size() << "in" << timer.elapsed() << "ms";
    const auto jpeg = temporary.filePath("photo.jpg");
    camera.captureJpeg(jpeg, 95);
    QTRY_VERIFY_WITH_TIMEOUT(saved.size() == 1 || photos.size() == 1 || !errors.isEmpty(), 7000);
    QVERIFY2(errors.isEmpty(), qPrintable(errors.isEmpty() ? QString() : errors.last().first().toString()));
    if (photos.size() == 1) {
        QString error;
        QVERIFY(Processing::saveImage(qvariant_cast<QImage>(photos.first().first()), jpeg, 95, &error));
    }
    QVERIFY(QImageReader(jpeg).canRead());
    const bool withAudio = qEnvironmentVariableIntValue("DMON_CAMERA_TEST_AUDIO") == 1;
    const auto microphone = withAudio ? QMediaDevices::defaultAudioInput() : QAudioDevice{};
    QVERIFY(!withAudio || !microphone.isNull());
    const auto encodings = Camera::encodings(withAudio);
    QVERIFY(!encodings.isEmpty());
    const auto encoding = encodings.first();
    const auto video = temporary.filePath("clip." + encoding.suffix);
    saved.clear();
    camera.record(video, encoding, microphone, false, 2, 0, 0);
    QTRY_VERIFY_WITH_TIMEOUT(camera.recording() || !errors.isEmpty(), 4000);
    QVERIFY2(camera.recording(), qPrintable(errors.isEmpty() ? QString() : errors.last().first().toString()));
    QTRY_VERIFY_WITH_TIMEOUT(camera.duration() > 800, 5000);
    if (camera.canPause()) {
        camera.togglePause();
        QTRY_VERIFY(camera.paused());
        camera.togglePause();
        QTRY_VERIFY(!camera.paused());
    }
    camera.stop();
    QTRY_VERIFY_WITH_TIMEOUT(saved.size() == 1 || !errors.isEmpty(), 10000);
    QVERIFY2(QFileInfo(video).size() > 0, qPrintable(errors.isEmpty() ? QString() : errors.last().first().toString()));
    const auto ffprobe = QStandardPaths::findExecutable("ffprobe");
    if (!ffprobe.isEmpty()) {
        QProcess probe;
        probe.start(ffprobe, {"-v", "error", "-show_entries", "stream=codec_type,start_time,duration", "-of", "json", video});
        QVERIFY(probe.waitForFinished(5000));
        QCOMPARE(probe.exitCode(), 0);
        const auto streams = QJsonDocument::fromJson(probe.readAllStandardOutput()).object().value("streams").toVariant().toList();
        QCOMPARE(streams.size(), withAudio ? 2 : 1);
        if (withAudio) {
            const auto first = streams.first().toMap(), second = streams.last().toMap();
            bool firstKnown, secondKnown;
            const auto firstStart = first.value("start_time").toString().toDouble(&firstKnown);
            const auto secondStart = second.value("start_time").toString().toDouble(&secondKnown);
            QVERIFY(firstKnown && secondKnown);
            QVERIFY(qAbs(firstStart - secondStart) < 0.25);
            const auto firstLength = first.value("duration").toString().toDouble(&firstKnown);
            const auto secondLength = second.value("duration").toString().toDouble(&secondKnown);
            QVERIFY(firstKnown && secondKnown);
            QVERIFY(qAbs(firstLength - secondLength) < 0.5);
        }
    }
    camera.enable(false);
    QTRY_VERIFY(!camera.active());
    QVERIFY(!camera.hasFrame());
}

QTEST_MAIN(CameraTests)
#include "tests.moc"
