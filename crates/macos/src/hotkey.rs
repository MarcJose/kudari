// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The key that opens and closes the window from anywhere, as a hot key of Carbon: that needs no
//! permission for the accessibility of the Mac, as watching every key would.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;

use kudari_core::input::{Key, Modifiers};
use kudari_core::shortcuts;
use objc2_foundation::MainThreadMarker;

use crate::keys;
use crate::post::{self, Mail};

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EventHotKeyId {
    signature: u32,
    id: u32,
}

type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        count: u32,
        kinds: *const EventTypeSpec,
        data: *mut c_void,
        installed: *mut *mut c_void,
    ) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: EventHotKeyId,
        target: *mut c_void,
        options: u32,
        registered: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(registered: *mut c_void) -> i32;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *mut c_void;
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        code: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead: *mut u32,
        length: usize,
        actual: *mut usize,
        text: *mut u16,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(object: *const c_void);
}

/// The events of the keyboard, and among them that of a hot key.
const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
/// The hot keys of Kudari.
const SIGNATURE: u32 = u32::from_be_bytes(*b"Kdri");

/// The modifiers as Carbon names them.
const COMMAND: u32 = 1 << 8;
const SHIFT: u32 = 1 << 9;
const OPTION: u32 = 1 << 11;
const CONTROL: u32 = 1 << 12;

/// The letters, digits and the space bar by their place on an American keyboard, for a layout
/// that does not tell its keys.
const AMERICAN: [(char, u16); 37] = [
    ('A', 0x00),
    ('S', 0x01),
    ('D', 0x02),
    ('F', 0x03),
    ('H', 0x04),
    ('G', 0x05),
    ('Z', 0x06),
    ('X', 0x07),
    ('C', 0x08),
    ('V', 0x09),
    ('B', 0x0b),
    ('Q', 0x0c),
    ('W', 0x0d),
    ('E', 0x0e),
    ('R', 0x0f),
    ('Y', 0x10),
    ('T', 0x11),
    ('1', 0x12),
    ('2', 0x13),
    ('3', 0x14),
    ('4', 0x15),
    ('6', 0x16),
    ('5', 0x17),
    ('9', 0x19),
    ('7', 0x1a),
    ('8', 0x1c),
    ('0', 0x1d),
    ('O', 0x1f),
    ('U', 0x20),
    ('I', 0x22),
    ('P', 0x23),
    ('L', 0x25),
    ('J', 0x26),
    ('K', 0x28),
    ('N', 0x2d),
    ('M', 0x2e),
    (' ', 0x31),
];

thread_local! {
    /// The hot key that Carbon holds for Kudari, on the main thread.
    static REGISTERED: Cell<*mut c_void> = const { Cell::new(ptr::null_mut()) };
    /// Carbon tells Kudari of its hot keys.
    static LISTENS: Cell<bool> = const { Cell::new(false) };
}

/// Carbon calls it on the main thread when the hot key is pressed.
unsafe extern "C" fn pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
    post::send(Mail::Toggle);
    0
}

/// The place of the key that types `character` in the layout of the keyboard now, or on an American
/// keyboard where the layout does not tell.
fn place_of(character: char) -> Option<u16> {
    in_layout(character).or_else(|| {
        AMERICAN
            .iter()
            .find(|(key, _)| *key == character)
            .map(|(_, code)| *code)
    })
}

/// The place of the key that types `character` without a modifier in the layout now. Only the main
/// thread may ask macOS for the layout: elsewhere it ends the program.
fn in_layout(character: char) -> Option<u16> {
    MainThreadMarker::new()?;
    // SAFETY: a copy that is released below; it may be null.
    let source = unsafe { TISCopyCurrentKeyboardLayoutInputSource() };
    if source.is_null() {
        return None;
    }
    // SAFETY: a property of the source that lives, which belongs to it; null for a layout without it.
    let data = unsafe { TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) };
    let found = (!data.is_null()).then(|| {
        // SAFETY: the bytes of the data, which live as long as the source.
        let layout = unsafe { CFDataGetBytePtr(data) }.cast::<c_void>();
        // SAFETY: a plain query.
        let keyboard = u32::from(unsafe { LMGetKbdType() });
        (0..0x80u16).filter(|code| !keys::is_keypad(*code)).find(|&code| {
            let mut dead = 0;
            let mut text = [0u16; 4];
            let mut length = 0;
            // SAFETY: the layout lives, and the buffer holds as many units as it says.
            let status = unsafe {
                UCKeyTranslate(
                    layout,
                    code,
                    // Display: what the key shows, without dead keys.
                    3,
                    0,
                    keyboard,
                    1,
                    &raw mut dead,
                    text.len(),
                    &raw mut length,
                    text.as_mut_ptr(),
                )
            };
            let typed = text.get(..length).map_or_default(String::from_utf16_lossy);
            let mut characters = typed.chars().flat_map(char::to_uppercase);
            status == 0 && characters.next() == Some(character) && characters.next().is_none()
        })
    });
    // SAFETY: the copy from above.
    unsafe { CFRelease(source) };
    found.flatten()
}

/// The place and the modifiers of Carbon for a sequence of the settings, where it has a key that
/// Kudari knows the place of.
fn chord(sequence: &str) -> Option<(u32, u32)> {
    let (held, key) = shortcuts::parse(sequence)?;
    let code = match key {
        Key::Character(character) => place_of(character)?,
        key => keys::place(key)?,
    };
    let modifiers = [
        (Modifiers::META, COMMAND),
        (Modifiers::SHIFT, SHIFT),
        (Modifiers::ALT, OPTION),
        (Modifiers::CONTROL, CONTROL),
    ]
    .into_iter()
    .filter(|(modifier, _)| held.contains(*modifier))
    .fold(0, |all, (_, carbon)| all | carbon);
    Some((u32::from(code), modifiers))
}

/// Whether macOS takes `sequence` as a hot key at all: since macOS 15 none with Option alone or with
/// Shift, as those type characters.
pub fn supported(sequence: &str) -> bool {
    chord(sequence).is_some_and(|(_, modifiers)| modifiers & OPTION == 0 || modifiers & (COMMAND | CONTROL) != 0)
}

/// Makes `sequence` the hot key, in place of the one before. False where macOS refuses it: then
/// there is none.
pub fn register(sequence: &str) -> bool {
    listen();
    let before = REGISTERED.replace(ptr::null_mut());
    if !before.is_null() {
        // SAFETY: the hot key that Carbon gave, which is let go only here.
        unsafe { UnregisterEventHotKey(before) };
    }
    // None at all, as the user chose.
    if sequence.is_empty() {
        return true;
    }
    let Some((code, modifiers)) = chord(sequence).filter(|_| supported(sequence)) else {
        return false;
    };
    let mut registered = ptr::null_mut();
    let id = EventHotKeyId {
        signature: SIGNATURE,
        id: 1,
    };
    // SAFETY: the target of the application lives as long as Kudari; Carbon writes the result.
    let status =
        unsafe { RegisterEventHotKey(code, modifiers, id, GetApplicationEventTarget(), 0, &raw mut registered) };
    if status != 0 || registered.is_null() {
        return false;
    }
    REGISTERED.set(registered);
    true
}

/// Lets Carbon tell Kudari of its hot keys, once.
fn listen() {
    if LISTENS.replace(true) {
        return;
    }
    let kinds = [EventTypeSpec {
        class: KEYBOARD,
        kind: HOT_KEY_PRESSED,
    }];
    // SAFETY: a handler without data for the target of the application, for as long as Kudari runs.
    unsafe {
        InstallEventHandler(
            GetApplicationEventTarget(),
            pressed,
            1,
            kinds.as_ptr(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sequence_of_the_settings_is_a_key_and_modifiers_of_carbon() {
        assert_eq!(chord("F12"), Some((0x6f, 0)));
        assert_eq!(chord("Meta+Shift+F1"), Some((0x7a, COMMAND | SHIFT)));
        assert_eq!(chord("Ctrl+Alt+Down"), Some((0x7d, CONTROL | OPTION)));
        assert_eq!(chord("Ctrl+Space"), Some((0x31, CONTROL)));
        assert_eq!(chord("Ctrl+Nothing"), None);
    }

    #[test]
    fn a_letter_is_found_on_an_american_keyboard_off_the_main_thread() {
        // Tests run on threads of their own, which may not ask for the layout, and would end.
        assert_eq!(in_layout('T'), None);
        assert_eq!(place_of('T'), Some(0x11));
        assert_eq!(place_of('7'), Some(0x1a));
        assert_eq!(chord("Meta+T").map(|(code, _)| code), Some(0x11));
    }

    #[test]
    fn option_alone_or_with_shift_is_no_hot_key() {
        assert!(supported("F12"));
        assert!(supported("Ctrl+Alt+T"));
        assert!(supported("Meta+Alt+T"));
        assert!(!supported("Alt+T"));
        assert!(!supported("Alt+Shift+T"));
        assert!(!supported("Ctrl+Nothing"));
    }
}
