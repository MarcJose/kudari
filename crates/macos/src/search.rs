// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search bar between the terminals and the tabs.

use std::cell::OnceCell;

use kudari_core::finder::{Finder, Switch};
use kudari_core::i18n::tr;
use kudari_core::surface::Way;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSAutoresizingMaskOptions, NSButton, NSButtonType, NSColor, NSControl,
    NSControlStateValueOff, NSControlStateValueOn, NSControlTextEditingDelegate, NSEventModifierFlags, NSRectFill,
    NSResponder, NSSearchField, NSSearchFieldDelegate, NSTextFieldDelegate, NSTextView, NSView,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSPoint, NSRect, NSSize, NSString};

use crate::bar::{self, BUTTON, GAP};
use crate::fields::SearchField;
use crate::post::{self, Mail};

/// How high the bar is.
pub const HEIGHT: f64 = 36.0;
/// How high its field is.
const FIELD: f64 = 24.0;

/// What the user does with the bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    Typed(String),
    Find(Way),
    Switch(Switch),
    Close,
}

struct Parts {
    field: Retained<SearchField>,
    switches: [(Switch, Retained<NSButton>); 3],
    previous: Retained<NSButton>,
    next: Retained<NSButton>,
    close: Retained<NSButton>,
}

#[derive(Default)]
pub struct Ivars(OnceCell<Parts>);

define_class!(
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Ivars]
    pub struct SearchBar;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for SearchBar {}

    impl SearchBar {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            let NSSize { width, height } = self.bounds().size;
            NSColor::windowBackgroundColor().setFill();
            NSRectFill(self.bounds());
            NSColor::separatorColor().setFill();
            NSRectFill(NSRect::new(NSPoint::new(0.0, height - 1.0), NSSize::new(width, 1.0)));
        }

        #[unsafe(method(pressed:))]
        fn pressed(&self, button: &NSButton) {
            let Some(parts) = self.ivars().0.get() else {
                return;
            };
            let switch = parts.switches.iter().find(|(_, known)| **known == *button);
            if let Some((switch, _)) = switch {
                wish(Wish::Switch(*switch));
            } else if *button == *parts.previous {
                wish(Wish::Find(Way::Backwards));
            } else if *button == *parts.next {
                wish(Wish::Find(Way::Forwards));
            } else if *button == *parts.close {
                wish(Wish::Close);
            }
        }
    }

    // SAFETY: the methods have the types of the protocol.
    unsafe impl NSControlTextEditingDelegate for SearchBar {
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, _: &NSNotification) {
            self.typed();
        }

        /// Return and Escape, which a field for searches has other uses for.
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> Bool {
            if command == sel!(insertNewline:) {
                let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
                let back = event.is_some_and(|event| event.modifierFlags().contains(NSEventModifierFlags::Shift));
                wish(Wish::Find(if back { Way::Backwards } else { Way::Forwards }));
            } else if command == sel!(cancelOperation:) {
                wish(Wish::Close);
            } else {
                return Bool::NO;
            }
            Bool::YES
        }
    }

    // SAFETY: nothing of it has rules beyond those above.
    unsafe impl NSTextFieldDelegate for SearchBar {}

    // SAFETY: the method has the type of the protocol.
    unsafe impl NSSearchFieldDelegate for SearchBar {
        /// The cross in the field took the text away.
        #[unsafe(method(searchFieldDidEndSearching:))]
        fn ended(&self, _: &NSSearchField) {
            self.typed();
        }
    }
);

fn wish(wish: Wish) {
    post::send(Mail::Search(wish));
}

impl SearchBar {
    /// The bar for a window that is `width` wide, above that with the tabs, and hidden at first.
    pub fn new(mtm: MainThreadMarker, width: f64) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::new(0.0, bar::HEIGHT), NSSize::new(width, HEIGHT));
        let bar = Self::alloc(mtm).set_ivars(Ivars::default());
        // SAFETY: the initializer of `NSView`.
        let bar: Retained<Self> = unsafe { msg_send![super(bar), initWithFrame: frame] };
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        bar.setHidden(true);

        let right = |place: f64| width - GAP - BUTTON * place;
        let button = |symbol, hint: String, place| bar::button(&bar, symbol, &hint, right(place), true);
        let switches = [
            (
                Switch::Case,
                button("textformat", tr("@option:check", "Match Case"), 6.0),
            ),
            (
                Switch::Expression,
                button("asterisk", tr("@option:check", "Regular Expression"), 5.0),
            ),
            (
                Switch::Highlight,
                button("highlighter", tr("@option:check", "Highlight All Matches"), 4.0),
            ),
        ];
        for (_, button) in &switches {
            button.setButtonType(NSButtonType::PushOnPushOff);
        }

        let space = NSRect::new(
            NSPoint::new(GAP * 2.0, (HEIGHT - FIELD) / 2.0),
            NSSize::new(right(6.0) - GAP * 4.0, FIELD),
        );
        let field = SearchField::new(mtm, space);
        field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let find = NSString::from_str(&tr("@info:placeholder", "Find…"));
        field.setPlaceholderString(Some(&find));
        // The placeholder goes with the first letter, and the name stays.
        field.setAccessibilityLabel(Some(&find));
        // SAFETY: the bar has the field, and so lives as long.
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*bar))) };
        bar.addSubview(&field);
        let parts = Parts {
            field,
            switches,
            previous: button("chevron.up", tr("@info:tooltip", "Find Previous"), 3.0),
            next: button("chevron.down", tr("@info:tooltip", "Find Next"), 2.0),
            close: button("xmark", tr("@info:tooltip", "Close Search"), 1.0),
        };
        let _ = bar.ivars().0.set(parts);
        bar
    }

    fn typed(&self) {
        if let Some(parts) = self.ivars().0.get() {
            wish(Wish::Typed(parts.field.stringValue().to_string()));
        }
    }

    /// Shows a search, or no more.
    pub fn show(&self, finder: Option<&Finder>) {
        self.setHidden(finder.is_none());
        let Some((parts, finder)) = self.ivars().0.get().zip(finder) else {
            return;
        };
        for (switch, button) in &parts.switches {
            button.setState(if finder.is_on(*switch) {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
        }
        // A new search begins without the text of the last one.
        if finder.text.is_empty() && !self.has_keys() {
            parts.field.setStringValue(&NSString::new());
        }
        let ink = if finder.failed {
            NSColor::systemRedColor()
        } else {
            NSColor::controlTextColor()
        };
        parts.field.setTextColor(Some(&ink));
    }

    /// Gives the field the keyboard, with its text selected.
    pub fn focus(&self) {
        if let Some(parts) = self.ivars().0.get() {
            // SAFETY: it needs no sender.
            unsafe { parts.field.selectText(None) };
        }
    }

    /// Whether the field has the keyboard.
    pub fn has_keys(&self) -> bool {
        let parts = self.ivars().0.get();
        parts.is_some_and(|parts| parts.field.currentEditor().is_some())
    }
}
