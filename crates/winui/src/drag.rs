// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Moving a tab with the mouse. The library does not tell where a tab is, but each one hears of the
//! pointer over it, and that is enough: the tab takes the place of the one it is dropped on.

use std::cell::Cell;

use kudari_core::sessions::SessionId;
use windows_reactor::PointerEventInfo;

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Under {
    Tab(SessionId),
    /// The bar beside the tabs.
    Beside,
}

/// The tab that the mouse holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    tab: SessionId,
    /// Where the button went down, from the left of the window.
    from: f64,
    /// Where the tab would go.
    over: Option<Under>,
}

/// How far the pointer moves before a click becomes more than that.
const CLICK: f64 = 5.0;

#[derive(Default)]
pub struct Drag(Cell<Option<Held>>);

impl Drag {
    pub fn hold(&self, tab: SessionId, from: f64) {
        self.0.set(Some(Held { tab, from, over: None }));
    }

    /// The pointer moved. Returns whether that changes what the bar shows.
    pub fn moved(&self, under: Under, info: &PointerEventInfo) -> bool {
        self.goes(under, info.window_x, info.is_left_button_pressed)
    }

    fn goes(&self, under: Under, x: f64, holds: bool) -> bool {
        let Some(mut held) = self.0.get() else {
            return false;
        };
        let before = held.over;
        // The button may have gone up where nothing of Kudari heard of it.
        if !holds {
            self.0.set(None);
            return before.is_some();
        }
        if before.is_none() && (x - held.from).abs() < CLICK {
            return false;
        }
        held.over = match under {
            Under::Tab(tab) => (tab != held.tab).then_some(under),
            // The buttons before the tabs lie on the bar as well.
            Under::Beside => (x > held.from).then_some(under),
        };
        self.0.set(Some(held));
        held.over != before
    }

    /// The pointer left the bar.
    pub fn left(&self) -> bool {
        let held = self.0.get();
        self.0.set(held.map(|held| Held { over: None, ..held }));
        held.is_some_and(|held| held.over.is_some())
    }

    /// The tab that is let go, and what it is dropped on.
    pub fn let_go(&self) -> Option<(SessionId, Under)> {
        let held = self.0.take()?;
        held.over.map(|over| (held.tab, over))
    }

    /// The tab at whose edge the bar shows where the one held would go, and whether that is its
    /// right edge.
    pub fn mark(&self, tabs: &[SessionId]) -> Option<(SessionId, bool)> {
        let held = self.0.get()?;
        let place = |tab: SessionId| tabs.iter().position(|other| *other == tab);
        match held.over? {
            Under::Tab(tab) => Some((tab, place(tab)? > place(held.tab)?)),
            Under::Beside => tabs.last().filter(|last| **last != held.tab).map(|last| (*last, true)),
        }
    }
}

/// The place that `App::drop_tab` wants for a tab dropped on another: that of the tab after it, as
/// counted before, or none for the end. Nothing at all where it stays.
#[expect(clippy::option_option, reason = "the end is a place as well")]
pub fn target(tabs: &[SessionId], tab: SessionId, under: Under) -> Option<Option<usize>> {
    let place = |tab: SessionId| tabs.iter().position(|other| *other == tab);
    let from = place(tab)?;
    let to = match under {
        Under::Tab(other) => place(other)?,
        Under::Beside => tabs.len().checked_sub(1)?,
    };
    let before = if to > from { to + 1 } else { to };
    (to != from).then_some(Some(before).filter(|before| *before < tabs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABS: [SessionId; 3] = [4, 7, 9];

    #[test]
    fn a_tab_takes_the_place_of_the_one_it_is_dropped_on() {
        assert_eq!(target(&TABS, 4, Under::Tab(7)), Some(Some(2)));
        assert_eq!(target(&TABS, 4, Under::Tab(9)), Some(None));
        assert_eq!(target(&TABS, 4, Under::Beside), Some(None));
        assert_eq!(target(&TABS, 9, Under::Tab(4)), Some(Some(0)));
        assert_eq!(target(&TABS, 9, Under::Tab(7)), Some(Some(1)));
        assert_eq!(target(&TABS, 9, Under::Beside), None, "it is the last one already");
        assert_eq!(target(&TABS, 7, Under::Tab(7)), None);
        assert_eq!(target(&TABS, 7, Under::Tab(1)), None, "a tab that closed meanwhile");
    }

    #[test]
    fn a_click_moves_no_tab() {
        let drag = Drag::default();
        drag.hold(4, 100.0);
        assert!(!drag.goes(Under::Tab(7), 103.0, true));
        assert_eq!(drag.let_go(), None);
        // Nor does a pointer without a tab.
        assert!(!drag.goes(Under::Tab(7), 300.0, true));
        assert_eq!(drag.let_go(), None);
    }

    #[test]
    fn the_bar_shows_where_the_tab_goes() {
        let drag = Drag::default();
        drag.hold(7, 100.0);
        assert!(drag.goes(Under::Tab(9), 150.0, true));
        assert!(!drag.goes(Under::Tab(9), 160.0, true), "nothing new");
        assert_eq!(drag.mark(&TABS), Some((9, true)));
        assert!(drag.goes(Under::Tab(7), 101.0, true), "back on its own place");
        assert_eq!(drag.mark(&TABS), None);
        assert!(drag.goes(Under::Tab(4), 50.0, true));
        assert_eq!(drag.mark(&TABS), Some((4, false)));
        assert!(
            drag.goes(Under::Beside, 10.0, true),
            "beside the buttons before the tabs"
        );
        assert_eq!(drag.mark(&TABS), None);
        assert!(drag.goes(Under::Beside, 900.0, true));
        assert_eq!(drag.mark(&TABS), Some((9, true)));
        assert!(drag.left() && drag.mark(&TABS).is_none());
        assert!(drag.goes(Under::Tab(4), 50.0, true));
        assert_eq!(drag.let_go(), Some((7, Under::Tab(4))));
        assert_eq!(drag.let_go(), None, "only once");
    }

    #[test]
    fn a_button_that_went_up_elsewhere_lets_go() {
        let drag = Drag::default();
        drag.hold(7, 100.0);
        assert!(drag.goes(Under::Tab(9), 150.0, true));
        assert!(drag.goes(Under::Tab(9), 150.0, false));
        assert!(!drag.goes(Under::Tab(4), 50.0, true));
        assert_eq!(drag.let_go(), None);
    }
}
