// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core as alerts of macOS, as sheets that come down from the top of the
//! window.

use std::cell::{OnceCell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;
use kudari_core::dialogs::{Dialog, Welcome, import_switch};
use kudari_core::i18n::tr;
use kudari_core::menus;
use kudari_core::preferences::TOGGLE;
use kudari_core::sessions::TerminalId;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSButton, NSColor, NSColorWell, NSColorWellStyle, NSControlStateValueOff,
    NSControlStateValueOn, NSControlTextEditingDelegate, NSEvent, NSEventMask, NSLayoutAttribute, NSModalResponse,
    NSStackView, NSTextField, NSTextFieldDelegate, NSUserInterfaceLayoutOrientation, NSView, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSPoint, NSRect, NSSize, NSString};

use crate::fields::Field;
use crate::keys;
use crate::look::{self, hex};
use crate::post::{self, Mail};

/// How wide the fields of a dialog are.
const WIDTH: f64 = 260.0;
/// How high a line of them is.
const LINE: f64 = 24.0;

fn text(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// A dialog that shows.
pub struct Shown {
    /// The one that its answer names.
    pub number: u64,
    /// Whether it asks for the access of an AI agent.
    pub about_agent: bool,
    alert: Retained<NSAlert>,
    /// It tells what the lines that the user typed take; the field does not keep it.
    _watcher: Option<Retained<Watcher>>,
    chooser: Option<Retained<Chooser>>,
    /// What looks at the keys before the controls, for a shortcut.
    monitor: Option<Retained<AnyObject>>,
}

impl Shown {
    /// Takes the dialog away without an answer.
    pub fn close(self, window: &NSWindow) {
        // Its handler still tells of an end, with a number that no longer shows.
        window.endSheet(&self.alert.window());
    }

    /// Whether the next keys become the shortcut.
    pub fn records(&self) -> bool {
        let chooser = self.chooser.as_ref();
        chooser.is_some_and(|chooser| chooser.ivars().welcome.borrow().records)
    }

    /// Takes a shortcut that did not come as keys, as it is the one that Kudari has already.
    pub fn recorded(&self, sequence: String) {
        if let Some(chooser) = &self.chooser {
            chooser.recorded(sequence);
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Some(monitor) = &self.monitor {
            // SAFETY: AppKit gave it as a monitor, and nobody removed it.
            unsafe { NSEvent::removeMonitor(monitor) };
        }
    }
}

/// Shows `dialog` above `window`. The answer comes once as [`Mail::Answer`] with `number`.
pub fn show(dialog: &Dialog, number: u64, window: &NSWindow) -> Shown {
    let (mut shown, taken) = build(dialog, number, window.mtm());
    if let Some(chooser) = shown.chooser.clone() {
        let looks = RcBlock::new(move |event: NonNull<NSEvent>| {
            // SAFETY: AppKit passes an event that lives while the block runs.
            let takes = chooser.pressed(unsafe { event.as_ref() });
            if takes { std::ptr::null_mut() } else { event.as_ptr() }
        });
        // Before the controls, as the shortcut may be one of theirs.
        // SAFETY: the block gives the event itself, or none.
        shown.monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &looks) };
    }
    let accepts = dialog.accept().is_some();
    let answered = RcBlock::new(move |response: NSModalResponse| {
        let answer = (accepts && response == NSAlertFirstButtonReturn).then(&taken);
        post::send(Mail::Answer(number, answer));
    });
    shown
        .alert
        .beginSheetModalForWindow_completionHandler(window, Some(&answered));
    shown
}

/// The dialog before it shows, and what it has once the user accepts it.
fn build(dialog: &Dialog, number: u64, mtm: MainThreadMarker) -> (Shown, Box<dyn Fn() -> Dialog>) {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&text(&dialog.title()));
    let about = dialog.text();
    if !about.is_empty() {
        alert.setInformativeText(&text(&about));
    }
    let accept = dialog.accept();
    let confirm = accept.as_ref().map(|(label, ends)| {
        let button = alert.addButtonWithTitle(&text(label));
        // In red, where something ends with it.
        button.setHasDestructiveAction(*ends);
        button
    });
    let cancel = alert.addButtonWithTitle(&text(&dialog.cancel()));
    // macOS gives Return to the first button. Escape leaves all as it is.
    cancel.setKeyEquivalent(&text("\u{1b}"));
    if !dialog.takes_return() {
        // The key may have been for the terminal, as the question comes on its own.
        if let Some(confirm) = &confirm {
            confirm.setKeyEquivalent(&text(""));
        }
        cancel.setKeyEquivalent(&text("\r"));
        // The space bar presses the button that has the keyboard, where macOS lets them have it.
        alert.window().setInitialFirstResponder(Some(&cancel));
    }

    let mut watcher = None;
    let mut chooser = None;
    // What the dialog has once the user accepts.
    let taken: Box<dyn Fn() -> Dialog> = match dialog.clone() {
        Dialog::Rename(session, title) => {
            let field = Field::new(mtm, NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, LINE)), &title);
            alert.setAccessoryView(Some(&field));
            alert.window().setInitialFirstResponder(Some(&field));
            Box::new(move || {
                let mut dialog = Dialog::Rename(session, String::new());
                dialog.typed(&field.stringValue().to_string());
                dialog
            })
        }
        Dialog::History(terminal, lines) => {
            let both = NSView::initWithFrame(
                NSView::alloc(mtm),
                NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, 2.0 * LINE)),
            );
            let above = NSRect::new(NSPoint::new(0.0, LINE), NSSize::new(WIDTH, LINE));
            let field = Field::new(mtm, above, &lines.to_string());
            let memory = NSTextField::labelWithString(&text(&Dialog::memory(terminal, lines)), mtm);
            memory.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(WIDTH, LINE)));
            memory.setTextColor(Some(&NSColor::secondaryLabelColor()));
            both.addSubview(&field);
            both.addSubview(&memory);
            let watches = Watcher::new(mtm, terminal, memory);
            // SAFETY: the watcher lives as long as the dialog, in `Shown`.
            unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*watches))) };
            watcher = Some(watches);
            alert.setAccessoryView(Some(&both));
            alert.window().setInitialFirstResponder(Some(&field));
            Box::new(move || {
                let mut dialog = Dialog::History(terminal, 0);
                dialog.typed(&field.stringValue().to_string());
                dialog
            })
        }
        Dialog::TabColor(session, color) => {
            let well = NSColorWell::colorWellWithStyle(NSColorWellStyle::Expanded, mtm);
            well.setColor(&look::color(&color).unwrap_or_else(NSColor::controlAccentColor));
            well.setFrameSize(NSSize::new(WIDTH / 2.0, LINE));
            alert.setAccessoryView(Some(&well));
            Box::new(move || Dialog::TabColor(session, hex(&well.color()).unwrap_or_else(|| color.clone())))
        }
        Dialog::Welcome(welcome) => {
            let chooses = Chooser::new(mtm, welcome);
            alert.setAccessoryView(Some(&chooses.view()));
            chooser = Some(chooses.clone());
            Box::new(move || Dialog::Welcome(chooses.ivars().welcome.borrow().clone()))
        }
        dialog => Box::new(move || dialog.clone()),
    };
    alert.layout();
    let shown = Shown {
        number,
        about_agent: matches!(dialog, Dialog::Agent { .. }),
        alert,
        _watcher: watcher,
        chooser,
        monitor: None,
    };
    (shown, taken)
}

pub struct Watched {
    terminal: TerminalId,
    memory: Retained<NSTextField>,
}

define_class!(
    /// Tells below the field for the lines what they take, as the user types.
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Watched]
    struct Watcher;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Watcher {}

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSControlTextEditingDelegate for Watcher {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let Some(field) = notification
                .object()
                .and_then(|object| object.downcast::<NSTextField>().ok())
            else {
                return;
            };
            let Watched { terminal, memory } = self.ivars();
            let mut dialog = Dialog::History(*terminal, 0);
            dialog.typed(&field.stringValue().to_string());
            if let Dialog::History(_, lines) = dialog {
                memory.setStringValue(&text(&Dialog::memory(*terminal, lines)));
            }
        }
    }

    // SAFETY: nothing of it has rules beyond those above.
    unsafe impl NSTextFieldDelegate for Watcher {}
);

impl Watcher {
    fn new(mtm: MainThreadMarker, terminal: TerminalId, memory: Retained<NSTextField>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Watched { terminal, memory });
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Default)]
pub struct Chosen {
    welcome: RefCell<Welcome>,
    /// The button with the shortcut.
    keys: OnceCell<Retained<NSButton>>,
}

define_class!(
    /// Takes what the user chooses at the first start.
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Chosen]
    struct Chooser;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Chooser {}

    impl Chooser {
        #[unsafe(method(record:))]
        fn record(&self, _: &NSButton) {
            {
                let mut welcome = self.ivars().welcome.borrow_mut();
                welcome.records = !welcome.records;
            }
            self.show();
        }

        #[unsafe(method(autostart:))]
        fn autostart(&self, button: &NSButton) {
            self.ivars().welcome.borrow_mut().autostart = Some(button.state() == NSControlStateValueOn);
        }

        #[unsafe(method(import:))]
        fn import(&self, button: &NSButton) {
            self.ivars().welcome.borrow_mut().import = Some(button.state() == NSControlStateValueOn);
        }
    }
);

impl Chooser {
    fn new(mtm: MainThreadMarker, welcome: Welcome) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Chosen {
            welcome: RefCell::new(welcome),
            keys: OnceCell::new(),
        });
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    /// The controls for what there is to choose, below each other.
    fn view(&self) -> Retained<NSView> {
        let mtm = self.mtm();
        let all = NSStackView::new(mtm);
        all.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        all.setAlignment(NSLayoutAttribute::Leading);
        let note = |words: &str, color: &NSColor| {
            let note = NSTextField::wrappingLabelWithString(&text(words), mtm);
            note.setTextColor(Some(color));
            note.setPreferredMaxLayoutWidth(WIDTH);
            all.addArrangedSubview(&note);
        };
        let switch = |words: &str, on: bool, action: Sel| {
            // SAFETY: the dialog has the target, and the method takes the button.
            let switch =
                unsafe { NSButton::checkboxWithTitle_target_action(&text(words), Some(self), Some(action), mtm) };
            switch.setState(if on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            all.addArrangedSubview(&switch);
        };
        let welcome = self.ivars().welcome.borrow().clone();
        if welcome.shortcut.is_some() {
            let words = menus::action_text(TOGGLE).unwrap_or_default();
            let row = NSStackView::new(mtm);
            row.addArrangedSubview(&NSTextField::labelWithString(&text(&words), mtm));
            // SAFETY: as above.
            let keys =
                unsafe { NSButton::buttonWithTitle_target_action(&text(""), Some(self), Some(sel!(record:)), mtm) };
            row.addArrangedSubview(&keys);
            all.addArrangedSubview(&row);
            let _ = self.ivars().keys.set(keys);
            self.show();
        }
        if let Some(refused) = &welcome.refused {
            note(refused, &NSColor::systemRedColor());
        }
        if let Some(on) = welcome.autostart {
            switch(
                &tr("@option:check", "Start Kudari when you log in"),
                on,
                sel!(autostart:),
            );
        }
        if let Some(on) = welcome.import {
            let (title, about) = import_switch();
            switch(&title, on, sel!(import:));
            note(&about, &NSColor::secondaryLabelColor());
        }
        // The alert takes the size that the view has.
        all.setFrameSize(all.fittingSize());
        all.into_super()
    }

    /// Shows the shortcut on its button, or that it waits for one.
    fn show(&self) {
        let Chosen { welcome, keys } = self.ivars();
        let welcome = welcome.borrow();
        let words = if welcome.records {
            tr("@action:button", "Press a shortcut…")
        } else {
            welcome.shortcut.as_deref().map_or_default(keys::symbols)
        };
        if let Some(keys) = keys.get() {
            keys.setTitle(&text(&words));
        }
    }

    fn recorded(&self, sequence: String) {
        self.ivars().welcome.borrow_mut().recorded(sequence);
        self.show();
    }

    /// Takes the keys of `event` as the shortcut, if it waits for one.
    fn pressed(&self, event: &NSEvent) -> bool {
        let records = self.ivars().welcome.borrow().records;
        if records && let Some(sequence) = keys::sequence(event) {
            self.recorded(sequence);
        }
        records
    }
}

/// The dialogs on the main thread, for `stage.rs`.
#[cfg(test)]
#[allow(dead_code)]
pub mod stage {
    use std::error::Error;

    use kudari_core::app::{Confirm, Question};
    use objc2_app_kit::{NSEventModifierFlags, NSEventType};

    use super::*;
    use crate::testing::picture;

    fn press(code: u16, letters: &str) -> Option<Retained<NSEvent>> {
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown,
            NSPoint::ZERO,
            NSEventModifierFlags::empty(),
            0.0,
            0,
            None,
            &text(letters),
            &text(letters),
            false,
            code,
        )
    }

    pub fn run(mtm: MainThreadMarker) -> Result<(), Box<dyn Error>> {
        let welcome = Welcome {
            shortcut: Some("F12".to_owned()),
            refused: Some("Another program has this shortcut.".to_owned()),
            autostart: Some(true),
            import: Some(true),
            ..Welcome::default()
        };
        let question = Question {
            id: 0,
            title: "Quit?".to_owned(),
            text: "A program still runs.".to_owned(),
            confirm: Confirm::Quit,
        };
        let agent = Dialog::Agent {
            agent: "a".to_owned(),
            question: "An AI agent wants access.".to_owned(),
        };
        for scheme in ["light", "dark"] {
            look::set_scheme(scheme, mtm);
            for (name, dialog) in [
                ("welcome", Dialog::Welcome(welcome.clone())),
                ("question", Dialog::Question(question.clone())),
                ("agent", agent.clone()),
                ("rename", Dialog::Rename(1, "build".to_owned())),
                ("history", Dialog::History(1, 10_000)),
                ("color", Dialog::TabColor(1, "#3daee9".to_owned())),
                ("about", Dialog::About),
            ] {
                let (shown, taken) = build(&dialog, 1, mtm);
                let content = shown.alert.window().contentView().ok_or("no content")?;
                picture(&content, &format!("dialog-{name}-{scheme}"))?;
                if let Some(extra) = shown.alert.accessoryView() {
                    let size = extra.frame().size;
                    assert!(size.width > 0.0 && size.height > 0.0, "{name}: {size:?}");
                }
                assert_eq!(taken(), dialog, "{name} is as it was");
            }
        }

        // Neither Return nor the space bar gives an agent access.
        let (shown, _) = build(&agent, 1, mtm);
        let buttons = shown.alert.buttons();
        assert_eq!(buttons.objectAtIndex(0).keyEquivalent().to_string(), "");
        assert_eq!(buttons.objectAtIndex(1).keyEquivalent().to_string(), "\r");

        // The keys after a click become the shortcut, and Escape leaves it.
        let (shown, taken) = build(&Dialog::Welcome(welcome), 1, mtm);
        let chooser = shown.chooser.as_ref().ok_or("nothing to choose")?;
        let button = chooser.ivars().keys.get().ok_or("no shortcut")?;
        let shortcut = || match taken() {
            Dialog::Welcome(welcome) => welcome.shortcut,
            _ => None,
        };
        let (f10, escape) = (
            press(0x6d, "\u{f70d}").ok_or("no key")?,
            press(0x35, "\u{1b}").ok_or("no key")?,
        );
        assert!(!chooser.pressed(&f10), "nothing waits for keys");
        // SAFETY: a click takes any sender.
        unsafe { button.performClick(None) };
        assert!(shown.records());
        assert!(chooser.pressed(&escape));
        assert_eq!(shortcut().as_deref(), Some("F12"));
        // SAFETY: as above.
        unsafe { button.performClick(None) };
        assert!(chooser.pressed(&f10));
        assert_eq!(shortcut().as_deref(), Some("F10"));
        assert_eq!(button.title().to_string(), "F10");
        assert!(!shown.records());
        Ok(())
    }
}
