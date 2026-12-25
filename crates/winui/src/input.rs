// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window that has the keyboard: an invisible child of the drop-down window over the cell of
//! the cursor. `WinUI` composes text of input methods only in its own text boxes, while
//! a plain window gets everything from Windows: keys, dead keys, `AltGr` and compositions.
//!
//! The window has a thread of its own, as `WinUI` switches the input methods of plain windows off
//! for the thread it runs on.

use std::cell::RefCell;
use std::sync::Mutex;

use kudari_core::input::{Key, Modifiers};
use kudari_core::view::Physical;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_EXCLUDE, CFS_POINT, COMPOSITIONFORM, GCS_COMPSTR, GCS_RESULTSTR, HIMC, ImmGetCompositionStringW,
    ImmGetContext, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, VK_CONTROL, VK_LWIN, VK_MENU, VK_PROCESSKEY, VK_RMENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateCaret, CreateWindowExW, DefWindowProcW, DestroyCaret, DispatchMessageW, GetMessageW, HWND_TOP, MSG,
    PostMessageW, RegisterClassW, SWP_NOACTIVATE, SetCaretPos, SetWindowPos, TranslateMessage, WM_APP, WM_CHAR,
    WM_GETOBJECT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_SETFOCUS, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_CHILD,
    WS_EX_NOPARENTNOTIFY, WS_EX_TRANSPARENT, WS_VISIBLE,
};

use crate::system::{Handle, wide};
use crate::{keys, reader};

/// A pressed key as Windows reports it.
#[derive(Clone, Copy, Debug)]
pub struct Press {
    pub code: u32,
    pub scan: u32,
    pub extended: bool,
}

/// A pressed key with what the keyboard layout makes of it. Layouts belong to the thread with the
/// keyboard, so nobody else could tell.
#[derive(Clone, Debug)]
pub struct Stroke {
    pub key: Key,
    pub held: Modifiers,
    /// What it types.
    pub typed: String,
    /// What it would type without Ctrl.
    pub sign: Option<char>,
    pub physical: Physical,
    /// `AltGr` is held, which Windows reports as Ctrl and Alt.
    pub altgr: bool,
}

/// What the window hears.
#[derive(Clone, Debug)]
pub enum Input {
    /// The window is there.
    Ready(Handle),
    Key(Stroke),
    Character(u16),
    /// What an input method composes, empty once it is done or given up.
    Composing(String),
    Composed(String),
    Focus(bool),
    /// A key went up, with what is held now.
    Up(Modifiers),
    /// A screen reader wants to know what the terminal shows.
    Asked,
}

type Handler = Box<dyn Fn(Input)>;

/// What other threads ask of the window.
const TAKE_FOCUS: u32 = WM_APP + 1;
const FOLLOW: u32 = WM_APP + 2;
const READ: u32 = WM_APP + 3;

/// Where the cursor is: left, top and height.
static PLACE: Mutex<(i32, i32, i32)> = Mutex::new((0, 0, 16));

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

fn tell(input: Input) {
    HANDLER.with_borrow(|handler| {
        if let Some(handler) = handler {
            handler(input);
        }
    });
}

fn held() -> Modifiers {
    [
        (VK_SHIFT, Modifiers::SHIFT),
        (VK_CONTROL, Modifiers::CONTROL),
        (VK_MENU, Modifiers::ALT),
        (VK_LWIN, Modifiers::META),
        (VK_RWIN, Modifiers::META),
    ]
    .into_iter()
    // SAFETY: plain numbers.
    .filter(|(key, _)| unsafe { GetKeyState(i32::from(*key)) } < 0)
    .fold(Modifiers::NONE, |all, (_, modifier)| all | modifier)
}

/// A text of the running composition.
unsafe fn composition(context: HIMC, which: u32) -> String {
    // SAFETY: the first call asks for the length in bytes, the second fills as many.
    unsafe {
        let bytes = ImmGetCompositionStringW(context, which, std::ptr::null_mut(), 0);
        let mut buffer = vec![0u16; usize::try_from(bytes).unwrap_or(0) / 2];
        ImmGetCompositionStringW(context, which, buffer.as_mut_ptr().cast(), (buffer.len() * 2) as u32);
        String::from_utf16_lossy(&buffer)
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, wide: WPARAM, long: LPARAM) -> LRESULT {
    if message == WM_GETOBJECT
        && let Some(answer) = reader::answer(wide, long, || tell(Input::Asked))
    {
        return answer;
    }
    let long_bits = long as u32;
    let done = match message {
        // An input method took this key.
        WM_KEYDOWN | WM_SYSKEYDOWN if wide as u16 == VK_PROCESSKEY => false,
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let press = Press {
                code: wide as u32,
                scan: (long_bits >> 16) & 0xff,
                extended: long_bits & (1 << 24) != 0,
            };
            let (key, held) = (keys::key(&press), held());
            tell(Input::Key(Stroke {
                key,
                held,
                typed: keys::text(&press, held),
                sign: keys::text(&press, held.without(Modifiers::CONTROL)).chars().next(),
                physical: keys::physical(&press),
                // SAFETY: a plain number.
                altgr: unsafe { GetKeyState(i32::from(VK_RMENU)) } < 0,
            }));
            key != Key::Other
        }
        WM_KEYUP | WM_SYSKEYUP => {
            tell(Input::Up(held()));
            false
        }
        TAKE_FOCUS => {
            // SAFETY: a window of this thread.
            unsafe { SetFocus(window) };
            true
        }
        FOLLOW => {
            follow_now(window);
            true
        }
        READ => {
            reader::refresh();
            true
        }
        WM_CHAR => {
            tell(Input::Character(wide as u16));
            true
        }
        // Alt with a letter beeps unless someone takes it; Alt and space opens the menu.
        WM_SYSCHAR => wide != 0x20,
        // The terminal shows the composition itself.
        WM_IME_STARTCOMPOSITION => true,
        WM_IME_COMPOSITION => {
            // SAFETY: the context belongs to this window and is given back.
            unsafe {
                let context = ImmGetContext(window);
                if long_bits & GCS_RESULTSTR != 0 {
                    tell(Input::Composed(composition(context, GCS_RESULTSTR)));
                }
                if long_bits & GCS_COMPSTR != 0 {
                    tell(Input::Composing(composition(context, GCS_COMPSTR)));
                }
                ImmReleaseContext(window, context);
            }
            true
        }
        WM_IME_ENDCOMPOSITION => {
            tell(Input::Composing(String::new()));
            true
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            // Windows looks for a caret to open the emoji panel and to move its magnifier. It
            // stays hidden, as the terminal shows its own cursor.
            // SAFETY: a window of this thread.
            unsafe {
                if message == WM_SETFOCUS {
                    CreateCaret(window, std::ptr::null_mut(), 1, 16);
                } else {
                    DestroyCaret();
                }
            }
            tell(Input::Focus(message == WM_SETFOCUS));
            reader::focus(message == WM_SETFOCUS);
            false
        }
        _ => false,
    };
    if done {
        return 0;
    }
    // The bit of the window in which Windows would show the composition itself.
    let long = if message == WM_IME_SETCONTEXT {
        long & !0x8000_0000
    } else {
        long
    };
    // SAFETY: the message goes on as it came.
    unsafe { DefWindowProcW(window, message, wide, long) }
}

/// Creates the window inside `parent` on a thread of its own. Everything it hears goes to
/// `handler`, on that thread.
pub fn create(parent: Handle, handler: impl Fn(Input) + Send + 'static) {
    std::thread::spawn(move || {
        HANDLER.set(Some(Box::new(handler)));
        let name = wide("KudariInput");
        // SAFETY: the name outlives both calls, and the procedure has the right signature.
        let window = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&raw const class);
            CreateWindowExW(
                WS_EX_TRANSPARENT | WS_EX_NOPARENTNOTIFY,
                name.as_ptr(),
                name.as_ptr(),
                WS_CHILD | WS_VISIBLE,
                0,
                0,
                8,
                16,
                parent.handle(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        };
        if window.is_null() {
            return;
        }
        let window = Handle(window as isize);
        reader::attach(window);
        tell(Input::Ready(window));
        let mut message = MSG::default();
        // SAFETY: the message outlives each call.
        unsafe {
            while GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    });
}

fn post(window: Handle, message: u32) {
    // SAFETY: plain numbers; a window that is gone makes the call fail.
    unsafe { PostMessageW(window.handle(), message, 0, 0) };
}

pub fn focus(window: Handle) {
    post(window, TAKE_FOCUS);
}

/// The screen for the screen reader changed.
pub fn read(window: Handle) {
    post(window, READ);
}

/// Puts the window at the cursor, in pixels of the screen inside the parent, so that input
/// methods open their lists below it.
pub fn follow(window: Handle, x: i32, y: i32, height: i32) {
    *PLACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (x, y, height);
    post(window, FOLLOW);
}

fn follow_now(window: HWND) {
    let (x, y, height) = *PLACE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let corner = POINT { x: 0, y: 0 };
    let composition = COMPOSITIONFORM {
        dwStyle: CFS_POINT,
        ptCurrentPos: corner,
        ..Default::default()
    };
    let candidates = CANDIDATEFORM {
        dwIndex: 0,
        dwStyle: CFS_EXCLUDE,
        ptCurrentPos: corner,
        rcArea: RECT {
            left: 0,
            top: 0,
            right: 1,
            bottom: height,
        },
    };
    // SAFETY: a window of this thread, and structures that outlive the calls.
    unsafe {
        SetWindowPos(window, HWND_TOP, x, y, 8, height, SWP_NOACTIVATE);
        SetCaretPos(0, height);
        let context = ImmGetContext(window);
        ImmSetCompositionWindow(context, &raw const composition);
        ImmSetCandidateWindow(context, &raw const candidates);
        ImmReleaseContext(window, context);
    }
}
