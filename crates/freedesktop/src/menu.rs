// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! A menu of the core as `com.canonical.dbusmenu`, which the trays of all desktops read.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde_json::Value;
use zbus::object_server::SignalEmitter;
use zbus::{OwnedVariant, Structure, Variant, fdo, interface};

use crate::Event;

pub type Properties = HashMap<String, OwnedVariant>;
type Layout = (i32, Properties, Vec<OwnedVariant>);

/// An entry, whose number is its place among all of them. The first one is the menu itself.
#[derive(Default)]
struct Node {
    entry: Value,
    inside: Vec<i32>,
}

#[derive(Default)]
struct State {
    revision: u32,
    menu: Value,
    nodes: Vec<Node>,
}

/// The menu, which the icon and its thread share.
#[derive(Clone, Default)]
pub struct Menu(Arc<Mutex<State>>);

fn add(entry: &Value, inside: &Value, nodes: &mut Vec<Node>) -> i32 {
    let place = nodes.len();
    nodes.push(Node {
        entry: entry.clone(),
        inside: Vec::new(),
    });
    let list = inside.as_array().map_or_default(Vec::as_slice);
    let numbers = list
        .iter()
        .map(|entry| add(entry, entry.get("entries").unwrap_or(&Value::Null), nodes))
        .collect();
    if let Some(node) = nodes.get_mut(place) {
        node.inside = numbers;
    }
    i32::try_from(place).unwrap_or_default()
}

/// What differs from the defaults of an entry.
fn properties(entry: &Value) -> Vec<(&'static str, Variant<'static>)> {
    let is = |name: &str| entry.get(name).and_then(Value::as_bool);
    let kind = entry.get("type").and_then(Value::as_str);
    if kind == Some("separator") {
        return vec![("type", "separator".into())];
    }
    let label = entry.get("text").or_else(|| entry.get("title")).and_then(Value::as_str);
    let mut all = Vec::new();
    if let Some(label) = label {
        // An underscore marks the key of the entry.
        let label = label.replace("&&", "&").replace('_', "__");
        all.push(("label", label.into()));
    }
    if is("enabled") == Some(false) {
        all.push(("enabled", false.into()));
    }
    // The values of a menu are one of several.
    let mark = match kind {
        Some("menu") | None => {
            all.push(("children-display", "submenu".into()));
            None
        }
        Some("value") => Some("radio"),
        _ => is("checkable").filter(|can| *can).map(|_| "checkmark"),
    };
    if let Some(mark) = mark {
        all.push(("toggle-type", mark.into()));
        all.push(("toggle-state", i32::from(is("checked") == Some(true)).into()));
    }
    all
}

impl State {
    fn node(&self, number: i32) -> fdo::Result<&Node> {
        let node = usize::try_from(number).ok().and_then(|number| self.nodes.get(number));
        node.ok_or_else(|| fdo::Error::InvalidArgs(format!("there is no entry {number}")))
    }

    fn properties(&self, number: i32, names: &[String]) -> fdo::Result<Properties> {
        let wanted = |name: &str| names.is_empty() || names.iter().any(|it| it == name);
        let all = properties(&self.node(number)?.entry).into_iter();
        all.filter(|(name, _)| wanted(name))
            .map(|(name, value)| Ok((name.to_owned(), value.try_to_owned()?)))
            .collect()
    }

    /// The entry with those inside, down to `depth` menus, or all of them if that is negative.
    fn layout(&self, number: i32, depth: i32, names: &[String]) -> fdo::Result<Layout> {
        let inside = if depth == 0 {
            &[][..]
        } else {
            &self.node(number)?.inside
        };
        let inside = inside.iter().map(|number| {
            let layout = self.layout(*number, depth - 1, names)?;
            let value = Variant::from(Structure::from(layout));
            Ok(value.try_to_owned()?)
        });
        let inside = inside.collect::<fdo::Result<_>>()?;
        Ok((number, self.properties(number, names)?, inside))
    }
}

impl Menu {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes another menu. Gives its revision if it differs.
    pub fn set(&self, menu: Value) -> Option<u32> {
        let mut state = self.lock();
        if state.menu == menu {
            return None;
        }
        let mut nodes = Vec::new();
        add(&Value::Null, &menu, &mut nodes);
        *state = State {
            revision: state.revision + 1,
            menu,
            nodes,
        };
        Some(state.revision)
    }
}

/// The menu on the bus.
pub struct Served {
    pub menu: Menu,
    pub on_event: Arc<dyn Fn(Event) + Send + Sync>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl Served {
    fn get_layout(&self, parent: i32, depth: i32, names: Vec<String>) -> fdo::Result<(u32, Layout)> {
        let state = self.menu.lock();
        Ok((state.revision, state.layout(parent, depth, &names)?))
    }

    fn get_group_properties(&self, numbers: Vec<i32>, names: Vec<String>) -> Vec<(i32, Properties)> {
        let state = self.menu.lock();
        let all = 0..i32::try_from(state.nodes.len()).unwrap_or_default();
        let numbers = if numbers.is_empty() { all.collect() } else { numbers };
        let known = numbers.into_iter();
        known
            .filter_map(|number| Some((number, state.properties(number, &names).ok()?)))
            .collect()
    }

    fn get_property(&self, number: i32, name: String) -> fdo::Result<OwnedVariant> {
        let mut found = self.menu.lock().properties(number, std::slice::from_ref(&name))?;
        let unknown = || fdo::Error::InvalidArgs(format!("{name} has its default"));
        found.remove(&name).ok_or_else(unknown)
    }

    fn event(&self, number: i32, event: String, _data: Variant<'_>, _time: u32) -> fdo::Result<()> {
        let entry = self.menu.lock().node(number)?.entry.clone();
        if event == "clicked" {
            (self.on_event)(Event::Picked(entry));
        }
        Ok(())
    }

    fn event_group(&self, events: Vec<(i32, String, Variant<'_>, u32)>) -> Vec<i32> {
        let events = events.into_iter();
        events
            .filter_map(|(number, event, data, time)| self.event(number, event, data, time).err().map(|_| number))
            .collect()
    }

    /// Never: each change is told as it happens.
    fn about_to_show(&self, number: i32) -> fdo::Result<bool> {
        self.menu.lock().node(number).map(|_| false)
    }

    fn about_to_show_group(&self, numbers: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        let state = self.menu.lock();
        let unknown = numbers.into_iter().filter(|number| state.node(*number).is_err());
        (Vec::new(), unknown.collect())
    }

    #[zbus(signal)]
    pub async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> &'static str {
        "ltr"
    }

    #[zbus(property)]
    fn status(&self) -> &'static str {
        "normal"
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }
}
