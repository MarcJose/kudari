// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The search bar between the terminals and the tabs.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::{gdk, glib};
use kudari_core::finder::{Finder, Switch};
use kudari_core::i18n::tr;
use kudari_core::sessions::TerminalId;
use kudari_core::surface::{Surface, Way};

use crate::services::Gnome;

/// What the user does with the bar.
#[derive(Clone, Debug)]
pub enum Wish {
    Typed(String),
    Find(Way),
    Switch(Switch),
    Close,
}

pub struct Search {
    pub widget: gtk::CenterBox,
    field: gtk::SearchEntry,
    switches: Vec<(Switch, gtk::ToggleButton)>,
    finder: RefCell<Option<Finder>>,
    /// The bar takes over what the core has, and nothing of that is from the user.
    updates: Cell<bool>,
}

fn dress(button: &impl IsA<gtk::Widget>, hint: &str) {
    button.add_css_class("flat");
    button.set_focus_on_click(false);
    button.set_tooltip_text(Some(hint));
}

impl Search {
    /// The bar, closed. `then` hears what the user wants.
    pub fn new(then: impl Fn(Wish) + Clone + 'static) -> Self {
        let field = gtk::SearchEntry::builder()
            .placeholder_text(tr("@info:placeholder", "Find…"))
            .search_delay(0)
            .hexpand(true)
            .build();
        // The text in an empty field is no name.
        field.update_property(&[gtk::accessible::Property::Label(&tr("@label", "Find in the terminal"))]);
        let row = gtk::Box::builder().spacing(6).hexpand(true).build();
        row.append(&field);
        let steps = gtk::Box::builder().css_classes(["linked"]).build();
        for (name, way, hint) in [
            ("go-up-symbolic", Way::Backwards, tr("@info:tooltip", "Find Previous")),
            ("go-down-symbolic", Way::Forwards, tr("@info:tooltip", "Find Next")),
        ] {
            let button = gtk::Button::from_icon_name(name);
            button.set_focus_on_click(false);
            button.set_tooltip_text(Some(&hint));
            let then = then.clone();
            button.connect_clicked(move |_| then(Wish::Find(way)));
            steps.append(&button);
        }
        row.append(&steps);
        // GNOME has no pictures for these.
        let switches = [
            ("Aa", Switch::Case, tr("@option:check", "Match Case")),
            (".*", Switch::Expression, tr("@option:check", "Regular Expression")),
            ("ab", Switch::Highlight, tr("@option:check", "Highlight All Matches")),
        ];
        let switches = switches.map(|(sign, switch, hint)| {
            let button = gtk::ToggleButton::with_label(sign);
            dress(&button, &hint);
            button.reset_relation(gtk::AccessibleRelation::LabelledBy);
            button.update_property(&[gtk::accessible::Property::Label(&hint)]);
            let then = then.clone();
            button.connect_clicked(move |_| then(Wish::Switch(switch)));
            row.append(&button);
            (switch, button)
        });
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        dress(&close, &tr("@info:tooltip", "Close Search"));
        close.connect_clicked(glib::clone!(
            #[strong]
            then,
            move |_| then(Wish::Close)
        ));

        field.connect_search_changed(glib::clone!(
            #[strong]
            then,
            move |field| then(Wish::Typed(field.text().into()))
        ));
        field.connect_activate(glib::clone!(
            #[strong]
            then,
            move |_| then(Wish::Find(Way::Forwards))
        ));
        field.connect_next_match(glib::clone!(
            #[strong]
            then,
            move |_| then(Wish::Find(Way::Forwards))
        ));
        field.connect_previous_match(glib::clone!(
            #[strong]
            then,
            move |_| then(Wish::Find(Way::Backwards))
        ));
        field.connect_stop_search(glib::clone!(
            #[strong]
            then,
            move |_| then(Wish::Close)
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, held| {
            let enter = matches!(key, gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter);
            if enter && held.contains(gdk::ModifierType::SHIFT_MASK) {
                then(Wish::Find(Way::Backwards));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        field.add_controller(keys);

        let width = adw::Clamp::builder()
            .maximum_size(560)
            .child(&row)
            .hexpand(true)
            .build();
        let widget = gtk::CenterBox::builder()
            .center_widget(&width)
            .end_widget(&close)
            .css_classes(["kudari-search"])
            .visible(false)
            .build();
        Self {
            widget,
            field,
            switches: switches.into(),
            finder: RefCell::default(),
            updates: Cell::default(),
        }
    }

    /// The terminal that it searches, while it is open.
    pub fn terminal(&self) -> Option<TerminalId> {
        self.finder.borrow().as_ref().map(|finder| finder.terminal)
    }

    /// Opens it, or gives it the keyboard if it is open.
    pub fn open(&self, terminal: TerminalId) {
        self.finder.borrow_mut().get_or_insert_with(|| Finder::new(terminal));
        self.update();
        self.widget.set_visible(true);
        self.field.grab_focus();
        self.field.select_region(0, -1);
    }

    /// Closes it, and takes the marks away.
    pub fn close(&self, surface: &mut Surface<Gnome>) {
        if let Some(finder) = self.finder.take() {
            surface.end_search(finder.terminal);
            self.widget.set_visible(false);
        }
    }

    /// Does what the user wants, for all but closing it.
    pub fn wish(&self, wish: Wish, surface: &mut Surface<Gnome>) {
        if self.updates.get() {
            return;
        }
        if let Some(finder) = &mut *self.finder.borrow_mut() {
            match wish {
                Wish::Typed(text) => finder.typed(surface, text),
                Wish::Find(way) => finder.find(surface, way),
                Wish::Switch(switch) => finder.switch(surface, switch),
                Wish::Close => {}
            }
        }
    }

    /// Shows what the search has now.
    pub fn update(&self) {
        let Some(finder) = self.finder.borrow().clone() else {
            return;
        };
        self.updates.set(true);
        if self.field.text() != finder.text {
            self.field.set_text(&finder.text);
        }
        if finder.failed {
            self.field.add_css_class("error");
        } else {
            self.field.remove_css_class("error");
        }
        for (switch, button) in &self.switches {
            button.set_active(finder.is_on(*switch));
        }
        self.updates.set(false);
    }
}
