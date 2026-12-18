// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search of the settings in another language. In a test of its own, as the language is the
//! same for a whole process.

use std::path::Path;

use kudari_core::pages::{Choice, Surroundings};
use kudari_core::search;
use kudari_core::services::{
    Clipboard, Desktop, Feature, Features, GlobalShortcut, Notifications, Screens, Selection, Services, Startup,
    Themes, Window,
};

/// A desktop as Windows: with all but a dialog for the shortcuts.
struct Front;

impl Clipboard for Front {
    fn copy(&self, _: &str, _: Selection) {}

    fn paste(&self, _: Selection) -> String {
        String::new()
    }
}

impl Desktop for Front {
    fn open_url(&self, _: &str) {}
}

impl Features for Front {
    fn supports(&self, feature: Feature) -> bool {
        feature != Feature::ShortcutDialog
    }
}

impl Screens for Front {
    fn outputs(&self) -> Vec<String> {
        Vec::new()
    }
}

impl Notifications for Front {}
impl Themes for Front {}
impl Window for Front {}
impl GlobalShortcut for Front {}
impl Startup for Front {}

impl Surroundings for Front {
    fn services(&self) -> &dyn Services {
        self
    }

    fn fonts(&self) -> Vec<String> {
        Vec::new()
    }

    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    fn shortcuts_text(&self) -> String {
        String::new()
    }

    fn can_import(&self) -> bool {
        false
    }
}

fn po(language: &str) -> std::io::Result<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../po")
        .join(language)
        .join("kudari.po");
    std::fs::read_to_string(path)
}

#[test]
fn german_settings_are_found_in_german_and_in_english() {
    kudari_core::gettext::install(&po("de").unwrap());
    let first = |query: &str| {
        let hits = search::settings(query, &Front);
        hits.first().map_or_default(|hit| (hit.key.clone(), hit.label.clone()))
    };
    let size = ("FontSize".to_string(), "Schriftgröße".to_string());
    // As it is written, without the keys for ö and ß, with typing errors, and in English.
    for query in [
        "Schriftgröße",
        "schriftgrosse",
        "schriftgroesse",
        "schritfgröße",
        "shriftgröse",
        "font size",
        "fnot size",
    ] {
        assert_eq!(first(query), size, "{query}");
    }
    let scrollbar = search::settings("scrollbar", &Front);
    let position = scrollbar.iter().find(|hit| hit.key == "ScrollBarPosition").unwrap();
    assert!(position.place.starts_with("Terminal › "), "{}", position.place);
    let shortcut = &search::settings("full screen mode", &Front)[0];
    assert_eq!(
        (shortcut.page, shortcut.key.as_str()),
        (search::SHORTCUTS, "view-full-screen")
    );
    assert_eq!(shortcut.label, "Vollbildmodus");
}

/// Every letter of the translations has a form without an accent: one of the alphabet of the
/// language that stays as it is, or one that the search knows.
#[test]
fn every_accent_of_the_languages_is_known() {
    let languages = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../po");
    let mut unknown = Vec::new();
    for language in std::fs::read_dir(languages).unwrap() {
        let language = language.unwrap().file_name().into_string().unwrap();
        for line in po(&language)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("msgstr") || line.starts_with('"'))
        {
            unknown.extend(
                search::plain_letters(line)
                    .into_iter()
                    .filter(|letter| !matches!(letter, 'a'..='z' | '0'..='9' | 'α'..='ω' | 'а'..='я')),
            );
        }
    }
    unknown.sort_unstable();
    unknown.dedup();
    assert!(unknown.is_empty(), "{unknown:?}");
}
