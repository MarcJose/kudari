// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The settings in the controls of Windows: cards with a label and a control, as in the
//! settings of Windows itself. What they contain and how the search finds it comes from the core.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use kudari_core::actions;
use kudari_core::driver::{self, HistoryMemory};
use kudari_core::i18n::tr;
use kudari_core::menus::action_text;
use kudari_core::pages::{self, Choice, Control, Group, Note, Row, Surroundings};
use kudari_core::runner::Front;
use kudari_core::search::{self, Hit, SHORTCUTS};
use kudari_core::services::{GlobalShortcut, Services};
use kudari_core::shortcuts;
use serde_json::Value;
use windows_reactor::{
    AutoSuggestBox, Border, Button, ButtonStyle, Color, ColorPicker, ComboBox, Component, ComponentContext,
    ComponentTimer, CornerRadius, ElementObservation, ElementRef, Flyout, FlyoutExt, FontWeight, Grid, GridLength,
    HorizontalAlignment, Icon, KeyEventInfo, KeyedView, LocalSender, NavigationView, NavigationViewBackButtonVisible,
    NavigationViewItem, NavigationViewPaneDisplayMode, NumberBox, NumberBoxSpinButtonPlacementMode, Orientation,
    RadioButtons, RoutedCallback, ScrollView, ScrollViewMetrics, Slider, StackPanel, SystemBackdrop, TextBlock,
    TextBox, TextWrapping, ThemeBrush, Thickness, ToggleSwitch, TooltipExt, VerticalAlignment, View, ViewContext,
    WindowVisuals, keyed,
};

use crate::input::Press;
use crate::services::Windows;
use crate::terminals::Shared;
use crate::window::{color_text, parse_color, window_theme};
use crate::{fonts, keys, system};

/// The sides of the window in pixels of the interface.
const SIZE: (f64, f64) = (960.0, 680.0);
/// How long a setting that the search found stays marked.
const MARKED: Duration = Duration::from_secs(3);
/// How long and how often to wait for a page that the search opened.
const FRAME: Duration = Duration::from_millis(16);
const TRIES: u32 = 30;
/// The shortcut from anywhere, which is no action of the window.
const TOGGLE: &str = "toggle-window-state";

/// What the settings ask of Windows.
struct Around<'a>(&'a Windows);

impl Surroundings for Around<'_> {
    fn services(&self) -> &dyn Services {
        self.0
    }

    fn fonts(&self) -> Vec<String> {
        static FONTS: OnceLock<Vec<String>> = OnceLock::new();
        FONTS.get_or_init(fonts::fixed).clone()
    }

    fn themes(&self) -> Vec<Choice> {
        Vec::new()
    }

    fn shortcuts_text(&self) -> String {
        String::new()
    }

    fn can_import(&self) -> bool {
        false
    }
}

#[derive(Clone, PartialEq)]
pub struct Input {
    pub shared: Shared,
    /// The page to open, or none for the first one.
    pub page: Option<&'static str>,
}

/// The control that the search found, whichever kind it is, for the keyboard.
#[derive(Default)]
struct Target {
    switch: ElementRef<ToggleSwitch>,
    number: ElementRef<NumberBox>,
    slider: ElementRef<Slider>,
    choice: ElementRef<ComboBox>,
    text: ElementRef<TextBox>,
    button: ElementRef<Button>,
}

impl Target {
    /// Gives the control the keyboard, and tells `done` whether it took it: one that is not on
    /// the screen yet does not. False if there is none.
    fn focus(&self, done: impl Fn(bool) + Clone + 'static) -> bool {
        macro_rules! ask {
            ($control:ident) => {{
                let done = done.clone();
                self.$control
                    .request_focus_result(move |taken| done(matches!(taken, Ok(true))))
            }};
        }
        ask!(switch) || ask!(number) || ask!(slider) || ask!(choice) || ask!(text) || ask!(button)
    }
}

pub struct SettingsWindow {
    shared: Shared,
    sender: LocalSender<Message>,
    page: &'static str,
    query: String,
    hits: Vec<Hit>,
    marked: Option<(String, ComponentTimer)>,
    target: Target,
    pages: ElementRef<ScrollView>,
    /// How high the page and the window are, and what tells of it.
    metrics: Rc<Cell<ScrollViewMetrics>>,
    measures: Option<ElementObservation>,
    /// Until the page with the target is there.
    shows: Option<ComponentTimer>,
    tries: u32,
    /// Texts that are being written: they count once their field loses the focus.
    drafts: HashMap<&'static str, String>,
    /// The action that takes the next key as its shortcut.
    records: Option<&'static str>,
    /// Why Windows did not take the last shortcut from anywhere.
    refused: Option<String>,
}

pub enum Message {
    Open(Option<&'static str>),
    Page(Option<Rc<str>>),
    Set(&'static str, String),
    Draft(&'static str, String),
    Written(&'static str),
    Query(Rc<str>),
    Found(Rc<str>),
    /// The page with what the search found is there.
    Shown,
    /// Whether it took the keyboard.
    Aimed(bool),
    /// The page has another height, as after another one opened.
    Measured,
    Unmark,
    Record(&'static str),
    Recorded(String),
    Shortcut(&'static str, Vec<String>),
    /// The settings changed, here or elsewhere.
    Changed,
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        self.shared.try_with(|state| {
            state.settings = None;
            state.surface.runner.set_dialog(false);
        });
    }
}

/// The id of a page as the core has it.
fn page_id(id: &str) -> Option<&'static str> {
    pages::IDS.into_iter().chain([SHORTCUTS]).find(|known| *known == id)
}

/// The size of memory in the units of the settings of Windows.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut name = "B";
    for unit in UNITS {
        name = unit;
        if size < 1024.0 {
            break;
        }
        if unit != "GB" {
            size /= 1024.0;
        }
    }
    if size < 10.0 && name != "B" {
        format!("{size:.1} {name}")
    } else {
        format!("{size:.0} {name}")
    }
}

fn hit_text(hit: &Hit) -> String {
    if hit.place.is_empty() {
        hit.label.clone()
    } else {
        format!("{} \u{2013} {}", hit.label, hit.place)
    }
}

/// How high a row is about, in pixels of the interface: its control or its texts, with the edges
/// of its card.
fn height(row: &Row) -> f64 {
    let texts = 20.0 + 18.0 * (usize::from(!row.description.is_empty()) + row.notes.len()) as f64;
    let control: f64 = match row.control {
        Control::Info => 0.0,
        Control::Lines => 88.0,
        Control::Switch { .. } => 40.0,
        _ => 32.0,
    };
    let inside = if row.control == Control::Lines {
        texts + control
    } else {
        texts.max(control)
    };
    inside + 30.0
}

/// How far down a page something lies, from 0 to 1.
fn share(groups: &[Group], key: &str) -> Option<f64> {
    let (mut before, mut place) = (60.0, None);
    for (index, group) in groups.iter().enumerate() {
        if key == format!("group-{index}") {
            place = Some(before);
        }
        before += 50.0;
        for row in &group.rows {
            let high = height(row);
            if row.key == key {
                place = Some(before + high / 2.0);
            }
            before += high;
        }
    }
    place.map(|place| place / before)
}

impl SettingsWindow {
    /// Brings what the search found to the middle of the window. The library scrolls to a height
    /// only and does not tell where something is, so that is a guess, near enough to be in sight.
    fn scroll(&self) {
        let Some((key, _)) = &self.marked else {
            return;
        };
        let place = if self.page == SHORTCUTS {
            let all = actions::DEFAULT_SHORTCUTS;
            let index = all.iter().position(|(name, _)| name == key);
            index.map(|index| (index as f64 + 2.0) / (all.len() as f64 + 2.0))
        } else {
            self.shared.with(|state| {
                let page = pages::page(self.page, &Around(state.surface.runner.front()))?;
                share(&page.groups, key)
            })
        };
        if let Some(place) = place {
            let metrics = self.metrics.get();
            let top = place * metrics.extent_height - metrics.viewport_height / 2.0;
            let _ = self.pages.request_scroll_to(0.0, top.max(0.0), true, |_| {});
        }
    }

    /// Gives an action other shortcuts, or the one from anywhere, which Windows may refuse.
    fn set_shortcut(&mut self, action: &'static str, sequences: &[String]) {
        self.refused = self.shared.with(|state| {
            let front = state.surface.runner.front();
            if action != TOGGLE {
                actions::set_sequences(front.store(), action, sequences);
                state.surface.runner.reload_settings();
                state.surface.apply_settings();
                state.settings_changed();
                return None;
            }
            let sequence = sequences.first().map_or("", String::as_str);
            if front.set_toggle(sequence) {
                None
            } else if front.supports_toggle(sequence) {
                Some(tr("@info", "Another program already uses this shortcut."))
            } else {
                Some(tr("@info", "This key cannot be used as a global shortcut."))
            }
        });
    }
}

impl Component for SettingsWindow {
    type Input = Input;
    type Message = Message;

    fn create(input: &Input, context: &ComponentContext<Self>) -> Self {
        let sender = context.sender();
        input.shared.with(|state| {
            state.settings = Some(sender.clone());
            // The window of the terminals stays while this one has the focus.
            state.surface.runner.set_dialog(true);
        });
        Self {
            shared: input.shared.clone(),
            sender,
            page: input.page.and_then(page_id).unwrap_or("window"),
            query: String::new(),
            hits: Vec::new(),
            marked: None,
            target: Target::default(),
            pages: ElementRef::new(),
            metrics: Rc::default(),
            measures: None,
            shows: None,
            tries: 0,
            drafts: HashMap::new(),
            records: None,
            refused: None,
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        if self.measures.is_none() {
            let (metrics, sender) = (Rc::clone(&self.metrics), self.sender.clone());
            self.measures = Some(self.pages.observe_view(move |now| {
                if (metrics.replace(now).extent_height - now.extent_height).abs() > 0.5 {
                    let _ = sender.send(Message::Measured);
                }
            }));
        }
        match message {
            Message::Open(page) => {
                if let Some(page) = page.and_then(page_id) {
                    self.page = page;
                }
                let _ = context.activate_window();
            }
            Message::Page(page) => {
                if let Some(page) = page.as_deref().and_then(page_id) {
                    self.page = page;
                }
                self.records = None;
            }
            Message::Set(key, value) => self.shared.with(|state| state.surface.runner.set_setting(key, &value)),
            Message::Draft(key, text) => {
                self.drafts.insert(key, text);
            }
            Message::Written(key) => {
                if let Some(text) = self.drafts.remove(key) {
                    self.shared.with(|state| state.surface.runner.set_setting(key, &text));
                }
            }
            // The field takes over the chosen text, which searches for nothing.
            Message::Query(query) if self.hits.iter().any(|hit| hit_text(hit) == *query) => {
                self.hits.clear();
                self.query.clear();
            }
            Message::Query(query) => {
                self.hits = self
                    .shared
                    .with(|state| search::settings(&query, &Around(state.surface.runner.front())));
                self.query = query.to_string();
            }
            Message::Found(text) => {
                let hit = self.hits.iter().find(|hit| hit_text(hit) == *text);
                if let Some(hit) = hit {
                    self.page = hit.page;
                    let timer = context.set_local_timeout(MARKED, || Message::Unmark);
                    self.marked = (!hit.key.is_empty()).then(|| (hit.key.clone(), timer));
                    self.tries = TRIES;
                    self.shows = Some(context.set_local_timeout(FRAME, || Message::Shown));
                }
            }
            Message::Shown => {
                let sender = self.sender.clone();
                let asked = self.target.focus(move |taken| {
                    let _ = sender.send(Message::Aimed(taken));
                });
                self.shows = None;
                if !asked {
                    let _ = self.sender.send(Message::Aimed(false));
                }
            }
            Message::Aimed(taken) => {
                if taken {
                    self.scroll();
                }
                self.tries = if taken { 0 } else { self.tries.saturating_sub(1) };
                if self.tries > 0 {
                    self.shows = Some(context.set_local_timeout(FRAME, || Message::Shown));
                }
            }
            Message::Measured => self.scroll(),
            Message::Unmark => self.marked = None,
            Message::Record(action) => {
                self.records = (self.records != Some(action)).then_some(action);
                self.refused = None;
            }
            Message::Recorded(sequence) => {
                if let Some(action) = self.records.take() {
                    self.set_shortcut(action, &[sequence]);
                }
            }
            Message::Shortcut(action, sequences) => self.set_shortcut(action, &sequences),
            Message::Changed => {}
        }
    }

    fn view(&self, _: &Input, context: &mut ViewContext<Self>) -> View {
        let (theme, above) = self.shared.with(|state| {
            let settings = state.surface.runner.settings();
            (window_theme(&settings.color_scheme), settings.keep_above)
        });
        context.window_visuals(
            WindowVisuals::new()
                .client_size(SIZE.0, SIZE.1)
                .initial_position(system::centered(SIZE.0, SIZE.1))
                .is_always_on_top(above)
                .theme(theme)
                .backdrop(SystemBackdrop::Mica),
        );
        let shortcuts = (SHORTCUTS, tr("@title Preferences page name", "Shortcuts"));
        let items = pages::titles().into_iter().chain([shortcuts]).map(|(id, title)| {
            let item = NavigationViewItem::new()
                .tag(id)
                .icon(Icon::font(glyph(id)))
                .content(title)
                .is_selected(id == self.page);
            keyed(id, item)
        });
        let find = tr("@label:textbox", "Find a setting");
        let none = tr("@info:placeholder", "No matching settings");
        let found: Vec<String> = match self.hits.as_slice() {
            [] if !self.query.trim().is_empty() => vec![none],
            hits => hits.iter().map(hit_text).collect(),
        };
        let field = AutoSuggestBox::new()
            .automation_name(find.as_str())
            .placeholder_text(find)
            .query_icon(Icon::font("\u{e721}"))
            .items_source(found)
            .on_text_changed(context.callback(Message::Query))
            .on_suggestion_chosen(context.callback(Message::Found));
        let content = if self.page == SHORTCUTS {
            self.shortcuts(context)
        } else {
            self.page(context)
        };
        let navigation = NavigationView::new()
            .is_settings_visible(false)
            // The search is in the pane, so it stays open in a narrow window too.
            .pane_display_mode(NavigationViewPaneDisplayMode::Left)
            .is_back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .open_pane_length(280.0)
            .pane_custom_content(
                Border::new()
                    .margin(Thickness::new(16.0, 4.0, 16.0, 8.0))
                    .content(field),
            )
            .keyed_menu_items(items.collect::<Vec<_>>())
            .on_selection_changed(context.callback(Message::Page))
            .content(ScrollView::new().element_ref(&self.pages).content(content));
        context.window_frame(tr("@title:menu", "Settings"), navigation)
    }
}

/// Names a control as the one that the search found, if it is.
macro_rules! aim {
    ($control:expr, $sought:expr, $target:expr) => {
        if $sought {
            $control.element_ref(&$target)
        } else {
            $control
        }
    };
}

/// The icon of a page.
fn glyph(page: &str) -> &'static str {
    match page {
        "window" => "\u{e737}",
        "behavior" => "\u{e713}",
        "appearance" => "\u{e790}",
        "terminal" => "\u{e756}",
        "terminal-behavior" => "\u{e962}",
        "security" => "\u{e72e}",
        _ => "\u{e765}",
    }
}

/// What a page needs to show its rows.
struct Values {
    settings: Value,
    locked: Vec<&'static str>,
    history: HistoryMemory,
}

impl Values {
    /// A value as the settings store it.
    fn text(&self, key: &str) -> String {
        match self.settings.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(value) => value.to_string(),
            None => String::new(),
        }
    }

    fn number(&self, key: &str) -> f64 {
        self.settings.get(key).and_then(Value::as_f64).unwrap_or_default()
    }

    fn is_on(&self, key: &str) -> bool {
        self.settings.get(key).and_then(Value::as_bool).unwrap_or_default()
    }
}

fn plain(text: &str) -> TextBlock {
    TextBlock::new().text(text).text_wrapping(TextWrapping::Wrap)
}

/// A text below another, smaller and paler, as in the settings of Windows.
fn small(text: &str) -> TextBlock {
    plain(text).font_size(12.0).opacity(0.75)
}

fn bold(text: &str, size: f64) -> TextBlock {
    plain(text).font_size(size).font_weight(FontWeight::SEMI_BOLD)
}

fn name(row: &Row) -> &str {
    row.label.trim_end_matches(':')
}

/// The groups of a page below its title.
fn layout(id: &str, title: &str, groups: Vec<KeyedView>) -> View {
    let heading = bold(title, 28.0);
    let views = std::iter::once(keyed(format!("{id}-title"), heading)).chain(groups);
    StackPanel::new()
        .spacing(16.0)
        .max_width(1000.0)
        .margin(Thickness::new(32.0, 16.0, 32.0, 32.0))
        .keyed_children(views.collect::<Vec<_>>())
        .into()
}

impl SettingsWindow {
    fn page(&self, context: &ViewContext<Self>) -> View {
        let found = self.shared.with(|state| {
            let runner = &state.surface.runner;
            let settings = runner.settings();
            let lines = usize::try_from(settings.history_lines).unwrap_or(0);
            let values = Values {
                settings: settings.to_config_json(),
                locked: pages::locked(settings),
                history: driver::history_memory(runner.app(), lines),
            };
            pages::page(self.page, &Around(runner.front())).map(|page| (page, values))
        });
        let Some((page, values)) = found else {
            return StackPanel::new().into();
        };
        let groups = page
            .groups
            .iter()
            .enumerate()
            .map(|(index, group)| {
                let key = format!("group-{index}");
                let view = self.group(group, self.marks(&key), &values, context);
                keyed(format!("{}-{key}", page.id), view)
            })
            .collect();
        layout(page.id, &page.title, groups)
    }

    fn marks(&self, key: &str) -> bool {
        self.marked.as_ref().is_some_and(|(marked, _)| marked == key)
    }

    fn group(&self, group: &Group, marked: bool, values: &Values, context: &ViewContext<Self>) -> View {
        let title = bold(&group.title, 14.0).margin(Thickness::new(0.0, 8.0, 0.0, 4.0));
        let title = if marked {
            title.foreground(ThemeBrush::AccentText)
        } else {
            title
        };
        let mut views = vec![keyed("title", title)];
        for (index, row) in group.rows.iter().enumerate() {
            // Of a group, its first row.
            let sought = self.marks(row.key) || (marked && index == 0);
            let control = self.control(row, sought, values, context);
            let notes = row.notes.iter().filter_map(|note| note_text(note, &values.history));
            let wide = matches!(row.control, Control::Lines | Control::Radio(_));
            let card = card(name(row), &row.description, notes, control, wide, self.marks(row.key));
            views.push(keyed(row.key, card));
        }
        StackPanel::new().spacing(4.0).keyed_children(views).into()
    }

    /// The control of a row.
    fn control(&self, row: &Row, sought: bool, values: &Values, context: &ViewContext<Self>) -> Option<View> {
        let (key, name) = (row.key, name(row));
        let works = !values.locked.contains(&key);
        Some(match &row.control {
            Control::Switch { inverted } => {
                let inverted = *inverted;
                aim!(ToggleSwitch::new(), sought, self.target.switch)
                    .automation_name(name)
                    .is_enabled(works)
                    .is_on(values.is_on(key) != inverted)
                    .on_toggled(context.callback(move |on: bool| Message::Set(key, (on != inverted).to_string())))
                    .into()
            }
            Control::Number {
                from,
                to,
                step,
                unit,
                zero,
            } => {
                let value = values.number(key);
                let number = aim!(NumberBox::new(), sought, self.target.number)
                    .automation_name(name)
                    .is_enabled(works)
                    .minimum(f64::from(*from))
                    .maximum(f64::from(*to))
                    .small_change(f64::from(*step))
                    .spin_button_placement_mode(NumberBoxSpinButtonPlacementMode::Inline)
                    .value(value)
                    .on_value_changed(context.callback(move |value: Option<f64>| {
                        Message::Set(key, value.unwrap_or_default().round().to_string())
                    }));
                let beside = if value == 0.0 && !zero.is_empty() { zero } else { *unit };
                beside_each_other((number, plain(beside).vertical_alignment(VerticalAlignment::Center)))
            }
            Control::Slider { from, to } => aim!(Slider::new(), sought, self.target.slider)
                .automation_name(name)
                .is_enabled(works)
                .width(240.0)
                .minimum(f64::from(*from))
                .maximum(f64::from(*to))
                .step_frequency(1.0)
                .value(values.number(key))
                .on_value_changed(context.callback(move |value: f64| Message::Set(key, value.round().to_string())))
                .into(),
            Control::Choice(choices) => {
                let stored = values.text(key);
                let known: Vec<String> = choices.iter().map(|choice| choice.value.clone()).collect();
                aim!(ComboBox::new(), sought, self.target.choice)
                    .automation_name(name)
                    .is_enabled(works)
                    .min_width(200.0)
                    .items_source(choices.iter().map(|choice| choice.text.as_str()))
                    .selected_index(known.iter().position(|value| *value == stored))
                    .on_selection_changed(context.callback(chosen(key, known)))
                    .into()
            }
            Control::Radio(choices) => {
                let stored = values.text(key);
                let known: Vec<String> = choices.iter().map(|choice| choice.value.clone()).collect();
                RadioButtons::new()
                    .automation_name(name)
                    .is_enabled(works)
                    .items_source(choices.iter().map(|choice| choice.text.as_str()))
                    .selected_index(known.iter().position(|value| *value == stored))
                    .on_selection_changed(context.callback(chosen(key, known)))
                    .into()
            }
            Control::Text | Control::Lines => {
                let lines = row.control == Control::Lines;
                let text = self.drafts.get(key).cloned().unwrap_or_else(|| values.text(key));
                let field = aim!(TextBox::new(), sought, self.target.text)
                    .automation_name(name)
                    .is_enabled(works)
                    .accepts_return(lines)
                    .text(text)
                    .on_text_changed(context.callback(move |text: Rc<str>| {
                        // A field with several lines ends them as old Macs did.
                        Message::Draft(key, text.replace('\r', "\n"))
                    }));
                let field = if lines {
                    field.min_height(80.0)
                } else {
                    field.width(240.0)
                };
                Border::new()
                    .on_lost_focus(context.callback(move |_| Message::Written(key)))
                    .content(field)
                    .into()
            }
            Control::Color => {
                let target = sought.then_some(&self.target.button);
                color_button(key, name, &values.text(key), works, target, context)
            }
            Control::OptionalColor { fallback } => {
                let (text, fallback) = (values.text(key), *fallback);
                let on = !text.is_empty();
                let switch = aim!(ToggleSwitch::new(), sought, self.target.switch)
                    .automation_name(name)
                    .is_enabled(works)
                    .is_on(on)
                    .on_toggled(context.callback(move |on: bool| {
                        Message::Set(key, if on { fallback.to_owned() } else { String::new() })
                    }));
                if on {
                    beside_each_other((switch, color_button(key, name, &text, works, None, context)))
                } else {
                    switch.into()
                }
            }
            // Features that this interface does not have yet, or texts alone.
            Control::Autostart | Control::Shortcuts | Control::Import | Control::Info => return None,
        })
    }

    /// The page with the shortcuts: the one from anywhere, and those of the window.
    fn shortcuts(&self, context: &ViewContext<Self>) -> View {
        let (toggle, all) = self.shared.with(|state| {
            let front = state.surface.runner.front();
            let all: Vec<_> = actions::DEFAULT_SHORTCUTS
                .iter()
                .map(|(name, defaults)| (*name, actions::sequences(front.store(), name), *defaults))
                .collect();
            (front.toggle(), all)
        });
        let first = card(
            &action_text(TOGGLE).unwrap_or_default(),
            self.refused.as_deref().unwrap_or_default(),
            std::iter::empty(),
            Some(self.shortcut(TOGGLE, &toggle, context)),
            false,
            self.marks(TOGGLE),
        );
        let rows = all.into_iter().map(|(action, sequences, defaults)| {
            let title = action_text(action).unwrap_or_else(|| action.to_owned());
            let remove = tr("@info:tooltip", "Remove the shortcut");
            let back = tr("@info:tooltip", "Back to the default");
            let usual: Vec<String> = defaults.iter().map(ToString::to_string).collect();
            let button = |glyph: &str, name: String, works: bool, to: Vec<String>| {
                Button::new()
                    .style(ButtonStyle::Subtle)
                    .automation_name(format!("{name}: {title}"))
                    .is_enabled(works)
                    .on_click(context.callback(move |()| Message::Shortcut(action, to.clone())))
                    .content(
                        TextBlock::new()
                            .text(glyph)
                            .font_family("Segoe Fluent Icons, Segoe MDL2 Assets")
                            .font_size(12.0),
                    )
                    .tooltip(name)
            };
            let control = beside_each_other((
                self.shortcut(action, &sequences.join("; "), context),
                button("\u{e711}", remove, !sequences.is_empty(), Vec::new()),
                button("\u{e7a7}", back, sequences != usual, usual.clone()),
            ));
            let view = card(&title, "", std::iter::empty(), Some(control), false, self.marks(action));
            keyed(action, view)
        });
        let rows = StackPanel::new().spacing(4.0).keyed_children(rows.collect::<Vec<_>>());
        let title = tr("@title Preferences page name", "Shortcuts");
        layout(SHORTCUTS, &title, vec![keyed("first", first), keyed("rows", rows)])
    }

    /// A button with a shortcut, which takes the next key after a click on it.
    fn shortcut(&self, action: &'static str, shown: &str, context: &ViewContext<Self>) -> View {
        let records = self.records == Some(action);
        let text = if records { "\u{2026}" } else { shown };
        let button = aim!(Button::new(), self.marks(action), self.target.button)
            .min_width(160.0)
            .automation_name(format!("{}: {shown}", action_text(action).unwrap_or_default()))
            .style(if records {
                ButtonStyle::Accent
            } else {
                ButtonStyle::Default
            })
            .on_click(context.callback(move |()| Message::Record(action)))
            .content(text);
        let sender = self.sender.clone();
        let heard = RoutedCallback::new(move |info: KeyEventInfo| {
            if !records {
                return false;
            }
            let press = Press {
                code: info.key.0,
                scan: info.status.scan_code,
                extended: info.status.is_extended,
            };
            let key = keys::key(&press);
            if let Some(sequence) = shortcuts::sequence(keys::modifiers(info.modifiers), key) {
                let _ = sender.send(Message::Recorded(sequence));
            }
            true
        });
        Border::new().on_preview_key_down(heard).content(button).into()
    }
}

fn beside_each_other(views: impl windows_reactor::IntoViews) -> View {
    StackPanel::new()
        .orientation(Orientation::Horizontal)
        .spacing(8.0)
        .children(views)
        .into()
}

fn chosen(key: &'static str, values: Vec<String>) -> impl Fn(Option<usize>) -> Message {
    move |index| match index.and_then(|index| values.get(index)) {
        Some(value) => Message::Set(key, value.clone()),
        None => Message::Changed,
    }
}

fn color_button(
    key: &'static str,
    name: &str,
    text: &str,
    works: bool,
    target: Option<&ElementRef<Button>>,
    context: &ViewContext<SettingsWindow>,
) -> View {
    let color = parse_color(text).unwrap_or(Color::rgb(0, 0, 0));
    let picker = ColorPicker::new()
        .color(color)
        .on_color_changed(context.callback(move |color: Color| Message::Set(key, color_text(color))));
    let swatch = Border::new()
        .width(32.0)
        .height(20.0)
        .corner_radius(CornerRadius::uniform(4.0))
        .background(color);
    let arrow = TextBlock::new()
        .text("\u{e70d}")
        .font_family("Segoe Fluent Icons, Segoe MDL2 Assets")
        .font_size(10.0)
        .vertical_alignment(VerticalAlignment::Center);
    let button = match target {
        Some(target) => Button::new().element_ref(target),
        None => Button::new(),
    };
    button
        .automation_name(name)
        .is_enabled(works)
        .content(beside_each_other((swatch, arrow)))
        .flyout_with(Flyout::rich(picker))
}

/// What a note says now, if anything.
fn note_text(note: &Note, history: &HistoryMemory) -> Option<String> {
    match note {
        Note::Text(text) => Some(text.clone()),
        Note::HistoryEach(text) => Some(text.replace("%1", &size_text(history.each))),
        Note::HistoryAll(text) => Some(text.replace("%1", &size_text(history.all))),
        Note::HistoryWarning(text) => history.warn.then(|| text.clone()),
        Note::Autostart => None,
    }
}

/// A row: its texts at the left, and its control at the right, or below them where it is wide.
fn card(
    label: &str,
    description: &str,
    notes: impl Iterator<Item = String>,
    control: Option<View>,
    wide: bool,
    marked: bool,
) -> View {
    let mut texts = Vec::new();
    if !label.is_empty() {
        texts.push(keyed("label", plain(label)));
    }
    if !description.is_empty() {
        texts.push(keyed("description", small(description)));
    }
    texts.extend(
        notes
            .enumerate()
            .map(|(index, note)| keyed(format!("note-{index}"), small(&note))),
    );
    let texts = StackPanel::new()
        .spacing(2.0)
        .vertical_alignment(VerticalAlignment::Center)
        .keyed_children(texts);
    let mut parts = vec![keyed("texts", texts)];
    if let Some(control) = control {
        let place = Border::new().content(control);
        let place = if wide {
            place.grid_row(1).margin(Thickness::new(0.0, 8.0, 0.0, 0.0))
        } else {
            place
                .grid_column(1)
                .vertical_alignment(VerticalAlignment::Center)
                .horizontal_alignment(HorizontalAlignment::Right)
        };
        parts.push(keyed("control", place));
    }
    let grid = Grid::new().column_spacing(16.0).keyed_children(parts);
    let grid = if wide {
        grid.rows([GridLength::Auto, GridLength::Auto])
    } else {
        grid.columns([GridLength::STAR, GridLength::Auto])
    };
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(if marked {
            ThemeBrush::Accent
        } else {
            ThemeBrush::CardStroke
        })
        .border_thickness(Thickness::uniform(if marked { 2.0 } else { 1.0 }))
        .corner_radius(CornerRadius::uniform(4.0))
        .padding(Thickness::new(16.0, 12.0, 16.0, 12.0))
        .content(grid)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_later_on_a_page_lies_further_down() {
        let row = |key| Row {
            key,
            label: String::new(),
            description: String::new(),
            notes: Vec::new(),
            control: Control::Switch { inverted: false },
        };
        let group = |rows| Group {
            title: String::new(),
            rows,
        };
        let groups = [group(vec![row("a"), row("b")]), group(vec![row("c")])];
        let places = ["group-0", "a", "b", "group-1", "c"].map(|key| share(&groups, key).unwrap());
        assert!(places.is_sorted(), "{places:?}");
        assert!(places[0] > 0.0 && places[4] < 1.0);
        assert_eq!(share(&groups, "d"), None);
        let lines = Row {
            control: Control::Lines,
            ..row("e")
        };
        assert!(height(&lines) > height(&row("f")) + 60.0, "a field with several lines");
    }

    #[test]
    fn a_size_has_a_unit_that_fits() {
        let texts = [0, 1023, 1536, 20 << 20, 3 << 30, 5 << 40].map(size_text);
        assert_eq!(texts, ["0 B", "1023 B", "1.5 KB", "20 MB", "3.0 GB", "5120 GB"]);
    }
}
