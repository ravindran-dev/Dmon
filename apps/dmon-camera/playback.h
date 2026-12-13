#pragma once

#include <QWidget>

class QUrl;

class Playback final : public QWidget {
public:
    explicit Playback(const QUrl &source, QWidget *parent = nullptr);
};
