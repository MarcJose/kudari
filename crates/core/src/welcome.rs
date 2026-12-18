// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the welcome at the first start says about a desktop that lacks what a drop-down
//! terminal lives on, and what the user can do about it.

use crate::i18n::tr_plain;
use crate::services::{Feature, Features};

/// The hints for this desktop, or none where it has everything.
#[must_use]
pub fn hints(desktop: &dyn Features) -> Vec<String> {
    let mut hints = Vec::new();
    if !desktop.supports(Feature::GlobalShortcut) {
        hints.push(tr_plain(
            "@info",
            "This desktop does not take a keyboard shortcut from Kudari. Create one in the settings of the desktop that runs the command “kudari”: it opens the window and closes it again.",
        ));
    }
    if !desktop.supports(Feature::Placement) {
        hints.push(tr_plain(
            "@info",
            "This desktop decides where the window opens, so it cannot slide down from the top of the screen.",
        ));
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Without(Vec<Feature>);

    impl Features for Without {
        fn supports(&self, feature: Feature) -> bool {
            !self.0.contains(&feature)
        }
    }

    #[test]
    fn the_hints_name_only_what_is_missing() {
        assert!(hints(&Without(Vec::new())).is_empty());
        // What nobody needs at the first start gets no hint.
        assert!(hints(&Without(vec![Feature::Tray, Feature::Blur, Feature::Skins])).is_empty());
        let shortcut = hints(&Without(vec![Feature::GlobalShortcut]));
        let placement = hints(&Without(vec![Feature::Placement]));
        assert!(matches!(shortcut.as_slice(), [hint] if hint.contains("“kudari”")));
        assert!(matches!(placement.as_slice(), [hint] if hint.contains("where the window opens")));
        assert_eq!(hints(&Without(Feature::ALL.to_vec())), [shortcut, placement].concat());
    }
}
