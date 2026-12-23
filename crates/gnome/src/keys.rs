// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The keys of GTK as the core knows them.

use gtk::gdk::{self, ModifierType};
use gtk::glib::translate::from_glib;
use kudari_core::input::{Key, Modifiers};
use kudari_core::shortcuts;
use kudari_core::view::Physical;

pub fn modifiers(held: ModifierType) -> Modifiers {
    [
        (ModifierType::SHIFT_MASK, Modifiers::SHIFT),
        (ModifierType::CONTROL_MASK, Modifiers::CONTROL),
        (ModifierType::ALT_MASK, Modifiers::ALT),
        (ModifierType::SUPER_MASK, Modifiers::META),
        (ModifierType::META_MASK, Modifiers::META),
    ]
    .into_iter()
    .filter(|(mask, _)| held.contains(*mask))
    .fold(Modifiers::NONE, |all, (_, modifier)| all | modifier)
}

/// The modifier that a key is, or none for one that a program does not hear of, as `AltGr`.
/// Nothing for any other key.
pub fn modifier(key: gdk::Key) -> Option<ModifierType> {
    Some(match key {
        gdk::Key::Shift_L | gdk::Key::Shift_R => ModifierType::SHIFT_MASK,
        gdk::Key::Control_L | gdk::Key::Control_R => ModifierType::CONTROL_MASK,
        gdk::Key::Alt_L | gdk::Key::Alt_R => ModifierType::ALT_MASK,
        gdk::Key::Super_L | gdk::Key::Super_R | gdk::Key::Meta_L | gdk::Key::Meta_R => ModifierType::SUPER_MASK,
        gdk::Key::ISO_Level3_Shift
        | gdk::Key::ISO_Level5_Shift
        | gdk::Key::Mode_switch
        | gdk::Key::Caps_Lock
        | gdk::Key::Num_Lock
        | gdk::Key::Hyper_L
        | gdk::Key::Hyper_R => ModifierType::empty(),
        _ => return None,
    })
}

/// The key, and whether it is one of the keypad.
pub fn key(key: gdk::Key) -> (Key, bool) {
    let keypad = |key| (key, true);
    let named = match key {
        gdk::Key::Return => Key::Return,
        gdk::Key::Escape => Key::Escape,
        gdk::Key::Tab => Key::Tab,
        gdk::Key::ISO_Left_Tab => Key::Backtab,
        gdk::Key::BackSpace => Key::Backspace,
        gdk::Key::Insert => Key::Insert,
        gdk::Key::Delete => Key::Delete,
        gdk::Key::Pause | gdk::Key::Break => Key::Pause,
        gdk::Key::Print => Key::Print,
        gdk::Key::Sys_Req => Key::SysReq,
        gdk::Key::Clear => Key::Clear,
        gdk::Key::Home => Key::Home,
        gdk::Key::End => Key::End,
        gdk::Key::Left => Key::Left,
        gdk::Key::Up => Key::Up,
        gdk::Key::Right => Key::Right,
        gdk::Key::Down => Key::Down,
        gdk::Key::Page_Up => Key::PageUp,
        gdk::Key::Page_Down => Key::PageDown,
        gdk::Key::Menu => Key::Menu,
        gdk::Key::KP_Enter => return keypad(Key::Enter),
        gdk::Key::KP_Insert => return keypad(Key::Insert),
        gdk::Key::KP_Delete => return keypad(Key::Delete),
        gdk::Key::KP_Begin => return keypad(Key::Clear),
        gdk::Key::KP_Home => return keypad(Key::Home),
        gdk::Key::KP_End => return keypad(Key::End),
        gdk::Key::KP_Left => return keypad(Key::Left),
        gdk::Key::KP_Up => return keypad(Key::Up),
        gdk::Key::KP_Right => return keypad(Key::Right),
        gdk::Key::KP_Down => return keypad(Key::Down),
        gdk::Key::KP_Page_Up => return keypad(Key::PageUp),
        gdk::Key::KP_Page_Down => return keypad(Key::PageDown),
        other => {
            let name = other.name().unwrap_or_default();
            if let Some(number) = function(&name) {
                return (Key::Function(number), false);
            }
            // Letters as capitals, but not those that become two, as ß.
            let character = character(other).map(|character| single(character.to_uppercase()).unwrap_or(character));
            return (character.map_or(Key::Other, Key::Character), name.starts_with("KP_"));
        }
    };
    (named, false)
}

/// The number of a function key.
fn function(name: &str) -> Option<u8> {
    let number = name.strip_prefix('F')?.parse().ok()?;
    (1..=35).contains(&number).then_some(number)
}

fn single(mut characters: impl Iterator<Item = char>) -> Option<char> {
    characters.next().filter(|_| characters.next().is_none())
}

/// The character that a key types, if it is one that shows.
pub fn character(key: gdk::Key) -> Option<char> {
    key.to_unicode().filter(|character| !character.is_control())
}

/// What a key types with `held`: with Ctrl the control character of a letter or a sign, as every
/// keyboard on Linux has them.
pub fn text(key: gdk::Key, held: Modifiers) -> String {
    let typed = character(key).map(|character| match character {
        _ if !held.contains(Modifiers::CONTROL) => character,
        ' ' | '@'..='~' => char::from(character as u8 & 0x1f),
        '2' => '\0',
        '3'..='7' => char::from(character as u8 - b'3' + 0x1b),
        '8' => '\x7f',
        '/' => '\x1f',
        _ => character,
    });
    typed.map_or_default(String::from)
}

/// The key apart from what it types: its number on the keyboard, and what it types without a
/// modifier.
pub fn physical(code: u32, plain: Option<gdk::Key>) -> Physical {
    // Those of the digits from 1 to 9 follow each other on every keyboard.
    let digit = code.checked_sub(9).filter(|digit| (1..=9).contains(digit));
    let base = plain.and_then(character);
    Physical {
        digit: digit.and_then(|digit| u8::try_from(digit).ok()),
        base: base.map(|character| single(character.to_lowercase()).unwrap_or(character)),
    }
}

/// The names of the modifiers in what GTK writes, those that it writes itself first.
const NAMES: [(&str, Modifiers); 7] = [
    ("<Control>", Modifiers::CONTROL),
    ("<Shift>", Modifiers::SHIFT),
    ("<Alt>", Modifiers::ALT),
    ("<Super>", Modifiers::META),
    ("<Ctrl>", Modifiers::CONTROL),
    ("<Primary>", Modifiers::CONTROL),
    ("<Meta>", Modifiers::META),
];

/// A sequence of the settings as GTK writes it, such as `<Control><Shift>F12`. Nothing for one that
/// cannot work from anywhere, as it would take a key for typing.
pub fn accelerator(sequence: &str) -> Option<String> {
    let (held, key) = shortcuts::parse(sequence)?;
    let works = held.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
    if !works && !matches!(key, Key::Function(_)) {
        return None;
    }
    let key = match key {
        Key::Return => gdk::Key::Return,
        Key::Escape => gdk::Key::Escape,
        Key::Tab => gdk::Key::Tab,
        Key::Backspace => gdk::Key::BackSpace,
        Key::Insert => gdk::Key::Insert,
        Key::Delete => gdk::Key::Delete,
        Key::Home => gdk::Key::Home,
        Key::End => gdk::Key::End,
        Key::Left => gdk::Key::Left,
        Key::Up => gdk::Key::Up,
        Key::Right => gdk::Key::Right,
        Key::Down => gdk::Key::Down,
        Key::PageUp => gdk::Key::Page_Up,
        Key::PageDown => gdk::Key::Page_Down,
        Key::Function(number) => gdk::Key::from_name(format!("F{number}"))?,
        Key::Character(character) => {
            let small = single(character.to_lowercase()).unwrap_or(character);
            let number = gdk::unicode_to_keyval(small.into());
            // SAFETY: a key of GTK is any number.
            unsafe { from_glib(number) }
        }
        _ => return None,
    };
    let held = NAMES.iter().take(4).filter(|(_, modifier)| held.contains(*modifier));
    Some(held.map(|(name, _)| *name).collect::<String>() + &key.name()?)
}

/// The way back from [`accelerator`].
pub fn sequence(accelerator: &str) -> Option<String> {
    let (mut held, mut rest) = (Modifiers::NONE, accelerator);
    while rest.starts_with('<') {
        let (name, after) = rest.split_at(rest.find('>')? + 1);
        let known = NAMES.iter().find(|(known, _)| known.eq_ignore_ascii_case(name));
        held = held | known.map(|(_, modifier)| *modifier)?;
        rest = after;
    }
    let pressed = gdk::Key::from_name(rest)?;
    shortcuts::sequence(held, key(pressed).0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::tests::on_the_thread_of_gtk;

    #[test]
    fn letters_are_capitals_and_signs_stay() {
        let of = |character: char| key(gdk::Key::from_name(character.to_string()).unwrap());
        assert_eq!(of('a'), (Key::Character('A'), false));
        assert_eq!(key(gdk::Key::eacute).0, Key::Character('É'));
        assert_eq!(key(gdk::Key::ssharp).0, Key::Character('ß'), "two letters as capitals");
        assert_eq!(key(gdk::Key::slash).0, Key::Character('/'));
        assert_eq!(key(gdk::Key::space).0, Key::Character(' '));
        assert_eq!(key(gdk::Key::Cyrillic_a).0, Key::Character('А'));
        assert_eq!(key(gdk::Key::AudioMute).0, Key::Other);
        assert_eq!(key(gdk::Key::dead_acute).0, Key::Other);
    }

    #[test]
    fn keys_go_by_their_names() {
        assert_eq!(key(gdk::Key::Left).0, Key::Left);
        assert_eq!(key(gdk::Key::Return), (Key::Return, false));
        assert_eq!(key(gdk::Key::ISO_Left_Tab).0, Key::Backtab);
        assert_eq!(key(gdk::Key::F1).0, Key::Function(1));
        assert_eq!(key(gdk::Key::F35).0, Key::Function(35));
        assert_eq!(key(gdk::Key::F).0, Key::Character('F'));
    }

    #[test]
    fn the_keypad_is_told_apart() {
        assert_eq!(key(gdk::Key::KP_Enter), (Key::Enter, true));
        assert_eq!(key(gdk::Key::KP_Home), (Key::Home, true));
        assert_eq!(key(gdk::Key::KP_7), (Key::Character('7'), true));
        assert_eq!(key(gdk::Key::KP_Add), (Key::Character('+'), true));
        assert_eq!(key(gdk::Key::_7), (Key::Character('7'), false));
    }

    #[test]
    fn modifiers_are_those_a_program_knows() {
        let both = ModifierType::CONTROL_MASK | ModifierType::SHIFT_MASK | ModifierType::LOCK_MASK;
        assert_eq!(modifiers(both), Modifiers::CONTROL | Modifiers::SHIFT);
        assert_eq!(modifiers(ModifierType::SUPER_MASK), Modifiers::META);
        assert_eq!(modifier(gdk::Key::Alt_L), Some(ModifierType::ALT_MASK));
        assert_eq!(modifier(gdk::Key::ISO_Level3_Shift), Some(ModifierType::empty()));
        assert_eq!(modifier(gdk::Key::a), None);
    }

    #[test]
    fn ctrl_makes_control_characters() {
        let with_ctrl = |key| text(key, Modifiers::CONTROL);
        assert_eq!(with_ctrl(gdk::Key::i), "\t");
        assert_eq!(with_ctrl(gdk::Key::I), "\t", "also with Caps Lock");
        assert_eq!(with_ctrl(gdk::Key::bracketleft), "\x1b");
        assert_eq!(with_ctrl(gdk::Key::space), "\0");
        assert_eq!(with_ctrl(gdk::Key::_4), "\x1c");
        assert_eq!(with_ctrl(gdk::Key::slash), "\x1f");
        assert_eq!(with_ctrl(gdk::Key::parenleft), "(");
        assert_eq!(with_ctrl(gdk::Key::udiaeresis), "ü");
        assert_eq!(with_ctrl(gdk::Key::Left), "");
        assert_eq!(text(gdk::Key::i, Modifiers::ALT), "i");
    }

    #[test]
    fn a_key_keeps_its_place_and_its_character_without_modifiers() {
        // The key of 1 on a French keyboard, and that of 7 on a German one.
        let french = physical(10, Some(gdk::Key::ampersand));
        assert_eq!((french.digit, french.base), (Some(1), Some('&')));
        assert_eq!(physical(18, Some(gdk::Key::_9)).digit, Some(9));
        assert_eq!(physical(19, Some(gdk::Key::_0)).digit, None);
        assert_eq!(physical(9, Some(gdk::Key::Escape)), Physical::default());
        assert_eq!(physical(54, Some(gdk::Key::C)).base, Some('c'));
    }

    #[test]
    fn the_key_from_anywhere_is_as_gtk_writes_it() {
        on_the_thread_of_gtk(|| {
            for (own, theirs) in [
                ("F12", "F12"),
                ("Ctrl+Shift+F12", "<Control><Shift>F12"),
                ("Meta+Return", "<Super>Return"),
                ("Ctrl+Alt+T", "<Control><Alt>t"),
                ("Alt+Space", "<Alt>space"),
                ("Ctrl+\u{d6}", "<Control>odiaeresis"),
                ("Ctrl++", "<Control>plus"),
            ] {
                assert_eq!(accelerator(own).as_deref(), Some(theirs));
                assert_eq!(sequence(theirs).as_deref(), Some(own));
            }
            // Typing goes on to work.
            for typed in ["A", "Shift+A", "Return", "Del", "", "Ctrl", "Ctrl+Nothing"] {
                assert_eq!(accelerator(typed), None, "{typed}");
            }
            // As the user can write it.
            assert_eq!(sequence("<ctrl><Primary>F1").as_deref(), Some("Ctrl+F1"));
            for wrong in ["", "<Hyper>F1", "<Control", "<Control>", "nothing"] {
                assert_eq!(sequence(wrong), None, "{wrong}");
            }
        });
    }
}
