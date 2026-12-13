#include "camera.h"
#include "integrations.h"
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QPermissions>
#include <QPointer>
#include <QStorageInfo>
#include <cmath>

namespace {
QString temporaryPath(const QString &path)
{
    const QFileInfo file(path);
    return file.dir().filePath("." + file.completeBaseName() + ".recording." + file.suffix());
}

bool enoughSpace(const QString &path)
{
    const QStorageInfo storage(QFileInfo(path).absolutePath());
    return storage.isValid() && storage.isReady() && !storage.isReadOnly() && storage.bytesAvailable() >= 8 * 1024 * 1024;
}
}

Camera::Camera(QObject *parent) : QObject(parent)
{
    session.setCamera(&camera);
    session.setImageCapture(&still);
    session.setRecorder(&recorder);
    connect(&mediaDevices, &QMediaDevices::videoInputsChanged, this, [this] {
        if (!camera.cameraDevice().isNull() && !cameras().contains(camera.cameraDevice())) {
            enable(false);
            emit error(tr("The selected camera disconnected."));
        }
        emit devicesChanged();
    });
    connect(&mediaDevices, &QMediaDevices::audioInputsChanged, this, &Camera::microphonesChanged);
    connect(&camera, &QCamera::activeChanged, this, [this](bool activeNow) {
        if (!activeNow) {
            frame = {};
            if (initializing) return;
        }
        emit stateChanged();
    });
    connect(&camera, &QCamera::supportedFeaturesChanged, this, &Camera::stateChanged);
    connect(&camera, &QCamera::errorOccurred, this, [this](QCamera::Error code, const QString &message) {
        if (code == QCamera::NoError) return;
        const QString text = message.isEmpty() ? tr("Camera access failed.") : message;
        if (initializing) {
            initializing->finish(false, text);
            initializing = nullptr;
        }
        if (videoBusy()) videoFailure = text;
        enable(false);
        emit error(text);
    });
    initTimeout.setSingleShot(true);
    connect(&initTimeout, &QTimer::timeout, this, [this] {
        const auto message = tr("No frames received. Check camera access or select a different format.");
        if (initializing) {
            initializing->finish(false, message);
            initializing = nullptr;
        }
        enable(false);
        emit error(message);
    });
    photoTimeout.setSingleShot(true);
    connect(&photoTimeout, &QTimer::timeout, this, [this] { failPhoto(tr("The camera did not return a photo.")); });
    connect(&still, &QImageCapture::imageCaptured, this, [this](int id, const QImage &image) {
        if (id != photoId || !jpegPath.isEmpty()) return;
        photoId = -1;
        photoTimeout.stop();
        emit photoReady(image);
        emit stateChanged();
    });
    connect(&still, &QImageCapture::imageSaved, this, [this](int id, const QString &path) {
        if (id != photoId || jpegPath.isEmpty()) return;
        photoTimeout.stop();
        photoId = -1;
        const auto target = std::exchange(jpegPath, {});
        jpegTemporary.clear();
        if (QFileInfo(path).size() > 0 && QFile::rename(path, target)) emit saved(target);
        else {
            QFile::remove(path);
            emit error(tr("Could not save the captured JPEG."));
        }
        emit stateChanged();
    });
    connect(&still, &QImageCapture::errorOccurred, this, [this](int id, QImageCapture::Error code, const QString &message) {
        if (code != QImageCapture::NoError && id == photoId && id >= 0) failPhoto(message);
    });
    connect(&recorder, &QMediaRecorder::recorderStateChanged, this, [this](QMediaRecorder::RecorderState state) {
        if (state == QMediaRecorder::StoppedState && videoBusy())
            QTimer::singleShot(0, this, &Camera::finishVideo);
        emit stateChanged();
    });
    connect(&recorder, &QMediaRecorder::durationChanged, this, &Camera::stateChanged);
    connect(&recorder, &QMediaRecorder::errorOccurred, this, [this](QMediaRecorder::Error code, const QString &message) {
        if (code == QMediaRecorder::NoError || !videoBusy()) return;
        if (videoFailure.isEmpty()) videoFailure = message.isEmpty() ? tr("Recording failed.") : message;
        stop();
    });
    diskTimer.setInterval(2000);
    connect(&diskTimer, &QTimer::timeout, this, [this] {
        if (enoughSpace(videoPath)) return;
        videoFailure = tr("Recording stopped because storage is nearly full.");
        stop();
    });
}

void Camera::setPreview(QVideoSink *sink)
{
    session.setVideoSink(sink);
    if (sink)
        connect(sink, &QVideoSink::videoFrameChanged, this, &Camera::receiveFrame, Qt::UniqueConnection);
}

void Camera::receiveFrame(const QVideoFrame &newFrame)
{
    if (!newFrame.isValid() || !(simulated || (requested && active()))) return;
    const bool first = !frame.isValid();
    frame = newFrame;
    if (initializing) {
        initializing->finish(true, tr("Camera ready"));
        initializing = nullptr;
    }
    initTimeout.stop();
    if (waitingFrame) {
        waitingFrame = false;
        photoTimeout.stop();
        const auto image = frame.toImage();
        if (!image.isNull()) emit photoReady(image);
        else emit error(tr("Could not read the camera frame."));
        emit stateChanged();
    }
    if (first) emit stateChanged();
    emit frameArrived(newFrame);
}

void Camera::simulate(const QImage &image, bool recording)
{
    simulated = true;
    simulatedRecording = recording;
    if (preview()) preview()->setVideoFrame(QVideoFrame(image));
    emit stateChanged();
}

void Camera::select(const QCameraDevice &input)
{
    if (videoBusy() || takingPhoto() || input.isNull() || input == camera.cameraDevice()) return;
    const bool restart = requested;
    enable(false);
    camera.setCameraDevice(input);
    if (restart) enable(true);
    emit stateChanged();
}

void Camera::selectFormat(const QCameraFormat &format)
{
    if (videoBusy() || takingPhoto() || format == camera.cameraFormat()) return;
    const bool restart = requested;
    enable(false);
    camera.setCameraFormat(format);
    if (restart) enable(true);
    emit stateChanged();
}

void Camera::enable(bool enabled)
{
    requested = enabled;
    if (!enabled) {
        initTimeout.stop();
        if (initializing) {
            initializing->cancel();
            initializing = nullptr;
        }
        if (videoBusy()) stop();
        if (takingPhoto()) failPhoto(tr("Capture cancelled."));
        camera.stop();
        frame = {};
        if (preview()) preview()->setVideoFrame({});
        emit stateChanged();
        return;
    }
    if ((active() && frame.isValid()) || initializing) return;
    if (cameras().isEmpty()) {
        requested = false;
        emit error(tr("No compatible camera found. Connect a webcam and try again."));
        return;
    }
    if (camera.cameraDevice().isNull() || !cameras().contains(camera.cameraDevice()))
        camera.setCameraDevice(QMediaDevices::defaultVideoInput());
    const auto permission = qApp->checkPermission(QCameraPermission{});
    if (permission == Qt::PermissionStatus::Undetermined) {
        qApp->requestPermission(QCameraPermission{}, this, [this](const QPermission &result) {
            if (!requested) return;
            if (result.status() == Qt::PermissionStatus::Granted) start();
            else {
                requested = false;
                emit error(tr("Camera permission was denied."));
            }
        });
    } else if (permission == Qt::PermissionStatus::Granted) {
        start();
    } else {
        requested = false;
        emit error(tr("Camera permission was denied."));
    }
}

void Camera::start()
{
    if (initializing) return;
    initializing = new Pulse(tr("Starting camera"), this);
    initializing->progress(tr("Waiting for the first camera frame"));
    initTimeout.start(10000);
    camera.start();
    emit stateChanged();
}

void Camera::takePhoto()
{
    if (!active() || !hasFrame() || videoBusy() || takingPhoto()) return;
    if (still.isReadyForCapture()) {
        still.setQuality(QImageCapture::VeryHighQuality);
        photoId = still.capture();
    }
    waitingFrame = photoId < 0;
    photoTimeout.start(4000);
    emit stateChanged();
}

void Camera::captureJpeg(const QString &path, int quality)
{
    if (!active() || !hasFrame() || videoBusy() || takingPhoto()) return;
    if (!still.isReadyForCapture() || !QImageCapture::supportedFormats().contains(QImageCapture::JPEG)) {
        takePhoto();
        return;
    }
    jpegPath = path;
    jpegTemporary = temporaryPath(path);
    still.setFileFormat(QImageCapture::JPEG);
    still.setQuality(quality >= 95 ? QImageCapture::VeryHighQuality
                                   : quality >= 85 ? QImageCapture::HighQuality
                                   : quality >= 65 ? QImageCapture::NormalQuality : QImageCapture::LowQuality);
    photoId = still.captureToFile(jpegTemporary);
    if (photoId < 0) {
        jpegPath.clear();
        jpegTemporary.clear();
        takePhoto();
        return;
    }
    photoTimeout.start(6000);
    emit stateChanged();
}

void Camera::failPhoto(const QString &message)
{
    photoTimeout.stop();
    photoId = -1;
    waitingFrame = false;
    jpegPath.clear();
    if (!jpegTemporary.isEmpty()) QFile::remove(std::exchange(jpegTemporary, {}));
    emit error(message);
    emit stateChanged();
}

QList<Camera::Encoding> Camera::encodings(bool withAudio)
{
    using F = QMediaFormat;
    QList<Encoding> result;
    for (const auto &[container, suffix] : QList<QPair<F::FileFormat, QString>>{
            {F::MPEG4, "mp4"}, {F::Matroska, "mkv"}, {F::WebM, "webm"}}) {
        F format(container);
        for (auto video : {F::VideoCodec::H264, F::VideoCodec::H265, F::VideoCodec::VP9,
                           F::VideoCodec::AV1, F::VideoCodec::VP8, F::VideoCodec::MPEG4}) {
            format.setVideoCodec(video);
            format.setAudioCodec(F::AudioCodec::Unspecified);
            if (!format.supportedVideoCodecs(F::Encode).contains(video)) continue;
            if (!withAudio) {
                if (!format.isSupported(F::Encode)) continue;
            } else {
                const auto audioCodecs = format.supportedAudioCodecs(F::Encode);
                const auto preferred = container == F::WebM ? F::AudioCodec::Opus : F::AudioCodec::AAC;
                if (audioCodecs.isEmpty()) continue;
                format.setAudioCodec(audioCodecs.contains(preferred) ? preferred : audioCodecs.first());
                if (!format.isSupported(F::Encode)) continue;
            }
            result.append({format, suffix, suffix.toUpper() + " · " + F::videoCodecName(video)});
        }
    }
    return result;
}

void Camera::record(const QString &path, const Encoding &encoding, const QAudioDevice &microphone,
                    bool muted, int quality, int bitrate, qreal fps)
{
    if (!active() || !hasFrame() || videoBusy() || takingPhoto()) return;
    if (path.isEmpty() || !enoughSpace(path)) {
        emit error(tr("Video destination is unavailable or low on space."));
        return;
    }
    if (!microphone.isNull()) {
        const auto permission = qApp->checkPermission(QMicrophonePermission{});
        if (permission == Qt::PermissionStatus::Undetermined) {
            qApp->requestPermission(QMicrophonePermission{}, this, [this, path, encoding, microphone, muted, quality, bitrate, fps](const QPermission &result) {
                if (result.status() == Qt::PermissionStatus::Granted)
                    record(path, encoding, microphone, muted, quality, bitrate, fps);
                else emit error(tr("Microphone permission was denied. You can select No microphone and retry."));
            });
            return;
        }
        if (permission != Qt::PermissionStatus::Granted) {
            emit error(tr("Microphone permission was denied. You can select No microphone and retry."));
            return;
        }
    }
    videoPath = path;
    videoTemporary = temporaryPath(path);
    videoFailure.clear();
    if (!microphone.isNull()) {
        audio.setDevice(microphone);
        audio.setMuted(muted);
        session.setAudioInput(&audio);
    }
    recorder.setMediaFormat(encoding.format);
    recorder.setOutputLocation(QUrl::fromLocalFile(videoTemporary));
    recorder.setVideoResolution(frame.size());
    recorder.setVideoFrameRate(fps);
    recorder.setQuality(static_cast<QMediaRecorder::Quality>(qBound(0, quality, 4)));
    recorder.setEncodingMode(bitrate > 0 ? QMediaRecorder::AverageBitRateEncoding : QMediaRecorder::ConstantQualityEncoding);
    if (bitrate > 0) recorder.setVideoBitRate(bitrate);
    recorder.record();
    if (!videoBusy()) return;
    if (recording()) {
        diskTimer.start();
        if (!microphone.isNull()) monitorMicrophone(microphone);
    }
    else QTimer::singleShot(0, this, &Camera::finishVideo);
    emit stateChanged();
}

bool Camera::canPause() const
{
    const auto backend = qEnvironmentVariable("QT_MEDIA_BACKEND", "ffmpeg");
    return backend == "ffmpeg";
}

void Camera::togglePause()
{
    if (!canPause() || !recording()) return;
    if (paused()) {
        recorder.record();
        if (!audio.device().isNull() && session.audioInput()) monitorMicrophone(audio.device());
    } else {
        stopMonitoring();
        recorder.pause();
    }
}

void Camera::stop()
{
    if (!videoBusy()) return;
    diskTimer.stop();
    stopMonitoring();
    if (!finalizing) {
        finalizing = new Pulse(tr("Finalizing recording"), this);
        finalizing->progress(tr("Writing the video container"));
    }
    if (recording()) recorder.stop();
    QTimer::singleShot(0, this, &Camera::finishVideo);
}

void Camera::finishVideo()
{
    if (!videoBusy() || recording()) return;
    diskTimer.stop();
    stopMonitoring();
    session.setAudioInput(nullptr);
    const auto target = std::exchange(videoPath, {});
    const auto staged = std::exchange(videoTemporary, {});
    const auto actual = recorder.actualLocation().toLocalFile();
    const auto file = QFileInfo(staged).exists() || !actual.startsWith(staged + ".") ? staged : actual;
    if (videoFailure.isEmpty() && QFileInfo(file).size() > 0 && QFile::rename(file, target)) {
        if (finalizing) finalizing->finish(true, tr("Video saved"));
        emit saved(target);
    } else {
        if (videoFailure.isEmpty()) videoFailure = tr("Could not finalize the video.");
        if (QFileInfo(file).size() > 0)
            videoFailure += tr(" Partial recording kept at %1").arg(file);
        else QFile::remove(file);
        if (finalizing) finalizing->finish(false, videoFailure);
        emit error(videoFailure);
    }
    finalizing = nullptr;
    emit stateChanged();
}

void Camera::monitorMicrophone(const QAudioDevice &device)
{
    if (meter || audio.isMuted()) return;
    const auto format = device.preferredFormat();
    if (!format.isValid()) return;
    meter = std::make_unique<QAudioSource>(device, format);
    auto *samples = meter->start();
    if (!samples) {
        meter.reset();
        return;
    }
    connect(samples, &QIODevice::readyRead, this, [this, samples, format] {
        const auto bytes = samples->readAll();
        float peak = 0;
        for (qsizetype offset = 0; offset + format.bytesPerSample() <= bytes.size(); offset += format.bytesPerSample())
            peak = qMax(peak, std::abs(format.normalizedSampleValue(bytes.constData() + offset)));
        const auto db = 20 * std::log10(qMax(peak, 0.001f));
        emit audioLevel(qBound(0, qRound((db + 60) * 100 / 60), 100));
    });
}

void Camera::stopMonitoring()
{
    if (meter) meter.reset();
    emit audioLevel(0);
}

void Camera::mute(bool muted)
{
    audio.setMuted(muted);
    if (muted) stopMonitoring();
    else if (recording() && !paused() && session.audioInput()) monitorMicrophone(audio.device());
}
