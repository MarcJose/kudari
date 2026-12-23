// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The colors of macOS, light or dark, with the accent color of the user.

use std::cell::Cell;

use kudari_core::colors::parse_color;
use kudari_core::theme::Palette;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSColor, NSColorSpace,
};
use objc2_foundation::MainThreadMarker;

/// The part of a color that shows, from 0 to 1 in sRGB, and its alpha.
type Ink = [f64; 4];

/// Light or dark as the settings want it, or as macOS is.
pub fn set_scheme(scheme: &str, mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let wanted = named(scheme);
    let name = |appearance: &Option<Retained<NSAppearance>>| appearance.as_ref().map(|appearance| appearance.name());
    // Setting it tells every view that the colors changed, which leads here again.
    if name(&app.appearance()) != name(&wanted) {
        app.setAppearance(wanted.as_deref());
    }
}

/// The appearance for a scheme of the settings. For none, it is that of macOS.
fn named(scheme: &str) -> Option<Retained<NSAppearance>> {
    // SAFETY: names that AppKit gives.
    let name = unsafe {
        match scheme {
            "light" => NSAppearanceNameAqua,
            "dark" => NSAppearanceNameDarkAqua,
            _ => return None,
        }
    };
    NSAppearance::appearanceNamed(name)
}

/// The colors for the terminals as macOS is now.
pub fn palette(mtm: MainThreadMarker) -> Option<Palette> {
    colors(&NSApplication::sharedApplication(mtm).effectiveAppearance())
}

/// The same for one appearance: the colors of the system are others in each.
fn colors(appearance: &NSAppearance) -> Option<Palette> {
    let found = Cell::new(None);
    let look = block2::StackBlock::new(|| found.set(mix()));
    appearance.performAsCurrentDrawingAppearance(&look);
    found.take()
}

/// The colors of the appearance that counts now.
fn mix() -> Option<Palette> {
    let solid = |color: Retained<NSColor>| parts(&color).map(hex_of);
    // Texts let a little of their background through.
    let on = |color: Retained<NSColor>, behind: Retained<NSColor>| Some(hex_of(over(parts(&color)?, parts(&behind)?)));
    let window = NSColor::windowBackgroundColor;
    let view = NSColor::textBackgroundColor;
    let accent = NSColor::selectedContentBackgroundColor;
    Some(Palette {
        header_background: solid(window())?,
        header_foreground: on(NSColor::labelColor(), window())?,
        window_background: solid(window())?,
        window_foreground: on(NSColor::labelColor(), window())?,
        highlight: solid(accent())?,
        highlight_text: on(NSColor::alternateSelectedControlTextColor(), accent())?,
        negative: solid(NSColor::systemRedColor())?,
        view_background: solid(view())?,
        view_foreground: on(NSColor::textColor(), view())?,
        positive: solid(NSColor::systemGreenColor())?,
        neutral: solid(NSColor::systemOrangeColor())?,
        // As in other terminals, blue is blue, whatever accent color the user has.
        link: solid(NSColor::systemBlueColor())?,
        visited: solid(NSColor::systemPurpleColor())?,
        active: solid(NSColor::systemTealColor())?,
        inactive: on(NSColor::secondaryLabelColor(), view())?,
    })
}

/// A color that the settings have, as `#rrggbb`.
pub fn color(text: &str) -> Option<Retained<NSColor>> {
    let part = |value: u8| f64::from(value) / 255.0;
    parse_color(text).map(|rgb| NSColor::colorWithSRGBRed_green_blue_alpha(part(rgb.r), part(rgb.g), part(rgb.b), 1.0))
}

fn parts(color: &NSColor) -> Option<Ink> {
    let color = color.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    Some([
        color.redComponent(),
        color.greenComponent(),
        color.blueComponent(),
        color.alphaComponent(),
    ])
}

/// A color that lets one behind it through.
fn over([red, green, blue, alpha]: Ink, behind: Ink) -> Ink {
    let mix = |front: f64, back: f64| front * alpha + back * (1.0 - alpha);
    let [back_red, back_green, back_blue, _] = behind;
    [mix(red, back_red), mix(green, back_green), mix(blue, back_blue), 1.0]
}

/// A color as the settings and the pictures of the core write it, `#rrggbb` in sRGB. Those of the system
/// are the ones of the appearance that counts now, in a view the one it draws with.
pub fn hex(color: &NSColor) -> Option<String> {
    parts(color).map(hex_of)
}

fn hex_of([red, green, blue, _]: Ink) -> String {
    let byte = |part: f64| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
}

#[cfg(test)]
mod tests {
    use kudari_core::colors::parse_color;

    use super::*;

    #[test]
    fn a_color_is_written_as_the_settings_have_it() {
        assert_eq!(hex_of([1.0, 0.5, 0.0, 1.0]), "#ff8000");
        assert_eq!(hex_of([0.0, 0.0, 0.0, 1.0]), "#000000");
        // Colors beyond sRGB, as of a screen with more of them, stay at its edge.
        assert_eq!(hex_of([1.2, -0.1, 0.25, 1.0]), "#ff0040");
    }

    #[test]
    fn a_text_has_the_color_that_it_has_on_its_background() {
        let (black, white) = ([0.0, 0.0, 0.0, 0.5], [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(hex_of(over(black, white)), "#808080");
        assert_eq!(hex_of(over(white, black)), "#ffffff");
    }

    #[test]
    fn the_colors_are_those_of_the_scheme() {
        let light = |color: &str| {
            let rgb = parse_color(color).unwrap();
            u32::from(rgb.r) + u32::from(rgb.g) + u32::from(rgb.b) > 3 * 128
        };
        let bright = colors(&named("light").unwrap()).unwrap();
        assert!(light(&bright.view_background) && !light(&bright.view_foreground));
        assert!(light(&bright.window_background) && !light(&bright.window_foreground));
        let dark = colors(&named("dark").unwrap()).unwrap();
        assert!(!light(&dark.view_background) && light(&dark.view_foreground));
        assert!(!light(&dark.window_background) && light(&dark.window_foreground));
        assert!(named("system").is_none());
    }
}
