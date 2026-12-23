// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Fields for text. In other programs the menu "Edit" gives them Command+V and the like. Kudari has
//! no menu bar of its own, so its fields know those keys themselves.

use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, Sel};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSControl, NSEvent, NSEventModifierFlags, NSResponder, NSSearchField, NSTextField, NSView,
};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};

/// What Command with a letter does in a field.
fn command(letter: &str, held: NSEventModifierFlags) -> Option<Sel> {
    let keys = NSEventModifierFlags::Command
        | NSEventModifierFlags::Shift
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Control;
    let held = held & keys;
    let redo = NSEventModifierFlags::Command | NSEventModifierFlags::Shift;
    Some(match letter.to_lowercase().as_str() {
        "z" if held == redo => sel!(redo:),
        _ if held != NSEventModifierFlags::Command => return None,
        "x" => sel!(cut:),
        "c" => sel!(copy:),
        "v" => sel!(paste:),
        "a" => sel!(selectAll:),
        "z" => sel!(undo:),
        _ => return None,
    })
}

/// Whether Command with this key does something in a field.
pub fn does(event: &NSEvent) -> bool {
    let letter = event
        .charactersIgnoringModifiers()
        .map_or_default(|text| text.to_string());
    command(&letter, event.modifierFlags()).is_some()
}

/// Does what a key stands for in `field`, if it has the keyboard.
fn edits(field: &NSControl, event: &NSEvent) -> bool {
    field.currentEditor().is_some() && edit(event, field.mtm())
}

/// The same for whatever text has the keyboard.
pub fn edit(event: &NSEvent, mtm: MainThreadMarker) -> bool {
    let letter = event
        .charactersIgnoringModifiers()
        .map_or_default(|text| text.to_string());
    let Some(command) = command(&letter, event.modifierFlags()) else {
        return false;
    };
    // SAFETY: these take any sender, and go to what has the keyboard.
    unsafe { NSApplication::sharedApplication(mtm).sendAction_to_from(command, None, None) }
}

define_class!(
    // SAFETY: `NSTextField` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSTextField, NSControl, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    pub struct Field;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Field {}

    impl Field {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the method of `NSView` with its type.
            edits(self, event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl Field {
    /// A field for one line, with `text` in it.
    pub fn new(mtm: MainThreadMarker, frame: NSRect, text: &str) -> Retained<Self> {
        let field = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSTextField`.
        let field: Retained<Self> = unsafe { msg_send![super(field), initWithFrame: frame] };
        field.setUsesSingleLineMode(true);
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
        }
        field.setStringValue(&NSString::from_str(text));
        field
    }
}

define_class!(
    // SAFETY: `NSSearchField` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSSearchField, NSTextField, NSControl, NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    pub struct SearchField;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for SearchField {}

    impl SearchField {
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> bool {
            // SAFETY: the method of `NSView` with its type.
            edits(self, event) || unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

impl SearchField {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let field = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSSearchField`.
        unsafe { msg_send![super(field), initWithFrame: frame] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_with_a_letter_edits_the_text() {
        let held = NSEventModifierFlags::Command;
        assert_eq!(command("v", held), Some(sel!(paste:)));
        // Caps Lock changes nothing.
        assert_eq!(command("V", held | NSEventModifierFlags::CapsLock), Some(sel!(paste:)));
        assert_eq!(command("z", held), Some(sel!(undo:)));
        assert_eq!(command("Z", held | NSEventModifierFlags::Shift), Some(sel!(redo:)));
        // Other keys are for the shortcuts of Kudari.
        assert_eq!(command("v", held | NSEventModifierFlags::Control), None);
        assert_eq!(command("v", NSEventModifierFlags::empty()), None);
        assert_eq!(command("t", held), None);
    }
}
