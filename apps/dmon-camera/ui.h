#pragma once

#include <QDialog>
#include <QIcon>
#include <QWidget>

class QHBoxLayout;
class QLabel;
class QPushButton;
class QSlider;
class QSpinBox;
class QVBoxLayout;

// Shared pieces of the Dmon look: line icons, the slider row and framed dialogs.
QIcon cameraIcon(const QString &name, const QColor &ink);
// An icon in the current theme's text colour, for menus and dialog buttons.
QIcon inkIcon(const QString &name);
// Small spaced capitals, as the Dmon Control Center titles its sections.
QLabel *caption(const QString &text, QWidget *parent);

class AdjustmentSlider final : public QWidget {
public:
    AdjustmentSlider(const QString &label, int minimum, int maximum, int value, QWidget *parent);
    QSpinBox *editor() const { return box; }
    int value() const;
    void configure(int minimum, int maximum, int increment, int current, int initial);
    void reset();
private:
    void syncThumb();
    QSlider *slider;
    QSpinBox *box;
    QPushButton *restore;
    int step = 1;
    int defaultValue = 0;
};

class Dialog : public QDialog {
public:
    Dialog(QWidget *parent, const QString &title, const QString &subtitle = {});
    QVBoxLayout *body;
    QHBoxLayout *footer;
    QLabel *subtitle;
    // kind: "primary", "danger" or "quiet"
    QPushButton *action(const QString &label, const QString &icon, const char *kind);
};

bool askText(QWidget *parent, const QString &title, const QString &label, QString &value, const QString &accept);
bool askConfirm(QWidget *parent, const QString &title, const QString &text, const QString &accept, bool danger = false);
