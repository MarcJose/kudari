// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

#include "winbridge.h"
#include "kudari-windows/src/win.cxx.h"

#include <QAction>
#include <QCoreApplication>
#include <QGuiApplication>
#include <QIcon>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QKeyEvent>
#include <QKeySequence>
#include <QLibraryInfo>
#include <QLocalServer>
#include <QLocalSocket>
#include <QLoggingCategory>
#include <QMenu>
#include <QPlatformSurfaceEvent>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QStyleHints>
#include <QSurfaceFormat>
#include <QTimer>
#include <QTranslator>
#include <QSystemTrayIcon>

#ifdef Q_OS_WIN
#include <string>

#include <dwmapi.h>
#include <windows.h>
#include <appmodel.h>
#include <roapi.h>
#include <windows.data.xml.dom.h>
#include <windows.applicationmodel.h>
#include <windows.ui.notifications.h>
#include <wrl/client.h>
#include <wrl/wrappers/corewrappers.h>
#endif

// The messages handed to the tray, for the GUI test: off unless QT_LOGGING_RULES turns it on,
// as the notifications of Windows can be off.
Q_LOGGING_CATEGORY(lcNotify, "kudari.notify", QtWarningMsg)

namespace
{
QSystemTrayIcon *s_tray = nullptr;
// Whether the user wants the icon in the tray; without it, it shows for a message alone.
bool s_trayWanted = true;
// Hides the icon again once a message that needed it has shown.
QTimer *s_trayHide = nullptr;

#ifdef Q_OS_WIN
constexpr int HOTKEY_ID = 1;

// The key that types `character` with the layout of the keyboard now, or 0 if none does.
UINT keyOfCharacter(wchar_t character)
{
    const SHORT found = VkKeyScanExW(character, GetKeyboardLayout(0));
    return found == -1 ? 0 : static_cast<UINT>(found & 0xff);
}
constexpr UINT TOGGLE_MESSAGE = WM_APP + 1;
HWND s_window = nullptr;

// The hidden window of this instance: it takes the global shortcut and the request of
// another start to toggle the window.
LRESULT CALLBACK instanceProcedure(HWND window, UINT message, WPARAM wParam, LPARAM lParam)
{
    if (message == TOGGLE_MESSAGE || (message == WM_HOTKEY && wParam == HOTKEY_ID)) {
        win_hotkey_pressed();
        return 0;
    }
    return DefWindowProcW(window, message, wParam, lParam);
}

// The virtual key of Windows for a key of the number pad, which has keys of its own for the
// digits and for arithmetic; 0 for the others, which are the same keys as elsewhere.
UINT keypadKey(Qt::Key key)
{
    if (key >= Qt::Key_0 && key <= Qt::Key_9) {
        return VK_NUMPAD0 + static_cast<UINT>(key - Qt::Key_0);
    }
    switch (key) {
    case Qt::Key_Asterisk:
        return VK_MULTIPLY;
    case Qt::Key_Plus:
        return VK_ADD;
    case Qt::Key_Minus:
        return VK_SUBTRACT;
    case Qt::Key_Slash:
        return VK_DIVIDE;
    case Qt::Key_Period:
    case Qt::Key_Comma:
        return VK_DECIMAL;
    default:
        return 0;
    }
}

// The virtual key of Windows for a key of Qt, for the keys a global shortcut is likely to use.
UINT virtualKey(QKeyCombination combination)
{
    const Qt::Key key = combination.key();
    if (combination.keyboardModifiers().testFlag(Qt::KeypadModifier)) {
        if (const UINT keypad = keypadKey(key)) {
            return keypad;
        }
    }
    if (key >= Qt::Key_F1 && key <= Qt::Key_F24) {
        return VK_F1 + static_cast<UINT>(key - Qt::Key_F1);
    }
    if ((key >= Qt::Key_A && key <= Qt::Key_Z) || (key >= Qt::Key_0 && key <= Qt::Key_9)) {
        return static_cast<UINT>(key);
    }
    switch (key) {
    case Qt::Key_Space:
        return VK_SPACE;
    case Qt::Key_Insert:
        return VK_INSERT;
    case Qt::Key_Pause:
        return VK_PAUSE;
    case Qt::Key_ScrollLock:
        return VK_SCROLL;
    case Qt::Key_Escape:
        return VK_ESCAPE;
    case Qt::Key_Home:
        return VK_HOME;
    case Qt::Key_End:
        return VK_END;
    case Qt::Key_PageUp:
        return VK_PRIOR;
    case Qt::Key_PageDown:
        return VK_NEXT;
    case Qt::Key_Left:
        return VK_LEFT;
    case Qt::Key_Up:
        return VK_UP;
    case Qt::Key_Right:
        return VK_RIGHT;
    case Qt::Key_Down:
        return VK_DOWN;
    case Qt::Key_Tab:
    case Qt::Key_Backtab:
        return VK_TAB;
    case Qt::Key_Return:
    case Qt::Key_Enter:
        return VK_RETURN;
    case Qt::Key_Backspace:
        return VK_BACK;
    case Qt::Key_Delete:
        return VK_DELETE;
    case Qt::Key_Print:
        return VK_SNAPSHOT;
    case Qt::Key_CapsLock:
        return VK_CAPITAL;
    case Qt::Key_NumLock:
        return VK_NUMLOCK;
    case Qt::Key_Menu:
        return VK_APPS;
    // Dead keys, as ^ left of 1 on a German keyboard, by the character they put on letters.
    case Qt::Key_Dead_Circumflex:
        return keyOfCharacter(L'^');
    case Qt::Key_Dead_Grave:
        return keyOfCharacter(L'`');
    case Qt::Key_Dead_Acute:
        return keyOfCharacter(L'\u00b4');
    default:
        // Other characters, such as ^, ` or ß, lie where the layout of the keyboard puts them:
        // ` is left of 1 in the United States, and next to the backspace in Germany.
        return key > Qt::Key_Space && key <= 0xff ? keyOfCharacter(static_cast<wchar_t>(key)) : 0;
    }
}
#else
QLocalServer *s_server = nullptr;
#endif

// The icon of Kudari in the sizes that tools/icons.py renders, for windows and the tray.
QIcon appIcon()
{
    QIcon icon;
    for (const int size : {16, 20, 24, 32, 40, 48, 64, 96, 256}) {
        icon.addFile(QStringLiteral(":/icons/kudari-%1.png").arg(size), QSize(size, size));
    }
    return icon;
}
}

#ifdef Q_OS_WIN
// The hidden window of the running instance. The user started this program, so it may bring a window
// to the front; the other instance runs in the background and needs that right to take the keyboard.
static HWND passForeground(const std::wstring &className)
{
    HWND other = FindWindowExW(HWND_MESSAGE, nullptr, className.c_str(), nullptr);
    if (other) {
        DWORD process = 0;
        GetWindowThreadProcessId(other, &process);
        if (process) {
            AllowSetForegroundWindow(process);
        }
    }
    return other;
}

// Another start of Kudari toggles this one. A mutex in the namespace of the login session
// tells that one runs, which users of other sessions cannot take; the other start then only
// posts a message to the hidden window of this one. A named pipe would let whoever created
// it first act with the rights of the user who connects.
bool rk_win_claim_instance(const QString &name)
{
    const std::wstring className = name.toStdWString();
    HANDLE mutex = CreateMutexW(nullptr, FALSE, (L"Local\\" + className).c_str());
    const DWORD error = GetLastError();
    if (mutex && error == ERROR_ALREADY_EXISTS) {
        CloseHandle(mutex);
        if (HWND other = passForeground(className)) {
            PostMessageW(other, TOGGLE_MESSAGE, 0, 0);
        }
        return false;
    }
    if (!mutex && error == ERROR_ACCESS_DENIED) {
        // An instance with more rights runs, such as one run as administrator. Windows
        // keeps its window from messages of this one, and a second instance must not start.
        return false;
    }
    // The mutex stays open for as long as this instance runs.
    WNDCLASSW windowClass{};
    windowClass.lpfnWndProc = instanceProcedure;
    windowClass.hInstance = GetModuleHandleW(nullptr);
    windowClass.lpszClassName = className.c_str();
    RegisterClassW(&windowClass);
    s_window = CreateWindowExW(0, className.c_str(), L"", 0, 0, 0, 0, 0, HWND_MESSAGE, nullptr, windowClass.hInstance, nullptr);
    return true;
}

bool rk_win_hotkey_supported(const QString &sequence)
{
    return sequence.isEmpty() || virtualKey(QKeySequence(sequence)[0]) != 0;
}

bool rk_win_register_hotkey(const QString &sequence)
{
    if (!s_window) {
        return false;
    }
    UnregisterHotKey(s_window, HOTKEY_ID);
    if (sequence.isEmpty()) {
        return true;
    }
    const QKeyCombination combination = QKeySequence(sequence)[0];
    const UINT key = virtualKey(combination);
    if (key == 0) {
        return false;
    }
    const Qt::KeyboardModifiers modifiers = combination.keyboardModifiers();
    UINT flags = MOD_NOREPEAT;
    flags |= modifiers.testFlag(Qt::ControlModifier) ? MOD_CONTROL : 0;
    flags |= modifiers.testFlag(Qt::AltModifier) ? MOD_ALT : 0;
    flags |= modifiers.testFlag(Qt::ShiftModifier) ? MOD_SHIFT : 0;
    flags |= modifiers.testFlag(Qt::MetaModifier) ? MOD_WIN : 0;
    return RegisterHotKey(s_window, HOTKEY_ID, flags, key) != 0;
}

void rk_win_pass_foreground(const QString &name)
{
    passForeground(name.toStdWString());
}
#else
void rk_win_pass_foreground(const QString &) { }

// Elsewhere, where this front end only runs to be tried out, a local socket at `name`, a
// path in the private runtime directory of the user, does the same.
bool rk_win_claim_instance(const QString &name)
{
    QLocalSocket other;
    other.connectToServer(name);
    if (other.waitForConnected(500)) {
        other.write("toggle\n");
        other.waitForBytesWritten(500);
        return false;
    }
    s_server = new QLocalServer(QCoreApplication::instance());
    s_server->setSocketOptions(QLocalServer::UserAccessOption);
    QLocalServer::removeServer(name);
    if (!s_server->listen(name)) {
        return true;
    }
    QObject::connect(s_server, &QLocalServer::newConnection, s_server, [] {
        while (QLocalSocket *socket = s_server->nextPendingConnection()) {
            QObject::connect(socket, &QLocalSocket::readyRead, socket, [socket] {
                if (socket->readAll().startsWith("toggle")) {
                    win_hotkey_pressed();
                }
                socket->disconnectFromServer();
            });
            QObject::connect(socket, &QLocalSocket::disconnected, socket, &QObject::deleteLater);
        }
    });
    return true;
}

// There is no global shortcut to register without Windows.
bool rk_win_hotkey_supported(const QString &)
{
    return true;
}

bool rk_win_register_hotkey(const QString &)
{
    return true;
}
#endif

// For checks: saves the window with its menus and dialogs as an image after `delay`
// milliseconds, and quits.
void rk_win_screenshot_later(const QString &path, int delay)
{
    QTimer::singleShot(delay, QCoreApplication::instance(), [path] {
        const auto windows = QGuiApplication::topLevelWindows();
        for (QWindow *window : windows) {
            auto quick = qobject_cast<QQuickWindow *>(window);
            if (quick && quick->isVisible()) {
                quick->grabWindow().save(path);
                break;
            }
        }
        QCoreApplication::quit();
    });
}

// Libraries load only from the folder of the program, from System32 and from the folder of
// Qt, not from the working directory or PATH. `alacritty_terminal` loads `conpty.dll` by name
// for every new terminal, and Windows would otherwise take one from any folder of PATH, or
// from the folder Kudari was started in, and run it with the rights of Kudari. A newer
// `conpty.dll` goes next to `kudari.exe`. First thing in main, before anything loads a library.
void rk_win_harden_dll_search()
{
#ifdef Q_OS_WIN
    SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    // Takes the working directory out of the search for the calls that bypass the default.
    SetDllDirectoryW(L"");
    // Qt loads its plugins later, and they need more of Qt. In the packages, Qt lies next to
    // kudari.exe; in a build of cargo, where PATH names the folder of Qt, it does not. That
    // folder stays in the search: the one Qt itself was loaded from, which runs already.
    HMODULE qt = nullptr;
    if (GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                           reinterpret_cast<LPCWSTR>(&qVersion),
                           &qt)) {
        std::wstring path(32768, L'\0');
        const DWORD length = GetModuleFileNameW(qt, path.data(), DWORD(path.size()));
        const auto folder = path.find_last_of(L'\\', length);
        if (length > 0 && length < path.size() && folder != std::wstring::npos) {
            path.resize(folder);
            AddDllDirectory(path.c_str());
        }
    }
#endif
}

void rk_win_attach_console()
{
#ifdef Q_OS_WIN
    // A program without a console writes nowhere unless the caller redirected its output.
    if (!GetStdHandle(STD_OUTPUT_HANDLE) && AttachConsole(ATTACH_PARENT_PROCESS)) {
        FILE *stream = nullptr;
        freopen_s(&stream, "CONOUT$", "w", stdout);
        freopen_s(&stream, "CONOUT$", "w", stderr);
    }
#endif
}

// Windows that shows through needs an alpha channel, before the first window exists.
void rk_win_prepare_translucency()
{
    QSurfaceFormat format = QSurfaceFormat::defaultFormat();
    format.setAlphaBufferSize(8);
    QSurfaceFormat::setDefaultFormat(format);
}

// One frame waits for the screen instead of two, as Qt has it by default for Direct3D: what
// is typed shows a refresh earlier, while the frames a second stay as many. Unless
// QT_D3D_MAX_FRAME_LATENCY names a number of its own.
// Qt reads the variable from the copy of the C runtime, which `qputenv` sets along with the
// environment of Windows. That one goes to the shells, and through them to every program of
// Qt they start: the variable leaves it again, so that they get the environment of the user.
void rk_win_shorten_frame_queue()
{
#ifdef Q_OS_WIN
    if (!qEnvironmentVariableIsSet("QT_D3D_MAX_FRAME_LATENCY")) {
        qputenv("QT_D3D_MAX_FRAME_LATENCY", "1");
        SetEnvironmentVariableW(L"QT_D3D_MAX_FRAME_LATENCY", nullptr);
    }
#endif
}

// Qt asks Windows for light or dark again with Unknown.
void rk_win_set_color_scheme(const QString &scheme)
{
    Qt::ColorScheme wanted = Qt::ColorScheme::Unknown;
    if (scheme == QLatin1String("light")) {
        wanted = Qt::ColorScheme::Light;
    } else if (scheme == QLatin1String("dark")) {
        wanted = Qt::ColorScheme::Dark;
    }
    QGuiApplication::styleHints()->setColorScheme(wanted);
}

// The icon of the windows, and the style of Windows 11 for the controls, unless
// QT_QUICK_CONTROLS_STYLE names another.
// Setting that variable from Rust would not do: on Windows it changes the environment of the
// process, while Qt reads the copy of the C runtime.
void rk_win_use_style()
{
    QGuiApplication::setWindowIcon(appIcon());
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        QQuickStyle::setStyle(QStringLiteral("FluentWinUI3"));
    }
}

void rk_win_load_qt_texts(const QString &language)
{
    if (language.isEmpty()) {
        return;
    }
    // Qt itself has a file for each of its modules; windeployqt makes one of them all and puts
    // it beside the program.
    const QString packaged = QCoreApplication::applicationDirPath() + QLatin1String("/translations");
    auto *texts = new QTranslator(QCoreApplication::instance());
    if (texts->load(QLatin1String("qt_") + language, packaged)
        || texts->load(QLatin1String("qtbase_") + language, QLibraryInfo::path(QLibraryInfo::TranslationsPath))) {
        QCoreApplication::installTranslator(texts);
    } else {
        delete texts;
    }
}

namespace
{
bool s_blurred = false;

// The light or dark of the title bar for every window of Kudari; Acrylic and the frame drawn
// into the window only for the one of the terminals, which shows through: the settings and
// the menus have backgrounds of their own.
void applyBackdrop(QWindow *window)
{
#ifdef Q_OS_WIN
    constexpr DWORD USE_IMMERSIVE_DARK_MODE = 20;
    constexpr DWORD SYSTEMBACKDROP_TYPE = 38;
    constexpr int BACKDROP_NONE = 1;
    constexpr int BACKDROP_ACRYLIC = 3;
    const BOOL dark = QGuiApplication::styleHints()->colorScheme() == Qt::ColorScheme::Dark;
    const bool terminals = window->objectName() == QLatin1String("terminals");
    const bool blurred = terminals && s_blurred;
    const int backdrop = blurred ? BACKDROP_ACRYLIC : BACKDROP_NONE;
    const MARGINS sheet{-1, -1, -1, -1};
    const MARGINS none{0, 0, 0, 0};
    const auto handle = reinterpret_cast<HWND>(window->winId());
    DwmSetWindowAttribute(handle, USE_IMMERSIVE_DARK_MODE, &dark, sizeof dark);
    if (terminals) {
        DwmExtendFrameIntoClientArea(handle, blurred ? &sheet : &none);
    }
    DwmSetWindowAttribute(handle, SYSTEMBACKDROP_TYPE, &backdrop, sizeof backdrop);
#else
    Q_UNUSED(window)
#endif
}

// Tells about changes of the light or dark scheme and of the colors of Windows, which Qt
// takes over into its palette; and gives a window its backdrop as Windows makes it, so that
// the settings get a dark title bar the first time they open, and none is made before.
class ThemeWatcher : public QObject
{
public:
    using QObject::QObject;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() == QEvent::ApplicationPaletteChange) {
            win_theme_changed();
        } else if (event->type() == QEvent::PlatformSurface
                   && static_cast<QPlatformSurfaceEvent *>(event)->surfaceEventType() == QPlatformSurfaceEvent::SurfaceCreated) {
            if (auto *window = qobject_cast<QQuickWindow *>(watched)) {
                applyBackdrop(window);
            }
        }
        return QObject::eventFilter(watched, event);
    }
};

#ifdef Q_OS_WIN
// Whether this key types a character with AltGr, such as `}` with the 0 of a German keyboard.
// Windows reports AltGr as Ctrl and Alt; the Alt key on the right tells them apart. Qt handles a
// key after it took it from Windows, so only the event knows which keys were held with it. A key
// without a character for AltGr has the text of the key alone. Accents for the next key need
// nothing here: Qt sends no event for them.
bool typesWithAltGr(const QKeyEvent &key)
{
    // `AltRight` in the key mapper of Qt for Windows.
    constexpr quint32 rightAlt = 0x40;
    constexpr Qt::KeyboardModifiers altGr = Qt::ControlModifier | Qt::AltModifier;
    if ((key.modifiers() & altGr) != altGr || !(key.nativeModifiers() & rightAlt)) {
        return false;
    }
    const QString text = key.text();
    const auto alone = static_cast<char16_t>(MapVirtualKeyW(key.nativeVirtualKey(), MAPVK_VK_TO_CHAR) & 0xffff);
    return !text.isEmpty() && text.at(0).isPrint() && text.compare(QString(QChar(alone)), Qt::CaseInsensitive) != 0;
}

// Keeps the characters of AltGr from the shortcuts with Ctrl+Alt. Qt asks with this event
// before it looks for a shortcut; accepted, the key goes to the item with the focus.
class AltGrFilter : public QObject
{
public:
    using QObject::QObject;

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() == QEvent::ShortcutOverride && typesWithAltGr(*static_cast<QKeyEvent *>(event))) {
            event->accept();
            return true;
        }
        return QObject::eventFilter(watched, event);
    }
};
#endif
}

void rk_win_keep_altgr()
{
#ifdef Q_OS_WIN
    QCoreApplication::instance()->installEventFilter(new AltGrFilter(QCoreApplication::instance()));
#endif
}

void rk_win_watch_theme()
{
    auto *watcher = new ThemeWatcher(QCoreApplication::instance());
    QCoreApplication::instance()->installEventFilter(watcher);
    QObject::connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, watcher, [] {
        rk_win_set_backdrop(s_blurred);
        win_theme_changed();
    });
}

// "Animation effects" in the settings of Windows, asked each time: it can change any time.
bool rk_win_animations_enabled()
{
#ifdef Q_OS_WIN
    BOOL enabled = TRUE;
    if (SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &enabled, 0)) {
        return enabled != FALSE;
    }
#endif
    return true;
}

// Behind a terminal that shows through, Windows 11 blurs what lies behind the window with
// its Acrylic backdrop, in the light or dark of the scheme; older Windows ignores it.
void rk_win_set_backdrop(bool blurred)
{
    s_blurred = blurred;
    // Only windows that Windows has made: asking for the handle of another would make it, as
    // for the settings that never opened, which took 16 MB.
    const auto windows = QGuiApplication::topLevelWindows();
    for (QWindow *window : windows) {
        if (qobject_cast<QQuickWindow *>(window) && window->handle()) {
            applyBackdrop(window);
        }
    }
}

// Fills `menu` with the entries of a menu of `kudari_core::menus`.
static void fillMenu(QMenu *menu, const QJsonArray &entries)
{
    for (const QJsonValue &value : entries) {
        const QJsonObject entry = value.toObject();
        const QString type = entry[QStringLiteral("type")].toString();
        if (type == QLatin1String("separator")) {
            menu->addSeparator();
        } else if (type == QLatin1String("menu")) {
            fillMenu(menu->addMenu(entry[QStringLiteral("title")].toString()), entry[QStringLiteral("entries")].toArray());
        } else {
            QAction *action = menu->addAction(entry[QStringLiteral("text")].toString());
            action->setCheckable(entry[QStringLiteral("checkable")].toBool() || type == QLatin1String("value"));
            action->setChecked(entry[QStringLiteral("checked")].toBool());
            action->setEnabled(entry[QStringLiteral("enabled")].toBool(true));
            const QString chosen = QString::fromUtf8(QJsonDocument(entry).toJson(QJsonDocument::Compact));
            QObject::connect(action, &QAction::triggered, action, [chosen](bool checked) {
                win_menu_chosen(chosen, checked);
            });
        }
    }
}

void rk_win_setup_tray(const QString &toggleText)
{
    if (s_tray || !QSystemTrayIcon::isSystemTrayAvailable()) {
        return;
    }
    s_tray = new QSystemTrayIcon(appIcon(), QCoreApplication::instance());
    s_tray->setToolTip(QStringLiteral("Kudari"));
    // The main menu, below the entry that opens the window. It is filled each time it opens, to show
    // the state of then; the menus in it do not go with their entries.
    auto *menu = new QMenu;
    QObject::connect(menu, &QMenu::aboutToShow, menu, [menu, toggleText] {
        menu->clear();
        qDeleteAll(menu->findChildren<QMenu *>(Qt::FindDirectChildrenOnly));
        QObject::connect(menu->addAction(toggleText), &QAction::triggered, menu, [] {
            win_hotkey_pressed();
        });
        menu->addSeparator();
        fillMenu(menu, QJsonDocument::fromJson(win_main_menu().toUtf8()).array());
    });
    s_tray->setContextMenu(menu);
    QObject::connect(s_tray, &QSystemTrayIcon::activated, s_tray, [](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger) {
            win_tray_activated();
        }
    });
}

void rk_win_set_tray_hint(const QString &hint)
{
    if (s_tray) {
        qCInfo(lcNotify).noquote() << "hint" << hint;
        s_tray->setToolTip(hint.isEmpty() ? QStringLiteral("Kudari") : QStringLiteral("Kudari\n") + hint);
    }
}

void rk_win_set_tray_visible(bool visible)
{
    s_trayWanted = visible;
    // An icon that shows for a message stays until the message has shown.
    if (s_tray && (visible || !s_trayHide || !s_trayHide->isActive())) {
        s_tray->setVisible(visible);
    }
}

#ifdef Q_OS_WIN
namespace
{
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Wrappers::HStringReference;
namespace Dom = ABI::Windows::Data::Xml::Dom;
namespace Notifications = ABI::Windows::UI::Notifications;

// Whether Kudari runs from its package, whose identity notifications of Windows need.
bool hasPackage()
{
    UINT32 length = 0;
    return GetCurrentPackageFullName(&length, nullptr) == ERROR_INSUFFICIENT_BUFFER;
}

// Puts `text` into the element `node`, as a node of text: the title of a session, which
// programs set, cannot bring markup of its own into the notification.
bool setText(Dom::IXmlDocument *document, Dom::IXmlNode *node, const QString &text)
{
    const std::wstring wide = text.toStdWString();
    ComPtr<Dom::IXmlText> content;
    ComPtr<Dom::IXmlNode> contentNode;
    ComPtr<Dom::IXmlNode> appended;
    return SUCCEEDED(document->CreateTextNode(HStringReference(wide.c_str(), UINT32(wide.size())).Get(), &content))
        && SUCCEEDED(content.As(&contentNode)) && SUCCEEDED(node->AppendChild(contentNode.Get(), &appended));
}

// A notification of Windows with `title` and `text`, in the group of `event`.
bool showToast(const QString &title, const QString &text, const QString &event)
{
    ComPtr<Notifications::IToastNotificationManagerStatics> manager;
    ComPtr<Dom::IXmlDocument> document;
    ComPtr<Dom::IXmlNodeList> texts;
    UINT32 count = 0;
    if (FAILED(RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(),
                                      IID_PPV_ARGS(&manager)))
        || FAILED(manager->GetTemplateContent(Notifications::ToastTemplateType_ToastText02, &document))
        || FAILED(document->GetElementsByTagName(HStringReference(L"text").Get(), &texts))
        || FAILED(texts->get_Length(&count)) || count < 2) {
        return false;
    }
    ComPtr<Dom::IXmlNode> titleNode;
    ComPtr<Dom::IXmlNode> textNode;
    if (FAILED(texts->Item(0, &titleNode)) || FAILED(texts->Item(1, &textNode)) || !setText(document.Get(), titleNode.Get(), title)
        || !setText(document.Get(), textNode.Get(), text)) {
        return false;
    }
    ComPtr<Notifications::IToastNotificationFactory> factory;
    ComPtr<Notifications::IToastNotification> toast;
    if (FAILED(RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotification).Get(),
                                      IID_PPV_ARGS(&factory)))
        || FAILED(factory->CreateToastNotification(document.Get(), &toast))) {
        return false;
    }
    ComPtr<Notifications::IToastNotification2> grouped;
    if (!event.isEmpty() && SUCCEEDED(toast.As(&grouped))) {
        const std::wstring group = event.toStdWString();
        grouped->put_Group(HStringReference(group.c_str(), UINT32(group.size())).Get());
    }
    ComPtr<Notifications::IToastNotifier> notifier;
    return SUCCEEDED(manager->CreateToastNotifier(&notifier)) && SUCCEEDED(notifier->Show(toast.Get()));
}
}
#endif

void rk_win_notify(const QString &title, const QString &text, const QString &event)
{
#ifdef Q_OS_WIN
    // With the package, Windows shows the notification itself and keeps it in its list, also
    // without the icon in the tray; the icon is what is left without it.
    if (hasPackage() && showToast(title, text, event)) {
        qCInfo(lcNotify).noquote() << "toast" << title << text;
        return;
    }
#else
    Q_UNUSED(event)
#endif
    if (!s_tray) {
        return;
    }
    // Windows shows the messages of a program through its icon in the tray. Without the
    // icon, it shows for the message, as long as a message stays on screen, and goes again.
    if (!s_trayWanted) {
        if (!s_trayHide) {
            s_trayHide = new QTimer(s_tray);
            s_trayHide->setSingleShot(true);
            s_trayHide->setInterval(10000);
            QObject::connect(s_trayHide, &QTimer::timeout, s_tray, [] {
                if (!s_trayWanted) {
                    s_tray->setVisible(false);
                }
            });
        }
        s_tray->setVisible(true);
        s_trayHide->start();
    }
    qCInfo(lcNotify).noquote() << "tray" << title << text;
    s_tray->showMessage(title, text, s_tray->icon());
}

// Starting with the logon. The package has a startup task of its own, which only it can
// switch and the user can switch off for good; without the package, the program is named
// under Run in the registry of the user, as Windows' list of startup apps knows it, too.
#ifdef Q_OS_WIN
namespace
{
namespace Model = ABI::Windows::ApplicationModel;
namespace Foundation = ABI::Windows::Foundation;

const wchar_t *const RunKey = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const wchar_t *const ApprovedKey = L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
const wchar_t *const RunValue = L"Kudari";

// Waits a few seconds at most for an operation of the Windows Runtime, which completes on a
// thread of its own.
template<typename Operation, typename Result>
bool await(Operation *operation, Result *result)
{
    ComPtr<Foundation::IAsyncInfo> info;
    if (!operation || FAILED(operation->QueryInterface(IID_PPV_ARGS(&info)))) {
        return false;
    }
    for (int tries = 0; tries < 500; ++tries) {
        AsyncStatus status = AsyncStatus::Started;
        if (FAILED(info->get_Status(&status))) {
            return false;
        }
        if (status == AsyncStatus::Completed) {
            return SUCCEEDED(operation->GetResults(result));
        }
        if (status != AsyncStatus::Started) {
            return false;
        }
        Sleep(10);
    }
    return false;
}

ComPtr<Model::IStartupTask> startupTask()
{
    ComPtr<Model::IStartupTaskStatics> statics;
    ComPtr<Foundation::IAsyncOperation<Model::StartupTask *>> operation;
    ComPtr<Model::IStartupTask> task;
    if (FAILED(RoGetActivationFactory(HStringReference(RuntimeClass_Windows_ApplicationModel_StartupTask).Get(),
                                      IID_PPV_ARGS(&statics)))
        || FAILED(statics->GetAsync(HStringReference(L"KudariStartup").Get(), &operation))
        || !await(operation.Get(), task.GetAddressOf())) {
        return nullptr;
    }
    return task;
}

int taskState(Model::StartupTaskState state)
{
    switch (state) {
    case Model::StartupTaskState_Enabled:
    case Model::StartupTaskState_EnabledByPolicy:
        return 1;
    case Model::StartupTaskState_DisabledByUser:
        return 2;
    case Model::StartupTaskState_DisabledByPolicy:
        return 3;
    default:
        return 0;
    }
}

// The program, in quotes, so that a path with spaces cannot start another one.
std::wstring runCommand()
{
    std::wstring path(MAX_PATH, L'\0');
    for (;;) {
        const DWORD length = GetModuleFileNameW(nullptr, path.data(), DWORD(path.size()));
        if (length == 0) {
            return {};
        }
        if (length < path.size()) {
            path.resize(length);
            return L"\"" + path + L"\"";
        }
        path.resize(path.size() * 2);
    }
}

// Windows' list of startup apps switches a program under Run off with a value of its own,
// whose first byte is odd while it is off.
bool approved()
{
    BYTE data[12] = {};
    DWORD size = sizeof data;
    const LSTATUS status = RegGetValueW(HKEY_CURRENT_USER, ApprovedKey, RunValue, RRF_RT_REG_BINARY, nullptr, data, &size);
    return status != ERROR_SUCCESS || size == 0 || (data[0] & 1) == 0;
}
}
#endif

int rk_win_autostart()
{
#ifdef Q_OS_WIN
    if (hasPackage()) {
        auto task = startupTask();
        Model::StartupTaskState state = Model::StartupTaskState_Disabled;
        return task && SUCCEEDED(task->get_State(&state)) ? taskState(state) : 0;
    }
    DWORD size = 0;
    const bool named = RegGetValueW(HKEY_CURRENT_USER, RunKey, RunValue, RRF_RT_REG_SZ, nullptr, nullptr, &size) == ERROR_SUCCESS;
    return named && approved() ? 1 : 0;
#else
    return 0;
#endif
}

bool rk_win_set_autostart(bool enabled)
{
#ifdef Q_OS_WIN
    if (hasPackage()) {
        auto task = startupTask();
        if (!task) {
            return false;
        }
        if (!enabled) {
            return SUCCEEDED(task->Disable());
        }
        ComPtr<Foundation::IAsyncOperation<Model::StartupTaskState>> operation;
        Model::StartupTaskState state = Model::StartupTaskState_Disabled;
        return SUCCEEDED(task->RequestEnableAsync(&operation)) && await(operation.Get(), &state) && taskState(state) == 1;
    }
    // A choice in Kudari counts over one in the list of startup apps.
    RegDeleteKeyValueW(HKEY_CURRENT_USER, ApprovedKey, RunValue);
    if (!enabled) {
        const LSTATUS status = RegDeleteKeyValueW(HKEY_CURRENT_USER, RunKey, RunValue);
        return status == ERROR_SUCCESS || status == ERROR_FILE_NOT_FOUND;
    }
    const std::wstring command = runCommand();
    return !command.empty()
        && RegSetKeyValueW(HKEY_CURRENT_USER, RunKey, RunValue, REG_SZ, command.c_str(), DWORD((command.size() + 1) * sizeof(wchar_t)))
        == ERROR_SUCCESS;
#else
    Q_UNUSED(enabled)
    return false;
#endif
}
