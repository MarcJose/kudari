// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Shows the menus of the core, which are data, in the menus of COSMIC: windows of their own that
//! may reach out of that of Kudari.

use std::collections::HashMap;

use accesskit::{NodeId, Role, Toggled};
use cosmic::iced::advanced::widget::{Operation, Tree, Widget, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, layout, mouse, overlay, renderer};
use cosmic::iced::{Event, Length, Point, Rectangle, Size, Vector, window};
use cosmic::widget::{self, menu};
use cosmic::{Element, Renderer, Theme};
use kudari_core::sessions::SessionId;
use serde_json::Value;

use crate::reader::Scene;
use crate::window::Message;

/// An entry of a menu: its place among all of the menu, those in other ones included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick(usize);

impl menu::Action for Pick {
    type Message = Message;

    fn message(&self) -> Message {
        Message::Pick(*self)
    }
}

type Item = menu::Item<Pick, String>;

/// A menu and the entries that its items stand for.
#[derive(Default)]
pub struct Menu {
    entries: Vec<Value>,
    trees: Vec<menu::Tree<Message>>,
    width: u16,
}

impl Menu {
    pub fn new(menu: &Value) -> Self {
        let mut entries = Vec::new();
        let items = items(menu, &mut entries);
        // About what a letter takes, and what is beside the text.
        let letters = entries.iter().map(|entry| label(entry).chars().count()).max();
        Self {
            width: u16::try_from(90 + 8 * letters.unwrap_or(0)).map_or(480, |width| width.clamp(200, 480)),
            entries,
            trees: menu::items(&HashMap::new(), items),
        }
    }

    pub fn entry(&self, Pick(place): Pick) -> Option<&Value> {
        self.entries.get(place)
    }

    /// What screen readers know of the menu. The toolkit tells nothing of the entry that the
    /// pointer is on, so the menu has the keyboard.
    pub fn scene(&self, scene: &mut Scene) -> NodeId {
        // Those inside of an entry come right after it.
        fn entries(scene: &mut Scene, rest: &mut impl Iterator<Item = (usize, Value)>, count: usize) -> Vec<NodeId> {
            let mut nodes = Vec::new();
            for _ in 0..count {
                let Some((place, entry)) = rest.next() else {
                    break;
                };
                let (item, kind) = (item(&entry), entry.get("type").and_then(Value::as_str));
                let role = match (kind, &item.checked) {
                    (Some("separator"), _) => Role::Splitter,
                    (_, Some(_)) => Role::MenuItemCheckBox,
                    _ => Role::MenuItem,
                };
                let node = scene.add(format!("menu-{place}"), role, label(&entry));
                if let Some(checked) = item.checked {
                    scene.with(node, |node| node.set_toggled(Toggled::from(checked)));
                }
                match kind {
                    Some("separator") => {}
                    Some("menu") => {
                        let inside = entry.get("entries").and_then(Value::as_array).map_or(0, Vec::len);
                        let inside = entries(scene, rest, inside);
                        scene.group(node, inside);
                    }
                    _ => {
                        scene.press(node, item.enabled.then_some(Message::Picks(Pick(place))));
                    }
                }
                nodes.push(node);
            }
            nodes
        }
        let mut rest = self.entries.iter().cloned().enumerate();
        let inside = entries(scene, &mut rest, usize::MAX);
        let menu = scene.add("menu", Role::Menu, "");
        scene.hold(menu);
        scene.group(menu, inside)
    }
}

/// The text of an entry. The menus of COSMIC show it as it is, so the mark for a plain `&` goes.
fn label(entry: &Value) -> String {
    let text = entry.get("text").or_else(|| entry.get("title"));
    text.and_then(Value::as_str).unwrap_or_default().replace("&&", "&")
}

/// How an entry shows.
struct Shown {
    enabled: bool,
    /// Nothing for one without a tick.
    checked: Option<bool>,
}

fn item(entry: &Value) -> Shown {
    let is = |name: &str| entry.get(name).and_then(Value::as_bool);
    // A signal is sent, the other values are one of several.
    let is_value = entry.get("type").and_then(Value::as_str) == Some("value") && entry["kind"] != "signal";
    let ticks = is("checkable") == Some(true) || is_value;
    Shown {
        enabled: is("enabled") != Some(false),
        checked: ticks.then(|| is("checked") == Some(true)),
    }
}

fn items(menu: &Value, entries: &mut Vec<Value>) -> Vec<Item> {
    let list = menu.as_array().map_or_default(Vec::as_slice);
    list.iter()
        .map(|entry| {
            let pick = Pick(entries.len());
            entries.push(entry.clone());
            match entry.get("type").and_then(Value::as_str) {
                Some("separator") => Item::Divider,
                Some("menu") => {
                    let inside = entry.get("entries").unwrap_or(&Value::Null);
                    Item::Folder(label(entry), items(inside, entries))
                }
                _ => {
                    let Shown { enabled, checked } = item(entry);
                    let item = menu::Entry::new(label(entry), pick).enabled(enabled);
                    Item::Entry(match checked {
                        Some(checked) => item.checked(checked),
                        None => item,
                    })
                }
            }
        })
        .collect()
}

/// Where a menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Pointer,
    At(Point),
    /// At the bar, as from the keyboard: at its left end or its right one.
    Bar {
        right: bool,
    },
}

/// The menu that shows or showed last.
#[derive(Default)]
pub struct Popup {
    pub menu: Menu,
    /// The tab whose menu it is.
    pub tab: Option<SessionId>,
    place: Option<Place>,
    /// Counts the menus, so that each opens once.
    number: u64,
}

impl Popup {
    pub fn open(&mut self, menu: Menu, tab: Option<SessionId>, place: Place) {
        self.menu = menu;
        self.tab = tab;
        self.place = Some(place);
        self.number += 1;
    }
}

/// Lies over the window and opens the menus that the app wants. The toolkit opens a menu only as
/// the right mouse button goes up over a widget, so that is what its widget hears; of the real
/// mouse it hears everything else.
pub struct Opener<'a> {
    menu: Element<'a, Message>,
    place: Option<Place>,
    number: u64,
}

impl Opener<'_> {
    pub fn new(popup: &Popup, window: window::Id) -> Self {
        let space = widget::space::horizontal().width(Length::Fill).height(Length::Fill);
        let menu = widget::context_menu(space, popup.place.map(|_| popup.menu.trees.clone()))
            .window_id(window)
            .item_width(menu::ItemWidth::Uniform(popup.menu.width))
            .on_surface_action(Message::Surface);
        Self {
            menu: menu.into(),
            place: popup.place,
            number: popup.number,
        }
    }
}

/// The number of the menu that opened last, and that of the menu whose state the tree holds.
struct Opened {
    last: u64,
    shape: u64,
}

impl Widget<Message, Theme, Renderer> for Opener<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Opened>()
    }

    fn state(&self) -> tree::State {
        // What opened in an earlier window does not open again.
        tree::State::new(Opened {
            last: self.number,
            shape: self.number,
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.menu)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        let opened = tree.state.downcast_mut::<Opened>();
        if opened.shape != self.number {
            // The toolkit keeps what it knows of the entries of a menu, and stumbles over it in
            // another one.
            opened.shape = self.number;
            tree.children = self.children();
        }
        tree.diff_children(std::slice::from_mut(&mut self.menu));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        let Some(tree) = tree.children.first_mut() else {
            return layout::atomic(limits, Length::Fill, Length::Fill);
        };
        self.menu.as_widget_mut().layout(tree, renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Some(below) = tree.children.first_mut() else {
            return;
        };
        let click = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right));
        if *event != click {
            self.menu
                .as_widget_mut()
                .update(below, event, layout, cursor, renderer, clipboard, shell, viewport);
        }
        let opened = tree.state.downcast_mut::<Opened>();
        let Some(place) = self.place.filter(|_| opened.last != self.number) else {
            return;
        };
        if !matches!(event, Event::Window(window::Event::RedrawRequested(_))) {
            return;
        }
        opened.last = self.number;
        let bounds = layout.bounds();
        let bottom = bounds.y + bounds.height - 1.0;
        let point = match place {
            Place::Pointer => cursor.position().unwrap_or_else(|| bounds.center()),
            Place::At(point) => point,
            Place::Bar { right: false } => Point::new(bounds.x, bottom),
            Place::Bar { right: true } => Point::new(bounds.x + bounds.width - 1.0, bottom),
        };
        let point = Point::new(
            point.x.clamp(bounds.x, bounds.x + bounds.width - 1.0),
            point.y.clamp(bounds.y, bottom),
        );
        // It would keep the event, which the widgets below need as well.
        let mut messages = Vec::new();
        self.menu.as_widget_mut().update(
            below,
            &click,
            layout,
            mouse::Cursor::Available(point),
            renderer,
            clipboard,
            &mut Shell::new(&mut messages),
            viewport,
        );
        for message in messages {
            shell.publish(message);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(tree) = tree.children.first() {
            self.menu
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }
}

impl<'a> From<Opener<'a>> for Element<'a, Message> {
    fn from(opener: Opener<'a>) -> Self {
        Element::new(opener)
    }
}

/// Around the tabs and their buttons:
///
/// - Keeps the keys from them. They are for the terminals, also after a click on a tab or a button,
///   which would take Tab and Return otherwise.
/// - Finds the tab of a click with the right button, which the tabs of the toolkit tell only with a
///   menu of their own for each of them. The same place with the middle button, which closes a tab,
///   has it.
/// - Ends a click only where it began. For the toolkit, a button that goes up over the cross of a
///   tab closes it, also after selecting text in a terminal.
/// - Tells as a click ends.
/// - Tells what the wheel scrolls, which the area for the mouse of the toolkit does twice.
pub struct Clicks<'a>(pub Element<'a, Message>);

/// Where the left button went down, while it is.
struct Pressed(Option<Point>);

/// How far the mouse may slip during a click.
const SLIP: f32 = 12.0;

impl Widget<Message, Theme, Renderer> for Clicks<'_> {
    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.0.as_widget().size_hint()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Pressed>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Pressed(None))
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.0)]
    }

    fn diff(&mut self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_mut(&mut self.0));
    }

    fn layout(&mut self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        match tree.children.first_mut() {
            Some(tree) => self.0.as_widget_mut().layout(tree, renderer, limits),
            None => layout::Node::default(),
        }
    }

    fn operate(&mut self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, operation: &mut dyn Operation) {
        if let Some(tree) = tree.children.first_mut() {
            self.0.as_widget_mut().operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        mut cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let Some(below) = tree.children.first_mut() else {
            return;
        };
        let inside = self.0.as_widget_mut();
        let pressed = tree.state.downcast_mut::<Pressed>();
        let mut clicked = false;
        match event {
            Event::Keyboard(_) => return,
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.is_over(layout.bounds()) {
                    shell.publish(Message::Scroll(*delta));
                    shell.capture_event();
                }
                return;
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                pressed.0 = cursor.position_over(layout.bounds());
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                clicked = is_click(pressed.0.take(), cursor.position());
                if !clicked {
                    // Beside all of them, so that the one that it began on lets go.
                    cursor = mouse::Cursor::Unavailable;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Right)) => {
                let middle = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle));
                let mut found = Vec::new();
                let mut aside = Shell::new(&mut found);
                inside.update(
                    below, &middle, layout, cursor, renderer, clipboard, &mut aside, viewport,
                );
                if let Some(Message::Close(tab)) = found.pop() {
                    shell.publish(Message::TabMenu(tab));
                    shell.capture_event();
                    return;
                }
            }
            _ => {}
        }
        inside.update(below, event, layout, cursor, renderer, clipboard, shell, viewport);
        if clicked {
            shell.publish(Message::Clicked);
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        tree.children.first().map_or_else(mouse::Interaction::default, |tree| {
            let inside = self.0.as_widget();
            inside.mouse_interaction(tree, layout, cursor, viewport, renderer)
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(tree) = tree.children.first() {
            let inside = self.0.as_widget();
            inside.draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let tree = tree.children.first_mut()?;
        let inside = self.0.as_widget_mut();
        inside.overlay(tree, layout, renderer, viewport, translation)
    }

    fn drag_destinations(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        rectangles: &mut cosmic::iced::core::clipboard::DndDestinationRectangles,
    ) {
        if let Some(tree) = tree.children.first() {
            self.0.as_widget().drag_destinations(tree, layout, renderer, rectangles);
        }
    }
}

/// Whether a button that went down at one place and up at another one clicked there.
fn is_click(down: Option<Point>, up: Option<Point>) -> bool {
    down.zip(up).is_some_and(|(down, up)| down.distance(up) <= SLIP)
}

impl<'a> From<Clicks<'a>> for Element<'a, Message> {
    fn from(clicks: Clicks<'a>) -> Self {
        Element::new(clicks)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_click_ends_where_it_began() {
        let at = |x: f32| Some(Point::new(x, 20.0));
        assert!(is_click(at(100.0), at(104.0)));
        assert!(!is_click(at(100.0), at(160.0)));
        assert!(!is_click(None, at(100.0)), "it began over a terminal");
        assert!(!is_click(at(100.0), None));
    }

    #[test]
    fn a_pick_finds_its_entry_in_a_submenu_too() {
        let menu = json!([
            {"type": "action", "name": "keep-open", "text": "Keep Open", "checkable": true, "checked": true},
            {"type": "separator"},
            {"type": "menu", "title": "Width", "entries": [{"type": "value", "kind": "width", "value": 10, "text": "10%"}]},
            {"type": "address", "text": "a&&b", "enabled": false},
        ]);
        let mut entries = Vec::new();
        let items = items(&menu, &mut entries);
        let [_, Item::Divider, Item::Folder(title, inside), _] = items.as_slice() else {
            panic!("other items")
        };
        assert_eq!((title.as_str(), inside.len()), ("Width", 1));
        assert_eq!(entries.len(), 5);

        let menu = Menu::new(&menu);
        assert_eq!((menu.trees.len(), menu.width), (4, 200));
        let at = |place| menu.entry(Pick(place));
        assert_eq!(at(3).unwrap()["value"], 10);
        assert_eq!(at(4).unwrap()["text"], "a&&b");
        assert_eq!(at(5), None);
    }
}
