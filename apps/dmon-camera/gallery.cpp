#include "gallery.h"
#include "playback.h"
#include "integrations.h"
#include "processing.h"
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
    items->setSelectionMode(QAbstractItemView::ExtendedSelection);
    strip->setAccessibleName(tr("Recent captures"));
    strip->setFlow(QListView::LeftToRight);
    strip->setWrapping(false);
    items->setIconSize(QSize(154, 92));
    items->setGridSize(QSize(174, 128));
    items->setSpacing(3);
    items->setItemDelegate(new FilmstripDelegate(true, items));
    items->setMouseTracking(true);
    strip->setIconSize(QSize(112, 80));
    strip->setGridSize(QSize(122, 88));
    strip->setItemDelegate(new FilmstripDelegate(false, strip));
    strip->setMouseTracking(true);
    strip->setMaximumHeight(94);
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
    const QFileInfo file(path);
    if (!file.isFile() || file.isSymLink()) return;
    QDialog dialog(this);
    dialog.setWindowTitle(file.fileName());
    auto *layout = new QVBoxLayout(&dialog);
    if (video(path)) {
        layout->addWidget(new Playback(QUrl::fromLocalFile(path), &dialog), 1);
    } else {
        QImageReader reader(path);
        reader.setAutoTransform(true);
        const auto size = reader.size();
        if (size.isValid()) reader.setScaledSize(size.scaled(1440, 900, Qt::KeepAspectRatio));
        const auto image = reader.read();
        if (image.isNull()) { emit status(reader.errorString(), true); return; }
        auto *preview = new QLabel(&dialog);
        preview->setAlignment(Qt::AlignCenter);
        preview->setPixmap(QPixmap::fromImage(image).scaled(1000, 640, Qt::KeepAspectRatio, Qt::SmoothTransformation));
        layout->addWidget(preview, 1);
        auto *metadata = new QLabel(tr("%1 · %2 × %3 · %4 · %5").arg(file.suffix().toUpper())
            .arg(size.width()).arg(size.height()).arg(QLocale().formattedDataSize(file.size()),
                QLocale().toString(file.lastModified(), QLocale::ShortFormat)), &dialog);
        layout->addWidget(metadata);
    }
    auto *fullscreen = new QPushButton(tr("Toggle fullscreen"), &dialog);
    connect(fullscreen, &QPushButton::clicked, &dialog, [&] { dialog.isFullScreen() ? dialog.showNormal() : dialog.showFullScreen(); });
    layout->addWidget(fullscreen);
    dialog.resize(840, 610);
    dialog.exec();
}

void Gallery::actions(QListWidget *list, const QPoint &point)
{
    if (auto *target = list->itemAt(point); target && !target->isSelected()) {
        list->clearSelection();
        list->setCurrentItem(target);
    }
    const auto paths = selected(list);
    if (paths.isEmpty()) return;
    const auto path = paths.first();
    QMenu menu(this);
    auto *view = menu.addAction(tr("Open"));
    auto *edit = menu.addAction(video(path) ? tr("Trim or export video") : tr("Edit photo"));
    auto *rename = menu.addAction(tr("Rename"));
    auto *folder = menu.addAction(tr("Open containing folder"));
    auto *copy = menu.addAction(tr("Copy file paths"));
    auto *favourite = menu.addAction(tr("Toggle favourites"));
    const auto email = QStandardPaths::findExecutable("xdg-email");
    auto *share = email.isEmpty() ? nullptr : menu.addAction(tr("Attach to email…"));
    auto *trash = menu.addAction(tr("Move to Trash"));
    auto *chosen = menu.exec(list->viewport()->mapToGlobal(point));
    if (chosen == view) open(path);
    if (chosen == edit) video(path) ? exportVideo(path) : editPhoto(path);
    if (chosen == folder) QDesktopServices::openUrl(QUrl::fromLocalFile(QFileInfo(path).absolutePath()));
    if (chosen == copy) QApplication::clipboard()->setText(paths.join('\n'));
    if (share && chosen == share) {
        QStringList attachments;
        for (const auto &file : paths) attachments << "--attach" << file;
        if (!QProcess::startDetached(email, attachments)) emit status(tr("Could not open the default email composer."), true);
    }
    if (chosen == favourite) {
        auto values = settings.value("favourites").toStringList();
        for (const auto &file : paths)
            if (!values.removeOne(file)) values.append(file);
        settings.setValue("favourites", values);
        refresh();
    }
    if (chosen == rename) {
        const QFileInfo file(path);
        bool accepted;
        const auto name = QInputDialog::getText(this, tr("Rename capture"), tr("Name"), QLineEdit::Normal, file.completeBaseName(), &accepted).trimmed();
        if (!accepted || name.isEmpty() || name == "." || name == ".." || name.contains('/') || name.startsWith('.')) return;
        if (!QFile::rename(path, file.dir().filePath(name + "." + file.suffix()))) emit status(tr("Could not rename the capture."), true);
        refresh();
    }
    if (chosen == trash && QMessageBox::question(this, tr("Move captures to Trash"),
            tr("Move %1 selected capture(s) to Trash?").arg(paths.size())) == QMessageBox::Yes) {
        for (const auto &file : paths)
            if (!QFile::moveToTrash(file)) emit status(tr("Could not move %1 to Trash.").arg(QFileInfo(file).fileName()), true);
        refresh();
    }
}

void Gallery::editPhoto(const QString &path)
{
    QImageReader reader(path);
    reader.setAutoTransform(true);
    const auto source = reader.read();
    if (source.isNull()) { emit status(reader.errorString(), true); return; }
    QDialog editor(this);
    editor.setWindowTitle(tr("Edit photo"));
    auto *layout = new QHBoxLayout(&editor);
    auto *preview = new QLabel(&editor);
    preview->setFixedSize(460, 340);
    preview->setAlignment(Qt::AlignCenter);
    layout->addWidget(preview);
    auto *controls = new QFormLayout;
    layout->addLayout(controls);
    auto *rotation = new QComboBox(&editor);
    rotation->addItems({"0°", "90°", "180°", "270°"});
    controls->addRow(tr("Rotation"), rotation);
    auto *flip = new QPushButton(tr("Flip horizontally"), &editor);
    flip->setCheckable(true);
    controls->addRow(flip);
    auto *original = new QPushButton(tr("Show original"), &editor);
    original->setCheckable(true);
    controls->addRow(original);
    auto *filter = new QComboBox(&editor);
    filter->addItems({tr("None"), "Monochrome", "Warm", "Auto exposure", "Low light", "Denoise", "Sharpen"});
    controls->addRow(tr("Filter"), filter);
    const auto spin = [&](const QString &name, int min, int max, int value) {
        auto *control = new QSpinBox(&editor);
        control->setRange(min, max);
        control->setValue(value);
        controls->addRow(name, control);
        return control;
    };
    auto *crop = spin(tr("Crop edges (%)"), 0, 45, 0);
    auto *light = spin(tr("Brightness"), -100, 100, 0);
    auto *contrast = spin(tr("Contrast"), -100, 100, 0);
    auto *saturation = spin(tr("Saturation"), -100, 100, 0);
    auto *intensity = spin(tr("Intensity (%)"), 0, 100, 100);
    const auto options = [&] {
        Processing::Adjustments o;
        o.rotation = rotation->currentIndex() * 90;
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
    const auto sample = source.scaled(460, 340, Qt::KeepAspectRatio, Qt::SmoothTransformation);
    const auto update = [&] {
        const auto view = original->isChecked() ? sample : Processing::adjust(cropImage(sample, crop->value()), options());
        preview->setPixmap(QPixmap::fromImage(view).scaled(preview->size(), Qt::KeepAspectRatio, Qt::SmoothTransformation));
    };
    for (auto *control : {crop, light, contrast, saturation, intensity})
        connect(control, &QSpinBox::valueChanged, &editor, update);
    connect(flip, &QPushButton::toggled, &editor, update);
    connect(original, &QPushButton::toggled, &editor, update);
    connect(rotation, &QComboBox::currentIndexChanged, &editor, update);
    connect(filter, &QComboBox::currentIndexChanged, &editor, update);
    auto *exportButton = new QPushButton(tr("Export copy"), &editor);
    controls->addRow(exportButton);
    connect(exportButton, &QPushButton::clicked, &editor, &QDialog::accept);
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
    bool accepted;
    const auto operation = QInputDialog::getItem(this, tr("Video export"), tr("Operation"),
        {tr("Trim or convert"), tr("Trim or convert without audio"), tr("Extract a frame")}, 0, false, &accepted);
    if (!accepted) return;
    const bool frame = operation == tr("Extract a frame"), mute = operation == tr("Trim or convert without audio");
    const double start = QInputDialog::getDouble(this, tr("Video export"), tr("Start time (seconds)"), 0, 0, 86400, 2, &accepted);
    if (!accepted) return;
    const double length = frame ? 0 : QInputDialog::getDouble(this, tr("Video export"), tr("Duration (0 uses the rest of the video)"),
        0, 0, 86400, 2, &accepted);
    if (!accepted) return;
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
