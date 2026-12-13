#include "gallery.h"
#include "playback.h"
#include "integrations.h"
#include "processing.h"
#include "ui.h"
#include <QAction>
#include <QButtonGroup>
#include <QDoubleSpinBox>
#include <QShortcut>
#include <functional>
#include <memory>
#include <QApplication>
#include <QClipboard>
#include <QComboBox>
#include <QDesktopServices>
#include <QDialog>
#include <QDirIterator>
#include <QFileDialog>
#include <QFormLayout>
#include <QFutureWatcher>
#include <QImageReader>
#include <QInputDialog>
#include <QLabel>
#include <QLineEdit>
#include <QCache>
#include <QMutex>
#include <QMutexLocker>
#include <QTime>
#include <QTimer>
#include <QMenu>
#include <QMessageBox>
#include <QMimeData>
#include <QPushButton>
#include <QStyledItemDelegate>
#include <QGraphicsOpacityEffect>
#include <QPropertyAnimation>
#include <QPainter>
#include <QPainterPath>
#include <QSignalBlocker>
#include <QSet>
#include <QSpinBox>
#include <QStandardPaths>
#include <QStackedWidget>
#include <QTemporaryDir>
#include <QtConcurrentRun>

namespace {
bool video(const QString &path)
{
    return QStringList{"mp4", "mkv", "webm"}.contains(QFileInfo(path).suffix().toLower());
}

class MediaList : public QListWidget {
public:
    explicit MediaList(QWidget *parent) : QListWidget(parent) {}
    QMimeData *mimeData(const QList<QListWidgetItem *> &selected) const override
    {
        auto *data = new QMimeData;
        QList<QUrl> urls;
        for (auto *item : selected)
            urls << QUrl::fromLocalFile(item->data(Qt::UserRole).toString());
        data->setUrls(urls);
        return data;
    }
};

constexpr int DurationRole = Qt::UserRole + 1;
constexpr int DetailsRole = Qt::UserRole + 2;
constexpr int PictureRole = Qt::UserRole + 3;

class FilmstripDelegate final : public QStyledItemDelegate {
public:
    explicit FilmstripDelegate(bool captions, QObject *parent) : QStyledItemDelegate(parent), captions(captions) {}

    void paint(QPainter *p, const QStyleOptionViewItem &option, const QModelIndex &index) const override
    {
        p->save();
        p->setRenderHint(QPainter::Antialiasing);
        const int captionHeight = captions ? p->fontMetrics().height() + 6 : 0;
        const QRectF tile = QRectF(option.rect).adjusted(4, 3, -5, -4 - captionHeight);
        QPainterPath mask;
        mask.addRoundedRect(tile, 9, 9);
        p->setClipPath(mask);
        p->fillRect(tile, option.palette.alternateBase());
        const auto picture = index.data(PictureRole).value<QImage>();
        if (!picture.isNull()) {
            QRectF area(QPointF(), picture.size().scaled(tile.size().toSize(), Qt::KeepAspectRatioByExpanding));
            area.moveCenter(tile.center());
            p->setRenderHint(QPainter::SmoothPixmapTransform);
            p->drawImage(area, picture);
        } else {
            index.data(Qt::DecorationRole).value<QIcon>().paint(p, tile.adjusted(33, 24, -33, -24).toRect());
        }
        const qint64 seconds = index.data(DurationRole).toLongLong();
        if (seconds >= 0) {
            const QString duration = QString("%1:%2").arg(seconds / 60).arg(seconds % 60, 2, 10, QChar('0'));
            const QSizeF box(p->fontMetrics().horizontalAdvance(duration) + 13, p->fontMetrics().height() + 3);
            QRectF badge(tile.bottomRight() - QPointF(box.width() + 5, box.height() + 4), box);
            p->setPen(Qt::NoPen);
            p->setBrush(option.palette.window());
            p->drawRoundedRect(badge, 5, 5);
            p->setPen(option.palette.windowText().color());
            p->drawText(badge, Qt::AlignCenter, duration);
        }
        p->setClipping(false);
        if (option.state & (QStyle::State_Selected | QStyle::State_MouseOver | QStyle::State_HasFocus)) {
            const bool selected = option.state & (QStyle::State_Selected | QStyle::State_HasFocus);
            p->setPen(QPen(option.palette.color(selected ? QPalette::Accent : QPalette::Mid), selected ? 2 : 1));
            p->setBrush(Qt::NoBrush);
            p->drawPath(mask);
        }
        if (captions) {
            p->setPen(option.palette.text().color());
            const QRect label = option.rect.adjusted(5, option.rect.height() - captionHeight - 2, -5, -2);
            p->drawText(label, Qt::AlignCenter,
                p->fontMetrics().elidedText(index.data(Qt::DisplayRole).toString(), Qt::ElideMiddle, label.width()));
        }
        p->restore();
    }
private:
    bool captions;
};

// A still shown at whatever size the dialog gives it.
class Picture final : public QWidget {
public:
    explicit Picture(QWidget *parent) : QWidget(parent) { setMinimumSize(360, 260); }
    void set(const QImage &next) { image = next; update(); }
    bool empty() const { return image.isNull(); }
protected:
    void paintEvent(QPaintEvent *) override
    {
        if (image.isNull()) return;
        QPainter p(this);
        p.setRenderHints(QPainter::Antialiasing | QPainter::SmoothPixmapTransform);
        QRectF area(QPointF(), image.size().scaled(size(), Qt::KeepAspectRatio));
        area.moveCenter(QRectF(rect()).center());
        QPainterPath round;
        round.addRoundedRect(area, 12, 12);
        p.setClipPath(round);
        p.drawImage(area, image);
    }
private:
    QImage image;
};

struct Thumbnail {
    QImage image;
    qint64 duration = -1;
};

Thumbnail thumbnail(const QFileInfo &file)
{
    static QMutex mutex;
    static QCache<QString, Thumbnail> cache(64 * 1024 * 1024);
    const auto path = file.absoluteFilePath();
    const auto key = path + QChar(0) + QString::number(file.lastModified().toMSecsSinceEpoch())
        + ":" + QString::number(file.size());
    {
        const QMutexLocker lock(&mutex);
        if (const auto *cached = cache.object(key)) return *cached;
    }
    Thumbnail result;
    if (video(path)) {
        const auto ffmpeg = QStandardPaths::findExecutable("ffmpeg");
        if (!ffmpeg.isEmpty()) {
            QProcess snapshot;
            snapshot.setStandardErrorFile(QProcess::nullDevice());
            snapshot.start(ffmpeg, {"-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-i", path,
                                    "-an", "-frames:v", "1", "-vf", "scale=180:110:force_original_aspect_ratio=decrease",
                                    "-c:v", "png", "-f", "image2pipe", "pipe:1"});
            if (snapshot.waitForFinished(2500) && snapshot.exitCode() == 0)
                result.image.loadFromData(snapshot.readAllStandardOutput(), "PNG");
        }
        const auto ffprobe = QStandardPaths::findExecutable("ffprobe");
        if (!ffprobe.isEmpty()) {
            QProcess metadata;
            metadata.setStandardErrorFile(QProcess::nullDevice());
            metadata.start(ffprobe, {"-v", "error", "-protocol_whitelist", "file,pipe", "-show_entries", "format=duration",
                                    "-of", "default=noprint_wrappers=1:nokey=1", path});
            if (metadata.waitForFinished(2500) && metadata.exitCode() == 0) {
                bool good = false;
                const auto seconds = metadata.readAllStandardOutput().trimmed().toDouble(&good);
                if (good && seconds >= 0 && seconds < 365 * 24 * 3600) result.duration = qRound64(seconds);
            }
        }
    } else {
        QImageReader reader(path);
        reader.setAutoTransform(true);
        if (reader.size().isValid()) reader.setScaledSize(reader.size().scaled(180, 110, Qt::KeepAspectRatio));
        result.image = reader.read();
    }
    const QMutexLocker lock(&mutex);
    cache.insert(key, new Thumbnail(result), qMax<qsizetype>(1, result.image.sizeInBytes()));
    return result;
}
}

Gallery::Gallery(QSettings &prefs, QWidget *parent)
    : QWidget(parent), settings(prefs), items(new MediaList(this)), strip(new MediaList(this)),
      search(new QLineEdit(this)), sort(new QComboBox(this)), kind(new QComboBox(this))
{
    auto *layout = new QVBoxLayout(this);
    layout->setContentsMargins(8, 8, 8, 0);
    layout->setSpacing(12);
    auto *title = new QLabel(tr("Gallery"), this);
    title->setProperty("type", "pageTitle");
    layout->addWidget(title);
    auto *filters = new QHBoxLayout;
    filters->setSpacing(8);
    search->setPlaceholderText(tr("Search captures"));
    search->setAccessibleName(tr("Search captures"));
    sort->addItems({tr("Newest first"), tr("Oldest first"), tr("Largest first")});
    kind->addItems({tr("All captures"), tr("Photos and scans"), tr("Videos"), tr("Favourites")});
    filters->addWidget(search, 1);
    dateFilter = new QComboBox(this);
    dateFilter->setAccessibleName(tr("Capture date"));
    dateFilter->addItem(tr("All dates"), QDate());
    filters->addWidget(kind);
    filters->addWidget(dateFilter);
    filters->addWidget(sort);
    layout->addLayout(filters);
    content = new QStackedWidget(this);
    content->addWidget(items);
    empty = new QLabel(tr("No captures yet"), content);
    empty->setProperty("muted", true);
    empty->setAlignment(Qt::AlignCenter);
    content->addWidget(empty);
    content->setCurrentWidget(empty);
    layout->addWidget(content, 1);
    selectionDetails = new QLabel(this);
    selectionDetails->setTextFormat(Qt::PlainText);
    selectionDetails->setWordWrap(true);
    selectionDetails->setProperty("kind", "statusBanner");
    selectionDetails->hide();
    layout->addWidget(selectionDetails);
    connect(items, &QListWidget::itemSelectionChanged, this, [this] {
        const auto selection = items->selectedItems();
        selectionDetails->setVisible(!selection.isEmpty());
        if (selection.size() == 1) selectionDetails->setText(selection.first()->data(DetailsRole).toString());
        else if (!selection.isEmpty()) selectionDetails->setText(tr("%1 captures selected").arg(selection.size()));
    });
    items->setProperty("kind", "gallery");
    strip->setProperty("kind", "recent");
    for (auto *list : {items, strip}) {
        list->setViewMode(QListView::IconMode);
        list->setIconSize(QSize(112, 64));
        list->setGridSize(QSize(136, 96));
        list->setDragEnabled(true);
        list->setDragDropMode(QAbstractItemView::DragOnly);
        list->setMovement(QListView::Static);
        list->setResizeMode(QListView::Adjust);
        list->setUniformItemSizes(true);
        list->setTextElideMode(Qt::ElideMiddle);
        connect(list, &QListWidget::itemActivated, this, [this](auto *item) { open(item->data(Qt::UserRole).toString()); });
    }
    items->setAccessibleName(tr("Media gallery"));
    // the keys the right-click menu advertises
    for (auto *list : {items, strip}) {
        const auto key = [this, list](const QKeySequence &sequence, const std::function<void(const QStringList &)> &run) {
            auto *shortcut = new QShortcut(sequence, list);
            shortcut->setContext(Qt::WidgetShortcut);
            connect(shortcut, &QShortcut::activated, this, [this, list, run] {
                if (const auto files = selected(list); !files.isEmpty()) run(files);
            });
        };
        key(Qt::Key_Delete, [this](const QStringList &files) { moveToTrash(files); });
        key(Qt::Key_F2, [this](const QStringList &files) { rename(files.first()); });
    }
    items->setSelectionMode(QAbstractItemView::ExtendedSelection);
    strip->setAccessibleName(tr("Recent captures"));
    strip->setFlow(QListView::LeftToRight);
    strip->setWrapping(false);
    items->setIconSize(QSize(154, 92));
    items->setGridSize(QSize(174, 128));
    items->setSpacing(3);
    items->setItemDelegate(new FilmstripDelegate(true, items));
    items->setMouseTracking(true);
    strip->setIconSize(QSize(96, 60));
    strip->setGridSize(QSize(104, 68));
    strip->setItemDelegate(new FilmstripDelegate(false, strip));
    strip->setMouseTracking(true);
    strip->setFixedHeight(72);
    strip->setHorizontalScrollMode(QAbstractItemView::ScrollPerPixel);
    strip->setVerticalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    for (auto *list : {items, strip}) {
        list->setContextMenuPolicy(Qt::CustomContextMenu);
        connect(list, &QWidget::customContextMenuRequested, this, [this, list](const QPoint &at) { actions(list, at); });
    }
    auto *debounce = new QTimer(this);
    debounce->setSingleShot(true);
    debounce->setInterval(160);
    connect(search, &QLineEdit::textChanged, debounce, qOverload<>(&QTimer::start));
    connect(debounce, &QTimer::timeout, this, &Gallery::refresh);
    connect(sort, &QComboBox::currentIndexChanged, this, &Gallery::refresh);
    connect(kind, &QComboBox::currentIndexChanged, this, &Gallery::refresh);
    connect(dateFilter, &QComboBox::currentIndexChanged, this, &Gallery::refresh);
}

QStringList Gallery::folders() const
{
    return {settings.value("photoDir", QStandardPaths::writableLocation(QStandardPaths::PicturesLocation) + "/Dmon Camera").toString(),
            settings.value("videoDir", QStandardPaths::writableLocation(QStandardPaths::MoviesLocation) + "/Dmon Camera").toString(),
            settings.value("documentDir", QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation) + "/Dmon Camera").toString()};
}

void Gallery::refresh()
{
    struct Entry { QFileInfo file; Thumbnail thumb; };
    const int request = ++revision;
    auto *watch = new QFutureWatcher<QList<Entry>>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [this, watch, request] {
        watch->deleteLater();
        if (request != revision) return;
        const auto favourites = settings.value("favourites").toStringList();
        const auto captures = watch->result();
        total = captures.size();
        const auto oldFirst = strip->count() ? strip->item(0)->data(Qt::UserRole).toString() : QString();
        const QDate oldDate = dateFilter->currentData().toDate();
        {
            const QSignalBlocker blocker(dateFilter);
            dateFilter->clear();
            dateFilter->addItem(tr("All dates"), QDate());
            QSet<QDate> dates;
            for (const auto &entry : captures) {
                const auto date = entry.file.lastModified().date();
                if (!date.isValid() || dates.contains(date)) continue;
                dates.insert(date);
                dateFilter->addItem(QLocale().toString(date, QLocale::ShortFormat), date);
            }
            dateFilter->setCurrentIndex(qMax(0, dateFilter->findData(oldDate)));
        }
        items->clear();
        strip->clear();
        const auto insert = [this](QListWidget *list, const Entry &entry, bool favourite) {
            const auto path = entry.file.absoluteFilePath();
            QIcon icon = QIcon::fromTheme(video(path) ? "video-x-generic" : "image-x-generic");
            if (!entry.thumb.image.isNull()) icon = QIcon(QPixmap::fromImage(entry.thumb.image));
            const auto duration = entry.thumb.duration;
            auto label = (favourite ? QStringLiteral("★ ") : QString()) + entry.file.completeBaseName();
            if (duration >= 0) label = QString("%1:%2 · ").arg(duration / 60).arg(duration % 60, 2, 10, QChar('0')) + label;
            auto *item = new QListWidgetItem(icon, list == strip ? QString() : label, list);
            item->setData(Qt::AccessibleTextRole, label);
            item->setData(Qt::UserRole, path);
            item->setData(DurationRole, duration);
            item->setData(PictureRole, entry.thumb.image);
            const auto details = QString("%1 · %2 · %3").arg(entry.file.fileName(),
                QLocale().toString(entry.file.lastModified(), QLocale::ShortFormat),
                QLocale().formattedDataSize(entry.file.size()));
            item->setData(DetailsRole, details);
            item->setToolTip(details);
        };
        paths.clear();
        for (const auto &entry : captures) paths << entry.file.absoluteFilePath();
        for (qsizetype i = 0; i < captures.size(); ++i) {
            const auto &entry = captures[i];
            const bool favourite = favourites.contains(entry.file.absoluteFilePath());
            if (i < 12) insert(strip, entry, favourite);
        }
        if (strip->count()) {
            strip->setCurrentRow(0);
            const int motion = property("filmstripMotion").toInt();
            if (motion > 0 && !oldFirst.isEmpty() && oldFirst != strip->item(0)->data(Qt::UserRole).toString()) {
                auto *opacity = new QGraphicsOpacityEffect(strip);
                strip->setGraphicsEffect(opacity);
                auto *fade = new QPropertyAnimation(opacity, "opacity", opacity);
                fade->setDuration(motion);
                fade->setStartValue(0.45);
                fade->setEndValue(1.0);
                connect(fade, &QPropertyAnimation::finished, strip, [this] { strip->setGraphicsEffect(nullptr); });
                fade->start();
            }
        }
        emit refreshed();
        auto filtered = captures;
        if (sort->currentIndex() == 1) std::reverse(filtered.begin(), filtered.end());
        if (sort->currentIndex() == 2)
            std::stable_sort(filtered.begin(), filtered.end(), [](const auto &a, const auto &b) { return a.file.size() > b.file.size(); });
        const auto date = dateFilter->currentData().toDate();
        for (const auto &entry : std::as_const(filtered)) {
            if (date.isValid() && entry.file.lastModified().date() != date) continue;
            const auto path = entry.file.absoluteFilePath();
            const bool favourite = favourites.contains(path);
            if (kind->currentIndex() == 1 && video(path)) continue;
            if (kind->currentIndex() == 2 && !video(path)) continue;
            if (kind->currentIndex() == 3 && !favourite) continue;
            if (entry.file.fileName().contains(search->text(), Qt::CaseInsensitive)) insert(items, entry, favourite);
        }
        empty->setText(captures.isEmpty() ? tr("No captures yet") : tr("No matching captures"));
        content->setCurrentWidget(items->count() ? static_cast<QWidget *>(items) : empty);
    });
    watch->setFuture(QtConcurrent::run([roots = folders()]() mutable {
        roots.removeDuplicates();
        QList<Entry> found;
        for (const auto &root : roots) {
            if (root.isEmpty() || !QDir(root).isAbsolute()) continue;
            QDirIterator files(root, {"*.jpg", "*.jpeg", "*.png", "*.webp", "*.mp4", "*.mkv", "*.webm"},
                               QDir::Files | QDir::Readable | QDir::NoSymLinks);
            while (files.hasNext()) {
                files.next();
                found.append({files.fileInfo(), {}});
            }
        }
        std::sort(found.begin(), found.end(), [](const auto &a, const auto &b) { return a.file.lastModified() > b.file.lastModified(); });
        int videoCount = 0;
        for (auto &entry : found) {
            if (!video(entry.file.absoluteFilePath()) || videoCount++ < 24)
                entry.thumb = thumbnail(entry.file);
        }
        return found;
    }));
}

QStringList Gallery::selected(const QListWidget *list) const
{
    QStringList paths;
    for (auto *item : list->selectedItems()) {
        const auto path = item->data(Qt::UserRole).toString();
        const QFileInfo file(path);
        if (file.isFile() && !file.isSymLink() && folders().contains(file.absolutePath()))
            paths << path;
    }
    return paths;
}

void Gallery::open(const QString &path)
{
    if (const QFileInfo file(path); !file.isFile() || file.isSymLink()) return;
    Dialog dialog(this, tr("Capture"), {});
    auto *holder = new QVBoxLayout;
    dialog.body->addLayout(holder, 1);
    auto *title = dialog.findChild<QLabel *>();
    for (auto *label : dialog.findChildren<QLabel *>())
        if (label->property("type") == "title") title = label;

    QString current = path;
    QWidget *shown = nullptr;
    auto *previous = dialog.action(tr("Previous"), "previous", "quiet");
    auto *next = dialog.action(tr("Next"), "next", "quiet");
    for (auto *button : {previous, next}) {
        dialog.footer->removeWidget(button);
        button->setToolTip(button == previous ? tr("Previous capture (←)") : tr("Next capture (→)"));
    }
    dialog.footer->insertWidget(0, previous);
    dialog.footer->insertWidget(1, next);
    auto *favourite = dialog.action(tr("Favourite"), "star", "quiet");
    favourite->setCheckable(true);
    auto *edit = dialog.action(tr("Edit"), "edit", "quiet");
    auto *folder = dialog.action(tr("Show in folder"), "folder", "quiet");
    auto *trash = dialog.action(tr("Trash"), "trash", "danger");
    auto *fullscreen = dialog.action(tr("Fullscreen"), "view-fullscreen", "quiet");

    const auto show = [&](const QString &wanted) {
        current = wanted;
        const QFileInfo file(current);
        delete shown;
        shown = nullptr;
        title->setText(file.completeBaseName());
        QString facts = QString("%1 · %2 · %3").arg(file.suffix().toUpper(), QLocale().formattedDataSize(file.size()),
                                                   QLocale().toString(file.lastModified(), QLocale::ShortFormat));
        if (video(current)) {
            shown = new Playback(QUrl::fromLocalFile(current), &dialog);
        } else {
            QImageReader reader(current);
            reader.setAutoTransform(true);
            const auto size = reader.size();
            if (size.isValid()) {
                facts += QString(" · %1 × %2").arg(size.width()).arg(size.height());
                if (size.width() > 1600 || size.height() > 1200) reader.setScaledSize(size.scaled(1600, 1200, Qt::KeepAspectRatio));
            }
            auto *picture = new Picture(&dialog);
            picture->set(reader.read());
            if (picture->empty()) emit status(reader.errorString(), true);
            shown = picture;
        }
        holder->addWidget(shown, 1);
        dialog.subtitle->setText(facts);
        dialog.subtitle->show();
        const qsizetype at = paths.indexOf(current);
        previous->setEnabled(at > 0);
        next->setEnabled(at >= 0 && at + 1 < paths.size());
        const bool liked = settings.value("favourites").toStringList().contains(current);
        favourite->setChecked(liked);
        favourite->setIcon(inkIcon(liked ? "star-filled" : "star"));
    };
    const auto step = [&](int by) {
        const qsizetype at = paths.indexOf(current);
        if (at >= 0 && at + by >= 0 && at + by < paths.size()) show(paths[at + by]);
    };
    connect(previous, &QPushButton::clicked, &dialog, [&] { step(-1); });
    connect(next, &QPushButton::clicked, &dialog, [&] { step(1); });
    connect(new QShortcut(Qt::Key_Left, &dialog), &QShortcut::activated, &dialog, [&] { step(-1); });
    connect(new QShortcut(Qt::Key_Right, &dialog), &QShortcut::activated, &dialog, [&] { step(1); });
    connect(favourite, &QPushButton::clicked, &dialog, [&] { toggleFavourites({current}); show(current); });
    connect(edit, &QPushButton::clicked, &dialog, [&] { video(current) ? exportVideo(current) : editPhoto(current); });
    connect(folder, &QPushButton::clicked, &dialog, [&] { showFolder(current); });
    connect(trash, &QPushButton::clicked, &dialog, [&] { if (moveToTrash({current})) dialog.accept(); });
    connect(fullscreen, &QPushButton::clicked, &dialog,
            [&] { dialog.isFullScreen() ? dialog.showNormal() : dialog.showFullScreen(); });
    show(path);
    dialog.resize(900, 660);
    dialog.exec();
}

void Gallery::toggleFavourites(const QStringList &files)
{
    auto values = settings.value("favourites").toStringList();
    for (const auto &file : files)
        if (!values.removeOne(file)) values.append(file);
    settings.setValue("favourites", values);
    refresh();
}

void Gallery::showFolder(const QString &path)
{
    QDesktopServices::openUrl(QUrl::fromLocalFile(QFileInfo(path).absolutePath()));
}

bool Gallery::moveToTrash(const QStringList &files)
{
    const auto question = files.size() == 1 ? tr("Move “%1” to Trash?").arg(QFileInfo(files.first()).fileName())
                                            : tr("Move %1 captures to Trash?").arg(files.size());
    if (!askConfirm(this, tr("Move to Trash"), question, tr("Move to Trash"), true)) return false;
    for (const auto &file : files)
        if (!QFile::moveToTrash(file)) emit status(tr("Could not move %1 to Trash.").arg(QFileInfo(file).fileName()), true);
    refresh();
    return true;
}

void Gallery::rename(const QString &path)
{
    const QFileInfo file(path);
    QString name = file.completeBaseName();
    if (!askText(this, tr("Rename capture"), tr("New name"), name, tr("Rename"))) return;
    if (name.isEmpty() || name == "." || name == ".." || name.contains('/') || name.startsWith('.')) {
        emit status(tr("That name cannot be used."), true);
        return;
    }
    if (!QFile::rename(path, file.dir().filePath(name + "." + file.suffix()))) emit status(tr("Could not rename the capture."), true);
    refresh();
}

QMenu *Gallery::menu(const QStringList &files, QWidget *parent)
{
    auto *menu = new QMenu(parent);
    if (files.isEmpty()) return menu;
    const auto path = files.first();
    const bool single = files.size() == 1;
    const auto add = [&](const QString &icon, const QString &text, const char *name, const std::function<void()> &run) {
        auto *action = menu->addAction(inkIcon(icon), text);
        action->setObjectName(name);
        connect(action, &QAction::triggered, this, run);
        return action;
    };
    add("open", tr("Open"), "open", [this, path] { open(path); })->setShortcut(Qt::Key_Return);
    add("edit", video(path) ? tr("Trim or export video…") : tr("Edit photo…"), "edit",
        [this, path] { video(path) ? exportVideo(path) : editPhoto(path); });
    const bool liked = settings.value("favourites").toStringList().contains(path);
    add(liked ? "star-filled" : "star", liked ? tr("Remove from favourites") : tr("Add to favourites"), "favourite",
        [this, files] { toggleFavourites(files); });
    if (single) add("rename", tr("Rename…"), "rename", [this, path] { rename(path); })->setShortcut(Qt::Key_F2);
    menu->addSeparator();
    if (single && !video(path))
        add("image-x-generic", tr("Copy image"), "copyImage", [this, path] {
            QImageReader reader(path);
            reader.setAutoTransform(true);
            const auto image = reader.read();
            if (image.isNull()) emit status(reader.errorString(), true);
            else { QApplication::clipboard()->setImage(image); emit status(tr("Image copied"), false); }
        });
    add("copy", single ? tr("Copy file path") : tr("Copy file paths"), "copyPath", [this, files] {
        QApplication::clipboard()->setText(files.join('\n'));
        emit status(tr("Path copied"), false);
    });
    add("folder", tr("Show in folder"), "folder", [this, path] { showFolder(path); });
    if (const auto email = QStandardPaths::findExecutable("xdg-email"); !email.isEmpty())
        add("mail", tr("Attach to email…"), "email", [this, files, email] {
            QStringList attachments;
            for (const auto &file : files) attachments << "--attach" << file;
            if (!QProcess::startDetached(email, attachments)) emit status(tr("Could not open the default email composer."), true);
        });
    menu->addSeparator();
    add("trash", tr("Move to Trash"), "trash", [this, files] { moveToTrash(files); })->setShortcut(Qt::Key_Delete);
    return menu;
}

void Gallery::actions(QListWidget *list, const QPoint &point)
{
    if (auto *target = list->itemAt(point); target && !target->isSelected()) {
        list->clearSelection();
        list->setCurrentItem(target);
    }
    const auto files = selected(list);
    if (files.isEmpty()) return;
    const std::unique_ptr<QMenu> popup(menu(files, this));
    popup->exec(list->viewport()->mapToGlobal(point));
}

void Gallery::editPhoto(const QString &path)
{
    QImageReader reader(path);
    reader.setAutoTransform(true);
    const auto source = reader.read();
    if (source.isNull()) { emit status(reader.errorString(), true); return; }
    Dialog editor(this, tr("Edit photo"), tr("The original stays untouched; you export a copy."));
    auto *columns = new QHBoxLayout;
    columns->setSpacing(16);
    editor.body->addLayout(columns, 1);
    auto *preview = new Picture(&editor);
    preview->setMinimumSize(440, 340);
    columns->addWidget(preview, 1);
    auto *side = new QWidget(&editor);
    side->setFixedWidth(270);
    auto *controls = new QVBoxLayout(side);
    controls->setContentsMargins(0, 0, 0, 0);
    controls->setSpacing(6);
    columns->addWidget(side);

    controls->addWidget(caption(tr("Orientation"), side));
    auto *turns = new QHBoxLayout;
    auto *turn = new QPushButton(inkIcon("rotate"), tr("Rotate"), side);
    auto *flip = new QPushButton(inkIcon("mirror"), tr("Flip"), side);
    flip->setCheckable(true);
    turns->addWidget(turn);
    turns->addWidget(flip);
    controls->addLayout(turns);
    controls->addWidget(caption(tr("Filter"), side));
    auto *filter = new QComboBox(side);
    filter->setAccessibleName(tr("Filter"));
    filter->addItems({tr("None"), "Monochrome", "Warm", "Auto exposure", "Low light", "Denoise", "Sharpen"});
    controls->addWidget(filter);
    const auto row = [&](const QString &name, int min, int max, int value) {
        controls->addWidget(caption(name, side));
        auto *control = new AdjustmentSlider(name, min, max, value, side);
        controls->addWidget(control);
        return control;
    };
    auto *crop = row(tr("Crop edges"), 0, 45, 0);
    auto *light = row(tr("Brightness"), -100, 100, 0);
    auto *contrast = row(tr("Contrast"), -100, 100, 0);
    auto *saturation = row(tr("Saturation"), -100, 100, 0);
    auto *intensity = row(tr("Intensity"), 0, 100, 100);
    controls->addStretch();
    auto *original = new QPushButton(tr("Compare with original"), side);
    original->setCheckable(true);
    controls->addWidget(original);

    auto *reset = editor.action(tr("Reset"), "reset", "quiet");
    auto *cancel = editor.action(tr("Cancel"), {}, "quiet");
    auto *save = editor.action(tr("Export copy…"), "check", "primary");
    int degrees = 0;
    const auto options = [&] {
        Processing::Adjustments o;
        o.rotation = degrees;
        o.mirror = flip->isChecked();
        o.brightness = light->value();
        o.contrast = contrast->value();
        o.saturation = saturation->value();
        o.intensity = intensity->value();
        if (filter->currentIndex()) o.filter = filter->currentText();
        return o;
    };
    const auto cropImage = [](const QImage &image, int percent) {
        const int x = image.width() * percent / 100, y = image.height() * percent / 100;
        return image.copy(x, y, image.width() - 2 * x, image.height() - 2 * y);
    };
    const auto sample = source.scaled(900, 700, Qt::KeepAspectRatio, Qt::SmoothTransformation);
    const auto update = [&] {
        preview->set(original->isChecked() ? sample : Processing::adjust(cropImage(sample, crop->value()), options()));
    };
    for (auto *control : {crop, light, contrast, saturation, intensity})
        connect(control->editor(), &QSpinBox::valueChanged, &editor, update);
    connect(turn, &QPushButton::clicked, &editor, [&] { degrees = (degrees + 90) % 360; update(); });
    connect(flip, &QPushButton::toggled, &editor, update);
    connect(original, &QPushButton::toggled, &editor, update);
    connect(filter, &QComboBox::currentIndexChanged, &editor, update);
    connect(reset, &QPushButton::clicked, &editor, [&] {
        degrees = 0;
        flip->setChecked(false);
        original->setChecked(false);
        filter->setCurrentIndex(0);
        for (auto *control : {crop, light, contrast, saturation, intensity}) control->reset();
        update();
    });
    connect(cancel, &QPushButton::clicked, &editor, &QDialog::reject);
    connect(save, &QPushButton::clicked, &editor, &QDialog::accept);
    update();
    if (editor.exec() != QDialog::Accepted) return;
    const auto target = QFileDialog::getSaveFileName(this, tr("Export photo"), QFileInfo(path).absolutePath() + "/Dmon-edit.png",
        tr("Images (*.png *.jpg *.webp)"), nullptr, QFileDialog::DontConfirmOverwrite);
    if (target.isEmpty()) return;
    if (QFileInfo::exists(target)) { emit status(tr("Choose a new filename to preserve existing media."), true); return; }
    auto *pulse = new Pulse(tr("Exporting photo"), this);
    auto *watch = new QFutureWatcher<QString>(this);
    connect(watch, &QFutureWatcherBase::finished, this, [=, this] {
        const auto error = watch->result();
        pulse->finish(error.isEmpty(), error);
        emit status(error.isEmpty() ? tr("Photo exported") : error, !error.isEmpty());
        watch->deleteLater();
        refresh();
    });
    watch->setFuture(QtConcurrent::run([source, target, adjustment = options(), percent = crop->value(), cropImage] {
        QString error;
        Processing::saveImage(Processing::adjust(cropImage(source, percent), adjustment), target, 92, &error);
        return error;
    }));
}

void Gallery::exportVideo(const QString &path)
{
    const auto ffmpeg = QStandardPaths::findExecutable("ffmpeg");
    if (ffmpeg.isEmpty()) { emit status(tr("Install FFmpeg to export video."), true); return; }
    Dialog options(this, tr("Export video"), QFileInfo(path).fileName());
    options.body->addWidget(caption(tr("What to export"), &options));
    auto *choices = new QHBoxLayout;
    auto *group = new QButtonGroup(&options);
    int id = 0;
    for (const auto &name : {tr("Clip"), tr("Clip without sound"), tr("Single frame")}) {
        auto *choice = new QPushButton(name, &options);
        choice->setCheckable(true);
        choice->setProperty("kind", "segment");
        group->addButton(choice, id++);
        choices->addWidget(choice);
    }
    group->button(0)->setChecked(true);
    options.body->addLayout(choices);
    auto *form = new QFormLayout;
    options.body->addLayout(form);
    const auto seconds = [&](const QString &name) {
        auto *control = new QDoubleSpinBox(&options);
        control->setRange(0, 86400);
        control->setSuffix(tr(" s"));
        control->setAccessibleName(name);
        form->addRow(name, control);
        return control;
    };
    auto *from = seconds(tr("Start at"));
    auto *duration = seconds(tr("Duration"));
    duration->setSpecialValueText(tr("To the end"));
    connect(group, &QButtonGroup::idToggled, &options, [form, duration](int choice, bool on) {
        if (on) form->setRowVisible(duration, choice != 2);
    });
    auto *cancel = options.action(tr("Cancel"), {}, "quiet");
    auto *go = options.action(tr("Export…"), "check", "primary");
    connect(cancel, &QPushButton::clicked, &options, &QDialog::reject);
    connect(go, &QPushButton::clicked, &options, &QDialog::accept);
    if (options.exec() != QDialog::Accepted) return;
    const bool frame = group->checkedId() == 2, mute = group->checkedId() == 1;
    const double start = from->value(), length = frame ? 0 : duration->value();
    const auto target = QFileDialog::getSaveFileName(this, tr("Export copy"), QFileInfo(path).absolutePath() +
        (frame ? "/Dmon-frame.png" : "/Dmon-export.mp4"), frame ? tr("PNG image (*.png)") : tr("Video (*.mp4 *.mkv *.webm)"),
        nullptr, QFileDialog::DontConfirmOverwrite);
    if (target.isEmpty()) return;
    if (QFileInfo::exists(target)) { emit status(tr("Choose a new filename to preserve existing media."), true); return; }
    auto staging = std::make_shared<QTemporaryDir>(QFileInfo(target).absolutePath() + "/.dmon-export-XXXXXX");
    if (!staging->isValid()) { emit status(tr("Could not create an export file."), true); return; }
    const auto temp = staging->filePath(QFileInfo(target).fileName());
    auto *job = new QProcess(this);
    auto *pulse = new Pulse(tr("Exporting video"), this);
    QStringList args{"-hide_banner", "-loglevel", "error", "-nostdin", "-progress", "pipe:1", "-ss", QString::number(start),
                     "-protocol_whitelist", "file,pipe", "-i", path, "-map", "0:v:0"};
    if (frame) args << "-frames:v" << "1";
    else {
        if (length > 0) args << "-t" << QString::number(length);
        if (!mute) args << "-map" << "0:a:0?";
    }
    args << temp;
    connect(job, &QProcess::readyReadStandardOutput, this, [=] {
        while (job->canReadLine()) {
            const auto line = job->readLine().trimmed();
            if (length > 0 && line.startsWith("out_time_us="))
                pulse->progress(QObject::tr("Encoding"), line.mid(12).toDouble() / 1000000 / length);
        }
    });
    const auto finish = [=, this](bool ok, const QString &why) {
        const bool saved = ok && QFileInfo(temp).size() > 0 && QFile::rename(temp, target);
        const auto msg = saved ? tr("Export saved") : why.isEmpty() ? tr("Video export failed.") : why;
        pulse->finish(saved, msg);
        emit status(msg, !saved);
        job->deleteLater();
        refresh();
    };
    connect(job, &QProcess::finished, this, [=](int code, QProcess::ExitStatus state) {
        finish(code == 0 && state == QProcess::NormalExit, QString::fromUtf8(job->readAllStandardError()).trimmed());
    });
    connect(job, &QProcess::errorOccurred, this, [=](QProcess::ProcessError error) {
        if (error == QProcess::FailedToStart) finish(false, job->errorString());
    });
    job->start(ffmpeg, args);
}
