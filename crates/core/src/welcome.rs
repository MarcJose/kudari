// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the welcome at the first start says about a desktop that lacks what a drop-down
//! terminal lives on, and what the user can do about it.

use crate::i18n::{tr_plain, tr_plain_arg};
use crate::services::{Feature, Features, GlobalShortcut, KeyLine};

/// Something to know before the first use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    pub text: String,
    /// What the user is to copy, below the text.
    pub line: Option<String>,
}

/// The hints for this desktop, or none where it has everything.
#[must_use]
pub fn hints<D: Features + GlobalShortcut + ?Sized>(desktop: &D) -> Vec<Hint> {
    let mut hints = Vec::new();
    if !desktop.supports(Feature::GlobalShortcut) {
        hints.push(desktop.key_line().map_or_else(
            || Hint {
                text: tr_plain(
                    "@info",
                    "This desktop does not take a keyboard shortcut from Kudari. Create one in the settings of the desktop that runs the command “kudari”: it opens the window and closes it again.",
                ),
                line: None,
            },
            key_hint,
        ));
    } else if let Some(text) = desktop.toggle_hint() {
        hints.push(Hint { text, line: None });
    }
    if !desktop.supports(Feature::Placement) {
        hints.push(Hint {
            text: tr_plain(
                "@info",
                "This desktop decides where the window opens, so it cannot slide down from the top of the screen.",
            ),
            line: None,
        });
    }
    hints
}

fn key_hint(KeyLine { line, file, in_binds }: KeyLine) -> Hint {
    let text = if in_binds {
        tr_plain_arg(
            "@info",
            "This desktop does not take a keyboard shortcut from Kudari. Add this line to the section “binds” of %1, and F12 opens the window and closes it again:",
            &file,
        )
    } else {
        tr_plain_arg(
            "@info",
            "This desktop does not take a keyboard shortcut from Kudari. Add this line to %1, and F12 opens the window and closes it again:",
            &file,
        )
    };
    Hint { text, line: Some(line) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Without(Vec<Feature>, Option<KeyLine>);

    impl Features for Without {
        fn supports(&self, feature: Feature) -> bool {
            !self.0.contains(&feature)
        }
    }

    impl GlobalShortcut for Without {
        fn key_line(&self) -> Option<KeyLine> {
            self.1.clone()
        }
    }

    #[test]
    fn the_hints_name_only_what_is_missing() {
        let hints = |missing: Vec<Feature>| hints(&Without(missing, None));
        assert!(hints(Vec::new()).is_empty());
        // What nobody needs at the first start gets no hint.
        assert!(hints(vec![Feature::Tray, Feature::Blur, Feature::Skins]).is_empty());
        let shortcut = hints(vec![Feature::GlobalShortcut]);
        let placement = hints(vec![Feature::Placement]);
        assert!(matches!(shortcut.as_slice(), [hint] if hint.text.contains("“kudari”") && hint.line.is_none()));
        assert!(matches!(placement.as_slice(), [hint] if hint.text.contains("where the window opens")));
        assert_eq!(hints(Feature::ALL.to_vec()), [shortcut, placement].concat());
    }

    #[test]
    fn a_known_configuration_gets_its_line() {
        let key = |in_binds| KeyLine {
            line: "bindsym F12 exec kudari".into(),
            file: "~/.config/sway/config".into(),
            in_binds,
        };
        for in_binds in [false, true] {
            let hints = hints(&Without(vec![Feature::GlobalShortcut], Some(key(in_binds))));
            let [hint] = hints.as_slice() else {
                panic!("{hints:?}");
            };
            assert_eq!(hint.line.as_deref(), Some("bindsym F12 exec kudari"));
            assert!(hint.text.contains("~/.config/sway/config"));
            assert_eq!(hint.text.contains("“binds”"), in_binds);
        }
        // A desktop that takes the shortcut from Kudari needs no line.
        assert!(super::hints(&Without(Vec::new(), Some(key(false)))).is_empty());
    }
}
