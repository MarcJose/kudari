// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keys of a Mac as the core names them. macOS tells the place of a key on the keyboard, which
//! is the same in every layout, and the text that the layout gives it.

use kudari_core::actions::Defaults;
use kudari_core::input::{Key, Modifiers};
use kudari_core::shortcuts;
use kudari_core::view::Physical;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSMenuItem};
use objc2_foundation::NSString;

use crate::services::DEFAULT_TOGGLE;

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

/// The shortcuts that Kudari has on a Mac instead of its usual ones, as in Terminal and iTerm2.
pub const SHORTCUTS: Defaults = &[
    ("toggle-window-state", &[DEFAULT_TOGGLE]),
    ("view-full-screen", &["Ctrl+Meta+F"]),
    ("file_quit", &["Meta+Q"]),
    ("options_configure", &["Meta+,"]),
    ("edit_copy", &["Meta+C"]),
    ("edit_paste", &["Meta+V"]),
    ("edit_find", &["Meta+F"]),
    ("edit_find_next", &["Meta+G"]),
    ("edit_find_prev", &["Shift+Meta+G"]),
    ("file_print", &["Meta+P"]),
    ("new-session", &["Meta+T"]),
    ("close-session", &["Shift+Meta+W"]),
    ("previous-session", &["Shift+Meta+Left"]),
    ("next-session", &["Shift+Meta+Right"]),
    ("close-active-terminal", &["Meta+W"]),
    ("split-left-right", &["Meta+D"]),
    ("split-top-bottom", &["Shift+Meta+D"]),
    ("switch-to-session-1", &["Meta+1"]),
    ("switch-to-session-2", &["Meta+2"]),
    ("switch-to-session-3", &["Meta+3"]),
    ("switch-to-session-4", &["Meta+4"]),
    ("switch-to-session-5", &["Meta+5"]),
    ("switch-to-session-6", &["Meta+6"]),
    ("switch-to-session-7", &["Meta+7"]),
    ("switch-to-session-8", &["Meta+8"]),
    ("switch-to-session-9", &["Meta+9"]),
    ("switch-to-session-10", &["Meta+0"]),
    ("clear-history-and-reset", &["Meta+K"]),
    ("enlarge-font", &["Meta++", "Meta+="]),
    ("shrink-font", &["Meta+-"]),
    ("reset-font-size", &["Alt+Meta+0"]),
];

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
/// German keyboard, and then counts as no modifier, as AltGr elsewhere. With Command it is one, and
/// with Control as well, unless both type a control character that Control alone does not, as
/// Escape with 5 on a German keyboard.
pub fn typed(held: Modifiers, text: &str, without_option: &str) -> Modifiers {
    if !held.contains(Modifiers::ALT) || held.contains(Modifiers::META) || text.is_empty() || text == without_option {
        return held;
    }
    if held.contains(Modifiers::CONTROL) {
        let mut characters = without_option.chars().map(|character| character.to_ascii_uppercase());
        let alone = characters
            .next()
            .filter(|character| ('@'..='_').contains(character))
            .and_then(|character| char::from_u32(u32::from(character) & 0x1f));
        let types = text.chars().next().filter(|character| character.is_control());
        if types.is_none() || types == alone {
            return held;
        }
    }
    held.without(Modifiers::ALT)
}

/// The digit of a key in their row that types another character, as in French: with Command, it
/// counts as well.
pub fn digit(held: Modifiers, physical: Physical) -> Option<Key> {
    let digit = physical.digit.filter(|_| held == Modifiers::META)?;
    char::from_digit(digit.into(), 10).map(Key::Character)
}

/// Whether a field for text needs this key itself: with Command or Option, it moves or deletes in
/// the text.
pub fn writes(held: Modifiers, key: Key) -> bool {
    let moves = matches!(
        key,
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Backspace | Key::Delete
    );
    moves && !held.contains(Modifiers::CONTROL)
}

/// The modifiers in the order in which macOS names them.
const SYMBOLS: [(Modifiers, char, NSEventModifierFlags); 4] = [
    (Modifiers::CONTROL, '⌃', NSEventModifierFlags::Control),
    (Modifiers::ALT, '⌥', NSEventModifierFlags::Option),
    (Modifiers::SHIFT, '⇧', NSEventModifierFlags::Shift),
    (Modifiers::META, '⌘', NSEventModifierFlags::Command),
];

/// A sequence of the settings as macOS shows shortcuts, such as `⇧⌘W`.
pub fn symbols(sequence: &str) -> String {
    let Some((held, key)) = shortcuts::parse(sequence) else {
        return sequence.to_owned();
    };
    let sign = match key {
        Key::Tab => "⇥",
        Key::Delete => "⌦",
        Key::Backspace => "⌫",
        Key::Return => "↩",
        Key::Escape => "⎋",
        Key::Left => "←",
        Key::Right => "→",
        Key::Up => "↑",
        Key::Down => "↓",
        Key::Home => "↖",
        Key::End => "↘",
        Key::PageUp => "⇞",
        Key::PageDown => "⇟",
        _ => "",
    };
    let signs = SYMBOLS.iter().filter(|(modifier, ..)| held.contains(*modifier));
    let mut shown: String = signs.map(|(_, sign, _)| *sign).collect();
    if sign.is_empty() {
        shown += &shortcuts::sequence(Modifiers::NONE, key).unwrap_or_default();
    } else {
        shown += sign;
    }
    shown
}

/// The key of a menu item for macOS, which has characters of its own for keys without a text.
fn equivalent(key: Key) -> Option<char> {
    Some(match key {
        Key::Character(character) => character.to_ascii_lowercase(),
        Key::Up => '\u{f700}',
        Key::Down => '\u{f701}',
        Key::Left => '\u{f702}',
        Key::Right => '\u{f703}',
        Key::Function(number) => char::from_u32(0xf703 + u32::from(number))?,
        Key::Insert => '\u{f727}',
        Key::Delete => '\u{f728}',
        Key::Home => '\u{f729}',
        Key::End => '\u{f72b}',
        Key::PageUp => '\u{f72c}',
        Key::PageDown => '\u{f72d}',
        Key::Tab => '\t',
        Key::Return => '\r',
        Key::Escape => '\u{1b}',
        Key::Backspace => '\u{8}',
        _ => return None,
    })
}

/// Shows the shortcut of an entry in its menu, which also takes it while it is open.
pub fn show(sequence: &str, item: &NSMenuItem) {
    let Some((held, key)) = shortcuts::parse(sequence) else {
        return;
    };
    let Some(key) = equivalent(key) else {
        return;
    };
    // The settings name the key that the user pressed, whatever the keyboard.
    item.setAllowsAutomaticKeyEquivalentLocalization(false);
    item.setKeyEquivalent(&NSString::from_str(&key.to_string()));
    let mut flags = NSEventModifierFlags::empty();
    for (modifier, _, flag) in SYMBOLS {
        if held.contains(modifier) {
            flags |= flag;
        }
    }
    item.setKeyEquivalentModifierMask(flags);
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
    use kudari_core::actions::DEFAULT_SHORTCUTS;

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
    fn option_is_a_modifier_of_shortcuts() {
        let command = Modifiers::ALT | Modifiers::META;
        assert_eq!(typed(command, "º", "0"), command);
        let control = Modifiers::ALT | Modifiers::CONTROL;
        assert_eq!(typed(control, "\u{13}", "s"), control);
        assert_eq!(typed(control, "ß", "s"), control);
        assert_eq!(typed(control, "\u{1b}", "5"), Modifiers::CONTROL, "Control+[ in German");
    }

    #[test]
    fn the_shortcuts_of_a_mac_are_those_of_actions_and_differ() {
        let mut keys = vec![shortcuts::parse(DEFAULT_TOGGLE).unwrap()];
        for (name, usual) in DEFAULT_SHORTCUTS {
            let own = SHORTCUTS.iter().find(|(action, _)| action == name);
            for sequence in own.map_or(*usual, |(_, own)| *own) {
                let (held, key) = shortcuts::parse(sequence).unwrap();
                assert_eq!(shortcuts::sequence(held, key).as_deref(), Some(*sequence));
                assert!(!keys.contains(&(held, key)), "{sequence} has two actions");
                // Option types characters.
                assert!(
                    held != Modifiers::ALT || !matches!(key, Key::Character(_)),
                    "{sequence}"
                );
                keys.push((held, key));
            }
        }
        for (name, _) in &SHORTCUTS[1..] {
            assert!(DEFAULT_SHORTCUTS.iter().any(|(action, _)| action == name), "{name}");
        }
    }

    #[test]
    fn a_shortcut_shows_as_macos_writes_it() {
        assert_eq!(symbols("Shift+Meta+W"), "⇧⌘W");
        assert_eq!(symbols("Ctrl+Alt+Right"), "⌃⌥→");
        assert_eq!(symbols("Meta++"), "⌘+");
        assert_eq!(symbols("F12"), "F12");
        assert_eq!(symbols("Hyper+X"), "Hyper+X");
    }

    #[test]
    fn a_row_of_digits_with_other_characters_has_its_numbers() {
        assert_eq!(digit(Modifiers::META, physical(0x12, "&")), Some(Key::Character('1')));
        assert_eq!(digit(Modifiers::CONTROL, physical(0x12, "&")), None);
        assert_eq!(digit(Modifiers::META, physical(0x00, "a")), None);
    }

    #[test]
    fn a_field_moves_with_command_and_option() {
        assert!(writes(Modifiers::SHIFT | Modifiers::META, Key::Left));
        assert!(!writes(Modifiers::CONTROL | Modifiers::ALT, Key::Left));
        assert!(!writes(Modifiers::META, Key::Character('T')));
    }

    #[test]
    fn function_keys_type_nothing() {
        assert_eq!(text("\u{f704}"), "");
        assert_eq!(text("\u{3}"), "\u{3}", "Control+C");
        assert_eq!(text("ä"), "ä");
    }
}
