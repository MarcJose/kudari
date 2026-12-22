// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the dialogs of the core as alerts of macOS, as sheets that come down from the top of the
//! window.

use block2::RcBlock;
use kudari_core::colors::parse_color;
use kudari_core::dialogs::Dialog;
use kudari_core::sessions::TerminalId;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSColor, NSColorSpace, NSColorWell, NSColorWellStyle,
    NSControlTextEditingDelegate, NSModalResponse, NSTextField, NSTextFieldDelegate, NSView, NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSPoint, NSRect, NSSize, NSString};

/// How wide the fields of a dialog are.
const WIDTH: f64 = 260.0;
/// How high a line of them is.
const LINE: f64 = 24.0;

fn text(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}

/// A dialog that shows.
pub struct Shown {
    _alert: Retained<NSAlert>,
    /// It tells what the lines that the user typed take; the field does not keep it.
    _watcher: Option<Retained<Watcher>>,
}

/// Shows `dialog` above `window`. `then` hears the answer once: the dialog with what the user put
/// in, or nothing if they did not accept.
pub fn show(dialog: &Dialog, window: &NSWindow, then: impl Fn(Option<Dialog>) + 'static) -> Shown {
    let mtm = window.mtm();
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&text(&dialog.title()));
    let about = dialog.text();
    if !about.is_empty() && !matches!(dialog, Dialog::Welcome(_)) {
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
    }

    let mut watcher = None;
    // What the dialog has once the user accepts.
    let taken: Box<dyn Fn() -> Dialog> = match dialog.clone() {
        Dialog::Rename(session, title) => {
            let field = NSTextField::textFieldWithString(&text(&title), mtm);
            field.setFrameSize(NSSize::new(WIDTH, LINE));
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
            let field = NSTextField::textFieldWithString(&text(&lines.to_string()), mtm);
            field.setFrame(NSRect::new(NSPoint::new(0.0, LINE), NSSize::new(WIDTH, LINE)));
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
            well.setColor(&parse_color(&color).map_or_else(NSColor::controlAccentColor, |rgb| {
                let part = |value: u8| f64::from(value) / 255.0;
                NSColor::colorWithSRGBRed_green_blue_alpha(part(rgb.r), part(rgb.g), part(rgb.b), 1.0)
            }));
            well.setFrameSize(NSSize::new(WIDTH / 2.0, LINE));
            alert.setAccessoryView(Some(&well));
            Box::new(move || Dialog::TabColor(session, hex(&well.color()).unwrap_or_else(|| color.clone())))
        }
        dialog => Box::new(move || dialog.clone()),
    };
    let accepts = confirm.is_some();
    let answered = RcBlock::new(move |response: NSModalResponse| {
        then((accepts && response == NSAlertFirstButtonReturn).then(&taken));
    });
    alert.layout();
    alert.beginSheetModalForWindow_completionHandler(window, Some(&answered));
    Shown {
        _alert: alert,
        _watcher: watcher,
    }
}

/// A color as the settings write it, `#rrggbb` in sRGB.
fn hex(color: &NSColor) -> Option<String> {
    let color = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some(hex_of(
        color.redComponent(),
        color.greenComponent(),
        color.blueComponent(),
    ))
}

fn hex_of(red: f64, green: f64, blue: f64) -> String {
    let byte = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_written_as_the_settings_have_it() {
        assert_eq!(hex_of(1.0, 0.5, 0.0), "#ff8000");
        assert_eq!(hex_of(0.0, 0.0, 0.0), "#000000");
        // Colors beyond sRGB, as of a screen with more of them, stay at its edge.
        assert_eq!(hex_of(1.2, -0.1, 0.25), "#ff0040");
    }
}
