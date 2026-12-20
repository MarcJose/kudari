// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keys of the toolkit as the core knows them.

use cosmic::iced::keyboard::key::{Code, Named, Physical as Place};
use cosmic::iced::keyboard::{self, Location};
use kudari_core::input::{Key, Modifiers};
use kudari_core::view::Physical;

pub fn modifiers(held: keyboard::Modifiers) -> Modifiers {
    [
        (held.shift(), Modifiers::SHIFT),
        (held.control(), Modifiers::CONTROL),
        (held.alt(), Modifiers::ALT),
        (held.logo(), Modifiers::META),
    ]
    .into_iter()
    .filter(|(is_held, _)| *is_held)
    .fold(Modifiers::NONE, |all, (_, modifier)| all | modifier)
}

/// The modifiers held with a key, and whether it is on the keypad.
pub fn held(with: keyboard::Modifiers, location: Location) -> Modifiers {
    let keypad = if location == Location::Numpad {
        Modifiers::KEYPAD
    } else {
        Modifiers::NONE
    };
    modifiers(with) | keypad
}

/// The only character of `text`.
fn single(text: &str) -> Option<char> {
    let mut characters = text.chars();
    characters.next().filter(|_| characters.next().is_none())
}

pub fn key(key: &keyboard::Key, location: Location) -> Key {
    let named = match key {
        keyboard::Key::Named(named) => named,
        keyboard::Key::Character(text) => {
            // Letters as capitals, but not those that become two, as ß.
            return single(text).map_or(Key::Other, |character| {
                Key::Character(single(&character.to_uppercase().to_string()).unwrap_or(character))
            });
        }
        keyboard::Key::Unidentified => return Key::Other,
    };
    match named {
        Named::Enter if location == Location::Numpad => Key::Enter,
        Named::Enter => Key::Return,
        Named::Escape => Key::Escape,
        Named::Tab => Key::Tab,
        Named::Backspace => Key::Backspace,
        Named::Insert => Key::Insert,
        Named::Delete => Key::Delete,
        Named::Pause => Key::Pause,
        Named::PrintScreen => Key::Print,
        Named::Clear => Key::Clear,
        Named::Home => Key::Home,
        Named::End => Key::End,
        Named::ArrowLeft => Key::Left,
        Named::ArrowUp => Key::Up,
        Named::ArrowRight => Key::Right,
        Named::ArrowDown => Key::Down,
        Named::PageUp => Key::PageUp,
        Named::PageDown => Key::PageDown,
        Named::ContextMenu => Key::Menu,
        named => function(*named).map_or(Key::Other, Key::Function),
    }
}

/// The number of a function key.
fn function(named: Named) -> Option<u8> {
    const KEYS: [Named; 35] = [
        Named::F1,
        Named::F2,
        Named::F3,
        Named::F4,
        Named::F5,
        Named::F6,
        Named::F7,
        Named::F8,
        Named::F9,
        Named::F10,
        Named::F11,
        Named::F12,
        Named::F13,
        Named::F14,
        Named::F15,
        Named::F16,
        Named::F17,
        Named::F18,
        Named::F19,
        Named::F20,
        Named::F21,
        Named::F22,
        Named::F23,
        Named::F24,
        Named::F25,
        Named::F26,
        Named::F27,
        Named::F28,
        Named::F29,
        Named::F30,
        Named::F31,
        Named::F32,
        Named::F33,
        Named::F34,
        Named::F35,
    ];
    let index = KEYS.iter().position(|key| *key == named)?;
    u8::try_from(index + 1).ok()
}

/// The key apart from what it types. A layer surface tells only the character with Shift, so for a
/// sign with it the core goes by that.
pub fn physical(place: Place, key: &keyboard::Key, shift: bool) -> Physical {
    const DIGITS: [Code; 9] = [
        Code::Digit1,
        Code::Digit2,
        Code::Digit3,
        Code::Digit4,
        Code::Digit5,
        Code::Digit6,
        Code::Digit7,
        Code::Digit8,
        Code::Digit9,
    ];
    let digit = DIGITS.iter().position(|code| place == *code);
    let base = match key {
        keyboard::Key::Character(text) => single(text).filter(|character| !shift || character.is_alphabetic()),
        _ => None,
    };
    Physical {
        digit: digit.and_then(|index| u8::try_from(index + 1).ok()),
        base: base.map(|character| single(&character.to_lowercase().to_string()).unwrap_or(character)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn character(text: &str) -> keyboard::Key {
        keyboard::Key::Character(text.into())
    }

    #[test]
    fn letters_are_capitals_and_signs_stay() {
        let of = |text| key(&character(text), Location::Standard);
        assert_eq!(of("a"), Key::Character('A'));
        assert_eq!(of("é"), Key::Character('É'));
        assert_eq!(of("ß"), Key::Character('ß'), "two letters as capitals");
        assert_eq!(of("/"), Key::Character('/'));
        assert_eq!(of(" "), Key::Character(' '));
        assert_eq!(of("ab"), Key::Other);
        assert_eq!(key(&keyboard::Key::Unidentified, Location::Standard), Key::Other);
    }

    #[test]
    fn keys_go_by_their_names() {
        let of = |named| key(&keyboard::Key::Named(named), Location::Standard);
        assert_eq!(of(Named::ArrowLeft), Key::Left);
        assert_eq!(of(Named::Enter), Key::Return);
        assert_eq!(key(&keyboard::Key::Named(Named::Enter), Location::Numpad), Key::Enter);
        assert_eq!(of(Named::F1), Key::Function(1));
        assert_eq!(of(Named::F35), Key::Function(35));
        assert_eq!(of(Named::Shift), Key::Other);
    }

    #[test]
    fn the_keypad_comes_with_the_modifiers() {
        let both = keyboard::Modifiers::CTRL | keyboard::Modifiers::SHIFT;
        assert_eq!(
            held(both, Location::Numpad),
            Modifiers::CONTROL | Modifiers::SHIFT | Modifiers::KEYPAD
        );
        assert_eq!(held(keyboard::Modifiers::ALT, Location::Left), Modifiers::ALT);
        assert_eq!(held(keyboard::Modifiers::LOGO, Location::Standard), Modifiers::META);
    }

    #[test]
    fn a_key_keeps_its_place_and_its_character_without_shift() {
        let of = |code, text, shift| physical(Place::Code(code), &character(text), shift);
        // The key of 1 on a French keyboard.
        let french = of(Code::Digit1, "&", false);
        assert_eq!((french.digit, french.base), (Some(1), Some('&')));
        let shifted = of(Code::Digit7, "/", true);
        assert_eq!(
            (shifted.digit, shifted.base),
            (Some(7), None),
            "its own character is unknown"
        );
        let letter = of(Code::KeyC, "C", true);
        assert_eq!((letter.digit, letter.base), (None, Some('c')));
        assert_eq!(of(Code::Digit0, "0", false).digit, None);
        assert_eq!(of(Code::Numpad1, "1", false).digit, None);
    }
}
