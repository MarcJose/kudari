// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Brings output, keys and timers to the thread of the windows without `windows-reactor`. It
//! builds the whole window anew for each of its messages and compares it with the one before: with
//! much output, that took more of the processor than the output itself. So only what changes
//! the window goes that way; the rest comes to a hidden window of its own.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use kudari_core::agent::Request;
use kudari_core::callers::Answer;
use kudari_core::handoff::Promise;
use kudari_core::pane::HintFiles;
use kudari_core::runner::Event;
use kudari_core::scripted::Call;
use kudari_core::sessions::TerminalId;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_MESSAGE, KillTimer, PostMessageW, RegisterClassW, SetTimer, WM_APP, WM_TIMER,
    WNDCLASSW,
};

use crate::input::Input;
use crate::system::wide;

pub enum Mail {
    /// Something from the thread of a terminal.
    Terminal(Event),
    Input(Input),
    /// Files for the numbers of the links, which a look on another thread found.
    HintFiles(TerminalId, HintFiles),
    Timer(Timer),
    /// An AI agent asks for something.
    Agent(String, Request, Promise<Answer>),
    /// A script does.
    Script(Call),
    /// The agent went.
    Left(String),
    /// The user clicked on a notification.
    Open,
    /// The window slides on.
    Slide,
    /// The window could not draw while the state was in use.
    Draw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    /// Something changes with the time.
    Tick = 1,
    /// Titles and badges may have changed.
    Poll = 2,
    /// The state was in use as mail came.
    Again = 3,
}

/// Takes a mail, or gives it back while the state is in use.
type Reader = Box<dyn Fn(Mail) -> Result<(), Mail>>;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static MAILS: Mutex<VecDeque<Mail>> = Mutex::new(VecDeque::new());

thread_local! {
    static READER: RefCell<Option<Reader>> = const { RefCell::new(None) };
}

fn mails() -> MutexGuard<'static, VecDeque<Mail>> {
    MAILS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn window() -> HWND {
    WINDOW.load(Ordering::Relaxed) as HWND
}

/// Sends a mail from any thread. Those from before [`open`] wait for it.
pub fn send(mail: Mail) {
    let mut mails = mails();
    mails.push_back(mail);
    if mails.len() == 1 {
        wake();
    }
}

fn wake() {
    // SAFETY: plain numbers; without a window, the message goes to the thread, where it is lost.
    unsafe { PostMessageW(window(), WM_APP, 0, 0) };
}

/// Has a timer ring once, on the thread of the windows.
pub fn ring(timer: Timer, after: Duration) {
    let wait = u32::try_from(after.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: plain numbers, for a window of this thread.
    unsafe { SetTimer(window(), timer as usize, wait, None) };
}

pub fn silence(timer: Timer) {
    // SAFETY: plain numbers, for a window of this thread.
    unsafe { KillTimer(window(), timer as usize) };
}

/// Gives a mail to the reader, which gives it back if it cannot take it now.
fn read(mail: Mail) -> Result<(), Mail> {
    READER.with_borrow(|reader| match reader {
        Some(reader) => reader(mail),
        None => Ok(()),
    })
}

/// Reads what came until now, in its order. Later mail waits for its turn, so that the window
/// also draws while much comes.
fn read_all() {
    let mut waiting = std::mem::take(&mut *mails());
    while let Some(mail) = waiting.pop_front() {
        if let Err(mail) = read(mail) {
            waiting.push_front(mail);
            let mut mails = mails();
            waiting.append(&mut mails);
            *mails = waiting;
            drop(mails);
            ring(Timer::Again, Duration::from_millis(1));
            return;
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    match message {
        WM_APP => read_all(),
        WM_TIMER => {
            let all = [Timer::Tick, Timer::Poll, Timer::Again];
            let Some(timer) = all.into_iter().find(|timer| *timer as usize == first) else {
                return 0;
            };
            silence(timer);
            if timer == Timer::Again {
                read_all();
            } else if read(Mail::Timer(timer)).is_err() {
                ring(timer, Duration::from_millis(1));
            }
        }
        // SAFETY: the message goes on as it came.
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    0
}

/// Has `reader` get the mail from now on, on this thread.
pub fn open(reader: impl Fn(Mail) -> Result<(), Mail> + 'static) {
    READER.set(Some(Box::new(reader)));
    let name = wide("KudariPost");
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
            0,
            name.as_ptr(),
            name.as_ptr(),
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
    WINDOW.store(window as isize, Ordering::Relaxed);
    if !mails().is_empty() {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG};

    use super::*;

    /// All at once, as the mailbox is there once for the process.
    #[test]
    fn mail_arrives_in_its_order_also_after_the_reader_was_busy() {
        let character = |unit| Mail::Input(Input::Character(unit));
        let read: Rc<RefCell<Vec<u16>>> = Rc::default();
        let (busy, ticks) = (Rc::new(Cell::new(2)), Rc::new(Cell::new(0)));
        send(character(1));
        let (seen, waits, rings) = (Rc::clone(&read), Rc::clone(&busy), Rc::clone(&ticks));
        open(move |mail| {
            if waits.get() > 0 {
                if waits.get() == 2 {
                    // While the first one waits, more comes, from this thread and from another.
                    send(character(2));
                    std::thread::spawn(move || (3..=50).for_each(|unit| send(character(unit))));
                }
                waits.set(waits.get() - 1);
                return Err(mail);
            }
            match mail {
                Mail::Input(Input::Character(unit)) => seen.borrow_mut().push(unit),
                Mail::Timer(Timer::Tick) => rings.set(rings.get() + 1),
                _ => {}
            }
            Ok(())
        });
        ring(Timer::Tick, Duration::from_millis(1));
        let wait_for = |count| {
            while read.borrow().len() < count || ticks.get() == 0 {
                let mut message = MSG::default();
                // SAFETY: the message outlives each call.
                unsafe {
                    GetMessageW(&raw mut message, std::ptr::null_mut(), 0, 0);
                    DispatchMessageW(&raw const message);
                }
            }
        };
        wait_for(50);
        // One alone, after all others were read.
        send(character(51));
        wait_for(51);
        assert!(read.borrow().iter().copied().eq(1..=51), "{read:?}");
        assert_eq!(ticks.get(), 1, "a timer rings once");
    }
}
