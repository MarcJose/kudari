// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The language of an interface whose toolkit does not bring the translations, as KDE's does.

use kudari_core::gettext;

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// Shows the texts in the language of the user from now on.
pub fn install() {
    gettext::install_for(&languages(|name| std::env::var(name).ok()), CATALOGUES);
}

/// The languages that the user wants, the first one first, as `gettext` takes them.
fn languages(variable: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let set = |name: &str| variable(name).filter(|value| !value.is_empty());
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(set);
    let Some(locale) = locale.filter(|locale| locale != "C" && locale != "POSIX") else {
        return Vec::new();
    };
    let wanted = set("LANGUAGE").unwrap_or(locale);
    let plain = |name: &str| name.split(['.', '@']).next().unwrap_or(name).to_owned();
    wanted.split(':').filter(|name| !name.is_empty()).map(plain).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_come_from_the_environment() {
        let of = |values: &[(&str, &str)]| {
            languages(|name| {
                let found = values.iter().find(|(key, _)| *key == name);
                found.map(|(_, value)| (*value).to_owned())
            })
        };
        assert_eq!(of(&[("LANG", "de_DE.UTF-8")]), ["de_DE"]);
        assert_eq!(of(&[("LANG", "de_DE.UTF-8"), ("LC_ALL", "fr_FR@euro")]), ["fr_FR"]);
        assert_eq!(
            of(&[("LANG", "en_US.UTF-8"), ("LANGUAGE", "pt_PT:es")]),
            ["pt_PT", "es"]
        );
        assert!(of(&[("LANG", "C"), ("LANGUAGE", "de")]).is_empty(), "as gettext does");
        assert!(of(&[]).is_empty());
    }

    #[test]
    fn every_catalogue_is_there() {
        let german = CATALOGUES.iter().find(|(name, _)| *name == "de");
        assert!(german.is_some_and(|(_, text)| text.contains("msgstr \"Schließen\"")));
        assert!(CATALOGUES.len() > 20, "{}", CATALOGUES.len());
    }
}
