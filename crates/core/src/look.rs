// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The look that a desktop without a theme of its own for Kudari asks programs for: light or
//! dark, an accent color and fonts. Desktops tell it as the settings of `GNOME`, whatever they are
//! themselves, and as the few that all of them share.

use std::fmt::Write;

use crate::theme::mix;

/// The settings that all desktops share.
pub const SHARED: &str = "org.freedesktop.appearance";
/// The settings of `GNOME`, which have the fonts and an accent color by its name.
pub const GNOME: &str = "org.gnome.desktop.interface";

/// A value of a setting, as far as a look needs it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(u32),
    Text(String),
    /// Red, green and blue from 0 to 1.
    Color(f64, f64, f64),
}

/// A font as a desktop names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub points: f64,
}

/// What the desktop tells about its look through the portal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// Light or dark, or nothing if the user has no preference.
    pub dark: Option<bool>,
    /// The accent color that all desktops share, as `#rrggbb`.
    shared_accent: Option<String>,
    /// The one of `GNOME`.
    named_accent: Option<String>,
    pub font: Option<Font>,
    /// The font for text in columns, as in a terminal.
    pub fixed_font: Option<Font>,
}

impl Look {
    /// Takes over a setting. Returns whether the look is another one with it.
    pub fn set(&mut self, group: &str, key: &str, value: &Value) -> bool {
        let before = self.clone();
        match (group, key, value) {
            (SHARED, "color-scheme", Value::Number(scheme)) => {
                self.dark = match scheme {
                    1 => Some(true),
                    2 => Some(false),
                    _ => None,
                };
            }
            (SHARED, "accent-color", &Value::Color(red, green, blue)) => {
                self.shared_accent = color(red, green, blue);
            }
            (GNOME, "accent-color", Value::Text(name)) => self.named_accent = named(name).map(str::to_string),
            (GNOME, "font-name", Value::Text(text)) => self.font = font(text),
            (GNOME, "monospace-font-name", Value::Text(text)) => self.fixed_font = font(text),
            _ => {}
        }
        *self != before
    }

    /// The accent color as `#rrggbb`, if the desktop has one.
    #[must_use]
    pub fn accent(&self) -> Option<&str> {
        self.shared_accent.as_deref().or(self.named_accent.as_deref())
    }

    /// A color scheme in the format of `KColorScheme`: Breeze, light or dark, with the accent
    /// color. The text in the color of an active element keeps its blue, as the terminals take
    /// their cyan from it.
    #[must_use]
    pub fn scheme(&self) -> String {
        let shades = if self.dark == Some(true) { &DARK } else { &LIGHT };
        let accent = self.accent().unwrap_or(BLUE);
        let tinted = mix(shades.window, accent, 40);
        let mut scheme = String::new();
        let groups = [
            ("Button", shades.button, tinted.as_str()),
            ("Complementary", DARK.window, shades.button),
            ("Header", shades.header, shades.window),
            ("Header][Inactive", shades.window, shades.header),
            ("Selection", accent, tinted.as_str()),
            ("Tooltip", shades.button, shades.window),
            ("View", shades.view, shades.view_alternate),
            ("Window", shades.window, shades.header),
        ];
        for (group, background, alternate) in groups {
            let selected = group == "Selection";
            let shades = if group == "Complementary" { &DARK } else { shades };
            let colors = [
                ("BackgroundNormal", background),
                ("BackgroundAlternate", alternate),
                ("DecorationFocus", accent),
                ("DecorationHover", accent),
                ("ForegroundNormal", if selected { "#ffffff" } else { shades.text }),
                ("ForegroundActive", if selected { "#ffffff" } else { BLUE }),
                ("ForegroundInactive", if selected { "#ffffff" } else { shades.inactive }),
                ("ForegroundLink", if selected { "#fdbc4b" } else { shades.link }),
                ("ForegroundNegative", if selected { "#b03745" } else { "#da4453" }),
                ("ForegroundNeutral", if selected { "#c65c00" } else { "#f67400" }),
                ("ForegroundPositive", if selected { "#176839" } else { "#27ae60" }),
                ("ForegroundVisited", "#9b59b6"),
            ];
            let _ = writeln!(scheme, "[Colors:{group}]");
            for (key, color) in colors {
                let _ = writeln!(scheme, "{key}={color}");
            }
            scheme.push('\n');
        }
        scheme.push_str("[KDE]\ncontrast=4\n");
        scheme
    }
}

/// The blue of Breeze.
const BLUE: &str = "#3daee9";

/// The colors in which light and dark differ.
struct Shades {
    window: &'static str,
    view: &'static str,
    view_alternate: &'static str,
    button: &'static str,
    header: &'static str,
    text: &'static str,
    inactive: &'static str,
    link: &'static str,
}

const LIGHT: Shades = Shades {
    window: "#eff0f1",
    view: "#ffffff",
    view_alternate: "#f7f7f7",
    button: "#fcfcfc",
    header: "#dee0e2",
    text: "#232629",
    inactive: "#707d8a",
    link: "#2980b9",
};

const DARK: Shades = Shades {
    window: "#202326",
    view: "#141618",
    view_alternate: "#1d1f22",
    button: "#292c30",
    header: "#292c30",
    text: "#fcfcfc",
    inactive: "#a1a9b1",
    link: "#1d99f3",
};

/// A color of parts from 0 to 1. Others mean that the user chose none.
fn color(red: f64, green: f64, blue: f64) -> Option<String> {
    let parts = [red, green, blue];
    if !parts.iter().all(|part| (0.0..=1.0).contains(part)) {
        return None;
    }
    // Between 0 and 255 now, so nothing is cut off.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let [red, green, blue] = parts.map(|part| (part * 255.0).round() as u8);
    Some(format!("#{red:02x}{green:02x}{blue:02x}"))
}

/// The accent colors of `GNOME`.
fn named(name: &str) -> Option<&'static str> {
    Some(match name {
        "blue" => "#3584e4",
        "teal" => "#2190a4",
        "green" => "#3a944a",
        "yellow" => "#c88800",
        "orange" => "#ed5b00",
        "red" => "#e62d42",
        "pink" => "#d56199",
        "purple" => "#9141ac",
        "slate" => "#6f8396",
        _ => return None,
    })
}

/// Reads a font such as `Noto Sans Bold 11`. The words for its style go, as Kudari chooses bold
/// text itself.
fn font(text: &str) -> Option<Font> {
    const STYLES: [&str; 12] = [
        "Thin",
        "Light",
        "Book",
        "Regular",
        "Normal",
        "Roman",
        "Medium",
        "Semi-Bold",
        "Bold",
        "Heavy",
        "Italic",
        "Oblique",
    ];
    let (family, points) = text.trim().rsplit_once(' ')?;
    let points = points.parse().ok().filter(|points| (1.0..=200.0).contains(points))?;
    let mut family = family.trim_end_matches([' ', ',']);
    while let Some((rest, _)) = family.rsplit_once(' ').filter(|(_, style)| STYLES.contains(style)) {
        family = rest.trim_end_matches([' ', ',']);
    }
    (!family.is_empty()).then(|| Font {
        family: family.to_string(),
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ini::parse_ini;

    fn text(text: &str) -> Value {
        Value::Text(text.to_string())
    }

    #[test]
    fn a_look_takes_what_a_desktop_tells() {
        let mut look = Look::default();
        assert!(look.set(SHARED, "color-scheme", &Value::Number(1)));
        assert_eq!(look.dark, Some(true));
        assert!(!look.set(SHARED, "color-scheme", &Value::Number(1)), "the same again");
        assert!(look.set(SHARED, "color-scheme", &Value::Number(2)));
        assert_eq!(look.dark, Some(false));
        assert!(look.set(SHARED, "color-scheme", &Value::Number(0)));
        assert_eq!(look.dark, None);
        // Others, of another type or from elsewhere, are none of its business.
        assert!(!look.set(SHARED, "contrast", &Value::Number(1)));
        assert!(!look.set(GNOME, "color-scheme", &text("prefer-dark")));
        assert!(!look.set(SHARED, "color-scheme", &text("dark")));
        assert_eq!(look, Look::default());
    }

    #[test]
    fn the_accent_color_that_all_desktops_share_comes_first() {
        let mut look = Look::default();
        assert_eq!(look.accent(), None);
        assert!(look.set(GNOME, "accent-color", &text("orange")));
        assert_eq!(look.accent(), Some("#ed5b00"));
        assert!(look.set(SHARED, "accent-color", &Value::Color(0.0, 0.5, 1.0)));
        assert_eq!(look.accent(), Some("#0080ff"));
        // Outside of the range, it means that there is none.
        assert!(look.set(SHARED, "accent-color", &Value::Color(-1.0, -1.0, -1.0)));
        assert_eq!(look.accent(), Some("#ed5b00"));
        assert!(look.set(GNOME, "accent-color", &text("plaid")));
        assert_eq!(look.accent(), None);
        assert!(!look.set(SHARED, "accent-color", &Value::Color(f64::NAN, 0.0, 0.0)));
    }

    #[test]
    fn a_font_has_a_family_and_a_size() {
        let read = |text: &str| font(text).map(|font| (font.family, font.points));
        let is = |family: &str, points| Some((family.to_string(), points));
        assert_eq!(read("Noto Sans 11"), is("Noto Sans", 11.0));
        assert_eq!(read("Cantarell Bold Italic 10.5"), is("Cantarell", 10.5));
        assert_eq!(read("Source Code Pro, Semi-Bold 12"), is("Source Code Pro", 12.0));
        // A family can be named like a style.
        assert_eq!(read("Bold 12"), is("Bold", 12.0));
        for none in [
            "",
            "11",
            "Noto Sans",
            "Noto Sans 0",
            "Noto Sans 1e9",
            "Noto Sans NaN",
            " 11",
        ] {
            assert_eq!(read(none), None, "{none}");
        }
    }

    #[test]
    fn a_scheme_is_light_or_dark_with_the_accent_color() {
        let mut look = Look::default();
        let light = parse_ini(&look.scheme());
        assert_eq!(light["Colors:View"]["BackgroundNormal"], "#ffffff");
        assert_eq!(light["Colors:Selection"]["BackgroundNormal"], BLUE);
        look.set(SHARED, "color-scheme", &Value::Number(1));
        look.set(GNOME, "accent-color", &text("red"));
        let dark = parse_ini(&look.scheme());
        assert_eq!(dark["Colors:View"]["BackgroundNormal"], "#141618");
        assert_eq!(dark["Colors:View"]["ForegroundNormal"], "#fcfcfc");
        for group in [
            "Button",
            "Complementary",
            "Header",
            "Header][Inactive",
            "Tooltip",
            "View",
            "Window",
        ] {
            let colors = &dark[&format!("Colors:{group}")];
            assert_eq!(colors["DecorationFocus"], "#e62d42", "{group}");
            assert_eq!(colors["ForegroundActive"], BLUE, "{group}");
        }
        assert_eq!(dark["Colors:Selection"]["BackgroundNormal"], "#e62d42");
    }
}
