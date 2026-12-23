// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Tells over the terminals why a shell did not start, with a button for another try.

use std::cell::OnceCell;

use kudari_core::i18n::tr;
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSButton, NSColor, NSEvent, NSFont, NSRectFill, NSResponder, NSStackView,
    NSTextAlignment, NSTextField, NSUserInterfaceLayoutOrientation, NSView,
};
use objc2_foundation::{MainThreadMarker, NSRect, NSString};

use crate::post::{self, Mail};

/// The lines of the text are not longer than this.
const WIDEST: f64 = 420.0;

define_class!(
    // SAFETY: `NSView` has no rules for its subclasses that this one breaks, and it has no `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OnceCell<Retained<NSTextField>>]
    pub struct Failed;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Failed {}

    impl Failed {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            NSColor::windowBackgroundColor().setFill();
            NSRectFill(self.bounds());
        }

        /// A click is not for the terminal below.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _: &NSEvent) {}

        #[unsafe(method(again:))]
        fn again(&self, _: &NSButton) {
            post::send(Mail::Again);
        }
    }
);

impl Failed {
    /// It fills `area` of the view it goes into, and is hidden at first.
    pub fn new(mtm: MainThreadMarker, area: NSRect) -> Retained<Self> {
        let failed = Self::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: the initializer of `NSView`.
        let failed: Retained<Self> = unsafe { msg_send![super(failed), initWithFrame: area] };
        failed.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        failed.setHidden(true);

        let title = NSString::from_str(&tr("@info", "The shell could not start."));
        let title = NSTextField::labelWithString(&title, mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(NSFont::systemFontSize() + 2.0)));
        let reason = NSTextField::wrappingLabelWithString(&NSString::new(), mtm);
        reason.setAlignment(NSTextAlignment::Center);
        reason.setPreferredMaxLayoutWidth(WIDEST);
        let again = NSString::from_str(&tr("@action:button", "Try Again"));
        // SAFETY: the view has its button and the method, and the method takes the button.
        let again = unsafe { NSButton::buttonWithTitle_target_action(&again, Some(&failed), Some(sel!(again:)), mtm) };
        // The keyboard stays with the terminals.
        again.setRefusesFirstResponder(true);

        let stack = NSStackView::new(mtm);
        stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        stack.setSpacing(12.0);
        stack.addArrangedSubview(&title);
        stack.addArrangedSubview(&reason);
        stack.addArrangedSubview(&again);
        stack.setTranslatesAutoresizingMaskIntoConstraints(false);
        failed.addSubview(&stack);
        let middle = stack.centerXAnchor().constraintEqualToAnchor(&failed.centerXAnchor());
        middle.setActive(true);
        let middle = stack.centerYAnchor().constraintEqualToAnchor(&failed.centerYAnchor());
        middle.setActive(true);
        let width = reason.widthAnchor().constraintLessThanOrEqualToConstant(WIDEST);
        width.setActive(true);
        let _ = failed.ivars().set(reason);
        failed
    }

    /// Shows why the shell of the active terminal did not start, or nothing. Gives what is new to say.
    pub fn show(&self, reason: Option<&str>) -> Option<String> {
        let told = !self.isHidden();
        if let Some((label, reason)) = self.ivars().get().zip(reason) {
            label.setStringValue(&NSString::from_str(reason));
        }
        self.setHidden(reason.is_none());
        let reason = reason.filter(|_| !told)?;
        Some(format!("{}\n{reason}", tr("@info", "The shell could not start.")))
    }
}

/// The notice on the main thread, for `stage.rs`.
#[cfg(test)]
#[allow(dead_code)]
pub mod stage {
    use std::error::Error;

    use objc2_foundation::{NSPoint, NSSize};

    use super::*;
    use crate::testing::picture;

    pub fn run(mtm: MainThreadMarker) -> Result<(), Box<dyn Error>> {
        let area = NSRect::new(NSPoint::ZERO, NSSize::new(700.0, 300.0));
        let failed = Failed::new(mtm, area);
        assert!(failed.isHidden());
        let reason = "/usr/local/bin/fish: No such file or directory";
        assert!(failed.show(Some(reason)).is_some_and(|said| said.ends_with(reason)));
        assert_eq!(failed.show(Some(reason)), None, "it is said once");
        failed.layoutSubtreeIfNeeded();
        assert!(!failed.isHidden());
        picture(&failed, "failed")?;
        // All of it is in the middle, and nothing reaches out.
        for stack in failed.subviews() {
            let NSRect { origin, size } = stack.frame();
            assert!(
                (origin.x * 2.0 + size.width - area.size.width).abs() < 2.0,
                "{origin:?} {size:?}"
            );
            assert!(origin.y > 0.0 && size.height > 60.0, "{origin:?} {size:?}");
        }
        assert_eq!(failed.show(None), None);
        assert!(failed.isHidden());
        Ok(())
    }
}
