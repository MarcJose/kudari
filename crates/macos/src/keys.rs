// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keys of a Mac as the core names them. macOS tells the place of a key on the keyboard, which
//! is the same in every layout, and the text that the layout gives it.

use kudari_core::input::{Key, Modifiers};
use kudari_core::shortcuts;
use kudari_core::view::Physical;
use objc2_app_kit::{NSEvent, NSEventModifierFlags};

/// The keys that type no text, by their place, and whether they are on the keypad.
const NAMED: [(u16, Key, bool); 36] = [
    (0x24, Key::Return, false),
    (0x4c, Key::Enter, true),
    (0x30, Key::Tab, false),
    (0x33, Key::Backspace, false),
    (0x35, Key::Escape, false),
    (0x75, Key::Delete, false),
    // Where other keyboards have Insert.
    (0x72, Key::Insert, false),
    (0x47, Key::Clear, true),
    (0x73, Key::Home, false),
    (0x77, Key::End, false),
    (0x74, Key::PageUp, false),
    (0x79, Key::PageDown, false),
    (0x7b, Key::Left, false),
    (0x7c, Key::Right, false),
    (0x7d, Key::Down, false),
    (0x7e, Key::Up, false),
    (0x7a, Key::Function(1), false),
    (0x78, Key::Function(2), false),
    (0x63, Key::Function(3), false),
    (0x76, Key::Function(4), false),
    (0x60, Key::Function(5), false),
    (0x61, Key::Function(6), false),
    (0x62, Key::Function(7), false),
    (0x64, Key::Function(8), false),
    (0x65, Key::Function(9), false),
    (0x6d, Key::Function(10), false),
    (0x67, Key::Function(11), false),
    (0x6f, Key::Function(12), false),
    (0x69, Key::Function(13), false),
    (0x6b, Key::Function(14), false),
    (0x71, Key::Function(15), false),
    (0x6a, Key::Function(16), false),
    (0x40, Key::Function(17), false),
    (0x4f, Key::Function(18), false),
    (0x50, Key::Function(19), false),
    (0x5a, Key::Function(20), false),
];

/// The keys of the keypad that type a character.
const KEYPAD: [u16; 17] = [
    0x41, 0x43, 0x45, 0x4b, 0x4e, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5b, 0x5c, 0x4c,
];

/// The keys in the row of digits, from 1 to 9 and then 0.
const DIGITS: [u16; 10] = [0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1a, 0x1c, 0x19, 0x1d];

/// The modifiers that are held. Option is Alt, as on the keyboards of others, and Command is Meta.
pub fn modifiers(flags: NSEventModifierFlags) -> Modifiers {
    let mut held = Modifiers::NONE;
    for (flag, modifier) in [
        (NSEventModifierFlags::Shift, Modifiers::SHIFT),
        (NSEventModifierFlags::Control, Modifiers::CONTROL),
        (NSEventModifierFlags::Option, Modifiers::ALT),
        (NSEventModifierFlags::Command, Modifiers::META),
    ] {
        if flags.contains(flag) {
            held = held | modifier;
        }
    }
    held
}

/// The key at `code` that types `text` without the modifiers that change it, and whether it is on
/// the keypad.
pub fn key(code: u16, text: &str) -> (Key, bool) {
    if let Some((_, key, keypad)) = NAMED.iter().find(|(place, ..)| *place == code) {
        return (*key, *keypad);
    }
    let keypad = KEYPAD.contains(&code);
    let mut characters = text.chars();
    match (characters.next(), characters.next()) {
        (Some(character), None) if !character.is_control() => (Key::Character(character.to_ascii_uppercase()), keypad),
        _ => (Key::Other, keypad),
    }
}

/// The keys of `event` as the settings write a shortcut. Nothing for those that cannot be one.
pub fn sequence(event: &NSEvent) -> Option<String> {
    let text = event
        .charactersIgnoringModifiers()
        .map_or_default(|text| text.to_string());
    let (key, _) = key(event.keyCode(), &text);
    shortcuts::sequence(modifiers(event.modifierFlags()), key)
}

/// Whether the key at `code` is on the keypad.
pub fn is_keypad(code: u16) -> bool {
    KEYPAD.contains(&code) || NAMED.iter().any(|(place, _, keypad)| *place == code && *keypad)
}

/// The place of a key that types no text.
pub fn place(key: Key) -> Option<u16> {
    NAMED
        .iter()
        .find(|(_, named, _)| *named == key)
        .map(|(place, ..)| *place)
}

/// What the key at `code` is beyond the text it types, which is `base` without any modifier.
pub fn physical(code: u16, base: &str) -> Physical {
    let digit = DIGITS
        .iter()
        .position(|place| *place == code)
        .and_then(|index| u8::try_from((index + 1) % 10).ok());
    let mut characters = base.chars();
    let base = match (characters.next(), characters.next()) {
        (Some(character), None) if !character.is_control() => Some(character),
        _ => None,
    };
    Physical { digit, base }
}

/// The text of a key that types one: Option types characters on a Mac, as `@` with Option+L on a
/// German keyboard, and then counts as no modifier, as AltGr elsewhere.
pub fn typed(held: Modifiers, text: &str, without_option: &str) -> Modifiers {
    if held.contains(Modifiers::ALT) && !text.is_empty() && text != without_option {
        return held.without(Modifiers::ALT);
    }
    held
}

/// The text that a key types, as macOS gives it: with Control the control character of a letter.
/// The keys that type no text, as those for the cursor, send a character from a range that Unicode
/// keeps for private use instead, which is no text for a terminal.
pub fn text(text: &str) -> &str {
    let private = |character: char| ('\u{f700}'..='\u{f8ff}').contains(&character);
    if text.chars().any(private) {
        return "";
    }
    text
}

/// What a key types with the modifiers of a shortcut held. macOS forgets Shift then, as `9` for
/// Control+Shift+9, and a sign such as `(` is in what it types without the others.
pub fn signed<'a>(held: Modifiers, text: &'a str, unshifted: &'a str) -> &'a str {
    let shortcut = held.intersects(Modifiers::CONTROL | Modifiers::META) && held.contains(Modifiers::SHIFT);
    let sign = |text: &str| {
        text.chars()
            .all(|character| !character.is_alphanumeric() && !character.is_control())
    };
    if shortcut && !unshifted.is_empty() && sign(unshifted) && !text.chars().any(char::is_control) {
        return unshifted;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_that_takes_shift_stays_one_in_a_shortcut() {
        let held = Modifiers::CONTROL | Modifiers::SHIFT;
        assert_eq!(signed(held, "9", "("), "(");
        assert_eq!(signed(held, "\u{14}", "T"), "\u{14}", "a letter");
        assert_eq!(signed(held, "\u{1f}", "_"), "\u{1f}", "a control character");
        assert_eq!(signed(Modifiers::CONTROL, "9", "9"), "9");
        assert_eq!(signed(Modifiers::SHIFT, "(", "("), "(");
    }

    #[test]
    fn keys_without_text_have_names_by_their_place() {
        assert_eq!(key(0x24, "\r"), (Key::Return, false));
        assert_eq!(key(0x4c, "\u{3}"), (Key::Enter, true));
        assert_eq!(key(0x7e, "\u{f700}"), (Key::Up, false));
        assert_eq!(key(0x6f, "\u{f70f}"), (Key::Function(12), false));
        assert_eq!(key(0x33, "\u{7f}"), (Key::Backspace, false));
    }

    #[test]
    fn keys_with_text_are_what_they_type() {
        assert_eq!(key(0x00, "a"), (Key::Character('A'), false));
        // The place of A in QWERTY, which types Q in AZERTY.
        assert_eq!(key(0x00, "q"), (Key::Character('Q'), false));
        assert_eq!(key(0x2c, "-"), (Key::Character('-'), false));
        assert_eq!(key(0x45, "+"), (Key::Character('+'), true));
        assert_eq!(key(0x00, ""), (Key::Other, false));
    }

    #[test]
    fn a_key_without_text_has_its_place() {
        assert_eq!(place(Key::Function(12)), Some(0x6f));
        assert_eq!(place(Key::Enter), Some(0x4c));
        assert_eq!(place(Key::Character('A')), None);
        assert!(is_keypad(0x4c) && is_keypad(0x52) && !is_keypad(0x24));
    }

    #[test]
    fn the_row_of_digits_tells_its_numbers() {
        assert_eq!(physical(0x12, "&").digit, Some(1));
        assert_eq!(physical(0x1d, "0").digit, Some(0));
        assert_eq!(
            physical(0x00, "a"),
            Physical {
                digit: None,
                base: Some('a')
            }
        );
        assert_eq!(physical(0x7e, "\u{f700}").base, Some('\u{f700}'));
        assert_eq!(physical(0x24, "\r").base, None);
    }

    #[test]
    fn option_counts_as_alt_unless_it_types_another_character() {
        let flags = NSEventModifierFlags::Option | NSEventModifierFlags::Command | NSEventModifierFlags::CapsLock;
        assert_eq!(modifiers(flags), Modifiers::ALT | Modifiers::META);
        let held = Modifiers::ALT;
        assert_eq!(typed(held, "@", "l"), Modifiers::NONE, "Option+L on a German keyboard");
        assert_eq!(typed(held, "l", "l"), Modifiers::ALT);
        assert_eq!(typed(Modifiers::CONTROL, "\u{c}", "l"), Modifiers::CONTROL);
        assert_eq!(typed(held, "", "l"), Modifiers::ALT, "a dead key");
    }

    #[test]
    fn function_keys_type_nothing() {
        assert_eq!(text("\u{f704}"), "");
        assert_eq!(text("\u{3}"), "\u{3}", "Control+C");
        assert_eq!(text("ä"), "ä");
    }
}
