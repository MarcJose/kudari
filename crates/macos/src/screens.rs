// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The screens of the Mac by the names that macOS shows for them, which the setting `Screen` counts.

use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSScreen};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect};

/// The screens, the one with the menu bar first.
pub fn all(mtm: MainThreadMarker) -> Vec<Retained<NSScreen>> {
    NSScreen::screens(mtm).to_vec()
}

pub fn name(screen: &NSScreen) -> String {
    screen.localizedName().to_string()
}

/// The screen of that name.
pub fn named(mtm: MainThreadMarker, wanted: &str) -> Option<Retained<NSScreen>> {
    all(mtm).into_iter().find(|screen| name(screen) == wanted)
}

/// The screen under the mouse pointer.
pub fn under_pointer(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    let pointer = NSEvent::mouseLocation();
    all(mtm).into_iter().find(|screen| contains(screen.frame(), pointer))
}

/// The screen with the window that has the keyboard, or the one with the menu bar.
pub fn main(mtm: MainThreadMarker) -> Option<Retained<NSScreen>> {
    NSScreen::mainScreen(mtm)
}

/// Whether `point` lies in `area`, its right and upper edge being outside.
fn contains(area: NSRect, point: NSPoint) -> bool {
    (area.origin.x..area.origin.x + area.size.width).contains(&point.x)
        && (area.origin.y..area.origin.y + area.size.height).contains(&point.y)
}

/// Where the window goes in the area of a screen that the menu bar and the Dock leave, `left` from
/// its left edge, `width` wide and `height` high below its top. macOS counts from the bottom.
pub fn frame(area: NSRect, left: i32, width: i32, height: i32) -> NSRect {
    let top = area.origin.y + area.size.height;
    NSRect::new(
        NSPoint::new(area.origin.x + f64::from(left), top - f64::from(height)),
        objc2_foundation::NSSize::new(f64::from(width), f64::from(height)),
    )
}

#[cfg(test)]
mod tests {
    use objc2_foundation::NSSize;

    use super::*;

    #[test]
    fn the_window_hangs_from_the_top_of_the_free_area() {
        // A screen right of the first one, with the menu bar 25 points high and the Dock 70 below.
        let area = NSRect::new(NSPoint::new(1440.0, 70.0), NSSize::new(1920.0, 985.0));
        let placed = frame(area, 192, 1536, 394);
        assert_eq!(placed.origin, NSPoint::new(1632.0, 661.0));
        assert_eq!(placed.size, NSSize::new(1536.0, 394.0));
    }

    #[test]
    fn a_point_on_the_right_or_upper_edge_belongs_to_the_next_screen() {
        let screen = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 50.0));
        assert!(contains(screen, NSPoint::new(0.0, 0.0)));
        assert!(contains(screen, NSPoint::new(99.5, 49.5)));
        assert!(!contains(screen, NSPoint::new(100.0, 10.0)));
        assert!(!contains(screen, NSPoint::new(10.0, 50.0)));
    }
}
