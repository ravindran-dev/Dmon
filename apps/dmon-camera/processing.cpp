#include "processing.h"
#include <QDir>
#include <QDateTime>
#include <QImageWriter>
#include <QPainter>
#include <QPdfWriter>
#include <QTemporaryFile>
#include <QStorageInfo>
#include <QTransform>
#include <QUuid>
#include <ZXing/ReadBarcode.h>
#include <algorithm>
#include <cmath>

namespace Processing {
namespace {
int threshold(const QImage &gray)
{
    qint64 counts[256]{}, total = qint64(gray.width()) * gray.height(), sum = 0;
    for (int y = 0; y < gray.height(); ++y) {
        const auto row = gray.constScanLine(y);
        for (int x = 0; x < gray.width(); ++x) {
            ++counts[row[x]];
            sum += row[x];
        }
    }
    qint64 lowCount = 0, lowSum = 0;
    double best = 0;
    int level = 128;
    for (int i = 0; i < 255; ++i) {
        lowCount += counts[i];
        lowSum += i * counts[i];
        if (!lowCount || lowCount == total)
            continue;
        const auto highCount = total - lowCount;
        const double separation = double(lowSum) / lowCount - double(sum - lowSum) / highCount;
        const double score = double(lowCount) * highCount * separation * separation;
        if (score > best) {
            best = score;
            level = i;
        }
    }
    return level;
}
}

QImage adjust(QImage image, const Adjustments &o)
{
    if (o.rotation)
        image = image.transformed(QTransform().rotate(o.rotation));
    if (o.mirror)
        image = image.flipped(Qt::Horizontal);
    const qreal aspect = o.aspect > 0 ? o.aspect : qreal(image.width()) / qMax(1, image.height());
    if (o.aspect > 0 || o.zoom > 100) {
        const int width = qMax(1, qMin(image.width(), qRound(image.height() * aspect)) * 100 / qMax(100, o.zoom));
        const int height = qMax(1, qMin(image.height(), qRound(image.width() / aspect)) * 100 / qMax(100, o.zoom));
        const QSize size = image.size();
        image = image.copy((size.width() - width) / 2, (size.height() - height) / 2, width, height);
        if (o.zoom > 100)
            image = image.scaled(qMin(size.width(), qRound(size.height() * aspect)),
                                 qMin(size.height(), qRound(size.width() / aspect)),
                                 Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
    }
    if (o.brightness == 0 && o.contrast == 0 && o.saturation == 0 && o.filter.isEmpty())
        return image;
    image = image.convertToFormat(QImage::Format_ARGB32);
    const QImage original = image;
    const bool soften = o.filter == "Denoise" || o.filter == "Sharpen";
    const QImage smoothed = soften ? original.scaled(qMax(1, image.width() / 2), qMax(1, image.height() / 2),
        Qt::IgnoreAspectRatio, Qt::SmoothTransformation).scaled(image.size(), Qt::IgnoreAspectRatio, Qt::SmoothTransformation) : original;
    const double strength = o.intensity / 100.0;
    const double contrast = 1.0 + o.contrast / 100.0;
    const double saturation = 1.0 + o.saturation / 100.0;
    for (int y = 0; y < image.height(); ++y) {
        auto row = reinterpret_cast<QRgb *>(image.scanLine(y));
        const auto filtered = reinterpret_cast<const QRgb *>(smoothed.constScanLine(y));
        for (int x = 0; x < image.width(); ++x) {
            const auto p = row[x], smooth = filtered[x];
            const int luma = qGray(p);
            const auto channel = [&](int value, int blurred, int warmth) {
                double next = ((luma + (value - luma) * saturation) - 128) * contrast + 128 + o.brightness;
                if (o.filter == "Monochrome") next = luma;
                if (o.filter == "Warm") next += warmth;
                if (o.filter == "Low light") next = 255 * std::pow(qBound(0.0, next / 255, 1.0), 0.68);
                if (o.filter == "Auto exposure") next += 32 * (1.0 - luma / 255.0);
                if (o.filter == "Denoise") next = blurred;
                if (o.filter == "Sharpen") next += (value - blurred) * 1.2;
                return qBound(0, qRound(value + (next - value) * strength), 255);
            };
            row[x] = qRgba(channel(qRed(p), qRed(smooth), 18), channel(qGreen(p), qGreen(smooth), 4),
                           channel(qBlue(p), qBlue(smooth), -18), qAlpha(p));
        }
    }
    return image;
}

QPolygonF findDocument(const QImage &image)
{
    const auto gray = image.scaled(360, 360, Qt::KeepAspectRatio, Qt::SmoothTransformation)
                           .convertToFormat(QImage::Format_Grayscale8);
    const int w = gray.width(), h = gray.height(), area = w * h;
    if (w < 20 || h < 20) return {};
    const int cutoff = threshold(gray);
    QByteArray seen(area, 0);
    QList<int> queue;
    queue.reserve(area);
    QPolygonF best;
    int bestArea = area / 12;
    for (int i = 0; i < area; ++i) {
        if (seen[i] || gray.constScanLine(i / w)[i % w] <= cutoff)
            continue;
        queue.clear();
        queue.append(i);
        seen[i] = 1;
        QPoint extrema[4]{QPoint(i % w, i / w), QPoint(i % w, i / w),
                          QPoint(i % w, i / w), QPoint(i % w, i / w)};
        int edge = 0;
        for (qsizetype head = 0; head < queue.size(); ++head) {
            const int pos = queue[head], x = pos % w, y = pos / w;
            if (!x || !y || x == w - 1 || y == h - 1) ++edge;
            if (x + y < extrema[0].x() + extrema[0].y()) extrema[0] = {x, y};
            if (x - y > extrema[1].x() - extrema[1].y()) extrema[1] = {x, y};
            if (x + y > extrema[2].x() + extrema[2].y()) extrema[2] = {x, y};
            if (x - y < extrema[3].x() - extrema[3].y()) extrema[3] = {x, y};
            const int neighbors[]{x ? pos - 1 : pos, x < w - 1 ? pos + 1 : pos,
                                  y ? pos - w : pos, y < h - 1 ? pos + w : pos};
            for (int neighbor : neighbors) {
                if (!seen[neighbor] && gray.constScanLine(neighbor / w)[neighbor % w] > cutoff) {
                    seen[neighbor] = 1;
                    queue.append(neighbor);
                }
            }
        }
        if (queue.size() <= bestArea || queue.size() > area * 0.94 || edge > (w + h) * 0.55)
            continue;
        QPolygonF corners;
        for (const auto &point : extrema)
            corners << QPointF(qreal(point.x()) / (w - 1), qreal(point.y()) / (h - 1));
        qreal twiceArea = 0;
        bool valid = true;
        for (int k = 0; k < 4; ++k) {
            const QPointF a = corners[k], b = corners[(k + 1) % 4], c = corners[(k + 2) % 4];
            const QPointF u = b - a, v = c - b;
            valid &= u.x() * v.y() - u.y() * v.x() > 0.008;
            twiceArea += a.x() * b.y() - a.y() * b.x();
        }
        const qreal boxArea = twiceArea * area / 2;
        if (valid && queue.size() > boxArea * 0.65 && queue.size() < boxArea * 1.25) {
            bestArea = queue.size();
            best = corners;
        }
    }
    return best;
}

QImage scan(const QImage &image, const QPolygonF &corners, int rendering, int rotation)
{
    if (image.isNull() || corners.size() != 4) return {};
    QPolygonF source;
    for (auto p : corners) {
        if (!std::isfinite(p.x()) || !std::isfinite(p.y()) ||
            p.x() < 0 || p.x() > 1 || p.y() < 0 || p.y() > 1)
            return {};
        source << QPointF(p.x() * image.width(), p.y() * image.height());
    }
    for (int i = 0; i < 4; ++i) {
        const auto a = source[(i + 1) % 4] - source[i];
        const auto b = source[(i + 2) % 4] - source[(i + 1) % 4];
        if (a.x() * b.y() - a.y() * b.x() < 1) return {};
    }
    const auto length = [&](int a, int b) { return QLineF(source[a], source[b]).length(); };
    const int w = qBound(1, qRound(qMax(length(0, 1), length(2, 3))), 4096);
    const int h = qBound(1, qRound(qMax(length(0, 3), length(1, 2))), 4096);
    QTransform map;
    if (!QTransform::quadToQuad(source, QPolygonF{{0, 0}, {qreal(w), 0}, {qreal(w), qreal(h)}, {0, qreal(h)}}, map))
        return {};
    QImage result(w, h, QImage::Format_RGB32);
    result.fill(Qt::white);
    QPainter painter(&result);
    painter.setRenderHint(QPainter::SmoothPixmapTransform);
    painter.setTransform(map);
    painter.drawImage(0, 0, image);
    painter.end();
    if (rendering) result = result.convertToFormat(QImage::Format_Grayscale8);
    if (rendering == 2) {
        const int level = threshold(result);
        for (int y = 0; y < result.height(); ++y) {
            auto row = result.scanLine(y);
            for (int x = 0; x < result.width(); ++x)
                row[x] = row[x] > level ? 255 : 0;
        }
    }
    if (rotation) result = result.transformed(QTransform().rotate(rotation));
    return result;
}

QStringList decode(const QImage &image)
{
    if (image.isNull()) return {};
    const auto gray = image.scaled(QSize(1280, 1280).boundedTo(image.size()), Qt::KeepAspectRatio,
        Qt::SmoothTransformation).convertToFormat(QImage::Format_Grayscale8);
    const ZXing::ImageView view(gray.constBits(), gray.width(), gray.height(), ZXing::ImageFormat::Lum, gray.bytesPerLine());
    QStringList results;
    for (const auto &barcode : ZXing::ReadBarcodes(view, ZXing::ReaderOptions().setMaxNumberOfSymbols(8))) {
        if (barcode.isValid() && !barcode.text().empty())
            results << QString::fromStdString(barcode.text());
    }
    results.removeDuplicates();
    return results;
}

bool saveImage(const QImage &image, const QString &path, int quality, QString *error)
{
    QTemporaryFile file(QFileInfo(path).absolutePath() + "/.dmon-write-XXXXXX");
    if (!file.open()) {
        *error = file.errorString();
        return false;
    }
    QImageWriter writer(&file, QFileInfo(path).suffix().toLatin1());
    writer.setQuality(quality);
    if (!writer.write(image)) {
        *error = writer.errorString();
        return false;
    }
    if (!file.flush()) {
        *error = file.errorString();
        return false;
    }
    const auto temporary = file.fileName();
    file.close();
    if (QFile::rename(temporary, path)) return true;
    *error = QFileInfo::exists(path) ? QObject::tr("The destination file already exists.")
                                    : QObject::tr("Could not publish the exported file.");
    return false;
}

bool savePdf(const QList<QImage> &pages, const QString &path, QString *error)
{
    if (pages.isEmpty()) {
        *error = QObject::tr("Add at least one page.");
        return false;
    }
    QTemporaryFile file(QFileInfo(path).absolutePath() + "/.dmon-write-XXXXXX");
    if (!file.open()) {
        *error = file.errorString();
        return false;
    }
    {
        QPdfWriter writer(&file);
        writer.setTitle(QObject::tr("Dmon Camera scan"));
        writer.setResolution(144);
        QPainter painter(&writer);
        bool ok = painter.isActive();
        for (qsizetype i = 0; ok && i < pages.size(); ++i) {
            ok = i == 0 || writer.newPage();
            if (!ok) break;
            const QRect viewport = painter.viewport();
            const QSize fit = pages[i].size().scaled(viewport.size(), Qt::KeepAspectRatio);
            QRect target(QPoint(), fit);
            target.moveCenter(viewport.center());
            painter.drawImage(target, pages[i]);
        }
        if (!ok || !painter.end()) {
            *error = QObject::tr("Could not write the PDF pages.");
            return false;
        }
    }
    if (!file.flush()) {
        *error = file.errorString();
        return false;
    }
    const auto temporary = file.fileName();
    file.close();
    if (QFile::rename(temporary, path)) return true;
    *error = QFileInfo::exists(path) ? QObject::tr("The destination file already exists.")
                                    : QObject::tr("Could not publish the exported file.");
    return false;
}

QString storagePath(const QString &directory, const QString &pattern, const QString &extension)
{
    if (directory.isEmpty() || !QDir(directory).isAbsolute() || !QDir().mkpath(directory)) return {};
    QString stamp = QDateTime::currentDateTime().toString(pattern).left(90);
    for (auto &ch : stamp)
        if (!ch.isLetterOrNumber() && ch != '_' && ch != '-') ch = '-';
    return QDir(directory).filePath(QString("Dmon-%1-%2.%3")
        .arg(stamp, QUuid::createUuid().toString(QUuid::Id128).left(12), extension));
}
}

QImage Processing::portrait(const QImage &image, int blur, int foreground, const QImage &background, bool *segmented)
{
    *segmented = false;
    if (image.isNull() || (!blur && !foreground && background.isNull())) return image;
    const auto small = image.scaled(144, 144, Qt::KeepAspectRatio, Qt::SmoothTransformation)
                            .convertToFormat(QImage::Format_RGB32);
    const int w = small.width(), h = small.height();
    if (w < 24 || h < 24) return image;
    struct Histogram {
        qreal counts[512]{};
        qreal total = 0;
        void add(int index) { ++counts[index]; ++total; }
        qreal likelihood(int index) const { return (counts[index] + 0.2) / (total + 102.4); }
    } subject, edges;
    const auto bin = [](QRgb pixel) {
        return (qRed(pixel) >> 5) * 64 + (qGreen(pixel) >> 5) * 8 + (qBlue(pixel) >> 5);
    };
    const auto ellipse = [w, h](int x, int y) {
        const qreal dx = (qreal(x) / w - 0.5) / 0.42;
        const qreal dy = (qreal(y) / h - 0.48) / 0.58;
        return dx * dx + dy * dy;
    };
    for (int y = 0; y < h; ++y) {
        const auto *row = reinterpret_cast<const QRgb *>(small.constScanLine(y));
        for (int x = 0; x < w; ++x) {
            const auto radius = ellipse(x, y);
            if (radius < 0.18) subject.add(bin(row[x]));
            else if (radius > 1.35) edges.add(bin(row[x]));
        }
    }
    if (subject.total < 40 || edges.total < 40) return image;
    QImage mask(w, h, QImage::Format_Grayscale8);
    int core = 0, saturated = 0;
    for (int y = 0; y < h; ++y) {
        auto *out = mask.scanLine(y);
        const auto *row = reinterpret_cast<const QRgb *>(small.constScanLine(y));
        for (int x = 0; x < w; ++x) {
            const auto index = bin(row[x]);
            const auto radius = ellipse(x, y);
            const qreal color = std::log(subject.likelihood(index) / edges.likelihood(index));
            const int alpha = qBound(0, qRound((color + 0.75 - radius * 1.5) * 95 + 110), 255);
            out[x] = radius > 1.6 ? 0 : alpha;
            saturated += out[x] > 190;
            core += radius < 0.18 && color > 0.95;
        }
    }
    if (core < subject.total * 0.38 || saturated < w * h * 0.05 || saturated > w * h * 0.82)
        return image;
    mask = mask.scaled(w / 2, h / 2, Qt::IgnoreAspectRatio, Qt::SmoothTransformation)
               .scaled(image.size(), Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
    QImage back;
    if (!background.isNull()) {
        back = background.scaled(image.size(), Qt::KeepAspectRatioByExpanding, Qt::SmoothTransformation);
        back = back.copy((back.width() - image.width()) / 2, (back.height() - image.height()) / 2, image.width(), image.height());
    } else {
        const int reduction = 1 + blur / 4;
        back = image.scaled(qMax(1, image.width() / reduction), qMax(1, image.height() / reduction),
                            Qt::IgnoreAspectRatio, Qt::SmoothTransformation)
                    .scaled(image.size(), Qt::IgnoreAspectRatio, Qt::SmoothTransformation);
    }
    back = back.convertToFormat(QImage::Format_RGB32);
    auto result = image.convertToFormat(QImage::Format_RGB32);
    for (int y = 0; y < result.height(); ++y) {
        auto *out = reinterpret_cast<QRgb *>(result.scanLine(y));
        const auto *behind = reinterpret_cast<const QRgb *>(back.constScanLine(y));
        const auto *alpha = mask.constScanLine(y);
        for (int x = 0; x < result.width(); ++x) {
            const int opacity = alpha[x];
            const auto blend = [&](int front, int backgroundValue) {
                const int enhanced = qMin(255, front + (255 - front) * foreground / 400);
                return (enhanced * opacity + backgroundValue * (255 - opacity)) / 255;
            };
            out[x] = qRgb(blend(qRed(out[x]), qRed(behind[x])), blend(qGreen(out[x]), qGreen(behind[x])),
                          blend(qBlue(out[x]), qBlue(behind[x])));
        }
    }
    *segmented = true;
    return result;
}
