// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The lower edge of the window, which changes its height as with other windows. This one has no edges
//! from GNOME, as it has no frame.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;

/// As much as the bar leaves free below its buttons.
const THICK: i32 = 5;

/// What the user does with the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    /// They drag it to this place below the upper edge of the window.
    At(f64),
    Gone,
}

/// The strip at the edge, which looks like what is below it.
pub fn new(then: impl Fn(Hold) + 'static) -> gtk::Box {
    let strip = gtk::Box::builder()
        .height_request(THICK)
        .valign(gtk::Align::End)
        .build();
    strip.set_cursor_from_name(Some("ns-resize"));
    let then = Rc::new(then);
    let drag = gtk::GestureDrag::new();
    drag.connect_drag_update(glib::clone!(
        #[strong]
        then,
        move |drag, _, _| {
            let native = drag.widget().and_then(|strip| strip.native());
            let place = drag.current_event().and_then(|event| event.position());
            if let Some((native, (_, y))) = native.zip(place) {
                // The strip moves along, so only the place in the window counts.
                then(Hold::At(y - native.surface_transform().1));
            }
        }
    ));
    // Also as something takes the mouse away.
    drag.connect_end(move |_, _| then(Hold::Gone));
    strip.add_controller(drag);
    strip
}
