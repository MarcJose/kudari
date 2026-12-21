// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the menus of the core, which are data, in the menus of GNOME.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use kudari_core::menus::{Item, Mark};
use kudari_core::sessions::SessionId;
use serde_json::Value;

/// The name of the actions of a menu for the widgets that show it.
const GROUP: &str = "kudari";

/// What the chosen one of several entries has as its state.
const CHOSEN: &str = "chosen";

/// Runs for the entry that the user picks, in the menu of a tab with that tab.
type Picked = Rc<dyn Fn(&Value, Option<SessionId>)>;

/// Shows menus, and tells what the user picks in them.
#[derive(Clone)]
pub struct Menus(Picked);

/// A menu as GNOME has it, with what its entries do.
struct Menu {
    model: gio::Menu,
    actions: gio::SimpleActionGroup,
    tab: Option<SessionId>,
    picked: Picked,
}

impl Menus {
    pub fn new(picked: impl Fn(&Value, Option<SessionId>) + 'static) -> Self {
        let picked = Rc::new(picked);
        // Once the menu is gone: it gives the keyboard back, and would take it from a dialog.
        Self(Rc::new(move |entry, tab| {
            let (picked, entry) = (picked.clone(), entry.clone());
            glib::idle_add_local_once(move || picked(&entry, tab));
        }))
    }

    /// For a button that opens it. A menu that changes needs another one: GTK keeps the submenus.
    pub fn popover(&self, menu: &Value, tab: Option<SessionId>) -> gtk::PopoverMenu {
        let menu = Menu::new(menu, tab, self.0.clone());
        let popover = gtk::PopoverMenu::from_model(Some(&menu.model));
        popover.insert_action_group(GROUP, Some(&menu.actions));
        if gtk::minor_version() < 24 {
            name_entries(popover.upcast_ref());
        }
        popover
    }

    /// Opens the menu at a place in `widget`, that of the `tab` if it is one.
    pub fn open(&self, menu: &Value, tab: Option<SessionId>, widget: &impl IsA<gtk::Widget>, place: (f64, f64)) {
        self.place(menu, tab, widget, place).popup();
    }

    /// The same for a menu that follows no click. GNOME gives it neither the mouse nor the keys then,
    /// so it takes them from the window.
    pub fn open_unasked(&self, menu: &Value, widget: &impl IsA<gtk::Widget>, place: (f64, f64)) {
        let popover = self.place(menu, None, widget, place);
        popover.set_autohide(false);
        let weak = popover.downgrade();
        let close = move || {
            if let Some(popover) = weak.upgrade() {
                popover.popdown();
            }
        };
        let keys = gtk::EventControllerKey::new();
        let escape = close.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                escape();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        popover.add_controller(keys);
        if let Some(window) = widget.root().and_downcast::<gtk::Window>() {
            // What is in the menu comes here as well, on its way there.
            let clicks = gtk::GestureClick::builder()
                .button(0)
                .propagation_phase(gtk::PropagationPhase::Capture)
                .build();
            let (weak, elsewhere) = (popover.downgrade(), close.clone());
            clicks.connect_pressed(move |clicks, _, _, _| {
                let surface = clicks.current_event().and_then(|event| event.surface());
                let own = weak.upgrade().and_then(|popover| popover.surface());
                if surface.is_some() && surface != own {
                    elsewhere();
                }
            });
            window.add_controller(clicks.clone());
            let left = window.connect_is_active_notify(move |window| {
                if !window.is_active() {
                    close();
                }
            });
            let ends = RefCell::new(Some(left));
            popover.connect_closed(move |_| {
                window.remove_controller(&clicks);
                if let Some(left) = ends.take() {
                    window.disconnect(left);
                }
            });
        }
        popover.popup();
        popover.child_focus(gtk::DirectionType::TabForward);
    }

    fn place(
        &self,
        menu: &Value,
        tab: Option<SessionId>,
        widget: &impl IsA<gtk::Widget>,
        (x, y): (f64, f64),
    ) -> gtk::PopoverMenu {
        let popover = self.popover(menu, tab);
        popover.set_parent(widget);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.connect_closed(|popover| {
            // The entry that the user picked still needs it.
            let popover = popover.clone();
            glib::idle_add_local_once(move || popover.unparent());
        });
        popover
    }
}

/// Before 4.24, GTK names an entry after its label, but has screen readers pass over that label. So
/// the entry has no name, unless the label counts.
fn name_entries(widget: &gtk::Widget) {
    let mut child = widget.first_child();
    while let Some(widget) = child {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            label.set_accessible_role(gtk::AccessibleRole::Label);
            label.update_property(&[gtk::accessible::Property::Label(&label.text())]);
        }
        name_entries(&widget);
        child = widget.next_sibling();
    }
}

impl Menu {
    fn new(menu: &Value, tab: Option<SessionId>, picked: Picked) -> Self {
        let shown = Self {
            model: gio::Menu::new(),
            actions: gio::SimpleActionGroup::new(),
            tab,
            picked,
        };
        shown.section(&shown.model, menu);
        shown
    }

    /// Fills `model` with the entries of `menu`, with a line where the menu has a separator.
    fn section(&self, model: &gio::Menu, menu: &Value) {
        let entries = menu.as_array().map_or_default(Vec::as_slice);
        for part in entries.split(|entry| entry["type"] == "separator") {
            let section = gio::Menu::new();
            for entry in part {
                let Item { text, enabled, mark } = Item::new(entry);
                // GTK takes a single one as the mark for a key.
                let text = text.replace('_', "__");
                if entry["type"] == "menu" {
                    let inside = gio::Menu::new();
                    self.section(&inside, &entry["entries"]);
                    section.append_submenu(Some(&text), &inside);
                    continue;
                }
                let name = format!("entry{}", self.actions.list_actions().len());
                let action = match mark {
                    Mark::Nothing => gio::SimpleAction::new(&name, None),
                    Mark::Tick(on) => gio::SimpleAction::new_stateful(&name, None, &on.to_variant()),
                    Mark::Choice(on) => {
                        let state = if on { CHOSEN } else { "" };
                        gio::SimpleAction::new_stateful(&name, Some(glib::VariantTy::STRING), &state.to_variant())
                    }
                };
                action.set_enabled(enabled);
                let (picked, entry, tab) = (self.picked.clone(), entry.clone(), self.tab);
                action.connect_activate(move |_, _| picked(&entry, tab));
                self.actions.add_action(&action);
                let item = gio::MenuItem::new(Some(&text), None);
                let target = matches!(mark, Mark::Choice(_)).then(|| CHOSEN.to_variant());
                item.set_action_and_target_value(Some(&format!("{GROUP}.{name}")), target.as_ref());
                section.append_item(&item);
            }
            if section.n_items() > 0 {
                model.append_section(None, &section);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    type Picks = Rc<RefCell<Vec<(Value, Option<SessionId>)>>>;

    fn text(model: &gio::MenuModel, place: i32) -> String {
        let text = model.item_attribute_value(place, "label", None);
        text.and_then(|text| text.get()).unwrap_or_default()
    }

    #[test]
    fn a_menu_has_the_entries_of_the_core_and_tells_the_picked_one() {
        let menu = json!([
            {"type": "action", "name": "keep-open", "text": "Keep _Open", "checkable": true, "checked": true},
            {"type": "separator"},
            {"type": "menu", "title": "Width", "entries": [
                {"type": "value", "kind": "width", "value": 10, "text": "10%"},
                {"type": "value", "kind": "width", "value": 20, "text": "20%", "checked": true},
            ]},
            {"type": "address", "text": "a&&b", "enabled": false},
        ]);
        let picks = Picks::default();
        let picked = picks.clone();
        let picked = move |entry: &Value, tab| picked.borrow_mut().push((entry.clone(), tab));
        let shown = Menu::new(&menu, Some(7), Rc::new(picked));
        assert_eq!(shown.model.n_items(), 2, "a section for each side of the line");
        let section = |place| shown.model.item_link(place, "section").unwrap();
        assert_eq!(text(&section(0), 0), "Keep __Open");
        assert_eq!(
            (text(&section(1), 0), text(&section(1), 1)),
            ("Width".into(), "a&b".into())
        );
        let widths = section(1).item_link(0, "submenu").unwrap();
        let widths = widths.item_link(0, "section").unwrap();
        assert_eq!((widths.n_items(), text(&widths, 1)), (2, "20%".into()));

        let state = |name: &str| shown.actions.action_state(name);
        assert_eq!(state("entry0"), Some(true.to_variant()));
        assert_eq!(state("entry1"), Some("".to_variant()));
        assert_eq!(state("entry2"), Some(CHOSEN.to_variant()));
        assert!(!shown.actions.is_action_enabled("entry3"));
        shown.actions.activate_action("entry1", Some(&CHOSEN.to_variant()));
        shown.actions.activate_action("entry3", None);
        assert_eq!(*picks.borrow(), [(menu[2]["entries"][0].clone(), Some(7))]);
    }
}
