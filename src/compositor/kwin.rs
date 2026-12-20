// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! `KWin` and Plasma answer over D-Bus.

use super::Compositor;
use crate::kde::{self, qs};

pub struct KWin;

impl Compositor for KWin {
    fn pointer_output(&self) -> Option<String> {
        crate::dbus::pointer_output()
    }

    fn active_output(&self) -> Option<String> {
        Some(kde::rk_active_output_name().to_string()).filter(|name| !name.is_empty())
    }

    fn work_area(&self, output: &str) -> Option<(i32, i32)> {
        size(&kde::rk_available_screen_rect(&qs(output)).to_string())
    }
}

/// The size from the `x,y,width,height` of `rk_available_screen_rect`.
fn size(text: &str) -> Option<(i32, i32)> {
    let numbers: Vec<i32> = text.split(',').filter_map(|value| value.parse().ok()).collect();
    match numbers[..] {
        [_, _, width, height] => Some((width, height)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_is_the_end_of_the_area() {
        assert_eq!(size("0,30,1920,1050"), Some((1920, 1050)));
        assert_eq!(size(""), None);
        assert_eq!(size("1,2,3"), None);
        for input in crate::fuzz::inputs(&["0,30,1920,1050"]) {
            let _ = size(&input);
        }
    }
}
