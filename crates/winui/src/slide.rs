// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The window slides down from the top edge of its screen and up again. Each step only moves it,
//! past `windows-reactor`, which would build the whole window anew.

use std::cell::Cell;
use std::time::{Duration, Instant};

use windows_sys::Win32::Graphics::Dwm::DwmFlush;

use crate::post::{self, Mail};
use crate::system::Handle;

/// How long the window slides, as with the Qt interface.
const TIME: Duration = Duration::from_millis(150);

/// A slide from one share of the window that shows to another, both from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slide {
    from: f64,
    to: f64,
    /// It waits at its beginning until then.
    began: Option<Instant>,
}

impl Slide {
    /// Fast at first and slower towards its end.
    fn shown(&self, now: Instant) -> f64 {
        let Some(began) = self.began else {
            return self.from;
        };
        let time = now.saturating_duration_since(began).as_secs_f64() / TIME.as_secs_f64();
        let left = 1.0 - time.min(1.0);
        self.to - (self.to - self.from) * left * left * left
    }

    fn is_over(&self, now: Instant) -> bool {
        self.began
            .is_some_and(|began| now.saturating_duration_since(began) >= TIME)
    }
}

/// Where the window belongs, and its slide there.
#[derive(Clone, Copy)]
struct Placed {
    window: Handle,
    place: [i32; 4],
    slide: Option<Slide>,
}

impl Placed {
    /// The top edge now: above that of the screen by what does not show yet.
    fn top(&self, now: Instant) -> i32 {
        let [_, top, _, height] = self.place;
        let shown = self.slide.map_or(1.0, |slide| slide.shown(now));
        top - ((1.0 - shown) * f64::from(height)).round() as i32
    }

    fn move_now(&self) {
        let [left, ..] = self.place;
        self.window.move_to(left, self.top(Instant::now()));
    }
}

thread_local! {
    static PLACED: Cell<Option<Placed>> = const { Cell::new(None) };
}

/// Puts the window at `place`, as far down as its slide is.
pub fn put(window: Handle, place: [i32; 4], above: bool) {
    let slide = PLACED.get().and_then(|placed| placed.slide);
    let placed = Placed { window, place, slide };
    PLACED.set(Some(placed));
    let [left, _, width, height] = place;
    window.place([left, placed.top(Instant::now()), width, height], above);
}

/// Has the window wait above the screen before it shows, or where it is on its way up.
pub fn prepare() {
    if let Some(mut placed) = PLACED.get() {
        let from = placed.slide.map_or(0.0, |slide| slide.shown(Instant::now()));
        placed.slide = Some(Slide {
            from,
            to: 1.0,
            began: None,
        });
        PLACED.set(Some(placed));
    }
}

/// Slides the window in, or out and hides it then.
pub fn start(opens: bool) {
    let Some(mut placed) = PLACED.get() else {
        return;
    };
    let now = Instant::now();
    placed.slide = Some(Slide {
        from: placed.slide.map_or(1.0, |slide| slide.shown(now)),
        to: if opens { 1.0 } else { 0.0 },
        began: Some(now),
    });
    PLACED.set(Some(placed));
    std::thread::spawn(move || {
        // Once for each frame of the desktop.
        while now.elapsed() < TIME {
            // SAFETY: takes nothing.
            if unsafe { DwmFlush() } < 0 {
                std::thread::sleep(Duration::from_millis(10));
            }
            post::send(Mail::Slide);
        }
    });
}

/// Ends a slide at once, with the window in its place.
pub fn stop() {
    if let Some(mut placed) = PLACED.get()
        && placed.slide.take().is_some()
    {
        PLACED.set(Some(placed));
        placed.move_now();
    }
}

/// The next step of the slide.
pub fn step() {
    let Some((mut placed, slide)) = PLACED
        .get()
        .and_then(|placed| placed.slide.map(|slide| (placed, slide)))
    else {
        return;
    };
    if !slide.is_over(Instant::now()) {
        placed.move_now();
        return;
    }
    placed.slide = None;
    // The window may ask for its place in these calls, so that is up to date before.
    PLACED.set(Some(placed));
    if slide.to > 0.0 {
        placed.move_now();
    } else {
        placed.window.show(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_comes_down_from_above_its_screen() {
        let began = Instant::now();
        let mut placed = Placed {
            window: Handle(0),
            place: [100, 40, 800, 600],
            slide: Some(Slide {
                from: 0.0,
                to: 1.0,
                began: None,
            }),
        };
        // It waits until it shows, however long that takes.
        assert_eq!(placed.top(began + TIME * 9), -560);
        placed.slide = placed.slide.map(|slide| Slide {
            began: Some(began),
            ..slide
        });
        let tops: Vec<i32> = (0..=10).map(|step| placed.top(began + TIME / 10 * step)).collect();
        assert!(tops.is_sorted() && tops.first() == Some(&-560), "{tops:?}");
        assert_eq!(placed.top(began + TIME), 40);
        assert!(placed.slide.is_some_and(|slide| slide.is_over(began + TIME)));
        assert!(!placed.slide.is_some_and(|slide| slide.is_over(began + TIME / 2)));
        placed.slide = None;
        assert_eq!(placed.top(began), 40);
    }

    #[test]
    fn a_slide_turns_where_the_window_is() {
        let began = Instant::now();
        let down = Slide {
            from: 0.0,
            to: 1.0,
            began: Some(began),
        };
        let half = began + TIME / 2;
        let up = Slide {
            from: down.shown(half),
            to: 0.0,
            began: Some(half),
        };
        assert!((up.shown(half) - down.shown(half)).abs() < 1e-9 && up.from > 0.5);
        assert!(up.shown(half + TIME).abs() < 1e-9);
    }
}
