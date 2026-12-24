// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! The drop-down window: the terminals, with the search and the tabs of `WinUI` below them.

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use kudari_core::agent::Caller;
use kudari_core::app::{App, Effect, Tab, TerminalCommand};
use kudari_core::dialogs::{Dialog, Dialogs, MOST_LINES, Welcome};
use kudari_core::finder::{Finder, Switch};
use kudari_core::i18n::{tr, tr_arg};
use kudari_core::runner::{Runner, listen};
use kudari_core::services::{self, GlobalShortcut, Window};
use kudari_core::sessions::{SessionId, TerminalId};
use kudari_core::settings::Settings;
use kudari_core::shortcuts;
use kudari_core::surface::Way;
use kudari_core::terminal;
use kudari_core::{colors, menus};
use serde_json::{Value, json};
use windows::Foundation::TypedEventHandler;
use windows::UI::ViewManagement::{UIColorType, UISettings};
use windows_canvas::{Canvas, GpuDevice, Invalidator};
use windows_reactor::{
    Application, ApplicationContext, ApplicationView, ApplicationViewContext, Border, Button, ButtonStyle, CheckBox,
    Color, ColorPicker, ColorScheme, Component, ComponentCompletion, ComponentContext, ComponentTimer, ContentDialog,
    ContentDialogButton, ContentDialogExt, ContentDialogResult, CornerRadius, DragDropAction, DragDropOperation,
    DragDropPolicy, DroppedData, ElementRef, FontWeight, Grid, GridLength, HorizontalAlignment, InfoBar,
    InputSystemCursorShape, Key, KeyEventInfo, KeyedView, LocalSender, Menu, MenuExt, MenuItem, NotifyIcon, NumberBox,
    NumberBoxSpinButtonPlacementMode, Orientation, PointerEventInfo, RoutedCallback, StackPanel, SystemBackdrop,
    TextBlock, TextBox, TextTrimming, TextWrapping, ThemeBrush, Thickness, TooltipExt, VerticalAlignment, View,
    ViewContext, VirtualKey, WindowTheme, WindowVisuals, keyed,
};

use crate::drag::{self, Drag, Under};
use crate::input::{self, Input, Press};
use crate::keys;
use crate::menu::Entries;
use crate::notices;
use crate::post::{self, Mail};
use crate::print;
use crate::services::{AGENTS, Windows, flush_settings};
use crate::settings::{self, SettingsWindow};
use crate::slide;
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
        let icon = std::env::current_exe().unwrap_or_default().with_file_name("kudari.ico");
        // The library ends the program over an icon that it cannot load.
        if !self.tray || !icon.is_file() {
            return view;
        }
        let text = |name: &str| menus::action_text(name).unwrap_or_default();
        let items = ACTIONS.map(|name| MenuItem::item(name, text(name)));
        let clicked = context.callback(|key: Key| {
            let action = ACTIONS.into_iter().find(|name| Key::from(*name) == key);
            Tray::Action(action.unwrap_or_default())
        });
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
    /// The bar shows another place for the tab that the mouse holds.
    Dragged,
    /// The mouse let go of a tab over something.
    Drop(SessionId, Under),
    Wheel(bool),
    Action(&'static str),
    KeepOpen(bool),
    Choose(Option<Value>),
    TabMenu(SessionId),
    TerminalMenu(f64, f64),
    Retry(TerminalId),
    Field(Field),
    Answer(ContentDialogResult),
    /// The last dialog is gone, so the next one can show.
    NextDialog,
    /// The first start waits for the keys of the shortcut, or no longer.
    Record,
    Recorded(String),
    /// The first start asks whether Kudari starts with the session.
    Autostart(bool),
    /// An agent wants access, and this is its program.
    Asks(String, Caller),
    /// The user ends the access of the agents.
    EndAgents,
    Dismiss,
    /// The terminals get the keyboard back.
    Focus,
    /// A menu or a tip is gone.
    MenuClosed,
    SearchText(String),
    SearchSwitch(Switch),
    Find(Way),
    CloseSearch,
    FieldShown,
    Grip(Grip),
    /// The dialog for a printer is gone.
    Asked,
    File(TerminalId, Purpose, Option<PathBuf>),
}

/// What the user put into a dialog.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Text(String),
    Color(Color),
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

pub struct MainWindow {
    shared: Shared,
    surface: View,
    /// The graphics card draws the terminals, and not the processor.
    on_card: bool,
    window: Option<Handle>,
    dialogs: Dialogs,
    /// Between two dialogs, as the library shows one again only after the last one went.
    between: Option<ComponentTimer>,
    /// A dialog of Windows is open, for a file or a printer.
    asks: bool,
    /// An AI agent has access to the terminals.
    agents: bool,
    notice: Option<String>,
    search: Option<Finder>,
    field: ElementRef<TextBox>,
    /// The field of the search gets the keyboard as soon as it is there.
    focus_field: bool,
    field_timer: Option<ComponentTimer>,
    shape: InputSystemCursorShape,
    /// The menus of the terminals and of a tab, from when the button went down.
    terminal_menu: Entries,
    tab_menu: Option<(SessionId, Entries)>,
    /// The tab that the mouse holds.
    drag: Rc<Drag>,
    /// While the grip is dragged, the height that it shows, in percent.
    height: Option<i32>,
    /// Tells of another accent for as long as it lives.
    _colors: Option<UISettings>,
}

/// The surface of the terminals. Without a graphics card, the processor draws it in any case.
fn canvas(shared: &Shared, on_card: bool) -> View {
    let drawn = shared.clone();
    let invalidator = shared.with(|state| state.invalidator());
    Canvas::invalidated(&invalidator, move |context| {
        drawn.try_with(|state| state.draw(context)).unwrap_or_else(|| {
            post::send(Mail::Draw);
            Ok(())
        })
    })
    .device_factory(if on_card {
        GpuDevice::new_or_warp
    } else {
        GpuDevice::new_warp
    })
    .on_error(|error| eprintln!("kudari: {error:?}"))
    .into()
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
                let (indent, width, height) = settings.place(height, (right - left, bottom - top));
                [left + indent, top, width, height]
            });
            (place, settings.keep_above)
        });
        if let Some(place) = place {
            slide::put(window, place, above);
        }
    }

    /// Whether the window can slide: Windows animates, and no screen lies above its own, over
    /// which it would pass.
    fn slides(&self) -> bool {
        self.shared.with(|state| {
            let runner = &state.surface.runner;
            let settings = runner.settings();
            let name = services::work_area(runner.front(), settings.screen).output;
            let screens = system::monitors();
            let rect = |[left, top, right, bottom]: [i32; 4]| [left, top, right - left, bottom - top];
            let all: Vec<_> = screens.iter().map(|screen| rect(screen.all)).collect();
            let own = screens.iter().position(|screen| screen.name == name).unwrap_or(0);
            let Some((target, screen)) = all.get(own).zip(screens.get(own)) else {
                return false;
            };
            let [left, top, right, bottom] = screen.free;
            let (indent, width, _) = settings.place(settings.height, (right - left, bottom - top));
            let (from, to) = if runner.app().fullscreen() {
                let [left, _, right, _] = screen.all;
                (left, right)
            } else {
                (left + indent, left + indent + width)
            };
            runner.front().animates() && !services::slides_into_another_screen(*target, from, to, &all)
        })
    }

    /// Gives the terminals the keyboard, unless the window asks something.
    fn focus(&self) {
        if self.dialogs.front().is_none()
            && let Some(input) = self.shared.with(|state| state.input())
        {
            input::focus(input);
        }
    }

    fn ask(&mut self, dialog: Dialog) {
        self.shared.with(|state| {
            let runner = &mut state.surface.runner;
            self.dialogs.open(runner, dialog);
            // It shows in the window, which opens for that.
            if !runner.app().window_visible() {
                runner.toggle_window();
            }
        });
    }

    /// The window stays open while a dialog shows or waits, or the settings do.
    fn dialogs_changed(&self) {
        let open = self.asks || self.dialogs.front().is_some();
        self.shared.with(|state| {
            let open = open || state.settings.is_some();
            state.surface.runner.set_dialog(open);
        });
    }

    /// Shows what the app asked for, in its order.
    fn effects(&mut self, context: &ComponentContext<Self>) {
        let effects = self.shared.with(|state| state.surface.runner.front().effects.take());
        let mut arranged = false;
        for effect in effects {
            // The terminals do their part first.
            let Some(effect) = self.shared.with(|state| state.surface.show(effect)) else {
                continue;
            };
            match effect {
                Effect::Publish | Effect::UpdateActions => arranged = true,
                Effect::PublishSettings => {
                    self.shared.with(Terminals::settings_changed);
                    let on_card = self.shared.with(|state| state.on_card());
                    if on_card != self.on_card {
                        self.on_card = on_card;
                        self.surface = canvas(&self.shared, on_card);
                    }
                    self.place();
                    let shown = self
                        .shared
                        .with(|state| state.surface.runner.settings().show_systray_icon);
                    tell_tray(shown);
                    arranged = true;
                }
                Effect::UpdateWorkArea => self.place(),
                Effect::Focus(_) => {
                    arranged = true;
                    self.focus();
                }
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
                    self.shared.with(|state| state.surface.arrange());
                    arranged = true;
                }
                Effect::RenameTab(session) => self.rename(session),
                Effect::FirstRun => {
                    let welcome = self.shared.with(|state| Welcome::new(state.surface.runner.front()));
                    self.ask(Dialog::Welcome(welcome));
                }
                Effect::OpenSettings(page) => self.open_settings(page, context),
                Effect::TerminalAction { terminal, action } => self.action(terminal, &action),
                Effect::Terminal { terminal, command } => self.command(terminal, &command, context),
                // The library cannot open a menu on its own; the menus open with the mouse.
                Effect::AskAgent(agent) => {
                    let found = context.completion();
                    AGENTS.find(agent, move |agent, caller| {
                        let _ = found.clone().complete_with(|| Message::Asks(agent, caller));
                    });
                }
                Effect::CloseAgentQuestion => {
                    self.shared
                        .with(|state| self.dialogs.withdraw_agent(&mut state.surface.runner));
                    self.dialogs_changed();
                }
                Effect::AgentAccess(access) => self.agents = access,
                // The last seven are done by now.
                Effect::OpenMenu
                | Effect::OpenTabMenu(_)
                | Effect::Import
                | Effect::Stop(_)
                | Effect::RestartSilence(_)
                | Effect::Repaint(_)
                | Effect::Highlight { .. }
                | Effect::RemoveHighlight
                | Effect::AutoSave => {}
            }
        }
        if arranged {
            // Another terminal may have the keyboard now.
            self.shared.with(|state| state.read());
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
        let slides = self.slides();
        if visible && slides {
            slide::prepare();
        } else if !slides {
            slide::stop();
        }
        if visible {
            self.place();
        } else if slides {
            slide::start(false);
            return;
        }
        window.show(visible);
        if visible {
            self.focus();
            let slides = self.shared.with(|state| {
                state.surface.runner.after_show();
                // Titles and badges are due at once, after a long time hidden.
                state.surface.runner.poll();
                state.redraw();
                state.surface.runner.front().slides.take()
            });
            if slides {
                slide::start(true);
            } else {
                slide::stop();
            }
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
        let dialog = self
            .shared
            .with(|state| Dialog::rename(&mut state.surface.runner, session));
        self.ask(dialog);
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
        self.search.get_or_insert_with(|| Finder::new(terminal));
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
        if let Some(search) = &mut self.search {
            self.shared.with(|state| search.find(&mut state.surface, way));
        }
    }

    fn command(&mut self, terminal: TerminalId, command: &TerminalCommand, context: &ComponentContext<Self>) {
        let mut ask = |purpose: Purpose| {
            let Some(window) = self.window else {
                return;
            };
            let completion = context.completion();
            // The dialog of Windows has a message loop of its own, so it gets a thread as well.
            std::thread::spawn(move || {
                let path = system::ask_file(window, "output.txt");
                let _ = completion.complete_with(move || Message::File(terminal, purpose, path));
            });
            self.asks = true;
            self.dialogs_changed();
        };
        match command {
            TerminalCommand::AdjustHistory => self.ask(Dialog::history(terminal)),
            TerminalCommand::SaveOutput => ask(Purpose::Save),
            TerminalCommand::AutoSave(true) => ask(Purpose::AutoSave),
            TerminalCommand::Print => self.print(terminal, context),
            _ => {}
        }
    }

    fn print(&mut self, terminal: TerminalId, context: &ComponentContext<Self>) {
        let Some((window, backend)) = self.window.zip(terminal::backend(terminal)) else {
            return;
        };
        let (text, completion) = (backend.full_text(), context.completion());
        // As with a file above. The printer takes its time as well.
        std::thread::spawn(move || {
            let answered = || {
                let _ = completion.complete_with(|| Message::Asked);
            };
            let done = match print::ask(window) {
                Ok(Some(printer)) => print::print(&printer, &text, answered),
                other => {
                    answered();
                    other.map(|_| ())
                }
            };
            if let Err(error) = done {
                eprintln!("kudari: the output could not be printed: {error}");
            }
        });
        self.asks = true;
        self.dialogs_changed();
    }

    /// The dialog of Windows is gone.
    fn asked(&mut self) {
        self.asks = false;
        if let Some(window) = self.window {
            window.come_back();
        }
        self.dialogs_changed();
        self.focus();
    }

    fn file(&mut self, terminal: TerminalId, purpose: Purpose, path: Option<PathBuf>) {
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
        self.asked();
    }

    /// Carries out an entry of a menu, in that of a tab for its tab.
    fn choose(&mut self, entry: &Value) {
        let tab = entry
            .get("tab")
            .and_then(Value::as_i64)
            .and_then(|id| i32::try_from(id).ok());
        let dialog = self.shared.with(|state| state.surface.runner.pick(entry, tab));
        match dialog {
            Some(dialog) => self.ask(dialog),
            None => self.focus(),
        }
    }

    /// Takes the answer of the dialog that shows; the next one follows.
    fn answer(&mut self, accepted: bool) {
        self.shared
            .with(|state| self.dialogs.answer(&mut state.surface.runner, accepted));
        self.dialogs_changed();
    }

    fn field(&mut self, field: Field) {
        match (self.dialogs.front_mut(), field) {
            (Some(dialog), Field::Text(text)) => dialog.typed(&text),
            (Some(Dialog::TabColor(_, color)), Field::Color(chosen)) => *color = color_text(chosen),
            _ => {}
        }
    }

    /// The first start, while its dialog shows.
    fn welcome(&mut self) -> Option<&mut Welcome> {
        match self.dialogs.front_mut() {
            Some(Dialog::Welcome(welcome)) => Some(welcome),
            _ => None,
        }
    }

    /// The shortcut from anywhere, which Windows keeps from everything else, also where it is to
    /// become a shortcut again.
    fn toggle(&mut self) {
        let keys = self.shared.with(|state| state.surface.runner.front().toggle());
        if let Some(welcome) = self.welcome().filter(|welcome| welcome.records) {
            welcome.recorded(keys);
            return;
        }
        self.shared.with(|state| {
            let settings = state.settings.as_ref().filter(|_| state.records);
            match settings {
                Some(settings) => {
                    let _ = settings.send(settings::Message::Recorded(keys));
                }
                None => state.surface.runner.toggle_window(),
            }
        });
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
                let edge = f64::from(system::pointer().1 - top);
                self.height = Some(Settings::height_to(edge, bottom - top));
                self.place();
            }
            Grip::Moved => {}
            Grip::Released => {
                let height = self.height.take();
                self.shared.with(|state| {
                    if let Some(height) = height {
                        state.surface.runner.set_height(height);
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
        let terminals = Terminals::new(runner, context.sender(), invalidator);
        let shared = Shared::new(terminals);
        let on_card = shared.with(|state| state.on_card());
        let surface = canvas(&shared, on_card);
        shared.open_post();
        Self {
            shared,
            surface,
            on_card,
            window: None,
            dialogs: Dialogs::default(),
            between: None,
            asks: false,
            agents: false,
            notice,
            search: None,
            field: ElementRef::new(),
            focus_field: false,
            field_timer: None,
            shape: InputSystemCursorShape::IBeam,
            terminal_menu: Entries::default(),
            tab_menu: None,
            drag: Rc::default(),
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
            Message::Toggle => self.toggle(),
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
            Message::Foreground => {
                let has_focus = system::has_focus();
                if has_focus {
                    notices::seen();
                }
                self.shared.with(|state| state.surface.set_foreground(has_focus));
            }
            Message::Pointer(shape) => self.shape = shape,
            Message::Dropped(dropped) => {
                let place = self.window.map_or((0, 0), Handle::pointer);
                self.shared.with(|state| {
                    let ratio = state.sides().2;
                    let place = (f64::from(place.0) / ratio, f64::from(place.1) / ratio);
                    match dropped {
                        DroppedData::StorageItems(items) => {
                            let paths = items.into_iter().map(|item| item.path).collect();
                            // The library cannot open the menu that asks what to do with them.
                            if state.surface.drop_files(place, paths).is_some() {
                                let paste = json!({"type": "drop", "what": "paste"});
                                state.surface.runner.pick(&paste, None);
                            }
                        }
                        DroppedData::Text(text) => state.surface.drop_text(place, text),
                        DroppedData::Unsupported => {}
                    }
                });
                self.focus();
            }
            Message::Select(session) => {
                self.shared
                    .with(|state| state.surface.runner.update(|app| app.raise(session)));
                self.focus();
            }
            Message::Close(session) => {
                self.shared
                    .with(|state| state.surface.runner.trigger_for(session, "close-session", false));
                self.focus();
            }
            Message::Rename(session) => self.rename(session),
            Message::Dragged => {}
            Message::Drop(session, under) => {
                self.shared.with(|state| {
                    let tabs = state.surface.model().map_or_default(|model| model.tabs.clone());
                    let tabs: Vec<_> = tabs.iter().map(|tab| tab.id).collect();
                    if let Some(target) = drag::target(&tabs, session, under) {
                        state.surface.runner.update(|app| app.drop_tab(session, target));
                    }
                });
                self.focus();
            }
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
                    self.choose(&entry);
                }
            }
            Message::TabMenu(session) => {
                let menu = self.shared.with(|state| state.surface.runner.tab_menu(session));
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
            Message::Answer(result) => {
                self.answer(result == ContentDialogResult::Primary);
                self.between = Some(context.set_local_timeout(Duration::from_millis(1), || Message::NextDialog));
            }
            Message::NextDialog => {
                self.between = None;
                self.focus();
            }
            Message::Record => {
                if let Some(welcome) = self.welcome() {
                    welcome.records = !welcome.records;
                    welcome.refused = None;
                }
            }
            Message::Recorded(sequence) => {
                if let Some(welcome) = self.welcome() {
                    welcome.recorded(sequence);
                }
            }
            Message::Autostart(on) => {
                if let Some(welcome) = self.welcome() {
                    welcome.autostart = Some(on);
                }
            }
            Message::Asks(agent, caller) => {
                let dialog = self
                    .shared
                    .with(|state| Dialog::agent(&state.surface.runner, &agent, caller.asker()));
                // The agent may have gone meanwhile.
                if let Some(dialog) = dialog {
                    self.ask(dialog);
                }
            }
            Message::EndAgents => {
                self.shared
                    .with(|state| state.surface.runner.update(App::revoke_agents));
                self.focus();
            }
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
                if let Some(search) = &mut self.search {
                    self.shared.with(|state| search.typed(&mut state.surface, text));
                }
            }
            Message::SearchSwitch(switch) => {
                if let Some(search) = &mut self.search {
                    self.shared.with(|state| search.switch(&mut state.surface, switch));
                }
            }
            Message::Find(way) => self.find(way),
            Message::CloseSearch => self.close_search(),
            Message::FieldShown => self.field_timer = None,
            Message::Grip(grip) => self.grip(grip),
            Message::Asked => self.asked(),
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
        match self.dialogs.front().filter(|_| self.between.is_none()) {
            Some(dialog) => grid.content_dialog(Self::dialog_view(dialog, context)),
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

/// What the bar needs beside the tabs, and each tab beside its title.
const BESIDE_TABS: f64 = 250.0;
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
            let runner = &state.surface.runner;
            let settings = runner.settings();
            (
                state.surface.model().map_or_default(|model| model.tabs.clone()),
                state.sides().0,
                settings.show_tab_bar,
                settings.keep_open,
                Entries::new(&runner.main_menu()),
                Entries::new(&runner.session_menu()),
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
        // The tabs touch each other, so that a tab that is moved is always over one of them.
        let apart = |button: View| Border::new().margin(Thickness::new(0.0, 0.0, 2.0, 0.0)).content(button);
        let mut strip = vec![keyed("add", apart(add)), keyed("choose", apart(choose))];
        if shows {
            let front = tabs.iter().position(|tab| tab.selected).unwrap_or(0);
            let (title, range) = fit_tabs(width, tabs.len(), front);
            let all: Vec<_> = tabs.iter().map(|tab| tab.id).collect();
            let mark = self.drag.mark(&all);
            strip.extend(tabs.get(range).unwrap_or_default().iter().map(|tab| {
                let right = mark.filter(|(marked, _)| *marked == tab.id).map(|(_, right)| right);
                keyed(
                    Key::from(format!("tab-{}", tab.id)),
                    self.tab_view(tab, title, activity, right, context),
                )
            }));
        }
        let strip = StackPanel::new()
            .orientation(Orientation::Horizontal)
            .horizontal_alignment(HorizontalAlignment::Left)
            .keyed_children(strip);
        // Beside the tabs, a double click opens another one and a right click shows the shells.
        let space = Border::new()
            .background(Color::transparent())
            .on_pointer_moved(self.dragged(Under::Beside))
            .on_pointer_released(self.dropped())
            .on_double_tapped(context.callback(|()| Message::Action("new-session")))
            .content(StackPanel::new())
            .menu(Self::menu(&sessions, None, context));
        let keep = tr("@info:tooltip", "Keep open when the focus moves elsewhere");
        let pin = flat(if keeps { "\u{e840}" } else { "\u{e718}" }, &keep, 12.0)
            .grid_column(2)
            .on_click(context.callback(move |()| Message::KeepOpen(!keeps)))
            .tooltip(keep);
        let watched = tr(
            "@info:tooltip",
            "An AI agent has access to your terminals. Click to end its access.",
        );
        let eye = flat("\u{e7b3}", &watched, 12.0)
            .grid_column(1)
            .on_click(context.callback(|()| Message::EndAgents))
            .tooltip(watched);
        let open = tr("@info:tooltip", "Open Menu");
        let button = flat("\u{e712}", &open, 14.0)
            .grid_column(3)
            .menu(Self::menu(&main, None, context))
            .tooltip(open);
        let quit = tr("@info:tooltip Quits the application", "Quit");
        let end = flat("\u{e8bb}", &quit, 10.0)
            .grid_column(4)
            .on_click(context.callback(|()| Message::Action("file_quit")))
            .tooltip(quit);
        let mut parts = vec![
            keyed("space", space),
            keyed("strip", strip),
            keyed("pin", pin),
            keyed("menu", button),
            keyed("quit", end),
        ];
        if self.agents {
            parts.push(keyed("agents", eye));
        }
        let inside = Grid::new()
            .margin(Thickness::new(4.0, 0.0, 4.0, 0.0))
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .keyed_children(parts);
        let (drag, sender) = (Rc::clone(&self.drag), Self::sender());
        let left = RoutedCallback::new(move |_: PointerEventInfo| {
            if drag.left()
                && let Some(sender) = &sender
            {
                let _ = sender.send(Message::Dragged);
            }
            false
        });
        Border::new()
            .grid_row(3)
            .background(Color::transparent())
            .on_pointer_exited(left)
            .on_pointer_wheel_changed(context.callback(|info: PointerEventInfo| Message::Wheel(info.wheel_delta < 0)))
            .content(inside)
            .into()
    }

    /// The tabs of `TabView` are made to stand above their page. Below it, these hang from the
    /// terminal: the one in front has its color, and the round corners are at the bottom.
    /// `mark` is the edge at which a tab that is moved goes, the right one or the left one.
    fn tab_view(
        &self,
        tab: &Tab,
        most: f64,
        activity: Option<Color>,
        mark: Option<bool>,
        context: &ViewContext<Self>,
    ) -> View {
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
        if let Some(right) = mark {
            let line = Border::new()
                .width(3.0)
                .margin(Thickness::new(0.0, 4.0, 0.0, 4.0))
                .corner_radius(CornerRadius::uniform(1.5))
                .horizontal_alignment(if right {
                    HorizontalAlignment::Right
                } else {
                    HorizontalAlignment::Left
                })
                .is_hit_test_visible(false)
                .background(ThemeBrush::AccentText);
            parts.push(keyed("mark", line));
        }
        let (drag, sender) = (Rc::clone(&self.drag), Self::sender());
        let pressed = RoutedCallback::new(move |info: PointerEventInfo| {
            if info.is_left_button_pressed {
                drag.hold(session, info.window_x);
            }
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
            .margin(Thickness::new(0.0, 0.0, 2.0, 0.0))
            .content(Grid::new().keyed_children(parts));
        // With the gap to the next one.
        let view = Border::new()
            .background(Color::transparent())
            .on_pointer_pressed(pressed)
            .on_pointer_moved(self.dragged(Under::Tab(session)))
            .on_pointer_released(self.dropped())
            .on_double_tapped(context.callback(move |()| Message::Rename(session)))
            .content(view);
        let shown = self.tab_menu.as_ref().filter(|(menu, _)| *menu == session);
        match shown {
            Some((_, entries)) => view.menu(Self::menu(entries, Some(session), context)),
            // Something to open, until the button that asks for it fills it.
            None => view.menu(Self::menu(&self.empty(session), Some(session), context)),
        }
    }

    /// Tells the bar where a tab that the mouse holds would go. The window hears only of what
    /// changes, as it builds everything anew for that.
    fn dragged(&self, under: Under) -> RoutedCallback<PointerEventInfo> {
        let (drag, sender) = (Rc::clone(&self.drag), Self::sender());
        RoutedCallback::new(move |info: PointerEventInfo| {
            if drag.moved(under, &info)
                && let Some(sender) = &sender
            {
                let _ = sender.send(Message::Dragged);
            }
            false
        })
    }

    fn dropped(&self) -> RoutedCallback<PointerEventInfo> {
        let (drag, sender) = (Rc::clone(&self.drag), Self::sender());
        RoutedCallback::new(move |_: PointerEventInfo| {
            if let Some(((session, under), sender)) = drag.let_go().zip(sender.as_ref()) {
                let _ = sender.send(Message::Drop(session, under));
            }
            false
        })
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
        let copies = || DragDropAction::new(DragDropOperation::Copy);
        let drop = DragDropPolicy::new().storage_items(copies()).text(copies());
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
            .content(Grid::new().keyed_children([keyed(
                // Another name lets the library make the surface anew.
                if self.on_card { "card" } else { "processor" },
                self.surface.clone(),
            )]));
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
            let reason = state.surface.failed()?.to_owned();
            Some((state.surface.active()?, reason))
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

    fn search_bar(&self, search: &Finder, context: &ViewContext<Self>) -> View {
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
        let switch = |glyph: &str, name: String, switch: Switch| {
            let style = if search.is_on(switch) {
                ButtonStyle::Accent
            } else {
                ButtonStyle::Subtle
            };
            flat(glyph, &name, 14.0)
                .style(style)
                .on_click(context.callback(move |()| Message::SearchSwitch(switch)))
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
                switch("\u{e8d2}", tr("@option:check", "Match Case"), Switch::Case),
                switch(
                    "\u{e943}",
                    tr("@option:check", "Regular Expression"),
                    Switch::Expression,
                ),
                switch(
                    "\u{e7e6}",
                    tr("@option:check", "Highlight All Matches"),
                    Switch::Highlight,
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

    fn dialog_view(dialog: &Dialog, context: &ViewContext<Self>) -> ContentDialog {
        let text = dialog.text();
        let mut parts = Vec::new();
        if !text.is_empty() {
            parts.push(keyed("text", plain(&text)));
        }
        let typed = |text: std::rc::Rc<str>| Message::Field(Field::Text(text.to_string()));
        match dialog {
            Dialog::Rename(_, title) => {
                let field = TextBox::new()
                    .automation_name(dialog.title())
                    .text(title.as_str())
                    .on_text_changed(context.callback(typed));
                parts.push(keyed("field", field));
            }
            Dialog::History(terminal, lines) => {
                let number = NumberBox::new()
                    .automation_name(text.as_str())
                    .minimum(0.0)
                    .maximum(f64::from(MOST_LINES))
                    .small_change(1000.0)
                    .spin_button_placement_mode(NumberBoxSpinButtonPlacementMode::Inline)
                    .value(f64::from(*lines))
                    .on_value_changed(context.callback(|value: Option<f64>| {
                        let lines = value.unwrap_or_default().round() as i32;
                        Message::Field(Field::Text(lines.to_string()))
                    }));
                parts.push(keyed("field", number));
                parts.push(keyed("memory", plain(&Dialog::memory(*terminal, *lines))));
            }
            Dialog::TabColor(_, color) => {
                let picker = ColorPicker::new()
                    .color(parse_color(color).unwrap_or(Color::rgb(0, 95, 184)))
                    .on_color_changed(context.callback(|color| Message::Field(Field::Color(color))));
                parts.push(keyed("field", picker));
            }
            Dialog::Welcome(welcome) => Self::welcome_view(welcome, &mut parts, context),
            Dialog::Question(_) | Dialog::About | Dialog::Agent { .. } => {}
        }
        let view = ContentDialog::new()
            .is_open(true)
            .default_button(if dialog.takes_return() {
                ContentDialogButton::Primary
            } else {
                // It has the keyboard as well then, and not the one that accepts.
                ContentDialogButton::Close
            })
            .title(dialog.title())
            .content(StackPanel::new().spacing(12.0).keyed_children(parts))
            .close_button_text(dialog.cancel())
            .on_closed(context.callback(Message::Answer));
        match dialog.accept() {
            Some((accept, _)) => view.primary_button_text(accept),
            None => view,
        }
    }

    /// The shortcut of the first start, on a button that takes other keys after a click.
    fn welcome_view(welcome: &Welcome, parts: &mut Vec<KeyedView>, context: &ViewContext<Self>) {
        let records = welcome.records;
        if let Some(shortcut) = &welcome.shortcut {
            let about = menus::action_text("toggle-window-state").unwrap_or_default();
            let shown = if records { "\u{2026}" } else { shortcut };
            let button = Button::new()
                .min_width(160.0)
                .horizontal_alignment(HorizontalAlignment::Center)
                .automation_name(format!("{about}: {shortcut}"))
                .style(if records {
                    ButtonStyle::Accent
                } else {
                    ButtonStyle::Default
                })
                .on_click(context.callback(|()| Message::Record))
                .content(shown);
            let sender = Self::sender();
            let heard = RoutedCallback::new(move |info: KeyEventInfo| {
                if records && let Some((sender, sequence)) = sender.as_ref().zip(sequence(&info)) {
                    let _ = sender.send(Message::Recorded(sequence));
                }
                records
            });
            parts.push(keyed(
                "shortcut",
                Border::new().on_preview_key_down(heard).content(button),
            ));
        }
        if let Some(refused) = &welcome.refused {
            parts.push(keyed("refused", plain(refused).foreground(ThemeBrush::SystemCritical)));
        }
        if let Some(on) = welcome.autostart {
            let switch = CheckBox::new()
                .content(tr("@option:check", "Start Kudari when you log in"))
                .is_checked(on)
                .on_is_checked_changed(context.callback(|on: Option<bool>| Message::Autostart(on == Some(true))));
            parts.push(keyed("autostart", switch));
        }
    }
}

/// The keys of an event as a shortcut, unless it is a modifier alone.
pub fn sequence(info: &KeyEventInfo) -> Option<String> {
    let press = Press {
        code: info.key.0,
        scan: info.status.scan_code,
        extended: info.status.is_extended,
    };
    shortcuts::sequence(keys::modifiers(info.modifiers), keys::key(&press))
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
}
