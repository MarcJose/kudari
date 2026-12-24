// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The shortcuts inside the window, for interfaces whose toolkit does not match keys with the
//! sequences of the settings itself, as Qt does.

use crate::actions;
use crate::i18n::tr_arg;
use crate::input::{Key, Modifiers};
use crate::settings::Store;

/// What the icon in the tray says about the shortcut that opens the window, as the user knows it,
/// for trays without markup. Without a shortcut, it says nothing.
#[must_use]
pub fn tray_hint(shortcut: &str) -> String {
    if shortcut.is_empty() {
        return String::new();
    }
    tr_arg("@info", "<shortcut>%1</shortcut> shows the window", shortcut)
        .replace("<shortcut>", "")
        .replace("</shortcut>", "")
}

/// The shortcuts of the actions, ready to match.
#[derive(Debug, Default)]
pub struct Shortcuts(Vec<(Modifiers, Key, String)>);

/// A sequence as the settings write it, such as `Ctrl+Shift+T` or `Ctrl++`.
#[must_use]
pub fn parse(sequence: &str) -> Option<(Modifiers, Key)> {
    let mut held = Modifiers::NONE;
    let mut rest = sequence.trim();
    // A plus at the end is the key itself, as in `Ctrl++`.
    while let Some((name, after)) = rest.split_once('+').filter(|(_, after)| !after.is_empty()) {
        held = held
            | match name {
                "Ctrl" => Modifiers::CONTROL,
                "Shift" => Modifiers::SHIFT,
                "Alt" => Modifiers::ALT,
                "Meta" => Modifiers::META,
                _ => return None,
            };
        rest = after;
    }
    let key = match rest {
        "Tab" => Key::Tab,
        "Ins" => Key::Insert,
        "Del" => Key::Delete,
        "Left" => Key::Left,
        "Right" => Key::Right,
        "Up" => Key::Up,
        "Down" => Key::Down,
        "Home" => Key::Home,
        "End" => Key::End,
        "PgUp" => Key::PageUp,
        "PgDown" => Key::PageDown,
        "Return" => Key::Return,
        "Esc" => Key::Escape,
        "Backspace" => Key::Backspace,
        "Space" => Key::Character(' '),
        _ => {
            let mut characters = rest.chars();
            match (characters.next()?, characters.next()) {
                (character, None) => Key::Character(upper(character)),
                ('F', Some(_)) => {
                    Key::Function(rest.get(1..)?.parse().ok().filter(|number| (1..=35).contains(number))?)
                }
                _ => return None,
            }
        }
    };
    Some((held, key))
}

/// The sequence of a pressed key as the settings write it, which [`parse`] reads. Nothing for a key
/// that no shortcut can have, such as a modifier alone.
#[must_use]
pub fn sequence(held: Modifiers, key: Key) -> Option<String> {
    let name = match key {
        Key::Tab | Key::Backtab => "Tab".to_owned(),
        Key::Insert => "Ins".to_owned(),
        Key::Delete => "Del".to_owned(),
        Key::Left => "Left".to_owned(),
        Key::Right => "Right".to_owned(),
        Key::Up => "Up".to_owned(),
        Key::Down => "Down".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PgUp".to_owned(),
        Key::PageDown => "PgDown".to_owned(),
        Key::Return | Key::Enter => "Return".to_owned(),
        Key::Escape => "Esc".to_owned(),
        Key::Backspace => "Backspace".to_owned(),
        Key::Character(' ') => "Space".to_owned(),
        Key::Character(character) => upper(character).to_string(),
        Key::Function(number) => format!("F{number}"),
        _ => return None,
    };
    let modifiers = [
        (Modifiers::CONTROL, "Ctrl+"),
        (Modifiers::ALT, "Alt+"),
        (Modifiers::SHIFT, "Shift+"),
        (Modifiers::META, "Meta+"),
    ];
    let held = modifiers.iter().filter(|(modifier, _)| held.contains(*modifier));
    Some(held.map(|(_, name)| *name).collect::<String>() + &name)
}

fn upper(character: char) -> char {
    let mut upper = character.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(upper), None) => upper,
        _ => character,
    }
}

/// Whether a field for text needs this key itself, to write, to move or to select. While such a field
/// has the keyboard, only the others are shortcuts.
#[must_use]
pub fn writes(held: Modifiers, key: Key) -> bool {
    let held = held.held();
    let control = held.contains(Modifiers::CONTROL);
    if held.intersects(Modifiers::ALT | Modifiers::META) {
        return false;
    }
    match key {
        Key::Character(character) if control => {
            let shift = held.contains(Modifiers::SHIFT);
            match upper(character) {
                'A' | 'C' | 'V' | 'X' | 'Y' => !shift,
                'Z' => true,
                _ => false,
            }
        }
        Key::Tab | Key::Backtab => !control,
        Key::Character(_)
        | Key::Return
        | Key::Enter
        | Key::Escape
        | Key::Backspace
        | Key::Delete
        | Key::Insert
        | Key::Left
        | Key::Right
        | Key::Up
        | Key::Down
        | Key::Home
        | Key::End => true,
        _ => false,
    }
}

impl Shortcuts {
    /// The shortcuts of all actions, as the user set them.
    #[must_use]
    pub fn load(store: &dyn Store) -> Self {
        Self(
            actions::DEFAULT_SHORTCUTS
                .iter()
                .flat_map(|(name, _)| {
                    actions::sequences(store, name)
                        .into_iter()
                        .filter_map(|sequence| parse(&sequence))
                        .map(|(modifiers, key)| (modifiers, key, (*name).to_string()))
                })
                .collect(),
        )
    }

    /// The action of a pressed key. `typed` is what the key types: a sign that takes Shift on
    /// this keyboard, as `*` in German, matches `Ctrl+*` with Shift held as well.
    #[must_use]
    pub fn action(&self, modifiers: Modifiers, key: Key, typed: Option<char>) -> Option<&str> {
        let held = modifiers.held();
        let exact = self.0.iter().find(|(wanted, name, _)| *wanted == held && *name == key);
        let sign = || {
            let typed = typed.filter(|character| !character.is_alphanumeric() && !character.is_control())?;
            self.0
                .iter()
                .find(|(wanted, name, _)| *name == Key::Character(typed) && *wanted == held.without(Modifiers::SHIFT))
        };
        exact.or_else(sign).map(|(_, _, action)| action.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hint_of_the_tray_names_the_shortcut_without_markup() {
        assert_eq!(tray_hint("F12"), "F12 shows the window");
        assert_eq!(tray_hint(""), "");
    }

    struct Defaults;

    impl Store for Defaults {
        fn read(&self, _: &str, _: &str, default: &str) -> String {
            default.to_string()
        }

        fn write(&self, _: &str, _: &str, _: &str) {}
    }

    #[test]
    fn every_default_shortcut_can_be_matched() {
        for (name, sequences) in actions::DEFAULT_SHORTCUTS {
            for sequence in *sequences {
                assert!(parse(sequence).is_some(), "{sequence} of {name}");
            }
        }
    }

    #[test]
    fn a_plus_is_a_key_as_well() {
        assert_eq!(parse("Ctrl++"), Some((Modifiers::CONTROL, Key::Character('+'))));
        assert_eq!(parse("+"), Some((Modifiers::NONE, Key::Character('+'))));
        assert_eq!(parse("Hyper+A"), None);
        assert_eq!(parse("F99"), None);
        assert_eq!(parse("F0"), None);
    }

    #[test]
    fn keys_find_their_action() {
        let shortcuts = Shortcuts::load(&Defaults);
        let held = Modifiers::CONTROL | Modifiers::SHIFT;
        assert_eq!(shortcuts.action(held, Key::Character('T'), None), Some("new-session"));
        assert_eq!(shortcuts.action(Modifiers::CONTROL, Key::Character('T'), None), None);
        // `*` is Shift and plus on a German keyboard.
        assert_eq!(
            shortcuts.action(held, Key::Character('+'), Some('*')),
            Some("split-auto")
        );
        // A letter never matches without its Shift.
        assert_eq!(shortcuts.action(held, Key::Other, Some('T')), None);
    }

    #[test]
    fn a_field_for_text_keeps_the_keys_to_write_with() {
        let keeps = |sequence: &str| {
            let (held, key) = parse(sequence).unwrap();
            writes(held, key)
        };
        for own in [
            "A",
            "Shift+A",
            "Space",
            "Return",
            "Shift+Return",
            "Esc",
            "Tab",
            "Ctrl+C",
            "Ctrl+V",
            "Ctrl+A",
            "Ctrl+Z",
            "Ctrl+Shift+Z",
            "Shift+Ins",
            "Shift+Left",
            "Ctrl+Shift+Right",
            "Ctrl+Backspace",
            "Home",
        ] {
            assert!(keeps(own), "{own}");
        }
        for other in [
            "Ctrl+Shift+T",
            "Ctrl+Shift+C",
            "Ctrl+Shift+V",
            "Ctrl+Shift+A",
            "Ctrl+Tab",
            "Ctrl+Shift+Tab",
            "F3",
            "Shift+F3",
            "Alt+1",
            "Alt+Shift+Down",
            "Ctrl+Alt+Left",
            "Ctrl+,",
            "Ctrl++",
            "PgUp",
        ] {
            assert!(!keeps(other), "{other}");
        }
    }

    #[test]
    fn a_pressed_key_becomes_the_sequence_that_it_is_read_from() {
        let all = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT | Modifiers::META;
        assert_eq!(sequence(all, Key::Character('t')).unwrap(), "Ctrl+Alt+Shift+Meta+T");
        assert_eq!(sequence(Modifiers::CONTROL, Key::Other), None, "a modifier alone");
        for (key, written) in [
            (Key::Backtab, "Tab"),
            (Key::Enter, "Return"),
            (Key::Character(' '), "Space"),
            (Key::Function(12), "F12"),
        ] {
            assert_eq!(sequence(Modifiers::NONE, key).unwrap(), written);
            assert!(parse(written).is_some(), "{written}");
        }
        for (name, defaults) in actions::DEFAULT_SHORTCUTS {
            for written in *defaults {
                let (held, key) = parse(written).unwrap();
                let again = parse(&sequence(held, key).unwrap());
                assert_eq!(again, Some((held, key)), "{name}: {written}");
            }
        }
    }
}
