// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What `WinUI` does not offer and Windows does: the place of the window, the global key and the
//! clipboard.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::Duration;

use kudari_core::input::Modifiers;
use kudari_core::services::{Clipboard, Selection};
use kudari_core::shortcuts;
use windows_reactor::ScreenPoint;
use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW, MonitorFromPoint,
    ScreenToClient,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, SetDllDirectoryW};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, INPUT, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, SendInput,
    UnregisterHotKey,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW, EVENT_OBJECT_HIDE,
    EVENT_SYSTEM_FOREGROUND, EnumThreadWindows, FindWindowExW, GWL_EXSTYLE, GWL_STYLE, GetCaretBlinkTime,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowThreadProcessId,
    HWND_MESSAGE, HWND_NOTOPMOST, HWND_TOPMOST, IsWindowVisible, MB_OK, MONITORINFOF_PRIMARY, MSG, MessageBoxW,
    OBJID_WINDOW, PostMessageW, RegisterClassW, SPI_GETCLIENTAREAANIMATION, SW_HIDE, SW_SHOW, SW_SHOWNORMAL,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, SystemParametersInfoW, WINEVENT_OUTOFCONTEXT, WM_APP, WM_HOTKEY, WNDCLASSW, WS_CAPTION,
    WS_EX_APPWINDOW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

use crate::keys;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A window, as a number, which is not tied to a thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(pub isize);

impl Handle {
    pub fn handle(self) -> HWND {
        self.0 as HWND
    }

    /// Takes the frame away and keeps the window out of the taskbar, as a drop-down window is.
    pub fn strip(self) {
        // SAFETY: the window belongs to this thread, and only bits of its style change.
        unsafe {
            let style = GetWindowLongPtrW(self.handle(), GWL_STYLE);
            let frame = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;
            SetWindowLongPtrW(self.handle(), GWL_STYLE, style & !(frame as isize));
            let extended = GetWindowLongPtrW(self.handle(), GWL_EXSTYLE);
            let extended = (extended & !(WS_EX_APPWINDOW as isize)) | WS_EX_TOOLWINDOW as isize;
            SetWindowLongPtrW(self.handle(), GWL_EXSTYLE, extended);
        }
    }

    /// Puts the window at `place`, left, top, width and height in pixels of the screen, over all
    /// others or not.
    pub fn place(self, [left, top, width, height]: [i32; 4], above: bool) {
        let order = if above { HWND_TOPMOST } else { HWND_NOTOPMOST };
        // SAFETY: plain numbers and a window of this thread.
        unsafe {
            let style = GetWindowLongPtrW(self.handle(), GWL_EXSTYLE) as u32;
            let mut flags = SWP_NOACTIVATE | SWP_FRAMECHANGED;
            if (style & WS_EX_TOPMOST != 0) == above {
                // Either order also puts the window before those of its kind, as the settings.
                flags |= SWP_NOZORDER;
            }
            SetWindowPos(self.handle(), order, left, top, width, height, flags);
        }
    }

    /// Moves the window and changes nothing else.
    pub fn move_to(self, left: i32, top: i32) {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
        // SAFETY: plain numbers and a window of this thread.
        unsafe { SetWindowPos(self.handle(), std::ptr::null_mut(), left, top, 0, 0, flags) };
    }

    /// Where the pointer is in this window, in pixels.
    pub fn pointer(self) -> (i32, i32) {
        let (x, y) = pointer();
        let mut place = POINT { x, y };
        // SAFETY: the point is a local variable.
        unsafe { ScreenToClient(self.handle(), &raw mut place) };
        (place.x, place.y)
    }

    /// Whether the user works in this window, and not in another one of Kudari.
    pub fn is_front(self) -> bool {
        // SAFETY: no arguments.
        unsafe { GetForegroundWindow() == self.handle() }
    }

    pub fn show(self, visible: bool) {
        // SAFETY: a window of this thread.
        unsafe {
            ShowWindow(self.handle(), if visible { SW_SHOW } else { SW_HIDE });
            if visible {
                SetForegroundWindow(self.handle());
            }
        }
    }

    /// Gives the window the keyboard again after a dialog of Windows, which may belong to another
    /// program. Windows lets only the program with the last input do that, so this one makes one: a
    /// mouse that moves by nothing.
    pub fn come_back(self) {
        if self.is_front() {
            return;
        }
        let still = INPUT::default();
        // SAFETY: one input of the size that it says, which outlives the call.
        unsafe { SendInput(1, &raw const still, size_of::<INPUT>() as i32) };
        self.show(true);
    }
}

/// Whether "Animation effects" is on in the settings of Windows.
pub fn animates() -> bool {
    let mut on: i32 = 1;
    // SAFETY: the answer is written to a local variable of the right size.
    let told = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) } != 0;
    !told || on != 0
}

/// Whether a window of this process has the focus.
pub fn has_focus() -> bool {
    let mut process = 0;
    // SAFETY: the process is written to a local variable.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &raw mut process) };
    process == std::process::id()
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> i32 {
    // SAFETY: `screens` passes a list that outlives the call.
    unsafe { (*(list as *mut Vec<HMONITOR>)).push(monitor) };
    1
}

/// A screen, with its sides as left, top, right and bottom in pixels.
pub struct Monitor {
    pub name: String,
    pub all: [i32; 4],
    /// Without the taskbar.
    pub free: [i32; 4],
    /// Pixels for each of the interface.
    pub ratio: f64,
    primary: bool,
}

fn monitor(handle: HMONITOR) -> Monitor {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut dpi, mut other) = (96, 96);
    // SAFETY: the pointers are to local variables of the right types, and the size tells which.
    unsafe {
        GetMonitorInfoW(handle, (&raw mut info).cast());
        GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &raw mut dpi, &raw mut other);
    }
    let sides = |rect: RECT| [rect.left, rect.top, rect.right, rect.bottom];
    let name = info.szDevice.split(|unit| *unit == 0).next().unwrap_or_default();
    Monitor {
        name: String::from_utf16_lossy(name).trim_start_matches(r"\\.\").to_owned(),
        all: sides(info.monitorInfo.rcMonitor),
        free: sides(info.monitorInfo.rcWork),
        ratio: f64::from(dpi) / 96.0,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    }
}

/// The screens, the first one first.
pub fn monitors() -> Vec<Monitor> {
    let mut list: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback runs before the call returns, with the list as its data.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &raw mut list as LPARAM,
        );
    }
    let mut screens: Vec<Monitor> = list.into_iter().map(monitor).collect();
    screens.sort_by_key(|screen| !screen.primary);
    screens
}

/// Where the pointer is, in pixels of the screens.
pub fn pointer() -> (i32, i32) {
    let mut pointer = POINT::default();
    // SAFETY: the place is written to a local variable.
    unsafe { GetCursorPos(&raw mut pointer) };
    (pointer.x, pointer.y)
}

/// The screen with the pointer.
pub fn pointer_monitor() -> Monitor {
    let (x, y) = pointer();
    // SAFETY: plain numbers.
    monitor(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY) })
}

/// Where a window of this size, in pixels of the interface, is in the middle of the screen.
pub fn centered(width: f64, height: f64) -> ScreenPoint {
    let screen = pointer_monitor();
    let [left, top, right, bottom] = screen.free;
    let half = |side: f64| (side * screen.ratio / 2.0) as i32;
    ScreenPoint {
        x: i32::midpoint(left, right) - half(width),
        y: i32::midpoint(top, bottom) - half(height),
    }
}

/// Another start of Kudari asks this one to show or hide its window.
const TOGGLE: u32 = WM_APP + 1;
/// Asks for the shortcut with these modifiers and this key, or for none without a key.
const LISTEN: u32 = WM_APP + 2;
const SHORTCUT: i32 = 1;

static TOGGLED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static CHANGED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static CLOSED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static LISTENER: AtomicIsize = AtomicIsize::new(0);

/// The hidden window that hears the shortcut from anywhere and other starts of Kudari.
unsafe extern "system" fn listener(window: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    match message {
        TOGGLE | WM_HOTKEY => {
            if let Some(toggled) = TOGGLED.get() {
                toggled();
            }
            0
        }
        // SAFETY: the shortcut belongs to this window, whose thread this is.
        LISTEN => unsafe {
            UnregisterHotKey(window, SHORTCUT);
            LRESULT::from(long == 0 || RegisterHotKey(window, SHORTCUT, wide as u32, long as u32) != 0)
        },
        // SAFETY: the message goes on as it came.
        _ => unsafe { DefWindowProcW(window, message, wide, long) },
    }
}

unsafe extern "system" fn foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    if let Some(changed) = CHANGED.get() {
        changed();
    }
}

/// The windows in which `WinUI` shows menus and tips.
const POPUP: &str = "Microsoft.UI.Content.PopupWindowSiteBridge";

unsafe extern "system" fn hidden(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW
        && class(window) == POPUP
        && let Some(closed) = CLOSED.get()
    {
        closed();
    }
}

fn class(window: HWND) -> String {
    let mut name = [0; 64];
    // SAFETY: the name is written to a local buffer of the size given.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    let length = usize::try_from(length).unwrap_or(0);
    String::from_utf16_lossy(name.get(..length).unwrap_or_default())
}

/// Calls `closed` whenever a menu closed, as the library tells nobody.
pub fn watch_menus(closed: impl Fn() + Send + Sync + 'static) {
    let _ = CLOSED.set(Box::new(closed));
}

/// Whether a menu is open, from the thread of the windows.
pub fn menu_is_open() -> bool {
    unsafe extern "system" fn look(window: HWND, open: LPARAM) -> i32 {
        // SAFETY: a window that exists, and the flag of the caller, which waits.
        unsafe {
            if IsWindowVisible(window) != 0 && class(window) == POPUP {
                *(open as *mut bool) = true;
                return 0;
            }
        }
        1
    }
    let mut open = false;
    // SAFETY: the flag outlives the call.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(look), (&raw mut open) as LPARAM) };
    open
}

/// Calls `changed` whenever another window comes to the front, of Kudari or of another program.
pub fn watch_foreground(changed: impl Fn() + Send + Sync + 'static) {
    let _ = CHANGED.set(Box::new(changed));
}

/// What names the Kudari of this user for another start.
fn instance() -> String {
    let user: String = kudari_core::process::user()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '_'
            }
        })
        .collect();
    format!("KudariWinUi-{user}")
}

/// The hidden window of the Kudari that runs, or null.
fn running() -> HWND {
    let class = wide(&instance());
    // SAFETY: the name ends with a zero and outlives the call.
    unsafe { FindWindowExW(HWND_MESSAGE, std::ptr::null_mut(), class.as_ptr(), std::ptr::null()) }
}

/// Lets the Kudari that runs bring its window to the front, as the user started this one.
pub fn pass_foreground() {
    let other = running();
    if !other.is_null() {
        let mut process = 0;
        // SAFETY: plain numbers; the process is written to a local variable.
        unsafe {
            GetWindowThreadProcessId(other, &raw mut process);
            AllowSetForegroundWindow(process);
        }
    }
}

/// Writes to the console that this was started from. A program with windows has none, unless the
/// caller took its output.
pub fn attach_console() {
    // SAFETY: plain numbers.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_null() {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

/// Takes the place of the one Kudari of the user, whose `toggled` hears of the shortcut and of
/// other starts. False where another one has it, which shows or hides its window then.
pub fn claim(toggled: impl Fn() + Send + Sync + 'static) -> bool {
    let name = instance();
    let (class, mutex) = (wide(&name), wide(&format!("Local\\{name}")));
    // SAFETY: the names end with a zero and outlive the calls. The mutex stays open for as long
    // as this one runs.
    let alone = unsafe { !CreateMutexW(std::ptr::null(), 0, mutex.as_ptr()).is_null() && GetLastError() == 0 };
    if !alone {
        pass_foreground();
        let other = running();
        if !other.is_null() {
            // SAFETY: plain numbers.
            unsafe { PostMessageW(other, TOGGLE, 0, 0) };
        }
        return false;
    }
    let _ = TOGGLED.set(Box::new(toggled));
    let (ready, waits) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // SAFETY: the name outlives the calls, and the procedure has the right signature.
        let window = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let description = WNDCLASSW {
                lpfnWndProc: Some(listener),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&raw const description);
            CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        LISTENER.store(window as isize, Ordering::Relaxed);
        let _ = ready.send(());
        // SAFETY: the callback has the right signature. It runs on this thread, as it belongs to no
        // library.
        unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                std::ptr::null_mut(),
                Some(foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            SetWinEventHook(
                EVENT_OBJECT_HIDE,
                EVENT_OBJECT_HIDE,
                std::ptr::null_mut(),
                Some(hidden),
                std::process::id(),
                0,
                WINEVENT_OUTOFCONTEXT,
            );
        }
        let mut message = MSG::default();
        // SAFETY: the message outlives each call.
        while unsafe { GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) } > 0 {
            // SAFETY: as above.
            unsafe { DispatchMessageW(&raw const message) };
        }
    });
    waits.recv().is_ok()
}

/// What Windows wants for a shortcut: its modifiers and its key.
fn shortcut(sequence: &str) -> Option<(u32, u32)> {
    let (held, key) = shortcuts::parse(sequence)?;
    let flags = [
        (Modifiers::CONTROL, MOD_CONTROL),
        (Modifiers::SHIFT, MOD_SHIFT),
        (Modifiers::ALT, MOD_ALT),
        (Modifiers::META, MOD_WIN),
    ]
    .into_iter()
    .filter(|(modifier, _)| held.contains(*modifier))
    .fold(MOD_NOREPEAT, |flags, (_, flag)| flags | flag);
    Some((flags, keys::code(key)?))
}

pub fn supports_shortcut(sequence: &str) -> bool {
    sequence.is_empty() || shortcut(sequence).is_some()
}

/// Listens to `sequence` from anywhere, instead of the one before; to none if it is empty. False
/// where Windows does not give it to Kudari, as another program has it.
pub fn listen_to(sequence: &str) -> bool {
    let wanted = if sequence.is_empty() {
        (0, 0)
    } else {
        let Some(wanted) = shortcut(sequence) else {
            return false;
        };
        wanted
    };
    let window = LISTENER.load(Ordering::Relaxed);
    // SAFETY: the window takes plain numbers, and answers on its own thread.
    window != 0 && unsafe { SendMessageW(window as HWND, LISTEN, wanted.0 as usize, wanted.1 as isize) } != 0
}

/// The languages of the user, the preferred one first.
pub fn languages() -> Vec<String> {
    if let Ok(chosen) = std::env::var("LANGUAGE")
        && !chosen.is_empty()
    {
        return chosen.split(':').map(str::to_string).collect();
    }
    let (mut count, mut length) = (0, 0);
    // SAFETY: the first call asks for the length, the second fills a buffer of that length.
    let buffer = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &raw mut count, std::ptr::null_mut(), &raw mut length);
        let mut buffer = vec![0u16; length as usize];
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &raw mut count, buffer.as_mut_ptr(), &raw mut length);
        buffer
    };
    String::from_utf16_lossy(&buffer)
        .split('\0')
        .filter(|name| !name.is_empty())
        .map(|name| name.replace('-', "_"))
        .collect()
}

/// Takes the working directory, which can be anyone's, out of the search for libraries.
/// `SetDefaultDllDirectories` would leave out the folders of `PATH` as well, but `WinUI` does not
/// start with it.
pub fn harden() {
    let nothing = wide("");
    // SAFETY: a text that ends with a zero.
    unsafe { SetDllDirectoryW(nothing.as_ptr()) };
}

/// Opens a file, a folder or an address with the program that Windows has for it.
pub fn open(target: &str) {
    let (verb, target) = (wide("open"), wide(target));
    let none = std::ptr::null();
    // SAFETY: the texts end with a zero and outlive the call.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            none,
            none,
            SW_SHOWNORMAL,
        );
    }
}

/// Asks for a file to write, on the thread that calls, and gives none if the user gave up.
pub fn ask_file(owner: Handle, name: &str) -> Option<std::path::PathBuf> {
    let mut file = vec![0u16; 32_768];
    for (place, unit) in file.iter_mut().zip(name.encode_utf16()) {
        *place = unit;
    }
    let mut question = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner.handle(),
        lpstrFile: file.as_mut_ptr(),
        nMaxFile: file.len() as u32,
        Flags: OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    // SAFETY: the buffer is as long as it says and outlives the call.
    let chosen = unsafe { GetSaveFileNameW(&raw mut question) } != 0;
    let name = file.split(|unit| *unit == 0).next().unwrap_or_default();
    chosen.then(|| String::from_utf16_lossy(name).into())
}

/// How long a cursor that blinks shows and hides; none where it does not blink.
pub fn blink_time() -> Option<std::time::Duration> {
    // SAFETY: takes nothing.
    let time = unsafe { GetCaretBlinkTime() };
    (time != 0 && time != u32::MAX).then(|| std::time::Duration::from_millis(time.into()))
}

/// How long after a click another one belongs to it.
pub fn double_click_time() -> std::time::Duration {
    // SAFETY: takes nothing.
    std::time::Duration::from_millis(unsafe { GetDoubleClickTime() }.into())
}

/// Says why the program could not start.
pub fn trouble(text: &str) {
    let (text, title) = (wide(text), wide("Kudari"));
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK) };
}

/// The clipboard of Windows, and selected text of Kudari's own.
pub struct Board {
    selected: Mutex<String>,
}

pub static BOARD: Board = Board {
    selected: Mutex::new(String::new()),
};

/// Opens the clipboard. Programs that keep a history of it hold it for a moment after each change,
/// so this tries a few times.
fn open_clipboard() -> bool {
    (0..6).any(|attempt| {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        // SAFETY: no window has to own the clipboard.
        unsafe { OpenClipboard(std::ptr::null_mut()) != 0 }
    })
}

/// Puts `parts` into the clipboard together, each in its format.
fn fill_clipboard(parts: &[(u32, Vec<u8>)]) {
    if !open_clipboard() {
        return;
    }
    // SAFETY: the memory has room for the bytes of a part, and belongs to the clipboard once it
    // is set.
    unsafe {
        EmptyClipboard();
        for (format, bytes) in parts {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            let place = GlobalLock(memory).cast::<u8>();
            if !place.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), place, bytes.len());
                GlobalUnlock(memory);
                if SetClipboardData(*format, memory).is_null() {
                    GlobalFree(memory);
                }
            }
        }
        CloseClipboard();
    }
}

fn plain(text: &str) -> (u32, Vec<u8>) {
    let bytes = wide(text).into_iter().flat_map(u16::to_ne_bytes).collect();
    (u32::from(CF_UNICODETEXT), bytes)
}

/// HTML as the clipboard of Windows takes it, after a head with the places of its parts.
fn html_part(html: &str) -> Vec<u8> {
    const OPEN: &str = "<html><body><!--StartFragment-->";
    const CLOSE: &str = "<!--EndFragment--></body></html>";
    let head = |all: usize, part: usize, part_end: usize, end: usize| {
        format!(
            "Version:0.9\r\nStartHTML:{all:010}\r\nEndHTML:{end:010}\r\nStartFragment:{part:010}\r\nEndFragment:{part_end:010}\r\n"
        )
    };
    let start = head(0, 0, 0, 0).len();
    let part = start + OPEN.len();
    let part_end = part + html.len();
    let head = head(start, part, part_end, part_end + CLOSE.len());
    format!("{head}{OPEN}{html}{CLOSE}\0").into_bytes()
}

impl Clipboard for Board {
    fn copy(&self, text: &str, target: Selection) {
        if target == Selection::Primary {
            text.clone_into(&mut self.selected.lock().unwrap_or_else(PoisonError::into_inner));
        } else {
            fill_clipboard(&[plain(text)]);
        }
    }

    fn copy_rich(&self, text: &str, html: &str) {
        let name = wide("HTML Format");
        // SAFETY: the name ends with a zero and outlives the call.
        let format = unsafe { RegisterClipboardFormatW(name.as_ptr()) };
        fill_clipboard(&[plain(text), (format, html_part(html))]);
    }

    fn paste(&self, source: Selection) -> String {
        if source == Selection::Primary {
            return self.selected.lock().unwrap_or_else(PoisonError::into_inner).clone();
        }
        let mut text = String::new();
        if !open_clipboard() {
            return text;
        }
        // SAFETY: the memory of the clipboard has the size it names and stays while it is open.
        unsafe {
            let memory = GetClipboardData(u32::from(CF_UNICODETEXT));
            let place = GlobalLock(memory).cast::<u16>();
            if !place.is_null() {
                // Another program wrote it, and may have left out the zero at its end.
                let units = std::slice::from_raw_parts(place, GlobalSize(memory) / size_of::<u16>());
                let written: Vec<u16> = units.iter().copied().take_while(|unit| *unit != 0).collect();
                text = String::from_utf16_lossy(&written);
                GlobalUnlock(memory);
            }
            CloseClipboard();
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_of_html_tells_where_its_parts_are() {
        let bytes = html_part("<b>\u{e4}</b>");
        let text = String::from_utf8(bytes.clone()).unwrap();
        let place = |name: &str| -> usize {
            let after = text.split(&format!("{name}:")).nth(1).unwrap();
            after.lines().next().unwrap().parse().unwrap()
        };
        let part = |from: &str, to: &str| std::str::from_utf8(&bytes[place(from)..place(to)]).unwrap();
        assert_eq!(part("StartFragment", "EndFragment"), "<b>\u{e4}</b>");
        assert!(part("StartHTML", "EndHTML").starts_with("<html>"));
        assert!(part("StartHTML", "EndHTML").ends_with("</html>"));
    }

    #[test]
    fn windows_takes_the_usual_shortcuts() {
        for sequence in ["Ctrl+F12", "Ctrl+Alt+T", "Meta+Space", "", "Ctrl+Shift+Home"] {
            assert!(supports_shortcut(sequence), "{sequence}");
        }
        assert!(!supports_shortcut("Ctrl+Nothing"));
        assert_eq!(shortcut("Ctrl+F12"), Some((MOD_CONTROL | MOD_NOREPEAT, 0x7b)));
    }

    #[test]
    fn there_is_a_screen() {
        let screens = monitors();
        let [left, top, right, bottom] = screens[0].free;
        assert!(right > left && bottom > top && screens[0].ratio >= 1.0);
        assert!(!screens[0].name.contains('\\') && !screens[0].name.is_empty());
    }
}
