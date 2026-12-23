// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The lower edge of the window, which changes its height as with other windows. This one has no edges
//! from macOS, as it has no frame.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSCursor, NSEvent, NSResponder, NSVerticalDirections, NSView, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use crate::post::{self, Mail};

/// As much as the bar leaves free below its buttons.
const THICK: f64 = 4.0;

/// What the user does with the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// They drag it to this height on the screen, which macOS counts from below.
    At(f64),
    Gone,
}

define_class!(
    /// The strip at the edge, which shows nothing.
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<Option<f64>>]
    pub struct Grip;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Grip {}

    impl Grip {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            let cursor = NSCursor::rowResizeCursorInDirections(NSVerticalDirections::All);
            self.addCursorRect_cursor(self.bounds(), &cursor);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _: &NSEvent) {
            // The edge stays as far from the mouse as it is now.
            let edge = self.window().map(|window: Retained<NSWindow>| window.frame().origin.y);
            self.ivars().set(edge.map(|edge| edge - NSEvent::mouseLocation().y));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, _: &NSEvent) {
            if let Some(below) = self.ivars().get() {
                post::send(Mail::Edge(Hold::At(NSEvent::mouseLocation().y + below)));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _: &NSEvent) {
            if self.ivars().take().is_some() {
                post::send(Mail::Edge(Hold::Gone));
            }
        }
    }
);

impl Grip {
    /// The strip for the lower edge of a window that is `width` wide.
    pub fn new(mtm: MainThreadMarker, width: f64) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(width, THICK));
        let grip = Self::alloc(mtm).set_ivars(Cell::default());
        // SAFETY: the initializer of `NSView`.
        let grip: Retained<Self> = unsafe { msg_send![super(grip), initWithFrame: frame] };
        grip.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        grip
    }
}
