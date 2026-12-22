// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The language of the texts: the first of those that the user put in order in the settings of
//! macOS that Kudari has.

use kudari_core::gettext;
use objc2_foundation::NSLocale;

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

/// Shows the texts in the language of the user from now on.
pub fn install() {
    // As with gettext, LANGUAGE replaces the languages of the system.
    let languages = match std::env::var("LANGUAGE") {
        Ok(wanted) if !wanted.is_empty() => wanted.split(':').map(str::to_owned).collect(),
        _ => NSLocale::preferredLanguages()
            .iter()
            .map(|name| name.to_string())
            .collect(),
    };
    gettext::install_for(&names(languages), CATALOGUES);
}

/// The names of languages as `gettext` has them: `de_DE` for `de-DE`, and without a script, as
/// `zh_CN` for `zh-Hans-CN`.
fn names(languages: Vec<String>) -> Vec<String> {
    languages
        .into_iter()
        .filter(|name| !name.is_empty())
        .map(|name| {
            let parts: Vec<&str> = name.split(['-', '_']).collect();
            let kept: Vec<&str> = parts
                .iter()
                .enumerate()
                .filter(|(index, part)| *index == 0 || part.len() != 4)
                .map(|(_, part)| *part)
                .collect();
            kept.join("_")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_of_macos_are_named_as_gettext_names_them() {
        let names = names(vec!["de-DE".into(), "zh-Hans-CN".into(), "en".into(), String::new()]);
        assert_eq!(names, ["de_DE", "zh_CN", "en"]);
        assert!(CATALOGUES.iter().any(|(language, _)| *language == "de"));
    }
}
