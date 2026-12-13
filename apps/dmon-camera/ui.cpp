#include "ui.h"

#include <QAction>
#include <QApplication>
#include <QFont>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QPainter>
#include <QPushButton>
#include <QSignalBlocker>
#include <QSlider>
#include <QSpinBox>
#include <QVBoxLayout>
#include <utility>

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
    } else if (name == "mirror") {
        p.drawPolyline(QPolygonF{{9.5, 7}, {3.5, 17}, {9.5, 17}, {9.5, 7}});
        p.drawPolyline(QPolygonF{{14.5, 7}, {20.5, 17}, {14.5, 17}, {14.5, 7}});
        line(12, 4, 12, 20);
    } else if (name == "resolution") {
        rect(3, 5, 18, 13); line(8, 21, 16, 21); line(12, 18, 12, 21);
    } else if (name == "filmstrip") {
        rect(3, 6, 18, 12); line(8, 6, 8, 18); line(16, 6, 16, 18);
    } else if (name == "sidebar") {
        rect(3, 5, 18, 14); line(9, 5, 9, 19);
    } else if (name == "switch-camera") {
        p.drawArc(QRectF(5, 5, 14, 14), 30 * 16, 150 * 16);
        p.drawArc(QRectF(5, 5, 14, 14), 210 * 16, 150 * 16);
        p.drawPolyline(QPolygonF{{17.5, 4.5}, {18.2, 8.6}, {14, 8.8}});
        p.drawPolyline(QPolygonF{{6.5, 19.5}, {5.8, 15.4}, {10, 15.2}});
    } else if (name == "copy") {
        rect(8, 8, 12, 12);
        p.drawPolyline(QPolygonF{{5, 16}, {4, 16}, {4, 4}, {16, 4}, {16, 5}});
    } else if (name == "open") {
        p.drawPolyline(QPolygonF{{13, 5}, {19, 5}, {19, 11}});
        line(19, 5, 11, 13);
        p.drawPolyline(QPolygonF{{10, 6}, {5, 6}, {5, 19}, {18, 19}, {18, 14}});
    } else if (name == "edit") {
        p.drawPolygon(QPolygonF{{4, 20}, {5, 15.5}, {15.5, 5}, {19, 8.5}, {8.5, 19}});
        line(13.5, 7, 17, 10.5);
    } else if (name == "rename") {
        rect(3, 8, 18, 8); line(14, 5, 14, 19); line(12, 5, 16, 5); line(12, 19, 16, 19);
    } else if (name == "star" || name == "star-filled") {
        const QPolygonF star{{12, 3.5}, {14.6, 9}, {20.5, 9.7}, {16.2, 13.8}, {17.3, 19.7}, {12, 16.8},
                             {6.7, 19.7}, {7.8, 13.8}, {3.5, 9.7}, {9.4, 9}};
        if (name == "star-filled") p.setBrush(ink);
        p.drawPolygon(star);
    } else if (name == "mail") {
        rect(3, 6, 18, 12); p.drawPolyline(QPolygonF{{3.5, 7}, {12, 13}, {20.5, 7}});
    } else if (name == "trash") {
        line(4, 7, 20, 7); p.drawPolyline(QPolygonF{{9, 7}, {9, 4}, {15, 4}, {15, 7}});
        p.drawPolyline(QPolygonF{{6, 7}, {7, 20}, {17, 20}, {18, 7}});
        line(10, 11, 10, 16); line(14, 11, 14, 16);
    } else if (name == "previous") {
        p.drawPolyline(QPolygonF{{14.5, 6}, {8.5, 12}, {14.5, 18}});
    } else if (name == "next") {
        p.drawPolyline(QPolygonF{{9.5, 6}, {15.5, 12}, {9.5, 18}});
    } else if (name == "up") {
        p.drawPolyline(QPolygonF{{6, 14.5}, {12, 8.5}, {18, 14.5}});
    } else if (name == "down") {
        p.drawPolyline(QPolygonF{{6, 9.5}, {12, 15.5}, {18, 9.5}});
    } else if (name == "rotate") {
        p.drawArc(QRectF(5, 5, 14, 14), 90 * 16, 280 * 16);
        p.drawPolyline(QPolygonF{{9, 2.5}, {12.5, 5}, {9.5, 8}});
    } else if (name == "reset") {
        p.drawArc(QRectF(5, 5, 14, 14), 180 * 16, 290 * 16);
        p.drawPolyline(QPolygonF{{2.5, 9}, {5, 12.5}, {8.2, 9.8}});
    } else if (name == "play") {
        p.drawPolygon(QPolygonF{{8, 5}, {19, 12}, {8, 19}});
    } else if (name == "check") {
        p.drawPolyline(QPolygonF{{5, 12.5}, {10, 17}, {19, 7}});
    } else if (name == "histogram") {
        for (const auto &[x, y] : {std::pair{5, 14}, {9, 9}, {13, 5}, {17, 11}}) line(x, 19, x, y);
    } else if (name == "fill") {
        rect(4, 5, 16, 14); line(8, 9, 16, 15); line(16, 9, 8, 15);
    } else if (name == "framing") {
        p.drawPolyline(QPolygonF{{4, 8}, {4, 4}, {8, 4}}); p.drawPolyline(QPolygonF{{16, 4}, {20, 4}, {20, 8}});
        p.drawPolyline(QPolygonF{{20, 16}, {20, 20}, {16, 20}}); p.drawPolyline(QPolygonF{{8, 20}, {4, 20}, {4, 16}});
        line(10, 12, 14, 12); line(12, 10, 12, 14);
    } else if (name == "mute") {
        p.drawPolygon(QPolygonF{{4, 9}, {8, 9}, {13, 5}, {13, 19}, {8, 15}, {4, 15}});
        line(16, 9, 21, 15); line(21, 9, 16, 15);
    } else if (name == "close") {
        line(6, 6, 18, 18); line(18, 6, 6, 18);
    } else {
        return QIcon::fromTheme(name);
    }
    p.end();
    return QIcon(pixmap);
}

QIcon inkIcon(const QString &name)
{
    return cameraIcon(name, qApp->palette().color(QPalette::WindowText));
}

QLabel *caption(const QString &text, QWidget *parent)
{
    auto *label = new QLabel(text.toUpper(), parent);
    label->setTextFormat(Qt::PlainText);
    label->setProperty("type", "caption");
    auto font = label->font();
    font.setLetterSpacing(QFont::AbsoluteSpacing, 1.4);
    label->setFont(font);
    return label;
}

AdjustmentSlider::AdjustmentSlider(const QString &label, int minimum, int maximum, int value, QWidget *parent)
    : QWidget(parent), slider(new QSlider(Qt::Horizontal, this)), box(new QSpinBox(this)),
      restore(new QPushButton(this))
{
    auto *layout = new QHBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(6);
    slider->setAccessibleName(label);
    slider->setTracking(false);
    slider->setMinimumWidth(58);
    box->setAccessibleName(tr("%1 value").arg(label));
    box->setButtonSymbols(QAbstractSpinBox::NoButtons);
    box->setAlignment(Qt::AlignCenter);
    box->setFixedWidth(52);
    box->setKeyboardTracking(false);
    restore->setAccessibleName(tr("Reset %1").arg(label));
    restore->setIcon(inkIcon("reset"));
    restore->setProperty("kind", "quiet");
    restore->setFixedWidth(30);
    layout->addWidget(slider, 1);
    layout->addWidget(box);
    layout->addWidget(restore);
    connect(slider, &QSlider::valueChanged, this, [this](int selected) { box->setValue(box->minimum() + selected * step); });
    connect(box, &QSpinBox::valueChanged, this, [this] { syncThumb(); });
    connect(restore, &QPushButton::clicked, this, [this] { reset(); });
    // right-click anywhere on the row restores the default
    setContextMenuPolicy(Qt::ActionsContextMenu);
    auto *action = new QAction(inkIcon("reset"), tr("Reset %1").arg(label), this);
    connect(action, &QAction::triggered, this, [this] { reset(); });
    addAction(action);
    slider->setContextMenuPolicy(Qt::NoContextMenu);
    box->setContextMenuPolicy(Qt::NoContextMenu);
    configure(minimum, maximum, 1, value, value);
}

int AdjustmentSlider::value() const { return box->value(); }
void AdjustmentSlider::reset() { box->setValue(defaultValue); }

void AdjustmentSlider::configure(int minimum, int maximum, int increment, int current, int initial)
{
    step = increment;
    defaultValue = initial;
    const QSignalBlocker sliderBlock(slider);
    const QSignalBlocker boxBlock(box);
    slider->setRange(0, (maximum - minimum) / step);
    box->setRange(minimum, maximum);
    box->setSingleStep(step);
    box->setValue(current);
    restore->setToolTip(tr("Restore default (%1)").arg(initial));
    syncThumb();
}

void AdjustmentSlider::syncThumb()
{
    const QSignalBlocker block(slider);
    slider->setValue((box->value() - box->minimum()) / step);
    restore->setEnabled(box->value() != defaultValue);
}

Dialog::Dialog(QWidget *parent, const QString &title, const QString &detail) : QDialog(parent)
{
    setWindowTitle(title);
    setObjectName("dmonDialog");
    auto *column = new QVBoxLayout(this);
    column->setContentsMargins(18, 16, 18, 16);
    column->setSpacing(14);
    auto *head = new QHBoxLayout;
    head->setSpacing(12);
    auto *mark = new QLabel(this);
    mark->setPixmap(QIcon(palette().color(QPalette::Window).lightness() > 127 ? ":/dmon-mark-small-light.svg"
                                                                              : ":/dmon-mark-small.svg").pixmap(28, 28));
    head->addWidget(mark);
    auto *words = new QVBoxLayout;
    words->setSpacing(1);
    auto *name = new QLabel(title, this);
    name->setTextFormat(Qt::PlainText);
    name->setProperty("type", "title");
    words->addWidget(name);
    subtitle = new QLabel(detail, this);
    subtitle->setTextFormat(Qt::PlainText);
    subtitle->setProperty("muted", true);
    subtitle->setVisible(!detail.isEmpty());
    words->addWidget(subtitle);
    head->addLayout(words, 1);
    column->addLayout(head);
    body = new QVBoxLayout;
    body->setSpacing(10);
    column->addLayout(body, 1);
    footer = new QHBoxLayout;
    footer->setSpacing(8);
    footer->addStretch();
    column->addLayout(footer);
}

QPushButton *Dialog::action(const QString &label, const QString &icon, const char *kind)
{
    auto *button = new QPushButton(label, this);
    button->setAccessibleName(label);
    button->setProperty("kind", kind);
    button->setAutoDefault(false);
    button->setCursor(Qt::PointingHandCursor);
    if (!icon.isEmpty())
        button->setIcon(cameraIcon(icon, palette().color(QByteArray(kind) == "primary" ? QPalette::HighlightedText
                                                                                      : QPalette::WindowText)));
    footer->addWidget(button);
    return button;
}

bool askText(QWidget *parent, const QString &title, const QString &label, QString &value, const QString &accept)
{
    Dialog dialog(parent, title, label);
    auto *field = new QLineEdit(value, &dialog);
    field->setAccessibleName(label);
    field->setMinimumWidth(320);
    field->selectAll();
    dialog.body->addWidget(field);
    auto *cancel = dialog.action(QObject::tr("Cancel"), {}, "quiet");
    auto *ok = dialog.action(accept, "check", "primary");
    ok->setDefault(true);
    QObject::connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &dialog, &QDialog::accept);
    field->setFocus();
    if (dialog.exec() != QDialog::Accepted) return false;
    value = field->text().trimmed();
    return true;
}

bool askConfirm(QWidget *parent, const QString &title, const QString &text, const QString &accept, bool danger)
{
    Dialog dialog(parent, title);
    auto *message = new QLabel(text, &dialog);
    message->setTextFormat(Qt::PlainText);
    message->setWordWrap(true);
    message->setMinimumWidth(340);
    dialog.body->addWidget(message);
    auto *cancel = dialog.action(QObject::tr("Cancel"), {}, "quiet");
    auto *ok = dialog.action(accept, {}, danger ? "danger" : "primary");
    // the safe choice has the focus
    cancel->setDefault(true);
    cancel->setFocus();
    QObject::connect(cancel, &QPushButton::clicked, &dialog, &QDialog::reject);
    QObject::connect(ok, &QPushButton::clicked, &dialog, &QDialog::accept);
    return dialog.exec() == QDialog::Accepted;
}
