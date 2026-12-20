// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Tells screen readers what a window shows. The toolkit tells them only that it has windows, so
//! this says what is in them: the text of the terminals, and the controls around it.
//!
//! Without a screen reader, nothing of it is put together.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use accesskit::{
    Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Live, Node, NodeId, Rect,
    Role, TextDirection, TextPosition, TextSelection, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use accesskit_unix::Adapter;
use cosmic::iced::advanced::widget::operation::{Focusable, Operation, Outcome, Scrollable};
use cosmic::iced::{Rectangle, Size, Vector, window};
use cosmic::widget::Id;
use kudari_core::reader::{Place, Reading};
use kudari_core::sessions::TerminalId;

use crate::post::{self, Mail};
use crate::window::Message;

/// What the node with this name is for screen readers. A control has the same name in the window.
fn node(name: impl Hash) -> NodeId {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    NodeId(hasher.finish())
}

/// Where the controls of a window are, and which one has the keyboard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    /// Not by their hashes: ids with the same name are equal, but have other ones.
    controls: Vec<(Id, Rectangle)>,
    /// All of the window.
    size: Size,
    /// Its name, or that of one inside or around it, the best first: not all widgets of the toolkit
    /// take a name.
    focused: Vec<Id>,
}

impl Places {
    fn of(&self, id: &Id) -> Option<Rectangle> {
        let mut controls = self.controls.iter();
        controls.find(|(known, _)| known == id).map(|(_, place)| *place)
    }
}

/// Looks for them in one window. The toolkit asks the widgets of all of them.
pub struct Survey {
    window: window::Id,
    here: bool,
    found: Places,
    /// How many there were when the area began that scrolls.
    before: usize,
    /// Those of them that have others inside. Where they have no name, buttons get one from the
    /// toolkit that nobody knows.
    areas: Vec<Id>,
}

impl Survey {
    pub fn new(window: window::Id) -> Self {
        Self {
            window,
            here: false,
            found: Places::default(),
            before: 0,
            areas: Vec::new(),
        }
    }

    fn at(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if let Some(id) = id.filter(|_| self.here) {
            self.found.controls.push((id.clone(), bounds));
        }
    }
}

impl Operation<Message> for Survey {
    fn set_window_id(&mut self, id: window::Id) {
        self.here = id == self.window;
    }

    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Message>)) {
        operate(self);
    }

    fn pre_operation(&mut self, _: Option<&Id>) {
        self.before = self.found.controls.len();
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if self.here {
            // The first one has all of the others inside.
            let size = &mut self.found.size;
            *size = Size::new(size.width.max(bounds.width), size.height.max(bounds.height));
        }
        self.at(id, bounds);
        self.areas.extend(id.filter(|_| self.here).cloned());
    }

    fn focusable(&mut self, id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if self.here && state.is_focused() {
            let known = |fits: fn(Rectangle, Rectangle) -> bool| {
                let mut known = self.areas.iter().rev();
                known.find(|id| self.found.of(id).is_some_and(|place| fits(place, bounds)))
            };
            let inside = known(|place, bounds| place.is_within(&bounds));
            let around = known(|place, bounds| bounds.is_within(&place));
            self.found.focused = [inside, id, around].into_iter().flatten().cloned().collect();
        }
        self.at(id, bounds);
    }

    fn scrollable(&mut self, _: Option<&Id>, _: Rectangle, _: Rectangle, moved: Vector, _: &mut dyn Scrollable) {
        for (_, place) in self.found.controls.iter_mut().skip(self.before) {
            *place = *place - moved;
        }
        self.before = self.found.controls.len();
    }

    fn finish(&self) -> Outcome<Message> {
        Outcome::Some(Message::Places(self.window, self.found.clone()))
    }
}

/// What a screen reader does with a control.
enum Does {
    Press(Message),
    Write(Box<dyn Fn(String) -> Message>),
}

/// What a window shows at one moment.
pub struct Scene<'a> {
    places: &'a Places,
    nodes: Vec<(NodeId, Node)>,
    does: Vec<(NodeId, Does)>,
    /// What has the keyboard for sure, what the toolkit says of it with its rank, and what has it
    /// otherwise.
    holds: Option<NodeId>,
    found: Option<(usize, NodeId)>,
    usual: Option<NodeId>,
    /// The terminals that the user typed in since their last output was said.
    typed: Vec<NodeId>,
}

impl<'a> Scene<'a> {
    pub fn new(places: &'a Places) -> Self {
        Self {
            places,
            nodes: Vec::new(),
            does: Vec::new(),
            holds: None,
            found: None,
            usual: None,
            typed: Vec::new(),
        }
    }

    /// Adds a control that is called `label`, and gives it for that which has it inside. The
    /// `name` is that of the widget as well, where one has the keyboard.
    pub fn add(&mut self, name: impl Into<String>, role: Role, label: impl Into<String>) -> NodeId {
        let name = name.into();
        let id = node(&name);
        let mut new = Node::new(role);
        let label = label.into();
        if role == Role::Label {
            new.set_value(label);
        } else if !label.is_empty() {
            new.set_label(label);
        }
        let widget = Id::from(name);
        // Without a place, screen readers would take it for something that never has one.
        let place = self.places.of(&widget).unwrap_or_default();
        new.set_bounds(area(place));
        let rank = self.places.focused.iter().position(|focused| *focused == widget);
        if let Some(rank) = rank.filter(|rank| self.found.is_none_or(|(best, _)| *rank < best)) {
            self.found = Some((rank, id));
        }
        self.nodes.push((id, new));
        id
    }

    /// Says more about a control.
    pub fn with(&mut self, id: NodeId, change: impl FnOnce(&mut Node)) -> NodeId {
        if let Some((_, node)) = self.nodes.iter_mut().rev().find(|(known, _)| *known == id) {
            change(node);
        }
        id
    }

    /// The control does something, if anything.
    pub fn press(&mut self, id: NodeId, message: impl Into<Option<Message>>) -> NodeId {
        let message = message.into();
        self.with(id, |node| match message {
            Some(_) => node.add_action(Action::Click),
            None => node.set_disabled(),
        });
        self.does.extend(message.map(|message| (id, Does::Press(message))));
        id
    }

    /// The control takes another value.
    pub fn write(&mut self, id: NodeId, message: impl Fn(String) -> Message + 'static) -> NodeId {
        self.with(id, |node| node.add_action(Action::SetValue));
        self.does.push((id, Does::Write(Box::new(message))));
        id
    }

    pub fn button(&mut self, name: impl Into<String>, label: impl Into<String>, message: Message) -> NodeId {
        let button = self.add(name, Role::Button, label);
        self.press(button, message)
    }

    /// Something that is on or off.
    pub fn switch(
        &mut self,
        name: impl Into<String>,
        label: impl Into<String>,
        is_on: bool,
        message: impl Into<Option<Message>>,
    ) -> NodeId {
        let switch = self.add(name, Role::CheckBox, label);
        self.with(switch, |node| node.set_toggled(Toggled::from(is_on)));
        self.press(switch, message)
    }

    /// A line of text that the user writes.
    pub fn field(&mut self, name: &str, role: Role, label: impl Into<String>, text: &str) -> NodeId {
        let field = self.add(name, role, label);
        let line = (name, "text");
        let mut run = Node::new(Role::TextRun);
        run.set_character_lengths(lengths(text));
        run.set_word_starts(words(text));
        run.set_value(text);
        self.nodes.push((node(line), run));
        self.with(field, |node| {
            node.set_value(text);
            node.set_children([self::node(line)]);
        })
    }

    pub fn group(&mut self, id: NodeId, children: Vec<NodeId>) -> NodeId {
        self.with(id, |node| node.set_children(children))
    }

    /// This has the keyboard, whatever the toolkit says: it takes a button that was clicked for it.
    pub fn hold(&mut self, id: NodeId) {
        self.holds = Some(id);
    }

    /// This has the keyboard unless the toolkit knows of another control.
    pub fn focus(&mut self, id: NodeId) {
        self.usual = Some(id);
    }

    /// A terminal with its text.
    pub fn terminal(&mut self, terminal: TerminalId, label: String, reading: &Reading) -> NodeId {
        let id = self.add(format!("terminal-{terminal}"), Role::Terminal, label);
        let mut lines = Vec::new();
        for (line, text) in reading.lines.iter().enumerate() {
            let columns = reading.columns.get(line).map_or_default(Vec::as_slice);
            let before = lines.len();
            for run in runs(text, columns) {
                lines.push((run_id(terminal, line, lines.len() - before), run.node(line, reading)));
            }
            // The parts of a long line know each other.
            let parts = lines.get_mut(before..).unwrap_or_default();
            let ids: Vec<_> = parts.iter().map(|(id, _)| *id).collect();
            for (number, (_, node)) in parts.iter_mut().enumerate() {
                if let Some(next) = ids.get(number + 1) {
                    node.set_next_on_line(*next);
                }
                if let Some(previous) = number.checked_sub(1).and_then(|number| ids.get(number)) {
                    node.set_previous_on_line(*previous);
                }
            }
        }
        let place = |(line, character): Place| TextPosition {
            node: run_id(terminal, line, character / MOST),
            character_index: character % MOST,
        };
        let cursor = reading.cursor.map(|cursor| (cursor, cursor));
        let selection = reading.selection.or(cursor).map(|(start, end)| TextSelection {
            anchor: place(start),
            focus: place(end),
        });
        self.with(id, |node| {
            node.set_children(lines.iter().map(|(id, _)| *id).collect::<Vec<_>>());
            if let Some(selection) = selection {
                node.set_text_selection(selection);
            }
            let ((x, y), (width, height)) = (reading.corner, reading.size);
            node.set_bounds(Rect::new(x, y, x + width, y + height));
        });
        self.nodes.extend(lines);
        if reading.typed {
            self.typed.push(id);
        }
        id
    }

    /// All of it in a window with this title. Screen readers say what is in `said`, which is new
    /// with each number.
    fn tree(mut self, title: String, mut children: Vec<NodeId>, said: Option<(u64, &str)>) -> (TreeUpdate, Vec<Doing>) {
        if let Some((number, text)) = said {
            let mut news = Node::new(Role::Label);
            news.set_value(text);
            news.set_live(Live::Polite);
            let id = node(("said", number));
            self.nodes.push((id, news));
            children.push(id);
        }
        let found = self.found.map(|(_, id)| id);
        let focus = self.holds.or(found).or(self.usual);
        let root = node("window");
        let mut window = Node::new(Role::Window);
        window.set_label(title);
        window.set_children(children);
        self.nodes.push((root, window));
        let update = TreeUpdate {
            nodes: self.nodes,
            tree: Some(TreeInfo::new(root)),
            tree_id: TreeId::ROOT,
            focus: focus.unwrap_or(root),
        };
        (
            update,
            self.does.into_iter().map(|(id, does)| Doing(id, does)).collect(),
        )
    }
}

struct Doing(NodeId, Does);

/// The text of a terminal, with its parts and the caret.
struct Text<'a> {
    parts: Vec<(NodeId, &'a str)>,
    caret: Option<TextPosition>,
}

impl<'a> Text<'a> {
    fn of(terminal: &Node, nodes: &HashMap<NodeId, &'a Node>) -> Self {
        let part = |id: &NodeId| Some((*id, nodes.get(id)?.value()?));
        Self {
            parts: terminal.children().iter().filter_map(part).collect(),
            caret: terminal.text_selection().map(|selection| selection.focus),
        }
    }

    /// The characters before the caret.
    fn offset(&self) -> Option<usize> {
        let caret = self.caret?;
        let before = self.parts.iter().take_while(|(id, _)| *id != caret.node);
        Some(before.map(|(_, text)| text.chars().count()).sum::<usize>() + caret.character_index)
    }

    /// Only what is around the caret is another text than before.
    fn echoes(&self, before: &Self) -> bool {
        let (Some(caret), Some(was)) = (self.caret, before.caret) else {
            return false;
        };
        let mut pairs = self.parts.iter().zip(&before.parts);
        self.parts.len() == before.parts.len()
            && caret.node == was.node
            && pairs.all(|(part, old)| part == old || (part.0 == old.0 && part.0 == caret.node))
    }
}

fn nodes(update: &TreeUpdate) -> HashMap<NodeId, &Node> {
    update.nodes.iter().map(|(id, node)| (*id, node)).collect()
}

/// The state between two others in which the terminals with new output have no text.
///
/// The output is said on its own, but the adapter tells of each text that is another one too, so
/// screen readers would say it twice, and all of the screen once it scrolls. It tells of none
/// that comes or goes as a whole. The echo of a key is left to it, as Orca says no key before its
/// letter is there: it could be one of a password.
fn between(before: &TreeUpdate, now: &TreeUpdate, typed: &[NodeId]) -> Option<TreeUpdate> {
    let (old, new) = (nodes(before), nodes(now));
    let mut state = before.clone();
    let mut gone = HashSet::new();
    let terminals = state.nodes.iter_mut().filter(|(_, node)| node.role() == Role::Terminal);
    for (id, node) in terminals {
        let Some(next) = new.get(id) else { continue };
        let (was, is) = (Text::of(node, &old), Text::of(next, &new));
        if was.parts == is.parts || (typed.contains(id) && is.echoes(&was)) {
            continue;
        }
        gone.extend(node.children().iter().copied());
        node.clear_children();
        // The adapter tells of a caret that moved by the place in its line alone.
        if was.offset() != is.offset() || node.text_selection() != next.text_selection() {
            node.clear_text_selection();
        }
    }
    state.nodes.retain(|(id, _)| !gone.contains(id));
    (!gone.is_empty()).then_some(state)
}

fn area(place: Rectangle) -> Rect {
    let (x, y) = (f64::from(place.x), f64::from(place.y));
    Rect::new(x, y, x + f64::from(place.width), y + f64::from(place.height))
}

/// How many bytes each character has.
fn lengths(text: &str) -> Vec<u8> {
    text.chars().map(|letter| letter.len_utf8() as u8).collect()
}

/// Where words begin, of at most [`MOST`] characters.
fn words(text: &str) -> Vec<u8> {
    let mut blank = true;
    let starts = text.chars().enumerate().filter_map(|(at, letter)| {
        let before = std::mem::replace(&mut blank, letter.is_whitespace());
        (before && !blank).then(|| u8::try_from(at).ok()).flatten()
    });
    starts.collect()
}

/// The most characters of a run: more, and the places of its words would have no number.
const MOST: usize = 200;

fn run_id(terminal: TerminalId, line: usize, part: usize) -> NodeId {
    node(("line", terminal, line, part))
}

/// A part of a line.
struct Run<'a> {
    text: String,
    /// The column of each character, and last of the end.
    columns: &'a [usize],
    breaks: bool,
}

/// The parts of a line, with the break at its end. The last line has one as well: a cursor after the
/// text has the place of the break.
fn runs<'a>(text: &str, columns: &'a [usize]) -> Vec<Run<'a>> {
    let letters: Vec<_> = text.chars().collect();
    let count = letters.len() / MOST + 1;
    (0..count)
        .map(|part| {
            let (start, end) = (part * MOST, ((part + 1) * MOST).min(letters.len()));
            let breaks = part + 1 == count;
            let mut text: String = letters.get(start..end).unwrap_or_default().iter().collect();
            if breaks {
                text.push('\n');
            }
            Run {
                text,
                columns: columns.get(start..=end).unwrap_or_default(),
                breaks,
            }
        })
        .collect()
}

impl Run<'_> {
    fn node(&self, line: usize, reading: &Reading) -> Node {
        let (width, height) = reading.cell;
        let first = self.columns.first().copied().unwrap_or(0);
        let last = self.columns.last().copied().unwrap_or(0);
        let x = |column: usize| reading.corner.0 + column as f64 * width;
        let y = reading.corner.1 + line as f64 * height;
        let mut node = Node::new(Role::TextRun);
        node.set_value(self.text.as_str());
        node.set_text_direction(TextDirection::LeftToRight);
        node.set_character_lengths(lengths(&self.text));
        node.set_word_starts(words(&self.text));
        node.set_bounds(Rect::new(x(first), y, x(last + usize::from(self.breaks)), y + height));
        let steps = self.columns.windows(2);
        let steps = steps.filter_map(|step| Some((step.first()? - first, step.last()? - step.first()?)));
        // The break is where the next character goes.
        let end = self.breaks.then_some((last - first, 1));
        let (places, widths): (Vec<_>, Vec<_>) = steps
            .chain(end)
            .map(|(place, wide)| ((place as f64 * width) as f32, (wide as f64 * width) as f32))
            .unzip();
        node.set_character_positions(places);
        node.set_character_widths(widths);
        node
    }
}

/// What a screen reader asks of a window. All of it comes from another thread.
struct Listener {
    window: window::Id,
    listens: Arc<AtomicBool>,
}

impl Listener {
    fn turned(&self, listens: bool) {
        self.listens.store(listens, Ordering::Relaxed);
        post::send(Mail::Reader);
    }
}

impl ActivationHandler for Listener {
    /// The tree comes from the thread of the window.
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.turned(true);
        None
    }
}

impl DeactivationHandler for Listener {
    fn deactivate_accessibility(&mut self) {
        self.turned(false);
    }
}

impl ActionHandler for Listener {
    fn do_action(&mut self, request: ActionRequest) {
        post::send(Mail::Reads(self.window, request));
    }
}

/// The connection of a window to the screen readers.
pub struct Reader {
    adapter: Adapter,
    listens: Arc<AtomicBool>,
    /// Where the controls were last.
    places: Places,
    /// What the window had last, to look for the places anew with other controls.
    known: HashSet<NodeId>,
    /// What screen readers know.
    told: Option<TreeUpdate>,
    does: Vec<Doing>,
    /// Counts what was said.
    said: u64,
    last: Option<String>,
    focused: bool,
}

impl Reader {
    pub fn new(window: window::Id) -> Self {
        let listens = Arc::new(AtomicBool::new(false));
        let listener = || Listener {
            window,
            listens: listens.clone(),
        };
        Self {
            adapter: Adapter::new(listener(), listener(), listener()),
            places: Places::default(),
            known: HashSet::new(),
            told: None,
            does: Vec::new(),
            said: 0,
            last: None,
            focused: false,
            listens,
        }
    }

    pub fn places(&self) -> Places {
        self.places.clone()
    }

    pub fn listens(&self) -> bool {
        self.listens.load(Ordering::Relaxed)
    }

    /// The window got the keyboard or lost it.
    pub fn focus(&mut self, focused: bool) {
        if std::mem::replace(&mut self.focused, focused) != focused {
            self.adapter.update_window_focus_state(focused);
        }
    }

    /// Tells what the window shows now, and says the text. Gives whether it has other controls
    /// than before.
    pub fn show(&mut self, title: String, scene: (Scene, Vec<NodeId>), said: Option<String>) -> bool {
        if said.is_some() {
            self.said += 1;
            self.last = said;
        }
        let (mut scene, children) = scene;
        let typed = std::mem::take(&mut scene.typed);
        let said = self.last.as_deref().map(|text| (self.said, text));
        let (update, does) = scene.tree(title, children, said);
        let news = node(("said", self.said));
        let known = update.nodes.iter().map(|(id, _)| *id).filter(|id| *id != news);
        let known: HashSet<_> = known.collect();
        let changed = self.known != known;
        self.known = known;
        self.does = does;
        let quiet = self.told.as_ref().and_then(|told| between(told, &update, &typed));
        // All of it, as a screen reader that came just now begins with it.
        if let Some(quiet) = quiet {
            self.adapter.update_if_active(|| quiet);
        }
        self.adapter.update_if_active(|| update.clone());
        self.told = Some(update);
        changed
    }

    /// The window has another size, and its controls other places, to look for after the next
    /// [`Self::show`].
    pub fn resized(&mut self) {
        self.known.clear();
    }

    /// Where the controls are now.
    pub fn found(&mut self, places: Places) {
        let all = area(Rectangle::with_size(places.size));
        self.adapter.set_root_window_bounds(all, all);
        self.places = places;
    }

    /// What comes of the wish of a screen reader.
    pub fn answer(&self, request: &ActionRequest) -> Option<Message> {
        answer(&self.does, request)
    }
}

fn answer(does: &[Doing], request: &ActionRequest) -> Option<Message> {
    let mut does = does.iter().filter(|Doing(id, _)| *id == request.target_node);
    does.find_map(|Doing(_, does)| match (request.action, does, &request.data) {
        (Action::Click, Does::Press(message), _) => Some(message.clone()),
        (Action::SetValue, Does::Write(write), Some(ActionData::Value(text))) => Some(write(text.to_string())),
        (Action::SetValue, Does::Write(write), Some(ActionData::NumericValue(number))) => {
            Some(write(format!("{number:.0}")))
        }
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use accesskit_atspi_common as atspi;
    use atspi::{Event, ObjectEvent};
    use cosmic::iced::Point;
    use cosmic::iced::widget::scrollable::{AbsoluteOffset, RelativeOffset};

    use super::*;

    const WINDOW: &str = "window";

    fn tree(scene: Scene, children: Vec<NodeId>) -> (HashMap<NodeId, Node>, NodeId) {
        let (update, _) = scene.tree("Kudari".into(), children, None);
        assert_eq!(update.tree.unwrap().root, node(WINDOW));
        let count = update.nodes.len();
        let nodes: HashMap<_, _> = update.nodes.into_iter().collect();
        assert_eq!(nodes.len(), count, "each has an id of its own");
        for inside in nodes.values().flat_map(Node::children) {
            assert!(nodes.contains_key(inside));
        }
        (nodes, update.focus)
    }

    fn reading(text: &[&str]) -> Reading {
        let lines: Vec<String> = text.iter().copied().map(str::to_owned).collect();
        Reading {
            columns: lines.iter().map(|line| (0..=line.chars().count()).collect()).collect(),
            lines,
            corner: (4.0, 2.0),
            cell: (10.0, 20.0),
            size: (800.0, 100.0),
            ..Reading::default()
        }
    }

    /// All of the text, as a screen reader puts it together.
    fn text(nodes: &HashMap<NodeId, Node>, terminal: NodeId) -> String {
        let runs = nodes[&terminal].children().iter().map(|id| nodes[id].value().unwrap());
        runs.collect()
    }

    #[test]
    fn a_terminal_has_a_run_for_each_line() {
        let places = Places::default();
        let mut scene = Scene::new(&places);
        let mut reading = reading(&["$ für x", ""]);
        // The ü takes two columns here, as a wide character does.
        reading.columns[0] = vec![0, 1, 2, 3, 5, 6, 7, 8];
        reading.cursor = Some((0, 7));
        let terminal = scene.terminal(3, "shell".into(), &reading);
        let (nodes, _) = tree(scene, vec![terminal]);
        assert_eq!(text(&nodes, terminal), "$ für x\n\n");
        let line = &nodes[&nodes[&terminal].children()[0]];
        assert_eq!(line.character_lengths(), [1, 1, 1, 2, 1, 1, 1, 1]);
        assert_eq!(line.word_starts(), [0, 2, 6]);
        assert_eq!(line.bounds(), Some(Rect::new(4.0, 2.0, 94.0, 22.0)));
        assert!(line.text_direction().is_some(), "or no character has a place");
        let places = line.character_positions().unwrap();
        assert_eq!(places, [0.0, 10.0, 20.0, 30.0, 50.0, 60.0, 70.0, 80.0]);
        assert_eq!(line.character_widths().unwrap()[3..], [20.0, 10.0, 10.0, 10.0, 10.0]);
        let cursor = nodes[&terminal].text_selection().unwrap();
        assert_eq!(cursor.anchor, cursor.focus);
        assert_eq!((cursor.focus.node, cursor.focus.character_index), (run_id(3, 0, 0), 7));
        assert_eq!(nodes[&terminal].bounds(), Some(Rect::new(4.0, 2.0, 804.0, 102.0)));
    }

    /// Notes what the adapter tells screen readers of the text.
    #[derive(Clone, Default)]
    struct Told(Arc<Mutex<Vec<String>>>);

    impl Told {
        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
        }
    }

    impl atspi::AdapterCallback for Told {
        fn register_interfaces(&self, _: &atspi::Adapter, _: atspi::FullNodeId, _: atspi::InterfaceSet) {}

        fn unregister_interfaces(&self, _: &atspi::Adapter, _: atspi::FullNodeId, _: atspi::InterfaceSet) {}

        fn emit_event(&self, _: &atspi::Adapter, event: Event) {
            let Event::Object { event, .. } = event else { return };
            let told = match event {
                ObjectEvent::TextInserted { content, .. } => format!("+{content}"),
                ObjectEvent::TextRemoved { content, .. } => format!("-{content}"),
                ObjectEvent::CaretMoved(offset) => format!("at {offset}"),
                ObjectEvent::Announcement(text, _) => format!("says {text}"),
                _ => return,
            };
            self.0.lock().unwrap().push(told);
        }
    }

    impl ActionHandler for Told {
        fn do_action(&mut self, _: ActionRequest) {}
    }

    #[test]
    fn output_is_told_once_and_an_echo_as_it_comes() {
        let shows = |text: &[&str], cursor, typed, said: Option<(u64, &str)>| {
            let places = Places::default();
            let mut scene = Scene::new(&places);
            let reading = Reading {
                cursor: Some(cursor),
                typed,
                ..reading(text)
            };
            let terminal = scene.terminal(1, "shell".into(), &reading);
            scene.hold(terminal);
            let typed = std::mem::take(&mut scene.typed);
            (scene.tree("Kudari".into(), vec![terminal], said).0, typed)
        };
        let told = Told::default();
        let (mut last, _) = shows(&["$", ""], (0, 1), false, None);
        let context = atspi::AppContext::new(None);
        let bounds = atspi::WindowBounds::default();
        let mut adapter = atspi::Adapter::new(&context, told.clone(), last.clone(), true, bounds, told.clone());
        told.take();
        let mut tells = |(next, typed): (TreeUpdate, Vec<NodeId>)| {
            if let Some(quiet) = between(&last, &next, &typed) {
                adapter.update(quiet);
            }
            adapter.update(next.clone());
            last = next;
            told.take()
        };
        assert_eq!(tells(shows(&["$ l", ""], (0, 3), true, None)), ["+ l", "at 3"], "a key");
        assert_eq!(
            tells(shows(&["$", ""], (0, 1), true, None)),
            ["- l", "at 1"],
            "taken back"
        );
        assert_eq!(tells(shows(&["$ l", "one"], (1, 3), true, None)), ["at 7"], "a command");
        let said = Some((1, "one"));
        assert_eq!(tells(shows(&["$ l", "one"], (1, 3), false, said)), ["says one"]);
        assert_eq!(
            tells(shows(&["one", "two"], (1, 3), false, said)),
            [""; 0],
            "it scrolled"
        );
        assert_eq!(
            tells(shows(&["one", "2 %"], (1, 3), false, said)),
            [""; 0],
            "none of the user"
        );
        assert_eq!(
            tells(shows(&["one", "2 %"], (0, 0), false, said)),
            ["at 0"],
            "only the caret"
        );
        assert_eq!(tells(shows(&["one"], (0, 3), true, said)), ["at 3"], "another size");
        assert_eq!(
            tells(shows(&["a", "%"], (1, 1), false, said)),
            ["at 3"],
            "another place, as far in"
        );
        assert_eq!(
            tells(shows(&["four", "%"], (1, 1), false, said)),
            ["at 6"],
            "as far in its line"
        );
    }

    #[test]
    fn a_long_line_has_parts_that_know_each_other() {
        let places = Places::default();
        let mut scene = Scene::new(&places);
        let long = format!("{} end", "a".repeat(2 * MOST));
        let mut reading = reading(&[&long]);
        reading.selection = Some(((0, 5), (0, 2 * MOST + 1)));
        let terminal = scene.terminal(1, String::new(), &reading);
        let (nodes, _) = tree(scene, vec![terminal]);
        assert_eq!(text(&nodes, terminal), format!("{long}\n"));
        let parts = nodes[&terminal].children();
        assert_eq!(parts.len(), 3);
        for pair in parts.windows(2) {
            assert_eq!(nodes[&pair[0]].next_on_line(), Some(pair[1]));
            assert_eq!(nodes[&pair[1]].previous_on_line(), Some(pair[0]));
        }
        assert_eq!(
            nodes[&parts[2]].word_starts(),
            [1],
            "the rest of the line is no word of its own"
        );
        let selection = nodes[&terminal].text_selection().unwrap();
        assert_eq!((selection.anchor.node, selection.anchor.character_index), (parts[0], 5));
        assert_eq!((selection.focus.node, selection.focus.character_index), (parts[2], 1));
    }

    #[test]
    fn what_has_the_keyboard_is_told() {
        let focused = |focused: &[&'static str], holds: bool| {
            let places = Places {
                focused: focused.iter().copied().map(Id::new).collect(),
                ..Places::default()
            };
            let mut scene = Scene::new(&places);
            let parts = ["around", "inside", "field"].map(|name| scene.add(name, Role::Button, name));
            scene.focus(parts[2]);
            if holds {
                scene.hold(parts[0]);
            }
            let (nodes, focus) = tree(scene, parts.to_vec());
            nodes[&focus].label().unwrap().to_owned()
        };
        assert_eq!(focused(&["inside", "around"], false), "inside", "the best name");
        assert_eq!(focused(&["unknown", "around"], false), "around");
        assert_eq!(focused(&[], false), "field");
        assert_eq!(focused(&["inside"], true), "around", "for sure");
        let places = Places::default();
        assert_eq!(tree(Scene::new(&places), Vec::new()).1, node(WINDOW), "nothing has it");
    }

    #[test]
    fn a_screen_reader_presses_and_writes() {
        let places = Places::default();
        let mut scene = Scene::new(&places);
        let button = scene.button("button", "Find", Message::CloseSearch);
        let off = scene.switch("off", "Off", false, None);
        let field = scene.field("field", Role::TextInput, "Text", "old text");
        scene.write(field, Message::Typed);
        let (update, does) = scene.tree(String::new(), vec![button, off, field], Some((4, "news")));
        let ask = |target_node, action, data| {
            let request = ActionRequest {
                action,
                target_tree: TreeId::ROOT,
                target_node,
                data,
            };
            answer(&does, &request)
        };
        assert!(matches!(ask(button, Action::Click, None), Some(Message::CloseSearch)));
        assert!(ask(button, Action::SetValue, None).is_none());
        assert!(ask(off, Action::Click, None).is_none(), "it does not work now");
        let text = ActionData::Value("new".into());
        assert!(matches!(ask(field, Action::SetValue, Some(text)), Some(Message::Typed(text)) if text == "new"));
        let number = ActionData::NumericValue(41.8);
        assert!(matches!(ask(field, Action::SetValue, Some(number)), Some(Message::Typed(text)) if text == "42"));
        let nodes: HashMap<_, _> = update.nodes.into_iter().collect();
        assert!(nodes[&off].is_disabled() && !nodes[&button].is_disabled());
        assert_eq!(nodes[&off].toggled(), Some(Toggled::False));
        let news = nodes.values().find(|node| node.live() == Some(Live::Polite)).unwrap();
        assert_eq!(news.value(), Some("news"));
    }

    struct Keyboard(bool);

    impl Focusable for Keyboard {
        fn is_focused(&self) -> bool {
            self.0
        }

        fn focus(&mut self) {}

        fn unfocus(&mut self) {}
    }

    struct Area;

    impl Scrollable for Area {
        fn snap_to(&mut self, _: RelativeOffset<Option<f32>>) {}

        fn scroll_to(&mut self, _: AbsoluteOffset<Option<f32>>) {}

        fn scroll_by(&mut self, _: AbsoluteOffset, _: Rectangle, _: Rectangle) {}
    }

    #[test]
    fn what_scrolled_has_another_place() {
        let mut look = Survey::new(window::Id::unique());
        look.here = true;
        let place = |y| Rectangle::new(Point::new(0.0, y), Size::new(50.0, 10.0));
        let names = ["above", "inside", "below"].map(Id::new);
        look.container(Some(&names[0]), place(5.0));
        look.pre_operation(None);
        look.container(Some(&names[1]), place(300.0));
        let moved = Vector::new(0.0, 200.0);
        look.scrollable(None, place(0.0), place(0.0), moved, &mut Area);
        look.container(Some(&names[2]), place(400.0));
        let places = names.map(|name| look.found.of(&name).unwrap().y as i32);
        assert_eq!(places, [5, 100, 400], "only that inside of the area");
    }

    #[test]
    fn the_places_are_those_of_one_window() {
        let (here, other) = (window::Id::unique(), window::Id::unique());
        let mut look = Survey::new(here);
        let place = |y: f32, height: f32| Rectangle::new(Point::new(10.0, y), Size::new(100.0, height));
        let (row, page, stranger) = (Id::new("row"), Id::new("page"), Id::unique());
        look.set_window_id(other);
        look.container(Some(&Id::new("elsewhere")), place(0.0, 5.0));
        look.set_window_id(here);
        look.container(Some(&page), place(0.0, 500.0));
        look.container(Some(&row), place(300.0, 20.0));
        look.focusable(Some(&Id::unique()), place(290.0, 40.0), &mut Keyboard(false));
        assert_eq!(look.found.focused, []);
        // A button around the row, which the toolkit gives a name of its own.
        look.focusable(Some(&stranger), place(290.0, 40.0), &mut Keyboard(true));
        assert_eq!(look.found.focused, [row.clone(), stranger, page.clone()]);
        // The scene asks with an id of its own for the same name.
        let mut scene = Scene::new(&look.found);
        let known = ["row", "elsewhere"].map(|name| scene.add(name, Role::Button, name));
        let (nodes, focus) = tree(scene, known.to_vec());
        assert_eq!(nodes[&known[0]].bounds(), Some(Rect::new(10.0, 300.0, 110.0, 320.0)));
        assert_eq!(nodes[&known[1]].bounds(), Some(Rect::ZERO));
        assert_eq!(focus, known[0]);
        assert_eq!(look.found.size, Size::new(100.0, 500.0));
        assert!(matches!(look.finish(), Outcome::Some(Message::Places(id, _)) if id == here));
    }
}
