// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window of Kudari: it shows the view of the terminals, and does what the app leaves to it.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use kudari_core::app::Effect;
use kudari_core::runner::{Runner, listen};
use kudari_core::surface::Surface;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSWindow, NSWindowDelegate, NSWindowStyleMask};
use objc2_foundation::{MainThreadMarker, NSNotification, NSPoint, NSRect, NSSize, NSString};

use crate::post::{self, Mail, Wait};
use crate::services::{self, BOARD, Mac};
use crate::view::{TerminalView, Terminals};

/// The size of the window until it takes that of the settings.
const SIZE: NSSize = NSSize::new(900.0, 500.0);

thread_local! {
    /// The window, which lives on the main thread until Kudari ends.
    static KUDARI: OnceCell<Rc<Kudari>> = const { OnceCell::new() };
}

/// Runs `action` with the window, if it is there.
fn with(action: impl FnOnce(&Rc<Kudari>)) {
    let kudari = KUDARI.with(|cell| cell.get().cloned());
    if let Some(kudari) = kudari {
        action(&kudari);
    }
}

pub struct Kudari {
    window: Retained<NSWindow>,
    view: Retained<TerminalView>,
    terminals: Terminals,
    /// It tells the window that it got the keyboard or lost it, and that it should close.
    _delegate: Retained<Delegate>,
    /// How often the programs in the terminals are looked at, while a look waits.
    look: Cell<Option<Duration>>,
    /// When the terminals change by themselves next, while the window waits for that.
    tick: Cell<Option<Instant>>,
    /// The number of the latest wait: an older one that comes is no longer waited for.
    waits: Cell<u64>,
    /// What the app left to the window, which it does after what it does now.
    later: RefCell<Vec<Effect>>,
}

impl Kudari {
    /// Opens Kudari, once for the process.
    pub fn start(mtm: MainThreadMarker) {
        post::open(|mails| {
            with(|kudari| {
                for mail in mails {
                    kudari.read(mail);
                }
                kudari.react();
            });
        });
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        let runner = Runner::new(Mac::default());
        let frame = NSRect::new(NSPoint::ZERO, SIZE);
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable;
        // SAFETY: a window that AppKit does not release when it closes; Kudari keeps it.
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: Kudari keeps the window, as said above.
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("Kudari"));
        window.center();
        let view = TerminalView::new(mtm, frame);
        window.setContentView(Some(&view));
        let delegate = Delegate::new(mtm);
        window.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let terminals = Rc::new(RefCell::new(Surface::new(runner)));
        view.connect(terminals.clone());
        let kudari = Rc::new(Self {
            window,
            view,
            terminals,
            _delegate: delegate,
            look: Cell::default(),
            tick: Cell::default(),
            waits: Cell::default(),
            later: RefCell::default(),
        });
        KUDARI.with(|cell| {
            let _ = cell.set(kudari.clone());
        });
        kudari.terminals.borrow_mut().runner.start();
        kudari.react();
        // Until Kudari has a key from anywhere, it shows as it starts.
        Self::reopen();
    }

    /// Opens the window again, as for a click on Kudari in the Dock.
    pub fn reopen() {
        with(|kudari| {
            let open = kudari.terminals.borrow().runner.app().window_visible();
            if !open {
                kudari.terminals.borrow_mut().runner.toggle_window();
            }
            kudari.react();
        });
    }

    /// Writes what waits, as Kudari ends.
    pub fn ends() {
        services::flush_settings();
    }

    fn read(&self, mail: Mail) {
        let mut terminals = self.terminals.borrow_mut();
        match mail {
            Mail::Terminal(event) => terminals.runner.event(event),
            Mail::HintFiles(terminal, files) => terminals.hint_files(terminal, files),
            Mail::Copy(target, text, html) => services::copy(target, &text, html.as_deref()),
            Mail::Due(wait, number) if number == self.waits.get() || wait == Wait::Look => match wait {
                Wait::Look => {
                    self.look.set(None);
                    terminals.poll(Instant::now());
                }
                Wait::Tick => {
                    self.tick.set(None);
                    // The next frame does what is due.
                    self.view.setNeedsDisplay(true);
                }
            },
            Mail::Due(..) | Mail::React => {}
        }
    }

    /// The window got the keyboard or lost it.
    fn foreground(&self, active: bool) {
        {
            let mut terminals = self.terminals.borrow_mut();
            terminals.runner.front().focus.set(active);
            if active {
                terminals.runner.focus_is_back();
            }
            terminals.set_foreground(active);
            if !active {
                terminals.runner.focus_lost();
            }
        }
        self.react();
    }

    /// Does what the app left to the window, and shows what changed.
    fn react(&self) {
        // An effect can bring AppKit to tell something that leads here again.
        let Ok(mut terminals) = self.terminals.try_borrow_mut() else {
            post::send(Mail::React);
            return;
        };
        let effects = terminals.runner.front().effects.take();
        let left: Vec<Effect> = effects
            .into_iter()
            .filter_map(|effect| terminals.show(effect))
            .collect();
        drop(terminals);
        self.later.borrow_mut().extend(left);
        loop {
            let effects = self.later.take();
            if effects.is_empty() {
                break;
            }
            for effect in effects {
                self.effect(effect);
            }
            if let Ok(mut terminals) = self.terminals.try_borrow_mut() {
                let effects = terminals.runner.front().effects.take();
                let left = effects.into_iter().filter_map(|effect| terminals.show(effect));
                self.later.borrow_mut().extend(left);
            }
        }
        self.title();
        self.view.refresh();
        self.wind();
    }

    /// The title of the window is that of the tab in front.
    fn title(&self) {
        let terminals = self.terminals.borrow();
        let tabs = terminals.model().map_or_default(|model| model.tabs.as_slice());
        let title = tabs
            .iter()
            .find(|tab| tab.selected)
            .map_or("Kudari", |tab| tab.title.as_str());
        if self.window.title().to_string() != title {
            self.window.setTitle(&NSString::from_str(title));
        }
    }

    fn effect(&self, effect: Effect) {
        match effect {
            Effect::WindowVisible(true) => {
                self.window.makeKeyAndOrderFront(None);
                NSApplication::sharedApplication(self.view.mtm()).activate();
                self.terminals.borrow_mut().runner.after_show();
            }
            Effect::WindowVisible(false) => self.window.orderOut(None),
            Effect::Fullscreen(fullscreen) => {
                if self.window.styleMask().contains(NSWindowStyleMask::FullScreen) != fullscreen {
                    self.window.toggleFullScreen(None);
                }
            }
            Effect::Refocus => {
                self.window.makeKeyAndOrderFront(None);
                NSApplication::sharedApplication(self.view.mtm()).activate();
            }
            Effect::Focus(_) => {
                self.window.makeFirstResponder(Some(&self.view));
            }
            Effect::Quit => {
                Self::ends();
                NSApplication::sharedApplication(self.view.mtm()).terminate(None);
            }
            // The terminals did their part, and the parts after this one bring the rest.
            _ => {}
        }
    }

    /// Waits for the next look at the programs in the terminals, and for what is due next.
    fn wind(&self) {
        let (interval, due) = {
            let terminals = self.terminals.borrow();
            let due = terminals.next(Instant::now()).filter(|_| self.window.isVisible());
            (terminals.runner.poll_interval(), due)
        };
        if self.look.get().is_none() {
            self.look.set(Some(interval));
            post::later(interval, Wait::Look, 0);
        }
        if self.tick.get() == due {
            return;
        }
        self.tick.set(due);
        if let Some(due) = due {
            let number = self.waits.get() + 1;
            self.waits.set(number);
            post::later(due.saturating_duration_since(Instant::now()), Wait::Tick, number);
        }
    }
}

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Delegate {}

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowDidBecomeKey:))]
        fn window_did_become_key(&self, _: &NSNotification) {
            with(|kudari| kudari.foreground(true));
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, _: &NSNotification) {
            with(|kudari| kudari.foreground(false));
        }

        /// As with the keys for it: the window goes, and Kudari stays.
        #[unsafe(method(windowShouldClose:))]
        fn window_should_close(&self, _: &NSWindow) -> bool {
            with(|kudari| {
                kudari.terminals.borrow_mut().runner.toggle_window();
                kudari.react();
            });
            false
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}
