#pragma once

#include <QImage>
#include <QPolygonF>
#include <QStringList>

namespace Processing {
struct Adjustments {
    qreal aspect = 0;
    int rotation = 0;
    bool mirror = false;
    int brightness = 0;
    int contrast = 0;
    int saturation = 0;
    int intensity = 100;
    int zoom = 100;
    QString filter;
};

QImage adjust(QImage image, const Adjustments &options);
QImage portrait(const QImage &image, int blur, int foreground, const QImage &background, bool *segmented);
QPolygonF findDocument(const QImage &image);
QImage scan(const QImage &image, const QPolygonF &corners, int rendering, int rotation = 0);
QStringList decode(const QImage &image);
bool saveImage(const QImage &image, const QString &path, int quality, QString *error);
bool savePdf(const QList<QImage> &pages, const QString &path, QString *error);
QString storagePath(const QString &directory, const QString &pattern, const QString &extension);
}
