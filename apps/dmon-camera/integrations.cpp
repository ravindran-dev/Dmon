#include "integrations.h"
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QIcon>
#include <QJsonDocument>
#include <QRegularExpression>
#include <QSettings>
#include <QStandardPaths>
#include <QTimer>

namespace {
QJsonObject jsonFile(const QString &path)
{
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly) || file.size() > 1024 * 1024) return {};
    return QJsonDocument::fromJson(file.readAll()).object();
}
QString css(const QColor &color)
{
    return color.name(QColor::HexRgb);
}
}

DmonTheme::DmonTheme(QApplication &application)
    : QObject(&application), app(application), platform(app.palette()), systemFont(app.font()),
      systemIcons(QIcon::themeName()), config(QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation))
{
    auto timer = new QTimer(this);
    timer->setInterval(50);
    timer->setSingleShot(true);
    connect(&watcher, &QFileSystemWatcher::fileChanged, timer, qOverload<>(&QTimer::start));
    connect(&watcher, &QFileSystemWatcher::directoryChanged, timer, qOverload<>(&QTimer::start));
    connect(timer, &QTimer::timeout, this, &DmonTheme::reload);
    reload();
}

QColor DmonTheme::color(const QString &token) const
{
    const QColor active(data.value("colors").toObject().value(token).toString());
    if (active.isValid()) return active;
    static const QHash<QString, QPalette::ColorRole> roles{
        {"bg0", QPalette::Window}, {"bg1", QPalette::AlternateBase}, {"surface", QPalette::Base},
        {"elevated", QPalette::Button}, {"fg", QPalette::WindowText}, {"fg2", QPalette::Text},
        {"fg3", QPalette::PlaceholderText}, {"border", QPalette::Mid}, {"faint", QPalette::Mid},
        {"accent", QPalette::Highlight}, {"accent_hover", QPalette::Accent},
        {"on_accent", QPalette::HighlightedText}, {"selection", QPalette::Highlight},
        {"hover", QPalette::AlternateBase}, {"secondary_accent", QPalette::Link},
        {"success", QPalette::Link}, {"warning", QPalette::LinkVisited}, {"error", QPalette::BrightText},
        {"shadow", QPalette::Shadow}, {"overlay", QPalette::WindowText}};
    if (token == "secondary_accent" && data.value("colors").toObject().contains("cyan")) return color("cyan");
    if (token == "selection" && data.value("colors").toObject().contains("accent")) return color("accent");
    if (token == "hover" && data.value("colors").toObject().contains("elevated")) return color("elevated");
    return platform.color(roles.value(token, QPalette::WindowText));
}

bool DmonTheme::light() const
{
    return data.value("mode").toString() == "light" ||
           (data.isEmpty() && platform.color(QPalette::Window).lightness() > 127);
}

int DmonTheme::animation(int duration) const
{
    return reduced ? 0 : qRound(duration * qBound(0.0, appearance.value("animation_speed").toDouble(1), 4.0));
}

int DmonTheme::radius() const
{
    return qBound(0, appearance.value("corner_radius").toInt(12), 40);
}

qreal DmonTheme::shadowStrength() const
{
    return qBound(0.0, appearance.value("shadow_intensity").toDouble(0.16), 1.0);
}

void DmonTheme::reload()
{
    const QString tokens = config + "/dmon/theme/tokens.json";
    const QString preferences = config + "/dmon/config.toml";
    const QString gtk = config + "/gtk-3.0/settings.ini";
    const QString qt = config + "/qt6ct/qt6ct.conf";
    for (const auto &path : {tokens, preferences, gtk, qt}) {
        if (QFileInfo::exists(path) && !watcher.files().contains(path)) watcher.addPath(path);
        QDir parent = QFileInfo(path).dir();
        while (!parent.exists() && parent.cdUp()) {}
        if (!watcher.directories().contains(parent.absolutePath())) watcher.addPath(parent.absolutePath());
    }
    data = jsonFile(tokens);
    if (data.isEmpty()) {
        const auto dataHome = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
        for (const auto &base : {qEnvironmentVariable("DMON_DATA"), dataHome + "/dmon", QString("/usr/share/dmon")}) {
            if (base.isEmpty()) continue;
            data = jsonFile(base + "/branding/themes/void.json");
            if (!data.isEmpty()) break;
        }
    }
    appearance = data.value("appearance").toObject();
    QSettings desktop(gtk, QSettings::IniFormat);
    desktop.sync();
    auto font = systemFont;
    QString desktopFont = desktop.value("Settings/gtk-font-name").toString();
    QString icons = desktop.value("Settings/gtk-icon-theme-name", systemIcons).toString();
    if (qEnvironmentVariable("QT_QPA_PLATFORMTHEME") == "qt6ct") {
        QSettings qtDesktop(qt, QSettings::IniFormat);
        if (font.fromString(qtDesktop.value("Fonts/general").toString())) desktopFont.clear();
        icons = qtDesktop.value("Appearance/icon_theme", icons).toString();
    }
    const QString description = appearance.value("font_family").toString(desktopFont);
    const auto parsed = QRegularExpression(R"((.+?)\s+(\d+(?:\.\d+)?)$)").match(description);
    if (parsed.hasMatch()) {
        auto family = parsed.captured(1).trimmed();
        if (family.endsWith(',')) family.chop(1);
        font.setFamily(family.trimmed());
        font.setPointSizeF(qBound(6.0, parsed.captured(2).toDouble(), 42.0));
    } else if (!description.isEmpty()) {
        font.setFamily(description);
    }
    if (appearance.value("font_size").isDouble())
        font.setPointSizeF(qBound(6.0, appearance.value("font_size").toDouble(), 42.0));
    app.setFont(font);
    QIcon::setThemeName(appearance.value("icon_theme").toString(icons));
    reduced = appearance.value("reduced_motion").toBool() || !desktop.value("Settings/gtk-enable-animations", true).toBool();
    QFile settings(preferences);
    if (settings.open(QIODevice::ReadOnly)) {
        const auto group = QRegularExpression(R"((?m)^\[appearance\]\s*\n([^\[]*))").match(QString::fromUtf8(settings.read(128 * 1024)));
        const auto motion = QRegularExpression(R"mot((?m)^\s*motion\s*=\s*["'](reduced|off)["'])mot").match(group.captured(1));
        reduced |= motion.hasMatch();
    }
    QPalette palette = platform;
    for (const auto &[role, token] : QList<QPair<QPalette::ColorRole, QString>>{
             {QPalette::Window, "bg0"}, {QPalette::Base, "surface"}, {QPalette::AlternateBase, "bg1"},
             {QPalette::WindowText, "fg"}, {QPalette::Text, "fg"}, {QPalette::PlaceholderText, "fg3"},
             {QPalette::Button, "surface"}, {QPalette::ButtonText, "fg"}, {QPalette::Highlight, "selection"},
             {QPalette::HighlightedText, "on_accent"}, {QPalette::Accent, "accent"}, {QPalette::Link, "secondary_accent"},
             {QPalette::Mid, "border"}, {QPalette::Shadow, "shadow"}, {QPalette::BrightText, "error"}})
        palette.setColor(role, color(token));
    palette.setColor(QPalette::Disabled, QPalette::ButtonText, color("fg3"));
    palette.setColor(QPalette::Disabled, QPalette::Text, color("fg3"));
    app.setPalette(palette);
    const auto fill = [&](const QString &key) { return css(color(key)); };
    const auto round = QString::number(radius());
    const auto surface = color("bg1");
    const QString glass = QString("rgba(%1,%2,%3,%4)").arg(surface.red()).arg(surface.green()).arg(surface.blue())
        .arg(qRound(255 * qBound(0.0, data.value("glass").toDouble(1), 1.0)));
    const auto mix = [](QColor base, QColor tint, qreal part) {
        return QColor::fromRgbF(base.redF() * (1 - part) + tint.redF() * part,
                                base.greenF() * (1 - part) + tint.greenF() * part,
                                base.blueF() * (1 - part) + tint.blueF() * part);
    };
    const qreal pointSize = font.pointSizeF() > 0 ? font.pointSizeF() : font.pixelSize() * 0.75;
    QString style = QStringLiteral(R"CSS(
        QFrame[card="true"] { background: @glass@; border: 1px solid @border@; border-radius: @radius@px; }
        QFrame[kind="stage"], QFrame[kind="deck"], QFrame[kind="rail"] {
            background: qlineargradient(x1:0,y1:0,x2:1,y2:1,stop:0 @raised@,stop:1 @stage@);
            border: 0; border-radius: @stageRadius@px;
        }
        QFrame[kind="rail"] {
            background: qlineargradient(x1:0,y1:0,x2:0,y2:1,stop:0 @stage@,stop:0.7 @background@,stop:1 @railTint@);
        }
        QFrame[kind="recentShelf"], QFrame[kind="settingsGroup"], QFrame[kind="filterPanel"] {
            background: @stage@; border-color: @stageEdge@; border-radius: @stageRadius@px;
        }
        QWidget[kind="masthead"] { border-bottom: 1px solid @stageEdge@; }
        QLabel[kind="badge"] {
            background: @surface@; border: 1px solid @stageEdge@; border-radius: @controlRadius@px;
            padding: 4px 10px; color: @muted@;
        }
        QWidget[kind="standby"] {
            background: qradialgradient(cx:0.5, cy:0.44, fx:0.5, fy:0.44, radius:0.7, stop:0 @lensWash@, stop:0.52 @stage@, stop:1 @background@);
        }
        QWidget[kind="standby"] { border: 0; border-radius: @radius@px; }
        QFrame[kind="inspector"] { background: @stage@; border-color: @stageEdge@; border-radius: @stageRadius@px; }
        QFrame[kind="modeBar"] { background: @stage@; border-radius: @stageRadius@px; }
        QLabel[muted="true"] { color: @muted@; }
        QLabel[kind="recordBadge"] { background: @active@; border-radius: @controlRadius@px; padding: 4px 8px; }
        QLabel[status="error"] { color: @error@; }
        QLabel[status="active"] { color: @success@; }
        QLabel[type="brand"], QLabel[type="title"], QLabel[type="pageTitle"] { font-weight: 650; }
        QLabel[type="title"] { font-size: @title@pt; }
        QLabel[type="brand"] { font-size: @brand@pt; }
        QLabel[kind="privacy"] { font-size: @small@pt; color: @muted@; }
        QLabel[kind="statusBanner"] { background: @surface@; border-radius: @radius@px; padding: 7px 12px; }
        QToolButton[kind="badgeAction"] {
            background: @surface@; border: 0; border-radius: @controlRadius@px; padding: 6px 9px;
        }
        QToolButton[kind="badgeAction"]::menu-indicator { image: none; }
        QToolButton[kind="badgeAction"]:hover, QToolButton[kind="badgeAction"]:checked { background: @active@; }
        QSlider::groove:horizontal { height: 4px; background: @border@; border-radius: 2px; }
        QSlider::sub-page:horizontal { background: @active@; border-radius: 2px; }
        QSlider::handle:horizontal {
            background: @accent@; width: 12px; margin: -4px 0; border-radius: 6px;
        }
        QLabel[type="standbyTitle"] { font-size: @standbyTitle@pt; font-weight: 650; }
        QLabel[type="pageTitle"] { font-size: @pageTitle@pt; }
        QLabel[type="section"] { font-size: @section@pt; font-weight: 650; }
        QPushButton, QToolButton {
            padding: 6px 11px; background: @surface@; border: 1px solid @border@; border-radius: @controlRadius@px;
        }
        QPushButton:hover:enabled, QToolButton:hover:enabled { background: @hover@; }
        QPushButton:focus, QToolButton:focus, QLineEdit:focus, QComboBox:focus, QSpinBox:focus { border-color: @accent@; }
        QPushButton:disabled, QToolButton:disabled { color: @muted@; }
        QPushButton:checked, QToolButton:checked { background: @active@; color: @text@; }
        QPushButton[kind="mode"], QPushButton[kind="quiet"] {
            background: transparent; border: 1px solid transparent;
        }
        QPushButton[kind="mode"] { padding: 6px 12px; color: @muted@; }
        QPushButton[kind="mode"][railItem="true"] {
            text-align: left; color: @text@; font-size: @nav@pt; padding: 9px 10px; min-height: 25px;
        }
        QPushButton[kind="mode"][railItem="true"]:checked {
            background: @railActive@;
            color: @text@; border-left: 3px solid @accent@; font-weight: 650;
        }
        QPushButton[kind="mode"]:checked {
            background: @active@; color: @text@; border-color: @stageEdge@; font-weight: 600;
        }
        QPushButton[kind="quiet"]:checked { background: @active@; border-color: @stageEdge@; }
        QPushButton[kind="mode"]:hover:enabled, QPushButton[kind="quiet"]:hover:enabled { background: @hover@; }
        QPushButton[kind="mode"]:focus, QPushButton[kind="quiet"]:focus { border-color: @accent@; }
        QPushButton[kind="primary"] {
            background: @accent@; color: @onAccent@; border-color: @accent@; font-weight: 650;
            padding: 8px 20px;
        }
        QPushButton[kind="primary"]:hover:enabled { background: @accentHover@; }
        QPushButton[kind="thumbnail"] { padding: 0; border-color: @stageEdge@; }
        QToolButton[kind="squareAction"], QPushButton[kind="roundAction"] {
            background: qlineargradient(x1:0,y1:0,x2:0,y2:1,stop:0 @raised@,stop:1 @surface@);
            border-color: @stageEdge@; padding: 5px 4px;
        }
        QPushButton[kind="roundAction"] { border-radius: 22px; }
        QToolButton[kind="squareAction"]:checked { border-color: @accent@; }
        QToolButton[kind="squareAction"]::menu-indicator { image: none; }
        QToolButton[kind="squareAction"]:hover, QPushButton[kind="roundAction"]:hover { background: @active@; }
        QPushButton[kind="preset"] { padding: 5px 6px; }
        QPushButton[kind="preset"]:checked { color: @text@; border-color: @accent@; background: @active@; }
        QCheckBox { spacing: 8px; padding: 3px 0; }
        QLineEdit, QComboBox, QSpinBox, QPlainTextEdit {
            background: @surface@; border: 1px solid @border@; border-radius: @controlRadius@px; padding: 5px 7px;
        }
        QComboBox { padding-right: 18px; }
        QScrollBar:vertical { background: transparent; width: 7px; margin: 3px 0; }
        QScrollBar:horizontal { background: transparent; height: 7px; margin: 0 3px; }
        QScrollBar::handle { background: @stageEdge@; border-radius: 3px; min-height: 24px; min-width: 24px; }
        QScrollBar::handle:hover { background: @muted@; }
        QScrollBar::add-line, QScrollBar::sub-line { height: 0; width: 0; }
        QScrollBar::add-page, QScrollBar::sub-page { background: transparent; }
        QTabWidget::pane { border: none; border-top: 1px solid @stageEdge@; }
        QTabBar::tab {
            background: transparent; color: @muted@; border-bottom: 2px solid transparent; padding: 7px 6px;
        }
        QTabBar::tab:selected { color: @text@; border-color: @accent@; }
        QTabBar::tab:hover { color: @text@; background: @hover@; }
        QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; }
        QListWidget[kind="gallery"], QListWidget[kind="recent"] {
            background: transparent; border: 0; outline: 0;
        }
        QListWidget[kind="gallery"]::item, QListWidget[kind="recent"]::item {
            padding: 4px; border: 1px solid transparent; border-radius: @controlRadius@px; color: @muted@;
        }
        QListWidget[kind="gallery"]::item:selected, QListWidget[kind="recent"]::item:selected {
            background: @active@; border-color: @stageEdge@; color: @text@;
        }
        QListWidget[kind="gallery"]::item:hover, QListWidget[kind="recent"]::item:hover { background: @hover@; }
    )CSS");
    const QList<QPair<QString, QString>> values{
        {"glass", glass}, {"border", fill("border")}, {"radius", round},
        {"stageRadius", QString::number(qRound(radius() * 1.35))}, {"lensWash", css(mix(color("bg1"), color("accent"), 0.09))},
        {"controlRadius", QString::number(qMin(12, radius()))}, {"stage", fill("bg1")}, {"background", fill("bg0")},
        {"stageEdge", css(mix(color("border"), color("accent"), 0.14))},
        {"raised", css(mix(color("bg1"), color("elevated"), 0.65))},
        {"railTint", css(mix(color("bg0"), color("secondary_accent"), 0.10))},
        {"railActive", css(mix(color("surface"), color("accent"), 0.24))},
        {"section", QString::number(pointSize * 1.24)}, {"nav", QString::number(pointSize * 1.16)},
        {"active", css(mix(color("surface"), color("accent"), 0.12))}, {"muted", fill("fg2")},
        {"text", fill("fg")}, {"error", fill("error")}, {"success", fill("success")},
        {"title", QString::number(pointSize * 1.3)}, {"pageTitle", QString::number(pointSize * 1.8)},
        {"brand", QString::number(pointSize * 1.52)}, {"standbyTitle", QString::number(pointSize * 1.85)},
        {"small", QString::number(pointSize * 0.94)},
        {"surface", fill("surface")}, {"hover", fill("hover")}, {"accent", fill("accent")},
        {"onAccent", fill("on_accent")}, {"accentHover", fill("accent_hover")}};
    for (const auto &[key, value] : values) style.replace("@" + key + "@", value);
    app.setStyleSheet(style);
    emit changed();
}

Pulse::Pulse(const QString &operation, QObject *parent) : QObject(parent)
{
    if (qEnvironmentVariableIsEmpty("WAYLAND_DISPLAY")) return;
    const auto shell = QStandardPaths::findExecutable("dmon-popups");
    if (shell.isEmpty()) return;
    process.setStandardOutputFile(QProcess::nullDevice());
    process.setStandardErrorFile(QProcess::nullDevice());
    process.start(shell, {"launch-toast", "--icon", "org.dmon.Camera", "--sub", QObject::tr("Working"),
                          "--progress-stdin", "--delay", "0.2", "--", operation});
}

Pulse::~Pulse()
{
    end("cancelled", {});
    if (process.state() != QProcess::NotRunning && !process.waitForFinished(60)) {
        process.kill();
        process.waitForFinished(250);
    }
}

void Pulse::event(const QJsonObject &message)
{
    if (process.state() != QProcess::NotRunning)
        process.write(QJsonDocument(message).toJson(QJsonDocument::Compact) + '\n');
}

void Pulse::progress(const QString &message, double fraction)
{
    if (!ended)
        event({{"message", message}, {"fraction", fraction < 0 ? QJsonValue() : QJsonValue(qBound(0.0, fraction, 1.0))}});
}

void Pulse::end(const QString &result, const QString &message)
{
    if (ended) return;
    ended = true;
    event({{"result", result}, {"message", message}});
    process.closeWriteChannel();
    // Pulse displays its own completion state after it receives the final event.
    if (process.state() != QProcess::NotRunning)
        QTimer::singleShot(3000, this, [this] { if (process.state() != QProcess::NotRunning) process.terminate(); });
}

void Pulse::finish(bool success, const QString &message)
{
    end(success ? "complete" : "failed", message);
    QTimer::singleShot(3200, this, &QObject::deleteLater);
}

void Pulse::cancel()
{
    end("cancelled", {});
    QTimer::singleShot(3200, this, &QObject::deleteLater);
}

void notifyCapture(const QString &message)
{
    const auto tool = QStandardPaths::findExecutable("notify-send");
    if (!tool.isEmpty())
        QProcess::startDetached(tool, {"--app-name=Dmon Camera", "--icon=org.dmon.Camera", "--", "Dmon Camera", message});
}
