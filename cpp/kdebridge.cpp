// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

#define TRANSLATION_DOMAIN "kudari"

#include "kdebridge.h"
#include "kudari/src/kde.cxx.h"

#include <KAboutData>
#include <KActionCollection>
#include <KColorScheme>
#include <KConfig>
#include <KConfigGroup>
#include <KConfigWatcher>
#include <kconfig_version.h>
#include <KCrash>
#include <KGlobalAccel>
#include <KGlobalShortcutInfo>
#include <KHelpMenu>
// kio/global.h uses one of its own deprecated types.
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
#include <KIO/CopyJob>
#include <KIO/JobUiDelegateFactory>
#include <KIO/OpenUrlJob>
#pragma GCC diagnostic pop
#include <KLocalizedQmlContext>
#include <KLocalizedString>
#include <KMessageBox>
#include <KNotification>
#include <KNotifyConfigWidget>
#include <KPluginMetaData>
#include <KSharedConfig>
#include <KShortcutsDialog>
#include <KStandardAction>
#include <KStandardActions>
#include <KStatusNotifierItem>
#include <KToggleFullScreenAction>
#include <KUriFilter>
#include <KWindowEffects>
#include <KWayland/Client/connection_thread.h>
#include <KWayland/Client/plasmashell.h>
#include <KWayland/Client/registry.h>
#include <KWayland/Client/surface.h>
#include <LayerShellQt/Window>

#include <QAction>
#include <QApplication>
#include <QClipboard>
#include <QCommandLineParser>
#include <QDBusConnection>
#include <QDBusConnectionInterface>
#include <QColorDialog>
#include <QInputDialog>
#include <QPainter>
#include <QPointer>
#include <QPushButton>
#include <QFontMetrics>
#include <QQmlApplicationEngine>
// With the feature qml-profile, QT_QML_DEBUG_NO_WARNING makes this turn the debug service of
// QML on, for qmlprofiler; without it, it adds nothing.
#include <QQmlDebuggingEnabler>
#ifdef QT_QML_DEBUG_NO_WARNING
#include <QSocketNotifier>
#include <csignal>
#include <sys/socket.h>
#include <unistd.h>
#endif
#include <QDBusMessage>
#include <QDBusReply>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFileDialog>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QAccessible>
#include <QIcon>
#include <QInputMethodEvent>
#include <QDir>
#include <QFile>
#include <QJsonArray>
#include <QStandardPaths>
#include <QJsonDocument>
#include <QJsonObject>
#include <QKeySequence>
#include <QMenu>
#include <QMimeData>
#include <QMimeDatabase>
#include <QPrintDialog>
#include <QPrinter>
#include <QQuickItem>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QRect>
#include <QSet>
#include <QTextDocument>
#include <QTimer>
#include <QUrl>
#include <QWindow>

#ifdef RK_TEST_HOOKS
#include <QElapsedTimer>
#include <QTest>

#include <atomic>
#endif

namespace
{
KActionCollection *s_actions = nullptr;
KHelpMenu *s_helpMenu = nullptr;
KStatusNotifierItem *s_tray = nullptr;
QMenu *s_mainMenu = nullptr;
QMenu *s_screenMenu = nullptr;
QMenu *s_widthMenu = nullptr;
QMenu *s_heightMenu = nullptr;
QMenu *s_sessionMenu = nullptr;
// The shells in it; empty until the menu opens for the first time.
QMenu *s_shellMenu = nullptr;
QObject *s_owner = nullptr;
QJsonObject s_menuState;
// The open question whether an AI agent may use Kudari.
QPointer<QDialog> s_agentQuestion;

QQuickWindow *mainWindow()
{
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow *window : windows) {
        if (auto quickWindow = qobject_cast<QQuickWindow *>(window)) {
            return quickWindow;
        }
    }
    return nullptr;
}

void report(const QString &name, bool checked)
{
    kde_action_triggered(name, checked);
}

QAction *addAction(const QString &name, const QString &text, const QString &icon, const QKeySequence &shortcut = {}, bool checkable = false)
{
    QAction *action = s_actions->addAction(name);
    action->setText(text);
    if (!icon.isEmpty()) {
        action->setIcon(QIcon::fromTheme(icon));
    }
    if (!shortcut.isEmpty()) {
        s_actions->setDefaultShortcut(action, shortcut);
    }
    action->setCheckable(checkable);
    QObject::connect(action, &QAction::triggered, s_owner, [name](bool checked) {
        report(name, checked);
    });
    return action;
}

void connectStandard(QAction *action)
{
    const QString name = action->objectName();
    QObject::connect(action, &QAction::triggered, s_owner, [name](bool checked) {
        report(name, checked);
    });
}

QAction *standard(KStandardActions::StandardAction id)
{
    return s_actions->action(KStandardActions::name(id));
}

void setupActions()
{
    s_actions = new KActionCollection(s_owner);

    auto fullScreen = new KToggleFullScreenAction(s_owner);
    s_actions->setDefaultShortcut(fullScreen, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F11));
    s_actions->addAction(QStringLiteral("view-full-screen"), fullScreen);
    connectStandard(fullScreen);

    auto *quit = KStandardAction::quit(s_owner, [] {
        report(QStringLiteral("file_quit"), false);
    }, s_actions);
    s_actions->setDefaultShortcut(quit, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Q));
    KStandardAction::aboutApp(s_owner, [] {
        rk_about(QStringLiteral("application"));
    }, s_actions);
    KStandardAction::aboutKDE(s_owner, [] {
        rk_about(QStringLiteral("kde"));
    }, s_actions);
    KStandardAction::keyBindings(s_owner, [] {
        rk_configure_keys();
    }, s_actions);
    KStandardAction::configureNotifications(s_owner, [] {
        rk_configure_notifications();
    }, s_actions);
    KStandardAction::preferences(s_owner, [] {
        report(QStringLiteral("options_configure"), false);
    }, s_actions);

    // As in other terminals, plain Ctrl+C has to stay available for the shell.
    auto *copy = KStandardAction::copy(s_owner, [] {
        report(QStringLiteral("edit_copy"), false);
    }, s_actions);
    s_actions->setDefaultShortcut(copy, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_C));
    auto *paste = KStandardAction::paste(s_owner, [] {
        report(QStringLiteral("edit_paste"), false);
    }, s_actions);
    s_actions->setDefaultShortcuts(paste, {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_V), QKeySequence(Qt::SHIFT | Qt::Key_Insert)});
    auto *selectAll = KStandardAction::selectAll(s_owner, [] {
        report(QStringLiteral("edit_select_all"), false);
    }, s_actions);
    s_actions->setDefaultShortcuts(selectAll, {});
    auto *find = KStandardAction::find(s_owner, [] {
        report(QStringLiteral("edit_find"), false);
    }, s_actions);
    s_actions->setDefaultShortcut(find, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_F));
    KStandardAction::findNext(s_owner, [] {
        report(QStringLiteral("edit_find_next"), false);
    }, s_actions);
    KStandardAction::findPrev(s_owner, [] {
        report(QStringLiteral("edit_find_prev"), false);
    }, s_actions);
    KStandardAction::saveAs(s_owner, [] {
        report(QStringLiteral("file_save_as"), false);
    }, s_actions);
    auto *print = KStandardAction::print(s_owner, [] {
        report(QStringLiteral("file_print"), false);
    }, s_actions);
    s_actions->setDefaultShortcut(print, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_P));

    QAction *toggle = addAction(QStringLiteral("toggle-window-state"), xi18nc("@action", "Show/Hide Kudari"), QStringLiteral("utilities-terminal"));
    KGlobalAccel::self()->setGlobalShortcut(toggle, QList<QKeySequence>() << QKeySequence(Qt::Key_F12));

    addAction(QStringLiteral("keep-open"), xi18nc("@action", "Keep Open When Focus Moves Elsewhere"), {}, {}, true);
    addAction(QStringLiteral("edit-profile"), xi18nc("@action", "Terminal Settings…"), QStringLiteral("document-properties"));

    addAction(QStringLiteral("increase-window-width"), xi18nc("@action", "Widen Window"), {}, QKeySequence(Qt::ALT | Qt::SHIFT | Qt::Key_Right));
    addAction(QStringLiteral("decrease-window-width"), xi18nc("@action", "Narrow Window"), {}, QKeySequence(Qt::ALT | Qt::SHIFT | Qt::Key_Left));
    addAction(QStringLiteral("increase-window-height"), xi18nc("@action", "Make Window Taller"), {}, QKeySequence(Qt::ALT | Qt::SHIFT | Qt::Key_Down));
    addAction(QStringLiteral("decrease-window-height"), xi18nc("@action", "Make Window Shorter"), {}, QKeySequence(Qt::ALT | Qt::SHIFT | Qt::Key_Up));

    addAction(QStringLiteral("new-session"), xi18nc("@action", "New Session"), QStringLiteral("tab-new"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_T));
    addAction(QStringLiteral("new-session-two-horizontal"), xi18nc("@action", "New Session, Side by Side"), QStringLiteral("tab-new"));
    addAction(QStringLiteral("new-session-two-vertical"), xi18nc("@action", "New Session, Stacked"), QStringLiteral("tab-new"));
    addAction(QStringLiteral("new-session-quad"), xi18nc("@action", "New Session, Four Terminals"), QStringLiteral("tab-new"));
    addAction(QStringLiteral("close-session"), xi18nc("@action", "Close Session"), QStringLiteral("tab-close"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_W));

    addAction(QStringLiteral("previous-session"), xi18nc("@action", "Previous Session"), QStringLiteral("go-previous"), QKeySequence(Qt::SHIFT | Qt::Key_Left));
    addAction(QStringLiteral("next-session"), xi18nc("@action", "Next Session"), QStringLiteral("go-next"), QKeySequence(Qt::SHIFT | Qt::Key_Right));
    addAction(QStringLiteral("move-session-left"), xi18nc("@action", "Move Session Left"), QStringLiteral("arrow-left"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Left));
    addAction(QStringLiteral("move-session-right"), xi18nc("@action", "Move Session Right"), QStringLiteral("arrow-right"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Right));

    addAction(QStringLiteral("grow-terminal-right"), xi18nc("@action", "Expand Terminal Right"), QStringLiteral("arrow-right"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_Right));
    addAction(QStringLiteral("grow-terminal-left"), xi18nc("@action", "Expand Terminal Left"), QStringLiteral("arrow-left"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_Left));
    addAction(QStringLiteral("grow-terminal-top"), xi18nc("@action", "Expand Terminal Up"), QStringLiteral("arrow-up"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_Up));
    addAction(QStringLiteral("grow-terminal-bottom"), xi18nc("@action", "Expand Terminal Down"), QStringLiteral("arrow-down"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_Down));

    addAction(QStringLiteral("rename-session"), xi18nc("@action", "Rename Session..."), QStringLiteral("edit-rename"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_S));
    addAction(QStringLiteral("previous-terminal"), xi18nc("@action", "Previous Terminal"), QStringLiteral("go-previous"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Tab));
    addAction(QStringLiteral("next-terminal"), xi18nc("@action", "Next Terminal"), QStringLiteral("go-next"), QKeySequence(Qt::CTRL | Qt::Key_Tab));
    addAction(QStringLiteral("close-active-terminal"), xi18nc("@action", "Close Terminal"), QStringLiteral("view-close"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_R));
    addAction(QStringLiteral("split-left-right"), xi18nc("@action", "Split into Columns"), QStringLiteral("view-split-left-right"), QKeySequence(Qt::CTRL | Qt::Key_ParenLeft));
    addAction(QStringLiteral("split-top-bottom"), xi18nc("@action", "Split into Rows"), QStringLiteral("view-split-top-bottom"), QKeySequence(Qt::CTRL | Qt::Key_ParenRight));
    addAction(QStringLiteral("split-auto"), xi18nc("@action", "Split Automatically"), QStringLiteral("view-split-auto"), QKeySequence(Qt::CTRL | Qt::Key_Asterisk));

    addAction(QStringLiteral("toggle-session-prevent-closing"), xi18nc("@action", "Protect from Closing"), {}, {}, true);
    addAction(QStringLiteral("toggle-session-keyboard-input"), xi18nc("@action", "Disable Keyboard Input"), {}, {}, true);
    addAction(QStringLiteral("toggle-session-monitor-activity"), xi18nc("@action", "Watch for Activity"), {}, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_A), true);
    addAction(QStringLiteral("toggle-session-monitor-silence"), xi18nc("@action", "Watch for Silence"), {}, QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_I), true);

    for (uint i = 1; i <= 10; ++i) {
        const QKeySequence shortcut = i < 10 ? QKeySequence(QStringLiteral("Alt+%1").arg(i)) : QKeySequence(Qt::ALT | Qt::Key_0);
        addAction(QStringLiteral("switch-to-session-%1").arg(i), xi18nc("@action", "Switch to Session %1", i), {}, shortcut);
    }

    addAction(QStringLiteral("clear-scrollback"), xi18nc("@action", "Clear Scrollback"), QStringLiteral("edit-clear-history"));

    addAction(QStringLiteral("clear-history-and-reset"), xi18nc("@action", "Clear Scrollback and Reset"), QStringLiteral("edit-clear-history"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_K));
    addAction(QStringLiteral("select-line"), xi18nc("@action", "Select Line"), QStringLiteral("edit-select"));
    addAction(QStringLiteral("select-mode"), xi18nc("@action", "Select Mode"), QStringLiteral("edit-select"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_D));
    addAction(QStringLiteral("paste-selection"), xi18nc("@action", "Paste Selection"), QStringLiteral("edit-paste"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Insert));
    addAction(QStringLiteral("open-browser"), xi18nc("@action", "Open File Manager"), QStringLiteral("system-file-manager"));
    addAction(QStringLiteral("web-search"), xi18nc("@action", "Search the Web"), QStringLiteral("preferences-web-browser-shortcuts"));
    addAction(QStringLiteral("auto-save"), xi18nc("@action", "Auto Save Output"), QStringLiteral("document-save"), {}, true);
    addAction(QStringLiteral("toggle-session-monitor-process"), xi18nc("@action", "Monitor for Process Finishing"), {}, {}, true);
    addAction(QStringLiteral("toggle-session-monitor-once"), xi18nc("@action", "One-Shot Monitors"), {}, {}, true);
    addAction(QStringLiteral("adjust-history"), xi18nc("@action", "Adjust Scrollback..."), QStringLiteral("configure"));
    addAction(QStringLiteral("allow-mouse-tracking"), xi18nc("@action", "Allow Mouse Tracking"), {}, {}, true);

    QAction *enlarge = addAction(QStringLiteral("enlarge-font"), xi18nc("@action", "Enlarge Font"), QStringLiteral("format-font-size-more"));
    s_actions->setDefaultShortcuts(enlarge, {QKeySequence(Qt::CTRL | Qt::Key_Plus), QKeySequence(Qt::CTRL | Qt::Key_Equal)});
    addAction(QStringLiteral("shrink-font"), xi18nc("@action", "Shrink Font"), QStringLiteral("format-font-size-less"), QKeySequence(Qt::CTRL | Qt::Key_Minus));
    addAction(QStringLiteral("reset-font-size"), xi18nc("@action", "Reset Font Size"), QStringLiteral("format-font-size-less"), QKeySequence(Qt::CTRL | Qt::ALT | Qt::Key_0));
    addAction(QStringLiteral("open-menu"), xi18nc("@action", "Open Menu"), QStringLiteral("application-menu"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_M));
    addAction(QStringLiteral("open-tab-menu"), xi18nc("@action", "Open Tab Menu"), QStringLiteral("tab-new"), QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_B));

    s_actions->readSettings();
}

void anchorToWindow(QMenu *menu)
{
    menu->winId();
    if (auto window = mainWindow(); window && menu->windowHandle()) {
        menu->windowHandle()->setTransientParent(window);
    }
}

void popup(QMenu *menu, int x, int y)
{
    auto window = mainWindow();
    anchorToWindow(menu);
    menu->popup(window ? window->mapToGlobal(QPoint(x, y)) : QPoint(x, y));
}

QMenu *percentMenu(const QString &title, const QString &kind)
{
    auto menu = new QMenu(title, s_mainMenu);
    for (int i = 10; i <= 100; i += 10) {
        QAction *action = menu->addAction(i18n("%1%", i));
        action->setCheckable(true);
        action->setData(i);
    }
    QObject::connect(menu, &QMenu::triggered, s_owner, [kind](QAction *action) {
        kde_menu_value(kind, action->data().toInt());
    });
    return menu;
}

void setupMainMenu()
{
    s_mainMenu = new QMenu();
    s_mainMenu->insertSection(nullptr, xi18nc("@title:menu", "Help"));
    s_mainMenu->addAction(standard(KStandardActions::AboutApp));
    s_mainMenu->addAction(standard(KStandardActions::AboutKDE));

    s_mainMenu->insertSection(nullptr, xi18nc("@title:menu", "Quick Settings"));
    s_mainMenu->addAction(s_actions->action(QStringLiteral("view-full-screen")));
    s_mainMenu->addAction(s_actions->action(QStringLiteral("keep-open")));

    s_screenMenu = new QMenu(xi18nc("@title:menu", "Screen"), s_mainMenu);
    QObject::connect(s_screenMenu, &QMenu::triggered, s_owner, [](QAction *action) {
        kde_menu_value(QStringLiteral("screen"), action->data().toInt());
    });
    s_mainMenu->addMenu(s_screenMenu);

    s_widthMenu = percentMenu(xi18nc("@title:menu", "Width"), QStringLiteral("width"));
    s_mainMenu->addMenu(s_widthMenu);
    s_heightMenu = percentMenu(xi18nc("@title:menu", "Height"), QStringLiteral("height"));
    s_mainMenu->addMenu(s_heightMenu);

    s_mainMenu->insertSection(nullptr, xi18nc("@title:menu", "Settings"));
    s_mainMenu->addAction(standard(KStandardActions::KeyBindings));
    s_mainMenu->addAction(standard(KStandardActions::ConfigureNotifications));
    s_mainMenu->addAction(standard(KStandardActions::Preferences));
    s_mainMenu->addSeparator();
    s_mainMenu->addAction(standard(KStandardActions::Quit));
}

void setupMenus()
{
    setupMainMenu();

    s_sessionMenu = new QMenu();
    s_sessionMenu->addAction(s_actions->action(QStringLiteral("new-session")));
    s_sessionMenu->addSeparator();
    s_sessionMenu->addAction(s_actions->action(QStringLiteral("new-session-two-horizontal")));
    s_sessionMenu->addAction(s_actions->action(QStringLiteral("new-session-two-vertical")));
    s_sessionMenu->addAction(s_actions->action(QStringLiteral("new-session-quad")));
}

void updateScreenMenu()
{
    s_screenMenu->clear();
    const int screen = s_menuState.value(QStringLiteral("screen")).toInt();
    const int count = s_menuState.value(QStringLiteral("screens")).toInt(1);

    QAction *action = s_screenMenu->addAction(xi18nc("@item:inmenu", "Where the mouse pointer is"));
    action->setCheckable(true);
    action->setData(0);
    action->setChecked(screen == 0);
    for (int i = 1; i <= count; ++i) {
        action = s_screenMenu->addAction(xi18nc("@item:inmenu", "Screen %1", i));
        action->setCheckable(true);
        action->setData(i);
        action->setChecked(i == screen);
    }
    s_screenMenu->menuAction()->setVisible(count > 1);
}

void updatePercentMenu(QMenu *menu, int value)
{
    const auto actions = menu->actions();
    for (QAction *action : actions) {
        action->setChecked(action->data().toInt() == value);
    }
}

void updateMenuState()
{
    updateScreenMenu();
    updatePercentMenu(s_widthMenu, s_menuState.value(QStringLiteral("width")).toInt());
    updatePercentMenu(s_heightMenu, s_menuState.value(QStringLiteral("height")).toInt());
}

/// Ports the per-terminal submenus of TabBar::updateToggle*Menu.
void addToggle(QMenu *menu, const QString &actionName, const QString &singleText, const QString &sessionText, const QString &menuTitle,
               const QString &terminalText, const QString &kind, const QJsonArray &terminals, const QString &stateKey)
{
    QAction *action = s_actions->action(actionName);
    if (terminals.size() <= 1) {
        action->setText(singleText);
        menu->addAction(action);
        return;
    }

    action->setText(sessionText);
    auto submenu = menu->addMenu(menuTitle);
    submenu->setAttribute(Qt::WA_DeleteOnClose);
    QObject::connect(submenu, &QMenu::hovered, s_owner, [](QAction *hovered) {
        kde_menu_hovered(hovered->data().isNull() ? -1 : hovered->data().toInt());
    });
    submenu->addAction(action);
    submenu->addSeparator();
    int count = 0;
    for (const auto &value : terminals) {
        const QJsonObject terminal = value.toObject();
        ++count;
        QAction *entry = submenu->addAction(terminalText.arg(count));
        entry->setCheckable(true);
        entry->setChecked(terminal.value(stateKey).toBool());
        const int id = terminal.value(QStringLiteral("id")).toInt();
        entry->setData(id);
        QObject::connect(entry, &QAction::triggered, s_owner, [kind, id](bool checked) {
            kde_terminal_toggled(kind, id, checked);
        });
    }
}
}

#ifdef QT_QML_DEBUG_NO_WARNING
namespace
{
// For qmlprofiler, in the build with the feature qml-profile: SIGTERM, which tools/bench.sh
// sends at the end of a run, quits Kudari through its event loop. qmlprofiler takes an end by
// the signal for a crash and keeps none of what it recorded.
int s_terms[2] = {-1, -1};

void onTerm(int)
{
    const char byte = 1;
    // Nothing else is safe in a signal handler; the event loop reads it.
    (void)!::write(s_terms[1], &byte, 1);
}

void quitOnTerm()
{
    if (::socketpair(AF_UNIX, SOCK_STREAM, 0, s_terms) != 0) {
        return;
    }
    auto notifier = new QSocketNotifier(qintptr(s_terms[0]), QSocketNotifier::Read, qApp);
    QObject::connect(notifier, &QSocketNotifier::activated, qApp, [] { QCoreApplication::quit(); });
    std::signal(SIGTERM, onTerm);
}
}
#endif

void rk_command_line(const QString &version)
{
    KLocalizedString::setApplicationDomain("kudari");
    QGuiApplication::setDesktopFileName(QStringLiteral("io.github.marcjose.kudari"));

    KAboutData about(QStringLiteral("kudari"),
                     QStringLiteral("Kudari"),
                     version,
                     xi18nc("@title", "A drop-down terminal for KDE Plasma on Wayland"),
                     KAboutLicense::MIT,
                     QStringLiteral("© 2026 Marc Jose"),
                     xi18nc("@info:credit", "Kudari started as a rewrite of Yakuake in Rust."),
                     QString(),
                     QString());
    about.setOrganizationDomain(QByteArray("marcjose.github.io"));
    about.setDesktopFileName(QStringLiteral("io.github.marcjose.kudari"));
    about.addAuthor(QStringLiteral("Marc Jose"));
    // Otherwise KDE sends reports to its own bug tracker.
    about.setBugAddress("https://github.com/MarcJose/kudari/issues");
    about.addCredit(i18nc("@info:credit", "Eike Hein and the Yakuake developers"),
                    xi18nc("@info:credit", "Yakuake, the drop-down terminal Kudari grew out of"),
                    QString(),
                    QStringLiteral("https://apps.kde.org/yakuake"));
    about.addCredit(i18nc("@info:credit", "The Konsole developers"),
                    xi18nc("@info:credit", "Ideas for many terminal options"),
                    QString(),
                    QStringLiteral("https://konsole.kde.org"));
    KAboutData::setApplicationData(about);

    QCommandLineParser parser;
    about.setupCommandLine(&parser);
    // main() handles it before Qt starts; it is named here for --help.
    parser.addPositionalArgument(QStringLiteral("mcp"),
                                 i18nc("@info:shell", "Serve the Model Context Protocol to an AI agent on standard input and output"),
                                 QStringLiteral("[mcp]"));
    parser.process(*qApp);
    about.processCommandLine(&parser);
#ifdef QT_QML_DEBUG_NO_WARNING
    quitOnTerm();
#endif
}

// The icon of Kudari, or that of terminals while Kudari is not installed, as in a build.
static QString appIcon(bool symbolic)
{
    const QString own = symbolic ? QStringLiteral("io.github.marcjose.kudari-symbolic") : QStringLiteral("io.github.marcjose.kudari");
    if (QIcon::hasThemeIcon(own)) {
        return own;
    }
    return symbolic ? QStringLiteral("utilities-terminal-symbolic") : QStringLiteral("utilities-terminal");
}

void rk_init()
{
    KCrash::initialize();

    QGuiApplication::setWindowIcon(QIcon::fromTheme(appIcon(false)));
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        QQuickStyle::setStyle(QStringLiteral("org.kde.desktop"));
    }

    s_owner = new QObject(qApp);
    for (const QString &file : {QStringLiteral("kdeglobals"), QStringLiteral("plasmarc")}) {
        static QList<KConfigWatcher::Ptr> watchers;
        watchers.append(KConfigWatcher::create(KSharedConfig::openConfig(file)));
        QObject::connect(watchers.last().data(), &KConfigWatcher::configChanged, s_owner, [] {
            kde_theme_changed();
        });
    }
    setupActions();
    setupMenus();
    s_helpMenu = new KHelpMenu(nullptr, KAboutData::applicationData());
}

void rk_finish_startup(bool showTray)
{
    rk_set_tray_visible(showTray);
}

QString rk_config_read(const QString &group, const QString &key, const QString &fallback)
{
    return KSharedConfig::openConfig()->group(group).readEntry(key, fallback);
}

// Settings go to the disk a moment after the last of a row of changes, as the steps of a
// slider or of a number field come, rather than with a sync of their own each.
static QTimer *s_configSync = nullptr;
static constexpr int ConfigSyncDelay = 400;

// Writes the configuration out now: KDE Frameworks 6.33 split sync() into syncNow() and
// syncLater(), and marked sync() deprecated.
static void syncConfigNow()
{
#if KCONFIG_VERSION >= QT_VERSION_CHECK(6, 33, 0)
    KSharedConfig::openConfig()->syncNow();
#else
    KSharedConfig::openConfig()->sync();
#endif
}

void rk_config_write(const QString &group, const QString &key, const QString &value)
{
    KConfigGroup configGroup = KSharedConfig::openConfig()->group(group);
    configGroup.writeEntry(key, value);
    // What guards the user, and that the first start is done, go to the disk at once.
    if (group == QLatin1String("Security") || (group == QLatin1String("Dialogs") && key == QLatin1String("FirstRun"))) {
        rk_config_flush();
        return;
    }
    if (!s_configSync) {
        s_configSync = new QTimer;
        s_configSync->setSingleShot(true);
        s_configSync->setInterval(ConfigSyncDelay);
        QObject::connect(s_configSync, &QTimer::timeout, [] {
            syncConfigNow();
        });
    }
    s_configSync->start();
}

void rk_config_flush()
{
    if (s_configSync) {
        s_configSync->stop();
    }
    syncConfigNow();
}

QString rk_shortcuts_json()
{
    QJsonArray result;
    const auto actions = s_actions->actions();
    for (QAction *action : actions) {
        const auto shortcuts = action->shortcuts();
        if (shortcuts.isEmpty() || action->objectName() == QLatin1String("toggle-window-state")) {
            continue;
        }
        QJsonArray sequences;
        for (const QKeySequence &sequence : shortcuts) {
            sequences.append(sequence.toString(QKeySequence::PortableText));
        }
        result.append(QJsonObject{{QStringLiteral("name"), action->objectName()}, {QStringLiteral("sequences"), sequences}});
    }
    return QString::fromUtf8(QJsonDocument(result).toJson(QJsonDocument::Compact));
}

QString rk_highlight_color()
{
    return KColorScheme(QPalette::Active, KColorScheme::View).decoration(KColorScheme::HoverColor).color().name();
}

QString rk_available_screen_rect(const QString &output)
{
    auto message = QDBusMessage::createMethodCall(QStringLiteral("org.kde.plasmashell"),
                                                  QStringLiteral("/StrutManager"),
                                                  QStringLiteral("org.kde.PlasmaShell.StrutManager"),
                                                  QStringLiteral("availableScreenRect"));
    message.setArguments({output});
    QDBusReply<QRect> reply = QDBusConnection::sessionBus().call(message, QDBus::Block, 500);
    if (!reply.isValid()) {
        return {};
    }
    const QRect rect = reply.value();
    return QStringLiteral("%1,%2,%3,%4").arg(rect.x()).arg(rect.y()).arg(rect.width()).arg(rect.height());
}

QString rk_active_output_name()
{
    auto message = QDBusMessage::createMethodCall(QStringLiteral("org.kde.KWin"), QStringLiteral("/KWin"), QStringLiteral("org.kde.KWin"), QStringLiteral("activeOutputName"));
    QDBusReply<QString> reply = QDBusConnection::sessionBus().call(message, QDBus::Block, 500);
    return reply.isValid() ? reply.value() : QString();
}

QString rk_output_names()
{
    QStringList names;
    const auto screens = QGuiApplication::screens();
    for (QScreen *screen : screens) {
        names << screen->name();
    }
    return names.join(QLatin1Char(','));
}

void rk_set_action_state(const QString &name, bool checked, bool enabled)
{
    if (QAction *action = s_actions->action(name)) {
        const bool blocked = action->blockSignals(true);
        if (action->isCheckable()) {
            action->setChecked(checked);
        }
        action->setEnabled(enabled);
        action->blockSignals(blocked);
    }
}

void rk_set_action_text(const QString &name, const QString &text)
{
    if (QAction *action = s_actions->action(name)) {
        action->setText(text);
    }
}

// The tooltip of the tray icon names the shortcut that shows the window.
static void updateTrayToolTip()
{
    if (!s_tray) {
        return;
    }
    const auto shortcuts = KGlobalAccel::self()->shortcut(s_actions->action(QStringLiteral("toggle-window-state")));
    if (!shortcuts.isEmpty()) {
        s_tray->setToolTip(appIcon(true),
                           QStringLiteral("Kudari"),
                           xi18nc("@info", "<shortcut>%1</shortcut> shows the window", shortcuts.first().toString(QKeySequence::NativeText)));
    }
}

void rk_set_menu_state(const QString &json)
{
    s_menuState = QJsonDocument::fromJson(json.toUtf8()).object();
    updateMenuState();
    updateTrayToolTip();
}

void rk_set_tray_visible(bool visible)
{
    if (!visible) {
        if (s_tray) {
            // The tray item owns its context menu and deletes it with itself.
            delete s_tray;
            s_tray = nullptr;
            setupMainMenu();
            updateMenuState();
        }
        return;
    }
    if (s_tray) {
        return;
    }
    s_tray = new KStatusNotifierItem(s_owner);
    s_tray->setStandardActionsEnabled(false);
    s_tray->setIconByName(appIcon(true));
    s_tray->setStatus(KStatusNotifierItem::Active);
    s_tray->setContextMenu(s_mainMenu);
    s_tray->setAssociatedWindow(nullptr);
    // A click on the icon in a panel can take the focus from the window before it comes.
    QObject::connect(s_tray, &KStatusNotifierItem::activateRequested, s_owner, [] {
        report(QStringLiteral("tray-activated"), false);
    });
    // The state of the menu came before the icon at the start, and when the icon was off.
    updateTrayToolTip();
}

void rk_reload_shortcuts()
{
    s_actions->readSettings();
}

QString rk_toggle_shortcut()
{
    const auto shortcuts = KGlobalAccel::self()->shortcut(s_actions->action(QStringLiteral("toggle-window-state")));
    return shortcuts.isEmpty() ? QString() : shortcuts.first().toString(QKeySequence::PortableText);
}

QString rk_foreign_toggle_shortcut()
{
    const auto shortcuts = KGlobalAccel::self()->globalShortcut(QStringLiteral("yakuake"), QStringLiteral("toggle-window-state"));
    return shortcuts.isEmpty() ? QString() : shortcuts.first().toString(QKeySequence::NativeText);
}

void rk_set_toggle_shortcut(const QString &sequence)
{
    const QKeySequence key(sequence);
    // The question about a key that another program has waits in an event loop of its own,
    // which must not run within the method of the controller that calls this: it runs from
    // the event loop of Qt instead.
    QTimer::singleShot(0, qApp, [key] {
        // The daemon counts the key of Kudari's own action as taken as well, so only other owners are asked about.
        QList<KGlobalShortcutInfo> others = KGlobalAccel::globalShortcutsByKey(key);
        others.removeIf([](const KGlobalShortcutInfo &info) {
            return info.componentUniqueName() == QCoreApplication::applicationName();
        });
        if (!others.isEmpty()) {
            kde_dialog_active(true);
            const bool steal = KGlobalAccel::promptStealShortcutSystemwide(nullptr, others, key);
            kde_dialog_active(false);
            if (!steal) {
                return;
            }
            KGlobalAccel::stealShortcutSystemwide(key);
        }
        QAction *action = s_actions->action(QStringLiteral("toggle-window-state"));
        KGlobalAccel::self()->setShortcut(action, QList<QKeySequence>() << key, KGlobalAccel::NoAutoloading);
    });
}

void rk_popup_main_menu(int x, int y)
{
    popup(s_mainMenu, x, y);
}

void rk_popup_session_menu(int x, int y, const QString &shells)
{
    const QJsonArray found = QJsonDocument::fromJson(shells.toUtf8()).array();
    // They are looked for once, so the menu stays as it is.
    if (!s_shellMenu && !found.isEmpty()) {
        s_sessionMenu->addSeparator();
        s_shellMenu = s_sessionMenu->addMenu(QIcon::fromTheme(QStringLiteral("utilities-terminal")), xi18nc("@title:menu", "New Session With"));
        for (const QJsonValue &shell : found) {
            const QString id = shell.toArray().at(0).toString();
            QAction *action = s_shellMenu->addAction(shell.toArray().at(1).toString());
            QObject::connect(action, &QAction::triggered, s_owner, [id] {
                kde_session_with(id);
            });
        }
    }
    popup(s_sessionMenu, x, y);
}

void rk_popup_tab_menu(int x, int y, const QString &json)
{
    const QJsonObject state = QJsonDocument::fromJson(json.toUtf8()).object();
    const QJsonArray terminals = state.value(QStringLiteral("terminals")).toArray();

    auto menu = new QMenu();
    menu->setAttribute(Qt::WA_DeleteOnClose);
    QObject::connect(menu, &QMenu::hovered, s_owner, [](QAction *action) {
        kde_menu_hovered(action->data().isNull() ? -1 : action->data().toInt());
    });
    QObject::connect(menu, &QMenu::aboutToHide, s_owner, [] {
        QTimer::singleShot(0, qApp, [] {
            kde_menu_closed();
        });
    });

    menu->addAction(s_actions->action(QStringLiteral("split-left-right")));
    menu->addAction(s_actions->action(QStringLiteral("split-top-bottom")));
    menu->addSeparator();
    menu->addAction(s_actions->action(QStringLiteral("edit-profile")));
    menu->addAction(s_actions->action(QStringLiteral("rename-session")));
    const int session = state.value(QStringLiteral("session")).toInt();
    const QColor tabColor(state.value(QStringLiteral("color")).toString());
    QAction *chooseColor = menu->addAction(QIcon::fromTheme(QStringLiteral("color-management")), xi18nc("@action", "Tab Color..."));
    QObject::connect(chooseColor, &QAction::triggered, s_owner, [session, tabColor] {
        // The menu is closing; the dialog must not run inside its signal.
        QTimer::singleShot(0, qApp, [session, tabColor] {
            kde_dialog_active(true);
            const QColor color = QColorDialog::getColor(tabColor);
            kde_dialog_active(false);
            if (color.isValid()) {
                kde_tab_color(session, int(color.rgb() & 0xffffff));
            }
        });
    });
    if (tabColor.isValid()) {
        QAction *resetColor = menu->addAction(xi18nc("@action", "Reset Tab Color"));
        QObject::connect(resetColor, &QAction::triggered, s_owner, [session] {
            kde_tab_color(session, -1);
        });
    }
    menu->addAction(s_actions->action(QStringLiteral("toggle-session-prevent-closing")));
    addToggle(menu,
              QStringLiteral("toggle-session-keyboard-input"),
              xi18nc("@action", "Disable Keyboard Input"),
              xi18nc("@action", "Whole Session"),
              xi18nc("@title:menu", "Disable Keyboard Input"),
              xi18nc("@action", "Terminal %1", QStringLiteral("%1")),
              QStringLiteral("keyboard"),
              terminals,
              QStringLiteral("keyboardDisabled"));
    addToggle(menu,
              QStringLiteral("toggle-session-monitor-activity"),
              xi18nc("@action", "Watch for Activity"),
              xi18nc("@action", "Whole Session"),
              xi18nc("@title:menu", "Watch for Activity"),
              xi18nc("@action", "Terminal %1", QStringLiteral("%1")),
              QStringLiteral("activity"),
              terminals,
              QStringLiteral("activity"));
    addToggle(menu,
              QStringLiteral("toggle-session-monitor-silence"),
              xi18nc("@action", "Watch for Silence"),
              xi18nc("@action", "Whole Session"),
              xi18nc("@title:menu", "Watch for Silence"),
              xi18nc("@action", "Terminal %1", QStringLiteral("%1")),
              QStringLiteral("silence"),
              terminals,
              QStringLiteral("silence"));
    menu->addAction(s_actions->action(QStringLiteral("toggle-session-monitor-process")));
    menu->addAction(s_actions->action(QStringLiteral("toggle-session-monitor-once")));
    menu->addSeparator();
    menu->addAction(s_actions->action(QStringLiteral("move-session-left")));
    menu->addAction(s_actions->action(QStringLiteral("move-session-right")));
    menu->addSeparator();
    menu->addAction(s_actions->action(QStringLiteral("close-active-terminal")));
    menu->addAction(s_actions->action(QStringLiteral("close-session")));

    popup(menu, x, y);
}

void rk_popup_terminal_menu(int x, int y, bool canCopy, const QString &hint, const QString &link, const QString &shown, bool autoSaving)
{
    auto menu = new QMenu();
    menu->setAttribute(Qt::WA_DeleteOnClose);
    if (!link.isEmpty()) {
        // Where the link leads, which its text need not say; a mark of a shortcut in it stays
        // text.
        QAction *address = menu->addAction(QString(shown).replace(QLatin1Char('&'), QStringLiteral("&&")));
        address->setObjectName(QStringLiteral("linkAddress"));
        address->setEnabled(false);
        QAction *open = menu->addAction(QIcon::fromTheme(QStringLiteral("internet-services")), xi18nc("@action:inmenu", "Open Link"));
        QObject::connect(open, &QAction::triggered, s_owner, [link] {
            kde_open_link(link);
        });
        QAction *copyLink = menu->addAction(QIcon::fromTheme(QStringLiteral("edit-copy-path")), xi18nc("@action:inmenu", "Copy Link Address"));
        QObject::connect(copyLink, &QAction::triggered, s_owner, [link] {
            QGuiApplication::clipboard()->setText(link);
        });
        menu->addSeparator();
    }
    const auto add = [menu](const char *name) {
        menu->addAction(s_actions->action(QString::fromLatin1(name)));
    };
    add("split-left-right");
    add("split-top-bottom");
    menu->addSeparator();
    QAction *copy = standard(KStandardActions::Copy);
    copy->setEnabled(canCopy);
    menu->addAction(copy);
    if (!hint.isEmpty()) {
        QAction *tells = menu->addAction(hint);
        tells->setObjectName(QStringLiteral("selectHint"));
        tells->setEnabled(false);
    }
    menu->addAction(standard(KStandardActions::Paste));
    add("paste-selection");
    menu->addAction(standard(KStandardActions::SelectAll));
    add("select-line");
    add("select-mode");
    menu->addSeparator();
    menu->addAction(standard(KStandardActions::Find));
    QAction *webSearch = s_actions->action(QStringLiteral("web-search"));
    webSearch->setEnabled(canCopy);
    menu->addAction(webSearch);
    add("open-browser");
    menu->addSeparator();
    add("adjust-history");
    add("clear-scrollback");
    add("clear-history-and-reset");
    menu->addAction(standard(KStandardActions::SaveAs));
    menu->addAction(standard(KStandardActions::Print));
    rk_set_action_state(QStringLiteral("auto-save"), autoSaving, true);
    add("auto-save");
    add("allow-mouse-tracking");
    menu->addSeparator();

    auto signals_ = menu->addMenu(xi18nc("@title:menu", "Send Signal"));
    const struct {
        QString text;
        int number;
    } entries[] = {
        {i18nc("@item:inmenu", "Suspend Task (STOP)"), 19},
        {i18nc("@item:inmenu", "Continue Task (CONT)"), 18},
        {i18nc("@item:inmenu", "Hangup (HUP)"), 1},
        {i18nc("@item:inmenu", "Interrupt Task (INT)"), 2},
        {i18nc("@item:inmenu", "Terminate Task (TERM)"), 15},
        {i18nc("@item:inmenu", "Kill Task (KILL)"), 9},
        {i18nc("@item:inmenu", "User Signal 1 (USR1)"), 10},
        {i18nc("@item:inmenu", "User Signal 2 (USR2)"), 12},
    };
    for (const auto &entry : entries) {
        const int number = entry.number;
        QAction *action = signals_->addAction(entry.text);
        QObject::connect(action, &QAction::triggered, s_owner, [number] {
            kde_menu_value(QStringLiteral("signal"), number);
        });
    }
    popup(menu, x, y);
}

void rk_web_search(const QString &text)
{
    KUriFilterData data(text);
    data.setCheckForExecutables(false);
    if (KUriFilter::self()->filterSearchUri(data, KUriFilter::NormalTextFilter)) {
        rk_open_url(data.uri().toString());
    }
}

// Runs `open`, which shows a dialog without waiting for it, and counts each dialog that it
// showed as open until it finishes: the window stays below it meanwhile. A dialog that was
// open already, which KHelpMenu raises again, still counts from before.
template<typename Open>
static void countShownDialogs(Open open)
{
    QList<QWidget *> shown;
    for (QWidget *widget : QApplication::topLevelWidgets()) {
        if (widget->isVisible()) {
            shown.append(widget);
        }
    }
    open();
    for (QWidget *widget : QApplication::topLevelWidgets()) {
        auto *dialog = qobject_cast<QDialog *>(widget);
        if (dialog && dialog->isVisible() && !shown.contains(widget)) {
            kde_dialog_active(true);
            QObject::connect(dialog, &QDialog::finished, [] {
                kde_dialog_active(false);
            });
        }
    }
}

void rk_about(const QString &what)
{
    countShownDialogs([&what] {
        if (what == QLatin1String("application")) {
            s_helpMenu->aboutApplication();
        } else {
            s_helpMenu->aboutKDE();
        }
    });
}

void rk_configure_keys()
{
    auto *dialog = new KShortcutsDialog(KShortcutsEditor::AllActions, KShortcutsEditor::LetterShortcutsAllowed);
    dialog->setAttribute(Qt::WA_DeleteOnClose);
    // A modal dialog would run its own event loop in configure().
    dialog->setModal(false);
    dialog->addCollection(s_actions);
    QObject::connect(dialog, &KShortcutsDialog::saved, [] {
        kde_shortcuts_changed();
    });
    QObject::connect(dialog, &QDialog::finished, [] {
        kde_dialog_active(false);
    });
    kde_dialog_active(true);
    dialog->configure();
}

void rk_configure_notifications()
{
    countShownDialogs([] {
        KNotifyConfigWidget::configure(nullptr);
    });
}

void rk_notify(const QString &event, const QString &text)
{
    auto notification = new KNotification(event, KNotification::CloseWhenWindowActivated);
    notification->setWindow(mainWindow());
    notification->setText(text);
    notification->sendEvent();
}

void rk_ask_agent(const QString &agent, const QString &title, const QString &text, const QString &allow, const QString &deny)
{
    if (s_agentQuestion) {
        return;
    }
    auto *dialog = new QDialog;
    dialog->setAttribute(Qt::WA_DeleteOnClose);
    dialog->setWindowTitle(title);
    dialog->setProperty("question", text);
    auto *buttons = new QDialogButtonBox(dialog);
    buttons->setStandardButtons(QDialogButtonBox::Yes | QDialogButtonBox::No);
    KGuiItem::assign(buttons->button(QDialogButtonBox::Yes), KGuiItem(allow, QStringLiteral("dialog-ok")));
    KGuiItem::assign(buttons->button(QDialogButtonBox::No), KGuiItem(deny, QStringLiteral("dialog-cancel")));
    KMessageBox::createKMessageBox(dialog, buttons, QMessageBox::Warning, text, {}, QString(), nullptr, KMessageBox::Options(KMessageBox::Notify | KMessageBox::Dangerous | KMessageBox::NoExec));
    // Return, Escape and closing the window all deny: only a deliberate click allows.
    buttons->button(QDialogButtonBox::No)->setDefault(true);
    buttons->button(QDialogButtonBox::No)->setFocus();
    s_agentQuestion = dialog;
    QObject::connect(dialog, &QDialog::finished, [agent](int result) {
        s_agentQuestion = nullptr;
        kde_dialog_active(false);
        kde_agent_answered(agent, result == QDialogButtonBox::Yes);
    });
    kde_dialog_active(true);
    dialog->show();
}

void rk_ask_question(int id, const QString &text, const QString &title, int continueKind)
{
    auto *dialog = new QDialog;
    dialog->setAttribute(Qt::WA_DeleteOnClose);
    dialog->setWindowTitle(title);
    auto *buttons = new QDialogButtonBox(dialog);
    buttons->setStandardButtons(QDialogButtonBox::Yes | QDialogButtonBox::No);
    const KGuiItem continueItem = continueKind == 0 ? KStandardGuiItem::quit() : continueKind == 1 ? KStandardGuiItem::close() : KStandardGuiItem::cont();
    KGuiItem::assign(buttons->button(QDialogButtonBox::Yes), continueItem);
    KGuiItem::assign(buttons->button(QDialogButtonBox::No), KStandardGuiItem::cancel());
    KMessageBox::createKMessageBox(dialog, buttons, QMessageBox::Warning, text, {}, QString(), nullptr, KMessageBox::Options(KMessageBox::Notify | KMessageBox::NoExec));
    buttons->button(QDialogButtonBox::Yes)->setDefault(true);
    QObject::connect(dialog, &QDialog::finished, [id](int result) {
        kde_dialog_active(false);
        kde_question_answered(id, result == QDialogButtonBox::Yes);
    });
    kde_dialog_active(true);
    dialog->show();
}

void rk_close_agent_question()
{
    if (s_agentQuestion) {
        s_agentQuestion->reject();
    }
}

namespace
{
// Where the window goes. Kept above all others it is a layer-shell surface; else it is a
// normal window, which other windows can cover, and which KWin places through the plasma
// shell, as for Yakuake. The kind of surface is set before the window shows.
struct Placement {
    bool known = false;
    bool keepAbove = true;
    int left = 0;
    bool below = false;
    bool activeScreen = false;
};
Placement s_placement;
QPointer<LayerShellQt::Window> s_layer;
QPointer<KWayland::Client::PlasmaShellSurface> s_plasmaSurface;
KWayland::Client::Surface *s_plasmaSurfaceOf = nullptr;

// What the compositor offers for placing windows. Only KWin has the plasma shell; the layer
// shell exists elsewhere as well, as in COSMIC or Sway, but not in GNOME.
struct Compositor {
    KWayland::Client::PlasmaShell *plasmaShell = nullptr;
    bool layerShell = false;
};

// Asks the compositor once, the first time that somebody wants to know.
const Compositor &compositor()
{
    static const Compositor found = [] {
        Compositor result;
        auto connection = KWayland::Client::ConnectionThread::fromApplication(qApp);
        if (!connection) {
            return result;
        }
        auto registry = new KWayland::Client::Registry(qApp);
        QObject::connect(registry, &KWayland::Client::Registry::interfaceAnnounced, registry, [&result](const QByteArray &interface) {
            result.layerShell = result.layerShell || interface == "zwlr_layer_shell_v1";
        });
        registry->create(connection);
        registry->setup();
        connection->roundtrip();
        // The result moves out of here, and what comes later would write to where it was.
        QObject::disconnect(registry, &KWayland::Client::Registry::interfaceAnnounced, registry, nullptr);
        const auto shell = registry->interface(KWayland::Client::Registry::Interface::PlasmaShell);
        if (shell.name != 0) {
            result.plasmaShell = registry->createPlasmaShell(shell.name, shell.version, qApp);
        }
        return result;
    }();
    return found;
}

// The normal window at the top of the work area of its screen, out of the task bar and the
// switcher of windows.
void placeNormalWindow(QWindow *window)
{
    auto shell = compositor().plasmaShell;
    auto surface = shell ? KWayland::Client::Surface::fromWindow(window) : nullptr;
    if (!surface) {
        return;
    }
    if (!s_plasmaSurface || s_plasmaSurfaceOf != surface) {
        delete s_plasmaSurface;
        s_plasmaSurface = shell->createSurface(surface, window);
        s_plasmaSurfaceOf = surface;
        s_plasmaSurface->setSkipTaskbar(true);
        s_plasmaSurface->setSkipSwitcher(true);
    }
    QScreen *screen = window->screen();
    if (!screen) {
        return;
    }
    QPoint origin = screen->geometry().topLeft();
    const QStringList area = rk_available_screen_rect(screen->name()).split(QLatin1Char(','));
    if (area.size() == 4) {
        origin = QPoint(area[0].toInt(), area[1].toInt());
    }
    s_plasmaSurface->setPosition(origin + QPoint(s_placement.left, 0));
}

// The id of the main window where the desktop places it by that, as src/compositor/sway.rs has
// it do. Qt takes the id of the program as a window gets its surface, so the main window borrows
// it then.
QString s_windowId;
void nameAfterProgram()
{
    QGuiApplication::setDesktopFileName(QStringLiteral("io.github.marcjose.kudari"));
}

// Gives the id back as another window shows: the welcome does so along with the main window, and
// would go to its place.
class OtherWindowsFilter : public QObject
{
public:
    using QObject::QObject;
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() == QEvent::Show && watched->isWindowType() && watched != parent()) {
            nameAfterProgram();
        }
        return false;
    }
};

void nameSurface(QWindow *window)
{
    if (s_windowId.isEmpty()) {
        return;
    }
    QGuiApplication::setDesktopFileName(s_windowId);
    auto others = new OtherWindowsFilter(window);
    qApp->installEventFilter(others);
    QMetaObject::invokeMethod(
        others,
        [others] {
            nameAfterProgram();
            others->deleteLater();
        },
        Qt::QueuedConnection);
}

// Where the desktop chooses the screen, Qt learns it only once the window is there, and the
// window takes its size from it then. Opened with the size for a larger screen, it would reach
// into the next one, and Qt could take that for its screen. So it starts with the smallest.
void startOnSmallestScreen(QWindow *window)
{
    const auto screens = QGuiApplication::screens();
    const auto smallest = std::min_element(screens.begin(), screens.end(), [](QScreen *one, QScreen *other) { return one->size().width() < other->size().width(); });
    if (smallest != screens.end()) {
        window->setScreen(*smallest);
    }
}

// The window gets a new surface the next time it shows.
void dropSurface(QWindow *window)
{
    if (window->handle()) {
        // A window that never showed forgets the size it got since it has a surface, and the
        // desktop ends a program whose layer has no width.
        const QSize size = window->size();
        window->destroy();
        window->resize(size);
    }
}

// The compositor takes over what a window asks for, such as a layer or the blur, with its next
// frame. The window draws one even if nothing in it changed.
void drawFrame(QWindow *window)
{
    if (auto quick = qobject_cast<QQuickWindow *>(window)) {
        quick->update();
    }
}

// Below other windows while a dialog of Kudari is open, which is one of them.
void setLayer(QWindow *window)
{
    s_layer->setLayer(s_placement.below ? LayerShellQt::Window::LayerBottom : LayerShellQt::Window::LayerTop);
    drawFrame(window);
}

// Hyprland passes over a layer that a window asks for before its first frame, as with the
// welcome, which opens along with the window: it asks again once that frame is there.
void setLayerAgainOnceShown(QWindow *window)
{
    auto quick = qobject_cast<QQuickWindow *>(window);
    if (!quick) {
        return;
    }
    const auto again = [window] {
        if (s_layer && s_placement.below) {
            s_layer->setLayer(LayerShellQt::Window::LayerTop);
            setLayer(window);
        }
    };
    QObject::connect(quick, &QQuickWindow::frameSwapped, window, again, Qt::ConnectionType(Qt::QueuedConnection | Qt::SingleShotConnection));
}

// Places a normal window again each time it shows, before it is on the screen.
class PlacementFilter : public QObject
{
public:
    using QObject::QObject;
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() == QEvent::Show && s_placement.activeScreen) {
            startOnSmallestScreen(static_cast<QWindow *>(watched));
        }
        if (event->type() == QEvent::Hide && s_placement.activeScreen) {
            // The desktop tells on which screen a surface is only when that changes. One that
            // shows again where it was would keep the size for the smallest screen.
            auto window = static_cast<QWindow *>(watched);
            QMetaObject::invokeMethod(
                window,
                [window] {
                    if (!window->isVisible()) {
                        dropSurface(window);
                    }
                },
                Qt::QueuedConnection);
        }
        if (event->type() == QEvent::Show && s_placement.keepAbove) {
            setLayerAgainOnceShown(static_cast<QWindow *>(watched));
        }
        if (event->type() == QEvent::Show && s_placement.known && !s_placement.keepAbove) {
            auto window = static_cast<QWindow *>(watched);
            placeNormalWindow(window);
            nameSurface(window);
            m_opening = true;
        } else if (event->type() == QEvent::Expose && m_opening) {
            // The desktop knows the window once it has its first frame. No event tells that: the
            // focus does not change if the window had it last.
            m_opening = false;
            QTimer::singleShot(100, watched, [] { kde_window_opened(); });
        }
        return false;
    }

private:
    bool m_opening = false;
};
}

void rk_set_window_id(const QString &id)
{
    s_windowId = id;
}

bool rk_has_layer_shell()
{
    return compositor().layerShell;
}

bool rk_is_kwin()
{
    return compositor().plasmaShell != nullptr;
}

bool rk_follows_look()
{
    // These bring no colors of their own to Kudari.
    static const QByteArrayList plain = {"", "generic", "gnome", "gtk3", "xdgdesktopportal"};
    return !rk_is_kwin() && plain.contains(qgetenv("QT_QPA_PLATFORMTHEME"));
}

bool rk_has_color_scheme()
{
    return KSharedConfig::openConfig(QStringLiteral("kdeglobals"))->hasGroup(QStringLiteral("Colors:Window"));
}

// Where the KDE Frameworks look for a color scheme that a program chose.
static constexpr auto SchemeProperty = "KDE_COLOR_SCHEME_PATH";

void rk_set_color_scheme(const QString &file)
{
    if (qApp->property(SchemeProperty).toString() == file) {
        return;
    }
    // Before the palette, as its change makes the controls read their colors again.
    qApp->setProperty(SchemeProperty, file);
    qApp->setPalette(file.isEmpty() ? QPalette() : KColorScheme::createApplicationPalette(KSharedConfig::openConfig(file)));
}

bool rk_has_tray()
{
    const auto bus = QDBusConnection::sessionBus().interface();
    return bus && bus->isServiceRegistered(QStringLiteral("org.kde.StatusNotifierWatcher"));
}

void rk_place_window(bool keepAbove, bool activeScreen, int left, bool below)
{
    QWindow *window = mainWindow();
    if (!window) {
        return;
    }
    const bool changes = !s_placement.known || s_placement.keepAbove != keepAbove;
    if (!s_placement.known) {
        window->installEventFilter(new PlacementFilter(window));
    }
    s_placement = {true, keepAbove, left, below, activeScreen};
    if (changes) {
        // A surface keeps its kind while it lives: the window shows again with a new one.
        const bool shown = window->isVisible();
        if (shown) {
            window->hide();
        }
        dropSurface(window);
        delete s_plasmaSurface;
        s_plasmaSurfaceOf = nullptr;
        if (keepAbove) {
            s_layer = LayerShellQt::Window::get(window);
            s_layer->setScope(QStringLiteral("kudari"));
            s_layer->setAnchors(LayerShellQt::Window::Anchors(LayerShellQt::Window::AnchorTop | LayerShellQt::Window::AnchorLeft));
            s_layer->setExclusiveZone(0);
            s_layer->setKeyboardInteractivity(LayerShellQt::Window::KeyboardInteractivityOnDemand);
        } else {
            delete s_layer;
        }
        if (shown) {
            window->show();
        }
    }
    if (keepAbove) {
        setLayer(window);
        s_layer->setMargins(QMargins(left, 0, 0, 0));
        // Where nothing tells the screen in use, the desktop puts the window there.
        s_layer->setWantsToBeOnActiveScreen(activeScreen);
    } else {
        placeNormalWindow(window);
    }
}

void rk_slide_window()
{
    if (auto window = mainWindow(); window && KWindowEffects::isEffectAvailable(KWindowEffects::Slide)) {
        KWindowEffects::slideWindow(window, KWindowEffects::TopEdge);
    }
}

#ifdef RK_TEST_HOOKS
void rk_test_key(const QString &sequence)
{
    const QKeyCombination combination = QKeySequence(sequence)[0];
    QTest::keyClick(mainWindow(), combination.key(), combination.keyboardModifiers());
}

void rk_test_input_method(const QString &preedit, const QString &commit)
{
    QInputMethodEvent event(preedit, {});
    if (!commit.isEmpty()) {
        event.setCommitString(commit);
    }
    QCoreApplication::sendEvent(QGuiApplication::focusObject(), &event);
}

QString rk_test_agent_question()
{
    return s_agentQuestion ? s_agentQuestion->property("question").toString() : QString();
}

void rk_test_answer_agent(bool allow)
{
    if (s_agentQuestion) {
        s_agentQuestion->findChild<QDialogButtonBox *>()->button(allow ? QDialogButtonBox::Yes : QDialogButtonBox::No)->click();
    }
}

// Every visible window of Qt Quick, the settings as well, named by where it is on the screen.
void rk_test_grab(const QString &path)
{
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow *window : windows) {
        auto quick = qobject_cast<QQuickWindow *>(window);
        if (quick && quick->isVisible()) {
            const QPoint at = quick->position();
            quick->grabWindow().save(QStringLiteral("%1-%2-%3.png").arg(path).arg(at.x()).arg(at.y()));
        }
    }
}

// The milliseconds since a window of Qt Quick last showed a new frame: the window of the
// terminals, the settings, or a dialog. A window seen for the first time counts as just now,
// as its frames before were not counted.
std::int64_t rk_test_quiet_ms()
{
    static QElapsedTimer clock;
    static std::atomic<qint64> lastFrame{0};
    static QSet<QQuickWindow *> counted;
    if (!clock.isValid()) {
        clock.start();
    }
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        auto quick = qobject_cast<QQuickWindow *>(window);
        if (quick && !counted.contains(quick)) {
            counted.insert(quick);
            // The render loop can swap on a thread of its own.
            QObject::connect(quick, &QQuickWindow::frameSwapped, quick, [] { lastFrame = clock.elapsed(); }, Qt::DirectConnection);
            QObject::connect(quick, &QObject::destroyed, [quick] { counted.remove(quick); });
            lastFrame = clock.elapsed();
        }
    }
    return clock.elapsed() - lastFrame;
}

QString rk_test_tray_tooltip()
{
    return s_tray ? s_tray->toolTipSubTitle() : QStringLiteral("no tray");
}

QString rk_test_window_state()
{
    auto window = mainWindow();
    return QStringLiteral("visible=%1 active=%2 height=%3").arg(window->isVisible()).arg(window->isActive()).arg(window->height());
}

// The objects named `name` under `object`, as children of objects and of items: what a
// Repeater or Loader makes is an item of its parent, not always an object of it.
static void namedObjects(QObject *object, const QString &name, QSet<QObject *> &seen, QList<QObject *> &found)
{
    if (!object || seen.contains(object)) {
        return;
    }
    seen.insert(object);
    if (object->objectName() == name) {
        found.append(object);
    }
    for (QObject *child : object->children()) {
        namedObjects(child, name, seen, found);
    }
    if (auto item = qobject_cast<QQuickItem *>(object)) {
        for (QQuickItem *child : item->childItems()) {
            namedObjects(child, name, seen, found);
        }
    }
}

// `property` of every object of QML in the windows of Kudari whose `objectName` is `name`,
// with commas between them.
QString rk_test_property(const QString &name, const QString &property)
{
    QSet<QObject *> seen;
    QList<QObject *> found;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        namedObjects(window, name, seen, found);
        if (auto quickWindow = qobject_cast<QQuickWindow *>(window)) {
            namedObjects(quickWindow->contentItem(), name, seen, found);
        }
    }
    // The dialogs of widgets, as the one for the lines of a terminal.
    for (QWidget *widget : QApplication::topLevelWidgets()) {
        namedObjects(widget, name, seen, found);
    }
    QStringList values;
    for (QObject *object : found) {
        values.append(object->property(property.toUtf8().constData()).toString());
    }
    return values.join(QLatin1Char(','));
}

// Clicks every visible button of QML whose `objectName` is `name`, as the user would, and
// tells how many there were.
int rk_test_click(const QString &name)
{
    QSet<QObject *> seen;
    QList<QObject *> found;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        if (auto quickWindow = qobject_cast<QQuickWindow *>(window)) {
            namedObjects(quickWindow->contentItem(), name, seen, found);
        }
    }
    int clicked = 0;
    for (QObject *object : found) {
        auto item = qobject_cast<QQuickItem *>(object);
        if (item && item->isVisible() && QMetaObject::invokeMethod(object, "click")) {
            ++clicked;
        }
    }
    return clicked;
}

// The visible items named `name` under `item`: by their `objectName`, or a button by its text,
// as the parts of Kirigami Addons have no name.
static void placedItems(QQuickItem *item, const QString &name, QList<QQuickItem *> &found)
{
    if (!item->isVisible()) {
        return;
    }
    if (item->objectName() == name
        || (item->inherits("QQuickAbstractButton") && item->property("text").toString() == name)) {
        found.append(item);
    }
    for (QQuickItem *child : item->childItems()) {
        placedItems(child, name, found);
    }
}

// Where the visible items named `name` are, a line for each: left, top, width and height in
// their window, and its title.
QString rk_test_place(const QString &name)
{
    QStringList places;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        auto quickWindow = qobject_cast<QQuickWindow *>(window);
        if (!quickWindow || !quickWindow->isVisible()) {
            continue;
        }
        QList<QQuickItem *> found;
        placedItems(quickWindow->contentItem(), name, found);
        for (QQuickItem *item : found) {
            const QRectF place = item->mapRectToScene(QRectF(0, 0, item->width(), item->height()));
            places.append(QStringLiteral("%1 %2 %3 %4 %5")
                              .arg(place.x())
                              .arg(place.y())
                              .arg(place.width())
                              .arg(place.height())
                              .arg(quickWindow->title()));
        }
    }
    return places.join(QLatin1Char('\n'));
}

static void accessibleLines(QAccessibleInterface *node, int depth, QStringList &lines)
{
    if (!node || !node->isValid() || depth > 64 || node->state().invisible) {
        return;
    }
    QString line = QStringLiteral("%1|%2|%3")
                       .arg(int(node->role()))
                       .arg(node->text(QAccessible::Name), node->text(QAccessible::Description))
                       .replace(QLatin1Char('\n'), QLatin1Char(' '));
    if (node->state().focused) {
        line += QStringLiteral("|focus");
    }
    lines.append(line);
    for (int i = 0; i < node->childCount(); ++i) {
        accessibleLines(node->child(i), depth + 1, lines);
    }
}

// What a screen reader learns of the windows that show, a line for each element: its role
// as the number of QAccessible::Role, its name and its description, and `focus` after them
// for the element with the focus.
QString rk_test_accessible()
{
    // As when a screen reader starts: the controls of Qt Quick take their roles then.
    QAccessible::setActive(true);
    QStringList lines;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        if (window->isVisible()) {
            accessibleLines(QAccessible::queryAccessibleInterface(window), 0, lines);
        }
    }
    return lines.join(QLatin1Char('\n'));
}

// The moves of the cursor that the terminal announced, counted by an update handler in place
// of the bridge to the screen reader.
static int s_cursorMoves = 0;
static int s_cursorAnnounced = -1;
// And what it announced, oldest first.
static QStringList s_announcements;

static void countCursorMoves(QAccessibleEvent *event)
{
    if (event->type() == QAccessible::TextCaretMoved) {
        ++s_cursorMoves;
        s_cursorAnnounced = static_cast<QAccessibleTextCursorEvent *>(event)->cursorPosition();
    } else if (event->type() == QAccessible::Announcement) {
        s_announcements.append(static_cast<QAccessibleAnnouncementEvent *>(event)->message());
    }
}

// Has the application tell what it would tell a screen reader, to the handler above.
static void listenAsScreenReader()
{
    QAccessible::setActive(true);
    static const bool counting = [] {
        QAccessible::installUpdateHandler(countCursorMoves);
        return true;
    }();
    Q_UNUSED(counting);
}

static QAccessibleInterface *focusedTerminal(QAccessibleInterface *node, int depth)
{
    if (!node || !node->isValid() || depth > 64) {
        return nullptr;
    }
    if (node->role() == QAccessible::Terminal && node->state().focused) {
        return node;
    }
    for (int i = 0; i < node->childCount(); ++i) {
        if (QAccessibleInterface *found = focusedTerminal(node->child(i), depth + 1)) {
            return found;
        }
    }
    return nullptr;
}

// What a screen reader reads of the terminal with the focus, with `|` between: the length of
// its text, the offset of the cursor, the line of the cursor and the line before it, the
// selection as start,end or `none`, the offset of the character under the middle of the cell
// of the cursor, and the moves of the cursor announced since the last call, with the offset
// announced last. `no terminal` or `no text` where that is missing.
QString rk_test_accessible_text()
{
    listenAsScreenReader();
    QAccessibleInterface *terminal = nullptr;
    for (QWindow *window : QGuiApplication::topLevelWindows()) {
        if (!terminal && window->isVisible()) {
            terminal = focusedTerminal(QAccessible::queryAccessibleInterface(window), 0);
        }
    }
    if (!terminal) {
        return QStringLiteral("no terminal");
    }
    QAccessibleTextInterface *text = terminal->textInterface();
    if (!text) {
        return QStringLiteral("no text");
    }
    const int cursor = text->cursorPosition();
    int start = 0;
    int end = 0;
    const QString line = text->textAtOffset(cursor, QAccessible::LineBoundary, &start, &end);
    int beforeStart = 0;
    int beforeEnd = 0;
    const QString before = text->textBeforeOffset(start, QAccessible::LineBoundary, &beforeStart, &beforeEnd);
    QString selection = QStringLiteral("none");
    if (text->selectionCount() > 0) {
        int from = 0;
        int to = 0;
        text->selection(0, &from, &to);
        selection = QStringLiteral("%1,%2").arg(from).arg(to);
    }
    const int under = text->offsetAtPoint(text->characterRect(cursor).center());
    const QString moves = QStringLiteral("%1:%2").arg(s_cursorMoves).arg(s_cursorAnnounced);
    s_cursorMoves = 0;
    return QStringList{QString::number(text->characterCount()),
                       QString::number(cursor),
                       line.trimmed(),
                       before.trimmed(),
                       selection,
                       QString::number(under),
                       moves}
        .join(QLatin1Char('|'));
}

// The clipboard: the length of its text and its first ten characters, with `|` between.
QString rk_test_clipboard()
{
    const QString text = QGuiApplication::clipboard()->text();
    return QStringLiteral("%1|%2").arg(text.size()).arg(text.left(10));
}

// What the terminals announced since the last call, oldest first, with `|` between and `/`
// for the line breaks in each.
QString rk_test_accessible_announcements()
{
    listenAsScreenReader();
    QString said = s_announcements.join(QLatin1Char('|')).replace(QLatin1Char('\n'), QLatin1Char('/'));
    s_announcements.clear();
    return said;
}
#else
void rk_test_key(const QString &)
{
}

void rk_test_input_method(const QString &, const QString &)
{
}

QString rk_test_agent_question()
{
    return {};
}

void rk_test_answer_agent(bool)
{
}

int rk_test_click(const QString &)
{
    return 0;
}

std::int64_t rk_test_quiet_ms()
{
    return 0;
}

QString rk_test_window_state()
{
    return {};
}

QString rk_test_tray_tooltip()
{
    return {};
}

QString rk_test_place(const QString &)
{
    return {};
}

QString rk_test_property(const QString &, const QString &)
{
    return {};
}

QString rk_test_accessible()
{
    return {};
}

QString rk_test_accessible_text()
{
    return {};
}

QString rk_test_accessible_announcements()
{
    return {};
}

QString rk_test_clipboard()
{
    return {};
}

void rk_test_grab(const QString &)
{
}
#endif

static KLocalizedString message(const QString &context, const QString &text, const QString &argument)
{
    KLocalizedString message = context.isEmpty() ? ki18nd("kudari", text.toUtf8().constData())
                                                 : kxi18ndc("kudari", context.toUtf8().constData(), text.toUtf8().constData());
    return text.contains(QLatin1String("%1")) ? message.subs(argument) : message;
}

QString rk_tr(const QString &context, const QString &text, const QString &argument)
{
    return message(context, text, argument).toString();
}

// KI18n makes a text in a context such as @info rich text in <html>, also one without
// markup. The controls of QML show plain text as well, and screen readers read their text
// as it is, the tags included.
QString rk_tr_plain(const QString &context, const QString &text, const QString &argument)
{
    return message(context, text, argument).toString(Kuit::PlainText);
}

QString rk_action_text(const QString &name)
{
    QAction *action = s_actions->action(name);
    return action ? KLocalizedString::removeAcceleratorMarker(action->text()) : QString();
}

static QString locateData(const QString &path)
{
    return QStandardPaths::locate(QStandardPaths::GenericDataLocation, path);
}

// Styles without graphics only recolor Breeze's desktop, as Breeze Twilight's does. A
// drop-down terminal belongs to the desktop, so they win over the application colors.
// Air and Oxygen have graphics: their colors were made for those, not for the applications.
static KSharedConfigPtr themeConfig(const QString &theme)
{
    if (const QString own = qApp->property(SchemeProperty).toString(); theme.isEmpty() && !own.isEmpty()) {
        return KSharedConfig::openConfig(own);
    }
    QString style;
    QString scheme;
    if (theme.isEmpty()) {
        style = KConfig(QStringLiteral("plasmarc")).group(QStringLiteral("Theme")).readEntry("name", QStringLiteral("default"));
    } else if (!theme.contains(QLatin1Char('/'))) {
        const KConfig defaults(locateData(QStringLiteral("plasma/look-and-feel/%1/contents/defaults").arg(theme)), KConfig::SimpleConfig);
        style = defaults.group(QStringLiteral("plasmarc")).group(QStringLiteral("Theme")).readEntry("name", QStringLiteral("default"));
        scheme = defaults.group(QStringLiteral("kdeglobals")).group(QStringLiteral("General")).readEntry("ColorScheme");
    }
    const QString styleWidgets = QStringLiteral("plasma/desktoptheme/%1/widgets").arg(style);
    const bool hasGraphics = !QStandardPaths::locate(QStandardPaths::GenericDataLocation, styleWidgets, QStandardPaths::LocateDirectory).isEmpty();
    QString file = hasGraphics ? QString() : locateData(QStringLiteral("plasma/desktoptheme/%1/colors").arg(style));
    if (file.isEmpty() && !scheme.isEmpty()) {
        file = locateData(QStringLiteral("color-schemes/%1.colors").arg(scheme));
    }
    KSharedConfigPtr config = file.isEmpty() ? KSharedConfig::openConfig(QStringLiteral("kdeglobals")) : KSharedConfig::openConfig(file, KConfig::SimpleConfig);
    config->reparseConfiguration();
    return config;
}

QString rk_theme_colors(const QString &theme)
{
    const KSharedConfigPtr config = themeConfig(theme);
    const KColorScheme header(QPalette::Active, KColorScheme::Header, config);
    const KColorScheme window(QPalette::Active, KColorScheme::Window, config);
    const KColorScheme selection(QPalette::Active, KColorScheme::Selection, config);
    const KColorScheme view(QPalette::Active, KColorScheme::View, config);
    const QStringList colors = {
        header.background().color().name(),
        header.foreground().color().name(),
        window.background().color().name(),
        window.foreground().color().name(),
        selection.background().color().name(),
        selection.foreground().color().name(),
        window.foreground(KColorScheme::NegativeText).color().name(),
        view.background().color().name(),
        view.foreground().color().name(),
        view.foreground(KColorScheme::PositiveText).color().name(),
        view.foreground(KColorScheme::NeutralText).color().name(),
        view.foreground(KColorScheme::LinkText).color().name(),
        view.foreground(KColorScheme::VisitedText).color().name(),
        view.foreground(KColorScheme::ActiveText).color().name(),
        view.foreground(KColorScheme::InactiveText).color().name(),
    };
    return colors.join(QLatin1Char(','));
}

QString rk_global_themes_json()
{
    QMap<QString, QJsonObject> themes;
    const QStringList roots = QStandardPaths::locateAll(QStandardPaths::GenericDataLocation, QStringLiteral("plasma/look-and-feel"), QStandardPaths::LocateDirectory);
    for (const QString &root : roots) {
        const QStringList entries = QDir(root).entryList(QDir::Dirs | QDir::NoDotAndDotDot);
        for (const QString &id : entries) {
            if (!QFile::exists(QStringLiteral("%1/%2/contents/defaults").arg(root, id))) {
                continue;
            }
            const QString name = KPluginMetaData::fromJsonFile(QStringLiteral("%1/%2/metadata.json").arg(root, id)).name();
            if (!name.isEmpty()) {
                themes.insert(name, QJsonObject{{QStringLiteral("id"), id}, {QStringLiteral("name"), name}});
            }
        }
    }
    QJsonArray list;
    for (const QJsonObject &theme : std::as_const(themes)) {
        list.append(theme);
    }
    return QString::fromUtf8(QJsonDocument(list).toJson(QJsonDocument::Compact));
}

void rk_popup_drop_menu(int x, int y, int terminal, const QString &paths, const QString &directory)
{
    const QStringList files = paths.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    QList<QUrl> urls;
    for (const QString &file : files) {
        urls.append(QUrl::fromLocalFile(file));
    }
    auto menu = new QMenu();
    menu->setAttribute(Qt::WA_DeleteOnClose);
    QObject::connect(menu->addAction(QIcon::fromTheme(QStringLiteral("edit-paste")), xi18nc("@action:inmenu", "Paste Location")),
                     &QAction::triggered,
                     s_owner,
                     [terminal, paths] {
                         kde_terminal_paths(terminal, paths, false);
                     });
    if (files.size() == 1 && QFileInfo(files.first()).isDir()) {
        QObject::connect(menu->addAction(QIcon::fromTheme(QStringLiteral("folder")), xi18nc("@action:inmenu", "Change Directory To")),
                         &QAction::triggered,
                         s_owner,
                         [terminal, paths] {
                             kde_terminal_paths(terminal, paths, true);
                         });
    }
    if (!directory.isEmpty()) {
        menu->addSeparator();
        const QUrl target = QUrl::fromLocalFile(directory);
        const auto start = [](KIO::Job *job) {
            job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
        };
        QObject::connect(menu->addAction(QIcon::fromTheme(QStringLiteral("edit-copy")), xi18nc("@action:inmenu", "Copy Here")),
                         &QAction::triggered,
                         s_owner,
                         [urls, target, start] {
                             start(KIO::copy(urls, target));
                         });
        QObject::connect(menu->addAction(QIcon::fromTheme(QStringLiteral("go-jump")), xi18nc("@action:inmenu", "Move Here")),
                         &QAction::triggered,
                         s_owner,
                         [urls, target, start] {
                             start(KIO::move(urls, target));
                         });
        QObject::connect(menu->addAction(QIcon::fromTheme(QStringLiteral("edit-link")), xi18nc("@action:inmenu", "Link Here")),
                         &QAction::triggered,
                         s_owner,
                         [urls, target, start] {
                             start(KIO::link(urls, target));
                         });
    }
    menu->addSeparator();
    menu->addAction(QIcon::fromTheme(QStringLiteral("dialog-cancel")), xi18nc("@action:inmenu", "Cancel"));
    popup(menu, x, y);
}

void rk_setup_qml_i18n(QQmlApplicationEngine &engine)
{
    KLocalization::setupLocalizedContext(&engine);
}

void rk_open_url(const QString &url)
{
    const QUrl target = url.startsWith(QLatin1Char('/')) ? QUrl::fromLocalFile(url) : QUrl(url);
    // KIO follows a desktop entry of type Link to its address, of any scheme, also with
    // executables not to run. Kudari opens none, whatever its name: this is KIO's own look.
    if (target.isLocalFile()
        && QMimeDatabase().mimeTypeForUrl(target).inherits(QStringLiteral("application/x-desktop"))) {
        qWarning("kudari: a desktop entry is not opened: %s", qPrintable(target.toLocalFile()));
        return;
    }
    auto job = new KIO::OpenUrlJob(target);
    job->setUiDelegate(KIO::createDefaultJobUiDelegate(KJobUiDelegate::AutoHandlingEnabled, nullptr));
    job->setRunExecutables(false);
    job->start();
}

bool rk_can_blur()
{
    return KWindowEffects::isEffectAvailable(KWindowEffects::BlurBehind);
}

void rk_set_blur(bool enabled)
{
    if (auto window = mainWindow()) {
        KWindowEffects::enableBlurBehind(window, enabled);
        drawFrame(window);
    }
}
