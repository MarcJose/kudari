// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings in a window of their own, laid out as those of COSMIC: the pages on the left, one
//! page on the right. What is on the pages comes from the core.

use std::collections::HashMap;
use std::time::Duration;

use accesskit::{Node, NodeId, Orientation, Role, Toggled};
use cosmic::app::Task;
use cosmic::cctk::sctk::reexports::csd_frame::WindowState;
use cosmic::iced::advanced::widget::operate;
use cosmic::iced::advanced::widget::operation::{Operation, Outcome, Scrollable, focusable, scrollable};
use cosmic::iced::core::event::PlatformSpecific;
use cosmic::iced::core::event::wayland::{self, WindowEvent};
use cosmic::iced::widget::scrollable::AbsoluteOffset;
use cosmic::iced::{
    Alignment, Background, Color, Event, Length, Padding, Rectangle, Size, Vector, event, keyboard, window,
};
use cosmic::widget::color_picker::{ColorPickerModel, ColorPickerUpdate, color_button};
use cosmic::widget::segmented_button::{Entity, SingleSelectModel};
use cosmic::widget::tooltip::{Position, tooltip};
use cosmic::widget::{self, Id, button, icon, list, text_editor, text_input};
use cosmic::{Element, command, theme};
use kudari_core::dialogs::Dialog;
use kudari_core::i18n::{tr, tr_plain};
use kudari_core::input::{Key, Modifiers};
use kudari_core::pages::{self, Choice, Control, Group, Page, Row, Surroundings};
use kudari_core::preferences::{self, Preferences, Shortcut, TOGGLE, Turn, Values};
use kudari_core::runner::Front;
use kudari_core::search::SHORTCUTS;
use kudari_core::services::{Services, Startup};
use kudari_core::shortcuts;
use kudari_core::surface::Surface;

use crate::reader::{Places, Reader, Scene};
use crate::services::Cosmic;
use crate::{dialogs, fonts, keys, window as kudari};

/// How long the page marks what the search found.
const MARK: Duration = Duration::from_secs(3);
const SIZE: Size = Size::new(960.0, 680.0);
const SMALLEST: Size = Size::new(640.0, 400.0);

#[derive(Clone, Debug)]
pub enum Message {
    /// The window is there.
    Opened,
    Page(Entity),
    Search(String),
    Choose(usize),
    /// The mark with this number was there long enough.
    Unmark(u32),
    Set(&'static str, String),
    Write(&'static str, String),
    WriteNumber(&'static str, String, i32, i32),
    /// The field with a text or a number is done.
    Written(&'static str),
    /// Another number by so much, between two ends.
    Step(&'static str, i32, i32, i32),
    Lines(&'static str, text_editor::Action),
    Turn(Turn),
    /// Asks for another color of a setting, which a dialog names.
    Color(&'static str, String),
    Picker(ColorPickerUpdate),
    Picked(bool),
    /// Asks before the settings of Yakuake replace these.
    AskImport,
    Import(bool),
    Record(&'static str),
    /// A press on the button that waits for keys.
    Waits,
    Shortcut(&'static str, Vec<String>),
    Drag,
    Minimize,
    Maximize,
    Close,
    Heard(window::Id, Heard),
}

/// What reaches a window beside its widgets.
#[derive(Clone, Debug)]
pub enum Heard {
    Focus(bool),
    /// As large as the screen allows, so without round corners.
    Maximized(bool),
    Closed,
    Tab {
        back: bool,
    },
    Find,
    /// Whether no widget took it.
    Escape(bool),
    /// Keys for a shortcut, or nothing for some that cannot be one.
    Keys(Option<String>),
}

impl Message {
    /// Whether the window `id` is gone with it, or is to go.
    fn closes(&self, id: window::Id) -> bool {
        match self {
            Self::Close => true,
            Self::Heard(of, Heard::Closed) => *of == id,
            _ => false,
        }
    }

    /// Whether Escape closes the window `id`. It leaves a field, the search or the colors first.
    fn closes_by_key(&self, id: window::Id, query: &str, colors: bool) -> bool {
        matches!(self, Self::Heard(of, Heard::Escape(true)) if *of == id) && query.is_empty() && !colors
    }
}

/// What the pages ask of COSMIC.
struct Around<'a>(&'a Cosmic);

impl Surroundings for Around<'_> {
    fn services(&self) -> &dyn Services {
        self.0
    }

    fn fonts(&self) -> Vec<String> {
        fonts::fixed()
    }

    /// None: the colors follow COSMIC.
    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    /// Nothing: the shortcuts are a page.
    fn shortcuts_text(&self) -> String {
        String::new()
    }

    fn can_import(&self) -> bool {
        self.0.can_import()
    }
}

/// The color that a dialog asks for.
struct Coloring {
    key: &'static str,
    label: String,
    picker: ColorPickerModel,
}

pub struct Settings {
    pub id: window::Id,
    state: Preferences,
    pages: SingleSelectModel,
    /// The page as it was when it opened. Nothing for the shortcuts.
    page: Option<Page>,
    values: Values,
    shortcuts: Vec<Shortcut>,
    /// The texts with several lines on the page.
    lines: HashMap<&'static str, text_editor::Content>,
    coloring: Option<Coloring>,
    /// The question before an import.
    question: Option<Dialog>,
    marks: u32,
    focused: bool,
    maximized: bool,
    /// COSMIC shows it already.
    pub is_open: bool,
    /// COSMIC blurs what shines through.
    blurred: bool,
    pub height: f32,
    pub reader: Reader,
}

fn scroll() -> Id {
    Id::new("settings-page")
}

fn field() -> Id {
    Id::new("settings-search")
}

fn found() -> Id {
    Id::new("settings-found")
}

/// The picture of a page, of those that COSMIC has.
fn picture(page: &str) -> &'static str {
    match page {
        "window" => "preferences-window-management-symbolic",
        "behavior" => "preferences-system-symbolic",
        "appearance" => "preferences-appearance-symbolic",
        "terminal" => "utilities-terminal-symbolic",
        "terminal-behavior" => "input-mouse-symbolic",
        "security" => "security-high-symbolic",
        _ => "input-keyboard-symbolic",
    }
}

impl Settings {
    /// A window that opens on a page, or on the first one.
    pub fn open(page: Option<&str>, surface: &Surface<Cosmic>) -> (Self, Task<kudari::Message>) {
        let (id, opens) = window::open(window::Settings {
            size: SIZE,
            min_size: Some(SMALLEST),
            decorations: false,
            transparent: true,
            resize_border: 8,
            platform_specific: window::settings::PlatformSpecific {
                application_id: <kudari::Kudari as cosmic::Application>::APP_ID.to_owned(),
                ..Default::default()
            },
            ..window::Settings::default()
        });
        let mut pages = SingleSelectModel::default();
        for (id, title) in Preferences::pages() {
            let picture = icon::from_name(picture(id)).size(16).icon();
            pages.insert().text(title).icon(picture).data(id);
        }
        let mut new = Self {
            id,
            state: Preferences::new(page),
            pages,
            page: None,
            values: Values::new(&surface.runner),
            shortcuts: Vec::new(),
            lines: HashMap::new(),
            coloring: None,
            question: None,
            marks: 0,
            focused: true,
            maximized: false,
            is_open: false,
            blurred: false,
            height: SIZE.height,
            reader: Reader::new(id),
        };
        new.turned(surface);
        (
            new,
            opens.map(|_| cosmic::Action::App(kudari::Message::Settings(Message::Opened))),
        )
    }

    /// Has what shines through blurred where the theme is translucent.
    pub fn shape(&mut self) -> Task<kudari::Message> {
        // Before that, COSMIC would not hear of it.
        let wanted = self.is_open && theme::active().transparent;
        if std::mem::replace(&mut self.blurred, wanted) == wanted {
            Task::none()
        } else if wanted {
            window::enable_blur(self.id)
        } else {
            window::disable_blur(self.id)
        }
    }

    /// Takes over what the user was writing, before the window is gone.
    pub fn ends(&mut self, surface: &mut Surface<Cosmic>) {
        self.state.written(None, surface);
    }

    /// The settings changed, here or elsewhere.
    pub fn refresh(&mut self, surface: &Surface<Cosmic>) {
        self.values = Values::new(&surface.runner);
        self.shortcuts = preferences::shortcuts(surface.runner.front());
    }

    /// Another page is open.
    fn turned(&mut self, surface: &Surface<Cosmic>) {
        self.refresh(surface);
        let id = self.state.page();
        self.page = pages::page(id, &Around(surface.runner.front()));
        let entry = self.pages.iter().find(|entry| self.pages.data(*entry) == Some(&id));
        if let Some(entry) = entry {
            self.pages.activate(entry);
        }
        let groups = self.page.iter().flat_map(|page| &page.groups);
        let rows = groups.flat_map(|group| &group.rows);
        self.lines = rows
            .filter(|row| row.control == Control::Lines)
            .map(|row| (row.key, text_editor::Content::with_text(&self.values.text(row.key))))
            .collect();
    }

    /// The start of the page.
    fn up(&self) -> Task<kudari::Message> {
        let start = AbsoluteOffset {
            x: Some(0.0),
            y: Some(0.0),
        };
        self.operate(scrollable::scroll_to(scroll(), start))
    }

    /// Lets an operation at the widgets of this window alone.
    fn operate(&self, operation: impl Operation<kudari::Message> + 'static) -> Task<kudari::Message> {
        operate(Within {
            window: self.id,
            here: false,
            operation: Box::new(operation),
        })
        .map(cosmic::Action::App)
    }

    pub fn update(&mut self, message: Message, surface: &mut Surface<Cosmic>) -> Task<kudari::Message> {
        let task = match message {
            Message::Opened => {
                self.is_open = true;
                Task::none()
            }
            Message::Page(entry) => {
                self.state.written(None, surface);
                if let Some(page) = self.pages.data::<&'static str>(entry).copied() {
                    self.state.open(page);
                }
                self.state.search(String::new(), &Around(surface.runner.front()));
                self.turned(surface);
                self.up()
            }
            Message::Search(query) => {
                self.state.search(query, &Around(surface.runner.front()));
                self.up()
            }
            Message::Choose(hit) => self.choose(hit, surface),
            Message::Unmark(mark) => {
                if mark == self.marks {
                    self.state.unmark();
                }
                Task::none()
            }
            Message::Set(key, value) => {
                surface.runner.set_setting(key, &value);
                Task::none()
            }
            Message::Write(key, text) => {
                self.state.write(key, text);
                Task::none()
            }
            Message::WriteNumber(key, text, from, to) => {
                self.state.write_number(key, &text, from..=to);
                Task::none()
            }
            Message::Written(key) => {
                self.state.written(Some(key), surface);
                Task::none()
            }
            Message::Step(key, by, from, to) => {
                self.state.step(key, by, from..=to, surface);
                Task::none()
            }
            Message::Lines(key, action) => {
                if let Some(content) = self.lines.get_mut(key) {
                    let edits = action.is_edit();
                    content.perform(action);
                    // Nothing tells when such a field is done.
                    if edits {
                        surface.runner.set_setting(key, content.text().trim_end());
                    }
                }
                Task::none()
            }
            Message::Turn(turn) => {
                Preferences::turn(turn, surface);
                Task::none()
            }
            Message::Color(key, label) => {
                let picker = dialogs::colors(&self.values.text(key));
                self.coloring = Some(Coloring { key, label, picker });
                Task::none()
            }
            Message::Picker(update) => {
                let picker = self.coloring.as_mut().map(|coloring| &mut coloring.picker);
                dialogs::color(picker, update)
            }
            Message::Picked(accepted) => {
                self.picked(accepted, surface);
                Task::none()
            }
            Message::AskImport => {
                self.question = Some(Dialog::import());
                Task::none()
            }
            Message::Import(accepted) => {
                self.question = None;
                if accepted {
                    surface.runner.import();
                    self.turned(surface);
                }
                Task::none()
            }
            Message::Record(action) => {
                self.state.record(action);
                Task::none()
            }
            Message::Shortcut(action, sequences) => {
                self.state.set_shortcut(action, &sequences, surface);
                Task::none()
            }
            Message::Drag => command::drag(self.id),
            Message::Minimize => command::minimize(self.id),
            Message::Maximize => command::toggle_maximize(self.id),
            Message::Heard(id, heard) if id == self.id => self.heard(heard, surface),
            Message::Heard(..) | Message::Waits | Message::Close => Task::none(),
        };
        self.refresh(surface);
        task
    }

    /// Whether the window is gone with the message, or is to go.
    pub fn closes(&self, message: &Message) -> bool {
        message.closes(self.id) || message.closes_by_key(self.id, self.state.query(), self.asks())
    }

    /// Whether a dialog shows above the page.
    fn asks(&self) -> bool {
        self.coloring.is_some() || self.question.is_some()
    }

    fn heard(&mut self, heard: Heard, surface: &mut Surface<Cosmic>) -> Task<kudari::Message> {
        match heard {
            Heard::Focus(focused) => self.focused = focused,
            Heard::Maximized(maximized) => self.maximized = maximized,
            // The dialog has no fields to go to but its own.
            Heard::Tab { back: false } => return self.operate(focusable::focus_next()),
            Heard::Tab { back: true } => return self.operate(focusable::focus_previous()),
            Heard::Find if !self.asks() => {
                return Task::batch([text_input::focus(field()), text_input::select_all(field())]);
            }
            Heard::Escape(_) if self.question.is_some() => self.question = None,
            Heard::Escape(_) if self.coloring.is_some() => self.picked(false, surface),
            Heard::Escape(_) => self.state.search(String::new(), &Around(surface.runner.front())),
            Heard::Keys(Some(sequence)) if sequence == "Esc" => {
                if let Some(action) = self.state.records() {
                    self.state.record(action);
                }
            }
            Heard::Keys(Some(sequence)) => self.state.recorded(sequence, surface),
            Heard::Find | Heard::Keys(None) | Heard::Closed => {}
        }
        Task::none()
    }

    fn choose(&mut self, hit: usize, surface: &mut Surface<Cosmic>) -> Task<kudari::Message> {
        if self.state.hits().get(hit).is_none() {
            return Task::none();
        }
        self.state.written(None, surface);
        self.state.choose(hit);
        self.turned(surface);
        if self.state.found().is_none() {
            return self.up();
        }
        self.marks += 1;
        let mark = self.marks;
        let unmark = Task::future(async move {
            tokio::time::sleep(MARK).await;
            cosmic::Action::App(kudari::Message::Settings(Message::Unmark(mark)))
        });
        Task::batch([self.operate(Reveal::default()), unmark])
    }

    fn picked(&mut self, accepted: bool, surface: &mut Surface<Cosmic>) {
        if let Some(mut coloring) = self.coloring.take().filter(|_| accepted)
            && let Some(color) = dialogs::chosen(&mut coloring.picker)
        {
            surface.runner.set_setting(coloring.key, &color);
        }
    }

    /// What tells the window of the keys: all of them while an action waits for its shortcut.
    pub fn listener(&self) -> fn(Event, event::Status, window::Id) -> Option<kudari::Message> {
        if self.state.records().is_some() {
            |event, _, id| keys_of(&event, id)
        } else {
            heard
        }
    }

    pub fn view(&self, autostart: &impl Startup) -> Element<'_, Message> {
        let space = theme::spacing();
        let mut search = text_input::search_input(tr("@label:textbox", "Find a setting"), self.state.query())
            .id(field())
            .width(Length::Fixed(240.0))
            .on_input(Message::Search)
            .on_submit(|_| Message::Choose(0));
        if !self.state.query().is_empty() {
            search = search.on_clear(Message::Search(String::new()));
        }
        let header = widget::header_bar()
            .title(window_title())
            .focused(self.focused)
            .maximized(self.maximized)
            .sharp_corners(self.maximized)
            .start(search)
            .on_drag(Message::Drag)
            .on_double_click(Message::Maximize)
            .on_minimize(Message::Minimize)
            .on_maximize(Message::Maximize)
            .on_close(Message::Close);
        let content: Element<_> = if !self.state.query().trim().is_empty() {
            self.hits()
        } else if let Some(page) = &self.page {
            self.page(page, autostart)
        } else {
            self.shortcuts()
        };
        let content = widget::container(content)
            .max_width(800.0)
            .padding(Padding::new(0.0).right(space.space_m).bottom(space.space_m));
        let content = widget::scrollable(widget::container(content).center_x(Length::Fill)).id(scroll());
        let pages = widget::nav_bar(&self.pages, Message::Page)
            .into_container()
            .id(Id::new("settings-pages"))
            .width(Length::Fixed(240.0));
        let body = widget::row::with_children(vec![pages.into(), content.height(Length::Fill).into()])
            .spacing(space.space_m)
            .padding(Padding::new(8.0).top(0.0))
            .height(Length::Fill);
        let maximized = self.maximized;
        let shown = widget::container(widget::column::with_children(vec![header.into(), body.into()]))
            .padding(if maximized { 0.0 } else { 1.0 })
            .class(theme::Container::custom(move |theme| ground(theme, maximized)));
        let mut shown = widget::popover(shown).modal(true);
        if let Some(coloring) = &self.coloring {
            let ok = button::suggested(tr("@action:button", "OK")).on_press(Message::Picked(true));
            let cancel = button::standard(tr("@action:button", "Cancel")).on_press(Message::Picked(false));
            shown = shown.popup(
                widget::dialog()
                    .title(coloring.label.as_str())
                    .control(dialogs::palette(&coloring.picker, self.height, Message::Picker))
                    .width(Length::Fixed(dialogs::PALETTE))
                    .primary_action(ok)
                    .secondary_action(cancel),
            );
        }
        if let Some(question) = &self.question {
            let mut dialog = widget::dialog().title(question.title()).body(question.text());
            if let Some((text, _)) = question.accept() {
                dialog = dialog.primary_action(button::suggested(text).on_press(Message::Import(true)));
            }
            let cancel = button::standard(question.cancel()).on_press(Message::Import(false));
            shown = shown.popup(dialog.secondary_action(cancel));
        }
        shown.into()
    }

    /// What the search found, in place of a page.
    fn hits(&self) -> Element<'_, Message> {
        let hits = self.state.hits();
        if hits.is_empty() {
            let none = widget::text::body(tr("@info:placeholder", "No matching settings"));
            return widget::container(none).center_x(Length::Fill).into();
        }
        let rows = hits.iter().enumerate().map(|(place, hit)| {
            let texts = vec![
                widget::text::body(hit.label.as_str()).into(),
                widget::text::caption(hit.place.as_str()).into(),
            ];
            let texts = widget::container(widget::column::with_children(texts).spacing(2));
            list::button(texts.id(Id::from(format!("hit-{place}")))).on_press(Message::Choose(place))
        });
        let list = rows.fold(list::list_column(), list::ListColumn::add);
        list.into()
    }

    fn page<'a>(&'a self, page: &'a Page, autostart: &impl Startup) -> Element<'a, Message> {
        let groups = page.groups.iter().enumerate();
        let groups = groups.map(|(place, group)| self.group(place, group, autostart));
        paged(&page.title, groups.collect())
    }

    fn group<'a>(&'a self, place: usize, group: &'a Group, autostart: &impl Startup) -> Element<'a, Message> {
        let is_found = self.state.found() == Some(format!("group-{place}").as_str());
        let mut section = widget::settings::section().header(marked(
            widget::text::heading(group.title.as_str()).into(),
            is_found,
            format!("group-{place}"),
        ));
        for row in &group.rows {
            let is_found = self.state.found() == Some(row.key);
            if let Control::Radio(choices) = &row.control {
                let selected = self.values.text(row.key);
                let selected = choices.iter().position(|choice| choice.value == selected);
                for (place, choice) in choices.iter().enumerate() {
                    let set = Message::Set(row.key, choice.value.clone());
                    let text = widget::text::body(choice.text.as_str()).width(Length::Fill);
                    let radio = widget::radio(text, place, selected, |_| set.clone());
                    // The mark goes to the first one.
                    let content = marked(radio.into(), is_found && place == 0, format!("row-{}-{place}", row.key));
                    section = section.add(list::button(content).on_press(set));
                }
                continue;
            }
            let (control, pressed) = self.control(row, autostart);
            let mut item = widget::settings::item::builder(row.title());
            let below = self.values.below(row, autostart);
            if !below.is_empty() {
                item = item.description(below);
            }
            let content = marked(item.control(control).into(), is_found, format!("row-{}", row.key));
            // A click anywhere on the row turns a switch, as elsewhere in COSMIC.
            section = match pressed {
                Some(pressed) => section.add(list::button(content).on_press(pressed)),
                None => section.add(content),
            };
        }
        section.into()
    }

    /// Tells screen readers what the window shows, if one listens. Gives whether it has other
    /// controls than before.
    pub fn tell(&mut self, autostart: &impl Startup) -> bool {
        if !self.reader.listens() {
            return false;
        }
        let places = self.reader.places();
        let scene = self.scene(&places, autostart);
        self.reader.focus(self.focused);
        self.reader.show(window_title(), scene, None)
    }

    fn scene<'a>(&self, places: &'a Places, autostart: &impl Startup) -> (Scene<'a>, Vec<NodeId>) {
        let mut scene = Scene::new(places);
        let search = tr("@label:textbox", "Find a setting");
        let search = scene.field("settings-search", Role::SearchInput, search, self.state.query());
        scene.write(search, |text| own(Message::Search(text)));
        let pages = self.pages.iter().map(|entry| {
            let id = self.pages.data::<&'static str>(entry).copied().unwrap_or_default();
            let title = self.pages.text(entry).unwrap_or_default();
            let page = scene.add(format!("page-{id}"), Role::Tab, title);
            scene.with(page, |node| node.set_selected(id == self.state.page()));
            scene.press(page, own(Message::Page(entry)))
        });
        let pages = pages.collect();
        let list = scene.add("settings-pages", Role::TabList, "");
        scene.with(list, |node| node.set_orientation(Orientation::Vertical));
        let mut parts = vec![search, scene.group(list, pages)];
        if !self.state.query().trim().is_empty() {
            parts.extend(self.hits_scene(&mut scene));
        } else if let Some(page) = &self.page {
            for (place, group) in page.groups.iter().enumerate() {
                let rows = group.rows.iter();
                let rows = rows
                    .flat_map(|row| self.row_scene(&mut scene, row, autostart))
                    .collect();
                let group = scene.add(format!("group-{place}"), Role::Group, group.title.as_str());
                parts.push(scene.group(group, rows));
            }
        } else {
            let rows = self.shortcuts.iter();
            parts.extend(rows.flat_map(|shortcut| self.shortcut_scene(&mut scene, shortcut)));
        }
        if let Some(coloring) = &self.coloring {
            let color = dialogs::shown(&coloring.picker).unwrap_or_else(|| self.values.text(coloring.key));
            let field = scene.field("dialog-color", Role::TextInput, coloring.label.as_str(), &color);
            let write = |text| own(Message::Picker(ColorPickerUpdate::Input(text)));
            let inside = vec![
                scene.write(field, write),
                scene.button(
                    "dialog-cancel",
                    tr("@action:button", "Cancel"),
                    own(Message::Picked(false)),
                ),
                scene.button("dialog-accept", tr("@action:button", "OK"), own(Message::Picked(true))),
            ];
            let dialog = scene.add("dialog", Role::Dialog, coloring.label.as_str());
            scene.with(dialog, Node::set_modal);
            scene.focus(dialog);
            parts.push(scene.group(dialog, inside));
        }
        if let Some(question) = &self.question {
            let mut inside = vec![scene.button("dialog-cancel", question.cancel(), own(Message::Import(false)))];
            if let Some((text, _)) = question.accept() {
                inside.push(scene.button("dialog-accept", text, own(Message::Import(true))));
            }
            let dialog = scene.add("dialog", Role::Dialog, question.title());
            scene.with(dialog, |node| {
                node.set_modal();
                node.set_description(question.text());
            });
            scene.focus(dialog);
            parts.push(scene.group(dialog, inside));
        }
        (scene, parts)
    }

    fn hits_scene(&self, scene: &mut Scene) -> Vec<NodeId> {
        let hits = self.state.hits();
        if hits.is_empty() {
            let none = tr("@info:placeholder", "No matching settings");
            return vec![scene.add("no-hits", Role::Label, none)];
        }
        let hits = hits.iter().enumerate().map(|(place, hit)| {
            let button = scene.button(format!("hit-{place}"), hit.label.as_str(), own(Message::Choose(place)));
            scene.with(button, |node| node.set_description(hit.place.as_str()))
        });
        hits.collect()
    }

    /// A row with its control, as one for screen readers.
    fn row_scene(&self, scene: &mut Scene, row: &Row, autostart: &impl Startup) -> Vec<NodeId> {
        let key = row.key;
        let name = format!("row-{key}");
        let works = self.values.works(key);
        let text = self.state.text(key, &self.values);
        let colors = |scene: &mut Scene, name: String| {
            let asks = works.then(|| own(Message::Color(key, row.title().to_owned())));
            let button = scene.add(name, Role::Button, row.title());
            scene.with(button, |node| node.set_value(text.as_str()));
            scene.press(button, asks)
        };
        let options = |scene: &mut Scene, role: Role, choices: &[Choice]| {
            let options = choices.iter().enumerate().map(|(place, choice)| {
                let is_chosen = choice.value == text;
                let option = scene.add(format!("{name}-{place}"), role, choice.text.as_str());
                scene.with(option, |node| {
                    node.set_selected(is_chosen);
                    if role == Role::RadioButton {
                        node.set_toggled(Toggled::from(is_chosen));
                    }
                });
                let set = Message::Set(key, choice.value.clone());
                scene.press(option, works.then(|| own(set)))
            });
            options.collect::<Vec<_>>()
        };
        let mut nodes = Vec::new();
        let node = match &row.control {
            Control::Switch { .. } | Control::Autostart | Control::OptionalColor { .. } => {
                let (is_on, turns) = self.values.turn(row, autostart);
                if is_on && matches!(row.control, Control::OptionalColor { .. }) {
                    nodes.push(colors(scene, format!("{name}-color")));
                }
                scene.switch(name, row.title(), is_on, turns.map(|turn| own(Message::Turn(turn))))
            }
            Control::Number { from, to, .. } | Control::Slider { from, to } => {
                let is_slider = matches!(row.control, Control::Slider { .. });
                let role = if is_slider { Role::Slider } else { Role::SpinButton };
                let node = scene.add(name, role, row.title());
                let (from, to, now) = (*from, *to, self.values.number(key));
                scene.with(node, |node| {
                    node.set_numeric_value(now.into());
                    node.set_min_numeric_value(from.into());
                    node.set_max_numeric_value(to.into());
                    if let Control::Number { step, .. } = &row.control {
                        node.set_numeric_value_step((*step).into());
                    }
                    if !works {
                        node.set_disabled();
                    }
                });
                if works {
                    scene.write(node, move |text| {
                        let wanted = text.trim().parse().unwrap_or(now).clamp(from, to);
                        own(Message::Set(key, wanted.to_string()))
                    });
                }
                node
            }
            Control::Choice(choices) => {
                let inside = options(scene, Role::ListBoxOption, choices);
                let chosen = choices.iter().find(|choice| choice.value == text);
                let node = scene.add(name, Role::ComboBox, row.title());
                scene.with(node, |node| {
                    node.set_value(chosen.map_or("", |choice| choice.text.as_str()));
                });
                scene.group(node, inside)
            }
            Control::Radio(choices) => {
                let inside = options(scene, Role::RadioButton, choices);
                let node = scene.add(name, Role::RadioGroup, row.title());
                scene.group(node, inside)
            }
            Control::Text => {
                let node = scene.field(&name, Role::TextInput, row.title(), &text);
                if works {
                    scene.write(node, move |text| own(Message::Set(key, text)));
                } else {
                    scene.with(node, Node::set_disabled);
                }
                node
            }
            Control::Lines => {
                let node = scene.add(name, Role::MultilineTextInput, row.title());
                scene.with(node, |node| node.set_value(text.as_str()))
            }
            Control::Color => colors(scene, name),
            Control::Import => scene.button(name, row.title(), own(Message::AskImport)),
            Control::Info | Control::Shortcuts => scene.add(name, Role::Label, row.title()),
        };
        let below = self.values.below(row, autostart);
        if !below.is_empty() {
            scene.with(node, |node| node.set_description(below));
        }
        nodes.insert(0, node);
        nodes
    }

    fn shortcut_scene(&self, scene: &mut Scene, shortcut: &Shortcut) -> Vec<NodeId> {
        let action = shortcut.action;
        let records = self.state.records() == Some(action);
        let does = if records {
            Message::Waits
        } else {
            Message::Record(action)
        };
        let button = scene.button(format!("row-{action}"), shortcut.title.as_str(), own(does));
        let keys = self.keys(shortcut);
        scene.with(button, |node| node.set_description(keys));
        let mut nodes = vec![button];
        if let Some(usual) = &shortcut.usual {
            let mut small = |name: String, hint: String, can: bool, keys: &[String]| {
                let button = scene.add(name, Role::Button, format!("{hint}: {}", shortcut.title));
                let does = can.then(|| own(Message::Shortcut(action, keys.to_vec())));
                nodes.push(scene.press(button, does));
            };
            let has = !shortcut.sequences.is_empty();
            small(format!("remove-{action}"), remove_hint(), has, &[]);
            small(
                format!("back-{action}"),
                back_hint(),
                *usual != shortcut.sequences,
                usual,
            );
        }
        nodes
    }

    /// The keys of an action as they show.
    fn keys(&self, shortcut: &Shortcut) -> String {
        if self.state.records() == Some(shortcut.action) {
            tr("@action:button", "Press a shortcut…")
        } else if shortcut.sequences.is_empty() {
            tr("@info no keyboard shortcut", "None")
        } else {
            shortcut.sequences.join(", ")
        }
    }

    /// What changes a setting, and what a click on its row does.
    fn control<'a>(&'a self, row: &'a Row, autostart: &impl Startup) -> (Element<'a, Message>, Option<Message>) {
        let key = row.key;
        let works = self.values.works(key);
        let text = self.state.text(key, &self.values);
        let alone = |control: Element<'a, Message>| (control, None);
        match &row.control {
            Control::Switch { .. } | Control::Autostart => {
                let (is_on, turns) = self.values.turn(row, autostart);
                let turns = turns.map(Message::Turn);
                let toggler = widget::toggler(is_on).width(Length::Shrink);
                let on = turns.clone();
                let toggler = toggler.on_toggle_maybe(on.map(|on| move |_| on.clone()));
                (toggler.into(), turns)
            }
            Control::Number {
                from,
                to,
                step,
                unit,
                zero,
            } => alone(self.number(key, (*from, *to, *step), unit, zero)),
            Control::Slider { from, to } => {
                let value = self.values.number(key);
                let slider = widget::slider(*from..=*to, value, move |value| Message::Set(key, value.to_string()));
                let parts = vec![
                    widget::text::body(format!("{value} %")).into(),
                    slider.width(Length::Fixed(240.0)).into(),
                ];
                let parts = widget::row::with_children(parts);
                alone(
                    parts
                        .spacing(theme::spacing().space_xs)
                        .align_y(Alignment::Center)
                        .into(),
                )
            }
            Control::Choice(choices) => {
                let selected = choices.iter().position(|choice| choice.value == text);
                let names: Vec<_> = choices.iter().map(|choice| choice.text.clone()).collect();
                if !works {
                    let name = selected.and_then(|selected| names.get(selected).cloned());
                    return alone(widget::text::body(name.unwrap_or_default()).into());
                }
                let values: Vec<_> = choices.iter().map(|choice| choice.value.clone()).collect();
                let choose = move |place: usize| Message::Set(key, values.get(place).cloned().unwrap_or_default());
                alone(widget::dropdown(names, selected.or(Some(0)), choose).into())
            }
            Control::Text => {
                let mut input = text_input::text_input("", text).width(Length::Fixed(280.0));
                if works {
                    input = input
                        .on_input(move |text| Message::Write(key, text))
                        .on_submit(move |_| Message::Written(key));
                }
                if self.state.writes(key) {
                    // It tells so at each click beside it, whether it had the keyboard or not.
                    input = input.on_unfocus(Message::Written(key));
                }
                alone(input.into())
            }
            Control::Lines => alone(self.lines.get(key).map_or_else(
                || widget::space::horizontal().into(),
                |content| {
                    let editor = text_editor::text_editor(content)
                        .width(280.0)
                        .min_height(80.0)
                        .max_height(200.0);
                    editor.on_action(move |action| Message::Lines(key, action)).into()
                },
            )),
            Control::Color => alone(color(row, &text, works)),
            Control::OptionalColor { .. } => {
                let (has, turns) = self.values.turn(row, autostart);
                let turns = turns.map(Message::Turn);
                let toggler = widget::toggler(has).width(Length::Shrink);
                let toggler = toggler.on_toggle_maybe(turns.map(|turns| move |_| turns.clone()));
                let mut parts = vec![toggler.into()];
                if has {
                    parts.insert(0, color(row, &text, works));
                }
                let parts = widget::row::with_children(parts);
                alone(
                    parts
                        .spacing(theme::spacing().space_xs)
                        .align_y(Alignment::Center)
                        .into(),
                )
            }
            Control::Import => {
                let goes = button::icon(icon::from_name("go-next-symbolic"));
                (goes.on_press(Message::AskImport).into(), Some(Message::AskImport))
            }
            // The text says it all, and the shortcuts are a page.
            Control::Radio(_) | Control::Info | Control::Shortcuts => {
                alone(widget::space::horizontal().width(0).into())
            }
        }
    }

    /// A number to write, between the buttons that change it.
    fn number<'a>(
        &'a self,
        key: &'static str,
        (from, to, step): (i32, i32, i32),
        unit: &'static str,
        zero: &'a str,
    ) -> Element<'a, Message> {
        let works = self.values.works(key);
        let value = self.values.number(key);
        let mut text = self.state.text(key, &self.values);
        // What 0 means shows instead of it.
        if !zero.is_empty() && text == "0" {
            text.clear();
        }
        let width = match (zero.is_empty(), unit.is_empty()) {
            (true, _) => 80.0,
            (false, true) => 136.0,
            (false, false) => 176.0,
        };
        let mut input = text_input::text_input(zero, text).width(Length::Fixed(width));
        if works {
            input = input
                .on_input(move |text| Message::WriteNumber(key, text, from, to))
                .on_submit(move |_| Message::Written(key));
        }
        if self.state.writes(key) {
            // It tells so at each click beside it, whether it had the keyboard or not.
            input = input.on_unfocus(Message::Written(key));
        }
        if !unit.is_empty() {
            let unit = widget::container(widget::text::body(unit));
            let space = theme::spacing();
            input = input.trailing_icon(unit.padding([0, space.space_xxs]).into());
        }
        let turn = |picture: &'static str, by: i32, can: bool| {
            let can = (works && can).then_some(Message::Step(key, by, from, to));
            button::icon(icon::from_name(picture)).on_press_maybe(can)
        };
        let parts: Vec<Element<_>> = vec![
            turn("list-remove-symbolic", -step, value > from).into(),
            input.into(),
            turn("list-add-symbolic", step, value < to).into(),
        ];
        let parts = widget::row::with_children(parts);
        parts
            .spacing(theme::spacing().space_xxs)
            .align_y(Alignment::Center)
            .into()
    }

    fn shortcuts(&self) -> Element<'_, Message> {
        let rows = self.shortcuts.iter();
        let (global, inside): (Vec<_>, Vec<_>) = rows.partition(|shortcut| shortcut.action == TOGGLE);
        let section = |rows: Vec<&'_ Shortcut>| {
            let rows = rows.into_iter().map(|shortcut| self.shortcut(shortcut));
            rows.fold(list::list_column(), list::ListColumn::add).into()
        };
        let sections = [global, inside].into_iter().filter(|rows| !rows.is_empty());
        let entry = Preferences::pages().into_iter().find(|(id, _)| *id == SHORTCUTS);
        paged(&entry.unwrap_or_default().1, sections.map(section).collect())
    }

    fn shortcut(&self, shortcut: &Shortcut) -> Element<'_, Message> {
        let action = shortcut.action;
        let keys = self.keys(shortcut);
        let keys = if self.state.records() == Some(action) {
            // Nothing comes of a press, as the keys for the shortcut may do that: Escape gives up.
            button::suggested(keys).on_press(Message::Waits)
        } else {
            button::standard(keys).on_press(Message::Record(action))
        };
        let mut parts: Vec<Element<_>> = vec![keys.into()];
        if let Some(usual) = &shortcut.usual {
            let small = |picture: &'static str, hint: String, can: bool, keys: &[String]| {
                let can = can.then(|| Message::Shortcut(action, keys.to_vec()));
                let button = button::icon(icon::from_name(picture)).on_press_maybe(can);
                tooltip(button, widget::text(hint), Position::Top)
            };
            let has = !shortcut.sequences.is_empty();
            parts.push(small("edit-clear-symbolic", remove_hint(), has, &[]).into());
            parts.push(small("edit-undo-symbolic", back_hint(), *usual != shortcut.sequences, usual).into());
        }
        let parts = widget::row::with_children(parts)
            .spacing(theme::spacing().space_xxs)
            .align_y(Alignment::Center);
        let mut item = widget::settings::item::builder(shortcut.title.clone());
        if let Some(refused) = self.state.refused().filter(|_| action == TOGGLE) {
            item = item.description(refused.to_owned());
        }
        marked(
            item.control(parts).into(),
            self.state.found() == Some(action),
            format!("row-{action}"),
        )
    }
}

/// The button with the color of a setting, which asks for another one.
fn color<'a>(row: &'a Row, color: &str, works: bool) -> Element<'a, Message> {
    let asks = works.then(|| Message::Color(row.key, row.title().to_owned()));
    let color = dialogs::parsed(color).unwrap_or(Color::BLACK);
    let color = if works { color } else { color.scale_alpha(0.3) };
    color_button(asks, Some(color), Length::Shrink)
        .width(Length::Fixed(48.0))
        .height(Length::Fixed(32.0))
        .into()
}

fn remove_hint() -> String {
    tr("@info:tooltip", "Remove the shortcut")
}

fn back_hint() -> String {
    tr("@info:tooltip", "Back to the default")
}

/// A message for this window.
fn own(message: Message) -> kudari::Message {
    kudari::Message::Settings(message)
}

pub fn window_title() -> String {
    tr_plain("@title:menu", "Settings")
}

/// A page with its title above the groups.
fn paged<'a>(title: &str, mut groups: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    groups.insert(0, widget::text::title3(title.to_owned()).into());
    widget::column::with_children(groups)
        .spacing(theme::spacing().space_m)
        .width(Length::Fill)
        .into()
}

/// Marks what the search found. With the name, screen readers know where it is.
fn marked(content: Element<'_, Message>, is_found: bool, name: String) -> Element<'_, Message> {
    let content = widget::container(widget::container(content).id(Id::from(name)));
    if !is_found {
        return content.into();
    }
    content
        .id(found())
        .class(theme::Container::custom(|theme| {
            let cosmic = theme.cosmic();
            let accent: Color = cosmic.accent_color().into();
            let mut style = widget::container::Style {
                background: Some(Background::Color(accent.scale_alpha(0.25))),
                ..Default::default()
            };
            style.border.radius = cosmic.corner_radii.radius_xs.into();
            style
        }))
        .into()
}

/// The background of the window with its corners and its edge, as other windows of COSMIC have it.
fn ground(theme: &cosmic::Theme, maximized: bool) -> widget::container::Style {
    let cosmic = theme.cosmic();
    let mut style = theme::Container::background(cosmic, theme.transparent);
    style.border.width = if maximized { 0.0 } else { 1.0 };
    style.border.color = cosmic.bg_divider().into();
    // Around what is round itself, so a little more.
    let outer = |radius: f32| if radius < 4.0 { radius } else { radius + 4.0 };
    let radii = if maximized {
        [0.0; 4]
    } else {
        cosmic.corner_radii.radius_s.map(outer)
    };
    style.border.radius = radii.into();
    style
}

/// What COSMIC tells of the window, for a listener that stays while that for the keys changes.
pub fn told(event: Event, _: event::Status, id: window::Id) -> Option<kudari::Message> {
    let heard = match event {
        Event::Window(window::Event::Focused) => Heard::Focus(true),
        Event::Window(window::Event::Unfocused) => Heard::Focus(false),
        Event::Window(window::Event::Closed) => Heard::Closed,
        Event::PlatformSpecific(PlatformSpecific::Wayland(wayland::Event::Window(WindowEvent::WindowState(state)))) => {
            Heard::Maximized(state.intersects(WindowState::MAXIMIZED | WindowState::FULLSCREEN))
        }
        _ => return None,
    };
    Some(kudari::Message::Settings(Message::Heard(id, heard)))
}

/// The keys that the window wants to know beside what reaches its widgets.
fn heard(event: Event, status: event::Status, id: window::Id) -> Option<kudari::Message> {
    use keyboard::key::Named;
    let free = status == event::Status::Ignored;
    let heard = match event {
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => match key.as_ref() {
            keyboard::Key::Named(Named::Tab) if free && !modifiers.control() => Heard::Tab {
                back: modifiers.shift(),
            },
            keyboard::Key::Named(Named::Escape) => Heard::Escape(free),
            keyboard::Key::Character("f") if modifiers.control() => Heard::Find,
            _ => return None,
        },
        _ => return None,
    };
    Some(kudari::Message::Settings(Message::Heard(id, heard)))
}

fn keys_of(event: &Event, id: window::Id) -> Option<kudari::Message> {
    let (held, key) = pressed(event)?;
    let heard = Heard::Keys(shortcuts::sequence(held, key));
    Some(kudari::Message::Settings(Message::Heard(id, heard)))
}

/// The key that an event presses, with the modifiers.
pub fn pressed(event: &Event) -> Option<(Modifiers, Key)> {
    let Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        location,
        ..
    }) = event
    else {
        return None;
    };
    Some((keys::modifiers(*modifiers), keys::key(key, *location)))
}

/// An operation for the widgets of one window. The toolkit asks those of all of them.
struct Within {
    window: window::Id,
    here: bool,
    operation: Box<dyn Operation<kudari::Message>>,
}

impl Operation<kudari::Message> for Within {
    fn set_window_id(&mut self, id: window::Id) {
        self.here = id == self.window;
    }

    /// What is inside goes to the operation itself.
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<kudari::Message>)) {
        if self.here {
            self.operation.traverse(operate);
        }
    }

    fn finish(&self) -> Outcome<kudari::Message> {
        match self.operation.finish() {
            Outcome::Chain(operation) => Outcome::Chain(Box::new(Self {
                window: self.window,
                here: false,
                operation,
            })),
            other => other,
        }
    }
}

/// Scrolls the page to what the search found.
#[derive(Default)]
struct Reveal {
    page: Option<Rectangle>,
    found: Option<Rectangle>,
}

impl Reveal {
    /// Where the page scrolls to: what was found is a third below the upper edge.
    fn offset(&self) -> Option<f32> {
        let (page, found) = (self.page?, self.found?);
        Some((found.y - page.y - page.height / 3.0).max(0.0))
    }
}

impl Operation<kudari::Message> for Reveal {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<kudari::Message>)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&found()) {
            self.found = Some(bounds);
        }
    }

    fn scrollable(&mut self, id: Option<&Id>, bounds: Rectangle, _: Rectangle, _: Vector, _: &mut dyn Scrollable) {
        if id == Some(&scroll()) {
            self.page = Some(bounds);
        }
    }

    fn finish(&self) -> Outcome<kudari::Message> {
        self.offset().map_or(Outcome::None, |offset| {
            let offset = AbsoluteOffset {
                x: None,
                y: Some(offset),
            };
            Outcome::Chain(Box::new(scrollable::scroll_to(scroll(), offset)))
        })
    }
}

#[cfg(test)]
mod tests {
    use cosmic::iced::Point;
    use cosmic::iced::keyboard::key::{Named, NativeCode, Physical};
    use cosmic::iced::keyboard::{Key, Location, Modifiers};

    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            modified_key: key.clone(),
            key,
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    }

    fn inside(message: Option<kudari::Message>) -> Option<Heard> {
        match message? {
            kudari::Message::Settings(Message::Heard(_, heard)) => Some(heard),
            other => panic!("not for the settings: {other:?}"),
        }
    }

    #[test]
    fn the_window_hears_only_what_its_fields_leave() {
        let id = window::Id::unique();
        let tab = press(Key::Named(Named::Tab), Modifiers::SHIFT);
        let free = heard(tab.clone(), event::Status::Ignored, id);
        assert!(matches!(inside(free), Some(Heard::Tab { back: true })));
        assert!(heard(tab, event::Status::Captured, id).is_none(), "a terminal has it");
        let letter = |modifiers| heard(press(Key::Character("f".into()), modifiers), event::Status::Ignored, id);
        assert!(matches!(inside(letter(Modifiers::CTRL)), Some(Heard::Find)));
        assert!(letter(Modifiers::empty()).is_none());
    }

    #[test]
    fn pressed_keys_become_a_shortcut() {
        let id = window::Id::unique();
        let keys = |key, modifiers| match inside(keys_of(&press(key, modifiers), id)) {
            Some(Heard::Keys(sequence)) => sequence,
            other => panic!("no keys: {other:?}"),
        };
        let held = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(keys(Key::Character("y".into()), held).as_deref(), Some("Ctrl+Shift+Y"));
        assert_eq!(
            keys(Key::Named(Named::Enter), Modifiers::empty()).as_deref(),
            Some("Return")
        );
        assert_eq!(
            keys(Key::Named(Named::Control), Modifiers::CTRL),
            None,
            "a modifier alone"
        );
        assert!(keys_of(&Event::Window(window::Event::Focused), id).is_none());
    }

    #[test]
    fn only_its_own_end_closes_the_window() {
        let (id, other) = (window::Id::unique(), window::Id::unique());
        assert!(Message::Close.closes(id));
        assert!(Message::Heard(id, Heard::Closed).closes(id));
        assert!(!Message::Heard(other, Heard::Closed).closes(id));
        let escape = |free, query, colors| Message::Heard(id, Heard::Escape(free)).closes_by_key(id, query, colors);
        assert!(escape(true, "", false), "as on every desktop");
        assert!(!escape(false, "", false), "a field was left");
        assert!(!escape(true, "font", false), "the search was left");
        assert!(!escape(true, "", true), "the colors were left");
        assert!(!Message::Heard(other, Heard::Escape(true)).closes_by_key(id, "", false));
    }

    #[test]
    fn the_page_scrolls_to_what_was_found() {
        let place = |y: f32, height: f32| Rectangle::new(Point::new(0.0, y), Size::new(600.0, height));
        let mut reveal = Reveal::default();
        assert_eq!(reveal.offset(), None);
        Operation::container(&mut reveal, Some(&found()), place(1060.0, 30.0));
        Operation::container(&mut reveal, Some(&field()), place(5.0, 30.0));
        assert_eq!(reveal.offset(), None, "no page");
        reveal.page = Some(place(60.0, 600.0));
        assert_eq!(reveal.offset(), Some(800.0));
        reveal.found = Some(place(100.0, 30.0));
        assert_eq!(reveal.offset(), Some(0.0), "near the start");
    }

    #[test]
    fn an_operation_stays_in_its_window() {
        #[derive(Default)]
        struct Count(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl Operation<kudari::Message> for Count {
            fn traverse(&mut self, _: &mut dyn FnMut(&mut dyn Operation<kudari::Message>)) {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let count = Count::default();
        let visits = count.0.clone();
        let window = window::Id::unique();
        let mut within = Within {
            window,
            here: false,
            operation: Box::new(count),
        };
        for id in [window::Id::unique(), window, window::Id::unique()] {
            within.set_window_id(id);
            within.traverse(&mut |_| {});
        }
        assert_eq!(visits.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
