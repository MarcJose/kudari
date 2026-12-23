// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the menus of the core, which are data, as menus of macOS.

use std::cell::OnceCell;

use kudari_core::actions::sequences;
use kudari_core::menus::{Item, Mark};
use kudari_core::sessions::SessionId;
use kudari_core::settings::Store;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOn, NSMenu, NSMenuItem, NSStatusItem, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSString};
use serde_json::Value;

use crate::keys;
use crate::post::{self, Mail};

/// Where a menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// At a point as the view of the terminals counts, which may be outside of it.
    At(f64, f64),
    /// Below the icon in the menu bar.
    Icon,
}

/// A menu of the core as macOS has it.
pub struct Menu {
    shown: Retained<NSMenu>,
    /// It takes what the user picks; the entries do not keep it.
    _target: Retained<Target>,
    pub place: Place,
}

impl Menu {
    /// The `menu` of the core, in the one of a tab for that `tab`.
    /// `store` has the shortcuts that the entries show.
    pub fn new(menu: &Value, tab: Option<SessionId>, place: Place, store: &dyn Store, mtm: MainThreadMarker) -> Self {
        let target = Target::new(mtm);
        let mut entries = Vec::new();
        let shown = build(menu, &mut entries, store, &target, mtm);
        let _ = target.ivars().set((entries, tab));
        Self {
            shown,
            _target: target,
            place,
        }
    }

    /// Opens the menu where it belongs in the `view` of the terminals, unless that is below the icon.
    /// It has the mouse and the keys until it closes, and this returns only then.
    pub fn pop_up(&self, view: &NSView) {
        if let Place::At(x, y) = self.place {
            self.shown
                .popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(x, y), Some(view));
        }
    }

    /// Opens the menu below the icon in the menu bar, as [`Self::pop_up`] does in a view.
    pub fn pop_up_below(&self, icon: &NSStatusItem) {
        let Some(button) = icon.button(self.shown.mtm()) else {
            return;
        };
        // An icon with a menu opens it for every click, so it has one only for this click.
        icon.setMenu(Some(&self.shown));
        // SAFETY: a click needs no sender.
        unsafe { button.performClick(None) };
        icon.setMenu(None);
    }

    /// Closes the menu, if it is open.
    pub fn close(&self) {
        self.shown.cancelTracking();
    }
}

/// Builds a menu and those within it. The tag of an item is the place of its entry in `entries`.
fn build(
    menu: &Value,
    entries: &mut Vec<Value>,
    store: &dyn Store,
    target: &Target,
    mtm: MainThreadMarker,
) -> Retained<NSMenu> {
    let shown = NSMenu::new(mtm);
    // The core tells which entries can be picked.
    shown.setAutoenablesItems(false);
    for entry in menu.as_array().map_or_default(Vec::as_slice) {
        let kind = entry.get("type").and_then(Value::as_str);
        if kind == Some("separator") {
            shown.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        }
        let Item { text, enabled, mark } = Item::new(entry);
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(&text));
        item.setEnabled(enabled);
        if let Mark::Tick(true) | Mark::Choice(true) = mark {
            item.setState(NSControlStateValueOn);
        }
        if kind == Some("menu") {
            let inside = build(
                entry.get("entries").unwrap_or(&Value::Null),
                entries,
                store,
                target,
                mtm,
            );
            item.setSubmenu(Some(&inside));
        } else {
            item.setTag(entries.len() as isize);
            entries.push(entry.clone());
            let name = entry.get("name").and_then(Value::as_str);
            let sequences = name.map_or_default(|name| sequences(store, name));
            if let Some(sequence) = sequences.first() {
                keys::show(sequence, &item);
            }
            // SAFETY: the target lives as long as the menu, and the method takes the item.
            unsafe {
                item.setTarget(Some(target));
                item.setAction(Some(sel!(picked:)));
            }
        }
        shown.addItem(&item);
    }
    shown
}

/// What the entries of a menu stand for, and the tab whose menu it is.
type Entries = (Vec<Value>, Option<SessionId>);

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OnceCell<Entries>]
    struct Target;

    // SAFETY: nothing of it has rules.
    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(picked:))]
        fn picked(&self, item: &NSMenuItem) {
            if let Some((entry, tab)) = self.entry(item.tag()) {
                post::send(Mail::Pick(entry, tab));
            }
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(OnceCell::new());
        // SAFETY: the initializer of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }

    fn entry(&self, tag: isize) -> Option<(Value, Option<SessionId>)> {
        let (entries, tab) = self.ivars().get()?;
        Some((entries.get(usize::try_from(tag).ok()?)?.clone(), *tab))
    }
}

#[cfg(test)]
mod tests {
    use objc2_app_kit::{NSControlStateValueOff, NSEventModifierFlags};
    use serde_json::json;

    use super::*;

    struct Own;

    impl Store for Own {
        fn read(&self, _: &str, _: &str, default: &str) -> String {
            default.to_owned()
        }

        fn write(&self, _: &str, _: &str, _: &str) {}

        fn own_shortcuts(&self) -> kudari_core::actions::Defaults {
            keys::SHORTCUTS
        }
    }

    #[test]
    fn an_entry_shows_its_shortcut() {
        // SAFETY: the menu never shows, and only this test knows it.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let menu = json!([
            { "type": "action", "name": "close-session", "text": "Close" },
            { "type": "action", "name": "none", "text": "None" },
        ]);
        let whole = Menu::new(&menu, None, Place::Icon, &Own, mtm);
        let close = whole.shown.itemAtIndex(0).unwrap();
        assert_eq!(close.keyEquivalent().to_string(), "w");
        let held = NSEventModifierFlags::Shift | NSEventModifierFlags::Command;
        assert_eq!(close.keyEquivalentModifierMask(), held);
        let none = whole.shown.itemAtIndex(1).unwrap();
        assert_eq!(none.keyEquivalent().to_string(), "");
    }

    #[test]
    fn a_menu_has_the_entries_of_the_core() {
        // SAFETY: the menu never shows, and only this test knows it.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let menu = json!([
            { "type": "action", "name": "a", "text": "Cut && Paste", "checkable": true, "checked": true },
            { "type": "separator" },
            { "type": "menu", "title": "Width", "entries": [
                { "type": "value", "kind": "width", "value": 50, "text": "50%", "checked": false },
                { "type": "value", "kind": "width", "value": 60, "text": "60%", "checked": true },
            ]},
            { "type": "action", "name": "b", "text": "Quit", "enabled": false },
        ]);
        let whole = Menu::new(&menu, Some(7), Place::At(0.0, 0.0), &Own, mtm);
        let shown = &whole.shown;
        let item = |menu: &NSMenu, index| menu.itemAtIndex(index).unwrap();
        assert_eq!(shown.numberOfItems(), 4);

        let first = item(shown, 0);
        assert_eq!(first.title().to_string(), "Cut & Paste");
        assert_eq!(first.state(), NSControlStateValueOn);
        assert!(first.isEnabled());
        assert!(item(shown, 1).isSeparatorItem());

        let width = item(shown, 2);
        assert_eq!(width.title().to_string(), "Width");
        let widths = width.submenu().unwrap();
        assert_eq!(item(&widths, 0).state(), NSControlStateValueOff);
        assert_eq!(item(&widths, 1).state(), NSControlStateValueOn);

        let last = item(shown, 3);
        assert!(!last.isEnabled());
        // Each item stands for its own entry, also behind those of a menu within.
        let entry = |item: &NSMenuItem| {
            let target = item.target().unwrap().downcast::<Target>().unwrap();
            target.entry(item.tag()).unwrap()
        };
        assert_eq!(entry(&first).0["name"], "a");
        assert_eq!(entry(&item(&widths, 1)), (menu[2]["entries"][1].clone(), Some(7)));
        assert_eq!(entry(&last).0["name"], "b");
    }
}
