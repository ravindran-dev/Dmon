#include <QMenu>
#include <QSaveFile>
#include <QFontDatabase>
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
    app.installEventFilter(this);
    reload();
}

// Menus need a see-through window for their rounded corners.
bool DmonTheme::eventFilter(QObject *watched, QEvent *event)
{
    if (event->type() == QEvent::Polish)
        if (auto *menu = qobject_cast<QMenu *>(watched)) menu->setAttribute(Qt::WA_TranslucentBackground);
    return QObject::eventFilter(watched, event);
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
    if (!data.isEmpty() && !appearance.contains("font_family") &&
        QFontDatabase::families().contains("JetBrainsMono Nerd Font")) {
        font.setFamily("JetBrainsMono Nerd Font");
        font.setPointSizeF(qBound(6.0, font.pointSizeF(), 10.0));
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
    // QSS takes images only from files, so the themed combo arrow is written to the cache
    const auto chevron = [](const QColor &ink, bool up = false) {
        const QString folder = QStandardPaths::writableLocation(QStandardPaths::CacheLocation);
        const QString file = folder + (up ? "/chevron-up-" : "/chevron-") + ink.name().mid(1) + ".svg";
        QSaveFile out(file);
        if (!QFileInfo::exists(file) && QDir().mkpath(folder) && out.open(QIODevice::WriteOnly)) {
            out.write("<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><path d='" +
                      QByteArray(up ? "M2 6.5 5 3.5 8 6.5" : "M2 3.5 5 6.5 8 3.5") + "' "
                      "fill='none' stroke='" + ink.name().toLatin1() + "' stroke-width='1.4'/></svg>");
            out.commit();
        }
        return file;
    };
    const auto fill = [&](const QString &key) { return css(color(key)); };
    const auto round = QString::number(radius());
    const auto mix = [](QColor base, QColor tint, qreal part) {
        return QColor::fromRgbF(base.redF() * (1 - part) + tint.redF() * part,
                                base.greenF() * (1 - part) + tint.greenF() * part,
                                base.blueF() * (1 - part) + tint.blueF() * part);
    };
    const qreal pointSize = font.pointSizeF() > 0 ? font.pointSizeF() : font.pixelSize() * 0.75;
    QString style = QStringLiteral(R"CSS(
        QWidget#dmonRoot { background: @background@; }
        QDialog#dmonDialog { background: @panel@; }
        QWidget[kind="studio"], QWidget[kind="dock"], QWidget[kind="filmstrip"] {
            background: @panel@; border: 1px solid @hairline@; border-radius: @cardRadius@px;
        }
        QWidget[kind="standby"] {
            background: qradialgradient(cx:0.5, cy:0.42, fx:0.5, fy:0.42, radius:0.75, stop:0 @wash@, stop:1 @panel@);
        }
        QFrame[kind="section"] { background: @card@; border: 1px solid @hairline@; border-radius: @cardRadius@px; }
        QFrame[kind="floating"] { background: @glass@; border: 1px solid @hairline@; border-radius: 22px; }
        QLabel[kind="chip"] { background: @glass@; border: 1px solid @hairline@; border-radius: 10px; padding: 4px 12px; color: @text@; font-size: @small@pt; }
        QFrame[kind="statusPill"] { background: @tint@; border: 1px solid @hairline@; border-radius: 15px; }
        QLabel[type="caption"] { color: @muted@; font-size: @tiny@pt; font-weight: 700; }
        QProgressBar { background: @border@; border: 0; border-radius: 3px; max-height: 6px; }
        QProgressBar::chunk { background: @accent@; border-radius: 3px; }
        QLabel[kind="notice"] {
            background: @surface@; color: @text@; border: 1px solid @border@; border-radius: @controlRadius@px; padding: 6px 16px;
        }
        QLabel[kind="notice"][status="error"] { color: @error@; border-color: @error@; }
        QLabel[muted="true"] { color: @muted@; }
        QLabel[kind="privacy"] { font-size: @small@pt; color: @muted@; }
        QLabel[type="brand"], QLabel[type="title"], QLabel[type="pageTitle"], QLabel[type="section"] { font-weight: 650; }
        QLabel[type="brand"] { font-size: @brand@pt; }
        QLabel[type="title"] { font-size: @title@pt; }
        QLabel[type="section"] { font-size: @section@pt; }
        QLabel[type="pageTitle"] { font-size: @pageTitle@pt; }
        QLabel[type="standbyTitle"] { font-size: @standbyTitle@pt; font-weight: 650; }

        QPushButton, QToolButton {
            padding: 6px 11px; background: @surface@; border: 1px solid transparent; border-radius: @controlRadius@px;
        }
        QPushButton:hover:enabled, QToolButton:hover:enabled { background: @hover@; }
        QPushButton:focus, QToolButton:focus { border-color: @accent@; }
        QPushButton:disabled, QToolButton:disabled { color: @faint@; }
        QPushButton:checked, QToolButton:checked { background: @active@; color: @text@; }
        QPushButton[kind="quiet"] { background: transparent; padding: 6px 9px; }
        QPushButton[kind="quiet"]:hover:enabled { background: @hover@; }
        QPushButton[kind="quiet"]:checked { background: @tint@; }
        QPushButton[kind="rail"] { background: transparent; border: 1px solid transparent; border-radius: 14px; min-height: 30px; padding: 6px 0; color: @muted@; }
        QPushButton[kind="rail"][expanded="true"] { text-align: left; padding: 7px 14px; }
        QPushButton[kind="rail"]:hover:enabled { background: @hover@; color: @text@; }
        QPushButton[kind="rail"]:checked { background: @accent@; color: @onAccent@; font-weight: 700; }
        QPushButton[kind="rail"]:focus { border-color: @accentHover@; }
        QPushButton[kind="chip"] { background: @card@; border: 1px solid @hairline@; border-radius: 16px; padding: 6px 14px; }
        QPushButton[kind="close"] { background: @card@; border: 1px solid @hairline@; border-radius: 17px; padding: 0; }
        QPushButton[kind="chip"]:checked { background: @tint@; border-color: @accent@; }
        QToolButton[kind="tile"] { background: @raised@; border: 1px solid @hairline@; border-radius: 12px; padding: 8px 10px; text-align: left; }
        QToolButton[kind="tile"]:checked { background: @accent@; color: @onAccent@; font-weight: 700; }
        QPushButton[kind="danger"] { border: 1px solid @error@; color: @error@; background: transparent; padding: 7px 16px; border-radius: 16px; }
        QPushButton[kind="danger"]:hover:enabled { background: @hover@; }
        QToolButton[kind="float"], QPushButton[kind="float"] {
            background: transparent; min-width: 18px; min-height: 20px; padding: 6px 9px; border-radius: 16px; font-size: @small@pt;
        }
        QToolButton[kind="float"]:hover:enabled, QPushButton[kind="float"]:hover:enabled { background: @hover@; }
        QToolButton[kind="float"]:checked { background: @tint@; border-color: @accent@; }
        QToolButton[kind="float"]::menu-indicator { image: none; }
        QPushButton[kind="segment"] { background: transparent; color: @muted@; padding: 3px 12px; border-radius: 10px; font-size: @small@pt; }
        QPushButton[kind="segment"]:hover:enabled { color: @text@; }
        QPushButton[kind="segment"]:checked { background: @tint@; color: @text@; }
        QPushButton[kind="round"] { background: @surface@; border-radius: 23px; padding: 0; }
        QPushButton[kind="thumbnail"] { padding: 0; background: @surface@; border: 1px solid @border@; border-radius: 14px; }
        QPushButton[kind="primary"] { background: @accent@; color: @onAccent@; font-weight: 650; padding: 8px 18px; border-radius: 14px; }
        QPushButton[kind="primary"]:hover:enabled { background: @accentHover@; }
        QPushButton[kind="primary"]:focus { border-color: @text@; }
        QToolButton[kind="filter"] { padding: 4px 2px; background: transparent; border: 2px solid transparent; font-size: @small@pt; }
        QToolButton[kind="filter"]:checked { border-color: @accent@; background: @tint@; }
        QPushButton[kind="disclosure"] { background: transparent; text-align: left; padding: 4px 0; color: @muted@; }
        QPushButton[kind="disclosure"]:hover, QPushButton[kind="disclosure"]:checked { color: @text@; background: transparent; }

        QCheckBox { spacing: 8px; padding: 3px 0; }
        QLineEdit, QComboBox, QSpinBox, QPlainTextEdit, QListWidget {
            background: @surface@; border: 1px solid @border@; border-radius: @controlRadius@px; padding: 5px 7px;
        }
        QLineEdit:focus, QComboBox:focus, QSpinBox:focus { border-color: @accent@; }
        QComboBox { padding-right: 18px; }
        QComboBox::drop-down { border: 0; width: 22px; }
        QComboBox::down-arrow { image: url("@chevron@"); width: 10px; height: 10px; }
        QMenu { background: @panel@; border: 1px solid @border@; border-radius: @controlRadius@px; padding: 4px; }
        QMenu::item { padding: 7px 26px 7px 12px; border-radius: 8px; }
        QMenu::item:selected { background: @accent@; color: @onAccent@; }
        QMenu::item:disabled { color: @faint@; background: transparent; }
        QMenu::icon { padding-left: 8px; }
        QMenu::separator { height: 1px; background: @hairline@; margin: 4px 8px; }
        QAbstractSpinBox::up-button, QAbstractSpinBox::down-button {
            subcontrol-origin: border; width: 20px; border: 0; background: transparent;
        }
        QAbstractSpinBox::up-button { subcontrol-position: top right; margin: 2px 3px 0 0; }
        QAbstractSpinBox::down-button { subcontrol-position: bottom right; margin: 0 3px 2px 0; }
        QAbstractSpinBox::up-button:hover, QAbstractSpinBox::down-button:hover { background: @hover@; border-radius: 5px; }
        QAbstractSpinBox::up-arrow { image: url("@chevronUp@"); width: 9px; height: 9px; }
        QAbstractSpinBox::down-arrow { image: url("@chevron@"); width: 9px; height: 9px; }
        QDoubleSpinBox { background: @surface@; border: 1px solid @border@; border-radius: @controlRadius@px; padding: 5px 7px; }
        QToolTip { background: @surface@; color: @text@; border: 1px solid @border@; padding: 4px 6px; }
        QSlider::groove:horizontal { height: 3px; background: @border@; border-radius: 1px; }
        QSlider::sub-page:horizontal { background: @accent@; border-radius: 1px; }
        QSlider::handle:horizontal { background: @text@; width: 12px; margin: -5px 0; border-radius: 6px; }
        QScrollBar:vertical { background: transparent; width: 6px; margin: 3px 0; }
        QScrollBar:horizontal { background: transparent; height: 6px; margin: 0 3px; }
        QScrollBar::handle { background: @border@; border-radius: 3px; min-height: 24px; min-width: 24px; }
        QScrollBar::handle:hover { background: @faint@; }
        QScrollBar::add-line, QScrollBar::sub-line { height: 0; width: 0; }
        QScrollBar::add-page, QScrollBar::sub-page { background: transparent; }
        QTabWidget::pane { border: none; border-top: 1px solid @line@; }
        QTabBar::tab { background: transparent; color: @muted@; border-bottom: 2px solid transparent; padding: 7px 8px; }
        QTabBar::tab:selected { color: @text@; border-color: @accent@; }
        QFrame[card="true"] { background: @panel@; border: 1px solid @line@; border-radius: @radius@px; }
        QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; }
        QListWidget[kind="gallery"], QListWidget[kind="recent"] { background: transparent; border: 0; outline: 0; padding: 0; }
        QListWidget[kind="gallery"]::item, QListWidget[kind="recent"]::item {
            padding: 4px; border: 1px solid transparent; border-radius: @controlRadius@px; color: @muted@;
        }
        QListWidget[kind="gallery"]::item:selected, QListWidget[kind="recent"]::item:selected {
            background: @tint@; border-color: @accent@; color: @text@;
        }
        QListWidget[kind="gallery"]::item:hover, QListWidget[kind="recent"]::item:hover { background: @hover@; }
        QLabel[kind="statusBanner"] { background: @surface@; border-radius: @radius@px; padding: 7px 12px; }
    )CSS");
    // surfaces take a breath of the theme accent; a grey accent leaves them neutral
    const auto glassColor = color("bg1");
    const QString glass = QString("rgba(%1,%2,%3,%4)").arg(glassColor.red()).arg(glassColor.green()).arg(glassColor.blue())
        .arg(qRound(255 * qBound(0.6, data.value("glass").toDouble(1), 1.0)));
    const QList<QPair<QString, QString>> values{
        {"border", fill("border")}, {"radius", round}, {"cardRadius", QString::number(qRound(radius() * 1.5))},
        {"hairline", css(mix(color("bg1"), color("overlay"), 0.09))},
        {"card", css(mix(color("bg1"), color("surface"), 0.6))},
        {"raised", css(mix(color("surface"), color("elevated"), 0.6))},
        {"tiny", QString::number(pointSize * 0.82)}, {"chevron", chevron(color("fg2"))}, {"chevronUp", chevron(color("fg2"), true)}, {"glass", glass},
        {"controlRadius", QString::number(qMin(12, radius()))}, {"background", fill("bg0")},
        {"panel", css(mix(color("bg1"), color("accent"), 0.025))},
        {"line", css(mix(color("bg1"), color("border"), 0.75))},
        {"tint", css(mix(color("surface"), color("accent"), 0.14))},
        {"wash", css(mix(color("bg0"), color("accent"), 0.045))},
        {"section", QString::number(pointSize * 1.08)},
        {"active", css(mix(color("surface"), color("accent"), 0.12))}, {"muted", fill("fg2")}, {"faint", fill("faint")},
        {"text", fill("fg")}, {"error", fill("error")},
        {"title", QString::number(pointSize * 1.25)}, {"pageTitle", QString::number(pointSize * 1.8)},
        {"brand", QString::number(pointSize * 1.15)}, {"standbyTitle", QString::number(pointSize * 1.9)},
        {"small", QString::number(pointSize * 0.92)},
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
