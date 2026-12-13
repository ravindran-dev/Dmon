#include "playback.h"
#include "ui.h"

#include <QAudioOutput>
#include <QFileInfo>
#include <QLabel>
#include <QMediaMetaData>
#include <QMediaPlayer>
#include <QPainter>
#include <QPushButton>
#include <QSignalBlocker>
#include <QSlider>
#include <QUrl>
#include <QVBoxLayout>
#include <QVideoFrame>
#include <QVideoSink>

namespace {
class VideoSurface final : public QWidget {
public:
    explicit VideoSurface(QWidget *parent) : QWidget(parent)
    {
        setAttribute(Qt::WA_OpaquePaintEvent);
        setObjectName("playbackVideo");
        setAccessibleName(tr("Video preview"));
        setMinimumSize(220, 150);
        setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Expanding);
    }

    void present(const QVideoFrame &frame)
    {
        if (!frame.isValid()) return;
        QImage image = frame.toImage();
        if (image.isNull()) return;
        lastImage = std::move(image);
        update();
    }

protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter painter(this);
        painter.fillRect(rect(), palette().window());
        if (lastImage.isNull()) return;
        QRect target(QPoint(), lastImage.size().scaled(size(), Qt::KeepAspectRatio));
        target.moveCenter(rect().center());
        painter.setRenderHint(QPainter::SmoothPixmapTransform);
        painter.drawImage(target, lastImage);
    }

private:
    QImage lastImage;
};

QString timestamp(qint64 milliseconds)
{
    const qint64 seconds = qMax<qint64>(0, milliseconds) / 1000;
    if (seconds >= 3600)
        return QString("%1:%2:%3").arg(seconds / 3600).arg(seconds / 60 % 60, 2, 10, QChar('0'))
                                  .arg(seconds % 60, 2, 10, QChar('0'));
    return QString("%1:%2").arg(seconds / 60).arg(seconds % 60, 2, 10, QChar('0'));
}
}

Playback::Playback(const QUrl &source, QWidget *parent) : QWidget(parent)
{
    auto *surface = new VideoSurface(this);
    auto *sink = new QVideoSink(this);
    auto *player = new QMediaPlayer(this);
    auto *audio = new QAudioOutput(this);
    auto *play = new QPushButton(tr("Play"), this);
    play->setObjectName("playbackToggle");
    play->setIcon(inkIcon("play"));
    auto *seek = new QSlider(Qt::Horizontal, this);
    seek->setAccessibleName(tr("Playback position"));
    seek->setRange(0, 10000);
    seek->setSingleStep(50);
    seek->setPageStep(1000);
    seek->setTracking(false);
    seek->setEnabled(false);
    auto *time = new QLabel(this);
    auto *details = new QLabel(this);
    details->setTextFormat(Qt::PlainText);
    details->setWordWrap(true);
    details->setProperty("muted", true);

    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(8);
    layout->addWidget(surface, 1);
    auto *transport = new QHBoxLayout;
    transport->addWidget(play);
    transport->addWidget(seek, 1);
    transport->addWidget(time);
    layout->addLayout(transport);
    layout->addWidget(details);

    player->setAudioOutput(audio);
    // Paint CPU images in the dialog's regular backing store. This keeps playback
    // independent of a native child video surface and its graphics textures.
    player->setVideoSink(sink);
    connect(sink, &QVideoSink::videoFrameChanged, surface, &VideoSurface::present);

    const auto updateTransport = [=, this] {
        const qint64 length = player->duration();
        const qint64 position = player->position();
        time->setText(QString("%1 / %2").arg(timestamp(position), timestamp(length)));
        if (!seek->isSliderDown()) {
            const QSignalBlocker blocker(seek);
            seek->setValue(length > 0 ? qRound(10000.0 * position / length) : 0);
        }
        seek->setEnabled(player->isSeekable() && length > 0 && player->error() == QMediaPlayer::NoError);
        play->setEnabled(player->error() == QMediaPlayer::NoError);
        play->setText(player->isPlaying() ? tr("Pause") :
                      player->mediaStatus() == QMediaPlayer::EndOfMedia ? tr("Replay") : tr("Play"));
        play->setIcon(inkIcon(player->isPlaying() ? "media-playback-pause" : "play"));
    };
    const auto updateMetadata = [=, this] {
        const auto format = QFileInfo(source.toLocalFile()).suffix().toUpper();
        const auto resolution = player->metaData().value(QMediaMetaData::Resolution).toSize();
        const auto fps = player->metaData().value(QMediaMetaData::VideoFrameRate).toDouble();
        QStringList fields{format};
        if (resolution.isValid()) fields << tr("%1 × %2").arg(resolution.width()).arg(resolution.height());
        if (fps > 0) fields << tr("%1 fps").arg(fps, 0, 'g', 4);
        details->setText(fields.join(" · "));
    };
    connect(play, &QPushButton::clicked, player, [player] {
        if (player->isPlaying()) {
            player->pause();
        } else {
            if (player->mediaStatus() == QMediaPlayer::EndOfMedia) player->setPosition(0);
            player->play();
        }
    });
    connect(seek, &QSlider::valueChanged, player, [player](int value) {
        if (player->isSeekable()) player->setPosition(qRound64(player->duration() * (value / 10000.0)));
    });
    connect(player, &QMediaPlayer::playingChanged, this, updateTransport);
    connect(player, &QMediaPlayer::positionChanged, this, updateTransport);
    connect(player, &QMediaPlayer::durationChanged, this, updateTransport);
    connect(player, &QMediaPlayer::seekableChanged, this, updateTransport);
    connect(player, &QMediaPlayer::mediaStatusChanged, this, updateTransport);
    connect(player, &QMediaPlayer::metaDataChanged, this, updateMetadata);
    connect(player, &QMediaPlayer::errorOccurred, this, [=](auto, const QString &message) {
        details->setText(message);
        updateTransport();
    });
    updateTransport();
    updateMetadata();
    player->setSource(source);
    player->play();
}
