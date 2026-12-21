// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The colors and fonts that the user has in GNOME, for the terminals. The rest of the window gets
//! them from the toolkit.

use std::cell::RefCell;
use std::fmt::Write;

use adw::AccentColor;
use gtk::prelude::*;
use gtk::{gdk, gio, pango};
use kudari_core::theme::Palette;

/// Where GNOME has its fonts.
const FONTS: &str = "org.gnome.desktop.interface";
/// The one for text in columns, as in a terminal.
const FIXED: &str = "monospace-font-name";
/// What GNOME has there if nobody changed it, for a desktop without this setting.
const USUAL: &str = "Monospace 11";
/// How much of its color a text keeps that `libadwaita` dims.
const DIMMED: f32 = 0.55;

/// The colors of a theme by their names in its style sheet.
#[derive(Clone, Copy)]
enum Name {
    Window,
    WindowText,
    Header,
    HeaderText,
    View,
    ViewText,
    Accent,
    AccentText,
    Error,
    Success,
    Warning,
}

impl Name {
    const ALL: [Self; 11] = [
        Self::Window,
        Self::WindowText,
        Self::Header,
        Self::HeaderText,
        Self::View,
        Self::ViewText,
        Self::Accent,
        Self::AccentText,
        Self::Error,
        Self::Success,
        Self::Warning,
    ];

    fn variable(self) -> &'static str {
        match self {
            Self::Window => "window-bg-color",
            Self::WindowText => "window-fg-color",
            Self::Header => "headerbar-bg-color",
            Self::HeaderText => "headerbar-fg-color",
            Self::View => "view-bg-color",
            Self::ViewText => "view-fg-color",
            Self::Accent => "accent-bg-color",
            Self::AccentText => "accent-fg-color",
            Self::Error => "error-color",
            Self::Success => "success-color",
            Self::Warning => "warning-color",
        }
    }
}

/// The rules that give each part of [`Look::widget`] its color.
pub fn style() -> String {
    let mut style = String::new();
    for name in Name::ALL {
        let name = name.variable();
        let _ = writeln!(style, ".kudari-{name} {{ color: var(--{name}); }}");
    }
    style
}

pub struct Look {
    /// Never shows. The toolkit tells no color of a theme by its name, only that of the text of a
    /// widget. So there is one for each color, which must be in the window to follow the theme.
    pub widget: gtk::Box,
    parts: [gtk::Box; Name::ALL.len()],
    /// The font of GNOME for text in columns.
    fixed: RefCell<pango::FontDescription>,
    /// How GNOME shows texts. Another one after a change of that.
    texts: RefCell<pango::Context>,
    settings: Option<gio::Settings>,
}

impl Look {
    pub fn new(texts: pango::Context) -> Self {
        let widget = gtk::Box::builder().visible(false).build();
        let parts = Name::ALL.map(|name| {
            let class = format!("kudari-{}", name.variable());
            let part = gtk::Box::builder().css_classes([class]).build();
            widget.append(&part);
            part
        });
        // GTK ends the program over settings that nobody installed.
        let known = gio::SettingsSchemaSource::default().and_then(|source| source.lookup(FONTS, true));
        let settings = known
            .filter(|schema| schema.has_key(FIXED))
            .map(|_| gio::Settings::new(FONTS));
        let look = Self {
            widget,
            parts,
            fixed: RefCell::new(pango::FontDescription::from_string(USUAL)),
            texts: RefCell::new(texts),
            settings,
        };
        look.read_font();
        look
    }

    /// Runs `then` when the user chose other colors or another font. The colors are there a little
    /// later.
    pub fn connect(&self, then: impl Fn() + Clone + 'static) {
        let style = adw::StyleManager::default();
        let run = then.clone();
        style.connect_dark_notify(move |_| run());
        let run = then.clone();
        style.connect_high_contrast_notify(move |_| run());
        let run = then.clone();
        style.connect_accent_color_rgba_notify(move |_| run());
        if let Some(settings) = &self.settings {
            settings.connect_changed(Some(FIXED), move |_, _| then());
        }
    }

    /// Takes the font of GNOME as it is now.
    pub fn read_font(&self) {
        if let Some(settings) = &self.settings {
            self.fixed
                .replace(pango::FontDescription::from_string(&settings.string(FIXED)));
        }
    }

    /// GNOME shows texts in another size or with another smoothing.
    pub fn set_texts(&self, texts: pango::Context) {
        self.texts.replace(texts);
    }

    pub fn fixed(&self) -> pango::FontDescription {
        self.fixed.borrow().clone()
    }

    pub fn texts(&self) -> pango::Context {
        self.texts.borrow().clone()
    }

    pub fn palette(&self) -> Palette {
        let dark = adw::StyleManager::default().is_dark();
        // As in other terminals, blue is blue, whatever accent color the user has.
        let hues = [AccentColor::Blue, AccentColor::Teal, AccentColor::Purple];
        palette(
            |name| {
                let part = self.parts.get(name as usize);
                part.map_or(gdk::RGBA::BLACK, WidgetExt::color)
            },
            hues.map(|hue| hue.to_standalone_rgba(dark)),
        )
    }
}

/// What the colors of the theme mean for the terminals, with a blue, a teal and a purple besides.
fn palette(color: impl Fn(Name) -> gdk::RGBA, [blue, teal, purple]: [gdk::RGBA; 3]) -> Palette {
    let solid = |name| hex(color(name));
    // Texts let a little of their background through.
    let on = |name, behind| hex(over(color(name), color(behind)));
    let text = color(Name::ViewText);
    let dimmed = text.with_alpha(text.alpha() * DIMMED);
    Palette {
        header_background: solid(Name::Header),
        header_foreground: on(Name::HeaderText, Name::Header),
        window_background: solid(Name::Window),
        window_foreground: on(Name::WindowText, Name::Window),
        highlight: solid(Name::Accent),
        highlight_text: on(Name::AccentText, Name::Accent),
        negative: solid(Name::Error),
        view_background: solid(Name::View),
        view_foreground: on(Name::ViewText, Name::View),
        positive: solid(Name::Success),
        neutral: solid(Name::Warning),
        link: hex(blue),
        visited: hex(purple),
        active: hex(teal),
        inactive: hex(over(dimmed, color(Name::View))),
    }
}

/// A color that lets one behind it through.
fn over(color: gdk::RGBA, behind: gdk::RGBA) -> gdk::RGBA {
    let mix = |front: f32, back: f32| front * color.alpha() + back * (1.0 - color.alpha());
    gdk::RGBA::new(
        mix(color.red(), behind.red()),
        mix(color.green(), behind.green()),
        mix(color.blue(), behind.blue()),
        1.0,
    )
}

fn hex(color: gdk::RGBA) -> String {
    let [red, green, blue] =
        [color.red(), color.green(), color.blue()].map(|part| (part.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{red:02x}{green:02x}{blue:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(text: &str) -> gdk::RGBA {
        gdk::RGBA::parse(text).unwrap()
    }

    #[test]
    fn texts_get_the_color_that_they_have_on_their_background() {
        let palette = palette(
            |name| {
                rgba(match name {
                    Name::View => "#ffffff",
                    Name::ViewText | Name::WindowText => "rgba(0, 0, 0, 0.8)",
                    Name::Window => "#808080",
                    Name::Accent => "#e62d42",
                    _ => "#102030",
                })
            },
            [rgba("#0000ff"), rgba("#00ffff"), rgba("#ff00ff")],
        );
        assert_eq!(palette.view_background, "#ffffff");
        assert_eq!(palette.view_foreground, "#333333");
        assert_eq!(palette.window_foreground, "#1a1a1a");
        assert_eq!(palette.inactive, "#8f8f8f");
        assert_eq!(palette.highlight, "#e62d42");
        assert_eq!(palette.highlight_text, "#102030");
        // The accent color is none of a program in a terminal.
        assert_eq!(
            [&*palette.link, &palette.active, &palette.visited],
            ["#0000ff", "#00ffff", "#ff00ff"]
        );
    }

    #[test]
    fn each_color_has_a_rule_of_its_own() {
        let style = style();
        assert_eq!(style.lines().count(), Name::ALL.len());
        assert!(style.contains(".kudari-view-bg-color { color: var(--view-bg-color); }"));
        for (index, name) in Name::ALL.into_iter().enumerate() {
            assert_eq!(name as usize, index, "{}", name.variable());
        }
    }
}
