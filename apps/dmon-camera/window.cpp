#include "window.h"
#include "camera.h"
#include "gallery.h"
#include "integrations.h"
#include "processing.h"
#include "presentation.h"
#include "v4l2controls.h"
#include <QApplication>
#include <QAudioDevice>
#include <QClipboard>
#include <QCheckBox>
#include <QComboBox>
#include <QDesktopServices>
#include <QDialog>
#include <QDir>
#include <QElapsedTimer>
#include <QFileDialog>
#include <QFormLayout>
#include <QFutureWatcher>
#include <QGraphicsDropShadowEffect>
#include <QGraphicsScene>
#include <QGraphicsVideoItem>
#include <QGraphicsView>
#include <QImageReader>
#include <QImageWriter>
#include <QLabel>
#include <QLineEdit>
#include <QMessageBox>
#include <QMouseEvent>
#include <QMenu>
#include <QToolButton>
#include <QVariantAnimation>
#include <QSlider>
#include <QProgressBar>
#include <QRegularExpression>
#include <QPushButton>
#include <QScrollArea>
#include <QSettings>
#include <QShortcut>
#include <QSpinBox>
#include <QStackedWidget>
#include <QStackedLayout>
#include <QTabWidget>
#include <QTabBar>
#include <QStandardPaths>
#include <QStorageInfo>
#include <QSystemTrayIcon>
#include <QTemporaryDir>
#include <QPlainTextEdit>
#include <QtConcurrentRun>
#include <cmath>
#include <functional>

namespace {
QImage autoOrient(QImage image, const QString &tesseract)
{
    if (tesseract.isEmpty() || image.isNull()) return image;
    QTemporaryDir directory;
    const auto file = directory.filePath("orientation.png");
    QString error;
    if (!directory.isValid() || !Processing::saveImage(image, file, 90, &error)) return image;
    QProcess orientation;
    orientation.setStandardErrorFile(QProcess::nullDevice());
    orientation.start(tesseract, {file, "stdout", "-l", "osd", "--psm", "0"});
    if (!orientation.waitForStarted(2500) || !orientation.waitForFinished(12000)) return image;
    const auto output = QString::fromUtf8(orientation.readAllStandardOutput());
    const auto rotate = QRegularExpression(R"((?m)^Rotate:\s*(0|90|180|270)\s*$)").match(output);
    const auto confidence = QRegularExpression(R"((?m)^Orientation confidence:\s*([0-9.]+))").match(output);
    if (!rotate.hasMatch() || !confidence.hasMatch() || confidence.captured(1).toDouble() < 5) return image;
    return image.transformed(QTransform().rotate(rotate.captured(1).toInt()));
}

QLabel *textLabel(const QString &text, QWidget *parent, bool muted = false)
{
    auto *label = new QLabel(text, parent);
    label->setTextFormat(Qt::PlainText);
    label->setProperty("muted", muted);
    return label;
}

class DeviceLabel final : public QLabel {
public:
    explicit DeviceLabel(QWidget *parent) : QLabel(parent)
    {
        setTextFormat(Qt::PlainText);
        setProperty("muted", true);
        setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    }
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter paint(this);
        const auto text = fontMetrics().elidedText(this->text(), Qt::ElideRight, contentsRect().width());
        style()->drawItemText(&paint, contentsRect(), QStyle::visualAlignment(layoutDirection(), alignment()),
                              palette(), isEnabled(), text, QPalette::WindowText);
    }
};

QFrame *card(QWidget *parent)
{
    auto *frame = new QFrame(parent);
    frame->setProperty("card", true);
    return frame;
}

QIcon cameraIcon(const QString &name, const QColor &ink)
{
    QPixmap pixmap(72, 72);
    pixmap.setDevicePixelRatio(3);
    pixmap.fill(Qt::transparent);
    QPainter p(&pixmap);
    p.setRenderHint(QPainter::Antialiasing);
    p.setPen(QPen(ink, 1.65, Qt::SolidLine, Qt::RoundCap, Qt::RoundJoin));
    const auto line = [&](qreal x1, qreal y1, qreal x2, qreal y2) { p.drawLine(QPointF(x1, y1), QPointF(x2, y2)); };
    const auto rect = [&](qreal x, qreal y, qreal w, qreal h) { p.drawRoundedRect(QRectF(x, y, w, h), 1.8, 1.8); };
    if (name == "camera-photo" || name == "camera-web") {
        p.drawPolyline(QPolygonF{{3, 8}, {7.7, 8}, {9.4, 5}, {14.6, 5}, {16.3, 8}, {21, 8}});
        p.drawPolyline(QPolygonF{{3, 8}, {3, 18.5}, {21, 18.5}, {21, 8}});
        p.drawEllipse(QPointF(12, 13.1), 3.1, 3.1);
    } else if (name == "camera-video") {
        rect(3, 7, 12, 10);
        p.drawPolyline(QPolygonF{{15, 10}, {21, 7}, {21, 17}, {15, 14}});
    } else if (name == "avatar-default") {
        p.drawEllipse(QPointF(12, 8), 3, 3);
        p.drawArc(QRectF(5, 13, 14, 13), 0, 180 * 16);
    } else if (name == "scanner") {
        rect(6, 3.5, 12, 17);
        for (int y : {8, 12, 16}) line(9, y, 15, y);
    } else if (name == "view-barcode") {
        rect(4, 4, 6, 6);
        rect(14, 4, 6, 6);
        rect(4, 14, 6, 6);
        p.drawPolyline(QPolygonF{{14, 14}, {17, 14}, {17, 20}, {20, 20}, {20, 16}});
    } else if (name == "composition-grid") {
        rect(4, 4, 16, 16);
        for (int at : {9, 15}) { line(4, at, 20, at); line(at, 4, at, 20); }
    } else if (name == "view-grid" || name == "image-x-generic") {
        rect(4, 5, 16, 14);
        p.drawEllipse(QPointF(9, 10), 1.3, 1.3);
        p.drawPolyline(QPolygonF{{5, 17}, {10, 13}, {13, 15}, {16.5, 11.5}, {19, 14}});
    } else if (name == "preferences-system" || name == "configure") {
        for (const auto y : {6, 12, 18}) {
            const int x = y == 12 ? 15 : 8;
            line(4, y, x - 2, y);
            line(x + 2, y, 20, y);
            p.drawEllipse(QPointF(x, y), 1.8, 1.8);
        }
    } else if (name == "view-fullscreen") {
        p.drawPolyline(QPolygonF{{4, 9}, {4, 4}, {9, 4}});
        p.drawPolyline(QPolygonF{{15, 4}, {20, 4}, {20, 9}});
        p.drawPolyline(QPolygonF{{20, 15}, {20, 20}, {15, 20}});
        p.drawPolyline(QPolygonF{{9, 20}, {4, 20}, {4, 15}});
    } else if (name == "media-playback-stop") {
        rect(6, 6, 12, 12);
    } else if (name == "media-playback-pause") {
        line(9, 6, 9, 18);
        line(15, 6, 15, 18);
    } else if (name == "timer") {
        p.drawEllipse(QPointF(12, 13), 7, 7);
        line(12, 13, 15, 10); line(10, 3, 14, 3); line(12, 3, 12, 6);
    } else if (name == "aspect") {
        rect(3, 6, 18, 12);
        line(8, 15, 11, 11); line(13, 13, 16, 9);
    } else if (name == "folder") {
        p.drawPolyline(QPolygonF{{3, 18}, {3, 6}, {9, 6}, {11, 8}, {21, 8}, {21, 18}, {3, 18}});
    } else if (name == "close") {
        line(6, 6, 18, 18); line(18, 6, 6, 18);
    } else {
        return QIcon::fromTheme(name);
    }
    p.end();
    return QIcon(pixmap);
}

class PreferenceSwitch final : public QCheckBox {
public:
    explicit PreferenceSwitch(DmonTheme &theme, QWidget *parent) : QCheckBox(parent), theme(theme)
    {
        setFixedSize(46, 26);
        setCursor(Qt::PointingHandCursor);
        connect(&theme, &DmonTheme::changed, this, qOverload<>(&QWidget::update));
    }
protected:
    bool hitButton(const QPoint &position) const override { return rect().contains(position); }

    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        const QRectF track = rect().adjusted(2, 3, -2, -3);
        const bool on = isChecked();
        p.setPen(QPen(theme.color(hasFocus() || on ? "accent" : "border"), 1));
        p.setBrush(theme.color(on ? "accent" : "elevated"));
        p.drawRoundedRect(track, 10, 10);
        p.setPen(Qt::NoPen);
        p.setBrush(theme.color(on ? "on_accent" : "fg2"));
        const bool right = on != (layoutDirection() == Qt::RightToLeft);
        p.drawEllipse(QPointF(right ? track.right() - 10 : track.left() + 10, track.center().y()), 6, 6);
    }
private:
    DmonTheme &theme;
};

class AdjustmentSlider final : public QWidget {
public:
    AdjustmentSlider(const QString &label, int minimum, int maximum, int value, QWidget *parent)
        : QWidget(parent), slider(new QSlider(Qt::Horizontal, this)), box(new QSpinBox(this)),
          reset(new QPushButton(tr("Reset"), this))
    {
        auto *layout = new QHBoxLayout(this);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->setSpacing(6);
        slider->setAccessibleName(label);
        slider->setTracking(false);
        slider->setMinimumWidth(58);
        box->setAccessibleName(tr("%1 value").arg(label));
        box->setButtonSymbols(QAbstractSpinBox::NoButtons);
        box->setFixedWidth(54);
        box->setKeyboardTracking(false);
        reset->setAccessibleName(tr("Reset %1").arg(label));
        reset->setProperty("kind", "quiet");
        layout->addWidget(slider, 1);
        layout->addWidget(box);
        layout->addWidget(reset);
        connect(slider, &QSlider::valueChanged, this, [this](int selected) {
            box->setValue(box->minimum() + selected * step);
        });
        connect(box, &QSpinBox::valueChanged, this, [this] { syncThumb(); });
        connect(reset, &QPushButton::clicked, this, [this] { box->setValue(defaultValue); });
        configure(minimum, maximum, 1, value, value);
    }

    QSpinBox *editor() const { return box; }
    int value() const { return box->value(); }
    void configure(int minimum, int maximum, int increment, int current, int initial)
    {
        step = increment;
        defaultValue = initial;
        const QSignalBlocker sliderBlock(slider);
        const QSignalBlocker boxBlock(box);
        slider->setRange(0, (maximum - minimum) / step);
        box->setRange(minimum, maximum);
        box->setSingleStep(step);
        box->setValue(current);
        reset->setToolTip(tr("Restore default (%1)").arg(initial));
        syncThumb();
    }
private:
    void syncThumb()
    {
        const QSignalBlocker block(slider);
        slider->setValue((box->value() - box->minimum()) / step);
        reset->setEnabled(box->value() != defaultValue);
    }
    QSlider *slider;
    QSpinBox *box;
    QPushButton *reset;
    int step = 1;
    int defaultValue = 0;
};

class LensMark final : public QWidget {
public:
    explicit LensMark(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setFixedSize(136, 112);
        ring.setStartValue(0.0);
        ring.setEndValue(360.0);
        ring.setLoopCount(-1);
        connect(&ring, &QVariantAnimation::valueChanged, this, [this] { update(); });
        connect(&theme, &DmonTheme::changed, this, [this] { motion(); update(); });
    }
protected:
    void showEvent(QShowEvent *event) override { QWidget::showEvent(event); motion(); }
    void hideEvent(QHideEvent *event) override { ring.stop(); QWidget::hideEvent(event); }

    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        const QPointF center = QRectF(rect()).center();
        const auto accent = theme.color("accent");
        QRadialGradient glass(center, 52);
        glass.setColorAt(0, theme.color("bg0"));
        glass.setColorAt(0.7, theme.color("bg1"));
        glass.setColorAt(1, theme.color("elevated"));
        p.setPen(QPen(theme.color("border"), 1));
        p.setBrush(glass);
        p.drawEllipse(center, 52, 52);
        p.setBrush(Qt::NoBrush);
        for (qreal radius : {45.0, 38.0, 30.0})
            p.drawEllipse(center, radius, radius);
        const auto polar = [center](qreal radius, qreal angle) {
            return center + QPointF(radius * std::cos(angle), radius * std::sin(angle));
        };
        for (int i = 0; i < 6; ++i) {
            constexpr qreal step = 1.0471975512;
            const qreal angle = i * step;
            QPainterPath blade;
            blade.moveTo(polar(27, angle));
            blade.quadTo(polar(25, angle + 0.46), polar(13, angle + step));
            blade.lineTo(polar(27, angle + step));
            blade.closeSubpath();
            p.setBrush(theme.color(i % 2 ? "surface" : "elevated"));
            p.drawPath(blade);
        }
        p.setBrush(Qt::NoBrush);
        auto highlight = accent;
        highlight.setAlphaF(0.78);
        QRectF arc(0, 0, 90, 90);
        arc.moveCenter(center);
        p.setPen(QPen(highlight, 2, Qt::SolidLine, Qt::RoundCap));
        const int angle = ring.state() == QAbstractAnimation::Running ? ring.currentValue().toInt() : 48;
        p.drawArc(arc, angle * 16, 70 * 16);
    }
private:
    void motion()
    {
        ring.stop();
        const int duration = theme.animation(18000);
        if (!duration || !isVisible()) return;
        ring.setDuration(duration);
        ring.start();
    }

    DmonTheme &theme;
    QVariantAnimation ring;
};

class Stage final : public QWidget {
public:
    explicit Stage(QWidget *parent) : QWidget(parent) { setObjectName("cameraStage"); }

    void attachInspector(QWidget *panel, QLayout *idle)
    {
        inspector = panel;
        idleLayout = idle;
        placeInspector();
    }

    void showInspector(bool show)
    {
        if (!inspector || inspector->parentWidget() != this) return;
        inspector->setVisible(show);
        placeInspector();
        if (show) {
            inspector->raise();
        }
    }
protected:
    void resizeEvent(QResizeEvent *event) override
    {
        QWidget::resizeEvent(event);
        placeInspector();
    }
private:
    void placeInspector()
    {
        if (!inspector) return;
        if (inspector->parentWidget() != this) {
            idleLayout->setContentsMargins(12, 8, 12, 8);
            return;
        }
        const int margin = 14;
        const int w = qMin(314, qMax(228, width() / 2 - 20));
        const int h = qMin(440, qMax(0, height() - 2 * margin));
        inspector->setGeometry(width() - w - margin, margin, w, h);
        const QMargins desired(12, 8, 12 + (inspector->isHidden() ? 0 : w + 2 * margin), 8);
        if (idleLayout->contentsMargins() != desired) {
            idleLayout->setContentsMargins(desired);
            idleLayout->activate();
        }
    }
    QWidget *inspector = nullptr;
    QLayout *idleLayout = nullptr;
};

class Shutter final : public QPushButton {
public:
    explicit Shutter(DmonTheme &theme, QWidget *parent) : QPushButton(parent), theme(theme)
    {
        setFixedSize(92, 92);
        setCursor(Qt::PointingHandCursor);
        setMouseTracking(true);
        press.setStartValue(1.0);
        press.setEndValue(0.0);
        press.setEasingCurve(QEasingCurve::OutCubic);
        connect(&press, &QVariantAnimation::valueChanged, this, [this] { update(); });
        connect(&theme, &DmonTheme::changed, this, qOverload<>(&QWidget::update));
    }
    void animateCapture()
    {
        if (const int duration = theme.animation(155)) {
            press.stop();
            press.setDuration(duration);
            press.start();
        }
    }
    void appearance(bool videoMode, bool recordingNow, bool counting)
    {
        video = videoMode;
        recording = recordingNow;
        timer = counting;
        update();
    }
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter paint(this);
        paint.setRenderHint(QPainter::Antialiasing);
        const QPointF centre(width() / 2.0, height() / 2.0);
        const auto ink = theme.color(recording ? "error" : "accent");
        auto halo = ink;
        halo.setAlphaF(isEnabled() ? 0.22 : 0.07);
        paint.setPen(Qt::NoPen);
        paint.setBrush(halo);
        paint.drawEllipse(centre, 44, 44);
        if (hasFocus()) {
            paint.setPen(QPen(ink, 1, Qt::DashLine));
            paint.setBrush(Qt::NoBrush);
            paint.drawEllipse(centre, 44, 44);
        }
        paint.setBrush(Qt::NoBrush);
        paint.setPen(QPen(isEnabled() ? ink : theme.color("faint"), 2));
        const qreal compression = isDown() ? 1 : press.state() == QAbstractAnimation::Running ? press.currentValue().toReal() : 0;
        const qreal ringRadius = 39 - 3 * compression;
        paint.drawEllipse(centre, ringRadius, ringRadius);
        paint.setPen(Qt::NoPen);
        const qreal radius = 34 - 4 * compression;
        QRadialGradient face(centre - QPointF(8, 10), 52);
        face.setColorAt(0, theme.color(isEnabled() && (underMouse() || video) ? "accent_hover" : isEnabled() ? "accent" : "elevated"));
        face.setColorAt(1, isEnabled() ? ink : theme.color("surface"));
        paint.setBrush(face);
        paint.drawEllipse(centre, radius, radius);
        const auto glyph = theme.color(isEnabled() ? "on_accent" : "fg2");
        if (recording || timer) {
            QRectF stop(0, 0, 22, 22);
            stop.moveCenter(centre);
            paint.setBrush(glyph);
            paint.drawRoundedRect(stop, 4, 4);
        } else {
            cameraIcon(video ? "camera-video" : "camera-photo", glyph)
                .paint(&paint, QRect(qRound(centre.x()) - 17, qRound(centre.y()) - 17, 34, 34));
        }
    }
private:
    DmonTheme &theme;
    bool video = false, recording = false, timer = false;
    QVariantAnimation press;
};

QLabel *heading(const QString &label, QWidget *parent, const char *role)
{
    auto *title = textLabel(label, parent);
    title->setProperty("type", role);
    return title;
}

class Viewfinder : public QGraphicsView {
public:
    explicit Viewfinder(DmonTheme &theme, QWidget *parent)
        : QGraphicsView(parent), item(new QGraphicsVideoItem), theme(theme)
    {
        setScene(new QGraphicsScene(this));
        scene()->addItem(item);
        setFrameShape(QFrame::NoFrame);
        setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        setMinimumSize(260, 200);
        setAccessibleName(tr("Live camera viewfinder"));
        connect(&flash, &QVariantAnimation::valueChanged, viewport(), qOverload<>(&QWidget::update));
        connect(item, &QGraphicsVideoItem::nativeSizeChanged, this, [this](const QSizeF &size) {
            if (!size.isEmpty()) item->setSize(size);
            layoutVideo();
        });
        connect(&theme, &DmonTheme::changed, this, [this] { layoutVideo(); });
        layoutVideo();
    }
    QVideoSink *sink() const { return item->videoSink(); }
    void captureFeedback()
    {
        if (const int duration = theme.animation(175)) {
            flash.stop();
            flash.setStartValue(0.7);
            flash.setEndValue(0.0);
            flash.setDuration(duration);
            flash.start();
        }
    }
    bool distractionFree = false;
    bool grid = false;
    bool fill = false;
    bool mirror = false;
    bool scanning = false;
    bool framing = true;
    int rotation = 0;
    qreal aspect = 0;
    QPolygonF corners;
    QVector<int> histogram;
    std::function<void(QPointF)> focusAt;
    QPointF focusPoint{-1, -1};
    QString message = tr("Camera is off");
    void layoutVideo()
    {
        const auto area = viewport()->rect();
        if (area.isEmpty()) return;
        const auto size = item->size();
        item->setTransform(QTransform().rotate(rotation).scale(mirror ? -1 : 1, 1)
            .translate(-size.width() / 2, -size.height() / 2));
        const auto bounds = item->sceneBoundingRect();
        if (bounds.isEmpty()) return;
        setSceneRect(bounds);
        resetTransform();
        const qreal x = area.width() / bounds.width(), y = area.height() / bounds.height();
        const qreal ratio = fill ? qMax(x, y) : qMin(x, y);
        scale(ratio, ratio);
        centerOn(bounds.center());
        setBackgroundBrush(theme.color("bg0"));
        viewport()->update();
    }
protected:
    void mousePressEvent(QMouseEvent *event) override
    {
        if (focusAt && message.isEmpty() && event->button() == Qt::LeftButton) {
            const auto source = item->mapFromScene(mapToScene(event->position().toPoint()));
            const auto size = item->size();
            if (size.width() > 0 && size.height() > 0 && QRectF(QPointF(), size).contains(source)) {
                focusPoint = {source.x() / size.width(), source.y() / size.height()};
                focusAt(focusPoint);
                viewport()->update();
            }
        }
        QGraphicsView::mousePressEvent(event);
    }
    void resizeEvent(QResizeEvent *event) override
    {
        QGraphicsView::resizeEvent(event);
        layoutVideo();
    }

    void drawForeground(QPainter *paint, const QRectF &) override
    {
        paint->save();
        paint->resetTransform();
        const QRectF screen = viewport()->rect();
        if (!message.isEmpty()) {
            paint->fillRect(screen, theme.color("bg0"));
            paint->setPen(theme.color("fg2"));
            paint->restore();
            return;
        }
        const QRectF video = QRectF(mapFromScene(item->sceneBoundingRect()).boundingRect()).intersected(screen);
        auto guide = video;
        if (aspect > 0) {
            guide.setSize(QSizeF(qMin(video.width(), video.height() * aspect), qMin(video.height(), video.width() / aspect)));
            guide.moveCenter(video.center());
            auto tone = theme.color("shadow");
            tone.setAlphaF(0.5);
            QPainterPath outer, crop;
            outer.addRect(video);
            crop.addRect(guide);
            paint->fillPath(outer.subtracted(crop), tone);
        }
        auto line = theme.color("overlay");
        line.setAlphaF(0.65);
        paint->setPen(line);
        if (grid && !distractionFree) {
            for (int i = 1; i <= 2; ++i) {
                const qreal x = guide.left() + guide.width() * i / 3;
                const qreal y = guide.top() + guide.height() * i / 3;
                paint->drawLine(QPointF(x, guide.top()), QPointF(x, guide.bottom()));
                paint->drawLine(QPointF(guide.left(), y), QPointF(guide.right(), y));
            }
        }
        if (framing && !scanning && !distractionFree) {
            const QRectF area = guide.adjusted(guide.width() * 0.24, guide.height() * 0.20,
                                               -guide.width() * 0.24, -guide.height() * 0.20);
            const qreal length = qMin(24.0, area.height() / 5);
            QPainterPath marks;
            for (const auto &[point, x, y] : QList<std::tuple<QPointF, int, int>>{
                     {area.topLeft(), 1, 1}, {area.topRight(), -1, 1},
                     {area.bottomLeft(), 1, -1}, {area.bottomRight(), -1, -1}}) {
                marks.moveTo(point + QPointF(length * x, 0));
                marks.lineTo(point);
                marks.lineTo(point + QPointF(0, length * y));
            }
            const QPointF center = area.center();
            marks.moveTo(center - QPointF(9, 0));
            marks.lineTo(center + QPointF(9, 0));
            marks.moveTo(center - QPointF(0, 9));
            marks.lineTo(center + QPointF(0, 9));
            auto edge = theme.color("shadow");
            edge.setAlphaF(0.65);
            paint->strokePath(marks, QPen(edge, 3));
            paint->strokePath(marks, QPen(line, 1.25));
        }
        if (scanning) {
            if (corners.size() == 4) {
                QPolygonF mapped;
                for (auto point : corners)
                    mapped << mapFromScene(item->mapToScene(QPointF(point.x() * item->size().width(), point.y() * item->size().height())));
                paint->setPen(QPen(theme.color("accent"), 2));
                paint->drawPolygon(mapped);
            } else {
                paint->setPen(QPen(line, 1, Qt::DashLine));
                paint->drawRect(guide.adjusted(30, 25, -30, -25));
            }
        }
        if (focusAt && focusPoint.x() >= 0) {
            const auto at = mapFromScene(item->mapToScene(QPointF(focusPoint.x() * item->size().width(), focusPoint.y() * item->size().height())));
            paint->setPen(QPen(theme.color("accent"), 2));
            paint->drawRect(QRect(at - QPoint(16, 16), QSize(32, 32)));
        }
        if (!histogram.isEmpty() && !distractionFree) {
            const QRectF box(video.left() + 12, video.bottom() - 68, 126, 54);
            auto surface = theme.color("bg1");
            surface.setAlphaF(0.86);
            paint->setPen(Qt::NoPen);
            paint->setBrush(surface);
            paint->drawRoundedRect(box, 4, 4);
            paint->setPen(QPen(theme.color("accent"), 1.5));
            const int maximum = *std::max_element(histogram.begin(), histogram.end());
            if (maximum > 0)
                for (qsizetype bin = 0; bin < histogram.size(); ++bin) {
                    const qreal x = box.left() + 6 + bin * (box.width() - 12) / (histogram.size() - 1);
                    const qreal size = (box.height() - 12) * std::sqrt(qreal(histogram[bin]) / maximum);
                    paint->drawLine(QPointF(x, box.bottom() - 6), QPointF(x, box.bottom() - 6 - size));
                }
        }
        if (flash.state() == QAbstractAnimation::Running) {
            auto ink = theme.color("accent");
            ink.setAlphaF(flash.currentValue().toReal());
            paint->setPen(QPen(ink, 3));
            paint->setBrush(Qt::NoBrush);
            paint->drawRoundedRect(screen.adjusted(3, 3, -3, -3), theme.radius(), theme.radius());
        }
        paint->restore();
    }
private:
    QVariantAnimation flash;
    QGraphicsVideoItem *item;
    DmonTheme &theme;
};

class DocumentCorners : public QWidget {
public:
    DocumentCorners(QImage image, QPolygonF detection, DmonTheme &theme, QWidget *parent)
        : QWidget(parent), points(std::move(detection)), image(std::move(image)), theme(theme)
    {
        if (points.size() != 4) points = {{0.05, 0.05}, {0.95, 0.05}, {0.95, 0.95}, {0.05, 0.95}};
        setMinimumSize(440, 320);
        setFocusPolicy(Qt::StrongFocus);
        setAccessibleName(tr("Document corners. Press Tab to reach the numerical corner controls."));
    }
    QPolygonF points;
    std::function<void()> changed;
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter paint(this);
        paint.setRenderHint(QPainter::Antialiasing);
        paint.drawImage(fit(), image);
        QPolygonF draw;
        for (auto corner : points) draw << map(corner);
        paint.setPen(QPen(theme.color("accent"), 2));
        paint.drawPolygon(draw);
        paint.setBrush(theme.color("accent"));
        for (auto point : draw) paint.drawEllipse(point, 6, 6);
    }
    void mousePressEvent(QMouseEvent *event) override
    {
        qreal closest = 30;
        drag = -1;
        for (int i = 0; i < points.size(); ++i) {
            const auto distance = QLineF(event->position(), map(points[i])).length();
            if (distance < closest) { drag = i; closest = distance; }
        }
    }
    void mouseMoveEvent(QMouseEvent *event) override
    {
        if (drag < 0) return;
        const auto rect = fit();
        points[drag] = {qBound(0.0, (event->position().x() - rect.left()) / rect.width(), 1.0),
                        qBound(0.0, (event->position().y() - rect.top()) / rect.height(), 1.0)};
        if (changed) changed();
        update();
    }
    void mouseReleaseEvent(QMouseEvent *) override { drag = -1; }
private:
    QRectF fit() const
    {
        QRectF result(QPointF(), image.size().scaled(size() - QSize(12, 12), Qt::KeepAspectRatio));
        result.moveCenter(rect().center());
        return result;
    }
    QPointF map(QPointF point) const
    {
        const auto rect = fit();
        return rect.topLeft() + QPointF(point.x() * rect.width(), point.y() * rect.height());
    }
    QImage image;
    DmonTheme &theme;
    int drag = -1;
};

class Window : public QWidget {
public:
    explicit Window(DmonTheme &theme);
protected:
    void resizeEvent(QResizeEvent *event) override;
    void changeEvent(QEvent *event) override;
    void closeEvent(QCloseEvent *event) override;
private:
    enum Mode { Photo, Video, Portrait, Document, Barcode, Media, Settings };
    void mode(Mode next);
    void controls(QVBoxLayout *layout);
    void preferences(QVBoxLayout *layout);
    void applyLayout();
    void updateQuickControls();
    void toggleCamera();
    void status(const QString &message, bool error = false);
    void refreshDevices();
    void refreshFormats();
    void refreshMic();
    void refreshEncodings();
    void updateState();
    void updateHardware();
    void capture();
    void snap();
    void captureFrame(const QImage &image);
    void added(const QString &path);
    void frame(const QVideoFrame &video);
    void document(const QImage &image, const QPolygonF &detected);
    void exportPages(bool pdf);
    void recognizePage();
    void comparePortrait();
    void fullscreen();
    bool withAudio() const;
    QString directory(Mode section) const;
    QString path(Mode section, const QString &extension) const;
    QPushButton *button(const QString &title, const QString &icon = {});
    QComboBox *combo(QFormLayout *form, const QString &label, const QStringList &values);
    QSpinBox *spin(QFormLayout *form, const QString &label, int min, int max, int value);
    AdjustmentSlider *adjustment(QFormLayout *form, const QString &label, int min, int max, int value);
    void rebuildShortcuts();

    DmonTheme &theme;
    QSettings prefs;
    Camera camera;
    Gallery *gallery;
    Viewfinder *view;
    QStackedWidget *pages;
    QWidget *cameraPage = nullptr, *settingsPage = nullptr, *masthead = nullptr, *recent = nullptr, *capturePanel = nullptr;
    Stage *stage = nullptr;
    QWidget *rail, *rightDeck, *modeBar, *quickControls, *devicePicker, *filterPanel, *previewCard;
    QVBoxLayout *centreColumn, *railLayout, *rightLayout;
    QLabel *storageBadge, *captureHint, *standbyDescription, *privacy, *headerMode, *micBadge;
    QToolButton *resolutionBadge, *fpsBadge, *mirrorBadge;
    QString cameraFailure;
    QToolButton *timerTile, *aspectTile, *gridTile;
    QList<QPushButton *> quickFilters;
    QPushButton *captureModeSwitch, *closeControls;
    QLabel *recentHeading, *emptyFilmstrip;
    bool wideDeck = false;
    QFormLayout *deviceForm;
    QTabWidget *controlTabs;
    QWidget *dock = nullptr, *standby = nullptr;
    QLabel *standbyTitle, *activity, *storage, *feedback, *recordingLabel;
    QSystemTrayIcon *recordingTray;
    QPushButton *power, *shutter, *pause, *compactControls, *openLink, *lastCapture, *startCamera, *backToCamera;
    QList<QPushButton *> nav;
    QList<QShortcut *> shortcuts;
    QList<QLineEdit *> shortcutEditors;
    QComboBox *devices, *formats, *frameRates, *mics, *encoders, *quality, *imageFormat, *aspect, *timer, *filter, *rotation, *defaultMode, *wideDevice;
    QSpinBox *bitrate, *jpegQuality, *burst, *focus, *exposure, *white, *hardwareZoom;
    AdjustmentSlider *brightness, *contrast, *saturation, *intensity, *digitalZoom;
    QProgressBar *audioMeter;
    QList<AdjustmentSlider *> v4lControls;
    QAbstractButton *mute, *mirror, *grid, *fill, *histogram;
    QWidget *videoControls, *photoControls, *docControls, *qrControls, *portraitControls;
    QSpinBox *portraitBlur, *portraitForeground;
    QPushButton *portraitCompare;
    QImage portraitBackground, portraitOriginal, portraitResult;
    QListWidget *documentPages, *history;
    QPlainTextEdit *decodedContent;
    QList<QImage> scans;
    QList<QCameraDevice> available;
    QList<QCameraFormat> supportedFormats;
    QList<QAudioDevice> audioInputs;
    QList<Camera::Encoding> supportedEncodings;
    QTimer selfTimer, storageTimer;
    QElapsedTimer analysisTime;
    Mode current = Photo, lastCameraMode = Photo;
    bool wanted = false, minimized = false, minimizedSuspended = false;
    bool analyzing = false, processing = false, closing = false;
    int burstRemaining = 0, countdown = 0, analysisRevision = 0;
    Processing::Adjustments options;
    QString photoTarget;
};

QPushButton *Window::button(const QString &title, const QString &icon)
{
    auto *control = new QPushButton(title, this);
    control->setAccessibleName(title);
    if (!icon.isEmpty()) {
        const auto updateIcon = [this, control, icon] {
            control->setIcon(cameraIcon(icon, theme.color(control->isChecked() ? "accent" : "fg2")));
            control->setIconSize(QSize(20, 20));
        };
        updateIcon();
        connect(&theme, &DmonTheme::changed, control, updateIcon);
        connect(control, &QPushButton::toggled, control, updateIcon);
    }
    return control;
}

QComboBox *Window::combo(QFormLayout *form, const QString &label, const QStringList &values)
{
    auto *control = new QComboBox(this);
    control->setAccessibleName(label);
    control->addItems(values);
    form->addRow(label, control);
    return control;
}

QSpinBox *Window::spin(QFormLayout *form, const QString &label, int min, int max, int value)
{
    auto *control = new QSpinBox(this);
    control->setAccessibleName(label);
    control->setRange(min, max);
    control->setValue(value);
    form->addRow(label, control);
    return control;
}

AdjustmentSlider *Window::adjustment(QFormLayout *form, const QString &label, int min, int max, int value)
{
    auto *control = new AdjustmentSlider(label, min, max, value, this);
    form->addRow(label, control);
    return control;
}

Window::Window(DmonTheme &theme) : theme(theme), gallery(new Gallery(prefs, this)), view(new Viewfinder(theme, this))
{
    setWindowTitle(tr("Dmon Camera"));
    setWindowIcon(QIcon(":/camera-icon.png"));
    recordingTray = new QSystemTrayIcon(QIcon::fromTheme("media-record", windowIcon()), this);
    connect(recordingTray, &QSystemTrayIcon::activated, this, [this](QSystemTrayIcon::ActivationReason reason) {
        if (reason != QSystemTrayIcon::Trigger) return;
        showNormal();
        raise();
        activateWindow();
    });
    setMinimumSize(600, 480);
    resize(1280, 780);
    auto *root = new QVBoxLayout(this);
    root->setContentsMargins(15, 9, 15, 12);
    root->setSpacing(10);

    masthead = new QWidget(this);
    masthead->setAttribute(Qt::WA_StyledBackground);
    masthead->setProperty("kind", "masthead");
    auto *header = new QHBoxLayout(masthead);
    header->setContentsMargins(4, 0, 1, 6);
    header->setSpacing(8);
    auto *brandMark = textLabel({}, masthead);
    const auto brand = [this, brandMark] {
        const auto file = this->theme.light() ? ":/dmon-mark-small-light.svg" : ":/dmon-mark-small.svg";
        brandMark->setPixmap(QIcon(file).pixmap(26, 26));
    };
    brand();
    connect(&theme, &DmonTheme::changed, this, brand);
    header->addWidget(brandMark);
    auto *appMark = textLabel({}, masthead);
    appMark->setPixmap(windowIcon().pixmap(32, 32));
    header->addWidget(appMark);
    header->addWidget(heading(tr("Dmon Camera"), masthead, "brand"));
    headerMode = textLabel({}, masthead);
    headerMode->setProperty("kind", "badge");
    header->addWidget(headerMode);
    header->addSpacing(12);
    activity = new DeviceLabel(masthead);
    activity->setAlignment(Qt::AlignCenter);
    activity->setObjectName("cameraActivity");
    header->addWidget(activity, 1);
    backToCamera = button(tr("Camera"), "camera-photo");
    backToCamera->setProperty("kind", "quiet");
    backToCamera->setObjectName("backToCamera");
    connect(backToCamera, &QPushButton::clicked, this, [this] { mode(lastCameraMode); });
    header->addWidget(backToCamera);
    backToCamera->hide();
    root->addWidget(masthead);

    pages = new QStackedWidget(this);
    root->addWidget(pages, 1);
    cameraPage = new QWidget(pages);
    auto *cameraLayout = new QHBoxLayout(cameraPage);
    cameraLayout->setContentsMargins(0, 0, 0, 0);
    cameraLayout->setSpacing(12);
    rail = card(cameraPage);
    rail->setProperty("kind", "rail");
    railLayout = new QVBoxLayout(rail);
    railLayout->setContentsMargins(8, 12, 8, 8);
    railLayout->setSpacing(5);
    rail->setSizePolicy(QSizePolicy::Fixed, QSizePolicy::Maximum);
    cameraLayout->addWidget(rail, 0, Qt::AlignTop);
    auto *centre = new QWidget(cameraPage);
    centreColumn = new QVBoxLayout(centre);
    centreColumn->setContentsMargins(0, 0, 0, 0);
    centreColumn->setSpacing(8);
    cameraLayout->addWidget(centre, 1);
    rightDeck = card(cameraPage);
    rightDeck->setProperty("kind", "deck");
    rightLayout = new QVBoxLayout(rightDeck);
    rightLayout->setContentsMargins(13, 12, 13, 12);
    rightLayout->setSpacing(10);
    cameraLayout->addWidget(rightDeck, 0, Qt::AlignTop);
    rail->hide();
    rightDeck->hide();
    previewCard = card(cameraPage);
    previewCard->setProperty("kind", "stage");
    auto *previewLayout = new QVBoxLayout(previewCard);
    previewLayout->setContentsMargins(9, 4, 9, 9);
    previewLayout->setSpacing(4);
    auto *previewHeader = new QHBoxLayout;
    previewHeader->setContentsMargins(6, 0, 0, 0);
    previewHeader->setSpacing(6);
    const auto toolbarButton = [this, previewHeader](const QString &label, const QString &icon) {
        auto *control = new QToolButton(this);
        control->setAccessibleName(label);
        control->setToolTip(label);
        control->setText(label);
        control->setProperty("kind", "badgeAction");
        control->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
        control->setIconSize(QSize(16, 16));
        const auto drawIcon = [this, control, icon] {
            control->setIcon(cameraIcon(icon, this->theme.color("fg2")));
        };
        drawIcon();
        connect(&this->theme, &DmonTheme::changed, control, drawIcon);
        previewHeader->addWidget(control);
        return control;
    };
    resolutionBadge = toolbarButton(tr("Resolution"), "aspect");
    fpsBadge = toolbarButton(tr("Frame rate"), "camera-video");
    mirrorBadge = toolbarButton(tr("Mirror"), "avatar-default");
    mirrorBadge->setCheckable(true);
    previewHeader->addStretch();
    micBadge = textLabel({}, this);
    micBadge->setProperty("kind", "badge");
    previewHeader->addWidget(micBadge);
    storageBadge = textLabel({}, this);
    storageBadge->setProperty("kind", "badge");
    storageBadge->hide();
    previewHeader->addWidget(storageBadge);
    recordingLabel = textLabel({}, this);
    recordingLabel->setProperty("kind", "recordBadge");
    recordingLabel->setProperty("status", "error");
    previewHeader->addWidget(recordingLabel);
    power = button(tr("Stop camera"), "media-playback-stop");
    power->setProperty("kind", "quiet");
    previewHeader->addWidget(power);
    compactControls = button(tr("Controls"), "configure");
    compactControls->setCheckable(true);
    compactControls->setProperty("kind", "quiet");
    previewHeader->addWidget(compactControls);
    auto *full = button(tr("Fullscreen"), "view-fullscreen");
    full->setProperty("kind", "quiet");
    full->setText({});
    full->setToolTip(tr("Fullscreen (F11)"));
    connect(full, &QPushButton::clicked, this, &Window::fullscreen);
    previewHeader->addWidget(full);
    previewLayout->addLayout(previewHeader);

    stage = new Stage(previewCard);
    auto *layers = new QStackedLayout(stage);
    layers->setStackingMode(QStackedLayout::StackAll);
    layers->addWidget(view);
    standby = new QWidget(stage);
    standby->setAttribute(Qt::WA_StyledBackground);
    standby->setProperty("kind", "standby");
    auto *standbyLayout = new QVBoxLayout(standby);
    standbyLayout->setContentsMargins(12, 8, 12, 8);
    standbyLayout->setSpacing(8);
    standbyLayout->addStretch();
    standbyLayout->addWidget(new LensMark(this->theme, standby), 0, Qt::AlignHCenter);
    standbyTitle = heading(tr("Ready to capture"), standby, "standbyTitle");
    standbyLayout->addWidget(standbyTitle, 0, Qt::AlignHCenter);
    standbyDescription = textLabel({}, standby, true);
    standbyDescription->setWordWrap(true);
    standbyDescription->setAlignment(Qt::AlignCenter);
    standbyDescription->setMinimumHeight(standbyDescription->fontMetrics().lineSpacing() * 2);
    standbyDescription->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    standbyLayout->addWidget(standbyDescription);
    startCamera = button(tr("Start camera"));
    startCamera->setProperty("kind", "primary");
    startCamera->setMinimumHeight(38);
    standbyLayout->addWidget(startCamera, 0, Qt::AlignHCenter);
    privacy = textLabel(tr("Your camera remains inactive until you start it."), standby, true);
    privacy->setProperty("kind", "privacy");
    privacy->setWordWrap(true);
    privacy->setAlignment(Qt::AlignCenter);
    privacy->setMinimumHeight(privacy->fontMetrics().lineSpacing() * 2);
    privacy->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    standbyLayout->addWidget(privacy);
    standbyLayout->addStretch();
    layers->addWidget(standby);
    layers->setCurrentWidget(standby);
    previewLayout->addWidget(stage, 1);
    centreColumn->addWidget(previewCard, 1);

    dock = new QWidget(cameraPage);
    dock->setObjectName("captureDock");
    auto *dockLayout = new QGridLayout(dock);
    dockLayout->setContentsMargins(4, 0, 4, 0);
    dockLayout->setHorizontalSpacing(12);
    dockLayout->setVerticalSpacing(0);
    dockLayout->setColumnStretch(0, 1);
    dockLayout->setColumnStretch(2, 1);
    auto *dockLeft = new QHBoxLayout;
    auto *dockRight = new QHBoxLayout;
    dockLeft->setSpacing(8);
    dockRight->setSpacing(7);
    lastCapture = button(tr("Latest capture"));
    lastCapture->setProperty("kind", "thumbnail");
    lastCapture->setText({});
    lastCapture->setFixedSize(56, 44);
    lastCapture->setIconSize(QSize(53, 41));
    lastCapture->setToolTip(tr("Open latest capture"));
    connect(lastCapture, &QPushButton::clicked, this, [this] {
        if (const auto *item = gallery->recent()->item(0))
            gallery->open(item->data(Qt::UserRole).toString());
    });
    connect(gallery, &Gallery::refreshed, this, [this] {
        const auto *first = gallery->recent()->item(0);
        lastCapture->setVisible(first);
        if (first) lastCapture->setIcon(first->icon());
        applyLayout();
    });
    lastCapture->hide();
    dockLeft->addWidget(lastCapture, 0, Qt::AlignVCenter);
    captureHint = textLabel({}, dock, true);
    dockLeft->addStretch();
    shutter = new Shutter(this->theme, dock);
    connect(shutter, &QPushButton::clicked, this, &Window::capture);
    dockRight->addStretch();
    storage = textLabel({}, dock, true);
    dockRight->addWidget(storage);
    pause = button(tr("Pause"), "media-playback-pause");
    pause->setProperty("kind", "quiet");
    connect(pause, &QPushButton::clicked, &camera, &Camera::togglePause);
    dockRight->addWidget(pause);
    captureModeSwitch = button(tr("Switch to video"), "camera-video");
    captureModeSwitch->setText({});
    captureModeSwitch->setProperty("kind", "roundAction");
    captureModeSwitch->setFixedSize(44, 44);
    connect(captureModeSwitch, &QPushButton::clicked, this, [this] { mode(current == Video ? Photo : Video); });
    dockRight->addWidget(captureModeSwitch);
    dockLayout->addLayout(dockLeft, 1, 0);
    dockLayout->addWidget(shutter, 1, 1, Qt::AlignCenter);
    dockLayout->addLayout(dockRight, 1, 2);

    modeBar = card(cameraPage);
    modeBar->setProperty("kind", "modeBar");
    auto *modesLayout = new QHBoxLayout(modeBar);
    modesLayout->setContentsMargins(4, 4, 4, 4);
    modesLayout->setSpacing(2);
    const QList<QPair<QString, QString>> modes{
        {tr("Photo"), "camera-photo"}, {tr("Video"), "camera-video"}, {tr("Portrait"), "avatar-default"},
        {tr("Documents"), "scanner"}, {tr("QR"), "view-barcode"},
        {tr("Gallery"), "view-grid"}, {tr("Settings"), "preferences-system"}};
    for (qsizetype i = 0; i < modes.size(); ++i) {
        const auto [label, icon] = modes[i];
        auto *item = button(label, icon);
        item->setProperty("kind", i < Media ? "mode" : "quiet");
        item->setProperty("label", label);
        item->setToolTip(i == Barcode ? tr("QR scanner") : label);
        item->setCheckable(true);
        item->setMinimumHeight(36);
        nav << item;
        if (i < Media) modesLayout->addWidget(item);
        else header->addWidget(item);
        connect(item, &QPushButton::clicked, this, [this, i] { mode(Mode(i)); });
    }
    centreColumn->addWidget(modeBar, 0, Qt::AlignHCenter);
    centreColumn->addWidget(dock);
    auto *hintLine = new QVBoxLayout;
    hintLine->setContentsMargins(0, 0, 0, 0);
    dockLayout->addLayout(hintLine, 2, 0, 1, 3);
    hintLine->addWidget(captureHint, 0, Qt::AlignHCenter);

    recent = card(cameraPage);
    recent->setProperty("kind", "recentShelf");
    auto *recentLayout = new QVBoxLayout(recent);
    recentLayout->setContentsMargins(10, 6, 10, 2);
    recentLayout->setSpacing(2);
    auto *shelf = new QHBoxLayout;
    recentHeading = heading(tr("Recent captures"), recent, "section");
    shelf->addWidget(recentHeading, 1);
    auto *collapseShelf = button(tr("Hide filmstrip"));
    collapseShelf->setProperty("kind", "quiet");
    collapseShelf->setCheckable(true);
    collapseShelf->setChecked(prefs.value("hideFilmstrip", false).toBool());
    const auto toggleShelf = [this, collapseShelf](bool hide) {
        prefs.setValue("hideFilmstrip", hide);
        collapseShelf->setText(hide ? tr("Show filmstrip") : tr("Hide filmstrip"));
        applyLayout();
    };
    collapseShelf->setText(collapseShelf->isChecked() ? tr("Show filmstrip") : tr("Hide filmstrip"));
    connect(collapseShelf, &QPushButton::toggled, this, toggleShelf);
    shelf->addWidget(collapseShelf);
    auto *viewGallery = button(tr("View gallery"));
    viewGallery->setProperty("kind", "quiet");
    connect(viewGallery, &QPushButton::clicked, this, [this] { mode(Media); });
    shelf->addWidget(viewGallery);
    recentLayout->addLayout(shelf);
    emptyFilmstrip = textLabel(tr("No captures yet"), recent, true);
    recentLayout->addWidget(emptyFilmstrip);
    recentLayout->addWidget(gallery->recent());
    const auto setFilmMotion = [this] { gallery->setProperty("filmstripMotion", this->theme.animation(220)); };
    setFilmMotion();
    connect(&theme, &DmonTheme::changed, this, setFilmMotion);
    centreColumn->addWidget(recent);

    capturePanel = card(stage);
    capturePanel->setObjectName("captureControlsPanel");
    capturePanel->setProperty("kind", "inspector");
    auto *panel = new QVBoxLayout(capturePanel);
    panel->setSpacing(7);
    panel->setContentsMargins(14, 10, 14, 10);
    auto *inspectorHeader = new QHBoxLayout;
    inspectorHeader->addWidget(heading(tr("Camera controls"), capturePanel, "section"), 1);
    closeControls = button(tr("Close controls"), "close");
    closeControls->setText({});
    closeControls->setProperty("kind", "quiet");
    connect(closeControls, &QPushButton::clicked, this, [this] { compactControls->setChecked(false); });
    inspectorHeader->addWidget(closeControls);
    panel->addLayout(inspectorHeader);
    controls(panel);
    devicePicker = new QWidget(rightDeck);
    auto *deviceLayout = new QVBoxLayout(devicePicker);
    deviceLayout->setContentsMargins(0, 0, 0, 0);
    auto *deviceTitle = new QHBoxLayout;
    auto *cameraBadge = textLabel({}, devicePicker);
    const auto setCameraBadge = [this, cameraBadge] {
        cameraBadge->setPixmap(cameraIcon("camera-photo", this->theme.color("accent")).pixmap(22, 22));
    };
    setCameraBadge();
    connect(&theme, &DmonTheme::changed, this, setCameraBadge);
    deviceTitle->addWidget(cameraBadge);
    deviceTitle->addWidget(heading(tr("Camera"), devicePicker, "section"), 1);
    deviceLayout->addLayout(deviceTitle);
    wideDevice = new QComboBox(devicePicker);
    wideDevice->setAccessibleName(tr("Active camera"));
    wideDevice->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    wideDevice->setMinimumContentsLength(10);
    wideDevice->setMinimumHeight(38);
    deviceLayout->addWidget(wideDevice);
    const auto syncDeviceMenu = [this] {
        const QSignalBlocker blocker(wideDevice);
        wideDevice->clear();
        for (int i = 0; i < devices->count(); ++i)
            wideDevice->addItem(devices->itemText(i), devices->itemData(i));
        wideDevice->setCurrentIndex(devices->currentIndex());
        wideDevice->setEnabled(devices->isEnabled());
        wideDevice->setPlaceholderText(tr("No camera connected"));
    };
    connect(devices->model(), &QAbstractItemModel::rowsInserted, wideDevice, syncDeviceMenu);
    connect(devices->model(), &QAbstractItemModel::rowsRemoved, wideDevice, syncDeviceMenu);
    connect(devices, &QComboBox::currentIndexChanged, wideDevice, syncDeviceMenu);

    connect(wideDevice, &QComboBox::activated, devices, [this](int row) {
        devices->setCurrentIndex(row);
        emit devices->activated(row);
    });
    rightLayout->addWidget(devicePicker);
    quickControls = new QWidget(rightDeck);
    auto *tiles = new QHBoxLayout(quickControls);
    tiles->setContentsMargins(0, 0, 0, 0);
    tiles->setSpacing(6);
    const auto tile = [this, tiles](const QString &accessible, const QString &icon) {
        auto *control = new QToolButton(quickControls);
        control->setAccessibleName(accessible);
        control->setProperty("kind", "squareAction");
        control->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
        control->setToolButtonStyle(Qt::ToolButtonTextUnderIcon);
        control->setIconSize(QSize(23, 23));
        control->setMinimumHeight(64);
        const auto setIcon = [this, control, icon] { control->setIcon(cameraIcon(icon, this->theme.color("fg"))); };
        setIcon();
        connect(&this->theme, &DmonTheme::changed, control, setIcon);
        tiles->addWidget(control, 1);
        return control;
    };
    timerTile = tile(tr("Capture timer"), "timer");
    aspectTile = tile(tr("Photo aspect ratio"), "aspect");
    gridTile = tile(tr("Composition grid"), "composition-grid");
    gridTile->setCheckable(true);
    connect(gridTile, &QToolButton::clicked, grid, &QAbstractButton::setChecked);
    connect(grid, &QAbstractButton::toggled, this, &Window::updateQuickControls);
    const auto connectChoice = [this](QToolButton *tile, QComboBox *source) {
        auto *menu = new QMenu(tile);
        tile->setMenu(menu);
        tile->setPopupMode(QToolButton::InstantPopup);
        connect(menu, &QMenu::aboutToShow, tile, [menu, source] {
            menu->clear();
            for (int i = 0; i < source->count(); ++i) {
                auto *action = menu->addAction(source->itemText(i));
                action->setCheckable(true);
                action->setChecked(i == source->currentIndex());
                connect(action, &QAction::triggered, source, [source, i] {
                    source->setCurrentIndex(i);
                    emit source->activated(i);
                });
            }
        });
        connect(source, &QComboBox::currentIndexChanged, this, &Window::updateQuickControls);
    };
    connectChoice(resolutionBadge, formats);
    connectChoice(fpsBadge, frameRates);
    connect(mirrorBadge, &QToolButton::toggled, mirror, &QAbstractButton::setChecked);
    connect(mirror, &QAbstractButton::toggled, mirrorBadge, &QToolButton::setChecked);
    mirrorBadge->setChecked(mirror->isChecked());
    connectChoice(timerTile, timer);
    connectChoice(aspectTile, aspect);
    rightLayout->addWidget(quickControls);
    filterPanel = card(rightDeck);
    filterPanel->setProperty("kind", "filterPanel");
    auto *effects = new QVBoxLayout(filterPanel);
    effects->setContentsMargins(10, 8, 10, 8);
    effects->setSpacing(8);
    effects->addWidget(heading(tr("Photo filters"), filterPanel, "section"));
    auto *presetScroller = new QScrollArea(filterPanel);
    presetScroller->setFrameShape(QFrame::NoFrame);
    presetScroller->setWidgetResizable(true);
    presetScroller->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    presetScroller->setFixedHeight(47);
    auto *presetRow = new QWidget(presetScroller);
    auto *presets = new QHBoxLayout(presetRow);
    presets->setContentsMargins(0, 0, 0, 0);
    presets->setSpacing(6);
    for (const auto &[label, index] : QList<QPair<QString, int>>{
             {tr("Original"), 0}, {tr("Low light"), 2}, {tr("Sharpen"), 4}, {tr("Warm"), 5}, {tr("Monochrome"), 6}}) {
        auto *preset = button(label);
        preset->setProperty("kind", "preset");
        preset->setProperty("filterIndex", index);
        preset->setCheckable(true);
        connect(preset, &QPushButton::clicked, this, [this, index] {
            filter->setCurrentIndex(index);
            updateQuickControls();
        });
        quickFilters << preset;
        presets->addWidget(preset, 1);
    }
    presetScroller->setWidget(presetRow);
    effects->addWidget(presetScroller);
    rightLayout->addWidget(filterPanel);
    connect(filter, &QComboBox::currentIndexChanged, this, &Window::updateQuickControls);
    rightLayout->addStretch();
    stage->attachInspector(capturePanel, standbyLayout);
    capturePanel->hide();
    connect(compactControls, &QPushButton::toggled, this, [this] { applyLayout(); });
    pages->addWidget(cameraPage);
    pages->addWidget(gallery);
    settingsPage = new QWidget(pages);
    auto *settingsLayout = new QVBoxLayout(settingsPage);
    settingsLayout->setContentsMargins(8, 8, 8, 0);
    settingsLayout->setSpacing(14);
    settingsLayout->addWidget(heading(tr("Settings"), settingsPage, "pageTitle"));
    preferences(settingsLayout);
    pages->addWidget(settingsPage);
    feedback = textLabel({}, this);
    feedback->setWordWrap(true);
    feedback->setProperty("kind", "statusBanner");
    feedback->hide();
    root->addWidget(feedback);
    connect(power, &QPushButton::clicked, this, &Window::toggleCamera);
    connect(startCamera, &QPushButton::clicked, this, &Window::toggleCamera);
    connect(gallery, &Gallery::status, this, &Window::status);
    camera.setPreview(view->sink());
    connect(&camera, &Camera::stateChanged, this, &Window::updateState);
    connect(&camera, &Camera::audioLevel, audioMeter, &QProgressBar::setValue);
    connect(&camera, &Camera::devicesChanged, this, &Window::refreshDevices);
    connect(&camera, &Camera::microphonesChanged, this, &Window::refreshMic);
    connect(&camera, &Camera::photoReady, this, &Window::captureFrame);
    connect(&camera, &Camera::saved, this, &Window::added);
    connect(&camera, &Camera::frameArrived, this, &Window::frame);
    connect(&camera, &Camera::error, this, [this](const QString &message) {
        burstRemaining = 0;
        if (!camera.active()) { wanted = false; cameraFailure = message; }
        status(message, true);
        updateState();
    });
    connect(&selfTimer, &QTimer::timeout, this, [this] {
        if (--countdown > 0) status(tr("Capturing in %1 s").arg(countdown));
        else { selfTimer.stop(); snap(); }
        updateState();
    });
    selfTimer.setInterval(1000);
    const auto updateStorage = [this] {
        QStorageInfo disk(directory(current == Video ? Video : current == Document ? Document : Photo));
        if (!disk.isValid()) disk = QStorageInfo(QDir::homePath());
        const auto freeSpace = disk.isReady() ? tr("%1 free").arg(QLocale().formattedDataSize(disk.bytesAvailable())) : tr("Storage unavailable");
        storageBadge->setText(freeSpace);
        storageBadge->setVisible(wideDeck && current <= Barcode);
        storage->setText(freeSpace);
    };
    connect(&storageTimer, &QTimer::timeout, this, updateStorage);
    updateStorage();
    storageTimer.start(3500);
    analysisTime.start();
    refreshDevices();
    refreshMic();
    rebuildShortcuts();
    mode(Mode(qBound(0, prefs.value("defaultMode", 0).toInt(), 4)));
    if (prefs.value("startup", false).toBool()) {
        wanted = true;
        QTimer::singleShot(0, this, [this] { camera.enable(true); });
    }
    gallery->refresh();
    updateState();
}

void Window::controls(QVBoxLayout *layout)
{
    controlTabs = new QTabWidget(capturePanel);
    controlTabs->setDocumentMode(true);
    controlTabs->tabBar()->setDrawBase(false);
    controlTabs->setUsesScrollButtons(false);
    controlTabs->tabBar()->setElideMode(Qt::ElideNone);
    layout->addWidget(controlTabs, 1);
    const auto page = [this](const QString &title) {
        auto *scroll = new QScrollArea(controlTabs);
        scroll->setFrameShape(QFrame::NoFrame);
        scroll->setWidgetResizable(true);
        scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        auto *content = new QWidget(scroll);
        auto *column = new QVBoxLayout(content);
        column->setContentsMargins(3, 12, 3, 4);
        column->setSpacing(8);
        scroll->setWidget(content);
        controlTabs->addTab(scroll, title);
        return column;
    };
    auto *controlsLayout = page(tr("Capture"));
    auto *deviceColumn = page(tr("Camera"));
    auto *viewColumn = page(tr("View"));
    auto *adjustColumn = page(tr("Adjust"));
    const auto formFor = [](QVBoxLayout *column) {
        auto *form = new QFormLayout;
        form->setRowWrapPolicy(QFormLayout::WrapLongRows);
        form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
        form->setVerticalSpacing(8);
        column->addLayout(form);
        return form;
    };
    deviceForm = formFor(deviceColumn);
    auto *form = deviceForm;
    auto *preview = formFor(viewColumn);
    auto *adjust = formFor(adjustColumn);
    devices = combo(form, tr("Camera"), {});
    devices->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    devices->setMinimumContentsLength(10);
    formats = combo(form, tr("Resolution"), {});
    frameRates = combo(form, tr("Frame rate cap"), {});
    grid = new QCheckBox(tr("Composition grid"), this);
    mirror = new QCheckBox(tr("Mirror preview"), this);
    fill = new QCheckBox(tr("Fill preview"), this);
    for (auto *toggle : {grid, mirror, fill}) {
        toggle->setCheckable(true);
        preview->addRow(toggle);
        connect(toggle, &QAbstractButton::toggled, this, [this] {
            view->grid = grid->isChecked();
            view->mirror = mirror->isChecked();
            view->fill = fill->isChecked();
            prefs.setValue("grid", view->grid);
            prefs.setValue("mirror", view->mirror);
            prefs.setValue("fillPreview", view->fill);
            view->layoutVideo();
        });
    }
    const bool fillPreview = prefs.value("fillPreview", true).toBool();
    const bool mirrorPreview = prefs.value("mirror", false).toBool();
    grid->setChecked(prefs.value("grid", false).toBool());
    mirror->setChecked(mirrorPreview);
    fill->setChecked(fillPreview);
    auto *framing = new QCheckBox(tr("Framing guides"), this);
    framing->setChecked(prefs.value("framingGuides", true).toBool());
    view->framing = framing->isChecked();
    preview->addRow(framing);
    connect(framing, &QCheckBox::toggled, this, [this](bool checked) {
        view->framing = checked;
        prefs.setValue("framingGuides", checked);
        view->viewport()->update();
    });
    histogram = new QCheckBox(tr("Luminance histogram"), this);
    histogram->setCheckable(true);
    preview->addRow(histogram);
    connect(histogram, &QAbstractButton::toggled, this, [this](bool checked) {
        ++analysisRevision;
        if (!checked) { view->histogram.clear(); view->viewport()->update(); }
    });
    rotation = combo(preview, tr("Preview rotation"), {"0°", "90°", "180°", "270°"});
    connect(rotation, &QComboBox::currentIndexChanged, this, [this](int index) {
        view->rotation = index * 90;
        view->layoutVideo();
    });
    focus = spin(form, tr("Manual focus (%)"), 0, 100, 50);
    exposure = spin(form, tr("Exposure EV × 10"), -30, 30, 0);
    white = spin(form, tr("White balance (K)"), 0, 10000, 0);
    white->setSingleStep(100);
    white->setSpecialValueText(tr("Auto"));
    hardwareZoom = spin(form, tr("Camera zoom (%)"), 100, 400, 100);
    connect(focus, &QSpinBox::valueChanged, this, [this](int value) {
        camera.device()->setFocusMode(QCamera::FocusModeManual);
        camera.device()->setFocusDistance(value / 100.0);
    });
    connect(exposure, &QSpinBox::valueChanged, this, [this](int value) { camera.device()->setExposureCompensation(value / 10.0); });
    connect(white, &QSpinBox::valueChanged, this, [this](int value) {
        camera.device()->setWhiteBalanceMode(value ? QCamera::WhiteBalanceManual : QCamera::WhiteBalanceAuto);
        if (value) camera.device()->setColorTemperature(value);
    });
    connect(hardwareZoom, &QSpinBox::valueChanged, this, [this](int value) { camera.device()->setZoomFactor(value / 100.0); });
    const QList<QPair<V4L2Controls::Control, QString>> adjustments{
        {V4L2Controls::Control::Brightness, tr("Camera brightness")},
        {V4L2Controls::Control::Contrast, tr("Camera contrast")},
        {V4L2Controls::Control::Saturation, tr("Camera saturation")}};
    for (const auto &[control, title] : adjustments) {
        auto *field = adjustment(form, title, 0, 100, 0);
        field->setProperty("hardwareControl", static_cast<int>(control));
        v4lControls << field;
        connect(field->editor(), &QSpinBox::valueChanged, this, [this, control](int value) {
            QString error;
            if (!V4L2Controls::write(camera.device()->cameraDevice().id(), control, value, &error)) {
                status(error, true);
                updateHardware();
            }
        });
    }

    photoControls = new QWidget(this);
    auto *still = new QFormLayout(photoControls);
    still->setRowWrapPolicy(QFormLayout::DontWrapRows);
    still->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    still->setContentsMargins(0, 0, 0, 0);
    still->setVerticalSpacing(5);
    QStringList imageFormats{"JPEG", "PNG"};
    if (QImageWriter::supportedImageFormats().contains("webp")) imageFormats.append("WebP");
    imageFormat = combo(still, tr("Format"), imageFormats);
    imageFormat->setCurrentText(prefs.value("imageFormat", "JPEG").toString());
    jpegQuality = spin(still, tr("Quality"), 1, 100, prefs.value("imageQuality", 95).toInt());
    aspect = combo(still, tr("Aspect ratio"), {tr("Native"), "4:3", "16:9", "1:1", "3:2"});
    timer = combo(still, tr("Timer"), {tr("Off"), tr("3 seconds"), tr("5 seconds"), tr("10 seconds")});
    timer->setCurrentIndex(prefs.value("timer", 0).toInt());
    burst = spin(still, tr("Burst"), 1, 10, 1);
    digitalZoom = adjustment(adjust, tr("Digital zoom (%)"), 100, 300, 100);
    filter = combo(adjust, tr("Filter"), {tr("None"), "Auto exposure", "Low light", "Denoise", "Sharpen", "Warm", "Monochrome"});
    brightness = adjustment(adjust, tr("Brightness"), -100, 100, 0);
    contrast = adjustment(adjust, tr("Contrast"), -100, 100, 0);
    saturation = adjustment(adjust, tr("Saturation"), -100, 100, 0);
    intensity = adjustment(adjust, tr("Intensity (%)"), 0, 100, 100);
    controlsLayout->addWidget(photoControls);
    portraitControls = new QWidget(this);
    auto *portrait = new QFormLayout(portraitControls);
    portrait->setContentsMargins(0, 4, 0, 0);
    portrait->setRowWrapPolicy(QFormLayout::WrapLongRows);
    portraitBlur = spin(portrait, tr("Background blur"), 0, 100, 0);
    portraitForeground = spin(portrait, tr("Foreground light"), 0, 100, 0);
    auto *replaceBackground = button(tr("Choose background…"), "image-x-generic");
    auto *clearBackground = button(tr("Clear background"));
    portraitCompare = button(tr("Compare last portrait"));
    portraitCompare->setEnabled(false);
    portrait->addRow(replaceBackground);
    portrait->addRow(clearBackground);
    portrait->addRow(portraitCompare);
    connect(replaceBackground, &QPushButton::clicked, this, [this] {
        const auto source = QFileDialog::getOpenFileName(this, tr("Choose a local background"), {},
            tr("Images (*.jpg *.jpeg *.png *.webp)"));
        if (source.isEmpty()) return;
        QImageReader reader(source);
        reader.setAutoTransform(true);
        const auto size = reader.size();
        if (size.isValid() && (size.width() > 2400 || size.height() > 2400))
            reader.setScaledSize(size.scaled(2400, 2400, Qt::KeepAspectRatio));
        const auto replacement = reader.read();
        if (replacement.isNull()) status(reader.errorString(), true);
        else { portraitBackground = replacement; status(tr("Portrait background selected")); }
    });
    connect(clearBackground, &QPushButton::clicked, this, [this] { portraitBackground = {}; status(tr("Portrait background cleared")); });
    connect(portraitCompare, &QPushButton::clicked, this, &Window::comparePortrait);
    adjustColumn->addWidget(portraitControls);
    connect(imageFormat, &QComboBox::currentTextChanged, this, [this](const QString &format) { prefs.setValue("imageFormat", format); });
    connect(jpegQuality, &QSpinBox::valueChanged, this, [this](int value) { prefs.setValue("imageQuality", value); });
    connect(timer, &QComboBox::currentIndexChanged, this, [this](int value) { prefs.setValue("timer", value); });
    connect(aspect, &QComboBox::currentIndexChanged, this, [this](int value) {
        static constexpr qreal ratios[] = {0, 4.0 / 3, 16.0 / 9, 1, 3.0 / 2};
        view->aspect = ratios[qMax(0, value)];
        view->viewport()->update();
    });
    videoControls = new QWidget(this);
    auto *record = new QFormLayout(videoControls);
    record->setRowWrapPolicy(QFormLayout::WrapLongRows);
    mics = combo(record, tr("Microphone"), {});
    mics->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    mics->setMinimumContentsLength(10);
    encoders = combo(record, tr("Video encoding"), {});
    quality = combo(record, tr("Video quality"), {tr("Very low"), tr("Low"), tr("Normal"), tr("High"), tr("Very high")});
    quality->setCurrentIndex(prefs.value("videoQuality", 3).toInt());
    bitrate = spin(record, tr("Video bitrate (kbps)"), 0, 100000, prefs.value("bitrate", 0).toInt());
    bitrate->setSpecialValueText(tr("Automatic"));
    bitrate->setSingleStep(500);
    mute = new QCheckBox(tr("Mute microphone"), this);
    mute->setCheckable(true);
    record->addRow(mute);
    audioMeter = new QProgressBar(this);
    audioMeter->setAccessibleName(tr("Microphone level"));
    audioMeter->setRange(0, 100);
    audioMeter->setValue(0);
    audioMeter->setTextVisible(false);
    record->addRow(audioMeter);
    connect(mute, &QAbstractButton::toggled, &camera, &Camera::mute);
    connect(mute, &QAbstractButton::toggled, this, &Window::updateState);
    connect(mics, &QComboBox::currentIndexChanged, this, [this] {
        prefs.setValue("microphone", mics->currentData().toByteArray());
        refreshEncodings();
    });
    connect(encoders, &QComboBox::activated, this, [this] { prefs.setValue("encoding", encoders->currentText()); });
    connect(quality, &QComboBox::currentIndexChanged, this, [this](int i) { prefs.setValue("videoQuality", i); });
    connect(bitrate, &QSpinBox::valueChanged, this, [this](int value) { prefs.setValue("bitrate", value); });
    controlsLayout->addWidget(videoControls);

    docControls = new QWidget(this);
    auto *documents = new QVBoxLayout(docControls);
    documents->addWidget(textLabel(tr("Scanned pages"), this));
    documentPages = new QListWidget(this);
    documentPages->setAccessibleName(tr("Scanned pages"));
    documentPages->setMaximumHeight(145);
    documents->addWidget(documentPages);
    auto *pageActions = new QHBoxLayout;
    auto *up = button(tr("Up"));
    auto *down = button(tr("Down"));
    auto *remove = button(tr("Remove"));
    for (auto *b : {up, down, remove}) pageActions->addWidget(b);
    documents->addLayout(pageActions);
    const auto move = [this](int delta) {
        const int from = documentPages->currentRow(), to = from + delta;
        if (from < 0 || to < 0 || to >= scans.size()) return;
        scans.move(from, to);
        auto *item = documentPages->takeItem(from);
        documentPages->insertItem(to, item);
        documentPages->setCurrentRow(to);
    };
    connect(up, &QPushButton::clicked, this, [=] { move(-1); });
    connect(down, &QPushButton::clicked, this, [=] { move(1); });
    connect(remove, &QPushButton::clicked, this, [this] {
        const int row = documentPages->currentRow();
        if (row < 0) return;
        scans.remove(row);
        delete documentPages->takeItem(row);
    });
    auto *pdf = button(tr("Export PDF"), "application-pdf");
    auto *png = button(tr("Export page"));
    documents->addWidget(pdf);
    documents->addWidget(png);
    connect(pdf, &QPushButton::clicked, this, [this] { exportPages(true); });
    connect(png, &QPushButton::clicked, this, [this] { exportPages(false); });
    auto *ocr = button(tr("Recognize page text"), "text-x-generic");
    ocr->setVisible(!QStandardPaths::findExecutable("tesseract").isEmpty());
    connect(ocr, &QPushButton::clicked, this, &Window::recognizePage);
    documents->addWidget(ocr);
    controlsLayout->addWidget(docControls);

    qrControls = new QWidget(this);
    auto *codes = new QVBoxLayout(qrControls);
    codes->addWidget(textLabel(tr("Scan history"), this));
    history = new QListWidget(this);
    history->setAccessibleName(tr("Decoded QR and barcode history"));
    history->setMaximumHeight(165);
    codes->addWidget(history);
    decodedContent = new QPlainTextEdit(this);
    decodedContent->setAccessibleName(tr("Decoded content"));
    decodedContent->setReadOnly(true);
    decodedContent->setMaximumHeight(120);
    codes->addWidget(decodedContent);
    auto *copy = button(tr("Copy result"), "edit-copy");
    openLink = button(tr("Open link"), "web-browser");
    openLink->setEnabled(false);
    codes->addWidget(copy);
    codes->addWidget(openLink);
    connect(copy, &QPushButton::clicked, this, [this] {
        if (auto *item = history->currentItem()) QApplication::clipboard()->setText(item->text());
    });
    const auto selectedUrl = [this] {
        if (!history->currentItem()) return QUrl();
        const QUrl url(history->currentItem()->text(), QUrl::StrictMode);
        if (!url.isValid() || (url.scheme() != "https" && url.scheme() != "http") || url.host().isEmpty() ||
            !url.userInfo().isEmpty()) return QUrl();
        return url;
    };
    connect(history, &QListWidget::currentItemChanged, this, [=, this](QListWidgetItem *item) {
        decodedContent->setPlainText(item ? item->text() : QString());
        openLink->setEnabled(!selectedUrl().isEmpty());
    });
    connect(openLink, &QPushButton::clicked, this, [=, this] {
        const auto url = selectedUrl();
        if (url.isEmpty()) return;
        QMessageBox prompt(QMessageBox::Question, tr("Open scanned link?"), url.toString(QUrl::FullyEncoded),
                           QMessageBox::Yes | QMessageBox::No, this);
        prompt.setTextFormat(Qt::PlainText);
        prompt.setDefaultButton(QMessageBox::No);
        if (prompt.exec() == QMessageBox::Yes) QDesktopServices::openUrl(url);
    });
    controlsLayout->addWidget(qrControls);
    controlsLayout->addStretch();
    deviceColumn->addStretch();
    viewColumn->addStretch();
    adjustColumn->addStretch();
    connect(devices, &QComboBox::activated, this, [this](int row) {
        if (row < 0 || row >= available.size()) return;
        prefs.setValue("camera", available[row].id());
        camera.select(available[row]);
        refreshFormats();
        updateHardware();
    });
    connect(formats, &QComboBox::activated, this, [this](int row) {
        if (row >= 0 && row < supportedFormats.size()) {
            const auto f = supportedFormats[row];
            prefs.setValue("formatWidth", f.resolution().width());
            prefs.setValue("formatHeight", f.resolution().height());
            prefs.setValue("formatFps", f.maxFrameRate());
            camera.selectFormat(f);
            refreshFormats();
        } else {
            prefs.remove("formatWidth");
            prefs.remove("formatHeight");
            prefs.remove("formatFps");
            camera.selectFormat({});
            refreshFormats();
        }
    });
    connect(frameRates, &QComboBox::activated, this, [this] { prefs.setValue("fps", frameRates->currentData().toDouble()); updateState(); });
}

void Window::preferences(QVBoxLayout *layout)
{
    auto *tabs = new QTabWidget(settingsPage);
    tabs->setDocumentMode(true);
    tabs->tabBar()->setDrawBase(false);
    layout->addWidget(tabs, 1);
    const auto group = [this](QVBoxLayout *stack, const QString &title) {
        auto *panel = card(settingsPage);
        panel->setProperty("kind", "settingsGroup");
        auto *column = new QVBoxLayout(panel);
        column->setContentsMargins(18, 13, 18, 13);
        column->setSpacing(12);
        column->addWidget(heading(title, panel, "section"));
        auto *form = new QFormLayout;
        form->setFieldGrowthPolicy(QFormLayout::ExpandingFieldsGrow);
        form->setRowWrapPolicy(QFormLayout::WrapLongRows);
        form->setFormAlignment(Qt::AlignTop | Qt::AlignLeft);
        form->setVerticalSpacing(13);
        form->setHorizontalSpacing(18);
        column->addLayout(form);
        stack->insertWidget(stack->count() - 1, panel);
        return form;
    };
    const auto section = [tabs](const QString &title) {
        auto *scroll = new QScrollArea(tabs);
        scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
        scroll->setWidgetResizable(true);
        scroll->setFrameShape(QFrame::NoFrame);
        auto *container = new QWidget(scroll);
        auto *row = new QHBoxLayout(container);
        row->setContentsMargins(12, 14, 12, 12);
        auto *settings = new QWidget(container);
        settings->setMaximumWidth(760);
        auto *stack = new QVBoxLayout(settings);
        stack->setContentsMargins(0, 0, 0, 0);
        stack->setSpacing(12);
        stack->addStretch();
        row->addStretch();
        row->addWidget(settings, 25);
        row->addStretch();
        scroll->setWidget(container);
        tabs->addTab(scroll, title);
        return stack;
    };
    auto *general = section(tr("General"));
    auto *form = group(general, tr("Startup and privacy"));
    defaultMode = combo(form, tr("Startup mode"), {tr("Photo"), tr("Video"), tr("Portrait"), tr("Document Scan"), tr("QR Scanner")});
    defaultMode->setCurrentIndex(prefs.value("defaultMode", 0).toInt());
    connect(defaultMode, &QComboBox::currentIndexChanged, this, [this](int value) { prefs.setValue("defaultMode", value); });
    const auto flag = [this](QFormLayout *form, const QString &label, const QString &key, bool fallback) {
        auto *control = new PreferenceSwitch(theme, this);
        control->setAccessibleName(label);
        control->setChecked(prefs.value(key, fallback).toBool());
        auto *row = new QHBoxLayout;
        row->addStretch();
        row->addWidget(control);
        form->addRow(label, row);
        connect(control, &QCheckBox::toggled, this, [this, key](bool checked) { prefs.setValue(key, checked); });
    };
    flag(form, tr("Start the camera when the app opens"), "startup", false);
    flag(form, tr("Suspend preview when minimized"), "suspend", true);
    form = group(general, tr("Captures"));
    flag(form, tr("Notify when a capture is saved"), "notifications", true);
    flag(form, tr("Mirror saved photos"), "saveMirror", false);
    flag(form, tr("Use hardware video encoding"), "hardwareEncoding", true);
    if (auto *label = qobject_cast<QLabel *>(form->itemAt(form->rowCount() - 1, QFormLayout::LabelRole)->widget()))
        label->setToolTip(tr("Applies on next launch"));
    form = group(section(tr("Appearance")), tr("Desktop appearance"));
    auto *density = combo(form, tr("Interface density"), {tr("Comfortable"), tr("Compact")});
    density->setCurrentIndex(prefs.value("compactDensity", false).toBool() ? 1 : 0);
    connect(density, &QComboBox::currentIndexChanged, this, [this](int value) {
        prefs.setValue("compactDensity", value == 1);
        applyLayout();
    });
    auto *themeName = textLabel(theme.name(), this);
    form->addRow(tr("Dmon desktop theme"), themeName);
    connect(&theme, &DmonTheme::changed, themeName, [this, themeName] { themeName->setText(theme.name()); });
    form = group(section(tr("Storage")), tr("Save locations"));
    for (const auto &[location, label, key] : QList<std::tuple<Mode, QString, QString>>{
             {Photo, tr("Photo folder"), "photoDir"}, {Video, tr("Video folder"), "videoDir"}, {Document, tr("Document folder"), "documentDir"}}) {
        auto *folder = button(directory(location), "folder");
        folder->setAccessibleName(label);
        form->addRow(label, folder);
        connect(folder, &QPushButton::clicked, this, [=, this] {
            const auto selected = QFileDialog::getExistingDirectory(this, label, directory(location));
            if (selected.isEmpty()) return;
            prefs.setValue(key, QDir::cleanPath(selected));
            folder->setText(selected);
            gallery->refresh();
        });
    }
    auto *pattern = new QLineEdit(prefs.value("datePattern", "yyyyMMdd-HHmmss").toString(), this);
    pattern->setMaxLength(64);
    form->addRow(tr("Filename date pattern"), pattern);
    connect(pattern, &QLineEdit::editingFinished, this, [this, pattern] { prefs.setValue("datePattern", pattern->text()); });
    form = group(section(tr("Shortcuts")), tr("Keyboard shortcuts"));
    const QStringList labels{tr("Capture"), tr("Record or stop"), tr("Photo mode"), tr("Video mode"), tr("Document scan"),
        tr("Gallery"), tr("Mute microphone"), tr("Fullscreen"), tr("Settings")};
    const QStringList defaults{"Space", "R", "P", "V", "S", "G", "M", "F11", "Ctrl+,"};
    for (qsizetype i = 0; i < labels.size(); ++i) {
        auto *input = new QLineEdit(prefs.value(QString("key/%1").arg(i), defaults[i]).toString(), this);
        shortcutEditors << input;
        form->addRow(labels[i], input);
        connect(input, &QLineEdit::editingFinished, this, [=, this] {
            const auto sequence = QKeySequence::fromString(input->text());
            const auto key = QString("key/%1").arg(i);
            for (qsizetype other = 0; other < shortcutEditors.size(); ++other) {
                if (i != other && !sequence.isEmpty() && sequence == QKeySequence::fromString(shortcutEditors[other]->text())) {
                    status(tr("That shortcut is already assigned."), true);
                    input->setText(prefs.value(key, defaults[i]).toString());
                    return;
                }
            }
            prefs.setValue(key, sequence.toString());
            rebuildShortcuts();
        });
    }
}

void Window::rebuildShortcuts()
{
    qDeleteAll(shortcuts);
    shortcuts.clear();
    const QList<std::function<void()>> actions{
        [this] { if (current != Video && current <= Document) capture(); },
        [this] { if (current == Video) capture(); },
        [this] { mode(Photo); }, [this] { mode(Video); }, [this] { mode(Document); },
        [this] { mode(Media); }, [this] { if (current == Video) mute->toggle(); },
        [this] { fullscreen(); }, [this] { mode(Settings); }};
    for (qsizetype i = 0; i < actions.size(); ++i) {
        const auto key = QKeySequence::fromString(shortcutEditors[i]->text());
        if (key.isEmpty()) continue;
        auto *shortcut = new QShortcut(key, this);
        shortcut->setAutoRepeat(false);
        connect(shortcut, &QShortcut::activated, this, [action = actions[i], key] {
            if (qobject_cast<QLineEdit *>(QApplication::focusWidget()) && key[0].keyboardModifiers() == Qt::NoModifier) return;
            action();
        });
        shortcuts << shortcut;
    }
    auto *escape = new QShortcut(QKeySequence(Qt::Key_Escape), this);
    connect(escape, &QShortcut::activated, this, [this] {
        if (isFullScreen()) fullscreen();
        else if (selfTimer.isActive()) capture();
        else if (compactControls->isChecked()) compactControls->setChecked(false);
    });
    shortcuts << escape;
}

bool Window::withAudio() const
{
    return mics->currentIndex() > 0 && mics->currentIndex() <= audioInputs.size();
}

void Window::refreshDevices()
{
    const QSignalBlocker block(devices);
    available = camera.cameras();
    devices->clear();
    const auto saved = prefs.value("camera").toByteArray();
    const auto active = camera.device()->cameraDevice().id();
    int selected = -1;
    for (qsizetype i = 0; i < available.size(); ++i) {
        devices->addItem(available[i].description(), available[i].id());
        if (available[i].id() == (saved.isEmpty() ? active : saved)) selected = i;
    }
    if (selected < 0 && !available.isEmpty()) selected = 0;
    if (selected >= 0) {
        devices->setCurrentIndex(selected);
        camera.select(available[selected]);
        const auto formats = available[selected].videoFormats();
        for (const auto &format : formats)
            if (format.resolution() == QSize(prefs.value("formatWidth").toInt(), prefs.value("formatHeight").toInt()) &&
                qAbs(format.maxFrameRate() - prefs.value("formatFps").toDouble()) < 0.1) {
                camera.selectFormat(format);
                break;
            }
    }
    refreshFormats();
    updateHardware();
    updateState();
}

void Window::refreshFormats()
{
    const QSignalBlocker a(formats), b(frameRates);
    formats->clear();
    frameRates->clear();
    supportedFormats = camera.device()->cameraDevice().videoFormats();
    std::sort(supportedFormats.begin(), supportedFormats.end(), [](const auto &first, const auto &second) {
        const auto a = first.resolution(), b = second.resolution();
        return std::pair(a.width() * a.height(), first.maxFrameRate()) >
               std::pair(b.width() * b.height(), second.maxFrameRate());
    });
    const auto active = camera.device()->cameraFormat();
    int selected = -1;
    for (qsizetype i = 0; i < supportedFormats.size(); ++i) {
        const auto &f = supportedFormats[i];
        if (f == active) selected = i;
        formats->addItem(tr("%1 × %2 · %3 fps · %4").arg(f.resolution().width()).arg(f.resolution().height())
             .arg(f.maxFrameRate(), 0, 'g', 4).arg(QVideoFrameFormat::pixelFormatToString(f.pixelFormat())));
    }
    formats->addItem(tr("Camera default"));
    formats->setCurrentIndex(selected < 0 ? formats->count() - 1 : selected);
    frameRates->addItem(tr("Camera default"), 0.0);
    if (!active.isNull()) {
        for (double fps : {15.0, 24.0, 25.0, 30.0, 50.0, 60.0, 120.0})
            if (fps <= active.maxFrameRate() + 0.05)
                frameRates->addItem(tr("%1 fps").arg(fps), fps);
    }
    frameRates->setCurrentIndex(qMax(0, frameRates->findData(prefs.value("fps", 0.0).toDouble())));
}

void Window::refreshMic()
{
    const QSignalBlocker block(mics);
    audioInputs = camera.microphones();
    mics->clear();
    mics->addItem(tr("No microphone"), QByteArray());
    for (const auto &input : audioInputs) mics->addItem(input.description(), input.id());
    const auto preferred = prefs.value("microphone", QMediaDevices::defaultAudioInput().id()).toByteArray();
    mics->setCurrentIndex(qMax(0, mics->findData(preferred)));
    refreshEncodings();
}

void Window::refreshEncodings()
{
    const QSignalBlocker block(encoders);
    supportedEncodings = Camera::encodings(withAudio());
    encoders->clear();
    for (const auto &encoding : supportedEncodings) encoders->addItem(encoding.label);
    encoders->setCurrentIndex(qMax(0, encoders->findText(prefs.value("encoding").toString())));
    updateState();
}

void Window::status(const QString &message, bool error)
{
    feedback->setText(message);
    feedback->setVisible(!message.isEmpty());
    feedback->setProperty("status", error ? "error" : "active");
    feedback->style()->unpolish(feedback);
    feedback->style()->polish(feedback);
}

void Window::updateState()
{
    if (!shutter) return;
    const bool ready = camera.active() && camera.hasFrame();
    const bool busy = camera.videoBusy() || camera.takingPhoto() || processing || selfTimer.isActive();
    const bool takingVideo = current == Video;
    const bool recording = camera.recording();
    const auto cameraName = available.isEmpty() ? QString() : camera.device()->cameraDevice().description();
    const auto shortName = cameraName.section(": ", 0, 0);
    const auto deviceSummary = ready && !recording ? tr("Camera active · %1").arg(shortName) : shortName;
    activity->setToolTip(cameraName);
    activity->setText(deviceSummary);
    activity->setVisible(!deviceSummary.isEmpty());
    view->message = ready ? QString() : wanted ? tr("Waiting for camera frames…") :
        available.isEmpty() ? tr("No compatible camera found") : tr("Start the camera to use the viewfinder");
    view->viewport()->update();
    const auto state = dmon_camera_standby(ready, wanted, !available.isEmpty(), !cameraFailure.isEmpty());
    standby->setVisible(state != StandbyState::Live);
    QString title = tr("Ready to capture");
    QString detail = tr("Start your camera to begin capturing photos and videos.");
    switch (state) {
    case StandbyState::Ready: break;
    case StandbyState::Starting:
        title = tr("Starting camera…");
        detail = tr("Waiting for the first frame from %1.").arg(shortName);
        break;
    case StandbyState::Unavailable:
        title = tr("No camera connected");
        detail = tr("Connect a compatible camera to begin.");
        break;
    case StandbyState::Failed:
        title = tr("Camera unavailable");
        detail = cameraFailure;
        break;
    case StandbyState::Live: cameraFailure.clear(); break;
    }
    standbyTitle->setText(title);
    standbyDescription->setText(detail);
    privacy->setVisible(state == StandbyState::Ready);
    const auto metrics = dmon_camera_layout(width(), height(), isFullScreen(),
                                            prefs.value("compactDensity", false).toBool(), ready);
    previewCard->setMaximumHeight(metrics.standbyMaximum);
    startCamera->setVisible(!wanted && !available.isEmpty());
    startCamera->setEnabled(current <= Barcode && !wanted && !available.isEmpty());
    power->setVisible(wanted && current <= Barcode && !recording && !camera.videoBusy());
    power->setAccessibleName(tr("Stop camera"));
    const auto shutterText = selfTimer.isActive() ? tr("Cancel · %1 s").arg(countdown) :
        recording ? tr("Stop recording") : takingVideo ? tr("Record") :
        current == Document ? tr("Scan page") : tr("Capture photo");
    shutter->setAccessibleName(shutterText);
    shutter->setToolTip(shutterText);
    static_cast<Shutter *>(shutter)->appearance(takingVideo, recording, selfTimer.isActive());
    captureHint->setText(recording || selfTimer.isActive() ? shutterText : processing ? tr("Processing capture…") : QString());
    captureHint->setVisible(!captureHint->text().isEmpty());
    captureModeSwitch->setVisible(wideDeck && !busy && (current == Photo || current == Video));
    captureModeSwitch->setEnabled(!busy);
    captureModeSwitch->setIcon(cameraIcon(takingVideo ? "camera-photo" : "camera-video", theme.color("accent")));
    captureModeSwitch->setAccessibleName(takingVideo ? tr("Switch to photo") : tr("Switch to video"));
    captureModeSwitch->setToolTip(captureModeSwitch->accessibleName());
    const QSize liveSize = view->sink()->videoSize();
    resolutionBadge->setText(ready && liveSize.isValid() ? tr("%1 × %2").arg(liveSize.width()).arg(liveSize.height()) : tr("Resolution"));
    resolutionBadge->setEnabled(!busy && !supportedFormats.isEmpty());
    resolutionBadge->setVisible(!isFullScreen() && width() >= 640);
    const double fps = frameRates->currentData().toDouble();
    fpsBadge->setText(fps > 0 ? tr("%1 fps").arg(fps) : tr("Frame rate"));
    fpsBadge->setEnabled(!camera.videoBusy() && frameRates->count() > 1);
    fpsBadge->setVisible(!isFullScreen() && takingVideo && width() >= 760);
    mirrorBadge->setVisible(!isFullScreen() && width() >= 780);
    micBadge->setText(!withAudio() || mute->isChecked() ? tr("Mic off") : recording ? tr("Mic active") : tr("Mic selected"));
    micBadge->setVisible(takingVideo && !isFullScreen() && width() >= 900);
    activity->setVisible(current <= Barcode && !deviceSummary.isEmpty());
    if (shutter->property("recording").toBool() != recording) {
        recordingTray->setToolTip(tr("Dmon Camera is recording"));
        if (recording && QSystemTrayIcon::isSystemTrayAvailable()) recordingTray->show();
        else recordingTray->hide();
        if (recording && prefs.value("notifications", true).toBool()) notifyCapture(tr("Video recording started"));
        shutter->setProperty("recording", recording);
        shutter->style()->unpolish(shutter);
        shutter->style()->polish(shutter);
    }
    shutter->setVisible(current != Barcode);
    shutter->setEnabled(recording || selfTimer.isActive() ||
        (ready && !busy && (!takingVideo || !supportedEncodings.isEmpty())));
    pause->setVisible(recording && camera.canPause());
    storage->setVisible(recording && !wideDeck && width() >= 850);
    audioMeter->setVisible(recording && withAudio() && !camera.paused());
    pause->setText(camera.paused() ? tr("Resume") : tr("Pause"));
    const auto seconds = camera.duration() / 1000;
    recordingLabel->setVisible(recording);
    recordingLabel->setText(recording ? (camera.paused() ? tr("Paused · ") : tr("Recording · ")) +
         QString("%1:%2").arg(seconds / 60, 2, 10, QChar('0')).arg(seconds % 60, 2, 10, QChar('0')) : QString());
    devices->setEnabled(!busy && !available.isEmpty());
    wideDevice->setEnabled(devices->isEnabled());
    {
        const QSignalBlocker blocker(wideDevice);
        wideDevice->setCurrentIndex(devices->currentIndex());
    }
    lastCapture->setEnabled(!busy);
    gallery->recent()->setEnabled(!busy);
    formats->setEnabled(!busy && !supportedFormats.isEmpty());
    mics->setEnabled(!camera.videoBusy());
    encoders->setEnabled(!camera.videoBusy());
    frameRates->setVisible(takingVideo);
    frameRates->setEnabled(!camera.videoBusy() && frameRates->count() > 1);
    const auto *device = camera.device();
    const auto features = device->supportedFeatures();
    if (ready && features.testFlag(QCamera::Feature::CustomFocusPoint))
        view->focusAt = [this](QPointF location) { camera.device()->setCustomFocusPoint(location); };
    else {
        view->focusAt = {};
        view->focusPoint = {-1, -1};
    }
    const auto visible = [this](QWidget *field, bool show) { deviceForm->setRowVisible(field, show); };
    visible(frameRates, takingVideo);
    visible(focus, ready && features.testFlag(QCamera::Feature::FocusDistance) && device->isFocusModeSupported(QCamera::FocusModeManual));
    visible(exposure, ready && features.testFlag(QCamera::Feature::ExposureCompensation));
    visible(white, ready && features.testFlag(QCamera::Feature::ColorTemperature));
    visible(hardwareZoom, ready && device->maximumZoomFactor() > device->minimumZoomFactor());
    if (!hardwareZoom->isHidden()) {
        const QSignalBlocker block(hardwareZoom);
        hardwareZoom->setRange(qRound(device->minimumZoomFactor() * 100), qRound(device->maximumZoomFactor() * 100));
        if (!hardwareZoom->hasFocus()) hardwareZoom->setValue(qRound(device->zoomFactor() * 100));
    }
    if (closing && !busy) QTimer::singleShot(0, this, &QWidget::close);
}

void Window::updateHardware()
{
    const auto id = camera.device()->cameraDevice().id();
    for (auto *field : std::as_const(v4lControls)) {
        const auto kind = static_cast<V4L2Controls::Control>(field->property("hardwareControl").toInt());
        const auto values = V4L2Controls::read(id, kind);
        deviceForm->setRowVisible(field, values.has_value());
        if (!values) continue;
        field->configure(values->minimum, values->maximum, values->step, values->current, values->defaultValue);
    }
}

void Window::mode(Mode next)
{
    if (next != current && (camera.videoBusy() || camera.takingPhoto() || processing || (burstRemaining && !selfTimer.isActive()))) {
        status(tr("Finish the current capture before changing mode."));
        for (qsizetype i = 0; i < nav.size(); ++i) nav[i]->setChecked(i == current);
        return;
    }
    if (selfTimer.isActive()) { selfTimer.stop(); burstRemaining = 0; }
    if (next != current) {
        ++analysisRevision;
        view->corners.clear();
    }
    const auto previous = current;
    current = next;
    if (current <= Barcode) lastCameraMode = current;
    headerMode->setText(nav[current]->property("label").toString());
    backToCamera->setVisible(current >= Media);
    if (current != previous && (current == Barcode || current == Document || current == Video || current == Portrait)) {
        controlTabs->setCurrentIndex(current == Portrait ? 3 : 0);
        compactControls->setChecked(true);
    } else if (previous != current && (previous == Barcode || previous == Document || previous == Video || previous == Portrait)) {
        compactControls->setChecked(false);
    }
    for (qsizetype i = 0; i < nav.size(); ++i) nav[i]->setChecked(i == current);
    pages->setCurrentWidget(current == Media ? static_cast<QWidget *>(gallery) : current == Settings ? settingsPage : cameraPage);
    if (current >= Media) {
        camera.enable(false);
        if (current == Media) gallery->refresh();
    } else if (wanted) camera.enable(true);
    const auto tools = dmon_camera_mode_tools(current);
    videoControls->setVisible(tools & VideoTools);
    photoControls->setVisible(tools & PhotoTools);
    docControls->setVisible(tools & ScanTools);
    qrControls->setVisible(tools & QrTools);
    portraitControls->setVisible(tools & PortraitTools);
    controlTabs->setTabVisible(3, current == Photo || current == Portrait);
    if (current == Portrait && previous != Portrait) controlTabs->setCurrentIndex(3);
    view->scanning = current == Document;
    updateQuickControls();
    view->aspect = current == Photo || current == Portrait ?
        QList<qreal>{0, 4.0 / 3, 16.0 / 9, 1, 3.0 / 2}.value(aspect->currentIndex()) : 0;
    if (current == Portrait) status(tr("Keep the subject near the centre when using portrait effects."));
    else { feedback->clear(); feedback->hide(); }
    applyLayout();
    updateState();
}

QString Window::directory(Mode section) const
{
    const auto kind = section == Video ? QStandardPaths::MoviesLocation :
                      section == Document ? QStandardPaths::DocumentsLocation : QStandardPaths::PicturesLocation;
    const auto key = section == Video ? "videoDir" : section == Document ? "documentDir" : "photoDir";
    return prefs.value(key, QStandardPaths::writableLocation(kind) + "/Dmon Camera").toString();
}

QString Window::path(Mode section, const QString &extension) const
{
    return Processing::storagePath(directory(section), prefs.value("datePattern", "yyyyMMdd-HHmmss").toString(), extension);
}

void Window::capture()
{
    if (camera.recording()) { camera.stop(); return; }
    if (!camera.active() || !camera.hasFrame() || camera.videoBusy() || camera.takingPhoto() || processing) return;
    if (selfTimer.isActive()) {
        selfTimer.stop();
        burstRemaining = 0;
        status(tr("Timer cancelled"));
        updateState();
        return;
    }
    if (current == Video) {
        const int index = encoders->currentIndex();
        if (index < 0 || index >= supportedEncodings.size()) { status(tr("No suitable video encoder found."), true); return; }
        const auto encoding = supportedEncodings[index];
        const auto mic = withAudio() ? audioInputs[mics->currentIndex() - 1] : QAudioDevice{};
        camera.record(path(Video, encoding.suffix), encoding, mic, mute->isChecked(), quality->currentIndex(),
                      bitrate->value() * 1000, frameRates->currentData().toDouble());
        return;
    }
    if (current > Document) return;
    burstRemaining = current == Document ? 1 : burst->value();
    countdown = current == Document ? 0 : QList<int>{0, 3, 5, 10}.value(timer->currentIndex());
    if (countdown) {
        status(tr("Capturing in %1 s").arg(countdown));
        selfTimer.start();
    } else snap();
    updateState();
}

void Window::snap()
{
    if (!camera.active() || !camera.hasFrame() || camera.videoBusy() || burstRemaining <= 0) return;
    --burstRemaining;
    static_cast<Shutter *>(shutter)->animateCapture();
    view->captureFeedback();
    if (current == Document) { camera.takePhoto(); return; }
    const auto format = imageFormat->currentText().toLower();
    photoTarget = path(Photo, format == "jpeg" ? "jpg" : format);
    if (photoTarget.isEmpty()) { burstRemaining = 0; status(tr("The photo folder is unavailable."), true); return; }
    options = {};
    options.aspect = view->aspect;
    options.mirror = prefs.value("saveMirror", false).toBool();
    options.brightness = brightness->value();
    options.contrast = contrast->value();
    options.saturation = saturation->value();
    options.intensity = intensity->value();
    options.zoom = digitalZoom->value();
    if (filter->currentIndex() > 0) options.filter = filter->currentText();
    if (current != Portrait && format == "jpeg" && !options.aspect && !options.mirror && !options.brightness &&
        !options.contrast && !options.saturation && options.zoom == 100 && options.filter.isEmpty())
        camera.captureJpeg(photoTarget, jpegQuality->value());
    else camera.takePhoto();
}

void Window::captureFrame(const QImage &image)
{
    auto *pulse = new Pulse(current == Document ? tr("Detecting document") : tr("Processing photo"), this);
    processing = true;
    updateState();
    if (current == Document) {
        auto *watch = new QFutureWatcher<QPolygonF>(this);
        connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
            const auto detected = watch->result();
            watch->deleteLater();
            pulse->finish(true, detected.isEmpty() ? tr("Adjust document corners") : tr("Document detected"));
            document(image, detected);
            processing = false;
            updateState();
        });
        watch->setFuture(QtConcurrent::run([image] { return Processing::findDocument(image); }));
        return;
    }
    const auto target = photoTarget;
    struct Result { QString error; QImage before; QImage after; bool fallback = false; };
    const bool portrait = current == Portrait;
    auto *watch = new QFutureWatcher<Result>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        processing = false;
        const auto result = watch->result();
        watch->deleteLater();
        pulse->finish(result.error.isEmpty(), result.error);
        if (result.error.isEmpty()) {
            added(target);
            if (portrait) {
                portraitOriginal = result.before;
                portraitResult = result.after;
                portraitCompare->setEnabled(!portraitResult.isNull());
                if (result.fallback) status(tr("Saved standard photo. The subject could not be segmented reliably."));
            }
        } else { burstRemaining = 0; status(result.error, true); }
        updateState();
    });
    watch->setFuture(QtConcurrent::run([image, target, options = options, quality = jpegQuality->value(), portrait,
            blur = portraitBlur->value(), foreground = portraitForeground->value(), replacement = portraitBackground] {
        Result result;
        auto processed = Processing::adjust(image, options);
        if (portrait) {
            result.before = processed.scaled(500, 380, Qt::KeepAspectRatio, Qt::SmoothTransformation);
            if (blur || foreground || !replacement.isNull()) {
                bool segmented = false;
                processed = Processing::portrait(processed, blur, foreground, replacement, &segmented);
                result.fallback = !segmented;
            }
            result.after = processed.scaled(500, 380, Qt::KeepAspectRatio, Qt::SmoothTransformation);
        }
        Processing::saveImage(processed, target, quality, &result.error);
        return result;
    }));
}

void Window::added(const QString &file)
{
    if (burstRemaining > 0 && !closing) {
        QTimer::singleShot(150, this, &Window::snap);
        return;
    }
    gallery->refresh();
    const auto message = tr("Saved %1").arg(QFileInfo(file).fileName());
    status(message);
    QTimer::singleShot(3000, this, [this, message] { if (feedback->text() == message) status({}); });
    if (prefs.value("notifications", true).toBool()
        && (QFileInfo(file).suffix() == "pdf" || current == Video || !isActiveWindow())) notifyCapture(message);
}

void Window::frame(const QVideoFrame &video)
{
    const bool scan = current == Document, codes = current == Barcode, measure = histogram->isChecked();
    if ((!scan && !codes && !measure) || analyzing || analysisTime.elapsed() < 350 || minimized) return;
    const auto image = video.toImage();
    if (image.isNull()) return;
    const int revision = analysisRevision;
    analyzing = true;
    analysisTime.restart();
    struct Result { QPolygonF corners; QStringList decoded; QVector<int> luminance; };
    auto *watch = new QFutureWatcher<Result>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        analyzing = false;
        const auto result = watch->result();
        watch->deleteLater();
        if (revision != analysisRevision || !camera.hasFrame()) return;
        view->histogram = result.luminance;
        if (scan) view->corners = result.corners;
        view->viewport()->update();
        for (const auto &code : result.decoded) {
            if (history->findItems(code, Qt::MatchExactly).isEmpty()) {
                history->insertItem(0, code.left(65536));
                history->setCurrentRow(0);
                if (history->count() > 100) delete history->takeItem(100);
                status(tr("Code detected"));
            }
        }
    });
    watch->setFuture(QtConcurrent::run([image, scan, codes, measure] {
        Result result;
        if (scan) result.corners = Processing::findDocument(image);
        if (codes) result.decoded = Processing::decode(image);
        if (measure) {
            result.luminance.resize(32);
            const auto small = image.scaled(160, 100, Qt::KeepAspectRatio).convertToFormat(QImage::Format_Grayscale8);
            for (int y = 0; y < small.height(); ++y) {
                const auto row = small.constScanLine(y);
                for (int x = 0; x < small.width(); ++x) ++result.luminance[row[x] / 8];
            }
        }
        return result;
    }));
}

void Window::document(const QImage &image, const QPolygonF &detected)
{
    QDialog dialogue(this);
    dialogue.setWindowTitle(tr("Adjust document corners"));
    auto *layout = new QHBoxLayout(&dialogue);
    auto *editor = new DocumentCorners(image, detected, theme, &dialogue);
    layout->addWidget(editor, 1);
    auto *form = new QFormLayout;
    layout->addLayout(form);
    QList<QSpinBox *> axes;
    for (int i = 0; i < 8; ++i) {
        auto *axis = spin(form, tr("Corner %1 %2 (%)").arg(i / 2 + 1).arg(i % 2 ? "Y" : "X"), 0, 100,
                          qRound((i % 2 ? editor->points[i / 2].y() : editor->points[i / 2].x()) * 100));
        axes << axis;
        connect(axis, &QSpinBox::valueChanged, &dialogue, [=](int value) {
            auto &point = editor->points[i / 2];
            if (i % 2) point.setY(value / 100.0);
            else point.setX(value / 100.0);
            editor->update();
        });
    }
    editor->changed = [=] {
        for (int i = 0; i < axes.size(); ++i) {
            const QSignalBlocker blocker(axes[i]);
            axes[i]->setValue(qRound((i % 2 ? editor->points[i / 2].y() : editor->points[i / 2].x()) * 100));
        }
    };
    auto *style = combo(form, tr("Rendering"), {tr("Colour"), tr("Grayscale"), tr("High contrast")});
    auto *turn = combo(form, tr("Rotation"), {"0°", "90°", "180°", "270°"});
    const auto tesseract = QStandardPaths::findExecutable("tesseract");
    auto *orient = button(tr("Auto-orient text page"));
    orient->setCheckable(true);
    form->addRow(orient);
    orient->setVisible(!tesseract.isEmpty());
    connect(orient, &QPushButton::toggled, turn, &QWidget::setDisabled);
    auto *accept = button(tr("Add page"));
    form->addRow(accept);
    connect(accept, &QPushButton::clicked, &dialogue, &QDialog::accept);
    if (dialogue.exec() != QDialog::Accepted) return;
    auto *pulse = new Pulse(tr("Correcting document perspective"), this);
    auto *watch = new QFutureWatcher<QImage>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        const auto page = watch->result();
        watch->deleteLater();
        pulse->finish(!page.isNull());
        if (page.isNull()) { status(tr("The selected corners do not form a document."), true); return; }
        scans.append(page);
        const auto thumbnail = page.scaled(68, 56, Qt::KeepAspectRatio, Qt::SmoothTransformation);
        auto *item = new QListWidgetItem(QIcon(QPixmap::fromImage(thumbnail)), tr("Page %1").arg(scans.size()), documentPages);
        documentPages->setCurrentItem(item);
        status(tr("Document page added"));
    });
    watch->setFuture(QtConcurrent::run([image, corners = editor->points, render = style->currentIndex(),
            angle = turn->currentIndex() * 90, tesseract = orient->isChecked() ? tesseract : QString()] {
        return autoOrient(Processing::scan(image, corners, render, angle), tesseract);
    }));
}

void Window::exportPages(bool pdf)
{
    const int row = documentPages->currentRow();
    if (scans.isEmpty() || (!pdf && row < 0)) { status(tr("Add a document page first."), true); return; }
    const auto target = QFileDialog::getSaveFileName(this, tr("Export document"), path(Document, pdf ? "pdf" : "png"),
        pdf ? tr("PDF (*.pdf)") : tr("PNG or JPEG (*.png *.jpg *.jpeg)"), nullptr, QFileDialog::DontConfirmOverwrite);
    if (target.isEmpty()) return;
    if (QFileInfo::exists(target)) { status(tr("Choose a new filename to preserve existing files."), true); return; }
    auto *pulse = new Pulse(pdf ? tr("Generating PDF") : tr("Exporting document page"), this);
    auto *watch = new QFutureWatcher<QString>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        const auto error = watch->result();
        watch->deleteLater();
        pulse->finish(error.isEmpty(), error);
        if (error.isEmpty()) added(target);
        else status(error, true);
    });
    watch->setFuture(QtConcurrent::run([pages = scans, row, target, pdf] {
        QString error;
        if (pdf) Processing::savePdf(pages, target, &error);
        else Processing::saveImage(pages[row], target, 95, &error);
        return error;
    }));
}

void Window::recognizePage()
{
    const int row = documentPages->currentRow();
    if (row < 0 || row >= scans.size()) { status(tr("Select a document page first."), true); return; }
    auto *pulse = new Pulse(tr("Recognizing document text"), this);
    using Result = QPair<QString, QString>;
    auto *watch = new QFutureWatcher<Result>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        const auto result = watch->result();
        watch->deleteLater();
        pulse->finish(result.second.isEmpty(), result.second);
        if (!result.second.isEmpty()) { status(result.second, true); return; }
        QDialog dialog(this);
        dialog.setWindowTitle(tr("Recognized document text"));
        auto *layout = new QVBoxLayout(&dialog);
        auto *body = new QPlainTextEdit(result.first, &dialog);
        body->setAccessibleName(tr("Recognized text"));
        layout->addWidget(body);
        auto *copy = new QPushButton(tr("Copy text"), &dialog);
        connect(copy, &QPushButton::clicked, &dialog, [body] { QApplication::clipboard()->setText(body->toPlainText()); });
        layout->addWidget(copy);
        dialog.resize(580, 420);
        dialog.exec();
    });
    watch->setFuture(QtConcurrent::run([image = scans[row]]() -> Result {
        QTemporaryDir directory;
        const auto file = directory.filePath("document.png");
        QString error;
        if (!directory.isValid() || !Processing::saveImage(image, file, 90, &error))
            return {{}, error.isEmpty() ? QObject::tr("Could not stage the document for local OCR.") : error};
        QProcess ocr;
        ocr.start(QStandardPaths::findExecutable("tesseract"), {file, "stdout"});
        if (!ocr.waitForStarted(3000) || !ocr.waitForFinished(45000) || ocr.exitCode() != 0)
            return {{}, QObject::tr("Local OCR failed. Check that Tesseract has a language pack installed.")};
        const auto recognized = QString::fromUtf8(ocr.readAllStandardOutput()).trimmed();
        if (recognized.isEmpty()) return {{}, QObject::tr("No text recognized on this page.")};
        return {recognized, {}};
    }));
}

void Window::comparePortrait()
{
    if (portraitResult.isNull()) return;
    QDialog dialog(this);
    dialog.setWindowTitle(tr("Compare portrait"));
    auto *layout = new QVBoxLayout(&dialog);
    auto *preview = new QLabel(&dialog);
    preview->setAlignment(Qt::AlignCenter);
    preview->setPixmap(QPixmap::fromImage(portraitResult));
    layout->addWidget(preview);
    auto *toggle = new QPushButton(tr("Show before effects"), &dialog);
    toggle->setCheckable(true);
    connect(toggle, &QPushButton::toggled, &dialog, [=, this](bool original) {
        preview->setPixmap(QPixmap::fromImage(original ? portraitOriginal : portraitResult));
        toggle->setText(original ? tr("Show after effects") : tr("Show before effects"));
    });
    layout->addWidget(toggle);
    dialog.exec();
}

void Window::resizeEvent(QResizeEvent *event)
{
    QWidget::resizeEvent(event);
    applyLayout();
}

void Window::applyLayout()
{
    if (!masthead || !capturePanel || !recent || nav.size() != 7) return;
    const bool full = isFullScreen();
    const bool live = camera.active() && camera.hasFrame();
    const auto metrics = dmon_camera_layout(width(), height(), full, prefs.value("compactDensity", false).toBool(), live);
    const bool compact = metrics.compact;
    const bool wide = metrics.wide;
    previewCard->setMaximumHeight(metrics.standbyMaximum);
    view->distractionFree = full;
    headerMode->setVisible(!compact);
    mirrorBadge->setVisible(!full && width() >= 780);
    resolutionBadge->setVisible(!full && width() >= 640);
    fpsBadge->setVisible(!full && current == Video && width() >= 760);
    micBadge->setVisible(!full && current == Video && width() >= 900);
    if (wide != wideDeck) {
        wideDeck = wide;
        auto *modesLayout = qobject_cast<QHBoxLayout *>(modeBar->layout());
        for (int i = 0; i < Media; ++i) {
            auto *item = nav[i];
            if (wide) railLayout->addWidget(item);
            else modesLayout->addWidget(item);
            item->show();
        }
        if (wide) {
            railLayout->setAlignment(Qt::AlignTop);
            rightLayout->insertWidget(2, dock);
            capturePanel->setParent(rightDeck);
            capturePanel->setMinimumHeight(0);
            rightLayout->insertWidget(4, capturePanel, 1);
        } else {
            capturePanel->setParent(stage);
            centreColumn->insertWidget(2, dock);
        }
        stage->attachInspector(capturePanel, standby->layout());
    }
    masthead->setVisible(!full || current >= Media);
    rail->setFixedWidth(metrics.railWidth);
    rightDeck->setFixedWidth(metrics.studioWidth);
    rail->setVisible(wide);
    rightDeck->setVisible(wide);
    rightDeck->setMaximumHeight(qMax(280, height() - 90));
    modeBar->setVisible(!wide && !full);
    for (qsizetype i = 0; i < nav.size(); ++i) {
        auto *item = nav[i];
        const bool iconOnly = compact && !item->icon().isNull();
        item->setText(iconOnly ? QString() : item->property("label").toString());
        if (i < Media && item->property("railItem").toBool() != wide) {
            item->setProperty("railItem", wide);
            item->style()->unpolish(item);
            item->style()->polish(item);
        }
    }
    closeControls->setVisible(true);
    const bool showDetails = current <= Barcode && !full && compactControls->isChecked();
    if (wide) capturePanel->setVisible(showDetails);
    else stage->showInspector(showDetails);
    const int count = gallery->captureCount();
    const bool shelfOpen = !prefs.value("hideFilmstrip", false).toBool();
    recentHeading->setText(count ? tr("Recent captures · %1").arg(count) : tr("Recent captures"));
    recent->setVisible(metrics.showFilmstrip);
    gallery->recent()->setVisible(shelfOpen && count);
    emptyFilmstrip->setVisible(shelfOpen && !count);
    dock->setVisible(!full || camera.recording());
    storageBadge->setVisible(wide && !storageBadge->text().isEmpty());
    captureModeSwitch->setVisible(wide && !camera.videoBusy() && (current == Photo || current == Video));
}

void Window::updateQuickControls()
{
    const bool still = current == Photo || current == Portrait;
    timerTile->setVisible(still);
    aspectTile->setVisible(still);
    filterPanel->setVisible(still);
    for (auto *preset : std::as_const(quickFilters))
        preset->setChecked(preset->property("filterIndex").toInt() == filter->currentIndex());
    timerTile->setText(tr("Timer\n%1").arg(timer->currentText()));
    aspectTile->setText(tr("Aspect\n%1").arg(aspect->currentText()));
    gridTile->setChecked(grid->isChecked());
    gridTile->setText(grid->isChecked() ? tr("Grid\nOn") : tr("Grid\nOff"));
}

void Window::toggleCamera()
{
    wanted = !wanted;
    if (wanted) cameraFailure.clear();
    if (!wanted) {
        selfTimer.stop();
        burstRemaining = 0;
    }
    camera.enable(wanted);
    updateState();
}

void Window::fullscreen()
{
    if (isFullScreen()) showNormal();
    else showFullScreen();
}

void Window::changeEvent(QEvent *event)
{
    QWidget::changeEvent(event);
    if (event->type() != QEvent::WindowStateChange) return;
    applyLayout();
    minimized = isMinimized();
    if (minimized && wanted && current <= Barcode) {
        if (camera.videoBusy()) camera.stop();
        minimizedSuspended = prefs.value("suspend", true).toBool();
        if (minimizedSuspended) camera.enable(false);
    } else if (!minimized && minimizedSuspended) {
        minimizedSuspended = false;
        if (wanted && current <= Barcode) camera.enable(true);
    }
}

void Window::closeEvent(QCloseEvent *event)
{
    wanted = false;
    closing = true;
    burstRemaining = 0;
    selfTimer.stop();
    camera.enable(false);
    if (camera.videoBusy() || processing) event->ignore();
    else event->accept();
}
}

QWidget *createCameraWindow(DmonTheme &theme)
{
    return new Window(theme);
}
