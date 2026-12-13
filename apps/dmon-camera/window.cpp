#include <QAction>
#include <QtMath>
#include <QPropertyAnimation>
#include <QGraphicsOpacityEffect>
#include "window.h"
#include "ui.h"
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

// The standby illustration: optical rings, aperture blades, framing brackets and one accent arc.
class Aperture final : public QWidget {
public:
    explicit Aperture(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setFixedSize(232, 232);
        setAccessibleName(tr("Camera aperture"));
        turn.setStartValue(0.0);
        turn.setEndValue(360.0);
        turn.setLoopCount(-1);
        connect(&turn, &QVariantAnimation::valueChanged, this, [this] { update(); });
        connect(&theme, &DmonTheme::changed, this, [this] { motion(); update(); });
    }
    void present(bool starting, bool failed)
    {
        if (starting == busy && failed == fault) return;
        busy = starting;
        fault = failed;
        motion();
        update();
    }
protected:
    void showEvent(QShowEvent *event) override { QWidget::showEvent(event); motion(); }
    void hideEvent(QHideEvent *event) override { turn.stop(); QWidget::hideEvent(event); }

    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        p.translate(width() / 2.0, height() / 2.0);
        p.scale(width() / 232.0, height() / 232.0);
        const auto ink = theme.color(fault ? "error" : "accent");
        const qreal spin = turn.state() == QAbstractAnimation::Running ? turn.currentValue().toReal() : 0;
        const auto alpha = [](QColor color, qreal part) { color.setAlphaF(part); return color; };

        p.setPen(QPen(alpha(theme.color("fg"), 0.26), 1.6, Qt::SolidLine, Qt::RoundCap));
        for (const int x : {-1, 1})
            for (const int y : {-1, 1})
                p.drawPolyline(QPolygonF{{x * 110.0, y * 90.0}, {x * 110.0, y * 110.0}, {x * 90.0, y * 110.0}});

        QRadialGradient depth(QPointF(-24, -30), 130);
        depth.setColorAt(0, theme.color("elevated"));
        depth.setColorAt(1, theme.color("bg1"));
        p.setPen(QPen(theme.color("border"), 1));
        p.setBrush(depth);
        p.drawEllipse(QPointF(), 90, 90);
        p.setBrush(Qt::NoBrush);
        p.setPen(QPen(alpha(theme.color("fg"), 0.10), 1));
        p.drawEllipse(QPointF(), 81, 81);
        for (int tick = 0; tick < 72; ++tick) {
            const qreal angle = qDegreesToRadians(tick * 5.0);
            const QPointF ray(std::cos(angle), std::sin(angle));
            p.drawLine(ray * (tick % 6 ? 73 : 70), ray * 76);
        }

        // eight blades meeting around a small iris
        p.save();
        p.rotate(spin);
        QPainterPath lens;
        lens.addEllipse(QPointF(), 63, 63);
        p.setClipPath(lens);
        const auto polar = [](qreal radius, qreal degrees) {
            const qreal angle = qDegreesToRadians(degrees);
            return QPointF(radius * std::cos(angle), radius * std::sin(angle));
        };
        const qreal iris = busy ? 30 : 22;
        p.fillPath(lens, theme.color("bg0"));
        for (int blade = 0; blade < 8; ++blade) {
            const qreal at = blade * 45.0;
            QPainterPath leaf;
            leaf.moveTo(polar(iris, at));
            leaf.lineTo(polar(iris, at + 45));
            leaf.lineTo(polar(70, at + 100));
            leaf.lineTo(polar(70, at + 45));
            leaf.closeSubpath();
            QLinearGradient shade(polar(iris, at), polar(70, at + 70));
            shade.setColorAt(0, theme.color("surface"));
            shade.setColorAt(1, theme.color("elevated"));
            p.setBrush(shade);
            p.setPen(QPen(alpha(theme.color("fg"), 0.20), 1));
            p.drawPath(leaf);
        }
        p.restore();
        p.setBrush(Qt::NoBrush);
        p.setPen(QPen(theme.color("border"), 2));
        p.drawEllipse(QPointF(), 63, 63);

        p.setPen(QPen(ink, 3, Qt::SolidLine, Qt::RoundCap));
        p.drawArc(QRectF(-90, -90, 180, 180), qRound((35 - spin * 3) * 16), 74 * 16);
        if (fault) p.drawLine(QPointF(-46, 46), QPointF(46, -46));
    }
private:
    void motion()
    {
        turn.stop();
        const int duration = theme.animation(5200);
        if (!busy || !duration || !isVisible()) return;
        turn.setDuration(duration);
        turn.start();
    }

    DmonTheme &theme;
    QVariantAnimation turn;
    bool busy = false, fault = false;
};

// A short iris opening drawn over the first live frames; it never delays the camera.
class IrisReveal final : public QWidget {
public:
    explicit IrisReveal(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        hide();
        connect(&open, &QVariantAnimation::valueChanged, this, qOverload<>(&QWidget::update));
        connect(&open, &QVariantAnimation::finished, this, &QWidget::hide);
    }
    void play()
    {
        const int duration = theme.animation(320);
        if (!duration) return;
        open.stop();
        open.setStartValue(0.0);
        open.setEndValue(1.0);
        open.setEasingCurve(QEasingCurve::OutCubic);
        open.setDuration(duration);
        setGeometry(parentWidget()->rect());
        show();
        raise();
        open.start();
    }
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        const qreal part = open.currentValue().toReal();
        const qreal reach = std::hypot(width(), height()) / 2;
        QPainterPath shade, hole;
        shade.addRect(rect());
        const QPointF centre = QRectF(rect()).center();
        for (int i = 0; i <= 8; ++i) {
            const qreal angle = qDegreesToRadians(i * 45.0 + part * 60);
            const QPointF point = centre + QPointF(std::cos(angle), std::sin(angle)) * reach * 1.1 * part;
            i ? hole.lineTo(point) : hole.moveTo(point);
        }
        p.fillPath(shade.subtracted(hole), theme.color("bg0"));
    }
private:
    DmonTheme &theme;
    QVariantAnimation open;
};

class StatusDot final : public QWidget {
public:
    enum State { Standby, Starting, Active, Recording, Disconnected, Error };
    explicit StatusDot(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setFixedSize(12, 12);
        connect(&theme, &DmonTheme::changed, this, qOverload<>(&QWidget::update));
    }
    void set(State next) { if (state != next) { state = next; update(); } }
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        static const char *tokens[] = {"fg3", "warning", "success", "error", "faint", "error"};
        const auto ink = theme.color(tokens[state]);
        // shape as well as colour, so monochrome themes stay readable
        const bool solid = state == Active || state == Recording || state == Error;
        p.setPen(QPen(ink, 1.5));
        p.setBrush(solid ? QBrush(ink) : QBrush(Qt::NoBrush));
        if (state == Recording) p.drawRoundedRect(QRectF(2.5, 2.5, 7, 7), 1.5, 1.5);
        else p.drawEllipse(QPointF(6, 6), 3.6, 3.6);
    }
private:
    DmonTheme &theme;
    State state = Standby;
};

class Bezel final : public QWidget {
public:
    Bezel(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setAttribute(Qt::WA_TransparentForMouseEvents);
        connect(&theme, &DmonTheme::changed, this, qOverload<>(&QWidget::update));
    }
    void setLive(bool value) { live = value; update(); }
protected:
    void paintEvent(QPaintEvent *) override
    {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        const qreal radius = theme.radius() * 1.5;
        QPainterPath outside, inside;
        outside.addRect(rect());
        inside.addRoundedRect(QRectF(rect()).adjusted(0.75, 0.75, -0.75, -0.75), radius, radius);
        p.fillPath(outside.subtracted(inside), theme.color("bg0"));
        auto edge = theme.color(live ? "accent" : "border");
        if (live) edge.setAlphaF(0.72);
        p.setPen(QPen(edge, 1.5));
        p.drawPath(inside);
    }
private:
    DmonTheme &theme;
    bool live = false;
};

// The viewfinder and everything that floats over it.
class Stage final : public QWidget {
public:
    explicit Stage(DmonTheme &theme, QWidget *parent) : QWidget(parent), theme(theme)
    {
        setObjectName("cameraStage");
        bezel = new Bezel(theme, this);
        idle.setSingleShot(true);
        idle.setInterval(2800);
        connect(&idle, &QTimer::timeout, this, [this] { fade(false); });
    }

    void overlays(QWidget *tools, QWidget *info, QWidget *notice, QWidget *iris, QLayout *standby)
    {
        toolbar = tools;
        chip = info;
        toast = notice;
        reveal = iris;
        idleLayout = standby;
    }

    void attachInspector(QWidget *panel) { inspector = panel; place(); }
    void attachIllustration(Aperture *art) { illustration = art; }
    std::function<void()> resized;

    void showInspector(bool show)
    {
        if (!inspector || inspector->parentWidget() != this) return;
        inspector->setVisible(show);
        place();
        if (show) inspector->raise();
    }

    // Floating controls only fade while a live picture would otherwise be covered.
    void setLive(bool value)
    {
        if (live == value) return;
        live = value;
        bezel->setLive(value);
        wake();
    }

    void wake()
    {
        fade(true);
        if (live) idle.start();
        else idle.stop();
    }

    void place()
    {
        if (!toolbar) return;
        const int margin = 12;
        const bool overlay = inspector && inspector->parentWidget() == this;
        const int panel = overlay && !inspector->isHidden() ? qMin(304, qMax(236, width() / 2 - 20)) : 0;
        if (overlay) inspector->setGeometry(width() - panel - margin, margin, panel, qMax(0, height() - 2 * margin));
        const int free = width() - (panel ? panel + margin : 0);
        const QSize tools = toolbar->sizeHint();
        const int w = qMin(tools.width(), qMax(0, free - 2 * margin));
        toolbar->setGeometry((free - w) / 2, height() - tools.height() - margin, w, tools.height());
        if (chip) {
            const QSize size = chip->sizeHint();
            chip->setGeometry(margin + 2, margin + 2, qMin(size.width(), free - 2 * margin), size.height());
        }
        if (reveal) reveal->setGeometry(rect());
        if (illustration) {
            // the words and the button come first; the drawing takes what height is left
            const int side = qMin(232, height() - 270);
            illustration->setVisible(side >= 96);
            if (side >= 96) illustration->setFixedSize(side, side);
        }
        if (idleLayout) {
            const QMargins desired(12, 34, 12 + (panel ? panel + 2 * margin : 0), 66);
            if (idleLayout->contentsMargins() != desired) {
                idleLayout->setContentsMargins(desired);
                idleLayout->activate();
            }
        }
        bezel->setGeometry(rect());
        bezel->raise();
        for (auto *widget : {toolbar, chip, toast}) if (widget) widget->raise();
        if (overlay && panel) inspector->raise();
    }
protected:
    void resizeEvent(QResizeEvent *event) override
    {
        QWidget::resizeEvent(event);
        if (resized) resized();
        place();
    }
private:
    void fade(bool in)
    {
        if (!in && toolbar && toolbar->isAncestorOf(QApplication::focusWidget())) return;
        for (auto *widget : {toolbar, chip}) {
            if (!widget) continue;
            auto *effect = qobject_cast<QGraphicsOpacityEffect *>(widget->graphicsEffect());
            if (!effect) {
                if (in) continue;
                effect = new QGraphicsOpacityEffect(widget);
                effect->setOpacity(1);
                widget->setGraphicsEffect(effect);
            }
            auto *motion = new QPropertyAnimation(effect, "opacity", effect);
            motion->setDuration(theme.animation(in ? 120 : 420));
            motion->setStartValue(effect->opacity());
            motion->setEndValue(in ? 1.0 : 0.0);
            motion->start(QAbstractAnimation::DeleteWhenStopped);
        }
    }
    DmonTheme &theme;
    QTimer idle;
    bool live = false;
    QWidget *inspector = nullptr, *toolbar = nullptr, *chip = nullptr, *toast = nullptr, *reveal = nullptr;
    QLayout *idleLayout = nullptr;
    Aperture *illustration = nullptr;
    Bezel *bezel = nullptr;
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
        connect(&morph, &QVariantAnimation::valueChanged, this, [this] { update(); });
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
        const bool square = recordingNow || counting;
        if (square != (recording || timer)) {
            morph.stop();
            morph.setStartValue(shape());
            morph.setEndValue(square ? 1.0 : 0.0);
            morph.setDuration(theme.animation(180));
            morph.start();
        }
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
        const bool on = isEnabled();
        paint.setBrush(Qt::NoBrush);
        if (hasFocus()) {
            paint.setPen(QPen(theme.color("accent"), 1, Qt::DashLine));
            paint.drawEllipse(centre, 44, 44);
        }
        paint.setPen(QPen(on ? theme.color(underMouse() ? "accent" : "fg") : theme.color("faint"), 3.5));
        paint.drawEllipse(centre, 37, 37);
        auto face = theme.color(!on ? "elevated" : video || recording ? "error" : underMouse() ? "accent_hover" : "accent");
        const qreal squeeze = isDown() ? 1 : press.state() == QAbstractAnimation::Running ? press.currentValue().toReal() : 0;
        const qreal part = shape();
        const qreal half = (30 - 5 * squeeze) * (1 - part) + 14 * part;
        const qreal corner = half * (1 - part) + 6 * part;
        paint.setPen(Qt::NoPen);
        paint.setBrush(face);
        paint.drawRoundedRect(QRectF(centre.x() - half, centre.y() - half, half * 2, half * 2), corner, corner);
        // the tilted tile of the Dmon mark, breaking the ring
        paint.translate(centre + QPointF(28, -28));
        paint.rotate(14 - 14 * part);
        paint.setPen(QPen(theme.color("bg1"), 3));
        paint.setBrush(theme.color(!on ? "faint" : video || recording ? "error" : "accent"));
        paint.drawRoundedRect(QRectF(-7, -7, 14, 14), 4, 4);
    }
private:
    qreal shape() const
    {
        if (morph.state() == QAbstractAnimation::Running) return morph.currentValue().toReal();
        return recording || timer ? 1 : 0;
    }
    DmonTheme &theme;
    bool video = false, recording = false, timer = false;
    QVariantAnimation press, morph;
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
        setMinimumSize(260, 160);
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
    bool reticle = false;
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
        if (framing && !scanning && !reticle && !distractionFree) {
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
        if (reticle) {
            const qreal side = qMin(video.width(), video.height()) * 0.55;
            QRectF box(0, 0, side, side);
            box.moveCenter(video.center());
            const qreal arm = side / 6;
            paint->setPen(QPen(theme.color("accent"), 3, Qt::SolidLine, Qt::RoundCap));
            for (const auto &[at, x, y] : QList<std::tuple<QPointF, int, int>>{{box.topLeft(), 1, 1},
                     {box.topRight(), -1, 1}, {box.bottomLeft(), 1, -1}, {box.bottomRight(), -1, -1}})
                paint->drawPolyline(QPolygonF{at + QPointF(arm * x, 0), at, at + QPointF(0, arm * y)});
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
    bool eventFilter(QObject *watched, QEvent *event) override;
private:
    enum Mode { Photo, Video, Portrait, Document, Barcode, Media, Settings };
    void mode(Mode next);
    void titleBar(QVBoxLayout *root);
    void navigation(QHBoxLayout *body);
    void viewfinder(QVBoxLayout *column);
    void captureDock(QVBoxLayout *column);
    void inspector();
    void controls(QVBoxLayout *layout);
    void preferences(QVBoxLayout *layout);
    void applyLayout();
    void updateQuickControls();
    void updateContext();
    void refreshFilters();
    void chooseStudio(bool open);
    void flyToGallery(const QPixmap &picture);
    void placeNotice();
    void contextMenus();
    void stageMenu(const QPoint &at);
    void popup(QMenu *menu, const QPoint &at);
    void choiceMenu(QMenu *menu, const QString &title, const QString &icon, QComboBox *source);
    void resetAdjustments();
    void movePage(int delta);
    void removePage();
    void copyResult();
    void updateStorage();
    QToolButton *toggleTile(const QString &title, const QString &icon, QWidget *parent);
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
    QPushButton *iconButton(const QString &title, const QString &icon, const char *kind, QWidget *parent);
    QToolButton *tool(const QString &title, const QString &icon, QWidget *parent);
    QWidget *section(QVBoxLayout *layout, const QString &title);
    QComboBox *combo(QFormLayout *form, const QString &label, const QStringList &values);
    QSpinBox *spin(QFormLayout *form, const QString &label, int min, int max, int value);
    AdjustmentSlider *adjustment(QFormLayout *form, const QString &label, int min, int max, int value);
    void rebuildShortcuts();

    DmonTheme &theme;
    QSettings prefs;
    Camera camera{this};
    Gallery *gallery;
    Viewfinder *view;
    QStackedWidget *pages;
    QWidget *cameraPage = nullptr, *settingsPage = nullptr, *masthead = nullptr, *rail = nullptr, *studio = nullptr;
    QWidget *filmstrip = nullptr, *dock = nullptr, *standby = nullptr, *toolbar = nullptr, *modeStrip = nullptr;
    QHBoxLayout *cameraLayout = nullptr;
    Stage *stage = nullptr;
    Aperture *aperture = nullptr;
    IrisReveal *reveal = nullptr;
    StatusDot *statusDot = nullptr;
    QString cameraFailure;
    QLabel *standbyTitle, *standbyDescription, *privacy, *activity, *chip, *storage, *feedback;
    QLabel *appName, *modeNote, *captureTally, *connection, *modeHeading;
    QSystemTrayIcon *recordingTray;
    QToolButton *timerTile, *aspectTile, *gridTile, *resolutionBadge, *fpsBadge, *mirrorBadge;
    QPushButton *power, *shutter, *pause, *studioToggle, *closeControls, *openLink, *lastCapture, *startCamera;
    QPushButton *captureModeSwitch, *switchCamera, *contextAction, *filmToggle, *railToggle, *fullscreenButton;
    QList<QPushButton *> nav, subModes;
    QList<QToolButton *> filterTiles;
    QList<QShortcut *> shortcuts;
    QList<QLineEdit *> shortcutEditors;
    QFormLayout *deviceForm, *hardwareForm;
    QWidget *modeSection = nullptr, *adjustSection = nullptr, *filterSection = nullptr, *softwareAdjust = nullptr;
    QComboBox *devices, *formats, *frameRates, *mics, *encoders, *quality, *imageFormat, *aspect, *timer, *filter, *rotation, *defaultMode;
    QSpinBox *bitrate, *jpegQuality, *burst, *focus, *exposure, *white, *hardwareZoom;
    AdjustmentSlider *brightness, *contrast, *saturation, *intensity, *digitalZoom;
    QProgressBar *audioMeter;
    QList<AdjustmentSlider *> v4lControls;
    QAbstractButton *mute, *mirror, *grid, *fill, *histogram, *framing;
    QWidget *storageCard = nullptr, *dockCard = nullptr, *viewHolder = nullptr;
    QProgressBar *storageMeter = nullptr;
    QLabel *storageText = nullptr;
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
    bool wideStudio = true, studioChosen = false, studioAuto = false, wasLive = false, flyPending = false;
    int burstRemaining = 0, countdown = 0, analysisRevision = 0;
    Processing::Adjustments options;
    QString photoTarget, freeSpace;
};

QPushButton *Window::button(const QString &title, const QString &icon)
{
    auto *control = new QPushButton(title, this);
    control->setAccessibleName(title);
    if (!icon.isEmpty()) {
        const auto updateIcon = [this, control, icon] {
            const bool solid = control->isChecked() && control->property("kind") == "rail";
            control->setIcon(cameraIcon(icon, theme.color(solid ? "on_accent" : control->isChecked() ? "accent" : "fg2")));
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
    control->setButtonSymbols(QAbstractSpinBox::NoButtons);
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
    setObjectName("dmonRoot");
    setAttribute(Qt::WA_StyledBackground);
    resize(1280, 780);
    auto *root = new QVBoxLayout(this);
    root->setContentsMargins(0, 0, 0, 0);
    root->setSpacing(0);
    titleBar(root);

    auto *body = new QHBoxLayout;
    body->setSpacing(0);
    root->addLayout(body, 1);
    navigation(body);
    pages = new QStackedWidget(this);
    body->addWidget(pages, 1);

    cameraPage = new QWidget(pages);
    cameraLayout = new QHBoxLayout(cameraPage);
    cameraLayout->setContentsMargins(10, 10, 10, 10);
    cameraLayout->setSpacing(10);
    auto *workspace = new QVBoxLayout;
    workspace->setContentsMargins(0, 0, 0, 0);
    workspace->setSpacing(8);
    cameraLayout->addLayout(workspace, 1);
    viewfinder(workspace);
    captureDock(workspace);
    inspector();
    cameraLayout->addWidget(studio);
    stage->attachInspector(studio);

    pages->addWidget(cameraPage);
    pages->addWidget(gallery);
    settingsPage = new QWidget(pages);
    auto *settingsLayout = new QVBoxLayout(settingsPage);
    settingsLayout->setContentsMargins(20, 16, 20, 0);
    settingsLayout->setSpacing(14);
    settingsLayout->addWidget(heading(tr("Settings"), settingsPage, "pageTitle"));
    preferences(settingsLayout);
    pages->addWidget(settingsPage);

    feedback = textLabel({}, this);
    feedback->setWordWrap(true);
    feedback->setAlignment(Qt::AlignCenter);
    feedback->setProperty("kind", "notice");
    feedback->hide();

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
        // with no picture, the standby screen already explains the failure
        if (camera.active()) status(message, true);
        updateState();
    });
    connect(&selfTimer, &QTimer::timeout, this, [this] {
        if (--countdown > 0) status(tr("Capturing in %1 s").arg(countdown));
        else { selfTimer.stop(); snap(); }
        updateState();
    });
    selfTimer.setInterval(1000);
    connect(&storageTimer, &QTimer::timeout, this, &Window::updateStorage);
    analysisTime.start();
    refreshDevices();
    refreshMic();
    rebuildShortcuts();
    mode(Mode(qBound(0, prefs.value("defaultMode", 0).toInt(), 4)));
    updateStorage();
    storageTimer.start(3500);
    if (prefs.value("startup", false).toBool()) {
        wanted = true;
        QTimer::singleShot(0, this, [this] { camera.enable(true); });
    }
    gallery->refresh();
    refreshFilters();
    contextMenus();
    updateState();
}

void Window::updateStorage()
{
    QStorageInfo disk(directory(current == Video ? Video : current == Document ? Document : Photo));
    if (!disk.isValid()) disk = QStorageInfo(QDir::homePath());
    freeSpace = disk.isReady() ? tr("%1 free").arg(QLocale().formattedDataSize(disk.bytesAvailable())) : tr("Storage unavailable");
    storage->setText(freeSpace);
    storageText->setText(freeSpace);
    storageMeter->setValue(disk.isReady() && disk.bytesTotal() > 0 ?
        int(100 - disk.bytesAvailable() * 100 / disk.bytesTotal()) : 0);
    updateContext();
}

QPushButton *Window::iconButton(const QString &title, const QString &icon, const char *kind, QWidget *parent)
{
    auto *control = button(title, icon);
    control->setParent(parent);
    control->setText({});
    control->setToolTip(title);
    control->setProperty("kind", kind);
    control->setCursor(Qt::PointingHandCursor);
    control->setFocusPolicy(Qt::TabFocus);
    return control;
}

QToolButton *Window::tool(const QString &title, const QString &icon, QWidget *parent)
{
    auto *control = new QToolButton(parent);
    control->setAccessibleName(title);
    control->setToolTip(title);
    control->setProperty("kind", "float");
    control->setToolButtonStyle(Qt::ToolButtonIconOnly);
    control->setIconSize(QSize(18, 18));
    control->setCursor(Qt::PointingHandCursor);
    control->setFocusPolicy(Qt::TabFocus);
    const auto draw = [this, control, icon] {
        control->setIcon(cameraIcon(icon, theme.color(control->isChecked() ? "accent" : "fg")));
    };
    draw();
    connect(&theme, &DmonTheme::changed, control, draw);
    connect(control, &QToolButton::toggled, control, draw);
    return control;
}

void Window::titleBar(QVBoxLayout *root)
{
    masthead = new QWidget(this);
    masthead->setAttribute(Qt::WA_StyledBackground);
    masthead->setProperty("kind", "titlebar");
    masthead->setFixedHeight(52);
    masthead->setFixedHeight(60);
    auto *bar = new QHBoxLayout(masthead);
    bar->setContentsMargins(20, 6, 12, 0);
    bar->setSpacing(10);
    auto *mark = textLabel({}, masthead);
    const auto brand = [this, mark] {
        mark->setPixmap(QIcon(theme.light() ? ":/dmon-mark-small-light.svg" : ":/dmon-mark-small.svg").pixmap(34, 34));
    };
    brand();
    connect(&theme, &DmonTheme::changed, mark, brand);
    bar->addWidget(mark);
    auto *words = new QWidget(masthead);
    auto *stack = new QVBoxLayout(words);
    stack->setContentsMargins(4, 0, 0, 0);
    stack->setSpacing(0);
    stack->addStretch();
    stack->addWidget(heading(tr("Dmon Camera"), words, "brand"));
    auto *tagline = textLabel(tr("Capture · Record · Scan"), words, true);
    tagline->setProperty("kind", "privacy");
    stack->addWidget(tagline);
    stack->addStretch();
    bar->addWidget(words);
    appName = tagline;
    bar->addSpacing(14);
    auto *pill = new QFrame(masthead);
    pill->setProperty("kind", "statusPill");
    pill->setFixedHeight(30);
    auto *row = new QHBoxLayout(pill);
    row->setContentsMargins(12, 4, 14, 4);
    row->setSpacing(7);
    statusDot = new StatusDot(theme, pill);
    row->addWidget(statusDot);
    activity = textLabel({}, pill, true);
    activity->setObjectName("cameraActivity");
    row->addWidget(activity);
    bar->addWidget(pill);
    bar->addStretch();
    studioToggle = button(tr("Controls"), "configure");
    studioToggle->setText(tr("Studio"));
    studioToggle->setToolTip(tr("Show or hide the studio inspector"));
    studioToggle->setProperty("kind", "chip");
    studioToggle->setCursor(Qt::PointingHandCursor);
    studioToggle->setCheckable(true);
    connect(studioToggle, &QPushButton::clicked, this, [this](bool open) { chooseStudio(open); });
    connect(studioToggle, &QPushButton::toggled, this, [this](bool open) {
        applyLayout();
        const int duration = theme.animation(190);
        if (!open || !wideStudio || !duration || !studio->isVisible()) return;
        const int target = studio->maximumWidth();
        auto *slide = new QVariantAnimation(studio);
        slide->setStartValue(target / 3);
        slide->setEndValue(target);
        slide->setDuration(duration);
        slide->setEasingCurve(QEasingCurve::OutCubic);
        connect(slide, &QVariantAnimation::valueChanged, studio, [this](const QVariant &width) { studio->setFixedWidth(width.toInt()); });
        slide->start(QAbstractAnimation::DeleteWhenStopped);
    });
    bar->addWidget(studioToggle);
    auto *quit = iconButton(tr("Close window"), "close", "close", masthead);
    quit->setFixedSize(34, 34);
    connect(quit, &QPushButton::clicked, this, &QWidget::close);
    bar->addWidget(quit);
    root->addWidget(masthead);
}

void Window::navigation(QHBoxLayout *body)
{
    rail = new QWidget(this);
    rail->setAttribute(Qt::WA_StyledBackground);
    rail->setProperty("kind", "rail");
    auto *column = new QVBoxLayout(rail);
    column->setContentsMargins(10, 10, 0, 10);
    column->setSpacing(4);
    const QList<QPair<QString, QString>> modes{
        {tr("Photo"), "camera-photo"}, {tr("Video"), "camera-video"}, {tr("Portrait"), "avatar-default"},
        {tr("Documents"), "scanner"}, {tr("QR"), "view-barcode"},
        {tr("Gallery"), "view-grid"}, {tr("Settings"), "preferences-system"}};
    for (qsizetype i = 0; i < modes.size(); ++i) {
        const auto [label, icon] = modes[i];
        auto *item = button(label, icon);
        item->setProperty("kind", "rail");
        item->setProperty("label", label);
        item->setProperty("railItem", i < Media);
        item->setToolTip(i == Barcode ? tr("QR scanner") : label);
        item->setCheckable(true);
        item->setIconSize(QSize(22, 22));
        item->setCursor(Qt::PointingHandCursor);
        item->setFocusPolicy(Qt::TabFocus);
        if (i == Media) column->addStretch();
        column->addWidget(item);
        nav << item;
        connect(item, &QPushButton::clicked, this, [this, i] { mode(Mode(i)); });
    }
    storageCard = new QFrame(rail);
    storageCard->setProperty("kind", "section");
    auto *space = new QVBoxLayout(storageCard);
    space->setContentsMargins(12, 10, 12, 12);
    space->setSpacing(6);
    space->addWidget(caption(tr("Storage"), storageCard));
    storageText = textLabel({}, storageCard);
    space->addWidget(storageText);
    storageMeter = new QProgressBar(storageCard);
    storageMeter->setRange(0, 100);
    storageMeter->setTextVisible(false);
    storageMeter->setFixedHeight(6);
    storageMeter->setAccessibleName(tr("Storage used"));
    space->addWidget(storageMeter);
    column->addSpacing(8);
    column->addWidget(storageCard);
    column->addSpacing(8);
    railToggle = iconButton(tr("Expand navigation"), "sidebar", "quiet", rail);
    railToggle->setCheckable(true);
    railToggle->setChecked(prefs.value("railExpanded", true).toBool());
    connect(railToggle, &QPushButton::toggled, this, [this](bool wide) {
        prefs.setValue("railExpanded", wide);
        applyLayout();
    });
    column->addWidget(railToggle);
    body->addWidget(rail);
}

void Window::viewfinder(QVBoxLayout *column)
{
    stage = new Stage(theme, cameraPage);
    auto *layers = new QStackedLayout(stage);
    layers->setStackingMode(QStackedLayout::StackAll);
    layers->addWidget(view);
    view->viewport()->setMouseTracking(true);
    view->viewport()->installEventFilter(this);

    standby = new QWidget(stage);
    standby->setAttribute(Qt::WA_StyledBackground);
    standby->setProperty("kind", "standby");
    auto *quiet = new QVBoxLayout(standby);
    quiet->setSpacing(8);
    quiet->addStretch();
    aperture = new Aperture(theme, standby);
    quiet->addWidget(aperture, 0, Qt::AlignHCenter);
    quiet->addSpacing(6);
    standbyTitle = heading({}, standby, "standbyTitle");
    standbyTitle->setAlignment(Qt::AlignCenter);
    quiet->addWidget(standbyTitle);
    standbyDescription = textLabel({}, standby, true);
    standbyDescription->setWordWrap(true);
    standbyDescription->setAlignment(Qt::AlignCenter);
    standbyDescription->setMinimumHeight(standbyDescription->fontMetrics().lineSpacing() * 2);
    standbyDescription->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    quiet->addWidget(standbyDescription);
    startCamera = button(tr("Enable Camera"), "camera-photo");
    startCamera->setProperty("kind", "primary");
    startCamera->setCursor(Qt::PointingHandCursor);
    startCamera->setMinimumHeight(40);
    const auto primaryIcon = [this] { startCamera->setIcon(cameraIcon("camera-photo", theme.color("on_accent"))); };
    primaryIcon();
    connect(&theme, &DmonTheme::changed, startCamera, primaryIcon);
    quiet->addWidget(startCamera, 0, Qt::AlignHCenter);
    privacy = textLabel({}, standby, true);
    privacy->setProperty("kind", "privacy");
    privacy->setWordWrap(true);
    privacy->setAlignment(Qt::AlignCenter);
    privacy->setSizePolicy(QSizePolicy::Ignored, QSizePolicy::Preferred);
    quiet->addWidget(privacy);
    quiet->addStretch();
    layers->addWidget(standby);
    layers->setCurrentWidget(standby);

    toolbar = new QFrame(stage);
    toolbar->setProperty("kind", "floating");
    auto *tools = new QHBoxLayout(toolbar);
    tools->setContentsMargins(5, 5, 5, 5);
    tools->setSpacing(4);
    timerTile = tool(tr("Capture timer"), "timer", toolbar);
    aspectTile = tool(tr("Photo aspect ratio"), "aspect", toolbar);
    gridTile = tool(tr("Composition grid"), "composition-grid", toolbar);
    mirrorBadge = tool(tr("Mirror preview"), "mirror", toolbar);
    resolutionBadge = tool(tr("Resolution"), "resolution", toolbar);
    fpsBadge = tool(tr("Frame rate"), "camera-video", toolbar);
    for (auto *control : {timerTile, aspectTile, gridTile, mirrorBadge, resolutionBadge, fpsBadge}) tools->addWidget(control);
    gridTile->setCheckable(true);
    mirrorBadge->setCheckable(true);
    power = iconButton(tr("Stop camera"), "media-playback-stop", "float", toolbar);
    tools->addWidget(power);
    fullscreenButton = iconButton(tr("Fullscreen (F11)"), "view-fullscreen", "float", toolbar);
    connect(fullscreenButton, &QPushButton::clicked, this, &Window::fullscreen);
    tools->addWidget(fullscreenButton);

    chip = textLabel({}, stage);
    chip->setProperty("kind", "chip");
    chip->setAttribute(Qt::WA_TransparentForMouseEvents);
    reveal = new IrisReveal(theme, stage);
    stage->overlays(toolbar, chip, nullptr, reveal, quiet);
    stage->attachIllustration(aperture);
    stage->resized = [this] { updateQuickControls(); };
    column->addWidget(stage, 1);

    filmstrip = new QWidget(cameraPage);
    filmstrip->setAttribute(Qt::WA_StyledBackground);
    filmstrip->setProperty("kind", "filmstrip");
    auto *strip = new QHBoxLayout(filmstrip);
    strip->setContentsMargins(10, 4, 10, 4);
    strip->addWidget(gallery->recent(), 1);
    auto *open = button(tr("Open gallery"), "view-grid");
    open->setProperty("kind", "quiet");
    connect(open, &QPushButton::clicked, this, [this] { mode(Media); });
    strip->addWidget(open);
    filmstrip->hide();
    column->addWidget(filmstrip);
}

void Window::captureDock(QVBoxLayout *column)
{
    dock = new QWidget(cameraPage);
    dock->setObjectName("captureDock");
    dock->setAttribute(Qt::WA_StyledBackground);
    dock->setProperty("kind", "dock");
    dock->setFixedHeight(132);
    auto *row = new QHBoxLayout(dock);
    row->setContentsMargins(18, 6, 18, 8);
    row->setSpacing(12);
    auto *left = new QHBoxLayout, *right = new QHBoxLayout;
    auto *centre = new QVBoxLayout;
    left->setSpacing(10);
    right->setSpacing(10);
    centre->setSpacing(6);
    row->addLayout(left, 1);
    row->addLayout(centre);
    row->addLayout(right, 1);

    lastCapture = button(tr("Latest capture"));
    lastCapture->setProperty("kind", "thumbnail");
    lastCapture->setText({});
    lastCapture->setFixedSize(58, 58);
    lastCapture->setIconSize(QSize(54, 54));
    lastCapture->setToolTip(tr("Preview the latest capture"));
    lastCapture->setCursor(Qt::PointingHandCursor);
    connect(lastCapture, &QPushButton::clicked, this, [this] {
        if (const auto *item = gallery->recent()->item(0))
            gallery->open(item->data(Qt::UserRole).toString());
    });
    left->addWidget(lastCapture, 0, Qt::AlignVCenter);
    filmToggle = iconButton(tr("Show recent captures"), "filmstrip", "quiet", dock);
    filmToggle->setCheckable(true);
    filmToggle->setChecked(prefs.value("filmstrip", false).toBool());
    connect(filmToggle, &QPushButton::toggled, this, [this](bool open) {
        prefs.setValue("filmstrip", open);
        applyLayout();
    });
    left->addWidget(filmToggle);
    captureTally = textLabel({}, dock, true);
    left->addWidget(captureTally);
    left->addStretch();
    connect(gallery, &Gallery::refreshed, this, [this] {
        const auto *first = gallery->recent()->item(0);
        lastCapture->setVisible(first);
        if (first) {
            // fill the button with a rounded crop, whatever the capture's aspect
            const qreal ratio = devicePixelRatioF();
            const QSize size = lastCapture->iconSize() * ratio;
            const auto source = first->icon().pixmap(size * 3)
                .scaled(size, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
            QPixmap thumb(size);
            thumb.fill(Qt::transparent);
            QPainter p(&thumb);
            p.setRenderHint(QPainter::Antialiasing);
            QPainterPath round;
            round.addRoundedRect(thumb.rect(), 12 * ratio, 12 * ratio);
            p.setClipPath(round);
            p.drawPixmap((size.width() - source.width()) / 2, (size.height() - source.height()) / 2, source);
            p.end();
            thumb.setDevicePixelRatio(ratio);
            lastCapture->setIcon(thumb);
            if (flyPending) flyToGallery(thumb);
        }
        flyPending = false;
        applyLayout();
        refreshFilters();
    });
    lastCapture->hide();

    modeStrip = new QWidget(dock);
    modeStrip->setFixedHeight(28);
    auto *chips = new QHBoxLayout(modeStrip);
    chips->setContentsMargins(0, 0, 0, 0);
    chips->setSpacing(4);
    chips->addStretch();
    for (int i = 0; i < 3; ++i) {
        auto *item = new QPushButton(modeStrip);
        item->setProperty("kind", "segment");
        item->setCheckable(true);
        item->setCursor(Qt::PointingHandCursor);
        connect(item, &QPushButton::clicked, this, [this, i] {
            if (current == Photo) burst->setValue(QList<int>{1, 3, 10}[i]);
            else if (current == Portrait) portraitBlur->setValue(QList<int>{0, 35, 70}[i]);
            else if (current == Video) mute->setChecked(i == 1);
            updateContext();
        });
        subModes << item;
        chips->addWidget(item);
    }
    modeNote = textLabel({}, modeStrip, true);
    chips->addWidget(modeNote);
    chips->addStretch();
    centre->addWidget(modeStrip);
    shutter = new Shutter(theme, dock);
    connect(shutter, &QPushButton::clicked, this, &Window::capture);
    centre->addWidget(shutter, 0, Qt::AlignHCenter);
    centre->addStretch();

    right->addStretch();
    storage = textLabel({}, dock, true);
    right->addWidget(storage);
    pause = button(tr("Pause"), "media-playback-pause");
    pause->setProperty("kind", "quiet");
    connect(pause, &QPushButton::clicked, &camera, &Camera::togglePause);
    right->addWidget(pause);
    contextAction = button(tr("Copy"), "copy");
    contextAction->setProperty("kind", "quiet");
    connect(contextAction, &QPushButton::clicked, this, [this] {
        if (current == Document) exportPages(true);
        else copyResult();
    });
    right->addWidget(contextAction);
    captureModeSwitch = iconButton(tr("Switch to video"), "camera-video", "round", dock);
    captureModeSwitch->setFixedSize(46, 46);
    connect(captureModeSwitch, &QPushButton::clicked, this, [this] { mode(current == Video ? Photo : Video); });
    right->addWidget(captureModeSwitch);
    switchCamera = iconButton(tr("Switch camera"), "switch-camera", "round", dock);
    switchCamera->setFixedSize(46, 46);
    connect(switchCamera, &QPushButton::clicked, this, [this] {
        if (devices->count() < 2) return;
        const int next = (devices->currentIndex() + 1) % devices->count();
        devices->setCurrentIndex(next);
        emit devices->activated(next);
    });
    right->addWidget(switchCamera);
    column->addWidget(dock);
}

QWidget *Window::section(QVBoxLayout *layout, const QString &title)
{
    auto *box = new QFrame(studio);
    box->setProperty("kind", "section");
    auto *column = new QVBoxLayout(box);
    column->setContentsMargins(12, 12, 12, 12);
    column->setSpacing(8);
    column->addWidget(caption(title, box));
    layout->addWidget(box);
    return box;
}

void Window::inspector()
{
    studio = new QWidget(cameraPage);
    studio->setObjectName("captureControlsPanel");
    studio->setAttribute(Qt::WA_StyledBackground);
    studio->setProperty("kind", "studio");
    studio->setProperty("docked", true);
    auto *column = new QVBoxLayout(studio);
    column->setContentsMargins(1, 12, 1, 12);
    column->setSpacing(8);
    auto *top = new QHBoxLayout;
    top->setContentsMargins(16, 0, 8, 0);
    top->addWidget(heading(tr("Studio"), studio, "title"), 1);
    closeControls = iconButton(tr("Close controls"), "close", "quiet", studio);
    connect(closeControls, &QPushButton::clicked, this, [this] { chooseStudio(false); });
    top->addWidget(closeControls);
    column->addLayout(top);
    auto *scroll = new QScrollArea(studio);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    auto *content = new QWidget(scroll);
    auto *sections = new QVBoxLayout(content);
    sections->setContentsMargins(11, 0, 15, 4);
    sections->setSpacing(10);
    controls(sections);
    sections->addStretch();
    scroll->setWidget(content);
    column->addWidget(scroll, 1);
    studio->hide();
}

void Window::refreshFilters()
{
    if (filterTiles.isEmpty()) return;
    QImage source;
    if (const auto *item = gallery->recent()->item(0)) source = item->icon().pixmap(192, 128).toImage();
    if (source.isNull()) {
        // a neutral scene with a warm subject, so each effect reads before the first capture
        source = QImage(192, 128, QImage::Format_RGB32);
        QPainter p(&source);
        QLinearGradient sky(0, 0, 192, 128);
        sky.setColorAt(0, QColor("#6f8fa8"));
        sky.setColorAt(1, QColor("#2b3440"));
        p.fillRect(source.rect(), sky);
        p.setPen(Qt::NoPen);
        p.setBrush(QColor("#d9a27a"));
        p.drawEllipse(QPointF(96, 54), 26, 28);
        p.setBrush(QColor("#4c6b4f"));
        p.drawEllipse(QPointF(96, 132), 62, 50);
    }
    source = source.scaled(144, 96, Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
    source = source.copy((source.width() - 144) / 2, (source.height() - 96) / 2, 144, 96)
                 .convertToFormat(QImage::Format_RGB32);
    for (int i = 0; i < filterTiles.size(); ++i) {
        Processing::Adjustments preview;
        if (i) preview.filter = filter->itemText(i);
        filterTiles[i]->setIcon(QPixmap::fromImage(Processing::adjust(source, preview)));
    }
}

void Window::chooseStudio(bool open)
{
    studioChosen = true;
    studioAuto = false;
    if (studioToggle->isChecked() != open) studioToggle->setChecked(open);
    else applyLayout();
}

void Window::flyToGallery(const QPixmap &picture)
{
    const int duration = theme.animation(380);
    if (!duration || !isVisible() || current > Barcode) return;
    auto *ghost = new QLabel(this);
    ghost->setScaledContents(true);
    ghost->setPixmap(picture);
    ghost->setAttribute(Qt::WA_TransparentForMouseEvents);
    QRect from(0, 0, 220, 220);
    from.moveCenter(stage->mapTo(this, stage->rect().center()));
    ghost->setGeometry(from);
    ghost->show();
    auto *motion = new QPropertyAnimation(ghost, "geometry", ghost);
    motion->setDuration(duration);
    motion->setStartValue(from);
    motion->setEndValue(QRect(lastCapture->mapTo(this, QPoint(2, 2)), lastCapture->iconSize()));
    motion->setEasingCurve(QEasingCurve::InOutCubic);
    connect(motion, &QPropertyAnimation::finished, ghost, &QObject::deleteLater);
    motion->start();
}

bool Window::eventFilter(QObject *watched, QEvent *event)
{
    if (watched == view->viewport() && event->type() == QEvent::MouseMove) stage->wake();
    return QWidget::eventFilter(watched, event);
}

void Window::controls(QVBoxLayout *layout)
{
    const auto formFor = [](QVBoxLayout *column) {
        auto *form = new QFormLayout;
        form->setRowWrapPolicy(QFormLayout::WrapLongRows);
        form->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
        form->setVerticalSpacing(8);
        column->addLayout(form);
        return form;
    };
    const auto body = [](QWidget *box) { return static_cast<QVBoxLayout *>(box->layout()); };

    auto *cameraSection = section(layout, tr("Camera"));
    connection = textLabel({}, cameraSection, true);
    connection->setProperty("kind", "privacy");
    body(cameraSection)->addWidget(connection);
    deviceForm = formFor(body(cameraSection));
    deviceForm->setRowWrapPolicy(QFormLayout::WrapAllRows);
    auto *form = deviceForm;

    modeSection = section(layout, tr("Capture"));
    modeHeading = modeSection->findChild<QLabel *>();
    auto *controlsLayout = body(modeSection);

    filterSection = section(layout, tr("Filters"));
    auto *gallery3 = new QGridLayout;
    gallery3->setContentsMargins(0, 0, 0, 0);
    gallery3->setSpacing(6);
    body(filterSection)->addLayout(gallery3);

    adjustSection = section(layout, tr("Adjustments"));
    hardwareForm = formFor(body(adjustSection));
    softwareAdjust = new QWidget(adjustSection);
    auto *adjust = new QFormLayout(softwareAdjust);
    adjust->setContentsMargins(0, 0, 0, 0);
    adjust->setRowWrapPolicy(QFormLayout::WrapAllRows);
    adjust->setFieldGrowthPolicy(QFormLayout::AllNonFixedFieldsGrow);
    body(adjustSection)->addWidget(softwareAdjust);

    auto *advancedSection = section(layout, tr("View"));
    auto *advancedToggle = new QPushButton(tr("Advanced"), advancedSection);
    advancedToggle->setProperty("kind", "disclosure");
    advancedToggle->setCheckable(true);
    advancedToggle->setCursor(Qt::PointingHandCursor);
    body(advancedSection)->addWidget(advancedToggle);
    auto *advanced = new QWidget(advancedSection);
    auto *preview = new QFormLayout(advanced);
    preview->setContentsMargins(0, 0, 0, 0);
    preview->setRowWrapPolicy(QFormLayout::WrapLongRows);
    advanced->hide();
    body(advancedSection)->addWidget(advanced);
    connect(advancedToggle, &QPushButton::toggled, advanced, &QWidget::setVisible);

    devices = combo(form, tr("Device"), {});
    devices->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    devices->setMinimumContentsLength(10);
    formats = combo(form, tr("Resolution"), {});
    frameRates = combo(form, tr("Frame rate cap"), {});
    auto *tiles = new QGridLayout;
    tiles->setSpacing(6);
    body(advancedSection)->insertLayout(1, tiles);
    grid = toggleTile(tr("Grid"), "composition-grid", advancedSection);
    mirror = toggleTile(tr("Mirror"), "mirror", advancedSection);
    fill = toggleTile(tr("Fill"), "fill", advancedSection);
    framing = toggleTile(tr("Guides"), "framing", advancedSection);
    histogram = toggleTile(tr("Histogram"), "histogram", advancedSection);
    int slot = 0;
    for (auto *tile : {grid, mirror, fill, framing, histogram}) {
        tiles->addWidget(tile, slot / 2, slot % 2, 1, slot == 4 ? 2 : 1);
        ++slot;
    }
    for (auto *toggle : {grid, mirror, fill}) {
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
    framing->setChecked(prefs.value("framingGuides", true).toBool());
    view->framing = framing->isChecked();
    connect(framing, &QCheckBox::toggled, this, [this](bool checked) {
        view->framing = checked;
        prefs.setValue("framingGuides", checked);
        view->viewport()->update();
    });
    connect(histogram, &QAbstractButton::toggled, this, [this](bool checked) {
        ++analysisRevision;
        if (!checked) { view->histogram.clear(); view->viewport()->update(); }
    });
    rotation = combo(preview, tr("Preview rotation"), {"0°", "90°", "180°", "270°"});
    connect(rotation, &QComboBox::currentIndexChanged, this, [this](int index) {
        view->rotation = index * 90;
        view->layoutVideo();
    });
    focus = spin(hardwareForm, tr("Manual focus (%)"), 0, 100, 50);
    exposure = spin(hardwareForm, tr("Exposure EV × 10"), -30, 30, 0);
    white = spin(hardwareForm, tr("White balance (K)"), 0, 10000, 0);
    white->setSingleStep(100);
    white->setSpecialValueText(tr("Auto"));
    hardwareZoom = spin(hardwareForm, tr("Camera zoom (%)"), 100, 400, 100);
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
        auto *field = adjustment(hardwareForm, title, 0, 100, 0);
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
    filter->hide();
    adjust->setRowVisible(filter, false);
    for (int i = 0; i < filter->count(); ++i) {
        auto *item = new QToolButton(filterSection);
        item->setAccessibleName(filter->itemText(i));
        const auto name = filter->itemText(i);
        item->setText(i == 0 ? tr("Original") : name == "Auto exposure" ? tr("Auto") : name == "Monochrome" ? tr("Mono") : name);
        item->setToolButtonStyle(Qt::ToolButtonTextUnderIcon);
        item->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
        item->setToolTip(filter->itemText(i));
        item->setProperty("kind", "filter");
        item->setProperty("filterIndex", i);
        item->setCheckable(true);
        item->setIconSize(QSize(72, 48));
        item->setCursor(Qt::PointingHandCursor);
        connect(item, &QToolButton::clicked, this, [this, i] {
            filter->setCurrentIndex(i);
            updateQuickControls();
        });
        filterTiles << item;
        gallery3->addWidget(item, i / 3, i % 3);
    }
    connect(filter, &QComboBox::currentIndexChanged, this, &Window::updateQuickControls);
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
    controlsLayout->addWidget(portraitControls);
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
    mute = toggleTile(tr("Mute microphone"), "mute", this);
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
    documents->setContentsMargins(0, 0, 0, 0);
    documents->addWidget(textLabel(tr("Scanned pages"), this, true));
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
    connect(up, &QPushButton::clicked, this, [this] { movePage(-1); });
    connect(down, &QPushButton::clicked, this, [this] { movePage(1); });
    connect(remove, &QPushButton::clicked, this, [this] { removePage(); });
    auto *pdf = button(tr("Export PDF"), "scanner");
    auto *png = button(tr("Export page"));
    documents->addWidget(pdf);
    documents->addWidget(png);
    connect(pdf, &QPushButton::clicked, this, [this] { exportPages(true); });
    connect(png, &QPushButton::clicked, this, [this] { exportPages(false); });
    auto *ocr = button(tr("Recognize page text"), "view-barcode");
    ocr->setVisible(!QStandardPaths::findExecutable("tesseract").isEmpty());
    connect(ocr, &QPushButton::clicked, this, &Window::recognizePage);
    documents->addWidget(ocr);
    controlsLayout->addWidget(docControls);

    qrControls = new QWidget(this);
    auto *codes = new QVBoxLayout(qrControls);
    codes->setContentsMargins(0, 0, 0, 0);
    codes->addWidget(textLabel(tr("Scan history"), this, true));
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
    connect(copy, &QPushButton::clicked, this, [this] { copyResult(); });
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
        if (askConfirm(this, tr("Open scanned link?"), url.toString(QUrl::FullyEncoded), tr("Open link")))
            QDesktopServices::openUrl(url);
    });
    controlsLayout->addWidget(qrControls);
    connect(gridTile, &QToolButton::clicked, grid, &QAbstractButton::setChecked);
    connect(grid, &QAbstractButton::toggled, this, &Window::updateQuickControls);
    connect(mirrorBadge, &QToolButton::clicked, mirror, &QAbstractButton::setChecked);
    connect(mirror, &QAbstractButton::toggled, this, &Window::updateQuickControls);
    const auto choices = [this](QToolButton *tile, QComboBox *source) {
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
    choices(resolutionBadge, formats);
    choices(fpsBadge, frameRates);
    choices(timerTile, timer);
    choices(aspectTile, aspect);
    connect(burst, &QSpinBox::valueChanged, this, &Window::updateContext);
    connect(portraitBlur, &QSpinBox::valueChanged, this, &Window::updateContext);
    connect(history, &QListWidget::currentItemChanged, this, &Window::updateContext);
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
    const auto hint = [this](QWidget *control, const QString &label, int index) {
        const auto key = shortcutEditors[index]->text();
        control->setToolTip(key.isEmpty() ? label : tr("%1  (%2)").arg(label, key));
    };
    if (nav.size() == 7) {
        hint(nav[Photo], tr("Photo"), 2);
        hint(nav[Video], tr("Video"), 3);
        hint(nav[Document], tr("Documents"), 4);
        hint(nav[Media], tr("Gallery"), 5);
        hint(nav[Settings], tr("Settings"), 8);
    }
    auto *escape = new QShortcut(QKeySequence(Qt::Key_Escape), this);
    connect(escape, &QShortcut::activated, this, [this] {
        if (current >= Media) mode(lastCameraMode);
        else if (isFullScreen()) fullscreen();
        else if (selfTimer.isActive()) capture();
        else if (studioToggle->isChecked()) chooseStudio(false);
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
        devices->addItem(available[i].description().section(": ", 0, 0), available[i].id());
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
    feedback->setProperty("status", error ? "error" : "active");
    feedback->style()->unpolish(feedback);
    feedback->style()->polish(feedback);
    feedback->setVisible(!message.isEmpty());
    placeNotice();
}

void Window::placeNotice()
{
    if (!feedback || feedback->isHidden()) return;
    const int w = qMin(width() - 40, feedback->fontMetrics().horizontalAdvance(feedback->text()) + 40);
    const int h = qMax(36, feedback->heightForWidth(w));
    const int clear = current <= Barcode && dock->isVisible() ? dock->height() + 26 : 18;
    feedback->setGeometry((width() - w) / 2, height() - h - clear, w, h);
    feedback->raise();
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
    const auto node = available.isEmpty() ? QString() : QString::fromUtf8(camera.device()->cameraDevice().id());
    const bool denied = node.startsWith("/dev/") && !QFileInfo(node).isReadable();
    view->message = ready ? QString() : wanted ? tr("Waiting for camera frames…") :
        available.isEmpty() ? tr("No compatible camera found") : tr("Start the camera to use the viewfinder");
    view->viewport()->update();
    const auto state = dmon_camera_standby(ready, wanted, !available.isEmpty(), !cameraFailure.isEmpty());
    const bool live = state == StandbyState::Live;
    standby->setVisible(!live);
    if (live && !wasLive && isVisible()) reveal->play();
    wasLive = live;
    stage->setLive(live);
    QString title = tr("Ready when you are.");
    QString detail = tr("Start your camera to capture your perspective.");
    QString note = tr("Camera is off. Nothing is being captured.");
    QString pill = tr("Standby");
    auto dot = StatusDot::Standby;
    switch (state) {
    case StandbyState::Ready: break;
    case StandbyState::Starting:
        title = tr("Starting camera…");
        detail = tr("Waiting for the first frame from %1.").arg(shortName);
        note = tr("The camera is being opened.");
        pill = tr("Initializing");
        dot = StatusDot::Starting;
        break;
    case StandbyState::Unavailable:
        title = tr("No camera connected");
        detail = tr("Connect a compatible camera to begin.");
        note.clear();
        pill = tr("Disconnected");
        dot = StatusDot::Disconnected;
        break;
    case StandbyState::Failed:
        title = tr("Camera unavailable");
        detail = cameraFailure;
        note.clear();
        pill = tr("Camera error");
        dot = StatusDot::Error;
        break;
    case StandbyState::Live:
        cameraFailure.clear();
        pill = tr("Camera active");
        dot = StatusDot::Active;
        break;
    }
    if (denied && !live) {
        title = tr("Camera access denied");
        detail = tr("You do not have permission to open %1. Check your video group membership.").arg(node);
        pill = tr("Access denied");
        dot = StatusDot::Error;
    }
    const auto seconds = camera.duration() / 1000;
    const auto clock = QString("%1:%2").arg(seconds / 60, 2, 10, QChar('0')).arg(seconds % 60, 2, 10, QChar('0'));
    if (recording) {
        pill = (camera.paused() ? tr("Paused %1") : tr("Recording %1")).arg(clock);
        dot = StatusDot::Recording;
    }
    statusDot->set(dot);
    activity->setText(pill);
    activity->setToolTip(cameraName);
    connection->setText(available.isEmpty() ? tr("No device found") : denied ? tr("Permission denied") :
                        live ? tr("Connected · streaming") : tr("Connected · off"));
    standbyTitle->setText(title);
    standbyDescription->setText(detail);
    privacy->setText(note);
    privacy->setVisible(!note.isEmpty());
    aperture->present(state == StandbyState::Starting, state == StandbyState::Failed || state == StandbyState::Unavailable || denied);
    startCamera->setText(state == StandbyState::Failed ? tr("Try again") : tr("Enable Camera"));
    startCamera->setVisible(!wanted && !available.isEmpty() && !live);
    startCamera->setEnabled(current <= Barcode && !wanted && !available.isEmpty());
    power->setVisible(wanted && current <= Barcode && !recording && !camera.videoBusy());
    const auto shutterText = selfTimer.isActive() ? tr("Cancel · %1 s").arg(countdown) :
        recording ? tr("Stop recording") : takingVideo ? tr("Record") :
        current == Document ? tr("Scan page") : tr("Capture photo");
    shutter->setAccessibleName(shutterText);
    shutter->setToolTip(shutterText);
    static_cast<Shutter *>(shutter)->appearance(takingVideo, recording, selfTimer.isActive());
    captureModeSwitch->setEnabled(!busy);
    captureModeSwitch->setIcon(cameraIcon(takingVideo ? "camera-photo" : "camera-video", theme.color("fg")));
    captureModeSwitch->setAccessibleName(takingVideo ? tr("Switch to photo") : tr("Switch to video"));
    captureModeSwitch->setToolTip(captureModeSwitch->accessibleName());
    resolutionBadge->setEnabled(!busy && !supportedFormats.isEmpty());
    fpsBadge->setEnabled(!camera.videoBusy() && frameRates->count() > 1);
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
    storage->setVisible(recording && width() >= 900);
    audioMeter->setVisible(recording && withAudio() && !camera.paused());
    pause->setText(camera.paused() ? tr("Resume") : tr("Pause"));
    devices->setEnabled(!busy && !available.isEmpty());
    lastCapture->setEnabled(!busy);
    gallery->recent()->setEnabled(!busy);
    formats->setEnabled(!busy && !supportedFormats.isEmpty());
    mics->setEnabled(!camera.videoBusy());
    encoders->setEnabled(!camera.videoBusy());
    frameRates->setEnabled(!camera.videoBusy() && frameRates->count() > 1);
    const auto *device = camera.device();
    const auto features = device->supportedFeatures();
    if (ready && features.testFlag(QCamera::Feature::CustomFocusPoint))
        view->focusAt = [this](QPointF location) { camera.device()->setCustomFocusPoint(location); };
    else {
        view->focusAt = {};
        view->focusPoint = {-1, -1};
    }
    deviceForm->setRowVisible(frameRates, takingVideo);
    const auto visible = [this](QWidget *field, bool show) { hardwareForm->setRowVisible(field, show); };
    visible(focus, ready && features.testFlag(QCamera::Feature::FocusDistance) && device->isFocusModeSupported(QCamera::FocusModeManual));
    visible(exposure, ready && features.testFlag(QCamera::Feature::ExposureCompensation));
    visible(white, ready && features.testFlag(QCamera::Feature::ColorTemperature));
    visible(hardwareZoom, ready && device->maximumZoomFactor() > device->minimumZoomFactor());
    if (!hardwareZoom->isHidden()) {
        const QSignalBlocker block(hardwareZoom);
        hardwareZoom->setRange(qRound(device->minimumZoomFactor() * 100), qRound(device->maximumZoomFactor() * 100));
        if (!hardwareZoom->hasFocus()) hardwareZoom->setValue(qRound(device->zoomFactor() * 100));
    }
    updateQuickControls();
    if (closing && !busy) QTimer::singleShot(0, this, &QWidget::close);
}

void Window::updateHardware()
{
    const auto id = camera.device()->cameraDevice().id();
    for (auto *field : std::as_const(v4lControls)) {
        const auto kind = static_cast<V4L2Controls::Control>(field->property("hardwareControl").toInt());
        const auto values = V4L2Controls::read(id, kind);
        hardwareForm->setRowVisible(field, values.has_value());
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
    // scanning modes put their results in the inspector, so open it for them in small windows
    if (current != previous) {
        const bool results = current == Barcode || current == Document;
        if (results && !studioToggle->isChecked()) {
            studioAuto = true;
            studioToggle->setChecked(true);
        } else if (!results && studioAuto) {
            studioAuto = false;
            studioToggle->setChecked(false);
        }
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
    modeHeading->setText((current == Video ? tr("Video") : current == Document ? tr("Scanned document") :
                         current == Barcode ? tr("Code scanner") : current == Portrait ? tr("Portrait") : tr("Capture")).toUpper());
    view->reticle = current == Barcode;
    view->scanning = current == Document;
    updateQuickControls();
    view->aspect = current == Photo || current == Portrait ?
        QList<qreal>{0, 4.0 / 3, 16.0 / 9, 1, 3.0 / 2}.value(aspect->currentIndex()) : 0;
    if (current == Portrait) status(tr("Keep the subject near the centre when using portrait effects."));
    else status({});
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
    flyPending = current <= Document;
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
    Dialog dialogue(this, tr("Adjust corners"), tr("Drag the four points to the edges of the page."));
    auto *layout = new QHBoxLayout;
    dialogue.body->addLayout(layout);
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
    auto *cancel = dialogue.action(tr("Cancel"), {}, "quiet");
    auto *accept = dialogue.action(tr("Add page"), "check", "primary");
    connect(cancel, &QPushButton::clicked, &dialogue, &QDialog::reject);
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
        updateContext();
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
        Dialog dialog(this, tr("Recognized text"), tr("Read on this computer."));
        auto *body = new QPlainTextEdit(result.first, &dialog);
        body->setAccessibleName(tr("Recognized text"));
        dialog.body->addWidget(body);
        auto *copy = dialog.action(tr("Copy text"), "copy", "primary");
        connect(copy, &QPushButton::clicked, &dialog, [body] { QApplication::clipboard()->setText(body->toPlainText()); });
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
    Dialog dialog(this, tr("Compare portrait"));
    auto *preview = new QLabel(&dialog);
    preview->setAlignment(Qt::AlignCenter);
    preview->setPixmap(QPixmap::fromImage(portraitResult));
    dialog.body->addWidget(preview);
    auto *toggle = dialog.action(tr("Show before effects"), "reset", "quiet");
    toggle->setCheckable(true);
    connect(toggle, &QPushButton::toggled, &dialog, [=, this](bool original) {
        preview->setPixmap(QPixmap::fromImage(original ? portraitOriginal : portraitResult));
        toggle->setText(original ? tr("Show after effects") : tr("Show before effects"));
    });
    dialog.exec();
}

void Window::resizeEvent(QResizeEvent *event)
{
    QWidget::resizeEvent(event);
    // until the user chooses, the inspector follows the window size
    if (studioToggle && !studioChosen) {
        const QSignalBlocker quiet(studioToggle);
        studioToggle->setChecked(studioAuto || dmon_camera_layout(width(), height(), isFullScreen(), false).studioOpen);
    }
    applyLayout();
}

void Window::applyLayout()
{
    if (!masthead || !studio || !filmstrip || nav.size() != 7) return;
    const bool full = isFullScreen();
    const auto metrics = dmon_camera_layout(width(), height(), full, prefs.value("compactDensity", false).toBool());
    view->distractionFree = full;
    appName->setVisible(width() >= 700);
    const bool expanded = railToggle->isChecked() && !metrics.compact && width() >= 1100;
    rail->setFixedWidth(expanded ? 184 : metrics.railWidth);
    storageCard->setVisible(expanded && height() >= 640);
    cameraLayout->setContentsMargins(full ? 0 : 10, full ? 0 : 10, full ? 0 : 10, full ? 0 : 10);
    rail->setVisible(!full);
    railToggle->setVisible(width() >= 1100 && !metrics.compact);
    for (auto *item : std::as_const(nav)) {
        item->setText(expanded ? item->property("label").toString() : QString());
        if (item->property("expanded").toBool() != expanded) {
            item->setProperty("expanded", expanded);
            item->style()->unpolish(item);
            item->style()->polish(item);
        }
    }
    masthead->setVisible(!full || current >= Media);
    const bool wide = metrics.wide;
    if (wide != wideStudio) {
        wideStudio = wide;
        if (wide) {
            studio->setParent(cameraPage);
            cameraLayout->addWidget(studio);
        } else {
            studio->setParent(stage);
            studio->setMinimumWidth(0);
            studio->setMaximumWidth(QWIDGETSIZE_MAX);
        }
        studio->setProperty("docked", wide);
        studio->style()->unpolish(studio);
        studio->style()->polish(studio);
        stage->attachInspector(studio);
    }
    if (wide) studio->setFixedWidth(metrics.studioWidth);
    const bool details = current <= Barcode && !full && studioToggle->isChecked();
    studioToggle->setVisible(current <= Barcode);
    if (wide) studio->setVisible(details);
    else stage->showInspector(details);
    const int count = gallery->captureCount();
    captureTally->setText(count == 1 ? tr("1 capture") : count ? tr("%1 captures").arg(count) : QString());
    captureTally->setVisible(count && width() >= 1000);
    filmToggle->setVisible(count && metrics.showFilmstrip);
    filmstrip->setVisible(count && metrics.showFilmstrip && filmToggle->isChecked());
    dock->setVisible(!full || camera.recording());
    updateQuickControls();
    placeNotice();
}

// A combo box offered as a submenu, so menus and the inspector share one state.
void Window::choiceMenu(QMenu *menu, const QString &title, const QString &icon, QComboBox *source)
{
    if (!source->count()) return;
    auto *sub = menu->addMenu(inkIcon(icon), title);
    for (int i = 0; i < source->count(); ++i) {
        auto *action = sub->addAction(source->itemText(i));
        action->setCheckable(true);
        action->setChecked(i == source->currentIndex());
        action->setEnabled(source->isEnabled());
        connect(action, &QAction::triggered, source, [source, i] {
            source->setCurrentIndex(i);
            emit source->activated(i);
        });
    }
}

void Window::popup(QMenu *menu, const QPoint &at)
{
    if (menu->actions().isEmpty()) { delete menu; return; }
    menu->setAttribute(Qt::WA_DeleteOnClose);
    menu->popup(at);
}

void Window::stageMenu(const QPoint &at)
{
    auto *menu = new QMenu(this);
    menu->setObjectName("viewfinderMenu");
    const auto add = [&](const QString &icon, const QString &text, const std::function<void()> &run) {
        auto *action = menu->addAction(inkIcon(icon), text);
        connect(action, &QAction::triggered, this, run);
        return action;
    };
    const auto toggle = [&](const QString &text, QAbstractButton *model) {
        auto *action = menu->addAction(text);
        action->setCheckable(true);
        action->setChecked(model->isChecked());
        connect(action, &QAction::triggered, model, [model](bool on) { model->setChecked(on); });
    };
    if (current != Barcode && shutter->isEnabled())
        add(current == Video ? "camera-video" : "camera-photo", shutter->accessibleName(), [this] { capture(); });
    if (wanted || camera.active())
        add("media-playback-stop", tr("Stop camera"), [this] { toggleCamera(); })->setEnabled(!camera.videoBusy());
    else add("camera-photo", tr("Enable Camera"), [this] { toggleCamera(); })->setEnabled(startCamera->isEnabled());
    menu->addSeparator();
    if (current == Photo || current == Portrait) {
        choiceMenu(menu, tr("Timer"), "timer", timer);
        choiceMenu(menu, tr("Aspect ratio"), "aspect", aspect);
    }
    choiceMenu(menu, tr("Resolution"), "resolution", formats);
    if (current == Video) choiceMenu(menu, tr("Frame rate"), "camera-video", frameRates);
    choiceMenu(menu, tr("Rotate preview"), "rotate", rotation);
    menu->addSeparator();
    toggle(tr("Composition grid"), grid);
    toggle(tr("Mirror preview"), mirror);
    toggle(tr("Fill the frame"), fill);
    toggle(tr("Framing guides"), framing);
    toggle(tr("Luminance histogram"), histogram);
    menu->addSeparator();
    if (current == Photo || current == Portrait) add("reset", tr("Reset adjustments"), [this] { resetAdjustments(); });
    add("configure", studioToggle->isChecked() ? tr("Hide studio") : tr("Show studio"),
        [this] { chooseStudio(!studioToggle->isChecked()); });
    add("view-fullscreen", isFullScreen() ? tr("Leave fullscreen") : tr("Fullscreen"), [this] { fullscreen(); })
        ->setShortcut(Qt::Key_F11);
    popup(menu, at);
}

void Window::resetAdjustments()
{
    for (auto *control : {digitalZoom, brightness, contrast, saturation, intensity}) control->reset();
    filter->setCurrentIndex(0);
    updateQuickControls();
}

void Window::contextMenus()
{
    const auto on = [this](QWidget *widget, const std::function<void(const QPoint &)> &show) {
        widget->setContextMenuPolicy(Qt::CustomContextMenu);
        connect(widget, &QWidget::customContextMenuRequested, this,
                [widget, show](const QPoint &at) { show(widget->mapToGlobal(at)); });
    };
    view->setContextMenuPolicy(Qt::NoContextMenu);
    view->viewport()->setContextMenuPolicy(Qt::NoContextMenu);
    on(stage, [this](const QPoint &at) { stageMenu(at); });

    on(lastCapture, [this](const QPoint &at) {
        const auto *item = gallery->recent()->item(0);
        if (!item) return;
        auto *menu = gallery->menu({item->data(Qt::UserRole).toString()}, this);
        menu->setObjectName("latestMenu");
        popup(menu, at);
    });
    on(shutter, [this](const QPoint &at) {
        if (current != Photo && current != Portrait) return;
        auto *menu = new QMenu(this);
        menu->setObjectName("shutterMenu");
        choiceMenu(menu, tr("Timer"), "timer", timer);
        auto *bursts = menu->addMenu(inkIcon("camera-photo"), tr("Burst"));
        for (const int count : {1, 3, 5, 10}) {
            auto *action = bursts->addAction(count == 1 ? tr("Single shot") : tr("%1 photos").arg(count));
            action->setCheckable(true);
            action->setChecked(burst->value() == count);
            connect(action, &QAction::triggered, this, [this, count] { burst->setValue(count); });
        }
        popup(menu, at);
    });
    on(documentPages, [this](const QPoint &at) {
        auto *menu = new QMenu(this);
        menu->setObjectName("pagesMenu");
        const int row = documentPages->currentRow();
        const auto add = [&](const QString &icon, const QString &text, bool enabled, const std::function<void()> &run) {
            auto *action = menu->addAction(inkIcon(icon), text);
            action->setEnabled(enabled);
            connect(action, &QAction::triggered, this, run);
        };
        add("up", tr("Move up"), row > 0, [this] { movePage(-1); });
        add("down", tr("Move down"), row >= 0 && row + 1 < scans.size(), [this] { movePage(1); });
        menu->addSeparator();
        add("open", tr("Export page…"), row >= 0, [this] { exportPages(false); });
        add("scanner", tr("Export all as PDF…"), !scans.isEmpty(), [this] { exportPages(true); });
        if (!QStandardPaths::findExecutable("tesseract").isEmpty())
            add("view-barcode", tr("Recognize text"), row >= 0, [this] { recognizePage(); });
        menu->addSeparator();
        add("trash", tr("Remove page"), row >= 0, [this] { removePage(); });
        popup(menu, at);
    });
    on(history, [this](const QPoint &at) {
        auto *menu = new QMenu(this);
        menu->setObjectName("historyMenu");
        auto *item = history->currentItem();
        const auto add = [&](const QString &icon, const QString &text, bool enabled, const std::function<void()> &run) {
            auto *action = menu->addAction(inkIcon(icon), text);
            action->setEnabled(enabled);
            connect(action, &QAction::triggered, this, run);
        };
        add("copy", tr("Copy result"), item, [this] { copyResult(); });
        add("open", tr("Open link…"), openLink->isEnabled(), [this] { openLink->click(); });
        menu->addSeparator();
        add("close", tr("Remove from history"), item, [this] { delete history->takeItem(history->currentRow()); updateContext(); });
        add("trash", tr("Clear history"), history->count(), [this] { history->clear(); decodedContent->clear(); updateContext(); });
        popup(menu, at);
    });
    on(rail, [this](const QPoint &at) {
        auto *menu = new QMenu(this);
        auto *labels = menu->addAction(tr("Show labels"));
        labels->setCheckable(true);
        labels->setChecked(prefs.value("railExpanded", true).toBool());
        connect(labels, &QAction::triggered, this, [this](bool show) { railToggle->setChecked(show); });
        popup(menu, at);
    });
    const auto key = [this](QWidget *owner, const QKeySequence &sequence, const std::function<void()> &run) {
        auto *shortcut = new QShortcut(sequence, owner);
        shortcut->setContext(Qt::WidgetShortcut);
        connect(shortcut, &QShortcut::activated, this, run);
    };
    key(documentPages, Qt::Key_Delete, [this] { removePage(); });
    key(history, QKeySequence::Copy, [this] { copyResult(); });
}

void Window::movePage(int delta)
{
    const int from = documentPages->currentRow(), to = from + delta;
    if (from < 0 || to < 0 || to >= scans.size()) return;
    scans.move(from, to);
    auto *item = documentPages->takeItem(from);
    documentPages->insertItem(to, item);
    documentPages->setCurrentRow(to);
}

void Window::removePage()
{
    const int row = documentPages->currentRow();
    if (row < 0 || row >= scans.size()) return;
    scans.remove(row);
    delete documentPages->takeItem(row);
    updateContext();
}

void Window::copyResult()
{
    if (const auto *item = history->currentItem()) {
        QApplication::clipboard()->setText(item->text());
        status(tr("Result copied"));
    }
}

QToolButton *Window::toggleTile(const QString &title, const QString &icon, QWidget *parent)
{
    auto *tile = new QToolButton(parent);
    tile->setText(title);
    tile->setAccessibleName(title);
    tile->setCheckable(true);
    tile->setProperty("kind", "tile");
    tile->setToolButtonStyle(Qt::ToolButtonTextBesideIcon);
    tile->setSizePolicy(QSizePolicy::Expanding, QSizePolicy::Fixed);
    tile->setIconSize(QSize(17, 17));
    tile->setCursor(Qt::PointingHandCursor);
    const auto draw = [this, tile, icon] { tile->setIcon(cameraIcon(icon, theme.color(tile->isChecked() ? "on_accent" : "fg"))); };
    draw();
    connect(&theme, &DmonTheme::changed, tile, draw);
    connect(tile, &QToolButton::toggled, tile, draw);
    return tile;
}

void Window::updateQuickControls()
{
    if (!toolbar || !filterSection) return;
    const bool still = current == Photo || current == Portrait;
    const bool full = isFullScreen();
    timerTile->setVisible(still && !full);
    aspectTile->setVisible(still && !full);
    gridTile->setVisible(!full);
    mirrorBadge->setVisible(!full);
    resolutionBadge->setVisible(!full && !supportedFormats.isEmpty());
    fpsBadge->setVisible(!full && current == Video && frameRates->count() > 1);
    const QList<QPair<QToolButton *, QString>> words{
        {timerTile, timer->currentIndex() > 0 ? QList<QString>{"", "3s", "5s", "10s"}.value(timer->currentIndex()) : tr("Timer")},
        {aspectTile, aspect->currentIndex() > 0 ? aspect->currentText() : tr("Ratio")},
        {gridTile, tr("Grid")}, {mirrorBadge, tr("Mirror")},
        {resolutionBadge, view->sink()->videoSize().isValid() && camera.hasFrame() ?
             tr("%1p").arg(view->sink()->videoSize().height()) : tr("Size")},
        {fpsBadge, frameRates->currentData().toDouble() > 0 ? tr("%1 fps").arg(frameRates->currentData().toDouble()) : tr("Rate")}};
    const auto label = [&](bool show) {
        for (const auto &[control, text] : words) {
            control->setText(text);
            control->setToolButtonStyle(show ? Qt::ToolButtonTextBesideIcon : Qt::ToolButtonIconOnly);
        }
        toolbar->layout()->activate();
    };
    // names beside the icons whenever the viewfinder can hold them
    const bool overlaid = studio->parentWidget() == stage && !studio->isHidden();
    const int room = stage->width() - 28 - (overlaid ? studio->width() : 0);
    label(true);
    if (toolbar->sizeHint().width() > room) label(false);
    gridTile->setChecked(grid->isChecked());
    mirrorBadge->setChecked(mirror->isChecked());
    filterSection->setVisible(still);
    softwareAdjust->setVisible(still);
    bool hardware = false;
    for (int row = 0; row < hardwareForm->rowCount(); ++row) hardware |= hardwareForm->isRowVisible(row);
    adjustSection->setVisible(still || hardware);
    for (auto *item : std::as_const(filterTiles))
        item->setChecked(item->property("filterIndex").toInt() == filter->currentIndex());
    updateContext();
    toolbar->layout()->activate();
    stage->place();
}

// The capture dock and viewfinder chip say what this mode will do next.
void Window::updateContext()
{
    if (!modeStrip || !chip) return;
    const bool recording = camera.recording();
    QStringList labels;
    QString note;
    int chosen = -1;
    if (recording) {
        note = activity->text();
    } else if (selfTimer.isActive()) {
        note = tr("Capturing in %1 s").arg(countdown);
    } else if (processing) {
        note = tr("Processing capture…");
    } else if (current == Photo) {
        labels = {tr("Single"), tr("Burst 3"), tr("Burst 10")};
        chosen = burst->value() == 1 ? 0 : burst->value() == 3 ? 1 : burst->value() == 10 ? 2 : -1;
    } else if (current == Portrait) {
        labels = {tr("Natural"), tr("Soft blur"), tr("Strong blur")};
        chosen = portraitBlur->value() == 0 ? 0 : portraitBlur->value() == 35 ? 1 : portraitBlur->value() == 70 ? 2 : -1;
    } else if (current == Video) {
        if (withAudio()) {
            labels = {tr("Sound on"), tr("Muted")};
            chosen = mute->isChecked() ? 1 : 0;
        } else note = tr("No microphone");
    } else if (current == Document) {
        note = scans.isEmpty() ? tr("Fit the whole page in the frame") : tr("%n page(s) ready", nullptr, int(scans.size()));
    } else if (current == Barcode) {
        note = tr("Point the camera at a code");
    }
    for (qsizetype i = 0; i < subModes.size(); ++i) {
        subModes[i]->setVisible(i < labels.size());
        if (i < labels.size()) subModes[i]->setText(labels[i]);
        subModes[i]->setChecked(i == chosen);
    }
    modeNote->setText(note);
    modeNote->setVisible(!note.isEmpty());

    shutter->setVisible(current != Barcode);
    const bool busy = camera.videoBusy() || camera.takingPhoto() || processing || selfTimer.isActive();
    captureModeSwitch->setVisible(!busy && (current == Photo || current == Video));
    switchCamera->setVisible(available.size() > 1 && !busy);
    const bool document = current == Document && !scans.isEmpty();
    const bool code = current == Barcode && history->currentItem();
    contextAction->setVisible(document || code);
    contextAction->setText(document ? tr("Export PDF") : tr("Copy result"));
    contextAction->setAccessibleName(contextAction->text());
    contextAction->setIcon(cameraIcon(document ? "scanner" : "copy", theme.color("fg2")));

    QStringList facts;
    const bool live = camera.active() && camera.hasFrame();
    const QSize size = view->sink()->videoSize();
    if (live && size.isValid()) facts << tr("%1 × %2").arg(size.width()).arg(size.height());
    const double fps = frameRates->currentData().toDouble();
    if (live && fps > 0) facts << tr("%1 fps").arg(fps);
    if (!freeSpace.isEmpty() && storageCard->isHidden()) facts << freeSpace;  // else the sidebar shows it
    if (live) facts.prepend(tr("● LIVE"));
    chip->setText(facts.join("  ·  "));
    chip->setVisible(!facts.isEmpty());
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
