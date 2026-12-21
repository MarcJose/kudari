// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! What the tab bars of the interfaces with controls of their own have in common: the picture of a
//! tab, and how the wheel goes from one to the next.

use std::fmt::Write;

use crate::app::Tab;
use crate::colors::parse_color;

/// The colors for the [`picture`] of a tab.
#[derive(Clone, Copy, Debug)]
pub struct Inks<'a> {
    /// That of the text beside it.
    pub text: &'a str,
    /// For output, where the settings name none.
    pub accent: &'a str,
}

/// Without a color of its own, the picture of a tab has only that of its text.
#[must_use]
pub fn is_plain(tab: &Tab) -> bool {
    tab.color.is_empty() && !tab.activity
}

/// The picture before the title of a tab, as SVG: a stripe in the color that the user gave it, a lock
/// where it does not close, and a dot in the color `activity` for output that nobody saw yet.
#[must_use]
pub fn picture(tab: &Tab, activity: &str, inks: Inks) -> Option<String> {
    // The names come from the settings, so only what is a color gets into the picture.
    let color = |name: &str| parse_color(name).map(|rgb| format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b));
    let mut parts = String::new();
    if let Some(stripe) = color(&tab.color) {
        let _ = write!(
            parts,
            r#"<rect x="0" y="1" width="3" height="14" rx="1.5" fill="{stripe}"/>"#
        );
    }
    if !tab.closable {
        let ink = color(inks.text).unwrap_or_else(|| "#000000".to_owned());
        let _ = write!(
            parts,
            r#"<path d="M7 7V5a2.5 2.5 0 0 1 5 0v2" fill="none" stroke="{ink}" stroke-width="1.5"/><rect x="5.5" y="7" width="8" height="6" rx="1" fill="{ink}"/>"#
        );
    }
    if tab.activity {
        let dot = color(activity).or_else(|| color(inks.accent)).unwrap_or_default();
        let (x, y, radius) = if tab.closable { (9.5, 8, 3) } else { (13.0, 3, 2) };
        let _ = write!(parts, r#"<circle cx="{x}" cy="{y}" r="{radius}" fill="{dot}"/>"#);
    }
    (!parts.is_empty()).then(|| {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">{parts}</svg>"#)
    })
}

/// Adds up what a wheel or a touchpad turns until it is a whole tab.
#[derive(Clone, Copy, Debug, Default)]
pub struct Turns(f64);

impl Turns {
    /// What a touchpad moves for a tab, in pixels.
    const STEP: f64 = 40.0;

    /// How many tabs a wheel that turned down by `notches` goes on, or back where that is negative.
    pub fn notches(&mut self, notches: f64) -> i32 {
        self.0 += notches;
        let whole = self.0.trunc();
        self.0 -= whole;
        whole as i32
    }

    /// As [`Self::notches`] for a touchpad.
    pub fn pixels(&mut self, pixels: f64) -> i32 {
        self.notches(pixels / Self::STEP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INKS: Inks = Inks {
        text: "#333338",
        accent: "#3584e4",
    };

    fn tab() -> Tab {
        Tab {
            id: 1,
            title: "Tab".to_owned(),
            selected: false,
            closable: true,
            color: String::new(),
            activity: false,
        }
    }

    #[test]
    fn a_wheel_goes_on_by_whole_tabs() {
        let mut turns = Turns::default();
        assert_eq!((turns.notches(1.0), turns.notches(-2.0)), (1, -2));
        let steps = [20.0; 4].map(|by| turns.pixels(by));
        assert_eq!(steps, [0, 1, 0, 1]);
    }

    #[test]
    fn a_tab_shows_its_color_its_lock_and_its_output() {
        assert_eq!(picture(&tab(), "#00ff00", INKS), None);
        let colored = Tab {
            color: "#102030".into(),
            ..tab()
        };
        assert!(picture(&colored, "", INKS).unwrap().contains(r##"fill="#102030""##));
        let odd = Tab {
            color: r#"red"/><image href="file:///etc/passwd"#.into(),
            ..tab()
        };
        assert_eq!(
            picture(&odd, "", INKS),
            None,
            "nothing but colors gets into the picture"
        );
        let busy = Tab {
            activity: true,
            ..tab()
        };
        assert!(picture(&busy, "#00ff00", INKS).unwrap().contains("#00ff00"));
        assert!(picture(&busy, "", INKS).unwrap().contains(INKS.accent));
        let locked = Tab {
            closable: false,
            ..tab()
        };
        let lock = picture(&locked, "", INKS).unwrap();
        assert!(is_plain(&locked) && lock.contains("<path") && lock.contains(INKS.text));
    }
}
