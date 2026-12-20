// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The drop-down window: the terminals, with the search and the tabs of `WinUI` below them.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use kudari_core::app::{Confirm, Effect, Question, Tab, TerminalCommand};
use kudari_core::i18n::{tr, tr_arg};
use kudari_core::pane::Search;
use kudari_core::runner::{Front, Runner, listen};
use kudari_core::services::{self, GlobalShortcut, Selection};
use kudari_core::sessions::{SessionId, TerminalId};
use kudari_core::surface::Way;
use kudari_core::terminal;
use kudari_core::{colors, menus, shells};
use serde_json::{Value, json};
use windows::Foundation::TypedEventHandler;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_canvas::{Canvas, Invalidator};
use windows_reactor::{
    Application, ApplicationContext, ApplicationView, ApplicationViewContext, Border, Button, ButtonStyle, Color,
    ColorPicker, ColorScheme, Component, ComponentCompletion, ComponentContext, ComponentTimer, ContentDialog,
    ContentDialogButton, ContentDialogExt, ContentDialogResult, CornerRadius, DragDropAction, DragDropOperation,
    DragDropPolicy, DroppedData, ElementRef, FontWeight, Grid, GridLength, HorizontalAlignment, InfoBar,
    InputSystemCursorShape, Key, KeyEventInfo, LocalSender, Menu, MenuExt, MenuItem, NotifyIcon, NumberBox,
    NumberBoxSpinButtonPlacementMode, Orientation, PointerEventInfo, RoutedCallback, StackPanel, SystemBackdrop,
    TextBlock, TextBox, TextTrimming, TextWrapping, ThemeBrush, Thickness, TooltipExt, VerticalAlignment, View,
    ViewContext, VirtualKey, WindowTheme, WindowVisuals, keyed,
};

use crate::input::{self, Input};
use crate::menu::Entries;
use crate::post::{self, Mail};
use crate::services::{Windows, flush_settings};
use crate::settings::{self, SettingsWindow};
use crate::system::{self, BOARD, Handle};
use crate::terminals::{Shared, Terminals};

/// The shortcut from anywhere, or another start of Kudari. It may come before there is a window.
static TOGGLE: OnceLock<ComponentCompletion<Message>> = OnceLock::new();

pub fn toggled() {
    if let Some(window) = TOGGLE.get() {
        let _ = window.clone().complete_with(|| Message::Toggle);
    }
}

thread_local! {
    /// The window, for the icon beside the clock, and the other way around.
    static MAIN: RefCell<Option<LocalSender<Message>>> = const { RefCell::new(None) };
    static TRAY: RefCell<Option<LocalSender<Tray>>> = const { RefCell::new(None) };
}

fn tell_main(message: Message) {
    MAIN.with_borrow(|main| {
        if let Some(main) = main {
            let _ = main.send(message);
        }
    });
}

/// What the icon beside the clock offers.
const ACTIONS: [&str; 2] = ["options_configure", "file_quit"];

/// The program: the window and the icon beside the clock.
pub struct Kudari {
    tray: bool,
}

#[derive(Clone)]
pub enum Tray {
    Activated,
    Action(&'static str),
    Show(bool),
}

impl Application for Kudari {
    type Input = ();
    type Message = Tray;

    fn create((): &(), context: &ApplicationContext<Self>) -> Self {
        TRAY.set(Some(context.sender()));
        context.show_window("main");
        Self { tray: false }
    }

    fn update(&mut self, message: Tray, _: &ApplicationContext<Self>) {
        match message {
            Tray::Activated => tell_main(Message::TrayActivated),
            Tray::Action(name) => tell_main(Message::Action(name)),
            Tray::Show(shown) => self.tray = shown,
        }
    }

    fn view(&self, (): &(), context: &ApplicationViewContext<Self>) -> ApplicationView {
        let view = ApplicationView::new().window::<MainWindow>("main", ());
        if !self.tray {
            return view;
        }
        let text = |name: &str| menus::action_text(name).unwrap_or_default();
        let items = ACTIONS.map(|name| MenuItem::item(name, text(name)));
        let clicked = context.callback(|key: Key| {
            let action = ACTIONS.into_iter().find(|name| Key::from(*name) == key);
            Tray::Action(action.unwrap_or_default())
        });
        let icon = std::env::current_exe().unwrap_or_default().with_file_name("kudari.ico");
        let icon = NotifyIcon::new(icon)
            .tooltip("Kudari")
            .on_activate(context.callback(|_| Tray::Activated))
            .menu(Menu::new(items, clicked));
        view.notify_icon("tray", icon)
    }
}

pub enum Message {
    Handle(Handle),
    /// The window with the keyboard is there.
    Ready(Handle),
    Toggle,
    TrayActivated,
    /// The app wants something shown.
    Effects,
    /// The surface has another size.
    Surface,
    Dark(bool),
    /// The user chose another accent.
    Accent,
    /// Another window is in front, of Kudari or of another program.
    Foreground,
    Pointer(InputSystemCursorShape),
    Dropped(DroppedData),
    Select(SessionId),
    Close(SessionId),
    Rename(SessionId),
    Wheel(bool),
    Action(&'static str),
    KeepOpen(bool),
    Choose(Option<Value>),
    TabMenu(SessionId),
    TerminalMenu(f64, f64),
    Retry(TerminalId),
    Field(Field),
    Answer(ContentDialogResult),
    Dismiss,
    /// The terminals get the keyboard back.
    Focus,
    /// A menu or a tip is gone.
    MenuClosed,
    SearchText(String),
    SearchOption(SearchOption),
    Find(Way),
    CloseSearch,
    FieldShown,
    Grip(Grip),
    File(TerminalId, Purpose, Option<PathBuf>),
}

/// What a dialog asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Text(String),
    Number(i32),
    Color(Color),
}

#[derive(Clone, Copy)]
pub enum SearchOption {
    Case,
    Expression,
    Highlight,
}

#[derive(Clone, Copy)]
pub enum Grip {
    Held,
    Moved,
    Released,
}

#[derive(Clone, Copy)]
pub enum Purpose {
    /// Writes the output there now.
    Save,
    /// Writes it there from now on.
    AutoSave,
}

#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    Question(Question),
    Rename(SessionId, String),
    History(TerminalId, i32),
    TabColor(SessionId, Color),
    Welcome,
    About,
}

struct SearchBar {
    terminal: TerminalId,
    text: String,
    how: Search,
    failed: bool,
}

pub struct MainWindow {
    shared: Shared,
    surface: View,
    window: Option<Handle>,
    dialog: Option<Dialog>,
    waiting: VecDeque<Dialog>,
    notice: Option<String>,
    search: Option<SearchBar>,
    field: ElementRef<TextBox>,
    /// The field of the search gets the keyboard as soon as it is there.
    focus_field: bool,
    field_timer: Option<ComponentTimer>,
    shape: InputSystemCursorShape,
    /// The menus of the terminals and of a tab, from when the button went down.
    terminal_menu: Entries,
    tab_menu: Option<(SessionId, Entries)>,
    /// While the grip is dragged, the height that it shows, in percent.
    height: Option<i32>,
    /// Tells of another accent for as long as it lives.
    _colors: Option<UISettings>,
}

/// Whether Windows itself is dark, as the window is too without a setting.
fn is_dark(colors: &UISettings) -> bool {
    colors
        .GetColorValue(UIColorType::Background)
        .is_ok_and(|color| color.R < 128)
}

impl MainWindow {
    /// Puts the window where the settings want it, on the screen they name.
    fn place(&self) {
        let Some(window) = self.window else {
            return;
        };
        let (place, above) = self.shared.with(|state| {
            let runner = &state.surface.runner;
            let settings = runner.settings();
            let name = services::work_area(runner.front(), settings.screen).output;
            let mut screens = system::monitors();
            let index = screens.iter().position(|screen| screen.name == name).unwrap_or(0);
            let screen = (index < screens.len()).then(|| screens.swap_remove(index));
            let place = screen.map(|screen| {
                if runner.app().fullscreen() {
                    let [left, top, right, bottom] = screen.all;
                    return [left, top, right - left, bottom - top];
                }
                let [left, top, right, bottom] = screen.free;
                let height = self.height.unwrap_or(settings.height);
                let part = |length: i32, percent: i32| (i64::from(length) * i64::from(percent) / 100) as i32;
                let width = part(right - left, settings.width);
                [
                    left + part(right - left - width, settings.position),
                    top,
                    width,
                    part(bottom - top, height),
                ]
            });
            (place, settings.keep_above)
        });
        if let Some(place) = place {
            window.place(place, above);
        }
    }

    /// Gives the terminals the keyboard, unless the window asks something.
    fn focus(&self) {
        if self.dialog.is_none()
            && let Some(input) = self.shared.with(|state| state.input())
        {
            input::focus(input);
        }
    }

    fn ask(&mut self, dialog: Dialog) {
        self.shared.with(|state| state.surface.runner.set_dialog(true));
        if self.dialog.is_some() {
            self.waiting.push_back(dialog);
        } else {
            self.dialog = Some(dialog);
        }
    }

    /// Shows what the app asked for, in its order.
    fn effects(&mut self, context: &ComponentContext<Self>) {
        let effects = self.shared.with(|state| state.surface.runner.front().effects.take());
        let mut arrange = false;
        for effect in effects {
            match effect {
                Effect::Publish | Effect::UpdateActions => arrange = true,
                Effect::PublishSettings => {
                    self.shared.with(Terminals::apply_settings);
                    self.place();
                    let shown = self
                        .shared
                        .with(|state| state.surface.runner.settings().show_systray_icon);
                    tell_tray(shown);
                    arrange = true;
                }
                Effect::UpdateWorkArea => self.place(),
                Effect::Focus(_) => {
                    arrange = true;
                    self.focus();
                }
                Effect::Highlight { terminal, persistent } => {
                    self.shared.with(|state| state.surface.highlight(terminal, persistent));
                }
                Effect::RemoveHighlight => self.shared.with(|state| state.surface.remove_highlight()),
                Effect::Notify { text, .. } => self.notice = Some(text),
                Effect::Ask(question) => self.ask(Dialog::Question(question)),
                Effect::Quit => {
                    flush_settings();
                    std::process::exit(0);
                }
                Effect::WindowVisible(visible) => self.show(visible),
                Effect::Refocus => {
                    if let Some(window) = self.window {
                        window.show(true);
                    }
                    self.focus();
                }
                Effect::Fullscreen(_) => {
                    self.place();
                    arrange = true;
                }
                Effect::RenameTab(session) => self.rename(session),
                Effect::FirstRun => self.ask(Dialog::Welcome),
                Effect::OpenSettings(page) => self.open_settings(page, context),
                Effect::TerminalAction { terminal, action } => self.action(terminal, &action),
                Effect::Terminal { terminal, command } => self.command(terminal, &command, context),
                // The library cannot open a menu on its own; the menus open with the mouse.
                // This interface does not open menus on its own and has no packages and agents yet.
                // The last four are done by now.
                Effect::OpenMenu
                | Effect::OpenTabMenu(_)
                | Effect::Import
                | Effect::AskAgent(_)
                | Effect::CloseAgentQuestion
                | Effect::AgentAccess(_)
                | Effect::Stop(_)
                | Effect::RestartSilence(_)
                | Effect::Repaint(_)
                | Effect::AutoSave => {}
            }
        }
        if arrange {
            self.shared.with(|state| {
                state.surface.arrange();
                // Another terminal may have the keyboard now.
                state.read();
            });
            if let Some(search) = &self.search
                && self.shared.with(|state| state.surface.active()) != Some(search.terminal)
            {
                self.close_search();
            }
        }
    }

    fn show(&mut self, visible: bool) {
        let Some(window) = self.window else {
            return;
        };
        if visible {
            self.place();
        }
        window.show(visible);
        if visible {
            self.focus();
            self.shared.with(|state| {
                state.surface.runner.after_show();
                // Titles and badges are due at once, after a long time hidden.
                state.surface.runner.poll();
                state.redraw();
            });
        }
    }

    fn open_settings(&self, page: Option<&'static str>, context: &ComponentContext<Self>) {
        let open = self.shared.with(|state| {
            state
                .settings
                .as_ref()
                .is_some_and(|window| window.send(settings::Message::Open(page)))
        });
        if !open {
            let _ = context.open_window::<SettingsWindow>(settings::Input {
                shared: self.shared.clone(),
                page,
            });
        }
    }

    fn rename(&mut self, session: SessionId) {
        let title = self.tab(session).map(|tab| tab.title);
        self.ask(Dialog::Rename(session, title.unwrap_or_default()));
    }

    fn tab(&self, session: SessionId) -> Option<Tab> {
        self.shared.with(|state| {
            let tabs = &state.surface.model()?.tabs;
            tabs.iter().find(|tab| tab.id == session).cloned()
        })
    }

    fn action(&mut self, terminal: TerminalId, action: &str) {
        if self.shared.with(|state| state.surface.action(terminal, action)) {
            return;
        }
        match action {
            "edit_find" => self.open_search(terminal),
            "edit_find_next" | "edit_find_prev" if self.search.is_none() => self.open_search(terminal),
            "edit_find_next" => self.find(Way::Forwards),
            "edit_find_prev" => self.find(Way::Backwards),
            _ => {}
        }
    }

    fn open_search(&mut self, terminal: TerminalId) {
        if self.search.is_none() {
            self.search = Some(SearchBar {
                terminal,
                text: String::new(),
                how: Search {
                    case_sensitive: false,
                    regular_expression: false,
                    highlight_all: true,
                },
                failed: false,
            });
        }
        self.focus_field = true;
    }

    fn close_search(&mut self) {
        self.focus_field = false;
        if let Some(search) = self.search.take() {
            self.shared.with(|state| state.surface.end_search(search.terminal));
        }
        self.focus();
    }

    fn find(&mut self, way: Way) {
        let Some(search) = &mut self.search else {
            return;
        };
        let (terminal, how) = (search.terminal, search.how);
        let found = self.shared.with(|state| {
            let near = state.surface.find(terminal, &search.text, how, way);
            // Nothing so near: the whole history decides.
            near.or_else(|| state.surface.find(terminal, &search.text, how, Way::Backwards))
        });
        search.failed = found == Some(false);
    }

    fn command(&mut self, terminal: TerminalId, command: &TerminalCommand, context: &ComponentContext<Self>) {
        let ask = |purpose: Purpose| {
            let Some(window) = self.window else {
                return;
            };
            let completion = context.completion();
            // The dialog of Windows has a message loop of its own, so it gets a thread as well.
            std::thread::spawn(move || {
                let path = system::ask_file(window, "output.txt");
                let _ = completion.complete_with(move || Message::File(terminal, purpose, path));
            });
            self.shared.with(|state| state.surface.runner.set_dialog(true));
        };
        match command {
            TerminalCommand::AdjustHistory => {
                let lines = terminal::backend(terminal).map_or(0, |backend| backend.history_lines());
                self.ask(Dialog::History(terminal, i32::try_from(lines).unwrap_or(i32::MAX)));
            }
            TerminalCommand::SaveOutput => ask(Purpose::Save),
            TerminalCommand::AutoSave(true) => ask(Purpose::AutoSave),
            _ => {}
        }
    }

    fn file(&mut self, terminal: TerminalId, purpose: Purpose, path: Option<PathBuf>) {
        self.shared.with(|state| state.surface.runner.set_dialog(false));
        if let Some((backend, path)) = terminal::backend(terminal).zip(path) {
            match purpose {
                Purpose::Save => {
                    if let Err(error) = backend.save_output(&path) {
                        self.notice = Some(error.to_string());
                    }
                }
                Purpose::AutoSave => {
                    if let Ok(mut place) = backend.auto_save.lock() {
                        *place = Some(path);
                    }
                }
            }
        }
        self.focus();
    }

    /// Carries out an entry of a menu.
    fn choose(&mut self, entry: &Value) {
        let text = |name: &str| entry.get(name).and_then(Value::as_str).unwrap_or_default();
        let number = |name: &str| {
            entry
                .get(name)
                .and_then(Value::as_i64)
                .and_then(|value| i32::try_from(value).ok())
        };
        let is = |name: &str| entry.get(name).and_then(Value::as_bool).unwrap_or_default();
        match text("type") {
            "action" if text("name") == "help_about_app" => self.ask(Dialog::About),
            "action" => self.shared.with(|state| {
                state
                    .surface
                    .runner
                    .trigger(text("name"), is("checkable") && !is("checked"));
            }),
            "value" => {
                if let Some(value) = number("value") {
                    self.shared
                        .with(|state| state.surface.runner.choose(text("kind"), value));
                }
            }
            "link" => self.shared.with(|state| {
                let front = state.surface.runner.front();
                if is("copy") {
                    services::Clipboard::copy(front, text("link"), Selection::Clipboard);
                } else {
                    terminal::open_link(text("link"), front);
                }
            }),
            "shell" => self.shared.with(|state| {
                state.surface.runner.add_session(Some(text("shell")));
            }),
            "tab-color" => {
                let Some(session) = number("session") else {
                    return;
                };
                if is("reset") {
                    self.shared
                        .with(|state| state.surface.runner.update(|app| app.set_tab_color(session, None)));
                } else {
                    let color = parse_color(text("color")).unwrap_or(Color::rgb(0, 95, 184));
                    self.ask(Dialog::TabColor(session, color));
                }
            }
            _ => {}
        }
        self.focus();
    }

    /// Takes the answer of the dialog that shows, and shows the next one.
    fn answer(&mut self, accepted: bool) {
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        self.shared.with(|state| {
            let runner = &mut state.surface.runner;
            match dialog {
                Dialog::Question(question) => runner.answer(question.id, accepted),
                Dialog::Rename(session, title) if accepted => runner.update(|app| app.rename_tab(session, &title)),
                Dialog::History(terminal, lines) if accepted => {
                    if let Some(backend) = terminal::backend(terminal) {
                        backend.set_history_lines(usize::try_from(lines).unwrap_or(0));
                    }
                }
                Dialog::TabColor(session, color) if accepted => {
                    runner.update(|app| app.set_tab_color(session, Some(color_text(color))));
                }
                Dialog::Welcome => {
                    kudari_core::settings::mark_first_run_done(runner.front().store());
                    runner.reload_settings();
                }
                _ => {}
            }
        });
        self.dialog = self.waiting.pop_front();
        let more = self.dialog.is_some();
        self.shared.with(|state| state.surface.runner.set_dialog(more));
        self.focus();
    }

    fn field(&mut self, field: Field) {
        match (&mut self.dialog, field) {
            (Some(Dialog::Rename(_, title)), Field::Text(text)) => *title = text,
            (Some(Dialog::History(_, lines)), Field::Number(number)) => *lines = number,
            (Some(Dialog::TabColor(_, color)), Field::Color(chosen)) => *color = chosen,
            _ => {}
        }
    }

    /// The bottom edge follows the pointer. The height goes to the settings once, as each change
    /// there is written to the disk.
    fn grip(&mut self, grip: Grip) {
        match grip {
            Grip::Held => {
                self.height = Some(self.shared.with(|state| {
                    state.surface.drag_edge(true);
                    state.surface.runner.settings().height
                }));
            }
            Grip::Moved if self.height.is_some() => {
                let screen = system::pointer_monitor();
                let [_, top, _, bottom] = screen.free;
                let percent = (system::pointer().1 - top) * 100 / (bottom - top).max(1);
                self.height = Some(percent.clamp(10, 100));
                self.place();
            }
            Grip::Moved => {}
            Grip::Released => {
                let height = self.height.take();
                self.shared.with(|state| {
                    if let Some(height) = height {
                        state.surface.runner.set_setting("Height", &height.to_string());
                    }
                    state.surface.drag_edge(false);
                });
                self.focus();
            }
        }
    }
}

fn tell_tray(shown: bool) {
    TRAY.with_borrow(|tray| {
        if let Some(tray) = tray {
            let _ = tray.send(Tray::Show(shown));
        }
    });
}

/// The theme of the windows for the setting.
pub fn window_theme(setting: &str) -> WindowTheme {
    match setting {
        "light" => WindowTheme::Light,
        "dark" => WindowTheme::Dark,
        _ => WindowTheme::System,
    }
}

pub fn parse_color(text: &str) -> Option<Color> {
    colors::parse_color(text).map(|rgb| Color::rgb(rgb.r, rgb.g, rgb.b))
}

pub fn color_text(color: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

impl Component for MainWindow {
    type Input = ();
    type Message = Message;

    fn create((): &(), context: &ComponentContext<Self>) -> Self {
        kudari_core::timing::mark("window");
        listen(|event| post::send(Mail::Terminal(event)), &BOARD);
        MAIN.set(Some(context.sender()));
        let _ = TOGGLE.set(context.completion());
        let foreground = context.completion();
        system::watch_foreground(move || {
            let _ = foreground.clone().complete_with(|| Message::Foreground);
        });
        let closed = context.completion();
        system::watch_menus(move || {
            let _ = closed.clone().complete_with(|| Message::MenuClosed);
        });
        let _ = context.run_window(|handle| Message::Handle(Handle(handle.as_raw() as isize)));
        let front = Windows::default();
        let colors = UISettings::new().ok();
        if let Some(colors) = &colors {
            front.dark.set(is_dark(colors));
            let changed = context.completion();
            let handler = TypedEventHandler::new(move |_, _| {
                let _ = changed.clone().complete_with(|| Message::Accent);
                Ok(())
            });
            let _ = colors.ColorValuesChanged(&handler);
        }
        let toggle = front.toggle();
        let notice = (!system::listen_to(&toggle)).then(|| {
            tr_arg(
                "@info",
                "Windows does not give Kudari the shortcut %1, which another program may use. Choose another one on the page Shortcuts of the settings.",
                &toggle,
            )
        });
        let runner = Runner::new(front);
        tell_tray(runner.settings().show_systray_icon);
        let invalidator = Invalidator::new();
        let terminals = Terminals::new(runner, context.sender(), invalidator.clone());
        let shared = Shared::new(terminals);
        let drawn = shared.clone();
        let surface = Canvas::invalidated(&invalidator, move |context| {
            drawn.try_with(|state| state.draw(context)).unwrap_or_else(|| {
                post::send(Mail::Draw);
                Ok(())
            })
        })
        .on_error(|error| eprintln!("kudari: {error:?}"))
        .into();
        shared.open_post();
        Self {
            shared,
            surface,
            window: None,
            dialog: None,
            waiting: VecDeque::new(),
            notice,
            search: None,
            field: ElementRef::new(),
            focus_field: false,
            field_timer: None,
            shape: InputSystemCursorShape::IBeam,
            terminal_menu: Entries::default(),
            tab_menu: None,
            height: None,
            _colors: colors,
        }
    }

    fn update(&mut self, message: Message, context: &ComponentContext<Self>) {
        match message {
            Message::Handle(window) => {
                window.strip();
                self.window = Some(window);
                let ready = context.completion();
                input::create(window, move |input| match input {
                    Input::Ready(window) => {
                        let _ = ready.clone().complete_with(move || Message::Ready(window));
                    }
                    input => post::send(Mail::Input(input)),
                });
                self.place();
                self.shared.with(|state| state.surface.runner.start());
            }
            Message::Ready(window) => {
                self.shared.with(|state| state.hear(Input::Ready(window)));
                self.focus();
            }
            Message::Toggle => self.shared.with(|state| state.surface.runner.toggle_window()),
            Message::TrayActivated => self.shared.with(|state| state.surface.runner.tray_activated()),
            Message::Effects => self.effects(context),
            Message::Surface => {
                self.shared.with(|state| {
                    let (width, height, ratio) = state.sides();
                    state.surface.set_sides(width, height, ratio);
                });
                // Before the surface is there, nothing could take the focus.
                if self.search.is_none() {
                    self.focus();
                }
            }
            Message::Dark(dark) => self.shared.with(|state| {
                if state.surface.runner.front().dark.replace(dark) != dark {
                    state.surface.runner.theme_changed();
                }
            }),
            Message::Accent => self.shared.with(|state| state.surface.runner.theme_changed()),
            Message::Foreground => self
                .shared
                .with(|state| state.surface.set_foreground(system::has_focus())),
            Message::Pointer(shape) => self.shape = shape,
            Message::Dropped(dropped) => {
                let paths = match dropped {
                    DroppedData::StorageItems(items) => {
                        let paths: Vec<_> = items.into_iter().map(|item| item.path).collect();
                        paths.join("\n")
                    }
                    DroppedData::Text(_) | DroppedData::Unsupported => String::new(),
                };
                self.shared.with(|state| state.surface.dropped(&paths));
                self.focus();
            }
            Message::Select(session) => {
                self.shared
                    .with(|state| state.surface.runner.update(|app| app.raise(session)));
                self.focus();
            }
            Message::Close(session) => self.for_tab(session, "close-session", false),
            Message::Rename(session) => self.rename(session),
            Message::Wheel(next) => self.shared.with(|state| {
                state.surface.runner.update(|app| {
                    if next {
                        app.select_next_tab()
                    } else {
                        app.select_previous_tab()
                    }
                });
            }),
            Message::KeepOpen(keep) => {
                self.shared
                    .with(|state| state.surface.runner.trigger("keep-open", keep));
                self.focus();
            }
            Message::Action(name) => {
                self.shared.with(|state| state.surface.runner.trigger(name, true));
                self.focus();
            }
            Message::Choose(entry) => {
                if let Some(entry) = entry {
                    self.choose_for_tab(&entry);
                }
            }
            Message::TabMenu(session) => {
                let color = self.tab(session).map_or_default(|tab| tab.color);
                let menu = self.shared.with(|state| {
                    // The states are those of this tab, while its menu is made.
                    state.surface.runner.update(|app| app.menu_opened(session));
                    let states = state.surface.runner.action_states();
                    state.surface.runner.update(kudari_core::app::App::menu_closed);
                    menus::tab_menu_with_color(&states, session.into(), &color)
                });
                self.tab_menu = Some((session, Entries::new(&menu)));
            }
            Message::TerminalMenu(x, y) => {
                self.terminal_menu = Entries::new(&self.shared.with(|state| state.menu(x, y)));
            }
            Message::Retry(terminal) => {
                self.shared
                    .with(|state| state.surface.runner.update(|app| app.retry_start(terminal)));
                self.focus();
            }
            Message::Field(field) => self.field(field),
            Message::Answer(result) => self.answer(result == ContentDialogResult::Primary),
            Message::Dismiss => self.notice = None,
            Message::Focus => self.focus(),
            Message::MenuClosed => {
                // The keyboard stays with the buttons otherwise, where nobody types.
                let front = self.window.is_some_and(Handle::is_front);
                if front && self.search.is_none() && !system::menu_is_open() {
                    self.focus();
                }
            }
            Message::SearchText(text) => {
                if let Some(search) = &mut self.search
                    && search.text != text
                {
                    search.text = text;
                    self.find(Way::Typed);
                }
            }
            Message::SearchOption(option) => {
                if let Some(search) = &mut self.search {
                    let switch = match option {
                        SearchOption::Case => &mut search.how.case_sensitive,
                        SearchOption::Expression => &mut search.how.regular_expression,
                        SearchOption::Highlight => &mut search.how.highlight_all,
                    };
                    *switch = !*switch;
                    self.find(Way::Forwards);
                }
            }
            Message::Find(way) => self.find(way),
            Message::CloseSearch => self.close_search(),
            Message::FieldShown => self.field_timer = None,
            Message::Grip(grip) => self.grip(grip),
            Message::File(terminal, purpose, path) => self.file(terminal, purpose, path),
        }
        if self.focus_field && self.field_timer.is_none() {
            if self.field.request_focus() {
                self.focus_field = false;
            } else {
                // It exists once this update shows.
                self.field_timer = Some(context.set_local_timeout(Duration::from_millis(1), || Message::FieldShown));
            }
        }
    }

    fn view(&self, (): &(), context: &mut ViewContext<Self>) -> View {
        let (theme, see_through, blurs) = self.shared.with(|state| {
            let settings = state.surface.runner.settings();
            (
                window_theme(&settings.color_scheme),
                settings.opacity < 100,
                settings.blur,
            )
        });
        context.window_title("Kudari");
        // The place of the window in the order of all windows comes with its place on the screen.
        context.window_visuals(WindowVisuals::new().theme(theme).backdrop(if see_through && blurs {
            SystemBackdrop::Acrylic
        } else {
            SystemBackdrop::MicaAlt
        }));
        context.on_color_scheme(context.callback(|scheme| Message::Dark(scheme == ColorScheme::Dark)));

        let mut parts = Vec::new();
        if let Some(text) = &self.notice {
            let bar = InfoBar::new()
                .is_open(true)
                .message(text.as_str())
                .on_closed(context.callback(|()| Message::Dismiss));
            parts.push(keyed("notice", Border::new().grid_row(1).content(bar)));
        }
        parts.push(keyed("terminals", self.terminals(context)));
        if let Some(failed) = self.failed(context) {
            parts.push(keyed("failed", failed));
        }
        if let Some(search) = &self.search {
            parts.push(keyed("search", self.search_bar(search, context)));
        }
        parts.push(keyed("bar", self.bar(context)));
        parts.push(keyed("grip", Self::grip_view(context)));
        let grid = Grid::new()
            .rows([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .keyed_children(parts);
        match &self.dialog {
            Some(dialog) => grid.content_dialog(self.dialog_view(dialog, context)),
            None => grid.into(),
        }
    }
}

/// An icon of Windows as text.
fn icon(glyph: &str, size: f64) -> TextBlock {
    TextBlock::new()
        .text(glyph)
        .font_family("Segoe Fluent Icons, Segoe MDL2 Assets")
        .font_size(size)
}

/// A button that is only its icon until the pointer is on it, as in the title bars of Windows.
fn flat(glyph: &str, name: &str, size: f64) -> Button {
    Button::new()
        .style(ButtonStyle::Subtle)
        .automation_name(name)
        .vertical_alignment(VerticalAlignment::Center)
        .content(icon(glyph, size))
}

fn plain(text: &str) -> TextBlock {
    TextBlock::new().text(text).text_wrapping(TextWrapping::Wrap)
}

/// The text of a question without the markup that the core writes for Qt. What is not from Kudari,
/// such as the name of a program, has its signs escaped there.
fn question_text(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some((before, (tag, after))) = rest
        .split_once('<')
        .and_then(|(before, after)| Some((before, after.split_once('>')?)))
    {
        plain.push_str(before);
        if tag.trim_end_matches(['/', ' ']) == "br" {
            plain.push('\n');
        }
        rest = after;
    }
    plain.push_str(rest);
    plain.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// What the bar needs beside the tabs, and each tab beside its title.
const BESIDE_TABS: f64 = 210.0;
const BESIDE_TITLE: f64 = 46.0;
/// Between these, a title takes what it needs.
const TITLE: (f64, f64) = (14.0, 220.0);

/// How `count` tabs fit in a bar of this width: the most that a title takes, and which tabs show.
/// The titles get shorter first. Where that is not enough, the tabs around the one in front stay.
fn fit_tabs(width: f64, count: usize, front: usize) -> (f64, Range<usize>) {
    let room = (width - BESIDE_TABS).max(0.0);
    let most = ((room / (BESIDE_TITLE + TITLE.0)) as usize).clamp(1, count.max(1));
    let title = (room / most as f64 - BESIDE_TITLE).clamp(TITLE.0, TITLE.1);
    let first = front.saturating_sub(most / 2).min(count.saturating_sub(most));
    (title, first..(first + most).min(count))
}

impl MainWindow {
    /// Runs an action of the menu of a tab, which applies to it whichever tab is in front.
    fn for_tab(&self, session: SessionId, action: &str, checked: bool) {
        self.shared.with(|state| {
            state.surface.runner.update(|app| app.menu_opened(session));
            state.surface.runner.trigger(action, checked);
            state.surface.runner.update(kudari_core::app::App::menu_closed);
        });
        self.focus();
    }

    fn choose_for_tab(&mut self, entry: &Value) {
        let session = entry
            .get("tab")
            .and_then(Value::as_i64)
            .and_then(|id| i32::try_from(id).ok());
        let is = |name: &str| entry.get(name).and_then(Value::as_bool).unwrap_or_default();
        match (session, entry.get("name").and_then(Value::as_str)) {
            (Some(session), Some(action)) => self.for_tab(session, action, is("checkable") && !is("checked")),
            _ => self.choose(entry),
        }
    }

    /// The menu of a button or a place, whose entries go to [`Self::choose`].
    fn menu(entries: &Entries, session: Option<SessionId>, context: &ViewContext<Self>) -> Menu {
        let found = entries.clone();
        let clicked = context.callback(move |key: Key| {
            let mut entry = found.find(&key);
            if let Some((fields, session)) = entry.as_mut().and_then(Value::as_object_mut).zip(session) {
                fields.insert("tab".to_owned(), session.into());
            }
            Message::Choose(entry)
        });
        Menu::new(entries.items.clone(), clicked)
    }

    /// The bar below the terminals: new tabs, the tabs, and the buttons of the
    /// window.
    fn bar(&self, context: &ViewContext<Self>) -> View {
        let (tabs, width, shows, keeps, main, sessions, activity) = self.shared.with(|state| {
            let states = state.surface.runner.action_states();
            let settings = state.surface.runner.settings();
            let menu = json!({
                "width": settings.width, "height": settings.height, "screen": settings.screen,
                "screens": services::Screens::outputs(state.surface.runner.front()).len(),
            });
            let sessions = menus::session_menu(shells::installed(), &states);
            (
                state.surface.model().map_or_default(|model| model.tabs.clone()),
                state.sides().0,
                settings.show_tab_bar,
                settings.keep_open,
                Entries::new(&menus::main_menu(&menu, &states)),
                Entries::new(&sessions),
                parse_color(&settings.tab_activity_color),
            )
        });
        let new = tr("@action", "New Session");
        let add = flat("\u{e710}", &new, 12.0)
            .on_click(context.callback(|()| Message::Action("new-session")))
            .tooltip(new);
        let with = tr("@title:menu", "New Session With");
        let choose = flat("\u{e70d}", &with, 10.0)
            .menu(Self::menu(&sessions, None, context))
            .tooltip(with);
        let mut strip = vec![keyed("add", add), keyed("choose", choose)];
        if shows {
            let front = tabs.iter().position(|tab| tab.selected).unwrap_or(0);
            let (title, range) = fit_tabs(width, tabs.len(), front);
            strip.extend(tabs.get(range).unwrap_or_default().iter().map(|tab| {
                keyed(
                    Key::from(format!("tab-{}", tab.id)),
                    self.tab_view(tab, title, activity, context),
                )
            }));
        }
        let strip = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Left)
            .spacing(2.0)
            .keyed_children(strip);
        // Beside the tabs, a double click opens another one and a right click shows the shells.
        let space = Border::new()
            .background(Color::transparent())
            .on_double_tapped(context.callback(|()| Message::Action("new-session")))
            .content(StackPanel::new())
            .menu(Self::menu(&sessions, None, context));
        let keep = tr("@info:tooltip", "Keep open when the focus moves elsewhere");
        let pin = flat(if keeps { "\u{e840}" } else { "\u{e718}" }, &keep, 12.0)
            .grid_column(1)
            .on_click(context.callback(move |()| Message::KeepOpen(!keeps)))
            .tooltip(keep);
        let open = tr("@info:tooltip", "Open Menu");
        let button = flat("\u{e712}", &open, 14.0)
            .grid_column(2)
            .menu(Self::menu(&main, None, context))
            .tooltip(open);
        let quit = tr("@info:tooltip Quits the application", "Quit");
        let end = flat("\u{e8bb}", &quit, 10.0)
            .grid_column(3)
            .on_click(context.callback(|()| Message::Action("file_quit")))
            .tooltip(quit);
        let inside = Grid::new()
            .margin(Thickness::new(4.0, 0.0, 4.0, 0.0))
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto, GridLength::Auto])
            .children((space, strip, pin, button, end));
        Border::new()
            .grid_row(3)
            .background(Color::transparent())
            .on_pointer_wheel_changed(context.callback(|info: PointerEventInfo| Message::Wheel(info.wheel_delta < 0)))
            .content(inside)
            .into()
    }

    /// The tabs of `TabView` are made to stand above their page. Below it, these hang from the
    /// terminal: the one in front has its color, and the round corners are at the bottom.
    fn tab_view(&self, tab: &Tab, most: f64, activity: Option<Color>, context: &ViewContext<Self>) -> View {
        let session = tab.id;
        let background = colors::active().background;
        let mut title = TextBlock::new()
            .text(tab.title.as_str())
            .font_size(12.0)
            .max_lines(1)
            .max_width(most)
            .vertical_alignment(VerticalAlignment::Center)
            .text_trimming(TextTrimming::CharacterEllipsis)
            .font_weight(if tab.selected {
                FontWeight::SEMI_BOLD
            } else {
                FontWeight::NORMAL
            });
        if let Some(color) = activity.filter(|_| tab.activity) {
            title = title.foreground(color);
        } else if tab.activity {
            title = title.foreground(ThemeBrush::AccentText);
        }
        let last = if tab.closable {
            let name = tr("@info:tooltip", "Close Session");
            let close = Button::new()
                .style(ButtonStyle::Subtle)
                .padding(Thickness::uniform(5.0))
                .automation_name(name.as_str())
                .vertical_alignment(VerticalAlignment::Center)
                .content(icon("\u{e711}", 10.0))
                .on_click(context.callback(move |()| Message::Close(session)));
            close.tooltip(name)
        } else {
            icon("\u{e72e}", 11.0)
                .margin(Thickness::new(4.0, 0.0, 6.0, 0.0))
                .vertical_alignment(VerticalAlignment::Center)
                .into()
        };
        let words = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .spacing(6.0)
            .margin(Thickness::new(12.0, 0.0, 4.0, 0.0))
            .children((title, last));
        let mut parts = vec![keyed("words", words)];
        if let Some(color) = parse_color(&tab.color) {
            let line = Border::new()
                .height(2.0)
                .margin(Thickness::new(8.0, 0.0, 8.0, 2.0))
                .corner_radius(CornerRadius::uniform(1.0))
                .vertical_alignment(VerticalAlignment::Bottom)
                .is_hit_test_visible(false)
                .background(color);
            parts.push(keyed("color", line));
        }
        let sender = Self::sender();
        let pressed = RoutedCallback::new(move |info: PointerEventInfo| {
            if let Some(sender) = &sender {
                let _ = sender.send(if info.is_right_button_pressed {
                    Message::TabMenu(session)
                } else if info.is_middle_button_pressed {
                    Message::Close(session)
                } else {
                    Message::Select(session)
                });
            }
            false
        });
        let view = Border::new()
            .height(32.0)
            .automation_name(tab.title.as_str())
            .corner_radius(CornerRadius::new(0.0, 0.0, 8.0, 8.0))
            .background(if tab.selected {
                Color::rgb(background.r, background.g, background.b)
            } else {
                Color::transparent()
            })
            .on_pointer_pressed(pressed)
            .on_double_tapped(context.callback(move |()| Message::Rename(session)))
            .content(Grid::new().keyed_children(parts));
        let shown = self.tab_menu.as_ref().filter(|(menu, _)| *menu == session);
        match shown {
            Some((_, entries)) => view.menu(Self::menu(entries, Some(session), context)),
            // Something to open, until the button that asks for it fills it.
            None => view.menu(Self::menu(&self.empty(session), Some(session), context)),
        }
    }

    /// The menu of a tab before anyone asked for it, as the one that opens it with the keyboard
    /// sees it.
    fn empty(&self, session: SessionId) -> Entries {
        let states = self.shared.with(|state| state.surface.runner.action_states());
        Entries::new(&menus::tab_menu_with_color(&states, session.into(), ""))
    }

    fn sender() -> Option<LocalSender<Message>> {
        MAIN.with_borrow(Clone::clone)
    }

    /// The surface, with the mouse.
    fn terminals(&self, context: &ViewContext<Self>) -> View {
        let pointer = |handler: fn(&mut Terminals, &PointerEventInfo) -> bool| {
            let shared = self.shared.clone();
            RoutedCallback::new(move |info: PointerEventInfo| {
                shared.try_with(|state| handler(state, &info)).unwrap_or_default()
            })
        };
        let (shared, sender) = (self.shared.clone(), Self::sender());
        let pressed = RoutedCallback::new(move |info: PointerEventInfo| {
            let done = shared.try_with(|state| state.pressed(&info)).unwrap_or_default();
            // `WinUI` takes the keyboard with the click, so this comes after it.
            if let Some(sender) = &sender {
                let _ = sender.send(Message::Focus);
            }
            done
        });
        let drop = DragDropPolicy::new().storage_items(DragDropAction::new(DragDropOperation::Copy));
        let view = Border::new()
            .grid_row(0)
            .automation_name("Terminal")
            .capture_pointer_on_press(true)
            .pointer_cursor(self.shape)
            .background(Color::transparent())
            .on_pointer_pressed(pressed)
            .on_pointer_moved(pointer(Terminals::moved))
            .on_pointer_released(pointer(Terminals::released))
            .on_pointer_exited(pointer(Terminals::left))
            .on_pointer_wheel_changed(pointer(Terminals::turned))
            .drop_policy(drop)
            .on_drop(context.callback(Message::Dropped))
            .content(self.surface.clone());
        let pastes = self
            .shared
            .with(|state| state.surface.runner.settings().right_click_paste != "none");
        if pastes || self.terminal_menu.is_empty() {
            view.into()
        } else {
            view.menu(Self::menu(&self.terminal_menu, None, context))
        }
    }

    /// Why the program of the terminal did not start, where it would be empty otherwise.
    fn failed(&self, context: &ViewContext<Self>) -> Option<View> {
        let (terminal, reason) = self.shared.with(|state| {
            let active = state.surface.active()?;
            let failed = &state.surface.model()?.failed_starts;
            failed.iter().find(|(terminal, _)| *terminal == active).cloned()
        })?;
        let title = plain(&tr("@info", "The shell could not start.")).font_weight(FontWeight::SEMI_BOLD);
        let again = Button::new()
            .content(tr("@action:button", "Try Again"))
            .on_click(context.callback(move |()| Message::Retry(terminal)));
        let card = Border::new()
            .grid_row(0)
            .max_width(480.0)
            .padding(Thickness::uniform(24.0))
            .corner_radius(CornerRadius::uniform(8.0))
            .background(ThemeBrush::SolidBackground)
            .horizontal_alignment(HorizontalAlignment::Center)
            .vertical_alignment(VerticalAlignment::Center)
            .content(StackPanel::new().spacing(12.0).children((title, plain(&reason), again)));
        Some(card.into())
    }

    fn search_bar(&self, search: &SearchBar, context: &ViewContext<Self>) -> View {
        let name = tr("@label", "Find in the terminal");
        let field = TextBox::new()
            .element_ref(&self.field)
            .automation_name(name)
            .placeholder_text(tr("@info:placeholder", "Find…"))
            .text(search.text.as_str())
            .on_text_changed(context.callback(|text: std::rc::Rc<str>| Message::SearchText(text.to_string())));
        // The field has a frame of its own while it has the keyboard, so this is one around it.
        let field = Border::new()
            .border_thickness(Thickness::uniform(1.0))
            .corner_radius(CornerRadius::uniform(5.0))
            .content(field);
        let field = if search.failed {
            field.border_brush(ThemeBrush::SystemCritical)
        } else {
            field.border_brush(Color::transparent())
        };
        let sender = Self::sender();
        let keys = RoutedCallback::new(move |info: KeyEventInfo| {
            let back = info.modifiers.contains(windows_reactor::InputModifiers::SHIFT);
            let message = match info.key {
                VirtualKey::ENTER if back => Message::Find(Way::Backwards),
                VirtualKey::ENTER => Message::Find(Way::Forwards),
                VirtualKey::ESCAPE => Message::CloseSearch,
                _ => return false,
            };
            sender.as_ref().is_some_and(|sender| sender.send(message))
        });
        let switch = |glyph: &str, name: String, on: bool, option: SearchOption| {
            let style = if on { ButtonStyle::Accent } else { ButtonStyle::Subtle };
            flat(glyph, &name, 14.0)
                .style(style)
                .on_click(context.callback(move |()| Message::SearchOption(option)))
                .tooltip(name)
        };
        let step = |glyph: &str, name: String, message: fn() -> Message| {
            flat(glyph, &name, 14.0)
                .on_click(context.callback(move |()| message()))
                .tooltip(name)
        };
        let buttons = StackPanel::new()
            .grid_column(1)
            .orientation(Orientation::Horizontal)
            .spacing(2.0)
            .children((
                switch(
                    "\u{e8d2}",
                    tr("@option:check", "Match Case"),
                    search.how.case_sensitive,
                    SearchOption::Case,
                ),
                switch(
                    "\u{e943}",
                    tr("@option:check", "Regular Expression"),
                    search.how.regular_expression,
                    SearchOption::Expression,
                ),
                switch(
                    "\u{e7e6}",
                    tr("@option:check", "Highlight All Matches"),
                    search.how.highlight_all,
                    SearchOption::Highlight,
                ),
                step("\u{e70e}", tr("@info:tooltip", "Find Previous"), || {
                    Message::Find(Way::Backwards)
                }),
                step("\u{e70d}", tr("@info:tooltip", "Find Next"), || {
                    Message::Find(Way::Forwards)
                }),
                step("\u{e711}", tr("@info:tooltip", "Close Search"), || Message::CloseSearch),
            ));
        let row = Grid::new()
            .column_spacing(8.0)
            .margin(Thickness::new(8.0, 6.0, 8.0, 6.0))
            .columns([GridLength::STAR, GridLength::Auto])
            .children((field.on_preview_key_down(keys), buttons));
        Border::new().grid_row(2).content(row).into()
    }

    /// The bottom edge, which changes the height of the window.
    fn grip_view(context: &ViewContext<Self>) -> View {
        let moved = |grip: Grip| context.callback(move |_: PointerEventInfo| Message::Grip(grip));
        let line = Border::new()
            .width(32.0)
            .height(2.0)
            .corner_radius(CornerRadius::uniform(1.0))
            .opacity(0.35)
            .background(ThemeBrush::PrimaryText)
            .horizontal_alignment(HorizontalAlignment::Center);
        Border::new()
            .grid_row(4)
            .height(6.0)
            .background(Color::transparent())
            .capture_pointer_on_press(true)
            .pointer_cursor(InputSystemCursorShape::SizeNorthSouth)
            .on_pointer_pressed(moved(Grip::Held))
            .on_pointer_moved(moved(Grip::Moved))
            .on_pointer_released(moved(Grip::Released))
            .on_pointer_capture_lost(context.callback(|()| Message::Grip(Grip::Released)))
            .content(line)
            .into()
    }

    fn dialog_view(&self, dialog: &Dialog, context: &ViewContext<Self>) -> ContentDialog {
        let cancel = tr("@action:button", "Cancel");
        let accept = tr("@action:button", "OK");
        let view = ContentDialog::new()
            .is_open(true)
            .default_button(ContentDialogButton::Primary)
            .on_closed(context.callback(Message::Answer));
        match dialog {
            Dialog::Question(question) => view
                .title(question.title.as_str())
                .content(plain(&question_text(&question.text)))
                .primary_button_text(match question.confirm {
                    Confirm::Quit => tr("@action:button", "Quit"),
                    Confirm::Close => tr("@action:button", "Close"),
                    Confirm::Continue => tr("@action:button", "Continue"),
                })
                .close_button_text(cancel),
            Dialog::Rename(_, title) => {
                let name = heading("rename-session");
                let field = TextBox::new()
                    .automation_name(name.as_str())
                    .text(title.as_str())
                    .on_text_changed(
                        context.callback(|text: std::rc::Rc<str>| Message::Field(Field::Text(text.to_string()))),
                    );
                view.title(name)
                    .content(field)
                    .primary_button_text(accept)
                    .close_button_text(cancel)
            }
            Dialog::History(terminal, lines) => {
                let columns = terminal::backend(*terminal).map_or(80, |backend| backend.size().0);
                let bytes = terminal::history_bytes(usize::try_from(*lines).unwrap_or(0), columns);
                let label = tr("@label:spinbox", "Lines kept in this terminal:");
                let number = NumberBox::new()
                    .automation_name(label.as_str())
                    .minimum(0.0)
                    .maximum(1_000_000.0)
                    .small_change(1000.0)
                    .spin_button_placement_mode(NumberBoxSpinButtonPlacementMode::Inline)
                    .value(f64::from(*lines))
                    .on_value_changed(context.callback(|value: Option<f64>| {
                        Message::Field(Field::Number(value.unwrap_or_default().round() as i32))
                    }));
                let memory = tr_arg("@label", "About %1 of memory.", &settings::size_text(bytes));
                view.title(tr("@title:window", "Adjust Scrollback"))
                    .content(
                        StackPanel::new()
                            .spacing(8.0)
                            .children((plain(&label), number, plain(&memory))),
                    )
                    .primary_button_text(accept)
                    .close_button_text(cancel)
            }
            Dialog::TabColor(_, color) => {
                let name = tr("@action", "Tab Color...");
                let picker = ColorPicker::new()
                    .color(*color)
                    .on_color_changed(context.callback(|color| Message::Field(Field::Color(color))));
                view.title(name.trim_end_matches("...").trim_end_matches('\u{2026}').trim_end())
                    .content(picker)
                    .primary_button_text(accept)
                    .close_button_text(cancel)
            }
            Dialog::Welcome => {
                let toggle = self.shared.with(|state| state.surface.runner.front().toggle());
                let key = plain(&toggle)
                    .font_weight(FontWeight::SEMI_BOLD)
                    .horizontal_alignment(HorizontalAlignment::Center);
                let about = menus::action_text("toggle-window-state").unwrap_or_default();
                let later = tr("@info", "The menu lets you change it later as well.");
                view.title(tr("@title", "Welcome to Kudari"))
                    .content(
                        StackPanel::new()
                            .spacing(12.0)
                            .children((plain(&about), key, plain(&later))),
                    )
                    .primary_button_text(accept)
            }
            Dialog::About => {
                let lines = [
                    format!(
                        "\u{a9} 2026 Marc Jose \u{b7} MIT\n{}",
                        tr("@info:credit", "Kudari started as a rewrite of Yakuake in Rust.")
                    ),
                    format!(
                        "{}: {}\n{}: {}",
                        tr("@info:credit", "Eike Hein and the Yakuake developers"),
                        tr("@info:credit", "Yakuake, the drop-down terminal Kudari grew out of"),
                        tr("@info:credit", "The Konsole developers"),
                        tr("@info:credit", "Ideas for many terminal options"),
                    ),
                ];
                let title = plain(&tr("@title", "A drop-down terminal for Windows and KDE Plasma"))
                    .font_weight(FontWeight::SEMI_BOLD);
                let [first, second] = lines;
                view.title("Kudari")
                    .content(
                        StackPanel::new()
                            .spacing(12.0)
                            .children((title, plain(&first), plain(&second))),
                    )
                    .close_button_text(tr("@action:button", "Close"))
            }
        }
    }
}

/// The text of an action as a title, without the dots that promise a dialog.
fn heading(action: &str) -> String {
    let text = menus::action_text(action).unwrap_or_default();
    text.trim_end_matches("...")
        .trim_end_matches('\u{2026}')
        .trim_end()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_get_narrower_and_then_the_front_one_stays_in_view() {
        assert_eq!(fit_tabs(1700.0, 1, 0), (220.0, 0..1));
        assert_eq!(fit_tabs(1700.0, 5, 4), (220.0, 0..5));
        let (title, all) = fit_tabs(1700.0, 20, 19);
        assert!((TITLE.0..TITLE.1).contains(&title) && all == (0..20));
        assert!(20.0 * (title + BESIDE_TITLE) <= 1700.0 - BESIDE_TABS);
        for front in [0, 30, 99] {
            let (title, some) = fit_tabs(1700.0, 100, front);
            assert!(some.contains(&front) && some.end <= 100, "{front}: {some:?}");
            assert!(some.len() as f64 * (title + BESIDE_TITLE) <= 1700.0 - BESIDE_TABS);
        }
        assert_eq!(fit_tabs(0.0, 3, 2).1, 2..3, "before the window has a size");
        assert_eq!(fit_tabs(1700.0, 0, 0).1, 0..0);
    }

    #[test]
    fn a_color_reads_back() {
        let color = Color::rgb(1, 128, 255);
        assert_eq!(parse_color(&color_text(color)), Some(color));
        assert_eq!(parse_color(""), None);
    }

    #[test]
    fn a_question_has_its_line_breaks() {
        assert_eq!(question_text("a<br/><br />b"), "a\n\nb");
        assert_eq!(question_text("<b>Quit</b> <i>1 < 2"), "Quit 1 < 2");
        assert_eq!(question_text("&lt;b&gt;x&amp;lt;"), "<b>x&lt;", "the name of a program");
    }
}
