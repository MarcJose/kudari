// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the menus of the core, which are data, in the menus of Windows.

use std::rc::Rc;

use serde_json::Value;
use windows_reactor::{Key, MenuItem};

/// The items of a menu, and the entries they stand for: the key of an item is the place of its
/// entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entries {
    pub items: Vec<MenuItem>,
    entries: Rc<Vec<Value>>,
}

impl Entries {
    pub fn new(menu: &Value) -> Self {
        let mut entries = Vec::new();
        let items = items(menu, &mut entries);
        Self {
            items,
            entries: Rc::new(entries),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The entry of a clicked item.
    pub fn find(&self, key: &Key) -> Option<Value> {
        self.entries
            .iter()
            .enumerate()
            .find(|(place, _)| key_of(*place) == *key)
            .map(|(_, entry)| entry.clone())
    }
}

fn key_of(place: usize) -> Key {
    Key::from(place.to_string())
}

fn items(menu: &Value, entries: &mut Vec<Value>) -> Vec<MenuItem> {
    let list = menu.as_array().map_or_default(Vec::as_slice);
    list.iter()
        .map(|entry| {
            let text = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
            let is = |name: &str, usually: bool| entry.get(name).and_then(Value::as_bool).unwrap_or(usually);
            let key = key_of(entries.len());
            entries.push(entry.clone());
            match text("type") {
                "separator" => MenuItem::separator(key),
                "menu" => {
                    let inside = entry.get("entries").cloned().unwrap_or_default();
                    MenuItem::submenu(key, label(text("title")), items(&inside, entries))
                }
                _ => {
                    // The library has no items with a check mark of their own.
                    let checked = if is("checked", false) { "\u{2713}  " } else { "" };
                    let label = format!("{checked}{}", label(text("text")));
                    if is("enabled", true) {
                        MenuItem::item(key, label)
                    } else {
                        MenuItem::disabled(key, label)
                    }
                }
            }
        })
        .collect()
}

/// The menus of Windows show a text as it is, so the mark for a plain `&` goes.
fn label(text: &str) -> String {
    text.replace("&&", "&")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_click_finds_its_entry_in_a_submenu_too() {
        let menu = json!([
            {"type": "action", "name": "keep-open", "text": "Keep Open", "checked": true},
            {"type": "separator"},
            {"type": "menu", "title": "Width", "entries": [{"type": "value", "kind": "width", "value": 10, "text": "10%"}]},
            {"type": "address", "text": "a&&b", "enabled": false},
        ]);
        let entries = Entries::new(&menu);
        let expected = [
            MenuItem::item("0", "\u{2713}  Keep Open"),
            MenuItem::separator("1"),
            MenuItem::submenu("2", "Width", [MenuItem::item("3", "10%")]),
            MenuItem::disabled("4", "a&b"),
        ];
        assert_eq!(entries.items, expected);
        assert_eq!(entries.find(&Key::from("3")).unwrap()["value"], 10);
        assert_eq!(entries.find(&Key::from("9")), None);
    }
}
