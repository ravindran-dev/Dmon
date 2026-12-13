#pragma once

#include <QApplication>
#include <QFont>
#include <QPalette>
#include <QColor>
#include <QFileSystemWatcher>
#include <QJsonObject>
#include <QProcess>

class DmonTheme : public QObject {
    Q_OBJECT
public:
    explicit DmonTheme(QApplication &app);
    QColor color(const QString &token) const;
    QString name() const { return data.value("name").toString(tr("System appearance")); }
    bool light() const;
    int animation(int duration) const;
    int radius() const;
    qreal shadowStrength() const;
signals:
    void changed();
protected:
    bool eventFilter(QObject *watched, QEvent *event) override;
private:
    void reload();
    QApplication &app;
    QFileSystemWatcher watcher;
    QPalette platform;
    QFont systemFont;
    QString systemIcons;
    QString config;
    QJsonObject data;
    QJsonObject appearance;
    bool reduced = false;
};

class Pulse : public QObject {
public:
    explicit Pulse(const QString &operation, QObject *parent = nullptr);
    ~Pulse() override;
    void progress(const QString &message, double fraction = -1);
    void finish(bool success, const QString &message = {});
    void cancel();
private:
    void event(const QJsonObject &message);
    void end(const QString &result, const QString &message);
    QProcess process;
    bool ended = false;
};

void notifyCapture(const QString &message);
