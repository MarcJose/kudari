// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The icon of Kudari in the menu bar, which macOS has in place of a tray: a click opens or closes
//! the window, and one with the right button or with Control opens the menu.

use kudari_core::i18n::tr_arg;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSEventMask, NSEventModifierFlags, NSEventType, NSImage, NSStatusBar, NSStatusItem,
    NSVariableStatusItemLength,
};
use objc2_foundation::{MainThreadMarker, NSString};

use crate::keys;
use crate::post::{self, Mail};

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Target;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(clicked:))]
        fn clicked(&self, _: Option<&AnyObject>) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            let menu = event.is_some_and(|event| {
                event.r#type() == NSEventType::RightMouseUp
                    || event.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            post::send(if menu { Mail::TrayMenu } else { Mail::Tray });
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

/// The icon, while it shows.
pub struct Tray {
    item: Retained<NSStatusItem>,
    /// It takes the clicks; the button does not keep it.
    _target: Retained<Target>,
}

impl Tray {
    /// Puts the icon into the menu bar.
    pub fn new(mtm: MainThreadMarker) -> Self {
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let target = Target::new(mtm);
        if let Some(button) = item.button(mtm) {
            // The symbol of macOS for a terminal, drawn in the colors of the menu bar.
            let name = NSString::from_str("terminal");
            let image =
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, Some(&NSString::from_str("Kudari")));
            if let Some(image) = &image {
                image.setTemplate(true);
            }
            button.setImage(image.as_deref());
            // SAFETY: the target lives as long as the icon, and the method takes the sender.
            unsafe {
                button.setTarget(Some(&target));
                button.setAction(Some(sel!(clicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        Self { item, _target: target }
    }

    /// The icon as macOS knows it, to open a menu below it.
    pub fn icon(&self) -> Retained<NSStatusItem> {
        self.item.clone()
    }

    /// The hint of the icon names the shortcut that opens the window, if there is one.
    pub fn set_shortcut(&self, shortcut: &str, mtm: MainThreadMarker) {
        let hint = hint(shortcut);
        if let Some(button) = self.item.button(mtm) {
            let text = NSString::from_str(&hint);
            button.setToolTip((!hint.is_empty()).then_some(&*text));
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

/// The hint for a shortcut, as for the trays of other desktops, without their markup.
fn hint(shortcut: &str) -> String {
    if shortcut.is_empty() {
        return String::new();
    }
    tr_arg(
        "@info",
        "<shortcut>%1</shortcut> shows the window",
        &keys::symbols(shortcut),
    )
    .replace("<shortcut>", "")
    .replace("</shortcut>", "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_names_the_shortcut_without_markup() {
        assert_eq!(hint("F12"), "F12 shows the window");
        assert_eq!(hint("Alt+Meta+K"), "⌥⌘K shows the window");
        assert_eq!(hint(""), "");
    }
}
