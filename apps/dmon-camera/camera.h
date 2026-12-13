#pragma once

#include <QAudioInput>
#include <QAudioDevice>
#include <QAudioSource>
#include <memory>
#include <QCamera>
#include <QImageCapture>
#include <QMediaCaptureSession>
#include <QMediaDevices>
#include <QMediaFormat>
#include <QMediaRecorder>
#include <QTimer>
#include <QVideoFrame>
#include <QVideoSink>

class Pulse;

class Camera : public QObject {
    Q_OBJECT
public:
    struct Encoding {
        QMediaFormat format;
        QString suffix;
        QString label;
    };

    explicit Camera(QObject *parent = nullptr);
    QCamera *device() { return &camera; }
    QVideoSink *preview() const { return session.videoSink(); }
    void setPreview(QVideoSink *sink);
    QList<QCameraDevice> cameras() const { return QMediaDevices::videoInputs(); }
    QList<QAudioDevice> microphones() const { return QMediaDevices::audioInputs(); }
    static QList<Encoding> encodings(bool withAudio);
    void select(const QCameraDevice &device);
    void selectFormat(const QCameraFormat &format);
    void enable(bool enabled);
    bool active() const { return simulated || camera.isActive(); }
    // Interface previews and tests only: show a still image as a live feed without opening a device.
    void simulate(const QImage &image, bool recording = false);
    bool takingPhoto() const { return photoId >= 0 || waitingFrame; }
    bool hasFrame() const { return frame.isValid(); }
    bool recording() const { return simulatedRecording || recorder.recorderState() != QMediaRecorder::StoppedState; }
    bool paused() const { return recorder.recorderState() == QMediaRecorder::PausedState; }
    bool videoBusy() const { return !videoPath.isEmpty(); }
    bool canPause() const;
    qint64 duration() const { return simulatedRecording ? 12000 : recorder.duration(); }
    void takePhoto();
    void captureJpeg(const QString &path, int quality);
    void record(const QString &path, const Encoding &encoding, const QAudioDevice &microphone,
                bool mute, int quality, int bitrate, qreal fps);
    void togglePause();
    void stop();
    void mute(bool muted);

signals:
    void devicesChanged();
    void microphonesChanged();
    void stateChanged();
    void frameArrived(const QVideoFrame &frame);
    void photoReady(const QImage &image);
    void saved(const QString &path);
    void error(const QString &message);
    void audioLevel(int level);

private:
    void start();
    void monitorMicrophone(const QAudioDevice &device);
    void stopMonitoring();
    void finishVideo();
    void failPhoto(const QString &message);
    void receiveFrame(const QVideoFrame &frame);
    QMediaDevices mediaDevices;
    QMediaCaptureSession session;
    QCamera camera;
    QImageCapture still;
    QMediaRecorder recorder;
    QAudioInput audio;
    std::unique_ptr<QAudioSource> meter;
    QVideoFrame frame;
    QTimer initTimeout;
    QTimer photoTimeout;
    QTimer diskTimer;
    Pulse *initializing = nullptr;
    Pulse *finalizing = nullptr;
    bool requested = false;
    bool simulated = false;
    bool simulatedRecording = false;
    bool waitingFrame = false;
    int photoId = -1;
    QString jpegPath;
    QString jpegTemporary;
    QString videoPath;
    QString videoTemporary;
    QString videoFailure;
};
