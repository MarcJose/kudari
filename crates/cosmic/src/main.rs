// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Kudari for COSMIC with the controls of `libcosmic`. Only what COSMIC shows is here; what Kudari
//! does is in `kudari-core`.

mod bar;
mod dialogs;
mod finder;
mod fonts;
mod frame;
mod gpu;
mod grip;
mod keys;
mod menu;
mod post;
mod print;
mod reader;
mod screen;
mod services;
mod settings;
mod shortcut;
mod terminals;
mod window;

use cosmic::theme::{self, Theme, ThemeType};

include!(concat!(env!("OUT_DIR"), "/catalogues.rs"));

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

/// The theme to start with. Before the user chose between light and dark, the toolkit has one that
/// follows no change, so that becomes the dark one of COSMIC.
fn first_theme(preferred: Theme) -> Theme {
    match preferred.theme_type {
        ThemeType::System { .. } => preferred,
        _ => theme::system_dark(),
    }
}

fn main() -> cosmic::iced::Result {
    // A panic leaves a line with version and place in the journal of the session.
    kudari_core::panics::install(None);
    let argument = std::env::args_os()
        .nth(1)
        .and_then(|argument| argument.into_string().ok());
    match argument.as_deref() {
        // The client of an AI agent starts it, which talks to the running instance and needs no window.
        Some("mcp") => std::process::exit(kudari_freedesktop::mcp::run(services::agents_name())),
        Some("-v" | "--version") => {
            println!("kudari-cosmic {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Some("-h" | "--help") => {
            println!(
                "kudari-cosmic [{} | {} | mcp | --version]",
                window::Start::OPEN,
                window::Start::SESSION
            );
            return Ok(());
        }
        _ => {}
    }
    kudari_core::timing::mark("main");
    kudari_core::gettext::install_for(&languages(|name| std::env::var(name).ok()), CATALOGUES);
    let settings = cosmic::app::Settings::default()
        .no_main_window(true)
        .theme(first_theme(theme::system_preference()))
        .exit_on_close(false);
    // A second start opens or closes the window of the first one.
    let result = cosmic::app::run_single_instance::<window::Kudari>(settings, window::Start::new(argument));
    services::flush_settings();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_follows_cosmic_from_the_start() {
        for fixed in [Theme::dark(), Theme::light()] {
            let theme = first_theme(fixed);
            assert!(matches!(theme.theme_type, ThemeType::System { .. }));
        }
        let light = Theme::system(std::sync::Arc::new(Theme::light().cosmic().clone()));
        assert!(!first_theme(light).theme_type.is_dark(), "what the user chose stays");
    }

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
}
