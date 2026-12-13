#pragma once

#include <QListWidget>
#include <QSettings>
#include <QWidget>

class QComboBox;
class QLineEdit;
class QLabel;
class QStackedWidget;
class QMenu;

class Gallery : public QWidget {
    Q_OBJECT
public:
    explicit Gallery(QSettings &settings, QWidget *parent = nullptr);
    void refresh();
    QListWidget *recent() const { return strip; }
    void open(const QString &path);
    // The right-click menu for these captures; the caller shows and owns it.
    QMenu *menu(const QStringList &files, QWidget *parent);
    void toggleFavourites(const QStringList &files);
    void showFolder(const QString &path);
    bool moveToTrash(const QStringList &files);
    void rename(const QString &path);
    int captureCount() const { return total; }
signals:
    void refreshed();
    void status(const QString &message, bool error);
private:
    QStringList folders() const;
    QStringList selected(const QListWidget *list) const;
    void actions(QListWidget *list, const QPoint &point);
    QStringList paths;
    void editPhoto(const QString &path);
    void exportVideo(const QString &path);
    QSettings &settings;
    QListWidget *items;
    QListWidget *strip;
    QLineEdit *search;
    QComboBox *sort;
    QComboBox *kind;
    QComboBox *dateFilter;
    QLabel *selectionDetails;
    int total = 0;
    QStackedWidget *content;
    QLabel *empty;
    int revision = 0;
};
