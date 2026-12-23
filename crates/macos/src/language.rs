// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The language of the texts: the first of those that the user put in order in the settings of
//! macOS that Kudari has.

use std::path::Path;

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

/// Tells the programs in the terminals the language and region of the user, as Terminal does: the
/// Finder starts programs without them, and a shell then takes every character outside of ASCII for
/// several.
pub fn export() {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if ["LC_ALL", "LC_CTYPE", "LANG"].into_iter().any(set) {
        return;
    }
    let wanted = NSLocale::currentLocale().localeIdentifier().to_string();
    let locale = locale(&wanted, |name| Path::new("/usr/share/locale").join(name).is_dir());
    // SAFETY: Kudari has only this thread so far, so nothing reads the environment meanwhile.
    unsafe { std::env::set_var("LANG", locale) };
}

/// The locale for programs that fits an identifier of macOS, such as `de_DE@rg=atzzzz`, if they have
/// one for it.
fn locale(identifier: &str, exists: impl Fn(&str) -> bool) -> String {
    let plain = identifier.split('@').next().unwrap_or_default();
    let name = names(vec![plain.to_owned()]).pop().unwrap_or_default() + ".UTF-8";
    if exists(&name) { name } else { "en_US.UTF-8".to_owned() }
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
    fn programs_get_a_locale_that_they_have() {
        let exists = |name: &str| ["de_DE.UTF-8", "zh_CN.UTF-8", "en_US.UTF-8"].contains(&name);
        assert_eq!(locale("de_DE", exists), "de_DE.UTF-8");
        assert_eq!(locale("de_DE@rg=atzzzz", exists), "de_DE.UTF-8");
        assert_eq!(locale("zh-Hans_CN", exists), "zh_CN.UTF-8");
        assert_eq!(
            locale("en_DE", exists),
            "en_US.UTF-8",
            "a mixture that no program knows"
        );
    }

    #[test]
    fn languages_of_macos_are_named_as_gettext_names_them() {
        let names = names(vec!["de-DE".into(), "zh-Hans-CN".into(), "en".into(), String::new()]);
        assert_eq!(names, ["de_DE", "zh_CN", "en"]);
        assert!(CATALOGUES.iter().any(|(language, _)| *language == "de"));
    }
}
